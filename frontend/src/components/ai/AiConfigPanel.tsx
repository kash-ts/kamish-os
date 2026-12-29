import React, { useEffect, useRef, useState } from 'react';
import { api } from '../../api';
import type { AiProviderKind, FullStatus, ProviderHealthView, UpdateAiConfigRequest } from '../../types';

const ERROR_KIND_LABELS: Record<string, string> = {
  auth_invalid: 'Ошибка авторизации',
  access_denied: 'Доступ запрещён',
  policy_blocked: 'Ограничение политики',
  region_blocked: 'Недоступно в регионе',
  quota_minute: 'Лимит запросов в минуту',
  quota_daily: 'Дневной лимит исчерпан',
  provider_busy: 'Сервис перегружен',
  model_unavailable: 'Модель недоступна',
  network_error: 'Сетевая ошибка',
  vpn_blocked: 'Блокировка сети/VPN',
};

const GIGACHAT_SCOPES = [
  ['GIGACHAT_API_PERS', 'GIGACHAT_API_PERS (Физ. лица)'],
  ['GIGACHAT_API_B2B', 'GIGACHAT_API_B2B (ИП/ООО)'],
  ['GIGACHAT_API_CORP', 'GIGACHAT_API_CORP (Корп.)'],
] as const;

const GIGACHAT_MODELS = [
  ['GigaChat', 'GigaChat (Lite)'],
  ['GigaChat-Pro', 'GigaChat-Pro'],
  ['GigaChat-Max', 'GigaChat-Max'],
  ['GigaChat-2', 'GigaChat-2 (Lite)'],
  ['GigaChat-2-Pro', 'GigaChat-2-Pro'],
  ['GigaChat-2-Max', 'GigaChat-2-Max'],
] as const;

interface PoolState {
  extra: string;
  dirty: boolean;
  clear: boolean;
  models: string;
  modelsDirty: boolean;
}

const emptyPool = (models: string[] = []): PoolState => ({
  extra: '',
  dirty: false,
  clear: false,
  models: models.join(', '),
  modelsDirty: false,
});

const parsePoolList = (raw: string): string[] =>
  raw.split(/[\n,;]+/).map((s) => s.trim()).filter(Boolean);

const ExtraKeysField: React.FC<{
  masked: string[];
  pool: PoolState;
  setPool: React.Dispatch<React.SetStateAction<PoolState>>;
}> = ({ masked, pool, setPool }) => (
  <div className="space-y-1">
    <div className="flex items-center justify-between gap-2">
      <label className="block font-medium text-slate-600">Дополнительные ключи (по одному в строке)</label>
      {masked.length > 0 && !pool.clear && (
        <button
          type="button"
          onClick={() => setPool((p) => ({ ...p, extra: '', dirty: false, clear: true }))}
          className="text-[11px] text-rose-700 hover:underline cursor-pointer"
        >
          Очистить доп. ключи
        </button>
      )}
    </div>
    {masked.length > 0 && !pool.clear && (
      <div className="text-[11px] text-slate-500 font-mono">Сохранены: {masked.join(', ')}</div>
    )}
    {pool.clear && (
      <div className="text-[11px] text-amber-700">Дополнительные ключи будут очищены при сохранении.</div>
    )}
    <textarea
      rows={2}
      value={pool.extra}
      onChange={(e) => setPool((p) => ({ ...p, extra: e.target.value, dirty: true, clear: false }))}
      placeholder="Оставьте пустым, чтобы сохранить текущий пул ключей"
      className="w-full px-3 py-2 border border-slate-200 rounded-lg font-mono text-[11px]"
    />
  </div>
);

const HealthCard: React.FC<{ label: string; health?: ProviderHealthView }> = ({ label, health }) => {
  const errText = health?.last_error_kind
    ? ERROR_KIND_LABELS[health.last_error_kind] || health.last_error_kind
    : null;
  return (
    <div className="border border-slate-200 rounded-lg p-3 bg-slate-50 space-y-1">
      <div className="flex items-center justify-between gap-2">
        <span className="font-medium text-slate-800">{label}</span>
        <span className={health?.in_cooldown ? 'text-amber-700 font-medium' : 'text-slate-600'}>
          {!health ? 'нет данных' : health.in_cooldown ? `Пауза ${health.cooldown_remaining_secs} с` : 'Готов'}
        </span>
      </div>
      <div className="text-[11px] text-slate-500">
        Сбоев подряд: {health?.consecutive_failures ?? 0}
        {errText ? ` · ${errText}` : ''}
      </div>
    </div>
  );
};

export const AiConfigPanel: React.FC<{
  status: FullStatus | null;
  onRefresh: () => void;
}> = ({ status, onRefresh }) => {
  const ai = status?.ai;
  const [provider, setProvider] = useState<AiProviderKind>(ai?.active_provider || 'openai');
  const [autoFailover, setAutoFailover] = useState<boolean>(ai?.auto_failover ?? true);

  const [baseUrl, setBaseUrl] = useState(ai?.openai.base_url || 'https://api.openai.com/v1');
  const [openaiModel, setOpenaiModel] = useState(ai?.openai.model || 'gpt-4o-mini');
  const [openaiKey, setOpenaiKey] = useState('');
  const [openaiPool, setOpenaiPool] = useState<PoolState>(() => emptyPool(ai?.openai.fallback_models));

  const [gigaScope, setGigaScope] = useState(ai?.gigachat.scope || 'GIGACHAT_API_PERS');
  const [gigaModel, setGigaModel] = useState(ai?.gigachat.model || 'GigaChat');
  const [gigaAuthKey, setGigaAuthKey] = useState('');
  const [gigaPool, setGigaPool] = useState<PoolState>(() => emptyPool(ai?.gigachat.fallback_models));
  const [gigaInsecure, setGigaInsecure] = useState(ai?.gigachat.insecure_tls ?? false);

  const [saving, setSaving] = useState(false);
  const [error, setError] = useState('');
  const [cfgMsg, setCfgMsg] = useState('');
  const syncedRef = useRef(false);

  useEffect(() => {
    if (ai && !syncedRef.current) {
      syncedRef.current = true;
      setProvider(ai.active_provider);
      setAutoFailover(ai.auto_failover ?? true);
      setBaseUrl(ai.openai.base_url);
      setOpenaiModel(ai.openai.model);
      setOpenaiPool(emptyPool(ai.openai.fallback_models || []));
      setGigaScope(ai.gigachat.scope);
      setGigaModel(ai.gigachat.model);
      setGigaPool(emptyPool(ai.gigachat.fallback_models || []));
      setGigaInsecure(ai.gigachat.insecure_tls);
    }
  }, [ai]);

  const saveConfig = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    setError('');
    setCfgMsg('');
    try {
      const payload: UpdateAiConfigRequest = {
        active_provider: provider,
        auto_failover: autoFailover,
        openai: {
          base_url: baseUrl.trim(),
          model: openaiModel.trim(),
          ...(openaiKey.trim() ? { api_key: openaiKey.trim() } : {}),
          ...(openaiPool.clear ? { api_keys: [] } : openaiPool.dirty ? { api_keys: parsePoolList(openaiPool.extra) } : {}),
          ...(openaiPool.modelsDirty ? { fallback_models: parsePoolList(openaiPool.models) } : {}),
        },
        gigachat: {
          scope: gigaScope,
          model: gigaModel,
          insecure_tls: gigaInsecure,
          ...(gigaAuthKey.trim() ? { auth_key: gigaAuthKey.trim() } : {}),
          ...(gigaPool.clear ? { auth_keys: [] } : gigaPool.dirty ? { auth_keys: parsePoolList(gigaPool.extra) } : {}),
          ...(gigaPool.modelsDirty ? { fallback_models: parsePoolList(gigaPool.models) } : {}),
        },
      };
      await api.aiConfig(payload);
      setOpenaiKey('');
      setGigaAuthKey('');
      setOpenaiPool((p) => ({ ...p, extra: '', dirty: false, clear: false, modelsDirty: false }));
      setGigaPool((p) => ({ ...p, extra: '', dirty: false, clear: false, modelsDirty: false }));
      setCfgMsg('Настройки провайдера ИИ сохранены');
      onRefresh();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Ошибка сохранения настроек ИИ');
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="bg-white border border-slate-200 rounded-xl p-6 shadow-xs space-y-5">
      <div>
        <h2 className="text-sm font-semibold text-slate-900">Провайдеры ИИ и отказоустойчивость</h2>
        <p className="text-xs text-slate-500 mt-0.5">
          Быстрые голосовые команды всегда выполняются локально без обращения к облаку.
        </p>
      </div>

      {ai?.failover && (
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 text-xs">
          <HealthCard label="OpenAI API" health={ai.failover.openai} />
          <HealthCard label="GigaChat" health={ai.failover.gigachat} />
        </div>
      )}

      {error && <div className="text-xs text-rose-700 bg-rose-50 p-2.5 rounded-lg">{error}</div>}
      {cfgMsg && <div className="text-xs text-slate-800 bg-slate-100 p-2.5 rounded-lg">{cfgMsg}</div>}

      <form onSubmit={saveConfig} className="space-y-4 max-w-xl">
        <div className="grid grid-cols-2 gap-2">
          {([
            {
              id: 'openai' as const,
              title: 'OpenAI API',
              sub: ai?.openai.configured
                ? `ключ ${ai.openai.api_key_masked || 'задан'} (пул: ${ai.openai.key_pool_size})`
                : 'не настроен',
            },
            {
              id: 'gigachat' as const,
              title: 'GigaChat (Сбер)',
              sub: ai?.gigachat.configured
                ? `ключ ${ai.gigachat.auth_key_masked || 'задан'} (пул: ${ai.gigachat.key_pool_size})`
                : 'не настроен',
            },
          ]).map((item) => (
            <button
              key={item.id}
              type="button"
              onClick={() => setProvider(item.id)}
              className={`px-4 py-2.5 rounded-lg border text-xs font-medium text-left cursor-pointer ${
                provider === item.id
                  ? 'border-slate-900 bg-slate-100 text-slate-900'
                  : 'border-slate-200 text-slate-600 hover:bg-slate-50'
              }`}
            >
              <div>{item.title}</div>
              <div className="text-[11px] font-normal text-slate-500">{item.sub}</div>
            </button>
          ))}
        </div>

        <label className="flex items-center gap-2 text-xs text-slate-700 cursor-pointer">
          <input type="checkbox" checked={autoFailover} onChange={(e) => setAutoFailover(e.target.checked)} />
          <span>Автоматически переключаться на резервный провайдер при ошибке или квоте</span>
        </label>

        {provider === 'openai' ? (
          <div className="space-y-3 pt-2 border-t border-slate-100 text-xs">
            <div className="space-y-1">
              <label className="block font-medium text-slate-600">Base URL</label>
              <input type="text" value={baseUrl} onChange={(e) => setBaseUrl(e.target.value)} placeholder="https://api.openai.com/v1" className="w-full px-3 py-2 border border-slate-200 rounded-lg" required />
            </div>
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
              <div className="space-y-1">
                <label className="block font-medium text-slate-600">Основная модель</label>
                <input type="text" value={openaiModel} onChange={(e) => setOpenaiModel(e.target.value)} placeholder="gpt-4o-mini" className="w-full px-3 py-2 border border-slate-200 rounded-lg" required />
              </div>
              <div className="space-y-1">
                <label className="block font-medium text-slate-600">Резервные модели</label>
                <input
                  type="text"
                  value={openaiPool.models}
                  onChange={(e) => setOpenaiPool((p) => ({ ...p, models: e.target.value, modelsDirty: true }))}
                  placeholder="gpt-4o, gpt-4.1-mini"
                  className="w-full px-3 py-2 border border-slate-200 rounded-lg"
                />
              </div>
            </div>
            <div className="space-y-1">
              <label className="block font-medium text-slate-600">
                Основной API Key {ai?.openai.api_key_masked ? `(текущий: ${ai.openai.api_key_masked})` : ''}
              </label>
              <input type="password" value={openaiKey} onChange={(e) => setOpenaiKey(e.target.value)} placeholder={ai?.openai.configured ? 'Оставьте пустым, чтобы не менять' : 'sk-...'} className="w-full px-3 py-2 border border-slate-200 rounded-lg" />
            </div>
            <ExtraKeysField masked={ai?.openai.api_keys_masked || []} pool={openaiPool} setPool={setOpenaiPool} />
          </div>
        ) : (
          <div className="space-y-3 pt-2 border-t border-slate-100 text-xs">
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
              <div className="space-y-1">
                <label className="block font-medium text-slate-600">Scope</label>
                <select value={gigaScope} onChange={(e) => setGigaScope(e.target.value)} className="w-full px-3 py-2 border border-slate-200 rounded-lg bg-white">
                  {GIGACHAT_SCOPES.map(([val, label]) => <option key={val} value={val}>{label}</option>)}
                </select>
              </div>
              <div className="space-y-1">
                <label className="block font-medium text-slate-600">Основная модель</label>
                <select value={gigaModel} onChange={(e) => setGigaModel(e.target.value)} className="w-full px-3 py-2 border border-slate-200 rounded-lg bg-white">
                  {GIGACHAT_MODELS.map(([val, label]) => <option key={val} value={val}>{label}</option>)}
                </select>
              </div>
            </div>
            <div className="space-y-1">
              <label className="block font-medium text-slate-600">Резервные модели (через запятую)</label>
              <input
                type="text"
                value={gigaPool.models}
                onChange={(e) => setGigaPool((p) => ({ ...p, models: e.target.value, modelsDirty: true }))}
                placeholder="GigaChat-Pro, GigaChat-2"
                className="w-full px-3 py-2 border border-slate-200 rounded-lg"
              />
            </div>
            <div className="space-y-1">
              <label className="block font-medium text-slate-600">
                Authorization Key (Base64) {ai?.gigachat.auth_key_masked ? `(текущий: ${ai.gigachat.auth_key_masked})` : ''}
              </label>
              <input type="password" value={gigaAuthKey} onChange={(e) => setGigaAuthKey(e.target.value)} placeholder={ai?.gigachat.configured ? 'Оставьте пустым, чтобы не менять' : 'Authorization Key'} className="w-full px-3 py-2 border border-slate-200 rounded-lg" />
            </div>
            <ExtraKeysField masked={ai?.gigachat.auth_keys_masked || []} pool={gigaPool} setPool={setGigaPool} />
            <label className="flex items-center gap-2 text-slate-700 cursor-pointer">
              <input type="checkbox" checked={gigaInsecure} onChange={(e) => setGigaInsecure(e.target.checked)} />
              <span>Доверять сертификату Минцифры РФ (без установки корневого CA)</span>
            </label>
          </div>
        )}

        <button type="submit" disabled={saving} className="px-4 py-2 bg-slate-900 text-white rounded-lg text-xs font-medium hover:bg-slate-800 cursor-pointer disabled:opacity-50">
          {saving ? 'Сохранение...' : 'Сохранить настройки'}
        </button>
      </form>
    </div>
  );
};
