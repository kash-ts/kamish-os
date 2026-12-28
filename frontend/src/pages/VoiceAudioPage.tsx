import React, { useEffect, useState } from 'react';
import { Mic, MicOff, Volume2, VolumeX } from 'lucide-react';
import { api } from '../api';
import type { FullStatus } from '../types';

export const VoiceAudioPage: React.FC<{
  status: FullStatus | null;
  onRefresh: () => void;
}> = ({ status, onRefresh }) => {
  const audio = status?.audio;
  const speech = status?.speech;
  const [sayText, setSayText] = useState('Привет! Я умная колонка Камыш.');
  const [busy, setBusy] = useState(false);
  const [msg, setMsg] = useState<string | null>(null);
  const [sliderVol, setSliderVol] = useState<number>(audio?.volume ?? 50);

  useEffect(() => {
    if (typeof audio?.volume === 'number') {
      setSliderVol(audio.volume);
    }
  }, [audio?.volume]);

  const commitVolume = async (val: number) => {
    setSliderVol(val);
    await api.setVolume(val);
    onRefresh();
  };

  const handleSpeak = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!sayText.trim()) return;
    setBusy(true);
    setMsg(null);
    try {
      await api.speak(sayText);
      setMsg(`Озвучено через ${speech?.tts_engine || 'TTS'}`);
    } catch (err) {
      setMsg(err instanceof Error ? err.message : 'Ошибка синтеза');
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="space-y-6">
      {/* Audio Output */}
      <div className="bg-white border border-slate-200 rounded-xl p-6 shadow-xs space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-4">
          <div>
            <h2 className="text-sm">Аудиовыход и громкость</h2>
            <p className="text-xs mt-1">
              Карта: {audio?.alsa_card || 'не найдена'}
            </p>
          </div>
          <button
            type="button"
            onClick={() => api.setMute(!audio?.muted).then(onRefresh)}
            className={`px-3 py-2 text-xs font-medium rounded-lg border shadow-xs flex items-center gap-2 cursor-pointer ${
              audio?.muted
                ? 'bg-rose-50 text-rose-700 border-rose-200'
                : 'bg-white text-slate-700 border-slate-200 hover:bg-slate-50'
            }`}
          >
            {audio?.muted ? <VolumeX className="w-4 h-4" /> : <Volume2 className="w-4 h-4" />}
            <span>{audio?.muted ? 'Звук выключен' : 'Выключить звук'}</span>
          </button>
        </div>

        <div className="space-y-2">
          <div className="flex justify-between text-xs">
            <span className="text-slate-600">Громкость (ES8389 DAC)</span>
            <span className="font-mono font-semibold text-slate-900 tabular-nums">
              {sliderVol}%
            </span>
          </div>
          <input
            type="range"
            min={0}
            max={audio?.safe_ceiling ?? 100}
            value={sliderVol}
            onChange={(e) => setSliderVol(Number(e.target.value))}
            onMouseUp={(e) => commitVolume(Number((e.target as HTMLInputElement).value))}
            onTouchEnd={(e) => commitVolume(Number((e.target as HTMLInputElement).value))}
            onKeyUp={(e) => commitVolume(Number((e.target as HTMLInputElement).value))}
            className="w-full accent-slate-900 cursor-pointer"
          />
        </div>

        <div className="flex flex-wrap items-center gap-2 pt-2">
          {[
            ['es8389_line_out', 'ES8389 Line-Out'],
            ['bluetooth_sink', 'Bluetooth A2DP'],
            ['system_default', 'ALSA Default'],
          ].map(([id, label]) => (
            <button
              key={id}
              type="button"
              onClick={() => api.setRoute(id).then(onRefresh)}
              className={`px-3 py-2 text-xs font-medium rounded-lg border shadow-xs cursor-pointer ${
                audio?.route === id
                  ? 'bg-slate-900 text-white border-slate-900'
                  : 'bg-white text-slate-700 border-slate-200 hover:bg-slate-50'
              }`}
            >
              {label}
            </button>
          ))}
          <button
            type="button"
            onClick={() => api.testTone()}
            className="ml-auto px-3 py-2 text-xs font-medium rounded-lg border border-slate-200 bg-white shadow-xs hover:bg-slate-50 text-slate-700 cursor-pointer"
          >
            Тестовый сигнал
          </button>
        </div>
      </div>

      {/* Speech STT & TTS */}
      <div className="bg-white border border-slate-200 rounded-xl p-6 shadow-xs space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-4">
          <div>
            <h2 className="text-sm">
              Голосовой движок ({speech?.stt_engine || 'STT'} + {speech?.tts_engine || 'TTS'})
            </h2>
            <p className="text-xs mt-1">
              STT: {speech?.stt_ready ? 'готов' : 'модель не найдена'} • TTS:{' '}
              {speech?.tts_ready ? 'готов' : 'модель не найдена'}
            </p>
          </div>
          <div className="flex items-center gap-2">
            {speech?.microphone_listening ? (
              <button
                type="button"
                onClick={() => api.stopCapture().then(onRefresh)}
                className="px-3 py-2 text-xs font-medium bg-rose-50 text-rose-700 border border-rose-200 rounded-lg shadow-xs flex items-center gap-2 cursor-pointer"
              >
                <MicOff className="w-4 h-4" /> Остановить прослушивание
              </button>
            ) : (
              <button
                type="button"
                onClick={() => api.startCapture().then(onRefresh)}
                className="px-3 py-2 text-xs font-medium bg-slate-900 text-white rounded-lg shadow-xs hover:bg-slate-800 flex items-center gap-2 cursor-pointer"
              >
                <Mic className="w-4 h-4" /> Слушать микрофон
              </button>
            )}
          </div>
        </div>

        <div className="grid grid-cols-1 sm:grid-cols-2 gap-4 text-xs bg-slate-50 border border-slate-200 rounded-lg p-4">
          <div>
            <div className="text-[11px] font-medium uppercase tracking-wider text-slate-500">
              Последняя фраза
            </div>
            <div className="font-medium text-slate-900 mt-1">
              {speech?.last_transcript || '—'}
            </div>
          </div>
          <div>
            <div className="text-[11px] font-medium uppercase tracking-wider text-slate-500">
              Активационное слово
            </div>
            <div className="font-medium text-slate-900 mt-1">
              {speech?.last_wake_word || '—'}
            </div>
          </div>
        </div>

        <div className="space-y-2">
          <label className="block text-xs font-medium text-slate-600">
            Голос диктора ({speech?.tts_engine || 'TTS'})
          </label>
          <div className="flex flex-wrap gap-2">
            {(speech?.available_voices || []).map((v) => (
              <button
                key={v.id}
                type="button"
                onClick={() => api.setVoice(v.id).then(onRefresh)}
                className={`px-3 py-2 text-xs font-medium rounded-lg border shadow-xs cursor-pointer ${
                  speech?.active_voice === v.id
                    ? 'bg-slate-900 text-white border-slate-900'
                    : 'bg-white text-slate-700 border-slate-200 hover:bg-slate-50'
                }`}
              >
                {v.label}
              </button>
            ))}
          </div>
        </div>

        <form onSubmit={handleSpeak} className="flex flex-col sm:flex-row gap-2 pt-2">
          <input
            type="text"
            value={sayText}
            onChange={(e) => setSayText(e.target.value)}
            className="flex-1 px-3 py-2 text-sm border border-slate-200 rounded-lg"
            placeholder="Введите текст для озвучки..."
          />
          <button
            type="submit"
            disabled={busy}
            className="px-4 py-2 bg-slate-900 hover:bg-slate-800 text-white text-sm font-medium rounded-lg shadow-xs cursor-pointer disabled:opacity-50"
          >
            {busy ? 'Синтез...' : 'Озвучить'}
          </button>
        </form>
        {msg && <div className="text-xs text-slate-600">{msg}</div>}
      </div>
    </div>
  );
};
