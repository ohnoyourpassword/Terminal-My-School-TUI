use ratatui::layout::{Constraint, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Block, Borders, Cell, Paragraph, Row, Table};
use ratatui::Frame;
use mesh_core::gpa;

use crate::app::App;

pub fn draw(frame: &mut Frame, app: &App, area: Rect) {
    let averages: Vec<f64> = app
        .subjects
        .iter()
        .map(|subject| subject.average)
        .filter(|value| *value > 0.0)
        .collect();
    let title = match gpa::average(&averages) {
        Some(value) => format!(" Оценки · средний {value:.2} "),
        None => " Оценки ".to_string(),
    };
    let block = Block::default().borders(Borders::ALL).title(title);

    if app.subjects.is_empty() {
        let text = if app.marks_loading {
            "Загрузка…"
        } else {
            "Оценок нет"
        };
        frame.render_widget(
            Paragraph::new(text)
                .block(block)
                .style(Style::default().fg(Color::Gray)),
            area,
        );
        return;
    }

    let header = Row::new(vec!["Предмет", "Средний", "Оценки"]).style(
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    );

    let rows = app
        .subjects
        .iter()
        .skip(app.scroll as usize)
        .map(|subject| {
            Row::new(vec![
                Cell::from(subject.name.clone()),
                Cell::from(format!("{:.2}", subject.average)),
                Cell::from(subject.marks_line()),
            ])
        });

    let widths = vec![
        Constraint::Min(24),
        Constraint::Length(8),
        Constraint::Min(20),
    ];

    let table = Table::new(rows, widths)
        .header(header)
        .column_spacing(1)
        .block(block);
    frame.render_widget(table, area);
}
