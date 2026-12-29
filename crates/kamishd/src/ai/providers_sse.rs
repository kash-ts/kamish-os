use crate::ai::error::{classify_reqwest_error, ProviderError};
use crate::ai::validation::execute_tool_validated;
use crate::ai::{AiStreamEvent, ToolCallRecord};
use crate::AppState;
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tracing::debug;

pub struct SseStreamResult {
    pub content: String,
    pub function_call: Option<(String, Value)>,
    pub tool_calls: Vec<(String, String, Value)>,
    pub streamed_live: bool,
}

pub fn build_chat_messages(
    sys_prompt: &str,
    history_ctx: &[Value],
    user_prompt: &str,
) -> Vec<Value> {
    let mut messages = vec![json!({ "role": "system", "content": sys_prompt })];
    messages.extend(history_ctx.iter().cloned());
    messages.push(json!({ "role": "user", "content": user_prompt }));
    messages
}

pub fn default_tool_fallback(executed: &[ToolCallRecord]) -> String {
    if let Some(last) = executed.last() {
        if !last.success {
            return "Не удалось выполнить команду.".to_string();
        }
    }
    "Готово.".to_string()
}

pub async fn finalize_sse_text_or_fallback(
    sse_res: SseStreamResult,
    source_tag: &str,
    user_prompt: &str,
    state: &AppState,
    executed: &mut Vec<ToolCallRecord>,
    tx: &mpsc::Sender<AiStreamEvent>,
) -> String {
    if sse_res.streamed_live {
        return sse_res.content.trim().to_string();
    }
    let prev_len = executed.len();
    let out =
        parse_prompt_tools_text(&sse_res.content, source_tag, user_prompt, state, executed).await;
    for tc in &executed[prev_len..] {
        let _ = tx.send(AiStreamEvent::ToolCall(tc.clone())).await;
    }
    if !out.is_empty() {
        let _ = tx.send(AiStreamEvent::Chunk { delta: out.clone() }).await;
    }
    out
}

/// Consume an OpenAI/GigaChat SSE (`text/event-stream`) response and emit `AiStreamEvent::Chunk` tokens.
pub async fn consume_sse_response(
    resp: reqwest::Response,
    stream_tx: Option<&mpsc::Sender<AiStreamEvent>>,
    buffer_if_json_brace: bool,
    provider_name: &str,
    extra_secrets: &[&str],
) -> Result<SseStreamResult, ProviderError> {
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
            chunk_res.map_err(|e| classify_reqwest_error(provider_name, &e, extra_secrets))?;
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

    let function_call = (!fn_name.is_empty()).then(|| {
        let args = if let Some(obj) = fn_args_obj {
            obj
        } else if !fn_args_str.trim().is_empty() {
            serde_json::from_str::<Value>(&fn_args_str).unwrap_or_else(|_| json!({}))
        } else {
            json!({})
        };
        (fn_name, args)
    });

    let tool_calls: Vec<(String, String, Value)> = oai_tools
        .into_iter()
        .filter_map(|(idx, (id, name, args_str))| {
            (!name.is_empty()).then(|| {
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
                (call_id, name, args)
            })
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

/// Extract text or prompt-formatted JSON tool calls from accumulated text content,
/// validating each tool call against the user transcript.
pub async fn parse_prompt_tools_text(
    raw: &str,
    source_tag: &str,
    user_prompt: &str,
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
                executed
                    .push(execute_tool_validated(&c.name, c.arguments, user_prompt, state).await);
            }
        }
        parsed.response.unwrap_or_else(|| "Готово.".to_string())
    } else {
        cleaned_content.to_string()
    }
}

impl crate::ai::providers::ProviderRuntime {
    pub async fn complete_summary_text(
        &self,
        cfg: &crate::ai::config::AiMultiConfig,
        target: &crate::ai::failover::AttemptTarget,
        transcript: &str,
    ) -> Result<String, ProviderError> {
        use crate::ai::config::AiProviderKind;
        use crate::ai::error::classify_http_error;
        use crate::ai::providers::{GIGACHAT_CHAT_URL, GIGACHAT_FALLBACK_CHAT_URL};
        use std::sync::atomic::Ordering;

        let body = json!({
            "model": target.model,
            "messages": [
                { "role": "system", "content": "Сделай предельно краткий конспект диалога (1-2 предложения на русском без markdown и списков), сохранив ключевые факты и контекст." },
                { "role": "user", "content": transcript }
            ],
            "temperature": 0.1, "max_tokens": 160, "stream": false
        });
        let (resp, giga_tok) = match target.provider {
            AiProviderKind::Openai => {
                let url = format!(
                    "{}/chat/completions",
                    cfg.openai.base_url.trim_end_matches('/')
                );
                let resp = self
                    .openai_client
                    .post(&url)
                    .bearer_auth(&target.key)
                    .json(&body)
                    .send()
                    .await
                    .map_err(|e| classify_reqwest_error("openai", &e, &[&target.key]))?;
                (resp, None)
            }
            AiProviderKind::Gigachat => {
                let client = self.get_gigachat_client(cfg.gigachat.insecure_tls).await?;
                let tok = self
                    .fetch_gigachat_token(
                        &target.key,
                        &target.key_fp(),
                        &cfg.gigachat.scope,
                        cfg.gigachat.insecure_tls,
                    )
                    .await?;
                let url = if self.gigachat_preferred_url.load(Ordering::Relaxed) == 0 {
                    GIGACHAT_CHAT_URL
                } else {
                    GIGACHAT_FALLBACK_CHAT_URL
                };
                let resp = client
                    .post(url)
                    .bearer_auth(&tok)
                    .json(&body)
                    .send()
                    .await
                    .map_err(|e| classify_reqwest_error("gigachat", &e, &[&target.key, &tok]))?;
                (resp, Some(tok))
            }
        };
        let secrets: Vec<&str> = match giga_tok.as_deref() {
            Some(tok) => vec![&target.key, tok],
            None => vec![&target.key],
        };
        if !resp.status().is_success() {
            let (st, hdrs) = (resp.status().as_u16(), resp.headers().clone());
            let raw = resp.text().await.unwrap_or_default();
            return Err(classify_http_error(
                target.provider.as_str(),
                st,
                Some(&hdrs),
                &raw,
                &secrets,
            ));
        }
        let val: Value = resp
            .json()
            .await
            .map_err(|e| classify_reqwest_error(target.provider.as_str(), &e, &secrets))?;
        Ok(val
            .pointer("/choices/0/message/content")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string())
    }
}
