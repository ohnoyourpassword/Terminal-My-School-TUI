//! Небольшие расчёты, которые не зависят от сети.

use chrono::{Datelike, Duration, NaiveDate};

/// Среднее арифметическое, игнорируя пустой список.
pub fn average(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let sum: f64 = values.iter().sum();
    Some(sum / values.len() as f64)
}

/// Средневзвешенное по весам оценок.
pub fn weighted(pairs: &[(f64, f64)]) -> Option<f64> {
    let mut total = 0.0;
    let mut weight = 0.0;
    for (value, w) in pairs {
        if *w <= 0.0 {
            continue;
        }
        total += value * w;
        weight += w;
    }
    if weight <= 0.0 {
        None
    } else {
        Some(total / weight)
    }
}

/// Начало учебного года: 1 сентября текущего или предыдущего года.
pub fn academic_year_start(today: NaiveDate) -> NaiveDate {
    let year = if today.month() >= 9 {
        today.year()
    } else {
        today.year() - 1
    };
    NaiveDate::from_ymd_opt(year, 9, 1).unwrap_or(today)
}

/// Окно домашних заданий: две недели назад и две недели вперёд.
pub fn homework_range(today: NaiveDate) -> (NaiveDate, NaiveDate) {
    (today - Duration::days(14), today + Duration::days(14))
}

/// Понедельник недели, в которую попадает дата.
pub fn week_start(date: NaiveDate) -> NaiveDate {
    date - Duration::days(date.weekday().num_days_from_monday() as i64)
}

/// Воскресенье той же недели.
pub fn week_end(date: NaiveDate) -> NaiveDate {
    week_start(date) + Duration::days(6)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn average_is_none_for_empty_slice() {
        assert_eq!(average(&[]), None);
        assert_eq!(average(&[4.0, 5.0]), Some(4.5));
    }

    #[test]
    fn weighted_ignores_zero_weights() {
        let value = weighted(&[(5.0, 2.0), (3.0, 1.0), (2.0, 0.0)]).unwrap();
        assert!((value - 13.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn academic_year_starts_in_september() {
        let january = NaiveDate::from_ymd_opt(2026, 1, 15).unwrap();
        let october = NaiveDate::from_ymd_opt(2026, 10, 1).unwrap();
        assert_eq!(
            academic_year_start(january),
            NaiveDate::from_ymd_opt(2025, 9, 1).unwrap()
        );
        assert_eq!(
            academic_year_start(october),
            NaiveDate::from_ymd_opt(2026, 9, 1).unwrap()
        );
    }

    #[test]
    fn week_bounds_cover_monday_to_sunday() {
        // 13 декабря 2026 — воскресенье.
        let sunday = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
        assert_eq!(sunday.weekday(), chrono::Weekday::Sun);
        assert_eq!(week_start(sunday), NaiveDate::from_ymd_opt(2026, 12, 7).unwrap());
        assert_eq!(week_end(sunday), sunday);
    }
}
