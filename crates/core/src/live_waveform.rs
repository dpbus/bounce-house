use uuid::Uuid;

use crate::app::App;
use crate::level_history::LevelSample;
use crate::mode::Mode;
use crate::recorder::Recorder;

/// One column's loudness, and whether it was recorded audio.
pub type Amp = Option<(f32, bool)>;

/// Where a marker lands among the columns, and the color index of the
/// take it bounds, if any.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarkerColumn {
    pub col: usize,
    pub color: Option<u8>,
}

/// The last `window_secs` of the loudest armed input, squeezed into
/// columns, scrolling.
pub struct LiveWaveform {
    pub window_secs: u64,
    pub amps: Vec<Amp>,
    pub markers: Vec<MarkerColumn>,
}

/// The last `window_secs` of every input, one row of columns each, in
/// the scene's order, with the takes that fall in that stretch.
pub struct LiveTracks {
    pub window_secs: u64,
    /// How far into the newest column `now` is, from 0 to 1, to scroll
    /// by less than a column.
    pub phase: f32,
    pub channels: Vec<Vec<Amp>>,
    pub markers: Vec<MarkerColumn>,
    pub takes: Vec<TakeSpan>,
}

/// The columns a take covers, clipped to the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TakeSpan {
    pub take: Uuid,
    pub start_col: usize,
    pub end_col: usize,
}

impl App {
    /// The live waveform `cols` wide, or `None` outside live mode.
    pub fn live_waveform(&self, cols: usize) -> Option<LiveWaveform> {
        let (recorder, layout) = self.live_layout(cols, None)?;
        let history = &recorder.level_history;
        let armed: Vec<usize> = recorder
            .scene
            .channels()
            .iter()
            .filter(|c| c.armed)
            .map(|c| usize::from(c.index))
            .collect();
        let loudest = history.loudest_since(armed, layout.leftmost_sample);
        Some(LiveWaveform {
            window_secs: history.window_secs(),
            amps: waveform_amps(loudest, &layout),
            markers: self.live_markers(&layout),
        })
    }

    /// Every input's live waveform `cols` wide, ending at `now` on the
    /// input clock, or `None` outside live mode.
    pub fn live_tracks(&self, cols: usize, now: u64) -> Option<LiveTracks> {
        let (recorder, layout) = self.live_layout(cols, Some(now))?;
        let history = &recorder.level_history;
        let channels = recorder
            .scene
            .channels()
            .iter()
            .map(|c| {
                let samples =
                    history.channel_samples_since(usize::from(c.index), layout.leftmost_sample);
                waveform_amps(samples, &layout)
            })
            .collect();
        let takes = self
            .session()
            .map(|session| {
                session
                    .timeline()
                    .takes()
                    .iter()
                    .filter_map(|t| {
                        let end = self.relative_to_absolute(t.end_sample)?;
                        let end_col = layout.sample_to_column(end)?;
                        let start = self.relative_to_absolute(t.start_sample)?;
                        Some(TakeSpan {
                            take: t.id,
                            start_col: layout.sample_to_column(start).unwrap_or(0),
                            end_col,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(LiveTracks {
            window_secs: history.window_secs(),
            phase: layout.phase,
            channels,
            markers: self.live_markers(&layout),
            takes,
        })
    }

    fn live_layout(&self, cols: usize, now: Option<u64>) -> Option<(&Recorder, WaveformLayout)> {
        let Some(Mode::Live(recorder)) = self.deck().map(|d| &d.mode) else {
            return None;
        };
        if cols == 0 {
            return None;
        }
        let layout = WaveformLayout::new(
            recorder.level_history.window_secs(),
            cols,
            recorder.input_device.sample_rate().0 as u64,
            now.unwrap_or_else(|| recorder.input_device.sample_position()),
        );
        Some((recorder, layout))
    }

    fn live_markers(&self, layout: &WaveformLayout) -> Vec<MarkerColumn> {
        let Some(session) = self.session() else {
            return Vec::new();
        };
        let timeline = session.timeline();
        timeline
            .markers()
            .iter()
            .filter_map(|m| {
                let col = layout.sample_to_column(self.relative_to_absolute(m.sample)?)?;
                let color = timeline.marker_color_index(m.sample);
                Some(MarkerColumn { col, color })
            })
            .collect()
    }
}

/// Maps input-clock samples onto canvas columns. Leftmost is snapped
/// to a bucket grid so historical buckets stay aligned across frames; the
/// rightmost bucket contains `current_sample`, so live observations land
/// there immediately. The whole grid jump-shifts one column when
/// `current_sample` crosses to the next bucket boundary.
struct WaveformLayout {
    cols: usize,
    /// Signed because in the early phase the visible window's left edge
    /// is "before recording started" — a region with no audio data.
    leftmost_sample: i64,
    samples_per_col: u64,
    phase: f32,
}

impl WaveformLayout {
    fn new(window_secs: u64, cols: usize, sample_rate: u64, current_sample: u64) -> Self {
        let visible_samples = window_secs.saturating_mul(sample_rate);
        let samples_per_col = (visible_samples / cols as u64).max(1);
        let current_bucket_start = (current_sample / samples_per_col) * samples_per_col;
        let leftmost_sample =
            current_bucket_start as i64 - (samples_per_col * (cols as u64 - 1)) as i64;
        Self {
            cols,
            leftmost_sample,
            samples_per_col,
            phase: (current_sample - current_bucket_start) as f32 / samples_per_col as f32,
        }
    }

    fn sample_to_column(&self, sample: u64) -> Option<usize> {
        let sample = sample as i64;
        if sample < self.leftmost_sample {
            return None;
        }
        let col = ((sample - self.leftmost_sample) as u64 / self.samples_per_col) as usize;
        // The right edge sample (= current_sample) computes to col == cols
        // due to integer division; clamp so the latest tick lands in the
        // rightmost column rather than getting skipped.
        Some(col.min(self.cols - 1))
    }
}

/// `(amp, was_recording)` per pixel column. Empty buckets between filled
/// ones forward-fill from the previous value: each entry represents the
/// span from its capture moment to the next entry's, so missing buckets
/// inherit continuity rather than rendering as gaps.
fn waveform_amps(
    history: impl IntoIterator<Item = LevelSample>,
    layout: &WaveformLayout,
) -> Vec<Amp> {
    let mut buckets: Vec<Amp> = vec![None; layout.cols];
    let mut last_off_left: Amp = None;

    for entry in history {
        match layout.sample_to_column(entry.sample) {
            Some(col) => {
                let (amp, recorded) = buckets[col].unwrap_or((0.0, false));
                buckets[col] = Some((amp.max(entry.peak), recorded || entry.recorded));
            }
            None if (entry.sample as i64) < layout.leftmost_sample => {
                last_off_left = Some((entry.peak, entry.recorded));
            }
            None => {}
        }
    }

    // Stop the fill at the rightmost in-window entry so we don't leak
    // the last observation across columns that represent the "future"
    // beyond what's been captured yet.
    let Some(last_filled) = buckets.iter().rposition(|b| b.is_some()) else {
        return buckets;
    };
    let mut prev = last_off_left;
    for bucket in &mut buckets[..=last_filled] {
        match bucket {
            Some(v) => prev = Some(*v),
            None => *bucket = prev,
        }
    }
    buckets
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;

    fn layout_at(window_secs: u64, cols: usize, current_sample: u64) -> WaveformLayout {
        WaveformLayout::new(window_secs, cols, 48_000, current_sample)
    }

    #[test]
    fn current_sample_lands_in_rightmost_column() {
        let layout = layout_at(10, 100, 480_000); // exactly 10s in
        assert_eq!(layout.sample_to_column(480_000), Some(99));
    }

    #[test]
    fn phase_is_how_far_into_the_newest_column_now_is() {
        // 4_800 samples a column; 1_200 into the bucket starting 480_000.
        assert_eq!(layout_at(10, 100, 480_000).phase, 0.0);
        assert_eq!(layout_at(10, 100, 481_200).phase, 0.25);
    }

    #[test]
    fn samples_before_window_return_none() {
        let layout = layout_at(10, 100, 1_000_000);
        // Anything before the leftmost is off-screen.
        assert_eq!(layout.sample_to_column(0), None);
    }

    #[test]
    fn leftmost_sample_is_one_window_back_from_current_bucket() {
        let layout = layout_at(10, 100, 480_000);
        // 10s × 48000 = 480_000 visible samples; samples_per_col = 4_800.
        // Current bucket starts at 480_000 (already aligned), leftmost at
        // 480_000 - 4_800 * 99 = 480_000 - 475_200 = 4_800.
        assert_eq!(layout.leftmost_sample, 4_800);
        assert_eq!(layout.samples_per_col, 4_800);
    }

    #[test]
    fn early_recording_has_negative_leftmost_sample() {
        // Only 5 samples in but 10s window → most of the window is "before
        // recording started." leftmost_sample should be negative.
        let layout = layout_at(10, 100, 5);
        assert!(layout.leftmost_sample < 0);
    }

    #[test]
    fn sample_to_column_distributes_across_columns() {
        let layout = layout_at(10, 100, 480_000);
        // Sample 240_000 (5s in, midpoint of window) → roughly col 50.
        let col = layout.sample_to_column(240_000).unwrap();
        assert!((49..=51).contains(&col), "expected ~50, got {col}");
    }

    #[test]
    fn sample_at_leftmost_lands_in_column_zero() {
        let layout = layout_at(10, 100, 480_000);
        let leftmost = layout.leftmost_sample as u64;
        assert_eq!(layout.sample_to_column(leftmost), Some(0));
    }

    #[test]
    fn samples_per_col_floors_at_one() {
        // Tiny window relative to many cols — samples_per_col would be 0
        // without the .max(1) guard. The math should still produce a
        // valid layout instead of dividing by zero.
        let layout = WaveformLayout::new(1, 100_000, 48_000, 0);
        assert_eq!(layout.samples_per_col, 1);
    }

    fn history(entries: &[(u64, f32)]) -> VecDeque<LevelSample> {
        entries
            .iter()
            .map(|&(sample, peak)| LevelSample {
                sample,
                peak,
                recorded: true,
            })
            .collect()
    }

    #[test]
    fn waveform_amps_fills_gaps_from_the_entry_before() {
        let layout = layout_at(10, 100, 480_000);
        let amps = waveform_amps(history(&[(240_000, 0.5), (249_600, 0.25)]), &layout);
        let col = layout.sample_to_column(240_000).unwrap();
        assert_eq!(amps[col], Some((0.5, true)));
        assert_eq!(amps[col + 1], Some((0.5, true)), "the gap carries 0.5 on");
        assert_eq!(amps[col + 2], Some((0.25, true)));
    }

    #[test]
    fn waveform_amps_leaves_columns_past_the_latest_entry_empty() {
        let layout = layout_at(10, 100, 480_000);
        let amps = waveform_amps(history(&[(240_000, 0.5)]), &layout);
        let col = layout.sample_to_column(240_000).unwrap();
        assert!(amps[col + 1..].iter().all(Option::is_none));
    }
}
