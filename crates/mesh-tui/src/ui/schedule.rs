use ratatui::layout::{Constraint, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Block, Borders, Cell, Paragraph, Row, Table};
use ratatui::Frame;

use crate::app::App;

use super::util::{compact, day_title};

pub fn draw(frame: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .title(format!(" {} ", day_title(app.day, app.today)));

    let lessons = app.day_lessons();
    if lessons.is_empty() {
        let text = if app.schedule_loading {
            "Загрузка…"
        } else {
            "Уроков нет"
        };
        frame.render_widget(
            Paragraph::new(text)
                .block(block)
                .style(Style::default().fg(Color::Gray)),
            area,
        );
        return;
    }

    let header = Row::new(vec!["№", "Время", "Предмет", "Каб.", "Учитель", "Оценка"]).style(
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    );

    let rows = lessons.iter().map(|lesson| {
        let mark = lesson.mark.clone().unwrap_or_else(|| "·".to_string());
        let style = if lesson.missed {
            Style::default().fg(Color::Red)
        } else {
            Style::default()
        };
        let subject = match &lesson.topic {
            Some(topic) => format!("{} · {}", lesson.subject, compact(topic, 40)),
            None => lesson.subject.clone(),
        };
        Row::new(vec![
            Cell::from(lesson.number.to_string()),
            Cell::from(lesson.time()),
            Cell::from(subject),
            Cell::from(lesson.room.clone()),
            Cell::from(lesson.teacher.clone()),
            Cell::from(mark),
        ])
        .style(style)
    });

    let widths = vec![
        Constraint::Length(3),
        Constraint::Length(12),
        Constraint::Min(20),
        Constraint::Length(6),
        Constraint::Length(22),
        Constraint::Length(6),
    ];

    let table = Table::new(rows, widths)
        .header(header)
        .column_spacing(1)
        .block(block);
    frame.render_widget(table, area);
}
