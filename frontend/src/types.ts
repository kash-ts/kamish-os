export interface AuthUser {
  id: string;
  username: string;
  must_change_password: boolean;
}

export interface HardwareStatus {
  model: string;
  hostname: string;
  local_url: string;
  os_name: string;
  kernel: string;
  arch: string;
  cpu_count: number;
  cpu_temp_c: number | null;
  cpu_freq_mhz: number | null;
  throttled: boolean;
  memory_total_bytes: number;
  memory_used_bytes: number;
  storage_total_bytes: number;
  storage_used_bytes: number;
  uptime_secs: number;
  npu_available: boolean;
  npu_device: string | null;
  respeaker_detected: boolean;
  audio_cards: string[];
  led_available: boolean;
}

export type AudioRoute = 'es8389_line_out' | 'bluetooth_sink' | 'system_default';

export interface AudioStatus {
  volume: number;
  safe_ceiling: number;
  muted: boolean;
  route: AudioRoute;
  route_label: string;
  alsa_card: string | null;
  alarm_ringing?: boolean;
}

export interface VoiceOption {
  id: string;
  label: string;
}

export interface SpeechStatus {
  microphone_available: boolean;
  microphone_listening: boolean;
  stt_ready: boolean;
  tts_ready: boolean;
  stt_engine: string;
  tts_engine: string;
  active_voice: string;
  available_voices: VoiceOption[];
  last_transcript: string | null;
  last_wake_word: string | null;
}

export interface NetworkStatus {
  available: boolean;
  connected: boolean;
  ssid: string | null;
  ip_address: string | null;
  ap_active: boolean;
}

export interface WifiNetwork {
  ssid: string;
  signal: number;
  security: string;
  active: boolean;
}

export interface BluetoothDevice {
  mac: string;
  name: string;
  paired: boolean;
  connected: boolean;
  audio_source?: boolean;
  audio_sink?: boolean;
}

export interface BluetoothStatus {
  available: boolean;
  powered: boolean;
  discoverable: boolean;
  a2dp_sink_ready?: boolean;
  avrcp_ready?: boolean;
  hfp_disabled?: boolean;
  device_class?: string | null;
  devices: BluetoothDevice[];
}

export interface Track {
  title: string;
  artist: string;
  duration_secs: number;
  source: string;
  uri: string;
}

export interface RadioStation {
  id: string;
  name: string;
  url: string;
  genre: string;
}

export interface MusicProvidersStatus {
  vk_music: boolean;
  yandex_music: boolean;
  soundcloud: boolean;
  youtube_music: boolean;
}

export interface LavalinkStatus {
  connected: boolean;
  url: string;
  version: string | null;
  sources: string[];
  plugins: string[];
  providers_ready?: MusicProvidersStatus;
}

export interface MusicStatus {
  status: 'stopped' | 'playing' | 'paused';
  current_track: Track | null;
  volume: number;
  lavalink: LavalinkStatus;
}

export type AiProviderKind = 'openai' | 'gigachat';

export interface ProviderHealthView {
  in_cooldown: boolean;
  cooldown_remaining_secs: number;
  consecutive_failures: number;
  last_error_kind: string | null;
}

export interface AiFailoverStatusView {
  auto_failover: boolean;
  openai: ProviderHealthView;
  gigachat: ProviderHealthView;
}

export interface AiProviderStatus {
  active_provider: AiProviderKind;
  configured: boolean;
  auto_failover: boolean;
  active_persona_id: string;
  openai: {
    configured: boolean;
    base_url: string;
    model: string;
    api_key_masked: string | null;
    api_keys_masked: string[];
    fallback_models: string[];
    key_pool_size: number;
  };
  gigachat: {
    configured: boolean;
    scope: string;
    model: string;
    auth_key_masked: string | null;
    insecure_tls: boolean;
    auth_keys_masked: string[];
    fallback_models: string[];
    key_pool_size: number;
  };
  failover: AiFailoverStatusView;
}

export interface OpenAiConfigUpdate {
  base_url?: string;
  api_key?: string;
  model?: string;
  api_keys?: string[];
  fallback_models?: string[];
}

export interface GigaChatConfigUpdate {
  auth_key?: string;
  scope?: string;
  model?: string;
  insecure_tls?: boolean;
  auth_keys?: string[];
  fallback_models?: string[];
}

export interface UpdateAiConfigRequest {
  active_provider?: AiProviderKind;
  auto_failover?: boolean;
  active_persona_id?: string;
  openai?: OpenAiConfigUpdate;
  gigachat?: GigaChatConfigUpdate;
}

export interface AiAskRequest {
  prompt: string;
  session_id?: string;
  persona_id?: string;
  speak?: boolean;
}

export interface FullStatus {
  version: string;
  daemon_uptime_secs: number;
  setup_completed: boolean;
  hardware: HardwareStatus | null;
  audio: AudioStatus;
  speech: SpeechStatus;
  network: NetworkStatus;
  bluetooth: BluetoothStatus;
  music: MusicStatus;
  ai: AiProviderStatus;
}

export interface Alarm {
  id: string;
  time: string;
  timezone: string;
  recurrence: string;
  label: string;
  enabled: number;
  created_at: string;
}

export interface Reminder {
  id: string;
  trigger_at: string;
  text: string;
  status: string;
  created_at: string;
}

export interface ToolCallRecord {
  tool: string;
  success: boolean;
  result: unknown;
}

export interface AiResponse {
  session_id: string;
  response: string;
  source: string;
  tool_calls: ToolCallRecord[];
}

export interface ChatMessage {
  id: number;
  session_id: string;
  role: string;
  content: string;
  tool_calls_json: string | null;
  created_at: string;
}

export type MemoryFactCategory = 'profile' | 'preference' | 'home' | 'note';

export interface MemoryFact {
  id: string;
  memory_scope: string;
  category: MemoryFactCategory | string;
  fact_key: string;
  fact_value: string;
  confidence: number;
  pinned: number;
  source_session_id: string | null;
  created_at: string;
  updated_at: string;
}

export interface MemorySummary {
  id: string;
  memory_scope: string;
  session_id: string;
  summary_text: string;
  from_history_id: number;
  to_history_id: number;
  message_count: number;
  created_at: string;
}

export interface MemorySnapshot {
  memory_scope: string;
  facts: MemoryFact[];
  summaries: MemorySummary[];
  archive_count: number;
}

export interface UpsertMemoryFactRequest {
  memory_scope?: string;
  category?: MemoryFactCategory | string;
  fact_key: string;
  fact_value: string;
  pinned?: boolean;
  source_session_id?: string | null;
}

export interface PendingAction {
  id: string;
  memory_scope: string;
  session_id: string | null;
  tool_name: string;
  arguments_json: string;
  description_ru: string;
  execute_at: string;
  expires_at: string;
  execute_at_ms: number;
  expires_at_ms: number;
  status: string;
  attempts: number;
  last_error: string | null;
  created_at: string;
  resolved_at: string | null;
}

export interface AiPersona {
  id: string;
  name: string;
  memory_scope: string;
  system_prompt_addon: string;
  voice_override: string | null;
  is_default: number;
  created_at: string;
  updated_at: string;
}

export interface UpsertPersonaRequest {
  id?: string;
  name: string;
  memory_scope?: string;
  system_prompt_addon: string;
  voice_override?: string | null;
}

export interface DiscoveredTuyaDevice {
  gw_id: string;
  ip: string;
  version: string;
  product_key: string | null;
  is_gateway: boolean;
  last_seen: string;
}

export interface SmartGateway {
  gw_id: string;
  name: string;
  ip: string;
  version: string;
  is_gateway: boolean;
  enabled: boolean;
  connected: boolean;
  key_configured: boolean;
}

export interface DpSchemaEntry {
  code?: string;
  type?: string;
  mode?: string;
  min?: number;
  max?: number;
  scale?: number;
  unit?: string;
  range?: string[];
  values?: Record<string, unknown>;
}

export interface SmartDevice {
  id: string;
  gw_id: string;
  cid: string | null;
  name: string;
  room: string;
  aliases: string[];
  category: string;
  type_label: string;
  power_dp: string;
  configured: boolean;
  capabilities: {
    power: boolean;
    brightness: boolean;
    color: boolean;
  };
  state: {
    power: boolean | null;
    brightness_pct: number | null;
    color_mode: string | null;
    sensors: Record<string, unknown>;
  };
  dp_schema?: Record<string, DpSchemaEntry>;
  dps?: Record<string, unknown>;
  online: boolean;
}

export interface SceneAction {
  device_id: string;
  power?: boolean;
  brightness_pct?: number;
  color?: string;
}

export interface SmartScene {
  id: string;
  name: string;
  aliases: string[];
  actions: SceneAction[];
}

export interface SmartRoom {
  id: string;
  name: string;
}

export interface TuyaCloudStatus {
  configured: boolean;
  region: string;
  client_id_masked: string | null;
}

export interface SystemTimeInfo {
  local_time: string;
  timezone: string;
  ntp_enabled: boolean;
  synchronized: boolean;
}

export type DashboardWidgetType =
  | 'smarthome_device'
  | 'smarthome_room'
  | 'smarthome_scenes'
  | 'smarthome_sensors'
  | 'smarthome_summary'
  | 'audio_volume'
  | 'music_player'
  | 'ai_command'
  | 'alarms_reminders'
  | 'clock'
  | 'system_resources';

export type DashboardWidgetSize = '1x1' | '2x1' | '2x2' | '4x1';

export interface DashboardWidgetConfig {
  id: string;
  type: DashboardWidgetType;
  size: DashboardWidgetSize;
  order: number;
  settings: Record<string, unknown>;
}

export interface DashboardLayout {
  schema_version: number;
  preset?: string | null;
  widgets: DashboardWidgetConfig[];
}
