use crate::ai::{
    sanitize_secret_text, AiStreamEvent, UpdateAiConfigRequest, UpsertMemoryFactRequest,
    UpsertPersonaRequest,
};
use crate::error::AppResult;
use crate::speech::spawn_streaming_speaker;
use crate::AppState;
use axum::{
    extract::{Path, Query, State},
    response::sse::{Event, KeepAlive, Sse},
    Json,
};
use futures_util::stream;
use serde::Deserialize;
use serde_json::{json, Value};
use std::convert::Infallible;

#[derive(Deserialize)]
pub struct HistoryQuery {
    pub session_id: Option<String>,
    #[serde(default)]
    pub memory_scope: Option<String>,
}

#[derive(Deserialize)]
pub struct MemoryScopeQuery {
    #[serde(default)]
    pub memory_scope: Option<String>,
}

#[derive(Deserialize)]
pub struct AskReq {
    pub prompt: String,
    pub session_id: Option<String>,
    #[serde(default)]
    pub persona_id: Option<String>,
    #[serde(default)]
    pub speak: bool,
}

pub async fn ai_status(State(state): State<AppState>) -> Json<Value> {
    Json(json!(state.ai.get_status().await))
}

pub async fn ai_set_config(
    State(state): State<AppState>,
    Json(cfg): Json<UpdateAiConfigRequest>,
) -> AppResult<Json<Value>> {
    let st = state.ai.set_config(cfg).await?;
    Ok(Json(json!(st)))
}

pub async fn ai_history(
    State(state): State<AppState>,
    Query(q): Query<HistoryQuery>,
) -> AppResult<Json<Value>> {
    let msgs = state
        .ai
        .history_scoped(q.session_id.as_deref(), q.memory_scope.as_deref())
        .await?;
    Ok(Json(json!({ "messages": msgs })))
}

pub async fn ai_ask(
    State(state): State<AppState>,
    Json(req): Json<AskReq>,
) -> AppResult<Json<Value>> {
    let reply = state
        .ai
        .ask_with_persona(
            &req.prompt,
            req.session_id.as_deref(),
            req.persona_id.as_deref(),
            &state,
        )
        .await?;
    if req.speak {
        let speech = state.speech.clone();
        let text = reply.response.clone();
        tokio::spawn(async move {
            let _ = speech.speak(&text).await;
        });
    }
    Ok(Json(json!(reply)))
}

pub async fn ai_ask_stream(
    State(state): State<AppState>,
    Json(req): Json<AskReq>,
) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    let (ai_tx, ai_rx) = tokio::sync::mpsc::channel::<AiStreamEvent>(64);
    let tts_tx = if req.speak {
        let (tx, _handle) = spawn_streaming_speaker(state.speech.clone(), false);
        Some(tx)
    } else {
        None
    };

    tokio::spawn(async move {
        let tx_err = ai_tx.clone();
        if let Err(e) = state
            .ai
            .ask_stream_with_persona(
                &req.prompt,
                req.session_id.as_deref(),
                req.persona_id.as_deref(),
                &state,
                ai_tx,
            )
            .await
        {
            let safe_msg = sanitize_secret_text(&e.to_string(), &[]);
            let _ = tx_err
                .send(AiStreamEvent::Error { message: safe_msg })
                .await;
        }
    });

    let sse_stream = stream::unfold((ai_rx, tts_tx), |(mut rx, mut tts)| async move {
        let ev = rx.recv().await?;
        let event_name = match &ev {
            AiStreamEvent::Chunk { delta } => {
                if let Some(ref tx) = tts {
                    let _ = tx.send(delta.clone()).await;
                }
                "chunk"
            }
            AiStreamEvent::ToolCall(_) => "tool_call",
            AiStreamEvent::Done(_) => {
                tts.take();
                "done"
            }
            AiStreamEvent::Error { .. } => {
                tts.take();
                "error"
            }
        };
        let payload = serde_json::to_string(&ev).unwrap_or_else(|_| "{}".into());
        let sse_ev = Event::default().event(event_name).data(payload);
        Some((Ok(sse_ev), (rx, tts)))
    });

    Sse::new(sse_stream).keep_alive(KeepAlive::default())
}

pub async fn ai_memory(
    State(state): State<AppState>,
    Query(q): Query<MemoryScopeQuery>,
) -> AppResult<Json<Value>> {
    let scope = q.memory_scope.as_deref().unwrap_or("default");
    let snapshot = state.ai.memory().get_snapshot(scope).await?;
    Ok(Json(json!(snapshot)))
}

pub async fn ai_memory_upsert_fact(
    State(state): State<AppState>,
    Json(req): Json<UpsertMemoryFactRequest>,
) -> AppResult<Json<Value>> {
    let fact = state.ai.memory().upsert_fact(req).await?;
    Ok(Json(json!(fact)))
}

pub async fn ai_memory_delete_fact(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    state.ai.memory().delete_fact(&id).await?;
    Ok(Json(json!({ "deleted": id })))
}

pub async fn ai_pending_list(
    State(state): State<AppState>,
    Query(q): Query<MemoryScopeQuery>,
) -> AppResult<Json<Value>> {
    let actions = state
        .ai
        .pending()
        .list_actions(q.memory_scope.as_deref())
        .await?;
    Ok(Json(json!({ "actions": actions })))
}

pub async fn ai_pending_cancel(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    state.ai.pending().cancel_action(&id).await?;
    Ok(Json(json!({ "cancelled": id })))
}

pub async fn ai_personas_list(State(state): State<AppState>) -> AppResult<Json<Value>> {
    let personas = state.ai.personas().list_personas().await?;
    let status = state.ai.get_status().await;
    Ok(Json(json!({
        "personas": personas,
        "active_persona_id": status.active_persona_id,
    })))
}

pub async fn ai_personas_upsert(
    State(state): State<AppState>,
    Json(req): Json<UpsertPersonaRequest>,
) -> AppResult<Json<Value>> {
    let persona = state.ai.personas().upsert_persona(req).await?;
    Ok(Json(json!(persona)))
}

pub async fn ai_personas_delete(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    state.ai.personas().delete_persona(&id).await?;
    Ok(Json(json!({ "deleted": id })))
}

pub async fn ai_personas_activate(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    let persona = state.ai.personas().activate_persona(&id).await?;
    Ok(Json(json!(persona)))
}
