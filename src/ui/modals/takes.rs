use std::cell::Cell;

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::prelude::*;
use ratatui::widgets::{List, ListItem, ListState, Paragraph};

use crate::app::App;
use crate::dispatch::{Action, fire};
use crate::timeline::{Take, Timeline};
use crate::ui::ModalOutcome;
use crate::ui::text_input::TextInput;
use crate::ui::view::View;
use crate::ui::widgets::{
    bounce_status_span, dim_status, input_with_cursor, key_hint, mmss, modal, take_color,
    truncate_with_ellipsis,
};

/// Fits "112:30 – 115:02", long enough for a multi-hour practice.
const SPAN_WIDTH: usize = 15;
const NAME_WIDTH: usize = 22;
const H_MARGIN: u16 = 4;
const V_MARGIN: u16 = 2;
// pointer(2) + glyph(2) + span + gap(2) + name + gap(2) + status(1)
const ROW_WIDTH: u16 = 2 + 2 + SPAN_WIDTH as u16 + 2 + NAME_WIDTH as u16 + 2 + 1;
const CONTENT_WIDTH: u16 = ROW_WIDTH + H_MARGIN * 2;
const MAX_VISIBLE_ROWS: u16 = 16;
// margins + gap + hints
const CHROME_ROWS: u16 = V_MARGIN * 2 + 1 + 1;

/// Every segment of the recording, named or not. Lets you name any
/// segment and rename existing takes, during or after recording.
pub struct TakesModal {
    cursor: usize,
    /// `Cell` so `draw(&self)` can persist the list's scroll position.
    scroll_offset: Cell<usize>,
    editing: Option<TextInput>,
}

/// A segment and the take naming it, if any.
struct SegmentRow<'a> {
    start_sample: u64,
    end_sample: u64,
    take: Option<&'a Take>,
}

impl TakesModal {
    pub fn new(timeline: &Timeline) -> Self {
        Self {
            cursor: initial_cursor(&segment_rows(timeline)),
            scroll_offset: Cell::new(0),
            editing: None,
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent, app: &mut App, _view: &mut View) -> ModalOutcome {
        if self.editing.is_some() {
            return self.handle_edit_key(key, app);
        }
        self.handle_browse_key(key, app)
    }

    fn handle_browse_key(&mut self, key: KeyEvent, app: &mut App) -> ModalOutcome {
        match key.code {
            KeyCode::Esc | KeyCode::Char('l') | KeyCode::Char('L') => return ModalOutcome::Close,
            KeyCode::Up | KeyCode::Char('k') => {
                self.cursor = self.cursor.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let last = segment_rows(app.session.timeline()).len().saturating_sub(1);
                self.cursor = (self.cursor + 1).min(last);
            }
            KeyCode::Enter => {
                let rows = segment_rows(app.session.timeline());
                if let Some(row) = rows.get(self.cursor) {
                    let current = row.take.map_or("", |t| t.name.as_str());
                    self.editing = Some(TextInput::with_value(current));
                }
            }
            _ => {}
        }
        ModalOutcome::Stay
    }

    fn handle_edit_key(&mut self, key: KeyEvent, app: &mut App) -> ModalOutcome {
        let Some(input) = self.editing.as_mut() else {
            return ModalOutcome::Stay;
        };
        match key.code {
            KeyCode::Esc => self.editing = None,
            KeyCode::Enter => {
                let action = segment_rows(app.session.timeline())
                    .get(self.cursor)
                    .map(|row| commit_action(self.cursor, row.take, input.value()));
                if let Some(action) = action {
                    fire(action, app);
                }
                self.editing = None;
            }
            _ => input.handle_edit_key(key),
        }
        ModalOutcome::Stay
    }

    pub fn draw(&self, frame: &mut Frame, app: &App) {
        let timeline = app.session.timeline();
        let rows = segment_rows(timeline);
        let list_height = (rows.len() as u16).clamp(1, MAX_VISIBLE_ROWS);
        let inner = modal(frame, "Takes", CONTENT_WIDTH, list_height + CHROME_ROWS);

        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .horizontal_margin(H_MARGIN)
            .vertical_margin(V_MARGIN)
            .constraints([
                Constraint::Length(list_height),
                Constraint::Length(1),
                Constraint::Length(1),
            ])
            .split(inner);

        if rows.is_empty() {
            frame.render_widget(
                Paragraph::new(dim_status(
                    "No segments yet. Drop a marker while recording.",
                )),
                chunks[0],
            );
        } else {
            let items: Vec<ListItem> = rows
                .iter()
                .enumerate()
                .map(|(i, row)| {
                    let focused = i == self.cursor;
                    let editing = self.editing.as_ref().filter(|_| focused);
                    ListItem::new(row_line(row, timeline, focused, editing))
                })
                .collect();
            let mut state = ListState::default()
                .with_selected(Some(self.cursor))
                .with_offset(self.scroll_offset.get());
            frame.render_stateful_widget(List::new(items), chunks[0], &mut state);
            self.scroll_offset.set(state.offset());
        }

        let focused_is_take = rows.get(self.cursor).is_some_and(|r| r.take.is_some());
        frame.render_widget(
            Paragraph::new(hints_line(self.editing.is_some(), focused_is_take)).centered(),
            chunks[2],
        );
    }
}

fn segment_rows(timeline: &Timeline) -> Vec<SegmentRow<'_>> {
    timeline
        .segments()
        .map(|(start_sample, end_sample)| SegmentRow {
            start_sample,
            end_sample,
            take: timeline
                .takes()
                .iter()
                .find(|t| t.start_sample == start_sample),
        })
        .collect()
}

/// Newest unnamed segment — the one you most likely opened the list
/// to name — else the newest segment.
fn initial_cursor(rows: &[SegmentRow]) -> usize {
    rows.iter()
        .rposition(|r| r.take.is_none())
        .unwrap_or(rows.len().saturating_sub(1))
}

fn commit_action(segment: usize, take: Option<&Take>, name: &str) -> Action {
    let name = name.to_string();
    match take {
        Some(take) => Action::RenameTake {
            take_id: take.id,
            name,
        },
        None => Action::CreateTake { segment, name },
    }
}

fn row_line(
    row: &SegmentRow,
    timeline: &Timeline,
    focused: bool,
    editing: Option<&TextInput>,
) -> Line<'static> {
    let pointer = if focused { "▸ " } else { "  " };
    let glyph = match row.take {
        Some(take) => Span::styled(
            "▌ ",
            Style::default().fg(take_color(take.color_index as usize)),
        ),
        None => Span::styled("· ", Style::default().fg(Color::DarkGray)),
    };
    let span_text = format!(
        "{} – {}",
        mmss(timeline.secs_at(row.start_sample)),
        mmss(timeline.secs_at(row.end_sample))
    );

    let mut spans = vec![
        Span::styled(pointer, Style::default().fg(Color::Cyan)),
        glyph,
        Span::styled(
            format!("{span_text:<SPAN_WIDTH$}  "),
            Style::default().fg(Color::DarkGray),
        ),
    ];

    if let Some(input) = editing {
        spans.push(Span::styled("✏ ", Style::default().fg(Color::Yellow)));
        spans.extend(input_with_cursor(input, Style::default().fg(Color::Yellow)));
        return Line::from(spans);
    }

    let name_style = if focused {
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
    };
    match row.take {
        Some(take) => {
            let name = truncate_with_ellipsis(&take.name, NAME_WIDTH);
            spans.push(Span::styled(format!("{name:<NAME_WIDTH$}  "), name_style));
            spans.push(bounce_status_span(take.bounce_status, 0));
        }
        None => spans.push(Span::styled(
            "unnamed",
            name_style
                .fg(Color::DarkGray)
                .add_modifier(Modifier::ITALIC),
        )),
    }
    Line::from(spans)
}

fn hints_line(editing: bool, focused_is_take: bool) -> Line<'static> {
    let mut spans = Vec::new();
    if editing {
        spans.extend(key_hint("Enter", "save  ", Color::Cyan));
        spans.extend(key_hint("Esc", "cancel", Color::Cyan));
    } else {
        let enter = if focused_is_take {
            "rename  "
        } else {
            "name  "
        };
        spans.extend(key_hint("↑↓", "move  ", Color::Cyan));
        spans.extend(key_hint("Enter", enter, Color::Cyan));
        spans.extend(key_hint("Esc", "close", Color::Cyan));
    }
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::SampleRate;

    /// Four segments; the second and fourth are named.
    fn timeline() -> Timeline {
        let mut t = Timeline::new(SampleRate(48_000));
        for sample in [0, 48_000, 96_000, 144_000, 192_000] {
            t.mark(sample);
        }
        t.create_take(1, "Verse".into());
        t.create_take(3, "Chorus".into());
        t
    }

    #[test]
    fn segment_rows_pair_segments_with_their_takes() {
        let t = timeline();
        let names: Vec<_> = segment_rows(&t)
            .iter()
            .map(|r| r.take.map(|t| t.name.as_str()))
            .collect();
        assert_eq!(names, vec![None, Some("Verse"), None, Some("Chorus")]);
    }

    #[test]
    fn initial_cursor_picks_newest_unnamed_segment() {
        let t = timeline();
        assert_eq!(initial_cursor(&segment_rows(&t)), 2);
    }

    #[test]
    fn initial_cursor_falls_back_to_newest_when_all_named() {
        let mut t = timeline();
        t.create_take(0, "Intro".into());
        t.create_take(2, "Bridge".into());
        assert_eq!(initial_cursor(&segment_rows(&t)), 3);
    }

    #[test]
    fn initial_cursor_is_zero_without_segments() {
        let t = Timeline::new(SampleRate(48_000));
        assert_eq!(initial_cursor(&segment_rows(&t)), 0);
    }

    #[test]
    fn commit_action_creates_take_for_unnamed_segment() {
        let action = commit_action(2, None, "Bridge");
        assert!(matches!(
            action,
            Action::CreateTake { segment: 2, name } if name == "Bridge"
        ));
    }

    #[test]
    fn commit_action_renames_existing_take() {
        let t = timeline();
        let take = &t.takes()[0];
        let action = commit_action(1, Some(take), "Verse 2");
        assert!(matches!(
            action,
            Action::RenameTake { take_id, name } if take_id == take.id && name == "Verse 2"
        ));
    }
}
