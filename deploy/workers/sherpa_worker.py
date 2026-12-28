#!/usr/bin/env python3
import json
import os
import sys
import numpy as np
import sherpa_onnx

try:
    os.sched_setaffinity(0, {6, 7})
except Exception:
    pass

SAMPLE_RATE = 16000
VAD_WINDOW = 512

model_dir = os.environ.get(
    "KAMISH_SHERPA_MODEL",
    "/opt/kamish/models/sherpa-onnx-nemo-ctc-giga-am-v3-russian-2025-12-16",
)
vad_model_path = os.environ.get(
    "KAMISH_SILERO_VAD_MODEL",
    "/opt/kamish/models/silero_vad.onnx",
)
kws_model_dir = os.environ.get(
    "KAMISH_KWS_MODEL",
    "/opt/kamish/models/sherpa-onnx-streaming-zipformer-small-ru-vosk-int8-2025-08-16",
)
kws_keywords_file = os.environ.get(
    "KAMISH_KWS_KEYWORDS",
    "/opt/kamish/workers/keywords_ru.txt",
)

tokens_file = os.path.join(model_dir, "tokens.txt")
num_threads = int(os.environ.get("KAMISH_STT_THREADS", "2"))


def load_recognizer():
    enc_int8 = os.path.join(model_dir, "encoder.int8.onnx")
    enc_fp32 = os.path.join(model_dir, "encoder.onnx")
    if os.path.exists(enc_int8) or os.path.exists(enc_fp32):
        encoder = enc_int8 if os.path.exists(enc_int8) else enc_fp32
        decoder = (
            os.path.join(model_dir, "decoder.int8.onnx")
            if os.path.exists(os.path.join(model_dir, "decoder.int8.onnx"))
            else os.path.join(model_dir, "decoder.onnx")
        )
        joiner = (
            os.path.join(model_dir, "joiner.int8.onnx")
            if os.path.exists(os.path.join(model_dir, "joiner.int8.onnx"))
            else os.path.join(model_dir, "joiner.onnx")
        )
        return sherpa_onnx.OfflineRecognizer.from_transducer(
            encoder=encoder,
            decoder=decoder,
            joiner=joiner,
            tokens=tokens_file,
            num_threads=num_threads,
            provider="cpu",
        )

    model_file = os.path.join(model_dir, "model.int8.onnx")
    if not os.path.exists(model_file):
        model_file = os.path.join(model_dir, "model.onnx")
    return sherpa_onnx.OfflineRecognizer.from_nemo_ctc(
        model=model_file,
        tokens=tokens_file,
        num_threads=num_threads,
        provider="cpu",
    )


recognizer = load_recognizer()

vad = None
if vad_model_path and os.path.exists(vad_model_path):
    vad_config = sherpa_onnx.VadModelConfig()
    vad_config.silero_vad.model = vad_model_path
    vad_config.silero_vad.threshold = 0.38
    vad_config.silero_vad.min_silence_duration = 0.35
    vad_config.silero_vad.min_speech_duration = 0.08
    vad_config.silero_vad.max_speech_duration = 8.0
    vad_config.silero_vad.window_size = VAD_WINDOW
    vad_config.sample_rate = SAMPLE_RATE
    vad = sherpa_onnx.VoiceActivityDetector(vad_config, buffer_size_in_seconds=30)

kws = None
kws_encoder = os.path.join(kws_model_dir, "encoder.int8.onnx")
kws_decoder = os.path.join(kws_model_dir, "decoder.onnx")
kws_joiner = os.path.join(kws_model_dir, "joiner.int8.onnx")
kws_tokens = os.path.join(kws_model_dir, "tokens.txt")
if (
    "--kws" in sys.argv
    and all(os.path.exists(p) for p in [kws_encoder, kws_decoder, kws_joiner, kws_tokens])
    and os.path.exists(kws_keywords_file)
):
    kws = sherpa_onnx.KeywordSpotter(
        tokens=kws_tokens,
        encoder=kws_encoder,
        decoder=kws_decoder,
        joiner=kws_joiner,
        keywords_file=kws_keywords_file,
        num_threads=1,
        provider="cpu",
    )

stream_mode = "--stream" in sys.argv
print(
    json.dumps(
        {
            "ok": True,
            "ready": True,
            "vad": vad is not None,
            "kws": kws is not None,
            "stream": stream_mode,
        }
    ),
    flush=True,
)


def normalize_float(samples: np.ndarray) -> np.ndarray:
    peak = float(np.max(np.abs(samples)))
    if 0.005 < peak < 0.45:
        gain = min(0.55 / peak, 8.0)
        return np.clip(samples * gain, -1.0, 1.0)
    return samples


def decode_samples(samples: np.ndarray) -> str:
    norm = normalize_float(samples)
    stream = recognizer.create_stream()
    stream.accept_waveform(SAMPLE_RATE, norm)
    recognizer.decode_stream(stream)
    return stream.result.text.strip()


def extract_speech(samples: np.ndarray) -> np.ndarray | None:
    if vad is None:
        return samples
    vad.reset()
    n = len(samples)
    for start in range(0, n, VAD_WINDOW):
        chunk = samples[start : start + VAD_WINDOW]
        if len(chunk) < VAD_WINDOW:
            chunk = np.pad(chunk, (0, VAD_WINDOW - len(chunk)))
        vad.accept_waveform(chunk)
    vad.flush()

    segments = []
    while not vad.empty():
        seg = vad.front
        segments.append(np.asarray(seg.samples, dtype=np.float32))
        vad.pop()

    if not segments:
        return None
    return np.concatenate(segments)


def run_kws_stream() -> None:
    """Two-stage streaming mode: Zipformer KWS wakes up GigaAM v2 for the command."""
    chunk_bytes = VAD_WINDOW * 2
    stdin_buf = sys.stdin.buffer
    kws_stream = kws.create_stream()
    capturing_cmd = False
    active_wake = ""
    cmd_buf: list[np.ndarray] = []
    cmd_chunks = 0
    cmd_silence_chunks = 0
    cmd_speech_seen = False
    max_cmd_chunks = int(6.0 * SAMPLE_RATE / VAD_WINDOW)
    max_wait_chunks = int(2.5 * SAMPLE_RATE / VAD_WINDOW)
    end_silence_chunks = int(0.65 * SAMPLE_RATE / VAD_WINDOW)

    while True:
        raw = stdin_buf.read(chunk_bytes)
        if not raw:
            break
        if len(raw) < chunk_bytes:
            raw = raw + b"\x00" * (chunk_bytes - len(raw))
        samples = np.frombuffer(raw, dtype=np.int16).astype(np.float32) / 32768.0

        if not capturing_cmd:
            # AGC already boosts quiet speech in kamishd; avoid hard-clipping with *3.0
            kws_samples = np.clip(samples * 1.5, -1.0, 1.0)
            kws_stream.accept_waveform(SAMPLE_RATE, kws_samples)
            while kws.is_ready(kws_stream):
                kws.decode_stream(kws_stream)
            keyword = kws.get_result(kws_stream).strip()
            if keyword:
                active_wake = keyword.lower()
                peak = float(np.max(np.abs(samples)))
                print(
                    json.dumps(
                        {
                            "ok": True,
                            "event": "wakeword",
                            "word": active_wake,
                            "peak": round(peak, 3),
                        },
                        ensure_ascii=False,
                    ),
                    flush=True,
                )
                kws_stream = kws.create_stream()
                vad.reset()
                capturing_cmd = True
                cmd_buf = []
                cmd_chunks = 0
                cmd_silence_chunks = 0
                cmd_speech_seen = False
        else:
            cmd_buf.append(samples)
            cmd_chunks += 1
            vad.accept_waveform(np.clip(samples * 2.5, -1.0, 1.0))
            if vad.is_speech_detected():
                cmd_speech_seen = True
                cmd_silence_chunks = 0
            elif cmd_speech_seen:
                cmd_silence_chunks += 1

            done = (
                cmd_chunks >= max_cmd_chunks
                or (cmd_speech_seen and cmd_silence_chunks >= end_silence_chunks)
                or (not cmd_speech_seen and cmd_chunks >= max_wait_chunks)
            )
            if done:
                all_samples = np.concatenate(cmd_buf) if cmd_buf else np.array([], dtype=np.float32)
                duration_ms = int(len(all_samples) * 1000 / SAMPLE_RATE)
                cmd_text = decode_samples(all_samples) if (cmd_speech_seen and len(all_samples) >= 3200) else ""
                full_text = f"{active_wake} {cmd_text}".strip()
                print(
                    json.dumps({"ok": True, "text": full_text, "duration_ms": duration_ms}, ensure_ascii=False),
                    flush=True,
                )
                kws_stream = kws.create_stream()
                vad.reset()
                capturing_cmd = False
                cmd_buf = []


def run_vad_stream() -> None:
    """Fallback streaming mode when KWS model is absent."""
    chunk_bytes = VAD_WINDOW * 2
    stdin_buf = sys.stdin.buffer
    active_chunks = 0
    max_active_chunks = int(8.5 * SAMPLE_RATE / VAD_WINDOW)
    while True:
        raw = stdin_buf.read(chunk_bytes)
        if not raw:
            break
        if len(raw) < chunk_bytes:
            raw = raw + b"\x00" * (chunk_bytes - len(raw))
        samples = np.frombuffer(raw, dtype=np.int16).astype(np.float32) / 32768.0
        vad.accept_waveform(np.clip(samples * 2.5, -1.0, 1.0))
        if vad.is_speech_detected():
            active_chunks += 1
            if active_chunks >= max_active_chunks:
                vad.flush()
                active_chunks = 0
        else:
            active_chunks = 0
        while not vad.empty():
            active_chunks = 0
            seg = vad.front
            seg_samples = np.asarray(seg.samples, dtype=np.float32)
            vad.pop()
            duration_ms = int(len(seg_samples) * 1000 / SAMPLE_RATE)
            if len(seg_samples) < 1600:
                continue
            text = decode_samples(seg_samples)
            print(
                json.dumps({"ok": True, "text": text, "duration_ms": duration_ms}, ensure_ascii=False),
                flush=True,
            )


use_kws = "--kws" in sys.argv
if stream_mode:
    if vad is None:
        print(json.dumps({"ok": False, "error": "silero_vad.onnx required for stream mode"}), flush=True)
        sys.exit(1)
    if use_kws and kws is not None:
        run_kws_stream()
    else:
        run_vad_stream()
else:
    for raw_line in sys.stdin:
        line = raw_line.strip()
        if not line:
            continue
        try:
            req = json.loads(line)
            pcm_path = req["pcm_path"]
            with open(pcm_path, "rb") as f:
                raw = f.read()
            if len(raw) < 2:
                print(json.dumps({"ok": True, "text": ""}, ensure_ascii=False), flush=True)
                continue

            samples = np.frombuffer(raw, dtype=np.int16).astype(np.float32) / 32768.0
            speech = extract_speech(samples)
            if speech is None or len(speech) < 1600:
                print(json.dumps({"ok": True, "text": ""}, ensure_ascii=False), flush=True)
                continue

            text = decode_samples(speech)
            print(json.dumps({"ok": True, "text": text}, ensure_ascii=False), flush=True)
        except Exception as exc:
            print(json.dumps({"ok": False, "error": str(exc)}, ensure_ascii=False), flush=True)
