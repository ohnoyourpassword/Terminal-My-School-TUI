use chrono::{Datelike, NaiveDate, Weekday};

/// «Сегодня, 13 декабря» / «Завтра, 14 декабря» / «пятница, 19 декабря».
pub fn day_title(date: NaiveDate, today: NaiveDate) -> String {
    let delta = (date - today).num_days();
    match delta {
        0 => format!("Сегодня, {}", human_date(date)),
        1 => format!("Завтра, {}", human_date(date)),
        -1 => format!("Вчера, {}", human_date(date)),
        _ => human_date(date),
    }
}

pub fn human_date(date: NaiveDate) -> String {
    const MONTHS: [&str; 12] = [
        "января",
        "февраля",
        "марта",
        "апреля",
        "мая",
        "июня",
        "июля",
        "августа",
        "сентября",
        "октября",
        "ноября",
        "декабря",
    ];
    let month = MONTHS[(date.month0() as usize).min(11)];
    format!("{}, {} {}", weekday(date.weekday()), date.day(), month)
}

/// `2026-12-13T00:00:00` → `13.12`.
pub fn short_date(raw: &str) -> String {
    let date = raw.get(..10).unwrap_or(raw);
    match NaiveDate::parse_from_str(date, "%Y-%m-%d") {
        Ok(parsed) => format!("{:02}.{:02}", parsed.day(), parsed.month()),
        Err(_) => date.to_string(),
    }
}

/// Схлопывает пробелы и обрезает длинный текст по символам.
pub fn compact(text: &str, limit: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= limit {
        flat
    } else {
        let mut cut: String = flat.chars().take(limit).collect();
        cut.push('…');
        cut
    }
}

fn weekday(day: Weekday) -> &'static str {
    match day {
        Weekday::Mon => "понедельник",
        Weekday::Tue => "вторник",
        Weekday::Wed => "среда",
        Weekday::Thu => "четверг",
        Weekday::Fri => "пятница",
        Weekday::Sat => "суббота",
        Weekday::Sun => "воскресенье",
    }
}
