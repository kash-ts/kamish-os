import React, { useState } from 'react';
import {
  LogOut,
  Menu,
  X,
} from 'lucide-react';
import type { FullStatus } from '../types';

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
  | 'system'
  | 'logs';

const NAV_ITEMS: Array<{
  id: NavTab;
  label: string;
  subtitle: string;
}> = [
  { id: 'overview', label: 'Обзор', subtitle: 'Состояние колонки и быстрое управление' },
  { id: 'voice', label: 'Голос и звук', subtitle: 'Громкость ES8389, Vosk STT и диктор Silero v4' },
];

const MUSIC_SUBITEMS: Array<{
  id: NavTab;
  label: string;
  subtitle: string;
}> = [
  { id: 'music_player', label: 'Плеер', subtitle: 'Поиск через Lavalink v4, радио и плеер MPV' },
  { id: 'music_config', label: 'Конфигурация', subtitle: 'Lavalink v4, провайдеры и авторизация' },
];

const AI_SUBITEMS: Array<{
  id: NavTab;
  label: string;
  subtitle: string;
}> = [
  { id: 'ai_chat', label: 'Чат', subtitle: 'Диалог с ассистентом и локальный парсер команд' },
  { id: 'ai_config', label: 'Конфигурация', subtitle: 'Настройка провайдеров ИИ: GigaChat и OpenAI API' },
];

const SMARTHOME_SUBITEMS: Array<{
  id: NavTab;
  label: string;
  subtitle: string;
}> = [
  { id: 'smarthome_devices', label: 'Устройства', subtitle: 'Локальное управление Tuya и Zigbee-устройствами' },
  { id: 'smarthome_scenes', label: 'Сценарии', subtitle: 'Настройка и активация локальных сценариев' },
  { id: 'smarthome_config', label: 'Конфигурация', subtitle: 'Шлюзы, Wi-Fi устройства и ключи Tuya Cloud' },
];

const TOOLS_SUBITEMS: Array<{
  id: NavTab;
  label: string;
  subtitle: string;
}> = [
  { id: 'tools_alarms', label: 'Будильники', subtitle: 'Расписание звуковых сигналов' },
  { id: 'tools_reminders', label: 'Напоминания', subtitle: 'Голосовые и текстовые напоминания' },
];

const SYSTEM_SUBITEMS: Array<{
  id: NavTab;
  label: string;
  subtitle: string;
}> = [
  { id: 'system', label: 'Конфигурация', subtitle: 'Телеметрия платы, время, безопасность и питание' },
  { id: 'network', label: 'Network & Bluetooth', subtitle: 'Wi-Fi, сопряжение Bluetooth и вывод звука A2DP' },
  { id: 'logs', label: 'Журнал событий', subtitle: 'Логи системного сервиса колонки (kamishd)' },
];

interface LayoutProps {
  tab: NavTab;
  onTab: (t: NavTab) => void;
  status: FullStatus | null;
  onLogout: () => void;
  children: React.ReactNode;
}

export const Layout: React.FC<LayoutProps> = ({
  tab,
  onTab,
  onLogout,
  children,
}) => {
  const [mobileOpen, setMobileOpen] = useState(false);
  const [musicOpen, setMusicOpen] = useState(
    tab === 'music_player' || tab === 'music_config'
  );
  const [smartHomeOpen, setSmartHomeOpen] = useState(
    tab === 'smarthome_devices' || tab === 'smarthome_scenes' || tab === 'smarthome_config'
  );
  const [toolsOpen, setToolsOpen] = useState(
    tab === 'tools_alarms' || tab === 'tools_reminders'
  );
  const [aiOpen, setAiOpen] = useState(tab === 'ai_chat' || tab === 'ai_config');
  const [systemOpen, setSystemOpen] = useState(
    tab === 'system' || tab === 'logs' || tab === 'network'
  );
  const activeMeta =
    NAV_ITEMS.find((i) => i.id === tab) ??
    MUSIC_SUBITEMS.find((i) => i.id === tab) ??
    SMARTHOME_SUBITEMS.find((i) => i.id === tab) ??
    TOOLS_SUBITEMS.find((i) => i.id === tab) ??
    AI_SUBITEMS.find((i) => i.id === tab) ??
    SYSTEM_SUBITEMS.find((i) => i.id === tab) ??
    NAV_ITEMS[0];

  return (
    <div className="min-h-screen flex">
      {mobileOpen && (
        <div
          className="fixed inset-0 bg-slate-900/30 z-40 lg:hidden"
          onClick={() => setMobileOpen(false)}
        />
      )}

      <aside
        className={`fixed top-0 bottom-0 left-0 z-50 w-64 bg-white border-r border-slate-200 flex flex-col transition-transform lg:translate-x-0 ${
          mobileOpen ? 'translate-x-0' : '-translate-x-full'
        }`}
      >
        <div className="h-16 px-6 border-b border-slate-200 flex items-center justify-between">
          <div className="flex items-baseline gap-2">
            <span className="font-bold text-lg tracking-tight text-slate-900">Kamish</span>
          </div>
          <button
            type="button"
            onClick={() => setMobileOpen(false)}
            className="lg:hidden p-2 text-slate-500 hover:text-slate-900 rounded-lg"
            aria-label="Закрыть меню"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <nav className="flex-1 p-4 space-y-1 overflow-y-auto">
          {NAV_ITEMS.map((item) => {
            const active = tab === item.id;
            return (
              <button
                key={item.id}
                type="button"
                onClick={() => {
                  onTab(item.id);
                  setMobileOpen(false);
                }}
                className={`w-full flex items-center gap-3 px-3 py-2 text-sm font-medium rounded-lg transition-colors cursor-pointer ${
                  active
                    ? 'bg-slate-100 text-slate-900'
                    : 'text-slate-600 hover:bg-slate-50 hover:text-slate-900'
                }`}
              >

                <span>{item.label}</span>
              </button>
            );
          })}

          <div className="pt-1">
            <button
              type="button"
              onClick={() => setMusicOpen((v) => !v)}
              className="w-full flex items-center px-3 py-2 text-sm font-medium rounded-lg transition-colors cursor-pointer text-slate-600 hover:text-slate-900"
            >
              <span>Музыка</span>
            </button>

            {musicOpen && (
              <div className="mt-1 ml-4 pl-3 border-l border-slate-200 space-y-1">
                {MUSIC_SUBITEMS.map((sub) => {
                  const active = tab === sub.id;
                  return (
                    <button
                      key={sub.id}
                      type="button"
                      onClick={() => {
                        onTab(sub.id);
                        setMobileOpen(false);
                      }}
                      className={`w-full text-left px-3 py-2 text-sm font-medium rounded-lg transition-colors cursor-pointer ${
                        active
                          ? 'bg-slate-100 text-slate-900'
                          : 'text-slate-600 hover:bg-slate-50 hover:text-slate-900'
                      }`}
                    >
                      {sub.label}
                    </button>
                  );
                })}
              </div>
            )}
          </div>

          <div className="pt-1">
            <button
              type="button"
              onClick={() => setSmartHomeOpen((v) => !v)}
              className="w-full flex items-center px-3 py-2 text-sm font-medium rounded-lg transition-colors cursor-pointer text-slate-600 hover:text-slate-900"
            >
              <span>Умный дом</span>
            </button>

            {smartHomeOpen && (
              <div className="mt-1 ml-4 pl-3 border-l border-slate-200 space-y-1">
                {SMARTHOME_SUBITEMS.map((sub) => {
                  const active = tab === sub.id;
                  return (
                    <button
                      key={sub.id}
                      type="button"
                      onClick={() => {
                        onTab(sub.id);
                        setMobileOpen(false);
                      }}
                      className={`w-full text-left px-3 py-2 text-sm font-medium rounded-lg transition-colors cursor-pointer ${
                        active
                          ? 'bg-slate-100 text-slate-900'
                          : 'text-slate-600 hover:bg-slate-50 hover:text-slate-900'
                      }`}
                    >
                      {sub.label}
                    </button>
                  );
                })}
              </div>
            )}
          </div>

          <div className="pt-1">
            <button
              type="button"
              onClick={() => setToolsOpen((v) => !v)}
              className="w-full flex items-center px-3 py-2 text-sm font-medium rounded-lg transition-colors cursor-pointer text-slate-600 hover:text-slate-900"
            >
              <span>Инструменты</span>
            </button>

            {toolsOpen && (
              <div className="mt-1 ml-4 pl-3 border-l border-slate-200 space-y-1">
                {TOOLS_SUBITEMS.map((sub) => {
                  const active = tab === sub.id;
                  return (
                    <button
                      key={sub.id}
                      type="button"
                      onClick={() => {
                        onTab(sub.id);
                        setMobileOpen(false);
                      }}
                      className={`w-full text-left px-3 py-2 text-sm font-medium rounded-lg transition-colors cursor-pointer ${
                        active
                          ? 'bg-slate-100 text-slate-900'
                          : 'text-slate-600 hover:bg-slate-50 hover:text-slate-900'
                      }`}
                    >
                      {sub.label}
                    </button>
                  );
                })}
              </div>
            )}
          </div>

          <div className="pt-1">
            <button
              type="button"
              onClick={() => setAiOpen((v) => !v)}
              className="w-full flex items-center px-3 py-2 text-sm font-medium rounded-lg transition-colors cursor-pointer text-slate-600 hover:text-slate-900"
            >
              <span>Ассистент ИИ</span>
            </button>

            {aiOpen && (
              <div className="mt-1 ml-4 pl-3 border-l border-slate-200 space-y-1">
                {AI_SUBITEMS.map((sub) => {
                  const active = tab === sub.id;
                  return (
                    <button
                      key={sub.id}
                      type="button"
                      onClick={() => {
                        onTab(sub.id);
                        setMobileOpen(false);
                      }}
                      className={`w-full text-left px-3 py-2 text-sm font-medium rounded-lg transition-colors cursor-pointer ${
                        active
                          ? 'bg-slate-100 text-slate-900'
                          : 'text-slate-600 hover:bg-slate-50 hover:text-slate-900'
                      }`}
                    >
                      {sub.label}
                    </button>
                  );
                })}
              </div>
            )}
          </div>

          <div className="pt-1">
            <button
              type="button"
              onClick={() => setSystemOpen((v) => !v)}
              className="w-full flex items-center px-3 py-2 text-sm font-medium rounded-lg transition-colors cursor-pointer text-slate-600 hover:text-slate-900"
            >
              <span>Система</span>
            </button>

            {systemOpen && (
              <div className="mt-1 ml-4 pl-3 border-l border-slate-200 space-y-1">
                {SYSTEM_SUBITEMS.map((sub) => {
                  const active = tab === sub.id;
                  return (
                    <button
                      key={sub.id}
                      type="button"
                      onClick={() => {
                        onTab(sub.id);
                        setMobileOpen(false);
                      }}
                      className={`w-full text-left px-3 py-2 text-sm font-medium rounded-lg transition-colors cursor-pointer ${
                        active
                          ? 'bg-slate-100 text-slate-900'
                          : 'text-slate-600 hover:bg-slate-50 hover:text-slate-900'
                      }`}
                    >
                      {sub.label}
                    </button>
                  );
                })}
              </div>
            )}
          </div>
        </nav>

        <div className="p-4 border-t border-slate-200">
          <button
            type="button"
            onClick={onLogout}
            className="w-full flex items-center gap-3 px-3 py-2 text-sm font-medium text-slate-600 hover:text-rose-700 hover:bg-rose-50 rounded-lg transition-colors cursor-pointer"
          >
            <LogOut className="w-4 h-4 shrink-0" />
            <span>Выход</span>
          </button>
        </div>
      </aside>

      <div className="flex-1 lg:pl-64 flex flex-col min-w-0">
        <header className="lg:hidden h-14 bg-white border-b border-slate-200 px-4 flex items-center justify-between sticky top-0 z-30 relative">
          <button
            type="button"
            onClick={() => setMobileOpen(true)}
            className="p-2 rounded-lg border border-slate-200 text-slate-600 hover:bg-slate-100"
            aria-label="Открыть меню"
          >
            <Menu className="w-4 h-4" />
          </button>
          <span className="absolute left-1/2 -translate-x-1/2 text-sm font-semibold text-slate-900 truncate max-w-[60%] pointer-events-none">
            {activeMeta.label}
          </span>
        </header>

        <main className="flex-1 p-4 sm:p-8 max-w-6xl w-full mx-auto space-y-6">
          {children}
        </main>
      </div>
    </div>
  );
};
