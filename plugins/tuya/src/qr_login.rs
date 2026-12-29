use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const TUYA_QR_BASE: &str = "https://apigw.iotbing.com/v1.0/m/life/home-assistant/qrcode/tokens";
pub const HA_CLIENT_ID: &str = "HA_3y9q4ak7g4ephrvke";
const HA_SCHEMA: &str = "haauthorize";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TuyaSession {
    #[serde(default)]
    pub user_code: String,
    #[serde(default)]
    pub endpoint: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub uid: Option<String>,
    #[serde(default)]
    pub access_token: Option<String>,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub terminal_id: Option<String>,
    #[serde(default)]
    pub expire_time_ms: i64,
}

impl TuyaSession {
    pub fn is_authorized(&self) -> bool {
        self.access_token.as_deref().is_some_and(|t| !t.is_empty())
            && self.refresh_token.as_deref().is_some_and(|t| !t.is_empty())
            && self.endpoint.as_deref().is_some_and(|e| !e.is_empty())
    }

    pub fn is_expiring_soon(&self) -> bool {
        if self.expire_time_ms <= 0 {
            return false;
        }
        now_ms() + 60_000 >= self.expire_time_ms
    }

    /// Secret-free summary safe to return to API / UI.
    pub fn public_status(&self) -> Value {
        json!({
            "authorized": self.is_authorized(),
            "user_code": self.user_code,
            "endpoint": self.endpoint,
            "username": self.username,
        })
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn session_file_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|dir| dir.join("session.json")))
        .unwrap_or_else(|| PathBuf::from("session.json"))
}

pub fn load_session() -> TuyaSession {
    let path = session_file_path();
    let Ok(bytes) = std::fs::read(&path) else {
        return TuyaSession::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

pub fn save_session(session: &TuyaSession) -> Result<(), String> {
    let path = session_file_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("json.tmp");
    let data = serde_json::to_vec_pretty(session).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, &data).map_err(|e| format!("Не удалось сохранить сессию Tuya: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, &path).map_err(|e| format!("Не удалось обновить сессию Tuya: {e}"))?;
    Ok(())
}

pub fn qr_deep_link(token: &str) -> String {
    format!("tuyaSmart--qrLogin?token={}", token.trim())
}

pub fn build_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap_or_default()
}

pub async fn start_qr_login(client: &reqwest::Client, user_code: &str) -> Result<Value, String> {
    let code = user_code.trim();
    if code.is_empty() {
        return Err(
            "Укажите User Code из приложения Smart Life / Tuya Smart (Я → Настройки → Аккаунт и безопасность → Код пользователя)".into(),
        );
    }
    let url = format!("{TUYA_QR_BASE}?clientid={HA_CLIENT_ID}&usercode={code}&schema={HA_SCHEMA}");
    let resp = client
        .post(&url)
        .header("User-Agent", "kamish-plugin-tuya/0.3")
        .send()
        .await
        .map_err(|e| format!("Ошибка соединения с Tuya: {e}"))?;

    let status = resp.status();
    let body: Value = resp
        .json()
        .await
        .map_err(|e| format!("Ошибка разбора ответа Tuya (HTTP {status}): {e}"))?;

    if body.get("success").and_then(Value::as_bool) != Some(true) {
        let msg = body
            .get("msg")
            .and_then(Value::as_str)
            .unwrap_or("Tuya отклонила запрос QR-токена");
        return Err(msg.to_string());
    }

    let token = body
        .get("result")
        .and_then(|r| r.get("qrcode"))
        .and_then(Value::as_str)
        .ok_or_else(|| "В ответе Tuya отсутствует qrcode-токен".to_string())?;

    Ok(json!({
        "token": token,
        "qr_url": qr_deep_link(token),
        "user_code": code,
        "expires_in_secs": 120,
    }))
}

pub async fn poll_qr_login(
    client: &reqwest::Client,
    token: &str,
    user_code: &str,
) -> Result<Option<TuyaSession>, String> {
    let tok = token.trim();
    let code = user_code.trim();
    if tok.is_empty() || code.is_empty() {
        return Err("Не передан token или user_code".into());
    }
    let url = format!("{TUYA_QR_BASE}/{tok}?clientid={HA_CLIENT_ID}&usercode={code}");
    let resp = client
        .get(&url)
        .header("User-Agent", "kamish-plugin-tuya/0.3")
        .send()
        .await
        .map_err(|e| format!("Ошибка опроса статуса QR: {e}"))?;

    let body: Value = resp
        .json()
        .await
        .map_err(|e| format!("Ошибка разбора ответа Tuya: {e}"))?;

    if body.get("success").and_then(Value::as_bool) != Some(true) {
        // Pending scan or not yet confirmed.
        return Ok(None);
    }

    let res = body
        .get("result")
        .ok_or_else(|| "В ответе Tuya отсутствует result".to_string())?;

    let access_token = res
        .get("access_token")
        .and_then(Value::as_str)
        .map(str::to_string);
    if access_token.is_none() {
        return Ok(None);
    }

    let server_t = body.get("t").and_then(Value::as_i64).unwrap_or_else(now_ms);
    let expire_secs = res.get("expire_time").and_then(Value::as_i64).unwrap_or(0);

    Ok(Some(TuyaSession {
        user_code: code.to_string(),
        endpoint: res
            .get("endpoint")
            .and_then(Value::as_str)
            .map(|s| s.trim_end_matches('/').to_string()),
        username: res
            .get("username")
            .and_then(Value::as_str)
            .map(str::to_string),
        uid: res.get("uid").and_then(Value::as_str).map(str::to_string),
        access_token,
        refresh_token: res
            .get("refresh_token")
            .and_then(Value::as_str)
            .map(str::to_string),
        terminal_id: res
            .get("terminal_id")
            .and_then(Value::as_str)
            .map(str::to_string),
        expire_time_ms: if expire_secs > 0 {
            server_t + expire_secs * 1000
        } else {
            0
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_expected_tuya_qr_deep_link() {
        assert_eq!(qr_deep_link("abc123"), "tuyaSmart--qrLogin?token=abc123");
    }

    #[test]
    fn public_status_never_exposes_tokens() {
        let s = TuyaSession {
            user_code: "U123".into(),
            endpoint: Some("https://apigw.tuyaeu.com".into()),
            username: Some("demo".into()),
            uid: Some("uid1".into()),
            access_token: Some("SUPER_SECRET".into()),
            refresh_token: Some("SUPER_SECRET_REFRESH".into()),
            terminal_id: Some("term1".into()),
            expire_time_ms: 0,
        };
        let pub_json = s.public_status().to_string();
        assert!(!pub_json.contains("SUPER_SECRET"));
        assert!(pub_json.contains("\"authorized\":true"));
    }
}
