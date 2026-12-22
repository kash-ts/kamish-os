import React, { useEffect, useState } from 'react';
import { Pause, Play, Radio, Search, SkipForward, Square } from 'lucide-react';
import { api } from '../api';
import type { FullStatus, HistoryEntry, RadioStation, Track } from '../types';

export const MusicPage: React.FC<{
  status: FullStatus | null;
  onRefresh: () => void;
}> = ({ status, onRefresh }) => {
  const [query, setQuery] = useState('');
  const [source, setSource] = useState('ytsearch');
  const [results, setResults] = useState<Track[]>([]);
  const [radio, setRadio] = useState<RadioStation[]>([]);
  const [history, setHistory] = useState<HistoryEntry[]>([]);
  const [searching, setSearching] = useState(false);
  const [error, setError] = useState('');

  useEffect(() => {
    api.musicRadio().then((r) => setRadio(r.stations)).catch(() => {});
    api.musicHistory().then((h) => setHistory(h.history)).catch(() => {});
  }, []);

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
        <div className="text-sm font-semibold text-slate-900">Поиск музыки (Lavalink + LavaSrc)</div>
        <form onSubmit={search} className="flex flex-col sm:flex-row gap-2">
          <select
            value={source}
            onChange={(e) => setSource(e.target.value)}
            className="px-3 py-2 text-sm border border-slate-200 rounded-lg bg-white"
          >
            <option value="ytsearch">YouTube</option>
            <option value="ytmsearch">YouTube Music</option>
            <option value="ymsearch">Яндекс Музыка</option>
            <option value="scsearch">SoundCloud</option>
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

      {/* Radio & History */}
      <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
        <div className="bg-white border border-slate-200 rounded-xl p-5 space-y-3">
          <div className="text-sm font-semibold text-slate-900 flex items-center gap-2">
            <Radio className="w-4 h-4" /> Интернет-радио
          </div>
          <div className="divide-y divide-slate-100">
            {radio.map((st) => (
              <div key={st.id} className="py-2 flex items-center justify-between">
                <div>
                  <div className="text-sm font-medium text-slate-900">{st.name}</div>
                  <div className="text-xs text-slate-500">{st.genre}</div>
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
                  className="px-3 py-1 text-xs border border-slate-200 rounded-lg hover:bg-slate-100 cursor-pointer"
                >
                  Слушать
                </button>
              </div>
            ))}
          </div>
        </div>

        <div className="bg-white border border-slate-200 rounded-xl p-5 space-y-3">
          <div className="text-sm font-semibold text-slate-900">История прослушивания</div>
          <div className="divide-y divide-slate-100 max-h-64 overflow-y-auto">
            {history.length === 0 ? (
              <div className="text-xs text-slate-400 py-4">История пуста</div>
            ) : (
              history.map((h) => (
                <div key={h.id} className="py-2 flex items-center justify-between gap-2">
                  <div className="min-w-0">
                    <div className="text-xs font-medium text-slate-900 truncate">{h.title}</div>
                    <div className="text-[11px] text-slate-500 truncate">{h.artist}</div>
                  </div>
                  <button
                    type="button"
                    onClick={() =>
                      playTrack({
                        title: h.title,
                        artist: h.artist,
                        duration_secs: 0,
                        source: h.source,
                        uri: h.uri,
                      })
                    }
                    className="px-2.5 py-1 text-xs border border-slate-200 rounded-lg hover:bg-slate-100 shrink-0 cursor-pointer"
                  >
                    Повторить
                  </button>
                </div>
              ))
            )}
          </div>
        </div>
      </div>
    </div>
  );
};
