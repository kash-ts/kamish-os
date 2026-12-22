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
