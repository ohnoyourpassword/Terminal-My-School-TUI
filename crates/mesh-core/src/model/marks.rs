use serde::Deserialize;

/// Предмет со средним баллом и оценками.
#[derive(Debug, Clone)]
pub struct Subject {
    pub id: i64,
    pub name: String,
    pub average: f64,
    pub marks: Vec<Mark>,
}

impl Subject {
    pub fn marks_line(&self) -> String {
        self.marks
            .iter()
            .map(|m| m.value.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[derive(Debug, Clone)]
pub struct Mark {
    pub value: String,
    pub weight: f64,
    pub date: Option<String>,
    pub control_form: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct SubjectsDto {
    #[serde(default)]
    pub payload: Option<Vec<SubjectDto>>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct SubjectDto {
    #[serde(default)]
    pub subject_id: Option<i64>,
    #[serde(default)]
    pub subject_name: Option<String>,
    #[serde(default)]
    pub average: Option<String>,
    #[serde(default)]
    pub marks: Option<Vec<MarkDto>>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct MarkDto {
    #[serde(default, deserialize_with = "super::loose::string_opt")]
    pub value: Option<String>,
    #[serde(default)]
    pub weight: Option<f64>,
    #[serde(default)]
    pub date: Option<String>,
    #[serde(default)]
    pub control_form_name: Option<String>,
}

impl SubjectDto {
    pub(crate) fn into_subject(self) -> Subject {
        let marks: Vec<Mark> = self
            .marks
            .unwrap_or_default()
            .into_iter()
            .filter_map(|m| {
                let value = m.value.filter(|v| !v.trim().is_empty())?;
                Some(Mark {
                    value,
                    weight: m.weight.unwrap_or(1.0),
                    date: m.date,
                    control_form: m.control_form_name,
                })
            })
            .collect();

        let average = self
            .average
            .and_then(|value| value.replace(',', ".").parse::<f64>().ok())
            .filter(|value| *value > 0.0)
            .or_else(|| average_of_marks(&marks))
            .unwrap_or(0.0);

        Subject {
            id: self.subject_id.unwrap_or(0),
            name: self
                .subject_name
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "Без названия".to_string()),
            average,
            marks,
        }
    }
}

fn average_of_marks(marks: &[Mark]) -> Option<f64> {
    let values: Vec<f64> = marks
        .iter()
        .filter_map(|m| m.value.replace(',', ".").parse::<f64>().ok())
        .collect();
    if values.is_empty() {
        return None;
    }
    let sum: f64 = values.iter().sum();
    Some(sum / values.len() as f64)
}

#[cfg(test)]
mod tests {
    use super::{average_of_marks, Mark};

    #[test]
    fn average_ignores_non_numeric_marks() {
        let marks = vec![
            Mark {
                value: "5".into(),
                weight: 1.0,
                date: None,
                control_form: None,
            },
            Mark {
                value: "З".into(),
                weight: 1.0,
                date: None,
                control_form: None,
            },
            Mark {
                value: "4".into(),
                weight: 1.0,
                date: None,
                control_form: None,
            },
        ];
        assert_eq!(average_of_marks(&marks), Some(4.5));
    }
}
