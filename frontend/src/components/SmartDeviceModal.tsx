import React, { useState } from 'react';
import { Check, ChevronDown, ChevronUp, Power, Trash2, X } from 'lucide-react';
import type { DpSchemaEntry, SmartDevice, SmartRoom } from '../types';
import { COLOR_PRESETS, DeviceIcon } from './SmartDeviceCard';

export const DEVICE_TYPES = [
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
export function isRussianName(v: string): boolean {
  const t = v.trim();
  return t.length > 0 && RUS_NAME_RE.test(t) && /[а-яА-ЯёЁ]/.test(t);
}

const DP_LABELS: Record<string, string> = {
  relay_status: 'Состояние после подачи питания',
  light_mode: 'Подсветка индикатора',
  countdown_1: 'Таймер отключения',
  work_mode: 'Режим работы',
  temp_value_v2: 'Цветовая температура',
  va_temperature: 'Температура',
  va_humidity: 'Влажность',
  battery_percentage: 'Заряд батареи',
  doorcontact_state: 'Состояние двери/окна',
  cur_power: 'Текущая мощность',
  cur_voltage: 'Напряжение',
};

const ENUM_LABELS: Record<string, string> = {
  power_off: 'Выключен',
  power_on: 'Включён',
  last: 'Память состояния',
  memory: 'Память состояния',
  none: 'Не светится',
  relay: 'Горит при включении',
  pos: 'Подсветка в темноте',
  white: 'Белый свет',
  colour: 'Цветной (RGB)',
  scene: 'Сцена',
  music: 'Светомузыка',
};

function formatDpValue(raw: unknown, meta: DpSchemaEntry): string {
  if (typeof raw === 'boolean') return raw ? 'Да' : 'Нет';
  if (typeof raw === 'number') {
    const scale = meta.scale ?? 0;
    const val = scale > 0 ? (raw / 10 ** scale).toFixed(scale) : String(raw);
    return meta.unit ? `${val} ${meta.unit}` : val;
  }
  if (typeof raw === 'string') return ENUM_LABELS[raw] || raw;
  return '—';
}

interface SmartDeviceModalProps {
  device: SmartDevice;
  rooms: SmartRoom[];
  onClose: () => void;
  onTogglePower: (d: SmartDevice, on: boolean) => void;
  onSetBrightness: (d: SmartDevice, pct: number) => void;
  onSetColor: (d: SmartDevice, color: string) => void;
  onSetDp: (d: SmartDevice, dpId: string, val: unknown) => void;
  onSaveSettings: (payload: {
    id: string;
    gw_id: string;
    cid: string | null;
    name: string;
    room: string;
    aliases: string[];
    category: string;
    power_dp: string;
    configured: boolean;
  }) => Promise<void>;
  onDelete: (d: SmartDevice) => Promise<void>;
}

export const SmartDeviceModal: React.FC<SmartDeviceModalProps> = ({
  device: d,
  rooms,
  onClose,
  onTogglePower,
  onSetBrightness,
  onSetColor,
  onSetDp,
  onSaveSettings,
  onDelete,
}) => {
  const [tab, setTab] = useState<'controls' | 'settings'>(
    d.configured ? 'controls' : 'settings'
  );
  const [name, setName] = useState(d.name);
  const [category, setCategory] = useState(
    DEVICE_TYPES.some((t) => t.value === d.category) ? d.category : 'other'
  );
  const [room, setRoom] = useState(d.room || rooms[0]?.name || '');
  const [aliases, setAliases] = useState(d.aliases.join(', '));
  const [showTech, setShowTech] = useState(false);
  const [localError, setLocalError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  const isOn = d.state.power === true;
  const schemaEntries = Object.entries(d.dp_schema ?? {});
  const roEntries = schemaEntries.filter(([, meta]) => meta.mode === 'ro');
  const extraRwEntries = schemaEntries.filter(
    ([dpId, meta]) =>
      meta.mode !== 'ro' &&
      dpId !== d.power_dp &&
      meta.code !== 'switch_led' &&
      meta.code !== 'switch_1' &&
      meta.code !== 'bright_value_v2' &&
      meta.code !== 'colour_data_v2'
  );

  const handleSave = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!isRussianName(name)) {
      setLocalError('Название устройства должно содержать только русские буквы и пробелы');
      return;
    }
    if (!room.trim()) {
      setLocalError('Выберите комнату (создайте комнату во вкладке «Конфигурация»)');
      return;
    }
    setLocalError(null);
    setSaving(true);
    try {
      await onSaveSettings({
        id: d.id,
        gw_id: d.gw_id,
        cid: d.cid,
        name: name.trim(),
        room: room.trim(),
        aliases: aliases
          .split(',')
          .map((s) => s.trim())
          .filter(Boolean),
        category,
        power_dp: d.power_dp,
        configured: true,
      });
      onClose();
    } catch (err) {
      setLocalError(err instanceof Error ? err.message : 'Ошибка сохранения');
    } finally {
      setSaving(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 bg-slate-950/40 backdrop-blur-[1px] flex items-center justify-center p-4"
      onClick={onClose}
    >
      <div
        className="w-full max-w-lg bg-white rounded-2xl border border-slate-200 shadow-xl overflow-hidden"
        onClick={(e) => e.stopPropagation()}
      >
        {/* Header */}
        <div className="flex items-center justify-between px-5 py-4 border-b border-slate-100">
          <div className="flex items-center gap-3 min-w-0">
            <div
              className={`w-9 h-9 rounded-full flex items-center justify-center shrink-0 ${
                isOn ? 'bg-emerald-100 text-emerald-700' : 'bg-slate-100 text-slate-600'
              }`}
            >
              <DeviceIcon category={d.category} className="w-4 h-4" />
            </div>
            <div className="min-w-0">
              <h3 className="text-sm font-semibold text-slate-900 truncate">{d.name}</h3>
              <p className="text-[11px] text-slate-500 truncate">
                {d.online ? 'В сети' : 'Не в сети'} · {d.type_label || d.category}
                {d.room ? ` · ${d.room}` : ''}
              </p>
            </div>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="p-1.5 rounded-lg text-slate-400 hover:text-slate-700 hover:bg-slate-100 cursor-pointer"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        {/* Tabs */}
        <div className="flex border-b border-slate-100 px-5 gap-4 text-xs font-medium">
          <button
            type="button"
            onClick={() => setTab('controls')}
            className={`py-2.5 border-b-2 transition-colors cursor-pointer ${
              tab === 'controls'
                ? 'border-slate-900 text-slate-900'
                : 'border-transparent text-slate-500 hover:text-slate-700'
            }`}
          >
            Управление
          </button>
          <button
            type="button"
            onClick={() => setTab('settings')}
            className={`py-2.5 border-b-2 transition-colors cursor-pointer ${
              tab === 'settings'
                ? 'border-slate-900 text-slate-900'
                : 'border-transparent text-slate-500 hover:text-slate-700'
            }`}
          >
            Настройки
          </button>
        </div>

        <div className="p-5 max-h-[75vh] overflow-y-auto space-y-4">
          {localError && (
            <div className="p-2.5 rounded-lg bg-rose-50 border border-rose-200 text-rose-700 text-xs">
              {localError}
            </div>
          )}

          {tab === 'controls' && (
            <div className="space-y-4">
              {d.capabilities.power && (
                <div className="flex items-center justify-between p-3 rounded-xl bg-slate-50 border border-slate-200">
                  <span className="text-xs font-medium text-slate-700">Питание</span>
                  <button
                    type="button"
                    onClick={() => onTogglePower(d, !isOn)}
                    className={`px-3.5 py-1.5 rounded-lg text-xs font-medium inline-flex items-center gap-1.5 cursor-pointer ${
                      isOn
                        ? 'bg-emerald-600 text-white hover:bg-emerald-700'
                        : 'bg-slate-200 text-slate-700 hover:bg-slate-300'
                    }`}
                  >
                    <Power className="w-3.5 h-3.5" />
                    {isOn ? 'Включено' : 'Выключено'}
                  </button>
                </div>
              )}

              {d.capabilities.brightness && (
                <div className="p-3 rounded-xl bg-slate-50 border border-slate-200 space-y-2">
                  <div className="flex justify-between text-xs">
                    <span className="font-medium text-slate-700">Яркость</span>
                    <span className="tabular-nums text-slate-900 font-medium">
                      {d.state.brightness_pct ?? 50}%
                    </span>
                  </div>
                  <input
                    type="range"
                    min={1}
                    max={100}
                    defaultValue={d.state.brightness_pct ?? 50}
                    onMouseUp={(e) =>
                      onSetBrightness(d, Number((e.target as HTMLInputElement).value))
                    }
                    onTouchEnd={(e) =>
                      onSetBrightness(d, Number((e.target as HTMLInputElement).value))
                    }
                    className="w-full accent-slate-900 cursor-pointer"
                  />
                </div>
              )}

              {d.capabilities.color && (
                <div className="p-3 rounded-xl bg-slate-50 border border-slate-200 space-y-2.5">
                  <div className="flex items-center justify-between text-xs">
                    <span className="font-medium text-slate-700">Цвет</span>
                    <label className="inline-flex items-center gap-1.5 text-[11px] text-slate-500 cursor-pointer">
                      <span>Палитра</span>
                      <input
                        type="color"
                        defaultValue="#3b82f6"
                        onChange={(e) => onSetColor(d, e.target.value)}
                        className="w-6 h-6 rounded border border-slate-300 cursor-pointer p-0"
                      />
                    </label>
                  </div>
                  <div className="flex flex-wrap gap-1.5">
                    {COLOR_PRESETS.map((c) => (
                      <button
                        key={c.value}
                        type="button"
                        onClick={() => onSetColor(d, c.value)}
                        className="px-2.5 py-1 border border-slate-200 rounded-lg text-[11px] bg-white hover:bg-slate-100 flex items-center gap-1.5 cursor-pointer"
                      >
                        <span
                          className="w-2.5 h-2.5 rounded-full border border-slate-300"
                          style={{ backgroundColor: c.swatch }}
                        />
                        {c.label}
                      </button>
                    ))}
                  </div>
                </div>
              )}

              {roEntries.length > 0 && (
                <div className="grid grid-cols-2 gap-2">
                  {roEntries.map(([dpId, meta]) => (
                    <div
                      key={dpId}
                      className="p-2.5 rounded-xl bg-slate-50 border border-slate-200 text-xs"
                    >
                      <div className="text-[11px] text-slate-500">
                        {(meta.code && DP_LABELS[meta.code]) || meta.code || `DP ${dpId}`}
                      </div>
                      <div className="font-medium text-slate-900 mt-0.5 tabular-nums">
                        {formatDpValue(d.dps?.[dpId], meta)}
                      </div>
                    </div>
                  ))}
                </div>
              )}

              {extraRwEntries.length > 0 && (
                <div className="space-y-2 pt-2 border-t border-slate-100">
                  <div className="text-[11px] font-medium text-slate-500">
                    Дополнительные параметры
                  </div>
                  {extraRwEntries.map(([dpId, meta]) => {
                    const label = (meta.code && DP_LABELS[meta.code]) || meta.code || `DP ${dpId}`;
                    const current = d.dps?.[dpId];
                    const t = (meta.type ?? '').toLowerCase();

                    if (t === 'enum' && Array.isArray(meta.range) && meta.range.length > 0) {
                      return (
                        <div key={dpId} className="flex items-center justify-between gap-2 text-xs">
                          <span className="text-slate-600">{label}</span>
                          <select
                            value={typeof current === 'string' ? current : meta.range[0]}
                            onChange={(e) => onSetDp(d, dpId, e.target.value)}
                            className="px-2.5 py-1.5 border border-slate-200 rounded-lg bg-white text-xs"
                          >
                            {meta.range.map((opt) => (
                              <option key={opt} value={opt}>
                                {ENUM_LABELS[opt] || opt}
                              </option>
                            ))}
                          </select>
                        </div>
                      );
                    }

                    if (t === 'integer') {
                      const min = meta.min ?? 0;
                      const max = meta.max ?? 100;
                      const numVal = typeof current === 'number' ? current : min;
                      return (
                        <div key={dpId} className="space-y-1 text-xs">
                          <div className="flex justify-between text-slate-600">
                            <span>{label}</span>
                            <span className="tabular-nums text-slate-900">
                              {formatDpValue(numVal, meta)}
                            </span>
                          </div>
                          <input
                            type="range"
                            min={min}
                            max={max}
                            defaultValue={numVal}
                            onMouseUp={(e) =>
                              onSetDp(d, dpId, Number((e.target as HTMLInputElement).value))
                            }
                            className="w-full accent-slate-900 cursor-pointer"
                          />
                        </div>
                      );
                    }

                    if (t === 'boolean') {
                      const active = current === true;
                      return (
                        <div key={dpId} className="flex items-center justify-between text-xs">
                          <span className="text-slate-600">{label}</span>
                          <button
                            type="button"
                            onClick={() => onSetDp(d, dpId, !active)}
                            className={`px-2.5 py-1 rounded-lg text-xs font-medium cursor-pointer ${
                              active ? 'bg-emerald-600 text-white' : 'bg-slate-200 text-slate-700'
                            }`}
                          >
                            {active ? 'Вкл' : 'Выкл'}
                          </button>
                        </div>
                      );
                    }

                    return null;
                  })}
                </div>
              )}
            </div>
          )}

          {tab === 'settings' && (
            <form onSubmit={handleSave} className="space-y-3.5">
              <div>
                <label className="block text-xs font-medium text-slate-700 mb-1">
                  Название (только русские буквы)
                </label>
                <input
                  type="text"
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                  placeholder="Например: Верхний свет"
                  className="w-full px-3 py-2 border border-slate-200 rounded-lg text-xs"
                  required
                />
              </div>

              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                <div>
                  <label className="block text-xs font-medium text-slate-700 mb-1">
                    Тип устройства
                  </label>
                  <select
                    value={category}
                    onChange={(e) => setCategory(e.target.value)}
                    className="w-full px-3 py-2 border border-slate-200 rounded-lg text-xs bg-white"
                  >
                    {DEVICE_TYPES.map((t) => (
                      <option key={t.value} value={t.value}>
                        {t.label}
                      </option>
                    ))}
                  </select>
                </div>

                <div>
                  <label className="block text-xs font-medium text-slate-700 mb-1">
                    Комната
                  </label>
                  <select
                    value={room}
                    onChange={(e) => setRoom(e.target.value)}
                    className="w-full px-3 py-2 border border-slate-200 rounded-lg text-xs bg-white"
                    required
                  >
                    {!room && (
                      <option value="" disabled>
                        {rooms.length === 0 ? 'Сначала создайте комнату' : 'Выберите комнату...'}
                      </option>
                    )}
                    {rooms.map((r) => (
                      <option key={r.id} value={r.name}>
                        {r.name}
                      </option>
                    ))}
                    {room && !rooms.some((r) => r.name === room) && (
                      <option value={room}>{room}</option>
                    )}
                  </select>
                </div>
              </div>

              <div>
                <label className="block text-xs font-medium text-slate-700 mb-1">
                  Голосовые алиасы (через запятую)
                </label>
                <input
                  type="text"
                  value={aliases}
                  onChange={(e) => setAliases(e.target.value)}
                  placeholder="свет, люстра, потолок"
                  className="w-full px-3 py-2 border border-slate-200 rounded-lg text-xs"
                />
              </div>

              <div className="pt-1">
                <button
                  type="button"
                  onClick={() => setShowTech((v) => !v)}
                  className="text-[11px] text-slate-500 hover:text-slate-800 inline-flex items-center gap-1 cursor-pointer"
                >
                  {showTech ? <ChevronUp className="w-3 h-3" /> : <ChevronDown className="w-3 h-3" />}
                  Техническая информация
                </button>
                {showTech && (
                  <div className="mt-2 p-2.5 rounded-lg bg-slate-50 border border-slate-200 text-[11px] text-slate-600 font-mono space-y-1">
                    <div>gw_id: {d.gw_id}</div>
                    <div>cid: {d.cid ?? 'Wi-Fi (прямое)'}</div>
                    <div>power_dp: {d.power_dp}</div>
                  </div>
                )}
              </div>

              <div className="flex items-center justify-between pt-2 border-t border-slate-100">
                <button
                  type="button"
                  onClick={() => {
                    if (window.confirm(`Удалить устройство «${d.name}»?`)) {
                      void onDelete(d).then(onClose);
                    }
                  }}
                  className="px-3 py-2 text-xs text-rose-600 hover:bg-rose-50 rounded-lg inline-flex items-center gap-1 cursor-pointer"
                >
                  <Trash2 className="w-3.5 h-3.5" />
                  Удалить
                </button>
                <button
                  type="submit"
                  disabled={saving}
                  className="px-4 py-2 bg-slate-900 text-white rounded-lg text-xs font-medium hover:bg-slate-800 inline-flex items-center gap-1.5 cursor-pointer disabled:opacity-50"
                >
                  <Check className="w-3.5 h-3.5" />
                  Сохранить
                </button>
              </div>
            </form>
          )}
        </div>
      </div>
    </div>
  );
};
