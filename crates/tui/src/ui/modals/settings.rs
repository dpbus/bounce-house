use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::prelude::*;
use ratatui::widgets::Paragraph;

use bounce_core::app::App;
use bounce_core::disk_space;
use bounce_core::dispatch::{Action, dispatch};
use bounce_core::paths::{self, Completion, tilde};
use bounce_core::session;
use bounce_core::settings::Settings;

use crate::ui::ModalOutcome;
use crate::ui::text_input::TextInput;
use crate::ui::widgets::{input_with_cursor, key_hint, modal, truncate_with_ellipsis};

/// The three folders, in the order they're listed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Folder {
    Sessions,
    Bounces,
    Templates,
}

const FOLDERS: [Folder; 3] = [Folder::Sessions, Folder::Bounces, Folder::Templates];
const LABEL_WIDTH: usize = 11;
/// Darker than the labels, so each note reads as small print under
/// its folder.
const NOTE_GRAY: Color = Color::Indexed(240);
const CONTENT_WIDTH: u16 = 72;
// 2 rows per folder, then gap, message, error, gap, hints, plus margins.
const CONTENT_HEIGHT: u16 = FOLDERS.len() as u16 * 2 + 5 + 2;

impl Folder {
    fn label(self) -> &'static str {
        match self {
            Folder::Sessions => "Sessions",
            Folder::Bounces => "Bounces",
            Folder::Templates => "Templates",
        }
    }
}

/// Settings: for now, where sessions record to, bounces go, and
/// templates are kept. Tab completes folder names; each folder says
/// whether it's there and how much room it has.
pub struct SettingsModal {
    bufs: [TextInput; 3],
    focused: usize,
    /// The sessions folder as it was, and how many sessions are in it.
    sessions_dir: PathBuf,
    sessions_there: usize,
    /// Names Tab found for the focused folder, until the next key.
    matches: Option<Vec<String>>,
    /// Whether each folder is there and its room, worked out after each
    /// key rather than every frame, since a sleeping disk is slow to ask.
    notes: [Line<'static>; 3],
    error: Option<String>,
}

impl SettingsModal {
    pub fn new(settings: &Settings) -> Self {
        let mut modal = Self {
            bufs: [
                TextInput::with_value(&tilde(&settings.sessions_dir)),
                TextInput::with_value(&tilde(&settings.bounces_dir)),
                TextInput::with_value(&tilde(&settings.templates_dir)),
            ],
            focused: 0,
            sessions_dir: settings.sessions_dir.clone(),
            sessions_there: session::list(settings).map_or(0, |s| s.len()),
            matches: None,
            notes: Default::default(),
            error: None,
        };
        modal.update_notes();
        modal
    }

    fn update_notes(&mut self) {
        for (i, folder) in FOLDERS.iter().enumerate() {
            let path = paths::expand_home_dir(self.bufs[i].value().trim());
            self.notes[i] = folder_note(&path, *folder != Folder::Templates);
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent, app: &mut App) -> ModalOutcome {
        let matches = self.matches.take();
        match key.code {
            KeyCode::Esc => return ModalOutcome::Close,
            KeyCode::Down => self.focused = (self.focused + 1) % FOLDERS.len(),
            KeyCode::Up => self.focused = (self.focused + FOLDERS.len() - 1) % FOLDERS.len(),
            KeyCode::Tab => self.complete(matches),
            KeyCode::Enter => {
                let folders = Action::SetFolders {
                    sessions: self.bufs[0].value().to_string(),
                    bounces: self.bufs[1].value().to_string(),
                    templates: self.bufs[2].value().to_string(),
                };
                match dispatch(folders, app) {
                    Ok(()) => return ModalOutcome::Close,
                    Err(e) => self.error = Some(e.to_string()),
                }
            }
            _ => {
                self.error = None;
                self.bufs[self.focused].handle_edit_key(key);
            }
        }
        self.update_notes();
        ModalOutcome::Stay
    }

    /// Completes the focused folder. With several matches, a second
    /// Tab keeps showing them.
    fn complete(&mut self, shown: Option<Vec<String>>) {
        let input = &mut self.bufs[self.focused];
        match paths::complete_folder(input.value()) {
            Completion::None => {}
            Completion::One(path) => *input = TextInput::with_value(&path),
            Completion::Many { typed, names } => {
                if typed != input.value() || shown.is_none() {
                    *input = TextInput::with_value(&typed);
                }
                self.matches = Some(names);
            }
        }
    }

    pub fn draw(&self, frame: &mut Frame) {
        let inner = modal(frame, "Settings", CONTENT_WIDTH, CONTENT_HEIGHT);
        let width = inner.width.saturating_sub(2) as usize;
        let mut lines = Vec::new();
        for (i, folder) in FOLDERS.iter().enumerate() {
            let focused = i == self.focused;
            lines.push(field_line(folder.label(), &self.bufs[i], focused));
            let note = match &self.matches {
                Some(names) if focused => Line::styled(
                    truncate_with_ellipsis(&names.join("  "), width.saturating_sub(LABEL_WIDTH)),
                    Style::default().fg(Color::Cyan),
                ),
                _ => self.notes[i].clone(),
            };
            let style = note.style;
            let mut indented = vec![Span::raw(" ".repeat(LABEL_WIDTH))];
            indented.extend(note.spans.into_iter().map(|span| span.patch_style(style)));
            lines.push(Line::from(indented));
        }
        lines.push(Line::default());
        lines.push(self.message_line(width));
        lines.push(match &self.error {
            Some(error) => Line::styled(error.clone(), Style::default().fg(Color::Red)),
            None => Line::default(),
        });
        lines.push(Line::default());
        lines.push(hints_line().centered());
        let area = inner.inner(Margin::new(1, 1));
        frame.render_widget(Paragraph::new(lines), area);
    }

    /// Says what happens to sessions already recorded.
    fn message_line(&self, width: usize) -> Line<'static> {
        let typed = paths::expand_home_dir(self.bufs[0].value().trim());
        let moved = typed != self.sessions_dir && !self.sessions_dir.as_os_str().is_empty();
        let text = match (moved, self.sessions_there) {
            (true, 0) | (false, _) => {
                return Line::styled(
                    "Sessions started from now on use these.",
                    Style::default().fg(Color::DarkGray),
                );
            }
            (true, 1) => format!("1 session stays in {}", tilde(&self.sessions_dir)),
            (true, n) => format!("{n} sessions stay in {}", tilde(&self.sessions_dir)),
        };
        Line::styled(
            truncate_with_ellipsis(&text, width),
            Style::default().fg(Color::Yellow),
        )
    }
}

/// Whether `path` is there, and, where audio goes, how much room its
/// disk has.
fn folder_note(path: &Path, with_room: bool) -> Line<'static> {
    let dim = Style::default().fg(NOTE_GRAY);
    if path.as_os_str().is_empty() {
        return Line::styled("needs a folder", Style::default().fg(Color::Yellow));
    }
    if path.exists() && !path.is_dir() {
        return Line::styled(
            "that's a file, not a folder",
            Style::default().fg(Color::Yellow),
        );
    }
    let there = if path.is_dir() {
        "exists"
    } else {
        "will be created"
    };
    match with_room.then(|| disk_space::free_bytes(path)).flatten() {
        Some(free) => Line::styled(format!("{there} · {} free", size(free)), dim),
        None => Line::styled(there, dim),
    }
}

fn size(bytes: u64) -> String {
    let gb = bytes as f64 / 1e9;
    if gb >= 1000.0 {
        format!("{:.1} TB", gb / 1000.0)
    } else {
        format!("{gb:.0} GB")
    }
}

fn field_line(label: &'static str, input: &TextInput, focused: bool) -> Line<'static> {
    let label_style = if focused {
        Style::default().fg(Color::Yellow)
    } else {
        Style::default().fg(Color::DarkGray)
    };
    let mut spans = vec![Span::styled(format!("{label:<LABEL_WIDTH$}"), label_style)];
    if focused {
        spans.extend(input_with_cursor(input, Style::default()));
    } else {
        spans.push(Span::raw(input.value().to_string()));
    }
    Line::from(spans)
}

fn hints_line() -> Line<'static> {
    let mut spans = Vec::new();
    spans.extend(key_hint("↑↓", "move  ", Color::Cyan));
    spans.extend(key_hint("Tab", "complete  ", Color::Cyan));
    spans.extend(key_hint("Enter", "save  ", Color::Cyan));
    spans.extend(key_hint("Esc", "cancel", Color::Cyan));
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_reads_in_gigabytes_then_terabytes() {
        assert_eq!(size(274_400_000_000), "274 GB");
        assert_eq!(size(1_230_000_000_000), "1.2 TB");
    }
}
