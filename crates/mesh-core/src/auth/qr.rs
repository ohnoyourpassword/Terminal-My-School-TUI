//! Вход без редиректа `dnevnik-mes://` — «как `gh auth login`».
//!
//! Схема повторяет headless-вход mos.ru (как в Android-версии):
//!
//! 1. терминал открывает OAuth-вход и берёт одноразовую ссылку
//!    (`/sps/login/methods/headless/qrCode/pull`);
//! 2. ссылку открывают в браузере (или сканируют в приложении МЭШ) и подтверждают;
//! 3. `qrCode/complete` завершает вход, после чего возможны два пути:
//!    - код **своего** клиента (`dnevnik-mes`) — access- и refresh-токены;
//!    - callback веб-клиента школы — cookie `aupd_token`, тот же JWT МЭШ.
//!
//! QR-ссылка берётся у страницы метода входа (`methods/headless`, затем
//! `methods/password`) с `bo` нашего клиента: тогда подтверждение авторизует
//! приложение и mos.ru возвращает код в `dnevnik-mes://oauth2redirect`.
//! Если так не выходит, используется веб-клиент `dnevnik.mos.ru` — его
//! callback кладёт токен в cookie.
//!
//! Cookie хранятся «плоско», как в Android-версии: один набор на все хосты.
//! Строгий cookie-банк `reqwest` различает домены, и цепочка `login.mos.ru` →
//! `school.mos.ru` теряет половину cookie.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reqwest::cookie::CookieStore;
use reqwest::header::HeaderValue;
use reqwest::redirect::Policy;
use reqwest::{Client, Response};
use serde_json::Value;
use url::Url;

use crate::error::{short_body, Error, Result};
use crate::net::Http;
use crate::session::Session;

use super::oauth::{self, PendingLogin};

const LOGIN: &str = "https://login.mos.ru";
const SCHOOL: &str = "https://school.mos.ru";

/// Веб-клиент МЭШ: его страница входа умеет QR, а callback забирает токен.
const WEB_CLIENT_ID: &str = "dnevnik.mos.ru";
const WEB_REDIRECT: &str = "https://school.mos.ru/v3/auth/sudir/callback";
const WEB_SCOPE: &str = "openid profile birthday contacts snils blitz_user_rights \
                          blitz_change_password offline_access";

/// Редирект в приложение: его терминал читает как обычный заголовок.
const APP_REDIRECT: &str = "dnevnik-mes://";
const APP_REDIRECT_URL: &str = "dnevnik-mes://oauth2redirect";

/// Веб-клиент прикидывается браузером: сервер по-разному отвечает
/// мобильным и десктопным клиентам.
const USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:159.0) Gecko/20100101 Firefox/159.0";
const HTML_ACCEPT: &str = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";
const JSON_ACCEPT: &str = "application/json, text/javascript, */*; q=0.01";
const LANGUAGE: &str = "ru-RU,ru;q=0.9,en-US;q=0.8,en;q=0.7";

/// Сколько ждём подтверждения ссылки в браузере.
const CONFIRM_TIMEOUT: Duration = Duration::from_secs(300);
const POLL: Duration = Duration::from_secs(1);
const REFRESH_EVERY: Duration = Duration::from_secs(3);

/// Чем закончилось подтверждение.
enum Complete {
    /// mos.ru вернул код прямо в приложение.
    App(String),
    /// Следующий шаг — callback школы (за ним стоит токен в cookie).
    School(String),
    /// Остановились на обычной странице.
    Page,
}

/// Проходит вход по одноразовой ссылке и возвращает готовую сессию.
///
/// `on_link` вызывается, когда сервер выдал новую ссылку для подтверждения:
/// её нужно показать пользователю.
pub async fn login<F>(http: &Http, pending: &PendingLogin, mut on_link: F) -> Result<Session>
where
    F: FnMut(&str),
{
    // Адреса mos.ru могли быть ранее закреплены обходом DNS — новый клиент
    // должен унаследовать их, иначе первый же запрос снова упадёт в таймаут.
    http.pin_host("login.mos.ru").await;
    http.pin_host("school.mos.ru").await;

    let jar = Arc::new(FlatJar::default());
    let direct = make_client(http, jar.clone(), Policy::none()).await?;

    // Прошлые подсказки о роли (`auth_flag`, `subsystem_id`,
    // `aupd_current_role`) не ставим: Android-версия входит по QR с пустым
    // cookie-банком, а навязанная роль ломает привязку к школе (`E1112`).
    let mut code = None;
    let mut school = None;
    let mut started = false;

    // 1. QR-страница нашего клиента: подтверждение авторизует приложение,
    //    и код приходит прямо в `dnevnik-mes://oauth2redirect`.
    match qr_app(&direct, &jar, pending, &mut on_link).await? {
        Some(Complete::App(url)) => {
            code = Some(url);
            started = true;
        }
        Some(Complete::School(url)) => {
            school = Some(url);
            started = true;
        }
        Some(Complete::Page) => started = true,
        None => {}
    }

    // 2. Запасной путь: QR веб-клиента МЭШ — его страница выдаёт ссылку,
    //    а callback школы кладёт `aupd_token`.
    if !started {
        let page = open_entry(&direct, &web_entry()).await?;
        debug_stage(&jar, "open_entry", &page);
        if is_app_code(&page) {
            code = Some(page);
        } else {
            match wait_for_confirm(&direct, &page, &jar, &mut on_link).await? {
                Complete::App(url) => code = Some(url),
                Complete::School(url) => school = Some(url),
                Complete::Page => {}
            }
        }
    }

    // 3. Callback школы — сразу и с тем cookie-банком, что собрался сам:
    //    именно так идёт Android-версия. Код одноразовый, поэтому школа
    //    пробуется до любых других запросов.
    if let Some(callback) = &school {
        if let Err(err) = walk(&direct, &jar, callback).await {
            if debug_enabled() {
                eprintln!("[debug] school: {err}");
            }
        }
    }

    // 4. Код нашего клиента: так получаются обычные access- и refresh-токены.
    if session_token(&jar).is_none() {
        if code.is_none() {
            code = app_code(&direct, &jar, pending).await;
        }
        if let Some(url) = code {
            match oauth::finish(http, pending, &url).await {
                Ok(session) => return Ok(session),
                Err(err) => {
                    if debug_enabled() {
                        eprintln!("[debug] finish: {err}");
                    }
                }
            }
        }
    }

    // 5. Школа не приняла сессию без подсказки о роли — пробуем роли,
    //    которые встречаются в МЭШ. Код мог сгореть, поэтому это лишь
    //    попытка: важнее увидеть в отладке причину из `errorInfo`.
    if session_token(&jar).is_none() {
        if let Some(callback) = &school {
            for role in role_hints() {
                jar.set("aupd_current_role", &role);
                if let Err(err) = walk(&direct, &jar, callback).await {
                    if debug_enabled() {
                        eprintln!("[debug] school {role}: {err}");
                    }
                }
                if session_token(&jar).is_some() {
                    break;
                }
            }
        }
    }

    match session_token(&jar) {
        Some(token) => {
            let mut session = Session::default();
            session.access_token = Some(token);
            session.client_id = Some(pending.client_id.clone());
            session.client_secret = Some(pending.client_secret.clone());
            Ok(session)
        }
        None => Err(Error::Message(
            "вход подтверждён, но МЭШ не выдал токен — попробуйте ещё раз".to_string(),
        )),
    }
}

/// Вход веб-клиента МЭШ: его страница умеет QR, а callback забирает токен.
fn web_entry() -> String {
    Url::parse_with_params(
        &format!("{LOGIN}/sps/oauth/ae"),
        &[
            ("response_type", "code"),
            ("access_type", "offline"),
            ("client_id", WEB_CLIENT_ID),
            ("scope", WEB_SCOPE),
            ("redirect_uri", WEB_REDIRECT),
        ],
    )
    .map(|url| url.to_string())
    .unwrap_or_default()
}

/// Ссылка входа нашего клиента. `extra` — необязательный параметр OAuth,
/// например `prompt=none`.
///
/// `prompt=login` из регистрации убираем: после подтверждения с ним mos.ru
/// снова показывает пароль вместо кода.
fn app_entry(pending: &PendingLogin, extra: Option<&str>) -> String {
    let Some((base, query)) = pending.url.split_once('?') else {
        return pending.url.clone();
    };
    let mut parts: Vec<&str> = query
        .split('&')
        .filter(|part| !part.is_empty() && !part.starts_with("prompt="))
        .collect();
    if let Some(extra) = extra {
        parts.push(extra);
    }
    format!("{base}?{}", parts.join("&"))
}

/// QR-страница нашего клиента: страница метода входа с `bo` — исходной
/// OAuth-ссылкой. `methods/password` для клиента приложения QR не даёт
/// (`pull` отвечает `choose_one`), поэтому сначала пробуем `headless`.
fn methods_entry(pending: &PendingLogin, path: &str) -> String {
    let full = app_entry(pending, None);
    let original = full.strip_prefix(LOGIN).unwrap_or(&full);
    Url::parse_with_params(&format!("{LOGIN}{path}"), &[("bo", original)])
        .map(|url| url.to_string())
        .unwrap_or_default()
}

/// Настоящий код приложения, а не ошибка вроде `error=login_required`.
fn is_app_code(url: &str) -> bool {
    url.starts_with(APP_REDIRECT) && url.contains("code=")
}

/// Плоский cookie-банк: один набор cookie на все хосты.
///
/// Так устроен cookie-jar Android-версии, и именно из-за этого её цепочки
/// входа работают: `login.mos.ru` и `school.mos.ru` видят cookie друг друга.
#[derive(Default)]
struct FlatJar {
    cookies: Mutex<BTreeMap<String, String>>,
}

impl FlatJar {
    fn get(&self, name: &str) -> Option<String> {
        self.cookies.lock().ok()?.get(name).cloned()
    }

    fn set(&self, name: &str, value: &str) {
        if let Ok(mut jar) = self.cookies.lock() {
            jar.insert(name.to_string(), value.to_string());
        }
    }

    fn remove(&self, name: &str) {
        if let Ok(mut jar) = self.cookies.lock() {
            jar.remove(name);
        }
    }

    fn names(&self) -> Vec<String> {
        self.cookies
            .lock()
            .map(|jar| jar.keys().cloned().collect())
            .unwrap_or_default()
    }

    fn header(&self) -> Option<HeaderValue> {
        let jar = self.cookies.lock().ok()?;
        let mut pairs: Vec<String> = Vec::with_capacity(jar.len());
        for (name, value) in jar.iter() {
            // В cookie-банк попадает всё, включая служебные `errorInfo` с
            // JSON и пробелами: такие значения в заголовок не годятся —
            // из-за одного плохого cookie пропали бы все остальные.
            if !header_part_ok(name) || !header_part_ok(value) {
                continue;
            }
            pairs.push(format!("{name}={value}"));
        }
        if pairs.is_empty() {
            return None;
        }
        HeaderValue::from_str(&pairs.join("; ")).ok()
    }
}

/// Годится ли кусок `name=value` для заголовка `Cookie`.
fn header_part_ok(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b';' | b',' | b'"' | b'\\'))
}

impl CookieStore for FlatJar {
    fn set_cookies(&self, cookie_headers: &mut dyn Iterator<Item = &HeaderValue>, _url: &Url) {
        let Ok(mut jar) = self.cookies.lock() else {
            return;
        };
        for value in cookie_headers {
            let Ok(text) = value.to_str() else {
                continue;
            };
            // Значение — всё до первой `;`, дальше идут атрибуты.
            let pair = text.split(';').next().unwrap_or_default().trim();
            let Some((name, value)) = pair.split_once('=') else {
                continue;
            };
            let (name, value) = (name.trim(), value.trim());
            if name.is_empty() {
                continue;
            }
            if value.is_empty() {
                jar.remove(name);
            } else {
                jar.insert(name.to_string(), value.to_string());
            }
        }
    }

    fn cookies(&self, _url: &Url) -> Option<HeaderValue> {
        self.header()
    }
}

async fn make_client(http: &Http, jar: Arc<FlatJar>, redirect: Policy) -> Result<Client> {
    Ok(http
        .builder()
        .await?
        .cookie_provider(jar)
        .user_agent(USER_AGENT)
        .redirect(redirect)
        .build()?)
}

/// Открывает страницу входа и идёт по редиректам, пока они есть.
///
/// Возвращает адрес последней страницы; если сессия уже была, это может быть
/// сразу `dnevnik-mes://oauth2redirect?code=…`.
async fn open_entry(client: &Client, start: &str) -> Result<String> {
    let mut current = Url::parse(start)
        .map_err(|e| Error::Message(format!("некорректный адрес входа: {e}")))?;

    for _ in 0..10 {
        let response = client
            .get(current.clone())
            .header(reqwest::header::ACCEPT, HTML_ACCEPT)
            .header(reqwest::header::ACCEPT_LANGUAGE, LANGUAGE)
            .header(reqwest::header::REFERER, format!("{SCHOOL}/"))
            .send()
            .await?;

        let location = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let body = response.text().await.unwrap_or_default();

        let Some(location) = location else {
            if debug_enabled() {
                let preview: String = body.chars().take(1200).collect();
                eprintln!(
                    "[debug] entry body: {}",
                    preview.replace('\n', " ").replace('\r', " ")
                );
            }
            return Ok(current.to_string());
        };
        if location.starts_with(APP_REDIRECT) {
            return Ok(location);
        }
        current = current.join(&location).map_err(|e| {
            Error::Message(format!("некорректный редирект {location}: {e}"))
        })?;
    }

    Ok(current.to_string())
}

/// QR-вход нашего клиента через страницу метода входа (`methods/headless`,
/// затем `methods/password`).
///
/// `Ok(None)` — страница недоступна, нужен запасной путь (веб-клиент).
async fn qr_app<F>(
    direct: &Client,
    jar: &FlatJar,
    pending: &PendingLogin,
    on_link: &mut F,
) -> Result<Option<Complete>>
where
    F: FnMut(&str),
{
    let methods = format!("{LOGIN}/sps/login/methods/");
    for path in ["/sps/login/methods/headless", "/sps/login/methods/password"] {
        let entry = methods_entry(pending, path);
        if debug_enabled() {
            eprintln!("[debug] entry {path}: {entry}");
        }
        let page = open_entry(direct, &entry).await?;
        debug_stage(jar, &format!("methods {path}"), &page);
        // Ошибка OAuth (`error=…`) или чужой хост — эту страницу пропускаем.
        if !page.starts_with(&methods) {
            continue;
        }
        match wait_for_confirm(direct, &page, jar, on_link).await {
            Ok(complete) => return Ok(Some(complete)),
            Err(err) => {
                if debug_enabled() {
                    eprintln!("[debug] qr_app {path}: {err}");
                }
            }
        }
    }
    Ok(None)
}

/// Идёт по редиректам от адреса школы: callback кладёт `aupd_token`.
async fn walk(client: &Client, jar: &FlatJar, start: &str) -> Result<()> {
    let mut current = start.to_string();

    for _ in 0..10 {
        let response = client
            .get(&current)
            .header(reqwest::header::ACCEPT, HTML_ACCEPT)
            .header(reqwest::header::ACCEPT_LANGUAGE, LANGUAGE)
            .header(reqwest::header::REFERER, format!("{LOGIN}/"))
            .send()
            .await?;

        debug_hop(jar, &current, response.status(), &response);
        if session_token(jar).is_some() {
            let _ = response.text().await;
            return Ok(());
        }

        let location = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let _ = response.text().await;

        let Some(location) = location else {
            return Ok(());
        };
        current = resolve(&current, &location)?;
    }

    Ok(())
}

/// Пробует получить код нашего клиента на уже подтверждённой сессии.
///
/// После входа по ссылке `/ae` иногда отвечает не кодом, а снова страницей
/// пароля: причина — остатки прошлой авторизации в cookie. Пробуем несколько
/// вариантов, от самого «чистого» к самому строгому.
async fn app_code(direct: &Client, jar: &FlatJar, pending: &PendingLogin) -> Option<String> {
    if let Some(url) = try_app_entry(direct, jar, pending, "app_entry", None).await {
        return Some(url);
    }

    // `prompt=none`: сервер не должен показывать формы, только код или ошибку.
    if let Some(url) =
        try_app_entry(direct, jar, pending, "app_entry_none", Some("prompt=none")).await
    {
        return Some(url);
    }

    // `oauth_az` относится к прошлой авторизации — убираем.
    jar.remove("oauth_az");
    if let Some(url) = try_app_entry(direct, jar, pending, "app_entry_clean", None).await {
        return Some(url);
    }

    // Совсем чистая сессия: только cookie mos.ru.
    for name in [
        "auth_flag",
        "subsystem_id",
        "aupd_current_role",
        "errorInfo",
        "forLinking",
        "aupd_service_token",
        "origin",
        "fm",
    ] {
        jar.remove(name);
    }
    if let Some(url) = try_app_entry(direct, jar, pending, "app_entry_bare", None).await {
        return Some(url);
    }

    // Диагностика: жива ли сессия вообще — веб-клиенту код выдали бы сразу.
    match open_entry(direct, &web_entry()).await {
        Ok(url) => debug_stage(jar, "web_probe", &url),
        Err(err) => {
            if debug_enabled() {
                eprintln!("[debug] web_probe: {err}");
            }
        }
    }

    None
}

async fn try_app_entry(
    direct: &Client,
    jar: &FlatJar,
    pending: &PendingLogin,
    stage: &str,
    extra: Option<&str>,
) -> Option<String> {
    let entry = app_entry(pending, extra);
    match open_entry(direct, &entry).await {
        Ok(url) => {
            debug_stage(jar, stage, &url);
            is_app_code(&url).then_some(url)
        }
        Err(err) => {
            if debug_enabled() {
                eprintln!("[debug] {stage}: {err}");
            }
            None
        }
    }
}

/// Диагностика по `MESH_DEBUG=1`: адрес шага и имена cookie в банке.
fn debug_enabled() -> bool {
    std::env::var_os("MESH_DEBUG").is_some()
}

fn debug_stage(jar: &FlatJar, stage: &str, url: &str) {
    if !debug_enabled() {
        return;
    }
    eprintln!("[debug] {stage}: {url}");
    eprintln!("[debug] cookies: {}", jar.names().join(", "));
    eprintln!("[debug] aupd_token: {}", session_token(jar).is_some());
}

/// Крутит опрос, пока вход не подтвердят в браузере.
async fn wait_for_confirm<F>(
    client: &Client,
    page: &str,
    jar: &FlatJar,
    on_link: &mut F,
) -> Result<Complete>
where
    F: FnMut(&str),
{
    let deadline = Instant::now() + CONFIRM_TIMEOUT;
    let mut last_link = String::new();
    let mut last_refresh = Instant::now();
    let mut last_command = String::new();
    let mut unknown = 0;
    let mut failures = 0;

    while Instant::now() < deadline {
        tokio::time::sleep(POLL).await;

        let pull = match pull(client, page).await {
            Ok(value) => {
                failures = 0;
                value
            }
            Err(_) => {
                failures += 1;
                if failures >= 15 && last_link.is_empty() {
                    return Err(Error::Message(
                        "mos.ru не выдал ссылку для входа — попробуйте ещё раз".to_string(),
                    ));
                }
                continue;
            }
        };

        let command = pull
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if debug_enabled() && command != last_command {
            eprintln!("[debug] pull: {command}");
        }
        last_command = command.to_string();

        match command {
            "showQRCode" => {
                unknown = 0;
                if let Some(link) = pull.get("link").and_then(Value::as_str) {
                    if !link.is_empty() {
                        // Ссылка бывает относительной — показывать её нужно целиком.
                        let link = Url::parse(page)
                            .and_then(|base| base.join(link))
                            .map(|url| url.to_string())
                            .unwrap_or_else(|_| link.to_string());
                        if link != last_link {
                            last_link = link.clone();
                            on_link(&link);
                        }
                    }
                }
            }
            "askForConfirm" => unknown = 0,
            "needComplete" => {
                return complete(client, page, jar).await;
            }
            "needRefresh" => {
                unknown = 0;
                if last_refresh.elapsed() >= REFRESH_EVERY {
                    last_refresh = Instant::now();
                    let _ = refresh(client, page).await;
                }
            }
            _ => {
                unknown += 1;
                if unknown >= 5 && last_link.is_empty() {
                    let reason = pull
                        .get("inquire")
                        .and_then(Value::as_str)
                        .filter(|value| !value.is_empty())
                        .unwrap_or("mos.ru не предложил вход по ссылке");
                    return Err(Error::Message(format!(
                        "не удалось начать вход по ссылке: {reason}"
                    )));
                }
            }
        }
    }

    Err(Error::Message(
        "время подтверждения истекло — попробуйте ещё раз".to_string(),
    ))
}

async fn pull(client: &Client, page: &str) -> Result<Value> {
    let url = format!(
        "{LOGIN}/sps/login/methods/headless/qrCode/pull?_={}",
        chrono::Utc::now().timestamp_millis()
    );
    let response = client
        .get(&url)
        .header(reqwest::header::ACCEPT, JSON_ACCEPT)
        .header("X-Requested-With", "XMLHttpRequest")
        .header(reqwest::header::REFERER, page)
        .send()
        .await?;
    let text = response.text().await?;
    if debug_enabled() && text.contains("\"inquire\"") {
        let preview: String = text.chars().take(800).collect();
        eprintln!("[debug] pull raw: {}", preview.replace('\n', " "));
    }
    serde_json::from_str(&text)
        .map_err(|e| Error::Decode(format!("ответ входа по ссылке: {e}; {}", short_body(&text))))
}

async fn refresh(client: &Client, page: &str) -> Result<()> {
    let url = format!("{LOGIN}/sps/login/methods/headless/qrCode/refresh");
    let response = client
        .post(&url)
        .header(reqwest::header::ACCEPT, JSON_ACCEPT)
        .header("X-Requested-With", "XMLHttpRequest")
        .header(reqwest::header::REFERER, page)
        .header(reqwest::header::ORIGIN, LOGIN)
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body("")
        .send()
        .await?;
    let _ = response.status();
    Ok(())
}

/// Сообщает mos.ru, что вход подтверждён, и вручную проходит цепочку
/// переходов — до кода приложения или до callback школы.
async fn complete(client: &Client, page: &str, jar: &FlatJar) -> Result<Complete> {
    let action = format!("{LOGIN}/sps/login/methods/qrCode/complete");
    let mut response = client
        .post(&action)
        .header(reqwest::header::ACCEPT, HTML_ACCEPT)
        .header(reqwest::header::ACCEPT_LANGUAGE, LANGUAGE)
        .header(reqwest::header::REFERER, page)
        .header(reqwest::header::ORIGIN, LOGIN)
        .header("Sec-Fetch-Dest", "document")
        .header("Sec-Fetch-Mode", "navigate")
        .header("Sec-Fetch-Site", "same-origin")
        .header("Upgrade-Insecure-Requests", "1")
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body("")
        .send()
        .await?;

    let mut trusted = false;
    for _ in 0..20 {
        let url = response.url().to_string();
        let status = response.status();
        debug_hop(jar, &url, status, &response);

        // Токен уже выдан — дальше идти незачем, следующие переходы могут
        // его перетереть (школа чистит cookie при ошибке привязки).
        if session_token(jar).is_some() {
            let _ = response.text().await;
            return Ok(Complete::Page);
        }

        let location = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);

        if let Some(location) = location {
            let next = resolve(&url, &location)?;
            let _ = response.text().await;
            if next.starts_with(APP_REDIRECT) {
                return Ok(Complete::App(next));
            }
            // Школу не трогаем: сначала пробуем получить код нашего клиента,
            // а её callback — отдельным шагом после этого.
            if next.starts_with(SCHOOL) {
                return Ok(Complete::School(next));
            }
            response = client
                .get(&next)
                .header(reqwest::header::ACCEPT, HTML_ACCEPT)
                .header(reqwest::header::ACCEPT_LANGUAGE, LANGUAGE)
                .header(reqwest::header::REFERER, &url)
                .header(reqwest::header::ORIGIN, LOGIN)
                .header("Sec-Fetch-Dest", "document")
                .header("Sec-Fetch-Mode", "navigate")
                .header("Sec-Fetch-Site", "same-site")
                .header("Upgrade-Insecure-Requests", "1")
                .send()
                .await?;
            continue;
        }

        let html = response.text().await.unwrap_or_default();
        if debug_enabled() {
            let preview: String = html.chars().take(400).collect();
            eprintln!(
                "[debug]   body: {}",
                preview.replace('\n', " ").replace('\r', " ")
            );
        }
        // Иногда редирект в приложение спрятан в HTML (JS или iframe).
        if let Some(link) = extract_app_redirect(&html) {
            return Ok(Complete::App(link));
        }
        if html.contains("verifyDiv") || html.contains("email-code") {
            return Err(Error::Message(
                "mos.ru просит код из письма — этот шаг не поддержан, \
                 откройте ссылку в браузере и подтвердите вход в приложении МЭШ"
                    .to_string(),
            ));
        }
        if url.contains("askToTrust") || html.contains("id=\"decision\"") {
            if trusted {
                return Err(Error::Message(
                    "mos.ru не принял подтверждение устройства".to_string(),
                ));
            }
            trusted = true;
            let action = format!("{LOGIN}/sps/login/ur/askToTrust");
            response = client
                .post(&action)
                .header(reqwest::header::ACCEPT, HTML_ACCEPT)
                .header(reqwest::header::ACCEPT_LANGUAGE, LANGUAGE)
                .header(reqwest::header::REFERER, &url)
                .header(reqwest::header::ORIGIN, LOGIN)
                .header(
                    reqwest::header::CONTENT_TYPE,
                    "application/x-www-form-urlencoded",
                )
                .body("action=trust")
                .send()
                .await?;
            continue;
        }

        return Ok(Complete::Page);
    }

    Err(Error::Message(
        "mos.ru не завершил вход после подтверждения".to_string(),
    ))
}

/// Ссылка возврата в приложение, спрятанная в HTML страницы.
fn extract_app_redirect(html: &str) -> Option<String> {
    let start = html.find(APP_REDIRECT_URL)?;
    let rest = &html[start..];
    let end = rest
        .find(|c: char| matches!(c, '"' | '\'' | '<' | '>' | ' ' | '\n' | '\r' | '\t' | '\\'))
        .unwrap_or(rest.len());
    let link = rest[..end].replace("&amp;", "&");
    // Без `code=` это не возврат с кодом, а просто упоминание адреса.
    link.contains("code=").then_some(link)
}

/// Приводит `Location` к абсолютному адресу.
fn resolve(base: &str, location: &str) -> Result<String> {
    if location.contains("://") {
        return Ok(location.replace("&amp;", "&"));
    }
    Url::parse(base)
        .and_then(|url| url.join(location))
        .map(|url| url.to_string())
        .map_err(|e| Error::Message(format!("некорректный редирект {location}: {e}")))
}

/// Диагностика шага цепочки: адрес, что сервер попросил сохранить
/// и что в итоге лежит в cookie-банке.
fn debug_hop(jar: &FlatJar, url: &str, status: reqwest::StatusCode, response: &Response) {
    if !debug_enabled() {
        return;
    }
    let mut set: Vec<String> = Vec::new();
    for value in response.headers().get_all(reqwest::header::SET_COOKIE) {
        if let Ok(text) = value.to_str() {
            let name = text
                .split_once('=')
                .map(|(name, _)| name.trim())
                .unwrap_or(text);
            set.push(name.to_string());
        }
    }
    eprintln!("[debug] hop {}: {url}", status.as_u16());
    eprintln!("[debug]   set-cookie: {}", set.join(", "));
    eprintln!("[debug]   jar: {}", jar.names().join(", "));
    // `errorInfo` школа кладёт при отказе: там причина вида `E1112`.
    if let Some(info) = jar.get("errorInfo") {
        eprintln!("[debug]   errorInfo: {}", percent_decode(&info));
    }
}

/// Процентное декодирование — чтобы прочитать `errorInfo` из cookie.
fn percent_decode(value: &str) -> String {
    fn hex(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    }
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push(high * 16 + low);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// Роли, которые пробуем для callback школы, если сессия без подсказки
/// не дала токен. `2:2` — ученик, `2:1` и `1:1` — родитель в разных
/// подсистемах МЭШ. Своё значение можно задать через `MESH_ROLE`.
fn role_hints() -> Vec<String> {
    if let Ok(value) = std::env::var("MESH_ROLE") {
        let value = value.trim().to_string();
        if !value.is_empty() {
            return vec![value];
        }
    }
    ["2:2", "2:1", "1:1"].iter().map(|r| r.to_string()).collect()
}

/// Токен МЭШ из cookie-банка: `school.mos.ru` кладёт его после подтверждения.
fn session_token(jar: &FlatJar) -> Option<String> {
    jar.get("aupd_token")
}
