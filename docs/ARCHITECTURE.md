# Архитектура умной колонки «Камыш» (Kamish OS v0.2)

## 1. Концепция: модульный монолит и Offline-First

Система реализована в виде **модульного монолита `kamishd`** (`crates/kamishd`), работающего на базе целевой ОС **Armbian/Debian ARM64** (ядро `6.6.98-vendor-sun60iw2`, Orange Pi 4 Pro / Allwinner A733).

- **Единый демон `kamishd`**: объединяет аппаратный слой, аудио, речь, планировщик, ИИ-оркестратор, умный дом, управление музыкой, сеть, VPN и веб-сервер (Axum REST + WebSocket + раздача SPA `frontend/dist`) без межпроцессного дублирования.
- **Единая БД SQLite WAL** (`/var/lib/kamish/kamish.db`): схема в [`database/schema.sql`](../database/schema.sql) (`PRAGMA user_version = 7`). Включает таблицы `ai_history` (с `memory_scope` и `summarized`), `ai_personas`, `ai_memory_facts`, `ai_memory_summaries`, `ai_memory_archive`, `ai_pending_actions`.
- **Offline-First**: будильники, напоминания, интернет-радио, локальный парсер русских команд, локальное управление умным домом (Tuya Local), Sherpa-ONNX / Vosk STT и Silero RU TTS работают полностью локально без доступа к интернету.

## 2. Подсистемы (`crates/kamishd/src/`)

| Модуль | Ответственность |
|---|---|
| `auth.rs` | Argon2id хэширование, сессии в таблице `sessions` (SQLite), cookie `kamish_session` / Bearer, принудительная смена дефолтного пароля `admin` |
| `config.rs`, `db.rs`, `error.rs`, `events.rs` | Конфигурация из env (`Config::from_env`), инициализация SQLite WAL (`kv_state` и доменные таблицы), единый `AppError`, шина событий `EventBus` |
| `system/mod.rs` | Телеметрия SoC (`thermal_zone*`, частота `cpufreq`, троттлинг >= 80 °C), NPU `/dev/vipcore`, LED (`/sys/class/leds/status_led`), кнопка питания (`axp8191-pek`), управление временем, mDNS-именем `{name}.local` и журналом событий |
| `audio/mod.rs` | Safe Volume Ceiling **85%** (`SAFE_VOLUME_CEILING`), управление ALSA-микшером `ES8389` (`DACL`/`DACR`, fallback `Master`), математический WAV-синтезатор сигналов |
| `speech/mod.rs`, `speech/wake.rs` | Захват ALSA (`arecord`), RMS VAD (`silero_vad.onnx` / порог RMS), строгий фильтр wake-word в `speech/wake.rs` (отсечение производных слов и природных идиом), потоковый буфер `SentenceBuffer` (делегирует `SmartSentenceChunker`), персистентные Python-воркеры STT (**Sherpa-ONNX GigaAM v2**, **Vosk**) и TTS (**Silero RU**, `v5_ru.pt`) |
| `ai/` | Модульный оркестратор: `mod.rs` (фасад и фоновые воркеры), `config.rs` (пулы ключей/моделей, `auto_failover`, fingerprint), `error.rs` (классификатор ошибок, `Retry-After`, `sanitize_secret_text`), `failover.rs` (circuit breaker, ротация ключей/моделей и переключение `OpenAI <-> GigaChat`), `providers.rs` и `providers_sse.rs` (OpenAI-compatible & GigaChat OAuth с пер-ключевым кэшем токенов и SSE), `tools.rs` и `tools_schema.rs` (строгие **22 инструмента**, `ToolDeps` со слабыми ссылками `Weak`), `validation.rs` (серверная проверка транскрипта и опасных устройств), `local_parser.rs` и `local_dispatch.rs` (офлайн-парсер с окном отрицаний и строгими стоп-фразами), `chunking.rs` (`SmartSentenceChunker`), `memory.rs` и `memory_worker.rs` (3-уровневая память и фоновая суммаризация/архивация), `pending_actions.rs` (отложенные действия в SQLite с защитой от просрочки), `personas.rs` (персоны с изоляцией `memory_scope`) |
| `smarthome/` | Клиент **Tuya Local** (протоколы 3.3 / 3.4 / 3.5), UDP discovery, синхронизация субустройств через Tuya IoT Cloud (`cloud.rs`), семантический матчер устройств/комнат/сцен (`semantic.rs`), хранение в `smarthome_gateways`, `smarthome_devices`, `smarthome_scenes` |
| `scheduler/mod.rs` | Планировщик будильников (`chrono-tz`) и напоминаний с кооперативной отменой (`CancellationToken`) |
| `music/mod.rs` | Клиент **Lavalink v4** (`http://127.0.0.1:2333`, `kamish-lavalink.service`) + **Headless MPV** через UNIX IPC сокет (`--ao=alsa`) + радио и история треков |
| `network/mod.rs` | Wi-Fi (`nmcli`, профиль точки настройки `Kamish-Setup`) и Bluetooth A2DP (`bluetoothctl`) |
| `vpn/mod.rs` | VLESS Reality клиент на базе **`sing-box`** (`127.0.0.1:10808` SOCKS5, `127.0.0.1:10809` HTTP-прокси для MPV и внешних запросов) с маскировкой секретов |
| `web/mod.rs`, `web/ai_api.rs` | REST API `/api/*` (включая `web/ai_api.rs` для `/api/ai/*`, `GET/PUT /api/dashboard/layout` для хранения раскладки интерактивного «Обзора» в `kv_state`), WebSocket `/api/events`, раздача SPA из `frontend/dist` (`ServeDir` с фоллбэком на `index.html`) |

## 3. Системные юниты (`deploy/systemd/`)

- `kamish-lavalink.service` — локальный узел Lavalink v4 (OpenJDK headless, `-Xmx256m`).
- `kamishd.service` — основной демон умной колонки (`http://0.0.0.0:80`, `After=network.target sound.target NetworkManager.service bluetooth.service`).
- `99-respeaker.rules` — udev-правила для микрофонного массива Seeed ReSpeaker XVF3800.
