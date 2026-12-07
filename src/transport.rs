use std::ops::Range;

use crate::availability::Unavailable;
use crate::capture::Capture;
use crate::mixer::Mixer;
use crate::peak_map::PeakMap;
use crate::playback::Playback;
use crate::session::Session;

pub struct Transport {
    state: TransportState,
}

pub enum TransportState {
    Idle,
    Recording(Capture),
    Playing(Playback),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportMode {
    Idle,
    Recording,
    Paused,
    Playing,
}

impl Transport {
    pub fn new() -> Self {
        Transport {
            state: TransportState::Idle,
        }
    }

    pub fn is_idle(&self) -> bool {
        matches!(self.state, TransportState::Idle)
    }

    pub fn is_recording(&self) -> bool {
        matches!(self.state, TransportState::Recording(_))
    }

    pub fn is_playing(&self) -> bool {
        matches!(self.state, TransportState::Playing(_))
    }

    pub fn capture(&self) -> Option<&Capture> {
        match &self.state {
            TransportState::Recording(c) => Some(c),
            _ => None,
        }
    }

    pub fn capture_mut(&mut self) -> Option<&mut Capture> {
        match &mut self.state {
            TransportState::Recording(c) => Some(c),
            _ => None,
        }
    }

    pub fn playback(&self) -> Option<&Playback> {
        match &self.state {
            TransportState::Playing(p) => Some(p),
            _ => None,
        }
    }

    pub fn mode(&self) -> TransportMode {
        match &self.state {
            TransportState::Idle => TransportMode::Idle,
            TransportState::Recording(c) if c.is_paused() => TransportMode::Paused,
            TransportState::Recording(_) => TransportMode::Recording,
            TransportState::Playing(_) => TransportMode::Playing,
        }
    }

    pub fn rel_sample_position(&self) -> Option<u64> {
        self.capture().map(|c| c.rel_sample_position())
    }

    pub fn relative_to_absolute(&self, rel: u64) -> Option<u64> {
        self.capture().map(|c| c.absolute(rel))
    }

    pub fn start_recording(
        &mut self,
        session: &mut Session,
        mixer: &Mixer,
    ) -> Result<(), Unavailable> {
        self.ensure_idle()?;
        let armed: Vec<_> = mixer.armed_channels().cloned().collect();
        let capture = Capture::start(&mixer.input_device, session, &armed)?;
        self.state = TransportState::Recording(capture);
        Ok(())
    }

    /// Returns the recording's peak map, or `None` if nothing was
    /// recording or the disk writer failed.
    pub fn stop_recording(&mut self, session: &mut Session) -> Option<PeakMap> {
        self.take_capture()?.stop(session)
    }

    pub fn pause(&mut self) {
        if let Some(capture) = self.capture_mut() {
            capture.pause();
        }
    }

    pub fn resume(&mut self) {
        if let Some(capture) = self.capture_mut() {
            capture.resume();
        }
    }

    /// Plays `range` of the recording, in recording-relative samples.
    pub fn start_playback(
        &mut self,
        session: &Session,
        mixer: &Mixer,
        range: Range<u64>,
    ) -> Result<(), Unavailable> {
        self.ensure_idle()?;
        if !session.has_recording() {
            return Err(Unavailable::NothingRecorded);
        }
        let Some(output_device) = &mixer.output_device else {
            return Err(Unavailable::NoOutputDevice);
        };
        self.state = TransportState::Playing(Playback::start(output_device, session, range));
        Ok(())
    }

    fn ensure_idle(&self) -> Result<(), Unavailable> {
        match self.mode() {
            TransportMode::Idle => Ok(()),
            TransportMode::Playing => Err(Unavailable::NotWhilePlaying),
            TransportMode::Recording | TransportMode::Paused => Err(Unavailable::NotWhileRecording),
        }
    }

    pub fn stop_playback(&mut self) {
        if matches!(self.state, TransportState::Playing(_)) {
            self.state = TransportState::Idle;
        }
    }

    fn take_capture(&mut self) -> Option<Capture> {
        match std::mem::replace(&mut self.state, TransportState::Idle) {
            TransportState::Recording(c) => Some(c),
            other => {
                self.state = other;
                None
            }
        }
    }
}
