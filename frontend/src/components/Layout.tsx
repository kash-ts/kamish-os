import React, { useState } from 'react';
import { ChevronDown, X } from 'lucide-react';
import type { FullStatus } from '../types';
import {
  NAV_GROUPS,
  PLUGINS_CATALOG_META,
  type NavGroup,
  type NavLeaf,
  type NavTab,
} from './navConfig';

export type { NavTab } from './navConfig';

interface PluginNavItem {
  id: string;
  name: string;
  description?: string;
}

interface LayoutProps {
  tab: NavTab;
  onTab: (t: NavTab) => void;
  status: FullStatus | null;
  installedPlugins?: PluginNavItem[];
  onLogout: () => void;
  children: React.ReactNode;
}

const ITEM_BASE =
  'w-full flex items-center gap-3 px-3 py-2.5 text-[14px] font-medium rounded-xl transition-colors cursor-pointer text-left';
const ITEM_ACTIVE = 'bg-slate-900 text-white';
const ITEM_IDLE = 'text-slate-600 hover:bg-slate-900/5 hover:text-slate-900';

const MOBILE_TABS: Array<{ tab: NavTab; label: string }> = [
  { tab: 'overview', label: 'Главная' },
  { tab: 'smarthome_devices', label: 'Дом' },
  { tab: 'music_player', label: 'Музыка' },
  { tab: 'voice', label: 'Голос' },
];

export const Layout: React.FC<LayoutProps> = ({
  tab,
  onTab,
  installedPlugins = [],
  onLogout,
  children,
}) => {
  const [mobileOpen, setMobileOpen] = useState(false);

  const pluginLeaves: NavLeaf[] = [
    PLUGINS_CATALOG_META,
    ...installedPlugins.map((p) => ({
      id: `plugin:${p.id}` as NavTab,
      label: p.name,
      subtitle: p.description || 'Конфигурация плагина',
    })),
  ];
  const groups: NavGroup[] = [
    ...NAV_GROUPS,
    { key: 'plugins', label: 'Плагины', items: pluginLeaves },
  ];

  const isGroupActive = (g: NavGroup) => g.items.some((i) => i.id === tab);
  const [openKeys, setOpenKeys] = useState<Set<string>>(
    () => new Set(groups.filter(isGroupActive).map((g) => g.key)),
  );
  const toggle = (key: string) =>
    setOpenKeys((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });

  const go = (t: NavTab) => {
    onTab(t);
    setMobileOpen(false);
  };

  const activeLeaf =
    groups.flatMap((g) => g.items).find((i) => i.id === tab) ?? NAV_GROUPS[0].items[0];

  return (
    <div className="min-h-screen flex">
      {mobileOpen && (
        <div
          className="fixed inset-0 bg-slate-900/40 z-40 lg:hidden"
          onClick={() => setMobileOpen(false)}
        />
      )}

      <aside
        className={`fixed top-0 bottom-0 left-0 z-50 w-72 bg-white lg:bg-transparent flex flex-col transition-transform lg:translate-x-0 ${
          mobileOpen ? 'translate-x-0' : '-translate-x-full'
        }`}
      >
        <div className="h-20 px-6 flex items-center justify-between">
          <div className="flex items-center gap-3">
            <span className="font-bold text-lg tracking-tight text-slate-900">Kamish</span>
          </div>
          <button
            type="button"
            onClick={() => setMobileOpen(false)}
            className="lg:hidden p-2 text-slate-500 hover:text-slate-900 rounded-xl"
            aria-label="Закрыть меню"
          >
            <X className="w-5 h-5" />
          </button>
        </div>

        <nav className="flex-1 px-4 pb-4 space-y-1 overflow-y-auto">
          {groups.map((g) => {
            if (g.single) {
              const active = tab === g.single;
              return (
                <button
                  key={g.key}
                  type="button"
                  onClick={() => go(g.single as NavTab)}
                  className={`${ITEM_BASE} ${active ? ITEM_ACTIVE : ITEM_IDLE}`}
                >
                  <span>{g.label}</span>
                </button>
              );
            }
            const open = openKeys.has(g.key);
            const groupActive = isGroupActive(g);
            return (
              <div key={g.key}>
                <button
                  type="button"
                  onClick={() => toggle(g.key)}
                  aria-expanded={open}
                  className={`${ITEM_BASE} ${groupActive && !open ? 'text-slate-900' : ITEM_IDLE}`}
                >
                  <span className="flex-1">{g.label}</span>
                  <ChevronDown
                    className={`w-4 h-4 text-slate-400 transition-transform ${open ? 'rotate-180' : ''}`}
                  />
                </button>
                {open && (
                  <div className="mt-1 mb-1 ml-5 pl-3 border-l border-slate-200 space-y-0.5">
                    {g.items.map((sub) => (
                      <button
                        key={sub.id}
                        type="button"
                        onClick={() => go(sub.id)}
                        className={`${ITEM_BASE} !py-2 !text-[13px] ${
                          tab === sub.id ? ITEM_ACTIVE : ITEM_IDLE
                        }`}
                      >
                        <span className="truncate">{sub.label}</span>
                      </button>
                    ))}
                  </div>
                )}
              </div>
            );
          })}
        </nav>

        <div className="p-4">
          <button
            type="button"
            onClick={onLogout}
            className={`${ITEM_BASE} text-slate-500 hover:text-rose-700 hover:bg-rose-50`}
          >
            <span>Выйти</span>
          </button>
        </div>
      </aside>

      <div className="flex-1 lg:pl-72 flex flex-col min-w-0">
        <header className="lg:hidden h-14 bg-slate-50 px-4 flex items-center justify-center sticky top-0 z-30">
          <span className="text-[15px] font-semibold text-slate-900 truncate">
            {activeLeaf.label}
          </span>
        </header>

        <main className="flex-1 px-4 pt-2 pb-28 sm:px-8 lg:pt-8 lg:pb-10 max-w-6xl w-full mx-auto space-y-6">
          {children}
        </main>
      </div>

      <nav
        className="lg:hidden fixed bottom-0 inset-x-0 z-30 bg-white border-t border-slate-200 grid grid-cols-5 pb-[env(safe-area-inset-bottom)]"
        aria-label="Основная навигация"
      >
        {MOBILE_TABS.map(({ tab: t, label }) => {
          const group = NAV_GROUPS.find((g) => g.items.some((i) => i.id === t));
          const active = group ? isGroupActive(group) : tab === t;
          return (
            <button
              key={t}
              type="button"
              onClick={() => go(t)}
              className={`flex flex-col items-center justify-center py-3.5 text-[12px] font-medium cursor-pointer ${
                active ? 'text-slate-900' : 'text-slate-400'
              }`}
            >
              {label}
            </button>
          );
        })}
        <button
          type="button"
          onClick={() => setMobileOpen(true)}
          className="flex flex-col items-center justify-center py-3.5 text-[12px] font-medium text-slate-400 cursor-pointer"
        >
          Ещё
        </button>
      </nav>
    </div>
  );
};
