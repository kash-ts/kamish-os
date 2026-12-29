import React, { useCallback, useEffect, useState } from 'react';

import { api } from '../api';

interface InstalledPlugin {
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
}

interface CatalogPlugin {
  id: string;
  name: string;
  version: string;
  description: string;
  category: string;
  provides: string[];
  repo: string;
  branch: string;
  path: string;
  official: boolean;
}

interface PendingConfirm {
  req?: { id?: string; repo_url?: string };
  file?: File;
  reason: string;
  trustLabel: string;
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

export const PluginsPage: React.FC<{
  onOpenPlugin?: (id: string) => void;
  onPluginsChanged?: () => void;
}> = ({ onOpenPlugin, onPluginsChanged }) => {
  const [installed, setInstalled] = useState<InstalledPlugin[]>([]);
  const [catalog, setCatalog] = useState<CatalogPlugin[]>([]);
  const [repoUrl, setRepoUrl] = useState('');
  const [msg, setMsg] = useState('');
  const [err, setErr] = useState('');
  const [busy, setBusy] = useState(false);
  const [pending, setPending] = useState<PendingConfirm | null>(null);

  const load = useCallback(async () => {
    try {
      const [inst, cat] = await Promise.all([
        api.pluginsList(),
        api.pluginsCatalog().catch(() => ({ items: [] as CatalogPlugin[] })),
      ]);
      setInstalled(inst.plugins);
      setCatalog(cat.items);
    } catch (e) {
      setErr(e instanceof Error ? e.message : 'Не удалось загрузить плагины');
    }
  }, []);

  useEffect(() => {
    load();
  }, [load]);

  const install = async (
    req: { id?: string; repo_url?: string },
    allowUntrusted = false,
  ) => {
    setBusy(true);
    setErr('');
    setMsg('');
    try {
      const res = await api.pluginInstall({ ...req, allow_untrusted: allowUntrusted });
      if (res.requires_confirmation) {
        setPending({ req, reason: res.reason, trustLabel: res.trust_label });
        return;
      }
      setPending(null);
      setMsg(res.ok ? 'Плагин установлен' : res.reason);
      await load();
      onPluginsChanged?.();
    } catch (e) {
      setPending(null);
      setErr(e instanceof Error ? e.message : 'Ошибка установки плагина');
    } finally {
      setBusy(false);
    }
  };

  const importFile = async (file: File, allowUntrusted = false) => {
    setBusy(true);
    setErr('');
    setMsg('');
    try {
      const res = await api.pluginImportFile(file, allowUntrusted);
      if (res.requires_confirmation) {
        setPending({ file, reason: res.reason, trustLabel: res.trust_label });
        return;
      }
      setPending(null);
      setMsg(res.ok ? `Плагин из ${file.name} импортирован` : res.reason);
      await load();
      onPluginsChanged?.();
    } catch (e) {
      setPending(null);
      setErr(e instanceof Error ? e.message : 'Ошибка импорта файла плагина');
    } finally {
      setBusy(false);
    }
  };

  const togglePlugin = async (p: InstalledPlugin) => {
    setErr('');
    try {
      if (p.enabled) {
        await api.pluginDisable(p.id);
      } else {
        await api.pluginEnable(p.id);
      }
      await load();
      onPluginsChanged?.();
    } catch (e) {
      setErr(e instanceof Error ? e.message : 'Ошибка переключения плагина');
    }
  };

  const removePlugin = async (id: string) => {
    setErr('');
    try {
      await api.pluginRemove(id);
      setMsg('Плагин удалён');
      await load();
      onPluginsChanged?.();
    } catch (e) {
      setErr(e instanceof Error ? e.message : 'Ошибка удаления плагина');
    }
  };

  return (
    <div className="space-y-6 max-w-5xl">
      <div className="flex items-center justify-between gap-3">
        <div>
          <h2 className="text-lg font-semibold text-slate-900">Плагины</h2>
          <p className="text-xs text-slate-500 mt-0.5">
            Модули производителей (умный дом Tuya, Яндекс и др.) с проверкой подписи Ed25519
          </p>
        </div>
        <button
          type="button"
          onClick={load}
          className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg border border-slate-200 text-xs font-medium text-slate-700 hover:bg-slate-50 cursor-pointer"
        >
          Обновить
        </button>
      </div>

      {msg && <div className="text-xs text-slate-800 bg-slate-100 border border-slate-200 rounded-lg px-3 py-2">{msg}</div>}
      {err && <div className="text-xs text-rose-700 bg-rose-50 border border-rose-200 rounded-lg px-3 py-2">{err}</div>}

      {pending && (
        <div className="bg-amber-50 border border-amber-300 rounded-xl p-4 space-y-3">
          <div className="flex items-center gap-2 text-sm font-semibold text-amber-900">
            Ненадёжный плагин — требуется подтверждение
          </div>
          <p className="text-xs text-amber-900">{pending.reason}</p>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() =>
                pending.file ? importFile(pending.file, true) : install(pending.req!, true)
              }
              disabled={busy}
              className="px-3 py-1.5 rounded-lg bg-amber-700 text-white text-xs font-medium hover:bg-amber-800 cursor-pointer"
            >
              Всё равно установить
            </button>
            <button
              type="button"
              onClick={() => setPending(null)}
              className="px-3 py-1.5 rounded-lg border border-amber-300 text-amber-900 text-xs font-medium hover:bg-amber-100 cursor-pointer"
            >
              Отмена
            </button>
          </div>
        </div>
      )}

      <section className="space-y-3">
        <h3 className="text-sm font-semibold text-slate-900">Установленные</h3>
        {installed.length === 0 ? (
          <div className="bg-white border border-slate-200 rounded-xl p-5 text-xs text-slate-500">
            Плагины ещё не установлены. Выберите модуль производителя (например, Tuya или Яндекс) в каталоге ниже.
          </div>
        ) : (
          <div className="grid gap-3 md:grid-cols-2">
            {installed.map((p) => (
              <div key={p.id} className="bg-white border border-slate-200 rounded-xl p-4 space-y-3">
                <div className="flex items-start justify-between gap-2">
                  <div>
                    <div className="text-sm font-semibold text-slate-900">
                      {p.name} <span className="font-mono text-xs text-slate-400">v{p.version}</span>
                    </div>
                    <p className="text-xs text-slate-500 mt-0.5">{p.description}</p>
                  </div>
                  <TrustBadge status={p.trust_status} label={p.trust_label} />
                </div>
                <div className="flex items-center justify-between gap-2 pt-2 border-t border-slate-100">
                  <div className="flex items-center gap-2">
                    <button
                      type="button"
                      onClick={() => togglePlugin(p)}
                      className={`px-3 py-1 rounded-lg text-xs font-medium cursor-pointer ${
                        p.enabled
                          ? 'bg-slate-900 text-white hover:bg-slate-800'
                          : 'border border-slate-200 text-slate-700 hover:bg-slate-50'
                      }`}
                    >
                      {p.enabled ? 'Включён' : 'Выключен'}
                    </button>
                    {onOpenPlugin && (
                      <button
                        type="button"
                        onClick={() => onOpenPlugin(p.id)}
                        className="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg border border-slate-200 text-xs font-medium text-slate-700 hover:bg-slate-50 cursor-pointer"
                      >
                        Настроить
                      </button>
                    )}
                  </div>
                  <button
                    type="button"
                    onClick={() => removePlugin(p.id)}
                    className="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg text-xs text-rose-700 hover:bg-rose-50 cursor-pointer"
                  >
                    Удалить
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}
      </section>

      <section className="space-y-3">
        <h3 className="text-sm font-semibold text-slate-900">Каталог GitHub</h3>
        <div className="grid gap-3 md:grid-cols-2">
          {catalog.map((item) => (
            <div key={item.id} className="bg-white border border-slate-200 rounded-xl p-4 space-y-3">
              <div>
                <div className="flex items-center justify-between gap-2">
                  <span className="text-sm font-semibold text-slate-900">{item.name}</span>
                  <span className="font-mono text-xs text-slate-400">v{item.version}</span>
                </div>
                <p className="text-xs text-slate-500 mt-1">{item.description}</p>
              </div>
              <button
                type="button"
                disabled={busy}
                onClick={() => install({ id: item.id })}
                className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-slate-900 text-white text-xs font-medium hover:bg-slate-800 disabled:opacity-50 cursor-pointer"
              >
                Установить
              </button>
            </div>
          ))}
        </div>
      </section>

      <section className="grid gap-4 md:grid-cols-2">
        <div className="bg-white border border-slate-200 rounded-xl p-5 space-y-3">
          <div>
            <h3 className="text-sm font-semibold text-slate-900">Установка по ссылке на каталог</h3>
            <p className="text-xs text-slate-500 mt-0.5">
              Укажите только репозиторий GitHub (`plugin.json` ищется автоматически в корне `main`/`master`)
            </p>
          </div>
          <input
            type="text"
            value={repoUrl}
            onChange={(e) => setRepoUrl(e.target.value)}
            placeholder="https://github.com/owner/repo или owner/repo"
            className="w-full px-3 py-2 border border-slate-200 rounded-lg text-xs"
          />
          <button
            type="button"
            disabled={busy || !repoUrl.trim()}
            onClick={() => install({ repo_url: repoUrl })}
            className="inline-flex items-center gap-1.5 px-3.5 py-2 rounded-lg bg-slate-900 text-white text-xs font-medium hover:bg-slate-800 disabled:opacity-50 cursor-pointer"
          >
            Установить из каталога
          </button>
        </div>

        <div className="bg-white border border-slate-200 rounded-xl p-5 space-y-3">
          <div>
            <h3 className="text-sm font-semibold text-slate-900">Импорт файла (.plugin / .plagin / .zip)</h3>
            <p className="text-xs text-slate-500 mt-0.5">
              Локальная установка архива без подписи (отмечается как «Ненадёжный»)
            </p>
          </div>
          <label className="inline-flex items-center gap-1.5 px-3.5 py-2 rounded-lg border border-slate-300 bg-slate-50 text-xs font-medium text-slate-800 hover:bg-slate-100 cursor-pointer">
            Выбрать файл архива
            <input
              type="file"
              accept=".plugin,.plagin,.zip"
              className="hidden"
              disabled={busy}
              onChange={(e) => {
                const f = e.target.files?.[0];
                e.target.value = '';
                if (f) importFile(f);
              }}
            />
          </label>
        </div>
      </section>
    </div>
  );
};
