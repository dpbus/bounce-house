use std::ops::Range;

use crate::audio::{OutputDevice, ProducerControl, TrackReader};
use crate::session::Session;

pub struct Playback {
    reader: TrackReader,
    control: Option<ProducerControl>,
    range: Range<u64>,
}

impl Playback {
    pub fn start(output_device: &OutputDevice, session: &Session, range: Range<u64>) -> Self {
        let (producer, control) = output_device.attach_producer();
        let reader = TrackReader::start(
            producer,
            output_device.channel_count(),
            session.recording_track_paths(),
            range.clone(),
        );
        Playback {
            reader,
            control: Some(control),
            range,
        }
    }

    pub fn range(&self) -> &Range<u64> {
        &self.range
    }

    /// Where the listener is, in recording-relative samples.
    pub fn position(&self) -> u64 {
        (self.range.start + self.reader.played_frames()).min(self.range.end)
    }

    pub fn is_finished(&self) -> bool {
        self.reader.is_finished()
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        if let Some(control) = self.control.take() {
            control.detach();
        }
    }
}
