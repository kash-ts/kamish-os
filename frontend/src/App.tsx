import React, { useCallback, useEffect, useState } from 'react';
import { api } from './api';
import { LoginScreen } from './components/AuthScreens';
import { Layout, type NavTab } from './components/Layout';
import { AiPage } from './pages/AiPage';
import { AlarmsPage } from './pages/AlarmsPage';
import { MusicPage } from './pages/MusicPage';
import { NetworkVpnPage } from './pages/NetworkVpnPage';
import { OverviewPage } from './pages/OverviewPage';
import { PluginDetailPage, type PluginSummary } from './pages/PluginDetailPage';
import { PluginsPage } from './pages/PluginsPage';
import { SetupWizardPage } from './pages/SetupWizardPage';
import { SmartHomePage } from './pages/SmartHomePage';
import { SystemLogsPage } from './pages/SystemLogsPage';
import { SystemSettingsPage } from './pages/SystemSettingsPage';
import { VoiceAudioPage } from './pages/VoiceAudioPage';
import type { Alarm, AuthUser, FullStatus, Reminder } from './types';

const VALID_TABS: readonly NavTab[] = [
  'overview',
  'smarthome_devices',
  'smarthome_scenes',
  'smarthome_config',
  'voice',
  'music_player',
  'music_config',
  'tools_alarms',
  'tools_reminders',
  'ai_chat',
  'ai_config',
  'network',
  'plugins',
  'system',
  'logs',
];

const TAB_STORAGE_KEY = 'kamish_active_tab';

function getInitialTab(): NavTab {
  try {
    const saved = window.localStorage.getItem(TAB_STORAGE_KEY);
    if (saved === 'net_wifi' || saved === 'net_bt') {
      return 'network';
    }
    if (saved === 'music') {
      return 'music_player';
    }
    if (saved && (saved.startsWith('plugin:') || (VALID_TABS as readonly string[]).includes(saved))) {
      return saved as NavTab;
    }
  } catch {
    // ignore storage errors
  }
  return 'overview';
}

export const App: React.FC = () => {
  const [user, setUser] = useState<AuthUser | null>(null);
  const [checking, setChecking] = useState(true);
  const [tab, setTab] = useState<NavTab>(getInitialTab);
  const [dirty, setDirty] = useState(false);
  const [status, setStatus] = useState<FullStatus | null>(null);
  const [alarms, setAlarms] = useState<Alarm[]>([]);
  const [reminders, setReminders] = useState<Reminder[]>([]);
  const [installedPlugins, setInstalledPlugins] = useState<PluginSummary[]>([]);
  const [connectionLost, setConnectionLost] = useState(false);

  const refreshPlugins = useCallback(async () => {
    try {
      const res = await api.pluginsList();
      setInstalledPlugins(res.plugins as PluginSummary[]);
    } catch {
      // ignore plugin list errors during transient reconnects
    }
  }, []);

  const checkAuth = useCallback(async () => {
    setChecking(true);
    try {
      const res = await api.session();
      setUser(res.user);
    } catch {
      setUser(null);
    } finally {
      setChecking(false);
    }
  }, []);

  const refresh = useCallback(async () => {
    try {
      const [st, al, rem] = await Promise.all([
        api.status(),
        api.listAlarms(),
        api.listReminders(),
      ]);
      setStatus(st);
      setAlarms(al.alarms);
      setReminders(rem.reminders);
      setConnectionLost(false);
    } catch {
      setConnectionLost(true);
    }
  }, []);

  useEffect(() => {
    checkAuth();
  }, [checkAuth]);

  useEffect(() => {
    if (!user) return;
    refresh();
    refreshPlugins();
    const timer = setInterval(refresh, 10000);

    let ws: WebSocket | null = null;
    let reconnectTimer: number | null = null;
    let closedByCleanup = false;
    let hadConnected = false;

    const connectWs = () => {
      if (closedByCleanup) return;
      const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
      ws = new WebSocket(`${proto}//${window.location.host}/api/events`);
      ws.onopen = () => {
        hadConnected = true;
        setConnectionLost(false);
        refresh();
      };
      ws.onclose = () => {
        if (closedByCleanup) return;
        if (hadConnected) {
          setConnectionLost(true);
        }
        reconnectTimer = window.setTimeout(connectWs, 2500);
      };
      ws.onmessage = () => refresh();
    };

    connectWs();

    return () => {
      closedByCleanup = true;
      clearInterval(timer);
      if (reconnectTimer !== null) clearTimeout(reconnectTimer);
      ws?.close();
    };
  }, [user, refresh]);

  useEffect(() => {
    if (!dirty) return;
    const onBeforeUnload = (e: BeforeUnloadEvent) => {
      e.preventDefault();
      e.returnValue = '';
    };
    window.addEventListener('beforeunload', onBeforeUnload);
    return () => window.removeEventListener('beforeunload', onBeforeUnload);
  }, [dirty]);

  const handleTabChange = useCallback(
    (next: NavTab) => {
      if (next === tab) return;
      if (dirty && !window.confirm('Настройки изменены и не сохранены. Покинуть страницу без сохранения?')) {
        return;
      }
      setDirty(false);
      setTab(next);
      try {
        window.localStorage.setItem(TAB_STORAGE_KEY, next);
      } catch {
        // ignore storage errors
      }
    },
    [dirty, tab]
  );

  if (checking) {
    return (
      <div className="min-h-screen flex items-center justify-center">
        <div
          role="status"
          aria-label="Загрузка"
          className="w-5 h-5 border-2 border-slate-300 border-t-slate-600 rounded-full animate-spin"
        />
      </div>
    );
  }

  if (!user) {
    return <LoginScreen onSuccess={(u) => setUser(u)} />;
  }

  if (!status) {
    return (
      <div className="min-h-screen flex items-center justify-center">
        <div
          role="status"
          aria-label="Загрузка"
          className="w-5 h-5 border-2 border-slate-300 border-t-slate-600 rounded-full animate-spin"
        />
      </div>
    );
  }

  if (!status.setup_completed || user.must_change_password) {
    return (
      <SetupWizardPage
        user={user}
        status={status}
        onRefresh={refresh}
        onPasswordChanged={checkAuth}
        onComplete={refresh}
        onLogout={() => api.logout().finally(() => setUser(null))}
      />
    );
  }

  return (
    <>
      {connectionLost && (
        <div className="fixed inset-0 z-[100] bg-slate-900/20 backdrop-blur-[1px] flex items-center justify-center p-4">
          <div className="bg-white border border-slate-300 rounded-xl px-6 py-4 shadow-lg text-center space-y-1 max-w-sm">
            <div className="text-sm font-semibold text-slate-900">
              Соединение с колонкой потеряно
            </div>
            <div className="text-xs text-slate-600">
              Пытаемся восстановить подключение…
            </div>
          </div>
        </div>
      )}
      <div className={connectionLost ? 'grayscale opacity-60 pointer-events-none select-none' : ''}>
        {status.audio.alarm_ringing && (
          <div className="bg-amber-50 border-b border-amber-200 px-4 py-2.5 flex items-center justify-between gap-3">
            <span className="text-xs font-medium text-amber-900">
              Будильник сейчас звенит
            </span>
            <button
              type="button"
              onClick={() => api.stopAlarm().then(refresh)}
              className="px-3 py-1.5 bg-slate-900 text-white text-xs font-medium rounded-lg hover:bg-slate-800 cursor-pointer"
            >
              Выключить будильник
            </button>
          </div>
        )}
        <Layout
          tab={tab}
          onTab={handleTabChange}
          status={status}
          installedPlugins={installedPlugins}
          onLogout={() => api.logout().finally(() => setUser(null))}
        >
          {tab === 'overview' && (
            <OverviewPage
              status={status}
              alarms={alarms}
              reminders={reminders}
              onRefresh={refresh}
              onNavigate={handleTabChange}
            />
          )}
          {tab === 'smarthome_devices' && <SmartHomePage section="devices" onDirtyChange={setDirty} />}
          {tab === 'smarthome_scenes' && <SmartHomePage section="scenes" onDirtyChange={setDirty} />}
          {tab === 'smarthome_config' && <SmartHomePage section="config" onDirtyChange={setDirty} />}
          {tab === 'voice' && <VoiceAudioPage status={status} onRefresh={refresh} />}
          {tab === 'music_player' && <MusicPage section="player" status={status} onRefresh={refresh} />}
          {tab === 'music_config' && <MusicPage section="config" status={status} onRefresh={refresh} />}
          {tab === 'tools_alarms' && (
            <AlarmsPage section="alarms" alarms={alarms} reminders={reminders} onRefresh={refresh} />
          )}
          {tab === 'tools_reminders' && (
            <AlarmsPage section="reminders" alarms={alarms} reminders={reminders} onRefresh={refresh} />
          )}
          {tab === 'ai_chat' && <AiPage section="chat" status={status} onRefresh={refresh} />}
          {tab === 'ai_config' && <AiPage section="config" status={status} onRefresh={refresh} />}
          {tab === 'network' && <NetworkVpnPage status={status} onRefresh={refresh} />}
          {tab === 'plugins' && (
            <PluginsPage
              onOpenPlugin={(id) => handleTabChange(`plugin:${id}` as NavTab)}
              onPluginsChanged={refreshPlugins}
            />
          )}
          {tab.startsWith('plugin:') && (
            <PluginDetailPage
              pluginId={tab.slice('plugin:'.length)}
              plugin={installedPlugins.find((p) => p.id === tab.slice('plugin:'.length)) ?? null}
              onBack={() => handleTabChange('plugins')}
              onChanged={refreshPlugins}
            />
          )}
          {tab === 'system' && <SystemSettingsPage status={status} />}
          {tab === 'logs' && <SystemLogsPage />}
        </Layout>
      </div>
    </>
  );
};
