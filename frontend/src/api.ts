import type {
  AiAskRequest,
  AiPersona,
  AiProviderStatus,
  AiResponse,
  Alarm,
  AuthUser,
  ChatMessage,
  DashboardLayout,
  DiscoveredTuyaDevice,
  FullStatus,
  MemoryFact,
  MemorySnapshot,
  MusicStatus,
  PendingAction,
  RadioStation,
  Reminder,
  SmartDevice,
  SmartGateway,
  SmartRoom,
  SmartScene,
  SystemTimeInfo,
  Track,
  TuyaCloudStatus,
  UpdateAiConfigRequest,
  UpsertMemoryFactRequest,
  UpsertPersonaRequest,
  WifiNetwork,
} from './types';

export class ApiError extends Error {
  retryAfterSecs?: number;
  remainingAttempts?: number;

  constructor(message: string, retryAfterSecs?: number, remainingAttempts?: number) {
    super(message);
    this.retryAfterSecs = retryAfterSecs;
    this.remainingAttempts = remainingAttempts;
  }
}

async function req<T>(url: string, init?: RequestInit): Promise<T> {
  const res = await fetch(url, {
    credentials: 'include',
    headers: { 'Content-Type': 'application/json', ...(init?.headers || {}) },
    ...init,
  });
  if (!res.ok) {
    let msg = `HTTP ${res.status}`;
    let retryAfterSecs: number | undefined;
    let remainingAttempts: number | undefined;
    try {
      const data = await res.json();
      if (data?.error) msg = data.error;
      if (typeof data?.retry_after_secs === 'number') {
        retryAfterSecs = data.retry_after_secs;
      }
      if (typeof data?.remaining_attempts === 'number') {
        remainingAttempts = data.remaining_attempts;
      }
    } catch {
      // ignore
    }
    throw new ApiError(msg, retryAfterSecs, remainingAttempts);
  }
  return res.json() as Promise<T>;
}

export const api = {
  // Auth
  login: (username: string, password: string) =>
    req<{ token: string; user: AuthUser }>('/api/auth/login', {
      method: 'POST',
      body: JSON.stringify({ username, password }),
    }),
  session: () => req<{ authenticated: boolean; user: AuthUser }>('/api/auth/session'),
  changePassword: (old_password: string, new_password: string) =>
    req<{ status: string }>('/api/auth/change-password', {
      method: 'POST',
      body: JSON.stringify({ old_password, new_password }),
    }),
  logout: () => req<{ status: string }>('/api/auth/logout', { method: 'POST' }),

  // Status & Setup
  status: () => req<FullStatus>('/api/status'),
  completeSetup: () => req<{ status: string }>('/api/setup/complete', { method: 'POST' }),
  dashboardLayout: () => req<{ layout: DashboardLayout | null }>('/api/dashboard/layout'),
  saveDashboardLayout: (layout: DashboardLayout) =>
    req<{ layout: DashboardLayout }>('/api/dashboard/layout', {
      method: 'PUT',
      body: JSON.stringify(layout),
    }),

  // Audio
  setVolume: (volume: number) =>
    req<{ volume: number; safe_ceiling: number }>('/api/audio/volume', {
      method: 'POST',
      body: JSON.stringify({ volume }),
    }),
  setMute: (muted: boolean) =>
    req<{ muted: boolean }>('/api/audio/mute', {
      method: 'POST',
      body: JSON.stringify({ muted }),
    }),
  setRoute: (route: string) =>
    req<{ route: string }>('/api/audio/route', {
      method: 'POST',
      body: JSON.stringify({ route }),
    }),
  testTone: () => req<{ status: string }>('/api/audio/test-tone', { method: 'POST' }),

  // Speech
  setVoice: (voice: string) =>
    req<{ status: string }>('/api/speech/voice', {
      method: 'POST',
      body: JSON.stringify({ voice }),
    }),
  speak: (text: string) =>
    req<{ status: string }>('/api/speech/speak', {
      method: 'POST',
      body: JSON.stringify({ text }),
    }),
  startCapture: () => req<{ started: boolean }>('/api/speech/capture/start', { method: 'POST' }),
  stopCapture: () => req<{ stopped: boolean }>('/api/speech/capture/stop', { method: 'POST' }),

  // Music
  musicSearch: (q: string, source: string) =>
    req<{ tracks: Track[] }>(
      `/api/music/search?q=${encodeURIComponent(q)}&source=${encodeURIComponent(source)}`,
    ),
  musicPlay: (payload: { query?: string; source?: string; track?: Track }) =>
    req<MusicStatus>('/api/music/play', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),
  musicPause: () => req<MusicStatus>('/api/music/pause', { method: 'POST' }),
  musicResume: () => req<MusicStatus>('/api/music/resume', { method: 'POST' }),
  musicStop: () => req<MusicStatus>('/api/music/stop', { method: 'POST' }),
  musicNext: () => req<MusicStatus>('/api/music/next', { method: 'POST' }),
  musicRadio: () => req<{ stations: RadioStation[] }>('/api/music/radio'),
  musicConfig: () =>
    req<{ yandex_configured: boolean; vk_configured: boolean }>('/api/music/config'),
  updateMusicConfig: (payload: { yandex_token?: string; vk_token?: string }) =>
    req<{
      yandex_configured: boolean;
      vk_configured: boolean;
      restarted: boolean;
      message: string;
    }>('/api/music/config', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  // Alarms & Reminders
  listAlarms: () => req<{ alarms: Alarm[] }>('/api/alarms'),
  createAlarm: (time: string, recurrence: string, label: string) =>
    req<Alarm>('/api/alarms', {
      method: 'POST',
      body: JSON.stringify({ time, recurrence, label }),
    }),
  toggleAlarm: (id: string, enabled: boolean) =>
    req<{ status: string }>(`/api/alarms/${id}/toggle`, {
      method: 'POST',
      body: JSON.stringify({ enabled }),
    }),
  deleteAlarm: (id: string) => req<{ status: string }>(`/api/alarms/${id}`, { method: 'DELETE' }),
  stopAlarm: () =>
    req<{ stopped: boolean; alarm_ringing: boolean }>('/api/alarms/stop', { method: 'POST' }),

  listReminders: () => req<{ reminders: Reminder[] }>('/api/reminders'),
  createReminder: (text: string, minutes: number) =>
    req<Reminder>('/api/reminders', {
      method: 'POST',
      body: JSON.stringify({ text, minutes }),
    }),
  deleteReminder: (id: string) =>
    req<{ status: string }>(`/api/reminders/${id}`, { method: 'DELETE' }),

  // AI
  aiConfig: (body: UpdateAiConfigRequest) =>
    req<AiProviderStatus>('/api/ai/config', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  aiAsk: (prompt: string, speak = false, session_id?: string, persona_id?: string) => {
    const payload: AiAskRequest = { prompt, speak, session_id, persona_id };
    return req<AiResponse>('/api/ai/ask', {
      method: 'POST',
      body: JSON.stringify(payload),
    });
  },
  aiAskStream: async (
    prompt: string,
    speak: boolean,
    handlers: {
      onChunk: (delta: string) => void;
      onToolCall?: (tool: unknown) => void;
      onDone?: (resp: AiResponse) => void;
    },
    session_id?: string,
    persona_id?: string
  ): Promise<void> => {
    const payload: AiAskRequest = { prompt, speak, session_id, persona_id };
    const res = await fetch('/api/ai/ask/stream', {
      method: 'POST',
      credentials: 'include',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
    });
    if (!res.ok || !res.body) {
      const body = await res.json().catch(() => ({}));
      throw new Error(body.error || `HTTP ${res.status}`);
    }
    const reader = res.body.getReader();
    const decoder = new TextDecoder();
    let buffer = '';
    while (true) {
      const { value, done } = await reader.read();
      if (done) break;
      buffer += decoder.decode(value, { stream: true });
      const blocks = buffer.split(/\r?\n\r?\n/);
      buffer = blocks.pop() ?? '';
      for (const block of blocks) {
        const dataLine = block
          .split(/\r?\n/)
          .find((l) => l.startsWith('data:'));
        if (!dataLine) continue;
        const jsonStr = dataLine.slice(5).trim();
        if (!jsonStr) continue;
        const ev = JSON.parse(jsonStr);
        if (ev.type === 'chunk' && typeof ev.delta === 'string') {
          handlers.onChunk(ev.delta);
        } else if (ev.type === 'tool_call') {
          handlers.onToolCall?.(ev);
        } else if (ev.type === 'done') {
          handlers.onDone?.(ev as AiResponse);
        } else if (ev.type === 'error') {
          throw new Error(ev.message || 'Ошибка потокового ответа ИИ');
        }
      }
    }
  },
  getAiHistory: (sessionId?: string, memoryScope?: string) => {
    const params = new URLSearchParams();
    if (sessionId) params.set('session_id', sessionId);
    if (memoryScope) params.set('memory_scope', memoryScope);
    const qs = params.toString();
    return req<{ messages: ChatMessage[] }>(qs ? `/api/ai/history?${qs}` : '/api/ai/history');
  },
  aiHistory: (session_id?: string, memory_scope?: string) =>
    api.getAiHistory(session_id, memory_scope),

  getAiMemory: (memoryScope?: string) =>
    req<MemorySnapshot>(
      memoryScope
        ? `/api/ai/memory?memory_scope=${encodeURIComponent(memoryScope)}`
        : '/api/ai/memory'
    ),
  upsertAiMemoryFact: (body: UpsertMemoryFactRequest) =>
    req<MemoryFact>('/api/ai/memory/facts', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  deleteAiMemoryFact: (id: string) =>
    req<{ deleted: string }>(`/api/ai/memory/facts/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),

  getAiPending: (memoryScope?: string) =>
    req<{ actions: PendingAction[] }>(
      memoryScope
        ? `/api/ai/pending?memory_scope=${encodeURIComponent(memoryScope)}`
        : '/api/ai/pending'
    ),
  cancelAiPending: (id: string) =>
    req<{ cancelled: string }>(`/api/ai/pending/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),

  getAiPersonas: () =>
    req<{ personas: AiPersona[]; active_persona_id: string }>('/api/ai/personas'),
  upsertAiPersona: (body: UpsertPersonaRequest) =>
    req<AiPersona>('/api/ai/personas', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  deleteAiPersona: (id: string) =>
    req<{ deleted: string }>(`/api/ai/personas/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),
  activateAiPersona: (id: string) =>
    req<AiPersona>(`/api/ai/personas/${encodeURIComponent(id)}/activate`, {
      method: 'POST',
    }),

  // Network & Bluetooth
  wifiScan: () => req<{ networks: WifiNetwork[] }>('/api/network/scan'),
  wifiConnect: (ssid: string, password?: string) =>
    req<{ status: string }>('/api/network/connect', {
      method: 'POST',
      body: JSON.stringify({ ssid, password }),
    }),
  btPower: (enabled: boolean) =>
    req<{ status: string }>('/api/bluetooth/power', {
      method: 'POST',
      body: JSON.stringify({ enabled }),
    }),
  btDiscoverable: (enabled: boolean) =>
    req<{ status: string }>('/api/bluetooth/discoverable', {
      method: 'POST',
      body: JSON.stringify({ enabled }),
    }),
  btConnect: (mac: string) =>
    req<{ status: string }>('/api/bluetooth/connect', {
      method: 'POST',
      body: JSON.stringify({ mac }),
    }),
  btDisconnect: (mac: string) =>
    req<{ status: string }>('/api/bluetooth/disconnect', {
      method: 'POST',
      body: JSON.stringify({ mac }),
    }),

  // System
  systemSetHostname: (hostname: string) =>
    req<{ hostname: string; local_url: string }>('/api/system/hostname', {
      method: 'POST',
      body: JSON.stringify({ hostname }),
    }),
  reboot: () => req<{ status: string }>('/api/system/reboot', { method: 'POST' }),
  poweroff: () => req<{ status: string }>('/api/system/poweroff', { method: 'POST' }),
  systemTime: () => req<SystemTimeInfo>('/api/system/time'),
  systemSetTime: (body: { timezone?: string; ntp_enabled?: boolean }) =>
    req<SystemTimeInfo>('/api/system/time', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  systemLogs: (lines = 1000) => req<{ lines: string[] }>(`/api/system/logs?lines=${lines}`),
  systemLogsClear: () => req<{ ok: boolean }>('/api/system/logs/clear', { method: 'POST' }),
  systemLogLevel: () => req<{ level: string }>('/api/system/logs/level'),
  systemSetLogLevel: (level: string) =>
    req<{ level: string }>('/api/system/logs/level', {
      method: 'POST',
      body: JSON.stringify({ level }),
    }),

  // Smart Home
  shDiscovered: () => req<{ devices: DiscoveredTuyaDevice[] }>('/api/smarthome/discovered'),
  shGateways: () => req<{ gateways: SmartGateway[] }>('/api/smarthome/gateways'),
  shSaveGateway: (body: {
    gw_id: string;
    name: string;
    ip: string;
    version: string;
    local_key: string;
    is_gateway: boolean;
  }) =>
    req<SmartGateway>('/api/smarthome/gateways', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  shDeleteGateway: (gwId: string) =>
    req<{ deleted: string }>(`/api/smarthome/gateways/${encodeURIComponent(gwId)}`, {
      method: 'DELETE',
    }),
  shSyncGatewayCloud: (gwId: string) =>
    req<{ synced: number }>(`/api/smarthome/gateways/${encodeURIComponent(gwId)}/sync-cloud`, {
      method: 'POST',
    }),
  shCloudStatus: () => req<TuyaCloudStatus>('/api/smarthome/cloud/status'),
  shCloudConfig: (body: { client_id: string; secret: string; region: string }) =>
    req<TuyaCloudStatus>('/api/smarthome/cloud/config', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  shDevices: () => req<{ devices: SmartDevice[] }>('/api/smarthome/devices'),
  shSaveDevice: (body: {
    id?: string;
    gw_id: string;
    cid?: string | null;
    name: string;
    room: string;
    aliases: string[];
    category: string;
    power_dp: string;
    configured: boolean;
  }) =>
    req<SmartDevice>('/api/smarthome/devices', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  shDeleteDevice: (id: string) =>
    req<{ deleted: string }>(`/api/smarthome/devices/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),
  shSetPower: (id: string, on: boolean) =>
    req<{ ok: boolean }>(`/api/smarthome/devices/${encodeURIComponent(id)}/power`, {
      method: 'POST',
      body: JSON.stringify({ on }),
    }),
  shSetDps: (id: string, dps: Record<string, unknown>) =>
    req<{ ok: boolean }>(`/api/smarthome/devices/${encodeURIComponent(id)}/dps`, {
      method: 'POST',
      body: JSON.stringify({ dps }),
    }),
  shSetBrightness: (id: string, percent: number) =>
    req<{ ok: boolean }>(`/api/smarthome/devices/${encodeURIComponent(id)}/brightness`, {
      method: 'POST',
      body: JSON.stringify({ percent }),
    }),
  shSetColor: (id: string, color: string) =>
    req<{ ok: boolean }>(`/api/smarthome/devices/${encodeURIComponent(id)}/color`, {
      method: 'POST',
      body: JSON.stringify({ color }),
    }),
  shSetPairing: (active: boolean) =>
    req<{ active: boolean }>('/api/smarthome/pairing', {
      method: 'POST',
      body: JSON.stringify({ active }),
    }),
  shScenes: () => req<{ scenes: SmartScene[] }>('/api/smarthome/scenes'),
  shSaveScene: (body: {
    id?: string;
    name: string;
    aliases: string[];
    actions: SmartScene['actions'];
  }) =>
    req<SmartScene>('/api/smarthome/scenes', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  shDeleteScene: (id: string) =>
    req<{ deleted: string }>(`/api/smarthome/scenes/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),
  shActivateScene: (id: string) =>
    req<SmartScene>(`/api/smarthome/scenes/${encodeURIComponent(id)}/activate`, {
      method: 'POST',
    }),
  shRooms: () => req<{ rooms: SmartRoom[] }>('/api/smarthome/rooms'),
  shCreateRoom: (name: string) =>
    req<SmartRoom>('/api/smarthome/rooms', {
      method: 'POST',
      body: JSON.stringify({ name }),
    }),
  shDeleteRoom: (id: string) =>
    req<{ deleted: string }>(`/api/smarthome/rooms/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),
  shRoomPower: (room: string, on: boolean) =>
    req<{ room: string; count: number; on: boolean }>(
      `/api/smarthome/rooms/${encodeURIComponent(room)}/power`,
      {
        method: 'POST',
        body: JSON.stringify({ on }),
      },
    ),
  shPowerAll: (on: boolean) =>
    req<{ count: number; on: boolean }>('/api/smarthome/power-all', {
      method: 'POST',
      body: JSON.stringify({ on }),
    }),
  shProviderStatus: () =>
    req<{
      plugin_installed: boolean;
      plugin_enabled: boolean;
      providers: Array<{ id: string; name: string; version: string; enabled: boolean; trust_status: string; trust_label: string }>;
    }>('/api/smarthome/status'),
  pluginsList: () =>
    req<{ plugins: Array<any> }>('/api/plugins'),
  pluginsCatalog: () =>
    req<{ items: Array<any> }>('/api/plugins/catalog'),
  pluginInstall: (body: { id?: string; repo_url?: string; allow_untrusted?: boolean }) =>
    req<{ ok: boolean; requires_confirmation: boolean; trust_status: string; trust_label: string; reason: string; plugin?: any }>(
      '/api/plugins/install',
      { method: 'POST', body: JSON.stringify(body) },
    ),
  pluginImportFile: async (file: File, allowUntrusted = false) => {
    const params = new URLSearchParams({
      filename: file.name,
      allow_untrusted: String(allowUntrusted),
    });
    const res = await fetch(`/api/plugins/import?${params.toString()}`, {
      method: 'POST',
      credentials: 'include',
      headers: { 'Content-Type': 'application/octet-stream' },
      body: await file.arrayBuffer(),
    });
    const data = await res.json().catch(() => ({}));
    if (!res.ok) {
      throw new Error(data.error || `HTTP ${res.status}`);
    }
    return data as { ok: boolean; requires_confirmation: boolean; trust_status: string; trust_label: string; reason: string; plugin?: any };
  },
  pluginEnable: (id: string) =>
    req<{ ok: boolean }>(`/api/plugins/${encodeURIComponent(id)}/enable`, { method: 'POST' }),
  pluginDisable: (id: string) =>
    req<{ ok: boolean }>(`/api/plugins/${encodeURIComponent(id)}/disable`, { method: 'POST' }),
  pluginRemove: (id: string) =>
    req<{ ok: boolean }>(`/api/plugins/${encodeURIComponent(id)}`, { method: 'DELETE' }),
  pluginSaveSettings: (id: string, settings: Record<string, any>) =>
    req<{ ok: boolean; settings: Record<string, any> }>(
      `/api/plugins/${encodeURIComponent(id)}/settings`,
      { method: 'PUT', body: JSON.stringify(settings) },
    ),
  pluginCall: <T = any>(id: string, method: string, params: Record<string, any> = {}) =>
    req<T>(`/api/plugins/${encodeURIComponent(id)}/call`, {
      method: 'POST',
      body: JSON.stringify({ method, params }),
    }),
  systemUpdateCheck: () =>
    req<{
      current_version: string;
      latest_version: string | null;
      update_available: boolean;
      release_url: string | null;
      asset_name: string | null;
      notes: string;
      rollback_available: boolean;
    }>('/api/system/update/check'),
  systemUpdateApply: () =>
    req<{ ok: boolean; installed_version: string; message: string; restart_scheduled: boolean }>(
      '/api/system/update/apply',
      { method: 'POST' },
    ),
  systemUpdateRollback: () =>
    req<{ ok: boolean; installed_version: string; message: string; restart_scheduled: boolean }>(
      '/api/system/update/rollback',
      { method: 'POST' },
    ),
};
