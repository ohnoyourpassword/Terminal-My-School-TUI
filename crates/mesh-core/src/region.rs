use serde::{Deserialize, Serialize};

/// Описание региона. Пока поддерживается только Москва: остальные регионы
/// в Android-версии требуют отдельных OAuth-потоков и другой структуры API,
/// поэтому сознательно не тащим их в первую версию.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Region {
    pub id: u32,
    pub title: String,
    /// Корень API, например `https://school.mos.ru`.
    pub api_root: String,
    /// `x-mes-subsystem` для мобильного API.
    pub subsystem: String,
}

impl Region {
    pub fn moscow() -> Self {
        Self {
            id: 77,
            title: "Москва (МЭШ)".to_string(),
            api_root: "https://school.mos.ru".to_string(),
            subsystem: "familymp".to_string(),
        }
    }

    pub fn mobile(&self, path: &str) -> String {
        format!(
            "{}/api/family/mobile/v1/{}",
            self.api_root.trim_end_matches('/'),
            path.trim_start_matches('/')
        )
    }

    pub fn web(&self, path: &str) -> String {
        format!(
            "{}/api/family/web/v1/{}",
            self.api_root.trim_end_matches('/'),
            path.trim_start_matches('/')
        )
    }

    /// Календарь событий: единственный источник расписания для Москвы.
    pub fn events(&self, path: &str) -> String {
        format!(
            "{}/api/eventcalendar/v1/{}",
            self.api_root.trim_end_matches('/'),
            path.trim_start_matches('/')
        )
    }
}
