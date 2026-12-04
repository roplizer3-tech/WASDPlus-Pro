import { useEffect } from 'react';
import { listen } from '@tauri-apps/api/event';
import {
  AppWindow,
  Film,
  FolderOpen,
  Gamepad2,
  Settings,
  Smartphone,
} from 'lucide-react';
import { useAppStore, type NavTab } from './stores/appStore';
import { getStrings } from './i18n/strings';
import { HubPage } from './pages/HubPage';
import { GamingViewport } from './pages/GamingViewport';
import { AppDrawerPage } from './pages/AppDrawerPage';
import { FileExplorerPage } from './pages/FileExplorerPage';
import { RecordingsPage } from './pages/RecordingsPage';
import { SettingsPage } from './pages/SettingsPage';
import type { MicTelemetry, VideoTelemetry } from './types/wasd';

export function App() {
  const {
    activeTab,
    setActiveTab,
    sessionActive,
    fullscreen,
    prefs,
    toast,
    bootstrap,
    setVideoTelemetry,
    setMicTelemetry,
    pushLog,
    stopSession,
    showToast,
  } = useAppStore();

  const t = getStrings(prefs.language);

  useEffect(() => {
    document.documentElement.setAttribute('data-theme', prefs.theme);
    document.documentElement.dir = prefs.language === 'ar' ? 'rtl' : 'ltr';
  }, [prefs.theme, prefs.language]);

  useEffect(() => {
    bootstrap();

    const u1 = listen<VideoTelemetry>('video-telemetry', (e) => setVideoTelemetry(e.payload));
    const u2 = listen<MicTelemetry>('mic-telemetry', (e) => setMicTelemetry(e.payload));
    const u3 = listen<string>('session-log', (e) => pushLog(e.payload));
    const u4 = listen<string>('session-closed', (e) => {
      if (e.payload) pushLog(`Session closed: ${e.payload}`);
      stopSession();
    });
    const u5 = listen<string>('phone-clipboard', async (e) => {
      const st = useAppStore.getState();
      if (!st.prefs.stream.clipboardSync || !e.payload) return;
      try {
        await navigator.clipboard.writeText(e.payload);
        showToast(getStrings(st.prefs.language).syncClipboardAuto);
      } catch {}
    });

    return () => {
      u1.then((f) => f());
      u2.then((f) => f());
      u3.then((f) => f());
      u4.then((f) => f());
      u5.then((f) => f());
    };
  }, []);

  const navItems: { id: NavTab; label: string; icon: typeof Smartphone }[] = [
    { id: 'hub', label: t.navHub, icon: Smartphone },
    { id: 'viewport', label: t.navViewport, icon: Gamepad2 },
    { id: 'apps', label: t.navApps, icon: AppWindow },
    { id: 'files', label: t.navFiles, icon: FolderOpen },
    { id: 'recordings', label: t.navRecordings, icon: Film },
    { id: 'settings', label: t.navSettings, icon: Settings },
  ];

  return (
    <div className="h-screen w-screen flex overflow-hidden bg-[var(--bg-canvas)] text-[var(--text-primary)]">
      {/* Compact Modern 2026 Navigation Rail */}
      {!fullscreen && (
        <aside className="w-20 glass-panel border-e border-white/10 flex flex-col items-center py-4 gap-3 shrink-0">
          <div
            className="w-11 h-11 rounded-2xl flex items-center justify-center font-black text-xs text-slate-950 shadow-lg shadow-cyan-500/25"
            style={{ background: 'linear-gradient(135deg, var(--accent-primary), var(--accent-emerald))' }}
          >
            W+
          </div>

          <nav className="flex-1 flex flex-col gap-1.5 w-full px-2 mt-2">
            {navItems.map((item) => {
              const Icon = item.icon;
              const active = activeTab === item.id;
              const disabled = item.id === 'viewport' && !sessionActive;
              return (
                <button
                  key={item.id}
                  disabled={disabled}
                  onClick={() => setActiveTab(item.id)}
                  className={`py-2.5 px-1 rounded-xl flex flex-col items-center gap-1 text-[10.5px] font-semibold transition-all cursor-pointer disabled:opacity-30 ${
                    active
                      ? 'bg-cyan-500/15 text-cyan-300 border border-cyan-400/30'
                      : 'text-slate-400 hover:bg-white/5 hover:text-white'
                  }`}
                >
                  <Icon className="w-4 h-4" />
                  <span className="truncate max-w-full">{item.label}</span>
                </button>
              );
            })}
          </nav>
        </aside>
      )}

      {/* Main Content */}
      <main className="flex-1 min-w-0 h-full overflow-hidden relative">
        {activeTab === 'hub' && <HubPage />}
        {activeTab === 'viewport' && <GamingViewport />}
        {activeTab === 'apps' && <AppDrawerPage />}
        {activeTab === 'files' && <FileExplorerPage />}
        {activeTab === 'recordings' && <RecordingsPage />}
        {activeTab === 'settings' && <SettingsPage />}

        {toast && (
          <div className="fixed bottom-5 end-5 z-50 px-4 py-2.5 rounded-xl bg-slate-900/95 border border-cyan-400/50 text-xs font-semibold text-cyan-200 shadow-xl">
            {toast}
          </div>
        )}
      </main>
    </div>
  );
}
