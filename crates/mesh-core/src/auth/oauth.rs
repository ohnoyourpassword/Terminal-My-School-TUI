//! Поток OAuth 2.0 PKCE для mos.ru и обмен токена mos.ru на JWT МЭШ.
//!
//! Схема повторяет Android-клиент:
//! 1. `POST /sps/oauth/register` со встроенным software statement — получаем
//!    `client_id`/`client_secret`;
//! 2. открываем `login.mos.ru` с PKCE и после входа забираем `code`;
//! 3. меняем `code` на токен mos.ru;
//! 4. меняем токен mos.ru на токен МЭШ через `v3/auth/sudir/auth`.
//!
//! Встроенный `INITIAL_ACCESS_TOKEN` публичный (он лежит в исходниках
//! Android-версии), но mos.ru может его отозвать. Тогда регистрацию нужно
//! обновить из свежего релиза Android-клиента.

use std::collections::HashMap;

use base64::Engine;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

use crate::error::{short_body, Error, Result};
use crate::net::Http;
use crate::session::Session;

use super::pkce::Pkce;

const AUTH_ENDPOINT: &str = "https://login.mos.ru/sps/oauth/ae";
const TOKEN_ENDPOINT: &str = "https://login.mos.ru/sps/oauth/te";
const REGISTER_ENDPOINT: &str = "https://login.mos.ru/sps/oauth/register";
const MESH_AUTH_ENDPOINT: &str = "https://school.mos.ru/v3/auth/sudir/auth";

const REDIRECT_URI: &str = "dnevnik-mes://oauth2redirect";
const REDIRECT_URI_ENCODED: &str = "dnevnik-mes%3A%2F%2Foauth2redirect";
const SOFTWARE_ID: &str = "dnevnik-mes";
const DEVICE_TYPE: &str = "android_phone";
const SCOPES: &str = "birthday+contacts+openid+profile+snils+blitz_change_password+blitz_user_rights+blitz_qr_auth";

/// JWT-заявление о программном обеспечении, выданное mos.ru клиенту
/// `dnevnik-mes`. Значение перенесено из Android-версии без изменений.
const SOFTWARE_STATEMENT: &str = "eyJraWQiOiJkZWZhdWx0IiwidHlwIjoiSldUIiwiYmxpdHo6a2luZCI6IlNPRlRfU1RNIiwiYWxnIjoiUlMyNTYifQ.eyJncmFudF90eXBlcyI6WyJhdXRob3JpemF0aW9uX2NvZGUiLCJjbGllbnRfY3JlZGVudGlhbHMiLCJyZWZyZXNoX3Rva2VuIiwidXJuOmlldGY6cGFyYW1zOm9hdXRoOmdyYW50LXR5cGU6dG9rZW4tZXhjaGFuZ2UiXSwic2NvcGUiOiJiaXJ0aGRheSBibGl0el9jaGFuZ2VfcGFzc3dvcmQgYmxpdHpfcXJfYXV0aCBibGl0el91c2VyX3JpZ2h0cyBjb250YWN0cyBvcGVuaWQgcHJvZmlsZSBzbmlscyIsImp0aSI6ImZmZjkwZWQ1LTZiZGQtNDU3OC1hYTMyLTc3YzQ0NTIwY2YzNSIsInNvZnR3YXJlX2lkIjoiZG5ldm5pay1tZXMiLCJzb2Z0d2FyZV92ZXJzaW9uIjoiMyIsInJlc3BvbnNlX3R5cGVzIjpbImNvZGUiXSwiaWF0IjoxNzg1OTI1NTMwLCJpc3MiOiJodHRwczovL2xvZ2luLm1vcy5ydSIsInJlZGlyZWN0X3VyaXMiOlsiZG5ldm5pay1tZXM6LyJdLCJhdWQiOlsiZG5ldm5pay1tZXMiXX0.MdwxLwmvFsGHAYYrq7EVR-uiMy7w3-cVc4UXCi2dU1uQjSFucgvVju4hl_EXlFHKbj6WHn_RRIM9RTku2h7FXhr0SmEv1Dm47oDb3CPhtcipSjPdQ0xKLU1dymM_HTsAYHGtlwIFdUmsPnFE2BOHjQ6HOr6lzLJ0mk7WxRkZDqkYehxhhT2ZV3b9SplggJBP92UId6X1Ad2QpRLATiPEKqViRbd1coEpdD907jYOE0lMwJ8f2S5C2mAsUKdTZrqHR7rnPvm5LTlIN0yBd3d92jkUYmgHBSMwki8YQb7gb736iZv1XZf6eN2CQP1jNDsuQeggUaMx_jws1D7t1qRSJg";

/// Начальный токен для регистрации OAuth-клиента (публичный, из Android-версии).
const INITIAL_ACCESS_TOKEN: &str =
    "ZPw1bweVJlJAGrRzXRTjPpToF53DOWCr2c5hGSUJQZvuE9MtLEOuQXGSFAAmiT5NlAYyzTwUaWbsaXLg7s0Pvg";

/// Данные, которые нужно сохранить между печатью ссылки и вставкой редиректа.
#[derive(Debug, Clone)]
pub struct PendingLogin {
    pub url: String,
    pub state: String,
    pub verifier: String,
    pub client_id: String,
    pub client_secret: String,
    /// Куда mos.ru вернёт код; участвует и в обмене кода на токен.
    pub redirect_uri: String,
}

impl PendingLogin {
    /// Тот же клиент, но с другим `redirect_uri` — для входа через
    /// локальный сервер (`http://127.0.0.1:<порт>/cb`).
    pub fn with_redirect(&self, redirect_uri: &str) -> PendingLogin {
        let pkce = Pkce::generate();
        let state = random_hex(16);
        let encoded: String =
            url::form_urlencoded::byte_serialize(redirect_uri.as_bytes()).collect();
        let url = format!(
            "{AUTH_ENDPOINT}?scope={SCOPES}&access_type=offline&response_type=code\
             &state={state}&client_id={}&redirect_uri={encoded}\
             &code_challenge={}&code_challenge_method=S256",
            self.client_id, pkce.challenge
        );
        PendingLogin {
            url,
            state,
            verifier: pkce.verifier,
            client_id: self.client_id.clone(),
            client_secret: self.client_secret.clone(),
            redirect_uri: redirect_uri.to_string(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct MeshTokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub profile_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RefreshOutcome {
    pub mesh: MeshTokens,
    pub mos_refresh_token: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RegisterResponse {
    client_id: String,
    #[serde(default)]
    client_secret: String,
}

#[derive(Debug, Deserialize)]
struct MosTokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
}

#[derive(Debug, Serialize)]
struct RegisterRequest<'a> {
    software_id: &'a str,
    device_type: &'a str,
    software_statement: &'a str,
}

/// Регистрирует OAuth-клиент и готовит ссылку для входа.
pub async fn begin(http: &Http) -> Result<PendingLogin> {
    let url = parse_endpoint(REGISTER_ENDPOINT)?;
    let body = RegisterRequest {
        software_id: SOFTWARE_ID,
        device_type: DEVICE_TYPE,
        software_statement: SOFTWARE_STATEMENT,
    };
    let response = http
        .send(&url, |client| {
            client
                .post(url.clone())
                .bearer_auth(INITIAL_ACCESS_TOKEN)
                .json(&body)
        })
        .await?;
    let value = json_response(response, "регистрация OAuth-клиента").await?;
    let registered: RegisterResponse = serde_json::from_value(value)
        .map_err(|e| Error::Decode(format!("ответ регистрации: {e}")))?;

    let pkce = Pkce::generate();
    let state = random_hex(16);
    let url = build_auth_url(&registered.client_id, &state, &pkce.challenge);

    Ok(PendingLogin {
        url,
        state,
        verifier: pkce.verifier,
        client_id: registered.client_id,
        client_secret: registered.client_secret,
        redirect_uri: REDIRECT_URI.to_string(),
    })
}

/// Готовит вход для уже зарегистрированного клиента без `prompt=login`.
///
/// Нужен после входа по одноразовой ссылке: сессия на `login.mos.ru` уже
/// есть, поэтому `/ae` сразу отвечает редиректом с кодом, и мы получаем
/// обычные access- и refresh-токены.
pub fn silent_login(client_id: &str, client_secret: &str) -> PendingLogin {
    let pkce = Pkce::generate();
    let state = random_hex(16);
    let url = format!(
        "{AUTH_ENDPOINT}?scope={SCOPES}&access_type=offline&response_type=code\
         &state={state}&client_id={client_id}&redirect_uri={REDIRECT_URI_ENCODED}\
         &code_challenge={}&code_challenge_method=S256",
        pkce.challenge
    );

    PendingLogin {
        url,
        state,
        verifier: pkce.verifier,
        client_id: client_id.to_string(),
        client_secret: client_secret.to_string(),
        redirect_uri: REDIRECT_URI.to_string(),
    }
}

/// Завершает вход: принимает ссылку редиректа (или голый `code`).
pub async fn finish(http: &Http, pending: &PendingLogin, input: &str) -> Result<Session> {
    let (code, state) = parse_redirect(input)?;
    if let Some(state) = state {
        if state != pending.state {
            return Err(Error::Message(
                "параметр state не совпал с сохранённым — ссылка устарела или подменена"
                    .to_string(),
            ));
        }
    }

    let basic = base64::engine::general_purpose::STANDARD
        .encode(format!("{}:{}", pending.client_id, pending.client_secret));

    let mut form: HashMap<&str, &str> = HashMap::new();
    form.insert("grant_type", "authorization_code");
    form.insert("code", code.as_str());
    form.insert("redirect_uri", pending.redirect_uri.as_str());
    form.insert("code_verifier", pending.verifier.as_str());

    let url = parse_endpoint(TOKEN_ENDPOINT)?;
    let basic_header = format!("Basic {basic}");
    let response = http
        .send(&url, |client| {
            client
                .post(url.clone())
                .header(reqwest::header::AUTHORIZATION, basic_header.clone())
                .form(&form)
        })
        .await?;
    let value = json_response(response, "обмен кода на токен mos.ru").await?;
    let mos: MosTokenResponse = serde_json::from_value(value)
        .map_err(|e| Error::Decode(format!("токен mos.ru: {e}")))?;

    let mesh = mesh_login(http, &mos.access_token).await?;

    let mut session = Session::default();
    session.access_token = Some(mesh.access_token);
    session.mesh_refresh_token = mesh.refresh_token.clone();
    session.mos_refresh_token = mos.refresh_token;
    session.client_id = Some(pending.client_id.clone());
    session.client_secret = Some(pending.client_secret.clone());
    session.profile_id = mesh.profile_id.and_then(|id| id.parse::<i64>().ok());
    Ok(session)
}

/// Меняет токен mos.ru на токен МЭШ.
pub async fn mesh_login(http: &Http, mos_access_token: &str) -> Result<MeshTokens> {
    let url = parse_endpoint(MESH_AUTH_ENDPOINT)?;
    let body = serde_json::json!({
        "user_authentication_for_mobile_request": {
            "mos_access_token": mos_access_token
        }
    });
    let response = http
        .send(&url, |client| client.post(url.clone()).json(&body))
        .await?;
    let value = json_response(response, "вход в МЭШ").await?;
    parse_mesh_token(&value)
        .ok_or_else(|| Error::Decode("сервер МЭШ не вернул access_token".to_string()))
}

/// Обновление токена МЭШ по его refresh-токену.
pub async fn refresh_mesh(http: &Http, session: &Session) -> Result<RefreshOutcome> {
    let refresh = session
        .mesh_refresh_token
        .as_deref()
        .ok_or(Error::Unauthorized)?;
    let raw = format!(
        "{}/v3/token/refresh",
        session.region.api_root.trim_end_matches('/')
    );
    let url = parse_endpoint(&raw)?;
    let mut form: HashMap<&str, &str> = HashMap::new();
    form.insert("refresh_token", refresh);

    let response = http
        .send(&url, |client| client.post(url.clone()).form(&form))
        .await?;
    let value = json_response(response, "обновление токена МЭШ").await?;
    let mesh = parse_mesh_token(&value)
        .ok_or_else(|| Error::Decode("обновление не вернуло токен".to_string()))?;
    Ok(RefreshOutcome {
        mesh,
        mos_refresh_token: None,
    })
}

/// Резервный путь: обновляем токен mos.ru и заново получаем токен МЭШ.
pub async fn refresh_mos(http: &Http, session: &Session) -> Result<RefreshOutcome> {
    let refresh = session
        .mos_refresh_token
        .as_deref()
        .ok_or(Error::Unauthorized)?;
    let client_id = session
        .client_id
        .as_deref()
        .ok_or_else(|| Error::Message("нет client_id, требуется повторный вход".to_string()))?;
    let client_secret = session.client_secret.as_deref().unwrap_or("");

    let basic = base64::engine::general_purpose::STANDARD
        .encode(format!("{client_id}:{client_secret}"));
    let mut form: HashMap<&str, &str> = HashMap::new();
    form.insert("grant_type", "refresh_token");
    form.insert("refresh_token", refresh);

    let url = parse_endpoint(TOKEN_ENDPOINT)?;
    let basic_header = format!("Basic {basic}");
    let response = http
        .send(&url, |client| {
            client
                .post(url.clone())
                .header(reqwest::header::AUTHORIZATION, basic_header.clone())
                .form(&form)
        })
        .await?;
    let value = json_response(response, "обновление токена mos.ru").await?;
    let mos: MosTokenResponse = serde_json::from_value(value)
        .map_err(|e| Error::Decode(format!("обновление mos.ru: {e}")))?;

    let mesh = mesh_login(http, &mos.access_token).await?;
    Ok(RefreshOutcome {
        mesh,
        mos_refresh_token: mos.refresh_token,
    })
}

fn build_auth_url(client_id: &str, state: &str, challenge: &str) -> String {
    format!(
        "{AUTH_ENDPOINT}?scope={SCOPES}&access_type=offline&response_type=code\
         &state={state}&client_id={client_id}&redirect_uri={REDIRECT_URI_ENCODED}\
         &prompt=login&code_challenge={challenge}&code_challenge_method=S256"
    )
}

/// Разбирает адрес эндпоинта, который всегда должен быть корректным.
fn parse_endpoint(raw: &str) -> Result<Url> {
    Url::parse(raw).map_err(|e| Error::Message(format!("некорректный адрес {raw}: {e}")))
}

/// Понимает и полную ссылку `dnevnik-mes://oauth2redirect?code=...`, и просто код.
fn parse_redirect(input: &str) -> Result<(String, Option<String>)> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(Error::Message("пустая ссылка редиректа".to_string()));
    }
    // Голый код — просто строка без схемы и параметров.
    if !trimmed.contains("://") && !trimmed.contains("code=") {
        return Ok((trimmed.to_string(), None));
    }
    let url = Url::parse(trimmed)
        .map_err(|e| Error::Message(format!("не удалось разобрать ссылку: {e}")))?;
    let mut code = None;
    let mut state = None;
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "code" => code = Some(value.into_owned()),
            "state" => state = Some(value.into_owned()),
            _ => {}
        }
    }
    match code {
        Some(code) if !code.is_empty() => Ok((code, state)),
        _ => Err(Error::Message(
            "в ссылке нет параметра code — скопируйте адрес целиком".to_string(),
        )),
    }
}

fn parse_mesh_token(value: &Value) -> Option<MeshTokens> {
    let target = value
        .get("user_authentication_for_mobile_response")
        .unwrap_or(value);

    let access_token = target
        .get("mesh_access_token")
        .or_else(|| target.get("token"))
        .or_else(|| target.get("access_token"))?
        .as_str()?
        .to_string();

    let refresh_token = target
        .get("mesh_refresh_token")
        .or_else(|| target.get("refreshToken"))
        .or_else(|| target.get("refresh_token"))
        .and_then(Value::as_str)
        .map(str::to_string);

    let profile_id = target
        .get("profile_id")
        .or_else(|| value.get("profile_id"))
        .and_then(|id| {
            id.as_str()
                .map(str::to_string)
                .or_else(|| id.as_i64().map(|n| n.to_string()))
        });

    Some(MeshTokens {
        access_token,
        refresh_token,
        profile_id,
    })
}

async fn json_response(response: reqwest::Response, what: &str) -> Result<Value> {
    let status = response.status();
    let text = response.text().await?;
    if !status.is_success() {
        return Err(Error::Api {
            status: status.as_u16(),
            body: format!("{what}: {}", short_body(&text)),
        });
    }
    serde_json::from_str(&text)
        .map_err(|e| Error::Decode(format!("{what}: {e}; ответ: {}", short_body(&text))))
}

fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::thread_rng().fill_bytes(&mut buf);
    let mut out = String::with_capacity(bytes * 2);
    for byte in buf {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::parse_redirect;

    #[test]
    fn parses_full_redirect() {
        let (code, state) =
            parse_redirect("dnevnik-mes://oauth2redirect?code=abc123&state=xyz").unwrap();
        assert_eq!(code, "abc123");
        assert_eq!(state.as_deref(), Some("xyz"));
    }

    #[test]
    fn accepts_bare_code() {
        let (code, state) = parse_redirect("  abc123  ").unwrap();
        assert_eq!(code, "abc123");
        assert!(state.is_none());
    }

    #[test]
    fn rejects_redirect_without_code() {
        assert!(parse_redirect("dnevnik-mes://oauth2redirect?state=xyz").is_err());
    }
}
