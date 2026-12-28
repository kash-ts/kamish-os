import type {
  DashboardLayout,
  DashboardWidgetConfig,
  DashboardWidgetSize,
  DashboardWidgetType,
} from '../types';

export type WidgetCategory = 'smarthome' | 'speaker' | 'other';

export interface WidgetMeta {
  type: DashboardWidgetType;
  title: string;
  description: string;
  category: WidgetCategory;
  defaultSize: DashboardWidgetSize;
  allowedSizes: DashboardWidgetSize[];
  defaultSettings: Record<string, unknown>;
  configurable: boolean;
}

export const WIDGET_CATEGORY_LABELS: Record<WidgetCategory, string> = {
  smarthome: 'Умный дом',
  speaker: 'Колонка и расписание',
  other: 'Прочее',
};

export const WIDGET_REGISTRY: Record<DashboardWidgetType, WidgetMeta> = {
  smarthome_room: {
    type: 'smarthome_room',
    title: 'Комната',
    description: 'Устройства выбранной комнаты с кнопками включения и выключения всех.',
    category: 'smarthome',
    defaultSize: '2x2',
    allowedSizes: ['2x1', '2x2'],
    defaultSettings: { room: '', show_brightness: true },
    configurable: true,
  },
  smarthome_device: {
    type: 'smarthome_device',
    title: 'Устройство',
    description: 'Плитка быстрого управления одной лампой, розеткой или реле.',
    category: 'smarthome',
    defaultSize: '1x1',
    allowedSizes: ['1x1', '2x1'],
    defaultSettings: { device_id: '', show_brightness: true },
    configurable: true,
  },
  smarthome_scenes: {
    type: 'smarthome_scenes',
    title: 'Быстрые сцены',
    description: 'Кнопки запуска выбранных или всех сценариев умного дома.',
    category: 'smarthome',
    defaultSize: '2x1',
    allowedSizes: ['2x1', '4x1'],
    defaultSettings: { scene_ids: [] },
    configurable: true,
  },
  smarthome_sensors: {
    type: 'smarthome_sensors',
    title: 'Датчики дома',
    description: 'Автоматический вывод температуры, влажности, движения и других DP.',
    category: 'smarthome',
    defaultSize: '2x1',
    allowedSizes: ['1x1', '2x1', '2x2'],
    defaultSettings: { device_ids: [] },
    configurable: true,
  },
  smarthome_summary: {
    type: 'smarthome_summary',
    title: 'Сводка дома',
    description: 'Сколько устройств сейчас включено и сколько не в сети.',
    category: 'smarthome',
    defaultSize: '1x1',
    allowedSizes: ['1x1', '2x1'],
    defaultSettings: {},
    configurable: false,
  },
  audio_volume: {
    type: 'audio_volume',
    title: 'Громкость',
    description: 'Ползунок 0–100%, кнопка Mute и опциональный выбор выхода.',
    category: 'speaker',
    defaultSize: '1x1',
    allowedSizes: ['1x1', '2x1'],
    defaultSettings: { show_route: false },
    configurable: true,
  },
  music_player: {
    type: 'music_player',
    title: 'Плеер',
    description: 'Управление воспроизведением и быстрый запуск радиостанций.',
    category: 'speaker',
    defaultSize: '2x1',
    allowedSizes: ['2x1', '2x2'],
    defaultSettings: { show_radio_when_idle: true },
    configurable: true,
  },
  alarms_reminders: {
    type: 'alarms_reminders',
    title: 'Будильники и напоминания',
    description: 'Ближайшие активные события с быстрым переключением.',
    category: 'speaker',
    defaultSize: '2x1',
    allowedSizes: ['2x1', '2x2'],
    defaultSettings: {},
    configurable: false,
  },
  ai_command: {
    type: 'ai_command',
    title: 'Команда ассистенту',
    description: 'Текстовая команда и настраиваемые быстрые фразы.',
    category: 'speaker',
    defaultSize: '4x1',
    allowedSizes: ['2x1', '4x1'],
    defaultSettings: { quick_prompts: ['Выключи свет', 'Включи радио'] },
    configurable: true,
  },
  clock: {
    type: 'clock',
    title: 'Часы',
    description: 'Текущее время и дата по часовому поясу колонки.',
    category: 'other',
    defaultSize: '1x1',
    allowedSizes: ['1x1', '2x1'],
    defaultSettings: {},
    configurable: false,
  },
  system_resources: {
    type: 'system_resources',
    title: 'Ресурсы (RAM / CPU)',
    description: 'Компактная нагрузка памяти и температура процессора.',
    category: 'other',
    defaultSize: '1x1',
    allowedSizes: ['1x1'],
    defaultSettings: {},
    configurable: false,
  },
};

export const WIDGET_LIST: WidgetMeta[] = Object.values(WIDGET_REGISTRY);

export interface DashboardPreset {
  id: string;
  label: string;
  description: string;
  build: () => DashboardLayout;
}

function makeWidget(
  id: string,
  type: DashboardWidgetType,
  size: DashboardWidgetSize,
  order: number,
  settings: Record<string, unknown> = {},
): DashboardWidgetConfig {
  return {
    id,
    type,
    size,
    order,
    settings: { ...WIDGET_REGISTRY[type].defaultSettings, ...settings },
  };
}

export const DASHBOARD_PRESETS: DashboardPreset[] = [
  {
    id: 'smarthome',
    label: 'Умный дом',
    description: 'Сцены, сводка, громкость, комната, датчики и команда ассистенту.',
    build: () => ({
      schema_version: 1,
      preset: 'smarthome',
      widgets: [
        makeWidget('w_scenes_1', 'smarthome_scenes', '2x1', 0, { scene_ids: [] }),
        makeWidget('w_summary_1', 'smarthome_summary', '1x1', 1),
        makeWidget('w_volume_1', 'audio_volume', '1x1', 2, { show_route: false }),
        makeWidget('w_room_1', 'smarthome_room', '2x2', 3, { room: '', show_brightness: true }),
        makeWidget('w_sensors_1', 'smarthome_sensors', '2x1', 4, { device_ids: [] }),
        makeWidget('w_music_1', 'music_player', '2x1', 5, { show_radio_when_idle: true }),
        makeWidget('w_ai_1', 'ai_command', '4x1', 6, {
          quick_prompts: ['Выключи свет', 'Включи радио'],
        }),
      ],
    }),
  },
  {
    id: 'compact_home',
    label: 'Компактный дом',
    description: 'Сводка, сцены, громкость, датчики и часы.',
    build: () => ({
      schema_version: 1,
      preset: 'compact_home',
      widgets: [
        makeWidget('w_summary_1', 'smarthome_summary', '1x1', 0),
        makeWidget('w_clock_1', 'clock', '1x1', 1),
        makeWidget('w_volume_1', 'audio_volume', '1x1', 2),
        makeWidget('w_sensors_1', 'smarthome_sensors', '1x1', 3, { device_ids: [] }),
        makeWidget('w_scenes_1', 'smarthome_scenes', '4x1', 4, { scene_ids: [] }),
      ],
    }),
  },
  {
    id: 'home_media',
    label: 'Дом и медиа',
    description: 'Сцены, комната, плеер, громкость, будильники и ассистент.',
    build: () => ({
      schema_version: 1,
      preset: 'home_media',
      widgets: [
        makeWidget('w_scenes_1', 'smarthome_scenes', '2x1', 0, { scene_ids: [] }),
        makeWidget('w_volume_1', 'audio_volume', '2x1', 1, { show_route: true }),
        makeWidget('w_music_1', 'music_player', '2x1', 2, { show_radio_when_idle: true }),
        makeWidget('w_alarms_1', 'alarms_reminders', '2x1', 3),
        makeWidget('w_room_1', 'smarthome_room', '2x2', 4, { room: '', show_brightness: true }),
        makeWidget('w_ai_1', 'ai_command', '2x1', 5, { quick_prompts: ['Пауза', 'Выключи свет'] }),
      ],
    }),
  },
  {
    id: 'empty',
    label: 'Пустой лист',
    description: 'Очистить страницу и собрать виджеты с нуля.',
    build: () => ({
      schema_version: 1,
      preset: 'empty',
      widgets: [],
    }),
  },
];

export function getDefaultLayout(): DashboardLayout {
  return DASHBOARD_PRESETS[0].build();
}

export function createWidgetInstance(type: DashboardWidgetType, order: number): DashboardWidgetConfig {
  const meta = WIDGET_REGISTRY[type];
  const suffix = Math.random().toString(36).slice(2, 7);
  return {
    id: `w_${type}_${suffix}`,
    type,
    size: meta.defaultSize,
    order,
    settings: { ...meta.defaultSettings },
  };
}

export function sizeToGridClasses(size: DashboardWidgetSize): string {
  switch (size) {
    case '1x1':
      return 'col-span-1 row-span-1';
    case '2x1':
      return 'col-span-1 sm:col-span-2 lg:col-span-2 row-span-1';
    case '2x2':
      return 'col-span-1 sm:col-span-2 lg:col-span-2 lg:row-span-2';
    case '4x1':
      return 'col-span-1 sm:col-span-2 lg:col-span-4 row-span-1';
    default:
      return 'col-span-1';
  }
}

export function formatSizeLabel(size: DashboardWidgetSize): string {
  return size.replace('x', '×');
}

export function isKnownWidgetType(type: string): type is DashboardWidgetType {
  return Object.prototype.hasOwnProperty.call(WIDGET_REGISTRY, type);
}
