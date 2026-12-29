use crate::error::AppResult;
use crate::system::updater;
use axum::Json;
use serde_json::{json, Value};

pub async fn update_check() -> AppResult<Json<Value>> {
    let res = updater::check_for_updates().await?;
    Ok(Json(serde_json::to_value(res).unwrap_or(json!({}))))
}

pub async fn update_apply() -> AppResult<Json<Value>> {
    let res = updater::apply_update().await?;
    Ok(Json(serde_json::to_value(res).unwrap_or(json!({}))))
}

pub async fn update_rollback() -> AppResult<Json<Value>> {
    let res = updater::rollback_update().await?;
    Ok(Json(serde_json::to_value(res).unwrap_or(json!({}))))
}
