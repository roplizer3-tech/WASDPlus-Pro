import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { motion } from 'framer-motion';
import {
  BatteryCharging,
  Camera,
  Gamepad2,
  Laptop,
  MonitorSmartphone,
  RefreshCw,
  Smartphone,
  Terminal,
  Wifi,
  Zap,
} from 'lucide-react';
import { useAppStore } from '../stores/appStore';
import { getStrings } from '../i18n/strings';

export function HubPage() {
  const {
    devices,
    selectedSerial,
    setSelectedSerial,
    refreshDevices,
    startSession,
    sessionStarting,
    sessionActive,
    companionStatus,
    autoEnsureCompanion,
    prefs,
    profiles,
    savePreferences,
    logs,
    showToast,
    pushLog,
  } = useAppStore();

  const t = getStrings(prefs.language);
  const [wifiModal, setWifiModal] = useState(false);
  const [pairAddr, setPairAddr] = useState('192.168.1.');
  const [pairCode, setPairCode] = useState('');
  const [connectAddr, setConnectAddr] = useState('192.168.1.:5555');
  const [showLogs, setShowLogs] = useState(false);
  const [busyWifi, setBusyWifi] = useState(false);

  const selectedDev = devices.find((d) => d.serial === selectedSerial) ?? devices[0] ?? null;

  useEffect(() => {
    if (sessionActive) return;
    const id = setInterval(() => {
      void refreshDevices();
    }, 3000);
    return () => clearInterval(id);
  }, [sessionActive, refreshDevices]);

  const handleEnableWifi = async () => {
    if (!selectedDev) return;
    setBusyWifi(true);
    try {
      const ep = await invoke<string>('enable_wifi_adb', { serial: selectedDev.serial });
      showToast(`Wi-Fi Ready: ${ep}`);
      pushLog(`Wi-Fi ADB enabled at ${ep}`);
      await refreshDevices();
    } catch (e) {
      showToast(String(e));
    } finally {
      setBusyWifi(false);
    }
  };

  const handlePair = async () => {
    try {
      const msg = await invoke<string>('pair_wireless', { address: pairAddr, code: pairCode });
      showToast(msg);
      setWifiModal(false);
      await refreshDevices();
    } catch (e) {
      showToast(String(e));
    }
  };

  const handleConnectIp = async () => {
    try {
      const msg = await invoke<string>('connect_wifi', { address: connectAddr });
      showToast(msg);
      setWifiModal(false);
      await refreshDevices();
    } catch (e) {
      showToast(String(e));
    }
  };

  return (
    <div className="h-full overflow-y-auto p-6 space-y-6">
      {/* Hero Banner */}
      <motion.div
        initial={{ opacity: 0, y: 10 }}
        animate={{ opacity: 1, y: 0 }}
        className="esports-card p-6 relative overflow-hidden"
      >
        <div
          className="absolute inset-0 pointer-events-none opacity-25"
          style={{
            background:
              'radial-gradient(circle at 15% 20%, var(--accent-primary), transparent 45%), radial-gradient(circle at 85% 80%, var(--accent-emerald), transparent 40%)',
          }}
        />
        <div className="relative flex flex-wrap items-center justify-between gap-4">
          <div className="space-y-1.5">
            <div className="inline-flex items-center gap-2 px-3 py-1 rounded-full text-xs font-bold bg-cyan-500/15 text-cyan-300 border border-cyan-400/30">
              <Zap className="w-3.5 h-3.5" />
              {t.edition}
            </div>
            <h1 className="text-2xl font-extrabold tracking-tight">{t.heroTitle}</h1>
            <p className="text-sm text-slate-400 max-w-2xl">{t.heroDesc}</p>
          </div>
          <div className="flex items-center gap-2">
            <button
              onClick={() => setWifiModal(true)}
              className="px-3.5 py-2 rounded-xl text-xs font-semibold bg-white/5 hover:bg-white/10 border border-white/10 flex items-center gap-2 cursor-pointer"
            >
              <Wifi className="w-4 h-4 text-cyan-400" />
              {t.pairWifi}
            </button>
            <button
              onClick={refreshDevices}
              className="px-3.5 py-2 rounded-xl text-xs font-semibold bg-white/5 hover:bg-white/10 border border-white/10 flex items-center gap-2 cursor-pointer"
            >
              <RefreshCw className="w-4 h-4 text-emerald-400" />
              {t.refresh}
            </button>
          </div>
        </div>
      </motion.div>

      <div className="grid grid-cols-1 lg:grid-cols-12 gap-6">
        {/* Connected Devices */}
        <div className="lg:col-span-7 space-y-4">
          <div className="flex items-center justify-between">
            <h2 className="text-base font-bold flex items-center gap-2">
              <Smartphone className="w-5 h-5 text-cyan-400" />
              {t.connectedDevices} ({devices.length})
            </h2>
            {selectedDev && selectedDev.connection === 'usb' && (
              <button
                onClick={handleEnableWifi}
                disabled={busyWifi}
                className="px-3 py-1.5 rounded-lg text-xs font-semibold bg-emerald-500/15 hover:bg-emerald-500/25 text-emerald-300 border border-emerald-500/30 cursor-pointer disabled:opacity-50"
              >
                {t.enableWifi}
              </button>
            )}
          </div>

          {devices.length === 0 ? (
            <div className="esports-card p-8 text-center space-y-3">
              <MonitorSmartphone className="w-10 h-10 mx-auto text-slate-500" />
              <p className="text-sm text-slate-400">{t.noDevices}</p>
            </div>
          ) : (
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
              {devices.map((dev) => {
                const selected = selectedDev?.serial === dev.serial;
                return (
                  <button
                    key={dev.serial}
                    onClick={() => setSelectedSerial(dev.serial)}
                    className={`esports-card p-4 text-start cursor-pointer transition-all ${
                      selected ? 'ring-2 ring-cyan-400 bg-cyan-500/5' : ''
                    }`}
                  >
                    <div className="flex items-start justify-between gap-2">
                      <div>
                        <div className="font-bold text-base">{dev.model}</div>
                        <div className="text-xs text-slate-400 font-mono">{dev.serial}</div>
                      </div>
                      <span
                        className={`px-2 py-0.5 rounded-md text-[11px] font-bold uppercase ${
                          dev.connection === 'wifi'
                            ? 'bg-cyan-500/20 text-cyan-300'
                            : 'bg-emerald-500/20 text-emerald-300'
                        }`}
                      >
                        {dev.connection}
                      </span>
                    </div>

                    <div className="mt-4 flex flex-wrap items-center gap-3 text-xs text-slate-300">
                      <span>Android {dev.androidVersion}</span>
                      <span>•</span>
                      <span>
                        {dev.width}×{dev.height}
                      </span>
                      <span>•</span>
                      <span className="inline-flex items-center gap-1 text-emerald-400 font-semibold">
                        <BatteryCharging className="w-3.5 h-3.5" />
                        {dev.batteryLevel >= 0 ? `${dev.batteryLevel}%` : '--'}
                      </span>
                    </div>

                    <div className="mt-2.5 flex items-center justify-between gap-2 text-[11px]">
                      {companionStatus[dev.serial] === 'ready' || dev.companionInstalled ? (
                        <span className="px-2 py-0.5 rounded-md bg-emerald-500/15 text-emerald-300 font-semibold">
                          Companion v2 ✓
                        </span>
                      ) : companionStatus[dev.serial] === 'installing' ? (
                        <span className="px-2 py-0.5 rounded-md bg-cyan-500/15 text-cyan-300 font-semibold animate-pulse">
                          جاري التثبيت التلقائي...
                        </span>
                      ) : companionStatus[dev.serial] === 'restricted' ? (
                        <span
                          onClick={(e) => {
                            e.stopPropagation();
                            void autoEnsureCompanion(dev.serial, true);
                          }}
                          className="px-2 py-0.5 rounded-md bg-amber-500/20 text-amber-300 font-semibold underline cursor-pointer"
                          title="فعّل Install via USB في خيارات المطور واضغط لإعادة المحاولة"
                        >
                          فعّل Install via USB ↻
                        </span>
                      ) : (
                        <span
                          onClick={(e) => {
                            e.stopPropagation();
                            void autoEnsureCompanion(dev.serial, true);
                          }}
                          className="px-2 py-0.5 rounded-md bg-white/10 text-slate-300 hover:text-cyan-300 cursor-pointer"
                        >
                          تثبيت Companion ↻
                        </span>
                      )}
                    </div>
                  </button>
                );
              })}
            </div>
          )}
        </div>

        {/* Launch Control Deck */}
        <div className="lg:col-span-5 space-y-4">
          <div className="esports-card p-5 space-y-4">
            <div className="space-y-1.5">
              <label className="text-xs font-bold text-slate-400 uppercase tracking-wider">
                Game Keymap Profile
              </label>
              <select
                value={prefs.selectedProfileId}
                onChange={(e) => savePreferences({ ...prefs, selectedProfileId: e.target.value })}
                className="w-full px-3 py-2.5 rounded-xl bg-black/40 border border-white/15 text-sm font-semibold focus:outline-none focus:border-cyan-400"
              >
                {profiles.map((p) => (
                  <option key={p.id} value={p.id} className="bg-slate-900">
                    {p.name}
                  </option>
                ))}
              </select>
            </div>

            <div className="space-y-2.5 pt-1">
              <button
                onClick={() => startSession('gaming')}
                disabled={!selectedDev || sessionStarting}
                className="w-full py-3.5 px-4 rounded-xl font-bold text-sm text-slate-950 flex items-center justify-center gap-2.5 cursor-pointer disabled:opacity-40 shadow-lg shadow-cyan-500/20"
                style={{
                  background: 'linear-gradient(135deg, var(--accent-primary), var(--accent-emerald))',
                }}
              >
                <Gamepad2 className="w-5 h-5" />
                {sessionStarting ? 'جارٍ الاتصال...' : t.launchGaming}
              </button>

              <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
                <button
                  onClick={() => startSession('normal')}
                  disabled={!selectedDev || sessionStarting}
                  className="py-2.5 px-3 rounded-xl text-xs font-semibold bg-white/5 hover:bg-white/10 border border-white/10 flex items-center justify-center gap-2 cursor-pointer disabled:opacity-40"
                >
                  <Laptop className="w-4 h-4 text-cyan-400" />
                  {t.launchNormal}
                </button>
                <button
                  onClick={() => startSession('virtual_display')}
                  disabled={!selectedDev || sessionStarting}
                  className="py-2.5 px-3 rounded-xl text-xs font-semibold bg-white/5 hover:bg-white/10 border border-white/10 flex items-center justify-center gap-2 cursor-pointer disabled:opacity-40"
                >
                  <MonitorSmartphone className="w-4 h-4 text-emerald-400" />
                  {t.launchVirtual}
                </button>
              </div>

              <button
                onClick={() => startSession('camera_back')}
                disabled={!selectedDev || sessionStarting}
                className="w-full py-2 px-3 rounded-xl text-xs font-semibold bg-white/5 hover:bg-white/10 border border-white/10 flex items-center justify-center gap-2 cursor-pointer disabled:opacity-40"
              >
                <Camera className="w-4 h-4 text-amber-400" />
                {t.launchCamera}
              </button>
            </div>
          </div>

          {/* Toggle Console Logs */}
          <div className="esports-card p-3">
            <button
              onClick={() => setShowLogs(!showLogs)}
              className="w-full flex items-center justify-between text-xs font-semibold text-slate-400 cursor-pointer"
            >
              <span className="inline-flex items-center gap-2">
                <Terminal className="w-3.5 h-3.5 text-cyan-400" />
                Engine Diagnostics ({logs.length})
              </span>
              <span>{showLogs ? '▲' : '▼'}</span>
            </button>
            {showLogs && (
              <div className="mt-2 h-36 overflow-y-auto bg-black/50 rounded-lg p-2 font-mono text-[11px] text-slate-400 space-y-0.5">
                {logs.map((l, idx) => (
                  <div key={idx}>{l}</div>
                ))}
              </div>
            )}
          </div>
        </div>
      </div>

      {/* Wireless Pairing Modal */}
      {wifiModal && (
        <div className="fixed inset-0 bg-black/70 backdrop-blur-sm z-50 flex items-center justify-center p-4">
          <div className="esports-card p-6 w-full max-w-md space-y-4">
            <h3 className="text-lg font-bold flex items-center gap-2">
              <Wifi className="w-5 h-5 text-cyan-400" />
              {t.pairWifi}
            </h3>
            <div className="space-y-2">
              <div className="text-xs text-slate-400">Android 11+ Wireless Debugging Pair (IP:Port + Code)</div>
              <div className="grid grid-cols-3 gap-2">
                <input
                  value={pairAddr}
                  onChange={(e) => setPairAddr(e.target.value)}
                  placeholder="192.168.1.5:37123"
                  className="col-span-2 px-3 py-2 rounded-lg bg-black/50 border border-white/15 text-xs font-mono"
                />
                <input
                  value={pairCode}
                  onChange={(e) => setPairCode(e.target.value)}
                  placeholder="123456"
                  className="px-3 py-2 rounded-lg bg-black/50 border border-white/15 text-xs font-mono"
                />
              </div>
              <button
                onClick={handlePair}
                className="w-full py-2 rounded-lg text-xs font-bold bg-cyan-500/20 hover:bg-cyan-500/30 text-cyan-300 border border-cyan-500/40 cursor-pointer"
              >
                Pair Device
              </button>
            </div>
            <div className="border-t border-white/10 pt-3 space-y-2">
              <div className="text-xs text-slate-400">Direct Wi-Fi ADB Connect (IP:Port)</div>
              <div className="flex gap-2">
                <input
                  value={connectAddr}
                  onChange={(e) => setConnectAddr(e.target.value)}
                  placeholder="192.168.1.5:5555"
                  className="flex-1 px-3 py-2 rounded-lg bg-black/50 border border-white/15 text-xs font-mono"
                />
                <button
                  onClick={handleConnectIp}
                  className="px-4 py-2 rounded-lg text-xs font-bold bg-emerald-500/20 text-emerald-300 border border-emerald-500/40 cursor-pointer"
                >
                  {t.connectIp}
                </button>
              </div>
            </div>
            <button
              onClick={() => setWifiModal(false)}
              className="w-full py-2 rounded-lg text-xs font-semibold bg-white/5 hover:bg-white/10 cursor-pointer"
            >
              Close
            </button>
          </div>
        </div>
      )}
    </div>
  );
}
