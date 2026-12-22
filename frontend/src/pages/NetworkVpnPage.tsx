import React, { useEffect, useState } from 'react';
import { Bluetooth, RefreshCw, Wifi } from 'lucide-react';
import { api } from '../api';
import type { FullStatus, WifiNetwork } from '../types';

export const NetworkVpnPage: React.FC<{
  section: 'wifi' | 'bluetooth';
  status: FullStatus | null;
  onRefresh: () => void;
}> = ({ section, status, onRefresh }) => {
  const [networks, setNetworks] = useState<WifiNetwork[]>([]);
  const [scanning, setScanning] = useState(false);
  const [selectedSsid, setSelectedSsid] = useState('');
  const [wifiPwd, setWifiPwd] = useState('');
  const [msg, setMsg] = useState('');
  const [err, setErr] = useState('');

  useEffect(() => {
    setErr('');
    setMsg('');
  }, [section]);

  const scan = async () => {
    setScanning(true);
    setErr('');
    try {
      const res = await api.wifiScan();
      setNetworks(res.networks);
    } catch (e) {
      setErr(e instanceof Error ? e.message : 'Ошибка сканирования');
    } finally {
      setScanning(false);
    }
  };

  const connectWifi = async (e: React.FormEvent) => {
    e.preventDefault();
    setErr('');
    setMsg('');
    try {
      await api.wifiConnect(selectedSsid, wifiPwd || undefined);
      setMsg(`Подключено к ${selectedSsid}`);
      setWifiPwd('');
      onRefresh();
    } catch (e) {
      setErr(e instanceof Error ? e.message : 'Ошибка подключения');
    }
  };

  const net = status?.network;
  const bt = status?.bluetooth;

  return (
    <div className="space-y-6">
      {err && (
        <div className="text-xs text-rose-700 bg-rose-50 border border-rose-200 p-3 rounded-xl">
          {err}
        </div>
      )}
      {msg && (
        <div className="text-xs text-emerald-700 bg-emerald-50 border border-emerald-200 p-3 rounded-xl">
          {msg}
        </div>
      )}

      {/* Wi-Fi */}
      {section === 'wifi' && (
        <div className="bg-white border border-slate-200 rounded-xl p-5 space-y-4">
          <div className="flex items-center justify-between gap-2">
            <div>
              <h2 className="text-sm flex items-center gap-2">
                <Wifi className="w-4 h-4" /> Wi-Fi (NetworkManager)
              </h2>
              <p className="text-xs text-slate-500 mt-0.5">
                {net?.ap_active
                  ? 'Активна точка доступа Kamish-Setup'
                  : net?.connected
                    ? `${net.ssid || 'Подключено'} (${net.ip_address || '—'})`
                    : net?.available
                      ? 'Не подключено'
                      : 'NetworkManager недоступен в текущей среде'}
              </p>
            </div>
            <button
              type="button"
              onClick={scan}
              disabled={scanning || !net?.available}
              className="px-3 py-1.5 text-xs font-medium border border-slate-200 rounded-lg hover:bg-slate-50 disabled:opacity-40 flex items-center gap-1.5 cursor-pointer"
            >
              <RefreshCw className={`w-3.5 h-3.5 ${scanning ? 'animate-spin' : ''}`} />
              <span>Сканировать</span>
            </button>
          </div>

          {networks.length > 0 && (
            <div className="divide-y divide-slate-100 border border-slate-200 rounded-lg max-h-52 overflow-y-auto">
              {networks.map((n) => (
                <button
                  key={n.ssid}
                  type="button"
                  onClick={() => setSelectedSsid(n.ssid)}
                  className="w-full px-3 py-2 text-left text-xs flex items-center justify-between hover:bg-slate-50 cursor-pointer"
                >
                  <span className="font-medium text-slate-900">
                    {n.ssid} {n.active && '• активна'}
                  </span>
                  <span className="font-mono text-slate-500 tabular-nums">
                    {n.signal}% {n.security}
                  </span>
                </button>
              ))}
            </div>
          )}

          <form onSubmit={connectWifi} className="flex flex-col sm:flex-row gap-2">
            <input
              type="text"
              value={selectedSsid}
              onChange={(e) => setSelectedSsid(e.target.value)}
              placeholder="SSID сети"
              className="flex-1 px-3 py-2 text-sm border border-slate-200 rounded-lg"
              required
            />
            <input
              type="password"
              value={wifiPwd}
              onChange={(e) => setWifiPwd(e.target.value)}
              placeholder="Пароль Wi-Fi"
              className="flex-1 px-3 py-2 text-sm border border-slate-200 rounded-lg"
            />
            <button
              type="submit"
              disabled={!net?.available}
              className="px-4 py-2 bg-slate-900 text-white text-sm font-medium rounded-lg hover:bg-slate-800 disabled:opacity-40 cursor-pointer"
            >
              Подключить
            </button>
          </form>
        </div>
      )}

      {/* Bluetooth */}
      {section === 'bluetooth' && (
        <div className="bg-white border border-slate-200 rounded-xl p-5 space-y-4">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h2 className="text-sm flex items-center gap-2">
                <Bluetooth className="w-4 h-4" /> Bluetooth (BlueZ)
              </h2>
              <p className="text-xs text-slate-500 mt-0.5">
                Адаптер: {bt?.available ? (bt.powered ? 'включён' : 'выключен') : 'не найден'}
              </p>
            </div>
            <div className="flex gap-2">
              <button
                type="button"
                disabled={!bt?.available}
                onClick={() =>
                  api
                    .btPower(!bt?.powered)
                    .then(onRefresh)
                    .catch((e) => setErr(e instanceof Error ? e.message : 'Ошибка Bluetooth'))
                }
                className="px-3 py-1.5 text-xs border border-slate-200 rounded-lg hover:bg-slate-50 disabled:opacity-40 cursor-pointer"
              >
                {bt?.powered ? 'Выключить' : 'Включить'}
              </button>
              <button
                type="button"
                disabled={!bt?.available}
                onClick={() =>
                  api
                    .btDiscoverable(!bt?.discoverable)
                    .then(onRefresh)
                    .catch((e) => setErr(e instanceof Error ? e.message : 'Ошибка режима сопряжения'))
                }
                className="px-3 py-1.5 text-xs border border-slate-200 rounded-lg hover:bg-slate-50 disabled:opacity-40 cursor-pointer"
              >
                {bt?.discoverable ? 'Скрыть' : 'Режим сопряжения'}
              </button>
            </div>
          </div>

          {(bt?.devices || []).length === 0 ? (
            <p className="text-xs text-slate-500 py-2">Сопряжённые устройства не найдены.</p>
          ) : (
            <div className="divide-y divide-slate-100">
              {(bt?.devices || []).map((d) => (
                <div key={d.mac} className="py-2 flex items-center justify-between text-xs">
                  <div>
                    <span className="font-medium text-slate-900">{d.name}</span>
                    <span className="ml-2 font-mono text-slate-400">{d.mac}</span>
                  </div>
                  {d.connected ? (
                    <button
                      type="button"
                      onClick={() =>
                        api
                          .btDisconnect(d.mac)
                          .then(onRefresh)
                          .catch((e) => setErr(e instanceof Error ? e.message : 'Ошибка отключения'))
                      }
                      className="px-2.5 py-1 border border-rose-200 text-rose-700 rounded-lg cursor-pointer"
                    >
                      Отключить
                    </button>
                  ) : (
                    <button
                      type="button"
                      onClick={() =>
                        api
                          .btConnect(d.mac)
                          .then(onRefresh)
                          .catch((e) => setErr(e instanceof Error ? e.message : 'Ошибка подключения'))
                      }
                      className="px-2.5 py-1 border border-slate-200 rounded-lg hover:bg-slate-50 cursor-pointer"
                    >
                      Подключить
                    </button>
                  )}
                </div>
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
};
