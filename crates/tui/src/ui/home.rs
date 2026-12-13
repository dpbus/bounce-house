use std::cell::Cell;
use std::path::{Path, PathBuf};

use chrono::{Datelike, Local, NaiveDate};
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::prelude::*;
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Padding, Paragraph};

use bounce_core::app::App;
use bounce_core::audio::DeviceInfo;
use bounce_core::channel::Channel;
use bounce_core::disk_space;
use bounce_core::dispatch::{Action, dispatch};
use bounce_core::paths::tilde;
use bounce_core::session;
use bounce_core::template::Template;

use crate::ui::ModalOutcome;
use crate::ui::footer::quit_prompt;
use crate::ui::input::Outcome;
use crate::ui::modals::SettingsModal;
use crate::ui::modals::session_picker::{SessionEntry, TakeSummary, entry_line, error_message};
use crate::ui::view::dim_buffer;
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
    sessions_dir: PathBuf,
    /// On the disk sessions record to.
    free_bytes: Option<u64>,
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
    /// The Settings screen, open over the panels.
    settings: Option<SettingsModal>,
}

impl Home {
    /// Offers the input and template remembered from last time, or
    /// `template` if one was given at launch.
    pub fn new(app: &App, template: Option<Template>) -> Self {
        let devices = DeviceInfo::list();
        let device = index_named(&devices, app.last_used().input.as_deref(), DeviceInfo::name);
        let mut templates = app.list_templates();
        let wanted = template
            .as_ref()
            .map(Template::key)
            .or(app.last_used().template.clone());
        if let Some(t) = template
            && !templates.iter().any(|known| known.file == t.file)
        {
            templates.push(t);
        }
        let template = wanted.and_then(|key| find_template(&templates, &key));
        let (sessions, message) = past_sessions(app);
        Home {
            devices,
            device: device.unwrap_or(0),
            templates,
            template,
            templates_dir: app.settings().templates_dir.clone(),
            sessions_dir: app.settings().sessions_dir.clone(),
            free_bytes: disk_space::free_bytes(&app.settings().sessions_dir),
            sessions,
            side: Side::New,
            row: Row::Start,
            choosing: None,
            cursor: 0,
            scroll_offset: Cell::new(0),
            message,
            confirm_quit: false,
            offer: app.pending_template_update().map(|t| t.name.clone()),
            settings: None,
        }
    }

    /// Picks up folders Settings changed: the templates in a new
    /// templates folder, keeping the one chosen, and the sessions and
    /// room in a new sessions folder.
    fn refresh_folders(&mut self, app: &App) {
        let settings = app.settings();
        if settings.templates_dir != self.templates_dir {
            let chosen = self.selected_template().cloned();
            self.templates_dir = settings.templates_dir.clone();
            self.templates = app.list_templates();
            self.template = chosen.map(|t| {
                find_template(&self.templates, &t.key()).unwrap_or_else(|| {
                    self.templates.push(t);
                    self.templates.len() - 1
                })
            });
        }
        if settings.sessions_dir != self.sessions_dir {
            self.sessions_dir = settings.sessions_dir.clone();
            self.free_bytes = disk_space::free_bytes(&self.sessions_dir);
            (self.sessions, self.message) = past_sessions(app);
            self.cursor = 0;
            if self.sessions.is_empty() {
                self.side = Side::New;
            }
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
        if let Some(settings) = &mut self.settings {
            if matches!(settings.handle_key(key, app), ModalOutcome::Close) {
                self.settings = None;
                self.refresh_folders(app);
            }
            return Outcome::Continue;
        }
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
            KeyCode::Char('b' | 'B') if self.side == Side::Open => self.reveal_bounces(),
            KeyCode::Char(',') => self.open_settings(app),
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

    fn open_settings(&mut self, app: &App) {
        self.settings = Some(SettingsModal::new(app.settings()));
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
                    let start = Action::StartSession {
                        input: input.clone(),
                        template: self.selected_template().cloned(),
                    };
                    if let Err(err) = dispatch(start, app) {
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
        let name = app.pending_template_update().map(|t| t.name.clone());
        if dispatch(Action::UpdateTemplate, app).is_err() {
            self.message = Some("Couldn't save the template".to_string());
            return;
        }
        if let Some(name) = name {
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
        }
        self.offer = None;
        self.row = Row::Start;
    }

    /// What the chosen template arms on `device`, and a warning if it
    /// was saved on a different interface.
    /// Warnings when the chosen template was saved on another
    /// interface, and arms inputs this one doesn't have.
    fn template_notes(&self, device: Option<&DeviceInfo>) -> Vec<String> {
        let (Some(template), Some(device)) = (self.selected_template(), device) else {
            return Vec::new();
        };
        let mut notes = Vec::new();
        if device.name() != template.device_name {
            notes.push(format!("Saved on {}", template.device_name));
        }
        let missing = template
            .scene
            .armed()
            .filter(|c| c.index >= device.input_channel_count())
            .count();
        match missing {
            0 => {}
            1 => notes.push("1 armed channel won't record here".into()),
            n => notes.push(format!("{n} armed channels won't record here")),
        }
        notes
    }

    /// The template's armed channels, one a row, with those the input
    /// doesn't have dimmed. As many as fit in `rows`.
    fn armed_lines(
        &self,
        device: Option<&DeviceInfo>,
        rows: usize,
        width: usize,
    ) -> Vec<Line<'static>> {
        let label = |first: bool| {
            let text = if first { "Armed" } else { "" };
            Span::styled(
                format!("  {text:<LABEL_WIDTH$}"),
                Style::default().fg(Color::DarkGray),
            )
        };
        let armed: Vec<&Channel> = self
            .selected_template()
            .map(|t| t.scene.armed().collect())
            .unwrap_or_default();
        if armed.is_empty() {
            return vec![Line::from(vec![
                label(true),
                Span::styled(
                    "nothing: arm channels after starting",
                    Style::default().fg(Color::DarkGray),
                ),
            ])];
        }
        let inputs = device.map_or(u16::MAX, DeviceInfo::input_channel_count);
        let rows = rows.max(1);
        let columns = if armed.len() > rows { 2 } else { 1 };
        let capacity = rows * columns;
        let shown = if armed.len() > capacity {
            capacity - 1
        } else {
            armed.len()
        };
        let column_width = width.saturating_sub(2 + LABEL_WIDTH) / columns;
        let name_width = column_width.saturating_sub(4 + 1);
        let mut cells: Vec<Vec<Span>> = armed[..shown]
            .iter()
            .map(|channel| {
                let here = channel.index < inputs;
                let name = channel_name(channel);
                let style = if here {
                    Style::default()
                } else {
                    Style::default().fg(Color::Yellow)
                };
                vec![
                    Span::styled(
                        format!("{:>2}  ", channel.number()),
                        Style::default().fg(Color::DarkGray),
                    ),
                    Span::styled(
                        format!(
                            "{:<name_width$} ",
                            truncate_with_ellipsis(&name, name_width)
                        ),
                        style,
                    ),
                ]
            })
            .collect();
        if shown < armed.len() {
            cells.push(vec![Span::styled(
                format!("    … {} more", armed.len() - shown),
                Style::default().fg(Color::DarkGray),
            )]);
        }
        let per_column = cells.len().div_ceil(columns);
        (0..per_column)
            .map(|row| {
                let mut spans = vec![label(row == 0)];
                for column in 0..columns {
                    if let Some(cell) = cells.get(column * per_column + row) {
                        spans.extend(cell.iter().cloned());
                    }
                }
                Line::from(spans)
            })
            .collect()
    }

    /// How long the disk lasts with what the template arms, in yellow
    /// when it's under an hour.
    fn room(&self, device: Option<&DeviceInfo>) -> Option<(String, Color)> {
        let device = device?;
        let free = self.free_bytes?;
        let tracks = self.selected_template().map_or(0, |t| {
            t.scene
                .armed()
                .filter(|c| c.index < device.input_channel_count())
                .count()
        });
        if tracks == 0 {
            let gb = free as f64 / 1e9;
            return Some((format!("{gb:.0} GB free"), Color::DarkGray));
        }
        let rate = device.input_sample_rate();
        let secs = disk_space::recordable_secs(free, rate, tracks);
        let tracks = match tracks {
            1 => "1 track".to_string(),
            n => format!("{n} tracks"),
        };
        let text = format!("{} of space at {tracks}", hours_minutes(secs));
        let color = if secs < 3600 {
            Color::Yellow
        } else {
            Color::DarkGray
        };
        Some((text, color))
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

    /// Shows the highlighted session's MP3s in Finder.
    fn reveal_bounces(&mut self) {
        let Some(entry) = self.sessions.get(self.cursor) else {
            return;
        };
        if !entry.bounces.exists() {
            self.message = Some("No bounces yet for that session".to_string());
            return;
        }
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        let opened = std::process::Command::new(opener)
            .arg(&entry.bounces)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        if opened.is_err() {
            self.message = Some(format!("Bounces are in {}", tilde(&entry.bounces)));
        }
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
        let [folder_area, version_area] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Fill(1)]).areas(outer[1]);
        frame.render_widget(
            Paragraph::new(Line::styled(tilde(&self.sessions_dir), dim)),
            folder_area,
        );
        frame.render_widget(
            Paragraph::new(Line::styled(status_bar_text(), dim)).right_aligned(),
            version_area,
        );
        if let Some(settings) = &self.settings {
            dim_buffer(frame);
            settings.draw(frame);
        }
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

        let mut top = vec![setting_line("Input", &input, focused(Row::Input), width)];
        if let Some(device) = device {
            top.push(detail_line(&input_details(device), Color::DarkGray, width));
        }
        top.push(Line::default());
        top.push(setting_line(
            "Template",
            &template,
            focused(Row::Template),
            width,
        ));
        for note in self.template_notes(device) {
            top.push(detail_line(&note, Color::Yellow, width));
        }
        if let Some(name) = &self.offer {
            top.push(offer_line(name, focused(Row::UpdateTemplate), width));
        }
        top.push(Line::default());

        let mut records = vec![Line::default()];
        if let Some((text, color)) = self.room(device) {
            records.push(label_line("Disk", &text, color, width));
        }

        let [top_area, armed_area, records_area, start_area] = Layout::vertical([
            Constraint::Length(top.len() as u16),
            Constraint::Fill(1),
            Constraint::Length(records.len() as u16),
            Constraint::Length(3),
        ])
        .areas(inner);
        frame.render_widget(Paragraph::new(top), top_area);
        let armed = self.armed_lines(device, armed_area.height as usize, width);
        frame.render_widget(Paragraph::new(armed), armed_area);
        frame.render_widget(Paragraph::new(records), records_area);
        draw_start_button(frame, start_area, focused(Row::Start));
    }

    fn draw_sessions(&self, frame: &mut Frame, area: Rect) {
        let inner = self.panel(frame, area, "Open session", Side::Open);
        if self.sessions.is_empty() {
            frame.render_widget(Paragraph::new(dim_status("No saved sessions yet.")), inner);
            return;
        }
        let today = Local::now().date_naive();
        let mut items: Vec<ListItem> = Vec::new();
        let mut group = None;
        let (mut selected, mut selected_header) = (0, 0);
        for (i, entry) in self.sessions.iter().enumerate() {
            let this = date_group(entry.created.map(|c| c.date_naive()), today);
            if group != Some(this) {
                group = Some(this);
                if i <= self.cursor {
                    selected_header = items.len();
                }
                items.push(ListItem::new(Line::styled(
                    this.label(),
                    Style::default()
                        .fg(Color::DarkGray)
                        .add_modifier(Modifier::BOLD),
                )));
            }
            if i == self.cursor {
                selected = items.len();
            }
            let focused = self.side == Side::Open && self.cursor == i;
            items.push(ListItem::new(entry_line(entry, focused, false)));
        }
        let total = items.len();
        let takes = &self.sessions[self.cursor].take_summaries;
        let preview_rows = (takes.len().max(1) as u16).min((inner.height / 2).saturating_sub(1));
        let [list, divider, preview] = Layout::vertical([
            Constraint::Fill(1),
            Constraint::Length(1),
            Constraint::Length(preview_rows),
        ])
        .areas(inner);
        // Keep the selected session's heading in view when both fit.
        if self.scroll_offset.get() > selected_header
            && selected - selected_header < list.height as usize
        {
            self.scroll_offset.set(selected_header);
        }
        let offset = draw_list(frame, list, items, selected, &self.scroll_offset);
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
        if self.side == Side::Open {
            spans.extend(key_hint("B", "bounces  ", Color::Cyan));
        }
        let enter = match (self.side, self.row) {
            (Side::Open, _) => "open  ",
            (Side::New, Row::Start) => "start  ",
            (Side::New, Row::UpdateTemplate) => "update  ",
            (Side::New, _) => "change  ",
        };
        spans.extend(key_hint("Enter", enter, Color::Cyan));
        spans.extend(key_hint(",", "settings  ", Color::Cyan));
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

/// Start session as a button pinned to the panel's foot.
fn draw_start_button(frame: &mut Frame, area: Rect, focused: bool) {
    let (border, text) = if focused {
        let cyan = Style::default().fg(Color::Cyan);
        (cyan, cyan.add_modifier(Modifier::BOLD))
    } else {
        (Style::default().fg(Color::DarkGray), Style::default())
    };
    let block = Block::default().borders(Borders::ALL).border_style(border);
    let label = if focused {
        "▸ Start session"
    } else {
        "Start session"
    };
    frame.render_widget(
        Paragraph::new(Line::styled(label, text))
            .centered()
            .block(block),
        area,
    );
}

/// A heading the session list groups sessions under.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DateGroup {
    Today,
    Yesterday,
    ThisWeek,
    Earlier,
}

impl DateGroup {
    fn label(self) -> &'static str {
        match self {
            DateGroup::Today => "Today",
            DateGroup::Yesterday => "Yesterday",
            DateGroup::ThisWeek => "This week",
            DateGroup::Earlier => "Earlier",
        }
    }
}

fn date_group(day: Option<NaiveDate>, today: NaiveDate) -> DateGroup {
    let Some(day) = day else {
        return DateGroup::Earlier;
    };
    match (today - day).num_days() {
        ..=0 => DateGroup::Today,
        1 => DateGroup::Yesterday,
        2..=6 => DateGroup::ThisWeek,
        _ => DateGroup::Earlier,
    }
}

/// "274 h", "9 h 20 m", or "45 m" under an hour.
fn hours_minutes(secs: u64) -> String {
    let (h, m) = (secs / 3600, secs / 60 % 60);
    match h {
        0 => format!("{m} m"),
        1..10 => format!("{h} h {m} m"),
        _ => format!("{h} h"),
    }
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
        .unwrap_or_else(|| format!("Ch {}", channel.number()))
}

/// A labelled line that isn't a choice, like the room left on disk.
fn label_line(label: &str, text: &str, color: Color, width: usize) -> Line<'static> {
    let text = truncate_with_ellipsis(text, width.saturating_sub(2 + LABEL_WIDTH));
    Line::from(vec![
        Span::styled(
            format!("  {label:<LABEL_WIDTH$}"),
            Style::default().fg(Color::DarkGray),
        ),
        Span::styled(text, Style::default().fg(color)),
    ])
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
/// The sessions in the sessions folder, newest first, or why they
/// couldn't be read.
fn past_sessions(app: &App) -> (Vec<SessionEntry>, Option<String>) {
    match session::list(app.settings()) {
        Ok(sessions) => (sessions.iter().map(SessionEntry::from).collect(), None),
        Err(_) => (
            Vec::new(),
            Some("Couldn't read the sessions folder".to_string()),
        ),
    }
}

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
    fn sessions_group_by_how_long_ago() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let ago = |days| Some(today - chrono::Days::new(days));
        assert_eq!(date_group(ago(0), today), DateGroup::Today);
        assert_eq!(date_group(ago(1), today), DateGroup::Yesterday);
        assert_eq!(date_group(ago(6), today), DateGroup::ThisWeek);
        assert_eq!(date_group(ago(7), today), DateGroup::Earlier);
        assert_eq!(date_group(None, today), DateGroup::Earlier);
    }

    #[test]
    fn room_reads_in_hours_and_minutes() {
        assert_eq!(hours_minutes(45 * 60 + 30), "45 m");
        assert_eq!(hours_minutes(9 * 3600 + 20 * 60), "9 h 20 m");
        assert_eq!(hours_minutes(274 * 3600 + 58 * 60), "274 h");
    }

    #[test]
    fn the_remembered_item_is_found_by_name() {
        let names = ["Built-in".to_string(), "Interface".to_string()];
        assert_eq!(
            index_named(&names, Some("Interface"), String::as_str),
            Some(1)
        );
        assert_eq!(index_named(&names, Some("Gone"), String::as_str), None);
        assert_eq!(index_named(&names, None, String::as_str), None);
    }
}
