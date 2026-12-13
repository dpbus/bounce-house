use std::cell::Cell;
use std::ops::Range;

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::prelude::*;
use ratatui::widgets::{List, ListItem, ListState, Paragraph};

use bounce_core::app::App;
use bounce_core::availability::Kind;
use bounce_core::dispatch::{Action, fire};
use bounce_core::playback::Playback;
use bounce_core::timeline::{MergeDirection, MergePlan, SegmentId, Take, Timeline};

use crate::ui::ModalOutcome;
use crate::ui::input::send;
use crate::ui::text_input::TextInput;
use crate::ui::view::View;
use crate::ui::widgets::{
    bounce_status_span, dim_status, hmmss, input_with_cursor, key_hint, key_hint_when, modal,
    take_color, truncate_with_ellipsis,
};

/// Fits "1:52:30 – 1:55:02", long enough for a multi-hour practice.
const SPAN_WIDTH: usize = 17;
/// Wide enough that the rows match the browse hints.
const NAME_WIDTH: usize = 55;
/// Take names quoted in the merge message line.
const MESSAGE_NAME_WIDTH: usize = 14;
const H_MARGIN: u16 = 4;
const V_MARGIN: u16 = 2;
// pointer(2) + glyph(2) + span + gap(2) + name + play(2) + gap(1) + status(1)
const ROW_WIDTH: u16 = 2 + 2 + SPAN_WIDTH as u16 + 2 + NAME_WIDTH as u16 + 2 + 1 + 1;
const CONTENT_WIDTH: u16 = ROW_WIDTH + H_MARGIN * 2;
const MAX_VISIBLE_ROWS: u16 = 16;
// margins + gap + message + hints
const CHROME_ROWS: u16 = V_MARGIN * 2 + 1 + 1 + 1;

/// Every segment of the recording, named or not. Lets you name any
/// segment, rename takes, and merge a segment into its neighbor,
/// during or after recording.
pub struct TakesModal {
    cursor: usize,
    /// `Cell` so `draw(&self)` can persist the list's scroll position.
    scroll_offset: Cell<usize>,
    mode: Mode,
    /// Opened by T or N to name one segment: finishing the edit closes
    /// the list instead of returning to browse.
    close_after_edit: bool,
}

enum Mode {
    Browse,
    Editing(TextInput),
    /// Merging the cursor's segment. `target` stays unset until ↑ or ↓
    /// picks a neighbor; once set, the list previews the result.
    Merging {
        target: Option<MergeDirection>,
    },
    /// Asking before deleting the cursor's take and its MP3.
    ConfirmingDelete,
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
            mode: Mode::Browse,
            close_after_edit: false,
        }
    }

    /// Opens straight into naming `segment`, for T and N. Enter saves
    /// and Esc skips; either way the list closes so recording carries
    /// on. A segment that already has a name is renamed.
    pub fn naming(timeline: &Timeline, segment: usize) -> Self {
        let rows = segment_rows(timeline);
        let current = rows
            .get(segment)
            .and_then(|r| r.take)
            .map_or("", |t| t.name.as_str());
        Self {
            cursor: segment,
            scroll_offset: Cell::new(0),
            mode: Mode::Editing(TextInput::with_value(current)),
            close_after_edit: true,
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent, app: &mut App, view: &mut View) -> ModalOutcome {
        match self.mode {
            Mode::Browse => self.handle_browse_key(key, app, view),
            Mode::Editing(_) => self.handle_edit_key(key, app),
            Mode::Merging { .. } => self.handle_merge_key(key, app),
            Mode::ConfirmingDelete => self.handle_delete_key(key, app),
        }
    }

    fn handle_browse_key(&mut self, key: KeyEvent, app: &mut App, view: &mut View) -> ModalOutcome {
        let Some(session) = app.session() else {
            return ModalOutcome::Close;
        };
        let rows = segment_rows(session.timeline());
        match key.code {
            KeyCode::Esc | KeyCode::Char('l') | KeyCode::Char('L') => return ModalOutcome::Close,
            KeyCode::Char(' ') if can_play(app) && self.cursor < rows.len() => {
                let playing = playing_index(&rows, playing_range(app));
                let segment = SegmentId::starting_at(rows[self.cursor].start_sample);
                send(space_action(self.cursor, segment, playing), app, view);
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.cursor = self.cursor.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.cursor = (self.cursor + 1).min(rows.len().saturating_sub(1));
            }
            KeyCode::Enter => {
                if let Some(row) = rows.get(self.cursor) {
                    let current = row.take.map_or("", |t| t.name.as_str());
                    self.mode = Mode::Editing(TextInput::with_value(current));
                }
            }
            KeyCode::Char('m') | KeyCode::Char('M') if rows.len() > 1 => {
                self.mode = Mode::Merging { target: None };
            }
            KeyCode::Backspace if rows.get(self.cursor).is_some_and(|r| r.take.is_some()) => {
                self.mode = Mode::ConfirmingDelete;
            }
            KeyCode::Char('b') | KeyCode::Char('B') => {
                if let Some(take) = rows.get(self.cursor).and_then(|r| r.take) {
                    send(Action::RebounceTake { take_id: take.id }, app, view);
                }
            }
            _ => {}
        }
        ModalOutcome::Stay
    }

    fn handle_delete_key(&mut self, key: KeyEvent, app: &mut App) -> ModalOutcome {
        if key.code == KeyCode::Enter {
            let take_id = app.session().and_then(|s| {
                segment_rows(s.timeline())
                    .get(self.cursor)
                    .and_then(|r| r.take)
                    .map(|t| t.id)
            });
            if let Some(take_id) = take_id {
                fire(Action::DeleteTake { take_id }, app);
            }
        }
        self.mode = Mode::Browse;
        ModalOutcome::Stay
    }

    fn handle_edit_key(&mut self, key: KeyEvent, app: &mut App) -> ModalOutcome {
        let Mode::Editing(input) = &mut self.mode else {
            return ModalOutcome::Stay;
        };
        match key.code {
            KeyCode::Esc => self.finish_edit(),
            KeyCode::Enter => {
                let action = app
                    .session()
                    .map(|s| segment_rows(s.timeline()))
                    .unwrap_or_default()
                    .get(self.cursor)
                    .map(|row| {
                        let segment = SegmentId::starting_at(row.start_sample);
                        commit_action(segment, row.take, input.value())
                    });
                if let Some(action) = action {
                    fire(action, app);
                }
                self.finish_edit()
            }
            _ => {
                input.handle_edit_key(key);
                ModalOutcome::Stay
            }
        }
    }

    fn finish_edit(&mut self) -> ModalOutcome {
        self.mode = Mode::Browse;
        if self.close_after_edit {
            ModalOutcome::Close
        } else {
            ModalOutcome::Stay
        }
    }

    fn handle_merge_key(&mut self, key: KeyEvent, app: &mut App) -> ModalOutcome {
        let Some(timeline) = app.session().map(|s| s.timeline()) else {
            return ModalOutcome::Close;
        };
        match key.code {
            KeyCode::Esc => self.mode = Mode::Browse,
            KeyCode::Up | KeyCode::Char('k') => self.pick_merge(timeline, MergeDirection::Above),
            KeyCode::Down | KeyCode::Char('j') => self.pick_merge(timeline, MergeDirection::Below),
            KeyCode::Enter => {
                let Mode::Merging {
                    target: Some(target),
                } = self.mode
                else {
                    return ModalOutcome::Stay;
                };
                let merged = self.plan_merge(timeline, target);
                if let Some(merged_segment) = merged.map(|plan| plan.merged_segment) {
                    let Some(source) = timeline.segment_id(self.cursor) else {
                        return ModalOutcome::Stay;
                    };
                    fire(Action::MergeSegments { source, target }, app);
                    self.cursor = merged_segment;
                }
                self.mode = Mode::Browse;
            }
            _ => {}
        }
        ModalOutcome::Stay
    }

    fn plan_merge<'a>(
        &self,
        timeline: &'a Timeline,
        target: MergeDirection,
    ) -> Option<MergePlan<'a>> {
        let source = timeline.segment_id(self.cursor)?;
        timeline.plan_merge(source, target)
    }

    /// Picks the neighbor to merge into, if there is one that way.
    fn pick_merge(&mut self, timeline: &Timeline, direction: MergeDirection) {
        if self.plan_merge(timeline, direction).is_some() {
            self.mode = Mode::Merging {
                target: Some(direction),
            };
        }
    }

    fn merge_plan<'a>(&self, timeline: &'a Timeline) -> Option<MergePlan<'a>> {
        match self.mode {
            Mode::Merging {
                target: Some(target),
            } => self.plan_merge(timeline, target),
            _ => None,
        }
    }

    pub fn draw(&self, frame: &mut Frame, app: &App) {
        let Some(timeline) = app.session().map(|s| s.timeline()) else {
            return;
        };
        let rows = segment_rows(timeline);
        let plan = self.merge_plan(timeline);
        let playing = playing_index(&rows, playing_range(app));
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
            let (lines, selected) = match &plan {
                Some(plan) => (preview_lines(&rows, plan, timeline), plan.merged_segment),
                None => (self.row_lines(&rows, timeline, playing), self.cursor),
            };
            let items: Vec<ListItem> = lines.into_iter().map(ListItem::new).collect();
            let mut state = ListState::default()
                .with_selected(Some(selected))
                .with_offset(self.scroll_offset.get());
            frame.render_stateful_widget(List::new(items), chunks[0], &mut state);
            self.scroll_offset.set(state.offset());
        }

        let message = match self.mode {
            Mode::Merging { .. } => merge_message(rows.get(self.cursor), plan.as_ref(), timeline),
            Mode::ConfirmingDelete => Line::styled(
                format!(
                    "Delete {} and its MP3?",
                    rows.get(self.cursor)
                        .and_then(|r| r.take)
                        .map_or_else(String::new, |t| quoted(&t.name))
                ),
                Style::default().fg(Color::Yellow),
            ),
            Mode::Editing(_) if self.close_after_edit => Line::styled(
                "Name the take you just played",
                Style::default().fg(Color::Yellow),
            ),
            _ => Line::default(),
        };
        frame.render_widget(Paragraph::new(message).centered(), chunks[2]);
        frame.render_widget(
            Paragraph::new(self.hints_line(&rows, timeline, playing, app)).centered(),
            chunks[3],
        );
    }

    fn row_lines(
        &self,
        rows: &[SegmentRow],
        timeline: &Timeline,
        playing: Option<usize>,
    ) -> Vec<Line<'static>> {
        rows.iter()
            .enumerate()
            .map(|(i, row)| {
                let focused = i == self.cursor;
                let editing = match &self.mode {
                    Mode::Editing(input) if focused => Some(input),
                    _ => None,
                };
                row_line(row, timeline, focused, editing, playing == Some(i))
            })
            .collect()
    }

    fn hints_line(
        &self,
        rows: &[SegmentRow],
        timeline: &Timeline,
        playing: Option<usize>,
        app: &App,
    ) -> Line<'static> {
        let mut spans = Vec::new();
        match &self.mode {
            Mode::Browse => {
                let can_play = can_play(app);
                let focused_is_take = rows.get(self.cursor).is_some_and(|r| r.take.is_some());
                let can_rebounce = app.check(Kind::Rebounce).is_ok()
                    && rows
                        .get(self.cursor)
                        .and_then(|r| r.take)
                        .is_some_and(|t| !t.has_bounce_in_flight());
                let enter = if focused_is_take {
                    "rename  "
                } else {
                    "name  "
                };
                let space = if playing == Some(self.cursor) {
                    "stop  "
                } else {
                    "play  "
                };
                spans.extend(key_hint_when(
                    can_play && !rows.is_empty(),
                    "Space",
                    space,
                    Color::Cyan,
                ));
                spans.extend(key_hint("Enter", enter, Color::Cyan));
                spans.extend(key_hint_when(rows.len() > 1, "M", "merge  ", Color::Cyan));
                spans.extend(key_hint_when(focused_is_take, "⌫", "delete  ", Color::Cyan));
                spans.extend(key_hint_when(
                    can_rebounce,
                    "B",
                    "bounce again  ",
                    Color::Cyan,
                ));
                spans.extend(key_hint("Esc", "close", Color::Cyan));
            }
            Mode::Editing(_) => {
                let esc = if self.close_after_edit {
                    "skip"
                } else {
                    "cancel"
                };
                spans.extend(key_hint("Enter", "save  ", Color::Cyan));
                spans.extend(key_hint("Esc", esc, Color::Cyan));
            }
            Mode::Merging { target } => {
                let can = |t| self.plan_merge(timeline, t).is_some();
                spans.extend(key_hint_when(
                    can(MergeDirection::Above),
                    "↑",
                    "above  ",
                    Color::Cyan,
                ));
                spans.extend(key_hint_when(
                    can(MergeDirection::Below),
                    "↓",
                    "below  ",
                    Color::Cyan,
                ));
                spans.extend(key_hint_when(
                    target.is_some(),
                    "Enter",
                    "merge  ",
                    Color::Cyan,
                ));
                spans.extend(key_hint("Esc", "cancel", Color::Cyan));
            }
            Mode::ConfirmingDelete => {
                spans.extend(key_hint("Enter", "delete  ", Color::Cyan));
                spans.extend(key_hint("any other key", "keep", Color::DarkGray));
            }
        }
        Line::from(spans)
    }
}

/// Only a finished recording plays.
fn can_play(app: &App) -> bool {
    app.player().is_some()
}

fn playing_range(app: &App) -> Option<&Range<u64>> {
    app.player()?.playback().map(Playback::range)
}

fn playing_index(rows: &[SegmentRow], playing: Option<&Range<u64>>) -> Option<usize> {
    let playing = playing?;
    rows.iter()
        .position(|r| r.start_sample == playing.start && r.end_sample == playing.end)
}

fn space_action(cursor: usize, segment: SegmentId, playing: Option<usize>) -> Action {
    if playing == Some(cursor) {
        Action::StopPlayback
    } else {
        Action::PlaySegment { segment }
    }
}

fn segment_rows(timeline: &Timeline) -> Vec<SegmentRow<'_>> {
    timeline
        .segments()
        .map(|(start_sample, end_sample)| SegmentRow {
            start_sample,
            end_sample,
            take: timeline.take_starting_at(start_sample),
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

fn commit_action(segment: SegmentId, take: Option<&Take>, name: &str) -> Action {
    let name = name.to_string();
    match take {
        Some(take) => Action::RenameTake {
            take_id: take.id,
            name,
        },
        None => Action::CreateTake { segment, name },
    }
}

/// The list as it would look after the merge: the two segments collapse
/// into one highlighted row at `merged_segment`.
fn preview_lines(rows: &[SegmentRow], plan: &MergePlan, timeline: &Timeline) -> Vec<Line<'static>> {
    rows.iter()
        .enumerate()
        .filter_map(|(i, row)| match i {
            i if i == plan.merged_segment => Some(merged_line(plan, timeline)),
            i if i == plan.merged_segment + 1 => None,
            _ => Some(row_line(row, timeline, false, None, false)),
        })
        .collect()
}

fn merge_message(
    source: Option<&SegmentRow>,
    plan: Option<&MergePlan>,
    timeline: &Timeline,
) -> Line<'static> {
    let style = Style::default().fg(Color::Yellow);
    let text = match plan {
        None => {
            let label = source
                .and_then(|r| r.take)
                .map_or_else(|| "this segment".to_string(), |t| quoted(&t.name));
            format!("Merge {label} into…")
        }
        Some(plan) => match (plan.name_source(), plan.replaced()) {
            (None, _) => format!(
                "Removes the marker at {}",
                hmmss(timeline.secs_at(plan.boundary_sample))
            ),
            (Some(kept), Some(dropped)) => {
                format!("{} replaces {}", quoted(&kept.name), quoted(&dropped.name))
            }
            (Some(kept), None) => format!(
                "{} re-bounces as {} – {}",
                quoted(&kept.name),
                hmmss(timeline.secs_at(plan.start_sample)),
                hmmss(timeline.secs_at(plan.end_sample))
            ),
        },
    };
    Line::from(Span::styled(text, style))
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", truncate_with_ellipsis(name, MESSAGE_NAME_WIDTH))
}

/// The part's start and end, each padded to the longest time in the
/// session so the dashes line up down the list.
fn span_cell(timeline: &Timeline, start_sample: u64, end_sample: u64) -> Span<'static> {
    let last = timeline.segments().last().map_or(0, |(_, end)| end);
    let w = hmmss(timeline.secs_at(last)).len();
    let text = format!(
        "{:>w$} – {:>w$}",
        hmmss(timeline.secs_at(start_sample)),
        hmmss(timeline.secs_at(end_sample))
    );
    Span::styled(
        format!("{text:<SPAN_WIDTH$}  "),
        Style::default().fg(Color::DarkGray),
    )
}

fn take_glyph(take: Option<&Take>) -> Span<'static> {
    match take {
        Some(take) => Span::styled(
            "▌ ",
            Style::default().fg(take_color(take.color_index as usize)),
        ),
        None => Span::styled("· ", Style::default().fg(Color::DarkGray)),
    }
}

/// Padded to the name column so the play marker lines up.
fn unnamed(style: Style) -> Span<'static> {
    Span::styled(
        format!("{:<NAME_WIDTH$}", "unnamed"),
        style.fg(Color::DarkGray).add_modifier(Modifier::ITALIC),
    )
}

fn row_line(
    row: &SegmentRow,
    timeline: &Timeline,
    focused: bool,
    editing: Option<&TextInput>,
    playing: bool,
) -> Line<'static> {
    let pointer = if focused { "▸ " } else { "  " };
    let mut spans = vec![
        Span::styled(pointer, Style::default().fg(Color::Cyan)),
        take_glyph(row.take),
        span_cell(timeline, row.start_sample, row.end_sample),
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
            spans.push(Span::styled(format!("{name:<NAME_WIDTH$}"), name_style));
        }
        None => spans.push(unnamed(name_style)),
    }
    spans.push(if playing {
        Span::styled(" ▶", Style::default().fg(Color::Green))
    } else {
        Span::raw("  ")
    });
    if let Some(take) = row.take {
        spans.push(Span::raw(" "));
        spans.push(bounce_status_span(take.bounce_status, 0));
    }
    Line::from(spans)
}

/// Preview row for a pending merge: `┊` marks it as not yet applied,
/// `↻` that the merged take will bounce again.
fn merged_line(plan: &MergePlan, timeline: &Timeline) -> Line<'static> {
    let highlight = Style::default().fg(Color::Yellow);
    let name_source = plan.name_source();
    let mut spans = vec![
        Span::styled("┊ ", highlight),
        take_glyph(name_source),
        span_cell(timeline, plan.start_sample, plan.end_sample),
    ];
    match name_source {
        Some(take) => {
            let name = truncate_with_ellipsis(&take.name, NAME_WIDTH);
            spans.push(Span::styled(
                format!("{name:<NAME_WIDTH$}   "),
                highlight.add_modifier(Modifier::BOLD),
            ));
            spans.push(Span::styled("↻", highlight));
        }
        None => spans.push(unnamed(Style::default())),
    }
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bounce_core::units::SampleRate;

    /// Four segments; the second and fourth are named.
    fn timeline() -> Timeline {
        let mut t = Timeline::new(SampleRate(48_000));
        for sample in [0, 48_000, 96_000, 144_000, 192_000] {
            t.mark(sample);
        }
        t.create_take(t.segment_id(1).unwrap(), "Verse".into());
        t.create_take(t.segment_id(3).unwrap(), "Chorus".into());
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
        t.create_take(t.segment_id(0).unwrap(), "Intro".into());
        t.create_take(t.segment_id(2).unwrap(), "Bridge".into());
        assert_eq!(initial_cursor(&segment_rows(&t)), 3);
    }

    #[test]
    fn initial_cursor_is_zero_without_segments() {
        let t = Timeline::new(SampleRate(48_000));
        assert_eq!(initial_cursor(&segment_rows(&t)), 0);
    }

    #[test]
    fn commit_action_creates_take_for_unnamed_segment() {
        let segment = SegmentId::starting_at(96_000);
        let action = commit_action(segment, None, "Bridge");
        assert!(matches!(
            action,
            Action::CreateTake { segment: s, name } if s == segment && name == "Bridge"
        ));
    }

    #[test]
    fn commit_action_renames_existing_take() {
        let t = timeline();
        let take = &t.takes()[0];
        let action = commit_action(SegmentId::starting_at(48_000), Some(take), "Verse 2");
        assert!(matches!(
            action,
            Action::RenameTake { take_id, name } if take_id == take.id && name == "Verse 2"
        ));
    }

    fn line_text(line: &Line) -> String {
        line.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn preview_collapses_merged_pair_into_one_row() {
        let t = timeline();
        let rows = segment_rows(&t);
        let plan = t
            .plan_merge(t.segment_id(1).unwrap(), MergeDirection::Above)
            .unwrap();

        let lines = preview_lines(&rows, &plan, &t);

        assert_eq!(lines.len(), rows.len() - 1);
        let merged = line_text(&lines[0]);
        assert!(merged.contains("0:00 – 0:02"), "{merged}");
        assert!(merged.contains("Verse"), "{merged}");
    }

    #[test]
    fn merge_message_prompts_until_a_target_is_picked() {
        let t = timeline();
        let rows = segment_rows(&t);
        let text = line_text(&merge_message(rows.get(1), None, &t));
        assert_eq!(text, "Merge \"Verse\" into…");
    }

    #[test]
    fn merge_message_names_the_replaced_take() {
        let mut t = timeline();
        t.create_take(t.segment_id(2).unwrap(), "Bridge".into());
        let plan = t
            .plan_merge(t.segment_id(1).unwrap(), MergeDirection::Below)
            .unwrap();
        let text = line_text(&merge_message(None, Some(&plan), &t));
        assert_eq!(text, "\"Bridge\" replaces \"Verse\"");
    }

    #[test]
    fn merge_message_reports_rebounce_span() {
        let t = timeline();
        let plan = t
            .plan_merge(t.segment_id(1).unwrap(), MergeDirection::Above)
            .unwrap();
        let text = line_text(&merge_message(None, Some(&plan), &t));
        assert_eq!(text, "\"Verse\" re-bounces as 0:00 – 0:02");
    }

    #[test]
    fn merge_message_for_unnamed_pair_names_the_marker() {
        let mut t = Timeline::new(SampleRate(48_000));
        for sample in [0, 48_000, 96_000] {
            t.mark(sample);
        }
        let plan = t
            .plan_merge(t.segment_id(0).unwrap(), MergeDirection::Below)
            .unwrap();
        let text = line_text(&merge_message(None, Some(&plan), &t));
        assert_eq!(text, "Removes the marker at 0:01");
    }

    fn editing_value(modal: &TakesModal) -> Option<&str> {
        match &modal.mode {
            Mode::Editing(input) => Some(input.value()),
            _ => None,
        }
    }

    #[test]
    fn naming_opens_editing_the_segment() {
        let t = timeline();
        let modal = TakesModal::naming(&t, 2);
        assert_eq!(modal.cursor, 2);
        assert_eq!(editing_value(&modal), Some(""));
    }

    #[test]
    fn naming_a_named_segment_prefills_for_rename() {
        let t = timeline();
        let modal = TakesModal::naming(&t, 3);
        assert_eq!(editing_value(&modal), Some("Chorus"));
    }

    #[test]
    fn finishing_a_quick_edit_closes_the_list() {
        let t = timeline();
        let mut modal = TakesModal::naming(&t, 2);
        assert!(matches!(modal.finish_edit(), ModalOutcome::Close));
    }

    #[test]
    fn finishing_an_edit_from_browse_stays_open() {
        let t = timeline();
        let mut modal = TakesModal::new(&t);
        modal.mode = Mode::Editing(TextInput::new());
        assert!(matches!(modal.finish_edit(), ModalOutcome::Stay));
        assert!(matches!(modal.mode, Mode::Browse));
    }

    #[test]
    fn playing_index_matches_the_row_with_the_same_span() {
        let t = timeline();
        let rows = segment_rows(&t);
        assert_eq!(playing_index(&rows, Some(&(48_000..96_000))), Some(1));
        assert_eq!(playing_index(&rows, Some(&(0..192_000))), None);
        assert_eq!(playing_index(&rows, None), None);
    }

    #[test]
    fn space_plays_the_cursor_row_or_stops_it_if_playing() {
        let segment = SegmentId::starting_at(96_000);
        assert!(matches!(
            space_action(2, segment, None),
            Action::PlaySegment { segment: s } if s == segment
        ));
        assert!(matches!(
            space_action(2, segment, Some(1)),
            Action::PlaySegment { segment: s } if s == segment
        ));
        assert!(matches!(
            space_action(2, segment, Some(2)),
            Action::StopPlayback
        ));
    }

    #[test]
    fn playing_row_shows_a_play_marker() {
        let t = timeline();
        let rows = segment_rows(&t);
        let playing = line_text(&row_line(&rows[1], &t, false, None, true));
        let idle = line_text(&row_line(&rows[1], &t, false, None, false));
        assert!(playing.contains('▶'), "{playing}");
        assert!(!idle.contains('▶'), "{idle}");
        assert_eq!(playing.chars().count(), idle.chars().count());
    }
}
