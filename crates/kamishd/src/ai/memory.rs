use crate::error::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use uuid::Uuid;

pub const RECENT_CONTEXT_KEEP: usize = 10;
pub const UNSUMMARIZED_BATCH_MIN: usize = 12;
pub const HISTORY_RETAIN_ROWS: i64 = 50;
const MAX_DOSSIER_FACTS: i64 = 12;
const MAX_DOSSIER_SUMMARIES: i64 = 3;
const MAX_FACTS_CHARS: usize = 800;
const MAX_SUMMARIES_CHARS: usize = 600;

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct MemoryFact {
    pub id: String,
    pub memory_scope: String,
    pub category: String,
    pub fact_key: String,
    pub fact_value: String,
    pub confidence: f64,
    pub pinned: i64,
    pub source_session_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct MemorySummary {
    pub id: String,
    pub memory_scope: String,
    pub session_id: String,
    pub summary_text: String,
    pub from_history_id: i64,
    pub to_history_id: i64,
    pub message_count: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct MemoryArchiveEntry {
    pub id: i64,
    pub memory_scope: String,
    pub session_id: String,
    pub role: String,
    pub content: String,
    pub tool_calls_json: Option<String>,
    pub original_created_at: String,
    pub archived_at: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpsertMemoryFactRequest {
    #[serde(default = "default_scope")]
    pub memory_scope: String,
    #[serde(default = "default_category")]
    pub category: String,
    pub fact_key: String,
    pub fact_value: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub source_session_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MemorySnapshot {
    pub memory_scope: String,
    pub facts: Vec<MemoryFact>,
    pub summaries: Vec<MemorySummary>,
    pub archive_count: i64,
}

fn default_scope() -> String {
    "default".into()
}
fn default_category() -> String {
    "note".into()
}

pub(crate) fn normalize_scope(scope: &str) -> String {
    let s = scope.trim();
    if s.is_empty() {
        "default".into()
    } else {
        s.to_string()
    }
}

fn normalize_category(cat: &str) -> &'static str {
    match cat.trim().to_lowercase().as_str() {
        "profile" => "profile",
        "preference" => "preference",
        "home" => "home",
        _ => "note",
    }
}

pub(crate) fn truncate_reply(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[derive(Clone)]
pub struct MemoryManager {
    pub(crate) db: SqlitePool,
}

impl MemoryManager {
    pub fn new(db: SqlitePool) -> Self {
        Self { db }
    }

    pub async fn upsert_fact(&self, req: UpsertMemoryFactRequest) -> AppResult<MemoryFact> {
        let scope = normalize_scope(&req.memory_scope);
        let category = normalize_category(&req.category);
        let key = req.fact_key.trim().to_string();
        let val = req.fact_value.trim().to_string();
        if key.is_empty() || val.is_empty() {
            return Err(AppError::BadRequest(
                "Ключ и значение факта не могут быть пустыми".into(),
            ));
        }
        let id = Uuid::new_v4().to_string();
        let pinned = if req.pinned { 1i64 } else { 0i64 };

        sqlx::query(
            "INSERT INTO ai_memory_facts
             (id, memory_scope, category, fact_key, fact_value, confidence, pinned, source_session_id)
             VALUES (?, ?, ?, ?, ?, 1.0, ?, ?)
             ON CONFLICT(memory_scope, fact_key) DO UPDATE SET
               category = excluded.category,
               fact_value = excluded.fact_value,
               pinned = CASE WHEN excluded.pinned = 1 THEN 1 ELSE ai_memory_facts.pinned END,
               source_session_id = COALESCE(excluded.source_session_id, ai_memory_facts.source_session_id),
               updated_at = datetime('now')",
        )
        .bind(&id)
        .bind(&scope)
        .bind(category)
        .bind(&key)
        .bind(&val)
        .bind(pinned)
        .bind(&req.source_session_id)
        .execute(&self.db)
        .await?;

        sqlx::query_as::<_, MemoryFact>(
            "SELECT id, memory_scope, category, fact_key, fact_value, confidence, pinned, source_session_id, created_at, updated_at
             FROM ai_memory_facts WHERE memory_scope = ? AND fact_key = ?",
        )
        .bind(&scope)
        .bind(&key)
        .fetch_one(&self.db)
        .await
        .map_err(Into::into)
    }

    pub async fn list_facts(&self, memory_scope: &str, limit: i64) -> AppResult<Vec<MemoryFact>> {
        let scope = normalize_scope(memory_scope);
        let rows = sqlx::query_as::<_, MemoryFact>(
            "SELECT id, memory_scope, category, fact_key, fact_value, confidence, pinned, source_session_id, created_at, updated_at
             FROM ai_memory_facts WHERE memory_scope = ?
             ORDER BY pinned DESC, updated_at DESC LIMIT ?",
        )
        .bind(&scope)
        .bind(limit.clamp(1, 200))
        .fetch_all(&self.db)
        .await?;
        Ok(rows)
    }

    pub async fn delete_fact(&self, id: &str) -> AppResult<()> {
        let res = sqlx::query("DELETE FROM ai_memory_facts WHERE id = ?")
            .bind(id.trim())
            .execute(&self.db)
            .await?;
        if res.rows_affected() == 0 {
            return Err(AppError::NotFound("Факт памяти не найден".into()));
        }
        Ok(())
    }

    pub async fn list_summaries(
        &self,
        memory_scope: &str,
        session_id: Option<&str>,
        limit: i64,
    ) -> AppResult<Vec<MemorySummary>> {
        let scope = normalize_scope(memory_scope);
        let rows = if let Some(sid) = session_id.filter(|s| !s.trim().is_empty()) {
            sqlx::query_as::<_, MemorySummary>(
                "SELECT id, memory_scope, session_id, summary_text, from_history_id, to_history_id, message_count, created_at
                 FROM ai_memory_summaries WHERE memory_scope = ? AND session_id = ?
                 ORDER BY to_history_id DESC LIMIT ?",
            )
            .bind(&scope)
            .bind(sid.trim())
            .bind(limit.clamp(1, 50))
            .fetch_all(&self.db)
            .await?
        } else {
            sqlx::query_as::<_, MemorySummary>(
                "SELECT id, memory_scope, session_id, summary_text, from_history_id, to_history_id, message_count, created_at
                 FROM ai_memory_summaries WHERE memory_scope = ?
                 ORDER BY created_at DESC, to_history_id DESC LIMIT ?",
            )
            .bind(&scope)
            .bind(limit.clamp(1, 50))
            .fetch_all(&self.db)
            .await?
        };
        Ok(rows)
    }

    pub async fn get_snapshot(&self, memory_scope: &str) -> AppResult<MemorySnapshot> {
        let scope = normalize_scope(memory_scope);
        let facts = self.list_facts(&scope, 50).await?;
        let summaries = self.list_summaries(&scope, None, 20).await?;
        let archive_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM ai_memory_archive WHERE memory_scope = ?")
                .bind(&scope)
                .fetch_one(&self.db)
                .await
                .unwrap_or(0);
        Ok(MemorySnapshot {
            memory_scope: scope,
            facts,
            summaries,
            archive_count,
        })
    }

    /// Build bounded Tier-1 dossier + Tier-2 summaries block for system prompt injection.
    pub async fn build_memory_prompt_block(&self, memory_scope: &str, session_id: &str) -> String {
        let scope = normalize_scope(memory_scope);
        let mut sections = Vec::new();
        if let Ok(facts) = self.list_facts(&scope, MAX_DOSSIER_FACTS).await {
            if !facts.is_empty() {
                let (mut lines, mut total) = (Vec::new(), 0usize);
                for f in facts {
                    let line = format!("- [{}] {}: {}", f.category, f.fact_key, f.fact_value);
                    let len = line.chars().count();
                    if total + len > MAX_FACTS_CHARS && !lines.is_empty() {
                        break;
                    }
                    total += len;
                    lines.push(line);
                }
                sections.push(format!(
                    "Известные факты о пользователе:\n{}",
                    lines.join("\n")
                ));
            }
        }
        if let Ok(mut sums) = self
            .list_summaries(&scope, Some(session_id), MAX_DOSSIER_SUMMARIES)
            .await
        {
            if !sums.is_empty() {
                sums.reverse();
                let (mut parts, mut total) = (Vec::new(), 0usize);
                for s in sums {
                    let len = s.summary_text.chars().count();
                    if total + len > MAX_SUMMARIES_CHARS && !parts.is_empty() {
                        break;
                    }
                    total += len;
                    parts.push(format!("- {}", s.summary_text));
                }
                sections.push(format!("Конспект прошлых бесед:\n{}", parts.join("\n")));
            }
        }
        sections.join("\n\n")
    }

    /// Offline keyword recall across Tier-1 facts, Tier-2 summaries, and Tier-3 archive.
    pub async fn recall_for_query(&self, memory_scope: &str, query: &str) -> String {
        let scope = normalize_scope(memory_scope);
        let clean = query.trim();
        if clean.is_empty() {
            let facts = self.list_facts(&scope, 5).await.unwrap_or_default();
            if facts.is_empty() {
                return "Пока я ещё ничего не запомнил о тебе.".into();
            }
            let items: Vec<String> = facts.into_iter().map(|f| f.fact_value).collect();
            return truncate_reply(&format!("Вот что я помню: {}.", items.join("; ")), 280);
        }

        let pat = format!("%{clean}%");
        if let Ok(facts) = sqlx::query_as::<_, MemoryFact>(
            "SELECT id, memory_scope, category, fact_key, fact_value, confidence, pinned, source_session_id, created_at, updated_at
             FROM ai_memory_facts WHERE memory_scope = ? AND (fact_key LIKE ? OR fact_value LIKE ?)
             ORDER BY pinned DESC, updated_at DESC LIMIT 3",
        )
        .bind(&scope)
        .bind(&pat)
        .bind(&pat)
        .fetch_all(&self.db)
        .await
        {
            if !facts.is_empty() {
                let items: Vec<String> = facts.into_iter().map(|f| f.fact_value).collect();
                return truncate_reply(&format!("Помню: {}.", items.join("; ")), 280);
            }
        }

        if let Ok(Some(sum)) = sqlx::query_scalar::<_, String>(
            "SELECT summary_text FROM ai_memory_summaries
             WHERE memory_scope = ? AND summary_text LIKE ? ORDER BY to_history_id DESC LIMIT 1",
        )
        .bind(&scope)
        .bind(&pat)
        .fetch_optional(&self.db)
        .await
        {
            return truncate_reply(&format!("Мы обсуждали: {sum}"), 280);
        }

        if let Ok(Some(arch)) = sqlx::query_scalar::<_, String>(
            "SELECT content FROM ai_memory_archive
             WHERE memory_scope = ? AND content LIKE ? ORDER BY id DESC LIMIT 1",
        )
        .bind(&scope)
        .bind(&pat)
        .fetch_optional(&self.db)
        .await
        {
            return truncate_reply(&format!("В архиве нашлось: {arch}"), 280);
        }

        "Я пока не нахожу в памяти упоминаний об этом.".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::init_pool;

    #[tokio::test]
    async fn scope_isolation_dossier_and_transactional_archive() {
        let db = init_pool("sqlite::memory:").await.unwrap();
        let mgr = MemoryManager::new(db.clone());
        mgr.upsert_fact(UpsertMemoryFactRequest {
            memory_scope: "default".into(),
            category: "profile".into(),
            fact_key: "имя".into(),
            fact_value: "Алексей".into(),
            pinned: true,
            source_session_id: None,
        })
        .await
        .unwrap();
        mgr.upsert_fact(UpsertMemoryFactRequest {
            memory_scope: "work".into(),
            category: "note".into(),
            fact_key: "проект".into(),
            fact_value: "Камыш".into(),
            pinned: false,
            source_session_id: None,
        })
        .await
        .unwrap();

        let def_block = mgr.build_memory_prompt_block("default", "s1").await;
        assert!(def_block.contains("Алексей") && !def_block.contains("Камыш"));
        assert!(!mgr
            .recall_for_query("work", "Алексей")
            .await
            .contains("Алексей"));

        for i in 0..70 {
            sqlx::query(
                "INSERT INTO ai_history (memory_scope, session_id, role, content) VALUES ('default', 's1', 'user', ?)",
            )
            .bind(format!("сообщение {i}"))
            .execute(&db)
            .await
            .unwrap();
        }
        assert!(mgr
            .summarize_session_batch(None, "default", "s1")
            .await
            .unwrap());
        assert!(mgr.archive_old_turns("default", "s1").await.unwrap() > 0);
        let remaining: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM ai_history WHERE memory_scope = 'default' AND session_id = 's1'",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert!(remaining >= HISTORY_RETAIN_ROWS);
    }
}
