import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import {
  ArrowLeft,
  Bell,
  Camera,
  Circle,
  ClipboardPaste,
  Eye,
  EyeOff,
  Home,
  LayoutGrid,
  Maximize2,
  Mic,
  MicOff,
  MonitorOff,
  Moon,
  Power,
  RotateCw,
  Sliders,
  SlidersHorizontal,
  Volume2,
  VolumeX,
} from 'lucide-react';
import { useAppStore } from '../stores/appStore';
import { getStrings } from '../i18n/strings';

export function GamingViewport() {
  const {
    sessionActive,
    sessionStarting,
    sessionMode,
    selectedSerial,
    videoTelemetry,
    micTelemetry,
    recording,
    fullscreen,
    editMode,
    prefs,
    setRecording,
    setFullscreen,
    setEditMode,
    savePreferences,
    stopSession,
    showToast,
  } = useAppStore();

  const t = getStrings(prefs.language);
  const slotRef = useRef<HTMLDivElement>(null);
  const [quickText, setQuickText] = useState('');
  const [quickPanel, setQuickPanel] = useState(false);
  const [dimPhone, setDimPhone] = useState(false);
  const [dndGaming, setDndGaming] = useState(false);

  // Auto-switch keymap profile based on active foreground game on Android
  useEffect(() => {
    if (!sessionActive || sessionMode !== 'gaming' || !selectedSerial) return;
    const matchProfile = (pkg: string): string | null => {
      const p = pkg.toLowerCase();
      if (p.includes('tencent.ig') || p.includes('pubg') || p.includes('rekoo.pubgm')) return 'pubg';
      if (p.includes('callofduty')) return 'codm';
      if (p.includes('dts.freefire')) return 'freefire';
      if (p.includes('mobile.legends') || p.includes('genshin')) return 'moba';
      return null;
    };
    const id = setInterval(async () => {
      try {
        const pkg = await invoke<string | null>('get_foreground_package', { serial: selectedSerial });
        if (!pkg) return;
        const target = matchProfile(pkg);
        const st = useAppStore.getState();
        if (target && target !== st.prefs.selectedProfileId && st.profiles.some((pr) => pr.id === target)) {
          await st.savePreferences({ ...st.prefs, selectedProfileId: target });
          st.showToast(`Auto Profile → ${target.toUpperCase()}`);
        }
      } catch {}
    }, 4500);
    return () => clearInterval(id);
  }, [sessionActive, sessionMode, selectedSerial]);

  // Sync Native Direct3D11 Child HWND + Overlay Window pixel-perfectly to slot bounds & window movement
  useEffect(() => {
    const el = slotRef.current;
    if (!el) return;
    let disposed = false;

    const sync = () => {
      if (disposed) return;
      const r = el.getBoundingClientRect();
      const dpr = window.devicePixelRatio || 1;
      invoke('sync_video_bounds', {
        x: Math.round(r.left * dpr),
        y: Math.round(r.top * dpr),
        width: Math.max(32, Math.round(r.width * dpr)),
        height: Math.max(32, Math.round(r.height * dpr)),
        visible: useAppStore.getState().sessionActive,
      }).catch(() => {});
    };

    sync();
    const ro = new ResizeObserver(sync);
    ro.observe(el);
    window.addEventListener('resize', sync);

    let unlistenMove: (() => void) | null = null;
    import('@tauri-apps/api/window')
      .then(({ getCurrentWindow }) => getCurrentWindow().onMoved(() => sync()))
      .then((fn) => {
        if (disposed) fn();
        else unlistenMove = fn;
      })
      .catch(() => {});

    return () => {
      disposed = true;
      ro.disconnect();
      window.removeEventListener('resize', sync);
      if (unlistenMove) unlistenMove();
      invoke('sync_video_bounds', { x: 0, y: 0, width: 32, height: 32, visible: false }).catch(() => {});
    };
  }, [sessionActive, fullscreen]);

  // Global keyboard forwarding + native video_wndproc hotkey listeners (F8 / F9 / F11)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (document.activeElement?.tagName === 'INPUT') return;
      const st = useAppStore.getState();
      if (e.code === 'F8') {
        e.preventDefault();
        const next = !st.prefs.showHudOverlay;
        st.savePreferences({ ...st.prefs, showHudOverlay: next });
        invoke('set_hud_visible', { visible: next }).catch(() => {});
        return;
      }
      if (e.code === 'F9') {
        e.preventDefault();
        invoke<string>('take_screenshot').then((p) => st.showToast(`Saved ${p}`)).catch(() => {});
        return;
      }
      if (e.code === 'F11') {
        e.preventDefault();
        toggleFullscreen();
        return;
      }
      if (st.sessionMode === 'gaming' && !st.editMode) {
        invoke<boolean>('key_down', { code: e.code })
          .then((handled) => {
            if (handled) e.preventDefault();
          })
          .catch(() => {});
      }
    };

    const onKeyUp = (e: KeyboardEvent) => {
      if (document.activeElement?.tagName === 'INPUT') return;
      const st = useAppStore.getState();
      if (st.sessionMode === 'gaming' && !st.editMode) {
        invoke('key_up', { code: e.code }).catch(() => {});
      }
    };

    const uHud = listen<boolean>('hotkey-toggle-hud', (e) => {
      const st = useAppStore.getState();
      st.setPrefs({ ...st.prefs, showHudOverlay: e.payload });
    });
    const uSnap = listen('hotkey-screenshot', () => {
      const st = useAppStore.getState();
      invoke<string>('take_screenshot').then((p) => st.showToast(`Saved ${p}`)).catch(() => {});
    });
    const uFs = listen('hotkey-fullscreen', () => {
      toggleFullscreen();
    });
    const uMouse = listen<import('../types/wasd').MouseSettings>('mouse-settings-updated', (e) => {
      const st = useAppStore.getState();
      st.setPrefs({ ...st.prefs, mouse: e.payload });
      const strength = (e.payload.recoilScopeY ?? e.payload.recoilAssist ?? 0).toFixed(1);
      st.showToast(`Recoil ${e.payload.recoilEnabled ? `ON (${strength})` : 'OFF'}`);
    });

    window.addEventListener('keydown', onKeyDown);
    window.addEventListener('keyup', onKeyUp);
    return () => {
      window.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('keyup', onKeyUp);
      uHud.then((f) => f());
      uSnap.then((f) => f());
      uFs.then((f) => f());
      uMouse.then((f) => f());
    };
  }, []);

  const toggleFullscreen = async () => {
    const cur = useAppStore.getState().fullscreen;
    const next = !cur;
    setFullscreen(next);
    try {
      const { getCurrentWindow } = await import('@tauri-apps/api/window');
      await getCurrentWindow().setFullscreen(next);
    } catch {}
  };

  const toggleRecord = async () => {
    try {
      if (!recording) {
        const path = await invoke<string>('start_recording');
        setRecording(true);
        showToast(`REC → ${path}`);
      } else {
        const path = await invoke<string | null>('stop_recording');
        setRecording(false);
        if (path) showToast(`Saved MP4: ${path}`);
      }
    } catch (e) {
      showToast(String(e));
    }
  };

  const toggleMicMute = () => {
    savePreferences({ ...prefs, mic: { ...prefs.mic, muted: !prefs.mic.muted } });
  };

  const toggleEditOverlay = async () => {
    const next = !editMode;
    setEditMode(next);
    await invoke('set_overlay_edit_mode', { editing: next }).catch(() => {});
  };

  const handleDragDropUpload = async (e: React.DragEvent) => {
    e.preventDefault();
    if (!selectedSerial) return;
    const files = Array.from(e.dataTransfer.files);
    for (const file of files) {
      const filePath = (file as File & { path?: string }).path;
      if (!filePath) continue;
      try {
        if (file.name.toLowerCase().endsWith('.apk')) {
          showToast(`Installing ${file.name}...`);
          const res = await invoke<string>('install_apk', { serial: selectedSerial, path: filePath });
          showToast(`APK Installed: ${res}`);
        } else {
          await invoke('push_file', {
            serial: selectedSerial,
            localPath: filePath,
            remotePath: `/sdcard/Download/${file.name}`,
          });
          showToast(`Sent ${file.name} → /sdcard/Download`);
        }
      } catch (err) {
        showToast(String(err));
      }
    }
  };

  return (
    <div
      className="h-full flex flex-col bg-black relative"
      onDragOver={(e) => e.preventDefault()}
      onDrop={handleDragDropUpload}
    >
      {/* Slim Glass Command HUD Bar */}
      <div className="h-12 px-3 glass-panel border-b border-white/10 flex items-center justify-between gap-2 shrink-0">
        <div className="flex items-center gap-2.5 overflow-x-auto">
          <div className="px-2.5 py-1 rounded-lg bg-emerald-500/15 border border-emerald-500/30 text-xs font-mono font-bold text-emerald-300">
            {videoTelemetry.fps.toFixed(0)} FPS • {videoTelemetry.decodeLatencyMs.toFixed(1)}ms
          </div>
          <div className="hidden md:block text-[11px] font-mono text-slate-400">
            {videoTelemetry.decoderMode}
          </div>

          {/* Live Dual USB Mic Waveform Pill (PC -> Phone) */}
          <div className="px-2.5 py-1 rounded-lg bg-white/5 border border-white/10 flex items-center gap-2">
            <button onClick={toggleMicMute} className="cursor-pointer" title="Toggle Mic Mute">
              {prefs.mic.muted ? (
                <MicOff className="w-3.5 h-3.5 text-rose-400" />
              ) : (
                <Mic className="w-3.5 h-3.5 text-emerald-400" />
              )}
            </button>
            <div className="w-10 h-1.5 bg-black/60 rounded-full overflow-hidden">
              <div
                className="h-full bg-cyan-400 transition-all duration-75"
                style={{ width: `${Math.round(micTelemetry.pcInputRmsNorm * 100)}%` }}
              />
            </div>
            <span className="text-[10px] text-slate-500">→</span>
            <div className="w-10 h-1.5 bg-black/60 rounded-full overflow-hidden">
              <div
                className="h-full bg-emerald-400 transition-all duration-75"
                style={{ width: `${Math.min(100, Math.round((micTelemetry.androidRxRms / 8000) * 100))}%` }}
              />
            </div>
            <span className="hidden xl:inline text-[10px] font-mono text-slate-400">
              {prefs.mic.muted
                ? 'Muted'
                : micTelemetry.serverRunning
                ? micTelemetry.duplexPlaybackActive
                  ? micTelemetry.audioMode === 3
                    ? 'USB Duplex PUBG ✓'
                    : 'USB Duplex ✓'
                  : micTelemetry.androidSocketConnected
                  ? 'USB Mic ✓'
                  : 'Waiting'
                : micTelemetry.statusMessage.slice(0, 18)}
            </span>
          </div>
        </div>

        <div className="flex items-center gap-1.5">
          <button
            onClick={() => setQuickPanel(!quickPanel)}
            className={`px-2.5 py-1.5 rounded-lg text-xs font-semibold border flex items-center gap-1.5 cursor-pointer ${
              quickPanel ? 'bg-cyan-500/25 border-cyan-400 text-cyan-200' : 'bg-white/5 hover:bg-white/10 border-white/10'
            }`}
            title="Quick Audio & Aim Controls"
          >
            <Sliders className="w-3.5 h-3.5 text-cyan-400" />
            <span className="hidden xl:inline">ضبط سريع</span>
          </button>
          {sessionMode === 'gaming' && (
            <>
              <button
                onClick={() => {
                  const next = !prefs.showHudOverlay;
                  savePreferences({ ...prefs, showHudOverlay: next });
                  invoke('set_hud_visible', { visible: next }).catch(() => {});
                }}
                className="px-2.5 py-1.5 rounded-lg text-xs font-semibold bg-white/5 hover:bg-white/10 border border-white/10 flex items-center gap-1.5 cursor-pointer"
              >
                {prefs.showHudOverlay ? <EyeOff className="w-3.5 h-3.5 text-cyan-400" /> : <Eye className="w-3.5 h-3.5 text-slate-400" />}
                <span className="hidden xl:inline">{prefs.showHudOverlay ? t.hideKeys : t.showKeys}</span>
              </button>
              <button
                onClick={toggleEditOverlay}
                className={`px-2.5 py-1.5 rounded-lg text-xs font-semibold border flex items-center gap-1.5 cursor-pointer ${
                  editMode
                    ? 'bg-cyan-500/25 border-cyan-400 text-cyan-200'
                    : 'bg-white/5 hover:bg-white/10 border-white/10'
                }`}
              >
                <SlidersHorizontal className="w-3.5 h-3.5" />
                <span className="hidden lg:inline">{t.keymapStudio}</span>
              </button>
            </>
          )}

          <button
            onClick={toggleRecord}
            className={`px-2.5 py-1.5 rounded-lg text-xs font-semibold border flex items-center gap-1.5 cursor-pointer ${
              recording
                ? 'bg-rose-500/25 border-rose-500 text-rose-300 animate-pulse'
                : 'bg-white/5 hover:bg-white/10 border-white/10'
            }`}
          >
            <Circle className="w-3.5 h-3.5 fill-current" />
            <span className="hidden lg:inline">{recording ? t.recordStop : t.recordStart}</span>
          </button>

          <button
            onClick={() => invoke<string>('take_screenshot').then((p) => showToast(`Saved ${p}`)).catch(() => {})}
            className="px-2 py-1.5 rounded-lg text-xs bg-white/5 hover:bg-white/10 border border-white/10 cursor-pointer"
            title={t.screenshot}
          >
            <Camera className="w-3.5 h-3.5" />
          </button>

          <button
            onClick={() => invoke('send_android_action', { action: 'toggle_screen' })}
            className="px-2 py-1.5 rounded-lg text-xs bg-white/5 hover:bg-white/10 border border-white/10 cursor-pointer"
            title={t.screenOff}
          >
            <MonitorOff className="w-3.5 h-3.5" />
          </button>

          <button
            onClick={toggleFullscreen}
            className="px-2 py-1.5 rounded-lg text-xs bg-white/5 hover:bg-white/10 border border-white/10 cursor-pointer"
            title={t.fullscreen}
          >
            <Maximize2 className="w-3.5 h-3.5" />
          </button>

          <button
            onClick={stopSession}
            className="px-2.5 py-1.5 rounded-lg text-xs font-bold bg-rose-500/20 hover:bg-rose-500/35 text-rose-300 border border-rose-500/40 flex items-center gap-1 cursor-pointer"
          >
            <Power className="w-3.5 h-3.5" />
            {t.disconnect}
          </button>
        </div>
      </div>

      {/* Main Viewport + Compact Side Phone Dock */}
      <div className="flex-1 flex min-h-0">
        {/* Native D3D11 SwapChain Host Slot */}
        <div ref={slotRef} className="flex-1 h-full bg-[#080B11] relative">
          {(sessionStarting || videoTelemetry.totalFrames === 0) && (
            <div className="absolute inset-0 flex flex-col items-center justify-center gap-3 pointer-events-none select-none text-center px-6">
              <div className="w-9 h-9 rounded-full border-2 border-cyan-400 border-t-transparent animate-spin" />
              <div className="text-sm font-bold text-slate-200">
                {sessionStarting ? 'جارٍ الاتصال بالهاتف وتجهيز البث...' : 'بانتظار أول إطار فيديو من الهاتف...'}
              </div>
              <div className="text-xs text-slate-500">Connecting to phone stream • Direct3D11</div>
            </div>
          )}

          {/* In-Game Quick Control Deck Popover */}
          {quickPanel && (
            <div className="absolute top-3 end-3 z-40 w-80 esports-card p-4 space-y-2.5 text-xs shadow-2xl border border-cyan-400/40 bg-slate-950/95 max-h-[82vh] overflow-y-auto">
              <div className="font-bold text-cyan-300 flex items-center justify-between">
                <span>لوحة الضبط السريع أثناء اللعب</span>
                <button onClick={() => setQuickPanel(false)} className="text-slate-400 hover:text-white cursor-pointer">✕</button>
              </div>
              <div className="grid grid-cols-2 gap-2">
                <label className="block space-y-1">
                  <span>حساسية X: {prefs.mouse.sensitivityX.toFixed(2)}</span>
                  <input
                    type="range"
                    min={0.2}
                    max={3.5}
                    step={0.05}
                    value={prefs.mouse.sensitivityX}
                    onChange={(e) => savePreferences({ ...prefs, mouse: { ...prefs.mouse, sensitivityX: Number(e.target.value) } })}
                    className="w-full"
                  />
                </label>
                <label className="block space-y-1">
                  <span>حساسية Y: {prefs.mouse.sensitivityY.toFixed(2)}</span>
                  <input
                    type="range"
                    min={0.2}
                    max={3.5}
                    step={0.05}
                    value={prefs.mouse.sensitivityY}
                    onChange={(e) => savePreferences({ ...prefs, mouse: { ...prefs.mouse, sensitivityY: Number(e.target.value) } })}
                    className="w-full"
                  />
                </label>
              </div>
              <div className="grid grid-cols-2 gap-2">
                <label className="block space-y-1">
                  <span>سلاسة الماوس: {Math.round((prefs.mouse.smoothing ?? 0.15) * 100)}%</span>
                  <input
                    type="range"
                    min={0}
                    max={0.65}
                    step={0.05}
                    value={prefs.mouse.smoothing ?? 0.15}
                    onChange={(e) => savePreferences({ ...prefs, mouse: { ...prefs.mouse, smoothing: Number(e.target.value) } })}
                    className="w-full"
                  />
                </label>
                <label className="block space-y-1">
                  <span>سكوب ADS: {prefs.mouse.adsMultiplier.toFixed(2)}</span>
                  <input
                    type="range"
                    min={0.2}
                    max={1.5}
                    step={0.05}
                    value={prefs.mouse.adsMultiplier}
                    onChange={(e) => savePreferences({ ...prefs, mouse: { ...prefs.mouse, adsMultiplier: Number(e.target.value) } })}
                    className="w-full"
                  />
                </label>
              </div>
              <div className="border-t border-white/10 pt-2 space-y-1.5">
                <div className="flex items-center justify-between">
                  <span className="font-semibold text-amber-300">مانع الارتداد (F6)</span>
                  <span className="font-mono text-[10px] text-slate-400">
                    Scope {(prefs.mouse.recoilScopeY ?? 3.5).toFixed(1)} | [ / ]
                  </span>
                </div>
                <div className="grid grid-cols-4 gap-1">
                  {(
                    [
                      { id: 'off', label: 'OFF', enabled: false, scope: 0, hip: 0 },
                      { id: 'smg', label: 'SMG', enabled: true, scope: 2.0, hip: 1.0 },
                      { id: 'm416', label: 'M416', enabled: true, scope: 3.5, hip: 1.5 },
                      { id: 'ak762', label: 'AKM', enabled: true, scope: 5.5, hip: 2.5 },
                    ] as const
                  ).map((wp) => {
                    const active = wp.id === 'off' ? !prefs.mouse.recoilEnabled : (prefs.mouse.recoilEnabled && prefs.mouse.recoilPreset === wp.id);
                    return (
                      <button
                        key={wp.id}
                        onClick={() =>
                          savePreferences({
                            ...prefs,
                            mouse: {
                              ...prefs.mouse,
                              recoilEnabled: wp.enabled,
                              recoilPreset: wp.id,
                              recoilScopeY: wp.id === 'off' ? (prefs.mouse.recoilScopeY ?? 3.5) : wp.scope,
                              recoilHipY: wp.id === 'off' ? (prefs.mouse.recoilHipY ?? 1.5) : wp.hip,
                              recoilAssist: wp.id === 'off' ? (prefs.mouse.recoilScopeY ?? 3.5) : wp.scope,
                            },
                          })
                        }
                        className={`py-1 rounded font-bold border cursor-pointer ${
                          active ? 'bg-amber-500/25 border-amber-400 text-amber-200' : 'bg-white/5 border-white/10 text-slate-300'
                        }`}
                      >
                        {wp.label}
                      </button>
                    );
                  })}
                </div>
                <input
                  type="range"
                  min={0}
                  max={12}
                  step={0.2}
                  value={prefs.mouse.recoilScopeY ?? 3.5}
                  onChange={(e) => {
                    const v = Number(e.target.value);
                    savePreferences({
                      ...prefs,
                      mouse: { ...prefs.mouse, recoilEnabled: v > 0, recoilPreset: 'custom', recoilScopeY: v, recoilAssist: v },
                    });
                  }}
                  className="w-full"
                />
              </div>
              <div className="grid grid-cols-2 gap-2 border-t border-white/10 pt-2">
                <label className="block space-y-1">
                  <span>صوت اللعبة: {Math.round(prefs.audio.gameVolume * 100)}%</span>
                  <input
                    type="range"
                    min={0}
                    max={1.5}
                    step={0.05}
                    value={prefs.audio.gameVolume}
                    onChange={(e) => savePreferences({ ...prefs, audio: { ...prefs.audio, gameVolume: Number(e.target.value) } })}
                    className="w-full"
                  />
                </label>
                <label className="block space-y-1">
                  <span>تضخيم المايك: {prefs.mic.gain.toFixed(1)}x</span>
                  <input
                    type="range"
                    min={0.5}
                    max={4.0}
                    step={0.1}
                    value={prefs.mic.gain}
                    onChange={(e) => savePreferences({ ...prefs, mic: { ...prefs.mic, gain: Number(e.target.value) } })}
                    className="w-full"
                  />
                </label>
              </div>
              <div className="flex flex-wrap gap-1.5 pt-1">
                <button
                  onClick={async () => {
                    try {
                      const ok = await invoke<boolean>('relock_game_audio');
                      showToast(ok ? 'تم قفل صوت ومايك اللعبة على USB ✓' : 'تم إعادة ربط المايك (صوت scrcpy)');
                    } catch (e) {
                      showToast(String(e));
                    }
                  }}
                  className="px-2.5 py-1 rounded-lg border bg-cyan-500/20 border-cyan-400/50 text-cyan-200 font-semibold cursor-pointer"
                >
                  إعادة ربط صوت ومايك اللعبة
                </button>
                <button
                  onClick={() => savePreferences({ ...prefs, mic: { ...prefs.mic, aiDenoise: !prefs.mic.aiDenoise } })}
                  className={`px-2.5 py-1 rounded-lg border cursor-pointer ${
                    prefs.mic.aiDenoise ? 'bg-emerald-500/20 border-emerald-400 text-emerald-300' : 'bg-white/5 border-white/10'
                  }`}
                >
                  RNNoise {prefs.mic.aiDenoise ? 'ON' : 'OFF'}
                </button>
                <button
                  onClick={async () => {
                    if (!selectedSerial) return;
                    const next = !dimPhone;
                    setDimPhone(next);
                    await invoke('set_phone_dim_mode', { serial: selectedSerial, dim: next }).catch(() => {});
                  }}
                  className={`px-2.5 py-1 rounded-lg border inline-flex items-center gap-1 cursor-pointer ${
                    dimPhone ? 'bg-cyan-500/20 border-cyan-400 text-cyan-200' : 'bg-white/5 border-white/10'
                  }`}
                >
                  <Moon className="w-3 h-3" /> تعتيم 1%
                </button>
                <button
                  onClick={async () => {
                    if (!selectedSerial) return;
                    const next = !dndGaming;
                    setDndGaming(next);
                    await invoke('set_phone_dnd', { serial: selectedSerial, enabled: next }).catch(() => {});
                  }}
                  className={`px-2.5 py-1 rounded-lg border cursor-pointer ${
                    dndGaming ? 'bg-amber-500/20 border-amber-400 text-amber-200' : 'bg-white/5 border-white/10'
                  }`}
                >
                  DND
                </button>
              </div>
            </div>
          )}
        </div>

        {/* Slim Phone Control Dock */}
        {!fullscreen && (
          <div className="w-12 glass-panel border-s border-white/10 flex flex-col items-center py-3 gap-2.5 shrink-0">
            <button onClick={() => invoke('send_android_action', { action: 'back' })} className="p-2 rounded-lg hover:bg-white/10 cursor-pointer" title="Back">
              <ArrowLeft className="w-4 h-4" />
            </button>
            <button onClick={() => invoke('send_android_action', { action: 'home' })} className="p-2 rounded-lg hover:bg-white/10 cursor-pointer" title="Home">
              <Home className="w-4 h-4" />
            </button>
            <button onClick={() => invoke('send_android_action', { action: 'recents' })} className="p-2 rounded-lg hover:bg-white/10 cursor-pointer" title="Recents">
              <LayoutGrid className="w-4 h-4" />
            </button>
            <div className="w-6 border-t border-white/10 my-1" />
            <button onClick={() => invoke('send_android_action', { action: 'vol_up' })} className="p-2 rounded-lg hover:bg-white/10 cursor-pointer" title="Volume +">
              <Volume2 className="w-4 h-4" />
            </button>
            <button onClick={() => invoke('send_android_action', { action: 'vol_down' })} className="p-2 rounded-lg hover:bg-white/10 cursor-pointer" title="Volume -">
              <VolumeX className="w-4 h-4" />
            </button>
            <button onClick={() => invoke('send_android_action', { action: 'rotate' })} className="p-2 rounded-lg hover:bg-white/10 cursor-pointer" title="Rotate">
              <RotateCw className="w-4 h-4" />
            </button>
            <button onClick={() => invoke('send_android_action', { action: 'notifications' })} className="p-2 rounded-lg hover:bg-white/10 cursor-pointer" title="Notifications">
              <Bell className="w-4 h-4" />
            </button>
            <button
              onClick={async () => {
                try {
                  const txt = await navigator.clipboard.readText();
                  if (txt) {
                    await invoke('set_clipboard', { text: txt, paste: true });
                    showToast('Clipboard pasted to Android');
                  }
                } catch {}
              }}
              className="p-2 rounded-lg hover:bg-white/10 cursor-pointer"
              title={t.sendClipboard}
            >
              <ClipboardPaste className="w-4 h-4 text-cyan-400" />
            </button>
          </div>
        )}
      </div>

      {/* Quick Text Injection Footer (useful for Arabic/English chat while playing) */}
      {!fullscreen && sessionMode !== 'camera_back' && (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            if (!quickText.trim()) return;
            invoke('inject_text', { text: quickText }).catch(() => {});
            setQuickText('');
          }}
          className="h-9 px-3 glass-panel border-t border-white/10 flex items-center gap-2 shrink-0"
        >
          <input
            value={quickText}
            onChange={(e) => setQuickText(e.target.value)}
            placeholder="أرسل نص مباشر للهاتف (Enter) / Quick Type to Android..."
            className="flex-1 bg-transparent text-xs focus:outline-none text-slate-200 placeholder:text-slate-500"
          />
          <span className="text-[10px] text-slate-500">Drop APK or File anywhere to install/transfer</span>
        </form>
      )}
    </div>
  );
}
