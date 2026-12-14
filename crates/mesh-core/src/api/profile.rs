use serde::Deserialize;

use crate::error::{short_body, Error, Result};
use crate::model::{join_name, Child, ChildDto, Profile, ProfileDto};

use super::client::{parse_url, MeshClient};

impl MeshClient {
    /// Загружает профиль и запоминает идентификаторы активного ученика.
    ///
    /// Мобильный API отдаёт `profile` (владелец аккаунта) и `children`
    /// (ученики). Если аккаунт родительский, дальше работаем с выбранным
    /// ребёнком; при первом входе — с первым в списке.
    ///
    /// Если мобильный профиль не отвечает (например, ещё неизвестен
    /// `Profile-Id`), запрашиваем список профилей через ACL и пробуем их
    /// по очереди — как это делает Android-версия.
    pub async fn profile(&self) -> Result<Profile> {
        let (dto, probed_profile_id) = self.load_profile_dto().await?;
        let ProfileDto { profile, children } = dto;

        let children: Vec<Child> = children
            .unwrap_or_default()
            .into_iter()
            .filter_map(ChildDto::into_child)
            .collect();

        if children.is_empty() {
            return Err(Error::Message(
                "в профиле нет учеников — возможно, аккаунт не привязан к школе".to_string(),
            ));
        }

        let saved = self.session().await.student_id;
        let active = children
            .iter()
            .find(|child| Some(child.id) == saved)
            .cloned()
            .unwrap_or_else(|| children[0].clone());

        let profile_id = probed_profile_id
            .or_else(|| profile.as_ref().and_then(|p| p.id))
            .unwrap_or(active.id);
        let account_name = profile
            .as_ref()
            .map(|p| join_name(&p.last_name, &p.first_name, &p.middle_name))
            .unwrap_or_else(|| active.name.clone());

        // Календарь событий ждёт GUID ученика, а не числовой id. Если школа
        // не отдала GUID, подставляем id строкой — сервер обычно понимает.
        let person_id = active
            .contingent_guid
            .clone()
            .filter(|guid| !guid.trim().is_empty())
            .unwrap_or_else(|| active.id.to_string());

        {
            let mut session = self.inner.session.write().await;
            session.profile_id = Some(profile_id);
            session.student_id = Some(active.id);
            session.person_id = Some(person_id);
        }
        self.save().await?;

        Ok(Profile {
            name: account_name,
            children,
            active,
        })
    }

    /// Первая попытка — с текущим `Profile-Id`, затем перебор кандидатов.
    async fn load_profile_dto(&self) -> Result<(ProfileDto, Option<i64>)> {
        let region = self.session().await.region;
        let url = parse_url(region.mobile("profile"))?;

        let mut first_error = match self.get_json::<ProfileDto>(url.clone()).await {
            Ok(dto) => {
                if has_children(&dto) {
                    return Ok((dto, None));
                }
                Error::Message("сервер вернул профиль без учеников".to_string())
            }
            Err(error) => error,
        };

        if let Ok(candidates) = self.profile_candidates().await {
            for id in candidates {
                match self.get_json_as::<ProfileDto>(url.clone(), Some(id)).await {
                    Ok(dto) if has_children(&dto) => return Ok((dto, Some(id))),
                    Ok(_) => {}
                    Err(error) => first_error = error,
                }
            }
        }

        Err(first_error)
    }

    /// `profile_info` из ACL: список профилей аккаунта с типами.
    async fn profile_candidates(&self) -> Result<Vec<i64>> {
        let session = self.session().await;
        let token = self.token().await?;
        let url = parse_url(format!(
            "{}/api/ej/acl/v1/mod-acl/users/profile_info",
            session.region.api_root.trim_end_matches('/')
        ))?;

        let bearer = format!("Bearer {token}");
        let auth_token = token.clone();
        let subsystem = session.region.subsystem.clone();
        let response = self
            .inner
            .http
            .send(&url, |client| {
                client
                    .get(url.clone())
                    .header("Authorization", bearer.clone())
                    .header("Auth-Token", auth_token.clone())
                    .header("Partner-Source-Id", "MOBILE")
                    .header("x-mes-subsystem", subsystem.clone())
                    .header("Accept", "application/json")
            })
            .await?;

        let status = response.status();
        let body = response.text().await?;
        if !status.is_success() {
            return Err(Error::Api {
                status: status.as_u16(),
                body: short_body(&body),
            });
        }

        let items: Vec<ProfileInfoItem> = serde_json::from_str(&body)
            .map_err(|e| Error::Decode(format!("profile_info: {e}")))?;
        Ok(order_candidates(items))
    }
}

#[derive(Debug, Deserialize)]
struct ProfileInfoItem {
    #[serde(default)]
    id: i64,
    #[serde(default, rename = "type")]
    kind: Option<String>,
}

fn has_children(dto: &ProfileDto) -> bool {
    dto.children
        .as_ref()
        .map(|children| !children.is_empty())
        .unwrap_or(false)
}

/// Ученик важнее родителя: с него и начинаем перебор.
fn order_candidates(items: Vec<ProfileInfoItem>) -> Vec<i64> {
    let mut items: Vec<ProfileInfoItem> = items.into_iter().filter(|item| item.id != 0).collect();
    items.sort_by_key(|item| match item.kind.as_deref() {
        Some(kind) if kind.eq_ignore_ascii_case("StudentProfile") => 0,
        Some(kind) if kind.eq_ignore_ascii_case("ParentProfile") => 1,
        _ => 2,
    });

    let mut ids = Vec::new();
    for item in items {
        if !ids.contains(&item.id) {
            ids.push(item.id);
        }
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::{order_candidates, ProfileInfoItem};

    fn item(id: i64, kind: &str) -> ProfileInfoItem {
        ProfileInfoItem {
            id,
            kind: Some(kind.to_string()),
        }
    }

    #[test]
    fn student_profiles_go_first() {
        let ids = order_candidates(vec![
            item(3, "ParentProfile"),
            item(2, "StudentProfile"),
            item(1, "Other"),
        ]);
        assert_eq!(ids, vec![2, 3, 1]);
    }

    #[test]
    fn zero_and_duplicates_are_dropped() {
        let ids = order_candidates(vec![
            item(0, "StudentProfile"),
            item(5, "StudentProfile"),
            item(5, "ParentProfile"),
        ]);
        assert_eq!(ids, vec![5]);
    }
}
