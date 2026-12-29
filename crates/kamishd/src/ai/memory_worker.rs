use crate::ai::memory::{
    normalize_scope, truncate_reply, MemoryManager, HISTORY_RETAIN_ROWS, RECENT_CONTEXT_KEEP,
    UNSUMMARIZED_BATCH_MIN,
};
use crate::ai::AiOrchestrator;
use crate::error::{AppError, AppResult};
use sqlx::SqlitePool;
use std::collections::HashSet;
use std::sync::Weak;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};
use uuid::Uuid;

const SUMMARY_LLM_TIMEOUT: Duration = Duration::from_secs(15);

impl MemoryManager {
    /// Summarize older unsummarized turns for `(memory_scope, session_id)`.
    /// Returns `Ok(true)` if a summary was produced, `Ok(false)` if below threshold.
    pub async fn summarize_session_batch(
        &self,
        ai: Option<&AiOrchestrator>,
        memory_scope: &str,
        session_id: &str,
    ) -> AppResult<bool> {
        let scope = normalize_scope(memory_scope);
        let rows: Vec<(i64, String, String)> = sqlx::query_as(
            "SELECT id, role, content FROM ai_history
             WHERE memory_scope = ? AND session_id = ? AND summarized = 0
             ORDER BY id ASC",
        )
        .bind(&scope)
        .bind(session_id)
        .fetch_all(&self.db)
        .await?;

        if rows.len() < RECENT_CONTEXT_KEEP + UNSUMMARIZED_BATCH_MIN {
            return Ok(false);
        }
        let end_idx = (rows.len() - RECENT_CONTEXT_KEEP).min(24);
        let batch = &rows[..end_idx];
        let from_id = batch.first().map(|r| r.0).unwrap_or(0);
        let to_id = batch.last().map(|r| r.0).unwrap_or(0);

        let summary_text = match ai {
            Some(orch) => {
                match tokio::time::timeout(SUMMARY_LLM_TIMEOUT, orch.summarize_turns(batch)).await {
                    Ok(Ok(text)) if !text.trim().is_empty() => text.trim().to_string(),
                    Ok(Ok(_)) => extractive_summary(batch),
                    Ok(Err(e)) => return Err(e),
                    Err(_) => {
                        return Err(AppError::Unavailable("Таймаут фоновой суммаризации".into()))
                    }
                }
            }
            None => extractive_summary(batch),
        };

        let mut tx = self.db.begin().await?;
        let sum_id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO ai_memory_summaries
             (id, memory_scope, session_id, summary_text, from_history_id, to_history_id, message_count)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&sum_id)
        .bind(&scope)
        .bind(session_id)
        .bind(&summary_text)
        .bind(from_id)
        .bind(to_id)
        .bind(batch.len() as i64)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            "UPDATE ai_history SET summarized = 1
             WHERE memory_scope = ? AND session_id = ? AND id <= ?",
        )
        .bind(&scope)
        .bind(session_id)
        .bind(to_id)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(true)
    }

    /// Move summarized `ai_history` rows past the 50-row retention window into `ai_memory_archive`
    /// in a single atomic SQLite transaction.
    pub async fn archive_old_turns(
        &self,
        memory_scope: &str,
        session_id: &str,
    ) -> AppResult<usize> {
        let scope = normalize_scope(memory_scope);
        let mut tx = self.db.begin().await?;
        let cutoff_id: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM ai_history
             WHERE memory_scope = ? AND session_id = ?
             ORDER BY id DESC LIMIT 1 OFFSET ?",
        )
        .bind(&scope)
        .bind(session_id)
        .bind(HISTORY_RETAIN_ROWS - 1)
        .fetch_optional(&mut *tx)
        .await?;

        let Some(cutoff) = cutoff_id else {
            tx.rollback().await?;
            return Ok(0);
        };

        let inserted = sqlx::query(
            "INSERT INTO ai_memory_archive
             (memory_scope, session_id, role, content, tool_calls_json, original_created_at)
             SELECT memory_scope, session_id, role, content, tool_calls_json, created_at
             FROM ai_history
             WHERE memory_scope = ? AND session_id = ? AND summarized = 1 AND id < ?
             ORDER BY id ASC",
        )
        .bind(&scope)
        .bind(session_id)
        .bind(cutoff)
        .execute(&mut *tx)
        .await?
        .rows_affected();

        if inserted > 0 {
            sqlx::query(
                "DELETE FROM ai_history
                 WHERE memory_scope = ? AND session_id = ? AND summarized = 1 AND id < ?",
            )
            .bind(&scope)
            .bind(session_id)
            .bind(cutoff)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(inserted as usize)
    }

    pub async fn run_maintenance_cycle(&self, ai: Option<&AiOrchestrator>) -> AppResult<usize> {
        let candidates: Vec<(String, String)> = sqlx::query_as(
            "SELECT memory_scope, session_id FROM ai_history
             GROUP BY memory_scope, session_id
             HAVING SUM(CASE WHEN summarized = 0 THEN 1 ELSE 0 END) >= ? OR COUNT(*) > ?",
        )
        .bind((RECENT_CONTEXT_KEEP + UNSUMMARIZED_BATCH_MIN) as i64)
        .bind(HISTORY_RETAIN_ROWS)
        .fetch_all(&self.db)
        .await?;

        let mut processed = 0usize;
        for (scope, sid) in candidates {
            match self.summarize_session_batch(ai, &scope, &sid).await {
                Ok(true) => processed += 1,
                Ok(false) => {}
                Err(e) => return Err(e),
            }
            if self.archive_old_turns(&scope, &sid).await? > 0 {
                processed += 1;
            }
        }
        Ok(processed)
    }
}

pub fn extractive_summary(rows: &[(i64, String, String)]) -> String {
    let mut seen = HashSet::new();
    let mut snippets = Vec::new();
    for (_, role, content) in rows {
        if role != "user" {
            continue;
        }
        let clean = content.split_whitespace().collect::<Vec<_>>().join(" ");
        if clean.is_empty() || !seen.insert(clean.clone()) {
            continue;
        }
        snippets.push(truncate_reply(&clean, 80));
        if snippets.len() >= 4 {
            break;
        }
    }
    if snippets.is_empty() {
        format!("Краткая сводка {} сообщений диалога.", rows.len())
    } else {
        truncate_reply(&format!("Темы диалога: {}.", snippets.join("; ")), 360)
    }
}

/// Spawn the background Tier-2/Tier-3 summary and archiving worker using `Weak<AiOrchestrator>`.
pub fn spawn_summary_worker(
    weak_ai: Weak<AiOrchestrator>,
    db: SqlitePool,
    cancel: CancellationToken,
) {
    tokio::spawn(async move {
        let mgr = MemoryManager::new(db);
        let mut backoff_idx = 0usize;
        const BACKOFF_SECS: [u64; 4] = [30, 60, 120, 300];
        loop {
            let delay_secs = if backoff_idx == 0 {
                60
            } else {
                BACKOFF_SECS[(backoff_idx - 1).min(BACKOFF_SECS.len() - 1)]
            };
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_secs(delay_secs)) => {}
            }
            if cancel.is_cancelled() {
                break;
            }
            let Some(ai) = weak_ai.upgrade() else {
                break;
            };
            let ai_ref = if backoff_idx >= 2 {
                None
            } else {
                Some(ai.as_ref())
            };
            match mgr.run_maintenance_cycle(ai_ref).await {
                Ok(count) => {
                    if count > 0 {
                        debug!("Memory maintenance processed {count} batches");
                    }
                    backoff_idx = 0;
                }
                Err(e) => {
                    backoff_idx = (backoff_idx + 1).min(BACKOFF_SECS.len());
                    warn!("Memory maintenance deferred (step {backoff_idx}): {e}");
                }
            }
        }
    });
}

impl MemoryManager {
    pub async fn history_scoped(
        &self,
        session_id: Option<&str>,
        memory_scope: Option<&str>,
    ) -> AppResult<Vec<crate::ai::ChatMessage>> {
        let sid = session_id.map(str::trim).filter(|s| !s.is_empty());
        let scope = memory_scope.map(str::trim).filter(|s| !s.is_empty());
        let rows = match (sid, scope) {
            (Some(s), Some(sc)) => {
                sqlx::query_as::<_, crate::ai::ChatMessage>(
                    "SELECT id, session_id, role, content, tool_calls_json, created_at
                     FROM ai_history WHERE session_id = ? AND memory_scope = ?
                     ORDER BY id DESC LIMIT 50",
                )
                .bind(s)
                .bind(sc)
                .fetch_all(&self.db)
                .await?
            }
            (Some(s), None) => {
                sqlx::query_as::<_, crate::ai::ChatMessage>(
                    "SELECT id, session_id, role, content, tool_calls_json, created_at
                     FROM ai_history WHERE session_id = ? ORDER BY id DESC LIMIT 50",
                )
                .bind(s)
                .fetch_all(&self.db)
                .await?
            }
            (None, Some(sc)) => {
                sqlx::query_as::<_, crate::ai::ChatMessage>(
                    "SELECT id, session_id, role, content, tool_calls_json, created_at
                     FROM ai_history WHERE memory_scope = ? ORDER BY id DESC LIMIT 50",
                )
                .bind(sc)
                .fetch_all(&self.db)
                .await?
            }
            (None, None) => {
                sqlx::query_as::<_, crate::ai::ChatMessage>(
                    "SELECT id, session_id, role, content, tool_calls_json, created_at
                     FROM ai_history ORDER BY id DESC LIMIT 50",
                )
                .fetch_all(&self.db)
                .await?
            }
        };
        Ok(rows)
    }

    pub(crate) async fn load_recent_context(
        &self,
        sid: &str,
        memory_scope: &str,
    ) -> Vec<serde_json::Value> {
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT role, content FROM ai_history
             WHERE memory_scope = ? AND session_id = ? AND role IN ('user', 'assistant')
             ORDER BY id DESC LIMIT ?",
        )
        .bind(memory_scope)
        .bind(sid)
        .bind(RECENT_CONTEXT_KEEP as i64)
        .fetch_all(&self.db)
        .await
        .unwrap_or_default();

        rows.into_iter()
            .rev()
            .map(|(role, content)| serde_json::json!({ "role": role, "content": content }))
            .collect()
    }

    pub(crate) async fn insert_history(
        &self,
        memory_scope: &str,
        sid: &str,
        role: &str,
        content: &str,
        tool_calls_json: Option<String>,
    ) {
        let _ = sqlx::query(
            "INSERT INTO ai_history (memory_scope, session_id, role, content, tool_calls_json)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(memory_scope)
        .bind(sid)
        .bind(role)
        .bind(content)
        .bind(tool_calls_json)
        .execute(&self.db)
        .await;
    }
}
