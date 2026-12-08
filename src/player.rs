use std::ops::Range;

use crate::audio::{DeviceFault, OpenError, OutputDevice};
use crate::availability::Unavailable;
use crate::meters::Meters;
use crate::peak_map::ReviewPeaks;
use crate::playback::Playback;
use crate::session::Session;

/// The review gear for a finished recording: its overview peaks, and
/// the output and playback once something is played.
pub struct Player {
    pub peaks: ReviewPeaks,
    /// Opened from the session list rather than recorded just now.
    pub past_session: bool,
    /// Opened on first play, at the recording's rate.
    output: Option<OutputDevice>,
    playback: Option<Playback>,
    /// One per recorded track, in the session's track order.
    pub meters: Meters,
}

impl Player {
    pub fn new(peaks: ReviewPeaks, past_session: bool) -> Self {
        Player {
            peaks,
            past_session,
            output: None,
            playback: None,
            meters: Meters::new(0),
        }
    }

    /// Reads the peaks saved with `session`, or scans its tracks.
    pub fn open(session: &Session, past_session: bool) -> Self {
        let peaks = ReviewPeaks::open(
            session.peak_map_path(),
            session.recording_track_paths(),
            session.sample_rate(),
        );
        Player::new(peaks, past_session)
    }

    pub fn output(&self) -> Option<&OutputDevice> {
        self.output.as_ref()
    }

    pub fn playback(&self) -> Option<&Playback> {
        self.playback.as_ref()
    }

    pub fn is_playing(&self) -> bool {
        self.playback.is_some()
    }

    /// Plays `range` of `session`'s recording, replacing whatever is
    /// playing, opening the output first if need be.
    pub fn play(&mut self, session: &Session, range: Range<u64>) -> Result<(), Unavailable> {
        self.playback = None;
        let rate = session.sample_rate();
        let output = match self.output.take() {
            Some(output) => output,
            None => OutputDevice::open(rate).map_err(|err| match err {
                OpenError::NoDevice => Unavailable::NoOutputDevice,
                OpenError::RateUnsupported => Unavailable::OutputRateUnsupported { rate: rate.0 },
            })?,
        };
        let output = self.output.insert(output);
        let tracks = session.tracks().len();
        if self.meters.display_levels().len() != tracks {
            self.meters = Meters::new(tracks);
        }
        self.playback = Some(Playback::start(output, session, range));
        Ok(())
    }

    pub fn stop(&mut self) {
        self.playback = None;
    }

    pub fn drain_faults(&self) -> impl Iterator<Item = DeviceFault> + '_ {
        self.output.iter().flat_map(|o| o.faults().drain())
    }

    pub fn tick(&mut self) {
        self.peaks.poll();
        if let Some(playback) = &mut self.playback {
            playback.meter(&mut self.meters);
        }
        self.meters.decay();
        if self.playback.as_ref().is_some_and(Playback::is_finished) {
            self.playback = None;
        }
    }
}
