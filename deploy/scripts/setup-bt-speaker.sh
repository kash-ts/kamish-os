#!/usr/bin/env bash
# ==============================================================================
# Kamish Bluetooth Speaker Setup (A2DP Sink + AVRCP Target, NO HFP/HSP)
#
# Configures the board so phones recognize Kamish as a Bluetooth loudspeaker:
#   - Audio streams from phone -> board ALSA output (A2DP Sink, UUID 0x110b)
#   - Volume control works from phone (AVRCP Target, UUID 0x110c)
#   - HFP/HSP headset profiles are disabled so the phone keeps its own mic
#
# Usage (run as root on Armbian/Debian ARM64):
#   sudo ./deploy/scripts/setup-bt-speaker.sh
# ==============================================================================

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
BT_CONF_SRC="${REPO_ROOT}/deploy/bluetooth/main.conf"
SYSTEMD_DIR="/etc/systemd/system"

if [[ "$(id -u)" -ne 0 ]]; then
    echo "ERROR: Run as root (sudo $0)" >&2
    exit 1
fi

if [[ ! -f "${BT_CONF_SRC}" ]]; then
    echo "ERROR: Missing ${BT_CONF_SRC}" >&2
    exit 1
fi

echo "=== [1/4] Configuring /etc/bluetooth/main.conf (Class 0x200414 Loudspeaker) ==="
mkdir -p /etc/bluetooth
if [[ -f /etc/bluetooth/main.conf && ! -f /etc/bluetooth/main.conf.kamish.bak ]]; then
    cp -a /etc/bluetooth/main.conf /etc/bluetooth/main.conf.kamish.bak
    echo "Backed up original config to /etc/bluetooth/main.conf.kamish.bak"
fi
install -m 0644 -o root -g root "${BT_CONF_SRC}" /etc/bluetooth/main.conf

echo "=== [2/4] Detecting Bluetooth audio backend ==="
PIPEWIRE_ACTIVE=0
if pgrep -x pipewire >/dev/null 2>&1 || pgrep -x wireplumber >/dev/null 2>&1; then
    PIPEWIRE_ACTIVE=1
fi

if [[ "${PIPEWIRE_ACTIVE}" -eq 1 ]]; then
    echo "Detected running PipeWire/WirePlumber."
    echo "Installing WirePlumber rule to expose A2DP Sink only (disable HFP/HSP)..."
    WP_DIR="/etc/wireplumber/wireplumber.conf.d"
    mkdir -p "${WP_DIR}"
    cat > "${WP_DIR}/50-kamish-a2dp-only.conf" <<'EOF'
wireplumber.settings = {
  bluetooth.autoswitch-to-headset-profile = false
}

monitor.bluez.properties = {
  bluez5.roles = [ a2dp_sink ]
  bluez5.hfphsp-backend = none
  bluez5.enable-sbc-xq = true
  bluez5.enable-msbc = false
  bluez5.enable-hw-volume = true
}
EOF
    echo "NOTE: Restart user PipeWire/WirePlumber session after reboot or via:"
    echo "  systemctl --user restart pipewire wireplumber"
else
    echo "Using BlueALSA backend (A2DP Sink only, no HFP/HSP)."
    BLUEALSAD_BIN="$(command -v bluealsad || command -v bluealsa || true)"
    if [[ -z "${BLUEALSAD_BIN}" ]]; then
        if command -v apt-get >/dev/null 2>&1; then
            echo "Installing bluez and bluez-alsa-utils..."
            apt-get update
            apt-get install -y bluez bluez-alsa-utils
            BLUEALSAD_BIN="$(command -v bluealsad || command -v bluealsa || true)"
        else
            echo "ERROR: bluealsad/bluealsa not found and apt-get is unavailable." >&2
            exit 1
        fi
    fi

    if [[ -z "${BLUEALSAD_BIN}" ]]; then
        echo "ERROR: bluealsad/bluealsa binary not found after install." >&2
        exit 1
    fi

    # Disable distro bluealsa.service to avoid D-Bus name conflict with kamish-bluealsa.service
    if systemctl list-unit-files bluealsa.service >/dev/null 2>&1; then
        systemctl disable --now bluealsa.service 2>/dev/null || true
        systemctl mask bluealsa.service 2>/dev/null || true
    fi

    install -m 0644 -o root -g root "${REPO_ROOT}/deploy/systemd/kamish-bluealsa.service" "${SYSTEMD_DIR}/kamish-bluealsa.service"
    install -m 0644 -o root -g root "${REPO_ROOT}/deploy/systemd/kamish-bluealsa-aplay.service" "${SYSTEMD_DIR}/kamish-bluealsa-aplay.service"

    # Adapt ExecStart to distro binary path (bluealsad vs legacy bluealsa)
    sed -i "s|^ExecStart=/usr/bin/bluealsad |ExecStart=${BLUEALSAD_BIN} |" "${SYSTEMD_DIR}/kamish-bluealsa.service"

    BLUEALSA_APLAY_BIN="$(command -v bluealsa-aplay || true)"
    if [[ -n "${BLUEALSA_APLAY_BIN}" ]]; then
        sed -i "s|^ExecStart=/usr/bin/bluealsa-aplay |ExecStart=${BLUEALSA_APLAY_BIN} |" "${SYSTEMD_DIR}/kamish-bluealsa-aplay.service"
    fi

    systemctl daemon-reload
    systemctl enable kamish-bluealsa.service kamish-bluealsa-aplay.service
fi

echo "=== [3/4] Restarting Bluetooth and audio bridge services ==="
systemctl restart bluetooth
if [[ "${PIPEWIRE_ACTIVE}" -eq 0 ]]; then
    systemctl restart kamish-bluealsa.service
    systemctl restart kamish-bluealsa-aplay.service
fi

bluetoothctl power on || true
bluetoothctl pairable on || true
bluetoothctl discoverable on || true

echo "=== [4/4] Verification (bluetoothctl show) ==="
BT_SHOW="$(bluetoothctl show 2>/dev/null || true)"
echo "${BT_SHOW}" | grep -E "Name:|Class:|Powered:|Discoverable:|Pairable:|Audio Sink|A/V Remote Control|Handsfree|Headset" || true

echo ""
echo "Done. Expected UUIDs: 'Audio Sink' (0000110b) and 'A/V Remote Control Target' (0000110c)."
echo "Expected absent: 'Handsfree' (0000111e) and 'Headset' (00001108)."
echo "If the phone was paired previously, tap 'Forget' on the phone and pair again so it refreshes SDP profiles."
