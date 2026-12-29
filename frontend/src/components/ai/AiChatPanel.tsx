import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Send } from 'lucide-react';
import { api } from '../../api';
import type { AiPersona, ChatMessage, FullStatus } from '../../types';

function sanitizeErrorMessage(raw: string): string {
  return raw
    .replace(/\b(Bearer|Basic)\s+[A-Za-z0-9._+/=-]+/gi, '$1 [REDACTED]')
    .replace(/\b(sk-proj-|sk-ant-|sk-|gsk_|AIza)[A-Za-z0-9_-]{6,}/g, '[REDACTED]')
    .replace(/\b(api_key|auth_key|token|secret|password)=([^&\s]+)/gi, '$1=[REDACTED]');
}

function getStoredSession(scope: string): string {
  try {
    const scoped = window.localStorage.getItem(`kamish_ai_session_${scope}`);
    if (scoped) return scoped;
    if (scope === 'default') {
      return window.localStorage.getItem('kamish_ai_session_id') || '';
    }
    return '';
  } catch {
    return '';
  }
}

function saveStoredSession(scope: string, sid: string): void {
  try {
    if (sid) {
      window.localStorage.setItem(`kamish_ai_session_${scope}`, sid);
      if (scope === 'default') {
        window.localStorage.setItem('kamish_ai_session_id', sid);
      }
    } else {
      window.localStorage.removeItem(`kamish_ai_session_${scope}`);
      if (scope === 'default') {
        window.localStorage.removeItem('kamish_ai_session_id');
      }
    }
  } catch {
    // ignore storage errors
  }
}

export const AiChatPanel: React.FC<{
  status: FullStatus | null;
  onRefresh: () => void;
}> = ({ status, onRefresh }) => {
  const [personas, setPersonas] = useState<AiPersona[]>([]);
  const [personaId, setPersonaId] = useState<string>(status?.ai.active_persona_id || 'default');
  const [sessionId, setSessionId] = useState<string>(() => getStoredSession('default'));
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  const [input, setInput] = useState('');
  const [speak, setSpeak] = useState(true);
  const [useStream, setUseStream] = useState(true);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState('');
  const chatBoxRef = useRef<HTMLDivElement>(null);

  const activePersona = useMemo(
    () => personas.find((p) => p.id === personaId),
    [personas, personaId]
  );
  const memoryScope = activePersona?.memory_scope || 'default';

  useEffect(() => {
    api
      .getAiPersonas()
      .then((res) => {
        setPersonas(res.personas);
        if (res.active_persona_id) {
          setPersonaId(res.active_persona_id);
        }
      })
      .catch(() => {});
  }, []);

  const loadHistory = useCallback(
    (sid?: string, scopeOverride?: string) => {
      const scope = scopeOverride || memoryScope;
      const targetSid = sid !== undefined ? sid : sessionId;
      api
        .getAiHistory(targetSid || undefined, scope)
        .then((r) => setMessages(r.messages.slice().reverse()))
        .catch(() => {});
    },
    [memoryScope, sessionId]
  );

  useEffect(() => {
    const stored = getStoredSession(memoryScope);
    setSessionId(stored);
    loadHistory(stored, memoryScope);
  }, [memoryScope]);

  useEffect(() => {
    if (chatBoxRef.current) {
      chatBoxRef.current.scrollTop = chatBoxRef.current.scrollHeight;
    }
  }, [messages]);

  const handlePersonaChange = async (nextId: string) => {
    setError('');
    setPersonaId(nextId);
    const nextPersona = personas.find((p) => p.id === nextId);
    const nextScope = nextPersona?.memory_scope || 'default';
    const nextSid = getStoredSession(nextScope);
    setSessionId(nextSid);
    try {
      await api.activateAiPersona(nextId);
      onRefresh();
    } catch (err) {
      const msg = err instanceof Error ? err.message : 'Не удалось переключить персону';
      setError(sanitizeErrorMessage(msg));
    }
    loadHistory(nextSid, nextScope);
  };

  const resetSession = () => {
    saveStoredSession(memoryScope, '');
    setSessionId('');
    setMessages([]);
    setError('');
  };

  const send = async (e: React.FormEvent) => {
    e.preventDefault();
    const prompt = input.trim();
    if (!prompt || loading) return;
    setLoading(true);
    setError('');
    setInput('');

    const tempUserId = -Date.now();
    const tempAiId = tempUserId - 1;
    const nowIso = new Date().toISOString();
    setMessages((prev) => [
      ...prev,
      {
        id: tempUserId,
        session_id: sessionId,
        role: 'user',
        content: prompt,
        tool_calls_json: null,
        created_at: nowIso,
      },
      {
        id: tempAiId,
        session_id: sessionId,
        role: 'assistant',
        content: '',
        tool_calls_json: null,
        created_at: nowIso,
      },
    ]);

    try {
      let resolvedSid = sessionId;
      if (useStream) {
        await api.aiAskStream(
          prompt,
          speak,
          {
            onChunk: (delta) => {
              setMessages((prev) =>
                prev.map((m) =>
                  m.id === tempAiId ? { ...m, content: m.content + delta } : m
                )
              );
              requestAnimationFrame(() => {
                if (chatBoxRef.current) {
                  chatBoxRef.current.scrollTop = chatBoxRef.current.scrollHeight;
                }
              });
            },
            onDone: (resp) => {
              if (resp.session_id) {
                resolvedSid = resp.session_id;
                setSessionId(resp.session_id);
                saveStoredSession(memoryScope, resp.session_id);
              }
            },
          },
          sessionId || undefined,
          personaId
        );
      } else {
        const resp = await api.aiAsk(prompt, speak, sessionId || undefined, personaId);
        if (resp.session_id) {
          resolvedSid = resp.session_id;
          setSessionId(resp.session_id);
          saveStoredSession(memoryScope, resp.session_id);
        }
        setMessages((prev) =>
          prev.map((m) =>
            m.id === tempAiId ? { ...m, content: resp.response } : m
          )
        );
      }
      loadHistory(resolvedSid, memoryScope);
      onRefresh();
    } catch (err) {
      const msg = err instanceof Error ? err.message : 'Ошибка ИИ';
      setError(sanitizeErrorMessage(msg));
      loadHistory(sessionId, memoryScope);
    } finally {
      setLoading(false);
    }
  };

  const ai = status?.ai;
  const providerSummary =
    ai?.active_provider === 'gigachat'
      ? `GigaChat (${ai.gigachat.model})`
      : `OpenAI API (${ai?.openai.model || 'gpt-4o-mini'})`;

  return (
    <div className="space-y-4">
      <div className="bg-white border border-slate-200 rounded-xl p-4 flex flex-wrap items-center justify-between gap-3 text-xs">
        <div className="space-y-0.5">
          <div>
            <span className="font-semibold text-slate-900">Провайдер: </span>
            <span className="text-slate-600">
              {providerSummary}
              {!ai?.configured ? ' — не настроен (работает локальный парсер)' : ''}
            </span>
          </div>
          <div className="text-slate-500">
            Область памяти: <span className="font-mono text-slate-700">{memoryScope}</span>
            {ai?.auto_failover ? ' · автопереключение включено' : ''}
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-3">
          {personas.length > 0 && (
            <label className="flex items-center gap-2 text-slate-600">
              <span>Персона:</span>
              <select
                value={personaId}
                onChange={(e) => handlePersonaChange(e.target.value)}
                className="px-2.5 py-1.5 border border-slate-200 rounded-lg bg-white text-slate-800"
              >
                {personas.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}
                  </option>
                ))}
              </select>
            </label>
          )}
          <label className="flex items-center gap-1.5 text-slate-600 cursor-pointer">
            <input
              type="checkbox"
              checked={useStream}
              onChange={(e) => setUseStream(e.target.checked)}
            />
            <span>Поток</span>
          </label>
          <label className="flex items-center gap-1.5 text-slate-600 cursor-pointer">
            <input
              type="checkbox"
              checked={speak}
              onChange={(e) => setSpeak(e.target.checked)}
            />
            <span>Озвучивать</span>
          </label>
          <button
            type="button"
            onClick={resetSession}
            className="px-2.5 py-1.5 border border-slate-200 rounded-lg text-slate-700 hover:bg-slate-50 cursor-pointer"
          >
            Новый диалог
          </button>
        </div>
      </div>

      <div
        ref={chatBoxRef}
        className="bg-white border border-slate-200 rounded-xl p-6 shadow-xs min-h-[320px] max-h-[500px] overflow-y-auto flex flex-col"
      >
        {messages.length === 0 ? (
          <div className="text-sm text-slate-500 text-center my-auto py-12">
            Диалог пуст. Спросите что-нибудь или дайте команду колонке.
          </div>
        ) : (
          <div className="mt-auto space-y-4">
            {messages.map((m) => (
              <div
                key={m.id}
                className={`p-4 rounded-xl text-sm max-w-prose ${
                  m.role === 'user'
                    ? 'bg-slate-900 text-white ml-auto'
                    : 'bg-slate-100 text-slate-900 mr-auto'
                }`}
              >
                <div className="whitespace-pre-wrap">
                  {m.content || (loading && m.role === 'assistant' ? 'Печатает...' : '')}
                </div>
                {m.tool_calls_json && m.tool_calls_json !== '[]' && (
                  <div className="text-xs font-mono opacity-80 mt-2 break-all">
                    Инструменты: {m.tool_calls_json}
                  </div>
                )}
              </div>
            ))}
          </div>
        )}
      </div>

      {error && <div className="text-xs text-rose-700 bg-rose-50 p-3 rounded-lg">{error}</div>}

      <form onSubmit={send} className="flex gap-2">
        <input
          type="text"
          value={input}
          onChange={(e) => setInput(e.target.value)}
          placeholder="Например: поставь будильник на 07:30 или расскажи факт..."
          className="flex-1 px-4 py-2.5 bg-white border border-slate-200 rounded-lg text-sm"
        />
        <button
          type="submit"
          disabled={loading}
          className="px-4 py-2 bg-slate-900 text-white text-sm font-medium rounded-lg flex items-center gap-2 cursor-pointer disabled:opacity-50"
        >
          <span>{loading ? '...' : 'Спросить'}</span>
        </button>
      </form>
    </div>
  );
};
