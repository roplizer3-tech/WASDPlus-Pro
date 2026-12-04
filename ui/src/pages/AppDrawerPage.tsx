import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { AppWindow, MonitorPlay, RefreshCw, Search } from 'lucide-react';
import { useAppStore } from '../stores/appStore';
import type { AndroidAppEntry } from '../types/wasd';

export function AppDrawerPage() {
  const { selectedSerial, devices, startSession, showToast } = useAppStore();
  const serial = selectedSerial ?? devices[0]?.serial ?? null;

  const [apps, setApps] = useState<AndroidAppEntry[]>([]);
  const [search, setSearch] = useState('');
  const [showSystem, setShowSystem] = useState(false);
  const [loading, setLoading] = useState(false);

  const loadApps = async () => {
    if (!serial) return;
    setLoading(true);
    try {
      const list = await invoke<AndroidAppEntry[]>('list_apps', { serial });
      setApps(list);
    } catch (e) {
      showToast(String(e));
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    loadApps();
  }, [serial]);

  const filtered = apps.filter((a) => {
    if (!showSystem && a.system) return false;
    const q = search.trim().toLowerCase();
    if (!q) return true;
    return a.label.toLowerCase().includes(q) || a.packageName.toLowerCase().includes(q);
  });

  return (
    <div className="h-full flex flex-col p-6 gap-4 overflow-hidden">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-xl font-bold flex items-center gap-2">
            <AppWindow className="w-5 h-5 text-cyan-400" />
            مشغّل تطبيقات وألعاب الهاتف (App Drawer)
          </h2>
          <p className="text-xs text-slate-400">تشغيل التطبيق على الهاتف أو في شاشة افتراضية مستقلة (Virtual Display)</p>
        </div>
        <div className="flex items-center gap-2">
          <div className="relative">
            <Search className="w-4 h-4 text-slate-400 absolute top-2.5 start-3" />
            <input
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder="بحث / Search apps..."
              className="ps-9 pe-3 py-2 rounded-xl bg-white/5 border border-white/10 text-xs w-56 focus:outline-none focus:border-cyan-400"
            />
          </div>
          <label className="text-xs text-slate-300 flex items-center gap-1.5 px-2">
            <input type="checkbox" checked={showSystem} onChange={(e) => setShowSystem(e.target.checked)} />
            تطبيقات النظام
          </label>
          <button
            onClick={loadApps}
            className="px-3 py-2 rounded-xl text-xs font-semibold bg-white/5 hover:bg-white/10 border border-white/10 flex items-center gap-1.5 cursor-pointer"
          >
            <RefreshCw className={`w-3.5 h-3.5 ${loading ? 'animate-spin' : ''}`} />
            تحديث
          </button>
        </div>
      </div>

      <div className="flex-1 overflow-y-auto grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-6 gap-3 content-start">
        {filtered.map((app) => (
          <div key={app.packageName} className="esports-card p-3 flex flex-col items-center text-center gap-2">
            {app.iconBase64 ? (
              <img src={`data:image/png;base64,${app.iconBase64}`} alt="" className="w-12 h-12 rounded-xl" />
            ) : (
              <div className="w-12 h-12 rounded-xl bg-cyan-500/15 border border-cyan-500/30 flex items-center justify-center font-bold text-cyan-300">
                {app.label.slice(0, 2).toUpperCase()}
              </div>
            )}
            <div className="text-xs font-bold line-clamp-1">{app.label}</div>
            <div className="text-[10px] text-slate-500 font-mono line-clamp-1">{app.packageName}</div>
            <div className="flex gap-1.5 w-full mt-auto pt-1">
              <button
                onClick={async () => {
                  if (!serial) return;
                  await invoke('launch_app', { serial, packageName: app.packageName });
                  await startSession('gaming');
                }}
                className="flex-1 py-1.5 rounded-lg text-[11px] font-bold bg-cyan-500/20 hover:bg-cyan-500/30 text-cyan-200 cursor-pointer"
              >
                تشغيل
              </button>
              <button
                onClick={async () => {
                  if (!serial) return;
                  await startSession('virtual_display');
                  setTimeout(() => invoke('launch_app', { serial, packageName: app.packageName }), 1200);
                }}
                className="p-1.5 rounded-lg bg-white/5 hover:bg-white/10 text-emerald-300 cursor-pointer"
                title="Virtual Display"
              >
                <MonitorPlay className="w-3.5 h-3.5" />
              </button>
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}
