#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"

mkdir -p /opt/kamish/lavalink/logs /opt/kamish/models /opt/kamish/venv /etc/kamish

# 0. Java runtime for Lavalink
if [ ! -x /usr/bin/java ] && ! command -v java >/dev/null 2>&1; then
  echo "[0/4] Installing default-jre-headless for Lavalink..."
  if command -v apt-get >/dev/null 2>&1; then
    apt-get update -qq
    DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends default-jre-headless
  else
    echo "ERROR: java not found and apt-get is unavailable." >&2
    exit 1
  fi
fi

# 1. Lavalink v4 & config
LAVALINK_VERSION="${LAVALINK_VERSION:-4.2.1}"
if [ ! -f /opt/kamish/lavalink/Lavalink.jar ]; then
  echo "[1/4] Downloading Lavalink v${LAVALINK_VERSION}..."
  curl -fSL --retry 3 \
    "https://github.com/lavalink-devs/Lavalink/releases/download/${LAVALINK_VERSION}/Lavalink.jar" \
    -o /opt/kamish/lavalink/Lavalink.jar
fi

if [ ! -f /opt/kamish/lavalink/application.yml ] && [ -f "${REPO_ROOT}/deploy/lavalink/application.yml" ]; then
  echo "[1/4] Installing Lavalink application.yml..."
  cp "${REPO_ROOT}/deploy/lavalink/application.yml" /opt/kamish/lavalink/application.yml
fi

if [ ! -f /etc/kamish/lavalink.env ] && [ -f "${REPO_ROOT}/deploy/lavalink/lavalink.env.example" ]; then
  echo "[1/4] Creating /etc/kamish/lavalink.env template (mode 600)..."
  cp "${REPO_ROOT}/deploy/lavalink/lavalink.env.example" /etc/kamish/lavalink.env
  chmod 600 /etc/kamish/lavalink.env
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
