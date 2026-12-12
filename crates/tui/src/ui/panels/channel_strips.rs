use std::cell::Cell;

use ratatui::prelude::*;
use ratatui::widgets::{Block, Borders, Padding, Paragraph};

use bounce_core::app::App;
use bounce_core::channel::Channel;
use bounce_core::track::Track;

use crate::ui::widgets::{key_hint, vertical_meter};

const STRIP_WIDTH: u16 = 14;
const METER_WIDTH: usize = 3;

/// What one strip shows: an armed device channel while live, or a track
/// already recorded in the session being reviewed.
enum Strip<'a> {
    Live(&'a Channel),
    /// With its place in the session's tracks, which its meter goes by.
    Recorded(usize, &'a Track),
}

fn strips(app: &App) -> Vec<Strip<'_>> {
    match app.recorder() {
        Some(recorder) => recorder.scene.armed().map(Strip::Live).collect(),
        None => app
            .session()
            .map(|s| {
                s.tracks()
                    .iter()
                    .enumerate()
                    .map(|(i, t)| Strip::Recorded(i, t))
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// How many strips the panel has to show, for scrolling.
pub fn strip_count(app: &App) -> usize {
    match app.recorder() {
        Some(recorder) => recorder.scene.armed().count(),
        None => app.session().map_or(0, |s| s.tracks().len()),
    }
}

pub struct ChannelStrips {
    offset: usize,
    /// Capacity the panel last had room for; written during draw,
    /// read by scroll_right so it can clamp the offset to the same
    /// useful range the panel will show.
    last_capacity: Cell<usize>,
}

impl ChannelStrips {
    pub fn new() -> Self {
        ChannelStrips {
            offset: 0,
            last_capacity: Cell::new(0),
        }
    }

    pub fn scroll_left(&mut self, n: usize) {
        self.offset = self.offset.saturating_sub(n);
    }

    pub fn scroll_right(&mut self, n: usize, visible_count: usize) {
        let cap = self.last_capacity.get().max(1);
        let max = visible_count.saturating_sub(cap);
        self.offset = (self.offset + n).min(max);
    }

    pub fn draw(&self, frame: &mut Frame, area: Rect, app: &App) {
        let strips = strips(app);

        let block = Block::default()
            .borders(Borders::ALL)
            .padding(Padding::new(2, 2, 1, 1))
            .border_style(Style::default().fg(Color::DarkGray));
        let inner = block.inner(area);

        // When the list overflows the panel, reserve 1 col on each side
        // for the scroll chevrons so strips and chevrons never collide.
        let needs_scroll = strips.len() > (inner.width / STRIP_WIDTH) as usize;
        let strip_area = if needs_scroll {
            Rect::new(
                inner.x + 1,
                inner.y,
                inner.width.saturating_sub(2),
                inner.height,
            )
        } else {
            inner
        };

        let capacity = (strip_area.width / STRIP_WIDTH) as usize;
        self.last_capacity.set(capacity);
        let max_offset = strips.len().saturating_sub(capacity);
        let offset = self.offset.min(max_offset);
        let end = (offset + capacity).min(strips.len());
        let off_left = offset;
        let off_right = strips.len().saturating_sub(end);

        let (title, hint) = match app.recorder() {
            Some(recorder) => {
                let total = recorder.input_device.channel_count();
                let title = format!(" Channels — {}/{} armed ", strips.len(), total);
                (title, title_hint(&[("C", "select  "), ("[]", "scroll ")]))
            }
            None => {
                let title = format!(" Tracks — {} recorded ", strips.len());
                (title, title_hint(&[("[]", "scroll ")]))
            }
        };
        frame.render_widget(block.title(title).title(hint), area);

        if off_left > 0 {
            draw_edge_chevrons(frame, inner.x, inner, "◀");
        }
        if off_right > 0 {
            draw_edge_chevrons(frame, inner.x + inner.width - 1, inner, "▶");
        }

        let visible = &strips[offset..end];
        let constraints: Vec<Constraint> =
            std::iter::repeat_n(Constraint::Length(STRIP_WIDTH), visible.len()).collect();
        let strip_areas = Layout::default()
            .direction(Direction::Horizontal)
            .constraints(constraints)
            .split(strip_area);

        for (strip, area) in visible.iter().zip(strip_areas.iter()) {
            match strip {
                Strip::Live(channel) => channel_strip(frame, *area, channel, app),
                Strip::Recorded(i, track) => track_strip(frame, *area, *i, track, app),
            }
        }
    }
}

fn title_hint(hints: &[(&str, &str)]) -> Line<'static> {
    let spans: Vec<Span> = hints
        .iter()
        .flat_map(|(key, label)| key_hint(key, label, Color::Cyan))
        .collect();
    Line::from(spans).right_aligned()
}

/// Marks the top and bottom rows of a 1-col gutter with a chevron
/// glyph. Cheaper than rendering a Paragraph into two 1×1 rects.
fn draw_edge_chevrons(frame: &mut Frame, x: u16, inner: Rect, glyph: &str) {
    let style = Style::default().fg(Color::DarkGray);
    let buf = frame.buffer_mut();
    let bottom = inner.y + inner.height.saturating_sub(1);
    buf.set_string(x, inner.y, glyph, style);
    buf.set_string(x, bottom, glyph, style);
}

fn channel_strip(frame: &mut Frame, area: Rect, channel: &Channel, app: &App) {
    let chunks = strip_chunks(area);
    let i = channel.index as usize;

    let Some(recorder) = app.recorder() else {
        return;
    };
    let level = recorder.meters.display_levels()[i];
    let peak = recorder.meters.peak_holds()[i];
    let lines = vertical_meter(
        level,
        Some(peak),
        METER_WIDTH,
        chunks[0].height as usize,
        !channel.armed,
    );
    frame.render_widget(
        Paragraph::new(lines).alignment(Alignment::Center),
        chunks[0],
    );

    let (glyph, glyph_color) = if channel.armed {
        ("●", Color::Red)
    } else {
        ("○", Color::DarkGray)
    };
    let name_style = if channel.armed {
        Style::default()
    } else {
        Style::default().fg(Color::DarkGray)
    };
    let header = Line::from(vec![
        Span::styled(glyph, Style::default().fg(glyph_color)),
        Span::raw(" "),
        Span::styled(format!("Ch {:>2}", channel.number()), name_style),
    ]);
    frame.render_widget(
        Paragraph::new(header).alignment(Alignment::Center),
        chunks[1],
    );

    let label_text = channel.label.as_deref().unwrap_or("—");
    let label = Paragraph::new(label_text.to_string())
        .style(Style::default().fg(Color::DarkGray))
        .alignment(Alignment::Center);
    frame.render_widget(label, chunks[2]);
}

/// A recorded track: which input it came from, what it was called when
/// it was recorded, and its level while playing.
fn track_strip(frame: &mut Frame, area: Rect, i: usize, track: &Track, app: &App) {
    let chunks = strip_chunks(area);
    let meters = app.player().map(|p| &p.meters);
    let level = meters.and_then(|m| m.display_levels().get(i).copied());
    let peak = meters.and_then(|m| m.peak_holds().get(i).copied());
    let meter = vertical_meter(
        level.unwrap_or(0.0),
        peak,
        METER_WIDTH,
        chunks[0].height as usize,
        level.is_none(),
    );
    frame.render_widget(
        Paragraph::new(meter).alignment(Alignment::Center),
        chunks[0],
    );
    frame.render_widget(
        Paragraph::new(format!("Ch {:>2}", track.number())).alignment(Alignment::Center),
        chunks[1],
    );
    frame.render_widget(
        Paragraph::new(track.label.as_deref().unwrap_or("—")).alignment(Alignment::Center),
        chunks[2],
    );
}

fn strip_chunks(area: Rect) -> std::rc::Rc<[Rect]> {
    Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Fill(1),   // meter fills available height
            Constraint::Length(1), // channel number
            Constraint::Length(1), // label
        ])
        .split(area)
}
