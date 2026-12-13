use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::audio::{ChannelOutput, ConsumerControl, DiskWriter, Durable, InputDevice};
use crate::peak_map::SessionPeaks;

pub struct Capture {
    start_sample: u64,
    /// Where on the input clock it last started or resumed.
    running_since: u64,
    audio_input_position: Arc<AtomicU64>,
    consumer_control: ConsumerControl,
    writer: DiskWriter,
    total_paused_samples: u64,
    pause_start_sample: Option<u64>,
}

/// What a stopped capture leaves behind.
pub struct Recorded {
    /// Where the recording ended, in recording samples.
    pub end_sample: u64,
    /// `None` if the disk writer died.
    pub peaks: Option<SessionPeaks>,
}

impl Capture {
    /// Starts writing each output's channel of `input_device` to its
    /// file.
    pub fn start(input_device: &InputDevice, outputs: Vec<ChannelOutput>) -> Self {
        for output in &outputs {
            if let Some(parent) = output.path.parent() {
                fs::create_dir_all(parent).expect("Failed to create tracks dir");
            }
        }

        let start_sample = input_device.sample_position();
        let audio_input_position = input_device.sample_position_atomic();
        let (consumer, consumer_control) = input_device.attach_consumer();
        let writer = DiskWriter::start(
            consumer,
            input_device.sample_rate(),
            input_device.channel_count(),
            outputs,
        );

        Self {
            start_sample,
            running_since: start_sample,
            audio_input_position,
            consumer_control,
            writer,
            total_paused_samples: 0,
            pause_start_sample: None,
        }
    }

    /// Ends the recording once every sample is on disk.
    pub fn stop(self) -> Recorded {
        let end_sample = self.rel_sample_position();
        self.consumer_control.detach();
        Recorded {
            end_sample,
            peaks: self.writer.finish(),
        }
    }

    pub fn pause(&mut self) -> bool {
        if self.is_paused() {
            return false;
        }
        self.pause_start_sample = Some(self.audio_input_position.load(Ordering::Relaxed));
        self.consumer_control.pause();
        true
    }

    pub fn resume(&mut self) -> bool {
        let Some(started) = self.pause_start_sample.take() else {
            return false;
        };
        let now = self.audio_input_position.load(Ordering::Relaxed);
        self.total_paused_samples += now.saturating_sub(started);
        self.running_since = now;
        self.consumer_control.resume();
        true
    }

    pub fn is_paused(&self) -> bool {
        self.pause_start_sample.is_some()
    }

    /// Whether audio heard at `sample` on the input clock went into the
    /// recording, for levels that arrive a moment after they were heard.
    pub fn records(&self, sample: u64) -> bool {
        records(sample, self.running_since, self.pause_start_sample)
    }

    pub fn rel_sample_position(&self) -> u64 {
        rel_sample_position(
            self.audio_input_position.load(Ordering::Relaxed),
            self.start_sample,
            self.total_paused_samples,
            self.pause_start_sample,
        )
    }

    pub fn absolute(&self, rel: u64) -> u64 {
        self.start_sample + rel
    }

    pub fn durable(&self) -> Durable {
        self.writer.durable()
    }
}

fn records(sample: u64, running_since: u64, pause_start_sample: Option<u64>) -> bool {
    sample >= running_since && pause_start_sample.is_none_or(|paused| sample < paused)
}

fn rel_sample_position(
    audio_input_position: u64,
    start_sample: u64,
    total_paused_samples: u64,
    pause_start_sample: Option<u64>,
) -> u64 {
    let position = pause_start_sample.unwrap_or(audio_input_position);
    position
        .saturating_sub(start_sample)
        .saturating_sub(total_paused_samples)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rel_sample_position_no_pause() {
        assert_eq!(rel_sample_position(5000, 1000, 0, None), 4000);
    }

    #[test]
    fn rel_sample_position_freezes_during_pause() {
        // Paused at audio-input sample 4000; input kept ticking to 7000.
        // Recorded time should still read 3000 (= 4000 - 1000), no drift.
        assert_eq!(rel_sample_position(7000, 1000, 0, Some(4000)), 3000);
    }

    #[test]
    fn rel_sample_position_subtracts_accumulated_pauses_after_resume() {
        // 3000 samples of past pause, now running, input at 8000.
        assert_eq!(rel_sample_position(8000, 1000, 3000, None), 4000);
    }

    #[test]
    fn rel_sample_position_subtracts_both_accumulated_and_active_pause() {
        // 3000 samples of past pause + paused again at input 9000.
        // Input drifts to 10000; rel time freezes at 9000 - 1000 - 3000.
        assert_eq!(rel_sample_position(10000, 1000, 3000, Some(9000)), 5000);
    }

    #[test]
    fn records_only_while_running() {
        assert!(!records(999, 1000, None));
        assert!(records(1000, 1000, None));
        assert!(records(3999, 1000, Some(4000)));
        assert!(!records(4000, 1000, Some(4000)));
    }

    #[test]
    fn rel_sample_position_saturates_when_input_before_start() {
        // Defensive — shouldn't happen, but mustn't wrap around.
        assert_eq!(rel_sample_position(500, 1000, 0, None), 0);
    }
}
