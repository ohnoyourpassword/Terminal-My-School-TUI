use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::region::Region;

/// Всё, что нужно для работы после входа.
///
/// Хранится в одном файле, права 0600. Токены — JWT МЭШ (`access_token`),
/// refresh-токен МЭШ и refresh-токен mos.ru (нужен, когда МЭШ не дал свой).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub region: Region,
    pub access_token: Option<String>,
    pub mesh_refresh_token: Option<String>,
    pub mos_refresh_token: Option<String>,
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    pub profile_id: Option<i64>,
    pub student_id: Option<i64>,
    /// GUID ученика (`contingent_guid`): его ждёт календарь событий
    /// в параметре `person_ids`.
    pub person_id: Option<String>,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            region: Region::moscow(),
            access_token: None,
            mesh_refresh_token: None,
            mos_refresh_token: None,
            client_id: None,
            client_secret: None,
            profile_id: None,
            student_id: None,
            person_id: None,
        }
    }
}

impl Session {
    pub fn logged_in(&self) -> bool {
        self.access_token
            .as_deref()
            .map(|t| !t.trim().is_empty())
            .unwrap_or(false)
    }

    pub fn student_id(&self) -> Result<i64> {
        self.student_id.ok_or_else(|| {
            Error::Message("профиль ученика не загружен, повторите вход".to_string())
        })
    }

    pub fn person_id(&self) -> Result<&str> {
        self.person_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                Error::Message("не загружен идентификатор ученика, повторите вход".to_string())
            })
    }

    pub fn clear_tokens(&mut self) {
        self.access_token = None;
        self.mesh_refresh_token = None;
        self.mos_refresh_token = None;
        self.profile_id = None;
        self.student_id = None;
        self.person_id = None;
    }
}
