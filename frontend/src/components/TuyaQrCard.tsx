import React, { useEffect, useState } from 'react';
import { QrCode } from 'lucide-react';
import { QRCodeSVG } from 'qrcode.react';
import { api } from '../api';

export const TuyaQrCard: React.FC = () => {
  const [userCode, setUserCode] = useState('');
  const [qrUrl, setQrUrl] = useState('');
  const [token, setToken] = useState('');
  const [authorized, setAuthorized] = useState(false);
  const [username, setUsername] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState('');
  const [msg, setMsg] = useState('');

  useEffect(() => {
    api
      .pluginCall<{ authorized: boolean; username?: string | null; user_code?: string }>(
        'tuya',
        'tuya.status',
      )
      .then((res) => {
        if (res.authorized) {
          setAuthorized(true);
          setUsername(res.username ?? null);
        }
        if (res.user_code) setUserCode(res.user_code);
      })
      .catch(() => {
        // ignore if plugin is not yet started
      });
  }, []);

  useEffect(() => {
    if (!token || !userCode || authorized) return;
    const timer = setInterval(async () => {
      try {
        const res = await api.pluginCall<{
          authorized: boolean;
          username?: string | null;
        }>('tuya', 'tuya.qr.poll', { token, user_code: userCode });
        if (res.authorized) {
          setAuthorized(true);
          setUsername(res.username ?? null);
          setQrUrl('');
          setToken('');
          setMsg('Аккаунт Smart Life / Tuya Smart успешно подключён');
        }
      } catch (e) {
        setErr(e instanceof Error ? e.message : 'Ошибка проверки QR-статуса');
      }
    }, 2500);
    return () => clearInterval(timer);
  }, [token, userCode, authorized]);

  const startQr = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setErr('');
    setMsg('');
    try {
      const res = await api.pluginCall<{ token: string; qr_url: string }>(
        'tuya',
        'tuya.qr.start',
        { user_code: userCode.trim() },
      );
      setToken(res.token);
      setQrUrl(res.qr_url);
      setMsg('Отсканируйте QR-код в приложении Smart Life или Tuya Smart');
    } catch (e) {
      setErr(e instanceof Error ? e.message : 'Не удалось получить QR-код');
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="bg-white border border-slate-200 rounded-xl p-5 space-y-4">
      <div className="flex items-start justify-between gap-3">
        <div>
          <h3 className="text-sm font-semibold text-slate-900">
            Вход в Tuya / Smart Life по QR-коду
          </h3>
          <p className="text-xs text-slate-500 mt-0.5">
            Без ручного ввода device_id, local_key и регистрации на iot.tuya.com
          </p>
        </div>
        {authorized && (
          <span className="inline-flex items-center gap-1 px-2.5 py-1 rounded-full text-xs font-medium bg-slate-100 text-slate-800 border border-slate-200">
            Подключено{username ? ` (${username})` : ''}
          </span>
        )}
      </div>

      {!authorized && (
        <form onSubmit={startQr} className="flex flex-col sm:flex-row gap-2">
          <input
            type="text"
            value={userCode}
            onChange={(e) => setUserCode(e.target.value)}
            placeholder="User Code (Я → Настройки → Аккаунт → Код пользователя)"
            className="flex-1 px-3 py-2 border border-slate-200 rounded-lg text-xs"
            required
          />
          <button
            type="submit"
            disabled={busy || !userCode.trim()}
            className="inline-flex items-center justify-center gap-1.5 px-3.5 py-2 rounded-lg bg-slate-900 text-white text-xs font-medium hover:bg-slate-800 disabled:opacity-50 cursor-pointer"
          >
            Получить QR-код
          </button>
        </form>
      )}

      {qrUrl && !authorized && (
        <div className="flex flex-col items-center gap-3 p-4 bg-slate-50 border border-slate-200 rounded-xl">
          <QRCodeSVG value={qrUrl} size={180} />
          <div className="text-xs text-slate-600 text-center">
            Откройте Smart Life / Tuya Smart → «+» → «Сканировать QR-код». Ожидаем подтверждение…
          </div>
        </div>
      )}

      {msg && <div className="text-xs text-slate-800">{msg}</div>}
      {err && <div className="text-xs text-rose-700">{err}</div>}
    </div>
  );
};
