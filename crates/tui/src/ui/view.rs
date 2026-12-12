use chrono::{DateTime, Duration, Local};
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::prelude::*;
use ratatui::widgets::{Block, Borders, Padding};

use bounce_core::app::App;
use bounce_core::audio::DeviceFault;
use bounce_core::availability::Unavailable;
use bounce_core::dispatch::{Action, dispatch, fire};
use bounce_core::mode::TransportMode;
use bounce_core::template::Template;

use crate::ui::ChannelStrips;
use crate::ui::ModalOutcome;
use crate::ui::footer;
use crate::ui::header;
use crate::ui::home::Home;
use crate::ui::input;
use crate::ui::modals::ActiveModal;
use crate::ui::panels::{timeline, waveform};

const HEADER_HEIGHT: u16 = 1;
const WAVEFORM_HEIGHT: u16 = 22;
const GAP: u16 = 1;
const TIMELINE_WIDTH: u16 = 32;
const TEMPLATE_FEEDBACK_SECS: i64 = 3;
const DEVICE_FAULT_SECS: i64 = 10;
const REFUSAL_SECS: i64 = 3;

/// The view layer's persistent state. App owns domain state; View owns
/// what the user sees and the modal lifecycle. Together they're passed
/// to draw and key-handling functions.
pub struct View {
    active_modal: Option<ActiveModal>,
    confirm_stop: bool,
    confirm_quit: bool,
    /// Updating the template on the way out failed; still asking.
    quit_failed: bool,
    last_template_save: Option<Flash<String>>,
    last_template_load: Option<Flash<String>>,
    last_device_fault: Option<Flash<DeviceFault>>,
    last_refusal: Option<Flash<Unavailable>>,
    pub channel_strips: ChannelStrips,
    /// Shown while no session is open.
    home: Option<Home>,
    /// Given at launch with `-t`; offered on every home screen.
    launch_template: Option<Template>,
    pub total_ticks: u64,
}

/// Rails-style "flash": pairs a value with the moment it was set, so
/// the UI can render time-windowed status messages (e.g. "saved 'foo'"
/// for a few seconds after a save).
#[derive(Clone)]
pub struct Flash<T> {
    value: T,
    at: DateTime<Local>,
}

impl<T> Flash<T> {
    pub fn now(value: T) -> Self {
        Self {
            value,
            at: Local::now(),
        }
    }

    pub fn fresh_within(&self, secs: i64) -> Option<&T> {
        (Local::now() - self.at < Duration::seconds(secs)).then_some(&self.value)
    }
}

impl View {
    pub fn new(launch_template: Option<Template>) -> Self {
        Self {
            active_modal: None,
            confirm_stop: false,
            confirm_quit: false,
            quit_failed: false,
            last_template_save: None,
            last_template_load: None,
            last_device_fault: None,
            last_refusal: None,
            channel_strips: ChannelStrips::new(),
            home: None,
            launch_template,
            total_ticks: 0,
        }
    }

    /// Builds the home screen when the app goes home, and clears it and
    /// the session's screen state when a session opens.
    pub fn follow_stage(&mut self, app: &App) {
        match (app.deck(), &self.home) {
            (None, None) => {
                self.home = Some(Home::new(app, self.launch_template.clone()));
                self.active_modal = None;
                self.confirm_stop = false;
                self.confirm_quit = false;
            }
            (Some(_), Some(_)) => {
                self.home = None;
                self.channel_strips = ChannelStrips::new();
            }
            _ => {}
        }
    }

    pub fn tick(&mut self) {
        self.total_ticks += 1;
    }

    pub fn open_modal(&mut self, modal: ActiveModal) {
        self.active_modal = Some(modal);
    }

    pub fn open_confirm_stop(&mut self) {
        self.confirm_stop = true;
    }

    pub fn confirm_stop_active(&self) -> bool {
        self.confirm_stop
    }

    pub fn open_confirm_quit(&mut self) {
        self.confirm_quit = true;
        self.quit_failed = false;
    }

    pub fn quit_failed(&self) -> bool {
        self.quit_failed
    }

    pub fn confirm_quit_active(&self) -> bool {
        self.confirm_quit
    }

    pub fn flash_template_save(&mut self, name: String) {
        self.last_template_save = Some(Flash::now(name));
    }

    pub fn flash_template_load(&mut self, name: String) {
        self.last_template_load = Some(Flash::now(name));
    }

    pub fn flash_device_fault(&mut self, fault: DeviceFault) {
        self.last_device_fault = Some(Flash::now(fault));
    }

    pub fn recent_device_fault(&self) -> Option<&DeviceFault> {
        self.last_device_fault
            .as_ref()
            .and_then(|f| f.fresh_within(DEVICE_FAULT_SECS))
    }

    pub fn flash_refusal(&mut self, why: Unavailable) {
        self.last_refusal = Some(Flash::now(why));
    }

    pub fn recent_refusal(&self) -> Option<Unavailable> {
        self.last_refusal
            .as_ref()
            .and_then(|f| f.fresh_within(REFUSAL_SECS))
            .copied()
    }

    pub fn recent_template_save(&self) -> Option<&str> {
        self.last_template_save
            .as_ref()
            .and_then(|t| t.fresh_within(TEMPLATE_FEEDBACK_SECS))
            .map(String::as_str)
    }

    pub fn recent_template_load(&self) -> Option<&str> {
        self.last_template_load
            .as_ref()
            .and_then(|t| t.fresh_within(TEMPLATE_FEEDBACK_SECS))
            .map(String::as_str)
    }

    pub fn draw(&self, frame: &mut Frame, app: &App) {
        if let Some(home) = &self.home {
            home.draw(frame);
            return;
        }
        let block = outer_block(app);
        let inner = block.inner(frame.area());
        frame.render_widget(block, frame.area());

        // Header and footer span full inner width; the body in between
        // splits horizontally so the timeline panel pins to the right.
        let outer_v = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(HEADER_HEIGHT),
                Constraint::Length(GAP),
                Constraint::Fill(1),
                Constraint::Length(GAP),
                Constraint::Length(1),
            ])
            .split(inner);
        let header_area = outer_v[0];
        let body = outer_v[2];
        let footer_area = outer_v[4];

        let body_h = Layout::default()
            .direction(Direction::Horizontal)
            .spacing(1)
            .constraints([Constraint::Fill(1), Constraint::Length(TIMELINE_WIDTH)])
            .split(body);
        let main = body_h[0];

        let main_v = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(WAVEFORM_HEIGHT),
                Constraint::Length(GAP),
                Constraint::Fill(1),
            ])
            .split(main);

        header::draw(frame, header_area, app, self);
        waveform::draw(frame, main_v[0], app);
        self.channel_strips.draw(frame, main_v[2], app);
        timeline::draw(frame, body_h[1], app, self);
        footer::draw(frame, footer_area, app, self);

        if let Some(modal) = &self.active_modal {
            // Dim the back layer for visual hierarchy. Each modal's
            // `Clear` resets cell modifiers in its own rect, so the
            // modal itself stays bright after drawing.
            dim_buffer(frame);
            modal.draw(frame, app);
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent, app: &mut App) -> input::Outcome {
        if let Some(home) = &mut self.home {
            return home.handle_key(key, app);
        }
        if self.confirm_stop {
            self.confirm_stop = false;
            if confirms_stop(key) {
                fire(Action::StopRecording, app);
            }
            return input::Outcome::Continue;
        }
        if self.confirm_quit {
            self.confirm_quit = false;
            if matches!(key.code, KeyCode::Char('u' | 'U'))
                && app.pending_template_update().is_some()
            {
                if dispatch(Action::UpdateTemplate, app).is_ok() {
                    return input::Outcome::Quit;
                }
                self.confirm_quit = true;
                self.quit_failed = true;
                return input::Outcome::Continue;
            }
            if matches!(
                key.code,
                KeyCode::Enter | KeyCode::Char('y') | KeyCode::Char('Y')
            ) {
                return input::Outcome::Quit;
            }
            return input::Outcome::Continue;
        }
        // Take the modal out of `self.active_modal` so we can pass `&mut self`
        // (for view-level state like flashes) alongside the modal call. Without
        // the take, the modal's borrow against `self.active_modal` would
        // alias the `self` we need to forward.
        if let Some(mut modal) = self.active_modal.take() {
            if matches!(modal.handle_key(key, app, self), ModalOutcome::Stay) {
                self.active_modal = Some(modal);
            }
            return input::Outcome::Continue;
        }
        input::handle(key, app, self)
    }
}

pub(crate) fn dim_buffer(frame: &mut Frame) {
    let buffer = frame.buffer_mut();
    let area = buffer.area;
    for y in area.y..area.bottom() {
        for x in area.x..area.right() {
            buffer[(x, y)].modifier.insert(Modifier::DIM);
        }
    }
}

fn outer_block(app: &App) -> Block<'static> {
    let input = app.recorder().map_or("", |r| r.input_device.name());
    let output = app
        .player()
        .and_then(|p| p.output())
        .map_or("", |o| o.name());
    let (title, color) = match app.transport() {
        TransportMode::Recording => (format!(" ● Recording — {input} "), Color::Red),
        TransportMode::Paused => (format!(" ⏸ Paused — {input} "), Color::Yellow),
        TransportMode::Playing => (format!(" ▶ Playing — {output} "), Color::Green),
        TransportMode::Idle if app.is_reviewing() => (" Review ".to_string(), Color::Cyan),
        TransportMode::Idle => (format!(" {input} "), Color::Cyan),
    };
    Block::default()
        .title(title)
        .borders(Borders::ALL)
        .padding(Padding::new(2, 2, 1, 1))
        .border_style(Style::default().fg(color))
}

/// Only y: Esc then Enter is too easy to hit while backing out of a
/// dialog, and Stop is final.
fn confirms_stop(key: KeyEvent) -> bool {
    matches!(key.code, KeyCode::Char('y') | KeyCode::Char('Y'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_y_confirms_stop() {
        let key = |code| KeyEvent::from(code);
        assert!(confirms_stop(key(KeyCode::Char('y'))));
        assert!(confirms_stop(key(KeyCode::Char('Y'))));
        assert!(!confirms_stop(key(KeyCode::Enter)));
        assert!(!confirms_stop(key(KeyCode::Esc)));
    }

    #[test]
    fn new_view_has_no_active_overlays() {
        let view = View::new(None);
        assert!(view.active_modal.is_none());
        assert!(!view.confirm_stop_active());
        assert!(!view.confirm_quit_active());
        assert!(view.recent_template_save().is_none());
        assert!(view.recent_template_load().is_none());
    }

    #[test]
    fn open_confirm_stop_and_quit_track_state() {
        let mut view = View::new(None);
        view.open_confirm_stop();
        assert!(view.confirm_stop_active());
        assert!(!view.confirm_quit_active());

        let mut view = View::new(None);
        view.open_confirm_quit();
        assert!(view.confirm_quit_active());
        assert!(!view.confirm_stop_active());
    }

    #[test]
    fn flash_template_save_surfaces_through_recent() {
        let mut view = View::new(None);
        view.flash_template_save("drums".into());
        assert_eq!(view.recent_template_save(), Some("drums"));
    }

    #[test]
    fn flash_template_load_surfaces_through_recent() {
        let mut view = View::new(None);
        view.flash_template_load("vocals".into());
        assert_eq!(view.recent_template_load(), Some("vocals"));
    }

    #[test]
    fn flash_save_and_load_are_independent() {
        let mut view = View::new(None);
        view.flash_template_save("a".into());
        view.flash_template_load("b".into());
        assert_eq!(view.recent_template_save(), Some("a"));
        assert_eq!(view.recent_template_load(), Some("b"));
    }

    #[test]
    fn flash_expires_after_window() {
        // Construct a Flash with an `at` time in the past.
        let stale = Flash {
            value: "old".to_string(),
            at: Local::now() - Duration::seconds(TEMPLATE_FEEDBACK_SECS + 1),
        };
        assert!(stale.fresh_within(TEMPLATE_FEEDBACK_SECS).is_none());

        let fresh = Flash::now("new".to_string());
        assert_eq!(
            fresh.fresh_within(TEMPLATE_FEEDBACK_SECS),
            Some(&"new".to_string())
        );
    }

    #[test]
    fn recent_template_returns_none_after_window_passes() {
        let mut view = View::new(None);
        view.last_template_save = Some(Flash {
            value: "old".to_string(),
            at: Local::now() - Duration::seconds(TEMPLATE_FEEDBACK_SECS + 1),
        });
        assert!(view.recent_template_save().is_none());
    }
}
