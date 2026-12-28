import React, { useEffect, useState } from 'react';
import { Pause, Play, Radio, Search, SkipForward, Square } from 'lucide-react';
import { api } from '../api';
import type { FullStatus, RadioStation, Track } from '../types';

export const MusicPage: React.FC<{
  section: 'player' | 'config';
  status: FullStatus | null;
  onRefresh: () => void;
}> = ({ section, status, onRefresh }) => {
  const [query, setQuery] = useState('');
  const [source, setSource] = useState('scsearch');
  const [results, setResults] = useState<Track[]>([]);
  const [radio, setRadio] = useState<RadioStation[]>([]);
  const [searching, setSearching] = useState(false);
  const [error, setError] = useState('');
  const [yandexConfigured, setYandexConfigured] = useState(false);
  const [vkConfigured, setVkConfigured] = useState(false);
  const [yandexToken, setYandexToken] = useState('');
  const [vkToken, setVkToken] = useState('');
  const [cfgBusy, setCfgBusy] = useState(false);
  const [cfgNotice, setCfgNotice] = useState('');
  const [cfgError, setCfgError] = useState('');

  useEffect(() => {
    api.musicRadio().then((r) => setRadio(r.stations)).catch(() => {});
  }, []);

  useEffect(() => {
    if (section !== 'config') return;
    api
      .musicConfig()
      .then((r) => {
        setYandexConfigured(r.yandex_configured);
        setVkConfigured(r.vk_configured);
      })
      .catch(() => {});
  }, [section]);

  const saveYandexToken = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!yandexToken.trim()) return;
    setCfgBusy(true);
    setCfgError('');
    setCfgNotice('');
    try {
      const res = await api.updateMusicConfig({ yandex_token: yandexToken.trim() });
      setYandexConfigured(res.yandex_configured);
      setVkConfigured(res.vk_configured);
      setYandexToken('');
      setCfgNotice(res.message);
      onRefresh();
    } catch (err) {
      setCfgError(err instanceof Error ? err.message : 'Ошибка сохранения токена');
    } finally {
      setCfgBusy(false);
    }
  };

  const clearYandexToken = async () => {
    setCfgBusy(true);
    setCfgError('');
    setCfgNotice('');
    try {
      const res = await api.updateMusicConfig({ yandex_token: '' });
      setYandexConfigured(res.yandex_configured);
      setVkConfigured(res.vk_configured);
      setCfgNotice('Токен Яндекс Музыки удалён.');
      onRefresh();
    } catch (err) {
      setCfgError(err instanceof Error ? err.message : 'Ошибка удаления токена');
    } finally {
      setCfgBusy(false);
    }
  };

  const saveVkToken = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!vkToken.trim()) return;
    setCfgBusy(true);
    setCfgError('');
    setCfgNotice('');
    try {
      const res = await api.updateMusicConfig({ vk_token: vkToken.trim() });
      setYandexConfigured(res.yandex_configured);
      setVkConfigured(res.vk_configured);
      setVkToken('');
      setCfgNotice(res.message);
      onRefresh();
    } catch (err) {
      setCfgError(err instanceof Error ? err.message : 'Ошибка сохранения токена');
    } finally {
      setCfgBusy(false);
    }
  };

  const clearVkToken = async () => {
    setCfgBusy(true);
    setCfgError('');
    setCfgNotice('');
    try {
      const res = await api.updateMusicConfig({ vk_token: '' });
      setYandexConfigured(res.yandex_configured);
      setVkConfigured(res.vk_configured);
      setCfgNotice('Токен VK Музыки удалён.');
      onRefresh();
    } catch (err) {
      setCfgError(err instanceof Error ? err.message : 'Ошибка удаления токена');
    } finally {
      setCfgBusy(false);
    }
  };

  const search = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!query.trim()) return;
    setSearching(true);
    setError('');
    try {
      const res = await api.musicSearch(query, source);
      setResults(res.tracks);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Ошибка поиска');
    } finally {
      setSearching(false);
    }
  };

  const playTrack = async (track: Track) => {
    setError('');
    try {
      await api.musicPlay({ track });
      onRefresh();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Ошибка воспроизведения');
    }
  };

  const music = status?.music;

  return (
    <div className="space-y-6">
      {section === 'player' && (
        <>
          {/* Player bar */}
          <div className="bg-white border border-slate-200 rounded-xl p-6 shadow-xs flex flex-col sm:flex-row sm:items-center justify-between gap-4">
            <div>
              <div className="text-[11px] font-medium uppercase tracking-wider text-slate-500">
                Lavalink v4: {music?.lavalink.connected ? `подключён (${music.lavalink.version || 'OK'})` : 'недоступен'} • Плеер: MPV (ALSA)
              </div>
              <div className="text-base font-semibold text-slate-900 mt-1">
                {music?.current_track
                  ? `${music.current_track.artist} — ${music.current_track.title}`
                  : 'Воспроизведение остановлено'}
              </div>
            </div>

        <div className="flex items-center gap-2">
          {music?.status === 'playing' ? (
            <button
              type="button"
              onClick={() => api.musicPause().then(onRefresh).catch((e) => setError(e.message))}
              className="px-3 py-2 text-xs font-medium border border-slate-200 rounded-lg hover:bg-slate-100 flex items-center gap-1.5 cursor-pointer"
            >
              <Pause className="w-4 h-4" /> Пауза
            </button>
          ) : (
            <button
              type="button"
              onClick={() => api.musicResume().then(onRefresh).catch((e) => setError(e.message))}
              className="px-3 py-2 text-xs font-medium bg-slate-900 text-white rounded-lg hover:bg-slate-800 flex items-center gap-1.5 cursor-pointer"
            >
              <Play className="w-4 h-4" /> Играть
            </button>
          )}
          <button
            type="button"
            onClick={() => api.musicNext().then(onRefresh).catch((e) => setError(e.message))}
            className="p-2 border border-slate-200 rounded-lg hover:bg-slate-100 cursor-pointer"
            title="Следующий"
          >
            <SkipForward className="w-4 h-4" />
          </button>
          <button
            type="button"
            onClick={() => api.musicStop().then(onRefresh).catch((e) => setError(e.message))}
            className="p-2 border border-slate-200 rounded-lg hover:bg-slate-100 cursor-pointer"
            title="Стоп"
          >
            <Square className="w-4 h-4" />
          </button>
        </div>
      </div>

      {/* Search */}
      <div className="bg-white border border-slate-200 rounded-xl p-5 space-y-4">
        <div className="text-sm font-semibold text-slate-900">Поиск музыки (Lavalink v4)</div>
        <form onSubmit={search} className="flex flex-col sm:flex-row gap-2">
          <select
            value={source}
            onChange={(e) => setSource(e.target.value)}
            className="px-3 py-2 text-sm border border-slate-200 rounded-lg bg-white"
          >
            <option value="vksearch">VK Музыка</option>
            <option value="ymsearch">Яндекс Музыка</option>
            <option value="scsearch">SoundCloud</option>
            <option value="ytmsearch">YouTube Music</option>
            <option value="ytsearch">YouTube</option>
          </select>
          <input
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Название трека, исполнитель или URL..."
            className="flex-1 px-3 py-2 text-sm border border-slate-200 rounded-lg"
          />
          <button
            type="submit"
            disabled={searching}
            className="px-4 py-2 bg-slate-900 text-white text-sm font-medium rounded-lg flex items-center gap-2 cursor-pointer disabled:opacity-50"
          >
            <Search className="w-4 h-4" />
            <span>{searching ? 'Поиск...' : 'Найти'}</span>
          </button>
        </form>

        {error && <div className="text-xs text-rose-700 bg-rose-50 p-2.5 rounded-lg">{error}</div>}

        {results.length > 0 && (
          <div className="divide-y divide-slate-100 border border-slate-200 rounded-lg">
            {results.map((t, idx) => (
              <div key={idx} className="px-3 py-2.5 flex items-center justify-between gap-3">
                <div className="min-w-0">
                  <div className="text-sm font-medium text-slate-900 truncate">{t.title}</div>
                  <div className="text-xs text-slate-500 truncate">
                    {t.artist} • {t.source}
                  </div>
                </div>
                <button
                  type="button"
                  onClick={() => playTrack(t)}
                  className="px-3 py-1.5 text-xs font-medium bg-slate-900 text-white rounded-lg hover:bg-slate-800 shrink-0 cursor-pointer"
                >
                  Включить
                </button>
              </div>
            ))}
          </div>
        )}
      </div>

      {/* Radio */}
      <div className="bg-white border border-slate-200 rounded-xl p-5 space-y-3">
        <div className="flex items-center justify-between">
          <div className="text-sm font-semibold text-slate-900 flex items-center gap-2">
            <Radio className="w-4 h-4" /> Интернет-радио
          </div>
          <span className="text-xs text-slate-500">{radio.length} станций</span>
        </div>
        <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-2">
          {radio.map((st) => (
            <div
              key={st.id}
              className="px-3 py-2 border border-slate-200 rounded-lg flex items-center justify-between gap-2"
            >
              <div className="min-w-0">
                <div className="text-sm font-medium text-slate-900 truncate">{st.name}</div>
                <div className="text-xs text-slate-500 truncate">{st.genre}</div>
              </div>
              <button
                type="button"
                onClick={() =>
                  playTrack({
                    title: st.name,
                    artist: st.genre,
                    duration_secs: 0,
                    source: 'radio',
                    uri: st.url,
                  })
                }
                className="px-3 py-1 text-xs border border-slate-200 rounded-lg hover:bg-slate-100 shrink-0 cursor-pointer"
              >
                Слушать
              </button>
            </div>
          ))}
        </div>
      </div>
        </>
      )}

      {section === 'config' && (
        <div className="space-y-6">
          {/* Services Status */}
          <div className="bg-white border border-slate-200 rounded-xl p-5 space-y-3">
            <div className="text-sm font-semibold text-slate-900">Музыкальные сервисы</div>
            <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-2">
              {[
                {
                  label: 'Яндекс Музыка',
                  ready: Boolean(music?.lavalink.providers_ready?.yandex_music),
                },
                {
                  label: 'VK Музыка',
                  ready: Boolean(music?.lavalink.providers_ready?.vk_music),
                },
                {
                  label: 'SoundCloud',
                  ready: Boolean(music?.lavalink.providers_ready?.soundcloud),
                },
                {
                  label: 'YouTube Music',
                  ready: Boolean(music?.lavalink.providers_ready?.youtube_music),
                },
              ].map((p) => (
                <div
                  key={p.label}
                  className="px-3 py-2.5 border border-slate-200 rounded-lg flex items-center justify-between gap-2"
                >
                  <span className="text-xs font-medium text-slate-900">{p.label}</span>
                  <span
                    className={`px-2 py-0.5 text-[11px] font-medium rounded border shrink-0 ${
                      p.ready
                        ? 'bg-emerald-50 text-emerald-700 border-emerald-200'
                        : 'bg-slate-50 text-slate-500 border-slate-200'
                    }`}
                  >
                    {p.ready ? 'Подключён' : 'Не подключён'}
                  </span>
                </div>
              ))}
            </div>
          </div>

          {/* Yandex Music Token */}
          <div className="bg-white border border-slate-200 rounded-xl p-5 space-y-4">
            <div className="flex items-center justify-between gap-2">
              <div className="text-sm font-semibold text-slate-900">Яндекс Музыка</div>
              <span
                className={`px-2 py-0.5 text-[11px] font-medium rounded border shrink-0 ${
                  yandexConfigured
                    ? 'bg-emerald-50 text-emerald-700 border-emerald-200'
                    : 'bg-slate-50 text-slate-500 border-slate-200'
                }`}
              >
                {yandexConfigured ? 'Подключена' : 'Не подключена'}
              </span>
            </div>

            <form onSubmit={saveYandexToken} className="flex flex-col sm:flex-row gap-2">
              <input
                type="password"
                value={yandexToken}
                onChange={(e) => setYandexToken(e.target.value)}
                placeholder="Вставьте токен Яндекс Музыки"
                className="flex-1 px-3 py-2 text-sm border border-slate-200 rounded-lg"
              />
              <button
                type="submit"
                disabled={cfgBusy || !yandexToken.trim()}
                className="px-4 py-2 bg-slate-900 text-white text-sm font-medium rounded-lg hover:bg-slate-800 cursor-pointer disabled:opacity-50"
              >
                Сохранить
              </button>
              {yandexConfigured && (
                <button
                  type="button"
                  disabled={cfgBusy}
                  onClick={clearYandexToken}
                  className="px-3 py-2 text-sm font-medium border border-slate-200 rounded-lg hover:bg-slate-100 cursor-pointer disabled:opacity-50"
                >
                  Отключить
                </button>
              )}
            </form>

            <div className="text-xs text-slate-600 bg-slate-50 border border-slate-200 rounded-lg p-3 space-y-1.5">
              <div className="font-medium text-slate-800">Как быстро получить токен:</div>
              <ol className="list-decimal list-inside space-y-1">
                <li>
                  Войдите в аккаунт на{' '}
                  <a
                    href="https://music.yandex.ru"
                    target="_blank"
                    rel="noreferrer"
                    className="underline text-slate-900"
                  >
                    music.yandex.ru
                  </a>{' '}
                  (для полных треков нужна подписка Плюс).
                </li>
                <li>
                  Откройте расширение для получения токена (например, «Yandex Music Token») или
                  запустите утилиту{' '}
                  <a
                    href="https://github.com/MarshalX/yandex-music-token"
                    target="_blank"
                    rel="noreferrer"
                    className="underline text-slate-900"
                  >
                    MarshalX/yandex-music-token
                  </a>
                  .
                </li>
                <li>Скопируйте полученный токен, вставьте в поле выше и нажмите «Сохранить».</li>
              </ol>
            </div>
          </div>

          {/* VK Music Token */}
          <div className="bg-white border border-slate-200 rounded-xl p-5 space-y-4">
            <div className="flex items-center justify-between gap-2">
              <div className="text-sm font-semibold text-slate-900">VK Музыка</div>
              <span
                className={`px-2 py-0.5 text-[11px] font-medium rounded border shrink-0 ${
                  vkConfigured
                    ? 'bg-emerald-50 text-emerald-700 border-emerald-200'
                    : 'bg-slate-50 text-slate-500 border-slate-200'
                }`}
              >
                {vkConfigured ? 'Подключена' : 'Не подключена'}
              </span>
            </div>

            <form onSubmit={saveVkToken} className="flex flex-col sm:flex-row gap-2">
              <input
                type="password"
                value={vkToken}
                onChange={(e) => setVkToken(e.target.value)}
                placeholder="Вставьте токен VK Музыки"
                className="flex-1 px-3 py-2 text-sm border border-slate-200 rounded-lg"
              />
              <button
                type="submit"
                disabled={cfgBusy || !vkToken.trim()}
                className="px-4 py-2 bg-slate-900 text-white text-sm font-medium rounded-lg hover:bg-slate-800 cursor-pointer disabled:opacity-50"
              >
                Сохранить
              </button>
              {vkConfigured && (
                <button
                  type="button"
                  disabled={cfgBusy}
                  onClick={clearVkToken}
                  className="px-3 py-2 text-sm font-medium border border-slate-200 rounded-lg hover:bg-slate-100 cursor-pointer disabled:opacity-50"
                >
                  Отключить
                </button>
              )}
            </form>

            <div className="text-xs text-slate-600 bg-slate-50 border border-slate-200 rounded-lg p-3 space-y-1.5">
              <div className="font-medium text-slate-800">Как быстро получить токен:</div>
              <ol className="list-decimal list-inside space-y-1">
                <li>
                  Войдите в аккаунт на{' '}
                  <a
                    href="https://vk.com"
                    target="_blank"
                    rel="noreferrer"
                    className="underline text-slate-900"
                  >
                    vk.com
                  </a>
                  .
                </li>
                <li>
                  Откройте{' '}
                  <a
                    href="https://vkhost.github.io"
                    target="_blank"
                    rel="noreferrer"
                    className="underline text-slate-900"
                  >
                    vkhost.github.io
                  </a>
                  , выберите <strong>Kate Mobile</strong> и нажмите «Разрешить».
                </li>
                <li>
                  В адресной строке открывшейся страницы скопируйте значение после{' '}
                  <code className="px-1 py-0.5 bg-white border border-slate-200 rounded text-[11px]">
                    access_token=
                  </code>{' '}
                  до символа{' '}
                  <code className="px-1 py-0.5 bg-white border border-slate-200 rounded text-[11px]">
                    &amp;
                  </code>
                  , вставьте выше и нажмите «Сохранить».
                </li>
              </ol>
            </div>
          </div>

          {cfgNotice && (
            <div className="text-xs text-emerald-700 bg-emerald-50 p-3 rounded-lg border border-emerald-200">
              {cfgNotice}
            </div>
          )}
          {cfgError && (
            <div className="text-xs text-rose-700 bg-rose-50 p-3 rounded-lg border border-rose-200">
              {cfgError}
            </div>
          )}
        </div>
      )}
    </div>
  );
};
