use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Config {
    pub bind_addr: String,
    pub database_url: String,
    pub dist_dir: PathBuf,
    pub state_dir: PathBuf,
    pub runtime_dir: PathBuf,
    pub sounds_dir: PathBuf,
    pub stt_engine: String,
    pub sherpa_model_dir: PathBuf,
    pub silero_vad_model_path: PathBuf,
    pub vosk_model_dir: PathBuf,
    pub silero_model_path: PathBuf,
    pub speech_python: PathBuf,
    pub speech_worker_dir: PathBuf,
    pub lavalink_url: String,
    pub lavalink_password: String,
    pub autostart_capture: bool,
    pub voice_ai_enabled: bool,
    pub auth_enabled: bool,
}

impl Config {
    pub fn from_env() -> Self {
        let port = std::env::var("PORT").unwrap_or_else(|_| "80".to_string());
        let bind_addr = std::env::var("KAMISH_BIND").unwrap_or_else(|_| format!("0.0.0.0:{port}"));
        let database_url = std::env::var("KAMISH_DB_URL")
            .unwrap_or_else(|_| "sqlite:///var/lib/kamish/kamish.db?mode=rwc".to_string());

        let dist_dir = std::env::var("KAMISH_DIST_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/opt/kamish/dist"));
        let state_dir = std::env::var("KAMISH_STATE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/var/lib/kamish"));
        let runtime_dir = std::env::var("KAMISH_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/run/kamish"));
        let sounds_dir = std::env::var("KAMISH_SOUNDS_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/opt/kamish/sounds"));

        let stt_engine = std::env::var("KAMISH_STT_ENGINE").unwrap_or_else(|_| "auto".to_string());
        let sherpa_model_dir = std::env::var("KAMISH_SHERPA_MODEL")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                PathBuf::from(
                    "/opt/kamish/models/sherpa-onnx-nemo-ctc-giga-am-v3-russian-2025-12-16",
                )
            });
        let silero_vad_model_path = std::env::var("KAMISH_SILERO_VAD_MODEL")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/opt/kamish/models/silero_vad.onnx"));
        let vosk_model_dir = std::env::var("KAMISH_VOSK_MODEL")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/opt/kamish/models/vosk-model-small-ru-0.22"));
        let silero_model_path = std::env::var("KAMISH_SILERO_MODEL")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/opt/kamish/models/v5_ru.pt"));
        let speech_python = std::env::var("KAMISH_SPEECH_PYTHON")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/opt/kamish/venv/bin/python3"));
        let speech_worker_dir = std::env::var("KAMISH_SPEECH_WORKERS")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/opt/kamish/workers"));

        let lavalink_url =
            std::env::var("LAVALINK_URL").unwrap_or_else(|_| "http://127.0.0.1:2333".to_string());
        let lavalink_password =
            std::env::var("LAVALINK_PASSWORD").unwrap_or_else(|_| "youshallnotpass".to_string());

        let autostart_capture = std::env::var("KAMISH_AUTOSTART_CAPTURE")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(true);
        let voice_ai_enabled = std::env::var("KAMISH_VOICE_AI_ENABLED")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(true);
        let auth_enabled = std::env::var("KAMISH_AUTH_ENABLED")
            .map(|v| v != "0" && !v.eq_ignore_ascii_case("false"))
            .unwrap_or(true);

        Self {
            bind_addr,
            database_url,
            dist_dir,
            state_dir,
            runtime_dir,
            sounds_dir,
            stt_engine,
            sherpa_model_dir,
            silero_vad_model_path,
            vosk_model_dir,
            silero_model_path,
            speech_python,
            speech_worker_dir,
            lavalink_url,
            lavalink_password,
            autostart_capture,
            voice_ai_enabled,
            auth_enabled,
        }
    }
}
