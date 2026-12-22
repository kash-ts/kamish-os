import React, { useState } from 'react';
import { Trash2 } from 'lucide-react';
import { api } from '../api';
import type { Alarm, Reminder } from '../types';

const RECURRENCE_LABELS: Record<string, string> = {
  once: 'Один раз',
  daily: 'Ежедневно',
  weekdays: 'По будням',
  weekends: 'По выходным',
};

export const AlarmsPage: React.FC<{
  section: 'alarms' | 'reminders';
  alarms: Alarm[];
  reminders: Reminder[];
  onRefresh: () => void;
}> = ({ section, alarms, reminders, onRefresh }) => {
  const [time, setTime] = useState('07:30');
  const [recurrence, setRecurrence] = useState('once');
  const [label, setLabel] = useState('');

  const [remText, setRemText] = useState('');
  const [remMinutes, setRemMinutes] = useState(15);
  const [err, setErr] = useState('');

  const addAlarm = async (e: React.FormEvent) => {
    e.preventDefault();
    setErr('');
    try {
      await api.createAlarm(time, recurrence, label);
      setLabel('');
      onRefresh();
    } catch (e) {
      setErr(e instanceof Error ? e.message : 'Ошибка создания будильника');
    }
  };

  const addReminder = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!remText.trim()) return;
    setErr('');
    try {
      await api.createReminder(remText, remMinutes);
      setRemText('');
      onRefresh();
    } catch (e) {
      setErr(e instanceof Error ? e.message : 'Ошибка создания напоминания');
    }
  };

  return (
    <div className="space-y-6">
      {err && (
        <div className="text-xs text-rose-700 bg-rose-50 border border-rose-200 p-3 rounded-xl">
          {err}
        </div>
      )}
      {/* Alarms */}
      {section === 'alarms' && (
      <div className="bg-white border border-slate-200 rounded-xl p-6 shadow-xs space-y-4">
        <h2 className="text-sm">Будильники</h2>
        <form onSubmit={addAlarm} className="grid grid-cols-2 sm:grid-cols-4 gap-2">
          <input
            type="time"
            value={time}
            onChange={(e) => setTime(e.target.value)}
            className="px-2 py-2 text-sm border border-slate-200 rounded-lg font-mono"
            required
          />
          <select
            value={recurrence}
            onChange={(e) => setRecurrence(e.target.value)}
            className="px-2 py-2 text-sm border border-slate-200 rounded-lg bg-white"
          >
            <option value="once">Один раз</option>
            <option value="daily">Ежедневно</option>
            <option value="weekdays">По будням</option>
            <option value="weekends">По выходным</option>
          </select>
          <input
            type="text"
            value={label}
            onChange={(e) => setLabel(e.target.value)}
            placeholder="Метка"
            className="px-3 py-2 text-sm border border-slate-200 rounded-lg"
          />
          <button
            type="submit"
            className="px-3 py-2 bg-slate-900 text-white text-xs font-medium rounded-lg shadow-xs hover:bg-slate-800 cursor-pointer"
          >
            Добавить
          </button>
        </form>

        <div className="divide-y divide-slate-100">
          {alarms.length === 0 ? (
            <div className="text-xs text-slate-500 py-4">Будильников нет</div>
          ) : (
            alarms.map((a) => (
              <div key={a.id} className="py-3 flex items-center justify-between gap-2">
                <div>
                  <span className="font-mono text-base font-semibold text-slate-900 tabular-nums">
                    {a.time}
                  </span>
                  <span className="ml-2 text-xs text-slate-600">
                    {RECURRENCE_LABELS[a.recurrence] || a.recurrence} {a.label ? `• ${a.label}` : ''}
                  </span>
                </div>
                <div className="flex items-center gap-2">
                  <button
                    type="button"
                    onClick={() => api.toggleAlarm(a.id, a.enabled === 0).then(onRefresh)}
                    className={`px-3 py-1 text-xs font-medium rounded-lg border cursor-pointer ${
                      a.enabled === 1
                        ? 'bg-emerald-50 text-emerald-700 border-emerald-200'
                        : 'bg-slate-50 text-slate-600 border-slate-200'
                    }`}
                  >
                    {a.enabled === 1 ? 'Вкл' : 'Выкл'}
                  </button>
                  <button
                    type="button"
                    onClick={() => api.deleteAlarm(a.id).then(onRefresh)}
                    className="p-2 text-slate-500 hover:text-rose-600 rounded-lg cursor-pointer"
                    aria-label="Удалить будильник"
                  >
                    <Trash2 className="w-4 h-4" />
                  </button>
                </div>
              </div>
            ))
          )}
        </div>
      </div>
      )}

      {/* Reminders */}
      {section === 'reminders' && (
      <div className="bg-white border border-slate-200 rounded-xl p-6 shadow-xs space-y-4">
        <h2 className="text-sm">Напоминания</h2>
        <form onSubmit={addReminder} className="flex flex-col sm:flex-row gap-2">
          <input
            type="text"
            value={remText}
            onChange={(e) => setRemText(e.target.value)}
            placeholder="Текст напоминания..."
            className="flex-1 px-3 py-2 text-sm border border-slate-200 rounded-lg"
            required
          />
          <input
            type="number"
            min={1}
            max={1440}
            value={remMinutes}
            onChange={(e) => setRemMinutes(Number(e.target.value))}
            className="w-24 px-3 py-2 text-sm border border-slate-200 rounded-lg font-mono"
          />
          <button
            type="submit"
            className="px-4 py-2 bg-slate-900 text-white text-xs font-medium rounded-lg shadow-xs hover:bg-slate-800 cursor-pointer"
          >
            Через мин
          </button>
        </form>

        <div className="divide-y divide-slate-100">
          {reminders.length === 0 ? (
            <div className="text-xs text-slate-500 py-4">Напоминаний нет</div>
          ) : (
            reminders.map((r) => (
              <div key={r.id} className="py-3 flex items-center justify-between gap-2">
                <div>
                  <div className="text-sm font-medium text-slate-900">{r.text}</div>
                  <div className="text-xs font-mono text-slate-600 tabular-nums">
                    {new Date(r.trigger_at).toLocaleString('ru-RU')} • {r.status}
                  </div>
                </div>
                <button
                  type="button"
                  onClick={() => api.deleteReminder(r.id).then(onRefresh)}
                  className="p-2 text-slate-500 hover:text-rose-600 rounded-lg cursor-pointer"
                  aria-label="Удалить напоминание"
                >
                  <Trash2 className="w-4 h-4" />
                </button>
              </div>
            ))
          )}
        </div>
      </div>
      )}
    </div>
  );
};
