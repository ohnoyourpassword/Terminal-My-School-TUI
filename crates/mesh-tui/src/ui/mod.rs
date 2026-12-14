mod footer;
mod header;
mod homework;
mod marks;
mod profile;
mod schedule;
mod util;

use std::io;
use std::time::Duration;

use anyhow::Result;
use crossterm::event::{self, Event, KeyEventKind};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::{Frame, Terminal};

use crate::app::{App, Tab};

pub async fn run(app: &mut App) -> Result<()> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let result = event_loop(&mut terminal, app).await;

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;
    result
}

async fn event_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
) -> Result<()> {
    loop {
        {
            // Отдельная неизменяемая ссылка: после отрисовки она заканчивается,
            // и можно снова брать `app` изменяемо.
            let app: &App = app;
            terminal.draw(|frame| draw(frame, app))?;
        }

        if event::poll(Duration::from_millis(200))? {
            if let Event::Key(key) = event::read()? {
                if key.kind == KeyEventKind::Press {
                    app.on_key(key);
                }
            }
        }

        while let Ok(msg) = app.rx.try_recv() {
            app.on_msg(msg);
        }

        if app.quit {
            return Ok(());
        }
    }
}

fn draw(frame: &mut Frame, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints(vec![
            Constraint::Length(2),
            Constraint::Min(3),
            Constraint::Length(2),
        ])
        .split(frame.area());

    header::draw(frame, app, chunks[0]);
    match app.tab {
        Tab::Schedule => schedule::draw(frame, app, chunks[1]),
        Tab::Marks => marks::draw(frame, app, chunks[1]),
        Tab::Homework => homework::draw(frame, app, chunks[1]),
        Tab::Profile => profile::draw(frame, app, chunks[1]),
    }
    footer::draw(frame, app, chunks[2]);
}
