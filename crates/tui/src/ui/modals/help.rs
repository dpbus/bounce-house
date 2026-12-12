use std::cell::Cell;

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::prelude::*;
use ratatui::widgets::Paragraph;

use bounce_core::app::App;

use crate::ui::ModalOutcome;
use crate::ui::keymap::{BINDINGS, Binding, HELP_GROUPS};
use crate::ui::view::View;
use crate::ui::widgets::{key_hint, modal};

const H_MARGIN: u16 = 3;
const COLUMN_GAP: u16 = 4;
/// Room around the keys: the brackets and the gap before the action.
const KEY_PADDING: usize = 4;

pub struct HelpModal {
    scroll: u16,
    /// How far it can scroll at the last draw, which depends on the
    /// window's size.
    max_scroll: Cell<u16>,
}

impl HelpModal {
    pub fn new() -> Self {
        Self {
            scroll: 0,
            max_scroll: Cell::new(0),
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent, _app: &mut App, _view: &mut View) -> ModalOutcome {
        let max = self.max_scroll.get();
        match key.code {
            KeyCode::Esc | KeyCode::Char('?') => return ModalOutcome::Close,
            KeyCode::Down | KeyCode::Char('j') => self.scroll = (self.scroll + 1).min(max),
            KeyCode::Up | KeyCode::Char('k') => self.scroll = self.scroll.saturating_sub(1),
            KeyCode::PageDown => self.scroll = (self.scroll + 10).min(max),
            KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(10),
            _ => {}
        }
        ModalOutcome::Stay
    }

    pub fn draw(&self, frame: &mut Frame, _app: &App) {
        let groups = group_lines();
        let column_width = groups.iter().flatten().map(Line::width).max().unwrap_or(0) as u16;
        let room = frame.area().width.saturating_sub(2 + H_MARGIN * 2);
        let columns = if room >= column_width * 2 + COLUMN_GAP {
            split_in_two(groups)
        } else {
            vec![groups.concat()]
        };
        let tallest = columns.iter().map(Vec::len).max().unwrap_or(0) as u16;
        let width = column_width * columns.len() as u16
            + COLUMN_GAP * (columns.len() as u16 - 1)
            + H_MARGIN * 2;
        let inner = modal(frame, "Help", width, tallest + 4);

        let [body, _, hints] = Layout::vertical([
            Constraint::Min(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .horizontal_margin(H_MARGIN)
        .vertical_margin(1)
        .areas(inner);

        let max_scroll = tallest.saturating_sub(body.height);
        self.max_scroll.set(max_scroll);
        let scroll = self.scroll.min(max_scroll);
        let areas = Layout::horizontal(vec![Constraint::Length(column_width); columns.len()])
            .spacing(COLUMN_GAP)
            .split(body);
        for (lines, area) in columns.into_iter().zip(areas.iter()) {
            frame.render_widget(Paragraph::new(lines).scroll((scroll, 0)), *area);
        }
        frame.render_widget(
            Paragraph::new(hints_line(scroll > 0, scroll < max_scroll)).centered(),
            hints,
        );
    }
}

/// Each group's heading and entries, with a blank line after all but
/// the last.
fn group_lines() -> Vec<Vec<Line<'static>>> {
    let key_width = BINDINGS
        .iter()
        .filter(|b| b.help.is_some())
        .map(|b| keys_label(b).chars().count())
        .max()
        .unwrap_or(0)
        + KEY_PADDING;
    let mut groups: Vec<Vec<Line<'static>>> = HELP_GROUPS
        .iter()
        .map(|(group, title)| {
            let mut lines = vec![section(title)];
            for binding in BINDINGS {
                if let Some((g, text)) = binding.help
                    && g == *group
                {
                    lines.push(entry(&keys_label(binding), text, key_width));
                }
            }
            lines.push(Line::default());
            lines
        })
        .collect();
    if let Some(last) = groups.last_mut() {
        last.pop();
    }
    groups
}

/// Fills the left column with groups in order until it holds about
/// half, then puts the rest on the right.
fn split_in_two(groups: Vec<Vec<Line<'static>>>) -> Vec<Vec<Line<'static>>> {
    let total: usize = groups.iter().map(Vec::len).sum();
    let mut left = Vec::new();
    let mut right = Vec::new();
    for group in groups {
        if right.is_empty() && left.len() + group.len() / 2 < total / 2 {
            left.extend(group);
        } else {
            right.extend(group);
        }
    }
    if left.last().is_some_and(|l: &Line| l.width() == 0) {
        left.pop();
    }
    vec![left, right]
}

/// Every key for the binding, spelled out: `Ctrl+N`, `Esc / R`.
fn keys_label(binding: &Binding) -> String {
    binding
        .keys
        .iter()
        .map(|k| k.label().replacen('^', "Ctrl+", 1))
        .collect::<Vec<_>>()
        .join(" / ")
}

fn section(label: &str) -> Line<'static> {
    Line::styled(
        label.to_string(),
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD),
    )
}

fn entry(key: &str, action: &str, key_width: usize) -> Line<'static> {
    Line::from(vec![
        Span::raw("  "),
        Span::styled(
            format!("{:<key_width$}", format!("[{key}]")),
            Style::default().fg(Color::Cyan),
        ),
        Span::raw(action.to_string()),
    ])
}

fn hints_line(above: bool, below: bool) -> Line<'static> {
    let mut spans = Vec::new();
    if above || below {
        let arrows = match (above, below) {
            (true, true) => "↑↓",
            (false, true) => "↓",
            _ => "↑",
        };
        spans.extend(key_hint(arrows, "more  ", Color::Cyan));
    }
    spans.extend(key_hint("Esc", "close", Color::Cyan));
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_columns_keep_the_groups_whole_and_in_order() {
        let groups = group_lines();
        let text = |lines: &[Line]| lines.iter().map(Line::to_string).collect::<Vec<_>>();
        let one_column = text(&groups.concat());
        let columns = split_in_two(groups);
        let right_starts = columns[1][0].to_string();
        assert!(HELP_GROUPS.iter().any(|(_, title)| *title == right_starts));
        let mut both = text(&columns[0]);
        both.push(String::new());
        both.extend(text(&columns[1]));
        assert_eq!(both, one_column);
    }
}
