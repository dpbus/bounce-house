use std::ops::Range;

use ratatui::prelude::*;
use ratatui::symbols::Marker;
use ratatui::widgets::canvas::{Canvas, Line as CanvasLine};
use ratatui::widgets::{Block, Borders, Paragraph};

use bounce_core::app::App;
use bounce_core::live_waveform::{Amp, MarkerColumn};
use bounce_core::mode::Mode;
use bounce_core::peak_map::{PeakMap, ScanStatus};
use bounce_core::player::Player;
use bounce_core::recorder::Recorder;

use crate::ui::widgets::{
    BAND_GREEN, BAND_GREEN_DIM, BAND_RED, BAND_RED_DIM, BAND_YELLOW, BAND_YELLOW_DIM,
    band_thresholds, dim_status, hmmss, key_hint, linear_to_db_fraction, take_color,
};

pub fn draw(frame: &mut Frame, area: Rect, app: &App) {
    match app.deck().map(|d| &d.mode) {
        Some(Mode::Review(player)) => draw_review(frame, area, app, player),
        Some(Mode::Live(recorder)) => draw_live(frame, area, app, recorder),
        None => {}
    }
}

/// The last few seconds to minutes of input, scrolling, for recording
/// and level-checking.
fn draw_live(frame: &mut Frame, area: Rect, app: &App, recorder: &Recorder) {
    let label = match recorder.level_history.window_secs() {
        s if s < 60 => format!("{}s", s),
        s if s < 3600 => format!("{} min", s / 60),
        s => format!("{} hr", s / 3600),
    };
    let hint = Line::from(vec![
        Span::styled("[W]", Style::default().fg(Color::Cyan)),
        Span::raw(" cycle "),
    ])
    .right_aligned();
    let block = panel_block(format!(" Waveform — {} window ", label)).title(hint);
    let Some(rows) = PanelRows::new(frame, area, block) else {
        return;
    };

    let Some(wave) = app.live_waveform(rows.canvas_cols()) else {
        return;
    };
    draw_amps(frame, rows.canvas, wave.amps);
    draw_markers(frame, &rows, &wave.markers);
}

/// The whole finished recording squeezed into the panel, start to end.
fn draw_review(frame: &mut Frame, area: Rect, app: &App, player: &Player) {
    let peaks = &player.peaks;
    let playing = player.is_playing();
    // At rest at the start there's nothing to show.
    let playhead = Some(player.playhead()).filter(|&at| playing || at > 0);
    let Some(session) = app.session() else {
        return;
    };
    let peak_map = peaks.peak_map();
    let end_sample = session
        .end_sample()
        .unwrap_or_else(|| peak_map.covered_samples())
        .max(1);
    let secs = session.timeline().secs_at(end_sample);
    let mut title = review_title(peaks.status(), secs, peak_map, end_sample);
    if let Some(at) = playhead {
        let glyph = if playing { "▶" } else { "⏸" };
        title = format!(
            "{title}· {glyph} {} ",
            hmmss(session.timeline().secs_at(at))
        );
    }
    let mut hint = Vec::new();
    hint.extend(key_hint("←→", "seek  ", Color::Cyan));
    hint.extend(key_hint("↑↓", "skip ", Color::Cyan));
    let block = panel_block(title).title(Line::from(hint).right_aligned());
    let Some(rows) = PanelRows::new(frame, area, block) else {
        return;
    };

    if peaks.status() == ScanStatus::Failed {
        frame.render_widget(
            Paragraph::new(dim_status("Waveform unavailable: a track couldn't be read")).centered(),
            rows.canvas,
        );
        return;
    }

    let layout = ReviewLayout::new(end_sample, rows.canvas_cols());
    let amps = layout
        .columns()
        .map(|samples| peak_map.peak_between(samples).map(|amp| (amp, true)))
        .collect();
    let timeline = session.timeline();
    let markers: Vec<MarkerColumn> = timeline
        .markers()
        .iter()
        .map(|m| MarkerColumn {
            col: layout.column(m.sample),
            color: timeline.marker_color_index(m.sample),
        })
        .collect();
    draw_amps(frame, rows.canvas, amps);
    draw_markers(frame, &rows, &markers);
    if let Some(at) = playhead {
        draw_playhead(frame, &rows, layout.column(at), playing);
    }
}

/// Brighter while playing; dimmer where play will resume.
fn draw_playhead(frame: &mut Frame, rows: &PanelRows, col: usize, playing: bool) {
    let inner = rows.inner;
    let term_col = inner.x + (col / 2) as u16;
    if term_col >= inner.right() {
        return;
    }
    let glyph = if col.is_multiple_of(2) { "▌" } else { "▐" };
    let shade = if playing { 160 } else { 100 };
    let style = Style::default().fg(Color::Rgb(shade, shade, shade));
    let buf = frame.buffer_mut();
    for y in inner.top()..inner.bottom() {
        buf.set_string(term_col, y, glyph, style);
    }
}

fn review_title(status: ScanStatus, secs: u64, peak_map: &PeakMap, end_sample: u64) -> String {
    match status {
        ScanStatus::Scanning => {
            let percent = (peak_map.covered_samples() * 100 / end_sample).min(99);
            format!(
                " Whole recording — {} · building waveform {percent}% ",
                hmmss(secs)
            )
        }
        ScanStatus::Done | ScanStatus::Failed => {
            format!(" Whole recording — {} ", hmmss(secs))
        }
    }
}

fn panel_block(title: String) -> Block<'static> {
    Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::DarkGray))
}

/// The panel's inside: marker glyph rows above and below the canvas.
struct PanelRows {
    inner: Rect,
    canvas: Rect,
}

impl PanelRows {
    /// Draws `block` and splits its inside, or `None` if it's too small
    /// to draw a waveform in.
    fn new(frame: &mut Frame, area: Rect, block: Block) -> Option<Self> {
        let inner = block.inner(area);
        frame.render_widget(block, area);
        if inner.width == 0 || inner.height < 4 {
            return None;
        }
        let canvas = Rect::new(inner.x, inner.y + 1, inner.width, inner.height - 2);
        Some(Self { inner, canvas })
    }

    /// Braille's 2 dot columns per cell give 2x horizontal resolution.
    fn canvas_cols(&self) -> usize {
        self.canvas.width as usize * 2
    }
}

fn draw_amps(frame: &mut Frame, area: Rect, amps: Vec<Amp>) {
    let cols = area.width as usize * 2;
    let height = area.height as usize;
    let (warn, clip) = band_thresholds();
    let (warn, clip) = (warn as f64, clip as f64);
    // 1 braille pixel of vertical extent so the centerline stays visible
    // through silent recorded moments.
    let min_y = 1.0 / (height as f64 * 4.0);

    let canvas = Canvas::default()
        .marker(Marker::Braille)
        .x_bounds([0.0, cols as f64])
        .y_bounds([-1.0, 1.0])
        .paint(move |ctx| {
            for (col, opt) in amps.iter().enumerate() {
                let Some((amp, recorded)) = opt else { continue };
                let half = (linear_to_db_fraction(*amp) as f64).max(min_y);
                let (green, yellow, red) = if *recorded {
                    (BAND_GREEN, BAND_YELLOW, BAND_RED)
                } else {
                    (BAND_GREEN_DIM, BAND_YELLOW_DIM, BAND_RED_DIM)
                };
                let x = col as f64;

                let g_top = half.min(warn);
                ctx.draw(&CanvasLine {
                    x1: x,
                    y1: -g_top,
                    x2: x,
                    y2: g_top,
                    color: green,
                });
                if half > warn {
                    let y_top = half.min(clip);
                    ctx.draw(&CanvasLine {
                        x1: x,
                        y1: warn,
                        x2: x,
                        y2: y_top,
                        color: yellow,
                    });
                    ctx.draw(&CanvasLine {
                        x1: x,
                        y1: -y_top,
                        x2: x,
                        y2: -warn,
                        color: yellow,
                    });
                }
                if half > clip {
                    ctx.draw(&CanvasLine {
                        x1: x,
                        y1: clip,
                        x2: x,
                        y2: half,
                        color: red,
                    });
                    ctx.draw(&CanvasLine {
                        x1: x,
                        y1: -half,
                        x2: x,
                        y2: -clip,
                        color: red,
                    });
                }
            }
        });
    frame.render_widget(canvas, area);
}

/// Draws marker glyphs in the rows above and below the canvas. Markers
/// within one column of each other collapse into one: take-bound ones
/// win, then the latest.
fn draw_markers(frame: &mut Frame, rows: &PanelRows, markers: &[MarkerColumn]) {
    let mut kept: Vec<MarkerColumn> = Vec::new();
    let consider = |kept: &mut Vec<MarkerColumn>, m: MarkerColumn| {
        if !kept.iter().any(|k| k.col.abs_diff(m.col) <= 1) {
            kept.push(m);
        }
    };
    for &m in markers.iter().rev() {
        if m.color.is_some() {
            consider(&mut kept, m);
        }
    }
    for &m in markers.iter().rev() {
        if m.color.is_none() {
            consider(&mut kept, m);
        }
    }

    let inner = rows.inner;
    let buf = frame.buffer_mut();
    for &MarkerColumn { col, color } in &kept {
        let term_col = inner.x + (col / 2) as u16;
        if term_col >= inner.right() {
            continue;
        }
        let glyph = if col % 2 == 0 { "▌" } else { "▐" };
        let color = color.map_or(Color::DarkGray, |i| take_color(usize::from(i)));
        let style = Style::default().fg(color);
        buf.set_string(term_col, inner.y, glyph, style);
        buf.set_string(term_col, inner.bottom() - 1, glyph, style);
    }
}

/// Spreads a whole recording, in recording-relative samples, evenly
/// across the canvas columns.
struct ReviewLayout {
    cols: usize,
    samples_per_col: u64,
}

impl ReviewLayout {
    fn new(end_sample: u64, cols: usize) -> Self {
        Self {
            cols,
            samples_per_col: end_sample.div_ceil(cols.max(1) as u64).max(1),
        }
    }

    /// The samples each column covers, left to right.
    fn columns(&self) -> impl Iterator<Item = Range<u64>> + '_ {
        (0..self.cols as u64).map(|c| c * self.samples_per_col..(c + 1) * self.samples_per_col)
    }

    fn column(&self, sample: u64) -> usize {
        ((sample / self.samples_per_col) as usize).min(self.cols.saturating_sub(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_layout_spreads_the_recording_across_all_columns() {
        let layout = ReviewLayout::new(1_000, 10);
        let columns: Vec<_> = layout.columns().collect();
        assert_eq!(columns.len(), 10);
        assert_eq!(columns[0], 0..100);
        assert_eq!(columns[9], 900..1_000);
    }

    #[test]
    fn review_layout_places_markers_by_frame() {
        let layout = ReviewLayout::new(1_000, 10);
        assert_eq!(layout.column(0), 0);
        assert_eq!(layout.column(450), 4);
        assert_eq!(layout.column(1_000), 9, "the end lands in the last column");
    }

    #[test]
    fn review_layout_covers_the_end_when_it_doesnt_divide_evenly() {
        let layout = ReviewLayout::new(1_005, 10);
        assert!(layout.columns().last().unwrap().end >= 1_005);
    }

    #[test]
    fn review_title_shows_progress_only_while_scanning() {
        let mut builder =
            bounce_core::peak_map::PeakMapBuilder::new(bounce_core::units::SampleRate(100));
        for _ in 0..50 {
            builder.push(0.5);
        }
        let half_done = builder.peak_map();
        let scanning = review_title(ScanStatus::Scanning, 3725, half_done, 100);
        assert_eq!(
            scanning,
            " Whole recording — 1:02:05 · building waveform 50% "
        );
        let done = review_title(ScanStatus::Done, 3725, half_done, 100);
        assert_eq!(done, " Whole recording — 1:02:05 ");
    }
}
