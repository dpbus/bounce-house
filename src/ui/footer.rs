use ratatui::prelude::*;
use ratatui::widgets::Paragraph;

use crate::app::App;
use crate::transport::TransportMode;
use crate::ui::view::View;
use crate::ui::widgets::{key_hint, key_hint_when};

const RIGHT_HINTS_WIDTH: u16 = 20;

pub fn draw(frame: &mut Frame, area: Rect, app: &App, view: &View) {
    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Fill(1), Constraint::Length(RIGHT_HINTS_WIDTH)])
        .split(area);
    frame.render_widget(Paragraph::new(left(app, view)), chunks[0]);
    frame.render_widget(Paragraph::new(right(app, view)).right_aligned(), chunks[1]);
}

fn left(app: &App, view: &View) -> Line<'static> {
    if view.confirm_stop_active() {
        return confirm_overlay_line("Stop recording?");
    }
    if view.confirm_quit_active() {
        return confirm_overlay_line(&quit_prompt(app.bounces_in_flight()));
    }
    let mut spans = Vec::new();
    let segments = has_segments(app);
    match app.transport.mode() {
        TransportMode::Recording => {
            let last_unbound = app.has_unbound_marker();
            spans.extend(key_hint("T", "take  ", Color::Cyan));
            spans.extend(key_hint("Space", "mark  ", Color::Cyan));
            spans.extend(key_hint_when(
                last_unbound,
                "Backspace",
                "unmark  ",
                Color::Cyan,
            ));
            spans.extend(key_hint_when(segments, "N", "name take  ", Color::Cyan));
            spans.extend(key_hint_when(segments, "L", "takes  ", Color::Cyan));
            spans.extend(key_hint("P", "pause  ", Color::Cyan));
            spans.extend(key_hint("Esc", "stop", Color::Cyan));
        }
        TransportMode::Paused => {
            let last_unbound = app.has_unbound_marker();
            spans.extend(key_hint_when(false, "T", "take  ", Color::Cyan));
            spans.extend(key_hint_when(false, "Space", "mark  ", Color::Cyan));
            spans.extend(key_hint_when(
                last_unbound,
                "Backspace",
                "unmark  ",
                Color::Cyan,
            ));
            spans.extend(key_hint_when(segments, "N", "name take  ", Color::Cyan));
            spans.extend(key_hint_when(segments, "L", "takes  ", Color::Cyan));
            spans.extend(key_hint("P", "resume  ", Color::Cyan));
            spans.extend(key_hint("Esc", "stop", Color::Cyan));
        }
        TransportMode::Idle => {
            if app.session.has_recording() {
                spans.extend(key_hint("^N", "new session  ", Color::Cyan));
            } else {
                spans.extend(key_hint_when(
                    app.mixer.armed_channels().next().is_some(),
                    "R",
                    "record  ",
                    Color::Cyan,
                ));
            }
            spans.extend(key_hint_when(
                app.session.has_recording(),
                "Space",
                "play  ",
                Color::Cyan,
            ));
            spans.extend(key_hint_when(segments, "N", "name take  ", Color::Cyan));
            spans.extend(key_hint_when(segments, "L", "takes  ", Color::Cyan));
            spans.extend(key_hint("^O", "open", Color::Cyan));
        }
        TransportMode::Playing => {
            spans.extend(key_hint("Space", "stop  ", Color::Cyan));
            spans.extend(key_hint("L", "takes", Color::Cyan));
        }
    }
    Line::from(spans)
}

fn has_segments(app: &App) -> bool {
    app.session.timeline().last_segment().is_some()
}

fn right(app: &App, view: &View) -> Line<'static> {
    let quit_actionable =
        app.transport.is_idle() && !view.confirm_stop_active() && !view.confirm_quit_active();
    let mut spans = Vec::new();
    spans.extend(key_hint_when(quit_actionable, "Q", "quit  ", Color::Cyan));
    spans.extend(key_hint("?", "help", Color::Cyan));
    Line::from(spans)
}

fn quit_prompt(bounces_in_flight: usize) -> String {
    match bounces_in_flight {
        0 => "Quit?".to_string(),
        1 => "1 bounce still running. Quit anyway?".to_string(),
        n => format!("{n} bounces still running. Quit anyway?"),
    }
}

fn confirm_overlay_line(prompt: &str) -> Line<'static> {
    let mut spans = vec![Span::styled(
        format!("{}  ", prompt),
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD),
    )];
    spans.extend(key_hint("Enter", "yes  ", Color::Cyan));
    spans.extend(key_hint("any other key", "no", Color::DarkGray));
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quit_prompt_warns_about_running_bounces() {
        assert_eq!(quit_prompt(0), "Quit?");
        assert_eq!(quit_prompt(1), "1 bounce still running. Quit anyway?");
        assert_eq!(quit_prompt(3), "3 bounces still running. Quit anyway?");
    }
}
