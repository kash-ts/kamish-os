use crate::ai::config;
use crate::error::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use uuid::Uuid;

pub const DEFAULT_PERSONA_ID: &str = "default";
pub const DEFAULT_MEMORY_SCOPE: &str = "default";

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct AiPersona {
    pub id: String,
    pub name: String,
    pub memory_scope: String,
    pub system_prompt_addon: String,
    pub voice_override: Option<String>,
    pub is_default: i64,
    pub created_at: String,
    pub updated_at: String,
}

impl AiPersona {
    pub fn builtin_default() -> Self {
        Self {
            id: DEFAULT_PERSONA_ID.into(),
            name: "Камыш".into(),
            memory_scope: DEFAULT_MEMORY_SCOPE.into(),
            system_prompt_addon: String::new(),
            voice_override: None,
            is_default: 1,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpsertPersonaRequest {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub memory_scope: Option<String>,
    #[serde(default)]
    pub system_prompt_addon: String,
    #[serde(default)]
    pub voice_override: Option<String>,
}

#[derive(Clone)]
pub struct PersonaManager {
    db: SqlitePool,
}

impl PersonaManager {
    pub fn new(db: SqlitePool) -> Self {
        Self { db }
    }

    pub async fn ensure_default_seeded(&self) -> AppResult<()> {
        sqlx::query(
            "INSERT OR IGNORE INTO ai_personas (id, name, memory_scope, system_prompt_addon, is_default)
             VALUES ('default', 'Камыш', 'default', '', 1)",
        )
        .execute(&self.db)
        .await?;
        Ok(())
    }

    pub async fn list_personas(&self) -> AppResult<Vec<AiPersona>> {
        self.ensure_default_seeded().await?;
        let rows = sqlx::query_as::<_, AiPersona>(
            "SELECT id, name, memory_scope, system_prompt_addon, voice_override, is_default, created_at, updated_at
             FROM ai_personas ORDER BY is_default DESC, name ASC",
        )
        .fetch_all(&self.db)
        .await?;
        Ok(rows)
    }

    pub async fn get_persona(&self, id: &str) -> AppResult<AiPersona> {
        let clean = id.trim();
        if clean.is_empty() {
            return Err(AppError::BadRequest("Идентификатор персоны пуст".into()));
        }
        sqlx::query_as::<_, AiPersona>(
            "SELECT id, name, memory_scope, system_prompt_addon, voice_override, is_default, created_at, updated_at
             FROM ai_personas WHERE id = ?",
        )
        .bind(clean)
        .fetch_optional(&self.db)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("Персона «{clean}» не найдена")))
    }

    /// Resolve the effective persona for a request, falling back cleanly to `default`.
    pub async fn resolve_persona(
        &self,
        requested_id: Option<&str>,
        configured_active_id: &str,
    ) -> AiPersona {
        let candidates = [
            requested_id.map(str::trim).filter(|s| !s.is_empty()),
            Some(configured_active_id.trim()).filter(|s| !s.is_empty()),
            Some(DEFAULT_PERSONA_ID),
        ];
        for cand in candidates.into_iter().flatten() {
            if let Ok(p) = self.get_persona(cand).await {
                return p;
            }
        }
        AiPersona::builtin_default()
    }

    pub async fn upsert_persona(&self, req: UpsertPersonaRequest) -> AppResult<AiPersona> {
        self.ensure_default_seeded().await?;
        let name = req.name.trim().to_string();
        if name.is_empty() || name.chars().count() > 64 {
            return Err(AppError::BadRequest(
                "Имя персоны должно быть от 1 до 64 символов".into(),
            ));
        }
        let id = req
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(sanitize_slug)
            .unwrap_or_else(|| format!("p_{}", &Uuid::new_v4().simple().to_string()[..12]));
        if id.is_empty() {
            return Err(AppError::BadRequest(
                "Некорректный идентификатор персоны".into(),
            ));
        }

        let is_default = if id == DEFAULT_PERSONA_ID { 1 } else { 0 };
        let memory_scope = if is_default == 1 {
            DEFAULT_MEMORY_SCOPE.to_string()
        } else {
            req.memory_scope
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(sanitize_slug)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| id.clone())
        };
        let addon = req.system_prompt_addon.trim().to_string();
        let voice = req
            .voice_override
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());

        sqlx::query(
            "INSERT INTO ai_personas (id, name, memory_scope, system_prompt_addon, voice_override, is_default)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET
               name = excluded.name,
               memory_scope = CASE WHEN ai_personas.is_default = 1 THEN 'default' ELSE excluded.memory_scope END,
               system_prompt_addon = excluded.system_prompt_addon,
               voice_override = excluded.voice_override,
               updated_at = datetime('now')",
        )
        .bind(&id)
        .bind(&name)
        .bind(&memory_scope)
        .bind(&addon)
        .bind(&voice)
        .bind(is_default)
        .execute(&self.db)
        .await?;

        self.get_persona(&id).await
    }

    pub async fn delete_persona(&self, id: &str) -> AppResult<()> {
        let clean = id.trim();
        if clean == DEFAULT_PERSONA_ID {
            return Err(AppError::BadRequest(
                "Нельзя удалить персону по умолчанию".into(),
            ));
        }
        let existing = self.get_persona(clean).await?;
        if existing.is_default != 0 {
            return Err(AppError::BadRequest(
                "Нельзя удалить персону по умолчанию".into(),
            ));
        }
        sqlx::query("DELETE FROM ai_personas WHERE id = ?")
            .bind(clean)
            .execute(&self.db)
            .await?;

        let mut cfg = config::load_config(&self.db).await;
        if cfg.active_persona_id == clean {
            cfg.active_persona_id = DEFAULT_PERSONA_ID.into();
            config::save_config(&self.db, &cfg).await?;
        }
        Ok(())
    }

    pub async fn activate_persona(&self, id: &str) -> AppResult<AiPersona> {
        let persona = self.get_persona(id).await?;
        let mut cfg = config::load_config(&self.db).await;
        cfg.active_persona_id = persona.id.clone();
        config::save_config(&self.db, &cfg).await?;
        Ok(persona)
    }
}

fn sanitize_slug(raw: &str) -> String {
    raw.trim()
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect::<String>()
        .trim_matches('_')
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::init_pool;

    #[tokio::test]
    async fn persona_crud_protects_default_and_switches_active() {
        let db = init_pool("sqlite::memory:").await.unwrap();
        let mgr = PersonaManager::new(db);

        let list = mgr.list_personas().await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "default");
        assert!(mgr.delete_persona("default").await.is_err());

        let work = mgr
            .upsert_persona(UpsertPersonaRequest {
                id: Some("work".into()),
                name: "Рабочий".into(),
                memory_scope: Some("work_scope".into()),
                system_prompt_addon: "Отвечай предельно деловито.".into(),
                voice_override: Some("aidar".into()),
            })
            .await
            .unwrap();
        assert_eq!(work.memory_scope, "work_scope");

        mgr.activate_persona("work").await.unwrap();
        let resolved = mgr.resolve_persona(None, "work").await;
        assert_eq!(resolved.id, "work");
        assert_eq!(resolved.memory_scope, "work_scope");

        mgr.delete_persona("work").await.unwrap();
        let fallback = mgr.resolve_persona(Some("missing"), "work").await;
        assert_eq!(fallback.id, "default");
    }
}
