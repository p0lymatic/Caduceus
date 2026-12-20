//! Parser and localized formatter for Hermes structured `error_surface` payloads.
use crate::i18n::ResolvedLang as Lang;
use chrono::{Local, TimeZone, Utc};
use serde_json::Value;

const LAYERS: &[&str] = &[
    "provider",
    "endpoint",
    "streaming",
    "auth",
    "billing",
    "gateway",
    "runtime",
    "disk",
];

#[derive(Clone, Debug, PartialEq)]
pub struct ErrorSurface {
    pub layer: String,
    pub code: String,
    pub retryable: bool,
    pub provider: Option<String>,
    pub provider_label: Option<String>,
    pub model: Option<String>,
    pub auth_kind: Option<String>,
    pub message: Option<String>,
    pub resets_at: Option<f64>,
}

fn non_empty_str(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// Validate a wire payload into an [`ErrorSurface`], or return `None` when absent or malformed.
pub fn parse_error_surface(value: &Value) -> Option<ErrorSurface> {
    let obj = value.as_object()?;
    let layer = obj.get("layer").and_then(Value::as_str)?;
    if !LAYERS.contains(&layer) {
        return None;
    }
    let code = non_empty_str(obj.get("code")).unwrap_or_else(|| "unknown".to_string());
    let retryable = obj
        .get("retryable")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let auth_kind = obj
        .get("auth_kind")
        .and_then(Value::as_str)
        .filter(|k| matches!(*k, "oauth" | "api_key"))
        .map(str::to_owned);
    let resets_at = obj
        .get("resets_at")
        .and_then(Value::as_f64)
        .filter(|ts| ts.is_finite() && *ts > 0.0);
    Some(ErrorSurface {
        layer: layer.to_string(),
        code,
        retryable,
        provider: non_empty_str(obj.get("provider")),
        provider_label: non_empty_str(obj.get("provider_label")),
        model: non_empty_str(obj.get("model")),
        auth_kind,
        message: non_empty_str(obj.get("message")),
        resets_at,
    })
}

fn model_short_name(surface: &ErrorSurface) -> &str {
    let model = surface.model.as_deref().map(str::trim).unwrap_or("");
    match model.rsplit_once('/') {
        Some((_, short)) => short,
        None => model,
    }
}

fn format_reset_clock(resets_at: Option<f64>) -> Option<String> {
    let ts = resets_at?;
    let now = Utc::now().timestamp() as f64;
    if ts <= now || ts > now + 7.0 * 86_400.0 {
        return None;
    }
    Local
        .timestamp_opt(ts as i64, 0)
        .single()
        .map(|dt| dt.format("%H:%M").to_string())
}

/// Format an [`ErrorSurface`] into concise localized RU/EN/DE user copy.
pub fn format_error_surface(surface: &ErrorSurface, lang: Lang) -> String {
    let provider = surface
        .provider_label
        .as_deref()
        .or(surface.provider.as_deref())
        .unwrap_or(lang.t("AI-сервис", "the AI service", "der KI-Dienst"));
    let model = model_short_name(surface);

    if surface.layer == "auth" && surface.auth_kind.as_deref() == Some("oauth") {
        return match lang {
            Lang::Ru => format!("Сеанс OAuth для {provider} истёк — войдите снова."),
            Lang::En => format!("OAuth session for {provider} expired — sign in again."),
            Lang::De => format!("OAuth-Sitzung für {provider} abgelaufen — bitte erneut anmelden."),
        };
    }
    if (surface.layer == "auth" && surface.auth_kind.as_deref() == Some("api_key"))
        || matches!(surface.code.as_str(), "auth" | "auth_permanent")
    {
        return match lang {
            Lang::Ru => format!("API-ключ отклонён ({provider}) — проверьте учётные данные."),
            Lang::En => format!("API key rejected by {provider} — check your credentials."),
            Lang::De => {
                format!("API-Schlüssel von {provider} abgelehnt — prüfe deine Zugangsdaten.")
            }
        };
    }
    if matches!(surface.code.as_str(), "rate_limit" | "upstream_rate_limit") {
        if let Some(clock) = format_reset_clock(surface.resets_at) {
            return match lang {
                Lang::Ru => format!("Превышен лимит запросов ({provider}). Сброс в {clock}."),
                Lang::En => format!("Rate limit reached for {provider}. Resets at {clock}."),
                Lang::De => {
                    format!("Ratenlimit für {provider} erreicht. Zurückgesetzt um {clock}.")
                }
            };
        }
        return match lang {
            Lang::Ru => format!("Превышен лимит запросов ({provider}) — попробуйте позже."),
            Lang::En => format!("Rate limit reached for {provider} — try again shortly."),
            Lang::De => {
                format!("Ratenlimit für {provider} erreicht — versuche es gleich erneut.")
            }
        };
    }
    if surface.code == "billing" {
        return match lang {
            Lang::Ru => format!("Достигнут лимит оплаты или кредитов ({provider})."),
            Lang::En => format!("Billing or credit limit reached for {provider}."),
            Lang::De => format!("Abrechnungs- oder Guthabenlimit für {provider} erreicht."),
        };
    }
    if matches!(
        surface.code.as_str(),
        "context_overflow" | "payload_too_large"
    ) {
        return lang
            .t(
                "Превышено окно контекста — сожмите чат или начните новый.",
                "Context window exceeded — compact this chat or start a new one.",
                "Kontextfenster überschritten — komprimiere diesen Chat oder starte einen neuen.",
            )
            .to_string();
    }
    if surface.code == "model_not_found" {
        return if model.is_empty() {
            match lang {
                Lang::Ru => format!("Выбранная модель не найдена ({provider})."),
                Lang::En => format!("Selected model was not found on {provider}."),
                Lang::De => format!("Ausgewähltes Modell wurde bei {provider} nicht gefunden."),
            }
        } else {
            match lang {
                Lang::Ru => format!("Модель {model} не найдена ({provider})."),
                Lang::En => format!("Model {model} was not found on {provider}."),
                Lang::De => format!("Modell {model} wurde bei {provider} nicht gefunden."),
            }
        };
    }
    if matches!(
        surface.code.as_str(),
        "overloaded" | "server_error" | "timeout" | "stream_drop"
    ) {
        return match lang {
            Lang::Ru => {
                format!("Временная ошибка или обрыв потока ({provider}) — попробуйте снова.")
            }
            Lang::En => {
                format!("Temporary issue or dropped stream from {provider} — try again.")
            }
            Lang::De => {
                format!(
                    "Vorübergehendes Problem oder Abbruch bei {provider} — bitte erneut versuchen."
                )
            }
        };
    }
    if surface.code == "workspace_unavailable" {
        return lang
            .t(
                "Рабочая папка чата недоступна.",
                "Chat workspace folder is unavailable.",
                "Der Arbeitsordner dieses Chats ist nicht verfügbar.",
            )
            .to_string();
    }
    if matches!(
        surface.code.as_str(),
        "cron_session_read_only" | "session_read_only"
    ) {
        return lang
            .t(
                "Этот чат доступен только для чтения.",
                "This chat is read-only.",
                "Dieser Chat ist schreibgeschützt.",
            )
            .to_string();
    }
    if surface.code == "disk_full" {
        return lang
            .t(
                "Недостаточно места на диске хоста Hermes.",
                "Out of disk space on the Hermes host.",
                "Kein Speicherplatz mehr auf dem Hermes-Host.",
            )
            .to_string();
    }
    if surface.code == "local_runtime_unavailable" {
        return lang
            .t(
                "Локальная среда выполнения модели недоступна.",
                "Local model runtime is unavailable.",
                "Die lokale Modelllaufzeit ist nicht verfügbar.",
            )
            .to_string();
    }
    if surface.code.starts_with("free_tier_") || surface.code == "usage_window" {
        if let Some(msg) = &surface.message {
            return msg.clone();
        }
    }
    if let Some(msg) = &surface.message {
        return msg.clone();
    }
    match lang {
        Lang::Ru => format!("Ошибка ({}, {provider}).", surface.layer),
        Lang::En => format!("Error from {provider} ({}).", surface.layer),
        Lang::De => format!("Fehler bei {provider} ({}).", surface.layer),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_validates_layer_and_applies_defaults() {
        assert_eq!(parse_error_surface(&json!({})), None);
        assert_eq!(parse_error_surface(&json!({"layer": "bogus"})), None);
        let parsed = parse_error_surface(&json!({
            "layer": "provider",
        }))
        .expect("valid minimal surface");
        assert_eq!(parsed.code, "unknown");
        assert!(parsed.retryable);
        assert_eq!(parsed.auth_kind, None);

        let full = parse_error_surface(&json!({
            "layer": "auth",
            "code": "auth_permanent",
            "retryable": false,
            "provider": "anthropic",
            "provider_label": "Anthropic",
            "model": "anthropic/claude-sonnet-5",
            "auth_kind": "oauth",
            "message": "  expired  ",
            "resets_at": 1_800_000_000.0
        }))
        .expect("valid full surface");
        assert!(!full.retryable);
        assert_eq!(full.auth_kind.as_deref(), Some("oauth"));
        assert_eq!(full.message.as_deref(), Some("expired"));
    }

    #[test]
    fn format_localizes_codes_and_strips_vendor_prefix() {
        let oauth = parse_error_surface(&json!({
            "layer": "auth",
            "code": "auth",
            "auth_kind": "oauth",
            "provider_label": "Nous"
        }))
        .unwrap();
        assert!(format_error_surface(&oauth, Lang::Ru).contains("OAuth"));
        assert!(format_error_surface(&oauth, Lang::En).contains("sign in again"));
        assert!(format_error_surface(&oauth, Lang::De).contains("erneut anmelden"));

        let api_key = parse_error_surface(&json!({
            "layer": "auth",
            "code": "auth",
            "auth_kind": "api_key",
            "provider": "openai"
        }))
        .unwrap();
        assert!(format_error_surface(&api_key, Lang::En).contains("API key rejected by openai"));

        let future_ts = Utc::now().timestamp() as f64 + 3600.0;
        let rl = parse_error_surface(&json!({
            "layer": "provider",
            "code": "rate_limit",
            "provider_label": "OpenRouter",
            "resets_at": future_ts
        }))
        .unwrap();
        let rl_en = format_error_surface(&rl, Lang::En);
        assert!(rl_en.contains("Resets at "));
        assert!(format_error_surface(&rl, Lang::Ru).contains("Сброс в "));
        assert!(format_error_surface(&rl, Lang::De).contains("Zurückgesetzt um "));

        let model = parse_error_surface(&json!({
            "layer": "provider",
            "code": "model_not_found",
            "provider_label": "OpenRouter",
            "model": "anthropic/claude-sonnet-5"
        }))
        .unwrap();
        let model_en = format_error_surface(&model, Lang::En);
        assert!(model_en.contains("claude-sonnet-5"));
        assert!(!model_en.contains("anthropic/"));

        for (code, needle) in [
            ("context_overflow", "compact"),
            ("workspace_unavailable", "workspace"),
            ("session_read_only", "read-only"),
            ("disk_full", "disk space"),
        ] {
            let s = parse_error_surface(&json!({"layer": "gateway", "code": code})).unwrap();
            assert!(format_error_surface(&s, Lang::En).contains(needle));
        }

        let usage = parse_error_surface(&json!({
            "layer": "billing",
            "code": "usage_window",
            "message": "5h plan limit hit; resets soon."
        }))
        .unwrap();
        assert_eq!(
            format_error_surface(&usage, Lang::Ru),
            "5h plan limit hit; resets soon."
        );
    }
}
