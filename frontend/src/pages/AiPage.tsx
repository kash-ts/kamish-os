import React, { useEffect, useRef, useState } from 'react';
import { Send } from 'lucide-react';
import { api } from '../api';
import type { AiProviderKind, ChatMessage, FullStatus } from '../types';

export const AiPage: React.FC<{
  section: 'chat' | 'config';
  status: FullStatus | null;
  onRefresh: () => void;
}> = ({ section, status, onRefresh }) => {
  const [sessionId, setSessionId] = useState<string>(() => {
    try {
      return window.localStorage.getItem('kamish_ai_session_id') || '';
    } catch {
      return '';
    }
  });
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  const [input, setInput] = useState('');
  const [speak, setSpeak] = useState(true);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState('');

  // Provider configuration state
  const [provider, setProvider] = useState<AiProviderKind>(
    status?.ai.active_provider || 'openai'
  );
  const [baseUrl, setBaseUrl] = useState(
    status?.ai.openai.base_url || 'https://api.openai.com/v1'
  );
  const [openaiModel, setOpenaiModel] = useState(
    status?.ai.openai.model || 'gpt-4o-mini'
  );
  const [openaiKey, setOpenaiKey] = useState('');

  const [gigaScope, setGigaScope] = useState(
    status?.ai.gigachat.scope || 'GIGACHAT_API_PERS'
  );
  const [gigaModel, setGigaModel] = useState(
    status?.ai.gigachat.model || 'GigaChat'
  );
  const [gigaAuthKey, setGigaAuthKey] = useState('');
  const [gigaInsecure, setGigaInsecure] = useState(
    status?.ai.gigachat.insecure_tls ?? true
  );
  const [cfgMsg, setCfgMsg] = useState('');
  const syncedRef = useRef(false);
  const chatBoxRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (status?.ai && !syncedRef.current) {
      syncedRef.current = true;
      setProvider(status.ai.active_provider);
      setBaseUrl(status.ai.openai.base_url);
      setOpenaiModel(status.ai.openai.model);
      setGigaScope(status.ai.gigachat.scope);
      setGigaModel(status.ai.gigachat.model);
      setGigaInsecure(status.ai.gigachat.insecure_tls);
    }
  }, [status?.ai]);

  const loadHistory = (sid?: string) => {
    const target = sid ?? (sessionId || undefined);
    api
      .aiHistory(target)
      .then((r) => setMessages(r.messages.slice().reverse()))
      .catch(() => {});
  };

  useEffect(() => {
    if (section === 'chat') {
      loadHistory();
    }
  }, [section]);

  useEffect(() => {
    if (section === 'chat' && chatBoxRef.current) {
      chatBoxRef.current.scrollTop = chatBoxRef.current.scrollHeight;
    }
  }, [messages, section]);

  const saveConfig = async (e: React.FormEvent) => {
    e.preventDefault();
    setError('');
    setCfgMsg('');
    try {
      await api.aiConfig({
        active_provider: provider,
        openai: {
          base_url: baseUrl,
          api_key: openaiKey,
          model: openaiModel,
        },
        gigachat: {
          auth_key: gigaAuthKey,
          scope: gigaScope,
          model: gigaModel,
          insecure_tls: gigaInsecure,
        },
      });
      setOpenaiKey('');
      setGigaAuthKey('');
      setCfgMsg('Настройки провайдера ИИ сохранены');
      onRefresh();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Ошибка сохранения настроек ИИ');
    }
  };

  const send = async (e: React.FormEvent) => {
    e.preventDefault();
    const prompt = input.trim();
    if (!prompt) return;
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
        session_id: '',
        role: 'user',
        content: prompt,
        tool_calls_json: null,
        created_at: nowIso,
      },
      {
        id: tempAiId,
        session_id: '',
        role: 'assistant',
        content: '',
        tool_calls_json: null,
        created_at: nowIso,
      },
    ]);

    try {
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
              setSessionId(resp.session_id);
              try {
                window.localStorage.setItem('kamish_ai_session_id', resp.session_id);
              } catch {
                // ignore
              }
            }
          },
        },
        sessionId || undefined
      );
      loadHistory();
      onRefresh();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Ошибка ИИ');
      loadHistory();
    } finally {
      setLoading(false);
    }
  };

  if (section === 'config') {
    const ai = status?.ai;
    return (
      <div className="space-y-4">
        <div className="bg-white border border-slate-200 rounded-xl p-6 shadow-xs space-y-5">
          <div>
            <h2 className="text-sm">Провайдер ИИ</h2>
            <p className="text-xs text-slate-500 mt-0.5">
              Выберите активный провайдер для сложных запросов (быстрые команды всегда работают локально).
            </p>
          </div>

          {error && <div className="text-xs text-rose-700 bg-rose-50 p-2.5 rounded-lg">{error}</div>}
          {cfgMsg && <div className="text-xs text-emerald-700 bg-emerald-50 p-2.5 rounded-lg">{cfgMsg}</div>}

          <form onSubmit={saveConfig} className="space-y-4 max-w-xl">
            <div className="grid grid-cols-2 gap-2">
              <button
                type="button"
                onClick={() => setProvider('openai')}
                className={`px-4 py-2.5 rounded-lg border text-xs font-medium text-left cursor-pointer ${
                  provider === 'openai'
                    ? 'border-slate-900 bg-slate-100 text-slate-900'
                    : 'border-slate-200 text-slate-600 hover:bg-slate-50'
                }`}
              >
                <div>OpenAI API</div>
                <div className="text-[11px] font-normal text-slate-500">
                  {ai?.openai.configured ? `ключ ${ai.openai.api_key_masked}` : 'не настроен'}
                </div>
              </button>
              <button
                type="button"
                onClick={() => setProvider('gigachat')}
                className={`px-4 py-2.5 rounded-lg border text-xs font-medium text-left cursor-pointer ${
                  provider === 'gigachat'
                    ? 'border-slate-900 bg-slate-100 text-slate-900'
                    : 'border-slate-200 text-slate-600 hover:bg-slate-50'
                }`}
              >
                <div>GigaChat (Сбер)</div>
                <div className="text-[11px] font-normal text-slate-500">
                  {ai?.gigachat.configured ? `ключ ${ai.gigachat.auth_key_masked}` : 'не настроен'}
                </div>
              </button>
            </div>

            {provider === 'openai' ? (
              <div className="space-y-3 pt-2 border-t border-slate-100 text-xs">
                <div className="space-y-1">
                  <label className="block font-medium text-slate-600">Base URL</label>
                  <input
                    type="text"
                    value={baseUrl}
                    onChange={(e) => setBaseUrl(e.target.value)}
                    placeholder="https://api.openai.com/v1"
                    className="w-full px-3 py-2 border border-slate-200 rounded-lg"
                    required
                  />
                </div>
                <div className="space-y-1">
                  <label className="block font-medium text-slate-600">Модель</label>
                  <input
                    type="text"
                    value={openaiModel}
                    onChange={(e) => setOpenaiModel(e.target.value)}
                    placeholder="gpt-4o-mini"
                    className="w-full px-3 py-2 border border-slate-200 rounded-lg"
                    required
                  />
                </div>
                <div className="space-y-1">
                  <label className="block font-medium text-slate-600">
                    API Key {ai?.openai.configured ? `(текущий: ${ai.openai.api_key_masked})` : ''}
                  </label>
                  <input
                    type="password"
                    value={openaiKey}
                    onChange={(e) => setOpenaiKey(e.target.value)}
                    placeholder={ai?.openai.configured ? 'Оставьте пустым, чтобы не менять' : 'sk-...'}
                    className="w-full px-3 py-2 border border-slate-200 rounded-lg"
                  />
                </div>
              </div>
            ) : (
              <div className="space-y-3 pt-2 border-t border-slate-100 text-xs">
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                  <div className="space-y-1">
                    <label className="block font-medium text-slate-600">Scope</label>
                    <select
                      value={gigaScope}
                      onChange={(e) => setGigaScope(e.target.value)}
                      className="w-full px-3 py-2 border border-slate-200 rounded-lg bg-white"
                    >
                      <option value="GIGACHAT_API_PERS">GIGACHAT_API_PERS (Физ. лица)</option>
                      <option value="GIGACHAT_API_B2B">GIGACHAT_API_B2B (ИП/ООО)</option>
                      <option value="GIGACHAT_API_CORP">GIGACHAT_API_CORP (Корп.)</option>
                    </select>
                  </div>
                  <div className="space-y-1">
                    <label className="block font-medium text-slate-600">Модель</label>
                    <select
                      value={gigaModel}
                      onChange={(e) => setGigaModel(e.target.value)}
                      className="w-full px-3 py-2 border border-slate-200 rounded-lg bg-white"
                    >
                      <option value="GigaChat">GigaChat (Lite)</option>
                      <option value="GigaChat-Pro">GigaChat-Pro</option>
                      <option value="GigaChat-Max">GigaChat-Max</option>
                      <option value="GigaChat-2">GigaChat-2 (Lite)</option>
                      <option value="GigaChat-2-Pro">GigaChat-2-Pro</option>
                      <option value="GigaChat-2-Max">GigaChat-2-Max</option>
                    </select>
                  </div>
                </div>
                <div className="space-y-1">
                  <label className="block font-medium text-slate-600">
                    Authorization Key (Base64) {ai?.gigachat.configured ? `(текущий: ${ai.gigachat.auth_key_masked})` : ''}
                  </label>
                  <input
                    type="password"
                    value={gigaAuthKey}
                    onChange={(e) => setGigaAuthKey(e.target.value)}
                    placeholder={ai?.gigachat.configured ? 'Оставьте пустым, чтобы не менять' : 'Authorization Key из личного кабинета'}
                    className="w-full px-3 py-2 border border-slate-200 rounded-lg"
                  />
                </div>
                <label className="flex items-center gap-2 text-slate-700 cursor-pointer">
                  <input
                    type="checkbox"
                    checked={gigaInsecure}
                    onChange={(e) => setGigaInsecure(e.target.checked)}
                  />
                  <span>Доверять сертификату Минцифры РФ (без установки корневого CA)</span>
                </label>
              </div>
            )}

            <button
              type="submit"
              className="px-4 py-2 bg-slate-900 text-white rounded-lg text-xs font-medium hover:bg-slate-800 cursor-pointer"
            >
              Сохранить настройки
            </button>
          </form>
        </div>
      </div>
    );
  }

  return (
    <div className="space-y-4">
      <div className="bg-white border border-slate-200 rounded-xl p-4 flex flex-wrap items-center justify-between gap-2 text-xs">
        <div>
          <span className="font-semibold text-slate-900">Активный провайдер: </span>
          <span className="text-slate-600">
            {status?.ai.active_provider === 'gigachat'
              ? `GigaChat (${status.ai.gigachat.model})`
              : `OpenAI API (${status?.ai.openai.model || 'gpt-4o-mini'})`}
            {!status?.ai.configured ? ' — не настроен (работает локальный парсер)' : ''}
          </span>
        </div>
        <label className="flex items-center gap-2 text-slate-600 cursor-pointer">
          <input
            type="checkbox"
            checked={speak}
            onChange={(e) => setSpeak(e.target.checked)}
          />
          <span>Озвучивать ответ</span>
        </label>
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
                <div>
                  {m.content || (loading && m.role === 'assistant' ? 'Печатает...' : '')}
                </div>
                {m.tool_calls_json && m.tool_calls_json !== '[]' && (
                  <div className="text-xs font-mono opacity-80 mt-2">
                    Tools: {m.tool_calls_json}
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
          <Send className="w-4 h-4" />
          <span>{loading ? '...' : 'Спросить'}</span>
        </button>
      </form>
    </div>
  );
};
