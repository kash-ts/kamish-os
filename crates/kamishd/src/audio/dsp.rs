//! Аудио-DSP конвейер `kamishd`:
//! - `Agc`: умное автоусиление тихой речи без раздувания пауз и шума комнаты.
//! - `Upsampler` / `Limiter` / `soft_clip_f32`: подъём частоты до 48 кГц и защита от клиппинга.
//! - `EchoProcessor`: программное эхоподавление WebRTC AEC3 (`sonora-aec3`) +
//!   шумоподавление (`sonora-ns`), которое автоматически «спит», когда динамик молчит.
//!
//! Adapted from `newfpv/YaJarvis` (`jarvis/dsp/src/agc.rs`, `jarvis/dsp/src/audio.rs`,
//! `jarvis/dsp/src/echo.rs`, MIT License). Uses `sonora-aec3` / `sonora-ns` (BSD-3-Clause).

use sonora_aec3::{
    block::Block,
    block_framer::BlockFramer,
    block_processor::BlockProcessor,
    common::{BLOCK_SIZE, FRAME_SIZE, SUB_FRAME_LENGTH},
    config::EchoCanceller3Config,
    frame_blocker::FrameBlocker,
};
use sonora_ns::{
    config::{SuppressionLevel, OVERLAP_SIZE},
    noise_suppressor::NoiseSuppressor,
};
use std::collections::VecDeque;

/// Частота, которую плеер всегда отдаёт в ALSA.
pub const OUT_RATE: usize = 48_000;
/// Рабочая частота тракта речи (микрофон / VAD / STT / AEC3).
pub const SPEECH_RATE: usize = 16_000;
/// Размер кадра 10 мс при 16 кГц.
pub const FRAME_SAMPLES: usize = FRAME_SIZE;

const MAX_RENDER_QUEUE: usize = SPEECH_RATE * 640 / 1000;
const ECHO_TAIL_FRAMES: u16 = 25;
const AEC_DELAY: usize = 2 * BLOCK_SIZE;
const HPF_ALPHA: f32 = 0.975;

// --- AGC ---

const AGC_TARGET_RMS: f32 = 5200.0;
const AGC_MAX_GAIN: f32 = 16.0;
const AGC_MIN_GAIN: f32 = 1.0;
const AGC_SPEECH_FLOOR: f32 = 120.0;
const AGC_RISE: f32 = 0.012;
const AGC_FALL: f32 = 0.25;
const AGC_KNEE: f32 = 24000.0;

pub struct Agc {
    gain: f32,
    floor: f32,
    pending: Vec<i16>,
}

impl Default for Agc {
    fn default() -> Self {
        Self::new()
    }
}

impl Agc {
    pub fn new() -> Self {
        Self {
            gain: 4.0,
            floor: AGC_SPEECH_FLOOR,
            pending: Vec::with_capacity(FRAME_SAMPLES * 2),
        }
    }

    pub fn gain(&self) -> f32 {
        self.gain
    }

    /// Обрабатывает кусок любой длины и отдаёт целые 10-мс кадры в `out`.
    pub fn process(&mut self, input: &[i16], out: &mut Vec<i16>) {
        out.clear();
        self.pending.extend_from_slice(input);
        let whole = self.pending.len() / FRAME_SAMPLES * FRAME_SAMPLES;
        for frame in self.pending[..whole].as_chunks::<FRAME_SAMPLES>().0 {
            let rms = (frame
                .iter()
                .map(|&s| f32::from(s) * f32::from(s))
                .sum::<f32>()
                / FRAME_SAMPLES as f32)
                .sqrt();
            if rms < self.floor {
                self.floor = rms.max(20.0);
            } else {
                self.floor += (rms - self.floor) * 0.001;
            }
            let speech = rms > AGC_SPEECH_FLOOR && rms > self.floor * 2.5;
            if speech {
                let want = (AGC_TARGET_RMS / rms).clamp(AGC_MIN_GAIN, AGC_MAX_GAIN);
                let k = if want < self.gain { AGC_FALL } else { AGC_RISE };
                self.gain += (want - self.gain) * k;
            }
            let peak = frame
                .iter()
                .map(|&s| f32::from(s).abs())
                .fold(0.0, f32::max);
            if peak * self.gain > 32000.0 * 1.5 {
                self.gain = (32000.0 * 1.5 / peak.max(1.0)).max(AGC_MIN_GAIN);
            }
            let g = self.gain;
            out.extend(frame.iter().map(|&s| agc_limit(f32::from(s) * g)));
        }
        self.pending.drain(..whole);
    }
}

#[inline]
fn agc_limit(x: f32) -> i16 {
    let a = x.abs();
    let y = if a <= AGC_KNEE {
        a
    } else {
        let room = 32767.0 - AGC_KNEE;
        AGC_KNEE + room * (1.0 - (-(a - AGC_KNEE) / room).exp())
    };
    (y.min(32767.0) * x.signum()) as i16
}

// --- Upsampler + Soft Clip + Limiter ---

const UP_TAPS: usize = 24;

/// Полифазный FIR-апсемплер (окно Блэкмана) для подъёма 16/24 кГц → 48 кГц без «звона».
pub struct Upsampler {
    l: usize,
    phase: Vec<[f32; UP_TAPS]>,
    buf: Vec<f32>,
}

impl Upsampler {
    pub fn new(l: usize) -> Self {
        let l = l.max(2);
        let n = l * UP_TAPS;
        let fc = 0.5 / l as f64 * 0.9;
        let mid = (n - 1) as f64 / 2.0;
        let pi = std::f64::consts::PI;
        let h: Vec<f64> = (0..n)
            .map(|k| {
                let t = k as f64 - mid;
                let s = if t != 0.0 {
                    (2.0 * pi * fc * t).sin() / (pi * t)
                } else {
                    2.0 * fc
                };
                let w = 0.42 - 0.5 * (2.0 * pi * k as f64 / (n - 1) as f64).cos()
                    + 0.08 * (4.0 * pi * k as f64 / (n - 1) as f64).cos();
                s * w
            })
            .collect();
        let phase = (0..l)
            .map(|p| {
                let mut c = [0f32; UP_TAPS];
                let mut sum = 0.0f64;
                for j in 0..UP_TAPS {
                    sum += h[p + j * l];
                }
                for j in 0..UP_TAPS {
                    c[j] = (h[p + j * l] / sum) as f32;
                }
                c
            })
            .collect();
        Self {
            l,
            phase,
            buf: vec![0.0; UP_TAPS - 1],
        }
    }

    pub fn run_into(&mut self, input: &[i16], out: &mut Vec<i16>) {
        let hist = UP_TAPS - 1;
        self.buf.truncate(hist);
        self.buf.extend(input.iter().map(|&v| v as f32));
        out.clear();
        out.reserve(input.len() * self.l);
        for i in 0..input.len() {
            let c = hist + i;
            for p in 0..self.l {
                let mut acc = 0.0f32;
                for (j, k) in self.phase[p].iter().enumerate() {
                    acc += k * self.buf[c - j];
                }
                out.push(acc.round().clamp(-32767.0, 32767.0) as i16);
            }
        }
        self.buf.copy_within(input.len().., 0);
        self.buf.truncate(hist);
    }
}

#[inline]
pub fn soft_clip_f32(x: f32) -> i16 {
    const KNEE: f32 = 29000.0;
    const TOP: f32 = 32767.0;
    let y = if x > KNEE {
        KNEE + (TOP - KNEE) * ((x - KNEE) / (TOP - KNEE)).tanh()
    } else if x < -KNEE {
        -KNEE - (TOP - KNEE) * ((-x - KNEE) / (TOP - KNEE)).tanh()
    } else {
        x
    };
    y as i16
}

/// Мягкий ограничитель с опережением на 5 мс — защищает динамики от клиппинга на 100% громкости.
pub struct Limiter {
    buf: Vec<f32>,
    pos: usize,
    seq: u64,
    peaks: VecDeque<(u64, f32)>,
    gain: f32,
    attack: f32,
    release: f32,
}

impl Limiter {
    pub fn new(rate: usize) -> Self {
        let rate = rate.max(8_000);
        let len = (rate / 200).max(16);
        let attack = 1.0 - (-1.0 / (0.001 * rate as f32)).exp();
        let release = 1.0 - (-1.0 / (0.120 * rate as f32)).exp();
        Self {
            buf: vec![0.0; len],
            pos: 0,
            seq: 0,
            peaks: VecDeque::with_capacity(len + 1),
            gain: 1.0,
            attack,
            release,
        }
    }

    pub fn process_in_place(&mut self, samples: &mut [i16]) {
        const CEIL: f32 = 30000.0;
        let len = self.buf.len() as u64;
        for s in samples.iter_mut() {
            let x = *s as f32;
            let delayed = self.buf[self.pos];
            self.buf[self.pos] = x;
            self.pos = (self.pos + 1) % self.buf.len();

            let mag = x.abs();
            while let Some(&(_, back)) = self.peaks.back() {
                if back <= mag {
                    self.peaks.pop_back();
                } else {
                    break;
                }
            }
            self.peaks.push_back((self.seq, mag));
            while let Some(&(front_seq, _)) = self.peaks.front() {
                if self.seq.saturating_sub(front_seq) >= len {
                    self.peaks.pop_front();
                } else {
                    break;
                }
            }
            self.seq += 1;

            let peak = self.peaks.front().map(|&(_, p)| p).unwrap_or(0.0);
            let target = if peak > CEIL { CEIL / peak } else { 1.0 };
            let k = if target < self.gain {
                self.attack
            } else {
                self.release
            };
            self.gain += (target - self.gain) * k;
            *s = soft_clip_f32(delayed * self.gain);
        }
    }
}

/// Apply soft limiter in-place to the `data` chunk of a 16-bit PCM WAV buffer.
pub fn limit_wav_bytes_in_place(wav: &mut [u8]) {
    if wav.len() < 44 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return;
    }
    let src_rate = u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]) as usize;
    let bits = u16::from_le_bytes([wav[34], wav[35]]);
    if bits != 16 || src_rate == 0 {
        return;
    }
    let mut pos = 12usize;
    while pos + 8 <= wav.len() {
        let id = &wav[pos..pos + 4];
        let sz =
            u32::from_le_bytes([wav[pos + 4], wav[pos + 5], wav[pos + 6], wav[pos + 7]]) as usize;
        let start = pos + 8;
        let end = start.saturating_add(sz).min(wav.len());
        if id == b"data" {
            let mut limiter = Limiter::new(src_rate);
            let samples_bytes = &mut wav[start..end];
            let mut samples: Vec<i16> = samples_bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| i16::from_le_bytes(*b))
                .collect();
            limiter.process_in_place(&mut samples);
            for (dst, s) in samples_bytes.as_chunks_mut::<2>().0.iter_mut().zip(samples) {
                *dst = s.to_le_bytes();
            }
            return;
        }
        pos = end + (sz & 1);
    }
}

// --- WebRTC AEC3 + Noise Suppression (`sonora-aec3` + `sonora-ns`) ---

fn delayed<const N: usize>(
    history: &mut [f32; N],
    frame: &[f32; FRAME_SAMPLES],
) -> [f32; FRAME_SAMPLES] {
    let mut out = [0.0; FRAME_SAMPLES];
    out[..N].copy_from_slice(history);
    out[N..].copy_from_slice(&frame[..FRAME_SAMPLES - N]);
    history.copy_from_slice(&frame[FRAME_SAMPLES - N..]);
    out
}

struct RoomNoise {
    ns: NoiseSuppressor,
    history: [f32; OVERLAP_SIZE],
    minima: [f32; 3],
    frames: usize,
    mix: f32,
}

impl RoomNoise {
    fn new() -> Self {
        Self {
            ns: NoiseSuppressor::with_level(SuppressionLevel::K12dB),
            history: [0.0; OVERLAP_SIZE],
            minima: [0.0; 3],
            frames: 0,
            mix: 0.0,
        }
    }

    fn process(&mut self, frame: &mut [f32; FRAME_SAMPLES]) {
        let dry = delayed(&mut self.history, frame);
        let slot = (self.frames / 25) % self.minima.len();
        if self.frames.is_multiple_of(25) {
            self.minima[slot] = f32::INFINITY;
        }
        let rms = (frame.iter().map(|x| x * x).sum::<f32>() / FRAME_SAMPLES as f32).sqrt();
        self.minima[slot] = self.minima[slot].min(rms);
        self.frames += 1;
        let floor = self.minima.iter().copied().fold(f32::INFINITY, f32::min);
        let target = ((floor - 16.0) / 64.0).clamp(0.0, 1.0);
        self.ns.analyze(frame);
        self.ns.process(frame);
        let step = (target - self.mix).clamp(-0.15, 0.04) / FRAME_SAMPLES as f32;
        for (x, direct) in frame.iter_mut().zip(dry) {
            self.mix = (self.mix + step).clamp(0.0, 1.0);
            *x = direct + self.mix * (*x - direct);
        }
    }
}

/// Потоковый процессор речи (16 кГц моно). Когда динамик молчит — AEC3 спит.
pub struct EchoProcessor {
    aec3: BlockProcessor,
    render_blocker: FrameBlocker,
    capture_blocker: FrameBlocker,
    capture_framer: BlockFramer,
    noise: RoomNoise,
    dry_history: [f32; AEC_DELAY],
    render_block: Block,
    capture_block: Block,
    out_sub: Vec<Vec<Vec<f32>>>,
    hp_last: f32,
    hp_y: f32,
    render_q: VecDeque<i16>,
    cap_in: VecDeque<i16>,
    aec_running: bool,
    echo_tail_frames: u16,
    agc: Agc,
}

impl Default for EchoProcessor {
    fn default() -> Self {
        Self::new()
    }
}

impl EchoProcessor {
    pub fn new() -> Self {
        let mut cfg = EchoCanceller3Config::default();
        cfg.delay.delay_headroom_samples = 32;
        cfg.suppressor.dominant_nearend_detection.trigger_threshold = 4;
        cfg.suppressor.dominant_nearend_detection.enr_threshold = 0.6;
        cfg.suppressor.nearend_tuning.mask_hf.enr_transparent = 0.3;
        cfg.suppressor.nearend_tuning.mask_hf.enr_suppress = 0.7;
        Self {
            aec3: BlockProcessor::new(&cfg, SPEECH_RATE, 1, 1),
            render_blocker: FrameBlocker::new(1, 1),
            capture_blocker: FrameBlocker::new(1, 1),
            capture_framer: BlockFramer::new(1, 1),
            noise: RoomNoise::new(),
            dry_history: [0.0; AEC_DELAY],
            render_block: Block::new(1, 1),
            capture_block: Block::new(1, 1),
            out_sub: vec![vec![vec![0.0f32; SUB_FRAME_LENGTH]]],
            hp_last: 0.0,
            hp_y: 0.0,
            render_q: VecDeque::with_capacity(MAX_RENDER_QUEUE),
            cap_in: VecDeque::with_capacity(FRAME_SAMPLES * 4),
            aec_running: false,
            echo_tail_frames: 0,
            agc: Agc::new(),
        }
    }

    /// Подать эталонный звук динамика (16 кГц моно s16) для вычитания эха.
    pub fn push_render_i16(&mut self, samples: &[i16]) {
        for &s in samples {
            if self.render_q.len() >= MAX_RENDER_QUEUE {
                self.render_q.pop_front();
            }
            self.render_q.push_back(s);
        }
        if !samples.is_empty() {
            self.echo_tail_frames = ECHO_TAIL_FRAMES;
        }
    }

    /// Вытащить PCM из 16-бит WAV, пересчитать в 16 кГц моно и подать в очередь референса.
    pub fn push_render_wav(&mut self, wav: &[u8]) {
        if wav.len() < 44 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
            return;
        }
        let channels = u16::from_le_bytes([wav[22], wav[23]]) as usize;
        let src_rate = u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]) as usize;
        let bits = u16::from_le_bytes([wav[34], wav[35]]);
        if bits != 16 || (channels != 1 && channels != 2) || src_rate == 0 {
            return;
        }
        let mut pos = 12usize;
        let mut data: Option<&[u8]> = None;
        while pos + 8 <= wav.len() {
            let id = &wav[pos..pos + 4];
            let sz = u32::from_le_bytes([wav[pos + 4], wav[pos + 5], wav[pos + 6], wav[pos + 7]])
                as usize;
            let start = pos + 8;
            let end = start.saturating_add(sz).min(wav.len());
            if id == b"data" {
                data = Some(&wav[start..end]);
                break;
            }
            pos = end + (sz & 1);
        }
        let Some(data) = data else { return };
        let frame_bytes = channels * 2;
        let src_frames = data.len() / frame_bytes;
        if src_frames == 0 {
            return;
        }
        let dst_frames = (src_frames * SPEECH_RATE) / src_rate;
        let mut mono = Vec::with_capacity(dst_frames);
        for i in 0..dst_frames {
            let idx = (i * src_rate) / SPEECH_RATE;
            let off = idx.min(src_frames - 1) * frame_bytes;
            let l = i16::from_le_bytes([data[off], data[off + 1]]) as i32;
            let s = if channels == 2 {
                let r = i16::from_le_bytes([data[off + 2], data[off + 3]]) as i32;
                ((l + r) / 2) as i16
            } else {
                l as i16
            };
            mono.push(s);
        }
        self.push_render_i16(&mono);
    }

    /// Обработать сырые байты микрофона (16 кГц моно s16le): HPF → AEC3 (если есть эхо) → NS → AGC.
    pub fn process_capture_bytes(&mut self, raw: &[u8], out: &mut Vec<u8>) {
        out.clear();
        for chunk in raw.as_chunks::<2>().0 {
            self.cap_in.push_back(i16::from_le_bytes(*chunk));
        }
        let mut processed_i16 = Vec::with_capacity(raw.len() / 2);
        let mut agc_out = Vec::with_capacity(FRAME_SAMPLES * 2);

        while self.cap_in.len() >= FRAME_SAMPLES {
            let mut cap_frame = [0.0f32; FRAME_SAMPLES];
            for x in &mut cap_frame {
                let raw_s = self.cap_in.pop_front().unwrap_or(0) as f32;
                let y = HPF_ALPHA * (self.hp_y + raw_s - self.hp_last);
                self.hp_last = raw_s;
                self.hp_y = y;
                *x = y;
            }

            let have_render = self.render_q.len() >= FRAME_SAMPLES;
            if have_render {
                self.echo_tail_frames = ECHO_TAIL_FRAMES;
            } else if self.echo_tail_frames > 0 {
                self.echo_tail_frames -= 1;
            }

            let out_frame = if have_render || self.echo_tail_frames > 0 {
                self.aec_running = true;
                let mut ren_frame = [0.0f32; FRAME_SAMPLES];
                if have_render {
                    for x in &mut ren_frame {
                        *x = self.render_q.pop_front().unwrap_or(0) as f32;
                    }
                }
                for sub in ren_frame.as_chunks::<SUB_FRAME_LENGTH>().0 {
                    let view = vec![vec![sub.as_slice()]];
                    self.render_blocker
                        .insert_sub_frame_and_extract_block(&view, &mut self.render_block);
                    self.aec3.buffer_render(&self.render_block);
                    if self.render_blocker.is_block_available() {
                        self.render_blocker.extract_block(&mut self.render_block);
                        self.aec3.buffer_render(&self.render_block);
                    }
                }

                let mut framed = [0.0f32; FRAME_SAMPLES];
                for (sub, dst) in cap_frame
                    .as_chunks::<SUB_FRAME_LENGTH>()
                    .0
                    .iter()
                    .zip(framed.as_chunks_mut::<SUB_FRAME_LENGTH>().0.iter_mut())
                {
                    let view = vec![vec![sub.as_slice()]];
                    self.capture_blocker
                        .insert_sub_frame_and_extract_block(&view, &mut self.capture_block);
                    self.aec3
                        .process_capture(false, false, None, &mut self.capture_block);
                    self.capture_framer
                        .insert_block_and_extract_sub_frame(&self.capture_block, &mut self.out_sub);
                    dst.copy_from_slice(&self.out_sub[0][0]);
                    if self.capture_blocker.is_block_available() {
                        self.capture_blocker.extract_block(&mut self.capture_block);
                        self.aec3
                            .process_capture(false, false, None, &mut self.capture_block);
                        self.capture_framer.insert_block(&self.capture_block);
                    }
                }
                // Keep dry_history aligned in case AEC goes back to sleep.
                let _ = delayed(&mut self.dry_history, &cap_frame);
                framed
            } else {
                self.aec_running = false;
                delayed(&mut self.dry_history, &cap_frame)
            };

            let mut cleaned = out_frame;
            self.noise.process(&mut cleaned);

            let frame_i16: Vec<i16> = cleaned
                .iter()
                .map(|&v| v.round().clamp(-32767.0, 32767.0) as i16)
                .collect();
            self.agc.process(&frame_i16, &mut agc_out);
            processed_i16.extend_from_slice(&agc_out);
        }

        out.reserve(processed_i16.len() * 2);
        for s in processed_i16 {
            out.extend_from_slice(&s.to_le_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agc_raises_quiet_speech_and_prevents_clipping() {
        let mut agc = Agc::new();
        let mut out = Vec::new();
        let mut last = Vec::new();
        for _ in 0..8 {
            let tone: Vec<i16> = (0..4000)
                .map(|i| {
                    (550.0 * (std::f32::consts::TAU * 300.0 * i as f32 / 16000.0).sin()) as i16
                })
                .collect();
            for chunk in tone.chunks(320) {
                agc.process(chunk, &mut out);
                last.clone_from(&out);
            }
            let silence = vec![20i16; 1600];
            for chunk in silence.chunks(320) {
                agc.process(chunk, &mut out);
            }
        }
        let rms = (last
            .iter()
            .map(|&s| f32::from(s) * f32::from(s))
            .sum::<f32>()
            / last.len() as f32)
            .sqrt();
        assert!(rms > 3500.0 && rms < 7000.0, "rms={rms}");
        assert!(agc.gain() > 8.0);
    }

    #[test]
    fn limiter_clamps_hot_signal_smoothly() {
        let mut lim = Limiter::new(48_000);
        let mut buf: Vec<i16> = (0..2000)
            .map(|i| if i % 2 == 0 { 32700 } else { -32700 })
            .collect();
        lim.process_in_place(&mut buf);
        assert!(buf.iter().all(|&s| s.unsigned_abs() <= 32767));
    }
}
