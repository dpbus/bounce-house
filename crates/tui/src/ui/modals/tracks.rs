use crossterm::event::{KeyCode, KeyEvent};
use ratatui::prelude::*;
use ratatui::widgets::{List, ListItem, ListState, Paragraph};

use bounce_core::app::App;
use bounce_core::availability::Kind;
use bounce_core::dispatch::Action;
use bounce_core::track::Track;

use crate::ui::ModalOutcome;
use crate::ui::input::send;
use crate::ui::view::View;
use crate::ui::widgets::{key_hint, key_hint_when, modal, truncate_with_ellipsis};

const NAME_WIDTH: usize = 32;
/// Names quoted in the delete question.
const MESSAGE_NAME_WIDTH: usize = 20;
const H_MARGIN: u16 = 4;
const V_MARGIN: u16 = 2;
/// Fits the delete question.
const CONTENT_WIDTH: u16 = 64 + H_MARGIN * 2;
const MAX_VISIBLE_ROWS: u16 = 16;
// margins + gap + message + hints
const CHROME_ROWS: u16 = V_MARGIN * 2 + 1 + 1 + 1;

/// A finished recording's tracks, opened by C in review, to delete one.
/// Its recording moves to the Trash; bounces already made keep it.
pub struct TracksModal {
    cursor: usize,
    confirming: bool,
}

impl TracksModal {
    pub fn new() -> Self {
        Self {
            cursor: 0,
            confirming: false,
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent, app: &mut App, view: &mut View) -> ModalOutcome {
        let Some(tracks) = app.session().map(|s| s.tracks().to_vec()) else {
            return ModalOutcome::Close;
        };
        if self.confirming {
            self.confirming = false;
            if key.code == KeyCode::Enter
                && let Some(track) = tracks.get(self.cursor)
            {
                send(Action::RemoveTrack(track.index), app, view);
                self.cursor = self.cursor.min(tracks.len().saturating_sub(2));
            }
            return ModalOutcome::Stay;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('c') | KeyCode::Char('C') => return ModalOutcome::Close,
            KeyCode::Up | KeyCode::Char('k') => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => {
                self.cursor = (self.cursor + 1).min(tracks.len().saturating_sub(1));
            }
            KeyCode::Backspace => match app.check(Kind::RemoveTrack) {
                Ok(()) => self.confirming = true,
                Err(why) => view.flash_refusal(why),
            },
            _ => {}
        }
        ModalOutcome::Stay
    }

    pub fn draw(&self, frame: &mut Frame, app: &App) {
        let Some(tracks) = app.session().map(|s| s.tracks()) else {
            return;
        };
        let list_height = (tracks.len() as u16).clamp(1, MAX_VISIBLE_ROWS);
        let inner = modal(frame, "Tracks", CONTENT_WIDTH, list_height + CHROME_ROWS);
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

        let items: Vec<ListItem> = tracks
            .iter()
            .enumerate()
            .map(|(i, track)| ListItem::new(row_line(track, i == self.cursor)))
            .collect();
        let mut state = ListState::default().with_selected(Some(self.cursor));
        frame.render_stateful_widget(List::new(items), chunks[0], &mut state);

        if self.confirming
            && let Some(track) = tracks.get(self.cursor)
        {
            let message = format!(
                "Delete \"{}\"? Its recording moves to the Trash.",
                truncate_with_ellipsis(&title(track), MESSAGE_NAME_WIDTH)
            );
            frame.render_widget(
                Paragraph::new(Line::styled(message, Style::default().fg(Color::Yellow))),
                chunks[2],
            );
        }
        let removable = app.check(Kind::RemoveTrack).is_ok();
        frame.render_widget(
            Paragraph::new(self.hints_line(removable)).centered(),
            chunks[3],
        );
    }

    fn hints_line(&self, removable: bool) -> Line<'static> {
        let mut spans = Vec::new();
        if self.confirming {
            spans.extend(key_hint("Enter", "delete  ", Color::Cyan));
            spans.extend(key_hint("any other key", "keep", Color::DarkGray));
        } else {
            spans.extend(key_hint_when(removable, "⌫", "delete  ", Color::Cyan));
            spans.extend(key_hint("Esc", "close", Color::Cyan));
        }
        Line::from(spans)
    }
}

fn title(track: &Track) -> String {
    track
        .label
        .clone()
        .unwrap_or_else(|| format!("Input {}", track.number()))
}

fn row_line(track: &Track, focused: bool) -> Line<'static> {
    let pointer = if focused { "▸ " } else { "  " };
    let name_style = if focused {
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
    };
    Line::from(vec![
        Span::styled(pointer, Style::default().fg(Color::Cyan)),
        Span::styled(
            format!("{:>3}  ", track.number()),
            Style::default().fg(Color::DarkGray),
        ),
        Span::styled(
            truncate_with_ellipsis(&title(track), NAME_WIDTH),
            name_style,
        ),
    ])
}
