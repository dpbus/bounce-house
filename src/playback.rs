use std::ops::Range;

use crate::audio::{LevelObservation, OutputDevice, ProducerControl, TrackReader};
use crate::meters::Meters;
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

    /// Feeds `meters` the levels the listener has heard so far, leaving
    /// the ones still on their way to the speaker.
    pub fn meter(&mut self, meters: &mut Meters) {
        let position = self.position();
        feed_heard(self.reader.levels(), position, meters);
    }

    pub fn is_finished(&self) -> bool {
        self.reader.is_finished()
    }
}

fn feed_heard(levels: &mut rtrb::Consumer<LevelObservation>, position: u64, meters: &mut Meters) {
    while levels.peek().is_ok_and(|obs| obs.sample <= position) {
        if let Ok(obs) = levels.pop() {
            meters.observe(&obs);
        }
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        if let Some(control) = self.control.take() {
            control.detach();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(sample: u64, peak: f32) -> LevelObservation {
        LevelObservation::fixture(sample, &[peak])
    }

    #[test]
    fn meters_wait_for_the_speaker() {
        let (mut producer, mut consumer) = rtrb::RingBuffer::new(8);
        producer.push(at(512, 0.3)).unwrap();
        producer.push(at(1024, 0.9)).unwrap();
        let mut meters = Meters::new(1);

        feed_heard(&mut consumer, 600, &mut meters);
        meters.decay();
        assert_eq!(meters.display_levels()[0], 0.3);

        feed_heard(&mut consumer, 1024, &mut meters);
        meters.decay();
        assert_eq!(meters.display_levels()[0], 0.9);
        assert!(consumer.is_empty());
    }
}
