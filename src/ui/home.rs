use std::cell::Cell;
use std::path::{Path, PathBuf};

use chrono::Datelike;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::prelude::*;
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Padding, Paragraph};

use crate::app::App;
use crate::audio::DeviceInfo;
use crate::channel::Channel;
use crate::dispatch::{Action, dispatch};
use crate::session;
use crate::template::Template;
use crate::ui::footer::quit_prompt;
use crate::ui::input::Outcome;
use crate::ui::modals::session_picker::{SessionEntry, TakeSummary, entry_line, error_message};
use crate::ui::widgets::{
    bounce_status_span, dim_status, key_hint, take_color, truncate_with_ellipsis,
};

const LABEL_WIDTH: usize = 12;
const PANEL_GAP: u16 = 2;
/// Widest a panel grows on a big terminal.
const MAX_PANEL_WIDTH: u16 = 72;
/// Narrower than this and the panels stack instead.
const MIN_PANEL_WIDTH: u16 = 44;
const PANEL_HEIGHT: u16 = 20;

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
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    New,
    Open,
}

/// A row of the New session panel.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Row {
    Input,
    Template,
    UpdateTemplate,
    Start,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Input,
    Template,
}

/// A list of inputs or templates open in the New session panel.
struct Choosing {
    field: Field,
    cursor: usize,
    scroll_offset: Cell<usize>,
}

/// Where every run starts, and where Ctrl+N comes back to: start a
/// session from an input and template, or open a past one to review.
pub struct Home {
    devices: Vec<DeviceInfo>,
    device: usize,
    templates: Vec<Template>,
    template: Option<usize>,
    templates_dir: PathBuf,
    /// Newest first.
    sessions: Vec<SessionEntry>,
    side: Side,
    row: Row,
    choosing: Option<Choosing>,
    cursor: usize,
    scroll_offset: Cell<usize>,
    message: Option<String>,
    confirm_quit: bool,
    /// The template the last session changed, while it can be updated.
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
            .map(Template::key)
            .or(app.last_used.template.clone());
        if let Some(t) = template
            && !templates.iter().any(|known| known.file == t.file)
        {
            templates.push(t);
        }
        let template = wanted.and_then(|key| find_template(&templates, &key));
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
            templates_dir: app.settings.templates_dir.clone(),
            sessions,
            side: Side::New,
            row: Row::Start,
            choosing: None,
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
        if self.choosing.is_some() {
            self.handle_choosing_key(key);
            return Outcome::Continue;
        }
        match key.code {
            KeyCode::Left | KeyCode::Char('h') => self.side = Side::New,
            KeyCode::Right | KeyCode::Char('l') if !self.sessions.is_empty() => {
                self.side = Side::Open;
            }
            KeyCode::Up | KeyCode::Char('k') => self.move_by(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_by(1),
            KeyCode::Enter => match self.side {
                Side::New => self.activate(app),
                Side::Open => self.open(app),
            },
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

    fn handle_choosing_key(&mut self, key: KeyEvent) {
        let count = self.choice_count();
        let Some(choosing) = &mut self.choosing else {
            return;
        };
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => choosing.cursor = choosing.cursor.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => {
                choosing.cursor = (choosing.cursor + 1).min(count.saturating_sub(1));
            }
            KeyCode::Enter => {
                let (field, cursor) = (choosing.field, choosing.cursor);
                match field {
                    Field::Input => self.device = cursor,
                    Field::Template => self.template = cursor.checked_sub(1),
                }
                self.choosing = None;
            }
            KeyCode::Esc | KeyCode::Char('q' | 'Q') => self.choosing = None,
            _ => {}
        }
    }

    fn move_by(&mut self, step: isize) {
        match self.side {
            Side::New => {
                let rows = self.rows();
                let at = rows.iter().position(|r| *r == self.row).unwrap_or(0);
                let to = at.saturating_add_signed(step).min(rows.len() - 1);
                self.row = rows[to];
            }
            Side::Open => {
                let last = self.sessions.len().saturating_sub(1);
                self.cursor = self.cursor.saturating_add_signed(step).min(last);
            }
        }
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = vec![Row::Input, Row::Template];
        if self.offer.is_some() {
            rows.push(Row::UpdateTemplate);
        }
        rows.push(Row::Start);
        rows
    }

    fn activate(&mut self, app: &mut App) {
        match self.row {
            Row::Input if self.devices.is_empty() => {
                self.message = Some("No input device found".to_string());
            }
            Row::Input => self.choose(Field::Input, self.device),
            Row::Template => self.choose(Field::Template, self.template.map_or(0, |i| i + 1)),
            Row::UpdateTemplate => self.update_template(app),
            Row::Start => match self.devices.get(self.device) {
                Some(input) => {
                    if let Err(err) = app.start_session(input, self.selected_template()) {
                        self.message = Some(format!("Couldn't open {}: {err}", input.name()));
                        self.refresh_devices();
                    }
                }
                None => self.message = Some("No input device found".to_string()),
            },
        }
    }

    /// Lists the inputs again, keeping the chosen one if it's still there.
    fn refresh_devices(&mut self) {
        let chosen = self.devices.get(self.device).map(|d| d.name().to_string());
        self.devices = DeviceInfo::list();
        self.device = index_named(&self.devices, chosen.as_deref(), DeviceInfo::name).unwrap_or(0);
    }

    fn choose(&mut self, field: Field, cursor: usize) {
        self.choosing = Some(Choosing {
            field,
            cursor,
            scroll_offset: Cell::new(0),
        });
    }

    /// How many items the open list has. Templates start with "none".
    fn choice_count(&self) -> usize {
        match self.choosing.as_ref().map(|c| c.field) {
            Some(Field::Input) => self.devices.len(),
            Some(Field::Template) => self.templates.len() + 1,
            None => 0,
        }
    }

    fn update_template(&mut self, app: &mut App) {
        match app.update_template() {
            Ok(Some(name)) => {
                self.message = Some(format!("Updated template \u{201c}{name}\u{201d}"));
                let selected = self.selected_template().map(Template::key);
                let extra: Vec<Template> = self
                    .templates
                    .iter()
                    .filter(|t| !in_dir(t, &self.templates_dir))
                    .cloned()
                    .collect();
                self.templates = app.list_templates();
                self.templates.extend(extra);
                self.template = selected.and_then(|key| find_template(&self.templates, &key));
                self.offer = None;
                self.row = Row::Start;
            }
            Ok(None) => {
                self.offer = None;
                self.row = Row::Start;
            }
            Err(_) => self.message = Some("Couldn't save the template".to_string()),
        }
    }

    /// What the chosen template arms on `device`, and a warning if it
    /// was saved on a different interface.
    fn template_details(&self, device: Option<&DeviceInfo>) -> Vec<(String, Color)> {
        let Some(template) = self.selected_template() else {
            return vec![(
                "Nothing armed: arm channels after starting".into(),
                Color::DarkGray,
            )];
        };
        let inputs = device.map_or(u16::MAX, DeviceInfo::input_channel_count);
        let (here, missing): (Vec<_>, Vec<_>) =
            template.scene.armed().partition(|c| c.index < inputs);
        let mut details = Vec::new();
        if here.is_empty() {
            details.push(("Arms nothing on this input".into(), Color::Yellow));
        } else {
            let names: Vec<String> = here.iter().map(|c| channel_name(c)).collect();
            let count = match device {
                Some(d) => format!(" ({} of {})", here.len(), d.input_channel_count()),
                None => String::new(),
            };
            details.push((format!("Arms {}{count}", names.join(", ")), Color::Reset));
        }
        if device.is_some_and(|d| d.name() != template.device_name) {
            details.push((format!("Saved on {}", template.device_name), Color::Yellow));
        }
        if !missing.is_empty() {
            let names: Vec<String> = missing.iter().map(|c| channel_name(c)).collect();
            details.push((format!("Won't record {}", names.join(", ")), Color::Yellow));
        }
        details
    }

    /// Its name, and where it is if it's not in the templates folder.
    fn template_label(&self, template: &Template) -> String {
        match &template.file {
            Some(file) if !in_dir(template, &self.templates_dir) => {
                format!("{} · {}", template.name, tilde(file))
            }
            _ => template.name.clone(),
        }
    }

    fn selected_template(&self) -> Option<&Template> {
        self.template.and_then(|i| self.templates.get(i))
    }

    fn open(&mut self, app: &mut App) {
        let Some(entry) = self.sessions.get(self.cursor) else {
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
                Constraint::Max(PANEL_HEIGHT), // panels
                Constraint::Length(1),         // message
                Constraint::Length(1),         // hints
                Constraint::Min(0),            // rest
            ])
            .split(outer[0]);

        let dim = Color::DarkGray;
        render_centered_line(frame, chunks[0], DECORATION, dim);
        draw_logo(frame, chunks[1]);
        render_centered_line(frame, chunks[2], TAGLINE, Color::Cyan);
        render_centered_line(frame, chunks[3], DECORATION, dim);

        let (new_area, open_area) = panel_areas(chunks[5]);
        self.draw_new_session(frame, new_area);
        self.draw_sessions(frame, open_area);
        if let Some(message) = &self.message {
            frame.render_widget(
                Paragraph::new(Line::styled(
                    message.clone(),
                    Style::default().fg(Color::Yellow),
                ))
                .centered(),
                chunks[6],
            );
        }
        frame.render_widget(Paragraph::new(self.hints()).centered(), chunks[7]);
        render_centered_line(frame, outer[1], &status_bar_text(), dim);
    }

    /// Draws a panel's frame, highlighted when it has focus, and
    /// returns its inside.
    fn panel(&self, frame: &mut Frame, area: Rect, title: &str, side: Side) -> Rect {
        let focused = self.side == side;
        let (border, title_style) = if focused {
            let cyan = Style::default().fg(Color::Cyan);
            (cyan, cyan.add_modifier(Modifier::BOLD))
        } else {
            let dim = Style::default().fg(Color::DarkGray);
            (dim, dim)
        };
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(border)
            .title(Span::styled(format!(" {title} "), title_style))
            .padding(Padding::new(1, 1, 1, 0));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        inner
    }

    fn draw_new_session(&self, frame: &mut Frame, area: Rect) {
        if let Some(choosing) = &self.choosing {
            let title = match choosing.field {
                Field::Input => "New session › Input",
                Field::Template => "New session › Template",
            };
            let inner = self.panel(frame, area, title, Side::New);
            let labels: Vec<String> = match choosing.field {
                Field::Input => self.devices.iter().map(device_label).collect(),
                Field::Template => std::iter::once("none".to_string())
                    .chain(self.templates.iter().map(|t| self.template_label(t)))
                    .collect(),
            };
            let items: Vec<ListItem> = labels
                .iter()
                .enumerate()
                .map(|(i, label)| {
                    let width = (inner.width as usize).saturating_sub(2);
                    ListItem::new(pointer_line(
                        &truncate_with_ellipsis(label, width),
                        i == choosing.cursor,
                    ))
                })
                .collect();
            let total = items.len();
            let offset = draw_list(
                frame,
                inner,
                items,
                choosing.cursor,
                &choosing.scroll_offset,
            );
            draw_more(frame, area, offset, inner.height as usize, total);
            return;
        }
        let inner = self.panel(frame, area, "New session", Side::New);
        let width = inner.width as usize;
        let device = self.devices.get(self.device);
        let input = device.map_or_else(
            || "no input device found".to_string(),
            |d| d.name().to_string(),
        );
        let template = self
            .selected_template()
            .map_or_else(|| "none".to_string(), |t| self.template_label(t));
        let focused = |row| self.side == Side::New && self.row == row;
        let mut lines = vec![setting_line("Input", &input, focused(Row::Input), width)];
        if let Some(device) = device {
            lines.push(detail_line(&input_details(device), Color::DarkGray, width));
        }
        lines.push(Line::default());
        lines.push(setting_line(
            "Template",
            &template,
            focused(Row::Template),
            width,
        ));
        lines.extend(
            self.template_details(device)
                .into_iter()
                .map(|(text, color)| detail_line(&text, color, width)),
        );
        if let Some(name) = &self.offer {
            lines.push(offer_line(name, focused(Row::UpdateTemplate), width));
        }
        lines.push(Line::default());
        lines.push(pointer_line("Start session", focused(Row::Start)));
        frame.render_widget(Paragraph::new(lines), inner);
    }

    fn draw_sessions(&self, frame: &mut Frame, area: Rect) {
        let inner = self.panel(frame, area, "Open session", Side::Open);
        if self.sessions.is_empty() {
            frame.render_widget(Paragraph::new(dim_status("No saved sessions yet.")), inner);
            return;
        }
        let items: Vec<ListItem> = self
            .sessions
            .iter()
            .enumerate()
            .map(|(i, entry)| {
                let focused = self.side == Side::Open && self.cursor == i;
                ListItem::new(entry_line(entry, focused, false))
            })
            .collect();
        let total = items.len();
        let takes = &self.sessions[self.cursor].take_summaries;
        let preview_rows = (takes.len().max(1) as u16).min((inner.height / 2).saturating_sub(1));
        let [list, divider, preview] = Layout::vertical([
            Constraint::Fill(1),
            Constraint::Length(1),
            Constraint::Length(preview_rows),
        ])
        .areas(inner);
        let offset = draw_list(frame, list, items, self.cursor, &self.scroll_offset);
        let list_box = Rect::new(area.x, area.y, area.width, divider.y + 1 - area.y);
        frame.render_widget(divider_line(takes.len(), divider.width as usize), divider);
        draw_more(frame, list_box, offset, list.height as usize, total);
        frame.render_widget(Paragraph::new(take_lines(takes, preview)), preview);
    }

    fn hints(&self) -> Line<'static> {
        let mut spans = Vec::new();
        if self.choosing.is_some() {
            spans.extend(key_hint("↑↓", "move  ", Color::Cyan));
            spans.extend(key_hint("Enter", "choose  ", Color::Cyan));
            spans.extend(key_hint("Esc", "back", Color::Cyan));
            return Line::from(spans);
        }
        spans.extend(key_hint("←→", "side  ", Color::Cyan));
        spans.extend(key_hint("↑↓", "move  ", Color::Cyan));
        let enter = match (self.side, self.row) {
            (Side::Open, _) => "open  ",
            (Side::New, Row::Start) => "start  ",
            (Side::New, Row::UpdateTemplate) => "update  ",
            (Side::New, _) => "change  ",
        };
        spans.extend(key_hint("Enter", enter, Color::Cyan));
        spans.extend(key_hint("Q", "quit", Color::Cyan));
        Line::from(spans)
    }
}

/// Renders `items` scrolled to keep `cursor` in view and returns the
/// first visible item.
fn draw_list(
    frame: &mut Frame,
    area: Rect,
    items: Vec<ListItem>,
    cursor: usize,
    scroll_offset: &Cell<usize>,
) -> usize {
    let mut state = ListState::default()
        .with_selected(Some(cursor))
        .with_offset(scroll_offset.get());
    frame.render_stateful_widget(List::new(items), area, &mut state);
    scroll_offset.set(state.offset());
    state.offset()
}

/// Says on the panel's borders how many items are above and below
/// what's showing.
fn draw_more(frame: &mut Frame, panel: Rect, offset: usize, visible: usize, total: usize) {
    let style = Style::default().fg(Color::DarkGray);
    let below = total.saturating_sub(offset + visible);
    let buf = frame.buffer_mut();
    for (count, glyph, y) in [
        (offset, "↑", panel.y),
        (below, "↓", panel.bottom().saturating_sub(1)),
    ] {
        if count == 0 {
            continue;
        }
        let text = format!(" {glyph} {count} more ");
        let x = panel
            .right()
            .saturating_sub(text.chars().count() as u16 + 2);
        buf.set_string(x, y, text, style);
    }
}

fn pointer_line(text: &str, focused: bool) -> Line<'static> {
    let (pointer, style) = if focused {
        let cyan = Style::default().fg(Color::Cyan);
        ("▸ ", cyan.add_modifier(Modifier::BOLD))
    } else {
        ("  ", Style::default())
    };
    Line::from(vec![
        Span::styled(pointer, Style::default().fg(Color::Cyan)),
        Span::styled(text.to_string(), style),
    ])
}

fn setting_line(label: &str, value: &str, focused: bool, width: usize) -> Line<'static> {
    let budget = width.saturating_sub(2 + LABEL_WIDTH + 2);
    let value = truncate_with_ellipsis(value, budget);
    let (pointer, label_style) = if focused {
        let cyan = Style::default().fg(Color::Cyan);
        ("▸ ", cyan.add_modifier(Modifier::BOLD))
    } else {
        ("  ", Style::default().fg(Color::DarkGray))
    };
    Line::from(vec![
        Span::styled(pointer, Style::default().fg(Color::Cyan)),
        Span::styled(format!("{label:<LABEL_WIDTH$}"), label_style),
        Span::raw(value),
        Span::styled(" ›", Style::default().fg(Color::DarkGray)),
    ])
}

fn offer_line(name: &str, focused: bool, width: usize) -> Line<'static> {
    let budget = width.saturating_sub(2 + "Update template \u{201c}\u{201d}".chars().count());
    let name = truncate_with_ellipsis(name, budget);
    let pointer = if focused { "▸ " } else { "  " };
    let mut style = Style::default().fg(Color::Yellow);
    if focused {
        style = style.add_modifier(Modifier::BOLD);
    }
    Line::from(vec![
        Span::styled(pointer, Style::default().fg(Color::Cyan)),
        Span::styled(format!("Update template \u{201c}{name}\u{201d}"), style),
    ])
}

fn input_details(device: &DeviceInfo) -> String {
    let inputs = match device.input_channel_count() {
        1 => "1 input".to_string(),
        n => format!("{n} inputs"),
    };
    format!(
        "{inputs} · {} kHz",
        device.input_sample_rate().0 as f32 / 1000.0
    )
}

fn channel_name(channel: &Channel) -> String {
    channel
        .label
        .clone()
        .unwrap_or_else(|| format!("Ch {}", channel.index + 1))
}

/// A line under a setting, lined up with its value.
fn detail_line(text: &str, color: Color, width: usize) -> Line<'static> {
    let indent = 2 + LABEL_WIDTH;
    let text = truncate_with_ellipsis(text, width.saturating_sub(indent));
    Line::from(vec![
        Span::raw(" ".repeat(indent)),
        Span::styled(text, Style::default().fg(color)),
    ])
}

fn divider_line(takes: usize, width: usize) -> Line<'static> {
    let label = match takes {
        0 => " No takes ".to_string(),
        1 => " 1 take ".to_string(),
        n => format!(" {n} takes "),
    };
    let rule = "─".repeat(width.saturating_sub(label.chars().count() + 2));
    Line::styled(
        format!("──{label}{rule}"),
        Style::default().fg(Color::DarkGray),
    )
}

/// The highlighted session's takes, as many as fit in `area`.
fn take_lines(takes: &[TakeSummary], area: Rect) -> Vec<Line<'static>> {
    let rows = area.height as usize;
    let shown = if takes.len() > rows {
        rows.saturating_sub(1)
    } else {
        takes.len()
    };
    let length_width = 8;
    let name_width = (area.width as usize).saturating_sub(2 + length_width + 2 + 1);
    let mut lines: Vec<Line> = takes[..shown]
        .iter()
        .map(|take| {
            Line::from(vec![
                Span::styled(
                    "● ",
                    Style::default().fg(take_color(usize::from(take.color_index))),
                ),
                Span::raw(format!(
                    "{:<name_width$}",
                    truncate_with_ellipsis(&take.name, name_width)
                )),
                Span::styled(
                    format!("{:>length_width$}  ", take.length),
                    Style::default().fg(Color::DarkGray),
                ),
                bounce_status_span(take.bounce_status, 0),
            ])
        })
        .collect();
    if shown < takes.len() {
        lines.push(Line::styled(
            format!("… {} more", takes.len() - shown),
            Style::default().fg(Color::DarkGray),
        ));
    }
    lines
}

fn device_label(device: &DeviceInfo) -> String {
    format!(
        "{} · {} in · {} kHz",
        device.name(),
        device.input_channel_count(),
        device.input_sample_rate().0 / 1000
    )
}

/// The template remembered as `key`, by file first, then by name.
fn find_template(templates: &[Template], key: &str) -> Option<usize> {
    let by_file = templates
        .iter()
        .position(|t| t.file.as_deref().is_some_and(|f| f.as_os_str() == key));
    by_file.or_else(|| templates.iter().position(|t| t.is(key)))
}

/// Whether `template` is one of the saved templates the app lists.
fn in_dir(template: &Template, templates_dir: &Path) -> bool {
    template
        .file
        .as_deref()
        .and_then(|f| f.parent())
        .is_some_and(|dir| dir == templates_dir)
}

fn tilde(path: &Path) -> String {
    match std::env::home_dir().and_then(|home| path.strip_prefix(home).ok().map(Path::to_path_buf))
    {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// Where the item called `name` is, if it's still there.
fn index_named<T>(items: &[T], name: Option<&str>, name_of: fn(&T) -> &str) -> Option<usize> {
    let name = name?;
    items.iter().position(|item| name_of(item) == name)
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

/// Two equal panels side by side, centred, or stacked when there
/// isn't room for both.
fn panel_areas(area: Rect) -> (Rect, Rect) {
    if area.width < MIN_PANEL_WIDTH * 2 + PANEL_GAP {
        let [new, open] = Layout::vertical([Constraint::Length(6), Constraint::Min(3)])
            .spacing(1)
            .areas(area);
        return (new, open);
    }
    let panel = ((area.width - PANEL_GAP) / 2).min(MAX_PANEL_WIDTH);
    let total = panel * 2 + PANEL_GAP;
    let left = area.x + (area.width - total) / 2;
    (
        Rect::new(left, area.y, panel, area.height),
        Rect::new(left + panel + PANEL_GAP, area.y, panel, area.height),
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
    fn the_remembered_item_is_found_by_name() {
        let names = ["Built-in".to_string(), "Apollo".to_string()];
        assert_eq!(index_named(&names, Some("Apollo"), String::as_str), Some(1));
        assert_eq!(index_named(&names, Some("Gone"), String::as_str), None);
        assert_eq!(index_named(&names, None, String::as_str), None);
    }
}
