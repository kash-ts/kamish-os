# Спецификация REST API и WebSocket (Kamish OS v0.2)

Все маршруты с префиксом `/api/`, кроме `/api/health` и `/api/auth/login`, требуют авторизации (cookie `kamish_session` или заголовок `Authorization: Bearer <token>`), если включён `KAMISH_AUTH_ENABLED` (по умолчанию включён). При `must_change_password = true` возвращается `403 PASSWORD_CHANGE_REQUIRED`.

## Аутентификация и статус
- `GET /api/health` *(публичный)* — версия, аптайм, температура CPU, флаг троттлинга.
- `POST /api/auth/login` *(публичный)* — вход (`username`, `password`), выдаёт токен и `HttpOnly` cookie.
- `GET /api/auth/session` — текущий пользователь.
- `POST /api/auth/change-password` — смена пароля (`old_password`, `new_password`).
- `POST /api/auth/logout` — завершение сессии.
- `GET /api/status` — полный снимок состояния (`hardware`, `audio`, `speech`, `network`, `bluetooth`, `vpn`, `music`, `ai`, `setup_completed`).
- `GET /api/setup/status`, `POST /api/setup/complete` — статус и завершение первичной настройки.
- `GET /api/dashboard/layout`, `PUT /api/dashboard/layout` — чтение и сохранение раскладки интерактивного «Обзора» в `kv_state` (ключ `dashboard:layout`, валидация схемы `schema_version = 1`, до 24 виджетов).

## Аудио и речь
- `POST /api/audio/volume` — установка громкости `0..85` (жёсткий потолок 85%).
- `POST /api/audio/mute` — включение/выключение беззвучного режима.
- `POST /api/audio/route` — выбор выхода (`es8389_line_out`, `bluetooth_sink`, `system_default`).
- `POST /api/audio/test-tone` — тестовый сигнал.
- `GET /api/speech/status` — готовность микрофона, движков STT (`sherpa-gigaam-v2` / `vosk`) и Silero TTS.
- `POST /api/speech/voice` — выбор диктора Silero (`xenia`, `baya`, `kseniya`, `aidar`, `eugene`).
- `POST /api/speech/speak` — синтез и воспроизведение русской речи через Silero.
- `POST /api/speech/capture/start`, `POST /api/speech/capture/stop` — управление захватом микрофона.
- `GET /api/stt/out`, `DELETE /api/stt/out` *(алиас `/api/sst/out`)* — чтение и очистка буфера распознанных фраз STT.

## Музыка (Lavalink v4 + MPV)
- `GET /api/music/status` — состояние плеера и Lavalink.
- `GET /api/music/search?q=...&source=ytsearch|ytmsearch|ymsearch|vksearch|scsearch` — поиск через Lavalink.
- `POST /api/music/play`, `POST /api/music/pause`, `POST /api/music/resume`, `POST /api/music/stop`, `POST /api/music/next`.
- `GET /api/music/radio`.
- `GET /api/music/config` — флаги наличия токенов `yandex_configured` и `vk_configured` (значения токенов не возвращаются).
- `POST /api/music/config` — сохранение или очистка `yandex_token` / `vk_token` в `/etc/kamish/lavalink.env` (`chmod 600`) с перезапуском `kamish-lavalink`.

## Будильники, напоминания и ИИ
- `GET /api/alarms`, `POST /api/alarms`, `POST /api/alarms/stop`, `POST /api/alarms/{id}/toggle`, `DELETE /api/alarms/{id}`.
- `GET /api/reminders`, `POST /api/reminders`, `DELETE /api/reminders/{id}`.
- `GET /api/ai/status` — активный провайдер (`openai` / `gigachat`), флаг `auto_failover`, активная персона `active_persona_id`, состояние здоровья провайдеров (`failover`), маскированные ключи и размеры пулов (`api_keys_masked`, `auth_keys_masked`, `fallback_models`, `key_pool_size`).
- `POST /api/ai/config` — частичное обновление настроек OpenAI-compatible API и GigaChat (`UpdateAiConfigRequest`): пустые или опущенные поля сохраняют текущие ключи и списки, явный `[]` очищает пул дополнительных ключей/моделей; при изменении конфигурации мгновенно сбрасываются cooldown-ы и кэш OAuth-токенов.
- `GET /api/ai/history?session_id=...&memory_scope=...` — история диалога (до 50 последних сообщений), фильтруемая по сессии и области памяти.
- `POST /api/ai/ask`, `POST /api/ai/ask/stream` — обычный и потоковый (SSE: события `chunk`, `tool_call`, `done`, `error`) запрос к оркестратору с необязательными `session_id`, `persona_id` и `speak`.
- `GET /api/ai/memory?memory_scope=...`, `POST /api/ai/memory/facts`, `DELETE /api/ai/memory/facts/{id}` — 3-уровневая память ассистента: факты досье, эпизодические конспекты и счётчик архива.
- `GET /api/ai/pending?memory_scope=...`, `DELETE /api/ai/pending/{id}` — список и отмена отложенных голосовых/ИИ-действий (`ai_pending_actions`).
- `GET /api/ai/personas`, `POST /api/ai/personas`, `DELETE /api/ai/personas/{id}`, `POST /api/ai/personas/{id}/activate` — управление персонами с изоляцией `memory_scope` (персона `default` защищена от удаления).

## Умный дом (Tuya Local + Cloud Sync)
- `GET /api/smarthome/discovered` — список обнаруженных по UDP шлюзов/устройств Tuya.
- `GET /api/smarthome/gateways`, `POST /api/smarthome/gateways`, `DELETE /api/smarthome/gateways/{gw_id}` — управление локальными шлюзами.
- `POST /api/smarthome/gateways/{gw_id}/sync-cloud` — синхронизация субустройств и DP-схем шлюза из Tuya IoT Cloud.
- `GET /api/smarthome/cloud/status`, `POST /api/smarthome/cloud/config` — статус и ключи Tuya IoT Cloud (маскируются).
- `GET /api/smarthome/devices`, `POST /api/smarthome/devices`, `DELETE /api/smarthome/devices/{id}` — список, настройка и удаление устройств.
- `POST /api/smarthome/devices/{id}/dps`, `/power`, `/brightness`, `/color` — управление состоянием устройств.
- `POST /api/smarthome/pairing` — режим сопряжения Zigbee-субустройств.
- `GET /api/smarthome/scenes`, `POST /api/smarthome/scenes`, `DELETE /api/smarthome/scenes/{id}`, `POST /api/smarthome/scenes/{id}/activate` — сценарии умного дома.

## Сеть, Bluetooth, VPN и система
- `GET /api/network/status`, `GET /api/network/scan`, `POST /api/network/connect`.
- `GET /api/bluetooth/status`, `POST /api/bluetooth/power`, `POST /api/bluetooth/discoverable`, `POST /api/bluetooth/connect`, `POST /api/bluetooth/disconnect`.
- `GET /api/vpn/status`, `POST /api/vpn/config`, `POST /api/vpn/connect`, `POST /api/vpn/disconnect`.
- `POST /api/system/reboot`, `POST /api/system/poweroff`.
- `GET /api/system/time`, `POST /api/system/time` — чтение и настройка времени/часового пояса.
- `POST /api/system/hostname` — изменение имени хоста и mDNS-адреса `{name}.local`.
- `GET /api/system/logs`, `POST /api/system/logs/clear`, `GET /api/system/logs/export`, `POST /api/system/logs/level` — просмотр последних 1000 записей журнала событий, очистка, полный экспорт и смена уровня логирования.
- `GET /api/events` *(WebSocket)* — поток событий в реальном времени (включая `dashboard_layout_updated`).
