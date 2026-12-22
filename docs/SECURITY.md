# Security Policy and Threat Model: Kamish OS

This document defines the security architecture, threat model, vulnerability reporting protocol, and strict behavioral guardrails for **Kamish OS** («Камыш») — an offline-first voice device running on ARM64 hardware (Orange Pi 4 Pro / Allwinner A733) with Seeed ReSpeaker XVF3800 microphone array and GT-112 acoustic system under Armbian/Debian ARM64 (`kamishd`).

---

## 1. Scope & Security Philosophy

Kamish OS is designed under an **Offline-First, Zero-Trust Voice** paradigm:
1. **Local Privacy by Default**: Voice capturing, VAD, speech-to-text (Sherpa-ONNX GigaAM v2, Vosk), and text-to-speech (Silero RU) execute 100% locally on the device. User voice streams and ambient audio NEVER leave the hardware.
2. **AI Sandboxing & Zero-Privilege Execution**: External LLM providers (OpenAI-compatible API, GigaChat) are treated as untrusted input and have **no direct access** to the shell, filesystem, system services, or private keys. All device and smart-home modifications pass through a strictly typed, schema-validated **Tool Registry (22 tools)**.
3. **Modular Monolith Isolation (`kamishd`)**:
   - Single daemon `crates/kamishd` serving Axum REST/WebSocket (`/api/*`, `/api/events`) and SPA (`frontend/dist`) on `:8080`, backed by SQLite WAL (`/var/lib/kamish/kamish.db`).
   - Authentication middleware protects all closed routes with Argon2id + `sessions` table (`kamish_session` `HttpOnly` cookie or `Authorization: Bearer <token>`).
4. **Physical & Acoustic Protection**: Hard safety ceilings enforced in audio/system layers to prevent transducer burnout, amplifier clipping, and SoC thermal runaway.

---

## 2. Threat Model & Trust Boundaries

```text
                      +-----------------------------------------------+
                      |       External / Cloud AI (Optional)          |
                      |     (OpenAI-compatible API / GigaChat)        |
                      +----------------------^------------------------+
                                             | HTTPS JSON (Tool Registry)
                                             v
+------------------+    HTTP / WS     +--------------+   ALSA / I2C / LAN   +-------------------+
| Web Browser / UI | ---------------> |   kamishd    | -------------------> | Hardware / Audio  |
|  (React 19 SPA)  | <--------------- | (Axum :8080) | <------------------- | Tuya Local / LAN  |
+------------------+  Cookie/Bearer   +--------------+                      +-------------------+
                                             |
                                             v
                                 SQLite kamish.db (WAL)
                           (users, sessions, kv_state, smarthome_*)
```

### Trust Boundary Definitions

| Boundary | Components Involved | Protection Mechanisms | Threat Mitigations |
|---|---|---|---|
| **Boundary 1: Network -> Web API** | Client Browser <-> `kamishd` (`web/mod.rs`) | Argon2id auth, `auth_middleware`, mandatory default password rotation, Serde schema validation | Prevents unauthorized device takeover, brute-force attacks, session hijacking |
| **Boundary 2: AI Model -> System Core** | LLM (OpenAI / GigaChat) <-> `ai/mod.rs` | Strictly typed **Tool Registry (22 tools)**, Serde parameter validation, no shell access, error-preserving `ToolCallRecord` | Prevents prompt injection from executing arbitrary commands, reading host files, or exfiltrating data |
| **Boundary 3: Audio Capture -> Speech Engines** | XVF3800 / `arecord` <-> `speech/mod.rs` + Python workers | Local-only PCM stream, local models in `/opt/kamish/models`, zero cloud STT/TTS telemetry | Eliminates cloud wiretapping, rogue recording, and unauthorized audio exfiltration |
| **Boundary 4: Audio Output -> Physical Speaker** | `audio/mod.rs` <-> GT-112 Amplifier | Programmatic **Safe Volume Ceiling = 85%**, thermal throttling monitoring (>= 80 °C) | Prevents amplifier saturation/clipping, speaker coil burnout, and acoustic damage |
| **Boundary 5: Local LAN -> Smart Home** | `smarthome/` <-> Tuya Gateways | Local AES/HMAC session keys (`local_key`) masked in API/UI and never logged | Protects smart-home credentials and prevents unauthorized device control |

---

## 3. Mandatory Invariants (Rules for AI Agents and Developers)

> **CRITICAL — ATTENTION AI AGENTS & CONTRIBUTORS:** The rules below are non-negotiable architectural invariants.
> Any automated tool, AI coding assistant, or developer PR that violates these constraints MUST BE REJECTED.

### NEVER (Categorically Forbidden Actions)

1. **NO Cloud STT or TTS Services**:
   - **Never** add cloud-based Speech-to-Text (e.g., OpenAI Whisper Cloud API, Google Cloud Speech) or Cloud TTS services. All transcription and voice synthesis MUST remain 100% on-device (Sherpa-ONNX GigaAM v2, Vosk, Silero RU, internal WAV synthesizer).
2. **NO Direct Shell or Arbitrary Execution for AI**:
   - **Never** grant the LLM orchestrator or Tool Registry direct access to `/bin/sh`, `/bin/bash`, or arbitrary `std::process::Command` execution.
   - All actions must be discrete, schema-typed tools registered in `ai/mod.rs` (`execute_tool`).
3. **NO Secrets Leakage in Logs or API Responses**:
   - **Never** log, serialize, or transmit Wi-Fi passwords (WPA-PSK), AI API keys (OpenAI / GigaChat), Tuya `local_key` / IoT Cloud secrets, VLESS / Reality private keys, session tokens, or password hashes into `tracing` logs, stdout/stderr, or REST API payloads.
   - Always mask sensitive credentials (e.g., `key_configured: true`, `has_token: true`).
4. **NO Bypassing Authentication or Default Password Enforcement**:
   - **Never** disable `auth_middleware` in production or remove the `must_change_password` check.
   - The default account (`admin`) MUST remain restricted with HTTP 403 `PASSWORD_CHANGE_REQUIRED` until the master password is changed via `POST /api/auth/change-password`.
5. **NO Raising Volume Beyond Safe Ceiling (85%)**:
   - **Never** alter or bypass `SAFE_VOLUME_CEILING = 85` in `crates/kamishd/src/audio/mod.rs`.
   - Hardware amplifier GT-112 suffers severe square-wave clipping and coil damage if driven above 85% on 5V 3A supply rail.
6. **NO Raw SQL Concatenation**:
   - **Never** construct SQL queries using string formatting or interpolation. Always use SQLx parameterized queries (`.bind()`).
7. **NO Degrading or Skipping Security Tests**:
   - **Never** disable (`#[ignore]`), comment out, or weaken assertion logic in tests (`crates/kamishd/src/lib.rs`).

---

### ALWAYS (Mandatory Requirements)

1. **Enforce Offline-First Resilience**:
   - Ensure alarms, reminders, local audio playback, local Russian command parsing, Tuya Local smart-home control, system diagnostics, and volume controls remain 100% functional even when internet access or VPN is completely unavailable.
2. **Validate All Serialized Input**:
   - Every HTTP payload must be strictly deserialized into Rust structs with Serde, enforcing bounds on strings, arrays, and numeric values.
3. **Transparent Tool Error Reporting**:
   - If a tool fails (`ToolCallRecord.success = false`), return the concrete error message to the AI model and caller. Never synthesize a false success response.
4. **Cooperative Cancellation for Background Tasks**:
   - Every `tokio::spawn` worker must support `CancellationToken` for clean shutdown without resource leaks.

---

## 4. Subsystem Security Specifications

### 4.1 Authentication & Session Management (`crates/kamishd/src/auth.rs`)
* **Hashing Algorithm**: **Argon2id** (`argon2` crate) with random salt per hash.
* **Session Storage**: Ephemeral session tokens (UUID v4) stored in SQLite (`sessions` table) with TTL 7 days and revocation on logout (`POST /api/auth/logout`) and password change.
* **Cookie Security**: `Set-Cookie: kamish_session=<token>; HttpOnly; SameSite=Lax; Path=/; Max-Age=604800` (or `Authorization: Bearer <token>`).
* **First-Boot Blocking Policy**:
  - When `users.must_change_password = 1`, `auth_middleware` intercepts closed routes and returns **HTTP 403 Forbidden** with `PASSWORD_CHANGE_REQUIRED` until the password is changed.

### 4.2 AI Tool Sandboxing & Prompt Injection Defense (`crates/kamishd/src/ai/mod.rs`)
* **Strict Tool Registry (22 tools)**:
  - Speaker: `create_alarm`, `delete_alarm`, `list_alarms`, `snooze_alarm`, `create_reminder`, `list_reminders`, `set_volume` (clamped to 0..85), `play_music`, `pause_music`, `resume_music`, `stop_music`, `search_music`, `get_current_track`, `get_device_status`
  - Smart Home: `list_smart_devices`, `get_smart_device_state`, `set_smart_device_power` (alias `control_smart_device`), `set_room_power`, `set_smart_device_brightness`, `set_smart_device_color`, `list_smart_scenes`, `activate_smart_scene`
* **Prompt Injection Resilience**: Even if malicious text is fed into the AI conversation (via voice or chat), the AI has no capability to execute shell commands, delete databases, or modify system files.

### 4.3 Network, VPN & Smart Home (`network/mod.rs`, `vpn/mod.rs`, `smarthome/`)
* **Setup Access Point (`Kamish-Setup`)**: Initial headless onboarding via NetworkManager (`nmcli`).
* **VLESS / Reality Tunneling (`sing-box`)**: Runs local SOCKS5 (`127.0.0.1:10808`) and HTTP (`127.0.0.1:10809`) proxy; private keys are stored in `kv_state` / runtime config and never exposed in `GET /api/vpn/status`.
* **Tuya Local & Cloud Sync**: `local_key` and Tuya IoT Cloud credentials are masked in all API responses (`key_configured: true`).

### 4.4 Hardware & Acoustic Protection (`audio/mod.rs`, `system/mod.rs`)
* **Volume Limiter**: Software ceiling `85%`; values > 85 are clamped to `85`.
* **Thermal Supervision**: Sysfs thermal monitor (`/sys/class/thermal/thermal_zone*/temp`): Warning >= 70 °C, Throttling >= 80 °C (`throttled: true`).

---

## 5. Security Verification & Auditing Checklist

```bash
# 1. Type safety and tests
cargo check --workspace --all-targets
cargo test --workspace
cargo fmt --all -- --check

# 2. SPA static bundle build integrity
cd frontend && npm run build
```

---

## 6. Reporting a Vulnerability

1. **Do NOT open a public GitHub issue** for undisclosed security vulnerabilities.
2. Send a detailed report to `security@kamish-os.org` (or directly via repository security advisories) with reproduction steps and impact assessment.
