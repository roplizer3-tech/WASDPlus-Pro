export type ConnectionKind = 'usb' | 'wifi';
export type FitMode = 'fit' | 'fill';

export interface DeviceInfo {
  serial: string;
  model: string;
  androidVersion: string;
  connection: ConnectionKind;
  batteryLevel: number;
  batteryTempC: number;
  width: number;
  height: number;
  companionInstalled: boolean;
}

export interface AndroidAppEntry {
  packageName: string;
  label: string;
  system: boolean;
  iconBase64: string;
}

export interface AndroidFileEntry {
  name: string;
  path: string;
  isDir: boolean;
  size: number;
  permissions: string;
  modified: string;
}

export interface CompanionMicTestResult {
  uid: number;
  permissionGranted: boolean;
  rms: number;
  peak: number;
  samples: number;
  devType: number;
  devName: string;
  silenced?: boolean;
  error: string;
}

export interface AudioDeviceInfo {
  index: number;
  name: string;
  isDefault: boolean;
}

export interface EqSettings {
  preset: string;
  bandsDb: [number, number, number, number, number];
}

export interface AudioSettings {
  gameAudioEnabled: boolean;
  gameVolume: number;
  audioSource: string;
  eq: EqSettings;
}

export interface MicSettings {
  enabled: boolean;
  inputDeviceIndex: number;
  sampleRate: number;
  gain: number;
  noiseGateDb: number;
  aiDenoise: boolean;
  pushToTalk: boolean;
  pushToTalkKey: string;
  muted: boolean;
  passthroughOutputIndex: number;
}

export interface StreamSettings {
  maxSize: number;
  maxFps: number;
  bitRateMbps: number;
  videoCodec: string;
  fitMode: FitMode;
  sharpen: number;
  vibrance: number;
  turnScreenOff: boolean;
  stayAwake: boolean;
  showTouches: boolean;
  clipboardSync: boolean;
  virtualDisplayWidth: number;
  virtualDisplayHeight: number;
}

export interface MouseSettings {
  sensitivityX: number;
  sensitivityY: number;
  adsMultiplier: number;
  smoothing?: number;
  recoilAssist: number;
  recoilEnabled?: boolean;
  recoilPreset?: string;
  recoilScopeY?: number;
  recoilHipY?: number;
  recoilX?: number;
  recoilDelayMs?: number;
  recoilOnlyInScope?: boolean;
  scopeHoldMode?: boolean;
  aimToggleKey: string;
  freeLookKey: string;
  invertY: boolean;
}

export interface CrosshairSettings {
  enabled: boolean;
  style: 'cross' | 'dot' | 'circle';
  color: string;
  size: number;
}

export interface AppPreferences {
  language: 'ar' | 'en';
  theme: 'obsidian' | 'graphite';
  selectedProfileId: string;
  showHudOverlay: boolean;
  overlayOpacity: number;
  autoInstallCompanion: boolean;
  stream: StreamSettings;
  mouse: MouseSettings;
  audio: AudioSettings;
  mic: MicSettings;
  crosshair: CrosshairSettings;
}

export type KeyNodeType =
  | 'wasd'
  | 'aim'
  | 'fire'
  | 'rapidFire'
  | 'scope'
  | 'freeLook'
  | 'mobaSkill'
  | 'tap'
  | 'swipe'
  | 'pinchZoom'
  | 'macro';

export interface MacroStep {
  x: number;
  y: number;
  delayMs: number;
  holdMs: number;
}

export interface KeyNode {
  id: string;
  label: string;
  type: KeyNodeType;
  triggerKey: string;
  secondaryKey?: string | null;
  x: number;
  y: number;
  endX?: number | null;
  endY?: number | null;
  radius: number;
  scene: string;
  rapidFireHz: number;
  unlockCursor?: boolean;
  macroSteps: MacroStep[];
}

export interface KeymapProfile {
  id: string;
  name: string;
  activeScene: string;
  sceneHotkeys: Record<string, string>;
  nodes: KeyNode[];
}

export interface VideoTelemetry {
  fps: number;
  decodeLatencyMs: number;
  videoWidth: number;
  videoHeight: number;
  decoderMode: string;
  totalFrames: number;
}

export interface MicTelemetry {
  serverRunning: boolean;
  androidSocketConnected: boolean;
  pcInputRmsNorm: number;
  androidRxBytes: number;
  androidRxRms: number;
  androidRxPeak: number;
  activeAndroidRecordings: number;
  submixActiveOnAndroid: boolean;
  audioMode?: number;
  duplexPlaybackActive?: boolean;
  playbackRxRms?: number;
  activeSourcesRaw: string;
  statusMessage: string;
}

export interface MediaFileItem {
  name: string;
  path: string;
  isVideo: boolean;
  sizeBytes: number;
  modifiedMs: number;
}

export interface OverlaySyncPayload {
  visible: boolean;
  showKeys: boolean;
  editMode: boolean;
  aimLocked: boolean;
  activeScene: string;
  profile: KeymapProfile | null;
  videoRect: [number, number, number, number];
  prefs: AppPreferences;
}
