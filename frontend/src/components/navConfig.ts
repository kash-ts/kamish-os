export type NavTab =
  | 'overview'
  | 'smarthome_devices'
  | 'smarthome_scenes'
  | 'smarthome_config'
  | 'voice'
  | 'music_player'
  | 'music_config'
  | 'tools_alarms'
  | 'tools_reminders'
  | 'ai_chat'
  | 'ai_config'
  | 'network'
  | 'plugins'
  | `plugin:${string}`
  | 'system'
  | 'logs';

export interface NavLeaf {
  id: NavTab;
  label: string;
  subtitle: string;
}

export interface NavGroup {
  key: string;
  label: string;
  /** Одиночный раздел без вложенных пунктов. */
  single?: NavTab;
  items: NavLeaf[];
}

export const NAV_GROUPS: NavGroup[] = [
  {
    key: 'overview',
    label: 'Главная',
    single: 'overview',
    items: [{ id: 'overview', label: 'Главная', subtitle: 'Состояние колонки и быстрое управление' }],
  },
  {
    key: 'smarthome',
    label: 'Умный дом',
    items: [
      { id: 'smarthome_devices', label: 'Устройства', subtitle: 'Локальное управление Tuya и Zigbee-устройствами' },
      { id: 'smarthome_scenes', label: 'Сценарии', subtitle: 'Настройка и активация локальных сценариев' },
      { id: 'smarthome_config', label: 'Подключение', subtitle: 'Шлюзы, Wi-Fi устройства и ключи Tuya Cloud' },
    ],
  },
  {
    key: 'music',
    label: 'Музыка',
    items: [
      { id: 'music_player', label: 'Плеер', subtitle: 'Поиск через Lavalink v4, радио и плеер MPV' },
      { id: 'music_config', label: 'Источники', subtitle: 'Lavalink v4, провайдеры и авторизация' },
    ],
  },
  {
    key: 'voice',
    label: 'Голос и звук',
    single: 'voice',
    items: [{ id: 'voice', label: 'Голос и звук', subtitle: 'Громкость, распознавание речи и диктор' }],
  },
  {
    key: 'tools',
    label: 'Будильники',
    items: [
      { id: 'tools_alarms', label: 'Будильники', subtitle: 'Расписание звуковых сигналов' },
      { id: 'tools_reminders', label: 'Напоминания', subtitle: 'Голосовые и текстовые напоминания' },
    ],
  },
  {
    key: 'ai',
    label: 'Ассистент',
    items: [
      { id: 'ai_chat', label: 'Чат', subtitle: 'Диалог с ассистентом и локальный парсер команд' },
      { id: 'ai_config', label: 'Настройки', subtitle: 'Провайдеры ИИ: GigaChat и OpenAI API' },
    ],
  },
  {
    key: 'system',
    label: 'Настройки',
    items: [
      { id: 'system', label: 'Система', subtitle: 'Телеметрия платы, время, безопасность, обновления и питание' },
      { id: 'network', label: 'Сеть и Bluetooth', subtitle: 'Wi-Fi, сопряжение Bluetooth и вывод звука A2DP' },
      { id: 'logs', label: 'Журнал событий', subtitle: 'Логи системного сервиса колонки (kamishd)' },
    ],
  },
];

export const PLUGINS_CATALOG_META: NavLeaf = {
  id: 'plugins',
  label: 'Каталог плагинов',
  subtitle: 'Каталог, импорт и управление установленными плагинами',
};
