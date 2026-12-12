use std::cell::Cell;
use std::io;
use std::path::PathBuf;

use chrono::{DateTime, Local};

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::prelude::*;
use ratatui::widgets::{List, ListItem, ListState, Paragraph};

use bounce_core::app::{App, AppError};
use bounce_core::availability::Unavailable;
use bounce_core::dispatch::{Action, dispatch};
use bounce_core::session::{self, Session};
use bounce_core::timeline::BounceStatus;

use crate::ui::ModalOutcome;
use crate::ui::view::View;
use crate::ui::widgets::{
    dim_status, hmmss, key_hint, modal, session_label, truncate_with_ellipsis,
};

const WHEN_WIDTH: usize = 20;
const LENGTH_WIDTH: usize = 9;
const TAKES_WIDTH: usize = 10;
const TEMPLATE_WIDTH: usize = 14;
const H_MARGIN: u16 = 4;
const V_MARGIN: u16 = 2;
// pointer(2) + when + gap(2) + length + gap(2) + takes + gap(2) + template
// + gap(2) + "open"(4)
const ROW_WIDTH: u16 = 2
    + WHEN_WIDTH as u16
    + 2
    + LENGTH_WIDTH as u16
    + 2
    + TAKES_WIDTH as u16
    + 2
    + TEMPLATE_WIDTH as u16
    + 2
    + 4;
const CONTENT_WIDTH: u16 = ROW_WIDTH + H_MARGIN * 2;
const MAX_VISIBLE_ROWS: u16 = 16;
// margins + gap + message + hints
const CHROME_ROWS: u16 = V_MARGIN * 2 + 1 + 1 + 1;

/// Saved sessions, newest first. Enter swaps the chosen one in for
/// review: naming, merging and playing its takes.
pub struct SessionPickerModal {
    entries: Vec<SessionEntry>,
    cursor: usize,
    /// `Cell` so `draw(&self)` can persist the list's scroll position.
    scroll_offset: Cell<usize>,
    /// Why the last Enter didn't open anything.
    error: Option<&'static str>,
}

pub struct SessionEntry {
    pub dir: PathBuf,
    pub bounces: PathBuf,
    pub created: Option<DateTime<Local>>,
    when: String,
    length: String,
    takes: String,
    template: String,
    pub take_summaries: Vec<TakeSummary>,
}

/// A take as the home screen previews it.
pub struct TakeSummary {
    pub name: String,
    pub length: String,
    pub color_index: u8,
    pub bounce_status: BounceStatus,
}

impl SessionPickerModal {
    pub fn new(app: &App) -> Self {
        let (entries, error) = match session::list(app.settings()) {
            Ok(sessions) => (sessions.iter().map(SessionEntry::from).collect(), None),
            Err(_) => (Vec::new(), Some("Couldn't read the sessions folder")),
        };
        Self {
            entries,
            cursor: 0,
            scroll_offset: Cell::new(0),
            error,
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent, app: &mut App, _view: &mut View) -> ModalOutcome {
        match key.code {
            KeyCode::Esc => return ModalOutcome::Close,
            KeyCode::Up | KeyCode::Char('k') => {
                self.cursor = self.cursor.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.cursor = (self.cursor + 1).min(self.entries.len().saturating_sub(1));
            }
            KeyCode::Enter => {
                let Some(entry) = self.entries.get(self.cursor) else {
                    return ModalOutcome::Stay;
                };
                match dispatch(Action::OpenSession(entry.dir.clone()), app) {
                    Ok(()) => return ModalOutcome::Close,
                    Err(err) => self.error = Some(error_message(&err)),
                }
            }
            _ => {}
        }
        ModalOutcome::Stay
    }

    pub fn draw(&self, frame: &mut Frame, app: &App) {
        let list_height = (self.entries.len() as u16).clamp(1, MAX_VISIBLE_ROWS);
        let inner = modal(
            frame,
            "Open session",
            CONTENT_WIDTH,
            list_height + CHROME_ROWS,
        );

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

        if self.entries.is_empty() {
            frame.render_widget(
                Paragraph::new(dim_status("No saved sessions yet.")),
                chunks[0],
            );
        } else {
            let items: Vec<ListItem> = self
                .entries
                .iter()
                .enumerate()
                .map(|(i, entry)| {
                    let is_open = app.session().is_some_and(|s| s.dir() == entry.dir);
                    ListItem::new(entry_line(entry, i == self.cursor, is_open))
                })
                .collect();
            let mut state = ListState::default()
                .with_selected(Some(self.cursor))
                .with_offset(self.scroll_offset.get());
            frame.render_stateful_widget(List::new(items), chunks[0], &mut state);
            self.scroll_offset.set(state.offset());
        }

        if let Some(error) = self.error {
            frame.render_widget(
                Paragraph::new(Line::styled(error, Style::default().fg(Color::Yellow))).centered(),
                chunks[2],
            );
        }

        let mut hints = Vec::new();
        hints.extend(key_hint("↑↓", "move  ", Color::Cyan));
        hints.extend(key_hint("Enter", "open  ", Color::Cyan));
        hints.extend(key_hint("Esc", "close", Color::Cyan));
        frame.render_widget(Paragraph::new(Line::from(hints)).centered(), chunks[3]);
    }
}

impl From<&Session> for SessionEntry {
    fn from(session: &Session) -> Self {
        let takes = session.timeline().takes().len();
        Self {
            dir: session.dir().to_path_buf(),
            bounces: session.files().bounces().to_path_buf(),
            created: session.created_at(),
            when: truncate_with_ellipsis(&session_label(session), WHEN_WIDTH),
            template: truncate_with_ellipsis(session.template().unwrap_or(""), TEMPLATE_WIDTH),
            length: session.end_sample().map_or_else(
                || "unfinished".to_string(),
                |end| hmmss(session.timeline().secs_at(end)),
            ),
            takes: match takes {
                1 => "1 take".to_string(),
                n => format!("{n} takes"),
            },
            take_summaries: session
                .timeline()
                .takes()
                .iter()
                .map(|take| TakeSummary {
                    name: take.name.clone(),
                    length: hmmss(
                        session
                            .timeline()
                            .duration_secs(take.start_sample, take.end_sample),
                    ),
                    color_index: take.color_index,
                    bounce_status: take.bounce_status,
                })
                .collect(),
        }
    }
}

pub fn error_message(err: &AppError) -> &'static str {
    match err {
        AppError::Unavailable(Unavailable::NotWhileRecording) => "Stop recording first",
        AppError::Unavailable(_) => "Couldn't open that session",
        AppError::SessionUnreadable(e) if e.kind() == io::ErrorKind::InvalidData => {
            "That session's file is damaged"
        }
        AppError::SessionUnreadable(_) | AppError::InputUnavailable(_) | AppError::Io(_) => {
            "Couldn't read that session"
        }
    }
}

pub fn entry_line(entry: &SessionEntry, focused: bool, is_open: bool) -> Line<'static> {
    let pointer = if focused { "▸ " } else { "  " };
    let when_style = if focused {
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
    };
    let dim = Style::default().fg(Color::DarkGray);
    let mut spans = vec![
        Span::styled(pointer, Style::default().fg(Color::Cyan)),
        Span::styled(format!("{:<WHEN_WIDTH$}  ", entry.when), when_style),
        Span::styled(format!("{:>LENGTH_WIDTH$}  ", entry.length), dim),
        Span::styled(format!("{:<TAKES_WIDTH$}  ", entry.takes), dim),
        Span::styled(format!("{:<TEMPLATE_WIDTH$}  ", entry.template), dim),
    ];
    if is_open {
        spans.push(Span::styled("open", Style::default().fg(Color::Green)));
    }
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_message_explains_why_it_cant_open() {
        let err = AppError::Unavailable(Unavailable::NotWhileRecording);
        assert_eq!(error_message(&err), "Stop recording first");
        let io_err = AppError::Io(io::ErrorKind::PermissionDenied.into());
        assert_eq!(error_message(&io_err), "Couldn't read that session");
    }

    #[test]
    fn error_message_tells_damaged_from_missing() {
        let unreadable = |kind: io::ErrorKind| AppError::SessionUnreadable(kind.into());
        assert_eq!(
            error_message(&unreadable(io::ErrorKind::InvalidData)),
            "That session's file is damaged"
        );
        assert_eq!(
            error_message(&unreadable(io::ErrorKind::NotFound)),
            "Couldn't read that session"
        );
    }
}
