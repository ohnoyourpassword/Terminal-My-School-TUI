use serde::Deserialize;

use super::profile::join_name;

/// Урок на конкретный день.
#[derive(Debug, Clone)]
pub struct Lesson {
    /// `2026-12-13`.
    pub date: String,
    /// Номер урока внутри дня, начиная с 1.
    pub number: usize,
    pub start: String,
    pub end: String,
    pub subject: String,
    pub room: String,
    pub teacher: String,
    pub mark: Option<String>,
    pub missed: bool,
    pub homework: Option<String>,
    pub topic: Option<String>,
}

impl Lesson {
    pub fn time(&self) -> String {
        match (self.start.is_empty(), self.end.is_empty()) {
            (false, false) => format!("{}–{}", self.start, self.end),
            (false, true) => self.start.clone(),
            _ => "—".to_string(),
        }
    }
}

/// Ответ календаря событий: один запрос на диапазон дат.
#[derive(Debug, Deserialize)]
pub(crate) struct EventsResponse {
    #[serde(default)]
    pub response: Option<Vec<EventDto>>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct EventDto {
    #[serde(default)]
    pub start_at: Option<String>,
    #[serde(default)]
    pub finish_at: Option<String>,
    #[serde(default)]
    pub subject_name: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub room_name: Option<String>,
    #[serde(default)]
    pub room_number: Option<String>,
    #[serde(default)]
    pub teacher: Option<TeacherDto>,
    #[serde(default)]
    pub author: Option<TeacherDto>,
    #[serde(default)]
    pub marks: Option<Vec<MarkDto>>,
    #[serde(default)]
    pub cancelled: Option<bool>,
    #[serde(default)]
    pub is_missed_lesson: Option<bool>,
    #[serde(default)]
    pub homework: Option<EventHomeworkDto>,
    #[serde(default)]
    pub lesson_theme: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct TeacherDto {
    #[serde(default)]
    pub first_name: Option<String>,
    #[serde(default)]
    pub last_name: Option<String>,
    #[serde(default)]
    pub middle_name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct MarkDto {
    #[serde(default, deserialize_with = "super::loose::string_opt")]
    pub value: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct EventHomeworkDto {
    #[serde(default)]
    pub descriptions: Option<Vec<String>>,
}

impl EventDto {
    pub(crate) fn into_lesson(self) -> Option<Lesson> {
        if self.cancelled.unwrap_or(false) {
            return None;
        }

        let subject = self
            .subject_name
            .filter(|s| !s.trim().is_empty())
            .or_else(|| self.title.filter(|s| !s.trim().is_empty()))?;

        let start_at = self.start_at?;
        let (date, start) = split_datetime(&start_at);
        if date.is_empty() {
            return None;
        }
        let end = self
            .finish_at
            .map(|raw| split_datetime(&raw).1)
            .unwrap_or_default();

        let teacher = self
            .teacher
            .or(self.author)
            .map(|t| join_name(&t.last_name, &t.first_name, &t.middle_name))
            .unwrap_or_default();

        let room = self
            .room_name
            .filter(|s| !s.trim().is_empty())
            .or(self.room_number)
            .unwrap_or_default();

        let marks: Vec<String> = self
            .marks
            .unwrap_or_default()
            .into_iter()
            .filter_map(|m| m.value)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .collect();
        let mark = if marks.is_empty() {
            None
        } else {
            Some(marks.join(" "))
        };

        let homework = self
            .homework
            .map(|h| {
                h.descriptions
                    .unwrap_or_default()
                    .into_iter()
                    .map(|d| d.trim().to_string())
                    .filter(|d| !d.is_empty())
                    .collect::<Vec<_>>()
                    .join("; ")
            })
            .filter(|d| !d.is_empty());

        let topic = self
            .lesson_theme
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());

        Some(Lesson {
            date,
            number: 0,
            start,
            end,
            subject,
            room,
            teacher,
            mark,
            missed: self.is_missed_lesson.unwrap_or(false),
            homework,
            topic,
        })
    }
}

/// `2026-12-13T09:00:00+03:00` или `2026-12-13 09:00` → (`2026-12-13`, `09:00`).
pub(crate) fn split_datetime(raw: &str) -> (String, String) {
    let raw = raw.trim();
    let date = raw.get(..10).unwrap_or(raw).to_string();
    let time = raw
        .get(11..16)
        .filter(|_| raw.len() > 10)
        .unwrap_or("")
        .to_string();
    (date, time)
}

#[cfg(test)]
mod tests {
    use super::split_datetime;

    #[test]
    fn splits_iso_datetime() {
        let (date, time) = split_datetime("2026-12-13T09:05:00+03:00");
        assert_eq!(date, "2026-12-13");
        assert_eq!(time, "09:05");
    }

    #[test]
    fn splits_date_without_time() {
        let (date, time) = split_datetime("2026-12-13");
        assert_eq!(date, "2026-12-13");
        assert_eq!(time, "");
    }
}
