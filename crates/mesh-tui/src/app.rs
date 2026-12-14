use chrono::{Local, NaiveDate};
use crossterm::event::{KeyCode, KeyEvent};
use mesh_core::gpa;
use mesh_core::model::{Homework, Lesson, Profile, Subject};
use mesh_core::MeshClient;
use tokio::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Schedule,
    Marks,
    Homework,
    Profile,
}

impl Tab {
    pub const ALL: [Tab; 4] = [Tab::Schedule, Tab::Marks, Tab::Homework, Tab::Profile];

    pub fn index(self) -> usize {
        match self {
            Tab::Schedule => 0,
            Tab::Marks => 1,
            Tab::Homework => 2,
            Tab::Profile => 3,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Tab::Schedule => "Расписание",
            Tab::Marks => "Оценки",
            Tab::Homework => "Домашние задания",
            Tab::Profile => "Профиль",
        }
    }
}

pub enum Msg {
    Schedule(NaiveDate, Result<Vec<Lesson>, String>),
    Marks(Result<Vec<Subject>, String>),
    Homework(Result<Vec<Homework>, String>),
}

/// Состояние интерфейса. Вся сеть живёт в фоновых задачах, сюда приходят
/// только готовые результаты через канал.
pub struct App {
    pub client: MeshClient,
    pub profile: Profile,
    pub tab: Tab,
    pub today: NaiveDate,
    /// День, который показан на вкладке «Расписание».
    pub day: NaiveDate,
    /// Понедельник загруженной недели.
    pub week_start: NaiveDate,
    /// Уроки всей недели, включая оценки и короткие ДЗ.
    pub lessons: Vec<Lesson>,
    pub subjects: Vec<Subject>,
    pub homework: Vec<Homework>,
    pub status: String,
    pub scroll: u16,
    pub quit: bool,
    pub schedule_loading: bool,
    pub marks_loading: bool,
    pub homework_loading: bool,
    pub schedule_loaded: bool,
    pub marks_loaded: bool,
    pub homework_loaded: bool,
    schedule_dirty: bool,
    tx: mpsc::UnboundedSender<Msg>,
    pub rx: mpsc::UnboundedReceiver<Msg>,
}

impl App {
    pub fn new(client: MeshClient, profile: Profile) -> Self {
        let today = Local::now().date_naive();
        let (tx, rx) = mpsc::unbounded_channel();
        Self {
            client,
            profile,
            tab: Tab::Schedule,
            today,
            day: today,
            week_start: gpa::week_start(today),
            lessons: Vec::new(),
            subjects: Vec::new(),
            homework: Vec::new(),
            status: String::new(),
            scroll: 0,
            quit: false,
            schedule_loading: false,
            marks_loading: false,
            homework_loading: false,
            schedule_loaded: false,
            marks_loaded: false,
            homework_loaded: false,
            schedule_dirty: false,
            tx,
            rx,
        }
    }

    /// Стартовая загрузка: всё, что нужно для первой отрисовки.
    pub fn start(&mut self) {
        self.request_schedule();
        self.request_marks();
        self.request_homework();
    }

    pub fn any_loading(&self) -> bool {
        self.schedule_loading || self.marks_loading || self.homework_loading
    }

    /// Уроки выбранного дня.
    pub fn day_lessons(&self) -> Vec<&Lesson> {
        let day = self.day_string();
        self.lessons
            .iter()
            .filter(|lesson| lesson.date == day)
            .collect()
    }

    fn day_string(&self) -> String {
        self.day.format("%Y-%m-%d").to_string()
    }

    pub fn request_schedule(&mut self) {
        if self.schedule_loading {
            self.schedule_dirty = true;
            return;
        }
        self.schedule_loading = true;
        self.schedule_loaded = false;
        self.lessons.clear();

        let client = self.client.clone();
        let tx = self.tx.clone();
        let week = self.week_start;
        tokio::spawn(async move {
            let result = client
                .schedule_range(week, week + chrono::Duration::days(6))
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(Msg::Schedule(week, result));
        });
    }

    pub fn request_marks(&mut self) {
        if self.marks_loading {
            return;
        }
        self.marks_loading = true;
        let client = self.client.clone();
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let result = client.subjects().await.map_err(|e| e.to_string());
            let _ = tx.send(Msg::Marks(result));
        });
    }

    pub fn request_homework(&mut self) {
        if self.homework_loading {
            return;
        }
        self.homework_loading = true;
        let client = self.client.clone();
        let tx = self.tx.clone();
        let (from, to) = gpa::homework_range(self.today);
        tokio::spawn(async move {
            let result = client.homework(from, to).await.map_err(|e| e.to_string());
            let _ = tx.send(Msg::Homework(result));
        });
    }

    pub fn on_msg(&mut self, msg: Msg) {
        match msg {
            Msg::Schedule(week, result) => {
                self.schedule_loading = false;
                if week == self.week_start {
                    match result {
                        Ok(lessons) => {
                            self.lessons = lessons;
                            self.schedule_loaded = true;
                            self.status = format!("Расписание обновлено в {}", now());
                        }
                        Err(error) => self.status = format!("Расписание: {error}"),
                    }
                } else {
                    self.schedule_dirty = true;
                }
                if self.schedule_dirty {
                    self.schedule_dirty = false;
                    self.request_schedule();
                }
            }
            Msg::Marks(result) => {
                self.marks_loading = false;
                match result {
                    Ok(subjects) => {
                        self.subjects = subjects;
                        self.marks_loaded = true;
                        self.status = format!("Оценки обновлены в {}", now());
                    }
                    Err(error) => self.status = format!("Оценки: {error}"),
                }
            }
            Msg::Homework(result) => {
                self.homework_loading = false;
                match result {
                    Ok(items) => {
                        self.homework = items;
                        self.homework_loaded = true;
                        self.status = format!("Домашние задания обновлены в {}", now());
                    }
                    Err(error) => self.status = format!("Домашние задания: {error}"),
                }
            }
        }
    }

    pub fn on_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => self.quit = true,
            KeyCode::Tab => self.cycle_tab(1),
            KeyCode::BackTab => self.cycle_tab(-1),
            KeyCode::Char('1') => self.switch_tab(Tab::Schedule),
            KeyCode::Char('2') => self.switch_tab(Tab::Marks),
            KeyCode::Char('3') => self.switch_tab(Tab::Homework),
            KeyCode::Char('4') => self.switch_tab(Tab::Profile),
            KeyCode::Left if self.tab == Tab::Schedule => self.change_day(-1),
            KeyCode::Right if self.tab == Tab::Schedule => self.change_day(1),
            KeyCode::Char('t') => self.go_today(),
            KeyCode::Char('r') => self.reload_current(),
            KeyCode::Up | KeyCode::Char('k') => {
                self.scroll = self.scroll.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.scroll = self.scroll.saturating_add(1);
            }
            KeyCode::Home => self.scroll = 0,
            KeyCode::End => self.scroll = self.max_scroll(),
            _ => {}
        }
    }

    fn cycle_tab(&mut self, delta: i32) {
        let count = Tab::ALL.len() as i32;
        let next = (self.tab.index() as i32 + delta).rem_euclid(count) as usize;
        self.switch_tab(Tab::ALL[next]);
    }

    pub fn switch_tab(&mut self, tab: Tab) {
        self.tab = tab;
        self.scroll = 0;
        match tab {
            Tab::Schedule
                if !self.schedule_loaded || self.week_start != gpa::week_start(self.day) =>
            {
                self.week_start = gpa::week_start(self.day);
                self.schedule_loaded = false;
                self.request_schedule();
            }
            Tab::Marks if !self.marks_loaded => self.request_marks(),
            Tab::Homework if !self.homework_loaded => self.request_homework(),
            _ => {}
        }
    }

    fn reload_current(&mut self) {
        match self.tab {
            Tab::Schedule => self.request_schedule(),
            Tab::Marks => self.request_marks(),
            Tab::Homework => self.request_homework(),
            Tab::Profile => {
                self.marks_loaded = false;
                self.request_marks();
            }
        }
    }

    fn change_day(&mut self, delta: i64) {
        let Some(day) = self.day.checked_add_signed(chrono::Duration::days(delta)) else {
            return;
        };
        self.day = day;
        self.scroll = 0;
        // Внутри загруженной недели сеть не нужна.
        if day < self.week_start || day > gpa::week_end(self.week_start) {
            self.week_start = gpa::week_start(day);
            self.request_schedule();
        }
    }

    fn go_today(&mut self) {
        if self.day == self.today && self.week_start == gpa::week_start(self.today) {
            return;
        }
        self.day = self.today;
        self.scroll = 0;
        if self.tab == Tab::Schedule {
            let week = gpa::week_start(self.today);
            if week != self.week_start {
                self.week_start = week;
                self.request_schedule();
            }
        }
    }

    fn max_scroll(&self) -> u16 {
        match self.tab {
            Tab::Schedule => 0,
            Tab::Marks => self.subjects.len().saturating_sub(1) as u16,
            Tab::Homework => (self.homework.len() * 2).saturating_sub(1) as u16,
            Tab::Profile => 12,
        }
    }
}

fn now() -> String {
    Local::now().format("%H:%M").to_string()
}
