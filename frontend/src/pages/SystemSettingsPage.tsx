import React, { useEffect, useState } from 'react';
import { Clock, Power, RotateCcw } from 'lucide-react';
import { api } from '../api';
import type { FullStatus, SystemTimeInfo } from '../types';

const COMMON_TIMEZONES = [
  'Europe/Kaliningrad',
  'Europe/Moscow',
  'Europe/Samara',
  'Asia/Yekaterinburg',
  'Asia/Omsk',
  'Asia/Novosibirsk',
  'Asia/Krasnoyarsk',
  'Asia/Irkutsk',
  'Asia/Yakutsk',
  'Asia/Vladivostok',
  'Asia/Magadan',
  'Asia/Kamchatka',
  'UTC',
];

export const SystemSettingsPage: React.FC<{
  status: FullStatus | null;
}> = ({ status }) => {
  const hw = status?.hardware;
  const [oldPwd, setOldPwd] = useState('');
  const [newPwd, setNewPwd] = useState('');
  const [msg, setMsg] = useState('');
  const [err, setErr] = useState('');
  const [timeInfo, setTimeInfo] = useState<SystemTimeInfo | null>(null);
  const [tz, setTz] = useState('Asia/Vladivostok');
  const [ntp, setNtp] = useState(true);
  const [timeMsg, setTimeMsg] = useState('');
  const [timeErr, setTimeErr] = useState('');
  const [hostnameInput, setHostnameInput] = useState(hw?.hostname || 'kamish');
  const [hostMsg, setHostMsg] = useState('');
  const [hostErr, setHostErr] = useState('');

  useEffect(() => {
    if (hw?.hostname) setHostnameInput(hw.hostname);
  }, [hw?.hostname]);

  const saveHostname = async (e: React.FormEvent) => {
    e.preventDefault();
    setHostMsg('');
    setHostErr('');
    try {
      const res = await api.systemSetHostname(hostnameInput);
      setHostnameInput(res.hostname);
      setHostMsg(`Адрес обновлён: ${res.local_url}`);
    } catch (e) {
      setHostErr(e instanceof Error ? e.message : 'Ошибка смены адреса');
    }
  };

  useEffect(() => {
    api
      .systemTime()
      .then((info) => {
        setTimeInfo(info);
        setTz(info.timezone);
        setNtp(info.ntp_enabled);
      })
      .catch(() => {});
  }, []);

  const saveTime = async (e: React.FormEvent) => {
    e.preventDefault();
    setTimeMsg('');
    setTimeErr('');
    try {
      const updated = await api.systemSetTime({ timezone: tz, ntp_enabled: ntp });
      setTimeInfo(updated);
      setTimeMsg('Настройки времени сохранены');
    } catch (e) {
      setTimeErr(e instanceof Error ? e.message : 'Ошибка сохранения времени');
    }
  };

  const changePwd = async (e: React.FormEvent) => {
    e.preventDefault();
    setMsg('');
    setErr('');
    try {
      await api.changePassword(oldPwd, newPwd);
      setOldPwd('');
      setNewPwd('');
      setMsg('Пароль успешно обновлён');
    } catch (e) {
      setErr(e instanceof Error ? e.message : 'Ошибка смены пароля');
    }
  };

  return (
    <div className="space-y-6">
      {/* Hardware Telemetry */}
      <div className="bg-white border border-slate-200 rounded-xl p-6 shadow-xs space-y-4">
        <h2 className="text-sm">Аппаратная платформа</h2>
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-4 text-xs">
          <div className="p-4 bg-slate-50 border border-slate-200 rounded-lg space-y-1">
            <div className="text-[11px] font-medium uppercase tracking-wider text-slate-500">
              Модель
            </div>
            <div className="text-sm font-semibold text-slate-900">{hw?.model || '—'}</div>
          </div>
          <div className="p-4 bg-slate-50 border border-slate-200 rounded-lg space-y-1">
            <div className="text-[11px] font-medium uppercase tracking-wider text-slate-500">
              ОС / Ядро
            </div>
            <div className="text-sm font-semibold text-slate-900">
              {hw ? `${hw.os_name} (${hw.kernel})` : '—'}
            </div>
          </div>
          <div className="p-4 bg-slate-50 border border-slate-200 rounded-lg space-y-1">
            <div className="text-[11px] font-medium uppercase tracking-wider text-slate-500">
              NPU ускоритель
            </div>
            <div className="text-sm font-semibold text-slate-900 font-mono">
              {hw?.npu_available ? hw.npu_device : 'не обнаружен'}
            </div>
          </div>
          <div className="p-4 bg-slate-50 border border-slate-200 rounded-lg space-y-1">
            <div className="text-[11px] font-medium uppercase tracking-wider text-slate-500">
              LED индикатор
            </div>
            <div className="text-sm font-semibold text-slate-900">
              {hw?.led_available ? 'sysfs подключён' : 'не найден'}
            </div>
          </div>
        </div>

        <div className="text-xs">
          <div className="text-[11px] font-medium uppercase tracking-wider text-slate-500 mb-2">
            Звуковые карты ALSA (/proc/asound/cards)
          </div>
          <div className="font-mono bg-slate-50 border border-slate-200 rounded-lg p-4 space-y-1 text-slate-800">
            {(hw?.audio_cards || []).length === 0 ? (
              <div className="text-slate-500">Карты не обнаружены</div>
            ) : (
              hw?.audio_cards.map((c, i) => <div key={i}>{c}</div>)
            )}
          </div>
        </div>

        <div className="flex gap-2 pt-2">
          <button
            type="button"
            onClick={() => {
              if (window.confirm('Перезагрузить плату?')) {
                api.reboot().catch((e) => setTimeErr(e instanceof Error ? e.message : 'Ошибка перезагрузки'));
              }
            }}
            className="px-3 py-2 text-xs font-medium border border-slate-200 rounded-lg hover:bg-slate-50 flex items-center gap-1.5 cursor-pointer"
          >
            <RotateCcw className="w-3.5 h-3.5" /> Перезагрузить плату
          </button>
          <button
            type="button"
            onClick={() => {
              if (window.confirm('Выключить питание устройства?')) {
                api.poweroff().catch((e) => setTimeErr(e instanceof Error ? e.message : 'Ошибка выключения'));
              }
            }}
            className="px-3 py-2 text-xs font-medium border border-rose-200 text-rose-700 rounded-lg hover:bg-rose-50 flex items-center gap-1.5 cursor-pointer"
          >
            <Power className="w-3.5 h-3.5" /> Выключить питание
          </button>
        </div>
      </div>

      {/* System Time */}
      <div className="bg-white border border-slate-200 rounded-xl p-6 shadow-xs space-y-4">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2">
            <Clock className="w-4 h-4 text-slate-700" />
            <h2 className="text-sm">Системное время</h2>
          </div>
          {timeInfo && (
            <span className="text-xs font-mono text-slate-600 tabular-nums">
              {timeInfo.local_time} ({timeInfo.synchronized ? 'NTP синхронизировано' : 'без NTP'})
            </span>
          )}
        </div>
        {timeErr && <div className="text-xs text-rose-700 bg-rose-50 p-2.5 rounded-lg">{timeErr}</div>}
        {timeMsg && <div className="text-xs text-emerald-700 bg-emerald-50 p-2.5 rounded-lg">{timeMsg}</div>}
        <form onSubmit={saveTime} className="grid grid-cols-1 sm:grid-cols-3 gap-3 items-center">
          <select
            value={tz}
            onChange={(e) => setTz(e.target.value)}
            className="px-3 py-2 text-sm border border-slate-200 rounded-lg bg-white"
          >
            {!COMMON_TIMEZONES.includes(tz) && <option value={tz}>{tz}</option>}
            {COMMON_TIMEZONES.map((z) => (
              <option key={z} value={z}>
                {z}
              </option>
            ))}
          </select>
          <label className="flex items-center gap-2 text-xs text-slate-700 cursor-pointer">
            <input
              type="checkbox"
              checked={ntp}
              onChange={(e) => setNtp(e.target.checked)}
            />
            Автоматическая настройка времени (NTP)
          </label>
          <button
            type="submit"
            className="px-4 py-2 text-xs font-medium bg-slate-900 text-white rounded-lg hover:bg-slate-800 cursor-pointer justify-self-start sm:justify-self-end"
          >
            Применить
          </button>
        </form>
      </div>

      {/* Local mDNS Hostname */}
      <div className="bg-white border border-slate-200 rounded-xl p-6 shadow-xs space-y-4">
        <div>
          <h2 className="text-sm">Локальный адрес (.local)</h2>
          <p className="text-xs text-slate-500">
            Имя устройства в локальной сети mDNS (доступ по http://{hostnameInput || 'kamish'}.local:8080)
          </p>
        </div>
        {hostErr && <div className="text-xs text-rose-700 bg-rose-50 p-2.5 rounded-lg">{hostErr}</div>}
        {hostMsg && <div className="text-xs text-emerald-700 bg-emerald-50 p-2.5 rounded-lg">{hostMsg}</div>}
        <form onSubmit={saveHostname} className="flex flex-col sm:flex-row gap-3 items-stretch sm:items-center max-w-md">
          <div className="flex items-center flex-1 border border-slate-200 rounded-lg overflow-hidden">
            <input
              type="text"
              value={hostnameInput}
              onChange={(e) => setHostnameInput(e.target.value)}
              placeholder="kamish"
              className="px-3 py-2 text-sm flex-1 outline-none"
              required
            />
            <span className="px-3 py-2 bg-slate-50 border-l border-slate-200 text-xs text-slate-500 font-mono">
              .local
            </span>
          </div>
          <button
            type="submit"
            className="px-4 py-2 text-xs font-medium bg-slate-900 text-white rounded-lg hover:bg-slate-800 cursor-pointer"
          >
            Сохранить
          </button>
        </form>
      </div>

      {/* Password */}
      <div className="bg-white border border-slate-200 rounded-xl p-5 space-y-4">
        <h2 className="text-sm">Смена пароля администратора</h2>
        {err && <div className="text-xs text-rose-700 bg-rose-50 p-2.5 rounded-lg">{err}</div>}
        {msg && <div className="text-xs text-emerald-700 bg-emerald-50 p-2.5 rounded-lg">{msg}</div>}
        <form onSubmit={changePwd} className="flex flex-col sm:flex-row gap-2">
          <input
            type="password"
            value={oldPwd}
            onChange={(e) => setOldPwd(e.target.value)}
            placeholder="Текущий пароль"
            className="flex-1 px-3 py-2 text-sm border border-slate-200 rounded-lg"
            required
          />
          <input
            type="password"
            value={newPwd}
            onChange={(e) => setNewPwd(e.target.value)}
            placeholder="Новый пароль"
            minLength={6}
            className="flex-1 px-3 py-2 text-sm border border-slate-200 rounded-lg"
            required
          />
          <button
            type="submit"
            className="px-4 py-2 bg-slate-900 text-white text-sm font-medium rounded-lg hover:bg-slate-800 cursor-pointer"
          >
            Обновить
          </button>
        </form>
      </div>
    </div>
  );
};
