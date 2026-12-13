use std::collections::VecDeque;

const MAX_HISTORY_SECS: usize = 1800;
/// Initial allocation only. Runtime growth is bounded by sample-threshold eviction.
const LEVEL_HISTORY_CAPACITY_HINT: usize = MAX_HISTORY_SECS * 100;

pub const WAVEFORM_WINDOWS_SECS: &[u64] = &[10, 30, 60, 300, 1800];
const SHORTEST_WINDOW_SECS: u64 = 5;

const FLOOR_DB: f32 = -60.0;
const QUANTUM_DB: f32 = 0.25;

/// A linear peak as a byte: 0 is silence at or below `FLOOR_DB`, then
/// `QUANTUM_DB` steps up to about +3.5 dB.
fn quantize(peak: f32) -> u8 {
    if peak <= 0.0 {
        return 0;
    }
    let steps = (20.0 * peak.log10() - FLOOR_DB) / QUANTUM_DB;
    if steps < 0.5 {
        0
    } else {
        steps.round().min(255.0) as u8
    }
}

fn unquantize(byte: u8) -> f32 {
    if byte == 0 {
        return 0.0;
    }
    10f32.powf((FLOOR_DB + f32::from(byte) * QUANTUM_DB) / 20.0)
}

/// One moment of history, as a waveform reads it.
#[derive(Clone, Copy, Debug)]
pub struct LevelSample {
    /// Absolute audio-input sample at the moment the entry was captured.
    pub sample: u64,
    pub peak: f32,
    pub recorded: bool,
}

#[derive(Clone, Copy)]
struct Entry {
    sample: u64,
    recorded: bool,
}

/// Each input's recent peaks, kept as one byte each in `QUANTUM_DB`
/// steps, so half an hour of 64 inputs stays near 11 MB.
pub struct LevelHistory {
    entries: VecDeque<Entry>,
    channels: usize,
    /// `channels` bytes per entry in `entries`, in the same order.
    channel_peaks: VecDeque<u8>,
    window_secs: u64,
}

impl LevelHistory {
    pub(crate) fn new(channels: usize) -> Self {
        LevelHistory {
            entries: VecDeque::with_capacity(LEVEL_HISTORY_CAPACITY_HINT),
            channels,
            channel_peaks: VecDeque::with_capacity(LEVEL_HISTORY_CAPACITY_HINT * channels),
            window_secs: WAVEFORM_WINDOWS_SECS[0],
        }
    }

    /// Records each input's peak at `sample`.
    pub fn push(&mut self, sample: u64, recorded: bool, channel_peaks: &[f32]) {
        self.entries.push_back(Entry { sample, recorded });
        self.channel_peaks.extend(
            (0..self.channels).map(|c| quantize(channel_peaks.get(c).copied().unwrap_or(0.0))),
        );
    }

    pub fn evict_old(&mut self, current_sample: u64, sample_rate: u64) {
        let cutoff = current_sample.saturating_sub(MAX_HISTORY_SECS as u64 * sample_rate);
        while self.entries.front().is_some_and(|e| e.sample < cutoff) {
            self.entries.pop_front();
            self.channel_peaks.drain(..self.channels);
        }
    }

    /// One input's history from the last entry before `sample` on, so
    /// a view starting at `sample` knows what level it opens on.
    pub fn channel_samples_since(
        &self,
        channel: usize,
        sample: i64,
    ) -> impl Iterator<Item = LevelSample> + '_ {
        self.loudest_since([channel], sample)
    }

    /// The loudest of `channels` at each moment, from the last entry
    /// before `sample` on. Silent where `channels` is empty.
    pub fn loudest_since<'a>(
        &'a self,
        channels: impl AsRef<[usize]> + 'a,
        sample: i64,
    ) -> impl Iterator<Item = LevelSample> + 'a {
        let stride = self.channels;
        let from = if channels.as_ref().iter().all(|&c| c < stride) {
            self.index_before(sample)
        } else {
            self.entries.len()
        };
        self.entries.range(from..).enumerate().map(move |(i, e)| {
            let row = (from + i) * stride;
            let loudest = channels
                .as_ref()
                .iter()
                .map(|&c| self.channel_peaks[row + c])
                .max()
                .unwrap_or(0);
            LevelSample {
                sample: e.sample,
                peak: unquantize(loudest),
                recorded: e.recorded,
            }
        })
    }

    fn index_before(&self, sample: i64) -> usize {
        self.entries
            .partition_point(|e| (e.sample as i64) < sample)
            .saturating_sub(1)
    }

    /// Shows the last `secs`, if it's one of `WAVEFORM_WINDOWS_SECS`.
    /// Shows the last `secs`, kept between 5 seconds and as far back as
    /// the history goes.
    pub fn set_window(&mut self, secs: u64) {
        self.window_secs = secs.clamp(SHORTEST_WINDOW_SECS, MAX_HISTORY_SECS as u64);
    }

    pub fn window_secs(&self) -> u64 {
        self.window_secs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantizing_keeps_peaks_within_a_quarter_db() {
        for peak in [0.0011_f32, 0.01, 0.1, 0.5, 1.0, 1.4] {
            let db = 20.0 * peak.log10();
            let back = 20.0 * unquantize(quantize(peak)).log10();
            assert!(
                (db - back).abs() <= QUANTUM_DB / 2.0 + 1e-4,
                "{peak}: {db} vs {back}"
            );
        }
    }

    #[test]
    fn quantizing_silence_stays_silent() {
        assert_eq!(unquantize(quantize(0.0)), 0.0);
        assert_eq!(unquantize(quantize(0.000_01)), 0.0);
    }

    #[test]
    fn channel_samples_follow_each_input() {
        let mut history = LevelHistory::new(2);
        history.push(100, true, &[0.5, 0.1]);
        history.push(200, false, &[0.25, 0.5]);
        let second: Vec<_> = history.channel_samples_since(1, 0).collect();
        assert_eq!(second.len(), 2);
        assert_eq!(second[1].sample, 200);
        assert!(!second[1].recorded);
        assert!((second[1].peak - 0.5).abs() < 0.02);
    }

    #[test]
    fn evicting_drops_every_inputs_peaks_together() {
        let mut history = LevelHistory::new(2);
        history.push(0, true, &[0.5, 0.1]);
        history.push(48_000 * 1_801, true, &[0.25, 0.5]);
        history.evict_old(48_000 * 1_801, 48_000);
        let first: Vec<_> = history.channel_samples_since(0, 0).collect();
        assert_eq!(first.len(), 1);
        assert!((first[0].peak - 0.25).abs() < 0.01);
    }

    #[test]
    fn channel_samples_past_the_last_input_are_empty() {
        let mut history = LevelHistory::new(1);
        history.push(0, true, &[0.5]);
        assert_eq!(history.channel_samples_since(3, 0).count(), 0);
    }

    #[test]
    fn history_starts_one_entry_before_the_edge() {
        let mut history = LevelHistory::new(1);
        for sample in [100, 200, 300, 400] {
            history.push(sample, true, &[0.5]);
        }
        let from: Vec<u64> = history
            .channel_samples_since(0, 250)
            .map(|s| s.sample)
            .collect();
        assert_eq!(from, [200, 300, 400]);
    }

    #[test]
    fn loudest_since_takes_the_loudest_of_the_inputs_asked_for() {
        let mut history = LevelHistory::new(3);
        history.push(100, true, &[0.1, 0.5, 0.9]);
        let loudest = history.loudest_since([0, 1], 0).next().unwrap();
        assert!((loudest.peak - 0.5).abs() < 0.02);
    }

    #[test]
    fn loudest_since_no_inputs_is_silent() {
        let mut history = LevelHistory::new(2);
        history.push(100, true, &[0.5, 0.5]);
        assert_eq!(history.loudest_since([], 0).next().unwrap().peak, 0.0);
    }

    #[test]
    fn set_window_keeps_within_the_history() {
        let mut history = LevelHistory::new(1);
        history.set_window(42);
        assert_eq!(history.window_secs(), 42);
        history.set_window(1);
        assert_eq!(history.window_secs(), SHORTEST_WINDOW_SECS);
        history.set_window(100_000);
        assert_eq!(history.window_secs(), MAX_HISTORY_SECS as u64);
    }
}
