pub mod client;
pub mod cloud;
pub mod discovery;
pub mod proto;
pub mod semantic;

use crate::db::{get_kv, set_kv};
use crate::error::{AppError, AppResult};
use crate::events::EventBus;
use client::{
    cache_key, spawn_gateway_worker, DpsCache, GatewayCommand, GatewayConfig, GatewayHandle,
};
use cloud::{TuyaCloudClient, TuyaCloudConfig, TuyaCloudStatus};
use discovery::{mask_id, spawn_udp_discovery, DiscoveredTuyaDevice};
use proto::{parse_key_16, TuyaVersion};
use semantic::{
    build_brightness_dps, build_color_dps, device_type_label, extract_semantic_state,
    infer_capabilities, validate_russian_name, DeviceCapabilities, SemanticDeviceState,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, Mutex, RwLock};
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};
use uuid::Uuid;

const KV_TUYA_CLOUD_CFG: &str = "smarthome:tuya_cloud_config";
const KV_TUYA_SCHEMA_CACHE_PREFIX: &str = "smarthome:cloud_schema_cache:";

pub fn fallback_dp_schema_for_category(category: &str, power_dp: &str) -> Value {
    let p_dp = if power_dp.trim().is_empty() {
        "1"
    } else {
        power_dp.trim()
    };
    match category.trim().to_lowercase().as_str() {
        "dj" | "light" | "dd" | "fwd" | "xdd" => json!({
            p_dp: { "code": "switch_led", "type": "Boolean", "mode": "rw" },
            "21": { "code": "work_mode", "type": "Enum", "mode": "rw", "range": ["white", "colour", "scene"] },
            "22": { "code": "bright_value_v2", "type": "Integer", "mode": "rw", "min": 10, "max": 1000, "scale": 0, "unit": "" },
            "23": { "code": "temp_value_v2", "type": "Integer", "mode": "rw", "min": 0, "max": 1000, "scale": 0, "unit": "" }
        }),
        "cz" | "pc" | "znrb" => json!({
            p_dp: { "code": "switch_1", "type": "Boolean", "mode": "rw" },
            "19": { "code": "cur_power", "type": "Integer", "mode": "ro", "min": 0, "max": 50000, "scale": 1, "unit": "Вт" },
            "20": { "code": "cur_voltage", "type": "Integer", "mode": "ro", "min": 0, "max": 5000, "scale": 1, "unit": "В" }
        }),
        "kg" | "tdq" => json!({
            p_dp: { "code": "switch_1", "type": "Boolean", "mode": "rw" }
        }),
        "wsdcg" => json!({
            "1": { "code": "va_temperature", "type": "Integer", "mode": "ro", "min": -400, "max": 850, "scale": 1, "unit": "°C" },
            "2": { "code": "va_humidity", "type": "Integer", "mode": "ro", "min": 0, "max": 100, "scale": 0, "unit": "%" },
            "4": { "code": "battery_percentage", "type": "Integer", "mode": "ro", "min": 0, "max": 100, "scale": 0, "unit": "%" }
        }),
        "mcs" => json!({
            "1": { "code": "doorcontact_state", "type": "Boolean", "mode": "ro" },
            "2": { "code": "battery_percentage", "type": "Integer", "mode": "ro", "min": 0, "max": 100, "scale": 0, "unit": "%" }
        }),
        "pir" => json!({
            "1": { "code": "pir", "type": "Enum", "mode": "ro", "range": ["pir", "none"] },
            "4": { "code": "battery_percentage", "type": "Integer", "mode": "ro", "min": 0, "max": 100, "scale": 0, "unit": "%" }
        }),
        "cl" => json!({
            "1": { "code": "control", "type": "Enum", "mode": "rw", "range": ["open", "stop", "close"] },
            "2": { "code": "percent_control", "type": "Integer", "mode": "rw", "min": 0, "max": 100, "scale": 0, "unit": "%" }
        }),
        _ => json!({}),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct GatewayView {
    pub gw_id: String,
    pub name: String,
    pub ip: String,
    pub version: String,
    pub is_gateway: bool,
    pub enabled: bool,
    pub connected: bool,
    pub key_configured: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SmartDeviceView {
    pub id: String,
    pub gw_id: String,
    pub cid: Option<String>,
    pub name: String,
    pub room: String,
    pub aliases: Vec<String>,
    pub category: String,
    pub type_label: String,
    pub power_dp: String,
    pub configured: bool,
    pub capabilities: DeviceCapabilities,
    pub state: SemanticDeviceState,
    pub dp_schema: Value,
    pub dps: Value,
    pub online: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SmartRoom {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct UpsertRoomRequest {
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SceneAction {
    pub device_id: String,
    #[serde(default)]
    pub power: Option<bool>,
    #[serde(default)]
    pub brightness_pct: Option<u8>,
    #[serde(default)]
    pub color: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SmartScene {
    pub id: String,
    pub name: String,
    pub aliases: Vec<String>,
    pub actions: Vec<SceneAction>,
}

#[derive(Debug, Deserialize)]
pub struct UpsertSceneRequest {
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub actions: Vec<SceneAction>,
}

#[derive(Debug, Deserialize)]
pub struct UpsertGatewayRequest {
    pub gw_id: String,
    pub name: String,
    pub ip: String,
    pub version: String,
    #[serde(default)]
    pub local_key: String,
    #[serde(default = "default_true")]
    pub is_gateway: bool,
}

#[derive(Debug, Deserialize)]
pub struct UpsertDeviceRequest {
    pub id: Option<String>,
    pub gw_id: String,
    pub cid: Option<String>,
    pub name: String,
    #[serde(default)]
    pub room: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default = "default_category")]
    pub category: String,
    #[serde(default = "default_power_dp")]
    pub power_dp: String,
    #[serde(default = "default_true")]
    pub configured: bool,
}

fn default_true() -> bool {
    true
}
fn default_category() -> String {
    "switch".to_string()
}
fn default_power_dp() -> String {
    "1".to_string()
}

pub struct SmartHomeManager {
    db: SqlitePool,
    events: EventBus,
    discovered: Arc<RwLock<HashMap<String, DiscoveredTuyaDevice>>>,
    dps_cache: DpsCache,
    workers: Arc<RwLock<HashMap<String, GatewayHandle>>>,
    subdev_tx: mpsc::Sender<(String, String)>,
    subdev_rx: Mutex<Option<mpsc::Receiver<(String, String)>>>,
    seen_cids: Arc<Mutex<HashSet<(String, String)>>>,
    pairing_until: Arc<Mutex<Option<Instant>>>,
    cancel: CancellationToken,
}

impl SmartHomeManager {
    pub fn new(db: SqlitePool, events: EventBus, cancel: CancellationToken) -> Self {
        let (subdev_tx, subdev_rx) = mpsc::channel(64);
        Self {
            db,
            events,
            discovered: Arc::new(RwLock::new(HashMap::new())),
            dps_cache: Arc::new(RwLock::new(HashMap::new())),
            workers: Arc::new(RwLock::new(HashMap::new())),
            subdev_tx,
            subdev_rx: Mutex::new(Some(subdev_rx)),
            seen_cids: Arc::new(Mutex::new(HashSet::new())),
            pairing_until: Arc::new(Mutex::new(None)),
            cancel,
        }
    }

    pub async fn start(&self) {
        if !cfg!(test) {
            spawn_udp_discovery(
                self.discovered.clone(),
                self.events.clone(),
                self.cancel.clone(),
            );
        }
        self.spawn_subdevice_listener().await;
        self.reload_workers().await;
    }

    pub async fn set_pairing_mode(&self, active: bool) {
        let mut guard = self.pairing_until.lock().await;
        *guard = if active {
            Some(Instant::now() + Duration::from_secs(180))
        } else {
            None
        };
        self.events
            .emit("smarthome_pairing_mode", json!({ "active": active }));
    }

    pub async fn is_pairing_active(&self) -> bool {
        let guard = self.pairing_until.lock().await;
        guard.map(|t| Instant::now() < t).unwrap_or(false)
    }

    async fn spawn_subdevice_listener(&self) {
        let Some(mut rx) = self.subdev_rx.lock().await.take() else {
            return;
        };
        let db = self.db.clone();
        let events = self.events.clone();
        let workers = self.workers.clone();
        let seen_cids = self.seen_cids.clone();
        let pairing_until = self.pairing_until.clone();
        let tok = self.cancel.clone();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = tok.cancelled() => break,
                    item = rx.recv() => {
                        let Some((gw_id, cid)) = item else { break; };
                        let key = (gw_id.clone(), cid.clone());
                        {
                            let mut seen = seen_cids.lock().await;
                            if seen.contains(&key) {
                                continue;
                            }
                            seen.insert(key);
                        }

                        if let Some(h) = workers.read().await.get(&gw_id).cloned() {
                            let _ = h.tx.try_send(GatewayCommand::QueryDps { cid: Some(cid.clone()) });
                        }

                        let exists: Option<i64> = sqlx::query_scalar(
                            "SELECT 1 FROM smarthome_devices WHERE gw_id = ? AND cid = ?",
                        )
                        .bind(&gw_id)
                        .bind(&cid)
                        .fetch_optional(&db)
                        .await
                        .ok()
                        .flatten();

                        if exists.is_some() {
                            continue;
                        }

                        let manual_pairing = pairing_until
                            .lock()
                            .await
                            .map(|t| Instant::now() < t)
                            .unwrap_or(false);

                        info!("New Zigbee subdevice detected on {}: {}", mask_id(&gw_id), mask_id(&cid));

                        let mut name = format!("Zigbee {}", &cid[cid.len().saturating_sub(4)..]);
                        let mut category = "switch".to_string();
                        let mut power_dp = "1".to_string();
                        let mut dp_schema_json = "{}".to_string();

                        if let Some(raw_cfg) = get_kv(&db, KV_TUYA_CLOUD_CFG).await {
                            if let Ok(cfg) = serde_json::from_str::<TuyaCloudConfig>(&raw_cfg) {
                                let client = TuyaCloudClient::new(cfg);
                                match client.fetch_subdevices_with_schemas(&gw_id).await {
                                    Ok(schemas) => {
                                        if let Some(matched) = schemas.into_iter().find(|s| s.cid == cid) {
                                            name = matched.name;
                                            category = matched.category;
                                            power_dp = matched.power_dp;
                                            dp_schema_json = serde_json::to_string(&matched.dp_schema_json)
                                                .unwrap_or_else(|_| "{}".to_string());
                                        }
                                    }
                                    Err(e) => warn!("One-time Tuya Cloud schema sync failed: {e}"),
                                }
                            }
                        }

                        let id = Uuid::new_v4().to_string();
                        let _ = sqlx::query(
                            "INSERT INTO smarthome_devices (id, gw_id, cid, name, room, aliases_json, category, power_dp, dp_schema_json, configured)
                             VALUES (?, ?, ?, ?, '', '[]', ?, ?, ?, 0)",
                        )
                        .bind(&id)
                        .bind(&gw_id)
                        .bind(&cid)
                        .bind(&name)
                        .bind(&category)
                        .bind(&power_dp)
                        .bind(&dp_schema_json)
                        .execute(&db)
                        .await;

                        events.emit(
                            "smarthome_subdevice_added",
                            json!({
                                "id": id,
                                "gw_id": gw_id,
                                "cid": cid,
                                "name": name,
                                "manual_pairing": manual_pairing
                            }),
                        );
                    }
                }
            }
        });
    }

    pub async fn reload_workers(&self) {
        #[derive(sqlx::FromRow)]
        struct GwRow {
            gw_id: String,
            ip: String,
            version: String,
            local_key: String,
            is_gateway: i64,
            enabled: i64,
        }

        let rows = sqlx::query_as::<_, GwRow>(
            "SELECT gw_id, ip, version, local_key, is_gateway, enabled FROM smarthome_gateways",
        )
        .fetch_all(&self.db)
        .await
        .unwrap_or_default();

        let mut workers = self.workers.write().await;
        for (_, h) in workers.drain() {
            h.cancel.cancel();
        }

        for r in rows {
            if r.enabled == 0 {
                continue;
            }
            let Some(version) = TuyaVersion::from_str_lossy(&r.version) else {
                continue;
            };
            let Ok(local_key) = parse_key_16(&r.local_key) else {
                continue;
            };
            let handle = spawn_gateway_worker(
                GatewayConfig {
                    gw_id: r.gw_id.clone(),
                    ip: r.ip,
                    version,
                    local_key,
                    is_gateway: r.is_gateway != 0,
                },
                self.dps_cache.clone(),
                self.events.clone(),
                self.subdev_tx.clone(),
                self.cancel.clone(),
            );
            workers.insert(r.gw_id, handle);
        }
    }

    pub async fn list_discovered(&self) -> Vec<DiscoveredTuyaDevice> {
        let map = self.discovered.read().await;
        map.values().cloned().collect()
    }

    pub async fn list_gateways(&self) -> AppResult<Vec<GatewayView>> {
        #[derive(sqlx::FromRow)]
        struct GwRow {
            gw_id: String,
            name: String,
            ip: String,
            version: String,
            local_key: String,
            is_gateway: i64,
            enabled: i64,
        }

        let rows = sqlx::query_as::<_, GwRow>(
            "SELECT gw_id, name, ip, version, local_key, is_gateway, enabled FROM smarthome_gateways ORDER BY name",
        )
        .fetch_all(&self.db)
        .await?;

        let workers = self.workers.read().await;
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let connected = if let Some(h) = workers.get(&r.gw_id) {
                *h.connected.read().await
            } else {
                false
            };
            out.push(GatewayView {
                gw_id: r.gw_id,
                name: r.name,
                ip: r.ip,
                version: r.version,
                is_gateway: r.is_gateway != 0,
                enabled: r.enabled != 0,
                connected,
                key_configured: !r.local_key.is_empty(),
            });
        }
        Ok(out)
    }

    async fn load_cloud_client(&self) -> Option<TuyaCloudClient> {
        let raw = get_kv(&self.db, KV_TUYA_CLOUD_CFG).await?;
        let cfg = serde_json::from_str::<TuyaCloudConfig>(&raw).ok()?;
        Some(TuyaCloudClient::new(cfg))
    }

    async fn cache_cloud_schemas(&self, gw_id: &str, schemas: &[cloud::CloudSubdeviceSchema]) {
        if let Ok(raw) = serde_json::to_string(schemas) {
            let key = format!("{KV_TUYA_SCHEMA_CACHE_PREFIX}{gw_id}");
            let _ = set_kv(&self.db, &key, &raw).await;
        }
    }

    async fn load_cached_cloud_schema(
        &self,
        gw_id: &str,
        cid: &str,
    ) -> Option<cloud::CloudSubdeviceSchema> {
        let key = format!("{KV_TUYA_SCHEMA_CACHE_PREFIX}{gw_id}");
        let raw = get_kv(&self.db, &key).await?;
        let list = serde_json::from_str::<Vec<cloud::CloudSubdeviceSchema>>(&raw).ok()?;
        list.into_iter().find(|s| s.cid == cid)
    }

    pub async fn upsert_gateway(&self, req: UpsertGatewayRequest) -> AppResult<GatewayView> {
        let gw_id = req.gw_id.trim();
        let mut name = req.name.trim().to_string();
        let ip = req.ip.trim();
        if gw_id.is_empty() || name.is_empty() || ip.is_empty() {
            return Err(AppError::BadRequest("gw_id, name и ip обязательны".into()));
        }
        let version = TuyaVersion::from_str_lossy(&req.version).ok_or_else(|| {
            AppError::BadRequest("Поддерживаются только версии протокола 3.3, 3.4, 3.5".into())
        })?;

        let mut local_key = req.local_key.trim().to_string();
        let mut wifi_cloud_info = None;

        // Always fetch up-to-date info from Tuya Cloud when adding a direct Wi-Fi device (or when key omitted)
        if !req.is_gateway || local_key.is_empty() {
            if let Some(cloud) = self.load_cloud_client().await {
                if let Ok(info) = cloud.fetch_wifi_device_info(gw_id).await {
                    if local_key.is_empty() {
                        if let Some(ref k) = info.local_key {
                            local_key = k.clone();
                        }
                    }
                    if name == gw_id || name.is_empty() {
                        name = info.name.clone();
                    }
                    wifi_cloud_info = Some(info);
                }
            }
        }

        parse_key_16(&local_key).map_err(|_| {
            AppError::BadRequest("local_key должен содержать ровно 16 символов".into())
        })?;

        sqlx::query(
            "INSERT INTO smarthome_gateways (gw_id, name, ip, version, local_key, is_gateway, enabled)
             VALUES (?, ?, ?, ?, ?, ?, 1)
             ON CONFLICT(gw_id) DO UPDATE SET
               name = excluded.name,
               ip = excluded.ip,
               version = excluded.version,
               local_key = excluded.local_key,
               is_gateway = excluded.is_gateway,
               enabled = 1",
        )
        .bind(gw_id)
        .bind(&name)
        .bind(ip)
        .bind(version.as_str())
        .bind(&local_key)
        .bind(if req.is_gateway { 1 } else { 0 })
        .execute(&self.db)
        .await?;

        // For direct Wi-Fi devices (non-gateway), ensure a smarthome_devices row exists
        if !req.is_gateway {
            let existing: Option<String> = sqlx::query_scalar(
                "SELECT id FROM smarthome_devices WHERE gw_id = ? AND cid IS NULL",
            )
            .bind(gw_id)
            .fetch_optional(&self.db)
            .await?;

            if existing.is_none() {
                let (dev_name, cat, power_dp, schema_str) = if let Some(info) = wifi_cloud_info {
                    (
                        info.name,
                        info.category,
                        info.power_dp,
                        serde_json::to_string(&info.dp_schema_json)
                            .unwrap_or_else(|_| "{}".to_string()),
                    )
                } else {
                    (
                        name.clone(),
                        "dj".to_string(),
                        "20".to_string(),
                        "{}".to_string(),
                    )
                };
                let id = Uuid::new_v4().to_string();
                sqlx::query(
                    "INSERT INTO smarthome_devices (id, gw_id, cid, name, room, aliases_json, category, power_dp, dp_schema_json, configured)
                     VALUES (?, ?, NULL, ?, '', '[]', ?, ?, ?, 0)",
                )
                .bind(&id)
                .bind(gw_id)
                .bind(&dev_name)
                .bind(&cat)
                .bind(&power_dp)
                .bind(&schema_str)
                .execute(&self.db)
                .await?;
            }
        }

        info!(
            "SmartHome gateway saved: {} ({}, v{})",
            mask_id(gw_id),
            ip,
            version.as_str()
        );
        self.reload_workers().await;

        Ok(GatewayView {
            gw_id: gw_id.to_string(),
            name,
            ip: ip.to_string(),
            version: version.as_str().to_string(),
            is_gateway: req.is_gateway,
            enabled: true,
            connected: false,
            key_configured: true,
        })
    }

    pub async fn delete_gateway(&self, gw_id: &str) -> AppResult<()> {
        let res = sqlx::query("DELETE FROM smarthome_gateways WHERE gw_id = ?")
            .bind(gw_id)
            .execute(&self.db)
            .await?;
        if res.rows_affected() == 0 {
            return Err(AppError::NotFound("Шлюз не найден".into()));
        }
        self.reload_workers().await;
        Ok(())
    }

    pub async fn list_devices(&self) -> AppResult<Vec<SmartDeviceView>> {
        #[derive(sqlx::FromRow)]
        struct DevRow {
            id: String,
            gw_id: String,
            cid: Option<String>,
            name: String,
            room: String,
            aliases_json: String,
            category: String,
            power_dp: String,
            dp_schema_json: String,
            configured: i64,
        }

        let rows = sqlx::query_as::<_, DevRow>(
            "SELECT id, gw_id, cid, name, room, aliases_json, category, power_dp, dp_schema_json, configured
             FROM smarthome_devices ORDER BY configured ASC, room, name",
        )
        .fetch_all(&self.db)
        .await?;

        let cache = self.dps_cache.read().await;
        let workers = self.workers.read().await;
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let ck = cache_key(&r.gw_id, r.cid.as_deref());
            let dps = cache.get(&ck).cloned().unwrap_or_else(|| json!({}));
            let dp_schema: Value =
                serde_json::from_str(&r.dp_schema_json).unwrap_or_else(|_| json!({}));
            let aliases: Vec<String> = serde_json::from_str(&r.aliases_json).unwrap_or_default();
            let capabilities = infer_capabilities(&dp_schema, &r.category);
            let state = extract_semantic_state(&dp_schema, &r.power_dp, &dps);
            let online = if let Some(h) = workers.get(&r.gw_id) {
                *h.connected.read().await
            } else {
                false
            };
            out.push(SmartDeviceView {
                id: r.id,
                gw_id: r.gw_id,
                cid: r.cid,
                name: r.name,
                room: r.room,
                aliases,
                type_label: device_type_label(&r.category).to_string(),
                category: r.category,
                power_dp: r.power_dp,
                configured: r.configured != 0,
                capabilities,
                state,
                dp_schema,
                dps,
                online,
            });
        }
        Ok(out)
    }

    pub async fn upsert_device(&self, req: UpsertDeviceRequest) -> AppResult<SmartDeviceView> {
        let gw_id = req.gw_id.trim();
        let name = if req.configured {
            validate_russian_name(&req.name).map_err(AppError::BadRequest)?
        } else {
            req.name.trim().to_string()
        };
        if gw_id.is_empty() || name.is_empty() {
            return Err(AppError::BadRequest("gw_id и name обязательны".into()));
        }
        let room = req.room.trim().to_string();
        if req.configured && room.is_empty() {
            return Err(AppError::BadRequest(
                "Выберите комнату для устройства".into(),
            ));
        }
        let id = req
            .id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let cid = req
            .cid
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let aliases: Vec<String> = req
            .aliases
            .into_iter()
            .map(|a| a.trim().to_string())
            .filter(|a| !a.is_empty())
            .collect();
        let aliases_json = serde_json::to_string(&aliases).unwrap_or_else(|_| "[]".to_string());

        let mut category = req.category.trim().to_string();
        let mut power_dp = req.power_dp.trim().to_string();
        let existing_schema: Option<String> =
            sqlx::query_scalar("SELECT dp_schema_json FROM smarthome_devices WHERE id = ?")
                .bind(&id)
                .fetch_optional(&self.db)
                .await?;
        let needs_schema = existing_schema
            .as_deref()
            .map(|s| s.trim().is_empty() || s.trim() == "{}")
            .unwrap_or(true);
        let mut dp_schema_json = existing_schema.unwrap_or_else(|| "{}".to_string());

        // Mandatory Tuya Cloud lookup when adding/updating a Zigbee subdevice without schema,
        // with offline fallback to cached cloud schemas and built-in category dictionary.
        if let Some(ref cid_val) = cid {
            if needs_schema {
                let mut matched = None;
                if let Some(cloud) = self.load_cloud_client().await {
                    match cloud.fetch_subdevices_with_schemas(gw_id).await {
                        Ok(schemas) => {
                            self.cache_cloud_schemas(gw_id, &schemas).await;
                            matched = schemas.into_iter().find(|s| s.cid == *cid_val);
                        }
                        Err(e) => {
                            warn!(
                                "Tuya Cloud lookup failed for Zigbee {} ({}): {e}; trying local fallback",
                                mask_id(gw_id),
                                mask_id(cid_val)
                            );
                        }
                    }
                }
                if matched.is_none() {
                    matched = self.load_cached_cloud_schema(gw_id, cid_val).await;
                }
                if let Some(s) = matched {
                    if category.is_empty() || category == "custom" {
                        category = s.category;
                    }
                    if power_dp.is_empty() {
                        power_dp = s.power_dp;
                    }
                    dp_schema_json =
                        serde_json::to_string(&s.dp_schema_json).unwrap_or_else(|_| "{}".into());
                } else {
                    let fb = fallback_dp_schema_for_category(&category, &power_dp);
                    if fb.as_object().map(|m| !m.is_empty()).unwrap_or(false) {
                        dp_schema_json = serde_json::to_string(&fb).unwrap_or_else(|_| "{}".into());
                        info!(
                            "Applied built-in fallback DP schema for category '{}' (gw={}, cid={})",
                            category,
                            mask_id(gw_id),
                            mask_id(cid_val)
                        );
                    }
                }
            }
        }

        if power_dp.is_empty() {
            power_dp = "1".to_string();
        }

        sqlx::query(
            "INSERT INTO smarthome_devices (id, gw_id, cid, name, room, aliases_json, category, power_dp, dp_schema_json, configured)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET
               gw_id = excluded.gw_id,
               cid = excluded.cid,
               name = excluded.name,
               room = excluded.room,
               aliases_json = excluded.aliases_json,
               category = excluded.category,
               power_dp = excluded.power_dp,
               dp_schema_json = excluded.dp_schema_json,
               configured = excluded.configured",
        )
        .bind(&id)
        .bind(gw_id)
        .bind(&cid)
        .bind(name)
        .bind(&room)
        .bind(&aliases_json)
        .bind(&category)
        .bind(&power_dp)
        .bind(&dp_schema_json)
        .bind(if req.configured { 1 } else { 0 })
        .execute(&self.db)
        .await?;

        self.list_devices()
            .await?
            .into_iter()
            .find(|d| d.id == id)
            .ok_or_else(|| AppError::Internal("Не удалось прочитать сохранённое устройство".into()))
    }

    pub async fn delete_device(&self, id: &str) -> AppResult<()> {
        let res = sqlx::query("DELETE FROM smarthome_devices WHERE id = ?")
            .bind(id)
            .execute(&self.db)
            .await?;
        if res.rows_affected() == 0 {
            return Err(AppError::NotFound("Устройство не найдено".into()));
        }
        Ok(())
    }

    pub async fn set_device_dps(&self, id: &str, dps: Value) -> AppResult<()> {
        #[derive(sqlx::FromRow)]
        struct DevTarget {
            gw_id: String,
            cid: Option<String>,
        }
        let dev =
            sqlx::query_as::<_, DevTarget>("SELECT gw_id, cid FROM smarthome_devices WHERE id = ?")
                .bind(id)
                .fetch_optional(&self.db)
                .await?
                .ok_or_else(|| AppError::NotFound("Устройство не найдено".into()))?;

        let handle = {
            let workers = self.workers.read().await;
            workers.get(&dev.gw_id).cloned()
        }
        .ok_or_else(|| AppError::Unavailable("Шлюз не запущен или отключён".into()))?;

        handle
            .tx
            .send(GatewayCommand::SetDps { cid: dev.cid, dps })
            .await
            .map_err(|_| AppError::Unavailable("Канал шлюза закрыт".into()))?;
        Ok(())
    }

    pub async fn find_device_by_query(&self, query: &str) -> AppResult<SmartDeviceView> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Err(AppError::BadRequest("Укажите название устройства".into()));
        }
        let devices = self.list_devices().await?;
        // 1. Exact/substring match on name or aliases
        if let Some(d) = devices.iter().find(|d| {
            d.name.to_lowercase().contains(&q)
                || d.aliases.iter().any(|a| a.to_lowercase().contains(&q))
        }) {
            return Ok(d.clone());
        }
        // 2. Match combining room + name/alias
        if let Some(d) = devices.iter().find(|d| {
            let r = d.room.to_lowercase();
            !r.is_empty()
                && q.contains(&r)
                && (q.contains(&d.name.to_lowercase())
                    || d.aliases.iter().any(|a| q.contains(&a.to_lowercase())))
        }) {
            return Ok(d.clone());
        }
        Err(AppError::NotFound(format!(
            "Устройство «{query}» не найдено"
        )))
    }

    pub async fn set_device_power_by_name(
        &self,
        name_query: &str,
        on: bool,
    ) -> AppResult<SmartDeviceView> {
        let found = self.find_device_by_query(name_query).await?;
        let dps = json!({ found.power_dp.clone(): on });
        self.set_device_dps(&found.id, dps).await?;
        Ok(found)
    }

    pub async fn set_room_power(
        &self,
        room_query: &str,
        on: bool,
    ) -> AppResult<Vec<SmartDeviceView>> {
        let q = room_query.trim().to_lowercase();
        let devices: Vec<SmartDeviceView> = self
            .list_devices()
            .await?
            .into_iter()
            .filter(|d| !d.room.is_empty() && d.room.to_lowercase().contains(&q))
            .collect();
        if devices.is_empty() {
            return Err(AppError::NotFound(format!(
                "В комнате «{room_query}» нет устройств"
            )));
        }
        for d in &devices {
            let _ = self
                .set_device_dps(&d.id, json!({ d.power_dp.clone(): on }))
                .await;
        }
        Ok(devices)
    }

    pub async fn set_device_brightness(
        &self,
        query: &str,
        percent: u8,
    ) -> AppResult<SmartDeviceView> {
        let found = self.find_device_by_query(query).await?;
        if !found.capabilities.brightness {
            return Err(AppError::BadRequest(format!(
                "Устройство «{}» не поддерживает регулировку яркости",
                found.name
            )));
        }
        let dps = build_brightness_dps(&found.dp_schema, &found.power_dp, percent);
        self.set_device_dps(&found.id, dps).await?;
        Ok(found)
    }

    pub async fn set_device_color(&self, query: &str, color: &str) -> AppResult<SmartDeviceView> {
        let found = self.find_device_by_query(query).await?;
        if !found.capabilities.color {
            return Err(AppError::BadRequest(format!(
                "Устройство «{}» не поддерживает управление цветом",
                found.name
            )));
        }
        let dps = build_color_dps(&found.dp_schema, &found.power_dp, color)
            .map_err(AppError::BadRequest)?;
        self.set_device_dps(&found.id, dps).await?;
        Ok(found)
    }

    pub async fn list_scenes(&self) -> AppResult<Vec<SmartScene>> {
        #[derive(sqlx::FromRow)]
        struct SceneRow {
            id: String,
            name: String,
            aliases_json: String,
            actions_json: String,
        }
        let rows = sqlx::query_as::<_, SceneRow>(
            "SELECT id, name, aliases_json, actions_json FROM smarthome_scenes ORDER BY name",
        )
        .fetch_all(&self.db)
        .await?;

        Ok(rows
            .into_iter()
            .map(|r| SmartScene {
                id: r.id,
                name: r.name,
                aliases: serde_json::from_str(&r.aliases_json).unwrap_or_default(),
                actions: serde_json::from_str(&r.actions_json).unwrap_or_default(),
            })
            .collect())
    }

    pub async fn upsert_scene(&self, req: UpsertSceneRequest) -> AppResult<SmartScene> {
        let name = validate_russian_name(&req.name).map_err(AppError::BadRequest)?;
        let id = req
            .id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let aliases: Vec<String> = req
            .aliases
            .into_iter()
            .map(|a| a.trim().to_string())
            .filter(|a| !a.is_empty())
            .collect();
        let aliases_json = serde_json::to_string(&aliases).unwrap_or_else(|_| "[]".to_string());
        let actions_json = serde_json::to_string(&req.actions).unwrap_or_else(|_| "[]".to_string());

        sqlx::query(
            "INSERT INTO smarthome_scenes (id, name, aliases_json, actions_json)
             VALUES (?, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET
               name = excluded.name,
               aliases_json = excluded.aliases_json,
               actions_json = excluded.actions_json",
        )
        .bind(&id)
        .bind(&name)
        .bind(&aliases_json)
        .bind(&actions_json)
        .execute(&self.db)
        .await?;

        Ok(SmartScene {
            id,
            name,
            aliases,
            actions: req.actions,
        })
    }

    pub async fn delete_scene(&self, id: &str) -> AppResult<()> {
        let res = sqlx::query("DELETE FROM smarthome_scenes WHERE id = ?")
            .bind(id)
            .execute(&self.db)
            .await?;
        if res.rows_affected() == 0 {
            return Err(AppError::NotFound("Сценарий не найден".into()));
        }
        Ok(())
    }

    pub async fn activate_scene(&self, query: &str) -> AppResult<SmartScene> {
        let q = query.trim().to_lowercase();
        let scenes = self.list_scenes().await?;
        let scene = scenes
            .into_iter()
            .find(|s| {
                s.id == query.trim()
                    || s.name.to_lowercase().contains(&q)
                    || s.aliases.iter().any(|a| a.to_lowercase().contains(&q))
            })
            .ok_or_else(|| AppError::NotFound(format!("Сценарий «{query}» не найден")))?;

        let devices = self.list_devices().await?;
        for act in &scene.actions {
            let Some(dev) = devices.iter().find(|d| d.id == act.device_id) else {
                continue;
            };
            if let Some(on) = act.power {
                let _ = self
                    .set_device_dps(&dev.id, json!({ dev.power_dp.clone(): on }))
                    .await;
            }
            if let Some(pct) = act.brightness_pct {
                if dev.capabilities.brightness {
                    let dps = build_brightness_dps(&dev.dp_schema, &dev.power_dp, pct);
                    let _ = self.set_device_dps(&dev.id, dps).await;
                }
            }
            if let Some(ref color) = act.color {
                if dev.capabilities.color {
                    if let Ok(dps) = build_color_dps(&dev.dp_schema, &dev.power_dp, color) {
                        let _ = self.set_device_dps(&dev.id, dps).await;
                    }
                }
            }
        }
        self.events.emit(
            "smarthome_scene_activated",
            json!({ "id": scene.id, "name": scene.name }),
        );
        Ok(scene)
    }

    pub async fn get_cloud_status(&self) -> TuyaCloudStatus {
        if let Some(raw) = get_kv(&self.db, KV_TUYA_CLOUD_CFG).await {
            if let Ok(cfg) = serde_json::from_str::<TuyaCloudConfig>(&raw) {
                return TuyaCloudStatus {
                    configured: true,
                    region: cfg.region,
                    client_id_masked: Some(mask_id(&cfg.client_id)),
                };
            }
        }
        TuyaCloudStatus {
            configured: false,
            region: "eu".to_string(),
            client_id_masked: None,
        }
    }

    pub async fn set_cloud_config(&self, mut cfg: TuyaCloudConfig) -> AppResult<TuyaCloudStatus> {
        cfg.client_id = cfg.client_id.trim().to_string();
        cfg.secret = cfg.secret.trim().to_string();
        cfg.region = cfg.region.trim().to_lowercase();
        if cfg.client_id.is_empty() || cfg.secret.is_empty() {
            return Err(AppError::BadRequest(
                "client_id и secret обязательны".into(),
            ));
        }
        if cfg.region.is_empty() {
            cfg.region = "eu".to_string();
        }
        let json_str = serde_json::to_string(&cfg)
            .map_err(|e| AppError::Internal(format!("Ошибка сериализации: {e}")))?;
        set_kv(&self.db, KV_TUYA_CLOUD_CFG, &json_str).await?;
        Ok(TuyaCloudStatus {
            configured: true,
            region: cfg.region,
            client_id_masked: Some(mask_id(&cfg.client_id)),
        })
    }

    pub async fn sync_gateway_cloud(&self, gw_id: &str) -> AppResult<usize> {
        let client = self
            .load_cloud_client()
            .await
            .ok_or_else(|| AppError::BadRequest("Tuya Cloud API не настроен".into()))?;

        let schemas = client.fetch_subdevices_with_schemas(gw_id).await?;
        self.cache_cloud_schemas(gw_id, &schemas).await;
        let mut added = 0usize;
        for s in schemas {
            let existing_id: Option<String> =
                sqlx::query_scalar("SELECT id FROM smarthome_devices WHERE gw_id = ? AND cid = ?")
                    .bind(gw_id)
                    .bind(&s.cid)
                    .fetch_optional(&self.db)
                    .await?;

            // Never overwrite already added devices — only insert new ones
            if existing_id.is_some() {
                continue;
            }

            let schema_str =
                serde_json::to_string(&s.dp_schema_json).unwrap_or_else(|_| "{}".to_string());
            let id = Uuid::new_v4().to_string();
            sqlx::query(
                "INSERT INTO smarthome_devices (id, gw_id, cid, name, room, aliases_json, category, power_dp, dp_schema_json, configured)
                 VALUES (?, ?, ?, ?, '', '[]', ?, ?, ?, 0)",
            )
            .bind(&id)
            .bind(gw_id)
            .bind(&s.cid)
            .bind(&s.name)
            .bind(&s.category)
            .bind(&s.power_dp)
            .bind(&schema_str)
            .execute(&self.db)
            .await?;
            added += 1;
        }
        Ok(added)
    }

    pub async fn list_rooms(&self) -> AppResult<Vec<SmartRoom>> {
        #[derive(sqlx::FromRow)]
        struct RoomRow {
            id: String,
            name: String,
        }
        let rows =
            sqlx::query_as::<_, RoomRow>("SELECT id, name FROM smarthome_rooms ORDER BY name")
                .fetch_all(&self.db)
                .await?;
        Ok(rows
            .into_iter()
            .map(|r| SmartRoom {
                id: r.id,
                name: r.name,
            })
            .collect())
    }

    pub async fn create_room(&self, name: &str) -> AppResult<SmartRoom> {
        let clean = validate_russian_name(name).map_err(AppError::BadRequest)?;
        let existing: Option<String> =
            sqlx::query_scalar("SELECT id FROM smarthome_rooms WHERE lower(name) = lower(?)")
                .bind(&clean)
                .fetch_optional(&self.db)
                .await?;
        if let Some(id) = existing {
            return Ok(SmartRoom { id, name: clean });
        }
        let id = Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO smarthome_rooms (id, name) VALUES (?, ?)")
            .bind(&id)
            .bind(&clean)
            .execute(&self.db)
            .await?;
        Ok(SmartRoom { id, name: clean })
    }

    pub async fn delete_room(&self, id: &str) -> AppResult<()> {
        let res = sqlx::query("DELETE FROM smarthome_rooms WHERE id = ?")
            .bind(id)
            .execute(&self.db)
            .await?;
        if res.rows_affected() == 0 {
            return Err(AppError::NotFound("Комната не найдена".into()));
        }
        Ok(())
    }

    pub async fn set_all_power(&self, on: bool) -> AppResult<usize> {
        let devices = self.list_devices().await?;
        let mut count = 0usize;
        for d in devices {
            if d.capabilities.power {
                let _ = self
                    .set_device_dps(&d.id, json!({ d.power_dp.clone(): on }))
                    .await;
                count += 1;
            }
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::init_pool;

    #[test]
    fn fallback_schema_dictionary_covers_common_categories() {
        let light = fallback_dp_schema_for_category("dj", "20");
        assert!(light.get("20").is_some());
        assert!(light.get("22").is_some());

        let sensor = fallback_dp_schema_for_category("wsdcg", "");
        assert_eq!(sensor["1"]["code"], "va_temperature");
        assert_eq!(sensor["2"]["unit"], "%");

        let door = fallback_dp_schema_for_category("mcs", "");
        assert_eq!(door["1"]["code"], "doorcontact_state");

        let unknown = fallback_dp_schema_for_category("unknown_cat", "");
        assert_eq!(unknown, json!({}));
    }

    #[tokio::test]
    async fn cloud_schema_cache_used_as_offline_fallback_for_manual_zigbee() {
        let pool = init_pool("sqlite::memory:").await.unwrap();
        let events = EventBus::default();
        let cancel = CancellationToken::new();
        let mgr = SmartHomeManager::new(pool, events, cancel.clone());

        mgr.upsert_gateway(UpsertGatewayRequest {
            gw_id: "gw1".into(),
            name: "Zigbee Hub".into(),
            ip: "127.0.0.1".into(),
            version: "3.4".into(),
            local_key: "0123456789abcdef".into(),
            is_gateway: true,
        })
        .await
        .unwrap();

        mgr.cache_cloud_schemas(
            "gw1",
            &[cloud::CloudSubdeviceSchema {
                cloud_id: "c1".into(),
                cid: "a4c138001122".into(),
                name: "Датчик спальни".into(),
                category: "wsdcg".into(),
                power_dp: "1".into(),
                dp_schema_json: json!({
                    "1": { "code": "va_temperature", "type": "Integer", "mode": "ro", "unit": "°C", "scale": 1 }
                }),
            }],
        )
        .await;

        let dev = mgr
            .upsert_device(UpsertDeviceRequest {
                id: None,
                gw_id: "gw1".into(),
                cid: Some("a4c138001122".into()),
                name: "Спальня".into(),
                room: "Спальня".into(),
                aliases: vec![],
                category: "custom".into(),
                power_dp: "".into(),
                configured: true,
            })
            .await
            .unwrap();

        assert_eq!(dev.category, "wsdcg");
        assert_eq!(dev.dp_schema["1"]["code"], "va_temperature");
        cancel.cancel();
    }

    #[tokio::test]
    async fn gateway_device_and_scene_crud_masks_local_key() {
        let pool = init_pool("sqlite::memory:").await.unwrap();
        let events = EventBus::default();
        let cancel = CancellationToken::new();
        let mgr = SmartHomeManager::new(pool, events, cancel.clone());

        let gw = mgr
            .upsert_gateway(UpsertGatewayRequest {
                gw_id: "bf3668test000001".into(),
                name: "Zigbee Hub".into(),
                ip: "127.0.0.1".into(),
                version: "3.4".into(),
                local_key: "0123456789abcdef".into(),
                is_gateway: true,
            })
            .await
            .unwrap();
        assert!(gw.key_configured);

        let list = mgr.list_gateways().await.unwrap();
        assert_eq!(list.len(), 1);
        let serialized = serde_json::to_string(&list[0]).unwrap();
        assert!(!serialized.contains("0123456789abcdef"));

        let dev = mgr
            .upsert_device(UpsertDeviceRequest {
                id: None,
                gw_id: "bf3668test000001".into(),
                cid: Some("a4c1380011223344".into()),
                name: "Верхний свет".into(),
                room: "Прихожая".into(),
                aliases: vec!["люстра".into(), "коридор".into()],
                category: "kg".into(),
                power_dp: "1".into(),
                configured: true,
            })
            .await
            .unwrap();
        assert!(dev.configured);
        assert_eq!(dev.room, "Прихожая");

        let found = mgr.find_device_by_query("люстра").await.unwrap();
        assert_eq!(found.id, dev.id);

        let scene = mgr
            .upsert_scene(UpsertSceneRequest {
                id: None,
                name: "Я ушёл".into(),
                aliases: vec!["ухожу".into()],
                actions: vec![SceneAction {
                    device_id: dev.id.clone(),
                    power: Some(false),
                    brightness_pct: None,
                    color: None,
                }],
            })
            .await
            .unwrap();
        assert_eq!(mgr.list_scenes().await.unwrap().len(), 1);
        mgr.delete_scene(&scene.id).await.unwrap();
        assert_eq!(mgr.list_scenes().await.unwrap().len(), 0);

        cancel.cancel();
    }

    #[tokio::test]
    async fn rejects_invalid_version_or_key_length() {
        let pool = init_pool("sqlite::memory:").await.unwrap();
        let mgr = SmartHomeManager::new(pool, EventBus::default(), CancellationToken::new());

        let bad_ver = mgr
            .upsert_gateway(UpsertGatewayRequest {
                gw_id: "gw1".into(),
                name: "Test".into(),
                ip: "127.0.0.1".into(),
                version: "3.1".into(),
                local_key: "0123456789abcdef".into(),
                is_gateway: false,
            })
            .await;
        assert!(bad_ver.is_err());

        let bad_key = mgr
            .upsert_gateway(UpsertGatewayRequest {
                gw_id: "gw1".into(),
                name: "Test".into(),
                ip: "127.0.0.1".into(),
                version: "3.5".into(),
                local_key: "short".into(),
                is_gateway: false,
            })
            .await;
        assert!(bad_key.is_err());
    }
}
