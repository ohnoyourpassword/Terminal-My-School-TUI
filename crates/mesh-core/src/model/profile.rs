use serde::Deserialize;

/// Профиль аккаунта и активный ученик.
#[derive(Debug, Clone)]
pub struct Profile {
    /// ФИО владельца аккаунта (родителя или ученика).
    pub name: String,
    /// Все дети, доступные аккаунту.
    pub children: Vec<Child>,
    /// Тот ребёнок, чьи данные показываются.
    pub active: Child,
}

#[derive(Debug, Clone)]
pub struct Child {
    pub id: i64,
    pub name: String,
    pub class_name: String,
    pub school: String,
    pub contingent_guid: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ProfileDto {
    #[serde(default)]
    pub profile: Option<UserProfileDto>,
    #[serde(default)]
    pub children: Option<Vec<ChildDto>>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct UserProfileDto {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub first_name: Option<String>,
    #[serde(default)]
    pub last_name: Option<String>,
    #[serde(default)]
    pub middle_name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ChildDto {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub first_name: Option<String>,
    #[serde(default)]
    pub last_name: Option<String>,
    #[serde(default)]
    pub middle_name: Option<String>,
    #[serde(default)]
    pub class_name: Option<String>,
    #[serde(default)]
    pub contingent_guid: Option<String>,
    #[serde(default)]
    pub school: Option<SchoolDto>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct SchoolDto {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub short_name: Option<String>,
}

impl ChildDto {
    pub(crate) fn into_child(self) -> Option<Child> {
        let id = self.id?;
        let school = self
            .school
            .as_ref()
            .and_then(|s| clean(&s.short_name).or_else(|| clean(&s.name)))
            .unwrap_or("")
            .to_string();
        Some(Child {
            id,
            name: join_name(&self.last_name, &self.first_name, &self.middle_name),
            class_name: clean(&self.class_name).unwrap_or("").to_string(),
            school,
            contingent_guid: clean(&self.contingent_guid).map(str::to_string),
        })
    }
}

/// Собирает «Фамилия Имя Отчество», пропуская пустые части.
pub(crate) fn join_name(
    last: &Option<String>,
    first: &Option<String>,
    middle: &Option<String>,
) -> String {
    let parts = [
        clean(last),
        clean(first),
        clean(middle),
    ];
    let joined = parts
        .iter()
        .flatten()
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    if joined.is_empty() {
        "Без имени".to_string()
    } else {
        joined
    }
}

fn clean(value: &Option<String>) -> Option<&str> {
    value.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::join_name;

    #[test]
    fn joins_only_present_parts() {
        let name = join_name(
            &Some("Иванов".into()),
            &Some("Иван".into()),
            &Some("  ".into()),
        );
        assert_eq!(name, "Иванов Иван");
    }

    #[test]
    fn falls_back_for_empty_name() {
        assert_eq!(join_name(&None, &None, &None), "Без имени");
    }
}
