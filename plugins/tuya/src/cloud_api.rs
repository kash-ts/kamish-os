use crate::qr_login::{now_ms, TuyaSession, HA_CLIENT_ID};
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes128Gcm, Nonce};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use hmac::{Hmac, Mac};
use md5::{Digest, Md5};
use rand::Rng;
use reqwest::Method;
use serde_json::{json, Value};
use sha2::Sha256;
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;

const NONCE_ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTWXYZabcdefhijkmnprstwxyz2345678";

fn random_nonce(len: usize) -> String {
    let mut rng = rand::rng();
    (0..len)
        .map(|_| {
            let idx = rng.random_range(0..NONCE_ALPHABET.len());
            NONCE_ALPHABET[idx] as char
        })
        .collect()
}

fn md5_hex(input: &str) -> String {
    let mut hasher = Md5::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}

fn secret_generating(rid: &str, hash_key: &str) -> Result<String, String> {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(rid.as_bytes())
        .map_err(|e| format!("HMAC init error: {e}"))?;
    mac.update(hash_key.as_bytes());
    let digest = hex::encode(mac.finalize().into_bytes());
    Ok(digest.chars().take(16).collect())
}

fn aes_gcm_encrypt(raw: &str, secret: &str) -> Result<String, String> {
    let nonce_str = random_nonce(12);
    let cipher =
        Aes128Gcm::new_from_slice(secret.as_bytes()).map_err(|e| format!("AES key error: {e}"))?;
    let ct = cipher
        .encrypt(Nonce::from_slice(nonce_str.as_bytes()), raw.as_bytes())
        .map_err(|e| format!("AES encrypt error: {e}"))?;
    Ok(format!(
        "{}{}",
        B64.encode(nonce_str.as_bytes()),
        B64.encode(ct)
    ))
}

fn aes_gcm_decrypt(enc: &str, secret: &str) -> Result<String, String> {
    let raw = B64
        .decode(enc.trim())
        .map_err(|e| format!("Base64 decode error: {e}"))?;
    if raw.len() < 12 + 16 {
        return Err("Encrypted payload too short".to_string());
    }
    let (nonce, ct) = raw.split_at(12);
    let cipher =
        Aes128Gcm::new_from_slice(secret.as_bytes()).map_err(|e| format!("AES key error: {e}"))?;
    let pt = cipher
        .decrypt(Nonce::from_slice(nonce), ct)
        .map_err(|e| format!("AES decrypt error: {e}"))?;
    String::from_utf8(pt).map_err(|e| format!("UTF-8 decode error: {e}"))
}

fn restful_sign(
    hash_key: &str,
    query_encdata: &str,
    body_encdata: &str,
    headers: &[(&str, &str)],
) -> Result<String, String> {
    let mut parts = Vec::new();
    for (k, v) in headers {
        if !v.is_empty() {
            parts.push(format!("{k}={v}"));
        }
    }
    let mut sign_str = parts.join("||");
    if !query_encdata.is_empty() {
        sign_str.push_str(query_encdata);
    }
    if !body_encdata.is_empty() {
        sign_str.push_str(body_encdata);
    }
    let mut mac = <HmacSha256 as Mac>::new_from_slice(hash_key.as_bytes())
        .map_err(|e| format!("Sign HMAC error: {e}"))?;
    mac.update(sign_str.as_bytes());
    Ok(hex::encode(mac.finalize().into_bytes()))
}

async fn signed_request(
    client: &reqwest::Client,
    session: &TuyaSession,
    method: Method,
    path: &str,
    params: Option<&Value>,
    body: Option<&Value>,
) -> Result<Value, String> {
    let endpoint = session
        .endpoint
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Сессия Tuya не содержит endpoint".to_string())?
        .trim_end_matches('/');
    let access_token = session
        .access_token
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Сессия Tuya не авторизована".to_string())?;
    let refresh_token = session
        .refresh_token
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "В сессии Tuya отсутствует refresh_token".to_string())?;

    let rid = Uuid::new_v4().to_string();
    let hash_key = md5_hex(&format!("{rid}{refresh_token}"));
    let secret = secret_generating(&rid, &hash_key)?;

    let query_encdata = if let Some(p) = params {
        if p.as_object().is_some_and(|m| !m.is_empty()) {
            let raw = serde_json::to_string(p).map_err(|e| e.to_string())?;
            aes_gcm_encrypt(&raw, &secret)?
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    let body_encdata = if let Some(b) = body {
        if b.as_object().is_some_and(|m| !m.is_empty()) {
            let raw = serde_json::to_string(b).map_err(|e| e.to_string())?;
            aes_gcm_encrypt(&raw, &secret)?
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    let ts = now_ms().to_string();
    let sign_headers = [
        ("X-appKey", HA_CLIENT_ID),
        ("X-requestId", rid.as_str()),
        ("X-sid", ""),
        ("X-time", ts.as_str()),
        ("X-token", access_token),
    ];
    let sign = restful_sign(&hash_key, &query_encdata, &body_encdata, &sign_headers)?;

    let url = format!("{endpoint}{path}");
    let mut req = client
        .request(method, &url)
        .header("X-appKey", HA_CLIENT_ID)
        .header("X-requestId", &rid)
        .header("X-sid", "")
        .header("X-time", &ts)
        .header("X-token", access_token)
        .header("X-sign", &sign)
        .header("User-Agent", "kamish-plugin-tuya/0.3");

    if !query_encdata.is_empty() {
        req = req.query(&[("encdata", query_encdata.as_str())]);
    }
    if !body_encdata.is_empty() {
        req = req.json(&json!({ "encdata": body_encdata }));
    }

    let resp = req
        .send()
        .await
        .map_err(|e| format!("Ошибка запроса к Tuya Cloud: {e}"))?;
    let status = resp.status();
    let mut ret: Value = resp
        .json()
        .await
        .map_err(|e| format!("Ошибка разбора ответа Tuya (HTTP {status}): {e}"))?;

    if ret.get("success").and_then(Value::as_bool) != Some(true) {
        let msg = ret
            .get("msg")
            .and_then(Value::as_str)
            .unwrap_or("Tuya API вернула ошибку");
        return Err(msg.to_string());
    }

    if let Some(enc_res) = ret.get("result").and_then(Value::as_str) {
        let decrypted = aes_gcm_decrypt(enc_res, &secret)?;
        let parsed = serde_json::from_str::<Value>(&decrypted).unwrap_or(Value::String(decrypted));
        ret["result"] = parsed;
    }

    Ok(ret)
}

pub async fn refresh_if_needed(
    client: &reqwest::Client,
    session: &mut TuyaSession,
) -> Result<bool, String> {
    if !session.is_authorized() || !session.is_expiring_soon() {
        return Ok(false);
    }
    let Some(refresh) = session.refresh_token.clone() else {
        return Ok(false);
    };
    let ret = signed_request(
        client,
        session,
        Method::GET,
        &format!("/v1.0/m/token/{refresh}"),
        None,
        None,
    )
    .await?;
    let server_t = ret.get("t").and_then(Value::as_i64).unwrap_or_else(now_ms);
    let Some(res) = ret.get("result") else {
        return Ok(false);
    };
    if let Some(at) = res.get("accessToken").and_then(Value::as_str) {
        session.access_token = Some(at.to_string());
    }
    if let Some(rt) = res.get("refreshToken").and_then(Value::as_str) {
        session.refresh_token = Some(rt.to_string());
    }
    if let Some(uid) = res.get("uid").and_then(Value::as_str) {
        session.uid = Some(uid.to_string());
    }
    if let Some(exp) = res.get("expireTime").and_then(Value::as_i64) {
        session.expire_time_ms = server_t + exp * 1000;
    }
    Ok(true)
}

fn sanitize_device(raw: &Value, home_id: &str, home_name: &str) -> Value {
    let mut status_map = serde_json::Map::new();
    if let Some(items) = raw.get("status").and_then(Value::as_array) {
        for item in items {
            if let (Some(code), Some(val)) = (
                item.get("code").and_then(Value::as_str),
                item.get("value").cloned(),
            ) {
                status_map.insert(code.to_string(), val);
            }
        }
    }
    // Intentionally omit `local_key` and other sensitive credentials from public responses.
    json!({
        "id": raw.get("id").and_then(Value::as_str).unwrap_or(""),
        "name": raw.get("name").and_then(Value::as_str).unwrap_or(""),
        "category": raw.get("category").and_then(Value::as_str).unwrap_or(""),
        "product_name": raw.get("product_name").and_then(Value::as_str).unwrap_or(""),
        "home_id": home_id,
        "home_name": home_name,
        "online": raw.get("online").and_then(Value::as_bool).unwrap_or(false),
        "sub": raw.get("sub").and_then(Value::as_bool).unwrap_or(false),
        "status": Value::Object(status_map),
    })
}

pub async fn fetch_devices(
    client: &reqwest::Client,
    session: &TuyaSession,
) -> Result<(Vec<Value>, usize), String> {
    let homes_ret = signed_request(
        client,
        session,
        Method::GET,
        "/v1.0/m/life/users/homes",
        None,
        None,
    )
    .await?;
    let homes = homes_ret
        .get("result")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut devices = Vec::new();
    for home in &homes {
        let home_id = home
            .get("ownerId")
            .map(|v| match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .unwrap_or_default();
        if home_id.is_empty() {
            continue;
        }
        let home_name = home
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Дом")
            .to_string();
        let params = json!({ "homeId": home_id });
        let dev_ret = signed_request(
            client,
            session,
            Method::GET,
            "/v1.0/m/life/ha/home/devices",
            Some(&params),
            None,
        )
        .await?;
        if let Some(arr) = dev_ret.get("result").and_then(Value::as_array) {
            for d in arr {
                devices.push(sanitize_device(d, &home_id, &home_name));
            }
        }
    }
    Ok((devices, homes.len()))
}

pub async fn fetch_device_status(
    client: &reqwest::Client,
    session: &TuyaSession,
    device_id: &str,
) -> Result<Value, String> {
    let path = format!("/v1.0/m/life/devices/{device_id}/status");
    let ret = signed_request(client, session, Method::GET, &path, None, None).await?;
    Ok(ret.get("result").cloned().unwrap_or(json!({})))
}

pub async fn send_device_commands(
    client: &reqwest::Client,
    session: &TuyaSession,
    device_id: &str,
    commands: Vec<Value>,
) -> Result<Value, String> {
    let path = format!("/v1.1/m/thing/{device_id}/commands");
    let body = json!({ "commands": commands });
    let ret = signed_request(client, session, Method::POST, &path, None, Some(&body)).await?;
    Ok(ret.get("result").cloned().unwrap_or(json!(true)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aes_gcm_encrypt_decrypt_roundtrip() {
        let secret = secret_generating("req-123", "deadbeef").expect("secret");
        assert_eq!(secret.len(), 16);
        let enc = aes_gcm_encrypt(r#"{"homeId":"42"}"#, &secret).expect("encrypt");
        let dec = aes_gcm_decrypt(&enc, &secret).expect("decrypt");
        assert_eq!(dec, r#"{"homeId":"42"}"#);
    }

    #[test]
    fn restful_sign_is_deterministic_hex() {
        let sig = restful_sign(
            "hashkey",
            "qenc",
            "benc",
            &[
                ("X-appKey", "app"),
                ("X-requestId", "rid"),
                ("X-sid", ""),
                ("X-time", "123"),
                ("X-token", "tok"),
            ],
        )
        .expect("sign");
        assert_eq!(sig.len(), 64);
    }

    #[test]
    fn sanitize_device_strips_local_key() {
        let raw = json!({
            "id": "dev1",
            "name": "Лампа",
            "category": "dj",
            "local_key": "NEVER_LEAK_ME",
            "online": true,
            "status": [{ "code": "switch_led", "value": true }]
        });
        let clean = sanitize_device(&raw, "h1", "Дом");
        let s = clean.to_string();
        assert!(!s.contains("NEVER_LEAK_ME"));
        assert_eq!(clean["status"]["switch_led"], json!(true));
    }
}
