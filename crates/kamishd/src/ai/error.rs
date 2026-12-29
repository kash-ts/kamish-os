pub use crate::ai::error_sanitize::*;

use crate::error::AppError;
use reqwest::header::HeaderMap;
use std::fmt;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AiErrorKind {
    AuthInvalid,
    AccessDenied,
    PolicyBlocked,
    RegionBlocked,
    QuotaMinute,
    QuotaDaily,
    ProviderBusy,
    ModelUnavailable,
    NetworkError,
    VpnBlocked,
}

impl AiErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AuthInvalid => "auth_invalid",
            Self::AccessDenied => "access_denied",
            Self::PolicyBlocked => "policy_blocked",
            Self::RegionBlocked => "region_blocked",
            Self::QuotaMinute => "quota_minute",
            Self::QuotaDaily => "quota_daily",
            Self::ProviderBusy => "provider_busy",
            Self::ModelUnavailable => "model_unavailable",
            Self::NetworkError => "network_error",
            Self::VpnBlocked => "vpn_blocked",
        }
    }
    pub fn should_trip_cooldown(self) -> bool {
        !matches!(self, Self::PolicyBlocked)
    }
    pub fn should_failover_provider(self) -> bool {
        !matches!(self, Self::PolicyBlocked)
    }
}

impl fmt::Display for AiErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone)]
pub struct ProviderError {
    pub kind: AiErrorKind,
    pub provider: String,
    pub status_code: Option<u16>,
    pub retry_after: Option<Duration>,
    pub detail: String,
}

impl ProviderError {
    pub fn voice_message(&self) -> &'static str {
        match self.kind {
            AiErrorKind::AuthInvalid | AiErrorKind::AccessDenied => {
                "Не удалось авторизоваться у голосового провайдера. Проверьте ключ в настройках."
            }
            AiErrorKind::PolicyBlocked => "Я не могу ответить на этот запрос.",
            AiErrorKind::RegionBlocked => "Сервис сейчас недоступен в этом регионе.",
            AiErrorKind::QuotaMinute => "Слишком много запросов подряд. Попробуйте через минуту.",
            AiErrorKind::QuotaDaily => "Лимит запросов к облачному сервису исчерпан.",
            AiErrorKind::ProviderBusy => "Сервис сейчас перегружен. Попробуйте чуть позже.",
            AiErrorKind::ModelUnavailable => "Выбранная модель сейчас недоступна.",
            AiErrorKind::VpnBlocked => "Не удаётся связаться с сервисом из-за сетевых ограничений.",
            AiErrorKind::NetworkError => {
                "Нет связи с облачным сервисом. Проверьте подключение к интернету."
            }
        }
    }

    pub fn safe_summary(&self) -> String {
        if self.detail.is_empty() {
            format!("{} ({})", self.voice_message(), self.kind)
        } else {
            format!("{} [{}]: {}", self.provider, self.kind, self.detail)
        }
    }
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} [{}]", self.provider, self.kind)?;
        if let Some(code) = self.status_code {
            write!(f, " HTTP {code}")?;
        }
        if !self.detail.is_empty() {
            write!(f, ": {}", self.detail)?;
        }
        Ok(())
    }
}

impl std::error::Error for ProviderError {}

impl From<ProviderError> for AppError {
    fn from(err: ProviderError) -> Self {
        AppError::Unavailable(err.voice_message().to_string())
    }
}

pub fn classify_http_error(
    provider: &str,
    status: u16,
    headers: Option<&HeaderMap>,
    raw_body: &str,
    extra_secrets: &[&str],
) -> ProviderError {
    let detail = sanitize_secret_text(raw_body.trim(), extra_secrets);
    let retry_after = parse_retry_after(headers, &detail);
    let low = detail.to_lowercase();
    let is_region = has_any(
        &low,
        &[
            "region",
            "country",
            "territory",
            "unsupported_country",
            "geo",
            "недоступен в вашем регионе",
        ],
    );
    let is_policy = has_any(
        &low,
        &[
            "policy",
            "safety",
            "content_filter",
            "moderation",
            "censorship",
            "nsfw",
        ],
    );

    let kind = match status {
        401 => AiErrorKind::AuthInvalid,
        402 => AiErrorKind::QuotaDaily,
        403 if is_region => AiErrorKind::RegionBlocked,
        403 if is_policy => AiErrorKind::PolicyBlocked,
        403 => AiErrorKind::AccessDenied,
        404 => AiErrorKind::ModelUnavailable,
        429 if has_any(
            &low,
            &[
                "daily",
                "per day",
                "insufficient_quota",
                "exceeded your current quota",
                "billing",
                "balance",
                "credits",
                "payment",
                "monthly",
            ],
        ) =>
        {
            AiErrorKind::QuotaDaily
        }
        429 => AiErrorKind::QuotaMinute,
        451 => AiErrorKind::RegionBlocked,
        400 | 422 if is_region => AiErrorKind::RegionBlocked,
        400 | 422 if is_policy => AiErrorKind::PolicyBlocked,
        400 | 422
            if low.contains("model")
                && has_any(
                    &low,
                    &[
                        "not found",
                        "unavailable",
                        "does not exist",
                        "decommissioned",
                    ],
                ) =>
        {
            AiErrorKind::ModelUnavailable
        }
        500 | 502 | 503 | 504 | 529
            if has_any(&low, &["vpn", "proxy", "cloudflare", "blocked"]) =>
        {
            AiErrorKind::VpnBlocked
        }
        500..=599 => AiErrorKind::ProviderBusy,
        _ => AiErrorKind::AccessDenied,
    };

    ProviderError {
        kind,
        provider: provider.to_string(),
        status_code: Some(status),
        retry_after,
        detail: truncate_detail(&detail, 280),
    }
}

pub fn classify_reqwest_error(
    provider: &str,
    err: &reqwest::Error,
    extra_secrets: &[&str],
) -> ProviderError {
    let sanitized = sanitize_secret_text(&err.to_string(), extra_secrets);
    if let Some(st) = err.status() {
        return classify_http_error(provider, st.as_u16(), None, &sanitized, extra_secrets);
    }
    let low = sanitized.to_lowercase();
    let kind = if has_any(
        &low,
        &[
            "proxy",
            "socks",
            "tunnel",
            "connection reset",
            "reset by peer",
            "handshake",
            "econnreset",
        ],
    ) {
        AiErrorKind::VpnBlocked
    } else {
        AiErrorKind::NetworkError
    };
    ProviderError {
        kind,
        provider: provider.to_string(),
        status_code: None,
        retry_after: None,
        detail: truncate_detail(&sanitized, 280),
    }
}

fn has_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack.contains(n))
}

fn truncate_detail(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::{HeaderMap, HeaderValue};

    #[test]
    fn classifies_http_errors_and_masks_voice_message() {
        let voice =
            classify_http_error("openai", 401, None, "Bearer sk-abcdef123456", &[]).voice_message();
        assert!(!voice.contains("sk-") && !voice.contains("401") && !voice.contains("Bearer"));

        let mut hdrs = HeaderMap::new();
        hdrs.insert("retry-after", HeaderValue::from_static("42"));
        assert_eq!(
            classify_http_error("o", 401, None, "", &[]).kind,
            AiErrorKind::AuthInvalid
        );
        assert_eq!(
            classify_http_error("o", 403, None, "forbidden", &[]).kind,
            AiErrorKind::AccessDenied
        );
        assert_eq!(
            classify_http_error("o", 403, None, "unsupported_country_region", &[]).kind,
            AiErrorKind::RegionBlocked
        );
        assert_eq!(
            classify_http_error("o", 403, None, "content_filter policy", &[]).kind,
            AiErrorKind::PolicyBlocked
        );
        let qm = classify_http_error("o", 429, Some(&hdrs), "Rate limit RPM", &[]);
        assert_eq!(qm.kind, AiErrorKind::QuotaMinute);
        assert_eq!(qm.retry_after, Some(Duration::from_secs(42)));
        assert_eq!(
            classify_http_error("o", 429, None, "insufficient_quota billing", &[]).kind,
            AiErrorKind::QuotaDaily
        );
        assert_eq!(
            classify_http_error("o", 503, None, "overloaded", &[]).kind,
            AiErrorKind::ProviderBusy
        );
        assert_eq!(
            classify_http_error("o", 404, None, "model not found", &[]).kind,
            AiErrorKind::ModelUnavailable
        );
        assert_eq!(
            classify_http_error("o", 502, None, "cloudflare vpn blocked", &[]).kind,
            AiErrorKind::VpnBlocked
        );
    }
}
