import React, { useState } from 'react';
import {
  Activity,
  Blinds,
  Lightbulb,
  Plug,
  Power,
  Settings2,
  Sliders,
  Thermometer,
  Wind,
} from 'lucide-react';
import type { DpSchemaEntry, SmartDevice } from '../types';

export const COLOR_PRESETS = [
  { label: 'Тёплый', value: 'тёплый', swatch: '#f59e0b' },
  { label: 'Белый', value: 'белый', swatch: '#f8fafc' },
  { label: 'Красный', value: 'красный', swatch: '#ef4444' },
  { label: 'Зелёный', value: 'зелёный', swatch: '#22c55e' },
  { label: 'Синий', value: 'синий', swatch: '#3b82f6' },
  { label: 'Фиолетовый', value: 'фиолетовый', swatch: '#a855f7' },
];

export function DeviceIcon({
  category,
  className,
}: {
  category: string;
  className?: string;
}) {
  switch (category) {
    case 'light':
    case 'chandelier':
    case 'led_strip':
    case 'dj':
    case 'dd':
    case 'dc':
    case 'fwd':
      return <Lightbulb className={className} />;
    case 'socket':
    case 'cz':
    case 'pc':
      return <Plug className={className} />;
    case 'sensor':
    case 'wsdcg':
      return <Thermometer className={className} />;
    case 'pir':
    case 'mcs':
      return <Activity className={className} />;
    case 'climate':
    case 'wk':
    case 'kt':
      return <Wind className={className} />;
    case 'curtain':
    case 'cl':
      return <Blinds className={className} />;
    default:
      return <Power className={className} />;
  }
}

const DP_CODE_LABELS: Record<string, string> = {
  va_temperature: 'Температура',
  va_humidity: 'Влажность',
  battery_percentage: 'Батарея',
  doorcontact_state: 'Дверь',
  cur_power: 'Мощность',
  cur_voltage: 'Напряжение',
  pir: 'Движение',
};

function formatSensorChip(dpId: string, raw: unknown, meta: DpSchemaEntry): string | null {
  if (raw === undefined || raw === null) return null;
  const label = (meta.code && DP_CODE_LABELS[meta.code]) || meta.code || `DP ${dpId}`;
  if (typeof raw === 'boolean') {
    return `${label}: ${raw ? 'Да' : 'Нет'}`;
  }
  if (typeof raw === 'number') {
    const scale = meta.scale ?? 0;
    const val = scale > 0 ? (raw / 10 ** scale).toFixed(scale) : String(raw);
    return `${label}: ${val}${meta.unit ? ` ${meta.unit}` : ''}`;
  }
  return `${label}: ${raw}`;
}

interface SmartDeviceCardProps {
  device: SmartDevice;
  onTogglePower: (d: SmartDevice, on: boolean) => void;
  onSetBrightness: (d: SmartDevice, pct: number) => void;
  onBrightnessPreview: (id: string, pct: number) => void;
  onSetColor: (d: SmartDevice, color: string) => void;
  onOpenModal: (d: SmartDevice) => void;
}

export const SmartDeviceCard: React.FC<SmartDeviceCardProps> = ({
  device: d,
  onTogglePower,
  onSetBrightness,
  onBrightnessPreview,
  onSetColor,
  onOpenModal,
}) => {
  const [activeColor, setActiveColor] = useState<string | null>(null);
  const isOn = d.state.power === true;
  const isLight =
    d.capabilities.brightness ||
    d.capabilities.color ||
    matchesLight(d.category);

  const sensorBadges = Object.entries(d.dp_schema ?? {})
    .filter(([, meta]) => meta.mode === 'ro')
    .map(([dpId, meta]) => formatSensorChip(dpId, d.dps?.[dpId], meta))
    .filter((v): v is string => Boolean(v));

  const statusText = !d.online
    ? 'Не в сети'
    : !d.capabilities.power
      ? d.type_label || 'Датчик'
      : isOn
        ? d.capabilities.brightness && d.state.brightness_pct != null
          ? `Включено · ${d.state.brightness_pct}%`
          : 'Включено'
        : 'Выключено';

  const cardTone = !d.online
    ? 'border-slate-200 bg-slate-50/60 opacity-80'
    : isOn
      ? isLight
        ? 'border-amber-200 bg-amber-50/35'
        : 'border-emerald-200 bg-emerald-50/35'
      : 'border-slate-200 bg-white hover:border-slate-300';

  const iconTone = !d.online
    ? 'bg-slate-100 text-slate-400'
    : isOn
      ? isLight
        ? 'bg-amber-100 text-amber-700 hover:bg-amber-200'
        : 'bg-emerald-100 text-emerald-700 hover:bg-emerald-200'
      : 'bg-slate-100 text-slate-500 hover:bg-slate-200';

  const brightnessPct = d.state.brightness_pct ?? 50;

  return (
    <div
      className={`rounded-2xl border p-3.5 transition-colors space-y-3 ${cardTone}`}
    >
      <div className="flex items-center gap-3">
        {/* Mushroom 1-tap circular icon toggle */}
        <button
          type="button"
          disabled={!d.capabilities.power}
          onClick={() => d.capabilities.power && onTogglePower(d, !isOn)}
          title={d.capabilities.power ? (isOn ? 'Выключить' : 'Включить') : d.type_label}
          className={`w-10 h-10 rounded-full flex items-center justify-center shrink-0 transition-colors ${
            d.capabilities.power ? 'cursor-pointer' : 'cursor-default'
          } ${iconTone}`}
        >
          <DeviceIcon category={d.category} className="w-5 h-5" />
        </button>

        {/* Title & concise status */}
        <button
          type="button"
          onClick={() => onOpenModal(d)}
          className="flex-1 min-w-0 text-left cursor-pointer group"
        >
          <div className="flex items-center gap-1.5">
            <span className="text-sm font-medium text-slate-900 truncate group-hover:text-slate-700">
              {d.name}
            </span>
            {!d.configured && (
              <span className="px-1.5 py-0.5 rounded bg-amber-100 text-amber-800 text-[10px] font-medium shrink-0">
                Новое
              </span>
            )}
          </div>
          <div className="text-xs text-slate-500 truncate mt-0.5">
            {statusText}
            {d.type_label ? ` · ${d.type_label}` : ''}
          </div>
        </button>

        {/* Settings / details trigger */}
        <button
          type="button"
          onClick={() => onOpenModal(d)}
          className="p-2 rounded-lg text-slate-400 hover:text-slate-700 hover:bg-slate-100/80 cursor-pointer shrink-0"
          title="Управление и настройки"
        >
          {d.configured ? (
            <Sliders className="w-4 h-4" />
          ) : (
            <Settings2 className="w-4 h-4 text-amber-600" />
          )}
        </button>
      </div>

      {/* Mushroom-style pill brightness slider */}
      {d.capabilities.brightness && (
        <div className="relative h-7 rounded-xl bg-slate-100 overflow-hidden flex items-center">
          <div
            className="absolute inset-y-0 left-0 bg-amber-300/70 transition-all pointer-events-none"
            style={{ width: `${isOn ? brightnessPct : 0}%` }}
          />
          <input
            type="range"
            min={1}
            max={100}
            value={brightnessPct}
            aria-label={`Яркость ${d.name}`}
            onChange={(e) => onBrightnessPreview(d.id, Number(e.target.value))}
            onMouseUp={(e) =>
              onSetBrightness(d, Number((e.target as HTMLInputElement).value))
            }
            onTouchEnd={(e) =>
              onSetBrightness(d, Number((e.target as HTMLInputElement).value))
            }
            className="relative z-10 w-full h-full opacity-0 cursor-pointer"
          />
          <div className="absolute inset-x-3 flex items-center justify-between text-[11px] font-medium text-slate-700 pointer-events-none">
            <span>Яркость</span>
            <span className="tabular-nums">{isOn ? `${brightnessPct}%` : 'Выкл'}</span>
          </div>
        </div>
      )}

      {/* Compact color dots */}
      {d.capabilities.color && (
        <div className="flex items-center gap-2 pt-0.5">
          {COLOR_PRESETS.map((c) => (
            <button
              key={c.value}
              type="button"
              title={c.label}
              onClick={() => {
                setActiveColor(c.value);
                onSetColor(d, c.value);
              }}
              className={`w-5 h-5 rounded-full border transition-transform hover:scale-110 cursor-pointer ${
                activeColor === c.value
                  ? 'ring-2 ring-slate-900 ring-offset-1 border-slate-400'
                  : 'border-slate-300'
              }`}
              style={{ backgroundColor: c.swatch }}
            />
          ))}
        </div>
      )}

      {/* Sensor metrics */}
      {sensorBadges.length > 0 && (
        <div className="flex flex-wrap gap-1.5">
          {sensorBadges.map((txt) => (
            <span
              key={txt}
              className="px-2 py-0.5 rounded-md bg-slate-100 text-slate-700 text-[11px] tabular-nums"
            >
              {txt}
            </span>
          ))}
        </div>
      )}
    </div>
  );
};

function matchesLight(cat: string): boolean {
  return ['light', 'chandelier', 'led_strip', 'dj', 'dd', 'dc', 'fwd'].includes(cat);
}
