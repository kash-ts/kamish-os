use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use kamishd::ai::chunking::SmartSentenceChunker;
use kamishd::ai::config::{AiProviderKind, UpdateAiConfigRequest, KV_AI_PROVIDER_CFG};
use kamishd::ai::failover::key_fingerprint;
use kamishd::ai::local_parser::{has_negation, parse_local_intent, LocalParseOutcome};
use kamishd::ai::memory::{MemoryManager, HISTORY_RETAIN_ROWS};
use kamishd::ai::memory_worker::spawn_summary_worker;
use kamishd::ai::pending_actions::{PendingActionsManager, SchedulePendingRequest};
use kamishd::ai::personas::UpsertPersonaRequest;
use kamishd::ai::providers::ProviderRuntime;
use kamishd::ai::tools::ToolDeps;
use kamishd::ai::validation::validate_tool_call;
use kamishd::build_app;
use kamishd::config::Config;
use kamishd::db::{init_pool, set_kv};
use kamishd::speech::extract_wake_command;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tempfile::NamedTempFile;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

fn test_config(db_file: &NamedTempFile) -> Config {
    let mut cfg = Config::from_env();
    cfg.database_url = format!("sqlite://{}?mode=rwc", db_file.path().display());
    cfg.autostart_capture = false;
    cfg
}

#[tokio::test]
async fn pending_actions_crash_recovery_concurrent_claim_race_and_safety_blocks() {
    let db_file = NamedTempFile::new().unwrap();
    let cancel = CancellationToken::new();
    let (_app, state) = build_app(test_config(&db_file), cancel.clone())
        .await
        .unwrap();
    let mgr = PendingActionsManager::new(state.db.clone());
    let deps = ToolDeps::from_state(&state);
    let mut rx = state.events.subscribe();

    // 1. Crash recovery of stale 'executing' rows: expired -> reminder, non-expired -> pending -> executed
    let past_ms = (Utc::now() - ChronoDuration::seconds(600)).timestamp_millis();
    let past_rfc = (Utc::now() - ChronoDuration::seconds(600)).to_rfc3339();
    let future_ms = (Utc::now() + ChronoDuration::seconds(300)).timestamp_millis();
    let future_rfc = (Utc::now() + ChronoDuration::seconds(300)).to_rfc3339();
    let due_ms = (Utc::now() - ChronoDuration::seconds(5)).timestamp_millis();
    let due_rfc = (Utc::now() - ChronoDuration::seconds(5)).to_rfc3339();

    sqlx::query(
        "INSERT INTO ai_pending_actions
         (id, memory_scope, tool_name, arguments_json, description_ru, execute_at, expires_at, execute_at_ms, expires_at_ms, status, attempts)
         VALUES ('stale_expired', 'default', 'set_volume', '{\"volume\":20}', 'убавить звук', ?, ?, ?, ?, 'executing', 1)",
    )
    .bind(&past_rfc)
    .bind(&past_rfc)
    .bind(past_ms - 1000)
    .bind(past_ms)
    .execute(&state.db)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO ai_pending_actions
         (id, memory_scope, tool_name, arguments_json, description_ru, execute_at, expires_at, execute_at_ms, expires_at_ms, status, attempts)
         VALUES ('stale_live', 'default', 'set_volume', '{\"volume\":42}', 'поставить громкость 42', ?, ?, ?, ?, 'executing', 1)",
    )
    .bind(&due_rfc)
    .bind(&future_rfc)
    .bind(due_ms)
    .bind(future_ms)
    .execute(&state.db)
    .await
    .unwrap();

    let recovered = mgr.recover_stale_executing(&deps).await.unwrap();
    assert_eq!(recovered, 2);
    assert_eq!(
        mgr.get_action("stale_expired").await.unwrap().status,
        "converted_to_reminder"
    );
    assert_eq!(
        mgr.get_action("stale_live").await.unwrap().status,
        "pending"
    );

    let rems = state.scheduler.list_reminders().await.unwrap();
    assert_eq!(rems.len(), 1);
    assert!(rems[0].text.contains("убавить звук"));
    assert!(DateTime::parse_from_rfc3339(&rems[0].trigger_at).is_ok());

    assert_eq!(mgr.process_due_actions(&deps).await.unwrap(), 1);
    let live_done = mgr.get_action("stale_live").await.unwrap();
    assert_eq!(live_done.status, "executed");
    assert_eq!(state.audio.get_volume(), 42);

    // 2. Concurrent claim race across 8 parallel workers
    let race = mgr
        .schedule_action(
            SchedulePendingRequest {
                memory_scope: "default".into(),
                session_id: None,
                tool_name: "set_volume".into(),
                arguments: json!({ "volume": 33 }),
                description_ru: "поставить громкость 33".into(),
                delay_secs: 30,
                grace_secs: Some(300),
            },
            None,
        )
        .await
        .unwrap();
    sqlx::query("UPDATE ai_pending_actions SET execute_at_ms = ? WHERE id = ?")
        .bind(due_ms)
        .bind(&race.id)
        .execute(&state.db)
        .await
        .unwrap();

    let mut handles = Vec::new();
    for _ in 0..8 {
        let m = mgr.clone();
        let d = deps.clone();
        handles.push(tokio::spawn(async move { m.process_due_actions(&d).await }));
    }
    let mut claimed_sum = 0usize;
    for h in handles {
        claimed_sum += h.await.unwrap().unwrap();
    }
    assert_eq!(claimed_sum, 1);
    let race_done = mgr.get_action(&race.id).await.unwrap();
    assert_eq!(race_done.status, "executed");
    assert_eq!(race_done.attempts, 1);

    // 3. Direct schedule_action safety blocks with mixed case & inflections
    for (dev, desc) in [
        ("Ворота", "открой Ворота через 5 минут"),
        ("Замок на Двери", "открой Замок на Двери через 1 минуту"),
        ("Плиту", "включи Плиту через 10 минут"),
    ] {
        let err = mgr
            .schedule_action(
                SchedulePendingRequest {
                    memory_scope: "default".into(),
                    session_id: None,
                    tool_name: "set_smart_device_power".into(),
                    arguments: json!({ "device": dev, "on": true }),
                    description_ru: desc.into(),
                    delay_secs: 60,
                    grace_secs: None,
                },
                None,
            )
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains("запрещ"),
            "expected safety block for {desc}, got {err}"
        );
    }

    let mut saw_expired = false;
    while let Ok(ev) = rx.try_recv() {
        if ev.event == "ai_pending_action_expired" && ev.payload["id"] == "stale_expired" {
            saw_expired = true;
        }
    }
    assert!(saw_expired);

    cancel.cancel();
}

#[tokio::test]
async fn memory_archive_boundaries_persona_mid_session_switch_and_worker_cancel() {
    let db = init_pool("sqlite::memory:").await.unwrap();
    let mgr = MemoryManager::new(db.clone());

    // < 50 rows (49): 0 archived, 49 retained
    for i in 0..49 {
        sqlx::query(
            "INSERT INTO ai_history (memory_scope, session_id, role, content, summarized) VALUES ('default', 's_lt50', 'user', ?, 1)",
        )
        .bind(format!("msg {i}"))
        .execute(&db)
        .await
        .unwrap();
    }
    assert_eq!(mgr.archive_old_turns("default", "s_lt50").await.unwrap(), 0);
    let cnt_lt: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM ai_history WHERE session_id = 's_lt50'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(cnt_lt, 49);

    // == 50 rows: 0 archived, 50 retained
    for i in 0..50 {
        sqlx::query(
            "INSERT INTO ai_history (memory_scope, session_id, role, content, summarized) VALUES ('default', 's_eq50', 'user', ?, 1)",
        )
        .bind(format!("msg {i}"))
        .execute(&db)
        .await
        .unwrap();
    }
    assert_eq!(mgr.archive_old_turns("default", "s_eq50").await.unwrap(), 0);
    let cnt_eq: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM ai_history WHERE session_id = 's_eq50'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(cnt_eq, HISTORY_RETAIN_ROWS);

    // > 50 rows (55): 5 archived, 50 retained
    for i in 0..55 {
        sqlx::query(
            "INSERT INTO ai_history (memory_scope, session_id, role, content, summarized) VALUES ('default', 's_gt50', 'user', ?, 1)",
        )
        .bind(format!("msg {i}"))
        .execute(&db)
        .await
        .unwrap();
    }
    assert_eq!(mgr.archive_old_turns("default", "s_gt50").await.unwrap(), 5);
    let cnt_gt: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM ai_history WHERE session_id = 's_gt50'")
            .fetch_one(&db)
            .await
            .unwrap();
    let arch_gt: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM ai_memory_archive WHERE session_id = 's_gt50'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(cnt_gt, HISTORY_RETAIN_ROWS);
    assert_eq!(arch_gt, 5);

    // Mid-session persona switch on the exact same session_id
    let db_file = NamedTempFile::new().unwrap();
    let cancel = CancellationToken::new();
    let (_app, state) = build_app(test_config(&db_file), cancel.clone())
        .await
        .unwrap();
    state
        .ai
        .personas()
        .upsert_persona(UpsertPersonaRequest {
            id: Some("chef".into()),
            name: "Шеф".into(),
            memory_scope: Some("chef_scope".into()),
            system_prompt_addon: "Говори о кухне.".into(),
            voice_override: None,
        })
        .await
        .unwrap();

    let sid = "mid_switch_sess";
    state
        .ai
        .ask_with_persona(
            "запомни, что я люблю бег",
            Some(sid),
            Some("default"),
            &state,
        )
        .await
        .unwrap();
    state
        .ai
        .ask_with_persona(
            "запомни, что мой фирменный соус песто",
            Some(sid),
            Some("chef"),
            &state,
        )
        .await
        .unwrap();

    let def_hist = state
        .ai
        .history_scoped(Some(sid), Some("default"))
        .await
        .unwrap();
    let chef_hist = state
        .ai
        .history_scoped(Some(sid), Some("chef_scope"))
        .await
        .unwrap();
    assert!(def_hist.iter().all(|m| !m.content.contains("песто")));
    assert!(chef_hist.iter().all(|m| !m.content.contains("бег")));

    // Graceful cancellation of spawn_summary_worker
    let isolated_ai = Arc::new(kamishd::ai::AiOrchestrator::new(state.db.clone()));
    let worker_cancel = CancellationToken::new();
    let weak = Arc::downgrade(&isolated_ai);
    spawn_summary_worker(weak.clone(), state.db.clone(), worker_cancel.clone());
    worker_cancel.cancel();
    tokio::task::yield_now().await;
    drop(isolated_ai);
    assert!(weak.upgrade().is_none());

    cancel.cancel();
}

#[derive(Default)]
struct PolicyMockState {
    calls: Mutex<Vec<String>>,
    status_code: Mutex<u16>,
    body: Mutex<String>,
}

async fn policy_mock_handler(
    State(st): State<Arc<PolicyMockState>>,
    Json(payload): Json<Value>,
) -> Response {
    let model = payload
        .get("model")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    st.calls.lock().unwrap().push(model);
    let code = *st.status_code.lock().unwrap();
    let body = st.body.lock().unwrap().clone();
    (
        StatusCode::from_u16(code).unwrap_or(StatusCode::FORBIDDEN),
        body,
    )
        .into_response()
}

#[tokio::test]
async fn failover_gigachat_cache_fingerprint_config_merge_and_policy_blocked() {
    // 1. GigaChat per-key token cache key isolation
    let rt = ProviderRuntime::new();
    let fp1 = key_fingerprint("giga-key-alpha");
    let fp2 = key_fingerprint("giga-key-beta");
    assert_ne!(fp1, fp2);
    {
        let mut cache = rt.gigachat_tokens.lock().await;
        cache.insert(fp1.clone(), ("tok-alpha".into(), i64::MAX / 2));
        cache.insert(fp2.clone(), ("tok-beta".into(), i64::MAX / 2));
        cache.remove(&fp1);
        assert!(!cache.contains_key(&fp1));
        assert_eq!(cache.get(&fp2).map(|v| v.0.as_str()), Some("tok-beta"));
    }

    // 2. PolicyBlocked does NOT trip cooldown, does NOT fail over, and leaks no secrets
    let mock_st = Arc::new(PolicyMockState {
        calls: Mutex::new(Vec::new()),
        status_code: Mutex::new(403),
        body: Mutex::new(
            r#"{"error":{"message":"content_filter policy violation for Bearer sk-policy-secret-777"}}"#
                .into(),
        ),
    });
    let app = Router::new()
        .route("/v1/chat/completions", post(policy_mock_handler))
        .with_state(Arc::clone(&mock_st));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let db_file = NamedTempFile::new().unwrap();
    let cancel = CancellationToken::new();
    let (_router, state) = build_app(test_config(&db_file), cancel.clone())
        .await
        .unwrap();

    state
        .ai
        .set_config(
            serde_json::from_value(json!({
                "active_provider": "openai",
                "auto_failover": true,
                "openai": {
                    "base_url": format!("http://{addr}/v1"),
                    "api_key": "sk-policy-secret-777",
                    "api_keys": ["sk-policy-backup-888"],
                    "model": "gpt-4o-mini",
                    "fallback_models": ["gpt-4o"]
                },
                "gigachat": {
                    "auth_key": "giga-fallback-999"
                }
            }))
            .unwrap(),
        )
        .await
        .unwrap();

    let (tx, _rx) = mpsc::channel(16);
    let err = state
        .ai
        .ask_stream("расскажи что-нибудь", Some("s_pol"), &state, tx)
        .await
        .unwrap_err();
    let err_txt = err.to_string();
    assert!(
        !err_txt.contains("sk-policy-secret-777") && !err_txt.contains("Bearer"),
        "secret leaked: {err_txt}"
    );
    // Must not retry backup keys/models or fail over on PolicyBlocked
    assert_eq!(mock_st.calls.lock().unwrap().len(), 1);
    let st_after_policy = state.ai.get_status().await;
    assert!(!st_after_policy.failover.openai.in_cooldown);
    assert_eq!(st_after_policy.failover.openai.consecutive_failures, 0);
    assert!(!st_after_policy.failover.gigachat.in_cooldown);

    // 3. Omitting api_keys preserves pool; passing Some(vec![]) clears it
    let preserved = state
        .ai
        .set_config(
            serde_json::from_value::<UpdateAiConfigRequest>(json!({
                "openai": { "model": "gpt-4o-mini" }
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(preserved.openai.key_pool_size, 2);

    let cleared = state
        .ai
        .set_config(
            serde_json::from_value::<UpdateAiConfigRequest>(json!({
                "openai": { "api_keys": [] }
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cleared.openai.key_pool_size, 1);

    // 4. Config fingerprint change in DB resets cooldowns on load_synced_config (get_status)
    *mock_st.status_code.lock().unwrap() = 429;
    *mock_st.body.lock().unwrap() =
        r#"{"error":{"message":"rate limit RPM","retry_after":120}}"#.into();
    let (tx2, _rx2) = mpsc::channel(16);
    let _ = state
        .ai
        .ask_stream("объясни гравитацию", Some("s_fp"), &state, tx2)
        .await
        .unwrap_err();
    assert!(state.ai.get_status().await.failover.openai.in_cooldown);

    let mut mutated_cfg = kamishd::ai::config::load_config(&state.db).await;
    mutated_cfg.active_provider = AiProviderKind::Openai;
    mutated_cfg.openai.api_key = "sk-rotated-db-key".into();
    set_kv(
        &state.db,
        KV_AI_PROVIDER_CFG,
        &serde_json::to_string(&mutated_cfg).unwrap(),
    )
    .await
    .unwrap();

    let st_reloaded = state.ai.get_status().await;
    assert!(!st_reloaded.failover.openai.in_cooldown);
    assert_eq!(st_reloaded.failover.openai.consecutive_failures, 0);

    cancel.cancel();
    srv.abort();
}

#[test]
fn adversarial_russian_parser_chunking_and_wake_probes() {
    // Negated deferred commands
    assert!(parse_local_intent("не выключай свет через 5 минут", 50, false).is_none());
    assert!(parse_local_intent("свет не выключай через 5 минут", 50, false).is_none());
    assert!(parse_local_intent("нельзя включать плиту через 5 минут", 50, false).is_none());

    // Music titles containing stop/without/in
    for (cmd, q) in [
        ("включи песню стоп", "песню стоп"),
        ("поставь стоп", "стоп"),
        ("включи песню без тебя", "песню без тебя"),
        (
            "включи песню через тернии к звёздам",
            "песню через тернии к звёздам",
        ),
    ] {
        match parse_local_intent(cmd, 50, false) {
            Some(LocalParseOutcome::DirectTool { tool, args, .. }) => {
                assert_eq!(tool, "play_music");
                assert_eq!(args["query"], q);
            }
            other => panic!("expected play_music for `{cmd}`, got {other:?}"),
        }
    }

    // Decimal numbers with units: "23.5 кг. Итог"
    let mut c_short = SmartSentenceChunker::new();
    assert!(c_short.push("23.5 кг. Итог").is_empty());
    assert_eq!(c_short.flush().as_deref(), Some("23.5 кг. Итог"));

    let mut c_long = SmartSentenceChunker::new();
    let chunks = c_long.push("Общий вес этой посылки равен 23.5 кг. Итог подведём позже! ");
    assert_eq!(chunks, vec!["Общий вес этой посылки равен 23.5 кг."]);
    assert_eq!(c_long.flush().as_deref(), Some("Итог подведём позже!"));

    // Unclosed `«` quotes > 180 chars must release lock at next sentence boundary
    let mut c_quote = SmartSentenceChunker::new();
    let inner = "слово ".repeat(35);
    let text = format!("Начало «{inner}первое предложение. Второе предложение ");
    let out = c_quote.push(&text);
    assert_eq!(out.len(), 1);
    assert!(out[0].ends_with("первое предложение."));
    assert_eq!(c_quote.flush().as_deref(), Some("Второе предложение"));

    // Compound wake false positives
    for noise in [
        "камышовый",
        "камышовый кот",
        "камыши у берега",
        "привет, камыши у берега",
    ] {
        assert!(
            extract_wake_command(noise).is_none(),
            "unexpected wake match for: {noise}"
        );
    }
}

#[tokio::test]
async fn regression_deferred_heating_appliance_via_local_parser_must_be_blocked() {
    let db_file = NamedTempFile::new().unwrap();
    let cancel = CancellationToken::new();
    let (_app, state) = build_app(test_config(&db_file), cancel.clone())
        .await
        .unwrap();

    // Deferred turning-on of heating/cooking appliances via natural Russian phrase
    // must NOT schedule a pending action.
    for prompt in [
        "включи плиту через 10 минут",
        "включи духовку через 10 минут",
        "включи утюг через 5 минут",
    ] {
        let res = state.ai.ask(prompt, Some("s_safety"), &state).await;
        if let Ok(resp) = res {
            assert!(
                resp.tool_calls.iter().all(|tc| !tc.success),
                "heating appliance deferred command `{prompt}` was unexpectedly scheduled: {:?}",
                resp
            );
        }
        let pending = state
            .ai
            .pending()
            .list_actions(Some("default"))
            .await
            .unwrap();
        assert!(
            pending.is_empty(),
            "pending action should not be persisted for `{prompt}`, got: {pending:?}"
        );
    }

    cancel.cancel();
}

#[test]
fn regression_validation_rejects_negated_open_and_cancel_inflections() {
    for prompt in [
        "пожалуйста, не открывай входной замок",
        "входной замок не открывай",
    ] {
        assert!(
            has_negation(prompt),
            "has_negation should detect negation in `{prompt}`"
        );
        assert!(
            validate_tool_call(
                "set_smart_device_power",
                json!({ "device": "входной замок", "on": true }),
                prompt,
                None,
            )
            .is_err(),
            "validate_tool_call should block `{prompt}`"
        );
    }

    for prompt in ["пожалуйста, не отменяй будильник", "будильник не отменяй"]
    {
        assert!(
            has_negation(prompt),
            "has_negation should detect negation in `{prompt}`"
        );
        assert!(
            validate_tool_call("delete_alarm", json!({ "id": "alarm-1" }), prompt, None,).is_err(),
            "validate_tool_call should block `{prompt}`"
        );
    }
}
