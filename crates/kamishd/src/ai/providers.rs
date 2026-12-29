use crate::ai::config::{GigaChatConfig, OpenAiConfig};
use crate::ai::error::{
    classify_http_error, classify_reqwest_error, sanitize_secret_text, AiErrorKind, ProviderError,
};
use crate::ai::failover::AttemptTarget;
use crate::ai::providers_sse::{
    build_chat_messages, consume_sse_response, default_tool_fallback,
    finalize_sse_text_or_fallback, SseStreamResult,
};
use crate::ai::tools_schema::{gigachat_functions_schema, openai_tools_schema};
use crate::ai::validation::execute_tool_validated;
use crate::ai::{AiStreamEvent, ToolCallRecord};
use crate::AppState;
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::{mpsc, Mutex};
use tracing::{debug, warn};
use uuid::Uuid;

pub(crate) const GIGACHAT_OAUTH_URL: &str = "https://ngw.devices.sberbank.ru:9443/api/v2/oauth";
pub(crate) const GIGACHAT_CHAT_URL: &str =
    "https://gigachat.devices.sberbank.ru/api/v1/chat/completions";
pub(crate) const GIGACHAT_FALLBACK_CHAT_URL: &str = "https://api.giga.chat/v1/chat/completions";
const MAX_TOOL_STEPS: usize = 3;

pub type TokenCache = Mutex<HashMap<String, (String, i64)>>;

pub struct ProviderRuntime {
    pub openai_client: Client,
    pub gigachat_client: Mutex<Option<(bool, Client)>>,
    pub gigachat_tokens: TokenCache,
    pub gigachat_preferred_url: AtomicUsize,
}

impl Default for ProviderRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl ProviderRuntime {
    pub fn new() -> Self {
        let openai_client = Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_default();
        Self {
            openai_client,
            gigachat_client: Mutex::new(None),
            gigachat_tokens: Mutex::new(HashMap::new()),
            gigachat_preferred_url: AtomicUsize::new(0),
        }
    }

    pub async fn clear_caches(&self) {
        self.gigachat_tokens.lock().await.clear();
        self.gigachat_preferred_url.store(0, Ordering::Relaxed);
    }

    pub(crate) async fn get_gigachat_client(
        &self,
        insecure_tls: bool,
    ) -> Result<Client, ProviderError> {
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
            .map_err(|e| ProviderError {
                kind: AiErrorKind::NetworkError,
                provider: "gigachat".into(),
                status_code: None,
                retry_after: None,
                detail: sanitize_secret_text(&e.to_string(), &[]),
            })?;
        *guard = Some((insecure_tls, client.clone()));
        Ok(client)
    }

    pub(crate) async fn fetch_gigachat_token(
        &self,
        auth_key: &str,
        key_fp: &str,
        scope: &str,
        insecure_tls: bool,
    ) -> Result<String, ProviderError> {
        let now_ms = chrono::Utc::now().timestamp_millis();
        if let Some((ref tok, exp)) = self.gigachat_tokens.lock().await.get(key_fp) {
            if exp - now_ms > 60_000 {
                return Ok(tok.clone());
            }
        }
        let client = self.get_gigachat_client(insecure_tls).await?;
        let resp = client
            .post(GIGACHAT_OAUTH_URL)
            .header("Accept", "application/json")
            .header("Authorization", format!("Basic {auth_key}"))
            .header("RqUID", Uuid::new_v4().to_string())
            .form(&[("scope", scope)])
            .send()
            .await
            .map_err(|e| classify_reqwest_error("gigachat", &e, &[auth_key]))?;

        if !resp.status().is_success() {
            let (st, hdrs) = (resp.status().as_u16(), resp.headers().clone());
            let body = resp.text().await.unwrap_or_default();
            let err = classify_http_error("gigachat", st, Some(&hdrs), &body, &[auth_key]);
            warn!("GigaChat OAuth failed: {}", err.safe_summary());
            return Err(err);
        }

        let val: Value = resp
            .json()
            .await
            .map_err(|e| classify_reqwest_error("gigachat", &e, &[auth_key]))?;
        let token = val
            .get("access_token")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ProviderError {
                kind: AiErrorKind::AuthInvalid,
                provider: "gigachat".into(),
                status_code: None,
                retry_after: None,
                detail: "GigaChat OAuth response missing access_token".into(),
            })?
            .to_string();
        let expires_at = val
            .get("expires_at")
            .and_then(|v| v.as_i64())
            .unwrap_or(now_ms + 25 * 60_000);
        self.gigachat_tokens
            .lock()
            .await
            .insert(key_fp.to_string(), (token.clone(), expires_at));
        Ok(token)
    }

    async fn post_gigachat_chat_stream(
        &self,
        cfg: &GigaChatConfig,
        target: &AttemptTarget,
        sid: &str,
        body: &Value,
        tx: Option<&mpsc::Sender<AiStreamEvent>>,
    ) -> Result<SseStreamResult, ProviderError> {
        let client = self.get_gigachat_client(cfg.insecure_tls).await?;
        let key_fp = target.key_fp();
        let urls = [GIGACHAT_CHAT_URL, GIGACHAT_FALLBACK_CHAT_URL];
        let start_idx = self.gigachat_preferred_url.load(Ordering::Relaxed).min(1);
        let mut last_err: Option<ProviderError> = None;

        for offset in 0..urls.len() {
            let url_idx = (start_idx + offset) % urls.len();
            let chat_url = urls[url_idx];
            for attempt in 0..2 {
                let tok = self
                    .fetch_gigachat_token(&target.key, &key_fp, &cfg.scope, cfg.insecure_tls)
                    .await?;
                let resp = client
                    .post(chat_url)
                    .header("Accept", "text/event-stream")
                    .header("X-Session-ID", sid)
                    .bearer_auth(&tok)
                    .json(body)
                    .send()
                    .await
                    .map_err(|e| classify_reqwest_error("gigachat", &e, &[&target.key, &tok]))?;

                let status = resp.status();
                if status == reqwest::StatusCode::UNAUTHORIZED && attempt == 0 {
                    warn!("GigaChat returned 401 on {chat_url}, invalidating per-key token cache");
                    self.gigachat_tokens.lock().await.remove(&key_fp);
                    continue;
                }
                if !status.is_success() {
                    let hdrs = resp.headers().clone();
                    let raw = resp.text().await.unwrap_or_default();
                    let sec = [target.key.as_str(), tok.as_str()];
                    let err =
                        classify_http_error("gigachat", status.as_u16(), Some(&hdrs), &raw, &sec);
                    if status == reqwest::StatusCode::NOT_FOUND && offset + 1 < urls.len() {
                        warn!("GigaChat 404 on {chat_url}: {}", err.safe_summary());
                        last_err = Some(err);
                        self.gigachat_preferred_url
                            .store((url_idx + 1) % urls.len(), Ordering::Relaxed);
                        break;
                    }
                    warn!("GigaChat failed on {chat_url}: {}", err.safe_summary());
                    return Err(err);
                }
                return consume_sse_response(resp, tx, false, "gigachat", &[&target.key, &tok])
                    .await;
            }
        }

        Err(last_err.unwrap_or(ProviderError {
            kind: AiErrorKind::AuthInvalid,
            provider: "gigachat".into(),
            status_code: Some(401),
            retry_after: None,
            detail: "GigaChat rejected authorization after token refresh".into(),
        }))
    }

    pub async fn call_openai_stream(
        &self,
        cfg: &OpenAiConfig,
        target: &AttemptTarget,
        sys_prompt: &str,
        history_ctx: &[Value],
        user_prompt: &str,
        state: &AppState,
        tx: &mpsc::Sender<AiStreamEvent>,
    ) -> Result<(String, Vec<ToolCallRecord>), ProviderError> {
        let url = format!("{}/chat/completions", cfg.base_url.trim_end_matches('/'));
        let mut messages = build_chat_messages(sys_prompt, history_ctx, user_prompt);
        let tools_schema = openai_tools_schema();
        let (mut executed, mut final_text) = (Vec::new(), String::new());

        for step in 0..MAX_TOOL_STEPS {
            let allow_tools = step + 1 < MAX_TOOL_STEPS;
            let req_body = json!({
                "model": target.model, "messages": messages, "tools": tools_schema,
                "tool_choice": if allow_tools { "auto" } else { "none" },
                "temperature": 0.2, "max_tokens": 220, "stream": true
            });
            let resp = match self
                .openai_client
                .post(&url)
                .bearer_auth(&target.key)
                .json(&req_body)
                .send()
                .await
            {
                Ok(r) => r,
                Err(e) => {
                    let err = classify_reqwest_error("openai", &e, &[&target.key]);
                    warn!("OpenAI request error: {}", err.safe_summary());
                    if !executed.is_empty() {
                        break;
                    }
                    return Err(err);
                }
            };
            if !resp.status().is_success() {
                let (st, hdrs) = (resp.status().as_u16(), resp.headers().clone());
                let body = resp.text().await.unwrap_or_default();
                let err = classify_http_error("openai", st, Some(&hdrs), &body, &[&target.key]);
                warn!("OpenAI API error: {}", err.safe_summary());
                if !executed.is_empty() {
                    break;
                }
                return Err(err);
            }

            let sse_res =
                consume_sse_response(resp, Some(tx), true, "openai", &[&target.key]).await?;
            if !sse_res.tool_calls.is_empty() && allow_tools {
                let mut assistant_calls = Vec::with_capacity(sse_res.tool_calls.len());
                let mut tool_msgs = Vec::with_capacity(sse_res.tool_calls.len());
                for (tc_id, fn_name, args) in sse_res.tool_calls {
                    debug!("openai tool_call[step={step}]: {fn_name}({args})");
                    let args_str = serde_json::to_string(&args).unwrap_or_else(|_| "{}".into());
                    assistant_calls.push(json!({
                        "id": tc_id, "type": "function",
                        "function": { "name": fn_name, "arguments": args_str }
                    }));
                    let record = execute_tool_validated(&fn_name, args, user_prompt, state).await;
                    let res_str =
                        serde_json::to_string(&record.result).unwrap_or_else(|_| "{}".into());
                    let _ = tx.send(AiStreamEvent::ToolCall(record.clone())).await;
                    executed.push(record);
                    tool_msgs
                        .push(json!({ "role": "tool", "tool_call_id": tc_id, "content": res_str }));
                }
                messages.push(json!({
                    "role": "assistant",
                    "content": if sse_res.content.is_empty() { Value::Null } else { Value::String(sse_res.content) },
                    "tool_calls": assistant_calls
                }));
                messages.extend(tool_msgs);
                continue;
            }
            final_text = finalize_sse_text_or_fallback(
                sse_res,
                "openai_api",
                user_prompt,
                state,
                &mut executed,
                tx,
            )
            .await;
            break;
        }
        if final_text.is_empty() {
            final_text = default_tool_fallback(&executed);
            let _ = tx
                .send(AiStreamEvent::Chunk {
                    delta: final_text.clone(),
                })
                .await;
        }
        Ok((final_text, executed))
    }

    pub async fn call_gigachat_stream(
        &self,
        cfg: &GigaChatConfig,
        target: &AttemptTarget,
        sid: &str,
        sys_prompt: &str,
        history_ctx: &[Value],
        user_prompt: &str,
        state: &AppState,
        tx: &mpsc::Sender<AiStreamEvent>,
    ) -> Result<(String, Vec<ToolCallRecord>), ProviderError> {
        let mut messages = build_chat_messages(sys_prompt, history_ctx, user_prompt);
        let fn_schema = gigachat_functions_schema();
        let (mut executed, mut final_text) = (Vec::new(), String::new());

        for step in 0..MAX_TOOL_STEPS {
            let allow_tools = step + 1 < MAX_TOOL_STEPS;
            let req_body = json!({
                "model": target.model, "messages": messages, "functions": fn_schema,
                "function_call": if allow_tools { "auto" } else { "none" },
                "temperature": 0.2, "max_tokens": if allow_tools { 180 } else { 256 }, "stream": true
            });
            let sse_res = match self
                .post_gigachat_chat_stream(cfg, target, sid, &req_body, Some(tx))
                .await
            {
                Ok(res) => res,
                Err(e) if !executed.is_empty() => {
                    warn!(
                        "GigaChat follow-up failed after tool call: {}",
                        e.safe_summary()
                    );
                    break;
                }
                Err(e) => return Err(e),
            };
            if allow_tools {
                if let Some((fn_name, args)) = sse_res.function_call {
                    debug!("gigachat function_call[step={step}]: {fn_name}({args})");
                    let record =
                        execute_tool_validated(&fn_name, args.clone(), user_prompt, state).await;
                    let fn_res =
                        serde_json::to_string(&record.result).unwrap_or_else(|_| "{}".into());
                    let _ = tx.send(AiStreamEvent::ToolCall(record.clone())).await;
                    executed.push(record);
                    messages.push(json!({
                        "role": "assistant", "content": "",
                        "function_call": { "name": fn_name, "arguments": args }
                    }));
                    messages
                        .push(json!({ "role": "function", "name": fn_name, "content": fn_res }));
                    continue;
                }
            }
            final_text = finalize_sse_text_or_fallback(
                sse_res,
                "gigachat",
                user_prompt,
                state,
                &mut executed,
                tx,
            )
            .await;
            break;
        }
        if final_text.is_empty() {
            final_text = default_tool_fallback(&executed);
            let _ = tx
                .send(AiStreamEvent::Chunk {
                    delta: final_text.clone(),
                })
                .await;
        }
        Ok((final_text, executed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn gigachat_token_cache_is_isolated_per_key_fingerprint() {
        let rt = ProviderRuntime::new();
        {
            let mut cache = rt.gigachat_tokens.lock().await;
            cache.insert("fp_key_1".into(), ("tok-1".into(), i64::MAX / 2));
            cache.insert("fp_key_2".into(), ("tok-2".into(), i64::MAX / 2));
        }
        {
            let mut cache = rt.gigachat_tokens.lock().await;
            cache.remove("fp_key_1");
            assert!(!cache.contains_key("fp_key_1"));
            assert_eq!(cache.get("fp_key_2").map(|v| v.0.as_str()), Some("tok-2"));
        }
        rt.clear_caches().await;
        assert!(rt.gigachat_tokens.lock().await.is_empty());
    }
}
