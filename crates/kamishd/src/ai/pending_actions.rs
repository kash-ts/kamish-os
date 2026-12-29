use crate::ai::error::sanitize_secret_text;
use crate::ai::tools::{execute_tool_with_deps, ToolDeps};
use crate::ai::validation::{is_dangerous_device_target, is_heating_appliance_target};
use crate::error::{AppError, AppResult};
use crate::events::EventBus;
use chrono::{Duration as ChronoDuration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use tracing::warn;
use uuid::Uuid;

pub const DEFAULT_GRACE_WINDOW_SECS: i64 = 300;
const SELECT_COLS: &str = "id, memory_scope, session_id, tool_name, arguments_json, description_ru,
    execute_at, expires_at, execute_at_ms, expires_at_ms, status, attempts, last_error, created_at, resolved_at";

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct PendingAction {
    pub id: String,
    pub memory_scope: String,
    pub session_id: Option<String>,
    pub tool_name: String,
    pub arguments_json: String,
    pub description_ru: String,
    pub execute_at: String,
    pub expires_at: String,
    pub execute_at_ms: i64,
    pub expires_at_ms: i64,
    pub status: String,
    pub attempts: i64,
    pub last_error: Option<String>,
    pub created_at: String,
    pub resolved_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SchedulePendingRequest {
    pub memory_scope: String,
    pub session_id: Option<String>,
    pub tool_name: String,
    pub arguments: Value,
    pub description_ru: String,
    pub delay_secs: i64,
    pub grace_secs: Option<i64>,
}

pub fn check_deferred_safety(tool_name: &str, args: &Value, description_ru: &str) -> AppResult<()> {
    let target = [
        args.get("device").and_then(|v| v.as_str()).unwrap_or(""),
        args.get("name").and_then(|v| v.as_str()).unwrap_or(""),
        args.get("room").and_then(|v| v.as_str()).unwrap_or(""),
        args.get("scene").and_then(|v| v.as_str()).unwrap_or(""),
        args.get("query").and_then(|v| v.as_str()).unwrap_or(""),
        description_ru,
    ]
    .join(" ");
    if is_dangerous_device_target(&target) {
        return Err(AppError::BadRequest(
            "Отложенное управление замками, дверями, гаражом и воротами запрещено.".into(),
        ));
    }
    let desc_low = description_ru.trim().to_lowercase();
    let turning_on = match tool_name {
        "set_smart_device_power" | "control_smart_device" | "set_room_power" => {
            args.get("on").and_then(|v| v.as_bool()).unwrap_or(true)
        }
        "set_smart_device_brightness" => {
            args.get("percent").and_then(|v| v.as_u64()).unwrap_or(0) > 0
        }
        "activate_smart_scene" => true,
        "play_music" => {
            let starts_on = ["включи ", "зажги ", "запусти "]
                .iter()
                .any(|p| desc_low.starts_with(p));
            let explicit_media = [
                "песн",
                "музык",
                "трек",
                "радио",
                "альбом",
                "плейлист",
                "клип",
            ]
            .iter()
            .any(|m| desc_low.contains(m));
            starts_on && !explicit_media
        }
        _ => false,
    };
    if turning_on && is_heating_appliance_target(&target) {
        return Err(AppError::BadRequest(
            "Отложенное включение нагревательных и кухонных приборов запрещено.".into(),
        ));
    }
    Ok(())
}

#[derive(Clone)]
pub struct PendingActionsManager {
    db: SqlitePool,
}

impl PendingActionsManager {
    pub fn new(db: SqlitePool) -> Self {
        Self { db }
    }

    pub async fn schedule_action(
        &self,
        req: SchedulePendingRequest,
        events: Option<&EventBus>,
    ) -> AppResult<PendingAction> {
        check_deferred_safety(&req.tool_name, &req.arguments, &req.description_ru)?;
        if req.delay_secs < 1 {
            return Err(AppError::BadRequest(
                "Задержка отложенного действия должна быть не менее 1 секунды".into(),
            ));
        }
        let now = Utc::now();
        let exec_at = now + ChronoDuration::seconds(req.delay_secs);
        let grace = req.grace_secs.unwrap_or(DEFAULT_GRACE_WINDOW_SECS).max(1);
        let exp_at = exec_at + ChronoDuration::seconds(grace);
        let id = Uuid::new_v4().to_string();
        let scope = if req.memory_scope.trim().is_empty() {
            "default"
        } else {
            req.memory_scope.trim()
        };
        let args_json = serde_json::to_string(&req.arguments).unwrap_or_else(|_| "{}".into());

        sqlx::query(
            "INSERT INTO ai_pending_actions
             (id, memory_scope, session_id, tool_name, arguments_json, description_ru,
              execute_at, expires_at, execute_at_ms, expires_at_ms, status)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'pending')",
        )
        .bind(&id)
        .bind(scope)
        .bind(&req.session_id)
        .bind(&req.tool_name)
        .bind(&args_json)
        .bind(req.description_ru.trim())
        .bind(exec_at.to_rfc3339())
        .bind(exp_at.to_rfc3339())
        .bind(exec_at.timestamp_millis())
        .bind(exp_at.timestamp_millis())
        .execute(&self.db)
        .await?;

        let action = self.get_action(&id).await?;
        if let Some(bus) = events {
            bus.emit(
                "ai_pending_action_scheduled",
                json!({
                    "id": action.id,
                    "memory_scope": action.memory_scope,
                    "description_ru": action.description_ru,
                    "execute_at": action.execute_at,
                }),
            );
        }
        Ok(action)
    }

    pub async fn get_action(&self, id: &str) -> AppResult<PendingAction> {
        let sql = format!("SELECT {SELECT_COLS} FROM ai_pending_actions WHERE id = ?");
        sqlx::query_as::<_, PendingAction>(&sql)
            .bind(id.trim())
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(|| AppError::NotFound("Отложенное действие не найдено".into()))
    }

    pub async fn list_actions(&self, memory_scope: Option<&str>) -> AppResult<Vec<PendingAction>> {
        if let Some(scope) = memory_scope.filter(|s| !s.trim().is_empty()) {
            let sql = format!(
                "SELECT {SELECT_COLS} FROM ai_pending_actions WHERE memory_scope = ? ORDER BY execute_at_ms DESC LIMIT 100"
            );
            Ok(sqlx::query_as::<_, PendingAction>(&sql)
                .bind(scope.trim())
                .fetch_all(&self.db)
                .await?)
        } else {
            let sql = format!(
                "SELECT {SELECT_COLS} FROM ai_pending_actions ORDER BY execute_at_ms DESC LIMIT 100"
            );
            Ok(sqlx::query_as::<_, PendingAction>(&sql)
                .fetch_all(&self.db)
                .await?)
        }
    }

    pub async fn cancel_action(&self, id: &str) -> AppResult<()> {
        let res = sqlx::query(
            "UPDATE ai_pending_actions SET status = 'cancelled', resolved_at = datetime('now')
             WHERE id = ? AND status = 'pending'",
        )
        .bind(id.trim())
        .execute(&self.db)
        .await?;
        if res.rows_affected() == 0 {
            let _ = self.get_action(id).await?;
            return Err(AppError::BadRequest(
                "Отложенное действие уже завершено или отменено".into(),
            ));
        }
        Ok(())
    }

    /// Reconcile stale `'executing'` rows left behind after an unexpected daemon restart.
    pub async fn recover_stale_executing(&self, deps: &ToolDeps) -> AppResult<usize> {
        let sql =
            format!("SELECT {SELECT_COLS} FROM ai_pending_actions WHERE status = 'executing'");
        let stale = sqlx::query_as::<_, PendingAction>(&sql)
            .fetch_all(&self.db)
            .await?;
        let now_ms = Utc::now().timestamp_millis();
        let mut recovered = 0usize;
        for row in stale {
            if now_ms > row.expires_at_ms {
                self.expire_to_reminder(&row, deps).await?;
            } else {
                sqlx::query("UPDATE ai_pending_actions SET status = 'pending' WHERE id = ?")
                    .bind(&row.id)
                    .execute(&self.db)
                    .await?;
            }
            recovered += 1;
        }
        Ok(recovered)
    }

    /// Claim and process all due pending actions (`execute_at_ms <= now_ms`).
    pub async fn process_due_actions(&self, deps: &ToolDeps) -> AppResult<usize> {
        let now_ms = Utc::now().timestamp_millis();
        let sql = format!(
            "SELECT {SELECT_COLS} FROM ai_pending_actions
             WHERE status = 'pending' AND execute_at_ms <= ? ORDER BY execute_at_ms ASC LIMIT 20"
        );
        let due = sqlx::query_as::<_, PendingAction>(&sql)
            .bind(now_ms)
            .fetch_all(&self.db)
            .await?;

        let mut handled = 0usize;
        for row in due {
            let claimed = sqlx::query(
                "UPDATE ai_pending_actions SET status = 'executing', attempts = attempts + 1
                 WHERE id = ? AND status = 'pending'",
            )
            .bind(&row.id)
            .execute(&self.db)
            .await?
            .rows_affected();
            if claimed != 1 {
                continue;
            }
            handled += 1;

            let args: Value =
                serde_json::from_str(&row.arguments_json).unwrap_or_else(|_| json!({}));
            if let Err(err) = check_deferred_safety(&row.tool_name, &args, &row.description_ru) {
                let safe_err = sanitize_secret_text(&err.to_string(), &[]);
                self.mark_failed(&row, "blocked_safety", &safe_err, deps)
                    .await?;
                continue;
            }
            if now_ms > row.expires_at_ms {
                self.expire_to_reminder(&row, deps).await?;
                continue;
            }
            let record = execute_tool_with_deps(&row.tool_name, args, deps).await;
            if record.success && record.result.get("error").is_none() {
                sqlx::query(
                    "UPDATE ai_pending_actions
                     SET status = 'executed', last_error = NULL, resolved_at = datetime('now')
                     WHERE id = ?",
                )
                .bind(&row.id)
                .execute(&self.db)
                .await?;
                deps.events.emit(
                    "ai_pending_action_executed",
                    json!({ "id": row.id, "tool": row.tool_name, "memory_scope": row.memory_scope }),
                );
            } else {
                let raw_err = record
                    .result
                    .get("error")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Ошибка выполнения отложенного действия");
                let safe_err = sanitize_secret_text(raw_err, &[]);
                self.mark_failed(&row, "failed", &safe_err, deps).await?;
            }
        }
        Ok(handled)
    }

    async fn mark_failed(
        &self,
        row: &PendingAction,
        status: &str,
        safe_err: &str,
        deps: &ToolDeps,
    ) -> AppResult<()> {
        sqlx::query(
            "UPDATE ai_pending_actions SET status = ?, last_error = ?, resolved_at = datetime('now') WHERE id = ?",
        )
        .bind(status)
        .bind(safe_err)
        .bind(&row.id)
        .execute(&self.db)
        .await?;
        deps.events.emit(
            "ai_pending_action_failed",
            json!({ "id": row.id, "tool": row.tool_name, "error": safe_err, "memory_scope": row.memory_scope }),
        );
        Ok(())
    }

    async fn expire_to_reminder(&self, row: &PendingAction, deps: &ToolDeps) -> AppResult<()> {
        let text = format!("Просроченное действие: {}", row.description_ru);
        let now_rfc3339 = Utc::now().to_rfc3339();
        let _ = deps
            .scheduler
            .create_reminder(&text, None, Some(&now_rfc3339))
            .await?;
        sqlx::query(
            "UPDATE ai_pending_actions
             SET status = 'converted_to_reminder', last_error = 'Истёк срок выполнения', resolved_at = datetime('now')
             WHERE id = ?",
        )
        .bind(&row.id)
        .execute(&self.db)
        .await?;
        deps.events.emit(
            "ai_pending_action_expired",
            json!({ "id": row.id, "description_ru": row.description_ru, "memory_scope": row.memory_scope }),
        );
        Ok(())
    }
}

/// Spawn the background pending-actions executor loop using non-cyclic `ToolDeps`.
pub fn spawn_pending_worker(deps: ToolDeps, notify: Arc<Notify>, cancel: CancellationToken) {
    tokio::spawn(async move {
        let mgr = PendingActionsManager::new(deps.db.clone());
        if let Err(e) = mgr.recover_stale_executing(&deps).await {
            warn!("Pending actions crash recovery failed: {e}");
        }
        loop {
            if let Err(e) = mgr.process_due_actions(&deps).await {
                warn!("Pending actions tick failed: {e}");
            }
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = notify.notified() => {},
                _ = tokio::time::sleep(Duration::from_secs(2)) => {},
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::AudioManager;
    use crate::db::init_pool;
    use crate::scheduler::SchedulerService;
    use std::sync::Weak;

    fn test_deps(db: SqlitePool) -> ToolDeps {
        let events = EventBus::default();
        let audio = Arc::new(AudioManager::new(events.clone()));
        let scheduler = SchedulerService::new(db.clone(), audio, events.clone());
        ToolDeps {
            db,
            events,
            scheduler,
            smarthome: Weak::new(),
            audio: Weak::new(),
            music: Weak::new(),
        }
    }

    #[tokio::test]
    async fn blocks_dangerous_targets_and_converts_expired_actions_to_reminders() {
        let db = init_pool("sqlite::memory:").await.unwrap();
        let mgr = PendingActionsManager::new(db.clone());
        let deps = test_deps(db.clone());

        for (tool, dev, desc) in [
            (
                "set_smart_device_power",
                "гаражные ворота",
                "открой гаражные ворота",
            ),
            ("set_smart_device_power", "духовка", "включи духовку"),
            ("play_music", "плиту", "включи плиту"),
        ] {
            let args = if tool == "play_music" {
                json!({ "query": dev })
            } else {
                json!({ "device": dev, "on": true })
            };
            let req = SchedulePendingRequest {
                memory_scope: "default".into(),
                session_id: None,
                tool_name: tool.into(),
                arguments: args,
                description_ru: desc.into(),
                delay_secs: 60,
                grace_secs: None,
            };
            assert!(mgr.schedule_action(req, None).await.is_err());
        }
        assert!(check_deferred_safety(
            "play_music",
            &json!({ "query": "песня про плиту" }),
            "включи песню про плиту"
        )
        .is_ok());

        let past_ms = (Utc::now() - ChronoDuration::seconds(600)).timestamp_millis();
        let past_rfc = (Utc::now() - ChronoDuration::seconds(600)).to_rfc3339();
        sqlx::query(
            "INSERT INTO ai_pending_actions
             (id, memory_scope, tool_name, arguments_json, description_ru, execute_at, expires_at, execute_at_ms, expires_at_ms, status)
             VALUES ('exp1', 'default', 'set_volume', '{\"volume\":20}', 'уменьшить громкость', ?, ?, ?, ?, 'pending')",
        )
        .bind(&past_rfc).bind(&past_rfc).bind(past_ms - 1000).bind(past_ms)
        .execute(&db).await.unwrap();

        assert_eq!(mgr.process_due_actions(&deps).await.unwrap(), 1);
        assert_eq!(
            mgr.get_action("exp1").await.unwrap().status,
            "converted_to_reminder"
        );
        let rems = deps.scheduler.list_reminders().await.unwrap();
        assert_eq!(rems.len(), 1);
        assert!(chrono::DateTime::parse_from_rfc3339(&rems[0].trigger_at).is_ok());
    }
}
