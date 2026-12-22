import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  Check,
  ChevronDown,
  ChevronUp,
  Cloud,
  Lightbulb,
  Pencil,
  Play,
  Plus,
  Power,
  Radio,
  RefreshCw,
  Search,
  Settings2,
  Trash2,
} from 'lucide-react';
import { api } from '../api';
import type {
  DiscoveredTuyaDevice,
  DpSchemaEntry,
  SceneAction,
  SmartDevice,
  SmartGateway,
  SmartRoom,
  SmartScene,
  TuyaCloudStatus,
} from '../types';

const DEVICE_TYPES = [
  { value: 'light', label: 'Свет' },
  { value: 'chandelier', label: 'Люстра' },
  { value: 'led_strip', label: 'Светодиодная лента' },
  { value: 'switch', label: 'Выключатель' },
  { value: 'socket', label: 'Розетка' },
  { value: 'sensor', label: 'Датчик' },
  { value: 'climate', label: 'Климат' },
  { value: 'curtain', label: 'Шторы' },
  { value: 'other', label: 'Другое' },
];

const RUS_NAME_RE = /^[а-яА-ЯёЁ ]+$/;
function isRussianName(v: string): boolean {
  const t = v.trim();
  return t.length > 0 && RUS_NAME_RE.test(t) && /[а-яА-ЯёЁ]/.test(t);
}

const COLOR_PRESETS = [
  { label: 'Тёплый', value: 'тёплый', swatch: '#f59e0b' },
  { label: 'Белый', value: 'белый', swatch: '#f8fafc' },
  { label: 'Красный', value: 'красный', swatch: '#ef4444' },
  { label: 'Зелёный', value: 'зелёный', swatch: '#22c55e' },
  { label: 'Синий', value: 'синий', swatch: '#3b82f6' },
  { label: 'Фиолетовый', value: 'фиолетовый', swatch: '#a855f7' },
];

const NO_ROOM_KEY = '__no_room__';

export type SmartHomeSection = 'devices' | 'scenes' | 'config';

interface SmartHomePageProps {
  section: SmartHomeSection;
  onDirtyChange?: (dirty: boolean) => void;
}

function formatScaledValue(raw: unknown, entry: DpSchemaEntry): string {
  if (typeof raw === 'boolean') return raw ? 'Да' : 'Нет';
  if (typeof raw === 'number') {
    const scale = entry.scale ?? 0;
    const val = scale > 0 ? raw / 10 ** scale : raw;
    const num = scale > 0 ? val.toFixed(scale) : String(val);
    return entry.unit ? `${num} ${entry.unit}` : num;
  }
  if (raw === null || raw === undefined) return '—';
  return String(raw);
}

function dpLabel(dpId: string, entry: DpSchemaEntry): string {
  return entry.code || `DP ${dpId}`;
}

export const SmartHomePage: React.FC<SmartHomePageProps> = ({ section, onDirtyChange }) => {
  const [devices, setDevices] = useState<SmartDevice[]>([]);
  const [rooms, setRooms] = useState<SmartRoom[]>([]);
  const [newRoomName, setNewRoomName] = useState('');
  const [gateways, setGateways] = useState<SmartGateway[]>([]);
  const [discovered, setDiscovered] = useState<DiscoveredTuyaDevice[]>([]);
  const [scenes, setScenes] = useState<SmartScene[]>([]);
  const [cloud, setCloud] = useState<TuyaCloudStatus | null>(null);
  const [pairing, setPairing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  // Filters & room view
  const [selectedRoom, setSelectedRoom] = useState<string>('all');
  const [searchQuery, setSearchQuery] = useState('');
  const [expandedRawDp, setExpandedRawDp] = useState<Record<string, boolean>>({});
  const [rawDpInputs, setRawDpInputs] = useState<Record<string, { key: string; val: string }>>({});

  // Device edit form (strictly for already discovered/paired devices)
  const [editingDev, setEditingDev] = useState<SmartDevice | null>(null);
  const [devName, setDevName] = useState('');
  const [devRoom, setDevRoom] = useState('');
  const [devCategory, setDevCategory] = useState('switch');
  const [devAliases, setDevAliases] = useState('');

  // Gateway form
  const [gwForm, setGwForm] = useState({
    gw_id: '',
    name: '',
    ip: '',
    version: '3.5',
    local_key: '',
    is_gateway: false,
  });

  // Cloud form
  const [cloudForm, setCloudForm] = useState({ client_id: '', secret: '', region: 'eu' });

  // Multi-action Scene builder (supports create & edit)
  const [editingSceneId, setEditingSceneId] = useState<string | null>(null);
  const [sceneName, setSceneName] = useState('');
  const [sceneAliases, setSceneAliases] = useState('');
  const [sceneActions, setSceneActions] = useState<SceneAction[]>([]);

  const wsRef = useRef<WebSocket | null>(null);

  const loadAll = useCallback(async () => {
    try {
      const [devs, rms, gws, disc, sc, cl] = await Promise.all([
        api.shDevices(),
        api.shRooms(),
        api.shGateways(),
        api.shDiscovered(),
        api.shScenes(),
        api.shCloudStatus(),
      ]);
      setDevices(devs.devices);
      setRooms(rms.rooms);
      setGateways(gws.gateways);
      setDiscovered(disc.devices);
      setScenes(sc.scenes);
      setCloud(cl);
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Ошибка загрузки умного дома');
    }
  }, []);

  // Live updates via WebSocket /api/events + infrequent fallback polling
  useEffect(() => {
    void loadAll();
    const fallbackTimer = window.setInterval(() => {
      void loadAll();
    }, 30000);

    let closedByCleanup = false;
    let reconnectTimer: number | null = null;

    const connectWs = () => {
      if (closedByCleanup) return;
      const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
      const ws = new WebSocket(`${proto}//${window.location.host}/api/events`);
      wsRef.current = ws;
      ws.onmessage = (ev) => {
        try {
          const msg = JSON.parse(String(ev.data)) as { event?: string; type?: string };
          const name = msg.event || msg.type || '';
          if (name.startsWith('smarthome_')) {
            void loadAll();
          }
        } catch {
          void loadAll();
        }
      };
      ws.onclose = () => {
        if (closedByCleanup) return;
        reconnectTimer = window.setTimeout(connectWs, 3000);
      };
    };

    connectWs();

    return () => {
      closedByCleanup = true;
      window.clearInterval(fallbackTimer);
      if (reconnectTimer !== null) window.clearTimeout(reconnectTimer);
      wsRef.current?.close();
      wsRef.current = null;
    };
  }, [loadAll]);

  useEffect(() => {
    if (!onDirtyChange) return;
    const isDirty = Boolean(
      gwForm.gw_id ||
        gwForm.ip ||
        gwForm.name ||
        gwForm.local_key ||
        cloudForm.client_id ||
        cloudForm.secret
    );
    onDirtyChange(isDirty);
    return () => onDirtyChange(false);
  }, [gwForm, cloudForm, onDirtyChange]);

  // Optimistic update helper with automatic rollback on error
  const runOptimistic = async (
    updater: (prev: SmartDevice[]) => SmartDevice[],
    action: () => Promise<unknown>,
    errPrefix: string
  ) => {
    setError(null);
    let snapshot: SmartDevice[] = [];
    setDevices((prev) => {
      snapshot = prev;
      return updater(prev);
    });
    try {
      await action();
    } catch (e) {
      setDevices(snapshot);
      setError(`${errPrefix}: ${e instanceof Error ? e.message : 'команда отклонена'}`);
    }
  };

  const handleSetPower = (d: SmartDevice, on: boolean) =>
    runOptimistic(
      (prev) =>
        prev.map((item) =>
          item.id === d.id
            ? {
                ...item,
                state: { ...item.state, power: on },
                dps: { ...(item.dps ?? {}), [d.power_dp]: on },
              }
            : item
        ),
      () => api.shSetPower(d.id, on),
      `Не удалось переключить «${d.name}»`
    );

  const handleSetBrightness = (d: SmartDevice, pct: number) =>
    runOptimistic(
      (prev) =>
        prev.map((item) =>
          item.id === d.id
            ? { ...item, state: { ...item.state, brightness_pct: pct } }
            : item
        ),
      () => api.shSetBrightness(d.id, pct),
      `Не удалось изменить яркость «${d.name}»`
    );

  const handleSetColor = (d: SmartDevice, color: string) =>
    runOptimistic(
      (prev) => prev,
      () => api.shSetColor(d.id, color),
      `Не удалось изменить цвет «${d.name}»`
    );

  const handleSetDp = (d: SmartDevice, dpId: string, value: unknown) =>
    runOptimistic(
      (prev) =>
        prev.map((item) =>
          item.id === d.id
            ? {
                ...item,
                dps: { ...(item.dps ?? {}), [dpId]: value },
                state:
                  dpId === item.power_dp && typeof value === 'boolean'
                    ? { ...item.state, power: value }
                    : item.state,
              }
            : item
        ),
      () => api.shSetDps(d.id, { [dpId]: value }),
      `Не удалось обновить DP ${dpId} для «${d.name}»`
    );

  const handleRoomPower = async (roomKey: string, targetDevices: SmartDevice[], on: boolean) => {
    const controllable = targetDevices.filter((d) => d.capabilities.power);
    if (controllable.length === 0) return;
    setError(null);
    const snapshot = devices;
    const ids = new Set(controllable.map((d) => d.id));
    setDevices((prev) =>
      prev.map((item) =>
        ids.has(item.id)
          ? {
              ...item,
              state: { ...item.state, power: on },
              dps: { ...(item.dps ?? {}), [item.power_dp]: on },
            }
          : item
      )
    );
    const results = await Promise.allSettled(controllable.map((d) => api.shSetPower(d.id, on)));
    const failed = results.filter((r) => r.status === 'rejected').length;
    if (failed > 0) {
      setDevices(snapshot);
      const roomLabel = roomKey === NO_ROOM_KEY ? 'Без комнаты' : roomKey;
      setError(`Не удалось переключить ${failed} из ${controllable.length} устройств (${roomLabel})`);
      void loadAll();
    }
  };

  const startEditDevice = (d: SmartDevice) => {
    setEditingDev(d);
    setDevName(d.name);
    setDevRoom(d.room);
    setDevCategory(DEVICE_TYPES.some((t) => t.value === d.category) ? d.category : 'other');
    setDevAliases(d.aliases.join(', '));
  };

  const saveDeviceConfig = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!editingDev) return;
    if (!isRussianName(devName)) {
      setError('Название устройства должно содержать только русские буквы и пробелы');
      return;
    }
    setError(null);
    try {
      await api.shSaveDevice({
        id: editingDev.id,
        gw_id: editingDev.gw_id,
        cid: editingDev.cid,
        name: devName.trim(),
        room: devRoom.trim(),
        aliases: devAliases
          .split(',')
          .map((s) => s.trim())
          .filter(Boolean),
        category: devCategory,
        power_dp: editingDev.power_dp,
        configured: true,
      });
      setEditingDev(null);
      setNotice('Устройство сохранено');
      await loadAll();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Ошибка сохранения устройства');
    }
  };

  const handleCreateRoom = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!isRussianName(newRoomName)) {
      setError('Название комнаты должно содержать только русские буквы и пробелы');
      return;
    }
    setError(null);
    try {
      await api.shCreateRoom(newRoomName.trim());
      setNewRoomName('');
      setNotice('Комната добавлена');
      await loadAll();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Ошибка создания комнаты');
    }
  };

  const saveGateway = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    try {
      await api.shSaveGateway(gwForm);
      setGwForm({ gw_id: '', name: '', ip: '', version: '3.5', local_key: '', is_gateway: false });
      setNotice('Шлюз/устройство сохранено');
      await loadAll();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Ошибка сохранения шлюза');
    }
  };

  const saveCloud = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    try {
      await api.shCloudConfig(cloudForm);
      setCloudForm({ client_id: '', secret: '', region: cloudForm.region });
      setNotice('Ключи Tuya Cloud сохранены');
      await loadAll();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Ошибка сохранения ключей Tuya Cloud');
    }
  };

  const togglePairing = async () => {
    try {
      const next = !pairing;
      await api.shSetPairing(next);
      setPairing(next);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Ошибка режима сопряжения');
    }
  };

  // Multi-action scene helpers
  const resetSceneForm = () => {
    setEditingSceneId(null);
    setSceneName('');
    setSceneAliases('');
    setSceneActions([]);
  };

  const startEditScene = (s: SmartScene) => {
    setEditingSceneId(s.id);
    setSceneName(s.name);
    setSceneAliases(s.aliases.join(', '));
    setSceneActions(s.actions.map((a) => ({ ...a })));
  };

  const addSceneActionRow = () => {
    const firstId = devices[0]?.id ?? '';
    setSceneActions((prev) => [...prev, { device_id: firstId, power: true }]);
  };

  const updateSceneAction = (idx: number, patch: Partial<SceneAction>) => {
    setSceneActions((prev) => prev.map((a, i) => (i === idx ? { ...a, ...patch } : a)));
  };

  const removeSceneAction = (idx: number) => {
    setSceneActions((prev) => prev.filter((_, i) => i !== idx));
  };

  const saveScene = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    const validActions = sceneActions.filter((a) => Boolean(a.device_id));
    if (validActions.length === 0) {
      setError('Добавьте хотя бы одно действие в сценарий');
      return;
    }
    try {
      await api.shSaveScene({
        id: editingSceneId ?? undefined,
        name: sceneName.trim(),
        aliases: sceneAliases
          .split(',')
          .map((s) => s.trim())
          .filter(Boolean),
        actions: validActions,
      });
      setNotice(editingSceneId ? 'Сценарий обновлён' : 'Сценарий создан');
      resetSceneForm();
      await loadAll();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Ошибка сохранения сценария');
    }
  };

  const unconfiguredDevices = useMemo(
    () => devices.filter((d) => !d.configured),
    [devices]
  );

  const roomKeys = useMemo(() => {
    const set = new Set<string>();
    for (const d of devices) {
      set.add(d.room.trim() || NO_ROOM_KEY);
    }
    return Array.from(set).sort((a, b) => {
      if (a === NO_ROOM_KEY) return 1;
      if (b === NO_ROOM_KEY) return -1;
      return a.localeCompare(b, 'ru');
    });
  }, [devices]);

  const filteredDevices = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    return devices.filter((d) => {
      const rKey = d.room.trim() || NO_ROOM_KEY;
      if (selectedRoom !== 'all' && rKey !== selectedRoom) return false;
      if (!q) return true;
      return (
        d.name.toLowerCase().includes(q) ||
        d.room.toLowerCase().includes(q) ||
        d.category.toLowerCase().includes(q) ||
        d.aliases.some((a) => a.toLowerCase().includes(q))
      );
    });
  }, [devices, selectedRoom, searchQuery]);

  const groupedDevices = useMemo(() => {
    const map = new Map<string, SmartDevice[]>();
    for (const d of filteredDevices) {
      const key = d.room.trim() || NO_ROOM_KEY;
      const list = map.get(key) ?? [];
      list.push(d);
      map.set(key, list);
    }
    return Array.from(map.entries()).sort(([a], [b]) => {
      if (a === NO_ROOM_KEY) return 1;
      if (b === NO_ROOM_KEY) return -1;
      return a.localeCompare(b, 'ru');
    });
  }, [filteredDevices]);

  const renderSchemaControls = (d: SmartDevice) => {
    const schema = d.dp_schema ?? {};
    const dps = d.dps ?? {};
    const entries = Object.entries(schema);
    if (entries.length === 0) return null;

    const rwEntries = entries.filter(([, meta]) => meta.mode !== 'ro' && meta.code !== 'switch_led' && meta.code !== 'switch_1');
    const roEntries = entries.filter(([, meta]) => meta.mode === 'ro');

    return (
      <div className="space-y-2 pt-2 border-t border-slate-200/70">
        {roEntries.length > 0 && (
          <div className="flex flex-wrap gap-1.5">
            {roEntries.map(([dpId, meta]) => (
              <div
                key={dpId}
                className="px-2 py-1 rounded bg-white border border-slate-200 text-[11px] text-slate-700 tabular-nums"
              >
                <span className="text-slate-500">{dpLabel(dpId, meta)}:</span>{' '}
                <span className="font-medium text-slate-900">
                  {formatScaledValue(dps[dpId], meta)}
                </span>
              </div>
            ))}
          </div>
        )}

        {rwEntries.length > 0 && (
          <div className="space-y-2">
            {rwEntries.map(([dpId, meta]) => {
              if (dpId === d.power_dp) return null;
              if (meta.code === 'bright_value_v2' && d.capabilities.brightness) return null;
              const current = dps[dpId];
              const type = (meta.type ?? '').toLowerCase();

              if (type === 'boolean') {
                const active = current === true;
                return (
                  <div key={dpId} className="flex items-center justify-between text-xs">
                    <span className="text-slate-600">{dpLabel(dpId, meta)}</span>
                    <button
                      type="button"
                      onClick={() => void handleSetDp(d, dpId, !active)}
                      className={`px-2.5 py-1 rounded text-[11px] font-medium cursor-pointer ${
                        active
                          ? 'bg-emerald-600 text-white'
                          : 'bg-slate-200 text-slate-700 hover:bg-slate-300'
                      }`}
                    >
                      {active ? 'Вкл' : 'Выкл'}
                    </button>
                  </div>
                );
              }

              if (type === 'integer') {
                const min = meta.min ?? 0;
                const max = meta.max ?? 100;
                const numVal = typeof current === 'number' ? current : min;
                return (
                  <div key={dpId} className="space-y-1 text-xs">
                    <div className="flex justify-between text-slate-600">
                      <span>{dpLabel(dpId, meta)}</span>
                      <span className="font-mono tabular-nums text-slate-900">
                        {formatScaledValue(numVal, meta)}
                      </span>
                    </div>
                    <input
                      type="range"
                      min={min}
                      max={max}
                      defaultValue={numVal}
                      onMouseUp={(e) =>
                        void handleSetDp(d, dpId, Number((e.target as HTMLInputElement).value))
                      }
                      onTouchEnd={(e) =>
                        void handleSetDp(d, dpId, Number((e.target as HTMLInputElement).value))
                      }
                      className="w-full accent-slate-900 cursor-pointer"
                    />
                  </div>
                );
              }

              if (type === 'enum' && Array.isArray(meta.range) && meta.range.length > 0) {
                return (
                  <div key={dpId} className="flex items-center justify-between gap-2 text-xs">
                    <span className="text-slate-600">{dpLabel(dpId, meta)}</span>
                    <select
                      value={typeof current === 'string' ? current : meta.range[0]}
                      onChange={(e) => void handleSetDp(d, dpId, e.target.value)}
                      className="px-2 py-1 border border-slate-200 rounded bg-white text-[11px]"
                    >
                      {meta.range.map((opt) => (
                        <option key={opt} value={opt}>
                          {opt}
                        </option>
                      ))}
                    </select>
                  </div>
                );
              }

              return (
                <div key={dpId} className="flex items-center justify-between text-xs">
                  <span className="text-slate-600">{dpLabel(dpId, meta)}</span>
                  <span className="font-mono text-[11px] text-slate-800">
                    {current === undefined ? '—' : String(current)}
                  </span>
                </div>
              );
            })}
          </div>
        )}
      </div>
    );
  };

  const renderRawDpEditor = (d: SmartDevice) => {
    const isOpen = Boolean(expandedRawDp[d.id]);
    const dps = d.dps ?? {};
    const draft = rawDpInputs[d.id] ?? { key: d.power_dp || '1', val: '' };

    const sendRaw = (e: React.FormEvent) => {
      e.preventDefault();
      const k = draft.key.trim();
      const raw = draft.val.trim();
      if (!k || !raw) return;
      let parsed: unknown = raw;
      if (raw === 'true') parsed = true;
      else if (raw === 'false') parsed = false;
      else if (!Number.isNaN(Number(raw))) parsed = Number(raw);
      void handleSetDp(d, k, parsed);
    };

    return (
      <div className="pt-2 border-t border-slate-200/70">
        <button
          type="button"
          onClick={() => setExpandedRawDp((prev) => ({ ...prev, [d.id]: !isOpen }))}
          className="text-[11px] text-slate-500 hover:text-slate-800 inline-flex items-center gap-1 cursor-pointer"
        >
          {isOpen ? <ChevronUp className="w-3 h-3" /> : <ChevronDown className="w-3 h-3" />}
          Сырые DP ({Object.keys(dps).length})
        </button>
        {isOpen && (
          <div className="mt-2 space-y-2">
            {Object.keys(dps).length > 0 && (
              <div className="text-[11px] font-mono bg-white border border-slate-200 rounded p-2 space-y-0.5">
                {Object.entries(dps).map(([k, v]) => (
                  <div key={k} className="flex justify-between">
                    <span className="text-slate-500">DP {k}</span>
                    <span className="text-slate-900">{JSON.stringify(v)}</span>
                  </div>
                ))}
              </div>
            )}
            <form onSubmit={sendRaw} className="flex gap-1.5">
              <input
                type="text"
                value={draft.key}
                onChange={(e) =>
                  setRawDpInputs((prev) => ({
                    ...prev,
                    [d.id]: { ...draft, key: e.target.value },
                  }))
                }
                placeholder="DP ID"
                className="w-16 px-2 py-1 border border-slate-200 rounded text-[11px] bg-white"
              />
              <input
                type="text"
                value={draft.val}
                onChange={(e) =>
                  setRawDpInputs((prev) => ({
                    ...prev,
                    [d.id]: { ...draft, val: e.target.value },
                  }))
                }
                placeholder="true / false / 100 / text"
                className="flex-1 px-2 py-1 border border-slate-200 rounded text-[11px] bg-white"
              />
              <button
                type="submit"
                className="px-2.5 py-1 bg-slate-900 text-white rounded text-[11px] cursor-pointer"
              >
                Отпр.
              </button>
            </form>
          </div>
        )}
      </div>
    );
  };

  return (
    <div className="space-y-4">
      {error && (
        <div className="p-3 rounded-lg bg-rose-50 border border-rose-200 text-rose-700 text-xs flex justify-between items-center gap-2">
          <span>{error}</span>
          <button
            type="button"
            onClick={() => setError(null)}
            className="text-rose-600 hover:text-rose-800 cursor-pointer"
          >
            Закрыть
          </button>
        </div>
      )}
      {notice && (
        <div className="p-3 rounded-lg bg-emerald-50 border border-emerald-200 text-emerald-700 text-xs flex justify-between items-center gap-2">
          <span>{notice}</span>
          <button
            type="button"
            onClick={() => setNotice(null)}
            className="text-emerald-600 hover:text-emerald-800 cursor-pointer"
          >
            Закрыть
          </button>
        </div>
      )}

      {/* Unconfigured devices banner */}
      {section === 'devices' && unconfiguredDevices.length > 0 && (
        <div className="bg-amber-50 border border-amber-200 rounded-xl p-4 space-y-3">
          <div>
            <h3 className="text-sm text-amber-900">
              Обнаружены новые устройства ({unconfiguredDevices.length})
            </h3>
            <p className="text-xs text-amber-700">
              Задайте понятное имя, комнату и алиасы для голосового управления.
            </p>
          </div>
          <div className="flex flex-wrap gap-2">
            {unconfiguredDevices.map((d) => (
              <button
                key={d.id}
                type="button"
                onClick={() => startEditDevice(d)}
                className="px-3 py-1.5 bg-white border border-amber-300 rounded-lg text-xs font-medium text-amber-900 hover:bg-amber-100 flex items-center gap-1.5 cursor-pointer"
              >
                <Settings2 className="w-3.5 h-3.5" />
                Настроить: {d.name} ({d.cid ? `Zigbee ${d.cid.slice(-4)}` : 'Wi-Fi'})
              </button>
            ))}
          </div>
        </div>
      )}

      {/* Inline device edit form (only for existing devices) */}
      {section === 'devices' && editingDev && (
        <form
          onSubmit={saveDeviceConfig}
          className="bg-white border border-slate-200 rounded-xl p-4 space-y-3"
        >
          <div className="flex items-center justify-between">
            <h3 className="text-sm">Настройка устройства ({editingDev.name})</h3>
            <button
              type="button"
              onClick={() => setEditingDev(null)}
              className="text-xs text-slate-500 hover:text-slate-700 cursor-pointer"
            >
              Отмена
            </button>
          </div>

          <div className="grid grid-cols-1 md:grid-cols-4 gap-3">
            <input
              type="text"
              value={devName}
              onChange={(e) => setDevName(e.target.value)}
              placeholder="Название (только русские буквы)"
              className="px-3 py-2 border border-slate-200 rounded-lg text-xs"
              required
            />
            <select
              value={devCategory}
              onChange={(e) => setDevCategory(e.target.value)}
              className="px-3 py-2 border border-slate-200 rounded-lg text-xs bg-white"
            >
              {DEVICE_TYPES.map((t) => (
                <option key={t.value} value={t.value}>
                  {t.label}
                </option>
              ))}
            </select>
            <select
              value={devRoom}
              onChange={(e) => setDevRoom(e.target.value)}
              className="px-3 py-2 border border-slate-200 rounded-lg text-xs bg-white"
            >
              <option value="">Без комнаты</option>
              {rooms.map((r) => (
                <option key={r.id} value={r.name}>
                  {r.name}
                </option>
              ))}
              {devRoom && !rooms.some((r) => r.name === devRoom) && (
                <option value={devRoom}>{devRoom}</option>
              )}
            </select>
            <input
              type="text"
              value={devAliases}
              onChange={(e) => setDevAliases(e.target.value)}
              placeholder="Алиасы через запятую (свет, люстра)"
              className="px-3 py-2 border border-slate-200 rounded-lg text-xs"
            />
          </div>

          <button
            type="submit"
            className="px-4 py-2 bg-slate-900 text-white rounded-lg text-xs font-medium hover:bg-slate-800 inline-flex items-center gap-1.5 cursor-pointer"
          >
            <Check className="w-3.5 h-3.5" />
            Сохранить
          </button>
        </form>
      )}

      {/* Rooms management */}
      {section === 'devices' && (
        <section className="bg-white border border-slate-200 rounded-xl p-4 space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h2 className="text-sm">Комнаты</h2>
              <p className="text-xs text-slate-500">
                Создавайте комнаты заранее — колонка сможет управлять ими одной командой
              </p>
            </div>
            <button
              type="button"
              onClick={() =>
                void api
                  .shPowerAll(false)
                  .then((r) => {
                    setNotice(`Выключено устройств: ${r.count}`);
                    return loadAll();
                  })
                  .catch((e) => setError(e.message))
              }
              className="px-3 py-1.5 rounded-lg text-xs font-medium bg-slate-100 text-slate-800 hover:bg-slate-200 cursor-pointer"
            >
              Выключить всё в доме
            </button>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            {rooms.map((r) => (
              <div
                key={r.id}
                className="flex items-center gap-1.5 px-2.5 py-1 border border-slate-200 rounded-lg bg-slate-50 text-xs"
              >
                <span className="font-medium text-slate-800">{r.name}</span>
                <button
                  type="button"
                  onClick={() =>
                    void api
                      .shRoomPower(r.name, false)
                      .then(() => loadAll())
                      .catch((e) => setError(e.message))
                  }
                  className="text-[11px] text-slate-500 hover:text-slate-900 px-1 cursor-pointer"
                  title="Выключить комнату"
                >
                  Выкл
                </button>
                <button
                  type="button"
                  onClick={() => {
                    if (window.confirm(`Удалить комнату «${r.name}»?`)) {
                      void api
                        .shDeleteRoom(r.id)
                        .then(loadAll)
                        .catch((e) => setError(e.message));
                    }
                  }}
                  className="text-slate-400 hover:text-rose-600 cursor-pointer"
                >
                  <Trash2 className="w-3 h-3" />
                </button>
              </div>
            ))}
            <form onSubmit={handleCreateRoom} className="flex items-center gap-1.5">
              <input
                type="text"
                value={newRoomName}
                onChange={(e) => setNewRoomName(e.target.value)}
                placeholder="Новая комната (рус. буквы)"
                className="px-2.5 py-1 border border-slate-200 rounded-lg text-xs"
              />
              <button
                type="submit"
                className="px-2.5 py-1 bg-slate-900 text-white rounded-lg text-xs font-medium hover:bg-slate-800 inline-flex items-center gap-1 cursor-pointer"
              >
                <Plus className="w-3 h-3" />
                Добавить
              </button>
            </form>
          </div>
        </section>
      )}

      {/* Devices grouped by room */}
      {section === 'devices' && (
        <section className="bg-white border border-slate-200 rounded-xl p-4 space-y-4">
          <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-3">
            <div>
              <h2 className="text-sm">Устройства</h2>
              <p className="text-xs text-slate-500">
                Живые обновления по WebSocket, локальное управление без задержек облака
              </p>
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                onClick={togglePairing}
                className={`px-3 py-1.5 rounded-lg text-xs font-medium border flex items-center gap-1.5 cursor-pointer ${
                  pairing
                    ? 'bg-emerald-600 text-white border-emerald-600'
                    : 'bg-white text-slate-700 border-slate-200 hover:bg-slate-50'
                }`}
              >
                <Radio className="w-3.5 h-3.5" />
                {pairing ? 'Ожидание...' : 'Сопряжение'}
              </button>
              <button
                type="button"
                onClick={() => void loadAll()}
                className="p-1.5 border border-slate-200 rounded-lg hover:bg-slate-50 text-slate-600 cursor-pointer"
                title="Обновить"
              >
                <RefreshCw className="w-4 h-4" />
              </button>
            </div>
          </div>

          {/* Search & room switcher */}
          {devices.length > 0 && (
            <div className="flex flex-col sm:flex-row gap-2 sm:items-center justify-between">
              <div className="flex flex-wrap gap-1.5">
                <button
                  type="button"
                  onClick={() => setSelectedRoom('all')}
                  className={`px-2.5 py-1 rounded-lg text-xs border cursor-pointer ${
                    selectedRoom === 'all'
                      ? 'bg-slate-900 text-white border-slate-900'
                      : 'bg-white text-slate-600 border-slate-200 hover:bg-slate-50'
                  }`}
                >
                  Все ({devices.length})
                </button>
                {roomKeys.map((rk) => (
                  <button
                    key={rk}
                    type="button"
                    onClick={() => setSelectedRoom(rk)}
                    className={`px-2.5 py-1 rounded-lg text-xs border cursor-pointer ${
                      selectedRoom === rk
                        ? 'bg-slate-900 text-white border-slate-900'
                        : 'bg-white text-slate-600 border-slate-200 hover:bg-slate-50'
                    }`}
                  >
                    {rk === NO_ROOM_KEY ? 'Без комнаты' : rk}
                  </button>
                ))}
              </div>
              <div className="relative w-full sm:w-56">
                <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2" />
                <input
                  type="text"
                  value={searchQuery}
                  onChange={(e) => setSearchQuery(e.target.value)}
                  placeholder="Поиск по имени или алиасу"
                  className="w-full pl-8 pr-3 py-1.5 border border-slate-200 rounded-lg text-xs"
                />
              </div>
            </div>
          )}

          {groupedDevices.length === 0 ? (
            <p className="text-xs text-slate-500 py-4 text-center">
              {devices.length === 0
                ? 'Устройства пока не добавлены. Настройте Zigbee-хаб во вкладке «Конфигурация» и включите сопряжение.'
                : 'Ничего не найдено по выбранным фильтрам.'}
            </p>
          ) : (
            <div className="space-y-5">
              {groupedDevices.map(([roomKey, roomDevices]) => {
                const controllable = roomDevices.filter((d) => d.capabilities.power);
                return (
                  <div key={roomKey} className="space-y-2.5">
                    <div className="flex items-center justify-between gap-2 pb-1.5 border-b border-slate-100">
                      <h3 className="text-xs uppercase tracking-wider text-slate-500">
                        {roomKey === NO_ROOM_KEY ? 'Без комнаты' : roomKey} ({roomDevices.length})
                      </h3>
                      {controllable.length > 0 && (
                        <div className="flex items-center gap-1.5">
                          <button
                            type="button"
                            onClick={() => void handleRoomPower(roomKey, roomDevices, true)}
                            className="px-2 py-1 text-[11px] rounded border border-slate-200 bg-white hover:bg-emerald-50 hover:text-emerald-700 hover:border-emerald-200 cursor-pointer"
                          >
                            Вкл все
                          </button>
                          <button
                            type="button"
                            onClick={() => void handleRoomPower(roomKey, roomDevices, false)}
                            className="px-2 py-1 text-[11px] rounded border border-slate-200 bg-white hover:bg-slate-100 text-slate-600 cursor-pointer"
                          >
                            Выкл все
                          </button>
                        </div>
                      )}
                    </div>

                    <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
                      {roomDevices.map((d) => {
                        const isOn = d.state.power === true;
                        const hasSchema = Boolean(
                          d.dp_schema && Object.keys(d.dp_schema).length > 0
                        );
                        return (
                          <div
                            key={d.id}
                            className="border border-slate-200 rounded-xl p-3.5 space-y-3 bg-slate-50/40"
                          >
                            <div className="flex items-start justify-between gap-2">
                              <div>
                                <div className="text-sm font-medium text-slate-900">{d.name}</div>
                                <div className="text-[11px] text-slate-500 mt-0.5">
                                  {d.online ? 'В сети' : 'Не в сети'} · {d.type_label || d.category}
                                  {d.aliases.length > 0 ? ` · ${d.aliases.join(', ')}` : ''}
                                </div>
                              </div>

                              <div className="flex items-center gap-1.5">
                                {d.capabilities.power && (
                                  <button
                                    type="button"
                                    onClick={() => void handleSetPower(d, !isOn)}
                                    className={`px-2.5 py-1.5 rounded-lg text-xs font-medium inline-flex items-center gap-1 cursor-pointer ${
                                      isOn
                                        ? 'bg-emerald-600 text-white hover:bg-emerald-700'
                                        : 'bg-slate-200 text-slate-700 hover:bg-slate-300'
                                    }`}
                                  >
                                    <Power className="w-3.5 h-3.5" />
                                    {isOn ? 'Вкл' : 'Выкл'}
                                  </button>
                                )}
                                <button
                                  type="button"
                                  onClick={() => startEditDevice(d)}
                                  className="p-1.5 text-slate-500 hover:text-slate-800 cursor-pointer"
                                  title="Настроить"
                                >
                                  <Settings2 className="w-4 h-4" />
                                </button>
                                <button
                                  type="button"
                                  onClick={() => {
                                    if (window.confirm(`Удалить устройство «${d.name}»?`)) {
                                      api
                                        .shDeleteDevice(d.id)
                                        .then(loadAll)
                                        .catch((e) => setError(e.message));
                                    }
                                  }}
                                  className="p-1.5 text-slate-400 hover:text-rose-600 cursor-pointer"
                                  title="Удалить"
                                >
                                  <Trash2 className="w-4 h-4" />
                                </button>
                              </div>
                            </div>

                            {d.capabilities.brightness && (
                              <div className="flex items-center gap-2 text-xs text-slate-600">
                                <Lightbulb className="w-3.5 h-3.5 shrink-0" />
                                <span>Яркость</span>
                                <input
                                  type="range"
                                  min={1}
                                  max={100}
                                  value={d.state.brightness_pct ?? 50}
                                  onChange={(e) => {
                                    const val = Number(e.target.value);
                                    setDevices((prev) =>
                                      prev.map((item) =>
                                        item.id === d.id
                                          ? {
                                              ...item,
                                              state: { ...item.state, brightness_pct: val },
                                            }
                                          : item
                                      )
                                    );
                                  }}
                                  onMouseUp={(e) =>
                                    void handleSetBrightness(
                                      d,
                                      Number((e.target as HTMLInputElement).value)
                                    )
                                  }
                                  onTouchEnd={(e) =>
                                    void handleSetBrightness(
                                      d,
                                      Number((e.target as HTMLInputElement).value)
                                    )
                                  }
                                  className="w-full accent-slate-900 cursor-pointer"
                                />
                                <span className="text-[11px] font-mono tabular-nums w-8 text-right">
                                  {d.state.brightness_pct ?? 50}%
                                </span>
                              </div>
                            )}

                            {d.capabilities.color && (
                              <div className="flex items-center gap-1.5 flex-wrap">
                                {COLOR_PRESETS.map((c) => (
                                  <button
                                    key={c.value}
                                    type="button"
                                    onClick={() => void handleSetColor(d, c.value)}
                                    className="px-2 py-1 border border-slate-200 rounded text-[11px] bg-white hover:bg-slate-100 flex items-center gap-1 cursor-pointer"
                                  >
                                    <span
                                      className="w-2.5 h-2.5 rounded-full border border-slate-300"
                                      style={{ backgroundColor: c.swatch }}
                                    />
                                    {c.label}
                                  </button>
                                ))}
                              </div>
                            )}

                            {hasSchema ? renderSchemaControls(d) : renderRawDpEditor(d)}
                          </div>
                        );
                      })}
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </section>
      )}

      {/* Multi-action Scenes builder */}
      {section === 'scenes' && (
        <section className="bg-white border border-slate-200 rounded-xl p-4 space-y-4">
          <div>
            <h2 className="text-sm">Сценарии</h2>
            <p className="text-xs text-slate-500">
              Многошаговые сценарии: ассистент ИИ активирует их по названию или алиасу
            </p>
          </div>

          {scenes.length > 0 && (
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
              {scenes.map((s) => (
                <div
                  key={s.id}
                  className="flex items-center justify-between gap-2 px-3 py-2.5 border border-slate-200 rounded-lg bg-slate-50"
                >
                  <div className="min-w-0">
                    <button
                      type="button"
                      onClick={() =>
                        api
                          .shActivateScene(s.id)
                          .then(() => setNotice(`Сценарий «${s.name}» запущен`))
                          .catch((e) => setError(e.message))
                      }
                      className="text-xs font-medium text-slate-900 inline-flex items-center gap-1.5 hover:text-emerald-700 cursor-pointer"
                    >
                      <Play className="w-3.5 h-3.5 shrink-0" />
                      <span className="truncate">{s.name}</span>
                    </button>
                    <div className="text-[11px] text-slate-500 mt-0.5 truncate">
                      Действий: {s.actions.length}
                      {s.aliases.length > 0 ? ` · ${s.aliases.join(', ')}` : ''}
                    </div>
                  </div>
                  <div className="flex items-center gap-1 shrink-0">
                    <button
                      type="button"
                      onClick={() => startEditScene(s)}
                      className="p-1 text-slate-500 hover:text-slate-900 cursor-pointer"
                      title="Редактировать"
                    >
                      <Pencil className="w-3.5 h-3.5" />
                    </button>
                    <button
                      type="button"
                      onClick={() => {
                        if (window.confirm(`Удалить сценарий «${s.name}»?`)) {
                          api
                            .shDeleteScene(s.id)
                            .then(loadAll)
                            .catch((e) => setError(e.message));
                        }
                      }}
                      className="p-1 text-slate-400 hover:text-rose-600 cursor-pointer"
                      title="Удалить"
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                  </div>
                </div>
              ))}
            </div>
          )}

          <form onSubmit={saveScene} className="space-y-3 pt-3 border-t border-slate-100">
            <div className="flex items-center justify-between">
              <h3 className="text-xs uppercase tracking-wider text-slate-500">
                {editingSceneId ? 'Редактирование сценария' : 'Новый сценарий'}
              </h3>
              {editingSceneId && (
                <button
                  type="button"
                  onClick={resetSceneForm}
                  className="text-xs text-slate-500 hover:text-slate-800 cursor-pointer"
                >
                  Отмена
                </button>
              )}
            </div>

            <div className="grid grid-cols-1 md:grid-cols-2 gap-2">
              <input
                type="text"
                value={sceneName}
                onChange={(e) => setSceneName(e.target.value)}
                placeholder="Название (напр. Я ушёл)"
                className="px-3 py-1.5 border border-slate-200 rounded-lg text-xs"
                required
              />
              <input
                type="text"
                value={sceneAliases}
                onChange={(e) => setSceneAliases(e.target.value)}
                placeholder="Алиасы через запятую (ухожу, пока)"
                className="px-3 py-1.5 border border-slate-200 rounded-lg text-xs"
              />
            </div>

            <div className="space-y-2">
              {sceneActions.map((act, idx) => (
                <div
                  key={idx}
                  className="grid grid-cols-1 md:grid-cols-[1fr_130px_100px_130px_auto] gap-2 items-center"
                >
                  <select
                    value={act.device_id}
                    onChange={(e) => updateSceneAction(idx, { device_id: e.target.value })}
                    className="px-2.5 py-1.5 border border-slate-200 rounded-lg text-xs bg-white"
                  >
                    {devices.map((d) => (
                      <option key={d.id} value={d.id}>
                        {d.name}
                        {d.room ? ` (${d.room})` : ''}
                      </option>
                    ))}
                  </select>
                  <select
                    value={act.power === undefined ? 'keep' : act.power ? 'on' : 'off'}
                    onChange={(e) => {
                      const v = e.target.value;
                      updateSceneAction(idx, {
                        power: v === 'keep' ? undefined : v === 'on',
                      });
                    }}
                    className="px-2.5 py-1.5 border border-slate-200 rounded-lg text-xs bg-white"
                  >
                    <option value="on">Включить</option>
                    <option value="off">Выключить</option>
                    <option value="keep">Не менять</option>
                  </select>
                  <input
                    type="number"
                    min={1}
                    max={100}
                    value={act.brightness_pct ?? ''}
                    onChange={(e) =>
                      updateSceneAction(idx, {
                        brightness_pct: e.target.value ? Number(e.target.value) : undefined,
                      })
                    }
                    placeholder="Яркость %"
                    className="px-2.5 py-1.5 border border-slate-200 rounded-lg text-xs"
                  />
                  <select
                    value={act.color ?? ''}
                    onChange={(e) =>
                      updateSceneAction(idx, {
                        color: e.target.value || undefined,
                      })
                    }
                    className="px-2.5 py-1.5 border border-slate-200 rounded-lg text-xs bg-white"
                  >
                    <option value="">Цвет: не менять</option>
                    {COLOR_PRESETS.map((c) => (
                      <option key={c.value} value={c.value}>
                        {c.label}
                      </option>
                    ))}
                  </select>
                  <button
                    type="button"
                    onClick={() => removeSceneAction(idx)}
                    className="p-1.5 text-slate-400 hover:text-rose-600 cursor-pointer"
                    title="Убрать действие"
                  >
                    <Trash2 className="w-3.5 h-3.5" />
                  </button>
                </div>
              ))}
            </div>

            <div className="flex flex-wrap items-center justify-between gap-2">
              <button
                type="button"
                onClick={addSceneActionRow}
                disabled={devices.length === 0}
                className="px-3 py-1.5 border border-slate-200 rounded-lg text-xs text-slate-700 hover:bg-slate-50 disabled:opacity-50 inline-flex items-center gap-1 cursor-pointer"
              >
                <Plus className="w-3.5 h-3.5" />
                Добавить действие
              </button>
              <button
                type="submit"
                className="px-4 py-1.5 bg-slate-900 text-white rounded-lg text-xs font-medium hover:bg-slate-800 inline-flex items-center gap-1.5 cursor-pointer"
              >
                <Check className="w-3.5 h-3.5" />
                {editingSceneId ? 'Сохранить изменения' : 'Создать сценарий'}
              </button>
            </div>
          </form>
        </section>
      )}

      {/* Gateways & Discovery + Tuya Cloud */}
      {section === 'config' && (
        <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
          <section className="bg-white border border-slate-200 rounded-xl p-4 space-y-3">
            <h2 className="text-sm">Шлюзы и Wi-Fi устройства Tuya</h2>
            <div className="space-y-2">
              {gateways.map((g) => (
                <div
                  key={g.gw_id}
                  className="flex items-center justify-between px-3 py-2 border border-slate-200 rounded-lg text-xs"
                >
                  <div>
                    <div className="font-medium text-slate-900">
                      {g.name} ({g.ip}, v{g.version})
                    </div>
                    <div className="text-[11px] text-slate-500">
                      {g.connected ? 'Подключён' : 'Отключён'} ·{' '}
                      {g.is_gateway ? 'Zigbee-хаб' : 'Wi-Fi'}
                    </div>
                  </div>
                  <div className="flex items-center gap-1.5">
                    {g.is_gateway && (
                      <button
                        type="button"
                        onClick={() =>
                          api
                            .shSyncGatewayCloud(g.gw_id)
                            .then((r) => {
                              setNotice(`Добавлено новых устройств: ${r.synced}`);
                              void loadAll();
                            })
                            .catch((e) => setError(e.message))
                        }
                        className="px-2 py-1 border border-slate-200 rounded hover:bg-slate-50 text-[11px] cursor-pointer"
                      >
                        Синхр. Cloud
                      </button>
                    )}
                    <button
                      type="button"
                      onClick={() => {
                        if (window.confirm(`Удалить шлюз «${g.name}»?`)) {
                          api
                            .shDeleteGateway(g.gw_id)
                            .then(loadAll)
                            .catch((e) => setError(e.message));
                        }
                      }}
                      className="p-1 text-slate-400 hover:text-rose-600 cursor-pointer"
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                  </div>
                </div>
              ))}
            </div>

            {discovered.length > 0 && (
              <div className="pt-2 space-y-1">
                <div className="text-[11px] font-medium text-slate-500">
                  Найдено в сети (UDP 6666/6667):
                </div>
                <div className="flex flex-wrap gap-1.5">
                  {discovered.map((d) => (
                    <button
                      key={d.gw_id}
                      type="button"
                      onClick={() =>
                        setGwForm({
                          gw_id: d.gw_id,
                          name: d.is_gateway ? 'Zigbee Hub' : 'Wi-Fi устройство',
                          ip: d.ip,
                          version: d.version,
                          local_key: '',
                          is_gateway: d.is_gateway,
                        })
                      }
                      className="px-2 py-1 bg-slate-100 hover:bg-slate-200 rounded text-[11px] text-slate-700 cursor-pointer"
                    >
                      + {d.ip} (v{d.version})
                    </button>
                  ))}
                </div>
              </div>
            )}

            <form onSubmit={saveGateway} className="space-y-2 pt-2 border-t border-slate-100">
              <div className="grid grid-cols-2 gap-2">
                <input
                  type="text"
                  value={gwForm.gw_id}
                  onChange={(e) => setGwForm({ ...gwForm, gw_id: e.target.value })}
                  placeholder="Device ID (gwId)"
                  className="px-2.5 py-1.5 border border-slate-200 rounded-lg text-xs"
                  required
                />
                <input
                  type="text"
                  value={gwForm.ip}
                  onChange={(e) => setGwForm({ ...gwForm, ip: e.target.value })}
                  placeholder="IP (192.168.1.x)"
                  className="px-2.5 py-1.5 border border-slate-200 rounded-lg text-xs"
                  required
                />
                <input
                  type="text"
                  value={gwForm.name}
                  onChange={(e) => setGwForm({ ...gwForm, name: e.target.value })}
                  placeholder="Название"
                  className="px-2.5 py-1.5 border border-slate-200 rounded-lg text-xs"
                  required
                />
                <select
                  value={gwForm.version}
                  onChange={(e) => setGwForm({ ...gwForm, version: e.target.value })}
                  className="px-2.5 py-1.5 border border-slate-200 rounded-lg text-xs bg-white"
                >
                  <option value="3.5">v3.5</option>
                  <option value="3.4">v3.4</option>
                  <option value="3.3">v3.3</option>
                </select>
              </div>
              <input
                type="password"
                value={gwForm.local_key}
                onChange={(e) => setGwForm({ ...gwForm, local_key: e.target.value })}
                placeholder="local_key (16 символов; для Wi-Fi подтянется из Cloud)"
                className="w-full px-2.5 py-1.5 border border-slate-200 rounded-lg text-xs"
              />
              <div className="flex items-center justify-between">
                <label className="flex items-center gap-1.5 text-xs text-slate-700">
                  <input
                    type="checkbox"
                    checked={gwForm.is_gateway}
                    onChange={(e) => setGwForm({ ...gwForm, is_gateway: e.target.checked })}
                  />
                  Zigbee-шлюз
                </label>
                <button
                  type="submit"
                  className="px-3 py-1.5 bg-slate-900 text-white rounded-lg text-xs font-medium hover:bg-slate-800 cursor-pointer"
                >
                  Добавить / Обновить
                </button>
              </div>
            </form>
          </section>

          <section className="bg-white border border-slate-200 rounded-xl p-4 space-y-3">
            <div className="flex items-center gap-2">
              <Cloud className="w-4 h-4 text-slate-700" />
              <h2 className="text-sm">Tuya Cloud API</h2>
            </div>
            <p className="text-xs text-slate-500">
              Используется однократно при добавлении нового устройства для выгрузки DP-схемы; копии
              схем кэшируются локально для работы без интернета.
              {cloud?.configured && ` Настроен (${cloud.region}, ${cloud.client_id_masked}).`}
            </p>
            <form onSubmit={saveCloud} className="space-y-2">
              <input
                type="text"
                value={cloudForm.client_id}
                onChange={(e) => setCloudForm({ ...cloudForm, client_id: e.target.value })}
                placeholder="Access ID (client_id)"
                className="w-full px-2.5 py-1.5 border border-slate-200 rounded-lg text-xs"
                required
              />
              <input
                type="password"
                value={cloudForm.secret}
                onChange={(e) => setCloudForm({ ...cloudForm, secret: e.target.value })}
                placeholder="Access Secret"
                className="w-full px-2.5 py-1.5 border border-slate-200 rounded-lg text-xs"
                required
              />
              <div className="flex items-center justify-between gap-2">
                <select
                  value={cloudForm.region}
                  onChange={(e) => setCloudForm({ ...cloudForm, region: e.target.value })}
                  className="px-2.5 py-1.5 border border-slate-200 rounded-lg text-xs bg-white"
                >
                  <option value="eu">Central Europe (eu)</option>
                  <option value="us">US (us)</option>
                  <option value="cn">China (cn)</option>
                  <option value="in">India (in)</option>
                </select>
                <button
                  type="submit"
                  className="px-3 py-1.5 bg-slate-900 text-white rounded-lg text-xs font-medium hover:bg-slate-800 cursor-pointer"
                >
                  Сохранить ключи Cloud
                </button>
              </div>
            </form>
          </section>
        </div>
      )}
    </div>
  );
};
