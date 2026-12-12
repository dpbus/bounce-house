use std::collections::VecDeque;

const MAX_HISTORY_SECS: usize = 1800;
/// Initial allocation only. Runtime growth is bounded by sample-threshold eviction.
const LEVEL_HISTORY_CAPACITY_HINT: usize = MAX_HISTORY_SECS * 100;

pub const WAVEFORM_WINDOWS_SECS: &[u64] = &[10, 30, 60, 300, 1800];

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

#[derive(Clone, Copy, Debug)]
pub struct LevelSample {
    /// Absolute audio-input sample at the moment the entry was captured.
    pub sample: u64,
    pub peak: f32,
    pub recorded: bool,
}

/// Each input's recent peaks alongside the armed inputs' combined
/// peak. Per-input peaks are kept as one byte each, in `QUANTUM_DB`
/// steps, so half an hour of 64 inputs stays near 11 MB.
pub struct LevelHistory {
    samples: VecDeque<LevelSample>,
    channels: usize,
    /// `channels` bytes per entry in `samples`, in the same order.
    channel_peaks: VecDeque<u8>,
    window_secs: u64,
}

impl LevelHistory {
    pub(crate) fn new(channels: usize) -> Self {
        LevelHistory {
            samples: VecDeque::with_capacity(LEVEL_HISTORY_CAPACITY_HINT),
            channels,
            channel_peaks: VecDeque::with_capacity(LEVEL_HISTORY_CAPACITY_HINT * channels),
            window_secs: WAVEFORM_WINDOWS_SECS[0],
        }
    }

    /// Records one observation: the armed inputs' combined `peak`, and
    /// each input's own peak from `channel_peaks`.
    pub fn push(&mut self, sample: u64, peak: f32, recorded: bool, channel_peaks: &[f32]) {
        self.samples.push_back(LevelSample {
            sample,
            peak,
            recorded,
        });
        self.channel_peaks.extend(
            (0..self.channels).map(|c| quantize(channel_peaks.get(c).copied().unwrap_or(0.0))),
        );
    }

    pub fn evict_old(&mut self, current_sample: u64, sample_rate: u64) {
        let cutoff = current_sample.saturating_sub(MAX_HISTORY_SECS as u64 * sample_rate);
        while self.samples.front().is_some_and(|e| e.sample < cutoff) {
            self.samples.pop_front();
            self.channel_peaks.drain(..self.channels);
        }
    }

    /// One input's history from the last entry before `sample` on, as
    /// `samples_since` gives the combined one.
    pub fn channel_samples_since(
        &self,
        channel: usize,
        sample: i64,
    ) -> impl Iterator<Item = LevelSample> + '_ {
        let channels = self.channels;
        let from = if channel < channels {
            self.index_before(sample)
        } else {
            self.samples.len()
        };
        self.samples
            .range(from..)
            .enumerate()
            .map(move |(i, s)| LevelSample {
                peak: unquantize(self.channel_peaks[(from + i) * channels + channel]),
                ..*s
            })
    }

    /// The combined history from the last entry before `sample` on, so
    /// a view starting at `sample` knows what level it opens on.
    pub fn samples_since(&self, sample: i64) -> impl Iterator<Item = LevelSample> + '_ {
        self.samples.range(self.index_before(sample)..).copied()
    }

    fn index_before(&self, sample: i64) -> usize {
        self.samples
            .partition_point(|s| (s.sample as i64) < sample)
            .saturating_sub(1)
    }

    /// Shows the last `secs`, if it's one of `WAVEFORM_WINDOWS_SECS`.
    pub fn set_window(&mut self, secs: u64) {
        if WAVEFORM_WINDOWS_SECS.contains(&secs) {
            self.window_secs = secs;
        }
    }

    pub fn cycle_window(&mut self) {
        let idx = WAVEFORM_WINDOWS_SECS
            .iter()
            .position(|&v| v == self.window_secs)
            .unwrap_or(0);
        self.window_secs = WAVEFORM_WINDOWS_SECS[(idx + 1) % WAVEFORM_WINDOWS_SECS.len()];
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
        history.push(100, 0.5, true, &[0.5, 0.1]);
        history.push(200, 0.5, false, &[0.25, 0.5]);
        let second: Vec<_> = history.channel_samples_since(1, 0).collect();
        assert_eq!(second.len(), 2);
        assert_eq!(second[1].sample, 200);
        assert!(!second[1].recorded);
        assert!((second[1].peak - 0.5).abs() < 0.02);
    }

    #[test]
    fn evicting_drops_every_inputs_peaks_together() {
        let mut history = LevelHistory::new(2);
        history.push(0, 0.5, true, &[0.5, 0.1]);
        history.push(48_000 * 1_801, 0.5, true, &[0.25, 0.5]);
        history.evict_old(48_000 * 1_801, 48_000);
        let first: Vec<_> = history.channel_samples_since(0, 0).collect();
        assert_eq!(first.len(), 1);
        assert!((first[0].peak - 0.25).abs() < 0.01);
    }

    #[test]
    fn channel_samples_past_the_last_input_are_empty() {
        let mut history = LevelHistory::new(1);
        history.push(0, 0.5, true, &[0.5]);
        assert_eq!(history.channel_samples_since(3, 0).count(), 0);
    }

    #[test]
    fn samples_since_start_one_entry_before_the_edge() {
        let mut history = LevelHistory::new(1);
        for sample in [100, 200, 300, 400] {
            history.push(sample, 0.5, true, &[0.5]);
        }
        let from: Vec<u64> = history.samples_since(250).map(|s| s.sample).collect();
        assert_eq!(from, [200, 300, 400]);
        let from: Vec<u64> = history
            .channel_samples_since(0, 250)
            .map(|s| s.sample)
            .collect();
        assert_eq!(from, [200, 300, 400]);
    }

    #[test]
    fn set_window_ignores_lengths_it_doesnt_offer() {
        let mut history = LevelHistory::new(1);
        history.set_window(300);
        assert_eq!(history.window_secs(), 300);
        history.set_window(42);
        assert_eq!(history.window_secs(), 300);
    }
}
