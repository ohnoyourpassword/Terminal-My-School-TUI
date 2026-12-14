//! Мягкий разбор полей, которые сервер иногда отдаёт то строкой, то числом.

use serde::Deserializer;

/// Принимает `"5"`, `5`, `5.0` и `null`, всегда возвращая `Option<String>`.
pub(crate) fn string_opt<'de, D>(deserializer: D) -> std::result::Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    use serde::Deserialize;
    use serde_json::Value;

    let value = Option::<Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| match value {
        Value::String(text) => Some(text),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }))
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct Holder {
        #[serde(default, deserialize_with = "super::string_opt")]
        value: Option<String>,
    }

    fn parse(raw: &str) -> Option<String> {
        serde_json::from_str::<Holder>(raw).unwrap().value
    }

    #[test]
    fn accepts_string_and_number() {
        assert_eq!(parse(r#"{"value":"5"}"#), Some("5".to_string()));
        assert_eq!(parse(r#"{"value":5}"#), Some("5".to_string()));
    }

    #[test]
    fn accepts_null_and_missing() {
        assert_eq!(parse(r#"{"value":null}"#), None);
        assert_eq!(parse("{}"), None);
    }
}
