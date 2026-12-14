use base64::Engine;

/// Декодирует payload JWT без проверки подписи.
///
/// Проверять подпись в клиенте бессмысленно: ключи всё равно приходят от
/// сервера, а токен нужен только для чтения `exp` и `sub`.
pub fn payload(token: &str) -> Option<serde_json::Value> {
    let raw = token
        .trim()
        .strip_prefix("Bearer ")
        .unwrap_or(token.trim())
        .trim();
    let part = raw.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(part)
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn expires_at(token: &str) -> Option<i64> {
    payload(token)?.get("exp")?.as_i64()
}

/// Токен считается протухшим за 30 секунд до формального `exp`.
pub fn is_expired(token: &str) -> bool {
    match expires_at(token) {
        Some(exp) => chrono::Utc::now().timestamp() >= exp - 30,
        None => false,
    }
}

pub fn subject(token: &str) -> Option<String> {
    payload(token)?
        .get("sub")?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}
