use thiserror::Error;

/// Единый тип ошибки ядра.
#[derive(Debug, Error)]
pub enum Error {
    #[error("сетевая ошибка: {0}")]
    Http(#[from] reqwest::Error),

    #[error("нет связи с {host}: {detail}")]
    Network { host: String, detail: String },

    #[error("ошибка ввода-вывода: {0}")]
    Io(#[from] std::io::Error),

    #[error("ошибка разбора JSON: {0}")]
    Json(#[from] serde_json::Error),

    #[error("сервер ответил {status}: {body}")]
    Api { status: u16, body: String },

    #[error("сессия истекла, выполните вход заново")]
    Unauthorized,

    #[error("некорректные данные: {0}")]
    Decode(String),

    #[error("{0}")]
    Message(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Обрезает тело ответа, чтобы ошибка в терминале оставалась читаемой.
pub(crate) fn short_body(body: &str) -> String {
    const LIMIT: usize = 300;
    let flat = body.replace('\n', " ").replace('\r', " ");
    if flat.chars().count() <= LIMIT {
        flat
    } else {
        let cut: String = flat.chars().take(LIMIT).collect();
        format!("{cut}…")
    }
}
