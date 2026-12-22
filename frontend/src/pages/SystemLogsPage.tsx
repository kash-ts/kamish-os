import React, { useCallback, useEffect, useRef, useState } from 'react';
import { Download, RefreshCw, Trash2 } from 'lucide-react';
import { api } from '../api';

type LogSubTab = 'journal' | 'settings';

export const SystemLogsPage: React.FC = () => {
  const [subTab, setSubTab] = useState<LogSubTab>('journal');
  const [lines, setLines] = useState<string[]>([]);
  const [loading, setLoading] = useState(false);
  const [level, setLevel] = useState('info');
  const [savedMsg, setSavedMsg] = useState('');
  const [errMsg, setErrMsg] = useState('');
  const logBoxRef = useRef<HTMLDivElement | null>(null);

  const loadLogs = useCallback(async () => {
    setLoading(true);
    try {
      const res = await api.systemLogs(1000);
      setLines(res.lines);
    } catch {
      setLines(['Не удалось загрузить журнал событий']);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    loadLogs();
    api
      .systemLogLevel()
      .then((r) => setLevel(r.level))
      .catch(() => {});
  }, [loadLogs]);

  useEffect(() => {
    if (subTab === 'journal' && logBoxRef.current) {
      logBoxRef.current.scrollTop = logBoxRef.current.scrollHeight;
    }
  }, [lines, subTab]);

  const handleClear = async () => {
    setLoading(true);
    try {
      await api.systemLogsClear();
      setLines([]);
    } finally {
      setLoading(false);
    }
  };

  const handleExport = async () => {
    try {
      const res = await fetch('/api/system/logs/export', { credentials: 'include' });
      if (!res.ok) return;
      const blob = await res.blob();
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = 'kamishd-logs.txt';
      a.click();
      URL.revokeObjectURL(url);
    } catch {
      setErrMsg('Ошибка экспорта журнала');
    }
  };

  const handleSaveLevel = async (e: React.FormEvent) => {
    e.preventDefault();
    setSavedMsg('');
    setErrMsg('');
    try {
      const res = await api.systemSetLogLevel(level);
      setLevel(res.level);
      setSavedMsg('Уровень журналирования обновлён');
    } catch (e) {
      setErrMsg(e instanceof Error ? e.message : 'Ошибка сохранения уровня');
    }
  };

  return (
    <div className="space-y-4">
      <div className="flex border-b border-slate-200">
        <button
          type="button"
          onClick={() => setSubTab('journal')}
          className={`px-5 py-2.5 text-sm font-medium border-b-2 transition-colors cursor-pointer ${
            subTab === 'journal'
              ? 'border-slate-900 text-slate-900'
              : 'border-transparent text-slate-500 hover:text-slate-800'
          }`}
        >
          Журнал
        </button>
        <button
          type="button"
          onClick={() => setSubTab('settings')}
          className={`px-5 py-2.5 text-sm font-medium border-b-2 transition-colors cursor-pointer ${
            subTab === 'settings'
              ? 'border-slate-900 text-slate-900'
              : 'border-transparent text-slate-500 hover:text-slate-800'
          }`}
        >
          Настройки
        </button>
      </div>

      {subTab === 'journal' ? (
        <div className="bg-white border border-slate-200 rounded-xl p-5 shadow-xs space-y-4">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                onClick={loadLogs}
                disabled={loading}
                className="px-3 py-1.5 text-xs font-medium border border-slate-200 rounded-lg hover:bg-slate-50 inline-flex items-center gap-1.5 cursor-pointer"
              >
                Обновить
              </button>
              <button
                type="button"
                onClick={handleClear}
                disabled={loading}
                className="px-3 py-1.5 text-xs font-medium border border-slate-200 rounded-lg hover:bg-slate-50 inline-flex items-center gap-1.5 cursor-pointer"
              >
                Очистить
              </button>
              <button
                type="button"
                onClick={handleExport}
                className="px-3 py-1.5 text-xs font-medium border border-slate-200 rounded-lg hover:bg-slate-50 inline-flex items-center gap-1.5 cursor-pointer"
              >
                Экспортировать в файл
              </button>
            </div>
          </div>

          <div
            ref={logBoxRef}
            className="font-mono text-[11px] leading-relaxed bg-black text-slate-100 rounded-lg p-4 h-[65vh] overflow-auto whitespace-pre-wrap break-all"
          >
            {lines.join('\n')}
          </div>
        </div>
      ) : (
        <div className="bg-white border border-slate-200 rounded-xl p-6 shadow-xs space-y-4">
          <div>
            <h2 className="text-sm">Журналирование</h2>
            <p className="text-xs text-slate-500">
              Вы можете настроить уровень информирования журнала событий.
            </p>
          </div>

          {errMsg && <div className="text-xs text-rose-700 bg-rose-50 p-2.5 rounded-lg">{errMsg}</div>}
          {savedMsg && <div className="text-xs text-emerald-700 bg-emerald-50 p-2.5 rounded-lg">{savedMsg}</div>}

          <form onSubmit={handleSaveLevel} className="space-y-4 max-w-md">
            <div className="space-y-1.5">
              <label className="block text-xs font-medium text-slate-600">Уровень</label>
              <select
                value={level}
                onChange={(e) => setLevel(e.target.value)}
                className="w-full px-3 py-2 text-sm border border-slate-200 rounded-lg bg-white"
              >
                <option value="info">Информационные сообщения</option>
                <option value="warn">Предупреждения</option>
                <option value="debug">Дебаг сообщения</option>
              </select>
            </div>
            <button
              type="submit"
              className="px-4 py-2 text-xs font-medium bg-slate-900 text-white rounded-lg hover:bg-slate-800 cursor-pointer"
            >
              Применить
            </button>
          </form>
        </div>
      )}
    </div>
  );
};
