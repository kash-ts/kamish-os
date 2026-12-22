use crate::events::EventBus;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use tokio::sync::RwLock;
use tracing::{debug, info};

pub const SAFE_VOLUME_CEILING: u8 = 85;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioRoute {
    Es8389LineOut,
    BluetoothSink,
    SystemDefault,
}

impl Default for AudioRoute {
    fn default() -> Self {
        Self::Es8389LineOut
    }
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
}

pub struct AudioManager {
    volume: AtomicU8,
    safe_ceiling: AtomicU8,
    muted: AtomicBool,
    route: RwLock<AudioRoute>,
    events: EventBus,
}

impl AudioManager {
    pub fn new(events: EventBus) -> Self {
        Self {
            volume: AtomicU8::new(50),
            safe_ceiling: AtomicU8::new(SAFE_VOLUME_CEILING),
            muted: AtomicBool::new(false),
            route: RwLock::new(AudioRoute::Es8389LineOut),
            events,
        }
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

    /// Set volume strictly clamped to SAFE_VOLUME_CEILING (85%) and apply to ALSA ES8389 / Master.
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
        }
    }

    pub async fn play_chime(&self) {
        if self.is_muted() || cfg!(test) {
            return;
        }
        let wav = synthesize_chime_wav();
        let dev = self.get_route().await.alsa_device().to_string();
        let _ = play_wav_bytes(&wav, &dev).await;
    }

    pub async fn play_alarm_tone(&self) {
        if self.is_muted() || cfg!(test) {
            return;
        }
        let wav = synthesize_alarm_wav();
        let dev = self.get_route().await.alsa_device().to_string();
        let _ = play_wav_bytes(&wav, &dev).await;
    }
}

/// Apply volume to ES8389 codec (DACL/DACR) on card 0, with fallback to Master.
fn apply_alsa_volume(volume: u8, muted: bool) {
    if cfg!(test) {
        return;
    }
    let effective = if muted {
        0
    } else {
        volume.min(SAFE_VOLUME_CEILING)
    };
    std::thread::spawn(move || {
        // ES8389 on Orange Pi 4 Pro uses DACL / DACR (0..255 or %)
        let pct = format!("{effective}%");
        let dacl = std::process::Command::new("amixer")
            .args(["-c", "0", "sset", "DACL", &pct])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = std::process::Command::new("amixer")
            .args(["-c", "0", "sset", "DACR", &pct])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();

        if dacl.map(|s| !s.success()).unwrap_or(true) {
            let _ = std::process::Command::new("amixer")
                .args(["sset", "Master", &pct])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        debug!("ALSA volume applied: {effective}%");
    });
}

pub async fn play_wav_bytes(wav: &[u8], alsa_device: &str) -> bool {
    let owned_wav;
    let payload = if alsa_device == "kamish_bt" {
        if let Some(converted) = ensure_stereo_48k_wav(wav, 300) {
            owned_wav = converted;
            owned_wav.as_slice()
        } else {
            wav
        }
    } else {
        wav
    };
    let tmp = std::env::temp_dir().join(format!("kamish_play_{}.wav", uuid::Uuid::new_v4()));
    if tokio::fs::write(&tmp, payload).await.is_err() {
        return false;
    }
    let status = tokio::process::Command::new("aplay")
        .args(["-q", "-D", alsa_device])
        .arg(&tmp)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await;
    let _ = tokio::fs::remove_file(&tmp).await;
    status.map(|s| s.success()).unwrap_or(false)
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

/// Synthesize a pleasant 2-note chime (C5 -> G5) as 16-bit 22050Hz mono WAV.
pub fn synthesize_chime_wav() -> Vec<u8> {
    synthesize_tones(&[(523.25, 0.12), (783.99, 0.22)], 22050)
}

/// Synthesize an alarm tone (3 pulses at 880Hz) as 16-bit 22050Hz mono WAV.
pub fn synthesize_alarm_wav() -> Vec<u8> {
    synthesize_tones(
        &[
            (880.0, 0.18),
            (0.0, 0.08),
            (880.0, 0.18),
            (0.0, 0.08),
            (1046.5, 0.30),
        ],
        22050,
    )
}

fn synthesize_tones(notes: &[(f64, f64)], sample_rate: u32) -> Vec<u8> {
    let mut samples: Vec<i16> = Vec::new();
    for &(freq, dur) in notes {
        let count = (dur * sample_rate as f64) as usize;
        for i in 0..count {
            let t = i as f64 / sample_rate as f64;
            let env = if i < 200 {
                i as f64 / 200.0
            } else if i + 400 > count {
                (count - i) as f64 / 400.0
            } else {
                1.0
            };
            let val = if freq > 0.0 {
                (2.0 * std::f64::consts::PI * freq * t).sin() * 0.35 * env
            } else {
                0.0
            };
            samples.push((val * i16::MAX as f64) as i16);
        }
    }

    let data_len = (samples.len() * 2) as u32;
    let mut buf = Vec::with_capacity(44 + data_len as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36 + data_len).to_le_bytes());
    buf.extend_from_slice(b"WAVEfmt ");
    buf.extend_from_slice(&16u32.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
    buf.extend_from_slice(&1u16.to_le_bytes()); // Mono
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    buf.extend_from_slice(&2u16.to_le_bytes());
    buf.extend_from_slice(&16u16.to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        buf.extend_from_slice(&s.to_le_bytes());
    }
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_is_hard_capped_at_85() {
        let mgr = AudioManager::new(EventBus::default());
        assert_eq!(mgr.set_volume(100), 85);
        assert_eq!(mgr.get_volume(), 85);
        assert_eq!(mgr.set_volume(40), 40);
        assert_eq!(mgr.get_volume(), 40);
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
}
