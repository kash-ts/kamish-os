use chrono::{DateTime, Duration as ChronoDuration, Utc};
use kamishd::ai::memory::{
    MemoryManager, UpsertMemoryFactRequest, HISTORY_RETAIN_ROWS, RECENT_CONTEXT_KEEP,
    UNSUMMARIZED_BATCH_MIN,
};
use kamishd::ai::memory_worker::spawn_summary_worker;
use kamishd::ai::pending_actions::{PendingActionsManager, SchedulePendingRequest};
use kamishd::ai::personas::UpsertPersonaRequest;
use kamishd::ai::tools::ToolDeps;
use kamishd::ai::validation::{execute_tool_validated, validate_tool_call};
use kamishd::build_app;
use kamishd::config::Config;
use kamishd::db::init_pool;
use serde_json::json;
use std::sync::Arc;
use tempfile::NamedTempFile;
use tokio_util::sync::CancellationToken;

fn test_config(db_file: &NamedTempFile) -> Config {
    let mut cfg = Config::from_env();
    cfg.database_url = format!("sqlite://{}?mode=rwc", db_file.path().display());
    cfg.autostart_capture = false;
    cfg
}

#[tokio::test]
async fn three_tier_memory_crud_boundedness_archiving_worker_cancel_and_scope_isolation() {
    let db_file = NamedTempFile::new().unwrap();
    let cancel = CancellationToken::new();
    let (_app, state) = build_app(test_config(&db_file), cancel.clone())
        .await
        .unwrap();
    let mgr = state.ai.memory();

    // 1. Dossier facts CRUD & boundedness
    let created = mgr
        .upsert_fact(UpsertMemoryFactRequest {
            memory_scope: "default".into(),
            category: "profile".into(),
            fact_key: "город".into(),
            fact_value: "Москва".into(),
            pinned: true,
            source_session_id: Some("s_crud".into()),
        })
        .await
        .unwrap();
    assert_eq!(created.fact_value, "Москва");

    let updated = mgr
        .upsert_fact(UpsertMemoryFactRequest {
            memory_scope: "default".into(),
            category: "profile".into(),
            fact_key: "город".into(),
            fact_value: "Санкт-Петербург".into(),
            pinned: false,
            source_session_id: None,
        })
        .await
        .unwrap();
    assert_eq!(updated.fact_value, "Санкт-Петербург");
    assert_eq!(updated.pinned, 1);

    let facts = mgr.list_facts("default", 50).await.unwrap();
    assert_eq!(facts.len(), 1);
    mgr.delete_fact(&updated.id).await.unwrap();
    assert!(mgr.list_facts("default", 50).await.unwrap().is_empty());

    // Bounded prompt injection when many long facts exist
    for i in 0..20 {
        mgr.upsert_fact(UpsertMemoryFactRequest {
            memory_scope: "bounded_scope".into(),
            category: "note".into(),
            fact_key: format!("ключ_{i}"),
            fact_value: "длинное значение факта ".repeat(5),
            pinned: i < 2,
            source_session_id: None,
        })
        .await
        .unwrap();
    }
    let block = mgr.build_memory_prompt_block("bounded_scope", "s1").await;
    let fact_lines = block.lines().filter(|l| l.starts_with("- [")).count();
    assert!(fact_lines <= 12);
    assert!(block.chars().count() < 1000);

    // 2. Strict memory_scope isolation across personas under the EXACT SAME session_id
    state
        .ai
        .personas()
        .upsert_persona(UpsertPersonaRequest {
            id: Some("work".into()),
            name: "Рабочий".into(),
            memory_scope: Some("work_scope".into()),
            system_prompt_addon: "Отвечай кратко.".into(),
            voice_override: None,
        })
        .await
        .unwrap();

    let shared_sid = "shared_sess_42";
    state
        .ai
        .ask_with_persona(
            "запомни, что меня зовут Иван",
            Some(shared_sid),
            Some("default"),
            &state,
        )
        .await
        .unwrap();
    state
        .ai
        .ask_with_persona(
            "запомни, что проект называется Орион",
            Some(shared_sid),
            Some("work"),
            &state,
        )
        .await
        .unwrap();

    let def_block = mgr
        .build_memory_prompt_block("default", shared_sid)
        .await
        .to_lowercase();
    let work_block = mgr
        .build_memory_prompt_block("work_scope", shared_sid)
        .await
        .to_lowercase();
    assert!(def_block.contains("иван") && !def_block.contains("орион"));
    assert!(work_block.contains("орион") && !work_block.contains("иван"));

    assert!(mgr
        .recall_for_query("default", "иван")
        .await
        .to_lowercase()
        .contains("иван"));
    assert!(!mgr
        .recall_for_query("work_scope", "иван")
        .await
        .to_lowercase()
        .contains("иван"));
    assert!(!mgr
        .recall_for_query("default", "орион")
        .await
        .to_lowercase()
        .contains("орион"));

    let def_hist = state
        .ai
        .history_scoped(Some(shared_sid), Some("default"))
        .await
        .unwrap();
    let work_hist = state
        .ai
        .history_scoped(Some(shared_sid), Some("work_scope"))
        .await
        .unwrap();
    assert!(def_hist.iter().any(|m| m.content.contains("Иван")));
    assert!(!def_hist.iter().any(|m| m.content.contains("Орион")));
    assert!(work_hist.iter().any(|m| m.content.contains("Орион")));
    assert!(!work_hist.iter().any(|m| m.content.contains("Иван")));

    // 3. Offline summary fallback & transactional Tier-3 archive keeping >= 50 newest rows
    let total_rows = (RECENT_CONTEXT_KEEP + UNSUMMARIZED_BATCH_MIN + 50) as usize;
    for i in 0..total_rows {
        sqlx::query(
            "INSERT INTO ai_history (memory_scope, session_id, role, content) VALUES ('default', ?, 'user', ?)",
        )
        .bind(shared_sid)
        .bind(format!("дневная заметка номер {i}"))
        .execute(&state.db)
        .await
        .unwrap();
    }

    // Run maintenance twice offline (ai = None) so all older batches summarize & archive
    let processed_1 = mgr.run_maintenance_cycle(None).await.unwrap();
    assert!(processed_1 > 0);
    let _ = mgr.run_maintenance_cycle(None).await.unwrap();

    let remaining_default: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ai_history WHERE memory_scope = 'default' AND session_id = ?",
    )
    .bind(shared_sid)
    .fetch_one(&state.db)
    .await
    .unwrap();
    assert!(
        remaining_default >= HISTORY_RETAIN_ROWS,
        "expected >= {HISTORY_RETAIN_ROWS} rows retained, got {remaining_default}"
    );

    let archived_default: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ai_memory_archive WHERE memory_scope = 'default' AND session_id = ?",
    )
    .bind(shared_sid)
    .fetch_one(&state.db)
    .await
    .unwrap();
    assert!(archived_default > 0);

    // work_scope under the same shared_sid was NOT summarized or archived
    let work_summaries = mgr
        .list_summaries("work_scope", Some(shared_sid), 10)
        .await
        .unwrap();
    assert!(work_summaries.is_empty());

    // 4. Cooperative cancellation of spawn_summary_worker with Weak<AiOrchestrator>
    let isolated_ai = Arc::new(kamishd::ai::AiOrchestrator::new(state.db.clone()));
    let worker_cancel = CancellationToken::new();
    let weak_ai = Arc::downgrade(&isolated_ai);
    spawn_summary_worker(weak_ai.clone(), state.db.clone(), worker_cancel.clone());
    assert_eq!(weak_ai.strong_count(), 1);
    worker_cancel.cancel();
    tokio::task::yield_now().await;
    drop(isolated_ai);
    assert!(weak_ai.upgrade().is_none());

    cancel.cancel();
}

#[tokio::test]
async fn pending_actions_atomic_claim_expiry_reminder_safety_blocks_and_failure_event() {
    let db_file = NamedTempFile::new().unwrap();
    let cancel = CancellationToken::new();
    let (_app, state) = build_app(test_config(&db_file), cancel.clone())
        .await
        .unwrap();
    let mgr = PendingActionsManager::new(state.db.clone());
    let deps = ToolDeps::from_state(&state);
    let mut rx = state.events.subscribe();

    // 1. Safety blocking on dangerous devices & heating appliances
    for (dev, desc) in [
        ("ворота во двор", "открой ворота во двор"),
        ("гараж", "открой гараж"),
        ("входной замок", "открой входной замок"),
        ("входная дверь", "открой входную дверь"),
        ("плита на кухне", "включи плиту"),
        ("утюг", "включи утюг"),
    ] {
        let err = mgr
            .schedule_action(
                SchedulePendingRequest {
                    memory_scope: "default".into(),
                    session_id: None,
                    tool_name: "set_smart_device_power".into(),
                    arguments: json!({ "device": dev, "on": true }),
                    description_ru: desc.into(),
                    delay_secs: 30,
                    grace_secs: None,
                },
                Some(&state.events),
            )
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains("запрещ"),
            "expected safety block for {dev}, got: {err}"
        );
    }

    // 2. Atomic pending -> executing claim (concurrent runners execute only once)
    let scheduled = mgr
        .schedule_action(
            SchedulePendingRequest {
                memory_scope: "default".into(),
                session_id: Some("s_atomic".into()),
                tool_name: "set_volume".into(),
                arguments: json!({ "volume": 35 }),
                description_ru: "поставить громкость 35".into(),
                delay_secs: 60,
                grace_secs: Some(300),
            },
            Some(&state.events),
        )
        .await
        .unwrap();

    // Make it due now without waiting 60s
    let due_ms = (Utc::now() - ChronoDuration::seconds(5)).timestamp_millis();
    sqlx::query("UPDATE ai_pending_actions SET execute_at_ms = ? WHERE id = ?")
        .bind(due_ms)
        .bind(&scheduled.id)
        .execute(&state.db)
        .await
        .unwrap();

    let (r1, r2) = tokio::join!(
        mgr.process_due_actions(&deps),
        mgr.process_due_actions(&deps)
    );
    let total_handled = r1.unwrap() + r2.unwrap();
    assert_eq!(total_handled, 1, "action must be claimed atomically once");
    let finished = mgr.get_action(&scheduled.id).await.unwrap();
    assert_eq!(finished.status, "executed");
    assert_eq!(finished.attempts, 1);

    // 3. Expiry -> real RFC3339 reminders row + status = 'converted_to_reminder'
    let past_ms = (Utc::now() - ChronoDuration::seconds(600)).timestamp_millis();
    let past_rfc = (Utc::now() - ChronoDuration::seconds(600)).to_rfc3339();
    sqlx::query(
        "INSERT INTO ai_pending_actions
         (id, memory_scope, tool_name, arguments_json, description_ru, execute_at, expires_at, execute_at_ms, expires_at_ms, status)
         VALUES ('exp_t1', 'default', 'set_volume', '{\"volume\":25}', 'выключить ночник', ?, ?, ?, ?, 'pending')",
    )
    .bind(&past_rfc)
    .bind(&past_rfc)
    .bind(past_ms - 1000)
    .bind(past_ms)
    .execute(&state.db)
    .await
    .unwrap();

    assert_eq!(mgr.process_due_actions(&deps).await.unwrap(), 1);
    let exp_row = mgr.get_action("exp_t1").await.unwrap();
    assert_eq!(exp_row.status, "converted_to_reminder");

    let rems = state.scheduler.list_reminders().await.unwrap();
    assert_eq!(rems.len(), 1);
    assert!(rems[0].text.contains("выключить ночник"));
    assert!(
        DateTime::parse_from_rfc3339(&rems[0].trigger_at).is_ok(),
        "reminder trigger_at must be valid RFC3339: {}",
        rems[0].trigger_at
    );

    // 4. Failed tool execution sets status = 'failed' and emits ai_pending_action_failed
    let fail_action = mgr
        .schedule_action(
            SchedulePendingRequest {
                memory_scope: "default".into(),
                session_id: None,
                tool_name: "set_smart_device_power".into(),
                arguments: json!({ "device": "несуществующая_лампа_404", "on": false }),
                description_ru: "выключи несуществующую лампу".into(),
                delay_secs: 30,
                grace_secs: Some(300),
            },
            None,
        )
        .await
        .unwrap();
    sqlx::query("UPDATE ai_pending_actions SET execute_at_ms = ? WHERE id = ?")
        .bind(due_ms)
        .bind(&fail_action.id)
        .execute(&state.db)
        .await
        .unwrap();

    assert_eq!(mgr.process_due_actions(&deps).await.unwrap(), 1);
    let failed_row = mgr.get_action(&fail_action.id).await.unwrap();
    assert_eq!(failed_row.status, "failed");
    assert!(failed_row.last_error.is_some());

    let mut saw_executed = 0usize;
    let mut saw_expired = 0usize;
    let mut saw_failed = 0usize;
    while let Ok(ev) = rx.try_recv() {
        match ev.event.as_str() {
            "ai_pending_action_executed" if ev.payload["id"] == scheduled.id => saw_executed += 1,
            "ai_pending_action_expired" if ev.payload["id"] == "exp_t1" => saw_expired += 1,
            "ai_pending_action_failed" if ev.payload["id"] == fail_action.id => saw_failed += 1,
            _ => {}
        }
    }
    assert_eq!(saw_executed, 1);
    assert_eq!(saw_expired, 1);
    assert_eq!(saw_failed, 1);

    cancel.cancel();
}

#[tokio::test]
async fn server_side_transcript_validation_blocks_hallucinated_and_unsafe_calls() {
    let db_file = NamedTempFile::new().unwrap();
    let cancel = CancellationToken::new();
    let (_app, state) = build_app(test_config(&db_file), cancel.clone())
        .await
        .unwrap();

    // 1. Hallucinated delete_alarm blocked
    let del_rec = execute_tool_validated(
        "delete_alarm",
        json!({ "id": "alarm-1" }),
        "поставь будильник на 08:00",
        &state,
    )
    .await;
    assert!(!del_rec.success);
    assert_eq!(del_rec.result["blocked_by_validator"], true);

    // 2. Bulk set_room_power("все") without bulk intent blocked
    let bulk_rec = execute_tool_validated(
        "set_room_power",
        json!({ "room": "все", "on": false }),
        "выключи свет в спальне",
        &state,
    )
    .await;
    assert!(!bulk_rec.success);
    assert_eq!(bulk_rec.result["blocked_by_validator"], true);

    // 3. Negated smart-home call blocked
    let neg_rec = execute_tool_validated(
        "set_smart_device_power",
        json!({ "device": "свет", "on": false }),
        "не выключай свет",
        &state,
    )
    .await;
    assert!(!neg_rec.success);
    assert_eq!(neg_rec.result["blocked_by_validator"], true);

    // 4. Pure interrogative blocked
    let query_rec = execute_tool_validated(
        "set_room_power",
        json!({ "room": "спальня", "on": true }),
        "горит ли свет в спальне?",
        &state,
    )
    .await;
    assert!(!query_rec.success);
    assert_eq!(query_rec.result["blocked_by_validator"], true);

    // 5. Unconfirmed dangerous-device unlock blocked, while explicit verb + target passes validation
    let unconfirmed_lock = execute_tool_validated(
        "set_smart_device_power",
        json!({ "device": "входной замок", "on": true }),
        "проверь замок на двери?",
        &state,
    )
    .await;
    assert!(!unconfirmed_lock.success);
    assert_eq!(unconfirmed_lock.result["blocked_by_validator"], true);

    assert!(validate_tool_call(
        "set_smart_device_power",
        json!({ "device": "входной замок", "on": true }),
        "открой входной замок",
        Some(&state),
    )
    .is_ok());

    // Sanity check MemoryManager works directly on init_pool too
    let mem_db = init_pool("sqlite::memory:").await.unwrap();
    let _m = MemoryManager::new(mem_db);

    cancel.cancel();
}
