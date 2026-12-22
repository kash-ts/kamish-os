pub mod ai;
pub mod audio;
pub mod auth;
pub mod config;
pub mod db;
pub mod error;
pub mod events;
pub mod music;
pub mod network;
pub mod scheduler;
pub mod smarthome;
pub mod speech;
pub mod system;
pub mod web;

use ai::AiOrchestrator;
use audio::AudioManager;
use config::Config;
use events::EventBus;
use music::MusicManager;
use network::NetworkManager;
use scheduler::SchedulerService;
use smarthome::SmartHomeManager;
use speech::SpeechManager;
use sqlx::SqlitePool;
use std::sync::Arc;
use std::time::Instant;
use system::{spawn_power_button_monitor, spawn_thermal_monitor, LedController, LedPattern};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct AppState {
    pub config: Config,
    pub db: SqlitePool,
    pub events: EventBus,
    pub audio: Arc<AudioManager>,
    pub speech: Arc<SpeechManager>,
    pub ai: Arc<AiOrchestrator>,
    pub scheduler: SchedulerService,
    pub music: Arc<MusicManager>,
    pub network: Arc<NetworkManager>,
    pub led: Arc<LedController>,
    pub smarthome: Arc<SmartHomeManager>,
    pub login_limiter: Arc<auth::LoginRateLimiter>,
    pub started_at: Instant,
}

pub async fn build_app(
    config: Config,
    cancel: CancellationToken,
) -> anyhow::Result<(axum::Router, AppState)> {
    let pool = db::init_pool(&config.database_url).await?;
    auth::ensure_default_admin(&pool).await?;
    if let Some(lvl) = db::get_kv(&pool, "system:log_level").await {
        let _ = system::apply_log_level(&lvl);
    }

    let events = EventBus::default();
    let audio = Arc::new(AudioManager::new(events.clone()));
    let speech = Arc::new(SpeechManager::new(
        config.clone(),
        audio.clone(),
        events.clone(),
    ));
    let ai = Arc::new(AiOrchestrator::new(pool.clone()));
    let scheduler = SchedulerService::new(pool.clone(), audio.clone(), events.clone());

    let music = Arc::new(MusicManager::new(
        pool.clone(),
        audio.clone(),
        events.clone(),
        config.lavalink_url.clone(),
        config.lavalink_password.clone(),
    ));
    music.seed_default_radio().await;

    let network = Arc::new(NetworkManager::new(events.clone()));
    let led = Arc::new(LedController::new());
    let smarthome = Arc::new(SmartHomeManager::new(
        pool.clone(),
        events.clone(),
        cancel.clone(),
    ));
    smarthome.start().await;

    let state = AppState {
        config: config.clone(),
        db: pool,
        events: events.clone(),
        audio,
        speech,
        ai,
        scheduler: scheduler.clone(),
        music,
        network,
        led: led.clone(),
        smarthome,
        login_limiter: Arc::new(auth::LoginRateLimiter::default()),
        started_at: Instant::now(),
    };

    // Start background workers with cooperative cancellation
    led.clone().spawn_worker(cancel.clone());
    led.set_pattern(LedPattern::Ready).await;
    spawn_thermal_monitor(events.clone(), led, cancel.clone());
    spawn_power_button_monitor(events, cancel.clone());
    scheduler.spawn_worker(cancel);

    if !cfg!(test) {
        let bt_net = state.network.clone();
        let bt_audio = state.audio.clone();
        tokio::spawn(async move {
            let st = bt_net.bluetooth_status().await;
            if st.devices.iter().any(|d| d.connected) {
                bt_audio
                    .set_route(crate::audio::AudioRoute::BluetoothSink)
                    .await;
            }
        });
    }

    if !cfg!(test) {
        let tts_speech = state.speech.clone();
        tokio::spawn(async move {
            if let Err(e) = tts_speech.warmup_tts().await {
                tracing::warn!("TTS warmup failed: {e}");
            }
        });
    }

    if config.autostart_capture && !cfg!(test) {
        let cap_speech = state.speech.clone();
        let cap_state = state.clone();
        tokio::spawn(async move {
            cap_speech.start_capture(cap_state).await;
        });
    }

    let router = web::create_router(state.clone());
    Ok((router, state))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    fn test_config() -> Config {
        let mut cfg = Config::from_env();
        cfg.database_url = "sqlite::memory:".to_string();
        cfg.autostart_capture = false;
        cfg
    }

    #[tokio::test]
    async fn health_is_public_and_auth_protects_status() {
        let cancel = CancellationToken::new();
        let (app, _) = build_app(test_config(), cancel.clone()).await.unwrap();

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
        cancel.cancel();
    }

    #[tokio::test]
    async fn login_must_change_password_then_full_access() {
        let cancel = CancellationToken::new();
        let (app, _) = build_app(test_config(), cancel.clone()).await.unwrap();

        // 1. Login with default admin/admin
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
        let body = login_resp.into_body().collect().await.unwrap().to_bytes();
        let val: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let token = val["token"].as_str().unwrap().to_string();
        assert_eq!(val["user"]["must_change_password"], true);

        // 2. Status is accessible during initial setup, but setup completion is blocked until password changed
        let status_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/status")
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(status_resp.status(), StatusCode::OK);

        let setup_blocked = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/setup/complete")
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(setup_blocked.status(), StatusCode::BAD_REQUEST);

        // 3. Change password
        let chg = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/auth/change-password")
                    .header("authorization", format!("Bearer {token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"old_password":"admin","new_password":"kamish2026"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(chg.status(), StatusCode::OK);

        // 4. Now /api/status succeeds and volume ceiling works
        let ok = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/status")
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok.status(), StatusCode::OK);

        let vol = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/audio/volume")
                    .header("authorization", format!("Bearer {token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"volume":99}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(vol.status(), StatusCode::OK);
        let vbody = vol.into_body().collect().await.unwrap().to_bytes();
        let vval: serde_json::Value = serde_json::from_slice(&vbody).unwrap();
        assert_eq!(vval["volume"], 85);

        cancel.cancel();
    }

    #[tokio::test]
    async fn sst_and_stt_out_return_and_clear_transcripts() {
        let cfg = test_config();
        let cancel = CancellationToken::new();
        let (app, state) = build_app(cfg, cancel.clone()).await.unwrap();

        state
            .speech
            .record_stt_result("камыш включи свет", 950)
            .await;

        for uri in ["/api/sst/out", "/api/stt/out"] {
            let resp = app
                .clone()
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            let body = resp.into_body().collect().await.unwrap().to_bytes();
            let val: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(val["stt_engine"], "sherpa-gigaam-v2");
            assert_eq!(val["total_utterances"], 1);
            assert_eq!(val["last_transcript"], "камыш включи свет");
            assert_eq!(val["transcripts"][0]["text"], "камыш включи свет");
            assert_eq!(val["transcripts"][0]["wake_word"], "камыш");
            assert_eq!(val["transcripts"][0]["command"], "включи свет");
        }

        let del = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/sst/out")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(del.status(), StatusCode::OK);

        let after = app
            .oneshot(
                Request::builder()
                    .uri("/api/sst/out")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = after.into_body().collect().await.unwrap().to_bytes();
        let val: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(val["total_utterances"], 0);
        assert_eq!(val["transcripts"].as_array().unwrap().len(), 0);

        cancel.cancel();
    }

    #[tokio::test]
    async fn invalid_login_message_lockout_and_one_day_cookie() {
        let cancel = CancellationToken::new();
        let (app, _) = build_app(test_config(), cancel.clone()).await.unwrap();

        // 1..4 wrong passwords -> 401 with "Неверный логин / пароль" and remaining_attempts
        for attempt in 0..4u32 {
            let resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/auth/login")
                        .header("content-type", "application/json")
                        .body(Body::from(r#"{"username":"admin","password":"wrong"}"#))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
            let body = resp.into_body().collect().await.unwrap().to_bytes();
            let val: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(val["error"], "Неверный логин / пароль");
            assert_eq!(val["remaining_attempts"], 4 - attempt);
        }

        // 5th wrong password -> 429 lockout for 1 minute
        let resp5 = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/auth/login")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"username":"admin","password":"wrong"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp5.status(), StatusCode::TOO_MANY_REQUESTS);
        let body5 = resp5.into_body().collect().await.unwrap().to_bytes();
        let val5: serde_json::Value = serde_json::from_slice(&body5).unwrap();
        assert_eq!(val5["retry_after_secs"], 60);

        // Even valid credentials are rejected while locked out
        let locked = app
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
        assert_eq!(locked.status(), StatusCode::TOO_MANY_REQUESTS);

        // Fresh app instance: verify 1-day Max-Age=86400 cookie on valid login
        let cancel2 = CancellationToken::new();
        let (app2, _) = build_app(test_config(), cancel2.clone()).await.unwrap();
        let ok = app2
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
        assert_eq!(ok.status(), StatusCode::OK);
        let cookie = ok
            .headers()
            .get("set-cookie")
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(cookie.contains("Max-Age=86400"), "cookie={cookie}");

        cancel.cancel();
        cancel2.cancel();
    }
}
