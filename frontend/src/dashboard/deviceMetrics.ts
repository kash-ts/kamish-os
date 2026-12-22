import type { DpSchemaEntry, SmartDevice } from '../types';

export interface DeviceMetric {
  key: string;
  label: string;
  value: string;
  raw: unknown;
}

const KNOWN_LABELS: Record<string, string> = {
  temp_current: 'Температура',
  va_temperature: 'Температура',
  temperature: 'Температура',
  humidity_value: 'Влажность',
  va_humidity: 'Влажность',
  humidity: 'Влажность',
  doorcontact_state: 'Дверь',
  window_state: 'Окно',
  pir: 'Движение',
  presence_state: 'Присутствие',
  battery_percentage: 'Батарея',
  va_battery: 'Батарея',
  cur_power: 'Мощность',
  cur_current: 'Ток',
  cur_voltage: 'Напряжение',
  add_ele: 'Энергия',
  bright_value: 'Яркость',
  bright_value_v2: 'Яркость',
  temp_value: 'Оттенок',
  temp_value_v2: 'Оттенок',
  co2_value: 'CO₂',
  pm25_value: 'PM2.5',
  illuminance_value: 'Освещённость',
  bright_state: 'Свет',
  water_state: 'Протечка',
  smoke_sensor_state: 'Дым',
  gas_sensor_state: 'Газ',
};

const SKIP_KEYS = new Set(['switch', 'switch_led', 'switch_1', 'work_mode', 'colour_data', 'colour_data_v2']);

function formatBoolean(code: string, val: boolean): string {
  const c = code.toLowerCase();
  if (c.includes('door') || c.includes('window') || c.includes('contact')) {
    return val ? 'Открыта' : 'Закрыта';
  }
  if (c.includes('pir') || c.includes('presence') || c.includes('motion')) {
    return val ? 'Обнаружено' : 'Нет';
  }
  if (c.includes('water') || c.includes('smoke') || c.includes('gas')) {
    return val ? 'Тревога' : 'Норма';
  }
  return val ? 'Да' : 'Нет';
}

function defaultUnitForCode(code: string): string {
  const c = code.toLowerCase();
  if (c.includes('temp') && !c.includes('color') && !c.includes('temp_value')) return '°C';
  if (c.includes('humidity') || c.includes('battery')) return '%';
  if (c.includes('power')) return 'Вт';
  if (c.includes('voltage')) return 'В';
  if (c.includes('current')) return 'мА';
  if (c.includes('co2')) return 'ppm';
  if (c.includes('illuminance')) return 'лк';
  return '';
}

function formatScaledValue(code: string, value: unknown, schema?: DpSchemaEntry): string {
  if (typeof value === 'boolean') {
    return formatBoolean(code, value);
  }
  if (typeof value === 'number') {
    const scale = schema?.scale && schema.scale > 0 ? schema.scale : 0;
    const scaled = scale > 0 ? value / Math.pow(10, scale) : value;
    const numText = Number.isInteger(scaled) ? String(scaled) : scaled.toFixed(Math.min(scale, 1));
    const unit = schema?.unit || defaultUnitForCode(code);
    return unit ? `${numText} ${unit}` : numText;
  }
  if (typeof value === 'string') {
    const lower = value.toLowerCase();
    if (lower === 'pir') return 'Движение';
    if (lower === 'none') return 'Нет';
    if (lower === 'normal') return 'Норма';
    if (lower === 'alarm') return 'Тревога';
    return value;
  }
  if (value === null || value === undefined) return '—';
  return JSON.stringify(value);
}

function findSchemaByKey(
  schemaMap: Record<string, DpSchemaEntry> | undefined,
  key: string,
): DpSchemaEntry | undefined {
  if (!schemaMap) return undefined;
  if (schemaMap[key]) return schemaMap[key];
  return Object.values(schemaMap).find((entry) => entry?.code === key);
}

function humanizeKey(key: string): string {
  if (KNOWN_LABELS[key]) return KNOWN_LABELS[key];
  const lower = key.toLowerCase();
  if (KNOWN_LABELS[lower]) return KNOWN_LABELS[lower];
  return key.replace(/_/g, ' ');
}

/**
 * Автоматически извлекает читаемые показания датчиков из SmartDevice
 * без жёсткой привязки к конкретной модели Tuya.
 */
export function extractDeviceMetrics(device: SmartDevice): DeviceMetric[] {
  const result: DeviceMetric[] = [];
  const seen = new Set<string>();
  const sensors = device.state?.sensors || {};
  const schema = device.dp_schema;

  // 1. Приоритет — нормализованные поля state.sensors
  for (const [key, value] of Object.entries(sensors)) {
    if (SKIP_KEYS.has(key) || value === undefined || value === null) continue;
    const entry = findSchemaByKey(schema, key);
    const code = entry?.code || key;
    if (SKIP_KEYS.has(code)) continue;
    seen.add(code);
    seen.add(key);
    result.push({
      key: code,
      label: humanizeKey(code),
      value: formatScaledValue(code, value, entry),
      raw: value,
    });
  }

  // 2. Дополнительно смотрим raw dps, если там есть числовые/булевы датчики по dp_schema
  if (device.dps && schema) {
    for (const [dpId, value] of Object.entries(device.dps)) {
      if (value === undefined || value === null) continue;
      const entry = schema[dpId];
      if (!entry?.code) continue;
      const code = entry.code;
      if (seen.has(code) || seen.has(dpId) || SKIP_KEYS.has(code)) continue;
      if (code === device.power_dp || dpId === device.power_dp) continue;
      if (typeof value === 'object') continue;
      // Показываем только читаемые (ro) или известные метрики
      const isReadOnly = entry.mode === 'ro';
      const isKnown = Boolean(KNOWN_LABELS[code] || KNOWN_LABELS[code.toLowerCase()]);
      if (!isReadOnly && !isKnown) continue;
      seen.add(code);
      result.push({
        key: code,
        label: humanizeKey(code),
        value: formatScaledValue(code, value, entry),
        raw: value,
      });
    }
  }

  return result;
}

export function hasSensorData(device: SmartDevice): boolean {
  return extractDeviceMetrics(device).length > 0;
}

export function getUniqueRooms(devices: SmartDevice[]): string[] {
  const set = new Set<string>();
  for (const d of devices) {
    const r = (d.room || '').trim();
    if (r) set.add(r);
  }
  return Array.from(set).sort((a, b) => a.localeCompare(b, 'ru'));
}
