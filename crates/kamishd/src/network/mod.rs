use crate::error::{AppError, AppResult};
use crate::events::EventBus;
use serde::Serialize;
use serde_json::json;
use tokio::process::Command;
use tracing::info;

#[derive(Debug, Clone, Serialize)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal: u8,
    pub security: String,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct NetworkStatus {
    pub available: bool,
    pub connected: bool,
    pub ssid: Option<String>,
    pub ip_address: Option<String>,
    pub ap_active: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct BluetoothDevice {
    pub mac: String,
    pub name: String,
    pub paired: bool,
    pub connected: bool,
    #[serde(default)]
    pub audio_source: bool,
    #[serde(default)]
    pub audio_sink: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct BluetoothStatus {
    pub available: bool,
    pub powered: bool,
    pub discoverable: bool,
    #[serde(default)]
    pub a2dp_sink_ready: bool,
    #[serde(default)]
    pub avrcp_ready: bool,
    #[serde(default)]
    pub hfp_disabled: bool,
    #[serde(default)]
    pub device_class: Option<String>,
    pub devices: Vec<BluetoothDevice>,
}

struct ParsedBtShow {
    powered: bool,
    discoverable: bool,
    a2dp_sink_ready: bool,
    avrcp_ready: bool,
    hfp_disabled: bool,
    device_class: Option<String>,
}

fn parse_bt_show(show: &str) -> ParsedBtShow {
    let lower = show.to_ascii_lowercase();
    let powered = show.contains("Powered: yes");
    let discoverable = show.contains("Discoverable: yes");
    let a2dp_sink_ready = lower.contains("0000110b") || lower.contains("audio sink");
    let avrcp_ready = lower.contains("0000110c")
        || lower.contains("a/v remote control target")
        || lower.contains("0000110e");
    let has_hfp_or_hsp = lower.contains("0000111e")
        || lower.contains("0000111f")
        || lower.contains("00001108")
        || lower.contains("00001112")
        || lower.contains("handsfree")
        || lower.contains("headset");
    let device_class = show.lines().find_map(|line| {
        let trimmed = line.trim();
        trimmed
            .strip_prefix("Class:")
            .map(|rest| rest.trim().to_string())
            .filter(|v| !v.is_empty())
    });
    ParsedBtShow {
        powered,
        discoverable,
        a2dp_sink_ready,
        avrcp_ready,
        hfp_disabled: !has_hfp_or_hsp,
        device_class,
    }
}

fn parse_bt_device_info(mac: String, name: String, info: &str) -> BluetoothDevice {
    let lower = info.to_ascii_lowercase();
    BluetoothDevice {
        mac,
        name,
        paired: info.contains("Paired: yes"),
        connected: info.contains("Connected: yes"),
        audio_source: lower.contains("0000110a") || lower.contains("audio source"),
        audio_sink: lower.contains("0000110b") || lower.contains("audio sink"),
    }
}

pub struct NetworkManager {
    events: EventBus,
}

fn split_nmcli_terse(line: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                cur.push(next);
            }
        } else if c == ':' {
            parts.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    parts.push(cur);
    parts
}

fn validate_mac(mac: &str) -> AppResult<()> {
    let m = mac.trim();
    let bytes: Vec<&str> = m.split(':').collect();
    if bytes.len() != 6
        || !bytes
            .iter()
            .all(|b| b.len() == 2 && b.chars().all(|c| c.is_ascii_hexdigit()))
    {
        return Err(AppError::BadRequest(
            "Некорректный MAC-адрес устройства".into(),
        ));
    }
    Ok(())
}

impl NetworkManager {
    pub fn new(events: EventBus) -> Self {
        Self { events }
    }

    pub async fn wifi_status(&self) -> NetworkStatus {
        let Ok(out) = Command::new("nmcli")
            .args(["-t", "-f", "TYPE,STATE,CONNECTION", "device"])
            .output()
            .await
        else {
            return NetworkStatus {
                available: false,
                connected: false,
                ssid: None,
                ip_address: None,
                ap_active: false,
            };
        };

        if !out.status.success() {
            return NetworkStatus {
                available: false,
                connected: false,
                ssid: None,
                ip_address: None,
                ap_active: false,
            };
        }

        let text = String::from_utf8_lossy(&out.stdout);
        let mut connected = false;
        let mut ssid = None;
        let mut ap_active = false;

        for line in text.lines() {
            let parts = split_nmcli_terse(line);
            if parts.len() >= 3 && parts[0] == "wifi" && parts[1] == "connected" {
                connected = true;
                let conn = parts[2].trim();
                if conn == "Kamish-Setup" {
                    ap_active = true;
                } else if !conn.is_empty() {
                    ssid = Some(conn.to_string());
                }
            }
        }

        let ip_address = get_wlan_ip().await;

        NetworkStatus {
            available: true,
            connected,
            ssid,
            ip_address,
            ap_active,
        }
    }

    pub async fn wifi_scan(&self) -> AppResult<Vec<WifiNetwork>> {
        let out = Command::new("nmcli")
            .args([
                "-t",
                "-f",
                "ACTIVE,SSID,SIGNAL,SECURITY",
                "dev",
                "wifi",
                "list",
                "--rescan",
                "yes",
            ])
            .output()
            .await
            .map_err(|e| AppError::Unavailable(format!("nmcli недоступен: {e}")))?;

        if !out.status.success() {
            return Err(AppError::Internal(
                String::from_utf8_lossy(&out.stderr).trim().to_string(),
            ));
        }

        let text = String::from_utf8_lossy(&out.stdout);
        let mut list = Vec::new();
        for line in text.lines() {
            let parts = split_nmcli_terse(line);
            if parts.len() < 4 {
                continue;
            }
            let ssid = parts[1].trim().to_string();
            if ssid.is_empty() || list.iter().any(|n: &WifiNetwork| n.ssid == ssid) {
                continue;
            }
            list.push(WifiNetwork {
                active: parts[0] == "yes",
                ssid,
                signal: parts[2].trim().parse().unwrap_or(0),
                security: parts[3].trim().to_string(),
            });
        }
        list.sort_by_key(|a| std::cmp::Reverse(a.signal));
        Ok(list)
    }

    pub async fn wifi_connect(&self, ssid: &str, password: Option<&str>) -> AppResult<()> {
        let ssid = ssid.trim();
        if ssid.is_empty() {
            return Err(AppError::BadRequest("SSID не может быть пустым".into()));
        }

        let mut cmd = Command::new("nmcli");
        cmd.args(["dev", "wifi", "connect", ssid]);
        if let Some(pwd) = password.filter(|p| !p.is_empty()) {
            cmd.args(["password", pwd]);
        }

        let out = cmd
            .output()
            .await
            .map_err(|e| AppError::Unavailable(format!("nmcli недоступен: {e}")))?;

        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(AppError::BadRequest(format!(
                "Не удалось подключиться к {ssid}: {err}"
            )));
        }

        info!("Connected to Wi-Fi SSID '{ssid}'");
        self.events.emit(
            "network_changed",
            json!({ "ssid": ssid, "connected": true }),
        );
        Ok(())
    }

    pub async fn bluetooth_status(&self) -> BluetoothStatus {
        let Ok(out) = Command::new("bluetoothctl").arg("show").output().await else {
            return BluetoothStatus {
                available: false,
                powered: false,
                discoverable: false,
                a2dp_sink_ready: false,
                avrcp_ready: false,
                hfp_disabled: true,
                device_class: None,
                devices: Vec::new(),
            };
        };
        if !out.status.success() {
            return BluetoothStatus {
                available: false,
                powered: false,
                discoverable: false,
                a2dp_sink_ready: false,
                avrcp_ready: false,
                hfp_disabled: true,
                device_class: None,
                devices: Vec::new(),
            };
        }

        let show = String::from_utf8_lossy(&out.stdout);
        let parsed = parse_bt_show(&show);

        let mut devices = Vec::new();
        if let Ok(devs_out) = Command::new("bluetoothctl")
            .args(["devices"])
            .output()
            .await
        {
            let text = String::from_utf8_lossy(&devs_out.stdout);
            for line in text.lines() {
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.len() >= 3 && parts[0] == "Device" {
                    let mac = parts[1].to_string();
                    let name = parts[2..].join(" ");
                    let info = Command::new("bluetoothctl")
                        .args(["info", &mac])
                        .output()
                        .await
                        .ok()
                        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
                        .unwrap_or_default();
                    devices.push(parse_bt_device_info(mac, name, &info));
                }
            }
        }

        BluetoothStatus {
            available: true,
            powered: parsed.powered,
            discoverable: parsed.discoverable,
            a2dp_sink_ready: parsed.a2dp_sink_ready,
            avrcp_ready: parsed.avrcp_ready,
            hfp_disabled: parsed.hfp_disabled,
            device_class: parsed.device_class,
            devices,
        }
    }

    pub async fn bluetooth_device_info(&self, mac: &str) -> Option<BluetoothDevice> {
        validate_mac(mac).ok()?;
        let out = Command::new("bluetoothctl")
            .args(["info", mac])
            .output()
            .await
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let info = String::from_utf8_lossy(&out.stdout);
        let name = info
            .lines()
            .find_map(|l| l.trim().strip_prefix("Name:").map(|s| s.trim().to_string()))
            .unwrap_or_else(|| mac.to_string());
        Some(parse_bt_device_info(mac.to_string(), name, &info))
    }

    pub async fn bluetooth_power(&self, on: bool) -> AppResult<()> {
        let arg = if on { "on" } else { "off" };
        let out = Command::new("bluetoothctl")
            .args(["power", arg])
            .output()
            .await
            .map_err(|e| AppError::Unavailable(format!("bluetoothctl недоступен: {e}")))?;
        if !out.status.success() {
            return Err(AppError::Internal("Ошибка переключения Bluetooth".into()));
        }
        Ok(())
    }

    pub async fn bluetooth_discoverable(&self, on: bool) -> AppResult<()> {
        let arg = if on { "on" } else { "off" };
        if on {
            let _ = Command::new("bluetoothctl")
                .args(["power", "on"])
                .output()
                .await;
        }
        let _ = Command::new("bluetoothctl")
            .args(["pairable", arg])
            .output()
            .await;
        let out = Command::new("bluetoothctl")
            .args(["discoverable", arg])
            .output()
            .await
            .map_err(|e| AppError::Unavailable(format!("bluetoothctl недоступен: {e}")))?;
        if !out.status.success() {
            return Err(AppError::Internal(
                "Ошибка режима обнаружения Bluetooth".into(),
            ));
        }
        Ok(())
    }

    pub async fn bluetooth_connect(&self, mac: &str) -> AppResult<()> {
        validate_mac(mac)?;
        let _ = Command::new("bluetoothctl")
            .args(["trust", mac])
            .output()
            .await;
        let out = Command::new("bluetoothctl")
            .args(["connect", mac])
            .output()
            .await
            .map_err(|e| AppError::Unavailable(format!("bluetoothctl недоступен: {e}")))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stdout).trim().to_string();
            return Err(AppError::BadRequest(format!(
                "Не удалось подключить {mac}: {err}"
            )));
        }
        Ok(())
    }

    pub async fn bluetooth_disconnect(&self, mac: &str) -> AppResult<()> {
        validate_mac(mac)?;
        let out = Command::new("bluetoothctl")
            .args(["disconnect", mac])
            .output()
            .await
            .map_err(|e| AppError::Unavailable(format!("bluetoothctl недоступен: {e}")))?;
        if !out.status.success() {
            return Err(AppError::BadRequest(
                "Не удалось отключить устройство".into(),
            ));
        }
        Ok(())
    }
}

async fn get_wlan_ip() -> Option<String> {
    let out = Command::new("ip")
        .args(["-4", "-o", "addr", "show", "wlan0"])
        .output()
        .await
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    for tok in text.split_whitespace() {
        if tok.contains('.') && tok.contains('/') {
            return tok.split('/').next().map(|s| s.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a2dp_sink_without_hfp() {
        let show = "\
Controller AA:BB:CC:DD:EE:FF (public)
\tName: Kamish
\tClass: 0x00200414
\tPowered: yes
\tDiscoverable: yes
\tUUID: Audio Sink                (0000110b-0000-1000-8000-00805f9b34fb)
\tUUID: A/V Remote Control Target (0000110c-0000-1000-8000-00805f9b34fb)
";
        let parsed = parse_bt_show(show);
        assert!(parsed.powered);
        assert!(parsed.discoverable);
        assert!(parsed.a2dp_sink_ready);
        assert!(parsed.avrcp_ready);
        assert!(parsed.hfp_disabled);
        assert_eq!(parsed.device_class.as_deref(), Some("0x00200414"));
    }

    #[test]
    fn detects_hfp_when_present() {
        let show = "\
\tPowered: yes
\tUUID: Audio Sink                (0000110b-0000-1000-8000-00805f9b34fb)
\tUUID: Handsfree                 (0000111e-0000-1000-8000-00805f9b34fb)
";
        let parsed = parse_bt_show(show);
        assert!(parsed.a2dp_sink_ready);
        assert!(!parsed.hfp_disabled);
    }

    #[test]
    fn detects_phone_as_audio_source() {
        let info = "\
Device 11:22:33:44:55:66
\tName: My Phone
\tPaired: yes
\tConnected: yes
\tUUID: Audio Source              (0000110a-0000-1000-8000-00805f9b34fb)
";
        let dev = parse_bt_device_info("11:22:33:44:55:66".into(), "My Phone".into(), info);
        assert!(dev.paired);
        assert!(dev.connected);
        assert!(dev.audio_source);
        assert!(!dev.audio_sink);
    }
}
