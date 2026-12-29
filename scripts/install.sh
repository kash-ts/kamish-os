#!/usr/bin/env bash
# Clean installer for Kamish OS binaries on Armbian Debian LTS (ARM64).
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/kash-ts/kamish-os/main/scripts/install.sh | sudo bash
# Or with a local release tarball:
#   sudo bash scripts/install.sh --from-tar /path/to/kamish-armbian-arm64-<version>.tar.gz
set -euo pipefail

REPO="${KAMISH_REPO:-kash-ts/kamish-os}"
INSTALL_DIR="/opt/kamish"
STATE_DIR="/var/lib/kamish"
ETC_DIR="/etc/kamish"
TAR_PATH=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --from-tar)
      TAR_PATH="${2:-}"
      shift 2
      ;;
    --repo)
      REPO="${2:-}"
      shift 2
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
done

if [[ "$(id -u)" -ne 0 ]]; then
  echo "ERROR: run this installer with sudo/root." >&2
  exit 1
fi

ARCH="$(uname -m)"
if [[ "${ARCH}" != "aarch64" ]]; then
  echo "WARNING: expected aarch64 (ARM64), detected ${ARCH}." >&2
fi

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "${TMP_DIR}"' EXIT

if [[ -n "${TAR_PATH}" ]]; then
  echo "[1/4] Using local bundle: ${TAR_PATH}"
  BUNDLE="${TAR_PATH}"
else
  echo "[1/4] Fetching latest release metadata from github.com/${REPO}..."
  META_JSON="$(curl -fsSL -H "Accept: application/vnd.github+json" "https://api.github.com/repos/${REPO}/releases/latest")"
  BUNDLE_URL="$(printf '%s' "${META_JSON}" | python3 -c 'import json,sys; d=json.load(sys.stdin); print(next((a["browser_download_url"] for a in d.get("assets",[]) if "arm64" in a["name"] and a["name"].endswith(".tar.gz")), ""))')"
  SHA_URL="$(printf '%s' "${META_JSON}" | python3 -c 'import json,sys; d=json.load(sys.stdin); print(next((a["browser_download_url"] for a in d.get("assets",[]) if "arm64" in a["name"] and a["name"].endswith(".tar.gz.sha256")), ""))')"
  if [[ -z "${BUNDLE_URL}" || -z "${SHA_URL}" ]]; then
    echo "ERROR: arm64 bundle or .sha256 missing in latest GitHub release." >&2
    exit 1
  fi
  BUNDLE="${TMP_DIR}/kamish-bundle.tar.gz"
  SHA_FILE="${TMP_DIR}/kamish-bundle.tar.gz.sha256"
  echo "[1/4] Downloading binary bundle and checksum..."
  curl -fsSL "${BUNDLE_URL}" -o "${BUNDLE}"
  curl -fsSL "${SHA_URL}" -o "${SHA_FILE}"
  EXPECTED_SHA="$(awk '{print $1}' "${SHA_FILE}")"
  ACTUAL_SHA="$(sha256sum "${BUNDLE}" | awk '{print $1}')"
  if [[ "${EXPECTED_SHA}" != "${ACTUAL_SHA}" ]]; then
    echo "ERROR: SHA-256 mismatch! Expected ${EXPECTED_SHA}, got ${ACTUAL_SHA}." >&2
    exit 1
  fi
  echo "[1/4] SHA-256 verified OK."
fi

echo "[2/4] Extracting binaries to ${INSTALL_DIR}..."
tar -xzf "${BUNDLE}" -C "${TMP_DIR}"
mkdir -p "${INSTALL_DIR}/bin" "${INSTALL_DIR}/dist" "${INSTALL_DIR}/workers" "${INSTALL_DIR}/sounds" "${STATE_DIR}/plugins" "${ETC_DIR}"

if [[ -f "${INSTALL_DIR}/bin/kamishd" ]]; then
  cp -f "${INSTALL_DIR}/bin/kamishd" "${INSTALL_DIR}/bin/kamishd.bak"
fi
install -m 0755 "${TMP_DIR}/kamish/bin/kamishd" "${INSTALL_DIR}/bin/kamishd"
rm -rf "${INSTALL_DIR}/dist"
cp -r "${TMP_DIR}/kamish/frontend/dist" "${INSTALL_DIR}/dist"
if [[ -d "${TMP_DIR}/kamish/deploy/workers" ]]; then
  cp -r "${TMP_DIR}/kamish/deploy/workers/." "${INSTALL_DIR}/workers/"
fi
if [[ -d "${TMP_DIR}/kamish/deploy/sounds" ]]; then
  cp -r "${TMP_DIR}/kamish/deploy/sounds/." "${INSTALL_DIR}/sounds/"
fi
if [[ -d "${TMP_DIR}/kamish/deploy/systemd" ]]; then
  cp -f "${TMP_DIR}/kamish/deploy/systemd/"*.service /etc/systemd/system/
fi

echo "[3/4] Running runtime provisioning..."
if [[ -f "${TMP_DIR}/kamish/scripts/provision-board-runtime.sh" ]]; then
  cp -f "${TMP_DIR}/kamish/scripts/provision-board-runtime.sh" "${INSTALL_DIR}/provision-board-runtime.sh"
  chmod +x "${INSTALL_DIR}/provision-board-runtime.sh"
  bash "${INSTALL_DIR}/provision-board-runtime.sh"
fi

echo "[4/4] Enabling and starting kamishd..."
systemctl daemon-reload
systemctl enable kamishd
systemctl restart kamishd
echo "KAMISH_INSTALL_DONE"
echo "Open http://$(hostname).local or http://$(hostname -I | awk '{print $1}')"
