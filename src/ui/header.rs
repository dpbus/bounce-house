use ratatui::prelude::*;
use ratatui::widgets::Paragraph;

use crate::app::App;
use crate::ui::view::View;
use crate::ui::widgets::{session_date_label, truncate_with_ellipsis};

/// Width reserved for the right column where flash messages render.
const RIGHT_COL_WIDTH: u16 = 36;
const FAULT_MAX: usize = RIGHT_COL_WIDTH as usize - 4;

pub fn draw(frame: &mut Frame, area: Rect, app: &App, view: &View) {
    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Fill(1), Constraint::Length(RIGHT_COL_WIDTH)])
        .split(area);

    frame.render_widget(Paragraph::new(status_line(app)), chunks[0]);
    if let Some(line) = flash_line(view) {
        frame.render_widget(Paragraph::new(line).right_aligned(), chunks[1]);
    }
}

fn status_line(app: &App) -> Line<'static> {
    let mut spans = session_duration_spans(app);
    if let Some(session) = app.session().filter(|s| s.has_recording()) {
        spans.extend(separator());
        if app.is_past_session() {
            spans.push(Span::styled(
                "Reviewing  ",
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ));
        }
        spans.push(Span::raw(session_date_label(&session.name)));
    }
    Line::from(spans)
}

fn separator() -> Vec<Span<'static>> {
    vec![Span::styled("  •  ", Style::default().fg(Color::DarkGray))]
}

/// Time since the app started while live; once a recording is finished
/// it's that recording's length instead, so it stops counting.
fn session_duration_spans(app: &App) -> Vec<Span<'static>> {
    let secs = if app.is_reviewing() {
        app.recording_duration_secs().unwrap_or(0)
    } else {
        app.live_secs()
    };
    vec![
        Span::styled("Session ", Style::default().fg(Color::DarkGray)),
        Span::raw(format!(
            "{:02}:{:02}:{:02}",
            secs / 3600,
            (secs % 3600) / 60,
            secs % 60
        )),
    ]
}

fn flash_line(view: &View) -> Option<Line<'static>> {
    if let Some(fault) = view.recent_device_fault() {
        return Some(Line::styled(
            format!(
                " ! {} ",
                truncate_with_ellipsis(&fault.to_string(), FAULT_MAX)
            ),
            Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
        ));
    }
    if let Some(why) = view.recent_refusal() {
        return Some(Line::styled(
            format!(" {why} "),
            Style::default().fg(Color::Yellow),
        ));
    }
    if let Some(name) = view.recent_template_save() {
        return Some(flash_text("saved", name));
    }
    if let Some(name) = view.recent_template_load() {
        return Some(flash_text("loaded", name));
    }
    None
}

fn flash_text(verb: &str, name: &str) -> Line<'static> {
    const NAME_MAX: usize = 22;
    Line::from(vec![
        Span::styled(" ✓ ", Style::default().fg(Color::Green)),
        Span::styled(
            format!("{} '{}' ", verb, truncate_with_ellipsis(name, NAME_MAX)),
            Style::default().fg(Color::Green),
        ),
    ])
}
