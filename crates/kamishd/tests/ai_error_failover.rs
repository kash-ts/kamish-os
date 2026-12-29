use axum::{
    body::Body,
    extract::State,
    http::{HeaderMap, HeaderValue, Request, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use chrono::Utc;
use http_body_util::BodyExt;
use kamishd::ai::config::{AiMultiConfig, AiProviderKind, UpdateAiConfigRequest};
use kamishd::ai::error::{
    classify_http_error, classify_reqwest_error, parse_retry_after, sanitize_secret_text,
    AiErrorKind, ProviderError,
};
use kamishd::ai::failover::FailoverController;
use kamishd::ai::AiStreamEvent;
use kamishd::build_app;
use kamishd::config::Config;
use reqwest::header::{HeaderMap as ReqHeaderMap, HeaderValue as ReqHeaderValue};
use serde_json::{json, Value};
use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tempfile::NamedTempFile;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

#[derive(Clone, Debug)]
struct MockRule {
    status: u16,
    retry_after: Option<String>,
    body: String,
}

#[derive(Clone, Debug)]
struct RecordedCall {
    auth: String,
    model: String,
}

#[derive(Default)]
struct MockOpenAiState {
    rules: Mutex<VecDeque<MockRule>>,
    calls: Mutex<Vec<RecordedCall>>,
}

async fn mock_chat_completions(
    State(st): State<Arc<MockOpenAiState>>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Response {
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let model = payload
        .get("model")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    st.calls.lock().unwrap().push(RecordedCall { auth, model });

    let next = st.rules.lock().unwrap().pop_front();
    match next {
        Some(rule) => {
            let status = StatusCode::from_u16(rule.status).unwrap_or(StatusCode::OK);
            let mut resp = if status.is_success() {
                (status, [("content-type", "text/event-stream")], rule.body).into_response()
            } else {
                (status, rule.body).into_response()
            };
            if let Some(ra) = rule.retry_after {
                if let Ok(val) = HeaderValue::from_str(&ra) {
                    resp.headers_mut().insert("retry-after", val);
                }
            }
            resp
        }
        None => sse_ok_body("Ответ по умолчанию."),
    }
}

fn sse_ok_body(text: &str) -> Response {
    let chunk = json!({
        "choices": [{
            "delta": { "content": text }
        }]
    });
    let body = format!("data: {chunk}\n\ndata: [DONE]\n\n");
    (
        StatusCode::OK,
        [("content-type", "text/event-stream")],
        body,
    )
        .into_response()
}

fn sse_text(text: &str) -> String {
    let chunk = json!({
        "choices": [{
            "delta": { "content": text }
        }]
    });
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

async fn spawn_mock_openai() -> (String, Arc<MockOpenAiState>, tokio::task::JoinHandle<()>) {
    let st = Arc::new(MockOpenAiState::default());
    let app = Router::new()
        .route("/v1/chat/completions", post(mock_chat_completions))
        .with_state(Arc::clone(&st));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}/v1"), st, handle)
}

fn test_config(db_file: &NamedTempFile) -> Config {
    let mut cfg = Config::from_env();
    cfg.database_url = format!("sqlite://{}?mode=rwc", db_file.path().display());
    cfg.autostart_capture = false;
    cfg
}

#[tokio::test]
async fn classifies_all_ten_error_kinds_parses_retry_after_and_sanitizes_secrets() {
    let raw_secret = "sk-proj-supersecret987654321";
    let basic_tok = "dXNlcjpzZWNyZXRwYXNz";
    let extra_secret = "my-custom-runtime-secret-42";

    // All 10 AiErrorKind classifications
    assert_eq!(
        classify_http_error("openai", 401, None, "invalid Bearer sk-abcdef123456", &[]).kind,
        AiErrorKind::AuthInvalid
    );
    assert_eq!(
        classify_http_error("openai", 403, None, "forbidden project", &[]).kind,
        AiErrorKind::AccessDenied
    );
    assert_eq!(
        classify_http_error("openai", 403, None, "content_filter policy violation", &[]).kind,
        AiErrorKind::PolicyBlocked
    );
    assert_eq!(
        classify_http_error(
            "openai",
            403,
            None,
            "unsupported_country_region_territory",
            &[]
        )
        .kind,
        AiErrorKind::RegionBlocked
    );
    assert_eq!(
        classify_http_error("openai", 429, None, "Rate limit reached (RPM)", &[]).kind,
        AiErrorKind::QuotaMinute
    );
    assert_eq!(
        classify_http_error(
            "openai",
            429,
            None,
            "You exceeded your current quota, check billing",
            &[]
        )
        .kind,
        AiErrorKind::QuotaDaily
    );
    assert_eq!(
        classify_http_error("openai", 503, None, "engine overloaded", &[]).kind,
        AiErrorKind::ProviderBusy
    );
    assert_eq!(
        classify_http_error("openai", 404, None, "The model does not exist", &[]).kind,
        AiErrorKind::ModelUnavailable
    );
    assert_eq!(
        classify_http_error("openai", 502, None, "cloudflare proxy blocked", &[]).kind,
        AiErrorKind::VpnBlocked
    );

    // NetworkError via reqwest error against closed localhost port
    let closed_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let closed_addr = closed_listener.local_addr().unwrap();
    drop(closed_listener);
    let req_err = reqwest::Client::new()
        .get(format!(
            "http://{closed_addr}/v1/chat/completions?api_key=leak999"
        ))
        .send()
        .await
        .unwrap_err();
    let classified_req = classify_reqwest_error("openai", &req_err, &[raw_secret]);
    assert_eq!(classified_req.kind, AiErrorKind::NetworkError);
    assert!(!classified_req.detail.contains("leak999"));

    // Retry-After: integer seconds, HTTP-date, JSON body, and text fallback
    let mut hdrs_sec = ReqHeaderMap::new();
    hdrs_sec.insert("retry-after", ReqHeaderValue::from_static("37"));
    assert_eq!(
        parse_retry_after(Some(&hdrs_sec), ""),
        Some(Duration::from_secs(37))
    );

    let future_gmt = (Utc::now() + chrono::Duration::seconds(75))
        .format("%a, %d %b %Y %H:%M:%S GMT")
        .to_string();
    let mut hdrs_date = ReqHeaderMap::new();
    hdrs_date.insert(
        "retry-after",
        ReqHeaderValue::from_str(&future_gmt).unwrap(),
    );
    let parsed_date = parse_retry_after(Some(&hdrs_date), "").unwrap();
    assert!((65..=85).contains(&parsed_date.as_secs()));

    assert_eq!(
        parse_retry_after(None, r#"{"error":{"retry_after":19}}"#),
        Some(Duration::from_secs(19))
    );
    assert_eq!(
        parse_retry_after(None, "Please try again in 24s"),
        Some(Duration::from_secs(24))
    );

    // Sanitization of Bearer, Basic, sk-..., query params, JSON secrets, and extra secrets
    let dirty = format!(
        "Authorization: Bearer {raw_secret} Basic {basic_tok} \
         url=https://api.test/chat?api_key=q_secret_111&token=q_tok_222 \
         json={{\"auth_key\":\"giga_secret_333\",\"password\":\"pass444\"}} \
         extra={extra_secret} gsk_abcdef123456 AIzaSyA1234567890"
    );
    let clean = sanitize_secret_text(&dirty, &[extra_secret]);
    for leaked in [
        raw_secret,
        basic_tok,
        "q_secret_111",
        "q_tok_222",
        "giga_secret_333",
        "pass444",
        extra_secret,
        "gsk_abcdef123456",
        "AIzaSyA1234567890",
    ] {
        assert!(
            !clean.contains(leaked),
            "secret leaked ({leaked}) in: {clean}"
        );
    }

    // Safe Russian voice messages for every single AiErrorKind
    let all_kinds = [
        AiErrorKind::AuthInvalid,
        AiErrorKind::AccessDenied,
        AiErrorKind::PolicyBlocked,
        AiErrorKind::RegionBlocked,
        AiErrorKind::QuotaMinute,
        AiErrorKind::QuotaDaily,
        AiErrorKind::ProviderBusy,
        AiErrorKind::ModelUnavailable,
        AiErrorKind::NetworkError,
        AiErrorKind::VpnBlocked,
    ];
    for kind in all_kinds {
        let pe = ProviderError {
            kind,
            provider: "openai".into(),
            status_code: Some(401),
            retry_after: None,
            detail: sanitize_secret_text(&format!("Bearer {raw_secret}"), &[raw_secret]),
        };
        let voice = pe.voice_message();
        assert!(!voice.trim().is_empty());
        assert!(!voice.contains("sk-") && !voice.contains("Bearer") && !voice.contains("Basic"));
    }
}

#[test]
fn failover_controller_rotates_and_respects_auto_failover_and_config_reset() {
    let mut cfg = AiMultiConfig::default();
    cfg.active_provider = AiProviderKind::Openai;
    cfg.auto_failover = true;
    cfg.openai.api_key = "sk-oai-1".into();
    cfg.openai.api_keys = vec!["sk-oai-2".into()];
    cfg.openai.model = "gpt-4o-mini".into();
    cfg.openai.fallback_models = vec!["gpt-4o".into()];
    cfg.gigachat.auth_key = "giga-1".into();

    let mut fc = FailoverController::new();
    let t0 = Instant::now();
    let skip = HashSet::new();

    // 429 QuotaMinute rotates to key 2
    let t1 = fc.next_target(&cfg, &[], &skip, t0).unwrap();
    assert_eq!(
        (t1.key.as_str(), t1.model.as_str()),
        ("sk-oai-1", "gpt-4o-mini")
    );
    fc.record_failure(
        &t1,
        &ProviderError {
            kind: AiErrorKind::QuotaMinute,
            provider: "openai".into(),
            status_code: Some(429),
            retry_after: Some(Duration::from_secs(42)),
            detail: "rpm".into(),
        },
        t0,
    );

    let t2 = fc.next_target(&cfg, &[], &skip, t0).unwrap();
    assert_eq!(
        (t2.key.as_str(), t2.model.as_str()),
        ("sk-oai-2", "gpt-4o-mini")
    );

    // 404 ModelUnavailable rotates to fallback model
    fc.record_failure(
        &t2,
        &ProviderError {
            kind: AiErrorKind::ModelUnavailable,
            provider: "openai".into(),
            status_code: Some(404),
            retry_after: None,
            detail: "not found".into(),
        },
        t0,
    );
    let t3 = fc.next_target(&cfg, &[], &skip, t0).unwrap();
    assert_eq!((t3.key.as_str(), t3.model.as_str()), ("sk-oai-2", "gpt-4o"));

    // RegionBlocked fails over to GigaChat when auto_failover=true
    let trip = fc.record_failure(
        &t3,
        &ProviderError {
            kind: AiErrorKind::RegionBlocked,
            provider: "openai".into(),
            status_code: Some(403),
            retry_after: None,
            detail: "region".into(),
        },
        t0,
    );
    assert!(trip);
    let t4 = fc.next_target(&cfg, &[], &skip, t0).unwrap();
    assert_eq!(t4.provider, AiProviderKind::Gigachat);

    // auto_failover = false prevents failing over from OpenAI to GigaChat
    let mut no_fo_cfg = cfg.clone();
    no_fo_cfg.auto_failover = false;
    no_fo_cfg.openai.api_key = "sk-oai-reset".into();
    assert!(fc.sync_config(&no_fo_cfg));
    let mut skip_oai = HashSet::new();
    let p1 = fc.next_target(&no_fo_cfg, &[], &skip_oai, t0).unwrap();
    assert_eq!(p1.provider, AiProviderKind::Openai);
    skip_oai.insert(AiProviderKind::Openai);
    assert!(fc.next_target(&no_fo_cfg, &[], &skip_oai, t0).is_none());

    // Instant reset on config change clears cooldowns immediately
    assert!(!fc.status_view(&no_fo_cfg, t0).openai.in_cooldown);
}

#[tokio::test]
async fn orchestrator_e2e_key_model_rotation_cooldown_reset_and_secret_safety() {
    let (base_url, mock_state, mock_handle) = spawn_mock_openai().await;
    let db_file = NamedTempFile::new().unwrap();
    let cancel = CancellationToken::new();
    let (app, state) = build_app(test_config(&db_file), cancel.clone())
        .await
        .unwrap();

    // 1. Offline / unconfigured graceful error
    let offline_err = state
        .ai
        .ask("расскажи интересный факт про космос", Some("s_off"), &state)
        .await
        .unwrap_err();
    assert!(
        offline_err.to_string().contains("не настроен"),
        "unexpected offline error: {offline_err}"
    );

    // 2. Configure OpenAI pool: 2 keys, 2 models, auto_failover = false
    let cfg_req: UpdateAiConfigRequest = serde_json::from_value(json!({
        "active_provider": "openai",
        "auto_failover": false,
        "openai": {
            "base_url": base_url,
            "api_key": "sk-key-one-secret-111",
            "api_keys": ["sk-key-two-secret-222"],
            "model": "gpt-primary",
            "fallback_models": ["gpt-backup"]
        }
    }))
    .unwrap();
    let st = state.ai.set_config(cfg_req).await.unwrap();
    assert_eq!(st.openai.key_pool_size, 2);
    assert_eq!(st.openai.fallback_models, vec!["gpt-backup"]);

    // 3. Preserve-vs-clear UpdateAiConfigRequest semantics:
    // None preserves api_keys & fallback_models; Some([]) clears api_keys.
    let preserve_req: UpdateAiConfigRequest = serde_json::from_value(json!({
        "openai": {
            "model": "gpt-primary"
        }
    }))
    .unwrap();
    let st_preserved = state.ai.set_config(preserve_req).await.unwrap();
    assert_eq!(st_preserved.openai.key_pool_size, 2);
    assert_eq!(st_preserved.openai.fallback_models, vec!["gpt-backup"]);

    // 4. Key rotation on 429 QuotaMinute -> retries with sk-key-two-secret-222 and succeeds
    {
        let mut q = mock_state.rules.lock().unwrap();
        q.push_back(MockRule {
            status: 429,
            retry_after: Some("42".into()),
            body: r#"{"error":"Rate limit RPM for sk-key-one-secret-111"}"#.into(),
        });
        q.push_back(MockRule {
            status: 200,
            retry_after: None,
            body: sse_text("Второй ключ сработал."),
        });
    }
    let resp1 = state
        .ai
        .ask("почему небо голубое", Some("s_rot_1"), &state)
        .await
        .unwrap();
    assert_eq!(resp1.source, "openai_api");
    assert_eq!(resp1.response, "Второй ключ сработал.");
    {
        let calls = mock_state.calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].auth, "Bearer sk-key-one-secret-111");
        assert_eq!(calls[1].auth, "Bearer sk-key-two-secret-222");
    }

    // 5. Key rotation on 401 AuthInvalid + Model rotation on 503 ProviderBusy & 404 ModelUnavailable
    // First reset config to clear key-one cooldown, then queue 401 -> 503 -> 200
    state
        .ai
        .set_config(
            serde_json::from_value(json!({
                "openai": { "model": "gpt-primary-v2" }
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    mock_state.calls.lock().unwrap().clear();
    {
        let mut q = mock_state.rules.lock().unwrap();
        q.push_back(MockRule {
            status: 401,
            retry_after: None,
            body: "invalid Bearer sk-key-one-secret-111".into(),
        });
        q.push_back(MockRule {
            status: 503,
            retry_after: Some("30".into()),
            body: "model overloaded".into(),
        });
        q.push_back(MockRule {
            status: 200,
            retry_after: None,
            body: sse_text("Резервная модель ответила."),
        });
    }
    let resp2 = state
        .ai
        .ask("какое расстояние до луны", Some("s_rot_2"), &state)
        .await
        .unwrap();
    assert_eq!(resp2.response, "Резервная модель ответила.");
    {
        let calls = mock_state.calls.lock().unwrap();
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[0].auth, "Bearer sk-key-one-secret-111");
        assert_eq!(calls[0].model, "gpt-primary-v2");
        assert_eq!(calls[1].auth, "Bearer sk-key-two-secret-222");
        assert_eq!(calls[1].model, "gpt-primary-v2");
        assert_eq!(calls[2].auth, "Bearer sk-key-two-secret-222");
        assert_eq!(calls[2].model, "gpt-backup");
    }

    // 6. Verify Retry-After cooldown honored & instant reset on config change
    // Exhaust all keys on remaining model with 429 Retry-After: 55
    state
        .ai
        .set_config(
            serde_json::from_value(json!({
                "openai": {
                    "api_keys": [],
                    "fallback_models": []
                }
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    let st_cleared = state.ai.get_status().await;
    assert_eq!(st_cleared.openai.key_pool_size, 1);
    assert!(st_cleared.openai.fallback_models.is_empty());

    mock_state.calls.lock().unwrap().clear();
    mock_state.rules.lock().unwrap().push_back(MockRule {
        status: 429,
        retry_after: Some("55".into()),
        body: "Quota exceeded for Bearer sk-key-one-secret-111".into(),
    });
    let (tx, _rx) = mpsc::channel(16);
    let err = state
        .ai
        .ask_stream("объясни теорию относительности", Some("s_cd"), &state, tx)
        .await
        .unwrap_err();
    let err_str = err.to_string();
    assert!(!err_str.contains("sk-") && !err_str.contains("Bearer"));

    let st_cd = state.ai.get_status().await;
    assert!(st_cd.failover.openai.in_cooldown);
    assert!(st_cd.failover.openai.cooldown_remaining_secs >= 50);
    assert_eq!(
        st_cd.failover.openai.last_error_kind.as_deref(),
        Some("quota_minute")
    );

    // Changing config resets cooldown instantly
    let st_after_reset = state
        .ai
        .set_config(
            serde_json::from_value(json!({
                "openai": { "api_key": "sk-fresh-secret-999" }
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    assert!(!st_after_reset.failover.openai.in_cooldown);
    assert_eq!(st_after_reset.failover.openai.cooldown_remaining_secs, 0);
    assert_eq!(st_after_reset.failover.openai.consecutive_failures, 0);

    // 7. Verify HTTP /api/ai/ask/stream AiStreamEvent::Error never leaks raw sk-... or Bearer
    // Login first to obtain bearer session token
    let login_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/login")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"username":"admin","password":"admin"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    let login_bytes = login_resp.into_body().collect().await.unwrap().to_bytes();
    let login_json: Value = serde_json::from_slice(&login_bytes).unwrap();
    let session_token = login_json["token"].as_str().unwrap().to_string();

    mock_state.rules.lock().unwrap().push_back(MockRule {
        status: 404,
        retry_after: None,
        body: "Model missing for Bearer sk-fresh-secret-999".into(),
    });
    let sse_resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/ai/ask/stream")
                .header("authorization", format!("Bearer {session_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"prompt":"расскажи про марс","session_id":"s_sse"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), StatusCode::OK);
    let sse_bytes = sse_resp.into_body().collect().await.unwrap().to_bytes();
    let sse_raw = String::from_utf8_lossy(&sse_bytes);
    assert!(
        sse_raw.contains("event: error"),
        "expected error SSE: {sse_raw}"
    );
    assert!(
        !sse_raw.contains("sk-fresh-secret-999") && !sse_raw.contains("Bearer"),
        "SSE leaked secret: {sse_raw}"
    );
    // Also ensure AiStreamEvent::Error serialization obeys contract
    let ev = AiStreamEvent::Error {
        message: sanitize_secret_text("Bearer sk-fresh-secret-999", &["sk-fresh-secret-999"]),
    };
    let ev_json = serde_json::to_string(&ev).unwrap();
    assert!(!ev_json.contains("sk-fresh-secret-999"));

    cancel.cancel();
    mock_handle.abort();
}
