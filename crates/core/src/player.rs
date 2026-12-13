use std::ops::Range;

use crate::audio::{DeviceFault, Faults, OpenError, OutputDevice};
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
    /// Where play resumes from while nothing is playing.
    position: u64,
    /// The recording's end.
    length: u64,
    /// What an output that went away reported, until it's been shown.
    lost_output: Option<Faults>,
}

/// Where to move the playhead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seek {
    /// Seconds forward, or back when negative.
    By(i64),
    /// To a sample of the recording.
    To(u64),
    PreviousMarker,
    NextMarker,
    Start,
    End,
}

impl Player {
    pub fn new(peaks: ReviewPeaks, past_session: bool, length: u64) -> Self {
        Player {
            peaks,
            past_session,
            output: None,
            playback: None,
            meters: Meters::new(0),
            position: 0,
            length,
            lost_output: None,
        }
    }

    /// Reads the peaks saved with `session`, or scans its tracks.
    pub fn open(session: &Session, past_session: bool) -> Self {
        let peaks = ReviewPeaks::open(
            session.peak_map_path(),
            session
                .tracks()
                .iter()
                .map(|t| t.index)
                .zip(session.recording_track_paths())
                .collect(),
            session.sample_rate(),
        );
        Player::new(peaks, past_session, session.end_sample().unwrap_or(0))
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

    /// Where the listener is while playing, or where play resumes.
    pub fn playhead(&self) -> u64 {
        self.playback
            .as_ref()
            .map_or(self.position, Playback::position)
    }

    pub fn length(&self) -> u64 {
        self.length
    }

    /// Plays on from the playhead, or from the start if it's at the end.
    pub fn resume(&mut self, session: &Session) -> Result<(), Unavailable> {
        let from = if self.position >= self.length {
            0
        } else {
            self.position
        };
        self.play(session, from..self.length)
    }

    /// Stops where the listener is, to resume from there.
    pub fn pause(&mut self) {
        if let Some(playback) = self.playback.take() {
            self.position = playback.position();
        }
    }

    /// Moves the playhead to `to`, carrying on playing from there if
    /// it was playing.
    pub fn seek(&mut self, session: &Session, to: u64) -> Result<(), Unavailable> {
        let to = to.min(self.length);
        self.position = to;
        let Some(playback) = self.playback.take() else {
            return Ok(());
        };
        let end = playback.range().end;
        drop(playback);
        if to >= self.length {
            return Ok(());
        }
        let end = if to < end { end } else { self.length };
        self.play(session, to..end)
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
        self.position = range.start;
        let output = self.output.insert(output);
        let tracks = session.tracks().len();
        if self.meters.display_levels().len() != tracks {
            self.meters = Meters::new(tracks);
        }
        self.playback = Some(Playback::start(output, session, range));
        Ok(())
    }

    pub fn stop(&mut self) {
        self.pause();
    }

    pub fn drain_faults(&self) -> impl Iterator<Item = DeviceFault> + '_ {
        self.lost_output
            .iter()
            .chain(self.output.iter().map(OutputDevice::faults))
            .flat_map(Faults::drain)
    }

    pub fn tick(&mut self) {
        self.peaks.poll();
        // A lost output is let go, so the next play opens whatever the
        // default is then.
        if self.output.as_ref().is_some_and(|o| o.faults().lost()) {
            self.pause();
            self.lost_output = self.output.take().map(OutputDevice::close);
        }
        if let Some(playback) = &mut self.playback {
            playback.meter(&mut self.meters);
        }
        self.meters.decay();
        if let Some(playback) = self.playback.take_if(|p| p.is_finished()) {
            let end = playback.range().end;
            self.position = if end >= self.length { 0 } else { end };
        }
    }
}
