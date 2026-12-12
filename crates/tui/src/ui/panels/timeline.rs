use std::collections::HashMap;

use ratatui::prelude::*;
use ratatui::widgets::Paragraph;

use bounce_core::app::App;
use bounce_core::mode::TransportMode;
use bounce_core::timeline::{Take, Timeline};

use crate::ui::view::View;
use crate::ui::widgets::{
    bounce_status_span, dim_status, hmmss, panel, take_color, truncate_with_ellipsis,
};

/// Until the recording grows past this duration, the panel maps this
/// many seconds across its full height. After, the scale stretches so
/// the entire recording always fits on one screen.
const MIN_TIMELINE_SECS: u64 = 30;
/// Fixed character column for take names so durations align.
const NAME_WIDTH: usize = 14;
/// How far left of the rows the playhead's glyph sits, in the panel's
/// padding.
const GUTTER: u16 = 2;
/// The playhead's shades, matching the one on the waveform.
const PLAYING: Color = Color::Rgb(160, 160, 160);
const PAUSED: Color = Color::Rgb(100, 100, 100);

#[derive(Clone, Copy)]
enum TimelineEvent {
    Take { index: usize },
    MarkerCluster { marker_count: usize },
}

#[derive(Clone, Copy)]
struct PlacedEvent {
    row: usize,
    anchor_sample: u64,
    event: TimelineEvent,
}

/// Maps recording-relative seconds to row indices. "Now" is pinned at
/// the bottom row; older content stacks upward. Until the recording
/// grows past `MIN_TIMELINE_SECS` the rows above stay empty; after, the
/// scale stretches so the full recording fits in `panel_rows`.
struct TimelineLayout {
    now_sec: u64,
    max_secs: u64,
    panel_rows: usize,
    now_row: usize,
}

impl TimelineLayout {
    fn new(now_sec: u64, panel_rows: usize) -> Self {
        let max_secs = now_sec.max(MIN_TIMELINE_SECS);
        let now_row = panel_rows.saturating_sub(1);
        Self {
            now_sec,
            max_secs,
            panel_rows,
            now_row,
        }
    }

    fn row_for_sec(&self, secs: u64) -> usize {
        let secs_ago = self.now_sec.saturating_sub(secs);
        let rows_back =
            (secs_ago.saturating_mul(self.panel_rows as u64) / self.max_secs.max(1)) as usize;
        self.now_row.saturating_sub(rows_back)
    }
}

pub fn draw(frame: &mut Frame, area: Rect, app: &App, view: &View) {
    let inner = panel(frame, area, "Timeline", None, None);

    let Some(session) = app.session() else {
        return;
    };
    if !session.has_recording() {
        frame.render_widget(Paragraph::new(dim_status("No recording")), inner);
        return;
    }

    let panel_rows = inner.height as usize;
    if panel_rows == 0 {
        return;
    }

    let timeline = session.timeline();
    let is_recording = matches!(
        app.transport(),
        TransportMode::Recording | TransportMode::Paused
    );
    let layout = TimelineLayout::new(
        app.recording_duration_millis().unwrap_or(0) / 1000,
        panel_rows,
    );

    // In review: where the playhead is, whether it's moving, and where
    // the part it's in starts.
    let review = app.player().map(|player| {
        let at = player.playhead();
        let part_start = timeline
            .segment_at(at)
            .and_then(|i| timeline.segments().nth(i))
            .map(|(start, _)| start);
        (at, player.is_playing(), part_start)
    });
    let current = review.and_then(|(_, _, part_start)| part_start);

    let events = collect_events(timeline, &layout, is_recording);
    let (placed_events, overflow_boundary) =
        bump_into_rows(events, layout.now_row, timeline, &layout);

    let mut grid: Vec<Line<'static>> = (0..panel_rows).map(|_| empty_row()).collect();
    render_events(
        &mut grid,
        &placed_events,
        timeline,
        view.total_ticks,
        current,
    );
    fill_take_continuations(&mut grid, &placed_events, timeline, &layout);

    // Recording-start indicator travels up with the proportional scale
    // and anchors at row 0 past MIN_TIMELINE_SECS. Painted after the
    // continuations so it survives any take block crossing its row.
    let start_row = layout.row_for_sec(0);
    grid[start_row] = recording_start_line(recording_start_color(timeline));

    // Overflow boundary takes row 0 — its presence means the recording
    // start has scrolled off into the hidden range above.
    if let Some(boundary) = overflow_boundary {
        grid[0] = view_top_boundary_line(timeline.secs_at(boundary));
    }

    let mut gutter = None;
    if let Some((at, playing, part_start)) = review {
        let since = timeline.duration_secs(part_start.unwrap_or(0), at);
        grid[layout.now_row] = playhead_line(timeline.secs_at(at), since, playing);
        // The bottom line shows its own glyph, so the gutter's stops
        // just above it.
        let row = playhead_row(at, &placed_events, timeline, &layout);
        gutter = Some((row.min(layout.now_row.saturating_sub(1)), playing));
    } else {
        let since_secs = app
            .rel_sample_position()
            .map(|rel| timeline.since_last_marker_secs(rel))
            .unwrap_or(0);
        grid[layout.now_row] = now_line(layout.now_sec, since_secs, app.transport());
    }

    frame.render_widget(Paragraph::new(grid), inner);
    if let Some((row, playing)) = gutter {
        draw_playhead_mark(frame, inner, row, playing);
    }
}

/// The playhead's glyph in the panel's left padding, beside its row.
fn draw_playhead_mark(frame: &mut Frame, inner: Rect, row: usize, playing: bool) {
    let Some(x) = inner.x.checked_sub(GUTTER) else {
        return;
    };
    let (glyph, color) = if playing {
        ("▶", PLAYING)
    } else {
        ("⏸", PAUSED)
    };
    let y = inner.y + row as u16;
    if y < inner.bottom() {
        frame
            .buffer_mut()
            .set_string(x, y, glyph, Style::default().fg(color));
    }
}

/// The playhead's row: proportional to its place in the recording,
/// but kept within its take's block when rows were bumped to fit.
fn playhead_row(
    at: u64,
    placed_events: &[PlacedEvent],
    timeline: &Timeline,
    layout: &TimelineLayout,
) -> usize {
    let row = layout.row_for_sec(timeline.secs_at(at));
    let takes = timeline.takes();
    for (i, placed) in placed_events.iter().enumerate() {
        let TimelineEvent::Take { index } = placed.event else {
            continue;
        };
        let take = &takes[index];
        if take.start_sample <= at && at < take.end_sample {
            let rows = take_rows(placed_events, i, timeline, layout);
            return row.clamp(*rows.start(), *rows.end());
        }
    }
    row
}

/// Build the chronological list of events: takes anchored at their
/// end_sample, plus unbound markers grouped by row so rapid-fire
/// markers within one row's time bucket render as one counted line.
fn collect_events(
    timeline: &Timeline,
    layout: &TimelineLayout,
    is_recording: bool,
) -> Vec<(u64, TimelineEvent)> {
    let mut events: Vec<(u64, TimelineEvent)> = Vec::new();

    for (i, take) in timeline.takes().iter().enumerate() {
        events.push((take.end_sample, TimelineEvent::Take { index: i }));
    }

    // After stop, hide the auto-mark added by Recording::stop — it
    // doesn't represent anything the user dropped, and the now line
    // already shows the recording's end time.
    let suppressed = if is_recording {
        None
    } else {
        timeline.markers().last().map(|m| m.sample)
    };

    let mut clusters_by_row: HashMap<usize, (u64, usize)> = HashMap::new();
    for marker in timeline.markers() {
        // Sample 0 is the recording-start auto-mark — represented by
        // the pinned 0:00 line at row 0, not as a regular marker.
        if marker.sample == 0 {
            continue;
        }
        if timeline.is_marker_bound(marker.sample) {
            continue;
        }
        if Some(marker.sample) == suppressed {
            continue;
        }
        let row = layout.row_for_sec(timeline.secs_at(marker.sample));
        clusters_by_row
            .entry(row)
            .and_modify(|(_, count)| *count += 1)
            .or_insert((marker.sample, 1));
    }
    for (anchor_sample, marker_count) in clusters_by_row.into_values() {
        events.push((anchor_sample, TimelineEvent::MarkerCluster { marker_count }));
    }

    events.sort_by_key(|(s, _)| *s);
    events
}

/// Walk events newest-first, placing each at its proportional row
/// unless that row is already taken — in which case the event bumps to
/// the next free row above. Returns the placements plus, when events
/// overflow the panel, the sample at the top boundary so the row-0
/// "view top" indicator can show its time.
fn bump_into_rows(
    events: Vec<(u64, TimelineEvent)>,
    bottom_row: usize,
    timeline: &Timeline,
    layout: &TimelineLayout,
) -> (Vec<PlacedEvent>, Option<u64>) {
    let total_events = events.len();
    let mut placed: Vec<PlacedEvent> = Vec::new();
    let mut next_free_row = bottom_row;
    for (sample, event) in events.iter().rev() {
        if next_free_row == 0 {
            break;
        }
        let proportional_row = layout.row_for_sec(timeline.secs_at(*sample));
        let row = proportional_row.min(next_free_row - 1);
        placed.push(PlacedEvent {
            row,
            anchor_sample: *sample,
            event: *event,
        });
        next_free_row = row;
    }

    let overflow_boundary = if placed.len() < total_events {
        placed.last().map(|p| p.anchor_sample)
    } else {
        None
    };

    placed.reverse();
    (placed, overflow_boundary)
}

/// `current` is where the part the playhead is in starts; its take or
/// marker is drawn brighter.
fn render_events(
    grid: &mut [Line<'static>],
    placed_events: &[PlacedEvent],
    timeline: &Timeline,
    total_ticks: u64,
    current: Option<u64>,
) {
    let takes = timeline.takes();
    for placed in placed_events {
        match placed.event {
            TimelineEvent::Take { index } => {
                let take = &takes[index];
                let dur_secs = timeline.duration_secs(take.start_sample, take.end_sample);
                let lit = current == Some(take.start_sample);
                grid[placed.row] = take_info_line(take, dur_secs, total_ticks, lit);
            }
            TimelineEvent::MarkerCluster { marker_count } => {
                let secs = timeline.secs_at(placed.anchor_sample);
                let lit = current == Some(placed.anchor_sample);
                grid[placed.row] = marker_line(secs, marker_count, lit);
            }
        }
    }
}

/// The rows a placed take's block covers: up from its info row to
/// its start, stopping below the event placed before it.
fn take_rows(
    placed_events: &[PlacedEvent],
    i: usize,
    timeline: &Timeline,
    layout: &TimelineLayout,
) -> std::ops::RangeInclusive<usize> {
    let placed = &placed_events[i];
    let TimelineEvent::Take { index } = placed.event else {
        return placed.row..=placed.row;
    };
    let take = &timeline.takes()[index];
    let start_row = layout.row_for_sec(timeline.secs_at(take.start_sample));
    let prev_floor = if i == 0 {
        0
    } else {
        placed_events[i - 1].row + 1
    };
    start_row.max(prev_floor).min(placed.row)..=placed.row
}

/// Each take's colored block extends upward from its info row to its
/// proportional start, capped at the previous event's row.
fn fill_take_continuations(
    grid: &mut [Line<'static>],
    placed_events: &[PlacedEvent],
    timeline: &Timeline,
    layout: &TimelineLayout,
) {
    let takes = timeline.takes();
    for (i, placed) in placed_events.iter().enumerate() {
        let TimelineEvent::Take { index } = placed.event else {
            continue;
        };
        let take = &takes[index];
        let color = take_color(take.color_index as usize);
        let rows = take_rows(placed_events, i, timeline, layout);
        #[allow(clippy::needless_range_loop)]
        for r in *rows.start()..placed.row {
            grid[r] = continuation_line(color);
        }
    }
}

fn empty_row() -> Line<'static> {
    Line::from(Span::styled("│", Style::default().fg(Color::DarkGray)))
}

fn continuation_line(color: Color) -> Line<'static> {
    Line::from(Span::styled("▌", Style::default().fg(color)))
}

fn take_info_line(take: &Take, dur_secs: u64, total_ticks: u64, lit: bool) -> Line<'static> {
    let color = take_color(take.color_index as usize);
    let name_style = if lit {
        Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
    };
    Line::from(vec![
        Span::styled("▌ ", Style::default().fg(color)),
        Span::styled(
            format!(
                "{:<width$}",
                truncate_with_ellipsis(&take.name, NAME_WIDTH),
                width = NAME_WIDTH
            ),
            name_style,
        ),
        Span::styled(
            format!("  {}  ", hmmss(dur_secs)),
            Style::default().fg(Color::DarkGray),
        ),
        bounce_status_span(take.bounce_status, total_ticks),
    ])
}

fn marker_line(secs: u64, count: usize, lit: bool) -> Line<'static> {
    let text = if count > 1 {
        format!("· {} ({})", hmmss(secs), count)
    } else {
        format!("· {}", hmmss(secs))
    };
    let style = if lit {
        Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::DarkGray)
    };
    Line::from(Span::styled(text, style))
}

/// Color for the `0:00` glyph: matches the take that starts at sample
/// 0 if any, else `None` for a neutral dot.
fn recording_start_color(timeline: &Timeline) -> Option<Color> {
    timeline
        .marker_color_index(0)
        .map(|i| take_color(i as usize))
}

fn recording_start_line(color: Option<Color>) -> Line<'static> {
    let glyph = match color {
        Some(c) => Span::styled("▌", Style::default().fg(c)),
        None => Span::styled("·", Style::default().fg(Color::DarkGray)),
    };
    Line::from(vec![
        glyph,
        Span::styled(" 0:00", Style::default().fg(Color::DarkGray)),
    ])
}

fn view_top_boundary_line(secs: u64) -> Line<'static> {
    Line::from(Span::styled(
        format!("▲ {}", hmmss(secs)),
        Style::default().fg(Color::DarkGray),
    ))
}

fn now_line(now_sec: u64, since_secs: u64, mode: TransportMode) -> Line<'static> {
    let (glyph, clock_style) = match mode {
        TransportMode::Recording => (
            "●",
            Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
        ),
        TransportMode::Paused => (
            "⏸",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ),
        TransportMode::Playing => (
            "▶",
            Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD),
        ),
        TransportMode::Idle => ("■", Style::default().fg(Color::DarkGray)),
    };
    clock_line(glyph, clock_style, now_sec, since_secs)
}

/// The bottom line in review: where the playhead is, and how far into
/// its part.
fn playhead_line(at_secs: u64, since_secs: u64, playing: bool) -> Line<'static> {
    let (glyph, style) = if playing {
        ("▶", Style::default().fg(PLAYING))
    } else {
        ("⏸", Style::default().fg(PAUSED))
    };
    clock_line(glyph, style, at_secs, since_secs)
}

fn clock_line(glyph: &str, clock_style: Style, secs: u64, since_secs: u64) -> Line<'static> {
    let clock_text = format!("{} {}", glyph, hmmss(secs));
    let since_text = format!("+{}", hmmss(since_secs));
    // Align the digit of "+MM:SS" with the digit of the take duration
    // column in take_info_line: 2 ("▌ ") + NAME_WIDTH + 2 spaces. The
    // "+" sits one column earlier so the digits line up.
    let digit_col = 2 + NAME_WIDTH + 2;
    let pad = (digit_col - 1).saturating_sub(clock_text.chars().count());
    Line::from(vec![
        Span::styled(clock_text, clock_style),
        Span::raw(" ".repeat(pad)),
        Span::styled(since_text, Style::default().fg(Color::DarkGray)),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn now_at_bottom_row() {
        let layout = TimelineLayout::new(60, 24);
        // The "now" sample (== now_sec) sits at the bottom row.
        assert_eq!(layout.row_for_sec(60), 23);
    }

    #[test]
    fn early_seconds_stay_near_bottom_until_window_grows() {
        // Panel covers MIN_TIMELINE_SECS (30) when recording is shorter.
        // At 5 seconds elapsed, "0 sec" maps to ~5/30 of the height up.
        let layout = TimelineLayout::new(5, 24);
        let row = layout.row_for_sec(0);
        // ~5/30 of 24 = 4 rows back from now_row (23) → row 19.
        assert!((18..=20).contains(&row), "expected ~19, got {row}");
    }

    #[test]
    fn old_seconds_clamp_to_top_row() {
        // After window grows past min, the recording start (sec 0) anchors at row 0.
        let layout = TimelineLayout::new(60, 24);
        assert_eq!(layout.row_for_sec(0), 0);
    }

    #[test]
    fn future_seconds_clamp_to_now_row() {
        // Querying past `now_sec` (e.g. by sample races) saturates rather than wrapping.
        let layout = TimelineLayout::new(60, 24);
        assert_eq!(layout.row_for_sec(120), 23);
    }

    #[test]
    fn min_timeline_secs_holds_until_recording_outgrows_it() {
        // When elapsed < MIN_TIMELINE_SECS, the scale is fixed at MIN.
        // 15 seconds elapsed → max_secs = 30, row 0 corresponds to "30 sec ago".
        let layout = TimelineLayout::new(15, 24);
        assert_eq!(layout.max_secs, MIN_TIMELINE_SECS);
    }

    #[test]
    fn long_recording_stretches_to_fit_full_duration() {
        let layout = TimelineLayout::new(600, 24);
        assert_eq!(layout.max_secs, 600);
    }

    #[test]
    fn now_row_handles_zero_panel_rows() {
        let layout = TimelineLayout::new(60, 0);
        assert_eq!(layout.now_row, 0);
    }

    #[test]
    fn row_for_sec_stable_across_proportional_scale() {
        // Halfway through the visible window should be ~halfway up the panel.
        let layout = TimelineLayout::new(60, 24);
        let mid = layout.row_for_sec(30);
        assert!((11..=13).contains(&mid), "expected ~12, got {mid}");
    }
}
