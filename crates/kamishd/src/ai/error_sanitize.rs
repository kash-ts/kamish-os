use chrono::{DateTime, Utc};
use reqwest::header::HeaderMap;
use serde_json::Value;
use std::time::Duration;

const MIN_RETRY_SECS: u64 = 1;
const MAX_RETRY_SECS: u64 = 3600;

pub fn sanitize_secret_text(input: &str, extra_secrets: &[&str]) -> String {
    let mut out = input.to_string();
    for secret in extra_secrets {
        let trimmed = secret.trim();
        if trimmed.len() >= 4 {
            out = out.replace(trimmed, "[REDACTED]");
        }
    }
    out = redact_schemes_and_kv(&out);
    out = redact_known_prefixes(&out);
    redact_json_secrets(&out)
}

fn is_tok_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+' | b'/' | b'=')
}

fn redact_schemes_and_kv(input: &str) -> String {
    const AUTH_SCHEMES: &[&str] = &["bearer ", "basic "];
    const KV_KEYS: &[&str] = &[
        "api_key=",
        "auth_key=",
        "access_token=",
        "refresh_token=",
        "client_secret=",
        "password=",
        "secret=",
        "token=",
    ];
    let lower = input.to_ascii_lowercase();
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    while i < bytes.len() {
        let rest_low = &lower[i..];
        if let Some(p) = AUTH_SCHEMES
            .iter()
            .chain(KV_KEYS.iter())
            .find(|&&k| rest_low.starts_with(k))
        {
            out.push_str(&input[i..i + p.len()]);
            let mut j = i + p.len();
            if p.ends_with(' ') {
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
            }
            let start = j;
            while j < bytes.len() && is_tok_byte(bytes[j]) {
                j += 1;
            }
            if j > start {
                out.push_str("[REDACTED]");
                i = j;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_known_prefixes(input: &str) -> String {
    const PREFIXES: &[&str] = &[
        "sk-proj-", "sk-ant-", "sk-", "gsk_", "AIza", "ghp_", "xoxb-",
    ];
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    while i < bytes.len() {
        let prev_ok = i == 0 || !is_tok_byte(bytes[i - 1]) || bytes[i - 1] == b'.';
        let rest = &input[i..];
        if prev_ok {
            if let Some(prefix) = PREFIXES.iter().find(|&&p| rest.starts_with(p)) {
                let mut j = i + prefix.len();
                while j < bytes.len() && is_tok_byte(bytes[j]) && bytes[j] != b'.' {
                    j += 1;
                }
                if j >= i + prefix.len() + 6 {
                    out.push_str("[REDACTED]");
                    i = j;
                    continue;
                }
            }
        }
        let ch = rest.chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_json_secrets(input: &str) -> String {
    const FIELDS: &[&str] = &[
        "api_key",
        "auth_key",
        "access_token",
        "refresh_token",
        "client_secret",
        "password",
        "secret",
        "token",
        "authorization",
    ];
    let lower = input.to_ascii_lowercase();
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    while i < bytes.len() {
        let rest_low = &lower[i..];
        let matched = FIELDS.iter().find_map(|&fld| {
            let pat = format!("\"{fld}\"");
            rest_low.starts_with(&pat).then_some(pat.len())
        });
        if let Some(key_len) = matched {
            let mut j = i + key_len;
            while j < bytes.len() && (bytes[j].is_ascii_whitespace() || bytes[j] == b':') {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'"' {
                j += 1;
                out.push_str(&input[i..j]);
                while j < bytes.len() && bytes[j] != b'"' {
                    j += if bytes[j] == b'\\' && j + 1 < bytes.len() {
                        2
                    } else {
                        1
                    };
                }
                out.push_str("[REDACTED]");
                if j < bytes.len() && bytes[j] == b'"' {
                    out.push('"');
                    j += 1;
                }
                i = j;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn clamp_retry_secs(secs: u64) -> Duration {
    Duration::from_secs(secs.clamp(MIN_RETRY_SECS, MAX_RETRY_SECS))
}

pub fn parse_retry_after(headers: Option<&HeaderMap>, body: &str) -> Option<Duration> {
    if let Some(raw) = headers
        .and_then(|h| h.get("retry-after"))
        .and_then(|v| v.to_str().ok())
    {
        let trimmed = raw.trim();
        if let Ok(secs) = trimmed.parse::<u64>() {
            return Some(clamp_retry_secs(secs));
        }
        let norm = trimmed
            .strip_suffix(" GMT")
            .map(|p| format!("{p} +0000"))
            .unwrap_or_else(|| trimmed.to_string());
        if let Ok(dt) = DateTime::parse_from_rfc2822(&norm) {
            let delta = dt.with_timezone(&Utc) - Utc::now();
            if delta.num_seconds() > 0 {
                return Some(clamp_retry_secs(delta.num_seconds() as u64));
            }
        }
    }
    if let Ok(val) = serde_json::from_str::<Value>(body) {
        for ptr in [
            "/retry_after",
            "/retryAfter",
            "/error/retry_after",
            "/details/retry_after",
        ] {
            if let Some(secs) = val.pointer(ptr).and_then(|v| {
                v.as_u64()
                    .or_else(|| v.as_f64().map(|f| f.ceil() as u64))
                    .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
            }) {
                return Some(clamp_retry_secs(secs));
            }
        }
    }
    let low = body.to_lowercase();
    for marker in ["try again in ", "retry after ", "повторите через "] {
        if let Some(pos) = low.find(marker) {
            let digits: String = low[pos + marker.len()..]
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(secs) = digits.parse::<u64>() {
                return Some(clamp_retry_secs(secs));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::{HeaderMap, HeaderValue};

    #[test]
    fn sanitizes_secrets_and_parses_retry_after() {
        let raw = "Authorization: Bearer sk-proj-secret123456789, Basic dXNlcjpwYXNz, \
                   https://x.test?api_key=my_secret_999&token=tok12345, \
                   {\"auth_key\": \"giga-secret-key-001\"} customSecretVal";
        let clean = sanitize_secret_text(raw, &["customSecretVal"]);
        for leaked in [
            "sk-proj-secret123456789",
            "dXNlcjpwYXNz",
            "my_secret_999",
            "tok12345",
            "giga-secret-key-001",
            "customSecretVal",
        ] {
            assert!(!clean.contains(leaked), "leaked {leaked} in {clean}");
        }

        let future = (Utc::now() + chrono::Duration::seconds(90))
            .format("%a, %d %b %Y %H:%M:%S GMT")
            .to_string();
        let mut hdrs = HeaderMap::new();
        hdrs.insert("retry-after", HeaderValue::from_str(&future).unwrap());
        let d = parse_retry_after(Some(&hdrs), "").unwrap();
        assert!((85..=95).contains(&d.as_secs()));
        assert_eq!(
            parse_retry_after(None, r#"{"error":{"retry_after":17}}"#),
            Some(Duration::from_secs(17))
        );
    }
}
