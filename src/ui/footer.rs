use ratatui::prelude::*;
use ratatui::widgets::Paragraph;

use crate::app::App;
use crate::mode::TransportMode;
use crate::ui::keymap;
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
        return confirm_overlay_line("Stop recording? It can't be resumed.", "y");
    }
    if view.confirm_quit_active() {
        return confirm_overlay_line(&quit_prompt(app.bounces_in_flight()), "Enter");
    }
    let mut spans = Vec::new();
    for binding in keymap::footer_bindings(app.transport()) {
        let available = match binding.action.kind().map(|kind| app.check(kind)) {
            Some(Err(why)) if why.hides() => continue,
            Some(Err(_)) => false,
            _ => true,
        };
        if !spans.is_empty() {
            spans.push(Span::raw("  "));
        }
        let label = binding.footer.unwrap_or_default();
        spans.extend(key_hint_when(
            available,
            &binding.keys[0].label(),
            label,
            Color::Cyan,
        ));
    }
    Line::from(spans)
}

fn right(app: &App, view: &View) -> Line<'static> {
    let quit_actionable = app.transport() == TransportMode::Idle
        && !view.confirm_stop_active()
        && !view.confirm_quit_active();
    let mut spans = Vec::new();
    spans.extend(key_hint_when(quit_actionable, "Q", "quit  ", Color::Cyan));
    spans.extend(key_hint("?", "help", Color::Cyan));
    Line::from(spans)
}

pub fn quit_prompt(bounces_in_flight: usize) -> String {
    match bounces_in_flight {
        0 => "Quit?".to_string(),
        1 => "1 bounce still running. Quit anyway?".to_string(),
        n => format!("{n} bounces still running. Quit anyway?"),
    }
}

fn confirm_overlay_line(prompt: &str, yes_key: &str) -> Line<'static> {
    let mut spans = vec![Span::styled(
        format!("{}  ", prompt),
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD),
    )];
    spans.extend(key_hint(yes_key, "yes  ", Color::Cyan));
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
