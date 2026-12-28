use crate::ai::{AiStreamEvent, UpdateAiConfigRequest};
use crate::audio::AudioRoute;
use crate::auth::{
    auth_middleware, change_password, login, logout, AuthUser, LoginFailureOutcome,
    SESSION_COOKIE_NAME, SESSION_TTL_SECS,
};
use crate::db::{get_kv, set_kv};
use crate::error::{AppError, AppResult};
use crate::smarthome::{
    cloud::TuyaCloudConfig, UpsertDeviceRequest, UpsertGatewayRequest, UpsertRoomRequest,
    UpsertSceneRequest,
};
use crate::speech::spawn_streaming_speaker;
use crate::system::collect_hardware_status;
use crate::AppState;
use axum::{
    extract::{
        ws::{Message, WebSocket},
        Extension, Path, Query, State, WebSocketUpgrade,
    },
    http::{header, HeaderValue, StatusCode},
    middleware,
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{delete, get, post},
    Json, Router,
};
use futures_util::{stream, SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::convert::Infallible;
use tower_http::{
    services::{ServeDir, ServeFile},
    trace::TraceLayer,
};

pub fn create_router(state: AppState) -> Router {
    let api = Router::new()
        // Public
        .route("/health", get(health))
        .route("/auth/login", post(auth_login))
        // Auth
        .route("/auth/session", get(auth_session))
        .route("/auth/change-password", post(auth_change_password))
        .route("/auth/logout", post(auth_logout))
        // Overview & Setup
        .route("/status", get(full_status))
        .route("/setup/status", get(setup_status))
        .route("/setup/complete", post(setup_complete))
        .route(
            "/dashboard/layout",
            get(get_dashboard_layout).put(put_dashboard_layout),
        )
        // Audio
        .route("/audio/volume", post(set_volume))
        .route("/audio/mute", post(set_mute))
        .route("/audio/route", post(set_route))
        .route("/audio/test-tone", post(play_test_tone))
        // Speech
        .route("/speech/status", get(speech_status))
        .route("/speech/voice", post(speech_set_voice))
        .route("/speech/speak", post(speech_speak))
        .route("/speech/capture/start", post(speech_capture_start))
        .route("/speech/capture/stop", post(speech_capture_stop))
        // Music
        .route("/music/status", get(music_status))
        .route("/music/search", get(music_search))
        .route("/music/play", post(music_play))
        .route("/music/pause", post(music_pause))
        .route("/music/resume", post(music_resume))
        .route("/music/stop", post(music_stop))
        .route("/music/next", post(music_next))
        .route("/music/radio", get(music_radio))
        .route(
            "/music/config",
            get(music_get_config).post(music_update_config),
        )
        // Alarms & Reminders
        .route("/alarms", get(list_alarms).post(create_alarm))
        .route("/alarms/stop", post(stop_alarm))
        .route("/alarms/{id}/toggle", post(toggle_alarm))
        .route("/alarms/{id}", delete(delete_alarm))
        .route("/reminders", get(list_reminders).post(create_reminder))
        .route("/reminders/{id}", delete(delete_reminder))
        // AI
        .route("/ai/status", get(ai_status))
        .route("/ai/config", post(ai_set_config))
        .route("/ai/history", get(ai_history))
        .route("/ai/ask", post(ai_ask))
        .route("/ai/ask/stream", post(ai_ask_stream))
        // Network & Bluetooth
        .route("/network/status", get(network_status))
        .route("/network/scan", get(network_scan))
        .route("/network/connect", post(network_connect))
        .route("/bluetooth/status", get(bt_status))
        .route("/bluetooth/power", post(bt_power))
        .route("/bluetooth/discoverable", post(bt_discoverable))
        .route("/bluetooth/connect", post(bt_connect))
        .route("/bluetooth/disconnect", post(bt_disconnect))
        // Smart Home (Tuya Local)
        .route("/smarthome/discovered", get(smarthome_discovered))
        .route(
            "/smarthome/gateways",
            get(smarthome_list_gateways).post(smarthome_upsert_gateway),
        )
        .route(
            "/smarthome/gateways/{gw_id}",
            delete(smarthome_delete_gateway),
        )
        .route(
            "/smarthome/gateways/{gw_id}/sync-cloud",
            post(smarthome_sync_gateway_cloud),
        )
        .route("/smarthome/cloud/status", get(smarthome_cloud_status))
        .route("/smarthome/cloud/config", post(smarthome_cloud_config))
        .route(
            "/smarthome/devices",
            get(smarthome_list_devices).post(smarthome_upsert_device),
        )
        .route("/smarthome/devices/{id}", delete(smarthome_delete_device))
        .route("/smarthome/devices/{id}/dps", post(smarthome_set_dps))
        .route("/smarthome/devices/{id}/power", post(smarthome_set_power))
        .route(
            "/smarthome/devices/{id}/brightness",
            post(smarthome_set_brightness),
        )
        .route("/smarthome/devices/{id}/color", post(smarthome_set_color))
        .route("/smarthome/pairing", post(smarthome_set_pairing))
        .route(
            "/smarthome/scenes",
            get(smarthome_list_scenes).post(smarthome_upsert_scene),
        )
        .route("/smarthome/scenes/{id}", delete(smarthome_delete_scene))
        .route(
            "/smarthome/scenes/{id}/activate",
            post(smarthome_activate_scene),
        )
        .route(
            "/smarthome/rooms",
            get(smarthome_list_rooms).post(smarthome_create_room),
        )
        .route("/smarthome/rooms/{id}", delete(smarthome_delete_room))
        .route("/smarthome/rooms/{room}/power", post(smarthome_room_power))
        .route("/smarthome/power-all", post(smarthome_power_all))
        // System power, time & logs
        .route("/system/reboot", post(system_reboot))
        .route("/system/poweroff", post(system_poweroff))
        .route("/system/time", get(system_get_time).post(system_set_time))
        .route("/system/hostname", post(system_set_hostname))
        .route("/system/logs", get(system_logs))
        .route("/system/logs/clear", post(system_logs_clear))
        .route("/system/logs/export", get(system_logs_export))
        .route(
            "/system/logs/level",
            get(system_logs_get_level).post(system_logs_set_level),
        )
        // WebSocket
        .route("/events", get(ws_events))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth_middleware,
        ));

    let index_html = state.config.dist_dir.join("index.html");
    let spa = ServeDir::new(&state.config.dist_dir).not_found_service(ServeFile::new(index_html));

    Router::new()
        .nest("/api", api)
        .fallback_service(spa)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

async fn health(State(state): State<AppState>) -> Json<Value> {
    let hw = tokio::task::spawn_blocking(collect_hardware_status)
        .await
        .ok();
    Json(json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
        "uptime_secs": state.started_at.elapsed().as_secs(),
        "cpu_temp_c": hw.as_ref().and_then(|h| h.cpu_temp_c),
        "throttled": hw.as_ref().map(|h| h.throttled).unwrap_or(false),
    }))
}

#[derive(Deserialize)]
struct LoginReq {
    username: String,
    password: String,
}

async fn auth_login(
    State(state): State<AppState>,
    Json(req): Json<LoginReq>,
) -> AppResult<Response> {
    state.login_limiter.check().await?;
    match login(&state.db, &req.username, &req.password).await {
        Ok((token, user)) => {
            state.login_limiter.record_success().await;
            let mut resp = Json(json!({ "token": token, "user": user })).into_response();
            let cookie = format!(
                "{SESSION_COOKIE_NAME}={token}; HttpOnly; Path=/; SameSite=Lax; Max-Age={SESSION_TTL_SECS}"
            );
            if let Ok(val) = HeaderValue::from_str(&cookie) {
                resp.headers_mut().insert(header::SET_COOKIE, val);
            }
            Ok(resp)
        }
        Err(AppError::InvalidCredentials { .. }) => {
            match state.login_limiter.record_failure().await {
                LoginFailureOutcome::Locked(secs) => Err(AppError::TooManyRequests {
                    message: "Превышено максимальное количество попыток".into(),
                    retry_after_secs: secs,
                }),
                LoginFailureOutcome::Remaining(rem) => Err(AppError::InvalidCredentials {
                    remaining_attempts: Some(rem),
                }),
            }
        }
        Err(e) => Err(e),
    }
}

async fn auth_session(Extension(user): Extension<AuthUser>) -> Json<Value> {
    Json(json!({ "authenticated": true, "user": user }))
}

#[derive(Deserialize)]
struct ChangePwdReq {
    old_password: String,
    new_password: String,
}

async fn auth_change_password(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    token: Option<Extension<String>>,
    Json(req): Json<ChangePwdReq>,
) -> AppResult<Json<Value>> {
    let keep = token.as_ref().map(|Extension(t)| t.as_str());
    change_password(
        &state.db,
        &user.id,
        &req.old_password,
        &req.new_password,
        keep,
    )
    .await?;
    Ok(Json(json!({ "status": "ok" })))
}

async fn auth_logout(
    State(state): State<AppState>,
    token: Option<Extension<String>>,
) -> AppResult<Response> {
    if let Some(Extension(tok)) = token {
        let _ = logout(&state.db, &tok).await;
    }
    let mut resp = Json(json!({ "status": "ok" })).into_response();
    let clear = format!("{SESSION_COOKIE_NAME}=; HttpOnly; Path=/; Max-Age=0");
    if let Ok(val) = HeaderValue::from_str(&clear) {
        resp.headers_mut().insert(header::SET_COOKIE, val);
    }
    Ok(resp)
}

async fn full_status(State(state): State<AppState>) -> Json<Value> {
    let (hw, audio, speech, network, bluetooth, music, ai) = tokio::join!(
        tokio::task::spawn_blocking(collect_hardware_status),
        state.audio.get_status(),
        state.speech.get_status(),
        state.network.wifi_status(),
        state.network.bluetooth_status(),
        state.music.get_status(),
        state.ai.get_status(),
    );
    let setup_completed = get_kv(&state.db, "setup:completed")
        .await
        .map(|v| v == "true")
        .unwrap_or(false);

    Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "daemon_uptime_secs": state.started_at.elapsed().as_secs(),
        "setup_completed": setup_completed,
        "hardware": hw.ok(),
        "audio": audio,
        "speech": speech,
        "network": network,
        "bluetooth": bluetooth,
        "music": music,
        "ai": ai,
    }))
}

async fn setup_status(State(state): State<AppState>) -> Json<Value> {
    let completed = get_kv(&state.db, "setup:completed")
        .await
        .map(|v| v == "true")
        .unwrap_or(false);
    Json(json!({ "completed": completed }))
}

async fn setup_complete(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
) -> AppResult<Json<Value>> {
    if user.must_change_password {
        return Err(AppError::BadRequest(
            "Сначала необходимо сменить пароль по умолчанию".into(),
        ));
    }
    set_kv(&state.db, "setup:completed", "true").await?;
    state
        .events
        .emit("setup_completed", json!({ "completed": true }));
    Ok(Json(json!({ "status": "ok", "completed": true })))
}

const KV_DASHBOARD_LAYOUT: &str = "dashboard:layout";
const MAX_DASHBOARD_WIDGETS: usize = 24;
const ALLOWED_WIDGET_TYPES: &[&str] = &[
    "smarthome_device",
    "smarthome_room",
    "smarthome_scenes",
    "smarthome_sensors",
    "smarthome_summary",
    "audio_volume",
    "music_player",
    "ai_command",
    "alarms_reminders",
    "clock",
    "system_resources",
];
const ALLOWED_WIDGET_SIZES: &[&str] = &["1x1", "2x1", "2x2", "4x1"];

fn default_schema_version() -> u32 {
    1
}

fn default_settings_object() -> Value {
    Value::Object(serde_json::Map::new())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct DashboardWidgetConfig {
    id: String,
    #[serde(rename = "type")]
    widget_type: String,
    size: String,
    #[serde(default)]
    order: u32,
    #[serde(default = "default_settings_object")]
    settings: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct DashboardLayout {
    #[serde(default = "default_schema_version")]
    schema_version: u32,
    #[serde(default)]
    preset: Option<String>,
    #[serde(default)]
    widgets: Vec<DashboardWidgetConfig>,
}

fn validate_dashboard_layout(layout: &DashboardLayout) -> AppResult<()> {
    if layout.schema_version != 1 {
        return Err(AppError::BadRequest(format!(
            "Неподдерживаемая версия схемы раскладки: {}",
            layout.schema_version
        )));
    }
    if layout.widgets.len() > MAX_DASHBOARD_WIDGETS {
        return Err(AppError::BadRequest(format!(
            "Слишком много виджетов (максимум {MAX_DASHBOARD_WIDGETS})"
        )));
    }

    let mut seen_ids = std::collections::HashSet::with_capacity(layout.widgets.len());
    for widget in &layout.widgets {
        let id = widget.id.trim();
        if id.is_empty() || id.len() > 64 {
            return Err(AppError::BadRequest(
                "Некорректный идентификатор виджета".into(),
            ));
        }
        if !seen_ids.insert(id) {
            return Err(AppError::BadRequest(format!(
                "Повторяющийся идентификатор виджета: {id}"
            )));
        }
        if !ALLOWED_WIDGET_TYPES.contains(&widget.widget_type.as_str()) {
            return Err(AppError::BadRequest(format!(
                "Неизвестный тип виджета: {}",
                widget.widget_type
            )));
        }
        if !ALLOWED_WIDGET_SIZES.contains(&widget.size.as_str()) {
            return Err(AppError::BadRequest(format!(
                "Недопустимый размер виджета: {}",
                widget.size
            )));
        }
        if !widget.settings.is_object() {
            return Err(AppError::BadRequest(
                "Настройки виджета должны быть JSON-объектом".into(),
            ));
        }
    }
    Ok(())
}

async fn get_dashboard_layout(State(state): State<AppState>) -> AppResult<Json<Value>> {
    let raw = get_kv(&state.db, KV_DASHBOARD_LAYOUT).await;
    let layout = match raw {
        Some(text) => match serde_json::from_str::<DashboardLayout>(&text) {
            Ok(parsed) => Some(parsed),
            Err(e) => {
                tracing::warn!("Failed to parse saved dashboard layout: {e}");
                None
            }
        },
        None => None,
    };
    Ok(Json(json!({ "layout": layout })))
}

async fn put_dashboard_layout(
    State(state): State<AppState>,
    Json(mut layout): Json<DashboardLayout>,
) -> AppResult<Json<Value>> {
    validate_dashboard_layout(&layout)?;
    for (idx, widget) in layout.widgets.iter_mut().enumerate() {
        widget.id = widget.id.trim().to_string();
        widget.order = idx as u32;
    }
    let serialized = serde_json::to_string(&layout)
        .map_err(|e| AppError::Internal(format!("Ошибка сериализации раскладки: {e}")))?;
    set_kv(&state.db, KV_DASHBOARD_LAYOUT, &serialized).await?;
    state.events.emit(
        "dashboard_layout_updated",
        json!({ "count": layout.widgets.len() }),
    );
    Ok(Json(json!({ "layout": layout })))
}

#[derive(Deserialize)]
struct VolumeReq {
    volume: u8,
}

async fn set_volume(State(state): State<AppState>, Json(req): Json<VolumeReq>) -> Json<Value> {
    let applied = state.audio.set_volume(req.volume);
    Json(json!({ "volume": applied, "safe_ceiling": state.audio.get_safe_ceiling() }))
}

#[derive(Deserialize)]
struct MuteReq {
    muted: bool,
}

async fn set_mute(State(state): State<AppState>, Json(req): Json<MuteReq>) -> Json<Value> {
    state.audio.set_muted(req.muted);
    Json(json!({ "muted": state.audio.is_muted() }))
}

#[derive(Deserialize)]
struct RouteReq {
    route: AudioRoute,
}

async fn set_route(State(state): State<AppState>, Json(req): Json<RouteReq>) -> Json<Value> {
    state.audio.set_route(req.route).await;
    Json(json!({ "route": req.route }))
}

async fn play_test_tone(State(state): State<AppState>) -> Json<Value> {
    state.audio.play_chime().await;
    Json(json!({ "status": "ok" }))
}

async fn speech_status(State(state): State<AppState>) -> Json<Value> {
    Json(json!(state.speech.get_status().await))
}

#[derive(Deserialize)]
struct VoiceReq {
    voice: String,
}

async fn speech_set_voice(
    State(state): State<AppState>,
    Json(req): Json<VoiceReq>,
) -> AppResult<Json<Value>> {
    state.speech.set_voice(&req.voice).await?;
    Ok(Json(json!({ "status": "ok", "voice": req.voice })))
}

#[derive(Deserialize)]
struct SpeakReq {
    text: String,
}

async fn speech_speak(
    State(state): State<AppState>,
    Json(req): Json<SpeakReq>,
) -> AppResult<Json<Value>> {
    state.speech.speak(&req.text).await?;
    Ok(Json(json!({ "status": "ok" })))
}

async fn speech_capture_start(State(state): State<AppState>) -> Json<Value> {
    let started = state.speech.start_capture(state.clone()).await;
    Json(json!({ "started": started }))
}

async fn speech_capture_stop(State(state): State<AppState>) -> Json<Value> {
    state.speech.stop_capture().await;
    Json(json!({ "stopped": true }))
}

async fn music_status(State(state): State<AppState>) -> Json<Value> {
    Json(json!(state.music.get_status().await))
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
    #[serde(default = "default_src")]
    source: String,
}
fn default_src() -> String {
    "ytsearch".to_string()
}

async fn music_search(
    State(state): State<AppState>,
    Query(q): Query<SearchQuery>,
) -> AppResult<Json<Value>> {
    let tracks = state.music.search(&q.q, &q.source).await?;
    Ok(Json(json!({ "tracks": tracks })))
}

#[derive(Deserialize)]
struct PlayReq {
    #[serde(default)]
    query: String,
    #[serde(default = "default_src")]
    source: String,
    track: Option<crate::music::Track>,
}

async fn music_play(
    State(state): State<AppState>,
    Json(req): Json<PlayReq>,
) -> AppResult<Json<Value>> {
    let status = if let Some(t) = req.track {
        state.music.play(t).await?
    } else {
        state.music.play_query(&req.query, &req.source).await?
    };
    Ok(Json(json!(status)))
}

async fn music_pause(State(state): State<AppState>) -> AppResult<Json<Value>> {
    Ok(Json(json!(state.music.pause().await?)))
}

async fn music_resume(State(state): State<AppState>) -> AppResult<Json<Value>> {
    Ok(Json(json!(state.music.resume().await?)))
}

async fn music_stop(State(state): State<AppState>) -> AppResult<Json<Value>> {
    Ok(Json(json!(state.music.stop().await?)))
}

async fn music_next(State(state): State<AppState>) -> AppResult<Json<Value>> {
    Ok(Json(json!(state.music.next().await?)))
}

async fn music_radio(State(state): State<AppState>) -> AppResult<Json<Value>> {
    Ok(Json(json!({ "stations": state.music.list_radio().await? })))
}

async fn music_get_config(State(state): State<AppState>) -> Json<Value> {
    Json(json!(state.music.get_providers_config().await))
}

async fn music_update_config(
    State(state): State<AppState>,
    Json(req): Json<crate::music::UpdateMusicTokensRequest>,
) -> AppResult<Json<Value>> {
    Ok(Json(json!(state.music.update_provider_tokens(req).await?)))
}

async fn list_alarms(State(state): State<AppState>) -> AppResult<Json<Value>> {
    Ok(Json(
        json!({ "alarms": state.scheduler.list_alarms().await? }),
    ))
}

#[derive(Deserialize)]
struct CreateAlarmReq {
    time: String,
    recurrence: Option<String>,
    label: Option<String>,
    timezone: Option<String>,
}

async fn create_alarm(
    State(state): State<AppState>,
    Json(req): Json<CreateAlarmReq>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let alarm = state
        .scheduler
        .create_alarm(
            &req.time,
            req.recurrence.as_deref(),
            req.label.as_deref(),
            req.timezone.as_deref(),
        )
        .await?;
    Ok((StatusCode::CREATED, Json(json!(alarm))))
}

#[derive(Deserialize)]
struct ToggleReq {
    enabled: bool,
}

async fn toggle_alarm(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<ToggleReq>,
) -> AppResult<Json<Value>> {
    state.scheduler.toggle_alarm(&id, req.enabled).await?;
    Ok(Json(json!({ "status": "ok" })))
}

async fn delete_alarm(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    state.scheduler.delete_alarm(&id).await?;
    Ok(Json(json!({ "status": "ok" })))
}

async fn stop_alarm(State(state): State<AppState>) -> AppResult<Json<Value>> {
    let stopped = state.audio.stop_alarm().await;
    Ok(Json(json!({ "stopped": stopped, "alarm_ringing": false })))
}

async fn list_reminders(State(state): State<AppState>) -> AppResult<Json<Value>> {
    Ok(Json(
        json!({ "reminders": state.scheduler.list_reminders().await? }),
    ))
}

#[derive(Deserialize)]
struct CreateReminderReq {
    text: String,
    minutes: Option<i64>,
    trigger_at: Option<String>,
}

async fn create_reminder(
    State(state): State<AppState>,
    Json(req): Json<CreateReminderReq>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let rem = state
        .scheduler
        .create_reminder(&req.text, req.minutes, req.trigger_at.as_deref())
        .await?;
    Ok((StatusCode::CREATED, Json(json!(rem))))
}

async fn delete_reminder(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    state.scheduler.delete_reminder(&id).await?;
    Ok(Json(json!({ "status": "ok" })))
}

async fn ai_status(State(state): State<AppState>) -> Json<Value> {
    Json(json!(state.ai.get_status().await))
}

async fn ai_set_config(
    State(state): State<AppState>,
    Json(cfg): Json<UpdateAiConfigRequest>,
) -> AppResult<Json<Value>> {
    let st = state.ai.set_config(cfg).await?;
    Ok(Json(json!(st)))
}

#[derive(Deserialize)]
struct HistoryQuery {
    session_id: Option<String>,
}

async fn ai_history(
    State(state): State<AppState>,
    Query(q): Query<HistoryQuery>,
) -> AppResult<Json<Value>> {
    let msgs = state.ai.history(&state, q.session_id.as_deref()).await?;
    Ok(Json(json!({ "messages": msgs })))
}

#[derive(Deserialize)]
struct AskReq {
    prompt: String,
    session_id: Option<String>,
    #[serde(default)]
    speak: bool,
}

async fn ai_ask(State(state): State<AppState>, Json(req): Json<AskReq>) -> AppResult<Json<Value>> {
    let reply = state
        .ai
        .ask(&req.prompt, req.session_id.as_deref(), &state)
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

async fn ai_ask_stream(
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
            .ask_stream(&req.prompt, req.session_id.as_deref(), &state, ai_tx)
            .await
        {
            let _ = tx_err
                .send(AiStreamEvent::Error {
                    message: e.to_string(),
                })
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

async fn network_status(State(state): State<AppState>) -> Json<Value> {
    Json(json!(state.network.wifi_status().await))
}

async fn network_scan(State(state): State<AppState>) -> AppResult<Json<Value>> {
    let nets = state.network.wifi_scan().await?;
    Ok(Json(json!({ "networks": nets })))
}

#[derive(Deserialize)]
struct WifiConnectReq {
    ssid: String,
    password: Option<String>,
}

async fn network_connect(
    State(state): State<AppState>,
    Json(req): Json<WifiConnectReq>,
) -> AppResult<Json<Value>> {
    state
        .network
        .wifi_connect(&req.ssid, req.password.as_deref())
        .await?;
    Ok(Json(json!({ "status": "ok" })))
}

async fn bt_status(State(state): State<AppState>) -> Json<Value> {
    Json(json!(state.network.bluetooth_status().await))
}

#[derive(Deserialize)]
struct BoolReq {
    enabled: bool,
}

async fn bt_power(
    State(state): State<AppState>,
    Json(req): Json<BoolReq>,
) -> AppResult<Json<Value>> {
    state.network.bluetooth_power(req.enabled).await?;
    Ok(Json(json!({ "status": "ok" })))
}

async fn bt_discoverable(
    State(state): State<AppState>,
    Json(req): Json<BoolReq>,
) -> AppResult<Json<Value>> {
    state.network.bluetooth_discoverable(req.enabled).await?;
    Ok(Json(json!({ "status": "ok" })))
}

#[derive(Deserialize)]
struct MacReq {
    mac: String,
}

async fn bt_connect(
    State(state): State<AppState>,
    Json(req): Json<MacReq>,
) -> AppResult<Json<Value>> {
    state.network.bluetooth_connect(&req.mac).await?;
    let info = state.network.bluetooth_device_info(&req.mac).await;
    // Only route speaker output to Bluetooth when connecting an external BT speaker/headphones
    // (Audio Sink without Audio Source). Phones act as Audio Source streaming into Kamish.
    let is_external_sink = info
        .as_ref()
        .map(|d| d.audio_sink && !d.audio_source)
        .unwrap_or(false);
    if is_external_sink {
        state
            .audio
            .set_route(crate::audio::AudioRoute::BluetoothSink)
            .await;
    }
    Ok(Json(json!({ "status": "ok" })))
}

async fn bt_disconnect(
    State(state): State<AppState>,
    Json(req): Json<MacReq>,
) -> AppResult<Json<Value>> {
    state.network.bluetooth_disconnect(&req.mac).await?;
    state
        .audio
        .set_route(crate::audio::AudioRoute::Es8389LineOut)
        .await;
    Ok(Json(json!({ "status": "ok" })))
}

async fn smarthome_discovered(State(state): State<AppState>) -> AppResult<Json<Value>> {
    let list = state.smarthome.list_discovered().await;
    Ok(Json(json!({ "devices": list })))
}

async fn smarthome_list_gateways(State(state): State<AppState>) -> AppResult<Json<Value>> {
    let gateways = state.smarthome.list_gateways().await?;
    Ok(Json(json!({ "gateways": gateways })))
}

async fn smarthome_upsert_gateway(
    State(state): State<AppState>,
    Json(req): Json<UpsertGatewayRequest>,
) -> AppResult<Json<Value>> {
    let gw = state.smarthome.upsert_gateway(req).await?;
    Ok(Json(json!(gw)))
}

async fn smarthome_delete_gateway(
    State(state): State<AppState>,
    Path(gw_id): Path<String>,
) -> AppResult<Json<Value>> {
    state.smarthome.delete_gateway(&gw_id).await?;
    Ok(Json(json!({ "deleted": gw_id })))
}

async fn smarthome_list_devices(State(state): State<AppState>) -> AppResult<Json<Value>> {
    let devices = state.smarthome.list_devices().await?;
    Ok(Json(json!({ "devices": devices })))
}

async fn smarthome_upsert_device(
    State(state): State<AppState>,
    Json(req): Json<UpsertDeviceRequest>,
) -> AppResult<Json<Value>> {
    let dev = state.smarthome.upsert_device(req).await?;
    Ok(Json(json!(dev)))
}

async fn smarthome_delete_device(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    state.smarthome.delete_device(&id).await?;
    Ok(Json(json!({ "deleted": id })))
}

#[derive(Deserialize)]
struct SetDpsBody {
    dps: Value,
}

async fn smarthome_set_dps(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SetDpsBody>,
) -> AppResult<Json<Value>> {
    state.smarthome.set_device_dps(&id, body.dps).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn smarthome_cloud_status(State(state): State<AppState>) -> AppResult<Json<Value>> {
    let st = state.smarthome.get_cloud_status().await;
    Ok(Json(json!(st)))
}

async fn smarthome_cloud_config(
    State(state): State<AppState>,
    Json(cfg): Json<TuyaCloudConfig>,
) -> AppResult<Json<Value>> {
    let st = state.smarthome.set_cloud_config(cfg).await?;
    Ok(Json(json!(st)))
}

async fn smarthome_sync_gateway_cloud(
    State(state): State<AppState>,
    Path(gw_id): Path<String>,
) -> AppResult<Json<Value>> {
    let synced = state.smarthome.sync_gateway_cloud(&gw_id).await?;
    Ok(Json(json!({ "synced": synced })))
}

#[derive(Deserialize)]
struct PowerBody {
    on: bool,
}

async fn smarthome_set_power(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<PowerBody>,
) -> AppResult<Json<Value>> {
    let devs = state.smarthome.list_devices().await?;
    let dev = devs
        .into_iter()
        .find(|d| d.id == id)
        .ok_or_else(|| crate::error::AppError::NotFound("Устройство не найдено".into()))?;
    state
        .smarthome
        .set_device_dps(&id, json!({ dev.power_dp: body.on }))
        .await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct BrightnessBody {
    percent: u8,
}

async fn smarthome_set_brightness(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<BrightnessBody>,
) -> AppResult<Json<Value>> {
    let devs = state.smarthome.list_devices().await?;
    let dev = devs
        .into_iter()
        .find(|d| d.id == id)
        .ok_or_else(|| crate::error::AppError::NotFound("Устройство не найдено".into()))?;
    state
        .smarthome
        .set_device_brightness(&dev.name, body.percent)
        .await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct ColorBody {
    color: String,
}

async fn smarthome_set_color(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ColorBody>,
) -> AppResult<Json<Value>> {
    let devs = state.smarthome.list_devices().await?;
    let dev = devs
        .into_iter()
        .find(|d| d.id == id)
        .ok_or_else(|| crate::error::AppError::NotFound("Устройство не найдено".into()))?;
    state
        .smarthome
        .set_device_color(&dev.name, &body.color)
        .await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct PairingBody {
    active: bool,
}

async fn smarthome_set_pairing(
    State(state): State<AppState>,
    Json(body): Json<PairingBody>,
) -> AppResult<Json<Value>> {
    state.smarthome.set_pairing_mode(body.active).await;
    Ok(Json(json!({ "active": body.active })))
}

async fn smarthome_list_scenes(State(state): State<AppState>) -> AppResult<Json<Value>> {
    let scenes = state.smarthome.list_scenes().await?;
    Ok(Json(json!({ "scenes": scenes })))
}

async fn smarthome_upsert_scene(
    State(state): State<AppState>,
    Json(req): Json<UpsertSceneRequest>,
) -> AppResult<Json<Value>> {
    let scene = state.smarthome.upsert_scene(req).await?;
    Ok(Json(json!(scene)))
}

async fn smarthome_delete_scene(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    state.smarthome.delete_scene(&id).await?;
    Ok(Json(json!({ "deleted": id })))
}

async fn smarthome_activate_scene(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    let scene = state.smarthome.activate_scene(&id).await?;
    Ok(Json(json!(scene)))
}

async fn smarthome_list_rooms(State(state): State<AppState>) -> AppResult<Json<Value>> {
    let rooms = state.smarthome.list_rooms().await?;
    Ok(Json(json!({ "rooms": rooms })))
}

async fn smarthome_create_room(
    State(state): State<AppState>,
    Json(req): Json<UpsertRoomRequest>,
) -> AppResult<Json<Value>> {
    let room = state.smarthome.create_room(&req.name).await?;
    Ok(Json(json!(room)))
}

async fn smarthome_delete_room(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    state.smarthome.delete_room(&id).await?;
    Ok(Json(json!({ "deleted": id })))
}

async fn smarthome_room_power(
    State(state): State<AppState>,
    Path(room): Path<String>,
    Json(body): Json<PowerBody>,
) -> AppResult<Json<Value>> {
    let devs = state.smarthome.set_room_power(&room, body.on).await?;
    Ok(Json(
        json!({ "room": room, "count": devs.len(), "on": body.on }),
    ))
}

async fn smarthome_power_all(
    State(state): State<AppState>,
    Json(body): Json<PowerBody>,
) -> AppResult<Json<Value>> {
    let count = state.smarthome.set_all_power(body.on).await?;
    Ok(Json(json!({ "count": count, "on": body.on })))
}

async fn system_reboot() -> AppResult<Json<Value>> {
    tokio::spawn(async {
        tokio::time::sleep(tokio::time::Duration::from_millis(500)).await;
        let _ = tokio::process::Command::new("systemctl")
            .arg("reboot")
            .status()
            .await;
    });
    Ok(Json(json!({ "status": "rebooting" })))
}

async fn system_poweroff() -> AppResult<Json<Value>> {
    tokio::spawn(async {
        tokio::time::sleep(tokio::time::Duration::from_millis(500)).await;
        let _ = tokio::process::Command::new("systemctl")
            .arg("poweroff")
            .status()
            .await;
    });
    Ok(Json(json!({ "status": "powering_off" })))
}

#[derive(Deserialize)]
struct HostnameBody {
    hostname: String,
}

async fn system_set_hostname(Json(body): Json<HostnameBody>) -> AppResult<Json<Value>> {
    let raw = body
        .hostname
        .trim()
        .trim_end_matches(".local")
        .to_lowercase();
    let valid = !raw.is_empty()
        && raw.len() <= 63
        && !raw.starts_with('-')
        && !raw.ends_with('-')
        && raw
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !valid {
        return Err(crate::error::AppError::BadRequest(
            "Имя хоста должно содержать только латиницу, цифры и дефис (1–63 символа)".into(),
        ));
    }

    let out = tokio::process::Command::new("hostnamectl")
        .args(["set-hostname", &raw])
        .output()
        .await
        .map_err(|e| crate::error::AppError::Unavailable(format!("hostnamectl недоступен: {e}")))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(crate::error::AppError::Internal(format!(
            "Ошибка смены hostname: {err}"
        )));
    }
    let _ = tokio::process::Command::new("systemctl")
        .args(["restart", "avahi-daemon"])
        .status()
        .await;

    Ok(Json(json!({
        "hostname": raw,
        "local_url": format!("http://{raw}.local")
    })))
}

async fn system_get_time() -> AppResult<Json<Value>> {
    let info = crate::system::get_system_time().await;
    Ok(Json(json!(info)))
}

#[derive(Deserialize)]
struct SetTimeBody {
    timezone: Option<String>,
    ntp_enabled: Option<bool>,
}

async fn system_set_time(Json(body): Json<SetTimeBody>) -> AppResult<Json<Value>> {
    let info = crate::system::set_system_time(body.timezone.as_deref(), body.ntp_enabled)
        .await
        .map_err(crate::error::AppError::BadRequest)?;
    Ok(Json(json!(info)))
}

#[derive(Deserialize)]
struct LogsQuery {
    lines: Option<usize>,
}

const KV_LOGS_CLEARED_AT: &str = "system:logs_cleared_at";
const KV_LOG_LEVEL: &str = "system:log_level";

async fn system_logs(
    State(state): State<AppState>,
    Query(q): Query<LogsQuery>,
) -> AppResult<Json<Value>> {
    let since = get_kv(&state.db, KV_LOGS_CLEARED_AT).await;
    let lines = crate::system::get_system_logs(q.lines.unwrap_or(1000), since.as_deref()).await;
    Ok(Json(json!({ "lines": lines })))
}

async fn system_logs_clear(State(state): State<AppState>) -> AppResult<Json<Value>> {
    let now = chrono::Utc::now().to_rfc3339();
    set_kv(&state.db, KV_LOGS_CLEARED_AT, &now).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn system_logs_export(State(state): State<AppState>) -> Response {
    let since = get_kv(&state.db, KV_LOGS_CLEARED_AT).await;
    let text = crate::system::export_all_system_logs(since.as_deref()).await;
    (
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"kamishd-logs.txt\"",
            ),
        ],
        text,
    )
        .into_response()
}

async fn system_logs_get_level(State(state): State<AppState>) -> AppResult<Json<Value>> {
    let level = get_kv(&state.db, KV_LOG_LEVEL)
        .await
        .unwrap_or_else(|| "info".to_string());
    Ok(Json(json!({ "level": level })))
}

#[derive(Deserialize)]
struct LogLevelBody {
    level: String,
}

async fn system_logs_set_level(
    State(state): State<AppState>,
    Json(body): Json<LogLevelBody>,
) -> AppResult<Json<Value>> {
    let norm =
        crate::system::apply_log_level(&body.level).map_err(crate::error::AppError::BadRequest)?;
    set_kv(&state.db, KV_LOG_LEVEL, norm).await?;
    Ok(Json(json!({ "level": norm })))
}

async fn ws_events(ws: WebSocketUpgrade, State(state): State<AppState>) -> Response {
    ws.on_upgrade(move |socket| handle_ws(socket, state))
}

async fn handle_ws(socket: WebSocket, state: AppState) {
    let (mut sender, mut receiver) = socket.split();
    let mut rx = state.events.subscribe();

    let send_task = tokio::spawn(async move {
        let mut ping = tokio::time::interval(std::time::Duration::from_secs(30));
        ping.tick().await;
        loop {
            tokio::select! {
                ev = rx.recv() => match ev {
                    Ok(ev) => {
                        if let Ok(text) = serde_json::to_string(&ev) {
                            if sender.send(Message::Text(text.into())).await.is_err() {
                                break;
                            }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        tracing::debug!(skipped = n, "WebSocket client lagged behind event bus");
                        continue;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                },
                _ = ping.tick() => {
                    if sender.send(Message::Ping(Vec::new().into())).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    while let Some(Ok(msg)) = receiver.next().await {
        if matches!(msg, Message::Close(_)) {
            break;
        }
    }
    send_task.abort();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_widget(id: &str, widget_type: &str, size: &str) -> DashboardWidgetConfig {
        DashboardWidgetConfig {
            id: id.to_string(),
            widget_type: widget_type.to_string(),
            size: size.to_string(),
            order: 0,
            settings: json!({}),
        }
    }

    #[test]
    fn dashboard_layout_validation_accepts_valid_layout() {
        let layout = DashboardLayout {
            schema_version: 1,
            preset: Some("smarthome".into()),
            widgets: vec![
                sample_widget("w1", "smarthome_scenes", "2x1"),
                sample_widget("w2", "smarthome_room", "2x2"),
                sample_widget("w3", "audio_volume", "1x1"),
            ],
        };
        assert!(validate_dashboard_layout(&layout).is_ok());
    }

    #[test]
    fn dashboard_layout_validation_rejects_invalid_entries() {
        let bad_version = DashboardLayout {
            schema_version: 99,
            preset: None,
            widgets: vec![],
        };
        assert!(validate_dashboard_layout(&bad_version).is_err());

        let unknown_type = DashboardLayout {
            schema_version: 1,
            preset: None,
            widgets: vec![sample_widget("w1", "speech_card", "1x1")],
        };
        assert!(validate_dashboard_layout(&unknown_type).is_err());

        let duplicate_id = DashboardLayout {
            schema_version: 1,
            preset: None,
            widgets: vec![
                sample_widget("dup", "clock", "1x1"),
                sample_widget("dup", "audio_volume", "1x1"),
            ],
        };
        assert!(validate_dashboard_layout(&duplicate_id).is_err());

        let bad_size = DashboardLayout {
            schema_version: 1,
            preset: None,
            widgets: vec![sample_widget("w1", "clock", "3x3")],
        };
        assert!(validate_dashboard_layout(&bad_size).is_err());
    }

    #[test]
    fn dashboard_layout_deserializes_with_defaults() {
        let json_str = r#"{"widgets":[{"id":"w1","type":"smarthome_summary","size":"1x1"}]}"#;
        let layout: DashboardLayout = serde_json::from_str(json_str).unwrap();
        assert_eq!(layout.schema_version, 1);
        assert_eq!(layout.preset, None);
        assert_eq!(layout.widgets[0].order, 0);
        assert!(layout.widgets[0].settings.is_object());
    }
}
