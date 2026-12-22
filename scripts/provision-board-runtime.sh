#!/usr/bin/env bash
set -euo pipefail

mkdir -p /opt/kamish/lavalink /opt/kamish/models /opt/kamish/venv

# 1. Lavalink v4.0.8
if [ ! -f /opt/kamish/lavalink/Lavalink.jar ]; then
  echo "[1/4] Downloading Lavalink v4.0.8..."
  curl -fSL --retry 3 \
    "https://github.com/lavalink-devs/Lavalink/releases/download/4.0.8/Lavalink.jar" \
    -o /opt/kamish/lavalink/Lavalink.jar
fi

# 2. Python venv inheriting system PyTorch/ONNX + Vosk
if [ ! -x /opt/kamish/venv/bin/python3 ]; then
  echo "[2/4] Creating Python venv with system-site-packages..."
  python3 -m venv --system-site-packages /opt/kamish/venv
fi
if ! /opt/kamish/venv/bin/python3 -c "import vosk" 2>/dev/null; then
  echo "[2/4] Installing vosk into venv..."
  /opt/kamish/venv/bin/pip install --no-cache-dir vosk
fi

# 3. Vosk Russian model
if [ ! -d /opt/kamish/models/vosk-model-small-ru-0.22 ]; then
  echo "[3/4] Downloading vosk-model-small-ru-0.22..."
  curl -fSL --retry 3 --retry-all-errors \
    "https://alphacephei.com/vosk/models/vosk-model-small-ru-0.22.zip" \
    -o /tmp/vosk-ru.zip
  unzip -q /tmp/vosk-ru.zip -d /opt/kamish/models
  rm -f /tmp/vosk-ru.zip
fi

# 4. Silero v5 RU TTS model
if [ ! -f /opt/kamish/models/v5_ru.pt ]; then
  echo "[4/4] Downloading Silero v5 RU model..."
  curl -fSL --retry 3 \
    "https://models.silero.ai/models/tts/ru/v5_ru.pt" \
    -o /opt/kamish/models/v5_ru.pt
fi

echo "Restarting services..."
systemctl restart kamish-lavalink kamishd
echo "PROVISION_DONE"
