use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};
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
    let average = gpa::average(&averages);
    let done = app.homework.iter().filter(|item| item.done).count();

    let mut lines: Vec<Line> = Vec::new();
    lines.push(field("Аккаунт", &app.profile.name));
    lines.push(field("Ученик", &app.profile.active.name));
    lines.push(field("Класс", &app.profile.active.class_name));
    lines.push(field("Школа", &app.profile.active.school));

    if let Some(guid) = &app.profile.active.contingent_guid {
        lines.push(field("Ученик ID", guid));
    }

    lines.push(Line::from(""));
    lines.push(match average {
        Some(value) => Line::from(vec![
            label("Средний балл"),
            Span::styled(
                format!("{value:.2}"),
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        None => field("Средний балл", "нет данных"),
    });
    lines.push(field("Предметов", &app.subjects.len().to_string()));
    lines.push(field(
        "Заданий",
        &format!("{} из {} выполнено", done, app.homework.len()),
    ));

    if app.profile.children.len() > 1 {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "Дети в аккаунте:",
            Style::default().add_modifier(Modifier::BOLD),
        )));
        for child in &app.profile.children {
            let marker = if child.id == app.profile.active.id {
                "→"
            } else {
                " "
            };
            lines.push(Line::from(format!(
                " {marker} {} ({})",
                child.name, child.class_name
            )));
        }
    }

    let paragraph = Paragraph::new(lines)
        .block(Block::default().borders(Borders::ALL).title(" Профиль "))
        .wrap(Wrap { trim: false })
        .scroll((app.scroll, 0));
    frame.render_widget(paragraph, area);
}

fn field(name: &str, value: &str) -> Line<'static> {
    Line::from(vec![
        label(name),
        Span::raw(value.to_string()),
    ])
}

fn label(name: &str) -> Span<'static> {
    Span::styled(format!("{name:<14}"), Style::default().fg(Color::Gray))
}
