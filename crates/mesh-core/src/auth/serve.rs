//! Вход «через страницу на телефоне»: терминал поднимает маленький сервер
//! на `127.0.0.1` и показывает страницу с состоянием входа.
//!
//! Схема — как у `gh auth login`:
//!
//! 1. терминал слушает `http://127.0.0.1:<порт>/`;
//! 2. терминал просит у mos.ru вход с `redirect_uri` на этот адрес и проверяет,
//!    принимает ли его mos.ru;
//! 3. если принимает — браузер телефона переходит на mos.ru, а код возвращается
//!    на `/cb?code=…`, и терминал меняет его на токены;
//! 4. если нет (`Wrong redirect uri` — так отвечает mos.ru) — страница
//!    работает как пульт: показывает одноразовую QR-ссылку, кнопку «Открыть и
//!    подтвердить», состояние и поле для вставки `dnevnik-mes://…`. Вход ведёт
//!    `qr::login`, а страница остаётся на виду в браузере.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use url::{form_urlencoded, Url};

use crate::error::Error;
use crate::net::Http;
use crate::session::Session;

use super::oauth::{self, PendingLogin};
use super::qr;

/// Сколько ждём возврата браузера.
const WAIT: Duration = Duration::from_secs(600);
const POLL: Duration = Duration::from_millis(400);

/// Общее состояние страницы и ответа браузера.
#[derive(Default)]
struct Shared {
    status: Mutex<String>,
    auth_url: Mutex<String>,
    link: Mutex<String>,
    returned: Mutex<Option<String>>,
}

impl Shared {
    fn set_status(&self, text: &str) {
        if let Ok(mut status) = self.status.lock() {
            *status = text.to_string();
        }
    }

    fn status(&self) -> String {
        self.status
            .lock()
            .map(|status| status.clone())
            .unwrap_or_default()
    }

    fn set_auth(&self, url: &str) {
        if let Ok(mut auth) = self.auth_url.lock() {
            *auth = url.to_string();
        }
    }

    fn auth(&self) -> String {
        self.auth_url
            .lock()
            .map(|url| url.clone())
            .unwrap_or_default()
    }

    fn set_link(&self, link: &str) {
        if let Ok(mut slot) = self.link.lock() {
            *slot = link.to_string();
        }
    }

    fn link(&self) -> String {
        self.link
            .lock()
            .map(|link| link.clone())
            .unwrap_or_default()
    }

    /// Принимает ответ браузера: адрес с `code` или вставленную ссылку.
    fn push(&self, value: &str) -> bool {
        let value = value.trim();
        if !value.contains("code=") {
            return false;
        }
        if let Ok(mut slot) = self.returned.lock() {
            *slot = Some(value.to_string());
            return true;
        }
        false
    }

    fn take_code(&self) -> Option<String> {
        self.returned.lock().ok()?.take()
    }
}

/// Мини-сервер на `127.0.0.1`.
#[derive(Clone)]
struct Bridge {
    port: u16,
    shared: Arc<Shared>,
}

impl Bridge {
    fn start() -> Result<Bridge, Error> {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .map_err(|e| Error::Message(format!("не удалось открыть локальный порт: {e}")))?;
        let port = listener
            .local_addr()
            .map(|addr| addr.port())
            .unwrap_or_default();
        let shared = Arc::new(Shared::default());
        let thread_shared = shared.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let shared = thread_shared.clone();
                std::thread::spawn(move || handle(stream, shared));
            }
        });
        Ok(Bridge { port, shared })
    }

    fn page(&self) -> String {
        format!("http://127.0.0.1:{}/", self.port)
    }

    fn callback(&self) -> String {
        format!("http://127.0.0.1:{}/cb", self.port)
    }

    fn set_status(&self, text: &str) {
        self.shared.set_status(text);
    }

    /// Ждёт код от браузера и меняет его на сессию МЭШ.
    async fn wait<F>(&self, http: &Http, pending: &PendingLogin, on_event: &mut F) -> Result<Session, Error>
    where
        F: FnMut(&str),
    {
        let deadline = Instant::now() + WAIT;
        while Instant::now() < deadline {
            if let Some(value) = self.shared.take_code() {
                self.set_status("Код получен, вхожу в МЭШ…");
                match oauth::finish(http, pending, &value).await {
                    Ok(session) => {
                        self.set_status("Готово. Страницу можно закрыть.");
                        return Ok(session);
                    }
                    Err(err) => {
                        self.set_status(&format!("Не удалось войти: {err}"));
                        on_event(&format!("Не удалось войти: {err}"));
                    }
                }
            }
            tokio::time::sleep(POLL).await;
        }
        Err(Error::Message(
            "время входа через страницу истекло — попробуйте ещё раз".to_string(),
        ))
    }
}

/// Вход через локальную страницу.
///
/// `on_event` печатает строки в терминал (адрес страницы, ссылка для входа).
pub async fn login<F>(http: &Http, pending: &PendingLogin, on_event: &mut F) -> Result<Session, Error>
where
    F: FnMut(&str),
{
    // Адреса mos.ru могли быть закреплены обходом DNS — новый клиент должен
    // унаследовать их, иначе первый запрос снова упадёт в таймаут.
    http.pin_host("login.mos.ru").await;
    http.pin_host("school.mos.ru").await;

    let bridge = Bridge::start()?;
    let loopback = pending.with_redirect(&bridge.callback());
    bridge.shared.set_auth(&loopback.url);

    on_event(&format!(
        "Страница входа: {}\nОткройте её в браузере телефона (Termux можно свернуть).",
        bridge.page()
    ));

    // Проверяем, примет ли mos.ru возврат на 127.0.0.1.
    if loopback_allowed(http, &loopback).await {
        bridge.set_status("Нажмите «Войти через mos.ru». Вход уже выполнен — код вернётся сам.");
        return bridge.wait(http, &loopback, on_event).await;
    }

    // Не принимает: вход по одноразовой ссылке, страница — как подсказка.
    bridge.shared.set_auth("");
    bridge.set_status("mos.ru не принимает возврат на 127.0.0.1 — вход по одноразовой ссылке.");
    on_event("mos.ru не принял вход через локальный порт — иду по одноразовой ссылке.");

    let shared = bridge.shared.clone();
    let result = qr::login(http, pending, |link| {
        shared.set_link(link);
        shared.set_status(&format!(
            "Ссылка для входа:\n{link}\n\nОткройте её в браузере, где уже выполнен вход, \
             и нажмите «Подтвердить»."
        ));
        on_event(&format!(
            "Ссылка для входа:\n\n{link}\n\nОткройте её в браузере и нажмите «Подтвердить»."
        ));
    })
    .await;

    match result {
        Ok(session) => Ok(session),
        Err(err) => {
            // Браузер мог успеть прислать ссылку возврата — пробуем её.
            if let Some(value) = bridge.shared.take_code() {
                bridge.set_status("Пробую ссылку из браузера…");
                if let Ok(session) = oauth::finish(http, pending, &value).await {
                    return Ok(session);
                }
            }
            Err(err)
        }
    }
}

/// Принимает ли mos.ru возврат на `127.0.0.1`.
///
/// Достаточно открыть вход без cookie: если адрес не разрешён, mos.ru
/// отвечает страницей ошибки OAuth, а не формой входа.
async fn loopback_allowed(http: &Http, pending: &PendingLogin) -> bool {
    let Ok(url) = Url::parse(&pending.url) else {
        return false;
    };
    let Ok(builder) = http.builder().await else {
        return false;
    };
    let Ok(client) = builder.build() else {
        return false;
    };
    let response = match client
        .get(url)
        .header(reqwest::header::ACCEPT, "text/html,application/xhtml+xml")
        .send()
        .await
    {
        Ok(response) => response,
        Err(err) => {
            debug(&format!("loopback probe: {err}"));
            return false;
        }
    };
    let final_url = response.url().to_string();
    let body = response.text().await.unwrap_or_default();
    let lowered = body.to_lowercase();
    let rejected = final_url.contains("oauth/error")
        || lowered.contains("error_description")
        || lowered.contains("invalid_redirect")
        || lowered.contains("redirect_uri не");
    debug(&format!(
        "loopback probe: {final_url} (отказ: {rejected}) {}",
        body.chars().take(160).collect::<String>().replace('\n', " ")
    ));
    !rejected
}

fn debug(text: &str) {
    if std::env::var_os("MESH_DEBUG").is_some() {
        eprintln!("[debug] {text}");
    }
}

/// Обрабатывает один запрос браузера.
fn handle(mut stream: TcpStream, shared: Arc<Shared>) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    let mut head_end = None;
    while buf.len() < 65536 {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if let Some(pos) = find(&buf, b"\r\n\r\n") {
                    head_end = Some(pos);
                    break;
                }
            }
            Err(_) => return,
        }
    }
    let Some(pos) = head_end else {
        return;
    };

    let head = String::from_utf8_lossy(&buf[..pos]).to_string();
    let mut lines = head.lines();
    let Some(request) = lines.next() else {
        return;
    };
    let mut parts = request.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_string();
    let target = parts.next().unwrap_or("/").to_string();

    let mut length = 0usize;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap_or(0);
            }
        }
    }

    let mut body = buf[(pos + 4).min(buf.len())..].to_vec();
    while body.len() < length {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => body.extend_from_slice(&chunk[..n]),
            Err(_) => break,
        }
    }
    let body = String::from_utf8_lossy(&body).to_string();

    let (path, query) = target.split_once('?').unwrap_or((target.as_str(), ""));
    let param = |name: &str| -> Option<String> {
        form_urlencoded::parse(query.as_bytes())
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };

    match path {
        "/" => {
            reply(&mut stream, "200 OK", "text/html", &page(&shared.auth(), &shared.link()));
        }
        "/login" => {
            shared.set_status("Открываю вход mos.ru…");
            redirect(&mut stream, &shared.auth());
        }
        "/cb" => {
            let accepted = shared.push(&format!("http://127.0.0.1/cb?{query}"));
            let text = if accepted {
                "Готово. Вернитесь в Termux — вход продолжается там."
            } else {
                "Код не получен. Вернитесь в Termux."
            };
            shared.set_status(text);
            reply(&mut stream, "200 OK", "text/html", &notice(text));
        }
        "/paste" => {
            let value = if method == "POST" { body } else { param("url").unwrap_or_default() };
            let accepted = shared.push(&value);
            let text = if accepted {
                "Ссылка принята. Вернитесь в Termux."
            } else {
                "В ссылке нет параметра code — скопируйте адрес целиком."
            };
            shared.set_status(text);
            reply(&mut stream, "200 OK", "text/html", &notice(text));
        }
        "/status" => {
            reply(&mut stream, "200 OK", "text/plain", &shared.status());
        }
        "/favicon.ico" => {
            reply(&mut stream, "204 No Content", "text/plain", "");
        }
        _ => {
            reply(&mut stream, "404 Not Found", "text/plain", "нет такой страницы");
        }
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn reply(stream: &mut TcpStream, status: &str, kind: &str, body: &str) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n",
        body.as_bytes().len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body.as_bytes());
    let _ = stream.flush();
}

fn redirect(stream: &mut TcpStream, location: &str) {
    let head = format!(
        "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\n\
         Connection: close\r\nCache-Control: no-store\r\n\r\n"
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.flush();
}

/// Страница входа: ссылка/кнопка, статус и поле для вставки ссылки.
fn page(auth: &str, link: &str) -> String {
    let auth = html_escape(auth);
    let login = if auth.trim().is_empty() {
        String::new()
    } else {
        format!(
            "<a href=\"/login\">Войти через mos.ru</a>\n\
             <p><small>Страница открыта терминалом: {auth}</small></p>"
        )
    };
    let open = if link.trim().is_empty() {
        String::new()
    } else {
        format!(
            "<a href=\"{}\">Открыть ссылку и подтвердить</a>",
            html_escape(link)
        )
    };
    format!(
        r#"<!doctype html>
<html lang="ru">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Вход в МЭШ</title>
<style>
body {{ font: 17px/1.5 system-ui, sans-serif; margin: 0; padding: 24px;
        background: #101418; color: #e8edf2; }}
h1 {{ font-size: 22px; margin: 0 0 16px; }}
a {{
  display: block; text-align: center; padding: 14px 18px; margin: 18px 0;
  border-radius: 12px; background: #2f7cf6; color: #fff; text-decoration: none;
  font-weight: 600;
}}
pre {{ white-space: pre-wrap; word-break: break-all; background: #1b2027;
      padding: 12px; border-radius: 10px; font-size: 14px; }}
textarea {{ width: 100%; box-sizing: border-box; background: #1b2027;
           color: #e8edf2; border: 1px solid #2a3240; border-radius: 10px;
           padding: 10px; font-size: 14px; }}
button {{ background: #2f7cf6; color: #fff; border: 0; border-radius: 10px;
         padding: 12px 16px; font-size: 16px; margin: 10px 8px 0 0; }}
small {{ color: #93a1b1; }}
</style>
</head>
<body>
<h1>Вход в МЭШ</h1>
{login}
{open}
<p>Состояние:</p>
<pre id="status">…</pre>
<details>
<summary><small>Браузер не вернулся? Вставьте ссылку вручную</small></summary>
<p><small>Скопируйте адрес страницы, на которой открылась ошибка
(он начинается с <code>dnevnik-mes://</code>), и вставьте сюда.</small></p>
<textarea id="link" rows="3" placeholder="dnevnik-mes://oauth2redirect?code=…"></textarea>
<button onclick="send()">Отправить</button>
<button onclick="grab()">Вставить из буфера</button>
</details>
<script>
const statusBox = document.getElementById('status');
async function tick() {{
  try {{
    const response = await fetch('/status', {{cache: 'no-store'}});
    statusBox.textContent = await response.text();
  }} catch (e) {{ statusBox.textContent = 'терминал закрыт'; }}
}}
async function post(value) {{
  await fetch('/paste', {{method: 'POST', body: value}});
  tick();
}}
function send() {{ post(document.getElementById('link').value); }}
async function grab() {{
  try {{ post(await navigator.clipboard.readText()); }}
  catch (e) {{ alert('Вставьте ссылку в поле вручную'); }}
}}
setInterval(tick, 1000);
tick();
</script>
</body>
</html>"#
    )
}

/// Короткая страница-подтверждение для браузера.
fn notice(text: &str) -> String {
    format!(
        r#"<!doctype html><html lang="ru"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Вход в МЭШ</title></head>
<body style="font:18px/1.5 system-ui,sans-serif;padding:24px;background:#101418;color:#e8edf2">
<p>{}</p><p><a href="/" style="color:#5fa8ff">Вернуться на страницу входа</a></p>
</body></html>"#,
        html_escape(text)
    )
}

fn html_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
