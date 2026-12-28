# AGENTS.md — Kamish OS Agent Instructions

AI coding guidelines, architectural invariants, and verification protocols for agents in the **Kamish** repository.

> **Language Policy:** All user communication, clarifying questions, and final task reports MUST be written in **Russian**.

---

## 1. Mission & SSOT

- **Role:** Senior Embedded & Systems Rust Engineer / AI Pair Programmer.
- **Target:** Autonomous smart speaker: ARM64 (Orange Pi 4 Pro / Allwinner A733), Seeed ReSpeaker XVF3800 mic array / ALSA audio, GT-112 audio, Armbian/Debian ARM64 (kernel `6.6.98-vendor-sun60iw2`).
- **Single Source of Truth (SSOT):**
  - Workflow playbook (read first): [`docs/AGENT_PLAYBOOK.md`](docs/AGENT_PLAYBOOK.md)
  - Architecture & Specs: [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md), [`docs/SPECIFICATION.md`](docs/SPECIFICATION.md), [`docs/DECISIONS.md`](docs/DECISIONS.md)
  - Hardware, API & Security: [`docs/HARDWARE.md`](docs/HARDWARE.md), [`docs/API.md`](docs/API.md), [`docs/SECURITY.md`](docs/SECURITY.md)

---

## 2. Invariants

### NEVER
1. **Leak secrets:** Never log, hardcode, or expose VLESS keys, Wi-Fi PSK, AI API keys, Tuya `local_key` / IoT Cloud secrets, auth tokens, or cookies to API/UI. Mask all secrets.
2. **Hallucinate hardware:** Never fake missing physical hardware. On x86_64/Windows dev environments, report unavailability honestly via status flags and document limitations.
3. **Bypass Tool Registry:** The LLM orchestrator has NO direct shell/system access; use the **22 typed tools** exclusively (`create_alarm`, `delete_alarm`, `list_alarms`, `snooze_alarm`, `create_reminder`, `list_reminders`, `set_volume`, `play_music`, `pause_music`, `resume_music`, `stop_music`, `search_music`, `get_current_track`, `get_device_status`, `list_smart_devices`, `get_smart_device_state`, `set_smart_device_power`, `set_room_power`, `set_smart_device_brightness`, `set_smart_device_color`, `list_smart_scenes`, `activate_smart_scene`).
4. **Degrade tests:** Never disable, comment out, or `#[ignore]` failing tests. All tests must pass green.
5. **Add AI slop:** Keep UI strictly functional (`kill-ai-slop`: no violet gradients, no heading emoji, no superfluous fluff).
6. **Use cloud STT/TTS:** Speech recognition (Sherpa-ONNX GigaAM v2, Vosk) and synthesis (Silero RU, offline WAV tone generator) MUST run strictly local on-device. Never call cloud Whisper/TTS APIs. Cloud LLM providers (OpenAI-compatible API, GigaChat) and music streaming are optional cloud layers; their unavailability must not block local features.
7. **Unauthorized `git push`:** Never push without explicit user request.
8. **Release bundle safety:** If a CI release bundle build is active, require **double confirmation** before pushing or re-triggering.
9. **Pollute repo with dev scripts:** Never commit one-off flash/debug scripts, container tests, or hardcoded IPs/passwords. Store developer scratch tools strictly in `temp/` (gitignored).
10. **Leave debug artifacts in production code:** No `println!`/`eprintln!`, ad-hoc counters, or dummy fields in `crates/kamishd`. Use structured `tracing::{trace, debug, info, warn, error}!`. Mocks belong in `tests/` or `#[cfg(test)]`.
11. **Cite line numbers:** Never cite line numbers (`file.rs:120`) in code, comments, commits, or docs. Reference stable identifiers only (e.g. `AudioManager::set_volume` in `crates/kamishd/src/audio/mod.rs`).

### ALWAYS
1. **Offline-first:** Core features (alarms, reminders, local playback, local voice command parser, local Tuya smart home control, system status, web UI) must work without WAN or cloud AI.
2. **Acoustic safety:** Software volume ceiling is hard-capped at **85%** (`SAFE_VOLUME_CEILING`). Never bypass.
3. **Controlled resource footprint:** Keep `kamishd` lightweight with SQLite WAL mode and SQLx connection pooling; account for persistent Python speech workers and Lavalink JVM (`-Xmx256m`) in system memory budgets.
4. **Preserve code integrity:** Keep existing comments, docs, and conventions intact. Make focused, minimal edits.
5. **Release-only bundle packaging:** Automated Armbian release bundle packaging (`kamish-armbian-arm64-<version>.tar.gz`) runs ONLY on published releases (`release: published`) or manual dispatch, not on every push.
6. **File encoding (LF, no BOM):** Save all files (especially `.sh`, `.rs`, `.toml`, Make, systemd configs) as **UTF-8 without BOM** and **LF** line endings.
7. **Async task safety:** Every `tokio::spawn` background task MUST support cooperative cancellation (`tokio_util::sync::CancellationToken`). Never hold cyclic strong `Arc<T>` references in persistent workers (use `Weak<T>` where needed) to ensure graceful shutdown and prevent memory leaks.
8. **Backward-compatible state & schemas:** New fields in persistent structs (`kv_state`, config, DTOs) MUST have `#[serde(default)]` or `Option<T>`. Database migrations must bump `PRAGMA user_version` without data corruption.
9. **Commit hygiene:** Concise Conventional Commits (~50-70 chars). NO AI attribution trailers (`Co-Authored-By`, `Generated by AI`). Prefix `[ai]` or `chore(ai):` is strictly reserved for agent workflow/rules edits (`AGENTS.md`), forbidden in product code. Never create backup branches before rebase (rely on `git reflog`).
10. **Modular file size:** Avoid monolithic files (~400+ lines). When creating or substantially editing large modules or UI pages, split them logically into cohesive, single-responsibility submodules or components (e.g. `mod.rs` + focused submodules in Rust; separate components/helpers in `frontend/src/`).

---

## 3. Workflow & Verification Loop

```text
[1. Explore] --> [2. Implement] --> [3. Verify] --> [4. Report (Russian)]
  Read SSOT/code   Minimal diffs      cargo/npm tests  Structured summary
```

Run after every code modification:
```bash
cargo check --workspace --all-targets && \
cargo test --workspace && \
cargo fmt --all -- --check
# If frontend/ modified:
cd frontend && npm run build
```

---

## 4. Subsystem Atlas

| Subsystem | Path | Tech & Key Responsibility |
|---|---|---|
| **Daemon Core** | `crates/kamishd/src/` | Tokio, Tracing, `AppState`, `build_app` modular monolith |
| **HTTP/WS & Auth** | `crates/kamishd/src/{web,auth,events}.rs` | Axum REST `/api/*`, WS `/api/events`, Argon2id, `kamish_session` cookie |
| **Database** | `crates/kamishd/src/db.rs`, `database/schema.sql` | SQLite WAL, SQLx pool, unified schema (`PRAGMA user_version = 4`) |
| **Scheduler & Alerts** | `crates/kamishd/src/scheduler/mod.rs`, `audio/mod.rs` | Alarms (`chrono-tz`), reminders, math WAV tone synthesizer |
| **AI Orchestrator** | `crates/kamishd/src/ai/mod.rs` | Local Russian parser, OpenAI-compatible API, GigaChat, 22 typed tools |
| **Smart Home** | `crates/kamishd/src/smarthome/` | Tuya Local (v3.3/3.4/3.5), UDP discovery, Tuya Cloud sync, scenes |
| **Multimedia** | `crates/kamishd/src/music/mod.rs` | Lavalink v4 client (`kamish-lavalink.service`), Headless MPV IPC, radio |
| **Speech** | `crates/kamishd/src/speech/mod.rs`, `deploy/workers/` | `arecord`, RMS VAD, Sherpa-ONNX GigaAM v2, Vosk, Silero RU (`v5_ru.pt`) |
| **System & Net** | `crates/kamishd/src/{system,network,vpn}/mod.rs` | `nmcli` Wi-Fi & `Kamish-Setup` AP, BlueZ, `sing-box` VLESS Reality, logs, mDNS |
| **Hardware** | `crates/kamishd/src/system/mod.rs`, `audio/mod.rs` | Thermal sysfs (`>= 80 C` throttling), NPU, LED, power button, 85% volume cap |
| **SPA UI** | `frontend/src/` | React 19, TypeScript, Vite, Tailwind CSS, Axum `ServeDir` (`frontend/dist`) |
| **Deployment** | `deploy/`, `scripts/` | Armbian Debian LTS runtime provisioning (`provision-board-runtime.sh`), systemd units, CI release bundle |

---

## 5. Reporting Standard

Every task completion MUST conclude with a structured summary in **Russian**:

1. **Что реализовано:** конкретный список изменений.
2. **Изменённые/созданные файлы:** пути и их роль.
3. **Результаты верификации:** точные числа `cargo test` (пройдено/провалено), `cargo check`, `cargo fmt`.
4. **Ограничения и мок-режимы:** статус эмуляции (если физическое железо недоступно).
5. **Инструкция по проверке:** команды для ручной проверки пользователем.
