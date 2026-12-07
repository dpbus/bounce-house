use std::fmt;
use std::io;
use std::ops::Range;
use std::path::Path;

use chrono::{DateTime, Local};

use uuid::Uuid;

use crate::audio::{ChannelOutput, DeviceFault, DeviceInfo, OpenError, OutputDevice};
use crate::availability::{Kind, Unavailable};
use crate::bounce::{BounceEvent, BounceJob, BouncePool};
use crate::capture::Capture;
use crate::channel::Channel;
use crate::mixer::Mixer;
use crate::peak_map::ReviewPeaks;
use crate::playback::Playback;
use crate::session::Session;
use crate::settings::Settings;
use crate::template::{self, Template};
use crate::timeline::{MergeDirection, Take};
use crate::transport::Transport;
use crate::units::SampleRate;

pub struct App {
    pub settings: Settings,
    pub session: Session,
    pub mixer: Mixer,
    pub transport: Transport,
    pub bounce_pool: BouncePool,
    /// Set while a finished recording is on screen; `None` while live.
    pub review: Option<Review>,
    /// When the current session was started, for the live clock.
    live_since: DateTime<Local>,
    /// Sessions swapped out (Ctrl+N, Ctrl+O) while their bounces were
    /// still running, kept until those finish so the results are saved.
    sessions_awaiting_bounces: Vec<Session>,
}

/// A finished recording on screen: just stopped, or opened from disk.
pub struct Review {
    pub peaks: ReviewPeaks,
    /// Opened from the session list rather than recorded just now.
    pub past_session: bool,
    /// Opened on first play, at the recording's rate.
    pub output: Option<OutputDevice>,
}

impl Review {
    fn new(peaks: ReviewPeaks, past_session: bool) -> Self {
        Review {
            peaks,
            past_session,
            output: None,
        }
    }

    fn output(&mut self, sample_rate: SampleRate) -> Result<&OutputDevice, Unavailable> {
        let output = match self.output.take() {
            Some(output) => output,
            None => OutputDevice::open(sample_rate).map_err(|err| match err {
                OpenError::NoDevice => Unavailable::NoOutputDevice,
                OpenError::RateUnsupported => Unavailable::OutputRateUnsupported {
                    rate: sample_rate.0,
                },
            })?,
        };
        Ok(self.output.insert(output))
    }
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
    pub fn new(info: DeviceInfo, settings: Settings) -> Self {
        let session = Session::new(info.input_sample_rate(), &settings);
        App {
            settings,
            session,
            mixer: Mixer::start(&info),
            transport: Transport::new(),
            bounce_pool: BouncePool::start(),
            review: None,
            live_since: Local::now(),
            sessions_awaiting_bounces: Vec::new(),
        }
    }

    pub fn is_reviewing(&self) -> bool {
        self.review.is_some()
    }

    pub fn is_past_session(&self) -> bool {
        self.review.as_ref().is_some_and(|r| r.past_session)
    }

    /// Seconds since the current session started.
    pub fn live_secs(&self) -> u64 {
        (Local::now() - self.live_since).num_seconds().max(0) as u64
    }

    pub fn recording_duration_secs(&self) -> Option<u64> {
        let sr = (self.session.sample_rate().0 as u64).max(1);
        let samples = self
            .transport
            .rel_sample_position()
            .or(self.session.end_sample())?;
        Some(samples / sr)
    }

    /// Trouble the input or output device has reported since last asked.
    pub fn drain_device_faults(&self) -> impl Iterator<Item = DeviceFault> + '_ {
        let output = self
            .review
            .iter()
            .flat_map(|r| &r.output)
            .flat_map(|o| o.faults().drain());
        self.mixer.drain_faults().chain(output)
    }

    pub fn tick(&mut self) {
        self.apply_bounce_events();
        self.stop_finished_playback();
        if let Some(review) = &mut self.review {
            review.peaks.poll();
        }
        let recorded = self.transport.capture().is_some_and(|c| !c.is_paused());
        self.mixer.drain_observations(recorded);
        self.mixer.evict_old_history();
    }

    /// Plays one segment, replacing whatever is playing.
    pub fn play_segment(&mut self, segment: usize) -> Result<(), AppError> {
        let Some((start, end)) = self.session.timeline().segments().nth(segment) else {
            return Ok(());
        };
        self.transport.stop_playback();
        self.play(start..end)
    }

    /// Stops playback, or plays the whole recording.
    pub fn toggle_playback(&mut self) -> Result<(), AppError> {
        if self.transport.is_playing() {
            self.transport.stop_playback();
            return Ok(());
        }
        self.play(0..self.session.end_sample().unwrap_or(u64::MAX))
    }

    fn play(&mut self, range: Range<u64>) -> Result<(), AppError> {
        self.check(Kind::Play)?;
        let review = self.review.as_mut().ok_or(Unavailable::NothingRecorded)?;
        let output = review.output(self.session.sample_rate())?;
        self.transport
            .start_playback(&self.session, output, range)?;
        Ok(())
    }

    fn stop_finished_playback(&mut self) {
        if self.transport.playback().is_some_and(Playback::is_finished) {
            self.transport.stop_playback();
        }
    }

    /// Bounces still running for this session and any it left behind.
    pub fn bounces_in_flight(&self) -> usize {
        std::iter::once(&self.session)
            .chain(&self.sessions_awaiting_bounces)
            .map(Session::bounces_in_flight)
            .sum()
    }

    fn apply_bounce_events(&mut self) {
        for update in self.bounce_pool.drain_updates() {
            let owner = std::iter::once(&mut self.session)
                .chain(&mut self.sessions_awaiting_bounces)
                .find(|s| s.owns_take(update.take_id));
            match (owner, update.event) {
                (Some(session), event) => session.apply_bounce_event(update.take_id, event),
                (None, BounceEvent::Done { path }) => {
                    let _ = std::fs::remove_file(path);
                }
                (None, _) => {}
            }
        }
        self.sessions_awaiting_bounces
            .retain(Session::has_bounces_in_flight);
    }

    pub fn start_recording(&mut self) -> Result<(), AppError> {
        self.check(Kind::Record)?;
        let armed: Vec<Channel> = self.mixer.scene.armed().cloned().collect();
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
        let capture = Capture::start(&self.mixer.input_device, outputs);
        self.transport.start_recording(capture);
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
        if let Some(i) = self
            .sessions_awaiting_bounces
            .iter()
            .position(|s| s.dir() == dir)
        {
            // Still bouncing in memory, so carry on with that copy; the
            // one on disk would restart its bounces.
            let session = self.sessions_awaiting_bounces.swap_remove(i);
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
        let sample_rate = self.mixer.input_device.sample_rate();
        self.replace_session(Session::new(sample_rate, &self.settings), false);
        Ok(())
    }

    /// The one place the current session changes. Sets up review to
    /// match it, and keeps the old one around until its bounces finish.
    fn replace_session(&mut self, session: Session, past_session: bool) {
        self.transport.stop_playback();
        let old = std::mem::replace(&mut self.session, session);
        if old.has_bounces_in_flight() {
            self.sessions_awaiting_bounces.push(old);
        }
        self.live_since = Local::now();
        self.review = self.session.has_recording().then(|| {
            let peaks = ReviewPeaks::open(
                self.session.peak_map_path(),
                self.session.recording_track_paths(),
                self.session.sample_rate(),
            );
            Review::new(peaks, past_session)
        });
    }

    pub fn stop_recording(&mut self) {
        let Some(recorded) = self.transport.stop_recording() else {
            return;
        };
        self.session.stop_recording(recorded.end_sample);
        let peaks = match recorded.peak_map {
            Some(peak_map) => {
                // Unsaved just means the next open scans the tracks.
                let _ = peak_map.save(&self.session.peak_map_path());
                ReviewPeaks::Saved(peak_map)
            }
            None => ReviewPeaks::open(
                self.session.peak_map_path(),
                self.session.recording_track_paths(),
                self.session.sample_rate(),
            ),
        };
        self.review = Some(Review::new(peaks, false));
    }

    pub fn drop_marker(&mut self) {
        if let Some(rel) = self.transport.rel_sample_position() {
            self.session.drop_marker(rel);
        }
    }

    pub fn delete_last_marker(&mut self) {
        if !self.transport.is_recording() {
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
        if let Some(take) = self
            .session
            .merge_segments(source, target)
            .and_then(|m| m.merged)
        {
            self.dispatch_bounce(take);
        }
    }

    fn dispatch_bounce(&self, take: Take) {
        let job = BounceJob {
            take,
            sample_rate: self.session.sample_rate(),
            bounces_dir: self.session.bounces_dir.clone(),
            track_files: self.session.recording_track_paths(),
            durable: self.transport.capture().map(|c| c.durable()),
        };
        self.bounce_pool.dispatch(job);
    }

    /// Trims the name; silently no-ops for an empty name or unknown take.
    pub fn rename_take(&mut self, take_id: Uuid, name: &str) {
        if let Some(name) = normalized_take_name(name) {
            self.session.rename_take(take_id, name);
        }
    }

    pub fn save_template(&mut self, name: &str) -> io::Result<()> {
        let path = template::path_for_name(&self.settings.templates_dir, name);
        self.mixer.snapshot_template(name).save(&path)
    }

    pub fn list_templates(&self) -> Vec<Template> {
        template::list(&self.settings.templates_dir).unwrap_or_default()
    }

    pub fn load_template(&mut self, template: &Template) {
        self.mixer.scene.apply(&template.scene);
    }

    pub fn toggle_armed(&mut self, channel_index: u16) {
        if self.transport.is_recording() {
            return;
        }
        self.mixer.scene.toggle_armed(channel_index);
    }

    pub fn set_label(&mut self, channel_index: u16, label: Option<String>) {
        self.mixer.scene.set_label(channel_index, label);
    }

    pub fn pause(&mut self) -> Result<(), AppError> {
        self.check(Kind::Pause)?;
        self.transport.pause();
        Ok(())
    }

    pub fn resume(&mut self) -> Result<(), AppError> {
        self.check(Kind::Resume)?;
        self.transport.resume();
        Ok(())
    }

    pub fn cycle_waveform_window(&mut self) {
        self.mixer.cycle_waveform_window();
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
