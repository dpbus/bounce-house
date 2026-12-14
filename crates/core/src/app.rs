use std::fmt;
use std::io;
use std::ops::Range;
use std::path::Path;

use uuid::Uuid;

use crate::audio::{ChannelOutput, DeviceFault, DeviceInfo, InputError};
use crate::availability::{Kind, Unavailable};
use crate::bouncer::Bouncer;
use crate::capture::Capture;
use crate::channel::Channel;
use crate::last_used::LastUsed;
use crate::mode::{Mode, TransportMode};
use crate::peak_map::ReviewPeaks;
use crate::player::{Player, Seek};
use crate::recorder::Recorder;
use crate::scene::Scene;
use crate::session::Session;
use crate::settings::{self, Settings};
use crate::template::{self, Origin, Template};
use crate::timeline::{MarkerRefusal, MergeDirection, SegmentId, Take};

pub struct App {
    pub(crate) settings: Settings,
    pub(crate) bouncer: Bouncer,
    /// The input and template the home screen offers next.
    pub(crate) last_used: LastUsed,
    pub(crate) stage: Stage,
    /// A template the last session changed, for home to offer to
    /// update.
    pub(crate) template_offer: Option<Template>,
}

/// Choosing what to do, or working on one session.
#[allow(clippy::large_enum_variant)]
pub enum Stage {
    Home,
    Deck(Deck),
}

/// One session and the gear open for it.
pub struct Deck {
    pub session: Session,
    pub mode: Mode,
    /// The template this session's scene came from, if any.
    origin: Option<Origin>,
    /// Set at Stop if the recording used a scene its template doesn't
    /// have.
    template_update: Option<Template>,
}

#[derive(Debug)]
pub enum AppError {
    /// Not possible right now; `App::check` says the same beforehand.
    Unavailable(Unavailable),
    SessionUnreadable(io::Error),
    InputUnavailable(InputError),
    Io(io::Error),
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AppError::Unavailable(why) => why.fmt(f),
            AppError::SessionUnreadable(err) => write!(f, "couldn't read session: {err}"),
            AppError::InputUnavailable(err) => err.fmt(f),
            AppError::Io(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for AppError {}

impl From<Unavailable> for AppError {
    fn from(why: Unavailable) -> Self {
        AppError::Unavailable(why)
    }
}

impl From<InputError> for AppError {
    fn from(err: InputError) -> Self {
        AppError::InputUnavailable(err)
    }
}

impl From<io::Error> for AppError {
    fn from(err: io::Error) -> Self {
        AppError::Io(err)
    }
}

impl App {
    pub fn new(settings: Settings, last_used: LastUsed) -> Self {
        App {
            settings,
            bouncer: Bouncer::start(),
            last_used,
            stage: Stage::Home,
            template_offer: None,
        }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn last_used(&self) -> &LastUsed {
        &self.last_used
    }

    pub fn deck(&self) -> Option<&Deck> {
        match &self.stage {
            Stage::Deck(deck) => Some(deck),
            Stage::Home => None,
        }
    }

    pub fn session(&self) -> Option<&Session> {
        self.deck().map(|d| &d.session)
    }

    pub fn recorder(&self) -> Option<&Recorder> {
        self.deck()?.mode.recorder()
    }

    pub fn player(&self) -> Option<&Player> {
        self.deck()?.mode.player()
    }

    pub fn transport(&self) -> TransportMode {
        self.deck()
            .map_or(TransportMode::Idle, |d| d.mode.transport())
    }

    pub fn is_reviewing(&self) -> bool {
        self.player().is_some()
    }

    pub fn is_past_session(&self) -> bool {
        self.player().is_some_and(|p| p.past_session)
    }

    /// Seconds since the current session started.
    pub fn live_secs(&self) -> u64 {
        self.recorder().map_or(0, Recorder::live_secs)
    }

    fn capture(&self) -> Option<&Capture> {
        self.recorder().and_then(Recorder::capture)
    }

    /// Where the tape is, in samples since recording started.
    pub fn rel_sample_position(&self) -> Option<u64> {
        self.capture().map(Capture::rel_sample_position)
    }

    /// The input's sample clock at `rel` samples into the recording.
    pub fn relative_to_absolute(&self, rel: u64) -> Option<u64> {
        self.capture().map(|c| c.absolute(rel))
    }

    pub fn recording_duration_millis(&self) -> Option<u64> {
        let session = self.session()?;
        let sr = (session.sample_rate().0 as u64).max(1);
        let samples = self.rel_sample_position().or(session.end_sample())?;
        Some(samples * 1000 / sr)
    }

    /// Trouble the input or output device has reported since last asked.
    pub fn drain_device_faults(&self) -> impl Iterator<Item = DeviceFault> + '_ {
        let input = self.recorder().into_iter().flat_map(|r| r.drain_faults());
        let output = self.player().into_iter().flat_map(|p| p.drain_faults());
        input.chain(output)
    }

    pub(crate) fn tick(&mut self) {
        match &mut self.stage {
            Stage::Home => self.bouncer.deliver(None),
            Stage::Deck(deck) => {
                self.bouncer.deliver(Some(&mut deck.session));
                match &mut deck.mode {
                    Mode::Live(recorder) => recorder.tick(),
                    Mode::Review(player) => player.tick(),
                }
            }
        }
    }

    /// Plays one segment, replacing whatever is playing.
    pub(crate) fn play_segment(&mut self, segment: SegmentId) -> Result<(), AppError> {
        let session = self.session().ok_or(Unavailable::NoSession)?;
        let Some((start, end)) = session.timeline().segment(segment) else {
            return Ok(());
        };
        self.play(start..end)
    }

    /// Pauses, or plays on from the playhead.
    pub(crate) fn toggle_playback(&mut self) -> Result<(), AppError> {
        if self.transport() == TransportMode::Playing {
            self.stop_playback();
            return Ok(());
        }
        self.check(Kind::Play)?;
        let deck = deck_mut(&mut self.stage)?;
        let player = deck.mode.player_mut().ok_or(Unavailable::NothingRecorded)?;
        player.resume(&deck.session)?;
        Ok(())
    }

    /// Moves the playhead, playing on from there if it was playing.
    pub(crate) fn seek(&mut self, seek: Seek) -> Result<(), AppError> {
        self.check(Kind::Seek)?;
        let deck = deck_mut(&mut self.stage)?;
        let player = deck.mode.player_mut().ok_or(Unavailable::NothingRecorded)?;
        let timeline = deck.session.timeline();
        let at = player.playhead();
        let rate = i64::from(timeline.sample_rate().0);
        // Back while playing skips a marker just passed, so repeated
        // presses keep going back instead of landing on the same one.
        let grace = if player.is_playing() {
            rate as u64 / 2
        } else {
            0
        };
        let markers = timeline.markers().iter().map(|m| m.sample);
        let to = match seek {
            Seek::By(secs) => at.saturating_add_signed(secs * rate),
            Seek::To(sample) => sample,
            Seek::Start => 0,
            Seek::End => player.length(),
            Seek::PreviousMarker => markers.filter(|&m| m + grace < at).max().unwrap_or(0),
            Seek::NextMarker => markers.filter(|&m| m > at).min().unwrap_or(player.length()),
        };
        player.seek(&deck.session, to)?;
        Ok(())
    }

    pub(crate) fn stop_playback(&mut self) {
        if let Stage::Deck(Deck {
            mode: Mode::Review(player),
            ..
        }) = &mut self.stage
        {
            player.stop();
        }
    }

    fn play(&mut self, range: Range<u64>) -> Result<(), AppError> {
        self.check(Kind::Play)?;
        let deck = deck_mut(&mut self.stage)?;
        let player = deck.mode.player_mut().ok_or(Unavailable::NothingRecorded)?;
        player.play(&deck.session, range)?;
        Ok(())
    }

    /// Bounces still running for this session and any it left behind.
    pub fn bounces_in_flight(&self) -> usize {
        self.bouncer.in_flight()
    }

    /// Opens `input` and starts a session to record from it, armed and
    /// labeled as `template` says. The session takes the rate the input
    /// actually opened at, which can differ from when it was listed.
    pub(crate) fn start_session(
        &mut self,
        input: &DeviceInfo,
        template: Option<&Template>,
    ) -> Result<(), InputError> {
        let scene = template.map(|t| t.scene.clone()).unwrap_or_default();
        let recorder = Recorder::start(input, &scene)?;
        self.leave_deck();
        self.template_offer = None;
        let session = Session::new(recorder.input_device.sample_rate(), &self.settings)
            .started_from(template.map(|t| t.name.as_str()));
        let origin = template.map(|t| Origin::new(t.clone(), recorder.scene.clone()));
        self.stage = Stage::Deck(Deck {
            session,
            mode: Mode::Live(recorder),
            origin,
            template_update: None,
        });
        self.last_used = LastUsed {
            input: Some(input.name().to_string()),
            template: template.map(Template::key),
        };
        self.last_used.save(&settings::state_path());
        Ok(())
    }

    pub(crate) fn start_recording(&mut self) -> Result<(), AppError> {
        self.check(Kind::Record)?;
        let deck = deck_mut(&mut self.stage)?;
        let recorder = deck
            .mode
            .recorder_mut()
            .ok_or(Unavailable::AlreadyRecorded)?;
        let armed: Vec<Channel> = recorder.scene.armed().cloned().collect();
        let tracks = deck
            .session
            .start_recording(&armed)
            .ok_or(Unavailable::NothingArmed)?;
        let outputs = tracks
            .iter()
            .map(|track| ChannelOutput {
                channel: track.index,
                path: deck.session.dir().join(&track.file),
            })
            .collect();
        let capture = Capture::start(&recorder.input_device, outputs);
        recorder.roll(capture);
        Ok(())
    }

    /// Opens the session saved in `dir` for review, in place of any
    /// open one. Refused while recording. Bounces it never finished
    /// start over, and their half-written files are cleared away.
    pub(crate) fn open_session(&mut self, dir: &Path) -> Result<(), AppError> {
        self.check(Kind::OpenSession)?;
        if self.session().is_some_and(|s| s.dir() == dir) {
            return Ok(());
        }
        // A session still bouncing in memory carries on with that copy;
        // the one on disk would restart its bounces.
        let (session, rebounce) = match self.bouncer.unpark(dir) {
            Some(session) => (session, Vec::new()),
            None => {
                let mut session =
                    Session::load(dir, &self.settings).map_err(AppError::SessionUnreadable)?;
                let rebounce = session.recover();
                (session, rebounce)
            }
        };
        if !session.has_recording() {
            self.bouncer.park(session);
            return Err(Unavailable::NothingRecorded.into());
        }
        self.leave_deck();
        let mode = Mode::Review(Player::open(&session, true));
        self.stage = Stage::Deck(Deck {
            session,
            mode,
            origin: None,
            template_update: None,
        });
        for take in rebounce {
            self.dispatch_bounce(take);
        }
        Ok(())
    }

    /// Back to the home screen, to start another session or open one.
    pub(crate) fn go_home(&mut self) -> Result<(), AppError> {
        self.check(Kind::NewSession)?;
        self.leave_deck();
        Ok(())
    }

    /// Closes the deck's gear, keeping its session until its bounces
    /// finish.
    fn leave_deck(&mut self) {
        if let Stage::Deck(deck) = std::mem::replace(&mut self.stage, Stage::Home) {
            self.bouncer.park(deck.session);
            self.template_offer = deck.template_update;
        }
    }

    /// Ends the recording and switches to reviewing it, which closes
    /// the input.
    pub(crate) fn stop_recording(&mut self) {
        let Stage::Deck(deck) = &mut self.stage else {
            return;
        };
        let Some(recorder) = deck.mode.recorder_mut() else {
            return;
        };
        let update = deck
            .origin
            .as_ref()
            .and_then(|o| o.update(&recorder.scene, recorder.input_device.name()));
        let Some(recorded) = recorder.stop() else {
            return;
        };
        deck.template_update = update;
        let session = &mut deck.session;
        session.stop_recording(recorded.end_sample);
        let player = match recorded.peaks {
            Some(peaks) => {
                // Unsaved just means the next open scans the tracks.
                let _ = peaks.save(&session.peak_map_path());
                Player::new(ReviewPeaks::Saved(peaks), false, recorded.end_sample)
            }
            None => Player::open(session, false),
        };
        deck.mode = Mode::Review(player);
    }

    /// Marks where recording is up to, or in review where the
    /// playhead is.
    pub(crate) fn drop_marker(&mut self) -> Result<(), AppError> {
        self.check(Kind::Mark)?;
        if let Some(rel) = self.rel_sample_position() {
            deck_mut(&mut self.stage)?.session.drop_marker(rel);
            return Ok(());
        }
        let deck = deck_mut(&mut self.stage)?;
        let at = deck
            .mode
            .player()
            .ok_or(Unavailable::NothingRecorded)?
            .playhead();
        deck.session.insert_marker(at).map_err(refusal)?;
        Ok(())
    }

    /// Removes the last marker while recording, or in review the one
    /// the playhead is on.
    pub(crate) fn delete_marker(&mut self) -> Result<(), AppError> {
        self.check(Kind::Unmark)?;
        let deck = deck_mut(&mut self.stage)?;
        if deck.mode.recorder().is_some() {
            deck.session.delete_last_marker();
            return Ok(());
        }
        let at = deck
            .mode
            .player()
            .ok_or(Unavailable::NothingRecorded)?
            .playhead();
        deck.session.remove_marker(at).map_err(refusal)?;
        Ok(())
    }

    pub fn has_unbound_marker(&self) -> bool {
        self.session().is_some_and(Session::last_marker_unbound)
    }

    /// Names a segment as a take and dispatches its bounce. Trims the
    /// name; silently no-ops for an empty name or an unnameable segment.
    pub(crate) fn create_take(&mut self, segment: SegmentId, name: &str) {
        let Some(name) = normalized_take_name(name) else {
            return;
        };
        let Stage::Deck(deck) = &mut self.stage else {
            return;
        };
        if let Some(take) = deck.session.create_take(segment, name) {
            self.dispatch_bounce(take);
        }
    }

    /// Merges a segment into its neighbor and bounces the merged take,
    /// if the merge produced one.
    pub(crate) fn merge_segments(&mut self, source: SegmentId, target: MergeDirection) {
        let Stage::Deck(deck) = &mut self.stage else {
            return;
        };
        let Some(merge) = deck.session.merge_segments(source, target) else {
            return;
        };
        for take in &merge.removed {
            self.bouncer.discard(take.id);
        }
        if let Some(take) = merge.merged {
            self.dispatch_bounce(take);
        }
    }

    fn dispatch_bounce(&mut self, take: Take) {
        let durable = self.capture().map(Capture::durable);
        if let Stage::Deck(deck) = &self.stage {
            self.bouncer.submit(&deck.session, take, durable);
        }
    }

    /// Deletes the take and its MP3. A bounce still running for it no
    /// longer counts as in flight.
    pub(crate) fn delete_take(&mut self, take_id: Uuid) {
        if let Stage::Deck(deck) = &mut self.stage
            && deck.session.delete_take(take_id)
        {
            self.bouncer.discard(take_id);
        }
    }

    /// Deletes input `index`'s track in review, moving its recording to
    /// the Trash. Playing stops; the waveform and playback carry on
    /// without it, from where the playhead was.
    pub(crate) fn remove_track(&mut self, index: u16) -> Result<(), AppError> {
        self.check(Kind::RemoveTrack)?;
        let deck = deck_mut(&mut self.stage)?;
        let player = deck.mode.player_mut().ok_or(Unavailable::NothingRecorded)?;
        player.stop();
        deck.session.remove_track(index)?;
        if let ReviewPeaks::Saved(peaks) = &mut player.peaks {
            peaks.remove(index);
            // Unsaved just means the reopened player scans the tracks.
            let _ = peaks.save(&deck.session.peak_map_path());
        }
        let mut reopened = Player::open(&deck.session, player.past_session);
        reopened.seek(&deck.session, player.playhead())?;
        *player = reopened;
        Ok(())
    }

    /// Renames the open session, moving its files to match. Playing
    /// stops, and carries on from the playhead.
    pub(crate) fn rename_session(&mut self, name: &str) -> Result<(), AppError> {
        self.check(Kind::RenameSession)?;
        let deck = deck_mut(&mut self.stage)?;
        if let Some(player) = deck.mode.player_mut() {
            player.stop();
        }
        deck.session.rename(name)?;
        if let Some(player) = deck.mode.player_mut() {
            let mut reopened = Player::open(&deck.session, player.past_session);
            reopened.seek(&deck.session, player.playhead())?;
            *player = reopened;
        }
        Ok(())
    }

    /// Renames the session saved in `dir`, which needn't be open. One
    /// still bouncing waits until it's done.
    pub(crate) fn rename_saved_session(&mut self, dir: &Path, name: &str) -> Result<(), AppError> {
        if self.session().is_some_and(|s| s.dir() == dir) {
            return self.rename_session(name);
        }
        if self.bouncer.is_busy(dir) {
            return Err(Unavailable::Bouncing.into());
        }
        let mut session =
            Session::load(dir, &self.settings).map_err(AppError::SessionUnreadable)?;
        Ok(session.rename(name)?)
    }

    /// Bounces takes again from the tracks as they are now, in review:
    /// every take, or just `only`. Takes still bouncing carry on.
    pub(crate) fn rebounce(&mut self, only: Option<Uuid>) -> Result<(), AppError> {
        self.check(Kind::Rebounce)?;
        let takes = deck_mut(&mut self.stage)?.session.rebounce(only);
        for take in takes {
            self.dispatch_bounce(take);
        }
        Ok(())
    }

    /// Trims the name; silently no-ops for an empty name or unknown take.
    pub(crate) fn rename_take(&mut self, take_id: Uuid, name: &str) {
        let Some(name) = normalized_take_name(name) else {
            return;
        };
        if let Stage::Deck(deck) = &mut self.stage {
            deck.session.rename_take(take_id, name);
        }
    }

    pub(crate) fn save_template(&mut self, name: &str) -> Result<(), AppError> {
        self.check(Kind::SaveTemplate)?;
        let Stage::Deck(deck) = &mut self.stage else {
            return Err(Unavailable::NoSession.into());
        };
        let recorder = deck.mode.recorder().ok_or(Unavailable::AlreadyRecorded)?;
        let mut template = recorder.snapshot_template(name);
        let path = template::path_for_name(&self.settings.templates_dir, name);
        template.save(&path)?;
        template.file = Some(path);
        deck.session.set_template(name);
        self.last_used.template = Some(template.key());
        self.last_used.save(&settings::state_path());
        deck.origin = Some(Origin::new(template, recorder.scene.clone()));
        Ok(())
    }

    /// The template the open or last session changed, waiting to be
    /// saved back.
    pub fn pending_template_update(&self) -> Option<&Template> {
        match &self.stage {
            Stage::Deck(deck) => deck.template_update.as_ref(),
            Stage::Home => self.template_offer.as_ref(),
        }
    }

    /// Saves the template the session changed back to its file. The
    /// offer stays if saving fails, so it can be tried again.
    pub(crate) fn update_template(&mut self) -> io::Result<()> {
        let pending = match &mut self.stage {
            Stage::Deck(deck) => &mut deck.template_update,
            Stage::Home => &mut self.template_offer,
        };
        let Some(template) = pending.as_ref() else {
            return Ok(());
        };
        let path = template.file.clone().unwrap_or_else(|| {
            template::path_for_name(&self.settings.templates_dir, &template.name)
        });
        template.save(&path)?;
        *pending = None;
        Ok(())
    }

    /// Points the sessions, bounces and templates folders at new
    /// places, creating them, and saves the settings.
    pub(crate) fn set_folders(
        &mut self,
        sessions: &str,
        bounces: &str,
        templates: &str,
    ) -> io::Result<()> {
        self.settings.update_paths(sessions, bounces, templates)
    }

    pub fn list_templates(&self) -> Vec<Template> {
        template::list(&self.settings.templates_dir).unwrap_or_default()
    }

    fn recorder_mut(&mut self) -> Option<&mut Recorder> {
        match &mut self.stage {
            Stage::Deck(deck) => deck.mode.recorder_mut(),
            Stage::Home => None,
        }
    }

    pub(crate) fn load_template(&mut self, template: &Template) {
        let Stage::Deck(deck) = &mut self.stage else {
            return;
        };
        if let Some(recorder) = deck.mode.recorder_mut() {
            recorder.scene.apply(&template.scene);
            deck.origin = Some(Origin::new(template.clone(), recorder.scene.clone()));
            deck.session.set_template(&template.name);
            self.last_used.template = Some(template.key());
            self.last_used.save(&settings::state_path());
        }
    }

    fn scene_mut(&mut self) -> Option<&mut Scene> {
        self.check(Kind::EditScene).ok()?;
        self.recorder_mut().map(|r| &mut r.scene)
    }

    pub(crate) fn toggle_armed(&mut self, channel_index: u16) {
        if let Some(scene) = self.scene_mut() {
            scene.toggle_armed(channel_index);
        }
    }

    pub(crate) fn set_label(&mut self, channel_index: u16, label: Option<String>) {
        if let Some(scene) = self.scene_mut() {
            scene.set_label(channel_index, label);
        }
    }

    fn capture_mut(&mut self) -> Option<&mut Capture> {
        self.recorder_mut().and_then(Recorder::capture_mut)
    }

    pub(crate) fn pause(&mut self) -> Result<(), AppError> {
        self.check(Kind::Pause)?;
        if let Some(capture) = self.capture_mut() {
            capture.pause();
        }
        Ok(())
    }

    pub(crate) fn resume(&mut self) -> Result<(), AppError> {
        self.check(Kind::Resume)?;
        if let Some(capture) = self.capture_mut() {
            capture.resume();
        }
        Ok(())
    }

    pub(crate) fn set_waveform_window(&mut self, secs: u64) {
        if let Some(recorder) = self.recorder_mut() {
            recorder.level_history.set_window(secs);
        }
    }
}

fn deck_mut(stage: &mut Stage) -> Result<&mut Deck, Unavailable> {
    match stage {
        Stage::Deck(deck) => Ok(deck),
        Stage::Home => Err(Unavailable::NoSession),
    }
}

fn normalized_take_name(name: &str) -> Option<String> {
    let trimmed = name.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn refusal(why: MarkerRefusal) -> Unavailable {
    match why {
        MarkerRefusal::InsideTake => Unavailable::InsideTake,
        MarkerRefusal::NoMarker => Unavailable::NotOnMarker,
        MarkerRefusal::TakeBoundary => Unavailable::TakeBoundary,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::dispatch::{Action, dispatch};
    use crate::scene::Scene;

    fn home_offering(file: PathBuf) -> App {
        let mut app = App::new(Settings::default(), LastUsed::default());
        app.template_offer = Some(Template {
            name: "Practice".into(),
            device_name: "Interface".into(),
            scene: Scene::default(),
            file: Some(file),
        });
        app
    }

    #[test]
    fn update_template_saves_the_offer_and_clears_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("practice.toml");
        let mut app = home_offering(file.clone());
        dispatch(Action::UpdateTemplate, &mut app).unwrap();
        assert!(file.exists());
        assert!(app.pending_template_update().is_none());
    }

    #[test]
    fn update_template_keeps_the_offer_when_saving_fails() {
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("not-a-dir");
        std::fs::write(&blocker, "").unwrap();
        let mut app = home_offering(blocker.join("practice.toml"));
        assert!(dispatch(Action::UpdateTemplate, &mut app).is_err());
        assert!(app.pending_template_update().is_some());
    }

    #[test]
    fn update_template_with_nothing_offered_does_nothing() {
        let mut app = App::new(Settings::default(), LastUsed::default());
        dispatch(Action::UpdateTemplate, &mut app).unwrap();
    }

    /// Reviewing a saved session of inputs 1 and 4, their files never
    /// written so nothing goes to the real Trash.
    fn reviewing_two_tracks(dir: &Path) -> App {
        let settings = Settings {
            sessions_dir: dir.join("sessions"),
            bounces_dir: dir.join("bounces"),
            templates_dir: dir.join("templates"),
        };
        let mut session = Session::new(crate::units::SampleRate(48_000), &settings);
        let armed = [
            Channel::fixture(0, Some("Kick"), true),
            Channel::fixture(3, Some("Snare"), true),
        ];
        session.start_recording(&armed).expect("non-empty");
        session.stop_recording(96_000);
        let mut app = App::new(settings, LastUsed::default());
        dispatch(Action::OpenSession(session.dir().to_path_buf()), &mut app).unwrap();
        app
    }

    #[test]
    fn removing_a_track_in_review_keeps_the_rest_until_one_is_left() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = reviewing_two_tracks(dir.path());

        dispatch(Action::RemoveTrack(0), &mut app).unwrap();

        let left: Vec<u16> = app
            .session()
            .unwrap()
            .tracks()
            .iter()
            .map(|t| t.index)
            .collect();
        assert_eq!(left, [3]);
        assert!(matches!(
            dispatch(Action::RemoveTrack(3), &mut app),
            Err(AppError::Unavailable(Unavailable::LastTrack))
        ));
    }

    #[test]
    fn a_session_renamed_in_review_stays_open_from_its_new_folder() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = reviewing_two_tracks(dir.path());

        dispatch(Action::RenameSession("Rehearsal".into()), &mut app).unwrap();

        let session = app.session().unwrap();
        assert_eq!(session.name, "Rehearsal");
        assert_eq!(session.dir(), dir.path().join("sessions/Rehearsal"));
        assert!(app.player().is_some());
        let listed = crate::session::list(&app.settings).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "Rehearsal");
    }

    #[test]
    fn a_saved_session_is_renamed_from_the_list_without_opening_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = reviewing_two_tracks(dir.path());
        let saved = app.session().unwrap().dir().to_path_buf();
        dispatch(Action::GoHome, &mut app).unwrap();

        dispatch(
            Action::RenameSavedSession {
                dir: saved,
                name: "Gig".into(),
            },
            &mut app,
        )
        .unwrap();

        assert!(app.session().is_none());
        let listed = crate::session::list(&app.settings).unwrap();
        assert_eq!(listed[0].name, "Gig");
        assert_eq!(listed[0].dir(), dir.path().join("sessions/Gig"));
    }

    #[test]
    fn normalized_take_name_trims_whitespace() {
        assert_eq!(normalized_take_name("  Verse \n"), Some("Verse".into()));
    }

    #[test]
    fn normalized_take_name_rejects_blank() {
        assert_eq!(normalized_take_name(""), None);
        assert_eq!(normalized_take_name("   "), None);
    }
}
