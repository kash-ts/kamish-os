# Умная колонка «Камыш» (Kamish OS v0.2)

Автономная умная колонка на базе микрокомпьютера ARM64 (Orange Pi 4 Pro / Allwinner A733), работающая под управлением единого модульного монолита **`kamishd`** на целевой ОС **Armbian/Debian ARM64** (ядро `6.6.98-vendor-sun60iw2`).

Проект спроектирован по принципу **Offline-First**: все базовые функции (будильники, напоминания, локальный парсер голосовых команд, локальное управление умным домом Tuya, распознавание и синтез речи, системные сигналы и веб-панель) работают без доступа к интернету и облачному ИИ.

---

## Возможности и функции

| Категория | Возможности | Технологии и реализация |
|---|---|---|
| **Музыка и радио** | Поиск и воспроизведение потоковой музыки и интернет-радио | Lavalink v4 (`kamish-lavalink.service`, `ytsearch`/`ytmsearch`/`ymsearch`/`scsearch`), headless MPV через UNIX IPC сокет (`--ao=alsa`), встроенный каталог радиостанций и история треков |
| **Будильники и напоминания** | Локальное расписание с поддержкой часовых поясов и повторений | Автономный планировщик (`chrono-tz`), математический WAV-синтезатор сигналов без внешних зависимостей |
| **Умный дом** | Локальное управление устройствами, комнатами и сценариями | Tuya Local (протоколы 3.3 / 3.4 / 3.5, шлюз WBRG1 + Zigbee ZS3L), UDP discovery, синхронизация субустройств через Tuya IoT Cloud, семантический разбор команд |
| **ИИ-ассистент** | Естественный диалог и голосовое управление колонкой и домом | Быстрый локальный парсер русских команд + настраиваемые провайдеры **OpenAI-compatible API** и **GigaChat** со строго типизированным реестром из **22 инструментов** |
| **Голос (STT / TTS)** | Локальное распознавание и синтез русской речи | 100% на устройстве: `arecord` + RMS VAD, STT **Sherpa-ONNX GigaAM v2** (приоритетный) и **Vosk** (`vosk-model-small-ru-0.22`), TTS **Silero RU** (`v5_ru.pt`, дикторы `xenia`, `baya`, `kseniya`, `aidar`, `eugene`) |
| **Сеть, Bluetooth и VPN** | Wi-Fi, точка настройки, Bluetooth A2DP, проксирование трафика | NetworkManager (`nmcli`), точка доступа `Kamish-Setup`, управление mDNS-именем `{name}.local`, BlueZ (`bluetoothctl`), туннель VLESS Reality на базе **`sing-box`** |
| **Акустика и железо** | Защита динамиков GT-112, телеметрия SoC и журнал событий | Safe Volume Ceiling (**85%**), ALSA микшер `ES8389`, мониторинг температуры SoC (предупреждение >= 70 °C, троттлинг >= 80 °C), NPU `/dev/vipcore`, LED и кнопка питания |
| **Веб-панель** | Панель управления устройством и умным домом | React 19, TypeScript, Vite, Tailwind CSS (`frontend/`), Argon2id-аутентификация, WebSocket `/api/events`, журнал событий с фильтрацией и экспортом |

---

## Быстрый запуск для разработки

### Требования
- **Rust**: 1.75+ (`rustup default stable`)
- **Node.js**: 18+ и `npm`
- **SQLite 3** (встроен через SQLx)
- **MPV** и **Lavalink v4** (опционально для воспроизведения музыки)

### 1. Сборка SPA-интерфейса
```bash
cd frontend
npm install
npm run build
cd ..
```
Статические файлы собираются в `frontend/dist/`.

### 2. Проверка и запуск тестов
```bash
cargo check --workspace --all-targets
cargo test --workspace
cargo fmt --all -- --check
```

### 3. Запуск демона
```bash
cargo run -p kamishd
```
Сервис запустится по адресу `http://0.0.0.0:80`.
Откройте браузер по адресу `http://localhost/` (или `http://kamish.local`).

---

## Развёртывание на целевом устройстве (Armbian ARM64)

Для развёртывания окружения на Orange Pi 4 Pro используется скрипт [`scripts/provision-board-runtime.sh`](scripts/provision-board-runtime.sh), который настраивает системные юниты [`deploy/systemd/kamishd.service`](deploy/systemd/kamishd.service) и [`deploy/systemd/kamish-lavalink.service`](deploy/systemd/kamish-lavalink.service), ALSA-конфигурацию [`deploy/alsa/asound.conf`](deploy/alsa/asound.conf) и Python-воркеры [`deploy/workers/`](deploy/workers/).

Проверка аппаратного комплекса на устройстве:
```bash
./deploy/scripts/hardware_check.sh
./deploy/scripts/hardware_check.sh --test-audio
```

---

## Документация проекта

| Документ | Описание |
|---|---|
| [`AGENTS.md`](AGENTS.md) | Системные правила и инварианты разработки для ИИ-агентов |
| [`docs/AGENT_PLAYBOOK.md`](docs/AGENT_PLAYBOOK.md) | Рабочий процесс, особенности окружения (WSL2) и чек-лист проверки |
| [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) | Архитектура модульного монолита `kamishd` и системных юнитов |
| [`docs/SPECIFICATION.md`](docs/SPECIFICATION.md) | Технические требования, характеристики оборудования и SLA |
| [`docs/API.md`](docs/API.md) | Спецификация REST API (`/api/*`) и WebSocket (`/api/events`) |
| [`docs/DECISIONS.md`](docs/DECISIONS.md) | Журнал архитектурных решений (ADR) |
| [`docs/HARDWARE.md`](docs/HARDWARE.md) | Схемы подключения, ReSpeaker XVF3800, GT-112 и тепловой бюджет |
| [`docs/SECURITY.md`](docs/SECURITY.md) | Модель угроз, политика безопасности и изоляция секретов |
| [`docs/BUILD_IMAGE.md`](docs/BUILD_IMAGE.md) | Сборка и развёртывание на Armbian Debian LTS (CI / локально) |
| [`docs/COMMIT_RULES.md`](docs/COMMIT_RULES.md) | Правила оформления коммитов |
| [`docs/PRE_COMMIT.md`](docs/PRE_COMMIT.md) | Настройка локальных проверок `pre-commit` |
