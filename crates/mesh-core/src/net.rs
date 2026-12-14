//! Сетевой слой: таймауты, повторные попытки и обход «сломанного» DNS.
//!
//! На некоторых мобильных сетях DNS провайдера отдаёт для `login.mos.ru`
//! и `school.mos.ru` адреса, которые не отвечают, хотя те же имена,
//! разрешённые через публичный DoH, работают. Тогда запрос висит до
//! таймаута и падает с `operation timed out`.
//!
//! Поэтому при сетевой ошибке клиент один раз переспрашивает адрес через
//! DNS-over-HTTPS и повторяет запрос, закрепив найденный IP через
//! [`reqwest::ClientBuilder::resolve`]. Найденные адреса кэшируются на время
//! работы программы.
//!
//! Ручные настройки (оба необязательны):
//! - `MESH_DNS=login.mos.ru=94.79.51.137,school.mos.ru=94.79.51.184` —
//!   сразу закрепить адреса, без обращения к системному DNS;
//! - `MESH_DOH=https://dns.google/resolve` — свой список DoH-серверов
//!   через запятую.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use reqwest::{Client, RequestBuilder, Response};
use serde::Deserialize;
use tokio::sync::Mutex;
use url::Url;

use crate::error::{Error, Result};

/// Таймаут установки соединения.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Таймаут одного запроса целиком.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Сколько раз повторяем запрос при сетевой ошибке.
const ATTEMPTS: u32 = 2;
/// Предохранитель: больше стольких хостов закреплять не будем.
const MAX_PINS: usize = 32;

const DEFAULT_DOH: &[&str] = &[
    "https://dns.google/resolve",
    "https://cloudflare-dns.com/dns-query",
    "https://dns.quad9.net/dns-query",
];

/// HTTP-клиент с повторами и запасным разрешением имён.
///
/// Дешёво клонируется: внутри `Arc`.
#[derive(Clone)]
pub struct Http {
    inner: Arc<Inner>,
}

struct Inner {
    /// Клиент, использующий системный DNS.
    system: Client,
    /// Лёгкий клиент для запросов к DoH-серверам.
    doh: Client,
    pins: Mutex<Pins>,
}

#[derive(Default)]
struct Pins {
    hosts: HashMap<String, SocketAddr>,
    client: Option<Client>,
}

impl Http {
    pub fn new() -> Result<Self> {
        let mut pins = Pins::default();
        for (host, ip) in parse_pins(&std::env::var("MESH_DNS").unwrap_or_default()) {
            pins.hosts.insert(host, SocketAddr::new(ip, 443));
        }
        if !pins.hosts.is_empty() {
            let client = build(&pins.hosts, CONNECT_TIMEOUT, REQUEST_TIMEOUT)?;
            pins.client = Some(client);
        }

        Ok(Self {
            inner: Arc::new(Inner {
                system: build(&HashMap::new(), CONNECT_TIMEOUT, REQUEST_TIMEOUT)?,
                doh: build(&HashMap::new(), Duration::from_secs(5), Duration::from_secs(8))?,
                pins: Mutex::new(pins),
            }),
        })
    }

    /// Отправляет запрос, повторяя его при сетевых ошибках.
    ///
    /// Если системный DNS указывает на недоступный адрес, адрес хоста
    /// переспрашивается через DoH и запрос повторяется уже с закреплённым IP.
    pub async fn send<F>(&self, url: &Url, build: F) -> Result<Response>
    where
        F: Fn(&Client) -> RequestBuilder,
    {
        let host = url.host_str().unwrap_or_default().to_string();

        // Хост уже закреплён — системный DNS не трогаем.
        if let Some(client) = self.pinned_client(&host).await {
            return attempt(&client, url, &build, ATTEMPTS).await;
        }

        // Сначала одна быстрая попытка через системный DNS: если адрес
        // недоступен, ждать второго таймаута незачем.
        match attempt(&self.inner.system, url, &build, 1).await {
            Ok(response) => Ok(response),
            Err(err) if err.is_network() => match self.pin(&host).await {
                Some(client) => attempt(&client, url, &build, ATTEMPTS).await,
                None => attempt(&self.inner.system, url, &build, ATTEMPTS).await,
            },
            Err(err) => Err(err),
        }
    }

    async fn pinned_client(&self, host: &str) -> Option<Client> {
        let pins = self.inner.pins.lock().await;
        if pins.hosts.contains_key(host) {
            pins.client.clone()
        } else {
            None
        }
    }

    /// Заранее разрешает хост через DoH и запоминает рабочий адрес.
    /// Нужно перед сборкой собственного клиента (например, для входа по ссылке).
    pub async fn pin_host(&self, host: &str) {
        let _ = self.pin(host).await;
    }

    /// Конструктор клиента с теми же таймаутами и уже известными адресами.
    /// Позволяет собрать клиент с cookie jar или своей политикой редиректов.
    pub async fn builder(&self) -> Result<reqwest::ClientBuilder> {
        let pins = self.inner.pins.lock().await;
        Ok(client_builder(&pins.hosts, CONNECT_TIMEOUT, REQUEST_TIMEOUT))
    }

    /// Узнаёт адрес хоста через DoH и пересобирает клиент с закреплением.
    async fn pin(&self, host: &str) -> Option<Client> {
        let mut pins = self.inner.pins.lock().await;
        if let Some(client) = pins.client.clone() {
            if pins.hosts.contains_key(host) {
                return Some(client);
            }
        }
        if host.is_empty() || pins.hosts.len() >= MAX_PINS {
            return pins.client.clone();
        }

        let ip = lookup_doh_with(&self.inner.doh, host).await?;
        pins.hosts.insert(host.to_string(), SocketAddr::new(ip, 443));
        let client = build(&pins.hosts, CONNECT_TIMEOUT, REQUEST_TIMEOUT).ok()?;
        pins.client = Some(client.clone());
        Some(client)
    }
}

/// Выполняет один запрос, повторяя его при сетевых ошибках.
async fn attempt<F>(client: &Client, url: &Url, build: &F, tries: u32) -> Result<Response>
where
    F: Fn(&Client) -> RequestBuilder,
{
    let tries = tries.max(1);
    let mut last: Option<reqwest::Error> = None;
    for n in 1..=tries {
        match build(client).send().await {
            Ok(response) => return Ok(response),
            Err(err) => {
                let retry = is_transient(&err) && n < tries;
                last = Some(err);
                if !retry {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(500 * u64::from(n))).await;
            }
        }
    }
    Err(match last {
        Some(err) => network_error(url, err),
        None => Error::Message(format!("запрос к {url} не выполнен")),
    })
}

fn is_transient(err: &reqwest::Error) -> bool {
    err.is_timeout() || err.is_connect() || err.is_request()
}

fn network_error(url: &Url, err: reqwest::Error) -> Error {
    let host = url.host_str().unwrap_or("сервер").to_string();
    let detail = if err.is_timeout() {
        format!(
            "нет ответа за {} с (попыток: {ATTEMPTS})",
            REQUEST_TIMEOUT.as_secs()
        )
    } else if err.is_connect() {
        "не удалось установить соединение".to_string()
    } else if err.is_request() {
        "запрос не удалось отправить".to_string()
    } else {
        err.to_string()
    };
    Error::Network { host, detail }
}

fn client_builder(
    pins: &HashMap<String, SocketAddr>,
    connect: Duration,
    total: Duration,
) -> reqwest::ClientBuilder {
    let mut builder = Client::builder()
        .user_agent(concat!("mesh-cli/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(connect)
        .timeout(total);
    for (host, addr) in pins {
        builder = builder.resolve(host, *addr);
    }
    builder
}

fn build(pins: &HashMap<String, SocketAddr>, connect: Duration, total: Duration) -> Result<Client> {
    Ok(client_builder(pins, connect, total).build()?)
}

/// Адреса по версии системного DNS — для диагностики.
pub async fn system_dns(host: &str) -> Vec<IpAddr> {
    match tokio::net::lookup_host((host, 443)).await {
        Ok(addrs) => addrs.map(|addr| addr.ip()).collect(),
        Err(_) => Vec::new(),
    }
}

/// Адрес хоста по версии публичного DoH — для диагностики.
pub async fn lookup_doh(host: &str) -> Option<IpAddr> {
    let client = build(&HashMap::new(), Duration::from_secs(5), Duration::from_secs(8)).ok()?;
    lookup_doh_with(&client, host).await
}

async fn lookup_doh_with(client: &Client, host: &str) -> Option<IpAddr> {
    for provider in doh_providers() {
        let url = format!("{provider}?name={host}&type=A");
        let response = match client
            .get(&url)
            .header(reqwest::header::ACCEPT, "application/dns-json")
            .send()
            .await
        {
            Ok(response) => response,
            Err(_) => continue,
        };
        if let Ok(text) = response.text().await {
            if let Some(ip) = parse_doh(&text) {
                return Some(ip);
            }
        }
    }
    None
}

fn doh_providers() -> Vec<String> {
    match std::env::var("MESH_DOH") {
        Ok(raw) if !raw.trim().is_empty() => raw
            .split(',')
            .map(|item| item.trim().trim_end_matches('?').to_string())
            .filter(|item| !item.is_empty())
            .collect(),
        _ => DEFAULT_DOH.iter().map(|item| item.to_string()).collect(),
    }
}

/// Разбирает ответ DoH (`application/dns-json`) и берёт первый IPv4.
fn parse_doh(text: &str) -> Option<IpAddr> {
    let reply: DohReply = serde_json::from_str(text).ok()?;
    reply
        .answer
        .iter()
        .find(|record| record.kind == 1)
        .and_then(|record| record.data.parse().ok())
}

#[derive(Debug, Deserialize)]
struct DohReply {
    #[serde(default, rename = "Answer")]
    answer: Vec<DohRecord>,
}

#[derive(Debug, Deserialize)]
struct DohRecord {
    #[serde(default, rename = "type")]
    kind: u16,
    data: String,
}

/// `host=ip,host=ip` из `MESH_DNS`.
fn parse_pins(raw: &str) -> Vec<(String, IpAddr)> {
    raw.split(',')
        .filter_map(|item| {
            let (host, ip) = item.split_once('=')?;
            let host = host.trim();
            let ip = ip.trim().parse().ok()?;
            if host.is_empty() {
                return None;
            }
            Some((host.to_string(), ip))
        })
        .collect()
}

impl Error {
    /// Сетевая ошибка, при которой имеет смысл пробовать другой адрес.
    pub fn is_network(&self) -> bool {
        matches!(self, Error::Network { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_doh, parse_pins};

    #[test]
    fn reads_first_ipv4_from_doh() {
        let answer = r#"{"Status":0,"Answer":[
            {"name":"login.mos.ru.","type":5,"data":"alias."},
            {"name":"login.mos.ru.","type":1,"data":"94.79.51.137"}]}"#;
        assert_eq!(
            parse_doh(answer).map(|ip| ip.to_string()).as_deref(),
            Some("94.79.51.137")
        );
    }

    #[test]
    fn ignores_empty_doh_answer() {
        assert!(parse_doh(r#"{"Status":0}"#).is_none());
    }

    #[test]
    fn parses_manual_pins() {
        let pins = parse_pins("login.mos.ru=94.79.51.137, school.mos.ru = 94.79.51.184, мусор");
        assert_eq!(pins.len(), 2);
        assert_eq!(pins[0].0, "login.mos.ru");
        assert_eq!(pins[1].0, "school.mos.ru");
    }
}
