use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const YANDEX_IOT_BASE: &str = "https://api.iot.yandex.net/v1.0";

#[derive(Debug, Deserialize)]
struct RpcRequest {
    id: u64,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Debug, Serialize)]
struct RpcResponse {
    id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

struct YandexState {
    token: String,
    http: reqwest::Client,
}

impl YandexState {
    fn new() -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_default();
        Self {
            token: String::new(),
            http,
        }
    }
}

async fn yandex_get(client: &reqwest::Client, token: &str, path: &str) -> Result<Value, String> {
    if token.trim().is_empty() {
        return Err("Не указан OAuth-токен Яндекс Умного дома".to_string());
    }
    let resp = client
        .get(format!("{YANDEX_IOT_BASE}{path}"))
        .bearer_auth(token)
        .send()
        .await
        .map_err(|e| format!("Ошибка запроса к Yandex IoT: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Yandex IoT вернул HTTP {}", resp.status()));
    }
    resp.json::<Value>()
        .await
        .map_err(|e| format!("Ошибка разбора ответа Yandex IoT: {e}"))
}

async fn yandex_post(
    client: &reqwest::Client,
    token: &str,
    path: &str,
    body: Value,
) -> Result<Value, String> {
    if token.trim().is_empty() {
        return Err("Не указан OAuth-токен Яндекс Умного дома".to_string());
    }
    let resp = client
        .post(format!("{YANDEX_IOT_BASE}{path}"))
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("Ошибка запроса к Yandex IoT: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Yandex IoT вернул HTTP {}", resp.status()));
    }
    resp.json::<Value>()
        .await
        .map_err(|e| format!("Ошибка разбора ответа Yandex IoT: {e}"))
}

async fn handle(state: &Mutex<YandexState>, method: &str, params: Value) -> Result<Value, String> {
    let (client, token) = {
        let mut s = state
            .lock()
            .map_err(|_| "State lock poisoned".to_string())?;
        if method == "init" {
            if let Some(t) = params
                .get("settings")
                .and_then(|v| v.get("oauth_token"))
                .and_then(Value::as_str)
            {
                s.token = t.to_string();
            }
        }
        (s.http.clone(), s.token.clone())
    };

    match method {
        "init" => Ok(json!({
            "id": "yandexhome",
            "version": env!("CARGO_PKG_VERSION"),
            "provides": ["smarthome"],
            "ready": !token.is_empty()
        })),
        "smarthome.list_devices" => {
            let info = yandex_get(&client, &token, "/user/info").await?;
            let devices = info.get("devices").cloned().unwrap_or_else(|| json!([]));
            Ok(json!({ "provider": "yandexhome", "devices": devices }))
        }
        "smarthome.get_state" => {
            let id = params.get("id").and_then(Value::as_str).unwrap_or("");
            if id.is_empty() {
                return Err("Не указан id устройства".to_string());
            }
            yandex_get(&client, &token, &format!("/devices/{id}")).await
        }
        "smarthome.set_power" => {
            let id = params.get("id").and_then(Value::as_str).unwrap_or("");
            let on = params.get("on").and_then(Value::as_bool).unwrap_or(false);
            let body = json!({
                "devices": [{
                    "id": id,
                    "actions": [{
                        "type": "devices.capabilities.on_off",
                        "state": { "instance": "on", "value": on }
                    }]
                }]
            });
            yandex_post(&client, &token, "/devices/actions", body).await
        }
        "smarthome.set_brightness" => {
            let id = params.get("id").and_then(Value::as_str).unwrap_or("");
            let value = params.get("percent").and_then(Value::as_u64).unwrap_or(100);
            let body = json!({
                "devices": [{
                    "id": id,
                    "actions": [{
                        "type": "devices.capabilities.range",
                        "state": { "instance": "brightness", "value": value.clamp(1, 100) }
                    }]
                }]
            });
            yandex_post(&client, &token, "/devices/actions", body).await
        }
        "smarthome.list_scenes" => {
            let info = yandex_get(&client, &token, "/user/info").await?;
            let scenarios = info.get("scenarios").cloned().unwrap_or_else(|| json!([]));
            Ok(json!({ "provider": "yandexhome", "scenes": scenarios }))
        }
        "smarthome.activate_scene" => {
            let id = params.get("id").and_then(Value::as_str).unwrap_or("");
            if id.is_empty() {
                return Err("Не указан id сценария".to_string());
            }
            yandex_post(
                &client,
                &token,
                &format!("/scenarios/{id}/actions"),
                json!({}),
            )
            .await
        }
        "shutdown" => Ok(json!({ "ok": true })),
        other => Err(format!("Unsupported RPC method: {other}")),
    }
}

#[tokio::main]
async fn main() {
    let state = Mutex::new(YandexState::new());
    let stdin = BufReader::new(tokio::io::stdin());
    let mut stdout = tokio::io::stdout();
    let mut lines = stdin.lines();

    while let Ok(Some(line)) = lines.next_line().await {
        if line.trim().is_empty() {
            continue;
        }
        let req: RpcRequest = match serde_json::from_str(&line) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("yandexhome plugin: invalid request: {e}");
                continue;
            }
        };
        let is_shutdown = req.method == "shutdown";
        let resp = match handle(&state, &req.method, req.params).await {
            Ok(result) => RpcResponse {
                id: req.id,
                result: Some(result),
                error: None,
            },
            Err(error) => RpcResponse {
                id: req.id,
                result: None,
                error: Some(error),
            },
        };
        if let Ok(mut out) = serde_json::to_string(&resp) {
            out.push('\n');
            let _ = stdout.write_all(out.as_bytes()).await;
            let _ = stdout.flush().await;
        }
        if is_shutdown {
            break;
        }
    }
}
