mod app;
mod ui;

use std::io::Write;
use std::net::IpAddr;
use std::time::Instant;

use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use clap::{Parser, Subcommand};
use mesh_core::{auth, net, Error as CoreError, Http, MeshClient, Store};

#[derive(Parser)]
#[command(name = "mesh", version, about = "Терминальный клиент дневника МЭШ")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Войти через mos.ru
    Login {
        /// Вход по одноразовой ссылке: код заберёт терминал, редирект не нужен
        #[arg(long)]
        qr: bool,
        /// Вход через страницу на телефоне: терминал поднимает локальный сервер
        #[arg(long)]
        web: bool,
    },
    /// Удалить сохранённую сессию
    Logout,
    /// Показать состояние сессии
    Status,
    /// Проверить связь с mos.ru и school.mos.ru
    Doctor,
    /// Открыть интерфейс (по умолчанию)
    Tui,
}

#[tokio::main]
async fn main() -> Result<()> {
    match Cli::parse().command.unwrap_or(Command::Tui) {
        Command::Login { qr, web } => login(qr, web).await,
        Command::Logout => logout(),
        Command::Status => status(),
        Command::Doctor => doctor().await,
        Command::Tui => tui().await,
    }
}

async fn login(qr: bool, web: bool) -> Result<()> {
    let store = Store::open()?;
    let http = Http::new()?;

    println!("Регистрирую OAuth-клиент…");
    let pending = match auth::begin(&http).await {
        Ok(pending) => pending,
        Err(err) => {
            let err = anyhow::Error::new(err).context("не удалось начать вход");
            explain(&err);
            return Err(err);
        }
    };

    let session = if web {
        println!("Поднимаю страницу входа на телефоне…\n");
        let mut say = |text: &str| println!("{text}");
        match auth::serve::login(&http, &pending, &mut say).await {
            Ok(session) => session,
            Err(err) => {
                let err = anyhow::Error::new(err).context("не удалось войти через страницу");
                explain(&err);
                return Err(err);
            }
        }
    } else if qr {
        println!("Готовлю вход по одноразовой ссылке…\n");
        match auth::qr::login(&http, &pending, |link| {
            println!("Ссылка для входа:\n\n{link}\n");
            println!("Откройте её в браузере, где уже выполнен вход, и нажмите «Подтвердить».");
            println!("Жду подтверждения…\n");
        })
        .await
        {
            Ok(session) => session,
            Err(err) => {
                let err = anyhow::Error::new(err).context("не удалось войти по ссылке");
                explain(&err);
                return Err(err);
            }
        }
    } else {
        println!("\n1. Откройте ссылку в браузере:\n\n{}\n", pending.url);
        println!("2. После входа браузер попробует открыть dnevnik-mes://oauth2redirect?code=…");
        println!("   Ничего не откроется — это нормально: скопируйте адрес из строки браузера.");
        println!("   Вставьте его сюда (или просто нажмите Enter — возьму из буфера обмена).");
        println!("   Проще: `mesh login --qr` — тогда код заберёт терминал.");
        print!("> ");
        std::io::stdout().flush()?;

        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        let mut input = line.trim().to_string();
        if input.is_empty() {
            match read_clipboard() {
                Some(text) => {
                    println!("Беру из буфера обмена: {}", brief(&text));
                    input = text;
                }
                None => println!("Буфер обмена пуст."),
            }
        }

        match auth::finish(&http, &pending, &input).await {
            Ok(session) => session,
            Err(err) => {
                let err = anyhow::Error::new(err).context("не удалось завершить вход");
                explain(&err);
                return Err(err);
            }
        }
    };

    // Вход по ссылке может остаться без refresh-токена: тогда сессия живёт,
    // пока действует текущий access_token.
    let renew = session.mesh_refresh_token.is_some() || session.mos_refresh_token.is_some();

    let client = MeshClient::with_http(session, store, http.clone());
    let profile = client
        .profile()
        .await
        .context("не удалось загрузить профиль")?;

    println!("\nГотово.");
    println!("Аккаунт: {}", profile.name);
    println!(
        "Ученик:  {} ({})",
        profile.active.name, profile.active.class_name
    );
    if !renew {
        println!("\nТокен без обновления: когда истечёт, повторите `mesh login --qr`.");
    }
    Ok(())
}

/// Подсказка при сетевой ошибке: чаще всего mos.ru недоступен из текущей
/// сети (VPN, фильтрация DNS у оператора, «чужой» регион).
fn explain(err: &anyhow::Error) {
    let Some(CoreError::Network { host, .. }) = err.downcast_ref::<CoreError>() else {
        return;
    };
    eprintln!("\nНе удалось связаться с {host}.");
    eprintln!("Проверьте по порядку:");
    eprintln!("  1. открывается ли https://{host}/ в браузере телефона;");
    eprintln!("  2. выключен ли VPN — mos.ru часто не отвечает чужим адресам;");
    eprintln!("  3. что показывает `mesh doctor` (он сравнит DNS системы и DoH).");
    eprintln!("\nСломанный DNS можно обойти вручную:");
    eprintln!("  MESH_DNS={host}=<адрес из DoH> mesh login");
    eprintln!("Есть прокси — укажите его: HTTPS_PROXY=http://адрес:порт mesh login");
}

fn logout() -> Result<()> {
    let store = Store::open()?;
    store.clear()?;
    println!("Сессия удалена: {}", store.path().display());
    Ok(())
}

fn status() -> Result<()> {
    let store = Store::open()?;
    let session = store
        .load()?
        .ok_or_else(|| anyhow!("сессия не найдена — выполните `mesh login`"))?;

    println!("Файл:    {}", store.path().display());
    println!("Регион:  {}", session.region.title);

    match session.access_token.as_deref() {
        Some(token) => {
            let expires = auth::jwt::expires_at(token)
                .and_then(|secs| DateTime::<Utc>::from_timestamp(secs, 0))
                .map(|dt| dt.format("%d.%m.%Y %H:%M UTC").to_string())
                .unwrap_or_else(|| "неизвестно".to_string());
            println!("Токен:   есть, действует до {expires}");
        }
        None => println!("Токен:   нет"),
    }

    match session.student_id {
        Some(id) => println!("Ученик:  id {id}"),
        None => println!("Ученик:  не загружен"),
    }
    Ok(())
}

async fn doctor() -> Result<()> {
    let http = Http::new()?;
    println!("Проверяю связь с mos.ru…\n");

    let mut broken: Vec<&str> = Vec::new();
    for host in ["login.mos.ru", "school.mos.ru"] {
        println!("{host}");

        let system = net::system_dns(host).await;
        if system.is_empty() {
            println!("  DNS системы: нет ответа");
        } else {
            println!("  DNS системы: {}", join_ips(&system));
        }
        match net::lookup_doh(host).await {
            Some(ip) => println!("  DoH:         {ip}"),
            None => println!("  DoH:         недоступен"),
        }

        let url = url::Url::parse(&format!("https://{host}/"))?;
        let started = Instant::now();
        match http.send(&url, |client| client.get(url.clone())).await {
            Ok(response) => println!(
                "  HTTPS:       {} за {} мс\n",
                response.status().as_u16(),
                started.elapsed().as_millis()
            ),
            Err(err) => {
                broken.push(host);
                println!("  HTTPS:       ошибка — {err}\n");
            }
        }
    }

    if broken.is_empty() {
        println!("Сеть в порядке: серверы отвечают.");
    } else {
        println!("Не отвечают: {}", broken.join(", "));
        println!("Обычно это VPN с зарубежным адресом, мобильный оператор");
        println!("или фильтрация DNS. Проверьте ссылку в браузере телефона.");
        println!("Если виноват DNS, закрепите адрес из строки DoH:");
        println!("  MESH_DNS=login.mos.ru=94.79.51.137 mesh login");
    }
    Ok(())
}

fn join_ips(ips: &[IpAddr]) -> String {
    ips.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Ссылку из браузера удобно просто скопировать и нажать Enter.
/// В Termux нужен пакет `termux-api`, на Linux — `wl-clipboard` или `xclip`.
fn read_clipboard() -> Option<String> {
    const COMMANDS: &[(&str, &[&str])] = &[
        ("termux-clipboard-get", &[]),
        ("wl-paste", &["--no-newline"]),
        ("xclip", &["-selection", "clipboard", "-o"]),
        ("xsel", &["--clipboard", "--output"]),
    ];
    for (program, args) in COMMANDS {
        let output = match std::process::Command::new(program).args(*args).output() {
            Ok(output) if output.status.success() => output,
            _ => continue,
        };
        let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !text.is_empty() {
            return Some(text);
        }
    }
    None
}

/// Обрезает длинную ссылку для строки «беру из буфера».
fn brief(text: &str) -> String {
    const LIMIT: usize = 64;
    if text.chars().count() <= LIMIT {
        text.to_string()
    } else {
        format!("{}…", text.chars().take(LIMIT).collect::<String>())
    }
}

async fn tui() -> Result<()> {
    let store = Store::open()?;
    let session = store
        .load()?
        .ok_or_else(|| anyhow!("сессия не найдена — выполните `mesh login`"))?;
    let client = MeshClient::new(session, store)?;

    println!("Загружаю профиль…");
    let profile = client.profile().await?;

    let mut app = app::App::new(client, profile);
    app.start();
    ui::run(&mut app).await
}
