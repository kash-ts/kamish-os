use crate::error::{AppError, AppResult};
use hmac::{Hmac, Mac};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fmt::Write;
use std::time::Duration;
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TuyaCloudConfig {
    pub client_id: String,
    pub secret: String,
    #[serde(default = "default_region")]
    pub region: String,
}

fn default_region() -> String {
    "eu".to_string()
}

#[derive(Debug, Clone, Serialize)]
pub struct TuyaCloudStatus {
    pub configured: bool,
    pub region: String,
    pub client_id_masked: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudSubdeviceSchema {
    pub cloud_id: String,
    pub cid: String,
    pub name: String,
    pub category: String,
    pub power_dp: String,
    pub dp_schema_json: Value,
}

#[derive(Debug, Clone)]
pub struct CloudWifiDeviceInfo {
    pub gw_id: String,
    pub name: String,
    pub category: String,
    pub local_key: Option<String>,
    pub power_dp: String,
    pub dp_schema_json: Value,
}

pub fn base_url_for_region(region: &str) -> &'static str {
    match region.trim().to_lowercase().as_str() {
        "us" => "https://openapi.tuyaus.com",
        "cn" => "https://openapi.tuyacn.com",
        "in" => "https://openapi.tuyain.com",
        _ => "https://openapi.tuyaeu.com",
    }
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn hex_upper(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02X}");
    }
    s
}

/// Compute Tuya OpenAPI v2.0 HMAC-SHA256 signature.
#[allow(clippy::too_many_arguments)]
pub fn sign_tuya_request(
    client_id: &str,
    secret: &str,
    access_token: Option<&str>,
    method: &str,
    path_and_query: &str,
    body: &str,
    t_ms: &str,
    nonce: &str,
) -> String {
    let body_hash = hex_lower(&Sha256::digest(body.as_bytes()));
    let string_to_sign = format!("{method}\n{body_hash}\n\n{path_and_query}");
    let payload = match access_token {
        Some(tok) => format!("{client_id}{tok}{t_ms}{nonce}{string_to_sign}"),
        None => format!("{client_id}{t_ms}{nonce}{string_to_sign}"),
    };
    let mut mac =
        <HmacSha256 as Mac>::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key");
    mac.update(payload.as_bytes());
    hex_upper(&mac.finalize().into_bytes())
}

pub struct TuyaCloudClient {
    http: Client,
    cfg: TuyaCloudConfig,
}

impl TuyaCloudClient {
    pub fn new(cfg: TuyaCloudConfig) -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(12))
            .build()
            .unwrap_or_else(|_| Client::new());
        Self { http, cfg }
    }

    async fn get_signed(
        &self,
        path_and_query: &str,
        access_token: Option<&str>,
    ) -> AppResult<Value> {
        let t_ms = chrono::Utc::now().timestamp_millis().to_string();
        let nonce = Uuid::new_v4().to_string().replace('-', "");
        let sign = sign_tuya_request(
            &self.cfg.client_id,
            &self.cfg.secret,
            access_token,
            "GET",
            path_and_query,
            "",
            &t_ms,
            &nonce,
        );
        let url = format!(
            "{}{}",
            base_url_for_region(&self.cfg.region),
            path_and_query
        );
        let mut req = self
            .http
            .get(&url)
            .header("client_id", &self.cfg.client_id)
            .header("t", &t_ms)
            .header("sign", &sign)
            .header("sign_method", "HMAC-SHA256")
            .header("nonce", &nonce);
        if let Some(tok) = access_token {
            req = req.header("access_token", tok);
        }

        let resp = req
            .send()
            .await
            .map_err(|e| AppError::Unavailable(format!("Tuya Cloud недоступен: {e}")))?;
        let val: Value = resp
            .json()
            .await
            .map_err(|e| AppError::Unavailable(format!("Некорректный JSON от Tuya Cloud: {e}")))?;

        if val.get("success").and_then(|v| v.as_bool()) != Some(true) {
            let msg = val
                .get("msg")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown error");
            return Err(AppError::Unavailable(format!("Tuya Cloud API: {msg}")));
        }
        Ok(val)
    }

    async fn fetch_token(&self) -> AppResult<String> {
        let val = self.get_signed("/v1.0/token?grant_type=1", None).await?;
        val.pointer("/result/access_token")
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .ok_or_else(|| AppError::Unavailable("Tuya Cloud не вернул access_token".into()))
    }

    /// Fetch all sub-devices of `gw_id` and their DP specifications from Tuya Cloud.
    pub async fn fetch_subdevices_with_schemas(
        &self,
        gw_id: &str,
    ) -> AppResult<Vec<CloudSubdeviceSchema>> {
        let token = self.fetch_token().await?;
        let path = format!("/v1.0/devices/{gw_id}/sub-devices");
        let list_val = self.get_signed(&path, Some(&token)).await?;

        let items = list_val
            .get("result")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let cloud_id = item
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let cid = item
                .get("node_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if cloud_id.is_empty() || cid.is_empty() {
                continue;
            }
            let name = item
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("Zigbee устройство")
                .to_string();
            let category = item
                .get("category")
                .and_then(|v| v.as_str())
                .unwrap_or("switch")
                .to_string();

            let spec_path = format!("/v1.0/iot-03/devices/{cloud_id}/specification");
            let spec = self
                .get_signed(&spec_path, Some(&token))
                .await
                .ok()
                .and_then(|v| v.get("result").cloned())
                .unwrap_or_else(|| json!({}));

            let power_dp = infer_power_dp(&spec);
            out.push(CloudSubdeviceSchema {
                cloud_id,
                cid,
                name,
                category,
                power_dp,
                dp_schema_json: spec,
            });
        }
        Ok(out)
    }

    /// Fetch info, local_key (if returned), and DP specification for a direct Wi-Fi device.
    pub async fn fetch_wifi_device_info(&self, dev_id: &str) -> AppResult<CloudWifiDeviceInfo> {
        let token = self.fetch_token().await?;
        let info_path = format!("/v1.0/devices/{dev_id}");
        let info_val = self.get_signed(&info_path, Some(&token)).await?;
        let res = info_val.get("result").cloned().unwrap_or_else(|| json!({}));

        let name = res
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("Wi-Fi устройство")
            .to_string();
        let category = res
            .get("category")
            .and_then(|v| v.as_str())
            .unwrap_or("dj")
            .to_string();
        let local_key = res
            .get("local_key")
            .and_then(|v| v.as_str())
            .filter(|s| s.len() == 16)
            .map(ToString::to_string);

        let spec_path = format!("/v1.0/iot-03/devices/{dev_id}/specification");
        let spec = self
            .get_signed(&spec_path, Some(&token))
            .await
            .ok()
            .and_then(|v| v.get("result").cloned())
            .unwrap_or_else(|| json!({}));

        let power_dp = infer_power_dp(&spec);
        Ok(CloudWifiDeviceInfo {
            gw_id: dev_id.to_string(),
            name,
            category,
            local_key,
            power_dp,
            dp_schema_json: spec,
        })
    }
}

fn infer_power_dp(spec: &Value) -> String {
    for section in ["functions", "status"] {
        if let Some(arr) = spec.get(section).and_then(|v| v.as_array()) {
            for item in arr {
                let code = item.get("code").and_then(|v| v.as_str()).unwrap_or("");
                if code == "switch_led" {
                    return item
                        .get("dp_id")
                        .and_then(|v| v.as_u64())
                        .map(|id| id.to_string())
                        .unwrap_or_else(|| "20".to_string());
                }
                if code == "switch_1" || code == "switch" {
                    return item
                        .get("dp_id")
                        .and_then(|v| v.as_u64())
                        .map(|id| id.to_string())
                        .unwrap_or_else(|| "1".to_string());
                }
            }
        }
    }
    "1".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tuya_v2_signature_is_deterministic_uppercase_hex() {
        let s1 = sign_tuya_request(
            "client123",
            "secret456",
            None,
            "GET",
            "/v1.0/token?grant_type=1",
            "",
            "1700000000000",
            "nonce1",
        );
        let s2 = sign_tuya_request(
            "client123",
            "secret456",
            None,
            "GET",
            "/v1.0/token?grant_type=1",
            "",
            "1700000000000",
            "nonce1",
        );
        assert_eq!(s1, s2);
        assert_eq!(s1.len(), 64);
        assert!(s1
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_lowercase()));
    }

    #[test]
    fn infer_power_dp_extracts_switch_dp_id() {
        let spec = json!({
            "functions": [
                { "code": "switch_led", "dp_id": 20, "type": "Boolean" }
            ]
        });
        assert_eq!(infer_power_dp(&spec), "20");
    }
}
