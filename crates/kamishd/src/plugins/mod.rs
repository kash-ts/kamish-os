pub mod archive;
pub mod catalog;
pub mod manifest;
pub mod rpc;
pub mod signing;

use crate::error::{AppError, AppResult};
use crate::events::EventBus;
use archive::parse_plugin_archive;
use catalog::{
    fetch_catalog, fetch_manifest, github_manifest_candidates, github_raw_manifest_url,
    CatalogEntry, DEFAULT_CATALOG_URL,
};
use manifest::PluginManifest;
use rpc::PluginProcess;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use signing::{verify_plugin_payload, TrustStatus, OFFICIAL_PUBLIC_KEYS_HEX};
use sqlx::{Row, SqlitePool};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::RwLock;
use tracing::{info, warn};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledPluginView {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub category: String,
    pub kind: String,
    pub provides: Vec<String>,
    pub enabled: bool,
    pub running: bool,
    pub trust_status: TrustStatus,
    pub trust_label: String,
    pub signer_fingerprint: Option<String>,
    pub source_url: String,
    pub manifest: Value,
    pub settings: Value,
    pub installed_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct InstallPluginRequest {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub repo_url: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub subpath: Option<String>,
    #[serde(default)]
    pub allow_untrusted: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct InstallPluginOutcome {
    pub ok: bool,
    pub requires_confirmation: bool,
    pub trust_status: TrustStatus,
    pub trust_label: String,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugin: Option<InstalledPluginView>,
}

pub struct PluginManager {
    db: SqlitePool,
    events: EventBus,
    plugins_dir: PathBuf,
    catalog_url: String,
    http: reqwest::Client,
    processes: RwLock<HashMap<String, Arc<PluginProcess>>>,
}

impl PluginManager {
    pub fn new(db: SqlitePool, events: EventBus, state_dir: PathBuf) -> Self {
        let plugins_dir = std::env::var("KAMISH_PLUGINS_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| state_dir.join("plugins"));
        let catalog_url = std::env::var("KAMISH_PLUGIN_CATALOG_URL")
            .unwrap_or_else(|_| DEFAULT_CATALOG_URL.to_string());
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(20))
            .build()
            .unwrap_or_default();
        Self {
            db,
            events,
            plugins_dir,
            catalog_url,
            http,
            processes: RwLock::new(HashMap::new()),
        }
    }

    pub async fn list_installed(&self) -> Vec<InstalledPluginView> {
        let rows = sqlx::query(
            "SELECT id, name, version, description, category, kind, provides_json, enabled, \
             trust_status, signer_fingerprint, source_url, manifest_json, settings_json, \
             installed_at, updated_at FROM plugins ORDER BY name ASC",
        )
        .fetch_all(&self.db)
        .await
        .unwrap_or_default();

        let running_ids: Vec<String> = self.processes.read().await.keys().cloned().collect();
        rows.into_iter()
            .map(|r| {
                let id: String = r.get("id");
                let provides_raw: String = r.get("provides_json");
                let trust_raw: String = r.get("trust_status");
                let trust_status = TrustStatus::from_db(&trust_raw);
                let manifest_raw: String = r.get("manifest_json");
                let settings_raw: String = r.get("settings_json");
                let manifest_val: Value = serde_json::from_str(&manifest_raw).unwrap_or(json!({}));
                let settings_val: Value = serde_json::from_str(&settings_raw).unwrap_or(json!({}));
                let masked_settings = mask_secret_settings(&manifest_val, &settings_val);
                InstalledPluginView {
                    running: running_ids.contains(&id),
                    id,
                    name: r.get("name"),
                    version: r.get("version"),
                    description: r.get("description"),
                    category: r.get("category"),
                    kind: r.get("kind"),
                    provides: serde_json::from_str(&provides_raw).unwrap_or_default(),
                    enabled: r.get::<i64, _>("enabled") != 0,
                    trust_status,
                    trust_label: trust_status.label_ru().to_string(),
                    signer_fingerprint: r.get("signer_fingerprint"),
                    source_url: r.get("source_url"),
                    manifest: manifest_val,
                    settings: masked_settings,
                    installed_at: r.get("installed_at"),
                    updated_at: r.get("updated_at"),
                }
            })
            .collect()
    }

    pub async fn fetch_catalog(&self) -> AppResult<Vec<CatalogEntry>> {
        let catalog = fetch_catalog(&self.http, &self.catalog_url)
            .await
            .map_err(AppError::BadRequest)?;
        Ok(catalog.plugins)
    }

    pub async fn has_enabled_smarthome_plugin(&self) -> bool {
        self.list_installed()
            .await
            .iter()
            .any(|p| p.enabled && p.provides.iter().any(|x| x == "smarthome"))
    }

    /// Install a plugin from the GitHub catalog (`id`) or directly from a GitHub repo URL
    /// without requiring a GitHub Release. Verifies Ed25519 signature & SHA-256 when provided.
    pub async fn install(&self, req: InstallPluginRequest) -> AppResult<InstallPluginOutcome> {
        let (manifest, binary_url, source_url) = self.resolve_source(&req).await?;
        let payload_bytes = if let Some(url) = binary_url.as_deref() {
            let resp = self
                .http
                .get(url)
                .header("User-Agent", "kamishd-plugins/0.3")
                .send()
                .await
                .map_err(|e| AppError::BadRequest(format!("Ошибка загрузки бинарника: {e}")))?;
            if !resp.status().is_success() {
                return Err(AppError::BadRequest(format!(
                    "Бинарник плагина недоступен (HTTP {})",
                    resp.status()
                )));
            }
            resp.bytes()
                .await
                .map_err(|e| AppError::BadRequest(format!("Ошибка чтения тела плагина: {e}")))?
                .to_vec()
        } else {
            // Manifest-only registration (when binary is built locally or fetched separately).
            serde_json::to_vec(&manifest).unwrap_or_default()
        };

        let report = verify_plugin_payload(
            &payload_bytes,
            manifest.sha256.as_deref(),
            manifest.signature.as_deref(),
            manifest.public_key.as_deref(),
            OFFICIAL_PUBLIC_KEYS_HEX,
        );

        if report.status == TrustStatus::Invalid {
            warn!(plugin = %manifest.id, reason = %report.reason, "Blocked plugin with invalid signature");
            return Err(AppError::BadRequest(format!(
                "Установка заблокирована: {}",
                report.reason
            )));
        }

        if report.status == TrustStatus::Untrusted && !req.allow_untrusted {
            return Ok(InstallPluginOutcome {
                ok: false,
                requires_confirmation: true,
                trust_status: report.status,
                trust_label: report.status.label_ru().to_string(),
                reason: report.reason,
                plugin: None,
            });
        }

        let install_dir = self.plugins_dir.join(&manifest.id);
        let entry_path = install_dir.join(&manifest.entry);
        if binary_url.is_some() {
            tokio::fs::create_dir_all(&install_dir)
                .await
                .map_err(|e| AppError::Internal(e.to_string()))?;
            tokio::fs::write(&entry_path, &payload_bytes)
                .await
                .map_err(|e| AppError::Internal(e.to_string()))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut perms = tokio::fs::metadata(&entry_path)
                    .await
                    .map_err(|e| AppError::Internal(e.to_string()))?
                    .permissions();
                perms.set_mode(0o755);
                let _ = tokio::fs::set_permissions(&entry_path, perms).await;
            }
        }

        let provides_json =
            serde_json::to_string(&manifest.provides).unwrap_or_else(|_| "[]".into());
        let manifest_json = serde_json::to_string(&manifest).unwrap_or_else(|_| "{}".into());

        sqlx::query(
            "INSERT INTO plugins (id, name, version, description, category, kind, provides_json, \
             enabled, trust_status, signer_fingerprint, source_url, install_path, entry_bin, manifest_json, updated_at) \
             VALUES (?, ?, ?, ?, ?, 'rust', ?, 1, ?, ?, ?, ?, ?, ?, datetime('now')) \
             ON CONFLICT(id) DO UPDATE SET \
               name = excluded.name, version = excluded.version, description = excluded.description, \
               category = excluded.category, provides_json = excluded.provides_json, \
               trust_status = excluded.trust_status, signer_fingerprint = excluded.signer_fingerprint, \
               source_url = excluded.source_url, install_path = excluded.install_path, \
               entry_bin = excluded.entry_bin, manifest_json = excluded.manifest_json, updated_at = datetime('now')",
        )
        .bind(&manifest.id)
        .bind(&manifest.name)
        .bind(&manifest.version)
        .bind(&manifest.description)
        .bind(&manifest.category)
        .bind(&provides_json)
        .bind(report.status.as_str())
        .bind(&report.signer_fingerprint)
        .bind(&source_url)
        .bind(install_dir.to_string_lossy().as_ref())
        .bind(entry_path.to_string_lossy().as_ref())
        .bind(&manifest_json)
        .execute(&self.db)
        .await?;

        self.events.emit(
            "plugin.installed",
            json!({
                "id": manifest.id,
                "version": manifest.version,
                "trust_status": report.status.as_str()
            }),
        );
        info!(plugin = %manifest.id, trust = report.status.as_str(), "Plugin installed");

        let plugin = self
            .list_installed()
            .await
            .into_iter()
            .find(|p| p.id == manifest.id);

        Ok(InstallPluginOutcome {
            ok: true,
            requires_confirmation: false,
            trust_status: report.status,
            trust_label: report.status.label_ru().to_string(),
            reason: report.reason,
            plugin,
        })
    }

    async fn resolve_source(
        &self,
        req: &InstallPluginRequest,
    ) -> AppResult<(PluginManifest, Option<String>, String)> {
        if let Some(id) = req.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let entries = self.fetch_catalog().await?;
            let entry = entries
                .into_iter()
                .find(|e| e.id == id)
                .ok_or_else(|| AppError::NotFound(format!("Плагин '{id}' не найден в каталоге")))?;
            let manifest_url = entry
                .manifest_url
                .clone()
                .or_else(|| github_raw_manifest_url(&entry.repo, &entry.branch, &entry.path))
                .ok_or_else(|| AppError::BadRequest("Не указан источник plugin.json".into()))?;
            let mut manifest = match fetch_manifest(&self.http, &manifest_url).await {
                Ok(m) => m,
                Err(_) => PluginManifest {
                    id: entry.id.clone(),
                    name: entry.name.clone(),
                    version: entry.version.clone(),
                    description: entry.description.clone(),
                    category: entry.category.clone(),
                    kind: manifest::PluginKind::Rust,
                    api: 1,
                    arch: Some(std::env::consts::ARCH.to_string()),
                    entry: format!("kamish-plugin-{}", entry.id),
                    icon: entry.icon.clone(),
                    permissions: vec!["network".into()],
                    provides: entry.provides.clone(),
                    settings: serde_json::from_value(Value::Array(entry.settings.clone()))
                        .unwrap_or_default(),
                    repo: Some(entry.repo.clone()),
                    sha256: entry.sha256.clone(),
                    signature: entry.signature.clone(),
                    public_key: entry.public_key.clone(),
                },
            };
            if manifest.sha256.is_none() {
                manifest.sha256 = entry.sha256;
            }
            if manifest.signature.is_none() {
                manifest.signature = entry.signature;
            }
            if manifest.public_key.is_none() {
                manifest.public_key = entry.public_key;
            }
            return Ok((manifest, entry.binary_url, entry.repo));
        }

        let repo_url = req
            .repo_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AppError::BadRequest("Укажите id плагина или ссылку на репозиторий GitHub".into())
            })?;
        // Standardized lookup: try main/plugin.json and master/plugin.json automatically
        // (or explicit branch/subpath if provided programmatically by API callers).
        let candidates = if req.branch.is_some() || req.subpath.is_some() {
            let branch = req.branch.as_deref().unwrap_or("main");
            let subpath = req.subpath.as_deref().unwrap_or("");
            github_raw_manifest_url(repo_url, branch, subpath)
                .into_iter()
                .collect::<Vec<_>>()
        } else {
            github_manifest_candidates(repo_url)
        };
        if candidates.is_empty() {
            return Err(AppError::BadRequest(
                "Поддерживаются только ссылки GitHub (https://github.com/owner/repo)".into(),
            ));
        }
        let mut last_err = String::new();
        for url in candidates {
            match fetch_manifest(&self.http, &url).await {
                Ok(manifest) => return Ok((manifest, None, repo_url.to_string())),
                Err(e) => last_err = e,
            }
        }
        Err(AppError::BadRequest(format!(
            "Не найден стандартный plugin.json в корне репозитория: {last_err}"
        )))
    }

    /// Import a local `.plugin`, `.plagin`, or `.zip` archive (unsigned allowed with confirmation).
    pub async fn import_archive(
        &self,
        filename: &str,
        archive_bytes: Vec<u8>,
        allow_untrusted: bool,
    ) -> AppResult<InstallPluginOutcome> {
        let filename_owned = filename.to_string();
        let extracted = tokio::task::spawn_blocking(move || {
            parse_plugin_archive(&archive_bytes, &filename_owned)
        })
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??;

        let manifest = extracted.manifest;
        let report = verify_plugin_payload(
            &extracted.entry_bytes,
            manifest.sha256.as_deref(),
            manifest.signature.as_deref(),
            manifest.public_key.as_deref(),
            OFFICIAL_PUBLIC_KEYS_HEX,
        );
        if report.status == TrustStatus::Invalid {
            return Err(AppError::BadRequest(format!(
                "Импорт заблокирован: {}",
                report.reason
            )));
        }
        if report.status == TrustStatus::Untrusted && !allow_untrusted {
            return Ok(InstallPluginOutcome {
                ok: false,
                requires_confirmation: true,
                trust_status: report.status,
                trust_label: report.status.label_ru().to_string(),
                reason: report.reason,
                plugin: None,
            });
        }

        let install_dir = self.plugins_dir.join(&manifest.id);
        let entry_path = install_dir.join(&manifest.entry);
        tokio::fs::create_dir_all(&install_dir)
            .await
            .map_err(|e| AppError::Internal(e.to_string()))?;
        tokio::fs::write(&entry_path, &extracted.entry_bytes)
            .await
            .map_err(|e| AppError::Internal(e.to_string()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = tokio::fs::metadata(&entry_path)
                .await
                .map_err(|e| AppError::Internal(e.to_string()))?
                .permissions();
            perms.set_mode(0o755);
            let _ = tokio::fs::set_permissions(&entry_path, perms).await;
        }

        let provides_json =
            serde_json::to_string(&manifest.provides).unwrap_or_else(|_| "[]".into());
        let manifest_json = serde_json::to_string(&manifest).unwrap_or_else(|_| "{}".into());
        let source_label = format!("file:{filename}");

        sqlx::query(
            "INSERT INTO plugins (id, name, version, description, category, kind, provides_json, \
             enabled, trust_status, signer_fingerprint, source_url, install_path, entry_bin, manifest_json, updated_at) \
             VALUES (?, ?, ?, ?, ?, 'rust', ?, 1, ?, ?, ?, ?, ?, ?, datetime('now')) \
             ON CONFLICT(id) DO UPDATE SET \
               name = excluded.name, version = excluded.version, description = excluded.description, \
               category = excluded.category, provides_json = excluded.provides_json, \
               trust_status = excluded.trust_status, signer_fingerprint = excluded.signer_fingerprint, \
               source_url = excluded.source_url, install_path = excluded.install_path, \
               entry_bin = excluded.entry_bin, manifest_json = excluded.manifest_json, updated_at = datetime('now')",
        )
        .bind(&manifest.id)
        .bind(&manifest.name)
        .bind(&manifest.version)
        .bind(&manifest.description)
        .bind(&manifest.category)
        .bind(&provides_json)
        .bind(report.status.as_str())
        .bind(&report.signer_fingerprint)
        .bind(&source_label)
        .bind(install_dir.to_string_lossy().as_ref())
        .bind(entry_path.to_string_lossy().as_ref())
        .bind(&manifest_json)
        .execute(&self.db)
        .await?;

        self.events.emit(
            "plugin.installed",
            json!({
                "id": manifest.id,
                "version": manifest.version,
                "trust_status": report.status.as_str()
            }),
        );
        info!(plugin = %manifest.id, file = %filename, trust = report.status.as_str(), "Plugin imported from archive");

        let plugin = self
            .list_installed()
            .await
            .into_iter()
            .find(|p| p.id == manifest.id);

        Ok(InstallPluginOutcome {
            ok: true,
            requires_confirmation: false,
            trust_status: report.status,
            trust_label: report.status.label_ru().to_string(),
            reason: report.reason,
            plugin,
        })
    }

    pub async fn set_enabled(&self, id: &str, enabled: bool) -> AppResult<()> {
        let res = sqlx::query(
            "UPDATE plugins SET enabled = ?, updated_at = datetime('now') WHERE id = ?",
        )
        .bind(if enabled { 1i64 } else { 0i64 })
        .bind(id)
        .execute(&self.db)
        .await?;
        if res.rows_affected() == 0 {
            return Err(AppError::NotFound(format!("Плагин '{id}' не установлен")));
        }
        if !enabled {
            self.stop_process(id).await;
        }
        self.events
            .emit("plugin.toggled", json!({ "id": id, "enabled": enabled }));
        Ok(())
    }

    pub async fn remove(&self, id: &str) -> AppResult<()> {
        self.stop_process(id).await;
        let res = sqlx::query("DELETE FROM plugins WHERE id = ?")
            .bind(id)
            .execute(&self.db)
            .await?;
        if res.rows_affected() == 0 {
            return Err(AppError::NotFound(format!("Плагин '{id}' не установлен")));
        }
        let dir = self.plugins_dir.join(id);
        if dir.exists() {
            let _ = tokio::fs::remove_dir_all(&dir).await;
        }
        self.events.emit("plugin.removed", json!({ "id": id }));
        Ok(())
    }

    pub async fn save_settings(&self, id: &str, incoming: Value) -> AppResult<Value> {
        let row = sqlx::query("SELECT manifest_json, settings_json FROM plugins WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("Плагин '{id}' не установлен")));
        let row = row?;
        let manifest_val: Value =
            serde_json::from_str(&row.get::<String, _>("manifest_json")).unwrap_or(json!({}));
        let mut current: Value =
            serde_json::from_str(&row.get::<String, _>("settings_json")).unwrap_or(json!({}));

        if let (Some(curr_obj), Some(in_obj)) = (current.as_object_mut(), incoming.as_object()) {
            for (k, v) in in_obj {
                // Preserve existing secrets if UI sends back masked placeholder.
                if v.as_str() == Some("********") {
                    continue;
                }
                curr_obj.insert(k.clone(), v.clone());
            }
        }
        let serialized = serde_json::to_string(&current).unwrap_or_else(|_| "{}".into());
        sqlx::query(
            "UPDATE plugins SET settings_json = ?, updated_at = datetime('now') WHERE id = ?",
        )
        .bind(&serialized)
        .bind(id)
        .execute(&self.db)
        .await?;

        Ok(mask_secret_settings(&manifest_val, &current))
    }

    pub async fn call_plugin(&self, id: &str, method: &str, params: Value) -> AppResult<Value> {
        let row = sqlx::query("SELECT entry_bin, enabled FROM plugins WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("Плагин '{id}' не установлен")))?;
        if row.get::<i64, _>("enabled") == 0 {
            return Err(AppError::BadRequest(format!("Плагин '{id}' отключён")));
        }
        let entry_bin: String = row.get("entry_bin");
        let proc = {
            let guard = self.processes.read().await;
            guard.get(id).cloned()
        };
        let proc = match proc {
            Some(p) => p,
            None => {
                let path = PathBuf::from(&entry_bin);
                if !path.is_file() {
                    return Err(AppError::BadRequest(format!(
                        "Исполняемый файл плагина '{id}' не найден: {entry_bin}"
                    )));
                }
                let p = Arc::new(
                    PluginProcess::spawn(id, &path)
                        .await
                        .map_err(AppError::BadRequest)?,
                );
                self.processes
                    .write()
                    .await
                    .insert(id.to_string(), p.clone());
                p
            }
        };
        proc.call(method, params)
            .await
            .map_err(AppError::BadRequest)
    }

    async fn stop_process(&self, id: &str) {
        if let Some(proc) = self.processes.write().await.remove(id) {
            proc.shutdown().await;
        }
    }

    pub async fn shutdown_all(&self) {
        let procs: Vec<Arc<PluginProcess>> = self
            .processes
            .write()
            .await
            .drain()
            .map(|(_, p)| p)
            .collect();
        for p in procs {
            p.shutdown().await;
        }
    }
}

fn mask_secret_settings(manifest: &Value, settings: &Value) -> Value {
    let mut masked = settings.clone();
    let Some(obj) = masked.as_object_mut() else {
        return masked;
    };
    if let Some(fields) = manifest.get("settings").and_then(|v| v.as_array()) {
        for field in fields {
            let is_secret = field.get("type").and_then(|v| v.as_str()) == Some("password");
            if is_secret {
                if let Some(key) = field.get("key").and_then(|v| v.as_str()) {
                    if let Some(val) = obj.get_mut(key) {
                        if val.as_str().is_some_and(|s| !s.is_empty()) {
                            *val = json!("********");
                        }
                    }
                }
            }
        }
    }
    masked
}
