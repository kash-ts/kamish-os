mod cloud_api;
mod qr_login;

use cloud_api::{fetch_device_status, fetch_devices, refresh_if_needed, send_device_commands};
use qr_login::{
    build_http_client, load_session, poll_qr_login, save_session, start_qr_login, TuyaSession,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Mutex;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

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

struct PluginState {
    http: reqwest::Client,
    session: TuyaSession,
}

impl PluginState {
    fn new() -> Self {
        Self {
            http: build_http_client(),
            session: load_session(),
        }
    }
}

async fn get_fresh_session(
    state: &Mutex<PluginState>,
    client: &reqwest::Client,
) -> Result<TuyaSession, String> {
    let mut session = state
        .lock()
        .map_err(|_| "State lock poisoned".to_string())?
        .session
        .clone();
    if !session.is_authorized() {
        return Err("Выполните вход по QR-коду Smart Life / Tuya Smart".to_string());
    }
    if refresh_if_needed(client, &mut session).await? {
        let _ = save_session(&session);
        if let Ok(mut guard) = state.lock() {
            guard.session = session.clone();
        }
    }
    Ok(session)
}

async fn handle(state: &Mutex<PluginState>, method: &str, params: Value) -> Result<Value, String> {
    let client = state
        .lock()
        .map_err(|_| "State lock poisoned".to_string())?
        .http
        .clone();

    match method {
        "init" => {
            let status = state
                .lock()
                .map_err(|_| "State lock poisoned".to_string())?
                .session
                .public_status();
            Ok(json!({
                "id": "tuya",
                "version": env!("CARGO_PKG_VERSION"),
                "provides": ["smarthome"],
                "ready": true,
                "session": status,
            }))
        }
        "tuya.status" => {
            let status = state
                .lock()
                .map_err(|_| "State lock poisoned".to_string())?
                .session
                .public_status();
            Ok(status)
        }
        "tuya.qr.start" => {
            let user_code = params
                .get("user_code")
                .and_then(Value::as_str)
                .unwrap_or("");
            start_qr_login(&client, user_code).await
        }
        "tuya.qr.poll" => {
            let token = params.get("token").and_then(Value::as_str).unwrap_or("");
            let user_code = params
                .get("user_code")
                .and_then(Value::as_str)
                .unwrap_or("");
            match poll_qr_login(&client, token, user_code).await? {
                Some(new_session) => {
                    if let Err(e) = save_session(&new_session) {
                        eprintln!("tuya plugin: failed to persist session: {e}");
                    }
                    let status = new_session.public_status();
                    if let Ok(mut guard) = state.lock() {
                        guard.session = new_session;
                    }
                    Ok(status)
                }
                None => Ok(json!({ "authorized": false, "pending": true })),
            }
        }
        "smarthome.list_devices" => {
            let session = match get_fresh_session(state, &client).await {
                Ok(s) => s,
                Err(hint) => {
                    return Ok(json!({
                        "provider": "tuya",
                        "authorized": false,
                        "devices": [],
                        "hint": hint,
                    }));
                }
            };
            let (devices, homes_count) = fetch_devices(&client, &session).await?;
            let hint = if devices.is_empty() {
                format!("Домов найдено: {homes_count}, устройств в аккаунте нет")
            } else {
                format!(
                    "Загружено устройств: {} (домов: {homes_count})",
                    devices.len()
                )
            };
            Ok(json!({
                "provider": "tuya",
                "authorized": true,
                "homes_count": homes_count,
                "devices": devices,
                "hint": hint,
            }))
        }
        "smarthome.get_state" => {
            let device_id = params.get("id").and_then(Value::as_str).unwrap_or("");
            if device_id.is_empty() {
                return Err("Не передан id устройства".to_string());
            }
            let session = get_fresh_session(state, &client).await?;
            let status = fetch_device_status(&client, &session, device_id).await?;
            Ok(json!({
                "provider": "tuya",
                "id": device_id,
                "status": status,
            }))
        }
        "smarthome.set_power" => {
            let device_id = params.get("id").and_then(Value::as_str).unwrap_or("");
            let on = params.get("on").and_then(Value::as_bool).unwrap_or(false);
            let code = params
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or("switch_led");
            let session = get_fresh_session(state, &client).await?;
            let ok = send_device_commands(
                &client,
                &session,
                device_id,
                vec![json!({ "code": code, "value": on })],
            )
            .await?;
            Ok(json!({ "provider": "tuya", "id": device_id, "on": on, "ok": ok }))
        }
        "smarthome.set_brightness" => {
            let device_id = params.get("id").and_then(Value::as_str).unwrap_or("");
            let brightness = params
                .get("brightness")
                .and_then(Value::as_u64)
                .unwrap_or(100)
                .clamp(1, 100);
            let scaled = (brightness * 10).clamp(10, 1000);
            let session = get_fresh_session(state, &client).await?;
            let ok = send_device_commands(
                &client,
                &session,
                device_id,
                vec![json!({ "code": "bright_value_v2", "value": scaled })],
            )
            .await?;
            Ok(json!({ "provider": "tuya", "id": device_id, "brightness": brightness, "ok": ok }))
        }
        "smarthome.set_color" => {
            let device_id = params.get("id").and_then(Value::as_str).unwrap_or("");
            let h = params
                .get("h")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                .min(360);
            let s = params
                .get("s")
                .and_then(Value::as_u64)
                .unwrap_or(1000)
                .min(1000);
            let v = params
                .get("v")
                .and_then(Value::as_u64)
                .unwrap_or(1000)
                .min(1000);
            let session = get_fresh_session(state, &client).await?;
            let ok = send_device_commands(
                &client,
                &session,
                device_id,
                vec![
                    json!({ "code": "work_mode", "value": "colour" }),
                    json!({ "code": "colour_data_v2", "value": { "h": h, "s": s, "v": v } }),
                ],
            )
            .await?;
            Ok(json!({ "provider": "tuya", "id": device_id, "ok": ok }))
        }
        "smarthome.list_scenes" => Ok(json!({ "provider": "tuya", "scenes": [] })),
        "smarthome.activate_scene" => Err("Tuya plugin: сценарий не найден".to_string()),
        "shutdown" => Ok(json!({ "ok": true })),
        other => Err(format!("Unsupported RPC method: {other}")),
    }
}

#[tokio::main]
async fn main() {
    let state = Mutex::new(PluginState::new());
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
                eprintln!("tuya plugin: invalid request: {e}");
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
