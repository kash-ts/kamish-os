import React, { useEffect, useState } from 'react';
import { RefreshCw } from 'lucide-react';
import { api } from '../api';
import { TuyaQrCard } from '../components/TuyaQrCard';

interface SettingField {
  key: string;
  label: string;
  type?: string;
  hint?: string;
  required?: boolean;
  default?: unknown;
}

export interface PluginSummary {
  id: string;
  name: string;
  version: string;
  description: string;
  category: string;
  provides: string[];
  enabled: boolean;
  running: boolean;
  trust_status: 'trusted' | 'untrusted' | 'invalid';
  trust_label: string;
  signer_fingerprint: string | null;
  source_url: string;
  manifest?: { settings?: SettingField[] };
  settings?: Record<string, any>;
  updated_at?: string;
}

const TrustBadge: React.FC<{ status: 'trusted' | 'untrusted' | 'invalid'; label: string }> = ({
  status,
  label,
}) => {
  if (status === 'trusted') {
    return (
      <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[11px] font-medium bg-slate-100 text-slate-800 border border-slate-200">
        {label}
      </span>
    );
  }
  if (status === 'invalid') {
    return (
      <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[11px] font-medium bg-rose-50 text-rose-800 border border-rose-200">
        {label}
      </span>
    );
  }
  return (
    <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[11px] font-medium bg-amber-50 text-amber-800 border border-amber-200">
      {label}
    </span>
  );
};

export const PluginDetailPage: React.FC<{
  pluginId: string;
  plugin: PluginSummary | null;
  onBack: () => void;
  onChanged: () => void;
}> = ({ pluginId, plugin, onBack, onChanged }) => {
  const [form, setForm] = useState<Record<string, any>>({});
  const [devices, setDevices] = useState<Array<any>>([]);
  const [devicesHint, setDevicesHint] = useState('');
  const [busy, setBusy] = useState(false);
  const [msg, setMsg] = useState('');
  const [err, setErr] = useState('');

  useEffect(() => {
    setForm(plugin?.settings ? { ...plugin.settings } : {});
    setMsg('');
    setErr('');
    setDevices([]);
    setDevicesHint('');
  }, [pluginId, plugin?.updated_at]);

  if (!plugin) {
    return (
      <div className="space-y-4 max-w-4xl">
        <button
          type="button"
          onClick={onBack}
          className="inline-flex items-center gap-1.5 text-xs font-medium text-slate-600 hover:text-slate-900 cursor-pointer"
        >
          К каталогу плагинов
        </button>
        <div className="bg-white border border-slate-200 rounded-xl p-6 text-sm text-slate-500">
          Плагин «{pluginId}» не найден или был удалён.
        </div>
      </div>
    );
  }

  const fields = plugin.manifest?.settings ?? [];
  const isSmartHome = plugin.provides.includes('smarthome');

  const toggle = async () => {
    setBusy(true);
    setErr('');
    try {
      if (plugin.enabled) {
        await api.pluginDisable(plugin.id);
      } else {
        await api.pluginEnable(plugin.id);
      }
      onChanged();
    } catch (e) {
      setErr(e instanceof Error ? e.message : 'Ошибка переключения плагина');
    } finally {
      setBusy(false);
    }
  };

  const remove = async () => {
    setBusy(true);
    setErr('');
    try {
      await api.pluginRemove(plugin.id);
      onChanged();
      onBack();
    } catch (e) {
      setErr(e instanceof Error ? e.message : 'Ошибка удаления плагина');
    } finally {
      setBusy(false);
    }
  };

  const saveSettings = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setErr('');
    setMsg('');
    try {
      const res = await api.pluginSaveSettings(plugin.id, form);
      setForm(res.settings);
      setMsg('Настройки плагина сохранены');
      onChanged();
    } catch (e) {
      setErr(e instanceof Error ? e.message : 'Ошибка сохранения настроек');
    } finally {
      setBusy(false);
    }
  };

  const loadDevices = async () => {
    setBusy(true);
    setErr('');
    try {
      const res = await api.pluginCall<{ devices?: Array<any>; hint?: string }>(
        plugin.id,
        'smarthome.list_devices',
      );
      setDevices(res.devices ?? []);
      setDevicesHint(res.hint ?? '');
    } catch (e) {
      setErr(e instanceof Error ? e.message : 'Не удалось получить список устройств');
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="space-y-6 max-w-4xl">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="space-y-1">
          <button
            type="button"
            onClick={onBack}
            className="inline-flex items-center gap-1.5 text-xs font-medium text-slate-500 hover:text-slate-900 cursor-pointer"
          >
            Все плагины
          </button>
          <div className="flex items-center gap-2.5">
            <h2 className="text-lg font-semibold text-slate-900">{plugin.name}</h2>
            <span className="font-mono text-xs text-slate-400">v{plugin.version}</span>
            <TrustBadge status={plugin.trust_status} label={plugin.trust_label} />
          </div>
          <p className="text-xs text-slate-500">{plugin.description}</p>
        </div>

        <div className="flex items-center gap-2">
          <button
            type="button"
            disabled={busy}
            onClick={toggle}
            className={`px-3 py-1.5 rounded-lg text-xs font-medium cursor-pointer ${
              plugin.enabled
                ? 'bg-slate-900 text-white hover:bg-slate-800'
                : 'border border-slate-200 text-slate-700 hover:bg-slate-50'
            }`}
          >
            {plugin.enabled ? 'Включён' : 'Выключен'}
          </button>
          <button
            type="button"
            disabled={busy}
            onClick={remove}
            className="inline-flex items-center gap-1 px-3 py-1.5 rounded-lg border border-rose-200 text-rose-700 text-xs font-medium hover:bg-rose-50 cursor-pointer"
          >
            Удалить
          </button>
        </div>
      </div>

      {msg && (
        <div className="text-xs text-slate-800 bg-slate-100 border border-slate-200 rounded-lg px-3 py-2">
          {msg}
        </div>
      )}
      {err && (
        <div className="text-xs text-rose-700 bg-rose-50 border border-rose-200 rounded-lg px-3 py-2">
          {err}
        </div>
      )}

      {/* Vendor-specific account pairing */}
      {plugin.id === 'tuya' && plugin.enabled && <TuyaQrCard />}

      {/* Smart home devices view for smart-home plugins */}
      {isSmartHome && plugin.enabled && (
        <div className="bg-white border border-slate-200 rounded-xl p-5 space-y-3">
          <div className="flex items-center justify-between gap-2">
            <div>
              <h3 className="text-sm font-semibold text-slate-900">Устройства</h3>
              <p className="text-xs text-slate-500 mt-0.5">
                Список устройств, предоставляемых плагином «{plugin.name}»
              </p>
            </div>
            <button
              type="button"
              disabled={busy}
              onClick={loadDevices}
              className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg border border-slate-200 text-xs font-medium text-slate-700 hover:bg-slate-50 cursor-pointer"
            >
              <RefreshCw className={`w-3.5 h-3.5 ${busy ? 'animate-spin' : ''}`} />
              Обновить список
            </button>
          </div>
          {devicesHint && <div className="text-xs text-slate-500">{devicesHint}</div>}
          {devices.length === 0 ? (
            <div className="text-xs text-slate-500 bg-slate-50 border border-slate-100 rounded-lg p-3">
              Устройства пока не загружены. Выполните сопряжение аккаунта или задайте настройки ниже и нажмите «Обновить список».
            </div>
          ) : (
            <div className="divide-y divide-slate-100 border border-slate-200 rounded-lg">
              {devices.map((d, idx) => (
                <div key={d.id ?? idx} className="px-3 py-2.5 flex items-center justify-between text-xs">
                  <span className="font-medium text-slate-900">{d.name ?? d.id}</span>
                  <span className="font-mono text-slate-400">{d.id ?? ''}</span>
                </div>
              ))}
            </div>
          )}
        </div>
      )}

      {/* Manifest-driven configuration form */}
      {fields.length > 0 && (
        <form onSubmit={saveSettings} className="bg-white border border-slate-200 rounded-xl p-5 space-y-4">
          <h3 className="text-sm font-semibold text-slate-900">Конфигурация плагина</h3>
          <div className="space-y-3">
            {fields.map((field) => (
              <div key={field.key} className="space-y-1">
                <label className="block text-xs font-medium text-slate-700">
                  {field.label}
                  {field.required && <span className="text-rose-600 ml-0.5">*</span>}
                </label>
                <input
                  type={field.type === 'password' ? 'password' : 'text'}
                  value={String(form[field.key] ?? '')}
                  onChange={(e) => setForm((prev) => ({ ...prev, [field.key]: e.target.value }))}
                  placeholder={field.hint || field.key}
                  className="w-full px-3 py-2 border border-slate-200 rounded-lg text-xs"
                />
                {field.hint && <div className="text-[11px] text-slate-400">{field.hint}</div>}
              </div>
            ))}
          </div>
          <button
            type="submit"
            disabled={busy}
            className="inline-flex items-center gap-1.5 px-3.5 py-2 rounded-lg bg-slate-900 text-white text-xs font-medium hover:bg-slate-800 disabled:opacity-50 cursor-pointer"
          >
            Сохранить настройки
          </button>
        </form>
      )}
    </div>
  );
};
