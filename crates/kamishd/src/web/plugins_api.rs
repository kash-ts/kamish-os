use crate::error::AppResult;
use crate::plugins::InstallPluginRequest;
use crate::AppState;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Debug, Deserialize)]
pub struct ImportPluginQuery {
    pub filename: String,
    #[serde(default)]
    pub allow_untrusted: bool,
}

pub async fn list_plugins(State(state): State<AppState>) -> AppResult<Json<Value>> {
    let installed = state.plugins.list_installed().await;
    Ok(Json(json!({ "plugins": installed })))
}

pub async fn plugin_catalog(State(state): State<AppState>) -> AppResult<Json<Value>> {
    let items = state.plugins.fetch_catalog().await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn install_plugin(
    State(state): State<AppState>,
    Json(body): Json<InstallPluginRequest>,
) -> AppResult<Json<Value>> {
    let outcome = state.plugins.install(body).await?;
    Ok(Json(serde_json::to_value(outcome).unwrap_or(json!({}))))
}

pub async fn import_plugin(
    State(state): State<AppState>,
    Query(query): Query<ImportPluginQuery>,
    body: Bytes,
) -> AppResult<Json<Value>> {
    let outcome = state
        .plugins
        .import_archive(&query.filename, body.to_vec(), query.allow_untrusted)
        .await?;
    Ok(Json(serde_json::to_value(outcome).unwrap_or(json!({}))))
}

pub async fn enable_plugin(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    state.plugins.set_enabled(&id, true).await?;
    Ok(Json(json!({ "ok": true, "id": id, "enabled": true })))
}

pub async fn disable_plugin(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    state.plugins.set_enabled(&id, false).await?;
    Ok(Json(json!({ "ok": true, "id": id, "enabled": false })))
}

pub async fn remove_plugin(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    state.plugins.remove(&id).await?;
    Ok(Json(json!({ "ok": true, "id": id })))
}

pub async fn save_plugin_settings(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> AppResult<Json<Value>> {
    let masked = state.plugins.save_settings(&id, body).await?;
    Ok(Json(json!({ "ok": true, "settings": masked })))
}

#[derive(Debug, Deserialize)]
pub struct CallPluginBody {
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

pub async fn call_plugin(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<CallPluginBody>,
) -> AppResult<Json<Value>> {
    let result = state
        .plugins
        .call_plugin(&id, &body.method, body.params)
        .await?;
    Ok(Json(result))
}

pub async fn smarthome_provider_status(State(state): State<AppState>) -> AppResult<Json<Value>> {
    let installed = state.plugins.list_installed().await;
    let providers: Vec<Value> = installed
        .into_iter()
        .filter(|p| p.provides.iter().any(|x| x == "smarthome"))
        .map(|p| {
            json!({
                "id": p.id,
                "name": p.name,
                "version": p.version,
                "enabled": p.enabled,
                "trust_status": p.trust_status,
                "trust_label": p.trust_label,
            })
        })
        .collect();
    let has_enabled = providers
        .iter()
        .any(|p| p.get("enabled").and_then(Value::as_bool) == Some(true));
    Ok(Json(json!({
        "plugin_installed": !providers.is_empty(),
        "plugin_enabled": has_enabled,
        "providers": providers
    })))
}
