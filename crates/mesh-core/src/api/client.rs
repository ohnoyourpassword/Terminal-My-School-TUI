use std::sync::Arc;

use reqwest::RequestBuilder;
use serde::de::DeserializeOwned;
use tokio::sync::RwLock;
use url::Url;

use crate::auth::{self, jwt};
use crate::error::{short_body, Error, Result};
use crate::net::Http;
use crate::session::Session;
use crate::store::Store;

/// HTTP-клиент МЭШ с автоматическим обновлением токена.
///
/// Клонируется дёшево: внутри `Arc`, поэтому TUI может передавать его
/// в фоновые задачи.
#[derive(Clone)]
pub struct MeshClient {
    pub(crate) inner: Arc<Inner>,
}

pub(crate) struct Inner {
    pub(crate) http: Http,
    pub(crate) session: RwLock<Session>,
    pub(crate) store: Store,
}

impl MeshClient {
    pub fn new(session: Session, store: Store) -> Result<Self> {
        Ok(Self::with_http(session, store, Http::new()?))
    }

    /// Клиент с уже созданным сетевым слоем: так закреплённые адреса DNS
    /// (и обход сломанного резолвера) переиспользуются между запросами.
    pub fn with_http(session: Session, store: Store, http: Http) -> Self {
        Self {
            inner: Arc::new(Inner {
                http,
                session: RwLock::new(session),
                store,
            }),
        }
    }

    pub async fn session(&self) -> Session {
        self.inner.session.read().await.clone()
    }

    pub async fn save(&self) -> Result<()> {
        let snapshot = self.session().await;
        self.inner.store.save(&snapshot)
    }

    /// Обновляет токен: сначала пробует refresh-токен МЭШ, затем mos.ru.
    pub async fn refresh(&self) -> Result<()> {
        let snapshot = self.session().await;
        let outcome = if snapshot.mesh_refresh_token.is_some() {
            match auth::refresh_mesh(&self.inner.http, &snapshot).await {
                Ok(outcome) => outcome,
                Err(_) => auth::refresh_mos(&self.inner.http, &snapshot).await?,
            }
        } else {
            auth::refresh_mos(&self.inner.http, &snapshot).await?
        };

        {
            let mut session = self.inner.session.write().await;
            session.access_token = Some(outcome.mesh.access_token);
            if let Some(refresh) = outcome.mesh.refresh_token {
                session.mesh_refresh_token = Some(refresh);
            }
            if let Some(mos_refresh) = outcome.mos_refresh_token {
                session.mos_refresh_token = Some(mos_refresh);
            }
            if let Some(profile_id) = outcome
                .mesh
                .profile_id
                .and_then(|id| id.parse::<i64>().ok())
            {
                session.profile_id = Some(profile_id);
            }
        }

        self.save().await
    }

    pub(crate) async fn token(&self) -> Result<String> {
        let current = self.inner.session.read().await.access_token.clone();
        if let Some(token) = current {
            if !jwt::is_expired(&token) {
                return Ok(token);
            }
        }
        self.refresh().await?;
        self.inner
            .session
            .read()
            .await
            .access_token
            .clone()
            .ok_or(Error::Unauthorized)
    }

    pub(crate) async fn get_json<T: DeserializeOwned>(&self, url: Url) -> Result<T> {
        self.get_json_as(url, None).await
    }

    /// Запрос с явным `Profile-Id` в обход сохранённого в сессии.
    pub(crate) async fn get_json_as<T: DeserializeOwned>(
        &self,
        url: Url,
        profile_id: Option<i64>,
    ) -> Result<T> {
        self.get_json_with(url, profile_id, identity).await
    }

    /// То же, но с возможностью добавить заголовки конкретному запросу
    /// (например, `x-mes-role` для календаря событий).
    pub(crate) async fn get_json_with<T, F>(
        &self,
        url: Url,
        profile_id: Option<i64>,
        decorate: F,
    ) -> Result<T>
    where
        T: DeserializeOwned,
        F: Fn(RequestBuilder) -> RequestBuilder + Copy,
    {
        let mut token = self.token().await?;
        let mut response = self.send(&url, &token, profile_id, decorate).await?;

        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            self.refresh().await?;
            token = self.token().await?;
            response = self.send(&url, &token, profile_id, decorate).await?;
        }

        let status = response.status();
        let body = response.text().await?;
        if !status.is_success() {
            return Err(Error::Api {
                status: status.as_u16(),
                body: short_body(&body),
            });
        }
        serde_json::from_str(&body)
            .map_err(|e| Error::Decode(format!("{e}; ответ: {}", short_body(&body))))
    }

    async fn send<F>(
        &self,
        url: &Url,
        token: &str,
        profile_id: Option<i64>,
        decorate: F,
    ) -> Result<reqwest::Response>
    where
        F: Fn(RequestBuilder) -> RequestBuilder + Copy,
    {
        let session = self.session().await;
        let bearer = format!("Bearer {token}");
        let subsystem = session.region.subsystem.clone();
        // Как в Android-версии: без известного профиля отправляем 0.
        let profile = profile_id.or(session.profile_id).unwrap_or(0).to_string();

        self.inner
            .http
            .send(url, |client| {
                let request = client
                    .get(url.clone())
                    .header("Authorization", bearer.clone())
                    .header("Accept", "application/json")
                    .header("Accept-Language", "ru")
                    .header("X-Mes-Subsystem", subsystem.clone())
                    .header("client-type", "diary-mobile")
                    .header("Profile-Id", profile.clone());
                decorate(request)
            })
            .await
    }
}

fn identity(request: RequestBuilder) -> RequestBuilder {
    request
}

pub(crate) fn parse_url(raw: String) -> Result<Url> {
    Url::parse(&raw).map_err(|e| Error::Message(format!("некорректный URL {raw}: {e}")))
}

#[cfg(test)]
mod tests {
    use super::parse_url;

    #[test]
    fn parse_url_keeps_query() {
        let url = parse_url("https://school.mos.ru/api/family/mobile/v1/profile?x=1".into()).unwrap();
        assert_eq!(url.host_str(), Some("school.mos.ru"));
        assert_eq!(url.query(), Some("x=1"));
    }

    #[test]
    fn parse_url_rejects_garbage() {
        assert!(parse_url("не ссылка".into()).is_err());
    }
}
