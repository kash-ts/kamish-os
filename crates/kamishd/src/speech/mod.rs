use crate::audio::{play_wav_bytes, play_wav_bytes_cancellable_lead_in, AudioManager};
use crate::config::Config;
use crate::error::{AppError, AppResult};
use crate::events::EventBus;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{mpsc, Mutex, RwLock};
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

const WAKE_WORDS: &[(&str, &str)] = &[
    ("камыш", "камыш"),
    ("камыж", "камыш"),
    ("комыш", "камыш"),
    ("камуш", "камыш"),
    ("комош", "камыш"),
    ("тамыш", "камыш"),
    ("тамыж", "камыш"),
];

/// Short greeting/attention words allowed directly before the wake word.
const WAKE_LEAD_IN_WORDS: &[&str] = &["эй", "хей", "окей", "ок", "слушай", "привет", "ну", "алло"];
pub const SILERO_VOICES: &[(&str, &str)] = &[
    ("xenia", "Ксения (живой женский)"),
    ("baya", "Бая (мягкий женский)"),
    ("kseniya", "Ксения-2 (выразительный)"),
    ("aidar", "Айдар (мужской)"),
    ("eugene", "Евгений (мужской)"),
];

#[derive(Debug, Clone, Serialize)]
pub struct SpeechStatus {
    pub microphone_available: bool,
    pub microphone_listening: bool,
    pub stt_ready: bool,
    pub tts_ready: bool,
    pub stt_engine: &'static str,
    pub tts_engine: &'static str,
    pub active_voice: String,
    pub available_voices: Vec<VoiceOption>,
    pub last_transcript: Option<String>,
    pub last_wake_word: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct VoiceOption {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Deserialize)]
struct WorkerReply {
    ok: bool,
    #[serde(default)]
    event: String,
    #[serde(default)]
    word: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    wav_path: String,
    #[serde(default)]
    error: String,
}

/// Model loading (PyTorch / Kaldi) can take far longer than a single request timeout,
/// so the workers announce readiness with a `{"ready": true}` line first.
const WORKER_READY_TIMEOUT_SECS: u64 = 120;

async fn wait_worker_ready(stdout: &mut BufReader<ChildStdout>, name: &str) -> AppResult<()> {
    let mut line = String::new();
    let res = tokio::time::timeout(
        tokio::time::Duration::from_secs(WORKER_READY_TIMEOUT_SECS),
        stdout.read_line(&mut line),
    )
    .await;
    match res {
        Ok(Ok(n)) if n > 0 => Ok(()),
        Ok(_) => Err(AppError::Internal(format!(
            "{name} worker завершился при загрузке модели"
        ))),
        Err(_) => Err(AppError::Internal(format!(
            "Таймаут загрузки модели {name}"
        ))),
    }
}

struct PersistentWorker {
    _child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

pub struct SpeechManager {
    config: Config,
    audio: Arc<AudioManager>,
    events: EventBus,
    active_voice: RwLock<String>,
    mic_available: AtomicBool,
    mic_listening: AtomicBool,
    last_transcript: RwLock<Option<String>>,
    last_wake_word: RwLock<Option<String>>,
    tts_worker: Mutex<Option<PersistentWorker>>,
    stt_worker: Mutex<Option<PersistentWorker>>,
    capture_cancel: Mutex<Option<CancellationToken>>,
    arecord_restart: Arc<tokio::sync::Notify>,
    tts_busy: AtomicBool,
    tts_cooldown_until_ms: AtomicU64,
    /// Monotonic counter for active AI/TTS response; incremented on barge-in.
    /// Generation-based cancellation pattern adapted from `newfpv/YaJarvis`
    /// (`jarvis/core/src/classic_voice.rs`, MIT License).
    response_gen: AtomicU64,
    active_response_cancel: Mutex<Option<CancellationToken>>,
    last_kws_wake_ms: AtomicU64,
}

impl SpeechManager {
    pub fn new(config: Config, audio: Arc<AudioManager>, events: EventBus) -> Self {
        Self {
            config,
            audio,
            events,
            active_voice: RwLock::new("baya".to_string()),
            mic_available: AtomicBool::new(false),
            mic_listening: AtomicBool::new(false),
            last_transcript: RwLock::new(None),
            last_wake_word: RwLock::new(None),
            tts_worker: Mutex::new(None),
            stt_worker: Mutex::new(None),
            capture_cancel: Mutex::new(None),
            arecord_restart: Arc::new(tokio::sync::Notify::new()),
            tts_busy: AtomicBool::new(false),
            tts_cooldown_until_ms: AtomicU64::new(0),
            response_gen: AtomicU64::new(0),
            active_response_cancel: Mutex::new(None),
            last_kws_wake_ms: AtomicU64::new(0),
        }
    }

    /// Start a new response turn, cancelling any previous in-flight AI/TTS response.
    async fn begin_response(&self) -> (u64, CancellationToken) {
        let cancel = CancellationToken::new();
        let gen = self.response_gen.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(prev) = self
            .active_response_cancel
            .lock()
            .await
            .replace(cancel.clone())
        {
            prev.cancel();
        }
        (gen, cancel)
    }

    /// Interrupt any active AI/TTS response immediately (barge-in).
    pub async fn interrupt_response(&self) -> u64 {
        let gen = self.response_gen.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(prev) = self.active_response_cancel.lock().await.take() {
            prev.cancel();
            info!("Barge-in: cancelled active AI/TTS response (gen={gen})");
        }
        self.tts_busy.store(false, Ordering::Release);
        gen
    }

    fn is_response_current(&self, gen: u64) -> bool {
        self.response_gen.load(Ordering::SeqCst) == gen
    }

    fn resolved_sherpa_model_dir(&self) -> Option<PathBuf> {
        if self.config.sherpa_model_dir.exists() {
            return Some(self.config.sherpa_model_dir.clone());
        }
        let v2_fallback =
            PathBuf::from("/opt/kamish/models/sherpa-onnx-nemo-ctc-giga-am-v2-russian-2025-04-19");
        v2_fallback.exists().then_some(v2_fallback)
    }

    fn sherpa_engine_label(&self) -> &'static str {
        if let Some(dir) = self.resolved_sherpa_model_dir() {
            if dir.to_string_lossy().contains("giga-am-v2") {
                return "sherpa-gigaam-v2";
            }
        }
        "sherpa-gigaam-v3"
    }

    fn is_sherpa_ready(&self) -> bool {
        self.config.speech_python.exists()
            && self.resolved_sherpa_model_dir().is_some()
            && self
                .config
                .speech_worker_dir
                .join("sherpa_worker.py")
                .exists()
    }

    fn is_vosk_ready(&self) -> bool {
        self.config.speech_python.exists()
            && self.config.vosk_model_dir.exists()
            && self
                .config
                .speech_worker_dir
                .join("vosk_worker.py")
                .exists()
    }

    fn active_stt_engine(&self) -> Option<&'static str> {
        match self.config.stt_engine.trim().to_ascii_lowercase().as_str() {
            "vosk" => self.is_vosk_ready().then_some("vosk"),
            "sherpa" | "gigaam" => self.is_sherpa_ready().then(|| self.sherpa_engine_label()),
            _ => {
                if self.is_sherpa_ready() {
                    Some(self.sherpa_engine_label())
                } else if self.is_vosk_ready() {
                    Some("vosk")
                } else {
                    None
                }
            }
        }
    }

    fn stt_engine_label(&self) -> &'static str {
        if let Some(eng) = self.active_stt_engine() {
            return eng;
        }
        if self.config.stt_engine.trim().eq_ignore_ascii_case("vosk") {
            "vosk"
        } else {
            "sherpa-gigaam-v3"
        }
    }

    pub fn is_stt_ready(&self) -> bool {
        self.active_stt_engine().is_some()
    }

    pub fn is_tts_ready(&self) -> bool {
        self.config.speech_python.exists()
            && self.config.silero_model_path.exists()
            && self
                .config
                .speech_worker_dir
                .join("silero_worker.py")
                .exists()
    }

    pub fn detect_capture_device(&self) -> Option<String> {
        if !has_binary("arecord") {
            return None;
        }
        let cards = crate::system::parse_asound_cards();
        if cards.is_empty() {
            return None;
        }
        // Prefer ReSpeaker USB mic if connected, otherwise default ALSA dsnoop/duplex
        for line in &cards {
            let low = line.to_lowercase();
            if low.contains("respeaker") || low.contains("xvf3800") || low.contains("seeed") {
                if let Some(idx) = line.split_whitespace().next() {
                    return Some(format!("plughw:{idx},0"));
                }
            }
        }
        Some("default".to_string())
    }

    pub async fn set_voice(&self, voice: &str) -> AppResult<()> {
        if !SILERO_VOICES.iter().any(|(id, _)| *id == voice) {
            return Err(AppError::BadRequest(format!("Неизвестный голос: {voice}")));
        }
        *self.active_voice.write().await = voice.to_string();
        Ok(())
    }

    pub async fn get_status(&self) -> SpeechStatus {
        let mic_avail = self.detect_capture_device().is_some();
        self.mic_available.store(mic_avail, Ordering::Relaxed);
        SpeechStatus {
            microphone_available: mic_avail,
            microphone_listening: self.mic_listening.load(Ordering::Relaxed),
            stt_ready: self.is_stt_ready(),
            tts_ready: self.is_tts_ready(),
            stt_engine: self.stt_engine_label(),
            tts_engine: "silero_v4",
            active_voice: self.active_voice.read().await.clone(),
            available_voices: SILERO_VOICES
                .iter()
                .map(|(id, label)| VoiceOption {
                    id: (*id).to_string(),
                    label: (*label).to_string(),
                })
                .collect(),
            last_transcript: self.last_transcript.read().await.clone(),
            last_wake_word: self.last_wake_word.read().await.clone(),
        }
    }

    fn is_tts_echo_window(&self) -> bool {
        if self.tts_busy.load(Ordering::Acquire) {
            return true;
        }
        let until = self.tts_cooldown_until_ms.load(Ordering::Acquire);
        now_epoch_ms() < until
    }

    /// Start and warm up the persistent TTS worker silently in the background.
    pub async fn warmup_tts(&self) -> AppResult<()> {
        if !self.is_tts_ready() {
            return Ok(());
        }
        let mut guard = self.tts_worker.lock().await;
        if guard.is_none() {
            *guard = Some(self.spawn_silero_worker().await?);
            info!("Silero TTS warmed up silently at startup");
        }
        Ok(())
    }

    /// Synthesize Russian speech via Silero (pinned to Cortex-A76 cores) and play it.
    pub async fn speak(&self, text: &str) -> AppResult<()> {
        let clean = text.trim();
        if clean.is_empty() {
            return Ok(());
        }
        if !self.is_tts_ready() {
            return Err(AppError::Unavailable(
                "Silero v4 TTS не установлен (/opt/kamish/models/v4_ru.pt)".into(),
            ));
        }

        self.tts_busy.store(true, Ordering::Release);
        let res = self.speak_inner(clean).await;
        self.tts_cooldown_until_ms
            .store(now_epoch_ms() + 800, Ordering::Release);
        self.tts_busy.store(false, Ordering::Release);
        res
    }

    async fn speak_inner(&self, clean: &str) -> AppResult<()> {
        let voice = self.active_voice.read().await.clone();
        let wav_path = self.synthesize_silero(clean, &voice).await?;
        let alsa_dev = self.audio.get_route().await.alsa_device().to_string();

        if !self.audio.is_muted() && !cfg!(test) {
            if let Ok(bytes) = tokio::fs::read(&wav_path).await {
                let _ = play_wav_bytes(&bytes, &alsa_dev).await;
            }
        }
        let _ = tokio::fs::remove_file(&wav_path).await;
        Ok(())
    }

    /// Synthesize WAV bytes via Silero v4 RU without playing (for API preview / download).
    pub async fn synthesize_wav(&self, text: &str, voice: Option<&str>) -> AppResult<Vec<u8>> {
        if !self.is_tts_ready() {
            return Err(AppError::Unavailable("Silero v4 TTS не установлен".into()));
        }
        let v = match voice {
            Some(v) if SILERO_VOICES.iter().any(|(id, _)| *id == v) => v.to_string(),
            _ => self.active_voice.read().await.clone(),
        };
        let wav_path = self.synthesize_silero(text.trim(), &v).await?;
        let bytes = tokio::fs::read(&wav_path)
            .await
            .map_err(|e| AppError::Internal(format!("Не удалось прочитать WAV: {e}")))?;
        let _ = tokio::fs::remove_file(&wav_path).await;
        Ok(bytes)
    }

    async fn synthesize_silero(&self, text: &str, voice: &str) -> AppResult<PathBuf> {
        let mut guard = self.tts_worker.lock().await;
        if guard.is_none() {
            *guard = Some(self.spawn_silero_worker().await?);
        }
        let worker = guard.as_mut().unwrap();
        let req = json!({ "text": text, "speaker": voice });
        let mut line = serde_json::to_string(&req).unwrap_or_default();
        line.push('\n');

        if worker.stdin.write_all(line.as_bytes()).await.is_err()
            || worker.stdin.flush().await.is_err()
        {
            *guard = None;
            return Err(AppError::Internal("Silero worker pipe closed".into()));
        }

        let mut reply_line = String::new();
        let read_res = tokio::time::timeout(
            tokio::time::Duration::from_secs(20),
            worker.stdout.read_line(&mut reply_line),
        )
        .await;

        let Ok(Ok(n)) = read_res else {
            *guard = None;
            return Err(AppError::Internal("Таймаут Silero TTS".into()));
        };
        if n == 0 {
            *guard = None;
            return Err(AppError::Internal("Silero worker завершился".into()));
        }

        let parsed: WorkerReply = serde_json::from_str(reply_line.trim())
            .map_err(|e| AppError::Internal(format!("Ошибка ответа Silero: {e}")))?;
        if !parsed.ok {
            return Err(AppError::Internal(parsed.error));
        }
        Ok(PathBuf::from(parsed.wav_path))
    }

    async fn spawn_silero_worker(&self) -> AppResult<PersistentWorker> {
        let script = self.config.speech_worker_dir.join("silero_worker.py");
        // Pin Silero PyTorch inference to Cortex-A76 performance cores (6,7) if taskset exists
        let mut cmd = if has_binary("taskset") {
            let mut c = Command::new("taskset");
            c.args(["-c", "6,7"]).arg(&self.config.speech_python);
            c
        } else {
            Command::new(&self.config.speech_python)
        };

        let mut child = cmd
            .arg(&script)
            .env("KAMISH_SILERO_MODEL", &self.config.silero_model_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| AppError::Internal(format!("Не удалось запустить Silero: {e}")))?;

        let stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        wait_worker_ready(&mut stdout, "Silero").await?;
        info!("Silero v4 RU persistent worker started");
        Ok(PersistentWorker {
            _child: child,
            stdin,
            stdout,
        })
    }

    /// Recognize a PCM 16kHz mono s16le buffer via persistent STT worker.
    pub async fn transcribe_pcm(&self, pcm: &[u8]) -> AppResult<String> {
        if !self.is_stt_ready() {
            return Err(AppError::Unavailable("STT движок не установлен".into()));
        }
        let tmp = std::env::temp_dir().join(format!("kamish_stt_{}.pcm", uuid::Uuid::new_v4()));
        tokio::fs::write(&tmp, pcm)
            .await
            .map_err(|e| AppError::Internal(e.to_string()))?;

        let res = self.transcribe_pcm_file(&tmp).await;
        let _ = tokio::fs::remove_file(&tmp).await;
        res
    }

    async fn transcribe_pcm_file(&self, path: &PathBuf) -> AppResult<String> {
        let mut guard = self.stt_worker.lock().await;
        if guard.is_none() {
            *guard = Some(self.spawn_stt_worker().await?);
        }
        let worker = guard.as_mut().unwrap();
        let mut req = serde_json::to_string(&json!({ "pcm_path": path })).unwrap_or_default();
        req.push('\n');

        if worker.stdin.write_all(req.as_bytes()).await.is_err()
            || worker.stdin.flush().await.is_err()
        {
            *guard = None;
            return Err(AppError::Internal("Vosk worker pipe closed".into()));
        }

        let mut reply_line = String::new();
        let read_res = tokio::time::timeout(
            tokio::time::Duration::from_secs(10),
            worker.stdout.read_line(&mut reply_line),
        )
        .await;

        let Ok(Ok(n)) = read_res else {
            *guard = None;
            return Err(AppError::Internal("Таймаут Vosk STT".into()));
        };
        if n == 0 {
            *guard = None;
            return Err(AppError::Internal("Vosk worker завершился".into()));
        }

        let parsed: WorkerReply = serde_json::from_str(reply_line.trim())
            .map_err(|e| AppError::Internal(format!("Ошибка ответа Vosk: {e}")))?;
        if !parsed.ok {
            return Err(AppError::Internal(parsed.error));
        }
        Ok(parsed.text)
    }

    async fn spawn_stt_worker(&self) -> AppResult<PersistentWorker> {
        let engine = self
            .active_stt_engine()
            .ok_or_else(|| AppError::Unavailable("STT движок не установлен".into()))?;

        let (script_name, label) = if engine.starts_with("sherpa") {
            ("sherpa_worker.py", "Sherpa GigaAM-v3")
        } else {
            ("vosk_worker.py", "Vosk")
        };

        let sherpa_dir = self
            .resolved_sherpa_model_dir()
            .unwrap_or_else(|| self.config.sherpa_model_dir.clone());
        let script = self.config.speech_worker_dir.join(script_name);
        let mut child = Command::new(&self.config.speech_python)
            .arg(&script)
            .env("KAMISH_SHERPA_MODEL", &sherpa_dir)
            .env(
                "KAMISH_SILERO_VAD_MODEL",
                &self.config.silero_vad_model_path,
            )
            .env("KAMISH_VOSK_MODEL", &self.config.vosk_model_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| AppError::Internal(format!("Не удалось запустить {label}: {e}")))?;

        let stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        wait_worker_ready(&mut stdout, label).await?;
        info!("{label} RU persistent worker started");
        Ok(PersistentWorker {
            _child: child,
            stdin,
            stdout,
        })
    }

    /// Start real ALSA microphone capture loop (arecord -> VAD -> Vosk -> WakeWord -> AI -> Silero).
    pub async fn start_capture(self: &Arc<Self>, state: crate::AppState) -> bool {
        let Some(alsa_dev) = self.detect_capture_device() else {
            warn!("Microphone capture not started: no ALSA capture device or arecord");
            self.mic_available.store(false, Ordering::Relaxed);
            self.mic_listening.store(false, Ordering::Relaxed);
            return false;
        };
        if !self.is_stt_ready() {
            warn!("Microphone capture not started: Vosk STT model/worker missing");
            return false;
        }

        self.stop_capture().await;
        let cancel = CancellationToken::new();
        *self.capture_cancel.lock().await = Some(cancel.clone());
        self.mic_available.store(true, Ordering::Relaxed);
        self.mic_listening.store(true, Ordering::Relaxed);

        let speech = Arc::clone(self);
        let use_sherpa_stream = self
            .active_stt_engine()
            .is_some_and(|e| e.starts_with("sherpa"))
            && self.config.silero_vad_model_path.exists();

        tokio::spawn(async move {
            if alsa_dev == "default" {
                for args in [
                    ["-c", "0", "sset", "ADCL PGA", "10"],
                    ["-c", "0", "sset", "ADCR PGA", "10"],
                    ["-c", "0", "sset", "ADCL", "195"],
                    ["-c", "0", "sset", "ADCR", "195"],
                    ["-c", "0", "sset", "ALC", "ALC OFF"],
                ] {
                    let _ = Command::new("amixer")
                        .args(args)
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status()
                        .await;
                }
            }
            info!("Starting ALSA capture loop on {alsa_dev}");
            let mut child = match Command::new("arecord")
                .args([
                    "-q", "-D", &alsa_dev, "-f", "S16_LE", "-r", "16000", "-c", "1", "-t", "raw",
                ])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .spawn()
            {
                Ok(c) => c,
                Err(e) => {
                    warn!("Failed to spawn arecord: {e}");
                    speech.mic_listening.store(false, Ordering::Relaxed);
                    return;
                }
            };

            let mut stdout = child.stdout.take().unwrap();

            if use_sherpa_stream {
                let script = speech.config.speech_worker_dir.join("sherpa_worker.py");
                let sherpa_dir = speech
                    .resolved_sherpa_model_dir()
                    .unwrap_or_else(|| speech.config.sherpa_model_dir.clone());
                let mut worker = match Command::new(&speech.config.speech_python)
                    .arg(&script)
                    .arg("--stream")
                    .arg("--kws")
                    .env("KAMISH_SHERPA_MODEL", &sherpa_dir)
                    .env(
                        "KAMISH_SILERO_VAD_MODEL",
                        &speech.config.silero_vad_model_path,
                    )
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .kill_on_drop(true)
                    .spawn()
                {
                    Ok(w) => w,
                    Err(e) => {
                        warn!("Failed to spawn Sherpa stream worker: {e}");
                        let _ = child.kill().await;
                        speech.mic_listening.store(false, Ordering::Relaxed);
                        return;
                    }
                };

                let mut w_stdin = worker.stdin.take().unwrap();
                let mut w_stdout = BufReader::new(worker.stdout.take().unwrap());
                if let Err(e) = wait_worker_ready(&mut w_stdout, "Sherpa Stream").await {
                    warn!("Sherpa stream worker failed ready: {e}");
                    let _ = worker.kill().await;
                    let _ = child.kill().await;
                    speech.mic_listening.store(false, Ordering::Relaxed);
                    return;
                }
                info!("Sherpa Silero-VAD streaming capture active");

                let fwd_cancel = cancel.clone();
                let restart_notify = Arc::clone(&speech.arecord_restart);
                let alsa_dev_fwd = alsa_dev.clone();
                let echo_fwd = Arc::clone(&speech.audio.echo);
                let mut current_arecord = child;
                let mut current_stdout = stdout;
                let fwd_task = tokio::spawn(async move {
                    let mut buf = [0u8; 960]; // 30ms @ 16kHz s16le mono (3x 10ms DSP frames)
                    let mut dsp_buf = Vec::with_capacity(960);
                    loop {
                        tokio::select! {
                            _ = fwd_cancel.cancelled() => {
                                let _ = current_arecord.kill().await;
                                break;
                            }
                            _ = restart_notify.notified() => {
                                let _ = current_arecord.kill().await;
                                let _ = current_arecord.wait().await;
                                tokio::time::sleep(tokio::time::Duration::from_millis(120)).await;
                                match Command::new("arecord")
                                    .args([
                                        "-q", "-D", &alsa_dev_fwd, "-f", "S16_LE", "-r", "16000", "-c", "1", "-t", "raw",
                                    ])
                                    .stdout(Stdio::piped())
                                    .stderr(Stdio::null())
                                    .kill_on_drop(true)
                                    .spawn()
                                {
                                    Ok(mut c) => {
                                        current_stdout = c.stdout.take().unwrap();
                                        current_arecord = c;
                                        info!("Reopened arecord after ALSA playback (ES8389 recovery)");
                                    }
                                    Err(e) => {
                                        warn!("Failed to reopen arecord: {e}");
                                        break;
                                    }
                                }
                            }
                            res = current_stdout.read_exact(&mut buf) => {
                                if res.is_err() {
                                    break;
                                }
                                let processed = if let Ok(mut echo) = echo_fwd.lock() {
                                    echo.process_capture_bytes(&buf, &mut dsp_buf);
                                    !dsp_buf.is_empty()
                                } else {
                                    false
                                };
                                let payload = if processed { dsp_buf.as_slice() } else { &buf };
                                if w_stdin.write_all(payload).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                });

                let mut line = String::new();
                loop {
                    line.clear();
                    tokio::select! {
                        _ = cancel.cancelled() => break,
                        res = w_stdout.read_line(&mut line) => {
                            match res {
                                Ok(0) | Err(_) => break,
                                Ok(_) => {
                                    if let Ok(parsed) = serde_json::from_str::<WorkerReply>(line.trim()) {
                                        if parsed.ok {
                                            if parsed.event == "wakeword" {
                                                let w = if parsed.word.is_empty() {
                                                    "камыш".to_string()
                                                } else {
                                                    parsed.word
                                                };
                                                info!("KWS wakeword detected: {w}");
                                                speech
                                                    .last_kws_wake_ms
                                                    .store(now_epoch_ms(), Ordering::Release);
                                                if speech.audio.is_alarm_ringing() {
                                                    speech.audio.stop_alarm().await;
                                                }
                                                if speech.tts_busy.load(Ordering::Acquire) {
                                                    let _ = speech.interrupt_response().await;
                                                }
                                                *speech.last_wake_word.write().await = Some(w.clone());
                                                speech.events.emit(
                                                    "wakeword_detected",
                                                    json!({ "word": w, "command": "" }),
                                                );
                                                let audio = Arc::clone(&speech.audio);
                                                let speech_chime = Arc::clone(&speech);
                                                tokio::spawn(async move {
                                                    audio.play_chime().await;
                                                    speech_chime.request_arecord_restart();
                                                });
                                            } else if speech.is_tts_echo_window() {
                                                tracing::debug!(
                                                    "Ignoring STT during TTS echo window: {}",
                                                    parsed.text.trim()
                                                );
                                            } else {
                                                let trimmed = parsed.text.trim();
                                                if !trimmed.is_empty() {
                                                    speech.handle_recognized_text(&state, trimmed).await;
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                fwd_task.abort();
                let _ = worker.kill().await;
                speech.mic_listening.store(false, Ordering::Relaxed);
                info!("ALSA capture loop stopped");
                return;
            }

            let mut frame = [0u8; 640]; // 20ms @ 16kHz s16le mono
            let mut pre_roll: VecDeque<[u8; 640]> = VecDeque::with_capacity(15);
            let mut phrase_buf: Vec<u8> = Vec::with_capacity(16000 * 2 * 5);
            let mut speaking = false;
            let mut silence_frames = 0u32;
            let mut noise_floor = 0.0f32;
            let mut warmup_frames = 0u32;

            loop {
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    res = stdout.read_exact(&mut frame) => {
                        if res.is_err() {
                            break;
                        }
                        let rms = frame_rms(&frame);
                        if warmup_frames < 25 {
                            noise_floor = if warmup_frames == 0 { rms } else { noise_floor * 0.8 + rms * 0.2 };
                            warmup_frames += 1;
                            continue;
                        }
                        let threshold = (noise_floor * 1.25).clamp(60.0, 2500.0);
                        let flush_now = if rms > threshold {
                            if !speaking {
                                for f in pre_roll.drain(..) {
                                    phrase_buf.extend_from_slice(&f);
                                }
                            }
                            speaking = true;
                            silence_frames = 0;
                            phrase_buf.extend_from_slice(&frame);
                            phrase_buf.len() >= 16000 * 2 * 5
                        } else if speaking {
                            phrase_buf.extend_from_slice(&frame);
                            silence_frames += 1;
                            silence_frames >= 25
                        } else {
                            noise_floor = noise_floor * 0.985 + rms * 0.015;
                            if pre_roll.len() == 15 {
                                pre_roll.pop_front();
                            }
                            pre_roll.push_back(frame);
                            false
                        };

                        if flush_now {
                            speaking = false;
                            silence_frames = 0;
                            if phrase_buf.len() >= 12800 {
                                let mut utterance = std::mem::take(&mut phrase_buf);
                                normalize_pcm_in_place(&mut utterance);
                                if let Ok(text) = speech.transcribe_pcm(&utterance).await {
                                    let trimmed = text.trim();
                                    if !trimmed.is_empty() {
                                        speech.handle_recognized_text(&state, trimmed).await;
                                    }
                                }
                            } else {
                                phrase_buf.clear();
                            }
                        }
                    }
                }
            }

            let _ = child.kill().await;
            speech.mic_listening.store(false, Ordering::Relaxed);
            info!("ALSA capture loop stopped");
        });

        true
    }

    /// Signal the capture loop to reopen `arecord` after ALSA playback.
    /// The Allwinner ES8389 codec driver attenuates an already-open capture stream
    /// when playback closes (`es8389_mute`), so reopening restores full mic gain.
    pub fn request_arecord_restart(&self) {
        self.arecord_restart.notify_one();
    }

    pub async fn stop_capture(&self) {
        if let Some(tok) = self.capture_cancel.lock().await.take() {
            tok.cancel();
        }
        self.mic_listening.store(false, Ordering::Relaxed);
    }

    async fn handle_recognized_text(&self, state: &crate::AppState, trimmed: &str) {
        info!("STT heard: {trimmed}");
        *self.last_transcript.write().await = Some(trimmed.to_string());
        self.events
            .emit("speech_recognized", json!({ "text": trimmed }));
        if let Some((wake, cmd)) = extract_wake_command(trimmed) {
            crate::lat::start(std::time::Instant::now());
            crate::lat::mark("STT распознан (команда)");
            *self.last_wake_word.write().await = Some(wake.to_string());
            self.events
                .emit("wakeword_detected", json!({ "word": wake, "command": cmd }));
            let audio = Arc::clone(&self.audio);
            let state_cloned = state.clone();
            let cmd_owned = cmd.to_string();
            let voice_ai_enabled = self.config.voice_ai_enabled;
            let kws_just_chimed = now_epoch_ms()
                .saturating_sub(self.last_kws_wake_ms.load(Ordering::Acquire))
                < 8_000;
            let (gen, resp_cancel) = self.begin_response().await;
            tokio::spawn(async move {
                if !kws_just_chimed {
                    audio.play_chime().await;
                    state_cloned.speech.request_arecord_restart();
                }
                if resp_cancel.is_cancelled() || !state_cloned.speech.is_response_current(gen) {
                    return;
                }
                if !cmd_owned.is_empty() {
                    if voice_ai_enabled {
                        info!("AI stream ask for wake='{wake}' cmd='{cmd_owned}' (gen={gen})");
                        let (ai_tx, mut ai_rx) = mpsc::channel::<crate::ai::AiStreamEvent>(64);
                        let (tts_tx, tts_handle) = spawn_streaming_speaker_cancellable(
                            state_cloned.speech.clone(),
                            true,
                            resp_cancel.clone(),
                        );

                        let ai_fut =
                            state_cloned
                                .ai
                                .ask_stream(&cmd_owned, None, &state_cloned, ai_tx);
                        let fwd_cancel = resp_cancel.clone();
                        let forward_fut = async move {
                            let mut total_chars = 0usize;
                            let mut in_code = false;
                            let mut tool_called = false;
                            loop {
                                tokio::select! {
                                    biased;
                                    _ = fwd_cancel.cancelled() => break,
                                    ev = ai_rx.recv() => {
                                        let Some(ev) = ev else { break };
                                        match ev {
                                            crate::ai::AiStreamEvent::ToolCall(tc) => {
                                                if is_silent_direct_tool(&tc.tool) {
                                                    tool_called = true;
                                                }
                                            }
                                            crate::ai::AiStreamEvent::Chunk { delta } if !tool_called => {
                                                if delta.contains("```") {
                                                    in_code = !in_code;
                                                    continue;
                                                }
                                                if in_code || total_chars >= 300 {
                                                    continue;
                                                }
                                                let clean_delta: String = delta
                                                    .chars()
                                                    .filter(|c| !matches!(c, '`' | '*' | '#' | '~'))
                                                    .collect();
                                                total_chars += clean_delta.chars().count();
                                                if !clean_delta.is_empty() && tts_tx.send(clean_delta).await.is_err() {
                                                    break;
                                                }
                                            }
                                            _ => {}
                                        }
                                    }
                                }
                            }
                            drop(tts_tx);
                        };

                        tokio::select! {
                            biased;
                            _ = resp_cancel.cancelled() => {
                                info!("AI stream aborted by barge-in (gen={gen})");
                            }
                            (ai_res, _) = async { tokio::join!(ai_fut, forward_fut) } => {
                                match ai_res {
                                    Ok(reply) => {
                                        crate::lat::mark("AI ответ завершён");
                                        info!("AI streamed reply ({}): {}", reply.source, reply.response);
                                    }
                                    Err(e) => {
                                        warn!("AI stream ask failed: {e}");
                                    }
                                }
                            }
                        }
                        let _ = tts_handle.await;
                    } else {
                        info!("Echo TTS (AI disabled) for wake='{wake}' cmd='{cmd_owned}'");
                        if let Err(e) = state_cloned.speech.speak(&cmd_owned).await {
                            warn!("TTS speak failed: {e}");
                        }
                        state_cloned.speech.request_arecord_restart();
                    }
                }
            });
        }
    }
}

pub struct SentenceBuffer {
    buf: String,
    first_emitted: bool,
}

impl SentenceBuffer {
    pub fn new() -> Self {
        Self {
            buf: String::new(),
            first_emitted: false,
        }
    }

    /// Append a text delta and drain any complete sentences ready for TTS.
    /// For lower time-to-first-audio, the very first chunk may also split on a
    /// clause boundary (`,` `;` `:` `—`) once at least 24 characters and 4 words
    /// have accumulated.
    pub fn push(&mut self, delta: &str) -> Vec<String> {
        self.buf.push_str(delta);
        let mut out = Vec::new();
        loop {
            let mut split_at = None;
            let mut iter = self.buf.char_indices().peekable();
            while let Some((idx, ch)) = iter.next() {
                if ch == '\n' {
                    split_at = Some(idx + ch.len_utf8());
                    break;
                }
                if matches!(ch, '.' | '!' | '?') {
                    if let Some(&(_, next_ch)) = iter.peek() {
                        if next_ch.is_whitespace() {
                            let prefix = self.buf[..idx].trim();
                            if prefix.chars().count() >= 20 {
                                split_at = Some(idx + ch.len_utf8());
                                break;
                            }
                        }
                    }
                }
                if !self.first_emitted && matches!(ch, ',' | ';' | ':' | '—') {
                    if let Some(&(_, next_ch)) = iter.peek() {
                        if next_ch.is_whitespace() {
                            let prefix = self.buf[..idx].trim();
                            if prefix.chars().count() >= 24
                                && prefix.split_whitespace().count() >= 4
                            {
                                split_at = Some(idx + ch.len_utf8());
                                break;
                            }
                        }
                    }
                }
            }
            let Some(pos) = split_at else {
                break;
            };
            let candidate = self.buf[..pos].trim().to_string();
            self.buf.drain(..pos);
            if !candidate.is_empty() {
                self.first_emitted = true;
                out.push(candidate);
            }
        }
        out
    }

    /// Drain any remaining buffered text at the end of the stream.
    pub fn flush(&mut self) -> Option<String> {
        let rest = self.buf.trim().to_string();
        self.buf.clear();
        if rest.is_empty() {
            None
        } else {
            self.first_emitted = true;
            Some(rest)
        }
    }
}

impl Default for SentenceBuffer {
    fn default() -> Self {
        Self::new()
    }
}

/// Spawn a pipelined TTS worker without an external cancellation token.
pub fn spawn_streaming_speaker(
    speech: Arc<SpeechManager>,
    restart_arecord: bool,
) -> (mpsc::Sender<String>, tokio::task::JoinHandle<()>) {
    spawn_streaming_speaker_cancellable(speech, restart_arecord, CancellationToken::new())
}

/// Spawn a pipelined TTS worker: synthesizes the next sentence in parallel
/// while the previous sentence is playing, eliminating inter-sentence gaps,
/// and aborts immediately when `cancel` is triggered (barge-in).
pub fn spawn_streaming_speaker_cancellable(
    speech: Arc<SpeechManager>,
    restart_arecord: bool,
    cancel: CancellationToken,
) -> (mpsc::Sender<String>, tokio::task::JoinHandle<()>) {
    let (tx, mut rx) = mpsc::channel::<String>(64);
    let handle = tokio::spawn(async move {
        let (wav_tx, mut wav_rx) = mpsc::channel::<Vec<u8>>(4);
        let synth_speech = Arc::clone(&speech);
        let synth_cancel = cancel.clone();
        let synth_handle = tokio::spawn(async move {
            let mut sbuf = SentenceBuffer::new();
            loop {
                tokio::select! {
                    biased;
                    _ = synth_cancel.cancelled() => return,
                    msg = rx.recv() => {
                        let Some(delta) = msg else { break };
                        for sentence in sbuf.push(&delta) {
                            if synth_cancel.is_cancelled() {
                                return;
                            }
                            match synth_speech.synthesize_wav(&sentence, None).await {
                                Ok(bytes) => {
                                    if wav_tx.send(bytes).await.is_err() {
                                        return;
                                    }
                                }
                                Err(e) => warn!("Streaming TTS synth failed: {e}"),
                            }
                        }
                    }
                }
            }
            if synth_cancel.is_cancelled() {
                return;
            }
            if let Some(tail) = sbuf.flush() {
                match synth_speech.synthesize_wav(&tail, None).await {
                    Ok(bytes) => {
                        let _ = wav_tx.send(bytes).await;
                    }
                    Err(e) => warn!("Streaming TTS tail synth failed: {e}"),
                }
            }
        });

        speech.tts_busy.store(true, Ordering::Release);
        let alsa_dev = speech.audio.get_route().await.alsa_device().to_string();
        let mut first_audio = true;
        loop {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => break,
                item = wav_rx.recv() => {
                    let Some(bytes) = item else { break };
                    let bt_lead_in_ms = if first_audio {
                        crate::lat::mark("первый звук TTS");
                        first_audio = false;
                        300
                    } else {
                        0
                    };
                    if let Ok(mut echo) = speech.audio.echo.lock() {
                        echo.push_render_wav(&bytes);
                    }
                    if !speech.audio.is_muted() && !cfg!(test) {
                        let _ = play_wav_bytes_cancellable_lead_in(
                            &bytes,
                            &alsa_dev,
                            &cancel,
                            bt_lead_in_ms,
                        )
                        .await;
                    }
                }
            }
        }
        drop(wav_rx);
        synth_handle.abort();
        let _ = synth_handle.await;
        if !cancel.is_cancelled() {
            speech
                .tts_cooldown_until_ms
                .store(now_epoch_ms() + 800, Ordering::Release);
        }
        speech.tts_busy.store(false, Ordering::Release);
        if restart_arecord {
            speech.request_arecord_restart();
        }
    });
    (tx, handle)
}

fn normalize_pcm_in_place(pcm: &mut [u8]) {
    let mut peak = 1i32;
    for chunk in pcm.as_chunks::<2>().0 {
        let s = (i16::from_le_bytes(*chunk) as i32).abs();
        if s > peak {
            peak = s;
        }
    }
    if (250..12000).contains(&peak) {
        let gain = (14000.0 / peak as f32).min(10.0);
        for chunk in pcm.as_chunks_mut::<2>().0 {
            let s = i16::from_le_bytes(*chunk) as f32;
            let scaled = (s * gain).clamp(i16::MIN as f32, i16::MAX as f32) as i16;
            *chunk = scaled.to_le_bytes();
        }
    }
}

fn frame_rms(bytes: &[u8]) -> f32 {
    let mut sum = 0.0f64;
    let count = bytes.len() / 2;
    if count == 0 {
        return 0.0;
    }
    for chunk in bytes.as_chunks::<2>().0 {
        let s = i16::from_le_bytes(*chunk) as f64;
        sum += s * s;
    }
    (sum / count as f64).sqrt() as f32
}

pub fn extract_wake_command(transcript: &str) -> Option<(&'static str, &str)> {
    let trimmed = transcript.trim_start_matches(|c: char| !c.is_alphanumeric());
    let low = trimmed.to_lowercase();

    // Candidate start offsets (in `trimmed`): phrase start, or right after a single lead-in word.
    let mut candidates = vec![0usize];
    for &lead in WAKE_LEAD_IN_WORDS {
        if let Some(rest) = low.strip_prefix(lead) {
            if let Some(first_sep) = rest.chars().next() {
                if !first_sep.is_alphanumeric() {
                    let after_lead = rest.trim_start_matches(|c: char| !c.is_alphanumeric());
                    let offset = low.len() - after_lead.len();
                    if offset < trimmed.len() {
                        candidates.push(offset);
                    }
                    break;
                }
            }
        }
    }

    for start in candidates {
        let slice_low = &low[start..];
        for &(alias, canonical) in WAKE_WORDS {
            if slice_low.starts_with(alias) {
                let mut end = start + alias.len();
                // Skip any trailing word suffix (e.g. "камыши" -> "камыш" with clean command).
                while end < trimmed.len() {
                    let ch = trimmed[end..].chars().next().unwrap();
                    if ch.is_alphanumeric() {
                        end += ch.len_utf8();
                    } else {
                        break;
                    }
                }
                let mut after = trimmed[end..].trim_start_matches(|c: char| !c.is_alphanumeric());
                // If the user repeated the wakeword in the same utterance
                // (e.g. "Камыш, включи свет. Камыш, свет включи"),
                // keep only the first command segment before the next standalone wakeword.
                let after_low = after.to_lowercase();
                let mut cut_at: Option<usize> = None;
                for &(next_alias, _) in WAKE_WORDS {
                    for (next_pos, _) in after_low.match_indices(next_alias) {
                        if next_pos == 0 {
                            continue;
                        }
                        let prev_ok = after_low[..next_pos]
                            .chars()
                            .next_back()
                            .is_some_and(|c| !c.is_alphanumeric());
                        if prev_ok {
                            cut_at = Some(cut_at.map_or(next_pos, |cur| cur.min(next_pos)));
                            break;
                        }
                    }
                }
                if let Some(cut) = cut_at {
                    after = &after[..cut];
                }
                let after = after.trim_end_matches(['.', '!', '?', ',', ';', ':', ' ']);
                return Some((canonical, after.trim()));
            }
        }
    }
    None
}

fn is_silent_direct_tool(tool: &str) -> bool {
    matches!(
        tool,
        "set_smart_device_power"
            | "set_room_power"
            | "set_smart_device_brightness"
            | "set_smart_device_color"
            | "activate_smart_scene"
            | "set_volume"
            | "pause_music"
            | "resume_music"
            | "stop_music"
    )
}

fn now_epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn has_binary(name: &str) -> bool {
    std::process::Command::new("which")
        .arg(name)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silent_direct_tools_exclude_radio_and_discovery() {
        assert!(is_silent_direct_tool("set_smart_device_power"));
        assert!(is_silent_direct_tool("stop_music"));
        assert!(is_silent_direct_tool("set_volume"));
        assert!(!is_silent_direct_tool("play_music"));
        assert!(!is_silent_direct_tool("list_smart_devices"));
        assert!(!is_silent_direct_tool("create_alarm"));
    }

    #[test]
    fn extracts_wake_word_and_command() {
        let (w, cmd) = extract_wake_command("Эй камыш, поставь будильник на 07:30").unwrap();
        assert_eq!(w, "камыш");
        assert_eq!(cmd, "поставь будильник на 07:30");

        let (w2, cmd2) = extract_wake_command("тамыш привет").unwrap();
        assert_eq!(w2, "камыш");
        assert_eq!(cmd2, "привет");

        let (w3, cmd3) = extract_wake_command("камыши я здесь").unwrap();
        assert_eq!(w3, "камыш");
        assert_eq!(cmd3, "я здесь");

        let (w4, cmd4) = extract_wake_command("Камыш, включи свет. Камыш, свет включи").unwrap();
        assert_eq!(w4, "камыш");
        assert_eq!(cmd4, "включи свет");

        let (w5, cmd5) = extract_wake_command("слушай, комыш, какая погода").unwrap();
        assert_eq!(w5, "камыш");
        assert_eq!(cmd5, "какая погода");

        // False positives from normal Russian speech / YouTube must NOT trigger.
        for noise in [
            "думаешь как меня слышно",
            "что ты думаешь о погоде",
            "там же написано отлично",
            "тамж отлично",
            "тамы ж отлично",
            "помышляют о новом проекте",
            "помыш отлично",
            "памыш отлично",
            "а мышь побежала под диван",
            "амыш привет",
            "мамыш привет",
            "канюшить хватит",
            "смотри какой красивый камыш на озере",
            "салют привет",
            "алиса привет",
        ] {
            assert!(
                extract_wake_command(noise).is_none(),
                "false positive for: {noise}"
            );
        }
    }

    #[test]
    fn sentence_buffer_splits_sentences_without_breaking_decimals() {
        let mut sbuf = SentenceBuffer::new();
        assert!(sbuf.push("Температура 23.5").is_empty());
        let first = sbuf.push(" градусов. Погода ");
        assert_eq!(first, vec!["Температура 23.5 градусов."]);
        let second = sbuf.push("отличная!\nСкоро вечер");
        assert_eq!(second, vec!["Погода отличная!"]);
        assert_eq!(sbuf.flush().as_deref(), Some("Скоро вечер"));
        assert!(sbuf.flush().is_none());
    }

    #[test]
    fn sentence_buffer_keeps_short_greeting_together() {
        let mut sbuf = SentenceBuffer::new();
        assert!(sbuf.push("Привет! ").is_empty());
        assert!(sbuf.push("Как дела?").is_empty());
        assert_eq!(sbuf.flush().as_deref(), Some("Привет! Как дела?"));
    }
}
