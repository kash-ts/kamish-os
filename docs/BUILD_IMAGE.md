# Сборка и развёртывание KAMISH OS (Armbian Debian LTS ARM64)

Целевая платформа — **Orange Pi 4 Pro (Allwinner A733, ARM64)** под управлением **Armbian Debian LTS (ARM64)** (ядро `6.6.98-vendor-sun60iw2`).

Полная сборка дискового `.img`-образа через Buildroot удалена: вместо этого поверх штатного образа Armbian Debian LTS разворачивается релизный бандл с модульным монолитом `kamishd`, статикой SPA (`frontend/dist`), конфигурациями `deploy/` и скриптом провижининга.

---

## 1. Сборка через GitHub Actions (CI)

Workflow: [`.github/workflows/build-firmware.yml`](../.github/workflows/build-firmware.yml) (`Kamish Armbian Build`).

- **На `push` в `main` / `pull_request`**: проверка фронтенда (`npm ci && npm run build`), `cargo check`, `cargo test`, `cargo fmt --check`, кросс-сборка `kamishd` под `aarch64-unknown-linux-gnu` и синтаксическая проверка `scripts/provision-board-runtime.sh`.
- **На `release: published` / `workflow_dispatch`**: дополнительно упаковывает бандл `kamish-armbian-arm64-<version>.tar.gz` и файл контрольных сумм `.sha256` (включая `bin/kamishd`, `frontend/dist`, `deploy/` и `scripts/provision-board-runtime.sh`). При публикации релиза архив автоматически прикрепляется к GitHub Release.

---

## 2. Локальная сборка `kamishd` и SPA `frontend`

На машине разработки (WSL2 или Linux) с установленным тулчейном `aarch64-unknown-linux-gnu`:

```bash
# 1. Сборка веб-панели SPA
cd frontend
npm install
npm run build
cd ..

# 2. Кросс-сборка монолита kamishd под aarch64
cargo build --release --target aarch64-unknown-linux-gnu -p kamishd
```

Вспомогательные скрипты для подготовки окружения сборки в WSL2:
- `scripts/check-rust-wsl.sh` — проверка `rustup`, target и кросс-компилятора;
- `scripts/install-rustup.sh` — установка Rust-тулчейна;
- `scripts/install-cross-toolchain.sh` — установка `aarch64-linux-gnu-gcc`.

Готовый бинарник: `target/aarch64-unknown-linux-gnu/release/kamishd`.
Статика SPA: `frontend/dist/`.

---

## 3. Развёртывание на плате Armbian Debian LTS

1. Запишите официальный образ **Armbian Debian LTS (ARM64)** для Orange Pi 4 Pro на microSD / eMMC / NVMe (например, через balenaEtcher или `dd`).
2. Распакуйте релизный бандл `kamish-armbian-arm64-<version>.tar.gz` (или скопируйте репозиторий, собранный бинарник `kamishd` и `frontend/dist/`).
3. Запустите провижининг окружения (JRE для Lavalink v4, `application.yml`, `/etc/kamish/lavalink.env`, Python venv, модели Vosk и Silero RU, перезапуск сервисов):

```bash
sudo bash scripts/provision-board-runtime.sh
```

Проверка сервисов после запуска:
```bash
systemctl status kamishd kamish-lavalink
journalctl -u kamishd -n 50 --no-pager
```

Веб-панель доступна по адресу `http://kamish.local` (или `http://<IP_платы>`).
