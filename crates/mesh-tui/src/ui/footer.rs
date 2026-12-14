use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::app::App;

pub fn draw(frame: &mut Frame, app: &App, area: Rect) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints(vec![Constraint::Length(1), Constraint::Length(1)])
        .split(area);

    let hints = " q выход · Tab вкладка · 1–4 раздел · ←/→ день · t сегодня · r обновить · ↑/↓ прокрутка";
    frame.render_widget(
        Paragraph::new(hints).style(Style::default().fg(Color::DarkGray)),
        rows[0],
    );

    let status = if app.status.is_empty() {
        if app.any_loading() {
            "Загрузка…".to_string()
        } else {
            "Готово".to_string()
        }
    } else if app.any_loading() {
        format!("{} · загрузка…", app.status)
    } else {
        app.status.clone()
    };
    frame.render_widget(
        Paragraph::new(status).style(Style::default().fg(Color::Yellow)),
        rows[1],
    );
}
