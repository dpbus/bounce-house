use std::cell::Cell;

use chrono::Datelike;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::prelude::*;
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Padding, Paragraph};

use crate::app::App;
use crate::audio::DeviceInfo;
use crate::dispatch::{Action, dispatch};
use crate::session;
use crate::template::Template;
use crate::ui::footer::quit_prompt;
use crate::ui::input::Outcome;
use crate::ui::modals::session_picker::{SessionEntry, entry_line, error_message};
use crate::ui::widgets::{dim_status, key_hint, truncate_with_ellipsis};

const CONTENT_WIDTH: u16 = 64;
const LABEL_WIDTH: usize = 12;

const LOGO_ROWS: u16 = 5;

/// Figlet-style "BounceHouse" logo. Line 1 begins with a leading
/// space so the top underscores align over the body strokes; do not
/// add `\` line continuation here (that would strip the leading
/// whitespace off line 1).
const LOGO_ART: &str = " _____                     _____
| __  |___ _ _ ___ ___ ___|  |  |___ _ _ ___ ___
| __ -| . | | |   |  _| -_|     | . | | |_ -| -_|
|_____|___|___|_|_|___|___|__|__|___|___|___|___|
                                                 ";

const DECORATION: &str = "──── ♫ ────";
const TAGLINE: &str = "multitrack capture";
/// Where every run starts, and where Ctrl+N comes back to: start a
/// session from an input and template, or open a past one to review.
pub struct Home {
    devices: Vec<DeviceInfo>,
    device: usize,
    templates: Vec<Template>,
    template: Option<usize>,
    sessions: Vec<SessionEntry>,
    /// 0 is "New session"; then the sessions, newest first.
    cursor: usize,
    scroll_offset: Cell<usize>,
    message: Option<String>,
    confirm_quit: bool,
    /// The template the last session changed, while U can update it.
    offer: Option<String>,
}

impl Home {
    /// Offers the input and template remembered from last time, or
    /// `template` if one was given at launch.
    pub fn new(app: &App, template: Option<Template>) -> Self {
        let devices = DeviceInfo::list();
        let device = index_named(&devices, app.last_used.input.as_deref(), DeviceInfo::name);
        let mut templates = app.list_templates();
        let wanted = template
            .as_ref()
            .map(|t| t.name.clone())
            .or(app.last_used.template.clone());
        if let Some(t) = template
            && !templates.iter().any(|known| known.name == t.name)
        {
            templates.push(t);
        }
        let template = wanted.and_then(|name| templates.iter().position(|t| t.name == name));
        let (sessions, message) = match session::list(&app.settings) {
            Ok(sessions) => (sessions.iter().map(SessionEntry::from).collect(), None),
            Err(_) => (
                Vec::new(),
                Some("Couldn't read the sessions folder".to_string()),
            ),
        };
        Home {
            devices,
            device: device.unwrap_or(0),
            templates,
            template,
            sessions,
            cursor: 0,
            scroll_offset: Cell::new(0),
            message,
            confirm_quit: false,
            offer: app.template_offer.as_ref().map(|t| t.name.clone()),
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent, app: &mut App) -> Outcome {
        if std::mem::take(&mut self.confirm_quit) {
            self.message = None;
            if matches!(key.code, KeyCode::Enter | KeyCode::Char('y' | 'Y')) {
                return Outcome::Quit;
            }
            return Outcome::Continue;
        }
        self.message = None;
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => {
                self.cursor = (self.cursor + 1).min(self.sessions.len());
            }
            KeyCode::Char('d' | 'D') if !self.devices.is_empty() => {
                self.device = (self.device + 1) % self.devices.len();
            }
            KeyCode::Char('t' | 'T') => {
                self.template = next_template(self.template, self.templates.len());
            }
            KeyCode::Char('u' | 'U') if self.offer.is_some() => self.update_template(app),
            KeyCode::Enter => self.choose(app),
            KeyCode::Char('q' | 'Q') | KeyCode::Esc => match app.bounces_in_flight() {
                0 => return Outcome::Quit,
                n => {
                    self.confirm_quit = true;
                    self.message = Some(format!("{}  [Enter] quit", quit_prompt(n)));
                }
            },
            _ => {}
        }
        Outcome::Continue
    }

    fn update_template(&mut self, app: &mut App) {
        match app.update_template() {
            Ok(Some(name)) => {
                self.message = Some(format!("Updated template \u{201c}{name}\u{201d}"));
                let selected = self.selected_template().map(|t| t.name.clone());
                self.templates = app.list_templates();
                self.template =
                    selected.and_then(|n| self.templates.iter().position(|t| t.name == n));
                self.offer = None;
            }
            Ok(None) => self.offer = None,
            Err(_) => self.message = Some("Couldn't save the template".to_string()),
        }
    }

    fn selected_template(&self) -> Option<&Template> {
        self.template.and_then(|i| self.templates.get(i))
    }

    fn choose(&mut self, app: &mut App) {
        if self.cursor == 0 {
            match self.devices.get(self.device) {
                Some(input) => {
                    app.start_session(input, self.selected_template());
                }
                None => self.message = Some("No input device found".to_string()),
            }
            return;
        }
        let Some(entry) = self.sessions.get(self.cursor - 1) else {
            return;
        };
        if let Err(err) = dispatch(Action::OpenSession(entry.dir.clone()), app) {
            self.message = Some(error_message(&err).to_string());
        }
    }

    pub fn draw(&self, frame: &mut Frame) {
        let screen_block = Block::default()
            .borders(Borders::ALL)
            .padding(Padding::new(2, 2, 1, 1))
            .border_style(Style::default().fg(Color::Cyan));
        let inner = screen_block.inner(frame.area());
        frame.render_widget(screen_block, frame.area());

        let outer = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(0), Constraint::Length(1)])
            .split(inner);

        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),         // decoration above logo
                Constraint::Length(LOGO_ROWS), // logo
                Constraint::Length(1),         // tagline
                Constraint::Length(1),         // decoration
                Constraint::Length(1),         // spacer
                Constraint::Length(4),         // new session
                Constraint::Length(1),         // spacer
                Constraint::Length(1),         // "Recent sessions"
                Constraint::Min(1),            // session list
                Constraint::Length(1),         // message
                Constraint::Length(1),         // hints
            ])
            .split(outer[0]);

        let dim = Color::DarkGray;
        render_centered_line(frame, chunks[0], DECORATION, dim);
        draw_logo(frame, chunks[1]);
        render_centered_line(frame, chunks[2], TAGLINE, Color::Cyan);
        render_centered_line(frame, chunks[3], DECORATION, dim);

        let column = |area: Rect| center_rect(area, CONTENT_WIDTH, area.height);
        frame.render_widget(Paragraph::new(self.new_session_lines()), column(chunks[5]));
        frame.render_widget(
            Paragraph::new(Line::styled("Recent sessions", Style::default().fg(dim))),
            column(chunks[7]),
        );
        self.draw_sessions(frame, column(chunks[8]));
        if let Some(message) = &self.message {
            frame.render_widget(
                Paragraph::new(Line::styled(
                    message.clone(),
                    Style::default().fg(Color::Yellow),
                ))
                .centered(),
                chunks[9],
            );
        }
        frame.render_widget(Paragraph::new(hints()).centered(), chunks[10]);
        render_centered_line(frame, outer[1], &status_bar_text(), dim);
    }

    fn new_session_lines(&self) -> Vec<Line<'static>> {
        let focused = self.cursor == 0;
        let pointer = if focused { "▸ " } else { "  " };
        let title_style = if focused {
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };
        let input = self
            .devices
            .get(self.device)
            .map_or_else(|| "no input device found".to_string(), device_label);
        let template = self
            .selected_template()
            .map_or_else(|| "none".to_string(), |t| t.name.clone());
        let mut lines = vec![
            Line::from(vec![
                Span::styled(pointer, Style::default().fg(Color::Cyan)),
                Span::styled("New session", title_style),
            ]),
            setting_line("Input", input, "D"),
            setting_line("Template", template, "T"),
        ];
        if let Some(name) = &self.offer {
            lines.push(offer_line(name));
        }
        lines
    }

    fn draw_sessions(&self, frame: &mut Frame, area: Rect) {
        if self.sessions.is_empty() {
            frame.render_widget(Paragraph::new(dim_status("No saved sessions yet.")), area);
            return;
        }
        let items: Vec<ListItem> = self
            .sessions
            .iter()
            .enumerate()
            .map(|(i, entry)| ListItem::new(entry_line(entry, self.cursor == i + 1, false)))
            .collect();
        let mut state = ListState::default()
            .with_selected(self.cursor.checked_sub(1))
            .with_offset(self.scroll_offset.get());
        frame.render_stateful_widget(List::new(items), area, &mut state);
        self.scroll_offset.set(state.offset());
    }
}

fn setting_line(label: &str, value: String, key: &str) -> Line<'static> {
    const INDENT: &str = "    ";
    let hint_width = key.len() + " change".len() + 2;
    let budget = CONTENT_WIDTH as usize - INDENT.len() - LABEL_WIDTH - hint_width - 2;
    let value = truncate_with_ellipsis(&value, budget);
    let mut spans = vec![
        Span::raw(INDENT),
        Span::styled(
            format!("{label:<LABEL_WIDTH$}"),
            Style::default().fg(Color::DarkGray),
        ),
        Span::raw(format!("{value}  ")),
    ];
    spans.extend(key_hint(key, "change", Color::Cyan));
    Line::from(spans)
}

fn offer_line(name: &str) -> Line<'static> {
    let name = truncate_with_ellipsis(name, 24);
    let mut spans = vec![
        Span::raw("    "),
        Span::styled(
            format!("Last session changed \u{201c}{name}\u{201d}  "),
            Style::default().fg(Color::Yellow),
        ),
    ];
    spans.extend(key_hint("U", "update template", Color::Cyan));
    Line::from(spans)
}

fn device_label(device: &DeviceInfo) -> String {
    format!(
        "{} · {} in · {} kHz",
        device.name(),
        device.input_channel_count(),
        device.input_sample_rate().0 / 1000
    )
}

fn hints() -> Line<'static> {
    let mut spans = Vec::new();
    spans.extend(key_hint("↑↓", "move  ", Color::Cyan));
    spans.extend(key_hint("Enter", "start or open  ", Color::Cyan));
    spans.extend(key_hint("D", "input  ", Color::Cyan));
    spans.extend(key_hint("T", "template  ", Color::Cyan));
    spans.extend(key_hint("Q", "quit", Color::Cyan));
    Line::from(spans)
}

/// Where the item called `name` is, if it's still there.
fn index_named<T>(items: &[T], name: Option<&str>, name_of: fn(&T) -> &str) -> Option<usize> {
    let name = name?;
    items.iter().position(|item| name_of(item) == name)
}

/// None, then each template in turn, then None again.
fn next_template(current: Option<usize>, count: usize) -> Option<usize> {
    match current {
        None if count > 0 => Some(0),
        Some(i) if i + 1 < count => Some(i + 1),
        _ => None,
    }
}

fn render_centered_line(frame: &mut Frame, area: Rect, text: &str, color: Color) {
    let line = Line::from(Span::styled(text.to_string(), Style::default().fg(color)));
    frame.render_widget(Paragraph::new(line).alignment(Alignment::Center), area);
}

fn status_bar_text() -> String {
    format!(
        "bounce-house v{}  ·  © {} Pixel Bus",
        env!("CARGO_PKG_VERSION"),
        chrono::Local::now().year(),
    )
}

fn center_rect(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    )
}

fn draw_logo(frame: &mut Frame, area: Rect) {
    // Pad each line to the logo's max width so per-line centering
    // doesn't shift shorter lines (e.g. the row containing only the
    // capital letters' top edges) horizontally relative to the rest.
    let max_width = LOGO_ART
        .lines()
        .map(|l| l.chars().count())
        .max()
        .unwrap_or(0);
    let lines: Vec<Line> = LOGO_ART
        .lines()
        .map(|line| {
            let pad = max_width.saturating_sub(line.chars().count());
            let padded = format!("{line}{}", " ".repeat(pad));
            Line::from(Span::styled(padded, Style::default().fg(Color::Cyan)))
        })
        .collect();
    frame.render_widget(Paragraph::new(lines).alignment(Alignment::Center), area);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_cycle_through_none() {
        assert_eq!(next_template(None, 2), Some(0));
        assert_eq!(next_template(Some(0), 2), Some(1));
        assert_eq!(next_template(Some(1), 2), None);
        assert_eq!(next_template(None, 0), None);
    }

    #[test]
    fn the_remembered_item_is_found_by_name() {
        let names = ["Built-in".to_string(), "Apollo".to_string()];
        assert_eq!(index_named(&names, Some("Apollo"), String::as_str), Some(1));
        assert_eq!(index_named(&names, Some("Gone"), String::as_str), None);
        assert_eq!(index_named(&names, None, String::as_str), None);
    }
}
