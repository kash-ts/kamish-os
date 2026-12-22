#!/usr/bin/env python3
import json
import os
import sys
from vosk import KaldiRecognizer, Model, SetLogLevel

SetLogLevel(-1)

model_dir = os.environ.get("KAMISH_VOSK_MODEL", "/opt/kamish/models/vosk-model-small-ru-0.22")
model = Model(model_dir)

print(json.dumps({"ok": True, "ready": True}), flush=True)

for raw_line in sys.stdin:
    line = raw_line.strip()
    if not line:
        continue
    try:
        req = json.loads(line)
        pcm_path = req["pcm_path"]
        rec = KaldiRecognizer(model, 16000)
        with open(pcm_path, "rb") as f:
            while True:
                chunk = f.read(4000)
                if not chunk:
                    break
                rec.AcceptWaveform(chunk)
        res = json.loads(rec.FinalResult())
        text = res.get("text", "").strip()
        print(json.dumps({"ok": True, "text": text}, ensure_ascii=False), flush=True)
    except Exception as exc:
        print(json.dumps({"ok": False, "error": str(exc)}, ensure_ascii=False), flush=True)
