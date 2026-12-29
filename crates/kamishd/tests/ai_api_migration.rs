use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use kamishd::ai::{gigachat_functions_schema, openai_tools_schema};
use kamishd::build_app;
use kamishd::config::Config;
use kamishd::db::init_pool;
use serde_json::{json, Value};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::collections::HashSet;
use std::path::Path;
use std::str::FromStr;
use tempfile::NamedTempFile;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

fn test_config(db_file: &NamedTempFile) -> Config {
    let mut cfg = Config::from_env();
    cfg.database_url = format!("sqlite://{}?mode=rwc", db_file.path().display());
    cfg.autostart_capture = false;
    cfg
}

async fn json_body(resp: axum::response::Response) -> Value {
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

#[tokio::test]
async fn synthetic_v6_database_migrates_cleanly_to_v7_preserving_ai_history() {
    let tmp = NamedTempFile::new().unwrap();
    let url = format!("sqlite://{}?mode=rwc", tmp.path().display());

    let legacy = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::from_str(&url)
                .unwrap()
                .create_if_missing(true),
        )
        .await
        .unwrap();

    sqlx::raw_sql(
        "CREATE TABLE ai_history (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            session_id TEXT NOT NULL,
            role TEXT NOT NULL,
            content TEXT NOT NULL,
            tool_calls_json TEXT,
            created_at TEXT NOT NULL DEFAULT (datetime('now'))
        );
        INSERT INTO ai_history (session_id, role, content) VALUES ('v6_sess', 'user', 'привет камыш');
        INSERT INTO ai_history (session_id, role, content) VALUES ('v6_sess', 'assistant', 'привет!');
        PRAGMA user_version = 6;",
    )
    .execute(&legacy)
    .await
    .unwrap();
    legacy.close().await;

    let pool = init_pool(&url).await.unwrap();
    let ver: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(ver, 7);

    let rows: Vec<(String, String, String, String, i64)> = sqlx::query_as(
        "SELECT session_id, role, content, memory_scope, summarized FROM ai_history ORDER BY id ASC",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].0, "v6_sess");
    assert_eq!(rows[0].2, "привет камыш");
    assert_eq!(rows[0].3, "default");
    assert_eq!(rows[0].4, 0);
    assert_eq!(rows[1].2, "привет!");
    assert_eq!(rows[1].3, "default");
    assert_eq!(rows[1].4, 0);

    let def_persona: (String, String, String, i64) = sqlx::query_as(
        "SELECT id, name, memory_scope, is_default FROM ai_personas WHERE id = 'default'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(def_persona.0, "default");
    assert_eq!(def_persona.1, "Камыш");
    assert_eq!(def_persona.2, "default");
    assert_eq!(def_persona.3, 1);

    pool.close().await;
}

#[tokio::test]
async fn http_ai_api_endpoints_and_default_persona_protection() {
    let db_file = NamedTempFile::new().unwrap();
    let cancel = CancellationToken::new();
    let (app, _state) = build_app(test_config(&db_file), cancel.clone())
        .await
        .unwrap();

    // 1. Login to obtain Bearer token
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
    assert_eq!(login_resp.status(), StatusCode::OK);
    let login_val = json_body(login_resp).await;
    let token = login_val["token"].as_str().unwrap().to_string();
    let auth_hdr = format!("Bearer {token}");

    // 2. GET /api/ai/status & POST /api/ai/config
    let st_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/ai/status")
                .header("authorization", &auth_hdr)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(st_resp.status(), StatusCode::OK);
    let st_val = json_body(st_resp).await;
    assert_eq!(st_val["active_persona_id"], "default");

    let cfg_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/ai/config")
                .header("authorization", &auth_hdr)
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"auto_failover":true,"openai":{"api_key":"sk-api-test-secret-0001","fallback_models":["gpt-4o"]}}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cfg_resp.status(), StatusCode::OK);
    let cfg_val = json_body(cfg_resp).await;
    assert_eq!(cfg_val["openai"]["configured"], true);
    assert_eq!(cfg_val["openai"]["fallback_models"], json!(["gpt-4o"]));
    assert!(!cfg_val.to_string().contains("sk-api-test-secret-0001"));

    // 3. Personas CRUD, activation, and protected default deletion (400)
    let personas_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/ai/personas")
                .header("authorization", &auth_hdr)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(personas_resp.status(), StatusCode::OK);
    let personas_val = json_body(personas_resp).await;
    assert_eq!(personas_val["active_persona_id"], "default");

    let del_default = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/ai/personas/default")
                .header("authorization", &auth_hdr)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(del_default.status(), StatusCode::BAD_REQUEST);

    let create_persona = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/ai/personas")
                .header("authorization", &auth_hdr)
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"id":"coder","name":"Инженер","memory_scope":"coder_scope","system_prompt_addon":"Пиши кратко."}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create_persona.status(), StatusCode::OK);

    let activate_persona = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/ai/personas/coder/activate")
                .header("authorization", &auth_hdr)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(activate_persona.status(), StatusCode::OK);
    let act_val = json_body(activate_persona).await;
    assert_eq!(act_val["id"], "coder");

    // 4. POST /api/ai/ask (offline local parser) + GET /api/ai/history
    let ask_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/ai/ask")
                .header("authorization", &auth_hdr)
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"prompt":"поставь громкость 35 через 5 минут","session_id":"http_s1"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ask_resp.status(), StatusCode::OK);
    let ask_val = json_body(ask_resp).await;
    assert_eq!(ask_val["source"], "local_parser");

    let hist_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/ai/history?session_id=http_s1&memory_scope=coder_scope")
                .header("authorization", &auth_hdr)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(hist_resp.status(), StatusCode::OK);
    let hist_val = json_body(hist_resp).await;
    assert_eq!(hist_val["messages"].as_array().unwrap().len(), 2);

    // 5. GET /api/ai/pending + DELETE /api/ai/pending/{id}
    let pend_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/ai/pending?memory_scope=coder_scope")
                .header("authorization", &auth_hdr)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(pend_resp.status(), StatusCode::OK);
    let pend_val = json_body(pend_resp).await;
    let actions = pend_val["actions"].as_array().unwrap();
    assert_eq!(actions.len(), 1);
    let pend_id = actions[0]["id"].as_str().unwrap().to_string();

    let cancel_pend = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/ai/pending/{pend_id}"))
                .header("authorization", &auth_hdr)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cancel_pend.status(), StatusCode::OK);

    // 6. GET /api/ai/memory, POST /api/ai/memory/facts, DELETE /api/ai/memory/facts/{id}
    let upsert_fact = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/ai/memory/facts")
                .header("authorization", &auth_hdr)
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"memory_scope":"coder_scope","category":"preference","fact_key":"язык","fact_value":"Rust","pinned":true}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(upsert_fact.status(), StatusCode::OK);
    let fact_val = json_body(upsert_fact).await;
    let fact_id = fact_val["id"].as_str().unwrap().to_string();

    let mem_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/ai/memory?memory_scope=coder_scope")
                .header("authorization", &auth_hdr)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(mem_resp.status(), StatusCode::OK);
    let mem_val = json_body(mem_resp).await;
    assert_eq!(mem_val["memory_scope"], "coder_scope");
    assert_eq!(mem_val["facts"].as_array().unwrap().len(), 1);

    let del_fact = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/ai/memory/facts/{fact_id}"))
                .header("authorization", &auth_hdr)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(del_fact.status(), StatusCode::OK);

    // Delete custom persona cleanly
    let del_coder = app
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/ai/personas/coder")
                .header("authorization", &auth_hdr)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(del_coder.status(), StatusCode::OK);

    cancel.cancel();
}

#[test]
fn tool_schemas_have_strictly_22_tools_and_ai_sources_satisfy_static_invariants() {
    let expected_tools: HashSet<&str> = [
        "create_alarm",
        "delete_alarm",
        "list_alarms",
        "snooze_alarm",
        "create_reminder",
        "list_reminders",
        "set_volume",
        "play_music",
        "pause_music",
        "resume_music",
        "stop_music",
        "search_music",
        "get_current_track",
        "get_device_status",
        "list_smart_devices",
        "get_smart_device_state",
        "set_smart_device_power",
        "set_room_power",
        "set_smart_device_brightness",
        "set_smart_device_color",
        "list_smart_scenes",
        "activate_smart_scene",
    ]
    .into_iter()
    .collect();
    assert_eq!(expected_tools.len(), 22);

    let giga = gigachat_functions_schema();
    let giga_arr = giga.as_array().unwrap();
    assert_eq!(giga_arr.len(), 22);
    let giga_names: HashSet<&str> = giga_arr
        .iter()
        .map(|v| v.get("name").and_then(|n| n.as_str()).unwrap())
        .collect();
    assert_eq!(giga_names, expected_tools);

    let oai = openai_tools_schema();
    let oai_arr = oai.as_array().unwrap();
    assert_eq!(oai_arr.len(), 22);
    let oai_names: HashSet<&str> = oai_arr
        .iter()
        .map(|v| {
            v.pointer("/function/name")
                .and_then(|n| n.as_str())
                .unwrap()
        })
        .collect();
    assert_eq!(oai_names, expected_tools);

    // Static invariant check across crates/kamishd/src/ai/
    let ai_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("ai");
    let mut checked_files = 0usize;
    for entry in std::fs::read_dir(&ai_dir).unwrap() {
        let path = entry.unwrap().path();
        if !path.is_file() {
            continue;
        }
        checked_files += 1;
        let content = std::fs::read_to_string(&path).unwrap();
        let prod_section = content.split("#[cfg(test)]").next().unwrap_or(&content);
        assert!(
            !prod_section.contains("println!") && !prod_section.contains("eprintln!"),
            "unexpected println!/eprintln! in production code of {}",
            path.display()
        );
        for forbidden in ["alice_command", "home_assistant", "#[ignore"] {
            assert!(
                !content.contains(forbidden),
                "forbidden token `{forbidden}` found in {}",
                path.display()
            );
        }
    }
    assert!(checked_files >= 10);
}
