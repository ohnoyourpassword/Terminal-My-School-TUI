use serde::Deserialize;

/// Домашнее задание.
#[derive(Debug, Clone)]
pub struct Homework {
    pub id: Option<i64>,
    pub subject: String,
    pub description: String,
    /// Срок сдачи (`date` из API).
    pub due: String,
    /// Дата выдачи (`date_assigned_on`).
    pub assigned: String,
    pub done: bool,
    /// `OO`, `AE`, `EC` — обычное, внеурочная деятельность, электронный курс.
    pub kind: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct HomeworksDto {
    #[serde(default)]
    pub payload: Option<Vec<HomeworkDto>>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct HomeworkDto {
    #[serde(default)]
    pub homework_entry_student_id: Option<i64>,
    #[serde(default)]
    pub subject_name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub date: Option<String>,
    #[serde(default)]
    pub date_assigned_on: Option<String>,
    #[serde(default)]
    pub is_done: Option<bool>,
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
}

impl HomeworkDto {
    pub(crate) fn into_homework(self) -> Homework {
        Homework {
            id: self.homework_entry_student_id,
            subject: self
                .subject_name
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "Без предмета".to_string()),
            description: self
                .description
                .map(|s| s.trim().to_string())
                .unwrap_or_default(),
            due: self.date.unwrap_or_default(),
            assigned: self.date_assigned_on.unwrap_or_default(),
            done: self.is_done.unwrap_or(false),
            kind: self.kind.unwrap_or_else(|| "OO".to_string()),
        }
    }
}
