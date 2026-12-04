use anyhow::{Context, Result};
use byteorder::{BigEndian, ByteOrder};
use parking_lot::Mutex;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::io::AsyncBufReadExt;
use tokio::sync::mpsc;
use wasd_adb::AdbClient;

pub const SCRCPY_SERVER_VERSION: &str = "5.0.1";

pub const CODEC_H264: u32 = 0x6832_3634;
pub const CODEC_H265: u32 = 0x6832_3635;
pub const CODEC_OPUS: u32 = 0x6f70_7573;
pub const CODEC_RAW: u32 = 0x0072_6177;

pub const PACKET_FLAG_CONFIG: u64 = 1 << 62;
pub const PACKET_FLAG_KEY_FRAME: u64 = 1 << 61;
pub const PTS_MASK: u64 = (1 << 61) - 1;

pub const MSG_INJECT_KEYCODE: u8 = 0;
pub const MSG_INJECT_TEXT: u8 = 1;
pub const MSG_INJECT_TOUCH_EVENT: u8 = 2;
pub const MSG_INJECT_SCROLL_EVENT: u8 = 3;
pub const MSG_BACK_OR_SCREEN_ON: u8 = 4;
pub const MSG_EXPAND_NOTIFICATION_PANEL: u8 = 5;
pub const MSG_EXPAND_SETTINGS_PANEL: u8 = 6;
pub const MSG_COLLAPSE_PANELS: u8 = 7;
pub const MSG_GET_CLIPBOARD: u8 = 8;
pub const MSG_SET_CLIPBOARD: u8 = 9;
pub const MSG_SET_DISPLAY_POWER: u8 = 10;
pub const MSG_ROTATE_DEVICE: u8 = 11;
pub const MSG_UHID_CREATE: u8 = 12;
pub const MSG_UHID_INPUT: u8 = 13;
pub const MSG_UHID_DESTROY: u8 = 14;
pub const MSG_RESET_VIDEO: u8 = 17;

pub const DEVICE_MSG_CLIPBOARD: u8 = 0;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchAction {
    Down = 0,
    Up = 1,
    Move = 2,
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    Down = 0,
    Up = 1,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScrcpyFrameHeader {
    Session {
        width: u32,
        height: u32,
        is_client_resize: bool,
    },
    Media {
        is_config: bool,
        is_key_frame: bool,
        pts: u64,
        packet_size: u32,
    },
}

pub fn parse_frame_header(header12: &[u8; 12]) -> ScrcpyFrameHeader {
    let first_word = BigEndian::read_u32(&header12[0..4]);
    if (first_word & 0x8000_0000) != 0 {
        let width = BigEndian::read_u32(&header12[4..8]);
        let height = BigEndian::read_u32(&header12[8..12]);
        ScrcpyFrameHeader::Session {
            width,
            height,
            is_client_resize: (first_word & 1) != 0,
        }
    } else {
        let pts_and_flags = BigEndian::read_u64(&header12[0..8]);
        let is_config = (pts_and_flags & PACKET_FLAG_CONFIG) != 0;
        let is_key_frame = (pts_and_flags & PACKET_FLAG_KEY_FRAME) != 0;
        let pts = if is_config { 0 } else { pts_and_flags & PTS_MASK };
        let packet_size = BigEndian::read_u32(&header12[8..12]);
        ScrcpyFrameHeader::Media {
            is_config,
            is_key_frame,
            pts,
            packet_size,
        }
    }
}

pub fn encode_inject_touch_event(
    action: TouchAction,
    pointer_id: i64,
    x: i32,
    y: i32,
    screen_w: u16,
    screen_h: u16,
    pressure: f32,
    action_button: i32,
    buttons: i32,
) -> Vec<u8> {
    let mut buf = vec![0u8; 32];
    let w = screen_w.max(1);
    let h = screen_h.max(1);
    let cx = x.clamp(0, (w as i32) - 1);
    let cy = y.clamp(0, (h as i32) - 1);
    let u16_pressure = (pressure.clamp(0.0, 1.0) * 65535.0).round() as u16;

    buf[0] = MSG_INJECT_TOUCH_EVENT;
    buf[1] = action as u8;
    BigEndian::write_i64(&mut buf[2..10], pointer_id);
    BigEndian::write_i32(&mut buf[10..14], cx);
    BigEndian::write_i32(&mut buf[14..18], cy);
    BigEndian::write_u16(&mut buf[18..20], w);
    BigEndian::write_u16(&mut buf[20..22], h);
    BigEndian::write_u16(&mut buf[22..24], u16_pressure);
    BigEndian::write_i32(&mut buf[24..28], action_button);
    BigEndian::write_i32(&mut buf[28..32], buttons);
    buf
}

pub fn encode_inject_keycode(action: KeyAction, keycode: i32, repeat: i32, meta_state: i32) -> Vec<u8> {
    let mut buf = vec![0u8; 14];
    buf[0] = MSG_INJECT_KEYCODE;
    buf[1] = action as u8;
    BigEndian::write_i32(&mut buf[2..6], keycode);
    BigEndian::write_i32(&mut buf[6..10], repeat);
    BigEndian::write_i32(&mut buf[10..14], meta_state);
    buf
}

pub fn encode_inject_scroll_event(
    x: i32,
    y: i32,
    screen_w: u16,
    screen_h: u16,
    h_scroll: f32,
    v_scroll: f32,
    buttons: i32,
) -> Vec<u8> {
    let mut buf = vec![0u8; 21];
    let hf = ((h_scroll / 16.0).clamp(-1.0, 1.0) * 32767.0).round() as i16;
    let vf = ((v_scroll / 16.0).clamp(-1.0, 1.0) * 32767.0).round() as i16;

    buf[0] = MSG_INJECT_SCROLL_EVENT;
    BigEndian::write_i32(&mut buf[1..5], x);
    BigEndian::write_i32(&mut buf[5..9], y);
    BigEndian::write_u16(&mut buf[9..11], screen_w.max(1));
    BigEndian::write_u16(&mut buf[11..13], screen_h.max(1));
    BigEndian::write_i16(&mut buf[13..15], hf);
    BigEndian::write_i16(&mut buf[15..17], vf);
    BigEndian::write_i32(&mut buf[17..21], buttons);
    buf
}

pub fn encode_inject_text(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let len = bytes.len().min(300) as u32;
    let mut buf = Vec::with_capacity(5 + len as usize);
    buf.push(MSG_INJECT_TEXT);
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(&bytes[..len as usize]);
    buf
}

pub fn encode_set_clipboard(sequence: u64, paste: bool, text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let len = bytes.len().min(262_144) as u32;
    let mut buf = Vec::with_capacity(14 + len as usize);
    buf.push(MSG_SET_CLIPBOARD);
    buf.extend_from_slice(&sequence.to_be_bytes());
    buf.push(u8::from(paste));
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(&bytes[..len as usize]);
    buf
}

pub fn encode_get_clipboard(copy_key: u8) -> Vec<u8> {
    vec![MSG_GET_CLIPBOARD, copy_key]
}

pub fn encode_set_display_power(on: bool) -> Vec<u8> {
    vec![MSG_SET_DISPLAY_POWER, u8::from(on)]
}

pub fn encode_back_or_screen_on(action: KeyAction) -> Vec<u8> {
    vec![MSG_BACK_OR_SCREEN_ON, action as u8]
}

pub fn encode_expand_notification_panel() -> Vec<u8> {
    vec![MSG_EXPAND_NOTIFICATION_PANEL]
}

pub fn encode_rotate_device() -> Vec<u8> {
    vec![MSG_ROTATE_DEVICE]
}

pub fn encode_uhid_create_keyboard(id: u16) -> Vec<u8> {
    // Standard 8-byte boot keyboard HID descriptor
    const KBD_DESC: &[u8] = &[
        0x05, 0x01, 0x09, 0x06, 0xa1, 0x01, 0x05, 0x07, 0x19, 0xe0, 0x29, 0xe7,
        0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02, 0x95, 0x01,
        0x75, 0x08, 0x81, 0x01, 0x95, 0x05, 0x75, 0x01, 0x05, 0x08, 0x19, 0x01,
        0x29, 0x05, 0x91, 0x02, 0x95, 0x01, 0x75, 0x03, 0x91, 0x01, 0x95, 0x06,
        0x75, 0x08, 0x15, 0x00, 0x25, 0xff, 0x05, 0x07, 0x19, 0x00, 0x29, 0xff,
        0x81, 0x00, 0xc0,
    ];
    let name = b"WASDPlus KBD";
    let mut buf = Vec::with_capacity(10 + name.len() + KBD_DESC.len());
    buf.push(MSG_UHID_CREATE);
    buf.extend_from_slice(&id.to_be_bytes());
    buf.extend_from_slice(&0x18d1u16.to_be_bytes()); // Google VID
    buf.extend_from_slice(&0x4ee7u16.to_be_bytes());
    buf.push(name.len() as u8);
    buf.extend_from_slice(name);
    buf.extend_from_slice(&(KBD_DESC.len() as u16).to_be_bytes());
    buf.extend_from_slice(KBD_DESC);
    buf
}

pub fn encode_uhid_keyboard_input(id: u16, modifiers: u8, keys: [u8; 6]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(13);
    buf.push(MSG_UHID_INPUT);
    buf.extend_from_slice(&id.to_be_bytes());
    buf.extend_from_slice(&8u16.to_be_bytes());
    buf.push(modifiers);
    buf.push(0);
    buf.extend_from_slice(&keys);
    buf
}

#[derive(Debug, Clone)]
pub enum ScrcpyLaunchMode {
    Normal,
    VirtualDisplay { width: u32, height: u32, dpi: u32 },
    Camera { facing: String },
}

#[derive(Debug, Clone)]
pub struct ScrcpyOptions {
    pub serial: String,
    pub server_path: std::path::PathBuf,
    pub max_size: u32,
    pub max_fps: u32,
    pub bit_rate_mbps: u32,
    pub video_codec: String,
    pub audio_enabled: bool,
    pub audio_source: String,
    pub stay_awake: bool,
    pub show_touches: bool,
    pub turn_screen_off: bool,
    pub mode: ScrcpyLaunchMode,
}

#[derive(Clone)]
pub struct ScrcpyControlHandle {
    tx: mpsc::UnboundedSender<Vec<u8>>,
    dims: Arc<Mutex<(u16, u16)>>,
    alive: Arc<AtomicBool>,
}

impl ScrcpyControlHandle {
    pub fn send(&self, packet: Vec<u8>) {
        if self.alive.load(Ordering::Relaxed) {
            let _ = self.tx.send(packet);
        }
    }

    pub fn dimensions(&self) -> (u16, u16) {
        *self.dims.lock()
    }

    pub fn set_dimensions(&self, w: u16, h: u16) {
        if w > 0 && h > 0 {
            *self.dims.lock() = (w, h);
        }
    }

    pub fn stop(&self) {
        self.alive.store(false, Ordering::SeqCst);
    }
}

pub struct ScrcpyCallbacks {
    pub on_device_meta: Box<dyn Fn(String) + Send + Sync>,
    pub on_video_session: Box<dyn Fn(u32, u32, u32) + Send + Sync>,
    pub on_video_packet: Box<dyn Fn(Vec<u8>, bool, bool, u64) + Send + Sync>,
    pub on_audio_started: Box<dyn Fn(u32) + Send + Sync>,
    pub on_audio_packet: Box<dyn Fn(Vec<u8>, bool, u64) + Send + Sync>,
    pub on_clipboard_from_phone: Box<dyn Fn(String) + Send + Sync>,
    pub on_log: Box<dyn Fn(String) + Send + Sync>,
    pub on_closed: Box<dyn Fn(Option<String>) + Send + Sync>,
}

pub struct ScrcpySession {
    adb: AdbClient,
    serial: String,
    port: u16,
    control: ScrcpyControlHandle,
    server_child: Mutex<Option<tokio::process::Child>>,
}

impl ScrcpySession {
    pub async fn start(
        adb: AdbClient,
        opts: ScrcpyOptions,
        callbacks: ScrcpyCallbacks,
    ) -> Result<Arc<Self>> {
        let scid = (std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .subsec_nanos()
            ^ 0x5A5A_1337)
            & 0x7FFF_FFFF;
        let scid_hex = format!("{scid:08x}");
        let socket_name = format!("scrcpy_{scid_hex}");
        let local_port = get_free_port()?;

        adb.push(&opts.serial, &opts.server_path, "/data/local/tmp/scrcpy-server.jar")
            .await?;
        adb.forward(&opts.serial, local_port, &socket_name).await?;

        let is_camera = matches!(opts.mode, ScrcpyLaunchMode::Camera { .. });
        let audio_enabled = opts.audio_enabled && !is_camera;
        let safe_audio_src = if opts.audio_source.eq_ignore_ascii_case("playback") {
            "output"
        } else {
            &opts.audio_source
        };

        let mut args = vec![
            "CLASSPATH=/data/local/tmp/scrcpy-server.jar".to_string(),
            "app_process".to_string(),
            "/".to_string(),
            "com.genymobile.scrcpy.Server".to_string(),
            SCRCPY_SERVER_VERSION.to_string(),
            format!("scid={scid_hex}"),
            "log_level=info".to_string(),
            "tunnel_forward=true".to_string(),
            "video=true".to_string(),
            format!("audio={audio_enabled}"),
            format!("control={}", !is_camera),
            format!("video_codec={}", opts.video_codec),
            "audio_codec=opus".to_string(),
            format!("audio_source={safe_audio_src}"),
            "audio_dup=false".to_string(),
            format!("max_size={}", opts.max_size),
            format!("max_fps={}", opts.max_fps),
            format!("video_bit_rate={}", opts.bit_rate_mbps.clamp(2, 40) * 1_000_000),
            "audio_bit_rate=64000".to_string(),
            "send_dummy_byte=true".to_string(),
            "send_device_meta=true".to_string(),
            "send_stream_meta=true".to_string(),
            "send_frame_meta=true".to_string(),
            format!("stay_awake={}", opts.stay_awake),
            format!("show_touches={}", opts.show_touches),
            "power_on=true".to_string(),
            "cleanup=true".to_string(),
        ];

        match &opts.mode {
            ScrcpyLaunchMode::Normal => {}
            ScrcpyLaunchMode::VirtualDisplay { width, height, dpi } => {
                args.push(format!("new_display={width}x{height}/{dpi}"));
            }
            ScrcpyLaunchMode::Camera { facing } => {
                args.push("video_source=camera".to_string());
                args.push(format!("camera_facing={facing}"));
            }
        }

        let cmd_str = args.join(" ");
        let mut child = adb.spawn_shell(&opts.serial, &cmd_str)?;

        let callbacks = Arc::new(callbacks);
        let alive = Arc::new(AtomicBool::new(true));

        if let Some(out) = child.stdout.take() {
            let cb_l = callbacks.clone();
            let alive_l = alive.clone();
            tokio::spawn(async move {
                let mut lines = tokio::io::BufReader::new(out).lines();
                while alive_l.load(Ordering::Relaxed) {
                    match lines.next_line().await {
                        Ok(Some(line)) if !line.trim().is_empty() => (cb_l.on_log)(line),
                        Ok(Some(_)) => {}
                        _ => break,
                    }
                }
            });
        }
        if let Some(err) = child.stderr.take() {
            let cb_l = callbacks.clone();
            let alive_l = alive.clone();
            tokio::spawn(async move {
                let mut lines = tokio::io::BufReader::new(err).lines();
                while alive_l.load(Ordering::Relaxed) {
                    match lines.next_line().await {
                        Ok(Some(line)) if !line.trim().is_empty() => (cb_l.on_log)(format!("[scrcpy stderr] {line}")),
                        Ok(Some(_)) => {}
                        _ => break,
                    }
                }
            });
        }

        let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let dims = Arc::new(Mutex::new((1080u16, 2400u16)));
        let control = ScrcpyControlHandle {
            tx,
            dims: dims.clone(),
            alive: alive.clone(),
        };

        // Connect video socket and read dummy byte
        let mut v_sock = connect_video_with_dummy(local_port, &alive).await?;
        let a_sock = if audio_enabled {
            Some(connect_tcp(local_port)?)
        } else {
            None
        };
        let c_sock = if !is_camera {
            Some(connect_tcp(local_port)?)
        } else {
            None
        };

        if opts.turn_screen_off && !is_camera {
            control.send(encode_set_display_power(false));
        }

        let session = Arc::new(Self {
            adb,
            serial: opts.serial.clone(),
            port: local_port,
            control: control.clone(),
            server_child: Mutex::new(Some(child)),
        });

        // Video demux thread
        let cb_v = callbacks.clone();
        let alive_v = alive.clone();
        let dims_v = dims.clone();
        std::thread::Builder::new()
            .name("scrcpy-video-demux".into())
            .spawn(move || {
                let mut dev_meta = [0u8; 64];
                if v_sock.read_exact(&mut dev_meta).is_err() {
                    alive_v.store(false, Ordering::SeqCst);
                    (cb_v.on_closed)(Some("Failed to read scrcpy device metadata".into()));
                    return;
                }
                let nul = dev_meta.iter().position(|&b| b == 0).unwrap_or(64);
                let dev_name = String::from_utf8_lossy(&dev_meta[..nul]).trim().to_string();
                (cb_v.on_device_meta)(dev_name);

                let mut codec_buf = [0u8; 4];
                if v_sock.read_exact(&mut codec_buf).is_err() {
                    alive_v.store(false, Ordering::SeqCst);
                    (cb_v.on_closed)(Some("Failed to read scrcpy video codec ID".into()));
                    return;
                }
                let codec_id = BigEndian::read_u32(&codec_buf);

                let mut hdr = [0u8; 12];
                while alive_v.load(Ordering::Relaxed) {
                    if v_sock.read_exact(&mut hdr).is_err() {
                        break;
                    }
                    match parse_frame_header(&hdr) {
                        ScrcpyFrameHeader::Session { width, height, .. } => {
                            if width > 0 && height > 0 {
                                *dims_v.lock() = (width as u16, height as u16);
                                (cb_v.on_video_session)(codec_id, width, height);
                            }
                        }
                        ScrcpyFrameHeader::Media {
                            is_config,
                            is_key_frame,
                            pts,
                            packet_size,
                        } => {
                            if packet_size == 0 || packet_size > 32 * 1024 * 1024 {
                                break;
                            }
                            let mut payload = vec![0u8; packet_size as usize];
                            if v_sock.read_exact(&mut payload).is_err() {
                                break;
                            }
                            (cb_v.on_video_packet)(payload, is_config, is_key_frame, pts);
                        }
                    }
                }
                if alive_v.swap(false, Ordering::SeqCst) {
                    (cb_v.on_closed)(Some("Video stream disconnected".into()));
                }
            })?;

        // Audio demux thread
        if let Some(mut a_sock) = a_sock {
            let cb_a = callbacks.clone();
            let alive_a = alive.clone();
            std::thread::Builder::new()
                .name("scrcpy-audio-demux".into())
                .spawn(move || {
                    let mut codec_buf = [0u8; 4];
                    if a_sock.read_exact(&mut codec_buf).is_err() {
                        return;
                    }
                    let codec_id = BigEndian::read_u32(&codec_buf);
                    if codec_id <= 1 {
                        (cb_a.on_log)("Android audio stream disabled by device".into());
                        return;
                    }
                    (cb_a.on_audio_started)(codec_id);
                    let mut hdr = [0u8; 12];
                    while alive_a.load(Ordering::Relaxed) {
                        if a_sock.read_exact(&mut hdr).is_err() {
                            break;
                        }
                        if let ScrcpyFrameHeader::Media {
                            is_config,
                            pts,
                            packet_size,
                            ..
                        } = parse_frame_header(&hdr)
                        {
                            if packet_size == 0 || packet_size > 2 * 1024 * 1024 {
                                continue;
                            }
                            let mut payload = vec![0u8; packet_size as usize];
                            if a_sock.read_exact(&mut payload).is_err() {
                                break;
                            }
                            (cb_a.on_audio_packet)(payload, is_config, pts);
                        }
                    }
                })?;
        }

        // Control writer + Device message reader threads
        if let Some(mut c_sock) = c_sock {
            let mut c_read = c_sock.try_clone()?;
            let alive_cw = alive.clone();
            std::thread::Builder::new()
                .name("scrcpy-ctrl-tx".into())
                .spawn(move || {
                    while alive_cw.load(Ordering::Relaxed) {
                        match rx.try_recv() {
                            Ok(pkt) => {
                                if c_sock.write_all(&pkt).is_err() {
                                    break;
                                }
                            }
                            Err(mpsc::error::TryRecvError::Empty) => {
                                std::thread::sleep(std::time::Duration::from_millis(1));
                            }
                            Err(mpsc::error::TryRecvError::Disconnected) => break,
                        }
                    }
                })?;

            let alive_cr = alive;
            let cb_cr = callbacks;
            std::thread::Builder::new()
                .name("scrcpy-ctrl-rx".into())
                .spawn(move || {
                    let mut kind = [0u8; 1];
                    while alive_cr.load(Ordering::Relaxed) {
                        if c_read.read_exact(&mut kind).is_err() {
                            break;
                        }
                        if kind[0] == DEVICE_MSG_CLIPBOARD {
                            let mut len_buf = [0u8; 4];
                            if c_read.read_exact(&mut len_buf).is_err() {
                                break;
                            }
                            let len = BigEndian::read_u32(&len_buf) as usize;
                            if len > 262_144 {
                                break;
                            }
                            let mut text_buf = vec![0u8; len];
                            if c_read.read_exact(&mut text_buf).is_err() {
                                break;
                            }
                            if let Ok(txt) = String::from_utf8(text_buf) {
                                (cb_cr.on_clipboard_from_phone)(txt);
                            }
                        } else {
                            // Unknown device message type (e.g., ACK_CLIPBOARD u64)
                            let mut seq = [0u8; 8];
                            if c_read.read_exact(&mut seq).is_err() {
                                break;
                            }
                        }
                    }
                })?;
        }

        Ok(session)
    }

    pub fn control(&self) -> ScrcpyControlHandle {
        self.control.clone()
    }

    pub async fn stop(&self) {
        self.control.stop();
        let child = self.server_child.lock().take();
        if let Some(mut child) = child {
            let _ = child.kill().await;
        }
        self.adb.remove_forward(&self.serial, self.port).await;
    }
}

fn get_free_port() -> Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    Ok(listener.local_addr()?.port())
}

fn connect_tcp(port: u16) -> Result<TcpStream> {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .with_context(|| format!("Failed connecting to 127.0.0.1:{port}"))?;
    stream.set_nodelay(true)?;
    Ok(stream)
}

async fn connect_video_with_dummy(port: u16, alive: &AtomicBool) -> Result<TcpStream> {
    for _ in 0..45 {
        if !alive.load(Ordering::Relaxed) {
            anyhow::bail!("Session stopped");
        }
        let res = tokio::task::spawn_blocking(move || -> Option<TcpStream> {
            let sock = connect_tcp(port).ok()?;
            let _ = sock.set_read_timeout(Some(std::time::Duration::from_millis(500)));
            let mut dummy = [0u8; 1];
            let mut s = sock;
            if s.read_exact(&mut dummy).is_ok() {
                let _ = s.set_read_timeout(None);
                Some(s)
            } else {
                None
            }
        })
        .await;
        if let Ok(Some(sock)) = res {
            return Ok(sock);
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    anyhow::bail!("Timed out connecting to scrcpy-server video socket")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_session_header_with_zero_payload() {
        let mut h = [0u8; 12];
        BigEndian::write_u32(&mut h[0..4], 0x8000_0001);
        BigEndian::write_u32(&mut h[4..8], 2400);
        BigEndian::write_u32(&mut h[8..12], 1080);

        assert_eq!(
            parse_frame_header(&h),
            ScrcpyFrameHeader::Session {
                width: 2400,
                height: 1080,
                is_client_resize: true,
            }
        );
    }

    #[test]
    fn encodes_32_byte_touch_event() {
        let pkt = encode_inject_touch_event(TouchAction::Down, 4, 1200, 540, 2400, 1080, 1.0, 0, 0);
        assert_eq!(pkt.len(), 32);
        assert_eq!(pkt[0], MSG_INJECT_TOUCH_EVENT);
        assert_eq!(pkt[1], 0);
        assert_eq!(BigEndian::read_i64(&pkt[2..10]), 4);
        assert_eq!(BigEndian::read_i32(&pkt[10..14]), 1200);
        assert_eq!(BigEndian::read_i32(&pkt[14..18]), 540);
        assert_eq!(BigEndian::read_u16(&pkt[18..20]), 2400);
        assert_eq!(BigEndian::read_u16(&pkt[20..22]), 1080);
        assert_eq!(BigEndian::read_u16(&pkt[22..24]), 0xffff);
    }
}
