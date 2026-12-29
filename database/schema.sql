-- ==============================================================================
-- Kamish OS Unified Database Schema (Clean-Room Modular Monolith)
-- Version: 2 (Tracked via PRAGMA user_version)
-- ==============================================================================

PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS kv_state (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS users (
    id TEXT PRIMARY KEY,
    username TEXT UNIQUE NOT NULL,
    password_hash TEXT NOT NULL,
    must_change_password INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS sessions (
    token TEXT PRIMARY KEY,
    user_id TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    expires_at TEXT NOT NULL,
    FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_sessions_user_id ON sessions(user_id);

CREATE TABLE IF NOT EXISTS alarms (
    id TEXT PRIMARY KEY,
    time TEXT NOT NULL,
    timezone TEXT NOT NULL DEFAULT 'UTC',
    recurrence TEXT NOT NULL DEFAULT 'once',
    label TEXT NOT NULL DEFAULT '',
    enabled INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS idx_alarms_enabled ON alarms(enabled);

CREATE TABLE IF NOT EXISTS reminders (
    id TEXT PRIMARY KEY,
    trigger_at TEXT NOT NULL,
    text TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending',
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS idx_reminders_status ON reminders(status);

CREATE TABLE IF NOT EXISTS ai_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    memory_scope TEXT NOT NULL DEFAULT 'default',
    session_id TEXT NOT NULL,
    role TEXT NOT NULL,
    content TEXT NOT NULL,
    tool_calls_json TEXT,
    summarized INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS idx_ai_history_session ON ai_history(session_id);

CREATE TABLE IF NOT EXISTS ai_personas (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    memory_scope TEXT NOT NULL,
    system_prompt_addon TEXT NOT NULL DEFAULT '',
    voice_override TEXT,
    is_default INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS ai_memory_facts (
    id TEXT PRIMARY KEY,
    memory_scope TEXT NOT NULL DEFAULT 'default',
    category TEXT NOT NULL DEFAULT 'note',
    fact_key TEXT NOT NULL,
    fact_value TEXT NOT NULL,
    confidence REAL NOT NULL DEFAULT 1.0,
    pinned INTEGER NOT NULL DEFAULT 0,
    source_session_id TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE(memory_scope, fact_key)
);

CREATE INDEX IF NOT EXISTS idx_ai_memory_facts_scope ON ai_memory_facts(memory_scope, pinned, updated_at);

CREATE TABLE IF NOT EXISTS ai_memory_summaries (
    id TEXT PRIMARY KEY,
    memory_scope TEXT NOT NULL DEFAULT 'default',
    session_id TEXT NOT NULL,
    summary_text TEXT NOT NULL,
    from_history_id INTEGER NOT NULL,
    to_history_id INTEGER NOT NULL,
    message_count INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS idx_ai_memory_summaries_scope ON ai_memory_summaries(memory_scope, session_id, to_history_id);

CREATE TABLE IF NOT EXISTS ai_memory_archive (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    memory_scope TEXT NOT NULL DEFAULT 'default',
    session_id TEXT NOT NULL,
    role TEXT NOT NULL,
    content TEXT NOT NULL,
    tool_calls_json TEXT,
    original_created_at TEXT NOT NULL,
    archived_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS idx_ai_memory_archive_scope ON ai_memory_archive(memory_scope, session_id, id);

CREATE TABLE IF NOT EXISTS ai_pending_actions (
    id TEXT PRIMARY KEY,
    memory_scope TEXT NOT NULL DEFAULT 'default',
    session_id TEXT,
    tool_name TEXT NOT NULL,
    arguments_json TEXT NOT NULL,
    description_ru TEXT NOT NULL,
    execute_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    execute_at_ms INTEGER NOT NULL,
    expires_at_ms INTEGER NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending',
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    resolved_at TEXT
);

CREATE INDEX IF NOT EXISTS idx_ai_pending_actions_status ON ai_pending_actions(status, execute_at_ms);

CREATE TABLE IF NOT EXISTS music_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT NOT NULL,
    artist TEXT NOT NULL,
    source TEXT NOT NULL,
    uri TEXT NOT NULL,
    played_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS idx_music_history_played_at ON music_history(played_at);

CREATE TABLE IF NOT EXISTS radio_stations (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    url TEXT NOT NULL,
    genre TEXT NOT NULL DEFAULT 'Radio'
);

CREATE TABLE IF NOT EXISTS smarthome_gateways (
    gw_id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    ip TEXT NOT NULL,
    version TEXT NOT NULL DEFAULT '3.4',
    local_key TEXT NOT NULL,
    is_gateway INTEGER NOT NULL DEFAULT 1,
    enabled INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS smarthome_devices (
    id TEXT PRIMARY KEY,
    gw_id TEXT NOT NULL,
    cid TEXT,
    name TEXT NOT NULL,
    room TEXT NOT NULL DEFAULT '',
    aliases_json TEXT NOT NULL DEFAULT '[]',
    category TEXT NOT NULL DEFAULT 'switch',
    power_dp TEXT NOT NULL DEFAULT '1',
    dp_schema_json TEXT NOT NULL DEFAULT '{}',
    configured INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    FOREIGN KEY (gw_id) REFERENCES smarthome_gateways(gw_id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_smarthome_devices_gw ON smarthome_devices(gw_id);

CREATE TABLE IF NOT EXISTS smarthome_scenes (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    aliases_json TEXT NOT NULL DEFAULT '[]',
    actions_json TEXT NOT NULL DEFAULT '[]',
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS smarthome_rooms (
    id TEXT PRIMARY KEY,
    name TEXT UNIQUE NOT NULL,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS plugins (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    version TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    category TEXT NOT NULL DEFAULT 'general',
    kind TEXT NOT NULL DEFAULT 'rust',
    provides_json TEXT NOT NULL DEFAULT '[]',
    enabled INTEGER NOT NULL DEFAULT 1,
    trust_status TEXT NOT NULL DEFAULT 'untrusted',
    signer_fingerprint TEXT,
    source_url TEXT NOT NULL DEFAULT '',
    install_path TEXT NOT NULL DEFAULT '',
    entry_bin TEXT NOT NULL DEFAULT '',
    manifest_json TEXT NOT NULL DEFAULT '{}',
    settings_json TEXT NOT NULL DEFAULT '{}',
    installed_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

PRAGMA user_version = 7;
