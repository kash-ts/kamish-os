pub mod dsp;

use crate::events::EventBus;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::AsyncWriteExt;
use tokio::sync::RwLock;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info};

pub const SAFE_VOLUME_CEILING: u8 = 100;
pub const ALARM_MAX_DURATION: std::time::Duration = std::time::Duration::from_secs(10 * 60);
const DEFAULT_SOUNDS_DIR: &str = "/opt/kamish/sounds";
const DEFAULT_CHIME_WAV: &[u8] = include_bytes!("../../../../deploy/sounds/chime.wav");
const DEFAULT_ALARM_WAV: &[u8] = include_bytes!("../../../../deploy/sounds/alarm.wav");

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioRoute {
    #[default]
    Es8389LineOut,
    BluetoothSink,
    SystemDefault,
}

impl AudioRoute {
    pub fn alsa_device(&self) -> &'static str {
        match self {
            Self::Es8389LineOut => "default",
            Self::BluetoothSink => "kamish_bt",
            Self::SystemDefault => "default",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Es8389LineOut => "ES8389 Line-Out / AUX (dmix 48kHz)",
            Self::BluetoothSink => "Bluetooth A2DP Sink",
            Self::SystemDefault => "ALSA Default",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AudioStatus {
    pub volume: u8,
    pub safe_ceiling: u8,
    pub muted: bool,
    pub route: AudioRoute,
    pub route_label: String,
    pub alsa_card: Option<String>,
    pub alarm_ringing: bool,
}

pub struct AudioManager {
    volume: AtomicU8,
    safe_ceiling: AtomicU8,
    muted: AtomicBool,
    alarm_ringing: AtomicBool,
    alarm_cancel: tokio::sync::Mutex<Option<CancellationToken>>,
    route: RwLock<AudioRoute>,
    sounds_dir: RwLock<PathBuf>,
    events: EventBus,
    pub echo: Arc<Mutex<dsp::EchoProcessor>>,
}

impl AudioManager {
    pub fn new(events: EventBus) -> Self {
        Self {
            volume: AtomicU8::new(50),
            safe_ceiling: AtomicU8::new(SAFE_VOLUME_CEILING),
            muted: AtomicBool::new(false),
            alarm_ringing: AtomicBool::new(false),
            alarm_cancel: tokio::sync::Mutex::new(None),
            route: RwLock::new(AudioRoute::Es8389LineOut),
            sounds_dir: RwLock::new(PathBuf::from(DEFAULT_SOUNDS_DIR)),
            events,
            echo: Arc::new(Mutex::new(dsp::EchoProcessor::new())),
        }
    }

    pub async fn set_sounds_dir(&self, dir: PathBuf) {
        *self.sounds_dir.write().await = dir;
    }

    async fn load_sound_bytes(&self, filename: &str, fallback: &'static [u8]) -> Vec<u8> {
        let path = self.sounds_dir.read().await.join(filename);
        if let Ok(bytes) = tokio::fs::read(&path).await {
            if bytes.len() > 44 {
                return bytes;
            }
        }
        fallback.to_vec()
    }

    pub fn get_volume(&self) -> u8 {
        self.volume.load(Ordering::Relaxed)
    }

    pub fn get_safe_ceiling(&self) -> u8 {
        self.safe_ceiling.load(Ordering::Relaxed)
    }

    pub fn is_muted(&self) -> bool {
        self.muted.load(Ordering::Relaxed)
    }

    pub async fn get_route(&self) -> AudioRoute {
        *self.route.read().await
    }

    pub async fn set_route(&self, route: AudioRoute) {
        *self.route.write().await = route;
        info!("Audio route set to {}", route.label());
        self.events.emit(
            "audio_changed",
            json!({ "route": route, "volume": self.get_volume(), "muted": self.is_muted() }),
        );
    }

    /// Set volume clamped to 0..=100% and apply to ALSA ES8389 / Master.
    pub fn set_volume(&self, requested: u8) -> u8 {
        let ceiling = self
            .safe_ceiling
            .load(Ordering::Relaxed)
            .min(SAFE_VOLUME_CEILING);
        let applied = requested.min(ceiling);
        self.volume.store(applied, Ordering::Relaxed);
        apply_alsa_volume(applied, self.is_muted());
        self.events.emit(
            "volume_changed",
            json!({ "volume": applied, "muted": self.is_muted() }),
        );
        applied
    }

    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Relaxed);
        apply_alsa_volume(self.get_volume(), muted);
        self.events.emit(
            "volume_changed",
            json!({ "volume": self.get_volume(), "muted": muted }),
        );
    }

    pub async fn get_status(&self) -> AudioStatus {
        let route = self.get_route().await;
        let alsa_card = crate::system::parse_asound_cards().into_iter().next();
        AudioStatus {
            volume: self.get_volume(),
            safe_ceiling: self.get_safe_ceiling(),
            muted: self.is_muted(),
            route,
            route_label: route.label().to_string(),
            alsa_card,
            alarm_ringing: self.is_alarm_ringing(),
        }
    }

    pub fn is_alarm_ringing(&self) -> bool {
        self.alarm_ringing.load(Ordering::Acquire)
    }

    pub async fn stop_alarm(&self) -> bool {
        let prev = self.alarm_cancel.lock().await.take();
        let was_ringing = self.alarm_ringing.swap(false, Ordering::AcqRel);
        if let Some(tok) = prev {
            tok.cancel();
        }
        if was_ringing {
            info!("Alarm stopped");
            self.events.emit("alarm_stopped", json!({}));
            true
        } else {
            false
        }
    }

    pub async fn play_chime(&self) {
        if self.is_muted() || cfg!(test) {
            return;
        }
        let wav = self.load_sound_bytes("chime.wav", DEFAULT_CHIME_WAV).await;
        let dev = self.get_route().await.alsa_device().to_string();
        let _ = play_wav_bytes(&wav, &dev).await;
    }

    pub async fn play_alarm_tone(&self) {
        if self.is_muted() || cfg!(test) {
            return;
        }
        let token = CancellationToken::new();
        if let Some(prev) = self.alarm_cancel.lock().await.replace(token.clone()) {
            prev.cancel();
        }
        self.alarm_ringing.store(true, Ordering::Release);

        let wav = self.load_sound_bytes("alarm.wav", DEFAULT_ALARM_WAV).await;
        let dev = self.get_route().await.alsa_device().to_string();
        let deadline = tokio::time::Instant::now() + ALARM_MAX_DURATION;

        loop {
            if token.is_cancelled() || tokio::time::Instant::now() >= deadline {
                break;
            }
            match tokio::time::timeout_at(deadline, play_wav_bytes_cancellable(&wav, &dev, &token))
                .await
            {
                Ok(true) => {
                    let pause_until = (tokio::time::Instant::now()
                        + std::time::Duration::from_millis(250))
                    .min(deadline);
                    tokio::select! {
                        _ = token.cancelled() => break,
                        _ = tokio::time::sleep_until(pause_until) => {}
                    }
                }
                Ok(false) => break,
                Err(_) => {
                    token.cancel();
                    break;
                }
            }
        }

        if self.alarm_ringing.swap(false, Ordering::AcqRel) {
            let mut guard = self.alarm_cancel.lock().await;
            if guard.as_ref().is_some_and(|t| t.is_cancelled()) {
                *guard = None;
            }
            drop(guard);
            info!("Alarm ringing finished");
            self.events.emit("alarm_stopped", json!({}));
        }
    }
}

/// Map perceptual user volume (0..=100%) to ES8389 DACL/DACR raw register value (0..=191).
/// ES8389 range is 0..=255 (-95.5 dB .. +32.0 dB, 0.5 dB/step), so 191 is 0.0 dB (unity gain).
/// Using raw `amixer 100%` sets 255 (+32 dB clipping) and `50%` sets 127 (-32 dB near silence).
fn volume_percent_to_es8389_raw(volume: u8) -> u8 {
    let v = volume.min(100);
    if v == 0 {
        return 0;
    }
    let db = (20.0 * (v as f64 / 100.0).log10()).clamp(-50.0, 0.0);
    let raw = (191.0 + db * 2.0).round();
    raw.clamp(1.0, 191.0) as u8
}

/// Apply volume to ES8389 codec (DACL/DACR) on card 0, with fallback to Master.
/// Uses a sequence counter and lock so rapid slider updates never apply out of order.
fn apply_alsa_volume(volume: u8, muted: bool) {
    if cfg!(test) {
        return;
    }
    use std::sync::OnceLock;
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();

    let my_seq = SEQ.fetch_add(1, Ordering::AcqRel) + 1;
    let effective = if muted {
        0
    } else {
        volume.min(SAFE_VOLUME_CEILING)
    };
    std::thread::spawn(move || {
        let _guard = LOCK.get_or_init(|| Mutex::new(())).lock().ok();
        if SEQ.load(Ordering::Acquire) != my_seq {
            return;
        }
        let raw = volume_percent_to_es8389_raw(effective).to_string();
        let dacl = std::process::Command::new("amixer")
            .args(["-c", "0", "sset", "DACL", &raw])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = std::process::Command::new("amixer")
            .args(["-c", "0", "sset", "DACR", &raw])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();

        if dacl.map(|s| !s.success()).unwrap_or(true) {
            let pct = format!("{effective}%");
            let _ = std::process::Command::new("amixer")
                .args(["sset", "Master", &pct])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        debug!("ALSA volume applied: {effective}% (ES8389 raw={raw})");
    });
}

pub async fn play_wav_bytes(wav: &[u8], alsa_device: &str) -> bool {
    let cancel = CancellationToken::new();
    play_wav_bytes_cancellable(wav, alsa_device, &cancel).await
}

/// Play a WAV buffer via `aplay` stdin in small chunks so playback can be interrupted
/// immediately on barge-in without waiting for the OS pipe buffer to drain.
///
/// Interruptible `aplay` cleanup pattern adapted from `newfpv/YaJarvis`
/// (`jarvis/core/src/audio.rs`, MIT License).
/// Shrink Linux pipe buffer to `aplay` from 64 KB (~0.7s hidden latency) to 4 KB
/// so barge-in stops audio almost immediately.
/// Adapted from `newfpv/YaJarvis` (`jarvis/core/src/audio.rs`, MIT License).
fn shrink_pipe(stdin: &tokio::process::ChildStdin) {
    #[cfg(target_os = "linux")]
    unsafe {
        use std::os::unix::io::AsRawFd;
        libc::fcntl(stdin.as_raw_fd(), libc::F_SETPIPE_SZ, 4096);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = stdin;
}

pub async fn play_wav_bytes_cancellable(
    wav: &[u8],
    alsa_device: &str,
    cancel: &CancellationToken,
) -> bool {
    play_wav_bytes_cancellable_lead_in(wav, alsa_device, cancel, 300).await
}

/// Same as `play_wav_bytes_cancellable`, with configurable Bluetooth A2DP wake-up
/// lead-in silence so streaming TTS only pays the wake-up delay on the first chunk.
pub async fn play_wav_bytes_cancellable_lead_in(
    wav: &[u8],
    alsa_device: &str,
    cancel: &CancellationToken,
    bt_lead_in_ms: u32,
) -> bool {
    if cancel.is_cancelled() {
        return false;
    }
    let mut payload = if alsa_device == "kamish_bt" {
        ensure_stereo_48k_wav(wav, bt_lead_in_ms).unwrap_or_else(|| wav.to_vec())
    } else {
        wav.to_vec()
    };
    dsp::limit_wav_bytes_in_place(&mut payload);

    let mut child = match tokio::process::Command::new("aplay")
        .args(["-q", "-D", alsa_device, "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return false,
    };

    if let Some(mut stdin) = child.stdin.take() {
        shrink_pipe(&stdin);
        for chunk in payload.chunks(4096) {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    drop(stdin);
                    let _ = child.start_kill();
                    tokio::spawn(async move {
                        let _ = child.wait().await;
                    });
                    return false;
                }
                res = stdin.write_all(chunk) => {
                    if res.is_err() {
                        break;
                    }
                }
            }
        }
        let _ = stdin.flush().await;
        drop(stdin);
    }

    tokio::select! {
        biased;
        _ = cancel.cancelled() => {
            let _ = child.start_kill();
            tokio::spawn(async move {
                let _ = child.wait().await;
            });
            false
        }
        status = child.wait() => status.map(|s| s.success()).unwrap_or(false),
    }
}

/// Convert a 16-bit PCM WAV (mono/stereo, any sample rate) into 48kHz stereo S16_LE
/// with optional lead-in silence for Bluetooth A2DP sink wake-up.
pub fn ensure_stereo_48k_wav(wav: &[u8], lead_in_ms: u32) -> Option<Vec<u8>> {
    if wav.len() < 44 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return None;
    }
    let channels = u16::from_le_bytes([wav[22], wav[23]]) as usize;
    let src_rate = u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]);
    let bits = u16::from_le_bytes([wav[34], wav[35]]);
    if bits != 16 || (channels != 1 && channels != 2) || src_rate == 0 {
        return None;
    }
    let mut pos = 12usize;
    let mut data_slice: Option<&[u8]> = None;
    while pos + 8 <= wav.len() {
        let id = &wav[pos..pos + 4];
        let sz =
            u32::from_le_bytes([wav[pos + 4], wav[pos + 5], wav[pos + 6], wav[pos + 7]]) as usize;
        let start = pos + 8;
        let end = start.saturating_add(sz).min(wav.len());
        if id == b"data" {
            data_slice = Some(&wav[start..end]);
            break;
        }
        pos = end + (sz & 1);
    }
    let data = data_slice?;
    let frame_bytes = channels * 2;
    let src_frames = data.len() / frame_bytes;
    if src_frames == 0 {
        return None;
    }

    let read_frame = |idx: usize| -> (i16, i16) {
        let off = idx * frame_bytes;
        let l = i16::from_le_bytes([data[off], data[off + 1]]);
        let r = if channels == 2 {
            i16::from_le_bytes([data[off + 2], data[off + 3]])
        } else {
            l
        };
        (l, r)
    };

    let dst_rate = 48_000u32;
    let dst_frames = ((src_frames as u64 * dst_rate as u64) / src_rate as u64).max(1) as usize;
    let lead_frames = (dst_rate as usize * lead_in_ms as usize) / 1000;
    let total_frames = lead_frames + dst_frames;
    let data_len = (total_frames * 4) as u32;

    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&dst_rate.to_le_bytes());
    out.extend_from_slice(&(dst_rate * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());

    out.resize(44 + lead_frames * 4, 0);
    for i in 0..dst_frames {
        let src_pos = (i as f64 * src_rate as f64) / dst_rate as f64;
        let idx0 = (src_pos as usize).min(src_frames - 1);
        let idx1 = (idx0 + 1).min(src_frames - 1);
        let frac = src_pos - idx0 as f64;
        let (l0, r0) = read_frame(idx0);
        let (l1, r1) = read_frame(idx1);
        let l = (l0 as f64 + (l1 as f64 - l0 as f64) * frac).round() as i16;
        let r = (r0 as f64 + (r1 as f64 - r0 as f64) * frac).round() as i16;
        out.extend_from_slice(&l.to_le_bytes());
        out.extend_from_slice(&r.to_le_bytes());
    }
    Some(out)
}

/// Load default reminder/feedback chime WAV from bundled sound file (`deploy/sounds/chime.wav`).
pub fn synthesize_chime_wav() -> Vec<u8> {
    DEFAULT_CHIME_WAV.to_vec()
}

/// Load default alarm WAV from bundled sound file (`deploy/sounds/alarm.wav`).
pub fn synthesize_alarm_wav() -> Vec<u8> {
    DEFAULT_ALARM_WAV.to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_allows_full_range_up_to_100() {
        let mgr = AudioManager::new(EventBus::default());
        assert_eq!(mgr.set_volume(120), 100);
        assert_eq!(mgr.get_volume(), 100);
        assert_eq!(mgr.set_volume(100), 100);
        assert_eq!(mgr.get_volume(), 100);
        assert_eq!(mgr.set_volume(40), 40);
        assert_eq!(mgr.get_volume(), 40);
    }

    #[test]
    fn es8389_volume_curve_is_monotonic_and_caps_at_0db() {
        assert_eq!(volume_percent_to_es8389_raw(0), 0);
        assert_eq!(volume_percent_to_es8389_raw(100), 191);
        assert_eq!(volume_percent_to_es8389_raw(150), 191);
        assert_eq!(volume_percent_to_es8389_raw(50), 179);
        assert_eq!(volume_percent_to_es8389_raw(10), 151);
        let mut prev = 0;
        for v in 1..=100 {
            let cur = volume_percent_to_es8389_raw(v);
            assert!(cur >= prev, "non-monotonic at {v}: {cur} < {prev}");
            prev = cur;
        }
    }

    #[test]
    fn wav_synthesizer_produces_valid_header() {
        let wav = synthesize_chime_wav();
        assert!(wav.len() > 44);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
    }

    #[test]
    fn converts_mono_chime_to_48k_stereo_for_bt() {
        let mono = synthesize_chime_wav();
        let stereo = ensure_stereo_48k_wav(&mono, 300).unwrap();
        assert_eq!(&stereo[0..4], b"RIFF");
        assert_eq!(u16::from_le_bytes([stereo[22], stereo[23]]), 2);
        assert_eq!(
            u32::from_le_bytes([stereo[24], stereo[25], stereo[26], stereo[27]]),
            48_000
        );
        assert!(stereo.len() > 44 + (48_000 * 4 * 300) / 1000);
    }

    #[tokio::test]
    async fn alarm_max_duration_is_10_minutes_and_stop_alarm_cancels_ringing() {
        assert_eq!(ALARM_MAX_DURATION, std::time::Duration::from_secs(600));
        let mgr = AudioManager::new(EventBus::default());
        assert!(!mgr.is_alarm_ringing());
        assert!(!mgr.stop_alarm().await);

        let token = CancellationToken::new();
        *mgr.alarm_cancel.lock().await = Some(token.clone());
        mgr.alarm_ringing.store(true, Ordering::Release);
        assert!(mgr.is_alarm_ringing());

        assert!(mgr.stop_alarm().await);
        assert!(!mgr.is_alarm_ringing());
        assert!(token.is_cancelled());
        assert!(!mgr.stop_alarm().await);
    }
}
