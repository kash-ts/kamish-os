import React, { useCallback, useEffect, useState } from 'react';
import { AlertCircle, Eye, EyeOff, LogOut } from 'lucide-react';
import { api } from '../api';
import type { AudioRoute, AuthUser, FullStatus, WifiNetwork } from '../types';

interface SetupWizardPageProps {
  user: AuthUser;
  status: FullStatus;
  onRefresh: () => Promise<void>;
  onPasswordChanged: () => Promise<void>;
  onComplete: () => Promise<void>;
  onLogout: () => void;
}

type WizardStep = 'auth' | 'network' | 'audio' | 'voice';

const INPUT_CLASS =
  'w-full text-xs bg-white border border-slate-200 rounded-lg px-3 py-2 text-slate-900 focus:outline-none focus:ring-2 focus:ring-slate-900/10 focus:border-slate-800';
const PRIMARY_BTN =
  'px-4 py-2 bg-slate-900 hover:bg-slate-800 disabled:opacity-50 disabled:cursor-not-allowed text-white text-xs font-medium rounded-lg transition-colors cursor-pointer';
const SECONDARY_BTN =
  'px-3.5 py-2 bg-white hover:bg-slate-50 disabled:opacity-50 disabled:cursor-not-allowed text-slate-700 border border-slate-200 text-xs font-medium rounded-lg cursor-pointer';
const LINK_BTN =
  'text-xs text-slate-600 hover:text-slate-900 underline font-medium cursor-pointer';

const isOpenNetwork = (security: string | undefined): boolean =>
  !security || /^(--|open|none)$/i.test(security.trim());

export const SetupWizardPage: React.FC<SetupWizardPageProps> = ({
  user,
  status,
  onRefresh,
  onPasswordChanged,
  onComplete,
  onLogout,
}) => {
  const [currentStep, setCurrentStep] = useState<WizardStep>(
    user.must_change_password ? 'auth' : 'network'
  );
  const [actionLoading, setActionLoading] = useState(false);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);

  // Step 1: Auth / Password
  const [newPassword, setNewPassword] = useState('');
  const [confirmPassword, setConfirmPassword] = useState('');
  const [showNewPassword, setShowNewPassword] = useState(false);
  const [showConfirmPassword, setShowConfirmPassword] = useState(false);
  const [passwordDone, setPasswordDone] = useState(!user.must_change_password);

  // Step 2: Network
  const [wifiNetworks, setWifiNetworks] = useState<WifiNetwork[]>([]);
  const [isScanningWifi, setIsScanningWifi] = useState(false);
  const [selectedSsid, setSelectedSsid] = useState('');
  const [manualSsid, setManualSsid] = useState(false);
  const [customSsid, setCustomSsid] = useState('');
  const [wifiPassword, setWifiPassword] = useState('');

  // Step 3: Audio
  const [volume, setVolume] = useState(Math.min(status.audio.volume || 60, status.audio.safe_ceiling));
  const [route, setRoute] = useState<AudioRoute>(status.audio.route);
  const [isPlayingTestTone, setIsPlayingTestTone] = useState(false);
  const [audioTested, setAudioTested] = useState(false);

  // Step 4: Voice
  const [activeVoice, setActiveVoice] = useState(status.speech.active_voice);
  const [isTestingSpeech, setIsTestingSpeech] = useState(false);
  const [voiceTested, setVoiceTested] = useState(false);

  useEffect(() => {
    setPasswordDone(!user.must_change_password);
  }, [user.must_change_password]);

  const handleScanWifi = useCallback(async () => {
    setIsScanningWifi(true);
    setErrorMessage(null);
    try {
      const res = await api.wifiScan();
      setWifiNetworks(res.networks);
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : 'Не удалось сканировать Wi-Fi сети');
    } finally {
      setIsScanningWifi(false);
    }
  }, []);

  useEffect(() => {
    if (currentStep === 'network' && status.network.available && wifiNetworks.length === 0) {
      void handleScanWifi();
    }
  }, [currentStep, status.network.available, wifiNetworks.length, handleScanWifi]);

  const handlePasswordSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setErrorMessage(null);
    if (newPassword.length < 6) {
      setErrorMessage('Пароль должен быть не короче 6 символов');
      return;
    }
    if (newPassword !== confirmPassword) {
      setErrorMessage('Пароли не совпадают');
      return;
    }
    setActionLoading(true);
    try {
      await api.changePassword('', newPassword);
      setPasswordDone(true);
      await onPasswordChanged();
      setCurrentStep('network');
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : 'Ошибка смены пароля');
    } finally {
      setActionLoading(false);
    }
  };

  const handleConnectWifi = async (e: React.FormEvent) => {
    e.preventDefault();
    const targetSsid = manualSsid ? customSsid.trim() : selectedSsid;
    if (!targetSsid) return;
    setActionLoading(true);
    setErrorMessage(null);
    try {
      await api.wifiConnect(targetSsid, wifiPassword || undefined);
      setWifiPassword('');
      await onRefresh();
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : 'Ошибка подключения к Wi-Fi');
    } finally {
      setActionLoading(false);
    }
  };

  const handleVolumeChange = async (next: number) => {
    const capped = Math.min(next, status.audio.safe_ceiling);
    setVolume(capped);
    try {
      await api.setVolume(capped);
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : 'Ошибка изменения громкости');
    }
  };

  const handleRouteChange = async (next: AudioRoute) => {
    setRoute(next);
    setAudioTested(false);
    try {
      await api.setRoute(next);
      await onRefresh();
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : 'Не удалось сменить аудиовыход');
    }
  };

  const handleAudioTest = async () => {
    setIsPlayingTestTone(true);
    setErrorMessage(null);
    try {
      await api.testTone();
      setAudioTested(true);
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : 'Ошибка воспроизведения тестового сигнала');
    } finally {
      setIsPlayingTestTone(false);
    }
  };

  const handleVoiceChange = async (voiceId: string) => {
    setActiveVoice(voiceId);
    setErrorMessage(null);
    try {
      await api.setVoice(voiceId);
      await onRefresh();
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : 'Ошибка выбора голоса');
    }
  };

  const handleVoiceTest = async () => {
    setIsTestingSpeech(true);
    setErrorMessage(null);
    try {
      await api.speak('Синтез речи работает штатно');
      setVoiceTested(true);
      await onRefresh();
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : 'Ошибка тестирования синтеза речи');
    } finally {
      setIsTestingSpeech(false);
    }
  };

  const handleCompleteSetup = async () => {
    setActionLoading(true);
    setErrorMessage(null);
    try {
      await api.completeSetup();
      await onComplete();
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : 'Ошибка завершения настройки');
      setActionLoading(false);
    }
  };

  const isAuthCompleted = passwordDone && !user.must_change_password;
  const activeConnectionLabel = (): string => {
    if (status.network.connected && status.network.ssid) {
      return `${status.network.ssid} (Wi-Fi)`;
    }
    if (status.network.ap_active) {
      return 'Kamish-Setup (Точка доступа)';
    }
    return 'Нет подключения';
  };

  const targetSsid = manualSsid ? customSsid.trim() : selectedSsid;
  const selectedNetwork = wifiNetworks.find((n) => n.ssid === selectedSsid);
  const needsPassword = manualSsid
    ? true
    : selectedNetwork
      ? !isOpenNetwork(selectedNetwork.security)
      : false;

  const isStepAccessible = (stepId: WizardStep): boolean => {
    switch (stepId) {
      case 'auth':
        return true;
      case 'network':
        return isAuthCompleted;
      case 'audio':
        return isAuthCompleted;
      case 'voice':
        return isAuthCompleted;
      default:
        return false;
    }
  };

  const stepsList: Array<{ id: WizardStep; title: string }> = [
    { id: 'auth', title: '1. Пароль' },
    { id: 'network', title: '2. Сеть' },
    { id: 'audio', title: '3. Звук' },
    { id: 'voice', title: '4. Голос' },
  ];

  return (
    <div className="min-h-screen flex flex-col">
      <header className="bg-white border-b border-slate-200/80 py-4 px-6">
        <div className="max-w-3xl mx-auto flex items-center justify-between">
          <div>
            <div className="text-[11px] font-semibold uppercase tracking-wider text-slate-400">
              Kamish OS
            </div>
            <h1 className="text-base font-semibold">
              Мастер первоначальной настройки
            </h1>
          </div>
          <button
            type="button"
            onClick={onLogout}
            className="flex items-center gap-1.5 text-xs font-medium text-slate-600 hover:text-rose-700 transition-colors cursor-pointer"
          >
            <LogOut className="w-3.5 h-3.5" />
            <span>Выход</span>
          </button>
        </div>
      </header>

      <main className="flex-1 max-w-3xl w-full mx-auto px-4 py-8">
        {errorMessage && (
          <div className="mb-4 p-3 rounded-lg bg-rose-50 border border-rose-200 text-rose-700 text-xs flex items-center gap-2">
            <AlertCircle className="w-4 h-4 shrink-0" />
            <span>{errorMessage}</span>
          </div>
        )}

        <div className="grid grid-cols-2 sm:grid-cols-4 gap-2 mb-6">
          {stepsList.map((s) => {
            const isCurrent = currentStep === s.id;
            const isAccessible = isStepAccessible(s.id);
            return (
              <button
                key={s.id}
                type="button"
                disabled={!isAccessible}
                onClick={() => {
                  setErrorMessage(null);
                  setCurrentStep(s.id);
                }}
                className={`px-3 py-3 rounded-lg border text-left text-xs font-medium transition-colors ${
                  isCurrent
                    ? 'bg-slate-900 border-slate-900 text-white cursor-default'
                    : isAccessible
                      ? 'bg-white border-slate-200/80 text-slate-700 hover:bg-slate-50 cursor-pointer'
                      : 'bg-slate-100/70 border-slate-200/60 text-slate-400 opacity-60 cursor-not-allowed'
                }`}
              >
                {s.title}
              </button>
            );
          })}
        </div>

        <div className="bg-white border border-slate-200/80 rounded-xl shadow-xs overflow-hidden">
          {currentStep === 'auth' && (
            <div>
              <div className="px-6 py-4 border-b border-slate-100">
                <h2 className="text-sm">
                  Этап 1: Пароль администратора
                </h2>
              </div>

              <div className="p-6">
                {isAuthCompleted ? (
                  <div className="flex items-center justify-between gap-4">
                    <span className="text-xs text-slate-600">
                      Пароль администратора успешно обновлён.
                    </span>
                    <button
                      type="button"
                      onClick={() => setCurrentStep('network')}
                      className={PRIMARY_BTN}
                    >
                      Далее
                    </button>
                  </div>
                ) : (
                  <form onSubmit={handlePasswordSubmit} className="space-y-4">
                    <div>
                      <label className="block text-xs font-medium text-slate-700 mb-1">
                        Новый пароль
                      </label>
                      <div className="relative">
                        <input
                          type={showNewPassword ? 'text' : 'password'}
                          value={newPassword}
                          onChange={(e) => setNewPassword(e.target.value)}
                          placeholder="Не менее 6 символов"
                          minLength={6}
                          className={`${INPUT_CLASS} pr-9`}
                          required
                        />
                        <button
                          type="button"
                          onClick={() => setShowNewPassword((v) => !v)}
                          className="absolute right-2.5 top-1/2 -translate-y-1/2 text-slate-400 hover:text-slate-600 cursor-pointer"
                          aria-label={showNewPassword ? 'Скрыть пароль' : 'Показать пароль'}
                        >
                          {showNewPassword ? (
                            <EyeOff className="w-3.5 h-3.5" />
                          ) : (
                            <Eye className="w-3.5 h-3.5" />
                          )}
                        </button>
                      </div>
                    </div>

                    <div>
                      <label className="block text-xs font-medium text-slate-700 mb-1">
                        Подтверждение нового пароля
                      </label>
                      <div className="relative">
                        <input
                          type={showConfirmPassword ? 'text' : 'password'}
                          value={confirmPassword}
                          onChange={(e) => setConfirmPassword(e.target.value)}
                          placeholder="Повторите новый пароль"
                          minLength={6}
                          className={`${INPUT_CLASS} pr-9`}
                          required
                        />
                        <button
                          type="button"
                          onClick={() => setShowConfirmPassword((v) => !v)}
                          className="absolute right-2.5 top-1/2 -translate-y-1/2 text-slate-400 hover:text-slate-600 cursor-pointer"
                          aria-label={showConfirmPassword ? 'Скрыть пароль' : 'Показать пароль'}
                        >
                          {showConfirmPassword ? (
                            <EyeOff className="w-3.5 h-3.5" />
                          ) : (
                            <Eye className="w-3.5 h-3.5" />
                          )}
                        </button>
                      </div>
                    </div>

                    <div className="pt-4 flex justify-end border-t border-slate-100">
                      <button
                        type="submit"
                        disabled={actionLoading || newPassword.length < 6}
                        className={PRIMARY_BTN}
                      >
                        {actionLoading ? 'Сохранение...' : 'Далее'}
                      </button>
                    </div>
                  </form>
                )}
              </div>
            </div>
          )}

          {currentStep === 'network' && (
            <div>
              <div className="px-6 py-4 border-b border-slate-100">
                <h2 className="text-sm">Этап 2: Сеть</h2>
              </div>

              <div className="p-6 space-y-5">
                <div className="divide-y divide-slate-100 text-xs">
                  <div className="py-2.5 flex items-center justify-between">
                    <span className="text-slate-500">IP-адрес:</span>
                    <span className="font-mono font-medium text-slate-900">
                      {status.network.ip_address || 'Не назначен'}
                    </span>
                  </div>
                  <div className="py-2.5 flex items-center justify-between">
                    <span className="text-slate-500">Активное подключение:</span>
                    <span className="font-medium text-slate-900">{activeConnectionLabel()}</span>
                  </div>
                </div>

                {!status.network.available ? (
                  <div className="p-3 bg-slate-50 border border-slate-200 rounded-lg text-xs text-slate-600">
                    Управление Wi-Fi недоступно в текущей среде (nmcli не обнаружен).
                  </div>
                ) : (
                  <form onSubmit={handleConnectWifi} className="space-y-3 pt-2">
                    <div className="flex items-center justify-between mb-1">
                      <label className="text-xs font-medium text-slate-700">Сеть Wi-Fi</label>
                      <div className="flex items-center gap-3">
                        <button
                          type="button"
                          onClick={() => {
                            setManualSsid((v) => !v);
                            setWifiPassword('');
                          }}
                          className={LINK_BTN}
                        >
                          {manualSsid ? 'Выбрать из списка' : 'Ввести SSID вручную'}
                        </button>
                        <button
                          type="button"
                          onClick={() => void handleScanWifi()}
                          disabled={isScanningWifi}
                          className={LINK_BTN}
                        >
                          {isScanningWifi ? 'Сканирование...' : 'Обновить'}
                        </button>
                      </div>
                    </div>

                    {manualSsid ? (
                      <input
                        type="text"
                        value={customSsid}
                        onChange={(e) => setCustomSsid(e.target.value)}
                        placeholder="Имя сети (SSID)"
                        className={INPUT_CLASS}
                      />
                    ) : wifiNetworks.length > 0 ? (
                      <select
                        value={selectedSsid}
                        onChange={(e) => {
                          setSelectedSsid(e.target.value);
                          setWifiPassword('');
                        }}
                        className={INPUT_CLASS}
                      >
                        <option value="">Выберите сеть</option>
                        {wifiNetworks.map((net, idx) => (
                          <option key={`${net.ssid}-${idx}`} value={net.ssid}>
                            {net.ssid} ({net.signal}%
                            {isOpenNetwork(net.security) ? ', открытая' : ''})
                          </option>
                        ))}
                      </select>
                    ) : (
                      <div className="p-3 bg-slate-50 border border-slate-200 rounded-lg text-xs text-slate-500">
                        {isScanningWifi ? 'Сканирование...' : 'Сети Wi-Fi не найдены'}
                      </div>
                    )}

                    {targetSsid && needsPassword && (
                      <div>
                        <label className="block text-xs font-medium text-slate-700 mb-1">
                          Пароль сети {targetSsid}
                        </label>
                        <input
                          type="password"
                          value={wifiPassword}
                          onChange={(e) => setWifiPassword(e.target.value)}
                          placeholder="Пароль Wi-Fi"
                          className={INPUT_CLASS}
                        />
                      </div>
                    )}

                    {targetSsid && (
                      <button type="submit" disabled={actionLoading} className={PRIMARY_BTN}>
                        {actionLoading ? 'Подключение...' : 'Подключиться'}
                      </button>
                    )}
                  </form>
                )}

                <div className="pt-4 flex justify-between items-center border-t border-slate-100">
                  <button
                    type="button"
                    onClick={() => setCurrentStep('auth')}
                    className={SECONDARY_BTN}
                  >
                    Назад
                  </button>
                  <button
                    type="button"
                    onClick={() => setCurrentStep('audio')}
                    className={PRIMARY_BTN}
                  >
                    Далее
                  </button>
                </div>
              </div>
            </div>
          )}

          {currentStep === 'audio' && (
            <div>
              <div className="px-6 py-4 border-b border-slate-100">
                <h2 className="text-sm">Этап 3: Звук</h2>
              </div>

              <div className="p-6 space-y-6">
                <div>
                  <label className="block text-xs font-medium text-slate-700 mb-1">
                    Вывод звука
                  </label>
                  <select
                    value={route}
                    onChange={(e) => void handleRouteChange(e.target.value as AudioRoute)}
                    className={INPUT_CLASS}
                  >
                    <option value="es8389_line_out">ES8389 Line Out</option>
                    <option value="bluetooth_sink">Bluetooth аудиовыход</option>
                    <option value="system_default">Системное по умолчанию</option>
                  </select>
                </div>

                <div className="space-y-4">
                  <div>
                    <div className="flex justify-between text-xs font-medium text-slate-700 mb-2">
                      <span>Громкость (потолок {status.audio.safe_ceiling}%)</span>
                      <span className="font-mono text-slate-900 tabular-nums">{volume}%</span>
                    </div>
                    <input
                      type="range"
                      min={0}
                      max={status.audio.safe_ceiling}
                      value={volume}
                      onChange={(e) => void handleVolumeChange(Number(e.target.value))}
                      className="w-full accent-slate-900 cursor-pointer"
                    />
                  </div>
                </div>

                <div className="flex items-center justify-between pt-2">
                  <span className="text-xs text-slate-600">
                    Проверка звука:{' '}
                    {audioTested ? (
                      <span className="font-medium text-slate-900">проверено</span>
                    ) : (
                      'не запускалась'
                    )}
                  </span>
                  <button
                    type="button"
                    onClick={() => void handleAudioTest()}
                    disabled={isPlayingTestTone}
                    className={SECONDARY_BTN}
                  >
                    {isPlayingTestTone ? 'Воспроизведение...' : 'Тестовый сигнал'}
                  </button>
                </div>

                <div className="pt-4 flex justify-between items-center border-t border-slate-100">
                  <button
                    type="button"
                    onClick={() => setCurrentStep('network')}
                    className={SECONDARY_BTN}
                  >
                    Назад
                  </button>
                  <button
                    type="button"
                    onClick={() => setCurrentStep('voice')}
                    className={PRIMARY_BTN}
                  >
                    Далее
                  </button>
                </div>
              </div>
            </div>
          )}

          {currentStep === 'voice' && (
            <div>
              <div className="px-6 py-4 border-b border-slate-100">
                <h2 className="text-sm">Этап 4: Голос</h2>
              </div>

              <div className="p-6 space-y-5">
                <div className="divide-y divide-slate-100 text-xs">
                  <div className="py-2.5 flex items-center justify-between">
                    <span className="text-slate-500">Микрофон:</span>
                    <span className="font-medium text-slate-900">
                      {status.speech.microphone_available ? 'обнаружен' : 'не найден'}
                    </span>
                  </div>
                  <div className="py-2.5 flex items-center justify-between">
                    <span className="text-slate-500">Распознавание речи (STT):</span>
                    <span className="font-medium text-slate-900">
                      {status.speech.stt_engine} ({status.speech.stt_ready ? 'готов' : 'требует модели'})
                    </span>
                  </div>
                  <div className="py-2.5 flex items-center justify-between">
                    <span className="text-slate-500">Синтез речи (TTS):</span>
                    <span className="font-medium text-slate-900">
                      {status.speech.tts_engine} ({status.speech.tts_ready ? 'готов' : 'оффлайн WAV'})
                    </span>
                  </div>
                </div>

                {status.speech.available_voices.length > 0 && (
                  <div>
                    <label className="block text-xs font-medium text-slate-700 mb-1">
                      Голос синтезатора
                    </label>
                    <select
                      value={activeVoice}
                      onChange={(e) => void handleVoiceChange(e.target.value)}
                      className={INPUT_CLASS}
                    >
                      {status.speech.available_voices.map((v) => (
                        <option key={v.id} value={v.id}>
                          {v.label}
                        </option>
                      ))}
                    </select>
                  </div>
                )}

                <div className="flex items-center justify-between pt-2">
                  <span className="text-xs text-slate-600">
                    Проверка синтеза речи:{' '}
                    {voiceTested ? (
                      <span className="font-medium text-slate-900">проверено</span>
                    ) : (
                      'не запускалась'
                    )}
                  </span>
                  <button
                    type="button"
                    onClick={() => void handleVoiceTest()}
                    disabled={isTestingSpeech}
                    className={SECONDARY_BTN}
                  >
                    {isTestingSpeech ? 'Синтез...' : 'Проверить'}
                  </button>
                </div>

                <div className="pt-4 flex justify-between items-center border-t border-slate-100">
                  <button
                    type="button"
                    onClick={() => setCurrentStep('audio')}
                    className={SECONDARY_BTN}
                  >
                    Назад
                  </button>
                  <button
                    type="button"
                    disabled={actionLoading || user.must_change_password}
                    onClick={() => void handleCompleteSetup()}
                    className={PRIMARY_BTN}
                  >
                    {actionLoading ? 'Завершение...' : 'Завершить'}
                  </button>
                </div>
              </div>
            </div>
          )}
        </div>
      </main>
    </div>
  );
};
