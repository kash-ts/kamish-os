import React, { useState } from 'react';
import { RefreshCw } from 'lucide-react';
import { api } from '../api';

interface UpdateInfo {
  current_version: string;
  latest_version: string | null;
  update_available: boolean;
  release_url: string | null;
  asset_name: string | null;
  notes: string;
  rollback_available: boolean;
}

export const SystemUpdatesCard: React.FC = () => {
  const [info, setInfo] = useState<UpdateInfo | null>(null);
  const [busy, setBusy] = useState(false);
  const [msg, setMsg] = useState('');
  const [err, setErr] = useState('');

  const handleCheck = async () => {
    setBusy(true);
    setErr('');
    setMsg('');
    try {
      const res = await api.systemUpdateCheck();
      setInfo(res);
      setMsg(
        res.update_available
          ? `Доступна новая версия ${res.latest_version}`
          : 'Установлена актуальная версия',
      );
    } catch (e) {
      setErr(e instanceof Error ? e.message : 'Не удалось проверить обновления');
    } finally {
      setBusy(false);
    }
  };

  const handleApply = async () => {
    setBusy(true);
    setErr('');
    setMsg('');
    try {
      const res = await api.systemUpdateApply();
      setMsg(res.message);
    } catch (e) {
      setErr(e instanceof Error ? e.message : 'Ошибка установки обновления');
    } finally {
      setBusy(false);
    }
  };

  const handleRollback = async () => {
    setBusy(true);
    setErr('');
    setMsg('');
    try {
      const res = await api.systemUpdateRollback();
      setMsg(res.message);
    } catch (e) {
      setErr(e instanceof Error ? e.message : 'Ошибка отката');
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="bg-white border border-slate-200 rounded-xl p-5 space-y-4">
      <div className="flex items-center justify-between gap-3">
        <div>
          <h3 className="text-sm font-semibold text-slate-900">Обновления системы</h3>
          <p className="text-xs text-slate-500 mt-0.5">
            Бинарные обновления из GitHub Releases с проверкой SHA-256 и откатом
          </p>
        </div>
        <button
          type="button"
          onClick={handleCheck}
          disabled={busy}
          className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg border border-slate-200 text-xs font-medium text-slate-700 hover:bg-slate-50 disabled:opacity-50 cursor-pointer"
        >
          <RefreshCw className={`w-3.5 h-3.5 ${busy ? 'animate-spin' : ''}`} />
          Проверить
        </button>
      </div>

      {info && (
        <div className="grid grid-cols-2 gap-3 text-xs bg-slate-50 rounded-lg p-3 border border-slate-100">
          <div>
            <div className="text-slate-500">Текущая версия</div>
            <div className="font-mono font-semibold text-slate-900 mt-0.5">
              {info.current_version}
            </div>
          </div>
          <div>
            <div className="text-slate-500">Последний релиз</div>
            <div className="font-mono font-semibold text-slate-900 mt-0.5">
              {info.latest_version ?? '—'}
            </div>
          </div>
        </div>
      )}

      {info?.update_available && (
        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            onClick={handleApply}
            disabled={busy}
            className="inline-flex items-center gap-1.5 px-3.5 py-2 rounded-lg bg-slate-900 text-white text-xs font-medium hover:bg-slate-800 disabled:opacity-50 cursor-pointer"
          >
            Установить {info.latest_version}
          </button>
          {info.release_url && (
            <a
              href={info.release_url}
              target="_blank"
              rel="noreferrer"
              className="text-xs text-slate-600 underline hover:text-slate-900"
            >
              Примечания к релизу
            </a>
          )}
        </div>
      )}

      {info?.rollback_available && (
        <button
          type="button"
          onClick={handleRollback}
          disabled={busy}
          className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg border border-amber-200 bg-amber-50 text-amber-900 text-xs font-medium hover:bg-amber-100 disabled:opacity-50 cursor-pointer"
        >
          Откатить к предыдущей версии
        </button>
      )}

      {msg && <div className="text-xs text-slate-800">{msg}</div>}
      {err && <div className="text-xs text-rose-700">{err}</div>}
    </div>
  );
};
