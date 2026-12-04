use anyhow::Result;
use directories::ProjectDirs;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, State};
use wasd_adb::{AdbClient, AndroidAppEntry, AndroidFileEntry, CompanionMicTestResult, DeviceInfo};
use wasd_audio::{
    list_capture_devices, list_render_devices, probe_pc_mic_level, AudioDeviceInfo, AudioSettings,
    GameAudioPlayer, MicSettings, MicTelemetry, PcMicBridge,
};
use wasd_input::{default_profiles, KeymapEngine, KeymapProfile, MouseSettings};
use wasd_recorder::Mp4Recorder;
use wasd_scrcpy::{
    encode_back_or_screen_on, encode_expand_notification_panel, encode_inject_keycode, encode_inject_text,
    encode_rotate_device, encode_set_clipboard, encode_set_display_power, KeyAction, ScrcpyCallbacks, ScrcpyLaunchMode,
    ScrcpyOptions, ScrcpySession,
};
use wasd_video::{FitMode, NativeVideoSurface, VideoTelemetry};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{SetWindowLongPtrW, GWLP_HWNDPARENT};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamSettings {
    pub max_size: u32,
    pub max_fps: u32,
    pub bit_rate_mbps: u32,
    pub video_codec: String,
    pub fit_mode: FitMode,
    pub sharpen: f32,
    pub vibrance: f32,
    pub turn_screen_off: bool,
    pub stay_awake: bool,
    pub show_touches: bool,
    pub clipboard_sync: bool,
    pub virtual_display_width: u32,
    pub virtual_display_height: u32,
}

impl Default for StreamSettings {
    fn default() -> Self {
        Self {
            max_size: 1280,
            max_fps: 60,
            bit_rate_mbps: 12,
            video_codec: "h264".into(),
            fit_mode: FitMode::Fit,
            sharpen: 0.25,
            vibrance: 0.15,
            turn_screen_off: false,
            stay_awake: true,
            show_touches: false,
            clipboard_sync: true,
            virtual_display_width: 1920,
            virtual_display_height: 1080,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrosshairSettings {
    pub enabled: bool,
    pub style: String, // "cross" | "dot" | "circle"
    pub color: String,
    pub size: u32,
}

impl Default for CrosshairSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            style: "cross".into(),
            color: "#00E5FF".into(),
            size: 16,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppPreferences {
    pub language: String,
    pub theme: String, // "obsidian" | "graphite"
    pub selected_profile_id: String,
    pub show_hud_overlay: bool,
    pub overlay_opacity: f64,
    pub auto_install_companion: bool,
    pub stream: StreamSettings,
    pub mouse: MouseSettings,
    pub audio: AudioSettings,
    pub mic: MicSettings,
    pub crosshair: CrosshairSettings,
}

impl Default for AppPreferences {
    fn default() -> Self {
        Self {
            language: "ar".into(),
            theme: "obsidian".into(),
            selected_profile_id: "pubg".into(),
            show_hud_overlay: true,
            overlay_opacity: 0.82,
            auto_install_companion: true,
            stream: StreamSettings::default(),
            mouse: MouseSettings::default(),
            audio: AudioSettings::default(),
            mic: MicSettings::default(),
            crosshair: CrosshairSettings::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaFileItem {
    pub name: String,
    pub path: String,
    pub is_video: bool,
    pub size_bytes: u64,
    pub modified_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlaySyncPayload {
    pub visible: bool,
    pub show_keys: bool,
    pub edit_mode: bool,
    pub aim_locked: bool,
    pub active_scene: String,
    pub profile: Option<KeymapProfile>,
    pub video_rect: [f32; 4],
    pub prefs: AppPreferences,
}

pub struct AppState {
    adb: AdbClient,
    config_dir: PathBuf,
    recordings_dir: PathBuf,
    prefs: Mutex<AppPreferences>,
    profiles: Mutex<Vec<KeymapProfile>>,
    video_surface: Mutex<Option<Arc<NativeVideoSurface>>>,
    scrcpy_session: Mutex<Option<Arc<ScrcpySession>>>,
    audio_player: Mutex<Option<Arc<GameAudioPlayer>>>,
    mic_bridge: Mutex<Option<Arc<PcMicBridge>>>,
    keymap: Mutex<Option<KeymapEngine>>,
    recorder: Arc<Mp4Recorder>,
    active_serial: Mutex<Option<String>>,
    active_mode: Mutex<String>,
    session_running: Arc<AtomicBool>,
    session_starting: Arc<AtomicBool>,
    is_hevc: Arc<AtomicBool>,
    screen_off: Mutex<bool>,
    edit_mode: Mutex<bool>,
    last_video_bounds: Mutex<(i32, i32, i32, i32, bool)>,
}

struct AtomicResetGuard(Arc<AtomicBool>);
impl Drop for AtomicResetGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn run_on_main_sync<T: Send + 'static>(
    app: &AppHandle,
    f: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    app.run_on_main_thread(move || {
        let _ = tx.send(f());
    })
    .map_err(|e| anyhow::anyhow!("run_on_main_thread failed: {e}"))?;
    rx.recv()
        .map_err(|_| anyhow::anyhow!("Main UI thread channel closed unexpectedly"))?
}

impl AppState {
    fn new() -> Self {
        let proj = ProjectDirs::from("com", "wasdplus", "WASDPlusPro");
        let config_dir = proj
            .as_ref()
            .map(|p| p.config_dir().to_path_buf())
            .unwrap_or_else(|| PathBuf::from("config"));
        let _ = std::fs::create_dir_all(&config_dir);

        let recordings_dir = directories::UserDirs::new()
            .and_then(|u| u.video_dir().map(|v| v.join("WASDPlusPro")))
            .unwrap_or_else(|| config_dir.join("recordings"));
        let _ = std::fs::create_dir_all(&recordings_dir);

        let mut prefs = load_json::<AppPreferences>(&config_dir.join("preferences.json")).unwrap_or_default();
        let mut migrated = false;
        if prefs.mic.sample_rate < 48000 {
            prefs.mic.sample_rate = 48000;
            migrated = true;
        }
        if prefs.mic.noise_gate_db > -55.0 {
            prefs.mic.noise_gate_db = -60.0;
            migrated = true;
        }
        if migrated {
            let _ = save_json(&config_dir.join("preferences.json"), &prefs);
        }
        let profiles = load_json::<Vec<KeymapProfile>>(&config_dir.join("profiles.json"))
            .filter(|v| !v.is_empty())
            .unwrap_or_else(default_profiles);

        Self {
            adb: AdbClient::new(None),
            config_dir,
            recordings_dir,
            prefs: Mutex::new(prefs),
            profiles: Mutex::new(profiles),
            video_surface: Mutex::new(None),
            scrcpy_session: Mutex::new(None),
            audio_player: Mutex::new(None),
            mic_bridge: Mutex::new(None),
            keymap: Mutex::new(None),
            recorder: Arc::new(Mp4Recorder::new()),
            active_serial: Mutex::new(None),
            active_mode: Mutex::new("gaming".into()),
            session_running: Arc::new(AtomicBool::new(false)),
            session_starting: Arc::new(AtomicBool::new(false)),
            is_hevc: Arc::new(AtomicBool::new(false)),
            screen_off: Mutex::new(false),
            edit_mode: Mutex::new(false),
            last_video_bounds: Mutex::new((0, 0, 960, 540, false)),
        }
    }

    fn resource_path(&self, name: &str) -> PathBuf {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let p = dir.join("resources").join(name);
                if p.exists() {
                    return p;
                }
            }
        }
        PathBuf::from("resources").join(name)
    }

    fn emit_overlay_state(&self, app: &AppHandle) {
        let prefs = self.prefs.lock().clone();
        let profiles = self.profiles.lock();
        let active_profile = profiles
            .iter()
            .find(|p| p.id == prefs.selected_profile_id)
            .or_else(|| profiles.first())
            .cloned();
        let active_scene = active_profile.as_ref().map(|p| p.active_scene.clone()).unwrap_or_else(|| "Combat".into());
        let aim_locked = self.keymap.lock().as_ref().is_some_and(|k| k.is_aim_locked());
        let edit_mode = *self.edit_mode.lock();
        let (_, _, w, h, visible) = *self.last_video_bounds.lock();
        let vr = self
            .video_surface
            .lock()
            .as_ref()
            .map(|v| {
                let (vx, vy, vw, vh) = v.viewport_rect();
                [vx, vy, vw, vh]
            })
            .unwrap_or([0.0, 0.0, w as f32, h as f32]);

        let payload = OverlaySyncPayload {
            visible,
            show_keys: prefs.show_hud_overlay,
            edit_mode,
            aim_locked,
            active_scene,
            profile: active_profile,
            video_rect: vr,
            prefs,
        };
        let _ = app.emit("overlay-sync", payload);
    }
}

fn load_json<T: for<'de> Deserialize<'de>>(path: &PathBuf) -> Option<T> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn save_json<T: Serialize>(path: &PathBuf, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(value)?;
    std::fs::write(path, text)?;
    Ok(())
}

#[tauri::command]
async fn list_devices(state: State<'_, Arc<AppState>>) -> Result<Vec<DeviceInfo>, String> {
    state.adb.list_devices().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn enable_wifi_adb(state: State<'_, Arc<AppState>>, serial: String) -> Result<String, String> {
    state.adb.enable_wifi_adb(&serial).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn pair_wireless(state: State<'_, Arc<AppState>>, address: String, code: String) -> Result<String, String> {
    state.adb.pair_wireless_debugging(&address, &code).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn connect_wifi(state: State<'_, Arc<AppState>>, address: String) -> Result<String, String> {
    state.adb.connect_wifi(&address).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn install_apk(state: State<'_, Arc<AppState>>, serial: String, path: String) -> Result<String, String> {
    state.adb.install_apk(&serial, &PathBuf::from(path)).await.map_err(|e| {
        let msg = e.to_string();
        if msg.contains("INSTALL_FAILED_USER_RESTRICTED") {
            "INSTALL_FAILED_USER_RESTRICTED: On Xiaomi/Redmi phones enable 'Install via USB' in Developer Options.".into()
        } else {
            msg
        }
    })
}

#[tauri::command]
async fn list_apps(state: State<'_, Arc<AppState>>, serial: String) -> Result<Vec<AndroidAppEntry>, String> {
    let apk = state.resource_path("wasd-companion.apk");
    state
        .adb
        .list_installed_apps(&serial, Some(&apk))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn launch_app(state: State<'_, Arc<AppState>>, serial: String, package_name: String) -> Result<(), String> {
    state.adb.launch_app(&serial, &package_name).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_files(state: State<'_, Arc<AppState>>, serial: String, remote_dir: String) -> Result<Vec<AndroidFileEntry>, String> {
    state.adb.list_dir(&serial, &remote_dir).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn push_file(state: State<'_, Arc<AppState>>, serial: String, local_path: String, remote_path: String) -> Result<(), String> {
    state.adb.push(&serial, &PathBuf::from(local_path), &remote_path).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn pull_file(state: State<'_, Arc<AppState>>, serial: String, remote_path: String, local_path: String) -> Result<String, String> {
    let candidate = PathBuf::from(&local_path);
    let dest = if candidate.is_absolute() {
        candidate
    } else {
        let base = directories::UserDirs::new()
            .and_then(|u| u.download_dir().map(|d| d.join("WASDPlusPro")))
            .unwrap_or_else(|| state.recordings_dir.clone());
        base.join(candidate)
    };
    state
        .adb
        .pull(&serial, &remote_path, &dest)
        .await
        .map_err(|e| e.to_string())?;
    Ok(dest.to_string_lossy().to_string())
}

#[tauri::command]
async fn delete_file(state: State<'_, Arc<AppState>>, serial: String, remote_path: String) -> Result<(), String> {
    state.adb.delete_path(&serial, &remote_path).await.map_err(|e| e.to_string())
}

#[tauri::command]
fn list_audio_devices() -> (Vec<AudioDeviceInfo>, Vec<AudioDeviceInfo>) {
    (list_capture_devices(), list_render_devices())
}

#[tauri::command]
fn load_preferences(state: State<'_, Arc<AppState>>) -> AppPreferences {
    state.prefs.lock().clone()
}

#[tauri::command]
fn save_preferences(app: AppHandle, state: State<'_, Arc<AppState>>, prefs: AppPreferences) -> Result<(), String> {
    *state.prefs.lock() = prefs.clone();
    save_json(&state.config_dir.join("preferences.json"), &prefs).map_err(|e| e.to_string())?;
    if let Some(vs) = state.video_surface.lock().as_ref() {
        vs.set_shader_params(prefs.stream.sharpen, prefs.stream.vibrance, prefs.stream.fit_mode);
    }
    if let Some(ap) = state.audio_player.lock().as_ref() {
        ap.update_settings(prefs.audio.clone());
    }
    if let Some(mb) = state.mic_bridge.lock().as_ref() {
        mb.update_settings(prefs.mic.clone());
    }
    if let Some(km) = state.keymap.lock().as_ref() {
        km.update_mouse(prefs.mouse.clone());
    }
    state.emit_overlay_state(&app);
    Ok(())
}

#[tauri::command]
fn load_profiles(state: State<'_, Arc<AppState>>) -> Vec<KeymapProfile> {
    state.profiles.lock().clone()
}

#[tauri::command]
fn save_profiles(app: AppHandle, state: State<'_, Arc<AppState>>, profiles: Vec<KeymapProfile>) -> Result<(), String> {
    *state.profiles.lock() = profiles.clone();
    save_json(&state.config_dir.join("profiles.json"), &profiles).map_err(|e| e.to_string())?;
    let active_id = state.prefs.lock().selected_profile_id.clone();
    if let Some(active) = profiles.iter().find(|p| p.id == active_id).cloned() {
        if let Some(km) = state.keymap.lock().as_ref() {
            km.update_profile(active);
        }
    }
    state.emit_overlay_state(&app);
    Ok(())
}

#[tauri::command]
async fn start_session(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    serial: String,
    mode: String,
    profile_id: Option<String>,
) -> Result<(), String> {
    if state.session_starting.swap(true, Ordering::SeqCst) {
        return Err("Session is already starting".into());
    }
    let _start_guard = AtomicResetGuard(state.session_starting.clone());

    stop_session_internal(&app, state.inner()).await;

    {
        let mut prefs = state.prefs.lock();
        if let Some(pid) = profile_id {
            prefs.selected_profile_id = pid;
        }
        *state.active_serial.lock() = Some(serial.clone());
        *state.active_mode.lock() = mode.clone();
        *state.screen_off.lock() = prefs.stream.turn_screen_off;
    }

    let prefs = state.prefs.lock().clone();
    let profile = state
        .profiles
        .lock()
        .iter()
        .find(|p| p.id == prefs.selected_profile_id)
        .cloned()
        .unwrap_or_else(|| default_profiles().remove(0));

    let main_win = app.get_webview_window("main").ok_or("Missing main window")?;
    let main_hwnd = main_win.hwnd().map_err(|e| e.to_string())?.0 as isize;
    let (bx, by, bw, bh, _) = *state.last_video_bounds.lock();
    let bw_init = bw.max(64);
    let bh_init = bh.max(64);

    let app_tel = app.clone();
    let surface = Arc::new(
        run_on_main_sync(&app, move || {
            NativeVideoSurface::create(
                main_hwnd,
                bx,
                by,
                bw_init,
                bh_init,
                Arc::new(move |vt: VideoTelemetry| {
                    let _ = app_tel.emit("video-telemetry", vt);
                }),
            )
        })
        .map_err(|e| e.to_string())?,
    );
    surface.set_shader_params(prefs.stream.sharpen, prefs.stream.vibrance, prefs.stream.fit_mode);
    let surf_pos = surface.clone();
    let _ = app.run_on_main_thread(move || {
        surf_pos.set_window_rect_ui_thread(bx, by, bw_init, bh_init, true);
    });
    *state.video_surface.lock() = Some(surface.clone());

    let launch_mode = match mode.as_str() {
        "virtual_display" => ScrcpyLaunchMode::VirtualDisplay {
            width: prefs.stream.virtual_display_width,
            height: prefs.stream.virtual_display_height,
            dpi: 320,
        },
        "camera_back" => ScrcpyLaunchMode::Camera { facing: "back".into() },
        "camera_front" => ScrcpyLaunchMode::Camera { facing: "front".into() },
        _ => ScrcpyLaunchMode::Normal,
    };

    let audio_player = if prefs.audio.game_audio_enabled && !matches!(launch_mode, ScrcpyLaunchMode::Camera { .. }) {
        GameAudioPlayer::start(prefs.audio.clone()).ok().map(Arc::new)
    } else {
        None
    };
    *state.audio_player.lock() = audio_player.clone();

    // Start unified Full-Duplex USB AudioPolicy Bridge BEFORE scrcpy-server so scrcpy doesn't hijack REMOTE_SUBMIX.
    if !matches!(launch_mode, ScrcpyLaunchMode::Camera { .. }) && (prefs.mic.enabled || prefs.audio.game_audio_enabled) {
        let mic_jar = state.resource_path("wasd-mic-server.jar");
        let app_mic = app.clone();
        let play_arg = if prefs.audio.game_audio_enabled { audio_player.clone() } else { None };
        match PcMicBridge::start_duplex(
            state.adb.clone(),
            mic_jar,
            serial.clone(),
            prefs.mic.clone(),
            prefs.mic.enabled,
            play_arg,
            move |mt: MicTelemetry| {
                let _ = app_mic.emit("mic-telemetry", mt);
            },
        )
        .await
        {
            Ok(mb) => {
                *state.mic_bridge.lock() = Some(Arc::new(mb));
            }
            Err(e) => {
                let msg = format!("MicBridge error: {e}");
                let _ = app.emit("session-log", &msg);
                let _ = app.emit(
                    "mic-telemetry",
                    MicTelemetry {
                        server_running: false,
                        status_message: msg,
                        ..Default::default()
                    },
                );
            }
        }
    }

    let duplex_audio_ok = state
        .mic_bridge
        .lock()
        .as_ref()
        .is_some_and(|m| m.is_duplex_playback_active());

    let surf_cb = surface.clone();
    let surf_pkt = surface.clone();
    let rec_v = state.recorder.clone();
    let rec_a = state.recorder.clone();
    let ap_cb = audio_player.clone();
    let hevc_flag = state.is_hevc.clone();
    let app_meta = app.clone();
    let app_sess = app.clone();
    let app_clip = app.clone();
    let app_log = app.clone();
    let app_closed = app.clone();
    let state_for_dim = state.inner().clone();

    let opts = ScrcpyOptions {
        serial: serial.clone(),
        server_path: state.resource_path("scrcpy-server"),
        max_size: prefs.stream.max_size,
        max_fps: prefs.stream.max_fps,
        bit_rate_mbps: prefs.stream.bit_rate_mbps,
        video_codec: prefs.stream.video_codec.clone(),
        audio_enabled: prefs.audio.game_audio_enabled && !duplex_audio_ok,
        audio_source: prefs.audio.audio_source.clone(),
        stay_awake: prefs.stream.stay_awake,
        show_touches: prefs.stream.show_touches,
        turn_screen_off: prefs.stream.turn_screen_off,
        mode: launch_mode,
    };

    let session = match ScrcpySession::start(
        state.adb.clone(),
        opts,
        ScrcpyCallbacks {
            on_device_meta: Box::new(move |name| {
                let _ = app_meta.emit("device-meta", name);
            }),
            on_video_session: Box::new(move |codec_id, w, h| {
                hevc_flag.store(codec_id == 0x6832_3635, Ordering::Relaxed);
                let _ = surf_cb.init_decoder(codec_id);
                if let Some(km) = state_for_dim.keymap.lock().as_ref() {
                    km.set_phone_dimensions(w as u16, h as u16);
                }
                state_for_dim.emit_overlay_state(&app_sess);
            }),
            on_video_packet: Box::new(move |payload, is_cfg, is_key, pts| {
                surf_pkt.submit_packet(&payload, is_cfg, is_key);
                rec_v.write_video(&payload, is_cfg, is_key, pts);
            }),
            on_audio_started: Box::new(|_| {}),
            on_audio_packet: Box::new(move |payload, is_cfg, pts| {
                if let Some(ap) = &ap_cb {
                    ap.submit_packet(&payload, is_cfg);
                }
                rec_a.write_audio(&payload, is_cfg, pts);
            }),
            on_clipboard_from_phone: Box::new(move |txt| {
                let _ = app_clip.emit("phone-clipboard", txt);
            }),
            on_log: Box::new(move |line| {
                let _ = app_log.emit("session-log", line);
            }),
            on_closed: Box::new(move |reason| {
                let _ = app_closed.emit("session-closed", reason.unwrap_or_default());
            }),
        },
    )
    .await
    {
        Ok(s) => s,
        Err(e) => {
            stop_session_internal(&app, state.inner()).await;
            return Err(e.to_string());
        }
    };

    let control = session.control();
    *state.scrcpy_session.lock() = Some(session);

    let mut km = KeymapEngine::from_control(profile, prefs.mouse.clone(), control.clone());
    let surf_aim = surface.clone();
    let app_ui_lock = app.clone();
    let st_aim = state.inner().clone();
    let app_aim = app.clone();
    let st_sc = state.inner().clone();
    let app_sc = app.clone();
    let st_ms = state.inner().clone();
    let app_ms = app.clone();
    km.set_callbacks(
        Arc::new(move |locked| {
            let surf_lock = surf_aim.clone();
            let _ = app_ui_lock.run_on_main_thread(move || {
                surf_lock.set_cursor_lock_ui_thread(locked);
            });
            st_aim.emit_overlay_state(&app_aim);
        }),
        Arc::new(move |_| {
            st_sc.emit_overlay_state(&app_sc);
        }),
    );
    km.set_mouse_callback(Arc::new(move |ms| {
        {
            let mut p = st_ms.prefs.lock();
            p.mouse = ms.clone();
            let _ = save_json(&st_ms.config_dir.join("preferences.json"), &*p);
        }
        let _ = app_ms.emit("mouse-settings-updated", ms);
        st_ms.emit_overlay_state(&app_ms);
    }));

    let enable_keymap = mode == "gaming";
    let st_key = state.inner().clone();
    let app_key = app.clone();
    let km_key = km.clone();
    let on_key: Arc<dyn Fn(&str, bool) + Send + Sync> = Arc::new(move |code: &str, down: bool| {
        if down {
            match code {
                "F8" => {
                    let next = {
                        let mut p = st_key.prefs.lock();
                        p.show_hud_overlay = !p.show_hud_overlay;
                        let _ = save_json(&st_key.config_dir.join("preferences.json"), &*p);
                        p.show_hud_overlay
                    };
                    st_key.emit_overlay_state(&app_key);
                    let _ = app_key.emit("hotkey-toggle-hud", next);
                    return;
                }
                "F9" => {
                    let _ = app_key.emit("hotkey-screenshot", ());
                    return;
                }
                "F11" => {
                    let _ = app_key.emit("hotkey-fullscreen", ());
                    return;
                }
                _ => {}
            }
        }
        let is_ptt = {
            let p = st_key.prefs.lock();
            p.mic.push_to_talk && p.mic.push_to_talk_key.eq_ignore_ascii_case(code)
        };
        if is_ptt {
            if let Some(mb) = st_key.mic_bridge.lock().as_ref() {
                mb.set_ptt_held(down);
            }
        }
        if enable_keymap && !*st_key.edit_mode.lock() {
            if down {
                km_key.handle_key_down(code);
            } else {
                km_key.handle_key_up(code);
            }
        }
    });
    surface.bind_input(
        if enable_keymap { Some(km.clone()) } else { None },
        Some(control),
        Some(on_key),
    );
    *state.keymap.lock() = Some(km);

    state.session_running.store(true, Ordering::SeqCst);

    if let Some(hud) = app.get_webview_window("hud-overlay") {
        let _ = hud.set_background_color(Some(tauri::window::Color(0, 0, 0, 0)));
        let _ = hud.set_ignore_cursor_events(true);
        if mode == "gaming" {
            if let Ok(inner_pos) = main_win.inner_position() {
                let _ = hud.set_position(PhysicalPosition::new(inner_pos.x + bx, inner_pos.y + by));
                let _ = hud.set_size(PhysicalSize::new(bw_init as u32, bh_init as u32));
            }
            let _ = hud.show();
        } else {
            let _ = hud.hide();
        }
    }
    state.emit_overlay_state(&app);
    Ok(())
}

async fn stop_session_internal(app: &AppHandle, state: &Arc<AppState>) {
    state.session_running.store(false, Ordering::SeqCst);
    if let Some(km) = state.keymap.lock().take() {
        km.stop();
        km.set_aim_locked(false);
        km.release_all();
    }
    if let Some(vs) = state.video_surface.lock().take() {
        let _ = run_on_main_sync(app, move || {
            vs.destroy_ui_thread();
            Ok(())
        });
    }
    let mb = state.mic_bridge.lock().take();
    if let Some(mb) = mb {
        mb.stop().await;
    }
    let sc = state.scrcpy_session.lock().take();
    if let Some(sc) = sc {
        sc.stop().await;
    }
    *state.audio_player.lock() = None;
    let _ = state.recorder.stop();
    *state.active_serial.lock() = None;
    *state.edit_mode.lock() = false;
    if let Some(hud) = app.get_webview_window("hud-overlay") {
        let _ = hud.hide();
    }
}

#[tauri::command]
async fn stop_session(app: AppHandle, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    stop_session_internal(&app, state.inner()).await;
    Ok(())
}

#[tauri::command]
async fn sync_video_bounds(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    visible: bool,
) -> Result<(), String> {
    *state.last_video_bounds.lock() = (x, y, width, height, visible);
    let vs = state.video_surface.lock().as_ref().cloned();
    if let Some(vs) = vs {
        let vs_ui = vs.clone();
        let _ = app.run_on_main_thread(move || {
            vs_ui.set_window_rect_ui_thread(x, y, width, height, visible);
        });
        let rw = width.max(32) as u32;
        let rh = height.max(32) as u32;
        let _ = tokio::task::spawn_blocking(move || {
            vs.resize(rw, rh);
        })
        .await;
    }
    let show_hud = visible
        && width >= 32
        && height >= 32
        && state.session_running.load(Ordering::Relaxed)
        && *state.active_mode.lock() == "gaming";
    if let (Some(main), Some(hud)) = (app.get_webview_window("main"), app.get_webview_window("hud-overlay")) {
        if show_hud {
            if let Ok(inner_pos) = main.inner_position() {
                let _ = hud.set_position(PhysicalPosition::new(inner_pos.x + x, inner_pos.y + y));
                let _ = hud.set_size(PhysicalSize::new(width as u32, height as u32));
                if !hud.is_visible().unwrap_or(false) {
                    let _ = hud.show();
                }
            }
        } else {
            let _ = hud.hide();
        }
    }
    state.emit_overlay_state(&app);
    Ok(())
}

#[tauri::command]
fn set_overlay_edit_mode(app: AppHandle, state: State<'_, Arc<AppState>>, editing: bool) {
    *state.edit_mode.lock() = editing;
    if editing {
        if let Some(km) = state.keymap.lock().as_ref() {
            km.set_aim_locked(false);
        }
    }
    if let Some(hud) = app.get_webview_window("hud-overlay") {
        let _ = hud.set_ignore_cursor_events(!editing);
        if editing {
            let _ = hud.set_focus();
        }
    }
    state.emit_overlay_state(&app);
}

#[tauri::command]
fn set_hud_visible(app: AppHandle, state: State<'_, Arc<AppState>>, visible: bool) -> Result<(), String> {
    {
        let mut p = state.prefs.lock();
        p.show_hud_overlay = visible;
        save_json(&state.config_dir.join("preferences.json"), &*p).map_err(|e| e.to_string())?;
    }
    state.emit_overlay_state(&app);
    Ok(())
}

#[tauri::command]
fn key_down(state: State<'_, Arc<AppState>>, code: String) -> bool {
    if state.prefs.lock().mic.push_to_talk && state.prefs.lock().mic.push_to_talk_key.eq_ignore_ascii_case(&code) {
        if let Some(mb) = state.mic_bridge.lock().as_ref() {
            mb.set_ptt_held(true);
        }
    }
    state.keymap.lock().as_ref().is_some_and(|km| km.handle_key_down(&code))
}

#[tauri::command]
fn key_up(state: State<'_, Arc<AppState>>, code: String) -> bool {
    if state.prefs.lock().mic.push_to_talk && state.prefs.lock().mic.push_to_talk_key.eq_ignore_ascii_case(&code) {
        if let Some(mb) = state.mic_bridge.lock().as_ref() {
            mb.set_ptt_held(false);
        }
    }
    state.keymap.lock().as_ref().is_some_and(|km| km.handle_key_up(&code))
}

#[tauri::command]
fn inject_text(state: State<'_, Arc<AppState>>, text: String) {
    if let Some(sc) = state.scrcpy_session.lock().as_ref() {
        sc.control().send(encode_inject_text(&text));
    }
}

#[tauri::command]
fn set_clipboard(state: State<'_, Arc<AppState>>, text: String, paste: bool) {
    if let Some(sc) = state.scrcpy_session.lock().as_ref() {
        sc.control().send(encode_set_clipboard(1, paste, &text));
    }
}

#[tauri::command]
fn send_android_action(state: State<'_, Arc<AppState>>, action: String) {
    let Some(sc) = state.scrcpy_session.lock().as_ref().cloned() else {
        return;
    };
    let c = sc.control();
    match action.as_str() {
        "back" => {
            c.send(encode_back_or_screen_on(KeyAction::Down));
            c.send(encode_back_or_screen_on(KeyAction::Up));
        }
        "home" => {
            c.send(encode_inject_keycode(KeyAction::Down, 3, 0, 0));
            c.send(encode_inject_keycode(KeyAction::Up, 3, 0, 0));
        }
        "recents" => {
            c.send(encode_inject_keycode(KeyAction::Down, 187, 0, 0));
            c.send(encode_inject_keycode(KeyAction::Up, 187, 0, 0));
        }
        "vol_up" => {
            c.send(encode_inject_keycode(KeyAction::Down, 24, 0, 0));
            c.send(encode_inject_keycode(KeyAction::Up, 24, 0, 0));
        }
        "vol_down" => {
            c.send(encode_inject_keycode(KeyAction::Down, 25, 0, 0));
            c.send(encode_inject_keycode(KeyAction::Up, 25, 0, 0));
        }
        "rotate" => c.send(encode_rotate_device()),
        "notifications" => c.send(encode_expand_notification_panel()),
        "toggle_screen" => {
            let mut off = state.screen_off.lock();
            *off = !*off;
            c.send(encode_set_display_power(!*off));
        }
        _ => {}
    }
}

#[tauri::command]
fn start_recording(state: State<'_, Arc<AppState>>) -> Result<String, String> {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let out = state.recordings_dir.join(format!("WASD_{ts}.mp4"));
    let (w, h) = state
        .scrcpy_session
        .lock()
        .as_ref()
        .map(|s| s.control().dimensions())
        .unwrap_or((1080, 2400));
    let is_hevc = state.is_hevc.load(Ordering::Relaxed);
    let has_audio = state.prefs.lock().audio.game_audio_enabled;
    state
        .recorder
        .start(&out, w as u32, h as u32, is_hevc, has_audio)
        .map_err(|e| e.to_string())?;
    Ok(out.to_string_lossy().to_string())
}

#[tauri::command]
fn stop_recording(state: State<'_, Arc<AppState>>) -> Result<Option<String>, String> {
    let path = state.recorder.stop().map_err(|e| e.to_string())?;
    Ok(path.map(|p| p.to_string_lossy().to_string()))
}

#[tauri::command]
fn take_screenshot(state: State<'_, Arc<AppState>>) -> Result<String, String> {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let out = state.recordings_dir.join(format!("WASD_Snap_{ts}.png"));
    let vs = state
        .video_surface
        .lock()
        .as_ref()
        .cloned()
        .ok_or_else(|| "No active video session".to_string())?;
    vs.capture_screenshot(&out).map_err(|e| e.to_string())?;
    Ok(out.to_string_lossy().to_string())
}

#[tauri::command]
fn list_recordings(state: State<'_, Arc<AppState>>) -> Vec<MediaFileItem> {
    let mut items = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&state.recordings_dir) {
        for entry in rd.flatten() {
            let path = entry.path();
            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
            if ext != "mp4" && ext != "png" {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                let modified_ms = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                items.push(MediaFileItem {
                    name: entry.file_name().to_string_lossy().to_string(),
                    path: path.to_string_lossy().to_string(),
                    is_video: ext == "mp4",
                    size_bytes: meta.len(),
                    modified_ms,
                });
            }
        }
    }
    items.sort_by(|a, b| b.modified_ms.cmp(&a.modified_ms));
    items
}

#[tauri::command]
fn open_recordings_folder(state: State<'_, Arc<AppState>>) {
    let _ = std::process::Command::new("explorer.exe").arg(&state.recordings_dir).spawn();
}

#[tauri::command]
async fn run_mic_selftest(state: State<'_, Arc<AppState>>, serial: String, sample_rate: u32) -> Result<String, String> {
    let jar = state.resource_path("wasd-mic-server.jar");
    state
        .adb
        .push(&serial, &jar, "/data/local/tmp/wasd-mic-server.jar")
        .await
        .map_err(|e| e.to_string())?;
    let cmd = format!("CLASSPATH=/data/local/tmp/wasd-mic-server.jar app_process / com.wasdplus.mic.MicServer --selftest {sample_rate}");
    let (code, stdout, stderr) = state.adb.run(&["-s", &serial, "shell", &cmd]).await.map_err(|e| e.to_string())?;
    if code != 0 {
        return Err(format!("Selftest failed ({code}): {stderr}"));
    }
    Ok(if stdout.trim().is_empty() { stderr } else { stdout.trim().to_string() })
}

#[tauri::command]
async fn run_companion_mic_test(state: State<'_, Arc<AppState>>, serial: String) -> Result<CompanionMicTestResult, String> {
    let apk = state.resource_path("wasd-companion.apk");
    state.adb.run_companion_mic_test(&serial, &apk).await.map_err(|e| {
        let msg = e.to_string();
        if msg.contains("INSTALL_FAILED_USER_RESTRICTED") {
            "INSTALL_FAILED_USER_RESTRICTED: Enable 'Install via USB' in Developer Options on Xiaomi/Redmi phones.".into()
        } else {
            msg
        }
    })
}

#[tauri::command]
async fn ensure_companion(state: State<'_, Arc<AppState>>, serial: String) -> Result<String, String> {
    let apk = state.resource_path("wasd-companion.apk");
    match state.adb.ensure_companion_version(&serial, &apk, 5).await {
        Ok(true) => Ok("installed".into()),
        Ok(false) => Ok("ready".into()),
        Err(e) => {
            let msg = e.to_string();
            if msg.contains("INSTALL_FAILED_USER_RESTRICTED") {
                Err("INSTALL_FAILED_USER_RESTRICTED".into())
            } else {
                Err(msg)
            }
        }
    }
}

#[tauri::command]
async fn get_foreground_package(state: State<'_, Arc<AppState>>, serial: String) -> Result<Option<String>, String> {
    state.adb.get_foreground_package(&serial).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_phone_dim_mode(state: State<'_, Arc<AppState>>, serial: String, dim: bool) -> Result<(), String> {
    state
        .adb
        .set_phone_brightness_dim(&serial, dim)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_phone_dnd(state: State<'_, Arc<AppState>>, serial: String, enabled: bool) -> Result<(), String> {
    state
        .adb
        .set_phone_dnd(&serial, enabled)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn test_pc_mic(input_device_index: i32) -> Result<String, String> {
    let (rms, peak, desc) = tokio::task::spawn_blocking(move || probe_pc_mic_level(input_device_index, 900))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    Ok(format!(
        "{desc} | RMS={:.1}% | Peak={:.1}%",
        (rms * 100.0).min(100.0),
        (peak * 100.0).min(100.0)
    ))
}

#[tauri::command]
async fn relock_game_audio(app: AppHandle, state: State<'_, Arc<AppState>>) -> Result<bool, String> {
    let serial = state
        .active_serial
        .lock()
        .clone()
        .ok_or_else(|| "No active session".to_string())?;
    let old_mb = state.mic_bridge.lock().take();
    if let Some(mb) = old_mb {
        mb.stop().await;
    }
    let prefs = state.prefs.lock().clone();
    let audio_player = state.audio_player.lock().clone();
    let mic_jar = state.resource_path("wasd-mic-server.jar");
    let app_mic = app.clone();
    let play_arg = if prefs.audio.game_audio_enabled { audio_player } else { None };
    let mb = PcMicBridge::start_duplex(
        state.adb.clone(),
        mic_jar,
        serial,
        prefs.mic.clone(),
        prefs.mic.enabled,
        play_arg,
        move |mt: MicTelemetry| {
            let _ = app_mic.emit("mic-telemetry", mt);
        },
    )
    .await
    .map_err(|e| e.to_string())?;
    let duplex = mb.is_duplex_playback_active();
    *state.mic_bridge.lock() = Some(Arc::new(mb));
    Ok(duplex)
}

#[tauri::command]
fn reset_profile_to_default(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    profile_id: String,
) -> Result<Vec<KeymapProfile>, String> {
    let defaults = default_profiles();
    let replacement = defaults.into_iter().find(|p| p.id == profile_id);
    let updated = {
        let mut profiles = state.profiles.lock();
        if let Some(def_p) = replacement.clone() {
            if let Some(slot) = profiles.iter_mut().find(|p| p.id == profile_id) {
                *slot = def_p;
            } else {
                profiles.push(def_p);
            }
        }
        let _ = save_json(&state.config_dir.join("profiles.json"), &*profiles);
        profiles.clone()
    };
    if let Some(active) = replacement {
        if let Some(km) = state.keymap.lock().as_ref() {
            km.update_profile(active);
        }
    }
    state.emit_overlay_state(&app);
    Ok(updated)
}

pub fn run() {
    let state = Arc::new(AppState::new());
    tauri::Builder::default()
        .manage(state)
        .setup(|app| {
            if let (Some(main), Some(hud)) = (app.get_webview_window("main"), app.get_webview_window("hud-overlay")) {
                let _ = hud.set_background_color(Some(tauri::window::Color(0, 0, 0, 0)));
                let _ = hud.set_ignore_cursor_events(true);
                if let (Ok(mh), Ok(hh)) = (main.hwnd(), hud.hwnd()) {
                    unsafe {
                        SetWindowLongPtrW(HWND(hh.0 as *mut _), GWLP_HWNDPARENT, mh.0 as isize);
                    }
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let tauri::WindowEvent::CloseRequested { .. } = event {
                    let app = window.app_handle();
                    let st = app.state::<Arc<AppState>>().inner().clone();
                    st.session_running.store(false, Ordering::SeqCst);
                    if let Some(km) = st.keymap.lock().take() {
                        km.stop();
                        km.set_aim_locked(false);
                        km.release_all();
                    }
                    // Already running on Win32 Main UI Thread inside CloseRequested!
                    if let Some(vs) = st.video_surface.lock().take() {
                        vs.destroy_ui_thread();
                    }
                    *st.audio_player.lock() = None;
                    let _ = st.recorder.stop();
                    let mb = st.mic_bridge.lock().take();
                    let sc = st.scrcpy_session.lock().take();
                    if mb.is_some() || sc.is_some() {
                        tauri::async_runtime::block_on(async {
                            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), async {
                                if let Some(m) = mb {
                                    m.stop().await;
                                }
                                if let Some(s) = sc {
                                    s.stop().await;
                                }
                            })
                            .await;
                        });
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            list_devices,
            enable_wifi_adb,
            pair_wireless,
            connect_wifi,
            install_apk,
            list_apps,
            launch_app,
            list_files,
            push_file,
            pull_file,
            delete_file,
            list_audio_devices,
            load_preferences,
            save_preferences,
            load_profiles,
            save_profiles,
            start_session,
            stop_session,
            sync_video_bounds,
            set_overlay_edit_mode,
            set_hud_visible,
            key_down,
            key_up,
            inject_text,
            set_clipboard,
            send_android_action,
            start_recording,
            stop_recording,
            take_screenshot,
            list_recordings,
            open_recordings_folder,
            run_mic_selftest,
            run_companion_mic_test,
            ensure_companion,
            get_foreground_package,
            set_phone_dim_mode,
            set_phone_dnd,
            test_pc_mic,
            relock_game_audio,
            reset_profile_to_default,
        ])
        .run(tauri::generate_context!())
        .expect("error while running WASD+ Pro");
}
