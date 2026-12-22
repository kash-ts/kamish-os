import React, { useEffect, useState } from 'react';
import { api, ApiError } from '../api';
import type { AuthUser } from '../types';

function fmtCountdown(secs: number): string {
  const hrs = Math.floor(secs / 3600);
  const mins = Math.floor((secs % 3600) / 60);
  const rem = secs % 60;
  return [hrs, mins, rem].map((n) => String(n).padStart(2, '0')).join(':');
}

export const LoginScreen: React.FC<{ onSuccess: (user: AuthUser) => void }> = ({ onSuccess }) => {
  const [username, setUsername] = useState('admin');
  const [password, setPassword] = useState('');
  const [error, setError] = useState('');
  const [remainingAttempts, setRemainingAttempts] = useState<number | null>(null);
  const [loading, setLoading] = useState(false);
  const [retryAfter, setRetryAfter] = useState(0);

  useEffect(() => {
    if (retryAfter <= 0) return;
    const timer = window.setInterval(() => {
      setRetryAfter((prev) => (prev <= 1 ? 0 : prev - 1));
    }, 1000);
    return () => clearInterval(timer);
  }, [retryAfter]);

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (retryAfter > 0) return;
    setError('');
    setRemainingAttempts(null);
    setLoading(true);
    try {
      const res = await api.login(username, password);
      onSuccess(res.user);
    } catch (err) {
      if (err instanceof ApiError) {
        if (err.retryAfterSecs && err.retryAfterSecs > 0) {
          setRetryAfter(err.retryAfterSecs);
          setRemainingAttempts(null);
        } else if (typeof err.remainingAttempts === 'number') {
          setRemainingAttempts(err.remainingAttempts);
        }
      }
      setError(err instanceof Error ? err.message : 'Ошибка входа');
    } finally {
      setLoading(false);
    }
  };

  return (
    <div className="min-h-screen flex items-center justify-center px-4">
      <form
        onSubmit={submit}
        className="w-full max-w-sm bg-white border border-slate-200 rounded-xl p-6 space-y-5 shadow-xs"
      >
        <div>
          <div className="text-xs font-semibold uppercase tracking-wider text-slate-400">
            Kamish OS
          </div>
          <h1 className="text-xl mt-1">Вход в панель</h1>
        </div>

        <div className="space-y-3">
          <div>
            <label className="block text-xs font-medium text-slate-600 mb-1">Логин</label>
            <input
              type="text"
              value={username}
              onChange={(e) => setUsername(e.target.value)}
              className="w-full px-3 py-2 text-sm border border-slate-200 rounded-lg focus:outline-none focus:border-slate-900"
              required
            />
          </div>
          <div>
            <label className="block text-xs font-medium text-slate-600 mb-1">Пароль</label>
            <input
              type="password"
              value={password}
              onChange={(e) => setPassword(e.target.value)}
              className="w-full px-3 py-2 text-sm border border-slate-200 rounded-lg focus:outline-none focus:border-slate-900"
              required
            />
          </div>
        </div>

        {(error || remainingAttempts !== null || retryAfter > 0) && (
          <div role="alert" className="text-center space-y-1.5">
            {error && <div className="text-xs text-rose-600">{error}</div>}
            {remainingAttempts !== null && retryAfter <= 0 && (
              <div className="text-slate-700 space-y-0.5">
                <div className="text-xs">Осталось попыток:</div>
                <div className="text-sm font-medium tabular-nums">{remainingAttempts}</div>
              </div>
            )}
            {retryAfter > 0 && (
              <div className="text-slate-700 space-y-0.5">
                <div className="text-xs">Попробуйте снова через</div>
                <div className="text-sm font-medium tabular-nums">{fmtCountdown(retryAfter)}</div>
              </div>
            )}
          </div>
        )}

        <button
          type="submit"
          disabled={loading || retryAfter > 0}
          className="w-full py-2.5 px-4 bg-slate-900 hover:bg-slate-800 disabled:opacity-50 text-white text-sm font-medium rounded-lg transition-colors cursor-pointer"
        >
          {loading ? 'Вход...' : 'Войти'}
        </button>
      </form>
    </div>
  );
};
