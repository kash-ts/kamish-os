import React, { useCallback, useEffect, useMemo, useState } from 'react';
import { api } from '../../api';
import type {
  AiPersona,
  FullStatus,
  MemoryFactCategory,
  MemorySnapshot,
  PendingAction,
} from '../../types';

const CATEGORY_LABELS: Record<string, string> = {
  profile: 'Профиль',
  preference: 'Предпочтение',
  home: 'Дом',
  note: 'Заметка',
};

const PENDING_STATUS_LABELS: Record<string, string> = {
  pending: 'Ожидает',
  executing: 'Выполняется',
  executed: 'Выполнено',
  cancelled: 'Отменено',
  converted_to_reminder: 'Переведено в напоминание',
  failed: 'Ошибка',
  blocked_safety: 'Заблокировано защитой',
};

export const AiMemoryPersonasPanel: React.FC<{
  status: FullStatus | null;
  onRefresh: () => void;
}> = ({ status, onRefresh }) => {
  const [personas, setPersonas] = useState<AiPersona[]>([]);
  const [activePersonaId, setActivePersonaId] = useState<string>(
    status?.ai.active_persona_id || 'default'
  );
  const [selectedScope, setSelectedScope] = useState<string>('default');
  const [memory, setMemory] = useState<MemorySnapshot | null>(null);
  const [pendingActions, setPendingActions] = useState<PendingAction[]>([]);
  const [error, setError] = useState('');
  const [info, setInfo] = useState('');

  const [pName, setPName] = useState('');
  const [pScope, setPScope] = useState('');
  const [pVoice, setPVoice] = useState('');
  const [pAddon, setPAddon] = useState('');

  const [fCategory, setFCategory] = useState<MemoryFactCategory>('note');
  const [fKey, setFKey] = useState('');
  const [fValue, setFValue] = useState('');
  const [fPinned, setFPinned] = useState(false);

  const scopes = useMemo(() => {
    const set = new Set<string>(['default']);
    personas.forEach((p) => {
      if (p.memory_scope) set.add(p.memory_scope);
    });
    return Array.from(set);
  }, [personas]);

  const loadPersonas = useCallback(async () => {
    const res = await api.getAiPersonas();
    setPersonas(res.personas);
    setActivePersonaId(res.active_persona_id);
    const active = res.personas.find((p) => p.id === res.active_persona_id);
    if (active?.memory_scope) {
      setSelectedScope((prev) => prev || active.memory_scope);
    }
  }, []);

  const loadScopeData = useCallback(async (scope: string) => {
    const [mem, pend] = await Promise.all([api.getAiMemory(scope), api.getAiPending(scope)]);
    setMemory(mem);
    setPendingActions(pend.actions);
  }, []);

  useEffect(() => {
    loadPersonas().catch(() => {});
  }, [loadPersonas]);

  useEffect(() => {
    loadScopeData(selectedScope).catch(() => {});
  }, [selectedScope, loadScopeData]);

  const handleCreatePersona = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!pName.trim()) return;
    setError('');
    setInfo('');
    try {
      const created = await api.upsertAiPersona({
        name: pName.trim(),
        memory_scope: pScope.trim() || undefined,
        system_prompt_addon: pAddon.trim(),
        voice_override: pVoice.trim() || null,
      });
      setPName('');
      setPScope('');
      setPVoice('');
      setPAddon('');
      await loadPersonas();
      setSelectedScope(created.memory_scope);
      setInfo(`Персона «${created.name}» сохранена`);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Ошибка сохранения персоны');
    }
  };

  const handleActivatePersona = async (id: string) => {
    setError('');
    setInfo('');
    try {
      const activated = await api.activateAiPersona(id);
      setActivePersonaId(activated.id);
      setSelectedScope(activated.memory_scope);
      setInfo(`Активирована персона «${activated.name}»`);
      onRefresh();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Ошибка активации персоны');
    }
  };

  const handleDeletePersona = async (p: AiPersona) => {
    if (p.is_default !== 0 || p.id === 'default') return;
    setError('');
    setInfo('');
    try {
      await api.deleteAiPersona(p.id);
      await loadPersonas();
      setSelectedScope('default');
      setInfo(`Персона «${p.name}» удалена`);
      onRefresh();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Ошибка удаления персоны');
    }
  };

  const handleUpsertFact = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!fKey.trim() || !fValue.trim()) return;
    setError('');
    setInfo('');
    try {
      await api.upsertAiMemoryFact({
        memory_scope: selectedScope,
        category: fCategory,
        fact_key: fKey.trim(),
        fact_value: fValue.trim(),
        pinned: fPinned,
      });
      setFKey('');
      setFValue('');
      setFPinned(false);
      await loadScopeData(selectedScope);
      setInfo('Факт памяти сохранён');
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Ошибка сохранения факта');
    }
  };

  const handleDeleteFact = async (id: string) => {
    setError('');
    try {
      await api.deleteAiMemoryFact(id);
      await loadScopeData(selectedScope);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Ошибка удаления факта');
    }
  };

  const handleCancelPending = async (id: string) => {
    setError('');
    try {
      await api.cancelAiPending(id);
      await loadScopeData(selectedScope);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Ошибка отмены действия');
    }
  };

  return (
    <div className="space-y-6">
      {error && <div className="text-xs text-rose-700 bg-rose-50 p-3 rounded-lg">{error}</div>}
      {info && <div className="text-xs text-slate-800 bg-slate-100 p-3 rounded-lg">{info}</div>}

      <div className="bg-white border border-slate-200 rounded-xl p-6 shadow-xs space-y-4">
        <div>
          <h2 className="text-sm font-semibold text-slate-900">Персоны ассистента</h2>
          <p className="text-xs text-slate-500 mt-0.5">
            Каждая персона изолирует историю, факты памяти и отложенные действия в своей области памяти.
          </p>
        </div>

        <div className="divide-y divide-slate-100 border border-slate-200 rounded-lg">
          {personas.map((p) => {
            const isActive = p.id === activePersonaId;
            const isDefault = p.is_default !== 0 || p.id === 'default';
            return (
              <div key={p.id} className="p-3 flex flex-wrap items-center justify-between gap-3 text-xs">
                <div className="space-y-0.5 min-w-0">
                  <div className="font-medium text-slate-900">
                    {p.name}
                    {isActive ? ' (активна)' : ''}
                    {isDefault ? ' · по умолчанию' : ''}
                  </div>
                  <div className="text-[11px] text-slate-500">
                    Область: <span className="font-mono">{p.memory_scope}</span>
                    {p.voice_override ? ` · голос: ${p.voice_override}` : ''}
                  </div>
                  {p.system_prompt_addon && (
                    <div className="text-[11px] text-slate-600 truncate max-w-lg">{p.system_prompt_addon}</div>
                  )}
                </div>
                <div className="flex items-center gap-2">
                  {!isActive && (
                    <button
                      type="button"
                      onClick={() => handleActivatePersona(p.id)}
                      className="px-2.5 py-1 border border-slate-200 rounded-lg text-slate-700 hover:bg-slate-50 cursor-pointer"
                    >
                      Активировать
                    </button>
                  )}
                  {!isDefault && (
                    <button
                      type="button"
                      onClick={() => handleDeletePersona(p)}
                      className="px-2.5 py-1 border border-rose-200 rounded-lg text-rose-700 hover:bg-rose-50 cursor-pointer"
                    >
                      Удалить
                    </button>
                  )}
                </div>
              </div>
            );
          })}
        </div>

        <form onSubmit={handleCreatePersona} className="grid grid-cols-1 sm:grid-cols-2 gap-3 pt-2 text-xs max-w-2xl">
          <input type="text" value={pName} onChange={(e) => setPName(e.target.value)} placeholder="Название персоны (например, Рабочий)" className="px-3 py-2 border border-slate-200 rounded-lg" required />
          <input type="text" value={pScope} onChange={(e) => setPScope(e.target.value)} placeholder="Область памяти (необязательно)" className="px-3 py-2 border border-slate-200 rounded-lg font-mono" />
          <input type="text" value={pVoice} onChange={(e) => setPVoice(e.target.value)} placeholder="Голос Silero (например, aidar)" className="px-3 py-2 border border-slate-200 rounded-lg" />
          <input type="text" value={pAddon} onChange={(e) => setPAddon(e.target.value)} placeholder="Инструкция стиля ответов" className="px-3 py-2 border border-slate-200 rounded-lg" />
          <div className="sm:col-span-2">
            <button type="submit" className="px-3.5 py-2 bg-slate-900 text-white rounded-lg font-medium hover:bg-slate-800 cursor-pointer">
              Создать персону
            </button>
          </div>
        </form>
      </div>

      <div className="bg-white border border-slate-200 rounded-xl p-6 shadow-xs space-y-5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h2 className="text-sm font-semibold text-slate-900">Долговременная память и отложенные действия</h2>
            <p className="text-xs text-slate-500 mt-0.5">
              Архив сообщений в выбранной области: {memory?.archive_count ?? 0}
            </p>
          </div>
          <label className="flex items-center gap-2 text-xs text-slate-600">
            <span>Область памяти:</span>
            <select
              value={selectedScope}
              onChange={(e) => setSelectedScope(e.target.value)}
              className="px-2.5 py-1.5 border border-slate-200 rounded-lg bg-white text-slate-800 font-mono"
            >
              {scopes.map((sc) => (
                <option key={sc} value={sc}>{sc}</option>
              ))}
            </select>
          </label>
        </div>

        <div className="space-y-3">
          <h3 className="text-xs font-semibold text-slate-700">Факты досье</h3>
          <form onSubmit={handleUpsertFact} className="grid grid-cols-1 sm:grid-cols-4 gap-2 text-xs">
            <select
              value={fCategory}
              onChange={(e) => setFCategory(e.target.value as MemoryFactCategory)}
              className="px-3 py-2 border border-slate-200 rounded-lg bg-white"
            >
              {Object.entries(CATEGORY_LABELS).map(([val, label]) => (
                <option key={val} value={val}>{label}</option>
              ))}
            </select>
            <input type="text" value={fKey} onChange={(e) => setFKey(e.target.value)} placeholder="Ключ (например, имя)" className="px-3 py-2 border border-slate-200 rounded-lg" required />
            <input type="text" value={fValue} onChange={(e) => setFValue(e.target.value)} placeholder="Значение" className="px-3 py-2 border border-slate-200 rounded-lg sm:col-span-2" required />
            <div className="sm:col-span-4 flex items-center justify-between gap-3">
              <label className="flex items-center gap-2 text-slate-700 cursor-pointer">
                <input type="checkbox" checked={fPinned} onChange={(e) => setFPinned(e.target.checked)} />
                <span>Закрепить факт в приоритете контекста</span>
              </label>
              <button type="submit" className="px-3.5 py-1.5 bg-slate-900 text-white rounded-lg font-medium hover:bg-slate-800 cursor-pointer">
                Сохранить факт
              </button>
            </div>
          </form>

          {!memory || memory.facts.length === 0 ? (
            <div className="text-xs text-slate-500">Сохранённых фактов пока нет.</div>
          ) : (
            <div className="divide-y divide-slate-100 border border-slate-200 rounded-lg">
              {memory.facts.map((fact) => (
                <div key={fact.id} className="p-2.5 flex items-center justify-between gap-3 text-xs">
                  <div className="min-w-0">
                    <span className="text-slate-500">[{CATEGORY_LABELS[fact.category] || fact.category}]</span>{' '}
                    <span className="font-medium text-slate-800">{fact.fact_key}:</span>{' '}
                    <span className="text-slate-700">{fact.fact_value}</span>
                    {fact.pinned ? <span className="text-[11px] text-slate-500"> · закреплён</span> : null}
                  </div>
                  <button type="button" onClick={() => handleDeleteFact(fact.id)} className="text-rose-700 hover:underline shrink-0 cursor-pointer">
                    Удалить
                  </button>
                </div>
              ))}
            </div>
          )}
        </div>

        <div className="space-y-2 pt-2 border-t border-slate-100">
          <h3 className="text-xs font-semibold text-slate-700">Эпизодические конспекты</h3>
          {!memory || memory.summaries.length === 0 ? (
            <div className="text-xs text-slate-500">Конспектов диалогов пока нет.</div>
          ) : (
            <div className="space-y-2">
              {memory.summaries.slice(0, 5).map((s) => (
                <div key={s.id} className="border border-slate-200 rounded-lg p-3 text-xs space-y-1">
                  <div className="text-[11px] text-slate-500">
                    Сессия <span className="font-mono">{s.session_id}</span> · сообщений: {s.message_count}
                  </div>
                  <div className="text-slate-700">{s.summary_text}</div>
                </div>
              ))}
            </div>
          )}
        </div>

        <div className="space-y-2 pt-2 border-t border-slate-100">
          <h3 className="text-xs font-semibold text-slate-700">Отложенные действия</h3>
          {pendingActions.length === 0 ? (
            <div className="text-xs text-slate-500">Отложенных действий нет.</div>
          ) : (
            <div className="divide-y divide-slate-100 border border-slate-200 rounded-lg">
              {pendingActions.map((act) => (
                <div key={act.id} className="p-2.5 flex flex-wrap items-center justify-between gap-3 text-xs">
                  <div className="space-y-0.5 min-w-0">
                    <div className="font-medium text-slate-800">{act.description_ru}</div>
                    <div className="text-[11px] text-slate-500">
                      <span className="font-mono">{act.tool_name}</span> · {PENDING_STATUS_LABELS[act.status] || act.status} ·{' '}
                      {new Date(act.execute_at).toLocaleString('ru-RU')}
                    </div>
                    {act.last_error && <div className="text-[11px] text-rose-700">{act.last_error}</div>}
                  </div>
                  {act.status === 'pending' && (
                    <button
                      type="button"
                      onClick={() => handleCancelPending(act.id)}
                      className="px-2.5 py-1 border border-slate-200 rounded-lg text-slate-700 hover:bg-slate-50 cursor-pointer"
                    >
                      Отменить
                    </button>
                  )}
                </div>
              ))}
            </div>
          )}
        </div>
      </div>
    </div>
  );
};
