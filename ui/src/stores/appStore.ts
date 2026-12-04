import { create } from 'zustand';
import { invoke } from '@tauri-apps/api/core';
import type {
  AppPreferences,
  DeviceInfo,
  KeymapProfile,
  MicTelemetry,
  VideoTelemetry,
} from '../types/wasd';

export type NavTab = 'hub' | 'viewport' | 'apps' | 'files' | 'recordings' | 'settings';

export const DEFAULT_PREFS: AppPreferences = {
  language: 'ar',
  theme: 'obsidian',
  selectedProfileId: 'pubg',
  showHudOverlay: true,
  overlayOpacity: 0.82,
  autoInstallCompanion: true,
  stream: {
    maxSize: 1280,
    maxFps: 60,
    bitRateMbps: 12,
    videoCodec: 'h264',
    fitMode: 'fit',
    sharpen: 0.25,
    vibrance: 0.15,
    turnScreenOff: false,
    stayAwake: true,
    showTouches: false,
    clipboardSync: true,
    virtualDisplayWidth: 1920,
    virtualDisplayHeight: 1080,
  },
  mouse: {
    sensitivityX: 1.0,
    sensitivityY: 1.0,
    adsMultiplier: 0.65,
    smoothing: 0.15,
    recoilAssist: 3.5,
    recoilEnabled: false,
    recoilPreset: 'm416',
    recoilScopeY: 3.5,
    recoilHipY: 1.5,
    recoilX: 0.0,
    recoilDelayMs: 40,
    recoilOnlyInScope: false,
    scopeHoldMode: true,
    aimToggleKey: 'ControlLeft',
    freeLookKey: 'AltLeft',
    invertY: false,
  },
  audio: {
    gameAudioEnabled: true,
    gameVolume: 1.0,
    audioSource: 'output',
    eq: { preset: 'footsteps', bandsDb: [-2.5, -1.0, 1.5, 5.5, 3.5] },
  },
  mic: {
    enabled: true,
    inputDeviceIndex: -1,
    sampleRate: 48000,
    gain: 2.0,
    noiseGateDb: -60,
    aiDenoise: true,
    pushToTalk: false,
    pushToTalkKey: 'KeyV',
    muted: false,
    passthroughOutputIndex: -1,
  },
  crosshair: {
    enabled: true,
    style: 'cross',
    color: '#00E5FF',
    size: 16,
  },
};

interface AppStoreState {
  activeTab: NavTab;
  devices: DeviceInfo[];
  selectedSerial: string | null;
  sessionActive: boolean;
  sessionStarting: boolean;
  sessionMode: string;
  recording: boolean;
  fullscreen: boolean;
  editMode: boolean;
  prefs: AppPreferences;
  profiles: KeymapProfile[];
  videoTelemetry: VideoTelemetry;
  micTelemetry: MicTelemetry;
  logs: string[];
  toast: string | null;
  companionStatus: Record<string, 'ready' | 'installing' | 'restricted' | 'idle'>;

  setActiveTab: (tab: NavTab) => void;
  setSelectedSerial: (serial: string | null) => void;
  setPrefs: (prefs: AppPreferences) => void;
  setProfiles: (profiles: KeymapProfile[]) => void;
  setVideoTelemetry: (vt: VideoTelemetry) => void;
  setMicTelemetry: (mt: MicTelemetry) => void;
  setRecording: (rec: boolean) => void;
  setFullscreen: (fs: boolean) => void;
  setEditMode: (editing: boolean) => void;
  pushLog: (line: string) => void;
  showToast: (msg: string) => void;

  bootstrap: () => Promise<void>;
  refreshDevices: () => Promise<void>;
  autoEnsureCompanion: (serial: string, force?: boolean) => Promise<void>;
  startSession: (mode: string) => Promise<void>;
  stopSession: () => Promise<void>;
  savePreferences: (prefs: AppPreferences) => Promise<void>;
  saveProfiles: (profiles: KeymapProfile[]) => Promise<void>;
}

export const useAppStore = create<AppStoreState>((set, get) => ({
  activeTab: 'hub',
  devices: [],
  selectedSerial: null,
  sessionActive: false,
  sessionStarting: false,
  sessionMode: 'gaming',
  recording: false,
  fullscreen: false,
  editMode: false,
  prefs: DEFAULT_PREFS,
  profiles: [],
  videoTelemetry: {
    fps: 0,
    decodeLatencyMs: 0,
    videoWidth: 0,
    videoHeight: 0,
    decoderMode: 'D3D11VA Ready',
    totalFrames: 0,
  },
  micTelemetry: {
    serverRunning: false,
    androidSocketConnected: false,
    pcInputRmsNorm: 0,
    androidRxBytes: 0,
    androidRxRms: 0,
    androidRxPeak: 0,
    activeAndroidRecordings: 0,
    submixActiveOnAndroid: false,
    audioMode: 0,
    duplexPlaybackActive: false,
    playbackRxRms: 0,
    activeSourcesRaw: 'none',
    statusMessage: 'Idle',
  },
  logs: [],
  toast: null,
  companionStatus: {},

  setActiveTab: (tab) => set({ activeTab: tab }),
  setSelectedSerial: (serial) => set({ selectedSerial: serial }),
  setPrefs: (prefs) => set({ prefs }),
  setProfiles: (profiles) => set({ profiles }),
  setVideoTelemetry: (videoTelemetry) => set({ videoTelemetry }),
  setMicTelemetry: (micTelemetry) => set({ micTelemetry }),
  setRecording: (recording) => set({ recording }),
  setFullscreen: (fullscreen) => set({ fullscreen }),
  setEditMode: (editMode) => set({ editMode }),
  pushLog: (line) =>
    set((s) => ({ logs: [...s.logs.slice(-80), `[${new Date().toLocaleTimeString()}] ${line}`] })),
  showToast: (msg) => {
    set({ toast: msg });
    setTimeout(() => {
      if (get().toast === msg) set({ toast: null });
    }, 3200);
  },

  bootstrap: async () => {
    try {
      const [prefs, profiles] = await Promise.all([
        invoke<AppPreferences>('load_preferences'),
        invoke<KeymapProfile[]>('load_profiles'),
      ]);
      set({ prefs, profiles });
    } catch {
      // Running in unit tests / browser preview
    }
    await get().refreshDevices();
  },

  refreshDevices: async () => {
    try {
      const devices = await invoke<DeviceInfo[]>('list_devices');
      const cur = get().selectedSerial;
      const next = cur && devices.some((d) => d.serial === cur) ? cur : devices[0]?.serial ?? null;
      set({ devices, selectedSerial: next });
      if (get().prefs.autoInstallCompanion) {
        for (const d of devices) {
          const st = get().companionStatus[d.serial];
          if (!st || st === 'idle') {
            void get().autoEnsureCompanion(d.serial, false);
          }
        }
      }
    } catch (e) {
      get().pushLog(`ADB error: ${String(e)}`);
    }
  },

  autoEnsureCompanion: async (serial, force = false) => {
    const cur = get().companionStatus[serial];
    if (!force && (cur === 'installing' || cur === 'ready' || cur === 'restricted')) return;
    set((s) => ({ companionStatus: { ...s.companionStatus, [serial]: 'installing' } }));
    try {
      const res = await invoke<string>('ensure_companion', { serial });
      set((s) => ({ companionStatus: { ...s.companionStatus, [serial]: 'ready' } }));
      if (res === 'installed') {
        get().pushLog(`WASD+ Companion v2 installed automatically on ${serial}`);
        get().showToast('تم تثبيت WASD+ Companion v2 على الهاتف تلقائياً ✓');
      }
    } catch (e) {
      const msg = String(e);
      if (msg.includes('INSTALL_FAILED_USER_RESTRICTED')) {
        set((s) => ({ companionStatus: { ...s.companionStatus, [serial]: 'restricted' } }));
        get().pushLog('Xiaomi/Redmi: Enable "Install via USB" in Developer Options for Companion APK.');
      } else {
        set((s) => ({ companionStatus: { ...s.companionStatus, [serial]: 'idle' } }));
        get().pushLog(`Companion check: ${msg}`);
      }
    }
  },

  startSession: async (mode) => {
    if (get().sessionStarting) return;
    const serial = get().selectedSerial ?? get().devices[0]?.serial;
    if (!serial) {
      get().showToast('Connect an Android phone first');
      return;
    }
    set({
      selectedSerial: serial,
      sessionMode: mode,
      activeTab: 'viewport',
      sessionActive: true,
      sessionStarting: true,
    });
    try {
      await invoke('start_session', {
        serial,
        mode,
        profileId: get().prefs.selectedProfileId,
      });
    } catch (e) {
      set({ sessionActive: false, activeTab: 'hub' });
      get().pushLog(`Launch failed: ${String(e)}`);
      get().showToast(`Launch error: ${String(e)}`);
    } finally {
      set({ sessionStarting: false });
    }
  },

  stopSession: async () => {
    try {
      await invoke('stop_session');
    } finally {
      set({ sessionActive: false, recording: false, editMode: false, activeTab: 'hub' });
    }
  },

  savePreferences: async (prefs) => {
    set({ prefs });
    try {
      await invoke('save_preferences', { prefs });
    } catch (e) {
      get().pushLog(`Save prefs failed: ${String(e)}`);
    }
  },

  saveProfiles: async (profiles) => {
    set({ profiles });
    try {
      await invoke('save_profiles', { profiles });
    } catch (e) {
      get().pushLog(`Save profiles failed: ${String(e)}`);
    }
  },
}));
