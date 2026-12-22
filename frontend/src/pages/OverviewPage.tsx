import React, { useCallback, useEffect, useMemo, useState } from 'react';
import {
  ArrowLeft,
  ArrowRight,
  Check,
  GripVertical,
  Plus,
  RotateCcw,
  Settings,
  SlidersHorizontal,
  X,
} from 'lucide-react';
import { api } from '../api';
import type { NavTab } from '../components/Layout';
import {
  createWidgetInstance,
  DASHBOARD_PRESETS,
  formatSizeLabel,
  getDefaultLayout,
  isKnownWidgetType,
  sizeToGridClasses,
  WIDGET_CATEGORY_LABELS,
  WIDGET_LIST,
  WIDGET_REGISTRY,
  type WidgetCategory,
} from '../dashboard/registry';
import { DashboardWidgetRenderer, WidgetSettingsEditor } from '../dashboard/widgets';
import type {
  Alarm,
  DashboardLayout,
  DashboardWidgetConfig,
  DashboardWidgetSize,
  DashboardWidgetType,
  FullStatus,
  RadioStation,
  Reminder,
  SmartDevice,
  SmartScene,
  SystemTimeInfo,
} from '../types';

const SMART_HOME_TYPES = new Set<DashboardWidgetType>([
  'smarthome_device',
  'smarthome_room',
  'smarthome_scenes',
  'smarthome_sensors',
  'smarthome_summary',
]);

function normalizeLayout(raw: DashboardLayout | null): DashboardLayout {
  if (!raw || !Array.isArray(raw.widgets)) {
    return getDefaultLayout();
  }
  const widgets = raw.widgets
    .filter((w) => w && typeof w.id === 'string' && isKnownWidgetType(w.type))
    .map((w, idx) => {
      const meta = WIDGET_REGISTRY[w.type];
      const size = meta.allowedSizes.includes(w.size) ? w.size : meta.defaultSize;
      return {
        ...w,
        size,
        order: typeof w.order === 'number' ? w.order : idx,
        settings: w.settings && typeof w.settings === 'object' ? w.settings : {},
      };
    })
    .sort((a, b) => a.order - b.order)
    .map((w, idx) => ({ ...w, order: idx }));

  return {
    schema_version: 1,
    preset: raw.preset ?? null,
    widgets,
  };
}

export const OverviewPage: React.FC<{
  status: FullStatus | null;
  alarms: Alarm[];
  reminders: Reminder[];
  onRefresh: () => void;
  onNavigate: (t: NavTab) => void;
}> = ({ status, alarms, reminders, onRefresh, onNavigate }) => {
  const [layout, setLayout] = useState<DashboardLayout>(() => getDefaultLayout());
  const [draft, setDraft] = useState<DashboardLayout | null>(null);
  const [editing, setEditing] = useState(false);
  const [loadingLayout, setLoadingLayout] = useState(true);
  const [saving, setSaving] = useState(false);
  const [layoutError, setLayoutError] = useState<string | null>(null);
  const [showCatalog, setShowCatalog] = useState(false);
  const [openSettingsId, setOpenSettingsId] = useState<string | null>(null);
  const [draggedId, setDraggedId] = useState<string | null>(null);

  const [devices, setDevices] = useState<SmartDevice[]>([]);
  const [scenes, setScenes] = useState<SmartScene[]>([]);
  const [radioStations, setRadioStations] = useState<RadioStation[]>([]);
  const [timeInfo, setTimeInfo] = useState<SystemTimeInfo | null>(null);

  const activeLayout = editing && draft ? draft : layout;

  const needsSmartHome = useMemo(
    () => editing || activeLayout.widgets.some((w) => SMART_HOME_TYPES.has(w.type)),
    [editing, activeLayout.widgets],
  );
  const needsRadio = useMemo(
    () => activeLayout.widgets.some((w) => w.type === 'music_player'),
    [activeLayout.widgets],
  );
  const needsTime = useMemo(
    () => activeLayout.widgets.some((w) => w.type === 'clock'),
    [activeLayout.widgets],
  );

  const fetchLayout = useCallback(async () => {
    try {
      const res = await api.dashboardLayout();
      setLayout(normalizeLayout(res.layout));
    } catch {
      setLayout(getDefaultLayout());
    } finally {
      setLoadingLayout(false);
    }
  }, []);

  const refreshSmartHome = useCallback(async () => {
    try {
      const [devRes, sceneRes] = await Promise.all([api.shDevices(), api.shScenes()]);
      setDevices(devRes.devices);
      setScenes(sceneRes.scenes);
    } catch {
      // ошибки умного дома не ломают остальной обзор
    }
  }, []);

  useEffect(() => {
    fetchLayout();
  }, [fetchLayout]);

  useEffect(() => {
    if (!needsSmartHome) return;
    refreshSmartHome();
  }, [needsSmartHome, refreshSmartHome]);

  useEffect(() => {
    if (!needsRadio) return;
    api
      .musicRadio()
      .then((res) => setRadioStations(res.stations || []))
      .catch(() => {});
  }, [needsRadio]);

  useEffect(() => {
    if (!needsTime) return;
    api
      .systemTime()
      .then((info) => setTimeInfo(info))
      .catch(() => {});
  }, [needsTime]);

  const startEditing = () => {
    setDraft(structuredClone(layout));
    setEditing(true);
    setLayoutError(null);
    setShowCatalog(false);
    setOpenSettingsId(null);
  };

  const cancelEditing = () => {
    setDraft(null);
    setEditing(false);
    setLayoutError(null);
    setShowCatalog(false);
    setOpenSettingsId(null);
  };

  const saveEditing = async () => {
    if (!draft) return;
    setSaving(true);
    setLayoutError(null);
    try {
      const payload: DashboardLayout = {
        ...draft,
        schema_version: 1,
        widgets: draft.widgets.map((w, idx) => ({ ...w, order: idx })),
      };
      const res = await api.saveDashboardLayout(payload);
      setLayout(normalizeLayout(res.layout));
      setDraft(null);
      setEditing(false);
      setShowCatalog(false);
      setOpenSettingsId(null);
    } catch (e) {
      setLayoutError(e instanceof Error ? e.message : 'Не удалось сохранить раскладку');
    } finally {
      setSaving(false);
    }
  };

  const updateDraftWidgets = (
    updater: (prev: DashboardWidgetConfig[]) => DashboardWidgetConfig[],
    preset?: string | null,
  ) => {
    setDraft((prev) => {
      if (!prev) return prev;
      return {
        ...prev,
        preset: preset !== undefined ? preset : null,
        widgets: updater(prev.widgets).map((w, idx) => ({ ...w, order: idx })),
      };
    });
  };

  const addWidget = (type: DashboardWidgetType) => {
    updateDraftWidgets((prev) => {
      if (prev.length >= 24) return prev;
      return [...prev, createWidgetInstance(type, prev.length)];
    });
    setShowCatalog(false);
  };

  const removeWidget = (id: string) => {
    updateDraftWidgets((prev) => prev.filter((w) => w.id !== id));
    if (openSettingsId === id) setOpenSettingsId(null);
  };

  const moveWidget = (index: number, delta: number) => {
    updateDraftWidgets((prev) => {
      const target = index + delta;
      if (target < 0 || target >= prev.length) return prev;
      const copy = [...prev];
      const [item] = copy.splice(index, 1);
      copy.splice(target, 0, item);
      return copy;
    });
  };

  const reorderByDrop = (fromId: string, toId: string) => {
    if (fromId === toId) return;
    updateDraftWidgets((prev) => {
      const fromIdx = prev.findIndex((w) => w.id === fromId);
      const toIdx = prev.findIndex((w) => w.id === toId);
      if (fromIdx < 0 || toIdx < 0) return prev;
      const copy = [...prev];
      const [item] = copy.splice(fromIdx, 1);
      copy.splice(toIdx, 0, item);
      return copy;
    });
  };

  const changeWidgetSize = (id: string, size: DashboardWidgetSize) => {
    updateDraftWidgets((prev) => prev.map((w) => (w.id === id ? { ...w, size } : w)));
  };

  const changeWidgetSettings = (id: string, settings: Record<string, unknown>) => {
    updateDraftWidgets((prev) => prev.map((w) => (w.id === id ? { ...w, settings } : w)));
  };

  const applyPreset = (presetId: string) => {
    const found = DASHBOARD_PRESETS.find((p) => p.id === presetId);
    if (!found) return;
    setDraft(found.build());
    setOpenSettingsId(null);
  };

  const groupedCatalog = useMemo(() => {
    const groups: Record<WidgetCategory, typeof WIDGET_LIST> = {
      smarthome: [],
      speaker: [],
      other: [],
    };
    for (const meta of WIDGET_LIST) {
      groups[meta.category].push(meta);
    }
    return groups;
  }, []);

  if (loadingLayout) {
    return <div className="text-sm text-slate-500 py-8">Загрузка обзора...</div>;
  }

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="text-xs text-slate-500">
          {editing
            ? 'Перетаскивайте карточки, меняйте размер и добавляйте виджеты.'
            : activeLayout.widgets.length === 0
              ? 'Обзор пуст — нажмите «Настроить», чтобы добавить виджеты.'
              : ''}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {!editing ? (
            <button
              type="button"
              onClick={startEditing}
              className="px-3 py-1.5 text-xs font-medium bg-white border border-slate-200 rounded-lg hover:bg-slate-50 text-slate-700 flex items-center gap-1.5 cursor-pointer"
            >
              <SlidersHorizontal className="w-3.5 h-3.5" />
              <span>Настроить</span>
            </button>
          ) : (
            <>
              <button
                type="button"
                onClick={() => setShowCatalog((v) => !v)}
                className="px-3 py-1.5 text-xs font-medium bg-white border border-slate-200 rounded-lg hover:bg-slate-50 text-slate-800 flex items-center gap-1.5 cursor-pointer"
              >
                <Plus className="w-3.5 h-3.5" />
                <span>Добавить виджет</span>
              </button>

              <select
                value={draft?.preset || ''}
                onChange={(e) => {
                  if (e.target.value) applyPreset(e.target.value);
                }}
                aria-label="Пресет обзора"
                className="px-2.5 py-1.5 text-xs bg-white border border-slate-200 rounded-lg text-slate-700"
              >
                <option value="">Пресет...</option>
                {DASHBOARD_PRESETS.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.label}
                  </option>
                ))}
              </select>

              <button
                type="button"
                onClick={() => applyPreset('smarthome')}
                title="Сбросить к пресету Умный дом"
                className="px-2.5 py-1.5 text-xs font-medium bg-white border border-slate-200 rounded-lg hover:bg-slate-50 text-slate-600 flex items-center gap-1 cursor-pointer"
              >
                <RotateCcw className="w-3.5 h-3.5" />
                <span className="hidden sm:inline">Сброс</span>
              </button>

              <button
                type="button"
                onClick={cancelEditing}
                disabled={saving}
                className="px-3 py-1.5 text-xs font-medium bg-white border border-slate-200 rounded-lg hover:bg-slate-50 text-slate-600 cursor-pointer disabled:opacity-50"
              >
                Отмена
              </button>

              <button
                type="button"
                onClick={saveEditing}
                disabled={saving}
                className="px-3 py-1.5 text-xs font-medium bg-slate-900 hover:bg-slate-800 text-white rounded-lg flex items-center gap-1.5 cursor-pointer disabled:opacity-50"
              >
                <Check className="w-3.5 h-3.5" />
                <span>{saving ? 'Сохранение...' : 'Готово'}</span>
              </button>
            </>
          )}
        </div>
      </div>

      {layoutError && (
        <div className="text-xs text-rose-700 bg-rose-50 border border-rose-200 rounded-lg px-3 py-2">
          {layoutError}
        </div>
      )}

      {editing && showCatalog && (
        <div className="bg-white border border-slate-200 rounded-xl p-4 space-y-4">
          <div className="flex items-center justify-between">
            <div className="text-sm font-semibold text-slate-900">Каталог виджетов</div>
            <button
              type="button"
              onClick={() => setShowCatalog(false)}
              className="p-1 text-slate-500 hover:text-slate-800 cursor-pointer"
              aria-label="Закрыть каталог"
            >
              <X className="w-4 h-4" />
            </button>
          </div>
          {(['smarthome', 'speaker', 'other'] as WidgetCategory[]).map((cat) => (
            <div key={cat} className="space-y-2">
              <div className="text-[11px] font-medium uppercase tracking-wider text-slate-500">
                {WIDGET_CATEGORY_LABELS[cat]}
              </div>
              <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-2">
                {groupedCatalog[cat].map((meta) => (
                  <button
                    key={meta.type}
                    type="button"
                    onClick={() => addWidget(meta.type)}
                    className="text-left p-3 rounded-lg border border-slate-200 bg-slate-50 hover:bg-slate-100 cursor-pointer space-y-1"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-xs font-semibold text-slate-900">{meta.title}</span>
                      <span className="text-[11px] font-mono text-slate-500">
                        {formatSizeLabel(meta.defaultSize)}
                      </span>
                    </div>
                    <div className="text-[11px] text-slate-600">{meta.description}</div>
                  </button>
                ))}
              </div>
            </div>
          ))}
        </div>
      )}

      {activeLayout.widgets.length === 0 ? (
        <div className="bg-white border border-slate-200 rounded-xl p-8 text-center space-y-3">
          <div className="text-sm font-medium text-slate-800">На странице нет виджетов</div>
          <div className="flex items-center justify-center gap-2">
            {!editing ? (
              <button
                type="button"
                onClick={startEditing}
                className="px-3 py-2 text-xs font-medium bg-slate-900 text-white rounded-lg cursor-pointer"
              >
                Настроить обзор
              </button>
            ) : (
              <>
                <button
                  type="button"
                  onClick={() => setShowCatalog(true)}
                  className="px-3 py-2 text-xs font-medium bg-slate-900 text-white rounded-lg cursor-pointer"
                >
                  Добавить виджет
                </button>
                <button
                  type="button"
                  onClick={() => applyPreset('smarthome')}
                  className="px-3 py-2 text-xs font-medium border border-slate-200 rounded-lg text-slate-700 cursor-pointer"
                >
                  Применить «Умный дом»
                </button>
              </>
            )}
          </div>
        </div>
      ) : (
        <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-4 grid-flow-row-dense">
          {activeLayout.widgets.map((widget, index) => {
            const meta = WIDGET_REGISTRY[widget.type];
            const isDragging = draggedId === widget.id;
            const settingsOpen = editing && openSettingsId === widget.id;

            return (
              <div
                key={widget.id}
                draggable={editing}
                onDragStart={() => editing && setDraggedId(widget.id)}
                onDragEnd={() => setDraggedId(null)}
                onDragOver={(e) => {
                  if (editing) e.preventDefault();
                }}
                onDrop={(e) => {
                  e.preventDefault();
                  if (editing && draggedId) {
                    reorderByDrop(draggedId, widget.id);
                    setDraggedId(null);
                  }
                }}
                className={`${sizeToGridClasses(widget.size)} bg-white border rounded-xl p-4 shadow-xs flex flex-col gap-3 transition-opacity ${
                  editing ? 'border-slate-300 border-dashed' : 'border-slate-200'
                } ${isDragging ? 'opacity-50' : ''}`}
              >
                {editing && (
                  <div className="flex flex-wrap items-center justify-between gap-2 pb-2 border-b border-slate-100">
                    <div className="flex items-center gap-1.5 min-w-0">
                      <GripVertical className="w-4 h-4 text-slate-400 shrink-0 cursor-grab" />
                      <span className="text-[11px] font-medium text-slate-700 truncate">
                        {meta.title}
                      </span>
                    </div>
                    <div className="flex items-center gap-1">
                      <button
                        type="button"
                        disabled={index === 0}
                        onClick={() => moveWidget(index, -1)}
                        aria-label="Переместить влево"
                        className="p-1 text-slate-500 hover:text-slate-900 disabled:opacity-30 cursor-pointer"
                      >
                        <ArrowLeft className="w-3.5 h-3.5" />
                      </button>
                      <button
                        type="button"
                        disabled={index === activeLayout.widgets.length - 1}
                        onClick={() => moveWidget(index, 1)}
                        aria-label="Переместить вправо"
                        className="p-1 text-slate-500 hover:text-slate-900 disabled:opacity-30 cursor-pointer"
                      >
                        <ArrowRight className="w-3.5 h-3.5" />
                      </button>
                      {meta.allowedSizes.length > 1 && (
                        <select
                          value={widget.size}
                          onChange={(e) =>
                            changeWidgetSize(widget.id, e.target.value as DashboardWidgetSize)
                          }
                          aria-label="Размер виджета"
                          className="text-[11px] font-mono border border-slate-200 rounded px-1 py-0.5 bg-white text-slate-700"
                        >
                          {meta.allowedSizes.map((s) => (
                            <option key={s} value={s}>
                              {formatSizeLabel(s)}
                            </option>
                          ))}
                        </select>
                      )}
                      {meta.configurable && (
                        <button
                          type="button"
                          onClick={() =>
                            setOpenSettingsId((prev) => (prev === widget.id ? null : widget.id))
                          }
                          aria-label="Настройки виджета"
                          className={`p-1 rounded cursor-pointer ${
                            settingsOpen
                              ? 'bg-slate-900 text-white'
                              : 'text-slate-500 hover:text-slate-900'
                          }`}
                        >
                          <Settings className="w-3.5 h-3.5" />
                        </button>
                      )}
                      <button
                        type="button"
                        onClick={() => removeWidget(widget.id)}
                        aria-label="Удалить виджет"
                        className="p-1 text-slate-500 hover:text-rose-600 cursor-pointer"
                      >
                        <X className="w-3.5 h-3.5" />
                      </button>
                    </div>
                  </div>
                )}

                {settingsOpen ? (
                  <WidgetSettingsEditor
                    widget={widget}
                    devices={devices}
                    scenes={scenes}
                    onChange={(next) => changeWidgetSettings(widget.id, next)}
                  />
                ) : (
                  <div className="flex-1 min-w-0">
                    <DashboardWidgetRenderer
                      widget={widget}
                      status={status}
                      alarms={alarms}
                      reminders={reminders}
                      devices={devices}
                      scenes={scenes}
                      radioStations={radioStations}
                      timeInfo={timeInfo}
                      onRefresh={onRefresh}
                      onRefreshSmartHome={refreshSmartHome}
                      onNavigate={onNavigate}
                    />
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
};
