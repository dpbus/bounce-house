use std::fmt;
use std::io;
use std::ops::Range;
use std::path::Path;

use uuid::Uuid;

use crate::audio::{ChannelOutput, DeviceFault, DeviceInfo};
use crate::availability::{Kind, Unavailable};
use crate::bouncer::Bouncer;
use crate::capture::Capture;
use crate::channel::Channel;
use crate::mode::{Mode, TransportMode};
use crate::peak_map::ReviewPeaks;
use crate::player::Player;
use crate::recorder::Recorder;
use crate::scene::Scene;
use crate::session::Session;
use crate::settings::Settings;
use crate::template::{self, Template};
use crate::timeline::{MergeDirection, Take};

pub struct App {
    pub settings: Settings,
    pub session: Session,
    pub mode: Mode,
    pub bouncer: Bouncer,
    /// The input every live session records from.
    input: DeviceInfo,
    /// The scene last set up, for the next session's recorder.
    last_scene: Scene,
}

#[derive(Debug)]
pub enum AppError {
    /// Not possible right now; `App::check` says the same beforehand.
    Unavailable(Unavailable),
    SessionUnreadable(io::Error),
    Io(io::Error),
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AppError::Unavailable(why) => why.fmt(f),
            AppError::SessionUnreadable(err) => write!(f, "couldn't read session: {err}"),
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

impl From<io::Error> for AppError {
    fn from(err: io::Error) -> Self {
        AppError::Io(err)
    }
}

impl App {
    pub fn new(input: DeviceInfo, settings: Settings) -> Self {
        let session = Session::new(input.input_sample_rate(), &settings);
        let last_scene = Scene::default();
        App {
            settings,
            session,
            mode: Mode::Live(Recorder::start(&input, &last_scene)),
            bouncer: Bouncer::start(),
            input,
            last_scene,
        }
    }

    pub fn recorder(&self) -> Option<&Recorder> {
        self.mode.recorder()
    }

    pub fn player(&self) -> Option<&Player> {
        self.mode.player()
    }

    pub fn transport(&self) -> TransportMode {
        self.mode.transport()
    }

    pub fn is_reviewing(&self) -> bool {
        matches!(self.mode, Mode::Review(_))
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

    pub fn recording_duration_secs(&self) -> Option<u64> {
        let sr = (self.session.sample_rate().0 as u64).max(1);
        let samples = self.rel_sample_position().or(self.session.end_sample())?;
        Some(samples / sr)
    }

    /// Trouble the input or output device has reported since last asked.
    pub fn drain_device_faults(&self) -> impl Iterator<Item = DeviceFault> + '_ {
        let input = self.recorder().into_iter().flat_map(|r| r.drain_faults());
        let output = self.player().into_iter().flat_map(|p| p.drain_faults());
        input.chain(output)
    }

    pub fn tick(&mut self) {
        self.bouncer.deliver(&mut self.session);
        match &mut self.mode {
            Mode::Live(recorder) => recorder.tick(),
            Mode::Review(player) => player.tick(),
        }
    }

    /// Plays one segment, replacing whatever is playing.
    pub fn play_segment(&mut self, segment: usize) -> Result<(), AppError> {
        let Some((start, end)) = self.session.timeline().segments().nth(segment) else {
            return Ok(());
        };
        self.play(start..end)
    }

    /// Stops playback, or plays the whole recording.
    pub fn toggle_playback(&mut self) -> Result<(), AppError> {
        if self.transport() == TransportMode::Playing {
            self.stop_playback();
            return Ok(());
        }
        self.play(0..self.session.end_sample().unwrap_or(u64::MAX))
    }

    pub fn stop_playback(&mut self) {
        if let Some(player) = self.mode.player_mut() {
            player.stop();
        }
    }

    fn play(&mut self, range: Range<u64>) -> Result<(), AppError> {
        self.check(Kind::Play)?;
        let player = self.mode.player_mut().ok_or(Unavailable::NothingRecorded)?;
        player.play(&self.session, range)?;
        Ok(())
    }

    /// Bounces still running for this session and any it left behind.
    pub fn bounces_in_flight(&self) -> usize {
        self.bouncer.in_flight()
    }

    pub fn start_recording(&mut self) -> Result<(), AppError> {
        self.check(Kind::Record)?;
        let recorder = self
            .mode
            .recorder_mut()
            .ok_or(Unavailable::AlreadyRecorded)?;
        let armed: Vec<Channel> = recorder.scene.armed().cloned().collect();
        let tracks = self
            .session
            .start_recording(&armed)
            .ok_or(Unavailable::NothingArmed)?;
        let outputs = tracks
            .iter()
            .map(|track| ChannelOutput {
                channel: track.index,
                path: self.session.dir().join(&track.file),
            })
            .collect();
        let capture = Capture::start(&recorder.input_device, outputs);
        recorder.roll(capture);
        Ok(())
    }

    /// Replaces the current session with the one saved in `dir`, for
    /// review. Refused while recording. Bounces the opened session never
    /// finished are restarted.
    pub fn open_session(&mut self, dir: &Path) -> Result<(), AppError> {
        self.check(Kind::OpenSession)?;
        if dir == self.session.dir() {
            return Ok(());
        }
        if let Some(session) = self.bouncer.unpark(dir) {
            // Still bouncing in memory, so carry on with that copy; the
            // one on disk would restart its bounces.
            self.replace_session(session, true);
        } else {
            let mut session =
                Session::load(dir, &self.settings).map_err(AppError::SessionUnreadable)?;
            session.finish_interrupted_recording();
            self.replace_session(session, true);
            for take in self.session.takes_to_rebounce() {
                self.dispatch_bounce(take);
            }
        }
        Ok(())
    }

    /// Starts a fresh session to record into; a no-op if the current
    /// one hasn't recorded yet.
    pub fn new_session(&mut self) -> Result<(), AppError> {
        self.check(Kind::NewSession)?;
        if !self.session.has_recording() {
            return Ok(());
        }
        let session = Session::new(self.input.input_sample_rate(), &self.settings);
        self.replace_session(session, false);
        Ok(())
    }

    /// The one place the current session changes. Opens the gear to
    /// match it, and keeps the old one around until its bounces finish.
    fn replace_session(&mut self, session: Session, past_session: bool) {
        let old = std::mem::replace(&mut self.session, session);
        self.bouncer.park(old);
        if self.session.has_recording() {
            self.remember_scene();
            self.mode = Mode::Review(Player::open(&self.session, past_session));
        } else if let Mode::Live(recorder) = &mut self.mode {
            recorder.restart_clock();
        } else {
            self.mode = Mode::Live(Recorder::start(&self.input, &self.last_scene));
        }
    }

    fn remember_scene(&mut self) {
        if let Some(recorder) = self.recorder() {
            self.last_scene = recorder.scene.clone();
        }
    }

    /// Ends the recording and switches to reviewing it, which closes
    /// the input.
    pub fn stop_recording(&mut self) {
        let Some(recorded) = self.mode.recorder_mut().and_then(Recorder::stop) else {
            return;
        };
        self.session.stop_recording(recorded.end_sample);
        let player = match recorded.peak_map {
            Some(peak_map) => {
                // Unsaved just means the next open scans the tracks.
                let _ = peak_map.save(&self.session.peak_map_path());
                Player::new(ReviewPeaks::Saved(peak_map), false)
            }
            None => Player::open(&self.session, false),
        };
        self.remember_scene();
        self.mode = Mode::Review(player);
    }

    pub fn drop_marker(&mut self) {
        if let Some(rel) = self.rel_sample_position() {
            self.session.drop_marker(rel);
        }
    }

    pub fn delete_last_marker(&mut self) {
        if self.capture().is_none() {
            return;
        }
        self.session.delete_last_marker();
    }

    pub fn has_unbound_marker(&self) -> bool {
        self.session.last_marker_unbound()
    }

    /// Names a segment as a take and dispatches its bounce. Trims the
    /// name; silently no-ops for an empty name or an unnameable segment.
    pub fn create_take(&mut self, segment: usize, name: &str) {
        let Some(name) = normalized_take_name(name) else {
            return;
        };
        if let Some(take) = self.session.create_take(segment, name) {
            self.dispatch_bounce(take);
        }
    }

    /// Merges a segment into its neighbour and bounces the merged take,
    /// if the merge produced one.
    pub fn merge_segments(&mut self, source: usize, target: MergeDirection) {
        let Some(merge) = self.session.merge_segments(source, target) else {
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
        self.bouncer.submit(&self.session, take, durable);
    }

    /// Trims the name; silently no-ops for an empty name or unknown take.
    pub fn rename_take(&mut self, take_id: Uuid, name: &str) {
        if let Some(name) = normalized_take_name(name) {
            self.session.rename_take(take_id, name);
        }
    }

    pub fn save_template(&mut self, name: &str) -> Result<(), AppError> {
        self.check(Kind::SaveTemplate)?;
        let recorder = self.recorder().ok_or(Unavailable::AlreadyRecorded)?;
        let path = template::path_for_name(&self.settings.templates_dir, name);
        recorder.snapshot_template(name).save(&path)?;
        Ok(())
    }

    pub fn list_templates(&self) -> Vec<Template> {
        template::list(&self.settings.templates_dir).unwrap_or_default()
    }

    pub fn load_template(&mut self, template: &Template) {
        if let Some(recorder) = self.mode.recorder_mut() {
            recorder.scene.apply(&template.scene);
        }
    }

    fn scene_mut(&mut self) -> Option<&mut Scene> {
        self.check(Kind::EditScene).ok()?;
        self.mode.recorder_mut().map(|r| &mut r.scene)
    }

    pub fn toggle_armed(&mut self, channel_index: u16) {
        if let Some(scene) = self.scene_mut() {
            scene.toggle_armed(channel_index);
        }
    }

    pub fn set_label(&mut self, channel_index: u16, label: Option<String>) {
        if let Some(scene) = self.scene_mut() {
            scene.set_label(channel_index, label);
        }
    }

    fn capture_mut(&mut self) -> Option<&mut Capture> {
        self.mode.recorder_mut().and_then(Recorder::capture_mut)
    }

    pub fn pause(&mut self) -> Result<(), AppError> {
        self.check(Kind::Pause)?;
        if let Some(capture) = self.capture_mut() {
            capture.pause();
        }
        Ok(())
    }

    pub fn resume(&mut self) -> Result<(), AppError> {
        self.check(Kind::Resume)?;
        if let Some(capture) = self.capture_mut() {
            capture.resume();
        }
        Ok(())
    }

    pub fn cycle_waveform_window(&mut self) {
        if let Some(recorder) = self.mode.recorder_mut() {
            recorder.cycle_waveform_window();
        }
    }
}

fn normalized_take_name(name: &str) -> Option<String> {
    let trimmed = name.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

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
