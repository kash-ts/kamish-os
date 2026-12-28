use crate::db::{get_kv, set_kv};
use crate::error::{AppError, AppResult};
use crate::smarthome::discovery::mask_id;
use crate::system::collect_hardware_status;
use crate::AppState;
use futures_util::StreamExt;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::time::Duration;
use tokio::sync::{mpsc, Mutex};
use tracing::{debug, warn};
use uuid::Uuid;

const KV_AI_PROVIDER_CFG: &str = "ai:provider_config";
const KV_AI_OPENAI_CFG: &str = "ai:openai_config";
const GIGACHAT_OAUTH_URL: &str = "https://ngw.devices.sberbank.ru:9443/api/v2/oauth";
const GIGACHAT_CHAT_URL: &str = "https://gigachat.devices.sberbank.ru/api/v1/chat/completions";
const GIGACHAT_FALLBACK_CHAT_URL: &str = "https://api.giga.chat/v1/chat/completions";
const MAX_HISTORY_CONTEXT: i64 = 10;
const MAX_TOOL_STEPS: usize = 3;
const MAX_CONTEXT_DEVICES: usize = 25;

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

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AiProviderKind {
    #[default]
    Openai,
    Gigachat,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenAiConfig {
    #[serde(default = "default_base_url")]
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "default_model")]
    pub model: String,
}

impl Default for OpenAiConfig {
    fn default() -> Self {
        Self {
            base_url: default_base_url(),
            api_key: String::new(),
            model: default_model(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GigaChatConfig {
    #[serde(default)]
    pub auth_key: String,
    #[serde(default = "default_gigachat_scope")]
    pub scope: String,
    #[serde(default = "default_gigachat_model")]
    pub model: String,
    #[serde(default)]
    pub insecure_tls: bool,
}

impl Default for GigaChatConfig {
    fn default() -> Self {
        Self {
            auth_key: String::new(),
            scope: default_gigachat_scope(),
            model: default_gigachat_model(),
            insecure_tls: false,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AiMultiConfig {
    #[serde(default)]
    pub active_provider: AiProviderKind,
    #[serde(default)]
    pub openai: OpenAiConfig,
    #[serde(default)]
    pub gigachat: GigaChatConfig,
}

#[derive(Debug, Deserialize)]
pub struct UpdateAiConfigRequest {
    #[serde(default)]
    pub active_provider: Option<AiProviderKind>,
    #[serde(default)]
    pub openai: Option<OpenAiConfig>,
    #[serde(default)]
    pub gigachat: Option<GigaChatConfig>,
}

fn default_base_url() -> String {
    "https://api.openai.com/v1".to_string()
}

fn default_model() -> String {
    "gpt-4o-mini".to_string()
}

fn default_gigachat_scope() -> String {
    "GIGACHAT_API_PERS".to_string()
}

fn default_gigachat_model() -> String {
    "GigaChat".to_string()
}

#[derive(Debug, Clone, Serialize)]
pub struct OpenAiStatusView {
    pub configured: bool,
    pub base_url: String,
    pub model: String,
    pub api_key_masked: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GigaChatStatusView {
    pub configured: bool,
    pub scope: String,
    pub model: String,
    pub auth_key_masked: Option<String>,
    pub insecure_tls: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AiProviderStatus {
    pub active_provider: AiProviderKind,
    pub configured: bool,
    pub openai: OpenAiStatusView,
    pub gigachat: GigaChatStatusView,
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

const MAX_VOICE_RESPONSE_CHARS: usize = 300;

const SYSTEM_PROMPT: &str = include_str!("system_prompt");

pub struct AiOrchestrator {
    db: SqlitePool,
    gigachat_token: Mutex<Option<(String, i64)>>,
    gigachat_client: Mutex<Option<(bool, Client)>>,
    gigachat_preferred_url: std::sync::atomic::AtomicUsize,
    openai_client: Client,
}

impl AiOrchestrator {
    pub fn new(db: SqlitePool) -> Self {
        let openai_client = Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_default();
        Self {
            db,
            gigachat_token: Mutex::new(None),
            gigachat_client: Mutex::new(None),
            gigachat_preferred_url: std::sync::atomic::AtomicUsize::new(0),
            openai_client,
        }
    }

    async fn get_gigachat_client(&self, insecure_tls: bool) -> AppResult<Client> {
        let mut guard = self.gigachat_client.lock().await;
        if let Some((cached_insecure, ref client)) = *guard {
            if cached_insecure == insecure_tls {
                return Ok(client.clone());
            }
        }
        let client = Client::builder()
            .timeout(Duration::from_secs(30))
            .user_agent("kamishd/0.2.0")
            .danger_accept_invalid_certs(insecure_tls)
            .build()
            .map_err(|e| AppError::Internal(format!("HTTP client error: {e}")))?;
        *guard = Some((insecure_tls, client.clone()));
        Ok(client)
    }

    async fn load_config(&self) -> AiMultiConfig {
        if let Some(raw) = get_kv(&self.db, KV_AI_PROVIDER_CFG).await {
            if let Ok(cfg) = serde_json::from_str::<AiMultiConfig>(&raw) {
                return cfg;
            }
        }
        if let Some(raw) = get_kv(&self.db, KV_AI_OPENAI_CFG).await {
            if let Ok(openai) = serde_json::from_str::<OpenAiConfig>(&raw) {
                return AiMultiConfig {
                    active_provider: AiProviderKind::Openai,
                    openai,
                    gigachat: GigaChatConfig::default(),
                };
            }
        }
        AiMultiConfig::default()
    }

    fn build_status(cfg: &AiMultiConfig) -> AiProviderStatus {
        let openai_ok = !cfg.openai.api_key.is_empty();
        let giga_ok = !cfg.gigachat.auth_key.is_empty();
        let active_ok = match cfg.active_provider {
            AiProviderKind::Openai => openai_ok,
            AiProviderKind::Gigachat => giga_ok,
        };
        AiProviderStatus {
            active_provider: cfg.active_provider,
            configured: active_ok,
            openai: OpenAiStatusView {
                configured: openai_ok,
                base_url: cfg.openai.base_url.clone(),
                model: cfg.openai.model.clone(),
                api_key_masked: openai_ok.then(|| mask_id(&cfg.openai.api_key)),
            },
            gigachat: GigaChatStatusView {
                configured: giga_ok,
                scope: cfg.gigachat.scope.clone(),
                model: cfg.gigachat.model.clone(),
                auth_key_masked: giga_ok.then(|| mask_id(&cfg.gigachat.auth_key)),
                insecure_tls: cfg.gigachat.insecure_tls,
            },
        }
    }

    pub async fn get_status(&self) -> AiProviderStatus {
        let cfg = self.load_config().await;
        Self::build_status(&cfg)
    }

    pub async fn set_config(&self, req: UpdateAiConfigRequest) -> AppResult<AiProviderStatus> {
        let mut cfg = self.load_config().await;
        if let Some(p) = req.active_provider {
            cfg.active_provider = p;
        }
        if let Some(o) = req.openai {
            let base = o.base_url.trim().trim_end_matches('/').to_string();
            cfg.openai.base_url = if base.is_empty() {
                default_base_url()
            } else {
                base
            };
            let model = o.model.trim().to_string();
            cfg.openai.model = if model.is_empty() {
                default_model()
            } else {
                model
            };
            let key = o.api_key.trim().to_string();
            if !key.is_empty() {
                cfg.openai.api_key = key;
            }
        }
        if let Some(g) = req.gigachat {
            let scope = g.scope.trim().to_string();
            cfg.gigachat.scope = if scope.is_empty() {
                default_gigachat_scope()
            } else {
                scope
            };
            let model = g.model.trim().to_string();
            cfg.gigachat.model = if model.is_empty() {
                default_gigachat_model()
            } else {
                model
            };
            cfg.gigachat.insecure_tls = g.insecure_tls;
            let key = g.auth_key.trim().to_string();
            if !key.is_empty() {
                cfg.gigachat.auth_key = key;
                *self.gigachat_token.lock().await = None;
            }
        }

        let json_str = serde_json::to_string(&cfg)
            .map_err(|e| AppError::Internal(format!("Ошибка сериализации: {e}")))?;
        set_kv(&self.db, KV_AI_PROVIDER_CFG, &json_str).await?;
        Ok(Self::build_status(&cfg))
    }

    async fn fetch_gigachat_token(&self, cfg: &GigaChatConfig) -> AppResult<String> {
        let now_ms = chrono::Utc::now().timestamp_millis();
        {
            let guard = self.gigachat_token.lock().await;
            if let Some((ref tok, exp)) = *guard {
                if exp - now_ms > 60_000 {
                    return Ok(tok.clone());
                }
            }
        }

        let client = self.get_gigachat_client(cfg.insecure_tls).await?;

        let rquid = Uuid::new_v4().to_string();
        let resp = client
            .post(GIGACHAT_OAUTH_URL)
            .header("Accept", "application/json")
            .header("Authorization", format!("Basic {}", cfg.auth_key))
            .header("RqUID", rquid)
            .form(&[("scope", cfg.scope.as_str())])
            .send()
            .await
            .map_err(|e| AppError::Unavailable(format!("GigaChat OAuth недоступен: {e}")))?;

        if !resp.status().is_success() {
            let st = resp.status();
            let err = resp.text().await.unwrap_or_default();
            warn!("GigaChat OAuth failed ({st}): {err}");
            return Err(AppError::Unavailable(format!("GigaChat OAuth ошибка {st}")));
        }

        let val: Value = resp.json().await.map_err(|e| {
            AppError::Unavailable(format!("Некорректный JSON от GigaChat OAuth: {e}"))
        })?;
        let token = val
            .get("access_token")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AppError::Unavailable("GigaChat не вернул access_token".into()))?
            .to_string();
        let expires_at = val
            .get("expires_at")
            .and_then(|v| v.as_i64())
            .unwrap_or(now_ms + 25 * 60_000);

        *self.gigachat_token.lock().await = Some((token.clone(), expires_at));
        Ok(token)
    }

    async fn post_gigachat_chat_stream(
        &self,
        cfg: &GigaChatConfig,
        sid: &str,
        body: &Value,
        tx: Option<&mpsc::Sender<AiStreamEvent>>,
    ) -> AppResult<SseStreamResult> {
        let client = self.get_gigachat_client(cfg.insecure_tls).await?;
        let urls = [GIGACHAT_CHAT_URL, GIGACHAT_FALLBACK_CHAT_URL];
        let start_idx = self
            .gigachat_preferred_url
            .load(std::sync::atomic::Ordering::Relaxed)
            .min(urls.len() - 1);

        for offset in 0..urls.len() {
            let url_idx = (start_idx + offset) % urls.len();
            let chat_url = urls[url_idx];
            for attempt in 0..2 {
                let access_token = self.fetch_gigachat_token(cfg).await?;
                let resp = client
                    .post(chat_url)
                    .header("Accept", "text/event-stream")
                    .header("X-Session-ID", sid)
                    .bearer_auth(&access_token)
                    .json(body)
                    .send()
                    .await
                    .map_err(|e| {
                        AppError::Unavailable(format!("Ошибка запроса к GigaChat: {e}"))
                    })?;

                if resp.status() == reqwest::StatusCode::UNAUTHORIZED && attempt == 0 {
                    warn!("GigaChat returned 401 on {chat_url}, invalidating cached token and retrying");
                    *self.gigachat_token.lock().await = None;
                    continue;
                }

                if resp.status() == reqwest::StatusCode::NOT_FOUND && offset + 1 < urls.len() {
                    let err_body = resp.text().await.unwrap_or_default();
                    warn!("GigaChat returned 404 on {chat_url} ({err_body}), switching to fallback endpoint");
                    let next_idx = (url_idx + 1) % urls.len();
                    self.gigachat_preferred_url
                        .store(next_idx, std::sync::atomic::Ordering::Relaxed);
                    break;
                }

                if !resp.status().is_success() {
                    let status = resp.status();
                    let err_body = resp.text().await.unwrap_or_default();
                    warn!("GigaChat failed ({status}) on {chat_url}: {err_body}");
                    let detail = serde_json::from_str::<Value>(&err_body)
                        .ok()
                        .and_then(|v| {
                            v.get("message")
                                .and_then(|m| m.as_str())
                                .map(ToString::to_string)
                        })
                        .unwrap_or_default();
                    let msg = if detail.is_empty() {
                        format!("GigaChat вернул ошибку {status}")
                    } else {
                        format!("GigaChat вернул ошибку {status}: {detail}")
                    };
                    return Err(AppError::Unavailable(msg));
                }

                return consume_sse_response(resp, tx, false).await;
            }
        }

        Err(AppError::Unavailable(
            "GigaChat отклонил авторизацию после обновления токена".into(),
        ))
    }

    async fn load_recent_context(&self, sid: &str) -> Vec<Value> {
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT role, content FROM ai_history WHERE session_id = ? AND role IN ('user', 'assistant') ORDER BY id DESC LIMIT ?",
        )
        .bind(sid)
        .bind(MAX_HISTORY_CONTEXT)
        .fetch_all(&self.db)
        .await
        .unwrap_or_default();

        rows.into_iter()
            .rev()
            .map(|(role, content)| json!({ "role": role, "content": content }))
            .collect()
    }

    pub async fn history(
        &self,
        state: &AppState,
        session_id: Option<&str>,
    ) -> AppResult<Vec<ChatMessage>> {
        let rows = if let Some(sid) = session_id {
            sqlx::query_as::<_, ChatMessage>(
                "SELECT id, session_id, role, content, tool_calls_json, created_at FROM ai_history WHERE session_id = ? ORDER BY id DESC LIMIT 50",
            )
            .bind(sid)
            .fetch_all(&state.db)
            .await?
        } else {
            sqlx::query_as::<_, ChatMessage>(
                "SELECT id, session_id, role, content, tool_calls_json, created_at FROM ai_history ORDER BY id DESC LIMIT 50",
            )
            .fetch_all(&state.db)
            .await?
        };
        Ok(rows)
    }

    pub async fn ask(
        &self,
        prompt: &str,
        session_id: Option<&str>,
        state: &AppState,
    ) -> AppResult<AiResponse> {
        let (tx, mut rx) = mpsc::channel(64);
        tokio::spawn(async move { while rx.recv().await.is_some() {} });
        self.ask_stream(prompt, session_id, state, tx).await
    }

    pub async fn ask_stream(
        &self,
        prompt: &str,
        session_id: Option<&str>,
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

        let history_ctx = self.load_recent_context(&sid).await;

        let _ =
            sqlx::query("INSERT INTO ai_history (session_id, role, content) VALUES (?, 'user', ?)")
                .bind(&sid)
                .bind(clean)
                .execute(&state.db)
                .await;

        // Tier 1: Fast deterministic local command parser (~1ms, works offline)
        if let Some((reply, tool_calls)) = try_local_command(clean, state).await? {
            for tc in &tool_calls {
                let _ = tx.send(AiStreamEvent::ToolCall(tc.clone())).await;
            }
            let _ = tx
                .send(AiStreamEvent::Chunk {
                    delta: reply.clone(),
                })
                .await;

            let tc_json = serde_json::to_string(&tool_calls).ok();
            let _ = sqlx::query(
                "INSERT INTO ai_history (session_id, role, content, tool_calls_json) VALUES (?, 'assistant', ?, ?)",
            )
            .bind(&sid)
            .bind(&reply)
            .bind(tc_json)
            .execute(&state.db)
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

        // Tier 2: Configured AI Provider (OpenAI-compatible or GigaChat) with bounded mini-harness loop
        let cfg = self.load_config().await;
        let runtime_ctx = build_runtime_context(state).await;
        let mut executed = Vec::new();
        let (source_tag, reply_text): (&'static str, String) = match cfg.active_provider {
            AiProviderKind::Openai => {
                if cfg.openai.api_key.is_empty() {
                    return Err(AppError::Unavailable(
                        "OpenAI API не настроен, а команда не распознана локальным парсером".into(),
                    ));
                }
                let client = self.openai_client.clone();
                let url = format!(
                    "{}/chat/completions",
                    cfg.openai.base_url.trim_end_matches('/')
                );
                let sys_prompt = format!("{SYSTEM_PROMPT}\n\n{runtime_ctx}");
                let mut messages = vec![json!({ "role": "system", "content": sys_prompt })];
                messages.extend(history_ctx.iter().cloned());
                messages.push(json!({ "role": "user", "content": clean }));

                let tools_schema = openai_tools_schema();
                let mut final_text = String::new();
                for step in 0..MAX_TOOL_STEPS {
                    let allow_tools = step + 1 < MAX_TOOL_STEPS;
                    let req_body = json!({
                        "model": cfg.openai.model,
                        "messages": messages,
                        "tools": tools_schema,
                        "tool_choice": if allow_tools { "auto" } else { "none" },
                        "temperature": 0.2,
                        "max_tokens": 220,
                        "stream": true
                    });

                    let resp = client
                        .post(&url)
                        .bearer_auth(&cfg.openai.api_key)
                        .json(&req_body)
                        .send()
                        .await
                        .map_err(|e| {
                            AppError::Unavailable(format!("Ошибка запроса к OpenAI API: {e}"))
                        })?;

                    if !resp.status().is_success() {
                        let status = resp.status();
                        let err_body = resp.text().await.unwrap_or_default();
                        warn!("OpenAI API failed ({status}): {err_body}");
                        return Err(AppError::Unavailable(format!(
                            "OpenAI API вернул ошибку {status}"
                        )));
                    }

                    let sse_res = consume_sse_response(resp, Some(&tx), true).await?;
                    if !sse_res.tool_calls.is_empty() && allow_tools {
                        let mut assistant_calls = Vec::with_capacity(sse_res.tool_calls.len());
                        let mut tool_msgs = Vec::with_capacity(sse_res.tool_calls.len());
                        for (tc_id, fn_name, args) in sse_res.tool_calls {
                            debug!(
                                "openai native streamed tool_call[step={step}]: {fn_name}({args})"
                            );
                            let args_str =
                                serde_json::to_string(&args).unwrap_or_else(|_| "{}".into());
                            assistant_calls.push(json!({
                                "id": tc_id,
                                "type": "function",
                                "function": {
                                    "name": fn_name,
                                    "arguments": args_str
                                }
                            }));
                            let record = execute_tool(&fn_name, args, state).await;
                            let res_str = serde_json::to_string(&record.result)
                                .unwrap_or_else(|_| "{}".into());
                            let _ = tx.send(AiStreamEvent::ToolCall(record.clone())).await;
                            executed.push(record);
                            tool_msgs.push(json!({
                                "role": "tool",
                                "tool_call_id": tc_id,
                                "content": res_str
                            }));
                        }
                        messages.push(json!({
                            "role": "assistant",
                            "content": if sse_res.content.is_empty() { Value::Null } else { Value::String(sse_res.content) },
                            "tool_calls": assistant_calls
                        }));
                        messages.extend(tool_msgs);
                        continue;
                    }

                    if sse_res.streamed_live {
                        final_text = sse_res.content.trim().to_string();
                    } else {
                        let prev_len = executed.len();
                        let out = parse_prompt_tools_text(
                            &sse_res.content,
                            "openai_api",
                            state,
                            &mut executed,
                        )
                        .await;
                        for tc in &executed[prev_len..] {
                            let _ = tx.send(AiStreamEvent::ToolCall(tc.clone())).await;
                        }
                        if !out.is_empty() {
                            let _ = tx.send(AiStreamEvent::Chunk { delta: out.clone() }).await;
                        }
                        final_text = out;
                    }
                    break;
                }

                if final_text.is_empty() {
                    let fallback = default_tool_fallback(&executed);
                    let _ = tx
                        .send(AiStreamEvent::Chunk {
                            delta: fallback.clone(),
                        })
                        .await;
                    final_text = fallback;
                }
                ("openai_api", final_text)
            }
            AiProviderKind::Gigachat => {
                if cfg.gigachat.auth_key.is_empty() {
                    return Err(AppError::Unavailable(
                        "GigaChat не настроен, а команда не распознана локальным парсером".into(),
                    ));
                }
                let sys_prompt = format!("{SYSTEM_PROMPT}\n\n{runtime_ctx}");
                let mut messages = vec![json!({ "role": "system", "content": sys_prompt })];
                messages.extend(history_ctx.iter().cloned());
                messages.push(json!({ "role": "user", "content": clean }));

                let fn_schema = gigachat_functions_schema();
                let mut final_text = String::new();
                for step in 0..MAX_TOOL_STEPS {
                    let allow_tools = step + 1 < MAX_TOOL_STEPS;
                    let req_body = json!({
                        "model": cfg.gigachat.model,
                        "messages": messages,
                        "functions": fn_schema,
                        "function_call": if allow_tools { "auto" } else { "none" },
                        "temperature": 0.2,
                        "max_tokens": if allow_tools { 180 } else { 256 },
                        "stream": true
                    });

                    let sse_res = match self
                        .post_gigachat_chat_stream(&cfg.gigachat, &sid, &req_body, Some(&tx))
                        .await
                    {
                        Ok(res) => res,
                        Err(e) if step > 0 => {
                            warn!("GigaChat follow-up stream failed at step {step}: {e}");
                            break;
                        }
                        Err(e) => return Err(e),
                    };

                    if let Some((fn_name, args)) = sse_res.function_call {
                        if allow_tools {
                            debug!("gigachat native streamed function_call[step={step}]: {fn_name}({args})");
                            let record = execute_tool(&fn_name, args.clone(), state).await;
                            let fn_result_str = serde_json::to_string(&record.result)
                                .unwrap_or_else(|_| "{}".into());
                            let _ = tx.send(AiStreamEvent::ToolCall(record.clone())).await;
                            executed.push(record);

                            messages.push(json!({
                                "role": "assistant",
                                "content": "",
                                "function_call": {
                                    "name": fn_name,
                                    "arguments": args
                                }
                            }));
                            messages.push(json!({
                                "role": "function",
                                "name": fn_name,
                                "content": fn_result_str
                            }));
                            continue;
                        }
                    }

                    if sse_res.streamed_live {
                        final_text = sse_res.content.trim().to_string();
                    } else {
                        let prev_len = executed.len();
                        let out = parse_prompt_tools_text(
                            &sse_res.content,
                            "gigachat",
                            state,
                            &mut executed,
                        )
                        .await;
                        for tc in &executed[prev_len..] {
                            let _ = tx.send(AiStreamEvent::ToolCall(tc.clone())).await;
                        }
                        if !out.is_empty() {
                            let _ = tx.send(AiStreamEvent::Chunk { delta: out.clone() }).await;
                        }
                        final_text = out;
                    }
                    break;
                }

                if final_text.is_empty() {
                    let fallback = default_tool_fallback(&executed);
                    let _ = tx
                        .send(AiStreamEvent::Chunk {
                            delta: fallback.clone(),
                        })
                        .await;
                    final_text = fallback;
                }
                ("gigachat", final_text)
            }
        };

        let reply_text = sanitize_voice_response(&reply_text);
        let tc_json = serde_json::to_string(&executed).ok();
        let _ = sqlx::query(
            "INSERT INTO ai_history (session_id, role, content, tool_calls_json) VALUES (?, 'assistant', ?, ?)",
        )
        .bind(&sid)
        .bind(&reply_text)
        .bind(tc_json)
        .execute(&state.db)
        .await;

        let resp = AiResponse {
            session_id: sid,
            response: reply_text,
            source: source_tag,
            tool_calls: executed,
        };
        let _ = tx.send(AiStreamEvent::Done(resp.clone())).await;
        Ok(resp)
    }
}

fn default_tool_fallback(executed: &[ToolCallRecord]) -> String {
    if let Some(last) = executed.last() {
        if !last.success {
            return "Не удалось выполнить команду.".to_string();
        }
    }
    "Готово.".to_string()
}

/// Build a compact, secret-free snapshot of speaker & smart-home state for the LLM system prompt.
async fn build_runtime_context(state: &AppState) -> String {
    let vol = state.audio.get_volume();
    let muted = state.audio.is_muted();
    let music = state.music.get_status().await;
    let music_line = match music.current_track {
        Some(ref t) if music.status == crate::music::PlaybackStatus::Playing => {
            format!("играет «{}»", t.title)
        }
        Some(ref t) => format!("на паузе «{}»", t.title),
        None => "не играет".to_string(),
    };

    let mut lines = vec![
        "Текущее состояние колонки и умного дома:".to_string(),
        format!(
            "- Громкость: {vol}%{}",
            if muted { " (без звука)" } else { "" }
        ),
        format!("- Музыка: {music_line}"),
    ];

    if let Ok(devs) = state.smarthome.list_devices().await {
        let mut rooms: Vec<String> = Vec::new();
        for d in &devs {
            let r = d.room.trim();
            if !r.is_empty() && !rooms.iter().any(|x| x.eq_ignore_ascii_case(r)) {
                rooms.push(r.to_string());
            }
        }
        if rooms.is_empty() {
            lines.push("- Комнаты: нет".to_string());
        } else {
            lines.push(format!("- Комнаты: {}", rooms.join(", ")));
        }

        if devs.is_empty() {
            lines.push("- Устройства: нет добавленных".to_string());
        } else {
            lines.push("- Устройства:".to_string());
            for d in devs.iter().take(MAX_CONTEXT_DEVICES) {
                let status = if d.online {
                    "онлайн"
                } else {
                    "оффлайн"
                };
                let power = d
                    .state
                    .power
                    .map(|on| if on { "вкл" } else { "выкл" })
                    .unwrap_or("?");
                lines.push(format!(
                    "  • «{}» [комната: {}, тип: {}, {}, {}]",
                    d.name, d.room, d.type_label, status, power
                ));
            }
            if devs.len() > MAX_CONTEXT_DEVICES {
                lines.push(format!(
                    "  • …и ещё {} (вызови list_smart_devices)",
                    devs.len() - MAX_CONTEXT_DEVICES
                ));
            }
        }
    }

    if let Ok(scenes) = state.smarthome.list_scenes().await {
        if !scenes.is_empty() {
            let names: Vec<String> = scenes
                .into_iter()
                .map(|s| format!("«{}»", s.name))
                .collect();
            lines.push(format!("- Сценарии: {}", names.join(", ")));
        }
    }

    lines.push(
        "Для одного устройства вызывай set_smart_device_power с точным именем из списка; для всей комнаты — set_room_power с точным названием комнаты."
            .to_string(),
    );
    lines.join("\n")
}

/// Collect valid rooms and device names to attach to smart-home tool errors so the LLM can self-correct.
async fn smart_home_hint(state: &AppState) -> Value {
    let devs = state.smarthome.list_devices().await.unwrap_or_default();
    let mut rooms: Vec<String> = Vec::new();
    let mut names: Vec<String> = Vec::with_capacity(devs.len());
    for d in devs {
        let r = d.room.trim();
        if !r.is_empty() && !rooms.iter().any(|x| x.eq_ignore_ascii_case(r)) {
            rooms.push(r.to_string());
        }
        names.push(format!("{} ({})", d.name, d.room));
    }
    json!({
        "available_rooms": rooms,
        "available_devices": names,
    })
}

struct SseStreamResult {
    content: String,
    function_call: Option<(String, Value)>,
    tool_calls: Vec<(String, String, Value)>,
    streamed_live: bool,
}

/// Consume an OpenAI/GigaChat SSE (`text/event-stream`) response and emit `AiStreamEvent::Chunk` tokens.
async fn consume_sse_response(
    resp: reqwest::Response,
    stream_tx: Option<&mpsc::Sender<AiStreamEvent>>,
    buffer_if_json_brace: bool,
) -> AppResult<SseStreamResult> {
    let mut byte_stream = resp.bytes_stream();
    let mut buf = String::new();
    let mut full_content = String::new();
    let mut fn_name = String::new();
    let mut fn_args_str = String::new();
    let mut fn_args_obj: Option<Value> = None;
    let mut has_fn_call = false;
    let mut oai_tools: std::collections::BTreeMap<usize, (String, String, String)> =
        std::collections::BTreeMap::new();
    let mut decided_live: Option<bool> = if buffer_if_json_brace {
        None
    } else {
        Some(true)
    };
    let mut pending_leading = String::new();

    while let Some(chunk_res) = byte_stream.next().await {
        let bytes =
            chunk_res.map_err(|e| AppError::Unavailable(format!("Ошибка чтения потока: {e}")))?;
        buf.push_str(&String::from_utf8_lossy(&bytes));

        while let Some(nl_pos) = buf.find('\n') {
            let line = buf[..nl_pos].trim().to_string();
            buf.drain(..=nl_pos);

            if line.is_empty() || line.starts_with(':') {
                continue;
            }
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let data = data.trim();
            if data == "[DONE]" {
                break;
            }
            let Ok(val) = serde_json::from_str::<Value>(data) else {
                continue;
            };

            if let Some(fc) = val
                .pointer("/choices/0/delta/function_call")
                .or_else(|| val.pointer("/choices/0/message/function_call"))
            {
                has_fn_call = true;
                if let Some(name) = fc.get("name").and_then(|v| v.as_str()) {
                    fn_name.push_str(name);
                }
                if let Some(args) = fc.get("arguments") {
                    match args {
                        Value::String(s) => fn_args_str.push_str(s),
                        other => fn_args_obj = Some(other.clone()),
                    }
                }
                continue;
            }

            if let Some(tc_arr) = val
                .pointer("/choices/0/delta/tool_calls")
                .or_else(|| val.pointer("/choices/0/message/tool_calls"))
                .and_then(|v| v.as_array())
            {
                has_fn_call = true;
                for item in tc_arr {
                    let idx = item.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    let entry = oai_tools.entry(idx).or_default();
                    if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
                        entry.0 = id.to_string();
                    }
                    if let Some(name) = item.pointer("/function/name").and_then(|v| v.as_str()) {
                        entry.1.push_str(name);
                    }
                    if let Some(args) = item.pointer("/function/arguments").and_then(|v| v.as_str())
                    {
                        entry.2.push_str(args);
                    }
                }
                continue;
            }

            let delta = val
                .pointer("/choices/0/delta/content")
                .or_else(|| val.pointer("/choices/0/message/content"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if delta.is_empty() {
                continue;
            }
            full_content.push_str(delta);

            if has_fn_call {
                continue;
            }

            match decided_live {
                Some(true) => {
                    if let Some(tx) = stream_tx {
                        let _ = tx
                            .send(AiStreamEvent::Chunk {
                                delta: delta.to_string(),
                            })
                            .await;
                    }
                }
                Some(false) => {}
                None => {
                    pending_leading.push_str(delta);
                    let trimmed = pending_leading.trim_start();
                    if let Some(first_ch) = trimmed.chars().next() {
                        let live = first_ch != '{' && !trimmed.starts_with("```");
                        decided_live = Some(live);
                        if live {
                            if let Some(tx) = stream_tx {
                                let _ = tx
                                    .send(AiStreamEvent::Chunk {
                                        delta: std::mem::take(&mut pending_leading),
                                    })
                                    .await;
                            }
                        } else {
                            pending_leading.clear();
                        }
                    }
                }
            }
        }
    }

    let function_call = if !fn_name.is_empty() {
        let args = if let Some(obj) = fn_args_obj {
            obj
        } else if !fn_args_str.trim().is_empty() {
            serde_json::from_str::<Value>(&fn_args_str).unwrap_or_else(|_| json!({}))
        } else {
            json!({})
        };
        Some((fn_name, args))
    } else {
        None
    };

    let tool_calls: Vec<(String, String, Value)> = oai_tools
        .into_iter()
        .filter_map(|(idx, (id, name, args_str))| {
            if name.is_empty() {
                return None;
            }
            let call_id = if id.is_empty() {
                format!("call_{idx}")
            } else {
                id
            };
            let args = if args_str.trim().is_empty() {
                json!({})
            } else {
                serde_json::from_str::<Value>(&args_str).unwrap_or_else(|_| json!({}))
            };
            Some((call_id, name, args))
        })
        .collect();

    let is_live = decided_live.unwrap_or(false) && function_call.is_none() && tool_calls.is_empty();
    Ok(SseStreamResult {
        content: full_content,
        function_call,
        tool_calls,
        streamed_live: is_live,
    })
}

/// Extract text or prompt-formatted JSON tool calls from accumulated text content.
async fn parse_prompt_tools_text(
    raw: &str,
    source_tag: &str,
    state: &AppState,
    executed: &mut Vec<ToolCallRecord>,
) -> String {
    let raw_content = raw.trim();
    let cleaned_content = raw_content
        .strip_prefix("```json")
        .or_else(|| raw_content.strip_prefix("```"))
        .map(|s| s.trim_end_matches("```").trim())
        .unwrap_or(raw_content);
    debug!("{source_tag} content: {cleaned_content}");

    #[derive(Deserialize)]
    struct LlmOut {
        #[serde(default)]
        response: Option<String>,
        #[serde(default)]
        tool_calls: Option<Vec<ToolCallReq>>,
    }
    #[derive(Deserialize)]
    struct ToolCallReq {
        name: String,
        #[serde(default)]
        arguments: Value,
    }

    if let Ok(parsed) = serde_json::from_str::<LlmOut>(cleaned_content) {
        if let Some(calls) = parsed.tool_calls {
            for c in calls {
                executed.push(execute_tool(&c.name, c.arguments, state).await);
            }
        }
        parsed.response.unwrap_or_else(|| "Готово.".to_string())
    } else {
        cleaned_content.to_string()
    }
}

/// Native GigaChat `functions` schema for all 22 speaker & smart-home tools.
fn gigachat_functions_schema() -> Value {
    json!([
        {
            "name": "create_alarm",
            "description": "Создать будильник на указанное время",
            "parameters": {
                "type": "object",
                "properties": {
                    "time": { "type": "string", "description": "Время в формате HH:MM" },
                    "recurrence": { "type": "string", "enum": ["once", "daily", "weekdays", "weekends"], "description": "Повторение" },
                    "label": { "type": "string", "description": "Подпись будильника" }
                },
                "required": ["time"]
            }
        },
        {
            "name": "delete_alarm",
            "description": "Удалить будильник по ID",
            "parameters": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "ID будильника" }
                },
                "required": ["id"]
            }
        },
        {
            "name": "list_alarms",
            "description": "Показать список всех будильников",
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "snooze_alarm",
            "description": "Отложить сработавший будильник на несколько минут",
            "parameters": {
                "type": "object",
                "properties": {
                    "minutes": { "type": "integer", "description": "На сколько минут отложить (по умолчанию 5)" }
                }
            }
        },
        {
            "name": "create_reminder",
            "description": "Создать напоминание или таймер через указанное число минут",
            "parameters": {
                "type": "object",
                "properties": {
                    "text": { "type": "string", "description": "Текст напоминания" },
                    "minutes": { "type": "integer", "description": "Через сколько минут напомнить" }
                },
                "required": ["text"]
            }
        },
        {
            "name": "list_reminders",
            "description": "Показать активные напоминания",
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "set_volume",
            "description": "Установить громкость колонки (0-100%)",
            "parameters": {
                "type": "object",
                "properties": {
                    "volume": { "type": "integer", "description": "Громкость от 0 до 100" }
                },
                "required": ["volume"]
            }
        },
        {
            "name": "play_music",
            "description": "Найти и включить музыку или радио по запросу",
            "parameters": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Исполнитель, трек или радиостанция" },
                    "source": { "type": "string", "enum": ["ytsearch", "ytmsearch", "ymsearch", "vksearch", "scsearch"], "description": "Источник поиска" }
                },
                "required": ["query"]
            }
        },
        {
            "name": "pause_music",
            "description": "Поставить воспроизведение музыки на паузу",
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "resume_music",
            "description": "Возобновить воспроизведение музыки",
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "stop_music",
            "description": "Остановить воспроизведение музыки",
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "search_music",
            "description": "Найти музыкальные треки без немедленного запуска",
            "parameters": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Поисковый запрос" },
                    "source": { "type": "string", "enum": ["ytsearch", "ytmsearch", "ymsearch", "vksearch", "scsearch"], "description": "Источник поиска" }
                },
                "required": ["query"]
            }
        },
        {
            "name": "get_current_track",
            "description": "Узнать, какой трек сейчас играет",
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "get_device_status",
            "description": "Получить статус колонки (температура CPU, память, аптайм)",
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "list_smart_devices",
            "description": "Показать список устройств умного дома",
            "parameters": {
                "type": "object",
                "properties": {
                    "room": { "type": "string", "description": "Фильтр по комнате" }
                }
            }
        },
        {
            "name": "get_smart_device_state",
            "description": "Получить состояние конкретного устройства умного дома",
            "parameters": {
                "type": "object",
                "properties": {
                    "device": { "type": "string", "description": "Название устройства" }
                },
                "required": ["device"]
            }
        },
        {
            "name": "set_smart_device_power",
            "description": "Включить или выключить устройство умного дома",
            "parameters": {
                "type": "object",
                "properties": {
                    "device": { "type": "string", "description": "Название устройства" },
                    "on": { "type": "boolean", "description": "true — включить, false — выключить" }
                },
                "required": ["device", "on"]
            }
        },
        {
            "name": "set_room_power",
            "description": "Включить или выключить все устройства в комнате",
            "parameters": {
                "type": "object",
                "properties": {
                    "room": { "type": "string", "description": "Название комнаты" },
                    "on": { "type": "boolean", "description": "true — включить, false — выключить" }
                },
                "required": ["room", "on"]
            }
        },
        {
            "name": "set_smart_device_brightness",
            "description": "Установить яркость лампы или светильника (в процентах)",
            "parameters": {
                "type": "object",
                "properties": {
                    "device": { "type": "string", "description": "Название устройства" },
                    "percent": { "type": "integer", "description": "Яркость 0-100" }
                },
                "required": ["device", "percent"]
            }
        },
        {
            "name": "set_smart_device_color",
            "description": "Установить цвет подсветки устройства",
            "parameters": {
                "type": "object",
                "properties": {
                    "device": { "type": "string", "description": "Название устройства" },
                    "color": { "type": "string", "description": "Цвет (название или hex)" }
                },
                "required": ["device", "color"]
            }
        },
        {
            "name": "list_smart_scenes",
            "description": "Показать список сценариев умного дома",
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "name": "activate_smart_scene",
            "description": "Активировать сценарий умного дома",
            "parameters": {
                "type": "object",
                "properties": {
                    "scene": { "type": "string", "description": "Название сценария" }
                },
                "required": ["scene"]
            }
        }
    ])
}

/// OpenAI-compatible `tools` schema derived from the single 22-tool registry.
fn openai_tools_schema() -> Value {
    let fns = gigachat_functions_schema();
    let wrapped: Vec<Value> = fns
        .as_array()
        .map(|arr| {
            arr.iter()
                .map(|f| {
                    json!({
                        "type": "function",
                        "function": f
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Value::Array(wrapped)
}

/// Execute one of the strictly typed tools.
pub async fn execute_tool(name: &str, args: Value, state: &AppState) -> ToolCallRecord {
    let res: AppResult<Value> = match name {
        "create_alarm" => {
            let time = args.get("time").and_then(|v| v.as_str()).unwrap_or("");
            let rec = args.get("recurrence").and_then(|v| v.as_str());
            let lbl = args.get("label").and_then(|v| v.as_str());
            state
                .scheduler
                .create_alarm(time, rec, lbl, None)
                .await
                .map(|a| json!(a))
        }
        "delete_alarm" => {
            let id = args.get("id").and_then(|v| v.as_str()).unwrap_or("");
            state
                .scheduler
                .delete_alarm(id)
                .await
                .map(|_| json!({ "deleted": id }))
        }
        "list_alarms" => state.scheduler.list_alarms().await.map(|a| json!(a)),
        "snooze_alarm" => {
            state.audio.stop_alarm().await;
            let mins = args.get("minutes").and_then(|v| v.as_i64()).unwrap_or(5);
            state
                .scheduler
                .create_reminder("Отложенный будильник", Some(mins), None)
                .await
                .map(|r| json!(r))
        }
        "create_reminder" => {
            let text = args.get("text").and_then(|v| v.as_str()).unwrap_or("");
            let mins = args.get("minutes").and_then(|v| v.as_i64()).or(Some(10));
            state
                .scheduler
                .create_reminder(text, mins, None)
                .await
                .map(|r| json!(r))
        }
        "list_reminders" => state.scheduler.list_reminders().await.map(|r| json!(r)),
        "set_volume" => {
            let vol = args.get("volume").and_then(|v| v.as_u64()).unwrap_or(50) as u8;
            let applied = state.audio.set_volume(vol);
            Ok(json!({ "volume": applied, "safe_ceiling": state.audio.get_safe_ceiling() }))
        }
        "play_music" => {
            let q = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
            let src = args
                .get("source")
                .and_then(|v| v.as_str())
                .unwrap_or("ytsearch");
            state.music.play_query(q, src).await.map(|s| json!(s))
        }
        "pause_music" => state.music.pause().await.map(|s| json!(s)),
        "resume_music" => state.music.resume().await.map(|s| json!(s)),
        "stop_music" => state.music.stop().await.map(|s| json!(s)),
        "search_music" => {
            let q = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
            let src = args
                .get("source")
                .and_then(|v| v.as_str())
                .unwrap_or("ytsearch");
            state.music.search(q, src).await.map(|r| json!(r))
        }
        "get_current_track" => Ok(json!(state.music.get_status().await)),
        "get_device_status" => Ok(json!(collect_hardware_status())),
        "list_smart_devices" => {
            let room_filter = args
                .get("room")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_lowercase())
                .filter(|s| !s.is_empty());
            state.smarthome.list_devices().await.map(|devs| {
                let semantic: Vec<Value> = devs
                    .into_iter()
                    .filter(|d| {
                        room_filter
                            .as_ref()
                            .map(|rf| d.room.to_lowercase().contains(rf))
                            .unwrap_or(true)
                    })
                    .map(|d| {
                        json!({
                            "name": d.name,
                            "room": d.room,
                            "aliases": d.aliases,
                            "type": d.type_label,
                            "category": d.category,
                            "online": d.online,
                            "capabilities": d.capabilities,
                            "state": d.state,
                        })
                    })
                    .collect();
                json!(semantic)
            })
        }
        "get_smart_device_state" => {
            let q = args.get("device").and_then(|v| v.as_str()).unwrap_or("");
            state.smarthome.find_device_by_query(q).await.map(|d| {
                json!({
                    "name": d.name,
                    "room": d.room,
                    "type": d.type_label,
                    "online": d.online,
                    "state": d.state,
                })
            })
        }
        "set_smart_device_power" | "control_smart_device" => {
            let dev_name = args
                .get("device")
                .or_else(|| args.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let on = args.get("on").and_then(|v| v.as_bool()).unwrap_or(true);
            state
                .smarthome
                .set_device_power_by_name(dev_name, on)
                .await
                .map(|d| json!({ "name": d.name, "room": d.room, "on": on }))
        }
        "set_room_power" => {
            let room = args.get("room").and_then(|v| v.as_str()).unwrap_or("");
            let on = args.get("on").and_then(|v| v.as_bool()).unwrap_or(true);
            let low = room.trim().to_lowercase();
            if matches!(low.as_str(), "все" | "всё" | "дом" | "везде" | "all") {
                state
                    .smarthome
                    .set_all_power(on)
                    .await
                    .map(|count| json!({ "room": "все", "count": count, "on": on }))
            } else {
                state
                    .smarthome
                    .set_room_power(room, on)
                    .await
                    .map(|devs| json!({ "room": room, "count": devs.len(), "on": on }))
            }
        }
        "set_smart_device_brightness" => {
            let dev = args.get("device").and_then(|v| v.as_str()).unwrap_or("");
            let pct = args.get("percent").and_then(|v| v.as_u64()).unwrap_or(50) as u8;
            state
                .smarthome
                .set_device_brightness(dev, pct)
                .await
                .map(|d| json!({ "name": d.name, "brightness_pct": pct }))
        }
        "set_smart_device_color" => {
            let dev = args.get("device").and_then(|v| v.as_str()).unwrap_or("");
            let color = args.get("color").and_then(|v| v.as_str()).unwrap_or("");
            state
                .smarthome
                .set_device_color(dev, color)
                .await
                .map(|d| json!({ "name": d.name, "color": color }))
        }
        "list_smart_scenes" => state.smarthome.list_scenes().await.map(|s| json!(s)),
        "activate_smart_scene" => {
            let scene = args.get("scene").and_then(|v| v.as_str()).unwrap_or("");
            state
                .smarthome
                .activate_scene(scene)
                .await
                .map(|s| json!({ "name": s.name, "actions": s.actions.len() }))
        }
        _ => Err(AppError::BadRequest(format!(
            "Неизвестный инструмент: {name}"
        ))),
    };

    match res {
        Ok(val) => ToolCallRecord {
            tool: name.to_string(),
            success: true,
            result: val,
        },
        Err(e) => {
            let mut result = json!({ "error": e.to_string() });
            if matches!(
                name,
                "get_smart_device_state"
                    | "set_smart_device_power"
                    | "control_smart_device"
                    | "set_room_power"
                    | "set_smart_device_brightness"
                    | "set_smart_device_color"
            ) {
                result["hint"] = smart_home_hint(state).await;
            }
            ToolCallRecord {
                tool: name.to_string(),
                success: false,
                result,
            }
        }
    }
}

/// Strip dangling 1-char ASR artifacts attached after punctuation (e.g. "выключи свет.ы" -> "выключи свет")
/// while leaving numeric decimals like "23.5" intact.
fn clean_asr_artifacts(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(pos) = trimmed.rfind(['.', ',', '!', '?']) {
        let tail = trimmed[pos + 1..].trim();
        let tail_chars = tail.chars().count();
        if (tail_chars == 1 || tail_chars == 2) && tail.chars().all(|c| c.is_alphabetic()) {
            let head = trimmed[..pos].trim_end_matches(['.', '!', '?', ',', ';', ':', ' ']);
            if !head.is_empty() {
                return head.to_string();
            }
        }
    }
    trimmed.to_string()
}

/// Deterministic fast local Russian parser for common speaker commands.
async fn try_local_command(
    text: &str,
    state: &AppState,
) -> AppResult<Option<(String, Vec<ToolCallRecord>)>> {
    let mut low = clean_asr_artifacts(text)
        .to_lowercase()
        .trim_end_matches(['.', '!', '?', ',', ';', ':'])
        .trim()
        .to_string();
    // Strip common leading/trailing voice fillers (adapted from newfpv/YaJarvis fastcmd.rs, MIT)
    for filler in [
        "э-э,",
        "э-э",
        "ээ,",
        "ээ",
        "эм,",
        "ну,",
        "ну",
        "эй,",
        "эй",
        "слушай,",
        "слушай",
        "короче,",
        "короче",
        "так,",
    ] {
        if let Some(rest) = low.strip_prefix(filler) {
            low = rest.trim().to_string();
        }
    }
    if let Some(rest) = low.strip_suffix(" пожалуйста") {
        low = rest.trim().to_string();
    }
    // Stop ringing alarm
    if matches!(
        low.as_str(),
        "выключи будильник"
            | "отключи будильник"
            | "останови будильник"
            | "стоп будильник"
            | "убери будильник"
    ) || (state.audio.is_alarm_ringing()
        && matches!(
            low.as_str(),
            "стоп"
                | "хватит"
                | "выключи"
                | "отключи"
                | "замолчи"
                | "отбой"
                | "тихо"
                | "прекрати"
                | "остановись"
        ))
    {
        state.audio.stop_alarm().await;
        return Ok(Some(("Будильник выключен.".to_string(), vec![])));
    }
    // Instant stop / quiet synonyms without LLM
    if matches!(
        low.as_str(),
        "хватит" | "замолчи" | "отбой" | "тихо" | "прекрати" | "остановись" | "стоп говорить"
    ) {
        let tc = execute_tool("stop_music", json!({}), state).await;
        return Ok(Some(("Хорошо, останавливаю.".to_string(), vec![tc])));
    }
    // Normalize reverse verb order for smart home commands (e.g. "свет включи" -> "включи свет")
    if let Some(dev) = low.strip_suffix(" включи").map(str::trim) {
        if !dev.is_empty() && !dev.contains("включи") {
            low = format!("включи {dev}");
        }
    } else if let Some(dev) = low.strip_suffix(" выключи").map(str::trim) {
        if !dev.is_empty() && !dev.contains("выключи") {
            low = format!("выключи {dev}");
        }
    }

    // 1. Volume
    if low.contains("громкост") || low.starts_with("звук ") {
        if let Some(num) = extract_first_number(&low) {
            let vol = num.min(100) as u8;
            let tc = execute_tool("set_volume", json!({ "volume": vol }), state).await;
            let applied = tc
                .result
                .get("volume")
                .and_then(|v| v.as_u64())
                .unwrap_or(vol as u64);
            let msg = format!("Громкость установлена на {applied}%.");
            return Ok(Some((msg, vec![tc])));
        }
        if low.contains("тише") {
            let cur = state.audio.get_volume().saturating_sub(15);
            let tc = execute_tool("set_volume", json!({ "volume": cur }), state).await;
            return Ok(Some((format!("Сделала тише, громкость {cur}%."), vec![tc])));
        }
        if low.contains("громче") {
            let cur = (state.audio.get_volume() + 15).min(100);
            let tc = execute_tool("set_volume", json!({ "volume": cur }), state).await;
            return Ok(Some((
                format!("Сделала громче, громкость {cur}%."),
                vec![tc],
            )));
        }
    }

    // 2. Mute / unmute
    if low == "выключи звук" || low == "без звука" || low == "мут" {
        state.audio.set_muted(true);
        return Ok(Some(("Звук выключен.".into(), vec![])));
    }
    if low == "включи звук" {
        state.audio.set_muted(false);
        return Ok(Some(("Звук включён.".into(), vec![])));
    }

    // 3. Alarm creation (must run before generic "поставь ..." music prefix)
    if low.contains("будильник")
        && (low.contains("поставь") || low.contains("создай") || low.contains("заведи"))
    {
        if let Some(hhmm) = extract_hh_mm(&low) {
            let rec = if low.contains("будням") {
                "weekdays"
            } else if low.contains("выходным") {
                "weekends"
            } else if low.contains("каждый день") {
                "daily"
            } else {
                "once"
            };
            let tc = execute_tool(
                "create_alarm",
                json!({ "time": hhmm, "recurrence": rec }),
                state,
            )
            .await;
            return Ok(Some((format!("Будильник установлен на {hhmm}."), vec![tc])));
        }
    }

    // 4. Playback controls
    if matches!(low.as_str(), "пауза" | "поставь на паузу" | "приостанови")
    {
        let tc = execute_tool("pause_music", json!({}), state).await;
        return Ok(Some(("Музыка на паузе.".into(), vec![tc])));
    }
    if matches!(
        low.as_str(),
        "продолжи" | "продолжай" | "играй" | "возобнови"
    ) {
        let tc = execute_tool("resume_music", json!({}), state).await;
        return Ok(Some(("Продолжаю воспроизведение.".into(), vec![tc])));
    }
    if matches!(
        low.as_str(),
        "стоп" | "хватит" | "выключи музыку" | "останови музыку"
    ) {
        let tc = execute_tool("stop_music", json!({}), state).await;
        return Ok(Some(("Воспроизведение остановлено.".into(), vec![tc])));
    }

    // 4b. Smart home control (scenes, room power, device power)
    if let Some(rest) = strip_any(
        &low,
        &["активируй сценарий ", "запусти сценарий ", "сценарий "],
    ) {
        let tc = execute_tool("activate_smart_scene", json!({ "scene": rest }), state).await;
        if tc.success {
            let sname = tc
                .result
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(rest);
            return Ok(Some((format!("Активирую сценарий «{sname}»."), vec![tc])));
        }
    }
    if let Some(rest) = strip_any(&low, &["выключи ", "отключи "]) {
        if matches!(
            rest,
            "всё" | "все" | "все устройства" | "всё в доме" | "все в доме" | "весь свет"
        ) {
            let tc = execute_tool(
                "set_room_power",
                json!({ "room": "все", "on": false }),
                state,
            )
            .await;
            if tc.success {
                return Ok(Some(("Выключаю все устройства.".into(), vec![tc])));
            }
        }
        if let Some(room) = strip_any(rest, &["всё в ", "все в ", "свет в "]) {
            let tc = execute_tool(
                "set_room_power",
                json!({ "room": room, "on": false }),
                state,
            )
            .await;
            if tc.success {
                return Ok(Some((
                    format!("Выключаю устройства в комнате «{room}»."),
                    vec![tc],
                )));
            }
        }
        let tc = execute_tool(
            "set_smart_device_power",
            json!({ "device": rest, "on": false }),
            state,
        )
        .await;
        if tc.success {
            let dev_name = tc
                .result
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(rest);
            return Ok(Some((format!("Выключаю: {dev_name}."), vec![tc])));
        }
    }
    if let Some(rest) = strip_any(&low, &["включи ", "зажги "]) {
        if let Some(room) = strip_any(rest, &["всё в ", "все в "]) {
            let tc =
                execute_tool("set_room_power", json!({ "room": room, "on": true }), state).await;
            if tc.success {
                return Ok(Some((
                    format!("Включаю устройства в комнате «{room}»."),
                    vec![tc],
                )));
            }
        }
        if state.smarthome.find_device_by_query(rest).await.is_ok() {
            let tc = execute_tool(
                "set_smart_device_power",
                json!({ "device": rest, "on": true }),
                state,
            )
            .await;
            if tc.success {
                let dev_name = tc
                    .result
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or(rest);
                return Ok(Some((format!("Включаю: {dev_name}."), vec![tc])));
            }
        }
    }

    // 5. Play radio / music
    if let Some(rest) = strip_any(
        &low,
        &["включи музыку ", "включи радио ", "поставь ", "включи "],
    ) {
        let (source_opt, cleaned_query) = extract_music_source_and_query(rest);
        let args = if let Some(src) = source_opt {
            json!({ "query": cleaned_query, "source": src })
        } else {
            json!({ "query": cleaned_query })
        };
        let tc = execute_tool("play_music", args, state).await;
        if tc.success {
            let title = tc
                .result
                .pointer("/current_track/title")
                .and_then(|v| v.as_str())
                .unwrap_or(&cleaned_query);
            return Ok(Some((format!("Включаю: {title}."), vec![tc])));
        }
        let err = tc
            .result
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("ошибка");
        let msg = if err.to_lowercase().contains("не найдено") {
            format!("Не нашёл «{cleaned_query}».")
        } else {
            "Не получилось включить.".to_string()
        };
        return Ok(Some((msg, vec![tc])));
    }

    // 6. Status
    if low.contains("статус")
        || low.contains("температур")
        || low.contains("как дела") && low.contains("колонк")
    {
        let tc = execute_tool("get_device_status", json!({}), state).await;
        let temp = tc
            .result
            .get("cpu_temp_c")
            .and_then(|v| v.as_f64())
            .map(|t| format!("{t:.0}°C"))
            .unwrap_or_else(|| "неизвестна".into());
        return Ok(Some((
            format!("Колонка работает в штатном режиме, температура процессора {temp}."),
            vec![tc],
        )));
    }

    Ok(None)
}

fn strip_any<'a>(s: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    for p in prefixes {
        if let Some(rest) = s.strip_prefix(p) {
            let t = rest.trim();
            if !t.is_empty() {
                return Some(t);
            }
        }
    }
    None
}

fn extract_first_number(s: &str) -> Option<u32> {
    s.split(|c: char| !c.is_ascii_digit())
        .find(|tok| !tok.is_empty())
        .and_then(|tok| tok.parse().ok())
}

fn extract_hh_mm(s: &str) -> Option<String> {
    for tok in s.split_whitespace() {
        let clean = tok.trim_matches(|c: char| !c.is_ascii_digit() && c != ':');
        if let Some((h, m)) = clean.split_once(':') {
            if let (Ok(hh), Ok(mm)) = (h.parse::<u32>(), m.parse::<u32>()) {
                if hh < 24 && mm < 60 {
                    return Some(format!("{hh:02}:{mm:02}"));
                }
            }
        }
    }
    None
}

pub fn extract_music_source_and_query(raw: &str) -> (Option<&'static str>, String) {
    let trimmed = raw.trim();
    let suffixes: &[(&str, &'static str)] = &[
        ("в яндекс музыке", "ymsearch"),
        ("на яндекс музыке", "ymsearch"),
        ("с яндекс музыки", "ymsearch"),
        ("яндекс музыка", "ymsearch"),
        ("в вк музыке", "vksearch"),
        ("на вк музыке", "vksearch"),
        ("в vk музыке", "vksearch"),
        ("в вконтакте", "vksearch"),
        ("во вконтакте", "vksearch"),
        ("вконтакте", "vksearch"),
        ("в вк", "vksearch"),
        ("в vk", "vksearch"),
        ("на саундклауде", "scsearch"),
        ("в саундклауде", "scsearch"),
        ("в саундклауд", "scsearch"),
        ("на soundcloud", "scsearch"),
        ("в soundcloud", "scsearch"),
        ("на ютуб музыке", "ytmsearch"),
        ("в ютуб музыке", "ytmsearch"),
        ("на youtube music", "ytmsearch"),
        ("в youtube music", "ytmsearch"),
        ("на ютубе", "ytsearch"),
        ("в ютубе", "ytsearch"),
        ("на youtube", "ytsearch"),
        ("в youtube", "ytsearch"),
    ];
    for (suffix, source) in suffixes {
        if let Some(prefix) = trimmed.strip_suffix(suffix) {
            let q = prefix.trim().trim_end_matches(',').trim();
            if !q.is_empty() {
                return (Some(source), q.to_string());
            }
        }
    }
    (None, trimmed.to_string())
}

fn sanitize_voice_response(raw: &str) -> String {
    // Strip fenced ```...``` code blocks completely.
    let mut no_code = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("```") {
        no_code.push_str(&rest[..start]);
        let after_start = &rest[start + 3..];
        if let Some(end) = after_start.find("```") {
            rest = &after_start[end + 3..];
        } else {
            rest = "";
            break;
        }
    }
    no_code.push_str(rest);

    // Strip markdown noise and collapse whitespace.
    let cleaned: String = no_code
        .chars()
        .map(|c| match c {
            '`' | '*' | '#' | '~' => ' ',
            '\n' | '\r' | '\t' => ' ',
            _ => c,
        })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return "Я не могу озвучить программный код.".to_string();
    }

    if collapsed.chars().count() <= MAX_VOICE_RESPONSE_CHARS {
        return collapsed;
    }

    let cut: String = collapsed.chars().take(MAX_VOICE_RESPONSE_CHARS).collect();
    if let Some(idx) = cut.rfind(['.', '!', '?']) {
        if idx > cut.len() / 3 {
            return cut[..=idx].trim().to_string();
        }
    }
    if let Some(idx) = cut.rfind(' ') {
        return cut[..idx].trim().to_string();
    }
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gigachat_functions_schema_contains_all_tools() {
        let schema = gigachat_functions_schema();
        let arr = schema
            .as_array()
            .expect("functions schema must be an array");
        assert_eq!(arr.len(), 22);
        for item in arr {
            assert!(item.get("name").and_then(|v| v.as_str()).is_some());
            assert!(item.get("description").and_then(|v| v.as_str()).is_some());
            assert_eq!(
                item.pointer("/parameters/type").and_then(|v| v.as_str()),
                Some("object")
            );
        }
    }

    #[test]
    fn openai_tools_schema_wraps_all_22_tools() {
        let tools = openai_tools_schema();
        let arr = tools.as_array().expect("tools schema must be an array");
        assert_eq!(arr.len(), 22);
        for item in arr {
            assert_eq!(item.get("type").and_then(|v| v.as_str()), Some("function"));
            assert!(item
                .pointer("/function/name")
                .and_then(|v| v.as_str())
                .is_some());
        }
    }

    #[test]
    fn clean_asr_artifacts_strips_trailing_noise_keeps_decimals() {
        assert_eq!(clean_asr_artifacts("выключи свет.ы"), "выключи свет");
        assert_eq!(clean_asr_artifacts("включи лампу. а"), "включи лампу");
        assert_eq!(clean_asr_artifacts("температура 23.5"), "температура 23.5");
        assert_eq!(clean_asr_artifacts("привет"), "привет");
    }

    #[test]
    fn ai_multi_config_defaults_and_serde() {
        let cfg: AiMultiConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(cfg.active_provider, AiProviderKind::Openai);
        assert_eq!(cfg.gigachat.scope, "GIGACHAT_API_PERS");
        assert_eq!(cfg.gigachat.model, "GigaChat");
        assert!(!cfg.gigachat.insecure_tls);
    }

    #[test]
    fn sanitize_voice_response_strips_code_and_caps_length() {
        let with_code = "Вот пример:\n```rust\nfn main() { println!(\"hi\"); }\n```\nГотово!";
        assert_eq!(sanitize_voice_response(with_code), "Вот пример: Готово!");

        let code_only = "```python\nprint(123)\n```";
        assert_eq!(
            sanitize_voice_response(code_only),
            "Я не могу озвучить программный код."
        );

        let long = "Первое короткое предложение. ".repeat(20);
        let out = sanitize_voice_response(&long);
        assert!(out.chars().count() <= MAX_VOICE_RESPONSE_CHARS);
        assert!(out.ends_with('.'));
    }

    #[test]
    fn extracts_music_source_from_russian_query() {
        assert_eq!(
            extract_music_source_and_query("кино в яндекс музыке"),
            (Some("ymsearch"), "кино".to_string())
        );
        assert_eq!(
            extract_music_source_and_query("ддт в вк музыке"),
            (Some("vksearch"), "ддт".to_string())
        );
        assert_eq!(
            extract_music_source_and_query("лоуфай на саундклауде"),
            (Some("scsearch"), "лоуфай".to_string())
        );
        assert_eq!(
            extract_music_source_and_query("джаз на ютуб музыке"),
            (Some("ytmsearch"), "джаз".to_string())
        );
        assert_eq!(
            extract_music_source_and_query("европа плюс"),
            (None, "европа плюс".to_string())
        );
    }
}
