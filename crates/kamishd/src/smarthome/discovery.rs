use crate::events::EventBus;
use crate::smarthome::proto::{decode_udp_discovery, TuyaVersion};
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::net::UdpSocket;
use tokio::sync::RwLock;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

#[derive(Debug, Clone, Serialize)]
pub struct DiscoveredTuyaDevice {
    pub gw_id: String,
    pub ip: String,
    pub version: TuyaVersion,
    pub product_key: Option<String>,
    pub is_gateway: bool,
    pub last_seen: String,
}

pub fn mask_id(id: &str) -> String {
    if id.len() <= 8 {
        "***".to_string()
    } else {
        format!("{}...{}", &id[..4], &id[id.len() - 4..])
    }
}

pub fn spawn_udp_discovery(
    discovered: Arc<RwLock<HashMap<String, DiscoveredTuyaDevice>>>,
    events: EventBus,
    cancel: CancellationToken,
) {
    for port in [6666u16, 6667u16] {
        let disc = discovered.clone();
        let ev = events.clone();
        let tok = cancel.clone();
        tokio::spawn(async move {
            let Ok(sock) = UdpSocket::bind(("0.0.0.0", port)).await else {
                warn!("Не удалось привязать UDP-порт {port} для обнаружения Tuya");
                return;
            };
            info!("Tuya UDP discovery listening on 0.0.0.0:{port}");
            let mut buf = [0u8; 4096];

            loop {
                tokio::select! {
                    _ = tok.cancelled() => {
                        debug!("Tuya UDP discovery :{port} stopped");
                        break;
                    }
                    res = sock.recv_from(&mut buf) => {
                        let Ok((len, addr)) = res else { continue; };
                        let Ok(val) = decode_udp_discovery(&buf[..len]) else { continue; };
                        let Some(gw_id) = val.get("gwId").and_then(|v| v.as_str()).map(ToString::to_string) else {
                            continue;
                        };
                        let version = val
                            .get("version")
                            .and_then(|v| v.as_str())
                            .and_then(TuyaVersion::from_str_lossy)
                            .unwrap_or(TuyaVersion::V33);
                        let ip = val
                            .get("ip")
                            .and_then(|v| v.as_str())
                            .unwrap_or(&addr.ip().to_string())
                            .to_string();
                        let product_key = val
                            .get("productKey")
                            .and_then(|v| v.as_str())
                            .map(ToString::to_string);
                        let is_gateway = val.get("lan_cap").is_some() || val.get("lan_ablilty").is_some();

                        let entry = DiscoveredTuyaDevice {
                            gw_id: gw_id.clone(),
                            ip: ip.clone(),
                            version,
                            product_key: product_key.clone(),
                            is_gateway,
                            last_seen: chrono::Utc::now().to_rfc3339(),
                        };

                        let is_new = {
                            let mut map = disc.write().await;
                            let prev = map.insert(gw_id.clone(), entry.clone());
                            prev.as_ref().map(|p| p.ip != ip || p.version != version).unwrap_or(true)
                        };

                        if is_new {
                            info!(
                                "Tuya device discovered: {} at {} (v{}, gw={})",
                                mask_id(&gw_id),
                                ip,
                                version.as_str(),
                                is_gateway
                            );
                            ev.emit(
                                "smarthome_discovered",
                                json!({
                                    "gw_id": gw_id,
                                    "ip": ip,
                                    "version": version.as_str(),
                                    "product_key": product_key,
                                    "is_gateway": is_gateway
                                }),
                            );
                        }
                    }
                }
            }
        });
    }
}
