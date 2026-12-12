use ratatui::prelude::*;
use ratatui::widgets::Paragraph;

use bounce_core::app::App;
use bounce_core::mode::TransportMode;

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
        let prompt = quit_prompt(app.bounces_in_flight());
        if let Some(template) = app.pending_template_update() {
            return quit_with_update_line(&template.name, &prompt, view.quit_failed());
        }
        return confirm_overlay_line(&prompt, "Enter");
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

/// The quit prompt when the session changed its template, which can
/// be saved back on the way out.
fn quit_with_update_line(name: &str, prompt: &str, failed: bool) -> Line<'static> {
    let note = if failed {
        "Couldn't save the template.".to_string()
    } else {
        format!("This session changed \u{201c}{name}\u{201d}.")
    };
    let mut spans = vec![Span::styled(
        format!("{note} {prompt}  "),
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD),
    )];
    spans.extend(key_hint("U", "update and quit  ", Color::Cyan));
    spans.extend(key_hint("Enter", "quit  ", Color::Cyan));
    spans.extend(key_hint("any other key", "no", Color::DarkGray));
    Line::from(spans)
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
