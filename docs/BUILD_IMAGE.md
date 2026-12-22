# Сборка и развёртывание KAMISH OS (Armbian Runtime и Legacy Buildroot)

В проекте используются два сценария подготовки целевой системы для Orange Pi 4 Pro (Allwinner A733, ARM64):
1. **Основной (актуальный): развёртывание на Armbian/Debian ARM64** (ядро `6.6.98-vendor-sun60iw2`) — модульный монолит `kamishd` + `kamish-lavalink` + Python-воркеры.
2. **Legacy / CI: сборка полного `.img`-образа Buildroot** через Docker и GitHub Actions (`.github/workflows/build-image.yml`).

---

## 1. Развёртывание на Armbian / Debian ARM64 (основной способ)

### 1.1. Сборка бинарника `kamishd` и SPA `frontend`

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

Готовый бинарник: `target/aarch64-unknown-linux-gnu/release/kamishd`.
Статика SPA: `frontend/dist/`.

### 1.2. Провижининг платы

Для подготовки окружения на плате (системные пакеты, ALSA [`deploy/alsa/asound.conf`](../deploy/alsa/asound.conf), udev-правила [`deploy/systemd/99-respeaker.rules`](../deploy/systemd/99-respeaker.rules), Python venv для воркеров `deploy/workers/`, Lavalink v4 и systemd-юниты [`kamishd.service`](../deploy/systemd/kamishd.service) и [`kamish-lavalink.service`](../deploy/systemd/kamish-lavalink.service)) используется скрипт [`scripts/provision-board-runtime.sh`](../scripts/provision-board-runtime.sh):

```bash
sudo bash scripts/provision-board-runtime.sh
```

Проверка сервисов после запуска:
```bash
systemctl status kamishd kamish-lavalink
journalctl -u kamishd -n 50 --no-pager
```

Веб-панель доступна по адресу `http://kamish.local:8080` (или `http://<IP_платы>:8080`).

---

## 2. Сборка `.img` образа через Buildroot (Docker / CI)

> **Примечание:** Конфигурация `firmware/` и CI-сборка `.img` относятся к предыдущей компоновке образа на базе Buildroot. Используйте их при необходимости сборки standalone-образа с нуля.

### 2.1. Локальная сборка в WSL2 через Docker

В каталоге репозитория:
```powershell
wsl -e bash -lc "cd /mnt/m/Project/kamish-os/firmware && docker compose build builder && docker compose run --rm builder"
```

Либо через вспомогательные скрипты в `scripts/`:
- `scripts/check-build-env.sh` — проверка окружения сборки;
- `scripts/fetch-buildroot.sh`, `scripts/clone-bsp-sources.sh` — загрузка Buildroot и BSP-источников;
- `scripts/docker-build-retry.sh` — запуск сборки с повторами при сетевых обрывах;
- `scripts/verify-image.sh` — проверка собранного `.img`.

### 2.2. Автоматическая сборка через GitHub Actions

Workflow: [`.github/workflows/build-image.yml`](../.github/workflows/build-image.yml).

- **Запуск вручную**: вкладка **Actions -> Build Firmware Disk Image -> Run workflow** (выбор сжатия: `zstd`, `xz` или без сжатия).
- **По релизу**: автоматические сборки `.img` запускаются только при публикации релиза (`release: published`), прикрепляя сжатый образ и SHA256-суммы к GitHub Releases.

---

## 3. Запись образа на носитель (microSD / eMMC / NVMe)

На Windows (проверить номер/размер диска через `Get-Disk`) или в Linux/WSL:
```bash
lsblk
sudo dd if=kamish-sdcard.img of=/dev/sdX bs=4M status=progress conv=fsync
sudo eject /dev/sdX
```
**Внимание:** `of=/dev/sdX` — устройство целиком, не раздел. Все данные на носителе будут стёрты.
