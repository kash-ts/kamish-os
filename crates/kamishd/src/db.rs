use crate::error::AppResult;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::SqlitePool;
use std::str::FromStr;

const SCHEMA_SQL: &str = include_str!("../../../database/schema.sql");

pub async fn init_pool(database_url: &str) -> AppResult<SqlitePool> {
    if let Some(path_part) = database_url.strip_prefix("sqlite://") {
        let path_only = path_part.split('?').next().unwrap_or(path_part);
        if path_only != ":memory:" && !path_only.is_empty() {
            if let Some(parent) = std::path::Path::new(path_only).parent() {
                let _ = tokio::fs::create_dir_all(parent).await;
            }
        }
    }

    let opts = SqliteConnectOptions::from_str(database_url)?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(std::time::Duration::from_secs(5));

    let pool = SqlitePoolOptions::new()
        .max_connections(8)
        .connect_with(opts)
        .await?;

    sqlx::raw_sql(SCHEMA_SQL).execute(&pool).await?;
    ensure_smarthome_v4_columns(&pool).await?;
    ensure_ai_v7_columns(&pool).await?;
    Ok(pool)
}

async fn ensure_smarthome_v4_columns(pool: &SqlitePool) -> AppResult<()> {
    let cols: Vec<(i64, String, String, i64, Option<String>, i64)> =
        sqlx::query_as("PRAGMA table_info(smarthome_devices)")
            .fetch_all(pool)
            .await?;
    let names: std::collections::HashSet<&str> = cols.iter().map(|c| c.1.as_str()).collect();
    if !names.contains("room") {
        sqlx::query("ALTER TABLE smarthome_devices ADD COLUMN room TEXT NOT NULL DEFAULT ''")
            .execute(pool)
            .await?;
    }
    if !names.contains("aliases_json") {
        sqlx::query(
            "ALTER TABLE smarthome_devices ADD COLUMN aliases_json TEXT NOT NULL DEFAULT '[]'",
        )
        .execute(pool)
        .await?;
    }
    if !names.contains("configured") {
        sqlx::query(
            "ALTER TABLE smarthome_devices ADD COLUMN configured INTEGER NOT NULL DEFAULT 0",
        )
        .execute(pool)
        .await?;
    }
    Ok(())
}

pub async fn ensure_ai_v7_columns(pool: &SqlitePool) -> AppResult<()> {
    let cols: Vec<(i64, String, String, i64, Option<String>, i64)> =
        sqlx::query_as("PRAGMA table_info(ai_history)")
            .fetch_all(pool)
            .await?;
    let names: std::collections::HashSet<&str> = cols.iter().map(|c| c.1.as_str()).collect();
    if !names.contains("memory_scope") {
        sqlx::query(
            "ALTER TABLE ai_history ADD COLUMN memory_scope TEXT NOT NULL DEFAULT 'default'",
        )
        .execute(pool)
        .await?;
    }
    if !names.contains("summarized") {
        sqlx::query("ALTER TABLE ai_history ADD COLUMN summarized INTEGER NOT NULL DEFAULT 0")
            .execute(pool)
            .await?;
    }
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_ai_history_scope_session ON ai_history(memory_scope, session_id, id)",
    )
    .execute(pool)
    .await?;
    sqlx::query(
        "INSERT OR IGNORE INTO ai_personas (id, name, memory_scope, system_prompt_addon, is_default)
         VALUES ('default', 'Камыш', 'default', '', 1)",
    )
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn get_kv(pool: &SqlitePool, key: &str) -> Option<String> {
    match sqlx::query_scalar::<_, String>("SELECT value FROM kv_state WHERE key = ?")
        .bind(key)
        .fetch_optional(pool)
        .await
    {
        Ok(val) => val,
        Err(e) => {
            tracing::warn!(key, "Failed to read kv_state: {e}");
            None
        }
    }
}

pub async fn set_kv(pool: &SqlitePool, key: &str, value: &str) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO kv_state (key, value, updated_at) VALUES (?, ?, datetime('now'))
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = datetime('now')",
    )
    .bind(key)
    .bind(value)
    .execute(pool)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn init_pool_sets_v7_and_seeds_default_persona() {
        let pool = init_pool("sqlite::memory:").await.unwrap();
        let ver: i64 = sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(ver, 7);

        let persona: (String, String, i64) = sqlx::query_as(
            "SELECT name, memory_scope, is_default FROM ai_personas WHERE id = 'default'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(persona.0, "Камыш");
        assert_eq!(persona.1, "default");
        assert_eq!(persona.2, 1);
    }

    #[tokio::test]
    async fn migrates_v6_ai_history_preserving_rows() {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        let url = format!("sqlite://{}", tmp.path().to_string_lossy());

        let legacy_pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::from_str(&url)
                    .unwrap()
                    .create_if_missing(true),
            )
            .await
            .unwrap();
        sqlx::raw_sql(
            "CREATE TABLE ai_history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                session_id TEXT NOT NULL,
                role TEXT NOT NULL,
                content TEXT NOT NULL,
                tool_calls_json TEXT,
                created_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            INSERT INTO ai_history (session_id, role, content) VALUES ('s1', 'user', 'привет');
            PRAGMA user_version = 6;",
        )
        .execute(&legacy_pool)
        .await
        .unwrap();
        legacy_pool.close().await;

        let migrated = init_pool(&url).await.unwrap();
        let ver: i64 = sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&migrated)
            .await
            .unwrap();
        assert_eq!(ver, 7);

        let row: (String, String, String, i64) = sqlx::query_as(
            "SELECT session_id, content, memory_scope, summarized FROM ai_history WHERE session_id = 's1'",
        )
        .fetch_one(&migrated)
        .await
        .unwrap();
        assert_eq!(row.0, "s1");
        assert_eq!(row.1, "привет");
        assert_eq!(row.2, "default");
        assert_eq!(row.3, 0);
    }
}
