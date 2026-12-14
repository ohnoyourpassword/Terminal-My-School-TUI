use chrono::NaiveDate;

use crate::error::Result;
use crate::model::{EventDto, EventsResponse, Lesson};

use super::client::{parse_url, MeshClient};

impl MeshClient {
    /// Расписание за диапазон дат (TUI запрашивает сразу неделю).
    ///
    /// Москва отдаёт уроки только через календарь событий; в одном ответе
    /// приходят ещё оценки и краткое описание домашнего задания.
    pub async fn schedule_range(&self, from: NaiveDate, to: NaiveDate) -> Result<Vec<Lesson>> {
        let session = self.session().await;
        let person_id = session.person_id()?.to_string();

        let mut url = parse_url(session.region.events("api/events"))?;
        url.query_pairs_mut()
            .append_pair("person_ids", &person_id)
            .append_pair("begin_date", &from.format("%Y-%m-%d").to_string())
            .append_pair("end_date", &to.format("%Y-%m-%d").to_string())
            .append_pair("expand", "homework,materials,marks")
            .append_pair("with_replacement_groups", "true");

        let dto: EventsResponse = self
            .get_json_with(url, None, |request| request.header("x-mes-role", "student"))
            .await?;

        let mut lessons: Vec<Lesson> = dto
            .response
            .unwrap_or_default()
            .into_iter()
            .filter_map(EventDto::into_lesson)
            .collect();

        lessons.sort_by(|a, b| a.date.cmp(&b.date).then_with(|| a.start.cmp(&b.start)));
        number_per_day(&mut lessons);
        Ok(lessons)
    }
}

/// Сквозная нумерация уроков внутри каждого дня.
fn number_per_day(lessons: &mut [Lesson]) {
    let mut current = String::new();
    let mut number = 0;
    for lesson in lessons.iter_mut() {
        if lesson.date != current {
            current = lesson.date.clone();
            number = 0;
        }
        number += 1;
        lesson.number = number;
    }
}

#[cfg(test)]
mod tests {
    use super::number_per_day;
    use crate::model::Lesson;

    fn lesson(date: &str, start: &str) -> Lesson {
        Lesson {
            date: date.to_string(),
            number: 0,
            start: start.to_string(),
            end: String::new(),
            subject: String::new(),
            room: String::new(),
            teacher: String::new(),
            mark: None,
            missed: false,
            homework: None,
            topic: None,
        }
    }

    #[test]
    fn numbers_lessons_within_each_day() {
        let mut lessons = vec![
            lesson("2026-12-13", "09:00"),
            lesson("2026-12-13", "10:00"),
            lesson("2026-12-14", "09:00"),
        ];
        number_per_day(&mut lessons);
        assert_eq!(lessons[0].number, 1);
        assert_eq!(lessons[1].number, 2);
        assert_eq!(lessons[2].number, 1);
    }
}
