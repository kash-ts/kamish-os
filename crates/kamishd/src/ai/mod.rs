pub mod chunking;
pub mod config;
pub mod config_store;
pub mod error;
pub mod error_sanitize;
pub mod failover;
pub mod local_dispatch;
pub mod local_parser;
pub mod local_parser_rules;
pub mod memory;
pub mod memory_worker;
pub mod pending_actions;
pub mod personas;
pub mod providers;
pub mod providers_sse;
pub mod tools;
pub mod tools_schema;
pub mod validation;

pub use config::{
    AiFailoverStatusView, AiMultiConfig, AiProviderKind, AiProviderStatus, GigaChatConfig,
    GigaChatConfigUpdate, GigaChatStatusView, OpenAiConfig, OpenAiConfigUpdate, OpenAiStatusView,
    ProviderHealthView, UpdateAiConfigRequest,
};
pub use error::{sanitize_secret_text, AiErrorKind, ProviderError};
pub use local_parser::extract_music_source_and_query;
pub use memory::{
    MemoryFact, MemoryManager, MemorySnapshot, MemorySummary, UpsertMemoryFactRequest,
};
pub use pending_actions::{PendingAction, PendingActionsManager, SchedulePendingRequest};
pub use personas::{AiPersona, PersonaManager, UpsertPersonaRequest};
pub use tools::{execute_tool, execute_tool_with_deps, ToolDeps};
pub use tools_schema::{gigachat_functions_schema, openai_tools_schema};
pub use validation::{execute_tool_validated, is_dangerous_device_target, validate_tool_call};

use crate::error::{AppError, AppResult};
use crate::AppState;
use failover::{AttemptTarget, FailoverController};
use local_dispatch::{
    assemble_system_prompt, build_runtime_context, sanitize_voice_response, try_tier1_local,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::SqlitePool;
use std::collections::HashSet;
use std::sync::{Arc, Weak};
use std::time::Instant;
use tokio::sync::{mpsc, Mutex, Notify};
use tokio_util::sync::CancellationToken;
use tracing::warn;
use uuid::Uuid;

pub(crate) const SYSTEM_PROMPT: &str = include_str!("system_prompt");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallRecord {
    pub tool: String,
    pub success: bool,
    pub result: Value,
}

#[derive(Debug, Clone, Serialize)]
pub struct AiResponse {
    pub session_id: String,
    pub response: String,
    pub source: &'static str, // "local_parser" | "openai_api" | "gigachat"
    pub tool_calls: Vec<ToolCallRecord>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AiStreamEvent {
    Chunk { delta: String },
    ToolCall(ToolCallRecord),
    Done(AiResponse),
    Error { message: String },
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct ChatMessage {
    pub id: i64,
    pub session_id: String,
    pub role: String,
    pub content: String,
    pub tool_calls_json: Option<String>,
    pub created_at: String,
}

pub struct AiOrchestrator {
    db: SqlitePool,
    failover: Mutex<FailoverController>,
    providers: providers::ProviderRuntime,
    memory: MemoryManager,
    pending: PendingActionsManager,
    personas: PersonaManager,
    pending_notify: Arc<Notify>,
}

impl AiOrchestrator {
    pub fn new(db: SqlitePool) -> Self {
        Self {
            memory: MemoryManager::new(db.clone()),
            pending: PendingActionsManager::new(db.clone()),
            personas: PersonaManager::new(db.clone()),
            db,
            failover: Mutex::new(FailoverController::new()),
            providers: providers::ProviderRuntime::new(),
            pending_notify: Arc::new(Notify::new()),
        }
    }

    pub fn memory(&self) -> &MemoryManager {
        &self.memory
    }

    pub fn pending(&self) -> &PendingActionsManager {
        &self.pending
    }

    pub fn personas(&self) -> &PersonaManager {
        &self.personas
    }

    pub fn spawn_workers(
        &self,
        self_weak: Weak<AiOrchestrator>,
        deps: ToolDeps,
        cancel: CancellationToken,
    ) {
        memory_worker::spawn_summary_worker(self_weak, deps.db.clone(), cancel.clone());
        pending_actions::spawn_pending_worker(deps, Arc::clone(&self.pending_notify), cancel);
    }

    async fn load_synced_config(&self) -> AiMultiConfig {
        let cfg = config::load_config(&self.db).await;
        let reset = self.failover.lock().await.sync_config(&cfg);
        if reset {
            self.providers.clear_caches().await;
        }
        cfg
    }

    pub async fn get_status(&self) -> AiProviderStatus {
        let cfg = self.load_synced_config().await;
        let fo_view = self.failover.lock().await.status_view(&cfg, Instant::now());
        config::build_status(&cfg, fo_view)
    }

    pub async fn set_config(&self, req: UpdateAiConfigRequest) -> AppResult<AiProviderStatus> {
        let mut cfg = config::load_config(&self.db).await;
        config::apply_config_update(&mut cfg, req);
        config::save_config(&self.db, &cfg).await?;
        self.providers.clear_caches().await;
        let fo_view = {
            let mut fc = self.failover.lock().await;
            fc.force_reset();
            fc.sync_config(&cfg);
            fc.status_view(&cfg, Instant::now())
        };
        Ok(config::build_status(&cfg, fo_view))
    }

    pub async fn history(
        &self,
        _state: &AppState,
        session_id: Option<&str>,
    ) -> AppResult<Vec<ChatMessage>> {
        self.history_scoped(session_id, None).await
    }

    pub async fn history_scoped(
        &self,
        session_id: Option<&str>,
        memory_scope: Option<&str>,
    ) -> AppResult<Vec<ChatMessage>> {
        self.memory.history_scoped(session_id, memory_scope).await
    }

    pub async fn ask(
        &self,
        prompt: &str,
        session_id: Option<&str>,
        state: &AppState,
    ) -> AppResult<AiResponse> {
        self.ask_with_persona(prompt, session_id, None, state).await
    }

    pub async fn ask_with_persona(
        &self,
        prompt: &str,
        session_id: Option<&str>,
        persona_id: Option<&str>,
        state: &AppState,
    ) -> AppResult<AiResponse> {
        let (tx, mut rx) = mpsc::channel(64);
        tokio::spawn(async move { while rx.recv().await.is_some() {} });
        self.ask_stream_with_persona(prompt, session_id, persona_id, state, tx)
            .await
    }

    pub async fn ask_stream(
        &self,
        prompt: &str,
        session_id: Option<&str>,
        state: &AppState,
        tx: mpsc::Sender<AiStreamEvent>,
    ) -> AppResult<AiResponse> {
        self.ask_stream_with_persona(prompt, session_id, None, state, tx)
            .await
    }

    pub async fn ask_stream_with_persona(
        &self,
        prompt: &str,
        session_id: Option<&str>,
        persona_id: Option<&str>,
        state: &AppState,
        tx: mpsc::Sender<AiStreamEvent>,
    ) -> AppResult<AiResponse> {
        let clean = prompt.trim();
        if clean.is_empty() {
            return Err(AppError::BadRequest("Запрос не может быть пустым".into()));
        }
        let sid = session_id
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        let cfg = self.load_synced_config().await;
        // Resolve persona -> memory_scope BEFORE Tier-1 dispatch so all state stays scoped.
        let persona = self
            .personas
            .resolve_persona(persona_id, &cfg.active_persona_id)
            .await;
        let scope = persona.memory_scope.as_str();

        let history_ctx = self.memory.load_recent_context(&sid, scope).await;
        self.memory
            .insert_history(scope, &sid, "user", clean, None)
            .await;

        // Tier 1: Fast deterministic local parser (works offline)
        if let Some((reply, tool_calls)) = try_tier1_local(
            clean,
            &sid,
            scope,
            &self.memory,
            &self.pending,
            &self.pending_notify,
            state,
        )
        .await?
        {
            for tc in &tool_calls {
                let _ = tx.send(AiStreamEvent::ToolCall(tc.clone())).await;
            }
            let _ = tx
                .send(AiStreamEvent::Chunk {
                    delta: reply.clone(),
                })
                .await;
            let tc_json = serde_json::to_string(&tool_calls).ok();
            self.memory
                .insert_history(scope, &sid, "assistant", &reply, tc_json)
                .await;
            let resp = AiResponse {
                session_id: sid,
                response: reply,
                source: "local_parser",
                tool_calls,
            };
            let _ = tx.send(AiStreamEvent::Done(resp.clone())).await;
            return Ok(resp);
        }

        // Tier 2: Cloud LLM with failover, key/model rotation, memory dossier, and validation
        let runtime_ctx = build_runtime_context(state).await;
        let memory_block = self.memory.build_memory_prompt_block(scope, &sid).await;
        let sys_prompt = assemble_system_prompt(&persona, &memory_block, &runtime_ctx);

        let mut tried: Vec<AttemptTarget> = Vec::new();
        let mut skip_providers: HashSet<AiProviderKind> = HashSet::new();
        let mut last_err: Option<error::ProviderError> = None;

        loop {
            let target = {
                let mut fc = self.failover.lock().await;
                fc.next_target(&cfg, &tried, &skip_providers, Instant::now())
            };
            let Some(target) = target else {
                break;
            };

            let res = match target.provider {
                AiProviderKind::Openai => {
                    self.providers
                        .call_openai_stream(
                            &cfg.openai,
                            &target,
                            &sys_prompt,
                            &history_ctx,
                            clean,
                            state,
                            &tx,
                        )
                        .await
                }
                AiProviderKind::Gigachat => {
                    self.providers
                        .call_gigachat_stream(
                            &cfg.gigachat,
                            &target,
                            &sid,
                            &sys_prompt,
                            &history_ctx,
                            clean,
                            state,
                            &tx,
                        )
                        .await
                }
            };

            match res {
                Ok((raw_reply, executed)) => {
                    self.failover.lock().await.record_success(&target);
                    let reply_text = sanitize_voice_response(&raw_reply);
                    let source_tag = match target.provider {
                        AiProviderKind::Openai => "openai_api",
                        AiProviderKind::Gigachat => "gigachat",
                    };
                    let tc_json = serde_json::to_string(&executed).ok();
                    self.memory
                        .insert_history(scope, &sid, "assistant", &reply_text, tc_json)
                        .await;
                    let resp = AiResponse {
                        session_id: sid,
                        response: reply_text,
                        source: source_tag,
                        tool_calls: executed,
                    };
                    let _ = tx.send(AiStreamEvent::Done(resp.clone())).await;
                    return Ok(resp);
                }
                Err(err) => {
                    warn!("AI provider attempt failed: {}", err.safe_summary());
                    let trip =
                        self.failover
                            .lock()
                            .await
                            .record_failure(&target, &err, Instant::now());
                    if !err.kind.should_failover_provider() {
                        return Err(AppError::from(err));
                    }
                    if trip {
                        skip_providers.insert(target.provider);
                    }
                    tried.push(target);
                    last_err = Some(err);
                }
            }
        }

        if let Some(err) = last_err {
            return Err(AppError::from(err));
        }
        let no_keys =
            cfg.openai.effective_keys().is_empty() && cfg.gigachat.effective_keys().is_empty();
        if no_keys {
            Err(AppError::Unavailable(
                "AI-провайдер не настроен, а команда не распознана локальным парсером".into(),
            ))
        } else {
            Err(AppError::Unavailable(
                "Облачный сервис временно недоступен. Попробуйте чуть позже.".into(),
            ))
        }
    }

    pub(crate) async fn summarize_turns(
        &self,
        turns: &[(i64, String, String)],
    ) -> AppResult<String> {
        let cfg = self.load_synced_config().await;
        let target = {
            let mut fc = self.failover.lock().await;
            fc.next_target(&cfg, &[], &HashSet::new(), Instant::now())
        }
        .ok_or_else(|| AppError::Unavailable("Нет доступного LLM для конспекта".into()))?;

        let transcript: String = turns
            .iter()
            .map(|(_, role, content)| format!("{role}: {content}"))
            .collect::<Vec<_>>()
            .join("\n");

        match self
            .providers
            .complete_summary_text(&cfg, &target, &transcript)
            .await
        {
            Ok(txt) => {
                self.failover.lock().await.record_success(&target);
                Ok(txt)
            }
            Err(err) => {
                self.failover
                    .lock()
                    .await
                    .record_failure(&target, &err, Instant::now());
                Err(AppError::from(err))
            }
        }
    }
}
