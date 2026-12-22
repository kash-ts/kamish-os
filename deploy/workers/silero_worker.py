#!/usr/bin/env python3
import inspect
import json
import os
import sys
import uuid
import wave
import numpy as np
import torch

torch.set_num_threads(int(os.environ.get("KAMISH_TTS_THREADS", "4")))
# PyTorch 2.9 JIT profiling executor miscompiles Silero after the first call
# ("Kernel size can't be greater than actual input size"); disable graph optimization.
torch._C._set_graph_executor_optimize(False)

model_path = os.environ.get("KAMISH_SILERO_MODEL", "/opt/kamish/models/v5_ru.pt")
if not os.path.exists(model_path):
    model_path = "/opt/kamish/models/v4_ru.pt"

importer = torch.package.PackageImporter(model_path)
model = importer.load_pickle("tts_models", "model")
model.to(torch.device("cpu"))

SAMPLE_RATE = 48000
VALID_SPEAKERS = {"xenia", "baya", "kseniya", "aidar", "eugene"}
APPLY_PARAMS = set(inspect.signature(model.apply_tts).parameters.keys())
IS_V5 = "put_stress_homo" in APPLY_PARAMS

# Silent cold-start warmup so the first real TTS request has no PyTorch compilation lag.
try:
    warm_kwargs = {
        "text": "тест",
        "speaker": "baya",
        "sample_rate": SAMPLE_RATE,
        "put_accent": True,
        "put_yo": True,
    }
    if IS_V5:
        warm_kwargs["put_stress_homo"] = True
        warm_kwargs["put_yo_homo"] = True
        if "stress_single_vowel" in APPLY_PARAMS:
            warm_kwargs["stress_single_vowel"] = True
    _ = model.apply_tts(**warm_kwargs)
except Exception:
    pass

print(json.dumps({"ok": True, "ready": True, "model": os.path.basename(model_path), "v5": IS_V5}), flush=True)

for raw_line in sys.stdin:
    line = raw_line.strip()
    if not line:
        continue
    try:
        req = json.loads(line)
        text = str(req.get("text", "")).strip()
        speaker = str(req.get("speaker", "xenia"))
        if speaker not in VALID_SPEAKERS:
            speaker = "xenia"

        kwargs = {
            "text": text,
            "speaker": speaker,
            "sample_rate": SAMPLE_RATE,
            "put_accent": True,
            "put_yo": True,
        }
        if IS_V5:
            kwargs["put_stress_homo"] = True
            kwargs["put_yo_homo"] = True
            if "stress_single_vowel" in APPLY_PARAMS:
                kwargs["stress_single_vowel"] = True

        audio = model.apply_tts(**kwargs)
        pcm = (audio.numpy() * 32767.0).clip(-32768, 32767).astype(np.int16)
        wav_path = f"/tmp/kamish_tts_{uuid.uuid4().hex}.wav"
        with wave.open(wav_path, "wb") as wf:
            wf.setnchannels(1)
            wf.setsampwidth(2)
            wf.setframerate(SAMPLE_RATE)
            wf.writeframes(pcm.tobytes())

        print(json.dumps({"ok": True, "wav_path": wav_path}, ensure_ascii=False), flush=True)
    except Exception as exc:
        print(json.dumps({"ok": False, "error": str(exc)}, ensure_ascii=False), flush=True)
