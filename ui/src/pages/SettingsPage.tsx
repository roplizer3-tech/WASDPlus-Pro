import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import {
  Cpu,
  Gamepad2,
  Mic,
  Monitor,
  Palette,
  Save,
  Settings as SettingsIcon,
  ShieldCheck,
  Sparkles,
} from 'lucide-react';
import { useAppStore } from '../stores/appStore';
import { getStrings } from '../i18n/strings';
import type { AudioDeviceInfo, CompanionMicTestResult } from '../types/wasd';

type SettingsSection = 'video' | 'mouse' | 'audio' | 'device' | 'theme';

const EQ_PRESETS: Record<string, [number, number, number, number, number]> = {
  flat: [0, 0, 0, 0, 0],
  footsteps: [-2.5, -1.0, 1.5, 5.5, 3.5],
  bass: [5.0, 3.0, 0, -1.0, 1.0],
  vocal: [-3.0, 0, 4.0, 3.0, 1.0],
};

export function SettingsPage() {
  const { prefs, savePreferences, selectedSerial, devices, micTelemetry, showToast } = useAppStore();
  const [draft, setDraft] = useState(prefs);
  const [tab, setTab] = useState<SettingsSection>('video');
  const [capDevs, setCapDevs] = useState<AudioDeviceInfo[]>([]);
  const [pcMicOut, setPcMicOut] = useState('');
  const [shellTestOut, setShellTestOut] = useState('');
  const [companionTestOut, setCompanionTestOut] = useState('');

  const serial = selectedSerial ?? devices[0]?.serial ?? null;
  const t = getStrings(draft.language);

  useEffect(() => {
    setDraft(prefs);
  }, [prefs]);

  useEffect(() => {
    invoke<[AudioDeviceInfo[], AudioDeviceInfo[]]>('list_audio_devices')
      .then(([caps]) => {
        setCapDevs(caps);
      })
      .catch(() => {});
  }, []);

  const runPcMicTest = async () => {
    setPcMicOut('Listening to PC Mic (~1s)... Speak now!');
    try {
      const res = await invoke<string>('test_pc_mic', { inputDeviceIndex: draft.mic.inputDeviceIndex });
      setPcMicOut(res);
    } catch (e) {
      setPcMicOut(String(e));
    }
  };

  const applyAndSave = async () => {
    await savePreferences(draft);
    showToast(t.settingsSaved);
  };

  const runShellMicTest = async () => {
    if (!serial) {
      showToast('Connect an Android phone first');
      return;
    }
    setShellTestOut('Running AudioPolicy selftest...');
    try {
      const res = await invoke<string>('run_mic_selftest', {
        serial,
        sampleRate: draft.mic.sampleRate,
      });
      setShellTestOut(res);
    } catch (e) {
      setShellTestOut(String(e));
    }
  };

  const runCompanionMicTest = async () => {
    if (!serial) {
      showToast('Connect an Android phone first');
      return;
    }
    setCompanionTestOut('Running real Cross-UID test via WASD+ Companion APK...');
    try {
      const res = await invoke<CompanionMicTestResult>('run_companion_mic_test', { serial });
      setCompanionTestOut(
        `UID=${res.uid} | Perm=${res.permissionGranted} | RMS=${res.rms} | Peak=${res.peak} | DevType=${res.devType} (${res.devName}) ${res.error ? `| ERR: ${res.error}` : ''}`
      );
    } catch (e) {
      setCompanionTestOut(String(e));
    }
  };

  const sections: { id: SettingsSection; label: string; icon: typeof Cpu }[] = [
    { id: 'video', label: 'الفيديو والشيدر', icon: Cpu },
    { id: 'mouse', label: 'الماوس والألعاب', icon: Gamepad2 },
    { id: 'audio', label: 'الصوت والمايك الذكي', icon: Mic },
    { id: 'device', label: 'الهاتف والإنتاجية', icon: Monitor },
    { id: 'theme', label: 'المظهر واللغة', icon: Palette },
  ];

  return (
    <div className="h-full flex flex-col p-6 gap-4 overflow-hidden">
      <div className="flex items-center justify-between">
        <h2 className="text-xl font-bold flex items-center gap-2">
          <SettingsIcon className="w-5 h-5 text-cyan-400" />
          الإعدادات المتقدمة (Pro Settings)
        </h2>
        <button
          onClick={applyAndSave}
          className="px-5 py-2 rounded-xl font-bold text-xs text-slate-950 flex items-center gap-2 cursor-pointer"
          style={{ background: 'linear-gradient(135deg, var(--accent-primary), var(--accent-emerald))' }}
        >
          <Save className="w-4 h-4" />
          {t.saveSettings}
        </button>
      </div>

      <div className="flex-1 flex gap-4 min-h-0">
        {/* Sub-nav */}
        <div className="w-52 esports-card p-2 space-y-1 shrink-0">
          {sections.map((s) => {
            const Icon = s.icon;
            const active = tab === s.id;
            return (
              <button
                key={s.id}
                onClick={() => setTab(s.id)}
                className={`w-full px-3 py-2.5 rounded-xl text-xs font-bold flex items-center gap-2.5 cursor-pointer ${
                  active ? 'bg-cyan-500/20 text-cyan-300 border border-cyan-500/30' : 'text-slate-400 hover:bg-white/5'
                }`}
              >
                <Icon className="w-4 h-4" />
                {s.label}
              </button>
            );
          })}
        </div>

        {/* Content */}
        <div className="flex-1 overflow-y-auto space-y-4 pe-1">
          {tab === 'video' && (
            <div className="esports-card p-5 space-y-4">
              <h3 className="font-bold text-sm text-cyan-300">محرك الدقة والشيدر العتادي (D3D11VA + HLSL)</h3>
              <div className="grid grid-cols-1 md:grid-cols-2 gap-4 text-xs">
                <label className="space-y-1">
                  <span>الدقة القصوى (Resolution)</span>
                  <select
                    value={draft.stream.maxSize}
                    onChange={(e) => setDraft({ ...draft, stream: { ...draft.stream, maxSize: Number(e.target.value) } })}
                    className="w-full px-3 py-2 rounded-lg bg-black/50 border border-white/15"
                  >
                    <option value={960}>720p (Ultra Fast)</option>
                    <option value={1280}>1080p (Balanced Pro)</option>
                    <option value={1600}>FHD+ (1600px)</option>
                    <option value={0}>Native Full Resolution</option>
                  </select>
                </label>

                <label className="space-y-1">
                  <span>معدل الإطارات (FPS)</span>
                  <select
                    value={draft.stream.maxFps}
                    onChange={(e) => setDraft({ ...draft, stream: { ...draft.stream, maxFps: Number(e.target.value) } })}
                    className="w-full px-3 py-2 rounded-lg bg-black/50 border border-white/15"
                  >
                    <option value={60}>60 FPS</option>
                    <option value={90}>90 FPS</option>
                    <option value={120}>120 FPS</option>
                    <option value={144}>144 FPS</option>
                  </select>
                </label>

                <label className="space-y-1">
                  <span>ترميز الفيديو (Codec)</span>
                  <select
                    value={draft.stream.videoCodec}
                    onChange={(e) => setDraft({ ...draft, stream: { ...draft.stream, videoCodec: e.target.value } })}
                    className="w-full px-3 py-2 rounded-lg bg-black/50 border border-white/15"
                  >
                    <option value="h264">H.264 (أقل كمون للـ Vega 8)</option>
                    <option value="h265">H.265 HEVC (جودة أعلى ببت ريت أقل)</option>
                  </select>
                </label>

                <label className="space-y-1">
                  <span>نمط العرض (Fit Mode)</span>
                  <select
                    value={draft.stream.fitMode}
                    onChange={(e) => setDraft({ ...draft, stream: { ...draft.stream, fitMode: e.target.value as 'fit' | 'fill' } })}
                    className="w-full px-3 py-2 rounded-lg bg-black/50 border border-white/15"
                  >
                    <option value="fit">Fit (بدون قص)</option>
                    <option value="fill">Fill (ملء كامل)</option>
                  </select>
                </label>

                <label className="space-y-1">
                  <span>معدل البت: {draft.stream.bitRateMbps} Mbps</span>
                  <input
                    type="range"
                    min={4}
                    max={30}
                    step={2}
                    value={draft.stream.bitRateMbps}
                    onChange={(e) => setDraft({ ...draft, stream: { ...draft.stream, bitRateMbps: Number(e.target.value) } })}
                    className="w-full"
                  />
                </label>

                <label className="space-y-1">
                  <span>حدة الألعاب (CAS Sharpening): {Math.round(draft.stream.sharpen * 100)}%</span>
                  <input
                    type="range"
                    min={0}
                    max={1}
                    step={0.05}
                    value={draft.stream.sharpen}
                    onChange={(e) => setDraft({ ...draft, stream: { ...draft.stream, sharpen: Number(e.target.value) } })}
                    className="w-full"
                  />
                </label>

                <label className="space-y-1 md:col-span-2">
                  <span>تشبع الألوان (Digital Vibrance): {Math.round(draft.stream.vibrance * 100)}%</span>
                  <input
                    type="range"
                    min={0}
                    max={1}
                    step={0.05}
                    value={draft.stream.vibrance}
                    onChange={(e) => setDraft({ ...draft, stream: { ...draft.stream, vibrance: Number(e.target.value) } })}
                    className="w-full"
                  />
                </label>
              </div>
            </div>
          )}

          {tab === 'mouse' && (
            <div className="esports-card p-5 space-y-4 text-xs">
              <h3 className="font-bold text-sm text-cyan-300">سلاسة الماوس (125Hz)، مانع الارتداد، والـ Crosshair</h3>
              <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                <label className="space-y-1">
                  <span>حساسية X: {draft.mouse.sensitivityX.toFixed(2)}</span>
                  <input
                    type="range"
                    min={0.2}
                    max={3.5}
                    step={0.05}
                    value={draft.mouse.sensitivityX}
                    onChange={(e) => setDraft({ ...draft, mouse: { ...draft.mouse, sensitivityX: Number(e.target.value) } })}
                    className="w-full"
                  />
                </label>
                <label className="space-y-1">
                  <span>حساسية Y: {draft.mouse.sensitivityY.toFixed(2)}</span>
                  <input
                    type="range"
                    min={0.2}
                    max={3.5}
                    step={0.05}
                    value={draft.mouse.sensitivityY}
                    onChange={(e) => setDraft({ ...draft, mouse: { ...draft.mouse, sensitivityY: Number(e.target.value) } })}
                    className="w-full"
                  />
                </label>
                <label className="space-y-1">
                  <span>سلاسة الماوس (Smoothing): {Math.round((draft.mouse.smoothing ?? 0.15) * 100)}%</span>
                  <input
                    type="range"
                    min={0}
                    max={0.65}
                    step={0.05}
                    value={draft.mouse.smoothing ?? 0.15}
                    onChange={(e) => setDraft({ ...draft, mouse: { ...draft.mouse, smoothing: Number(e.target.value) } })}
                    className="w-full"
                  />
                </label>
                <label className="space-y-1">
                  <span>مضاعف السكوب (ADS): {draft.mouse.adsMultiplier.toFixed(2)}</span>
                  <input
                    type="range"
                    min={0.2}
                    max={1.5}
                    step={0.05}
                    value={draft.mouse.adsMultiplier}
                    onChange={(e) => setDraft({ ...draft, mouse: { ...draft.mouse, adsMultiplier: Number(e.target.value) } })}
                    className="w-full"
                  />
                </label>
                <label className="space-y-1">
                  <span>زر قفل الماوس (Aim Lock Key)</span>
                  <select
                    value={draft.mouse.aimToggleKey}
                    onChange={(e) => setDraft({ ...draft, mouse: { ...draft.mouse, aimToggleKey: e.target.value } })}
                    className="w-full px-3 py-2 rounded-lg bg-black/50 border border-white/15"
                  >
                    <option value="ControlLeft">Left Ctrl (مع كليك يمين للسكوب)</option>
                    <option value="Backquote">~ / ذ</option>
                    <option value="MouseMiddle">زر الماوس الأوسط (MMB)</option>
                    <option value="Mouse4">زر الماوس الجانبي (Mouse4)</option>
                    <option value="Mouse5">زر الماوس الجانبي (Mouse5)</option>
                    <option value="MouseRight">كليك يمين</option>
                  </select>
                </label>
                <label className="space-y-1">
                  <span>نمط السكوب (Scope Mode)</span>
                  <select
                    value={draft.mouse.scopeHoldMode !== false ? 'hold' : 'toggle'}
                    onChange={(e) => setDraft({ ...draft, mouse: { ...draft.mouse, scopeHoldMode: e.target.value === 'hold' } })}
                    className="w-full px-3 py-2 rounded-lg bg-black/50 border border-white/15"
                  >
                    <option value="hold">استمرار الضغط (Hold)</option>
                    <option value="toggle">ضغطة للفتح/الإغلاق (Toggle)</option>
                  </select>
                </label>
              </div>

              <div className="border-t border-white/10 pt-3 space-y-3">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <label className="flex items-center gap-2 font-bold text-amber-300">
                    <input
                      type="checkbox"
                      checked={!!draft.mouse.recoilEnabled}
                      onChange={(e) => setDraft({ ...draft, mouse: { ...draft.mouse, recoilEnabled: e.target.checked } })}
                    />
                    تفعيل نظام مانع الارتداد الزمني (F6 للتشغيل/الإيقاف داخل اللعبة)
                  </label>
                  <label className="flex items-center gap-2 text-slate-300">
                    <input
                      type="checkbox"
                      checked={!!draft.mouse.recoilOnlyInScope}
                      onChange={(e) => setDraft({ ...draft, mouse: { ...draft.mouse, recoilOnlyInScope: e.target.checked } })}
                    />
                    مع فتح السكوب فقط
                  </label>
                </div>

                <div className="flex flex-wrap gap-2">
                  {(
                    [
                      { id: 'smg', label: 'SMG (UMP/Vector)', scope: 2.0, hip: 1.0, delay: 30 },
                      { id: 'm416', label: 'AR 5.56 (M416/SCAR)', scope: 3.5, hip: 1.5, delay: 40 },
                      { id: 'ak762', label: 'AR 7.62 (AKM/Beryl)', scope: 5.5, hip: 2.5, delay: 45 },
                    ] as const
                  ).map((p) => (
                    <button
                      key={p.id}
                      onClick={() =>
                        setDraft({
                          ...draft,
                          mouse: {
                            ...draft.mouse,
                            recoilEnabled: true,
                            recoilPreset: p.id,
                            recoilScopeY: p.scope,
                            recoilHipY: p.hip,
                            recoilDelayMs: p.delay,
                            recoilAssist: p.scope,
                          },
                        })
                      }
                      className={`px-3 py-1.5 rounded-lg border font-semibold cursor-pointer ${
                        draft.mouse.recoilPreset === p.id
                          ? 'bg-amber-500/25 border-amber-400 text-amber-200'
                          : 'bg-white/5 border-white/10'
                      }`}
                    >
                      {p.label}
                    </button>
                  ))}
                </div>

                <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                  <label className="space-y-1">
                    <span>قوة سحب السكوب (Scope Y): {(draft.mouse.recoilScopeY ?? 3.5).toFixed(1)}</span>
                    <input
                      type="range"
                      min={0}
                      max={12}
                      step={0.2}
                      value={draft.mouse.recoilScopeY ?? 3.5}
                      onChange={(e) => {
                        const v = Number(e.target.value);
                        setDraft({ ...draft, mouse: { ...draft.mouse, recoilPreset: 'custom', recoilScopeY: v, recoilAssist: v } });
                      }}
                      className="w-full"
                    />
                  </label>
                  <label className="space-y-1">
                    <span>قوة السحب بدون سكوب (Hip Y): {(draft.mouse.recoilHipY ?? 1.5).toFixed(1)}</span>
                    <input
                      type="range"
                      min={0}
                      max={8}
                      step={0.2}
                      value={draft.mouse.recoilHipY ?? 1.5}
                      onChange={(e) => setDraft({ ...draft, mouse: { ...draft.mouse, recoilPreset: 'custom', recoilHipY: Number(e.target.value) } })}
                      className="w-full"
                    />
                  </label>
                  <label className="space-y-1">
                    <span>تصحيح الميلان الأفقي (X): {(draft.mouse.recoilX ?? 0).toFixed(1)}</span>
                    <input
                      type="range"
                      min={-3}
                      max={3}
                      step={0.2}
                      value={draft.mouse.recoilX ?? 0}
                      onChange={(e) => setDraft({ ...draft, mouse: { ...draft.mouse, recoilX: Number(e.target.value) } })}
                      className="w-full"
                    />
                  </label>
                  <label className="space-y-1">
                    <span>تأخير الطلقة الأولى (First-Shot Delay): {draft.mouse.recoilDelayMs ?? 40} ms</span>
                    <input
                      type="range"
                      min={0}
                      max={150}
                      step={10}
                      value={draft.mouse.recoilDelayMs ?? 40}
                      onChange={(e) => setDraft({ ...draft, mouse: { ...draft.mouse, recoilDelayMs: Number(e.target.value) } })}
                      className="w-full"
                    />
                  </label>
                </div>
              </div>

              <div className="border-t border-white/10 pt-3 grid grid-cols-1 md:grid-cols-2 gap-4">
                <label className="space-y-1">
                  <span>نمط الـ Crosshair</span>
                  <select
                    value={draft.crosshair.style}
                    onChange={(e) => setDraft({ ...draft, crosshair: { ...draft.crosshair, style: e.target.value as 'cross' | 'dot' | 'circle' } })}
                    className="w-full px-3 py-2 rounded-lg bg-black/50 border border-white/15"
                  >
                    <option value="cross">Cross (+) احترافي</option>
                    <option value="dot">Dot (نقطة دقيقة)</option>
                    <option value="circle">Circle (دائرة)</option>
                  </select>
                </label>
                <label className="space-y-1">
                  <span>شفافية أزرار HUD: {Math.round(draft.overlayOpacity * 100)}%</span>
                  <input
                    type="range"
                    min={0.2}
                    max={1}
                    step={0.05}
                    value={draft.overlayOpacity}
                    onChange={(e) => setDraft({ ...draft, overlayOpacity: Number(e.target.value) })}
                    className="w-full"
                  />
                </label>
              </div>
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={draft.crosshair.enabled}
                  onChange={(e) => setDraft({ ...draft, crosshair: { ...draft.crosshair, enabled: e.target.checked } })}
                />
                إظهار الـ Crosshair المخصص عند قفل الماوس
              </label>
            </div>
          )}

          {tab === 'audio' && (
            <div className="space-y-4 text-xs">
              <div className="esports-card p-5 space-y-3">
                <h3 className="font-bold text-sm text-cyan-300">صوت اللعبة ومعادل الصوت 5-Band EQ</h3>
                <label className="flex items-center gap-2 font-semibold">
                  <input
                    type="checkbox"
                    checked={draft.audio.gameAudioEnabled}
                    onChange={(e) => setDraft({ ...draft, audio: { ...draft.audio, gameAudioEnabled: e.target.checked } })}
                  />
                  تشغيل صوت اللعبة عبر WASAPI ({Math.round(draft.audio.gameVolume * 100)}%)
                </label>
                <input
                  type="range"
                  min={0}
                  max={1.5}
                  step={0.05}
                  value={draft.audio.gameVolume}
                  onChange={(e) => setDraft({ ...draft, audio: { ...draft.audio, gameVolume: Number(e.target.value) } })}
                  className="w-full"
                />
                <div className="flex flex-wrap gap-2 pt-1">
                  {Object.keys(EQ_PRESETS).map((preset) => (
                    <button
                      key={preset}
                      onClick={() =>
                        setDraft({
                          ...draft,
                          audio: {
                            ...draft.audio,
                            eq: { preset, bandsDb: EQ_PRESETS[preset] },
                          },
                        })
                      }
                      className={`px-3 py-1.5 rounded-lg border font-semibold cursor-pointer ${
                        draft.audio.eq.preset === preset
                          ? 'bg-cyan-500/25 border-cyan-400 text-cyan-200'
                          : 'bg-white/5 border-white/10'
                      }`}
                    >
                      {preset === 'footsteps' ? 'Footsteps Boost (ألعاب)' : preset.toUpperCase()}
                    </button>
                  ))}
                </div>
              </div>

              <div className="esports-card p-5 space-y-4">
                <div className="flex items-center justify-between">
                  <h3 className="font-bold text-sm text-emerald-400 flex items-center gap-2">
                    <Sparkles className="w-4 h-4" />
                    مايك الكمبيوتر بالذكاء الاصطناعي (WASAPI + RNNoise)
                  </h3>
                  <span className="font-mono text-[11px] text-slate-400">
                    Android Rx: {micTelemetry.androidRxRms} RMS | ActiveRec: {micTelemetry.activeAndroidRecordings}
                  </span>
                </div>

                <div className="flex flex-wrap gap-4">
                  <label className="flex items-center gap-2 font-semibold">
                    <input
                      type="checkbox"
                      checked={draft.mic.enabled}
                      onChange={(e) => setDraft({ ...draft, mic: { ...draft.mic, enabled: e.target.checked } })}
                    />
                    تفعيل مايك الكمبيوتر
                  </label>
                  <label className="flex items-center gap-2 font-semibold text-cyan-300">
                    <input
                      type="checkbox"
                      checked={draft.mic.aiDenoise}
                      onChange={(e) => setDraft({ ...draft, mic: { ...draft.mic, aiDenoise: e.target.checked } })}
                    />
                    عزل الضوضاء بالذكاء الاصطناعي (RNNoise)
                  </label>
                  <label className="flex items-center gap-2">
                    <input
                      type="checkbox"
                      checked={draft.mic.pushToTalk}
                      onChange={(e) => setDraft({ ...draft, mic: { ...draft.mic, pushToTalk: e.target.checked } })}
                    />
                    Push-to-Talk (V)
                  </label>
                </div>

                <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                  <label className="space-y-1">
                    <span>ميكروفون الكمبيوتر</span>
                    <select
                      value={draft.mic.inputDeviceIndex}
                      onChange={(e) => setDraft({ ...draft, mic: { ...draft.mic, inputDeviceIndex: Number(e.target.value) } })}
                      className="w-full px-3 py-2 rounded-lg bg-black/50 border border-white/15"
                    >
                      {capDevs.map((d) => (
                        <option key={d.index} value={d.index} className="bg-slate-900">
                          {d.name}
                        </option>
                      ))}
                    </select>
                  </label>
                  <label className="space-y-1">
                    <span>تردد الأندرويد (Sample Rate)</span>
                    <select
                      value={draft.mic.sampleRate}
                      onChange={(e) => setDraft({ ...draft, mic: { ...draft.mic, sampleRate: Number(e.target.value) } })}
                      className="w-full px-3 py-2 rounded-lg bg-black/50 border border-white/15"
                    >
                      <option value={48000}>48000 Hz (موصى به — USB / Android 15)</option>
                      <option value={16000}>16000 Hz (توافق قديم)</option>
                    </select>
                  </label>
                  <label className="space-y-1">
                    <span>تضخيم المايك: {draft.mic.gain.toFixed(1)}x</span>
                    <input
                      type="range"
                      min={0.5}
                      max={4.0}
                      step={0.1}
                      value={draft.mic.gain}
                      onChange={(e) => setDraft({ ...draft, mic: { ...draft.mic, gain: Number(e.target.value) } })}
                      className="w-full"
                    />
                  </label>
                  <label className="space-y-1">
                    <span>بوابة الضوضاء (Noise Gate): {draft.mic.noiseGateDb} dB</span>
                    <input
                      type="range"
                      min={-70}
                      max={-25}
                      step={1}
                      value={draft.mic.noiseGateDb}
                      onChange={(e) => setDraft({ ...draft, mic: { ...draft.mic, noiseGateDb: Number(e.target.value) } })}
                      className="w-full"
                    />
                  </label>
                </div>

                <div className="pt-2 space-y-2 border-t border-white/10">
                  <div className="flex flex-wrap gap-2">
                    <button
                      onClick={runPcMicTest}
                      className="px-3.5 py-2 rounded-lg bg-cyan-500/20 hover:bg-cyan-500/30 border border-cyan-500/30 text-cyan-200 font-semibold cursor-pointer"
                    >
                      اختبار مايك الكمبيوتر (PC Mic Level)
                    </button>
                    <button
                      onClick={runShellMicTest}
                      className="px-3.5 py-2 rounded-lg bg-white/5 hover:bg-white/10 border border-white/15 font-semibold cursor-pointer"
                    >
                      {t.testMicShell}
                    </button>
                    <button
                      onClick={runCompanionMicTest}
                      className="px-3.5 py-2 rounded-lg bg-emerald-500/20 hover:bg-emerald-500/30 border border-emerald-500/30 text-emerald-300 font-semibold flex items-center gap-1.5 cursor-pointer"
                    >
                      <ShieldCheck className="w-4 h-4" />
                      {t.testMicCompanion}
                    </button>
                  </div>
                  {pcMicOut && <div className="font-mono text-[11px] text-amber-300">{pcMicOut}</div>}
                  {shellTestOut && <div className="font-mono text-[11px] text-cyan-300">{shellTestOut}</div>}
                  {companionTestOut && <div className="font-mono text-[11px] text-emerald-300">{companionTestOut}</div>}
                </div>
              </div>
            </div>
          )}

          {tab === 'device' && (
            <div className="esports-card p-5 space-y-3 text-xs">
              <h3 className="font-bold text-sm text-cyan-300">خيارات الهاتف والإنتاجية</h3>
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={draft.stream.clipboardSync}
                  onChange={(e) => setDraft({ ...draft, stream: { ...draft.stream, clipboardSync: e.target.checked } })}
                />
                مزامنة الحافظة تلقائياً بين الهاتف والكمبيوتر
              </label>
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={draft.stream.turnScreenOff}
                  onChange={(e) => setDraft({ ...draft, stream: { ...draft.stream, turnScreenOff: e.target.checked } })}
                />
                إطفاء شاشة الهاتف تلقائياً عند بدء اللعب لتوفير البطارية وتقليل الحرارة
              </label>
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={draft.stream.stayAwake}
                  onChange={(e) => setDraft({ ...draft, stream: { ...draft.stream, stayAwake: e.target.checked } })}
                />
                إبقاء الهاتف مستيقظاً أثناء الاتصال
              </label>
              <label className="flex items-center gap-2 text-emerald-300 font-semibold">
                <input
                  type="checkbox"
                  checked={draft.autoInstallCompanion}
                  onChange={(e) => setDraft({ ...draft, autoInstallCompanion: e.target.checked })}
                />
                تثبيت وتحديث WASD+ Companion v2 تلقائياً فور توصيل الهاتف
              </label>
            </div>
          )}

          {tab === 'theme' && (
            <div className="esports-card p-5 space-y-4 text-xs">
              <h3 className="font-bold text-sm text-cyan-300">المظهر واللغة</h3>
              <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                <label className="space-y-1">
                  <span>ثيم الواجهة (UI Theme)</span>
                  <select
                    value={draft.theme}
                    onChange={(e) => setDraft({ ...draft, theme: e.target.value as 'obsidian' | 'graphite' })}
                    className="w-full px-3 py-2 rounded-lg bg-black/50 border border-white/15"
                  >
                    <option value="obsidian">Obsidian Esports Dark (الافتراضي)</option>
                    <option value="graphite">Minimal Graphite (هادئ)</option>
                  </select>
                </label>
                <label className="space-y-1">
                  <span>اللغة (Language)</span>
                  <select
                    value={draft.language}
                    onChange={(e) => setDraft({ ...draft, language: e.target.value as 'ar' | 'en' })}
                    className="w-full px-3 py-2 rounded-lg bg-black/50 border border-white/15"
                  >
                    <option value="ar">العربية (RTL)</option>
                    <option value="en">English (LTR)</option>
                  </select>
                </label>
              </div>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
