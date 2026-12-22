use crate::audio::{play_wav_bytes, AudioManager};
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
    ("тамыш", "камыш"),
    ("тамыж", "камыш"),
    ("тамы ж", "камыш"),
    ("тамж", "камыш"),
    ("комыш", "камыш"),
    ("камуш", "камыш"),
    ("комош", "камыш"),
    ("помыш", "камыш"),
    ("памыш", "камыш"),
    ("амыш", "камыш"),
    ("а мышь", "камыш"),
    ("мамыш", "камыш"),
    ("канюш", "камыш"),
];

/// Rare misrecognitions of "камыш" that are real Russian words — match ONLY at phrase start.
const LEADING_WAKE_ALIASES: &[&str] = &["думаешь"];
const MAX_STT_HISTORY: usize = 100;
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

#[derive(Debug, Clone, Serialize)]
pub struct SttTranscriptEntry {
    pub id: u64,
    pub timestamp: String,
    pub text: String,
    pub duration_ms: u64,
    pub wake_word: Option<String>,
    pub command: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SttOutResponse {
    pub stt_ready: bool,
    pub microphone_available: bool,
    pub microphone_listening: bool,
    pub stt_engine: &'static str,
    pub total_utterances: u64,
    pub empty_utterances: u64,
    pub last_transcript: Option<String>,
    pub last_wake_word: Option<String>,
    pub transcripts: Vec<SttTranscriptEntry>,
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
    duration_ms: u64,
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
    transcript_history: RwLock<VecDeque<SttTranscriptEntry>>,
    total_utterances: AtomicU64,
    empty_utterances: AtomicU64,
    next_transcript_id: AtomicU64,
    tts_worker: Mutex<Option<PersistentWorker>>,
    stt_worker: Mutex<Option<PersistentWorker>>,
    capture_cancel: Mutex<Option<CancellationToken>>,
    arecord_restart: Arc<tokio::sync::Notify>,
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
            transcript_history: RwLock::new(VecDeque::with_capacity(MAX_STT_HISTORY)),
            total_utterances: AtomicU64::new(0),
            empty_utterances: AtomicU64::new(0),
            next_transcript_id: AtomicU64::new(0),
            tts_worker: Mutex::new(None),
            stt_worker: Mutex::new(None),
            capture_cancel: Mutex::new(None),
            arecord_restart: Arc::new(tokio::sync::Notify::new()),
        }
    }

    fn is_sherpa_ready(&self) -> bool {
        self.config.speech_python.exists()
            && self.config.sherpa_model_dir.exists()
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
            "sherpa" | "gigaam" => self.is_sherpa_ready().then_some("sherpa-gigaam-v2"),
            _ => {
                if self.is_sherpa_ready() {
                    Some("sherpa-gigaam-v2")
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
            "sherpa-gigaam-v2"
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

    pub async fn get_stt_out(&self) -> SttOutResponse {
        let mic_avail = self.detect_capture_device().is_some();
        self.mic_available.store(mic_avail, Ordering::Relaxed);
        let transcripts = self
            .transcript_history
            .read()
            .await
            .iter()
            .cloned()
            .collect();
        SttOutResponse {
            stt_ready: self.is_stt_ready(),
            microphone_available: mic_avail,
            microphone_listening: self.mic_listening.load(Ordering::Relaxed),
            stt_engine: self.stt_engine_label(),
            total_utterances: self.total_utterances.load(Ordering::Relaxed),
            empty_utterances: self.empty_utterances.load(Ordering::Relaxed),
            last_transcript: self.last_transcript.read().await.clone(),
            last_wake_word: self.last_wake_word.read().await.clone(),
            transcripts,
        }
    }

    pub async fn clear_stt_history(&self) {
        self.transcript_history.write().await.clear();
        *self.last_transcript.write().await = None;
        self.total_utterances.store(0, Ordering::Relaxed);
        self.empty_utterances.store(0, Ordering::Relaxed);
    }

    pub(crate) async fn record_stt_result(&self, text: &str, duration_ms: u64) {
        self.total_utterances.fetch_add(1, Ordering::Relaxed);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            self.empty_utterances.fetch_add(1, Ordering::Relaxed);
            return;
        }

        let (wake_word, command) = match extract_wake_command(trimmed) {
            Some((w, cmd)) => (
                Some(w.to_string()),
                if cmd.is_empty() {
                    None
                } else {
                    Some(cmd.to_string())
                },
            ),
            None => (None, None),
        };
        let id = self.next_transcript_id.fetch_add(1, Ordering::Relaxed) + 1;
        let entry = SttTranscriptEntry {
            id,
            timestamp: chrono::Utc::now().to_rfc3339(),
            text: trimmed.to_string(),
            duration_ms,
            wake_word,
            command,
        };

        *self.last_transcript.write().await = Some(trimmed.to_string());
        let mut hist = self.transcript_history.write().await;
        if hist.len() >= MAX_STT_HISTORY {
            hist.pop_front();
        }
        hist.push_back(entry);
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
        if let Ok(ref text) = res {
            let duration_ms = (pcm.len() as u64 * 1000) / 32_000;
            self.record_stt_result(text, duration_ms).await;
        }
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

        let (script_name, label) = if engine == "sherpa-gigaam-v2" {
            ("sherpa_worker.py", "Sherpa GigaAM-v2")
        } else {
            ("vosk_worker.py", "Vosk")
        };

        let script = self.config.speech_worker_dir.join(script_name);
        let mut child = Command::new(&self.config.speech_python)
            .arg(&script)
            .env("KAMISH_SHERPA_MODEL", &self.config.sherpa_model_dir)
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
        let use_sherpa_stream = self.active_stt_engine() == Some("sherpa-gigaam-v2")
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
                let mut worker = match Command::new(&speech.config.speech_python)
                    .arg(&script)
                    .arg("--stream")
                    .env("KAMISH_SHERPA_MODEL", &speech.config.sherpa_model_dir)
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
                let mut current_arecord = child;
                let mut current_stdout = stdout;
                let fwd_task = tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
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
                                if res.is_err() || w_stdin.write_all(&buf).await.is_err() {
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
                                                *speech.last_wake_word.write().await = Some(w.clone());
                                                speech.events.emit(
                                                    "wakeword_detected",
                                                    json!({ "word": w, "command": "" }),
                                                );
                                                let audio = Arc::clone(&speech.audio);
                                                tokio::spawn(async move {
                                                    audio.play_chime().await;
                                                });
                                            } else {
                                                speech.record_stt_result(&parsed.text, parsed.duration_ms).await;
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
        self.events
            .emit("speech_recognized", json!({ "text": trimmed }));
        if let Some((wake, cmd)) = extract_wake_command(trimmed) {
            *self.last_wake_word.write().await = Some(wake.to_string());
            self.events
                .emit("wakeword_detected", json!({ "word": wake, "command": cmd }));
            let audio = Arc::clone(&self.audio);
            let state_cloned = state.clone();
            let cmd_owned = cmd.to_string();
            let voice_ai_enabled = self.config.voice_ai_enabled;
            tokio::spawn(async move {
                audio.play_chime().await;
                state_cloned.speech.request_arecord_restart();
                if !cmd_owned.is_empty() {
                    if voice_ai_enabled {
                        info!("AI stream ask for wake='{wake}' cmd='{cmd_owned}'");
                        let (ai_tx, mut ai_rx) = mpsc::channel::<crate::ai::AiStreamEvent>(64);
                        let (tts_tx, tts_handle) =
                            spawn_streaming_speaker(state_cloned.speech.clone(), true);

                        let ai_fut =
                            state_cloned
                                .ai
                                .ask_stream(&cmd_owned, None, &state_cloned, ai_tx);
                        let forward_fut = async move {
                            while let Some(ev) = ai_rx.recv().await {
                                if let crate::ai::AiStreamEvent::Chunk { delta } = ev {
                                    let _ = tts_tx.send(delta).await;
                                }
                            }
                            drop(tts_tx);
                        };

                        let (ai_res, _) = tokio::join!(ai_fut, forward_fut);
                        let _ = tts_handle.await;
                        match ai_res {
                            Ok(reply) => {
                                info!("AI streamed reply ({}): {}", reply.source, reply.response);
                            }
                            Err(e) => {
                                warn!("AI stream ask failed: {e}");
                            }
                        }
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
}

impl SentenceBuffer {
    pub fn new() -> Self {
        Self { buf: String::new() }
    }

    /// Append a text delta and drain any complete sentences ready for TTS.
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
                            split_at = Some(idx + ch.len_utf8());
                            break;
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
            Some(rest)
        }
    }
}

/// Spawn a sequential TTS worker that speaks complete sentences as chunks arrive.
pub fn spawn_streaming_speaker(
    speech: Arc<SpeechManager>,
    restart_arecord: bool,
) -> (mpsc::Sender<String>, tokio::task::JoinHandle<()>) {
    let (tx, mut rx) = mpsc::channel::<String>(64);
    let handle = tokio::spawn(async move {
        let mut sbuf = SentenceBuffer::new();
        while let Some(delta) = rx.recv().await {
            for sentence in sbuf.push(&delta) {
                if let Err(e) = speech.speak(&sentence).await {
                    warn!("Streaming TTS speak failed: {e}");
                }
            }
        }
        if let Some(tail) = sbuf.flush() {
            if let Err(e) = speech.speak(&tail).await {
                warn!("Streaming TTS tail speak failed: {e}");
            }
        }
        if restart_arecord {
            speech.request_arecord_restart();
        }
    });
    (tx, handle)
}

fn normalize_pcm_in_place(pcm: &mut [u8]) {
    let mut peak = 1i32;
    for chunk in pcm.chunks_exact(2) {
        let s = (i16::from_le_bytes([chunk[0], chunk[1]]) as i32).abs();
        if s > peak {
            peak = s;
        }
    }
    if (250..12000).contains(&peak) {
        let gain = (14000.0 / peak as f32).min(10.0);
        for chunk in pcm.chunks_exact_mut(2) {
            let s = i16::from_le_bytes([chunk[0], chunk[1]]) as f32;
            let scaled = (s * gain).clamp(i16::MIN as f32, i16::MAX as f32) as i16;
            let bytes = scaled.to_le_bytes();
            chunk[0] = bytes[0];
            chunk[1] = bytes[1];
        }
    }
}

fn frame_rms(bytes: &[u8]) -> f32 {
    let mut sum = 0.0f64;
    let count = bytes.len() / 2;
    if count == 0 {
        return 0.0;
    }
    for chunk in bytes.chunks_exact(2) {
        let s = i16::from_le_bytes([chunk[0], chunk[1]]) as f64;
        sum += s * s;
    }
    (sum / count as f64).sqrt() as f32
}

pub fn extract_wake_command(transcript: &str) -> Option<(&'static str, &str)> {
    let low = transcript.to_lowercase();
    for &(alias, canonical) in WAKE_WORDS {
        if let Some(pos) = low.find(alias) {
            let mut end = pos + alias.len();
            // Skip any trailing word suffix (e.g. "камыши" -> "камыш" with clean command).
            while end < transcript.len() {
                let ch = transcript[end..].chars().next().unwrap();
                if ch.is_alphanumeric() {
                    end += ch.len_utf8();
                } else {
                    break;
                }
            }
            let after = transcript[end..].trim_start_matches(|c: char| !c.is_alphanumeric());
            return Some((canonical, after.trim()));
        }
    }
    let trimmed_low = low.trim_start();
    for &alias in LEADING_WAKE_ALIASES {
        if let Some(rest) = trimmed_low.strip_prefix(alias) {
            if rest.is_empty() || rest.starts_with(|c: char| !c.is_alphanumeric()) {
                let offset = transcript.len() - trimmed_low.len() + alias.len();
                let after = transcript[offset..].trim_start_matches(|c: char| !c.is_alphanumeric());
                return Some(("камыш", after.trim()));
            }
        }
    }
    None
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

        for (heard, expected_cmd) in [
            ("тамж отлично", "отлично"),
            ("тамы ж отлично", "отлично"),
            ("помыш отлично", "отлично"),
            ("памыш отлично", "отлично"),
            ("а мышь отлично", "отлично"),
            ("амыш привет", "привет"),
            ("думаешь как меня слышно", "как меня слышно"),
        ] {
            let (w, cmd) = extract_wake_command(heard).unwrap();
            assert_eq!(w, "камыш", "failed for {heard}");
            assert_eq!(cmd, expected_cmd, "failed for {heard}");
        }

        assert!(extract_wake_command("что ты думаешь о погоде").is_none());
        assert!(extract_wake_command("салют привет").is_none());
        assert!(extract_wake_command("алиса привет").is_none());
    }

    #[tokio::test]
    async fn records_and_caps_stt_history() {
        let cfg = Config::from_env();
        let events = EventBus::default();
        let audio = Arc::new(AudioManager::new(events.clone()));
        let speech = SpeechManager::new(cfg, audio, events);

        speech.record_stt_result("   ", 400).await;
        speech.record_stt_result("камыш какая погода", 1200).await;

        let out = speech.get_stt_out().await;
        assert_eq!(out.total_utterances, 2);
        assert_eq!(out.empty_utterances, 1);
        assert_eq!(out.last_transcript.as_deref(), Some("камыш какая погода"));
        assert_eq!(out.transcripts.len(), 1);
        assert_eq!(out.transcripts[0].wake_word.as_deref(), Some("камыш"));
        assert_eq!(out.transcripts[0].command.as_deref(), Some("какая погода"));
        assert_eq!(out.transcripts[0].duration_ms, 1200);

        for i in 0..105 {
            speech.record_stt_result(&format!("фраза {i}"), 500).await;
        }
        let capped = speech.get_stt_out().await;
        assert_eq!(capped.transcripts.len(), MAX_STT_HISTORY);
        assert_eq!(capped.transcripts.last().unwrap().text, "фраза 104");

        speech.clear_stt_history().await;
        let cleared = speech.get_stt_out().await;
        assert!(cleared.transcripts.is_empty());
        assert_eq!(cleared.total_utterances, 0);
        assert_eq!(cleared.empty_utterances, 0);
        assert!(cleared.last_transcript.is_none());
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
}
