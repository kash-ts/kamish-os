import React, { useEffect, useMemo, useState } from 'react';
import {
  Bell,
  Clock as ClockIcon,
  Pause,
  Play,
  Power,
  Radio,
  Send,
  SkipForward,
  Square,
  Volume2,
  VolumeX,
} from 'lucide-react';
import { api } from '../api';
import type { NavTab } from '../components/Layout';
import type {
  Alarm,
  AudioRoute,
  DashboardWidgetConfig,
  FullStatus,
  RadioStation,
  Reminder,
  SmartDevice,
  SmartScene,
  SystemTimeInfo,
} from '../types';
import { extractDeviceMetrics, getUniqueRooms } from './deviceMetrics';

export interface WidgetRuntimeProps {
  widget: DashboardWidgetConfig;
  status: FullStatus | null;
  alarms: Alarm[];
  reminders: Reminder[];
  devices: SmartDevice[];
  scenes: SmartScene[];
  radioStations: RadioStation[];
  timeInfo: SystemTimeInfo | null;
  onRefresh: () => void;
  onRefreshSmartHome: () => void;
  onNavigate: (tab: NavTab) => void;
}

function fmtBytes(b: number): string {
  if (!b) return '0 Б';
  const units = ['Б', 'КБ', 'МБ', 'ГБ'];
  let i = 0;
  let v = b;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(1)} ${units[i]}`;
}

function asString(v: unknown): string {
  return typeof v === 'string' ? v : '';
}

function asBool(v: unknown, fallback: boolean): boolean {
  return typeof v === 'boolean' ? v : fallback;
}

function asStringArray(v: unknown): string[] {
  if (!Array.isArray(v)) return [];
  return v.filter((x): x is string => typeof x === 'string' && x.trim().length > 0);
}

const CardHeader: React.FC<{
  title: string;
  subtitle?: string;
  action?: React.ReactNode;
}> = ({ title, subtitle, action }) => (
  <div className="flex items-start justify-between gap-3">
    <div className="min-w-0">
      <div className="text-[11px] font-medium uppercase tracking-wider text-slate-500 truncate">
        {title}
      </div>
      {subtitle && <div className="text-xs text-slate-500 mt-0.5 truncate">{subtitle}</div>}
    </div>
    {action && <div className="shrink-0">{action}</div>}
  </div>
);

const PowerButton: React.FC<{
  on: boolean | null;
  disabled?: boolean;
  busy?: boolean;
  onClick: () => void;
  label?: string;
}> = ({ on, disabled, busy, onClick, label }) => (
  <button
    type="button"
    disabled={disabled || busy}
    onClick={onClick}
    aria-label={label || (on ? 'Выключить' : 'Включить')}
    className={`px-2.5 py-1.5 rounded-lg text-xs font-medium border transition-colors flex items-center gap-1.5 cursor-pointer disabled:opacity-50 ${
      on
        ? 'bg-slate-900 text-white border-slate-900 hover:bg-slate-800'
        : 'bg-white text-slate-700 border-slate-200 hover:bg-slate-50'
    }`}
  >
    <Power className="w-3.5 h-3.5" />
    <span>{busy ? '...' : on ? 'Вкл' : 'Выкл'}</span>
  </button>
);

const SmartHomeDeviceWidget: React.FC<WidgetRuntimeProps> = ({
  widget,
  devices,
  onRefreshSmartHome,
  onNavigate,
}) => {
  const deviceId = asString(widget.settings.device_id);
  const showBrightness = asBool(widget.settings.show_brightness, true);
  const device = useMemo(
    () => devices.find((d) => d.id === deviceId) || null,
    [devices, deviceId],
  );
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [localBrightness, setLocalBrightness] = useState<number>(50);

  useEffect(() => {
    if (device?.state.brightness_pct != null) {
      setLocalBrightness(device.state.brightness_pct);
    }
  }, [device?.state.brightness_pct]);

  if (!device) {
    return (
      <div className="h-full flex flex-col justify-between gap-3">
        <CardHeader
          title="Устройство"
          action={
            <button
              type="button"
              onClick={() => onNavigate('smarthome_devices')}
              className="text-xs font-medium text-slate-600 hover:text-slate-900 cursor-pointer"
            >
              Открыть
            </button>
          }
        />
        <div className="text-xs text-slate-500">
          {deviceId
            ? 'Устройство не найдено. Выберите другое в настройках виджета.'
            : 'Выберите устройство в режиме настройки.'}
        </div>
      </div>
    );
  }

  const togglePower = async () => {
    setBusy(true);
    setErr(null);
    try {
      await api.shSetPower(device.id, !device.state.power);
      onRefreshSmartHome();
    } catch (e) {
      setErr(e instanceof Error ? e.message : 'Ошибка');
    } finally {
      setBusy(false);
    }
  };

  const applyBrightness = async (val: number) => {
    setErr(null);
    try {
      await api.shSetBrightness(device.id, val);
      onRefreshSmartHome();
    } catch (e) {
      setErr(e instanceof Error ? e.message : 'Ошибка яркости');
    }
  };

  return (
    <div className="h-full flex flex-col justify-between gap-3">
      <CardHeader
        title={device.room || 'Устройство'}
        action={
          <PowerButton
            on={device.state.power}
            disabled={!device.online}
            busy={busy}
            onClick={togglePower}
          />
        }
      />
      <div className="space-y-1">
        <div className="text-sm font-semibold text-slate-900 truncate">{device.name}</div>
        <div className="text-xs text-slate-500">
          {device.online ? (device.state.power ? 'Включено' : 'Выключено') : 'Не в сети'}
        </div>
      </div>
      {showBrightness && device.capabilities.brightness && (
        <div className="space-y-1">
          <div className="flex items-center justify-between text-[11px] text-slate-500 tabular-nums">
            <span>Яркость</span>
            <span>{localBrightness}%</span>
          </div>
          <input
            type="range"
            min={1}
            max={100}
            value={localBrightness}
            disabled={!device.online}
            onChange={(e) => setLocalBrightness(Number(e.target.value))}
            onMouseUp={(e) => applyBrightness(Number((e.target as HTMLInputElement).value))}
            onTouchEnd={(e) => applyBrightness(Number((e.target as HTMLInputElement).value))}
            className="w-full accent-slate-900 cursor-pointer disabled:opacity-50"
          />
        </div>
      )}
      {err && <div className="text-[11px] text-rose-600 truncate">{err}</div>}
    </div>
  );
};

const SmartHomeRoomWidget: React.FC<WidgetRuntimeProps> = ({
  widget,
  devices,
  onRefreshSmartHome,
  onNavigate,
}) => {
  const configuredRoom = asString(widget.settings.room);
  const showBrightness = asBool(widget.settings.show_brightness, true);
  const rooms = useMemo(() => getUniqueRooms(devices), [devices]);
  const activeRoom = configuredRoom || rooms[0] || '';
  const roomDevices = useMemo(() => {
    if (!activeRoom) return [];
    return devices.filter((d) => (d.room || '').trim() === activeRoom);
  }, [devices, activeRoom]);

  const [busyId, setBusyId] = useState<string | null>(null);
  const [bulkStatus, setBulkStatus] = useState<string | null>(null);
  const [bulkError, setBulkError] = useState<string | null>(null);

  const onCount = roomDevices.filter((d) => d.state.power === true).length;
  const controllable = roomDevices.filter((d) => d.capabilities.power);

  const toggleSingle = async (device: SmartDevice) => {
    setBusyId(device.id);
    setBulkError(null);
    try {
      await api.shSetPower(device.id, !device.state.power);
      onRefreshSmartHome();
    } catch (e) {
      setBulkError(
        `${device.name}: ${e instanceof Error ? e.message : 'ошибка переключения'}`,
      );
    } finally {
      setBusyId(null);
    }
  };

  // Последовательное переключение каждого устройства отдельно (без пакетного эндпоинта)
  const setRoomPower = async (targetOn: boolean) => {
    const targets = controllable.filter((d) => d.online);
    if (targets.length === 0) {
      setBulkError('Нет доступных устройств для переключения');
      return;
    }
    setBulkError(null);
    const failed: string[] = [];
    for (let i = 0; i < targets.length; i++) {
      const dev = targets[i];
      setBulkStatus(`${targetOn ? 'Включаем' : 'Выключаем'} ${i + 1}/${targets.length}`);
      setBusyId(dev.id);
      try {
        await api.shSetPower(dev.id, targetOn);
      } catch {
        failed.push(dev.name);
      }
    }
    setBusyId(null);
    setBulkStatus(null);
    if (failed.length > 0) {
      setBulkError(`Не удалось переключить: ${failed.join(', ')}`);
    }
    onRefreshSmartHome();
  };

  const applyBrightness = async (deviceId: string, pct: number) => {
    try {
      await api.shSetBrightness(deviceId, pct);
      onRefreshSmartHome();
    } catch (e) {
      setBulkError(e instanceof Error ? e.message : 'Ошибка яркости');
    }
  };

  if (!activeRoom || roomDevices.length === 0) {
    return (
      <div className="h-full flex flex-col justify-between gap-3">
        <CardHeader
          title="Комната"
          action={
            <button
              type="button"
              onClick={() => onNavigate('smarthome_devices')}
              className="text-xs font-medium text-slate-600 hover:text-slate-900 cursor-pointer"
            >
              Устройства
            </button>
          }
        />
        <div className="text-xs text-slate-500">
          {devices.length === 0
            ? 'Устройства умного дома пока не добавлены.'
            : configuredRoom
              ? `В комнате «${configuredRoom}» нет устройств.`
              : 'Укажите комнату у устройств в разделе «Умный дом».'}
        </div>
      </div>
    );
  }

  return (
    <div className="h-full flex flex-col gap-3">
      <CardHeader
        title={activeRoom}
        subtitle={`Включено: ${onCount} из ${roomDevices.length}`}
        action={
          controllable.length > 0 ? (
            <div className="flex items-center gap-1.5">
              <button
                type="button"
                disabled={Boolean(bulkStatus)}
                onClick={() => setRoomPower(true)}
                className="px-2 py-1 text-[11px] font-medium border border-slate-200 rounded-md hover:bg-slate-50 text-slate-700 cursor-pointer disabled:opacity-50"
              >
                Вкл всё
              </button>
              <button
                type="button"
                disabled={Boolean(bulkStatus)}
                onClick={() => setRoomPower(false)}
                className="px-2 py-1 text-[11px] font-medium border border-slate-200 rounded-md hover:bg-slate-50 text-slate-700 cursor-pointer disabled:opacity-50"
              >
                Выкл всё
              </button>
            </div>
          ) : undefined
        }
      />

      {bulkStatus && <div className="text-[11px] text-slate-600">{bulkStatus}...</div>}
      {bulkError && <div className="text-[11px] text-rose-600">{bulkError}</div>}

      <div className="space-y-2 overflow-y-auto pr-0.5 max-h-60">
        {roomDevices.map((dev) => {
          const metrics = !dev.capabilities.power ? extractDeviceMetrics(dev).slice(0, 2) : [];
          return (
            <div
              key={dev.id}
              className="bg-slate-50 border border-slate-200 rounded-lg px-3 py-2 space-y-1.5"
            >
              <div className="flex items-center justify-between gap-2">
                <div className="min-w-0">
                  <div className="text-xs font-medium text-slate-900 truncate">{dev.name}</div>
                  {!dev.online && <div className="text-[11px] text-slate-500">Не в сети</div>}
                  {metrics.length > 0 && (
                    <div className="text-[11px] text-slate-600 tabular-nums truncate">
                      {metrics.map((m) => `${m.label}: ${m.value}`).join(' • ')}
                    </div>
                  )}
                </div>
                {dev.capabilities.power && (
                  <PowerButton
                    on={dev.state.power}
                    disabled={!dev.online}
                    busy={busyId === dev.id}
                    onClick={() => toggleSingle(dev)}
                  />
                )}
              </div>
              {showBrightness && dev.capabilities.brightness && dev.online && (
                <div className="flex items-center gap-2">
                  <span className="text-[11px] text-slate-500 tabular-nums w-8">
                    {dev.state.brightness_pct ?? 50}%
                  </span>
                  <input
                    type="range"
                    min={1}
                    max={100}
                    defaultValue={dev.state.brightness_pct ?? 50}
                    onMouseUp={(e) => applyBrightness(dev.id, Number((e.target as HTMLInputElement).value))}
                    onTouchEnd={(e) => applyBrightness(dev.id, Number((e.target as HTMLInputElement).value))}
                    className="flex-1 accent-slate-900 cursor-pointer"
                  />
                </div>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
};

const SmartHomeScenesWidget: React.FC<WidgetRuntimeProps> = ({
  widget,
  scenes,
  onRefreshSmartHome,
  onNavigate,
}) => {
  const selectedIds = asStringArray(widget.settings.scene_ids);
  const visibleScenes = useMemo(() => {
    if (selectedIds.length === 0) return scenes;
    const set = new Set(selectedIds);
    return scenes.filter((s) => set.has(s.id));
  }, [scenes, selectedIds]);

  const [busyId, setBusyId] = useState<string | null>(null);
  const [feedback, setFeedback] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);

  const activate = async (scene: SmartScene) => {
    setBusyId(scene.id);
    setFeedback(null);
    setErr(null);
    try {
      await api.shActivateScene(scene.id);
      setFeedback(`Запущено: ${scene.name}`);
      onRefreshSmartHome();
    } catch (e) {
      setErr(e instanceof Error ? e.message : 'Ошибка запуска сцены');
    } finally {
      setBusyId(null);
    }
  };

  return (
    <div className="h-full flex flex-col justify-between gap-3">
      <CardHeader
        title="Быстрые сцены"
        action={
          <button
            type="button"
            onClick={() => onNavigate('smarthome_scenes')}
            className="text-xs font-medium text-slate-600 hover:text-slate-900 cursor-pointer"
          >
            Сцены
          </button>
        }
      />

      {visibleScenes.length === 0 ? (
        <div className="text-xs text-slate-500">
          {scenes.length === 0
            ? 'Сценарии пока не созданы.'
            : 'Выбранные сцены не найдены. Настройте виджет.'}
        </div>
      ) : (
        <div className="flex flex-wrap gap-2">
          {visibleScenes.map((scene) => (
            <button
              key={scene.id}
              type="button"
              disabled={busyId === scene.id}
              onClick={() => activate(scene)}
              className="px-3 py-2 text-xs font-medium bg-slate-50 hover:bg-slate-100 text-slate-900 border border-slate-200 rounded-lg cursor-pointer disabled:opacity-50"
            >
              {busyId === scene.id ? 'Запуск...' : scene.name}
            </button>
          ))}
        </div>
      )}

      {(feedback || err) && (
        <div className={`text-[11px] truncate ${err ? 'text-rose-600' : 'text-slate-600'}`}>
          {err || feedback}
        </div>
      )}
    </div>
  );
};

const SmartHomeSensorsWidget: React.FC<WidgetRuntimeProps> = ({
  widget,
  devices,
  onNavigate,
}) => {
  const selectedIds = asStringArray(widget.settings.device_ids);
  const sensorItems = useMemo(() => {
    const pool =
      selectedIds.length > 0 ? devices.filter((d) => selectedIds.includes(d.id)) : devices;
    const rows: Array<{
      deviceId: string;
      deviceName: string;
      room: string;
      online: boolean;
      metrics: ReturnType<typeof extractDeviceMetrics>;
    }> = [];
    for (const dev of pool) {
      const metrics = extractDeviceMetrics(dev);
      if (metrics.length > 0) {
        rows.push({
          deviceId: dev.id,
          deviceName: dev.name,
          room: dev.room,
          online: dev.online,
          metrics,
        });
      }
    }
    return rows;
  }, [devices, selectedIds]);

  return (
    <div className="h-full flex flex-col gap-3">
      <CardHeader
        title="Датчики дома"
        action={
          <button
            type="button"
            onClick={() => onNavigate('smarthome_devices')}
            className="text-xs font-medium text-slate-600 hover:text-slate-900 cursor-pointer"
          >
            Все
          </button>
        }
      />
      {sensorItems.length === 0 ? (
        <div className="text-xs text-slate-500">
          Показания датчиков не обнаружены. Они подхватятся автоматически при поступлении DP от
          устройств.
        </div>
      ) : (
        <div className="space-y-2 overflow-y-auto max-h-56 pr-0.5">
          {sensorItems.map((item) => (
            <div
              key={item.deviceId}
              className="bg-slate-50 border border-slate-200 rounded-lg px-3 py-2 space-y-1"
            >
              <div className="flex items-center justify-between gap-2">
                <span className="text-xs font-medium text-slate-900 truncate">
                  {item.deviceName}
                </span>
                <span className="text-[11px] text-slate-500 truncate">
                  {item.online ? item.room || '' : 'офлайн'}
                </span>
              </div>
              <div className="flex flex-wrap gap-x-3 gap-y-1 text-xs text-slate-700 tabular-nums">
                {item.metrics.map((m) => (
                  <span key={m.key}>
                    <span className="text-slate-500">{m.label}:</span>{' '}
                    <span className="font-medium text-slate-900">{m.value}</span>
                  </span>
                ))}
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  );
};

const SmartHomeSummaryWidget: React.FC<WidgetRuntimeProps> = ({ devices, onNavigate }) => {
  const onCount = devices.filter((d) => d.state.power === true).length;
  const offlineCount = devices.filter((d) => !d.online).length;

  return (
    <button
      type="button"
      onClick={() => onNavigate('smarthome_devices')}
      className="h-full w-full text-left flex flex-col justify-between gap-3 cursor-pointer"
    >
      <CardHeader title="Сводка дома" />
      <div className="space-y-1">
        <div className="text-2xl font-semibold text-slate-900 tabular-nums">
          {onCount} <span className="text-xs font-normal text-slate-500">вкл</span>
        </div>
        <div className="text-xs text-slate-600 tabular-nums">
          Всего: {devices.length}
          {offlineCount > 0 ? ` • Офлайн: ${offlineCount}` : ''}
        </div>
      </div>
    </button>
  );
};

const AudioVolumeWidget: React.FC<WidgetRuntimeProps> = ({ widget, status, onRefresh }) => {
  const safeCeiling = status?.audio.safe_ceiling ?? 100;
  const currentVol = Math.min(status?.audio.volume ?? 0, safeCeiling);
  const muted = Boolean(status?.audio.muted);
  const route = status?.audio.route ?? 'system_default';
  const showRoute = asBool(widget.settings.show_route, false);
  const [sliderVol, setSliderVol] = useState(currentVol);

  useEffect(() => {
    setSliderVol(currentVol);
  }, [currentVol]);

  const commitVolume = (next: number) => {
    const clamped = Math.max(0, Math.min(safeCeiling, next));
    setSliderVol(clamped);
    api.setVolume(clamped).then(onRefresh).catch(() => {});
  };

  const toggleMute = () => {
    api.setMute(!muted).then(onRefresh).catch(() => {});
  };

  const changeRoute = (next: AudioRoute) => {
    api.setRoute(next).then(onRefresh).catch(() => {});
  };

  return (
    <div className="h-full flex flex-col justify-between gap-3">
      <CardHeader
        title="Громкость"
        action={
          <button
            type="button"
            onClick={toggleMute}
            aria-label={muted ? 'Включить звук' : 'Без звука'}
            className={`p-1.5 rounded-lg border cursor-pointer ${
              muted
                ? 'bg-slate-900 text-white border-slate-900'
                : 'bg-white text-slate-700 border-slate-200 hover:bg-slate-50'
            }`}
          >
            {muted ? <VolumeX className="w-4 h-4" /> : <Volume2 className="w-4 h-4" />}
          </button>
        }
      />
      <div className="space-y-1.5">
        <div className="flex items-baseline justify-between tabular-nums">
          <span className="text-xl font-semibold text-slate-900">
            {muted ? 'Mute' : `${sliderVol}%`}
          </span>
          <span className="text-[11px] text-slate-500">макс {safeCeiling}%</span>
        </div>
        <input
          type="range"
          min={0}
          max={safeCeiling}
          value={sliderVol}
          onChange={(e) => setSliderVol(Number(e.target.value))}
          onMouseUp={(e) => commitVolume(Number((e.target as HTMLInputElement).value))}
          onTouchEnd={(e) => commitVolume(Number((e.target as HTMLInputElement).value))}
          className="w-full accent-slate-900 cursor-pointer"
        />
      </div>
      {showRoute && (
        <select
          value={route}
          onChange={(e) => changeRoute(e.target.value as AudioRoute)}
          className="w-full text-xs border border-slate-200 rounded-lg px-2 py-1.5 bg-white text-slate-800"
        >
          <option value="es8389_line_out">Колонка (Line Out)</option>
          <option value="bluetooth_sink">Bluetooth</option>
          <option value="system_default">Системный выход</option>
        </select>
      )}
    </div>
  );
};

const MusicPlayerWidget: React.FC<WidgetRuntimeProps> = ({
  widget,
  status,
  radioStations,
  onRefresh,
  onNavigate,
}) => {
  const showRadio = asBool(widget.settings.show_radio_when_idle, true);
  const track = status?.music.current_track;
  const isPlaying = status?.music.status === 'playing';
  const [busyRadio, setBusyRadio] = useState<string | null>(null);

  const playStation = async (station: RadioStation) => {
    setBusyRadio(station.id);
    try {
      await api.musicPlay({
        track: {
          title: station.name,
          artist: station.genre || 'Радио',
          duration_secs: 0,
          source: 'radio',
          uri: station.url,
        },
      });
      onRefresh();
    } finally {
      setBusyRadio(null);
    }
  };

  return (
    <div className="h-full flex flex-col justify-between gap-3">
      <CardHeader
        title="Плеер"
        action={
          <button
            type="button"
            onClick={() => onNavigate('music_player')}
            className="text-xs font-medium text-slate-600 hover:text-slate-900 cursor-pointer"
          >
            Открыть музыку
          </button>
        }
      />

      <div className="text-sm text-slate-800 truncate">
        {track ? `${track.artist} — ${track.title}` : 'Ничего не воспроизводится'}
      </div>

      {!track && showRadio && radioStations.length > 0 && (
        <div className="flex flex-wrap gap-1.5">
          {radioStations.slice(0, 4).map((st) => (
            <button
              key={st.id}
              type="button"
              disabled={busyRadio === st.id}
              onClick={() => playStation(st)}
              className="px-2.5 py-1 text-[11px] font-medium border border-slate-200 rounded-md bg-slate-50 hover:bg-slate-100 text-slate-700 flex items-center gap-1 cursor-pointer disabled:opacity-50"
            >
              <Radio className="w-3 h-3" />
              <span className="truncate max-w-28">{st.name}</span>
            </button>
          ))}
        </div>
      )}

      <div className="flex items-center gap-2">
        {isPlaying ? (
          <button
            type="button"
            onClick={() => api.musicPause().then(onRefresh).catch(() => {})}
            className="px-3 py-1.5 text-xs font-medium border border-slate-200 rounded-lg hover:bg-slate-50 flex items-center gap-1.5 cursor-pointer"
          >
            <Pause className="w-3.5 h-3.5" /> Пауза
          </button>
        ) : (
          <button
            type="button"
            disabled={!track}
            onClick={() => api.musicResume().then(onRefresh).catch(() => {})}
            className="px-3 py-1.5 text-xs font-medium border border-slate-200 rounded-lg hover:bg-slate-50 flex items-center gap-1.5 cursor-pointer disabled:opacity-40"
          >
            <Play className="w-3.5 h-3.5" /> Играть
          </button>
        )}
        <button
          type="button"
          disabled={!track}
          onClick={() => api.musicStop().then(onRefresh).catch(() => {})}
          className="px-3 py-1.5 text-xs font-medium border border-slate-200 rounded-lg hover:bg-slate-50 flex items-center gap-1.5 cursor-pointer disabled:opacity-40"
        >
          <Square className="w-3.5 h-3.5" /> Стоп
        </button>
        <button
          type="button"
          disabled={!track}
          onClick={() => api.musicNext().then(onRefresh).catch(() => {})}
          aria-label="Следующий трек"
          className="px-2.5 py-1.5 text-xs font-medium border border-slate-200 rounded-lg hover:bg-slate-50 flex items-center cursor-pointer disabled:opacity-40"
        >
          <SkipForward className="w-3.5 h-3.5" />
        </button>
      </div>
    </div>
  );
};

const AlarmsRemindersWidget: React.FC<WidgetRuntimeProps> = ({
  alarms,
  reminders,
  onRefresh,
  onNavigate,
}) => {
  const activeAlarms = alarms.filter((a) => a.enabled === 1);
  const pendingReminders = reminders.filter((r) => r.status === 'pending');

  const toggleAlarm = async (id: string) => {
    try {
      await api.toggleAlarm(id, false);
      onRefresh();
    } catch {
      // ignore transient errors
    }
  };

  return (
    <div className="h-full flex flex-col gap-3">
      <CardHeader
        title="Будильники и напоминания"
        subtitle={`Будильников: ${activeAlarms.length} • Напоминаний: ${pendingReminders.length}`}
        action={
          <button
            type="button"
            onClick={() => onNavigate('tools_alarms')}
            className="text-xs font-medium text-slate-600 hover:text-slate-900 cursor-pointer"
          >
            Управлять
          </button>
        }
      />

      {activeAlarms.length === 0 && pendingReminders.length === 0 ? (
        <div className="text-xs text-slate-500">Нет активных будильников и напоминаний.</div>
      ) : (
        <div className="space-y-1.5 overflow-y-auto max-h-48">
          {activeAlarms.slice(0, 3).map((a) => (
            <div
              key={a.id}
              className="flex items-center justify-between gap-2 bg-slate-50 border border-slate-200 rounded-lg px-3 py-1.5"
            >
              <div className="flex items-center gap-2 min-w-0">
                <Bell className="w-3.5 h-3.5 text-slate-500 shrink-0" />
                <span className="text-xs font-semibold text-slate-900 tabular-nums">{a.time}</span>
                <span className="text-xs text-slate-600 truncate">{a.label || 'Будильник'}</span>
              </div>
              <button
                type="button"
                onClick={() => toggleAlarm(a.id)}
                className="text-[11px] font-medium text-slate-600 hover:text-slate-900 cursor-pointer shrink-0"
              >
                Выкл
              </button>
            </div>
          ))}
          {pendingReminders.slice(0, 2).map((r) => (
            <div
              key={r.id}
              className="flex items-center gap-2 bg-slate-50 border border-slate-200 rounded-lg px-3 py-1.5"
            >
              <ClockIcon className="w-3.5 h-3.5 text-slate-500 shrink-0" />
              <span className="text-xs text-slate-800 truncate flex-1">{r.text}</span>
            </div>
          ))}
        </div>
      )}
    </div>
  );
};

const AiCommandWidget: React.FC<WidgetRuntimeProps> = ({
  widget,
  onRefresh,
  onRefreshSmartHome,
}) => {
  const quickPrompts = asStringArray(widget.settings.quick_prompts);
  const [prompt, setPrompt] = useState('');
  const [reply, setReply] = useState<string | null>(null);
  const [asking, setAsking] = useState(false);

  const sendPrompt = async (text: string) => {
    const clean = text.trim();
    if (!clean) return;
    setAsking(true);
    try {
      const res = await api.aiAsk(clean, true);
      setReply(res.response);
      setPrompt('');
      onRefresh();
      onRefreshSmartHome();
    } catch (err) {
      setReply(err instanceof Error ? err.message : 'Ошибка ИИ');
    } finally {
      setAsking(false);
    }
  };

  return (
    <div className="h-full flex flex-col justify-between gap-3">
      <CardHeader title="Команда ассистенту" />
      <form
        onSubmit={(e) => {
          e.preventDefault();
          sendPrompt(prompt);
        }}
        className="flex flex-col sm:flex-row gap-2"
      >
        <input
          type="text"
          value={prompt}
          onChange={(e) => setPrompt(e.target.value)}
          placeholder="Например: выключи свет в спальне, громкость 40..."
          className="flex-1 px-3 py-2 text-sm border border-slate-200 rounded-lg"
        />
        <button
          type="submit"
          disabled={asking}
          className="px-4 py-2 bg-slate-900 hover:bg-slate-800 text-white text-sm font-medium rounded-lg flex items-center justify-center gap-2 cursor-pointer disabled:opacity-50"
        >
          <Send className="w-4 h-4" />
          <span>{asking ? 'Отправка...' : 'Отправить'}</span>
        </button>
      </form>
      {quickPrompts.length > 0 && (
        <div className="flex flex-wrap gap-1.5">
          {quickPrompts.map((qp) => (
            <button
              key={qp}
              type="button"
              disabled={asking}
              onClick={() => sendPrompt(qp)}
              className="px-2.5 py-1 text-[11px] font-medium bg-slate-50 hover:bg-slate-100 border border-slate-200 rounded-md text-slate-700 cursor-pointer disabled:opacity-50"
            >
              {qp}
            </button>
          ))}
        </div>
      )}
      {reply && (
        <div className="text-xs bg-slate-50 border border-slate-200 rounded-lg px-3 py-2 text-slate-800 max-w-prose">
          {reply}
        </div>
      )}
    </div>
  );
};

const ClockWidget: React.FC<WidgetRuntimeProps> = ({ timeInfo }) => {
  const [now, setNow] = useState(() => new Date());

  useEffect(() => {
    const id = window.setInterval(() => setNow(new Date()), 30000);
    return () => window.clearInterval(id);
  }, []);

  const tz = timeInfo?.timezone || undefined;
  let timeStr = now.toLocaleTimeString('ru-RU', {
    hour: '2-digit',
    minute: '2-digit',
    timeZone: tz,
  });
  let dateStr = now.toLocaleDateString('ru-RU', {
    day: 'numeric',
    month: 'long',
    timeZone: tz,
  });
  if (!timeStr) {
    timeStr = '--:--';
    dateStr = '';
  }

  return (
    <div className="h-full flex flex-col justify-between gap-2">
      <CardHeader title="Время" />
      <div>
        <div className="text-3xl font-semibold text-slate-900 tabular-nums">{timeStr}</div>
        <div className="text-xs text-slate-500 mt-0.5">{dateStr}</div>
      </div>
    </div>
  );
};

const SystemResourcesWidget: React.FC<WidgetRuntimeProps> = ({ status }) => {
  const hw = status?.hardware;
  const memPct =
    hw && hw.memory_total_bytes > 0
      ? Math.round((hw.memory_used_bytes / hw.memory_total_bytes) * 100)
      : 0;

  return (
    <div className="h-full flex flex-col justify-between gap-2">
      <CardHeader
        title="Ресурсы"
        action={
          hw?.cpu_temp_c != null ? (
            <span
              className={`text-[11px] font-mono px-2 py-0.5 rounded border tabular-nums ${
                hw.cpu_temp_c >= 80
                  ? 'bg-rose-50 text-rose-700 border-rose-200'
                  : 'bg-slate-50 text-slate-700 border-slate-200'
              }`}
            >
              {hw.cpu_temp_c.toFixed(1)}°C
            </span>
          ) : undefined
        }
      />
      <div className="space-y-1">
        <div className="text-base font-semibold text-slate-900 tabular-nums">{memPct}% RAM</div>
        <div className="text-xs text-slate-600 tabular-nums">
          {hw ? `${fmtBytes(hw.memory_used_bytes)} / ${fmtBytes(hw.memory_total_bytes)}` : '—'}
        </div>
      </div>
    </div>
  );
};

export const DashboardWidgetRenderer: React.FC<WidgetRuntimeProps> = (props) => {
  switch (props.widget.type) {
    case 'smarthome_device':
      return <SmartHomeDeviceWidget {...props} />;
    case 'smarthome_room':
      return <SmartHomeRoomWidget {...props} />;
    case 'smarthome_scenes':
      return <SmartHomeScenesWidget {...props} />;
    case 'smarthome_sensors':
      return <SmartHomeSensorsWidget {...props} />;
    case 'smarthome_summary':
      return <SmartHomeSummaryWidget {...props} />;
    case 'audio_volume':
      return <AudioVolumeWidget {...props} />;
    case 'music_player':
      return <MusicPlayerWidget {...props} />;
    case 'alarms_reminders':
      return <AlarmsRemindersWidget {...props} />;
    case 'ai_command':
      return <AiCommandWidget {...props} />;
    case 'clock':
      return <ClockWidget {...props} />;
    case 'system_resources':
      return <SystemResourcesWidget {...props} />;
    default:
      return null;
  }
};

export const WidgetSettingsEditor: React.FC<{
  widget: DashboardWidgetConfig;
  devices: SmartDevice[];
  scenes: SmartScene[];
  onChange: (nextSettings: Record<string, unknown>) => void;
}> = ({ widget, devices, scenes, onChange }) => {
  const rooms = useMemo(() => getUniqueRooms(devices), [devices]);

  const toggleIdInList = (key: string, id: string) => {
    const current = asStringArray(widget.settings[key]);
    const next = current.includes(id) ? current.filter((x) => x !== id) : [...current, id];
    onChange({ ...widget.settings, [key]: next });
  };

  if (widget.type === 'smarthome_device') {
    return (
      <div className="space-y-2.5 text-xs">
        <label className="block space-y-1">
          <span className="text-slate-600">Устройство</span>
          <select
            value={asString(widget.settings.device_id)}
            onChange={(e) => onChange({ ...widget.settings, device_id: e.target.value })}
            className="w-full border border-slate-200 rounded-lg px-2 py-1.5 bg-white"
          >
            <option value="">— Выберите устройство —</option>
            {devices.map((d) => (
              <option key={d.id} value={d.id}>
                {d.name} {d.room ? `(${d.room})` : ''}
              </option>
            ))}
          </select>
        </label>
        <label className="flex items-center gap-2 cursor-pointer">
          <input
            type="checkbox"
            checked={asBool(widget.settings.show_brightness, true)}
            onChange={(e) => onChange({ ...widget.settings, show_brightness: e.target.checked })}
          />
          <span>Показывать яркость</span>
        </label>
      </div>
    );
  }

  if (widget.type === 'smarthome_room') {
    return (
      <div className="space-y-2.5 text-xs">
        <label className="block space-y-1">
          <span className="text-slate-600">Комната</span>
          <select
            value={asString(widget.settings.room)}
            onChange={(e) => onChange({ ...widget.settings, room: e.target.value })}
            className="w-full border border-slate-200 rounded-lg px-2 py-1.5 bg-white"
          >
            <option value="">Авто (первая комната)</option>
            {rooms.map((r) => (
              <option key={r} value={r}>
                {r}
              </option>
            ))}
          </select>
        </label>
        <label className="flex items-center gap-2 cursor-pointer">
          <input
            type="checkbox"
            checked={asBool(widget.settings.show_brightness, true)}
            onChange={(e) => onChange({ ...widget.settings, show_brightness: e.target.checked })}
          />
          <span>Показывать ползунки яркости</span>
        </label>
      </div>
    );
  }

  if (widget.type === 'smarthome_scenes') {
    const selected = asStringArray(widget.settings.scene_ids);
    return (
      <div className="space-y-2 text-xs">
        <div className="text-slate-600">
          Сцены (если ничего не отмечено — показываются все):
        </div>
        {scenes.length === 0 ? (
          <div className="text-slate-400">Сценарии отсутствуют</div>
        ) : (
          <div className="space-y-1 max-h-32 overflow-y-auto">
            {scenes.map((s) => (
              <label key={s.id} className="flex items-center gap-2 cursor-pointer">
                <input
                  type="checkbox"
                  checked={selected.includes(s.id)}
                  onChange={() => toggleIdInList('scene_ids', s.id)}
                />
                <span>{s.name}</span>
              </label>
            ))}
          </div>
        )}
      </div>
    );
  }

  if (widget.type === 'smarthome_sensors') {
    const selected = asStringArray(widget.settings.device_ids);
    return (
      <div className="space-y-2 text-xs">
        <div className="text-slate-600">
          Устройства с датчиками (если пусто — автоподхват всех):
        </div>
        {devices.length === 0 ? (
          <div className="text-slate-400">Устройства отсутствуют</div>
        ) : (
          <div className="space-y-1 max-h-32 overflow-y-auto">
            {devices.map((d) => (
              <label key={d.id} className="flex items-center gap-2 cursor-pointer">
                <input
                  type="checkbox"
                  checked={selected.includes(d.id)}
                  onChange={() => toggleIdInList('device_ids', d.id)}
                />
                <span>
                  {d.name} {d.room ? `(${d.room})` : ''}
                </span>
              </label>
            ))}
          </div>
        )}
      </div>
    );
  }

  if (widget.type === 'audio_volume') {
    return (
      <label className="flex items-center gap-2 text-xs cursor-pointer">
        <input
          type="checkbox"
          checked={asBool(widget.settings.show_route, false)}
          onChange={(e) => onChange({ ...widget.settings, show_route: e.target.checked })}
        />
        <span>Показывать выбор аудиовыхода</span>
      </label>
    );
  }

  if (widget.type === 'music_player') {
    return (
      <label className="flex items-center gap-2 text-xs cursor-pointer">
        <input
          type="checkbox"
          checked={asBool(widget.settings.show_radio_when_idle, true)}
          onChange={(e) =>
            onChange({ ...widget.settings, show_radio_when_idle: e.target.checked })
          }
        />
        <span>Показывать радио, когда ничего не играет</span>
      </label>
    );
  }

  if (widget.type === 'ai_command') {
    const prompts = asStringArray(widget.settings.quick_prompts).join('\n');
    return (
      <label className="block space-y-1 text-xs">
        <span className="text-slate-600">Быстрые команды (по одной на строку)</span>
        <textarea
          rows={3}
          value={prompts}
          onChange={(e) =>
            onChange({
              ...widget.settings,
              quick_prompts: e.target.value
                .split('\n')
                .map((s) => s.trim())
                .filter(Boolean),
            })
          }
          className="w-full border border-slate-200 rounded-lg px-2 py-1.5"
        />
      </label>
    );
  }

  return null;
};
