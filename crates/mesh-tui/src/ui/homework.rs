use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};
use ratatui::Frame;

use crate::app::App;

use super::util::{compact, short_date};

pub fn draw(frame: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .title(format!(" Домашние задания · {} ", app.homework.len()));

    let mut lines: Vec<Line> = Vec::new();
    if app.homework.is_empty() {
        lines.push(Line::from(if app.homework_loading {
            "Загрузка…"
        } else {
            "Заданий нет"
        }));
    }

    for item in &app.homework {
        let (mark, mark_style) = if item.done {
            ("✓", Style::default().fg(Color::Green))
        } else {
            ("•", Style::default().fg(Color::Yellow))
        };

        lines.push(Line::from(vec![
            Span::styled(format!(" {mark} "), mark_style),
            Span::styled(
                item.subject.clone(),
                Style::default().add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("   до {}", short_date(&item.due)),
                Style::default().fg(Color::Gray),
            ),
        ]));

        if !item.description.is_empty() {
            lines.push(Line::from(Span::styled(
                format!("   {}", compact(&item.description, 160)),
                Style::default().fg(Color::Gray),
            )));
        }
    }

    let paragraph = Paragraph::new(lines)
        .block(block)
        .wrap(Wrap { trim: false })
        .scroll((app.scroll, 0));
    frame.render_widget(paragraph, area);
}
