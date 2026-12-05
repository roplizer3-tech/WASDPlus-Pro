use anyhow::Result;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use ffmpeg_sys_next as ff;
use nnnoiseless::DenoiseState;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::io::AsyncBufReadExt;
use wasd_adb::AdbClient;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDeviceInfo {
    pub index: i32,
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EqSettings {
    pub preset: String, // "flat" | "footsteps" | "bass" | "vocal" | "custom"
    pub bands_db: [f32; 5], // 120Hz, 400Hz, 1kHz, 3.2kHz, 8kHz
}

impl Default for EqSettings {
    fn default() -> Self {
        Self {
            preset: "footsteps".into(),
            bands_db: [-2.5, -1.0, 1.5, 5.5, 3.5],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioSettings {
    pub game_audio_enabled: bool,
    pub game_volume: f32,
    pub audio_source: String,
    pub eq: EqSettings,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            game_audio_enabled: true,
            game_volume: 1.0,
            audio_source: "output".into(),
            eq: EqSettings::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MicSettings {
    pub enabled: bool,
    pub input_device_index: i32,
    pub sample_rate: u32,
    pub gain: f32,
    pub noise_gate_db: f32,
    pub ai_denoise: bool,
    pub push_to_talk: bool,
    pub push_to_talk_key: String,
    pub muted: bool,
    pub passthrough_output_index: i32,
}

impl Default for MicSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            input_device_index: -1,
            sample_rate: 48000,
            gain: 2.0,
            noise_gate_db: -60.0,
            ai_denoise: true,
            push_to_talk: false,
            push_to_talk_key: "KeyV".into(),
            muted: false,
            passthrough_output_index: -1,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MicTelemetry {
    pub server_running: bool,
    pub android_socket_connected: bool,
    pub pc_input_rms_norm: f64,
    pub android_rx_bytes: u64,
    pub android_rx_rms: i32,
    pub android_rx_peak: i32,
    pub active_android_recordings: i32,
    pub submix_active_on_android: bool,
    #[serde(default)]
    pub audio_mode: i32,
    #[serde(default)]
    pub duplex_playback_active: bool,
    #[serde(default)]
    pub playback_rx_rms: i32,
    pub active_sources_raw: String,
    pub status_message: String,
}

/// Peaking biquad filter for 5-band real-time game EQ
#[derive(Debug, Clone)]
pub struct BiquadFilter {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: [f32; 2],
    z2: [f32; 2],
}

impl BiquadFilter {
    pub fn peaking(sample_rate: f32, freq: f32, q: f32, gain_db: f32) -> Self {
        if gain_db.abs() < 0.05 {
            return Self {
                b0: 1.0,
                b1: 0.0,
                b2: 0.0,
                a1: 0.0,
                a2: 0.0,
                z1: [0.0; 2],
                z2: [0.0; 2],
            };
        }
        let a = 10.0f32.powf(gain_db / 40.0);
        let w0 = 2.0 * std::f32::consts::PI * freq / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);

        let b0 = 1.0 + alpha * a;
        let b1 = -2.0 * cos_w0;
        let b2 = 1.0 - alpha * a;
        let a0 = 1.0 + alpha / a;
        let a1 = -2.0 * cos_w0;
        let a2 = 1.0 - alpha / a;

        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
            z1: [0.0; 2],
            z2: [0.0; 2],
        }
    }

    #[inline]
    pub fn process(&mut self, ch: usize, x: f32) -> f32 {
        let y = self.b0 * x + self.z1[ch];
        self.z1[ch] = self.b1 * x - self.a1 * y + self.z2[ch];
        self.z2[ch] = self.b2 * x - self.a2 * y;
        y
    }
}

pub struct EqBank {
    filters: [BiquadFilter; 5],
}

impl EqBank {
    const FREQS: [f32; 5] = [120.0, 400.0, 1000.0, 3200.0, 8000.0];

    pub fn new(sample_rate: f32, bands_db: &[f32; 5]) -> Self {
        Self {
            filters: [
                BiquadFilter::peaking(sample_rate, Self::FREQS[0], 1.1, bands_db[0]),
                BiquadFilter::peaking(sample_rate, Self::FREQS[1], 1.1, bands_db[1]),
                BiquadFilter::peaking(sample_rate, Self::FREQS[2], 1.1, bands_db[2]),
                BiquadFilter::peaking(sample_rate, Self::FREQS[3], 1.2, bands_db[3]),
                BiquadFilter::peaking(sample_rate, Self::FREQS[4], 1.0, bands_db[4]),
            ],
        }
    }

    pub fn process_stereo_interleaved(&mut self, samples: &mut [f32], gain: f32) {
        for frame in samples.chunks_exact_mut(2) {
            let mut l = frame[0];
            let mut r = frame[1];
            for f in &mut self.filters {
                l = f.process(0, l);
                r = f.process(1, r);
            }
            frame[0] = (l * gain).clamp(-1.0, 1.0);
            frame[1] = (r * gain).clamp(-1.0, 1.0);
        }
    }
}

pub fn list_capture_devices() -> Vec<AudioDeviceInfo> {
    let mut out = vec![AudioDeviceInfo {
        index: -1,
        name: "System Default Microphone".into(),
        is_default: true,
    }];
    let host = cpal::default_host();
    if let Ok(devs) = host.input_devices() {
        for (i, d) in devs.enumerate() {
            out.push(AudioDeviceInfo {
                index: i as i32,
                name: d.name().unwrap_or_else(|_| format!("Microphone #{i}")),
                is_default: false,
            });
        }
    }
    out
}

pub fn list_render_devices() -> Vec<AudioDeviceInfo> {
    let mut out = vec![AudioDeviceInfo {
        index: -1,
        name: "Disabled (Direct AudioPolicy)".into(),
        is_default: true,
    }];
    let host = cpal::default_host();
    if let Ok(devs) = host.output_devices() {
        for (i, d) in devs.enumerate() {
            out.push(AudioDeviceInfo {
                index: i as i32,
                name: d.name().unwrap_or_else(|_| format!("Speaker #{i}")),
                is_default: false,
            });
        }
    }
    out
}

struct OpusState {
    codec_ctx: *mut ff::AVCodecContext,
    swr_ctx: *mut ff::SwrContext,
    frame: *mut ff::AVFrame,
    pkt: *mut ff::AVPacket,
    out_buf: *mut f32,
    out_cap: usize,
    out_rate: u32,
}

unsafe impl Send for OpusState {}

pub struct GameAudioPlayer {
    ring: Arc<Mutex<VecDeque<f32>>>,
    out_rate: u32,
    settings: Arc<Mutex<AudioSettings>>,
    eq: Arc<Mutex<EqBank>>,
    pcm_resamplers: Mutex<(LinearResampler, LinearResampler)>,
    decoder: Mutex<Option<OpusState>>,
    alive: Arc<AtomicBool>,
}

/// Stateful linear resampler that maintains fractional phase across audio chunks.
pub struct LinearResampler {
    src_rate: u32,
    dst_rate: u32,
    pos: f64,
    prev: f32,
    has_prev: bool,
}

impl LinearResampler {
    pub fn new(src_rate: u32, dst_rate: u32) -> Self {
        Self {
            src_rate: src_rate.max(8000),
            dst_rate: dst_rate.max(8000),
            pos: 0.0,
            prev: 0.0,
            has_prev: false,
        }
    }

    pub fn reset_if_changed(&mut self, src_rate: u32, dst_rate: u32) {
        let s = src_rate.max(8000);
        let d = dst_rate.max(8000);
        if self.src_rate != s || self.dst_rate != d {
            self.src_rate = s;
            self.dst_rate = d;
            self.pos = 0.0;
            self.prev = 0.0;
            self.has_prev = false;
        }
    }

    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        if input.is_empty() {
            return Vec::new();
        }
        if self.src_rate == self.dst_rate {
            self.prev = *input.last().unwrap_or(&0.0);
            self.has_prev = true;
            return input.to_vec();
        }
        if !self.has_prev {
            self.prev = input[0];
            self.has_prev = true;
        }
        let step = self.src_rate as f64 / self.dst_rate as f64;
        let len = input.len();
        let est = ((len as f64) / step).ceil() as usize + 2;
        let mut out = Vec::with_capacity(est);
        let limit = (len - 1) as f64;

        while self.pos < limit {
            if self.pos < 0.0 {
                let t = (self.pos + 1.0).clamp(0.0, 1.0) as f32;
                out.push(self.prev * (1.0 - t) + input[0] * t);
            } else {
                let idx = (self.pos as usize).min(len - 2);
                let t = (self.pos - idx as f64).clamp(0.0, 1.0) as f32;
                out.push(input[idx] * (1.0 - t) + input[idx + 1] * t);
            }
            self.pos += step;
        }

        self.prev = input[len - 1];
        self.pos -= len as f64;
        out
    }
}

/// Push interleaved stereo floats while keeping frame alignment and trimming bursts to target_frames.
pub fn push_stereo_capped(
    q: &mut VecDeque<f32>,
    stereo: &[f32],
    max_frames: usize,
    target_frames: usize,
) {
    if q.len() % 2 != 0 {
        q.pop_front();
    }
    let usable_len = stereo.len() - (stereo.len() % 2);
    if usable_len == 0 {
        return;
    }
    let s = &stereo[..usable_len];
    let max_floats = max_frames.max(1) * 2;
    let target_floats = target_frames.max(1).min(max_frames.max(1)) * 2;

    if q.len() + s.len() > max_floats {
        if s.len() >= target_floats {
            q.clear();
            q.extend(s[s.len() - target_floats..].iter().copied());
            return;
        }
        let keep_q = target_floats.saturating_sub(s.len());
        let drop_floats = q.len().saturating_sub(keep_q);
        let drop_even = (drop_floats + (drop_floats % 2)).min(q.len());
        q.drain(..drop_even);
    }
    q.extend(s.iter().copied());
}

impl GameAudioPlayer {
    pub fn start(settings: AudioSettings) -> Result<Self> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| anyhow::anyhow!("No default WASAPI output device"))?;

        let cfg = device.default_output_config()?;
        let out_rate = cfg.sample_rate().0;

        let ring = Arc::new(Mutex::new(VecDeque::<f32>::with_capacity(48000)));
        let eq = Arc::new(Mutex::new(EqBank::new(out_rate as f32, &settings.eq.bands_db)));
        let settings_arc = Arc::new(Mutex::new(settings));
        let alive = Arc::new(AtomicBool::new(true));

        let ring_c = ring.clone();
        let alive_t = alive.clone();
        let (init_tx, init_rx) = std::sync::mpsc::sync_channel::<Result<()>>(1);
        std::thread::Builder::new()
            .name("wasd-wasapi-out".into())
            .spawn(move || {
                let res = (|| -> Result<cpal::Stream> {
                    let host = cpal::default_host();
                    let dev = host
                        .default_output_device()
                        .ok_or_else(|| anyhow::anyhow!("No default WASAPI output device"))?;
                    let c = dev.default_output_config()?;
                    let out_channels = c.channels() as usize;
                    let stream = dev.build_output_stream(
                        &c.into(),
                        move |data: &mut [f32], _| {
                            let mut q = ring_c.lock();
                            if out_channels == 2 {
                                for s in data.iter_mut() {
                                    *s = q.pop_front().unwrap_or(0.0);
                                }
                            } else {
                                for frame in data.chunks_mut(out_channels) {
                                    let l = q.pop_front().unwrap_or(0.0);
                                    let r = q.pop_front().unwrap_or(l);
                                    for (ci, sample) in frame.iter_mut().enumerate() {
                                        *sample = if ci == 0 { l } else if ci == 1 { r } else { 0.0 };
                                    }
                                }
                            }
                        },
                        |_| {},
                        None,
                    )?;
                    stream.play()?;
                    Ok(stream)
                })();
                match res {
                    Ok(stream) => {
                        let _ = init_tx.send(Ok(()));
                        while alive_t.load(Ordering::Relaxed) {
                            std::thread::sleep(std::time::Duration::from_millis(40));
                        }
                        drop(stream);
                    }
                    Err(e) => {
                        let _ = init_tx.send(Err(e));
                    }
                }
            })?;
        init_rx.recv()??;

        let dec = Self::init_opus(None, out_rate)?;
        Ok(Self {
            ring,
            out_rate,
            settings: settings_arc,
            eq,
            pcm_resamplers: Mutex::new((
                LinearResampler::new(16000, out_rate),
                LinearResampler::new(16000, out_rate),
            )),
            decoder: Mutex::new(Some(dec)),
            alive,
        })
    }

    pub fn update_settings(&self, new_settings: AudioSettings) {
        *self.eq.lock() = EqBank::new(self.out_rate as f32, &new_settings.eq.bands_db);
        *self.settings.lock() = new_settings;
    }

    pub fn submit_pcm16(&self, bytes: &[u8], src_rate: u32, channels: u16) {
        if !self.alive.load(Ordering::Relaxed) || bytes.len() < 2 {
            return;
        }
        let rate = src_rate.max(8000);
        let mut stereo: Vec<f32> = if channels == 1 {
            let mono: Vec<f32> = bytes
                .chunks_exact(2)
                .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0)
                .collect();
            let res = {
                let mut resamplers = self.pcm_resamplers.lock();
                resamplers.0.reset_if_changed(rate, self.out_rate);
                resamplers.0.process(&mono)
            };
            let mut st = Vec::with_capacity(res.len() * 2);
            for s in res {
                st.push(s);
                st.push(s);
            }
            st
        } else {
            let mut left = Vec::with_capacity(bytes.len() / 4);
            let mut right = Vec::with_capacity(bytes.len() / 4);
            for c in bytes.chunks_exact(4) {
                left.push(i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0);
                right.push(i16::from_le_bytes([c[2], c[3]]) as f32 / 32768.0);
            }
            let (rl, rr) = {
                let mut resamplers = self.pcm_resamplers.lock();
                resamplers.0.reset_if_changed(rate, self.out_rate);
                resamplers.1.reset_if_changed(rate, self.out_rate);
                (resamplers.0.process(&left), resamplers.1.process(&right))
            };
            let n = rl.len().min(rr.len());
            let mut st = Vec::with_capacity(n * 2);
            for i in 0..n {
                st.push(rl[i]);
                st.push(rr[i]);
            }
            st
        };

        if stereo.is_empty() {
            return;
        }
        let s = self.settings.lock().clone();
        if !s.game_audio_enabled {
            stereo.fill(0.0);
        } else {
            self.eq.lock().process_stereo_interleaved(&mut stereo, s.game_volume);
        }
        let mut q = self.ring.lock();
        let max_frames = (self.out_rate as usize * 60) / 1000;
        let target_frames = (self.out_rate as usize * 30) / 1000;
        push_stereo_capped(&mut q, &stereo, max_frames, target_frames);
    }

    fn init_opus(extradata: Option<&[u8]>, out_rate: u32) -> Result<OpusState> {
        unsafe {
            let codec = ff::avcodec_find_decoder(ff::AVCodecID::AV_CODEC_ID_OPUS);
            if codec.is_null() {
                anyhow::bail!("Opus decoder not found in FFmpeg");
            }
            let ctx = ff::avcodec_alloc_context3(codec);
            (*ctx).sample_rate = 48000;
            ff::av_channel_layout_default(&mut (*ctx).ch_layout, 2);
            if let Some(extra) = extradata {
                if !extra.is_empty() {
                    let buf = ff::av_malloc(extra.len() + ff::AV_INPUT_BUFFER_PADDING_SIZE as usize) as *mut u8;
                    ptr::copy_nonoverlapping(extra.as_ptr(), buf, extra.len());
                    ptr::write_bytes(buf.add(extra.len()), 0, ff::AV_INPUT_BUFFER_PADDING_SIZE as usize);
                    (*ctx).extradata = buf;
                    (*ctx).extradata_size = extra.len() as i32;
                }
            }
            let err = ff::avcodec_open2(ctx, codec, ptr::null_mut());
            if err < 0 {
                let mut c = ctx;
                ff::avcodec_free_context(&mut c);
                anyhow::bail!("avcodec_open2(Opus) failed: {err}");
            }
            Ok(OpusState {
                codec_ctx: ctx,
                swr_ctx: ptr::null_mut(),
                frame: ff::av_frame_alloc(),
                pkt: ff::av_packet_alloc(),
                out_buf: ptr::null_mut(),
                out_cap: 0,
                out_rate,
            })
        }
    }

    pub fn submit_packet(&self, payload: &[u8], is_config: bool) {
        let mut guard = self.decoder.lock();
        let Some(st) = guard.as_mut() else {
            return;
        };
        if is_config {
            let rate = st.out_rate;
            if let Ok(new_dec) = Self::init_opus(Some(payload), rate) {
                Self::free_opus(st);
                *st = new_dec;
            }
            return;
        }

        unsafe {
            ff::av_packet_unref(st.pkt);
            if ff::av_new_packet(st.pkt, payload.len() as i32) < 0 {
                return;
            }
            if !payload.is_empty() {
                ptr::copy_nonoverlapping(payload.as_ptr(), (*st.pkt).data, payload.len());
            }
            let send_res = ff::avcodec_send_packet(st.codec_ctx, st.pkt);
            ff::av_packet_unref(st.pkt);
            if send_res < 0 {
                return;
            }
            while ff::avcodec_receive_frame(st.codec_ctx, st.frame) >= 0 {
                let nb = (*st.frame).nb_samples;
                if nb > 0 {
                    if st.swr_ctx.is_null() {
                        let mut out_layout = std::mem::zeroed::<ff::AVChannelLayout>();
                        ff::av_channel_layout_default(&mut out_layout, 2);
                        let mut swr: *mut ff::SwrContext = ptr::null_mut();
                        let src_rate = (*st.frame).sample_rate.max(48000);
                        let src_fmt = std::mem::transmute::<i32, ff::AVSampleFormat>((*st.frame).format);
                        if ff::swr_alloc_set_opts2(
                            &mut swr,
                            &out_layout,
                            ff::AVSampleFormat::AV_SAMPLE_FMT_FLT,
                            st.out_rate as i32,
                            &(*st.frame).ch_layout,
                            src_fmt,
                            src_rate,
                            0,
                            ptr::null_mut(),
                        ) >= 0 && ff::swr_init(swr) >= 0
                        {
                            st.swr_ctx = swr;
                        }
                    }

                    if !st.swr_ctx.is_null() {
                        let max_out = (nb as usize * st.out_rate as usize / 48000) + 128;
                        let needed_floats = max_out * 2;
                        if needed_floats > st.out_cap {
                            if !st.out_buf.is_null() {
                                ff::av_free(st.out_buf as *mut _);
                            }
                            st.out_buf = ff::av_malloc(needed_floats * 4) as *mut f32;
                            st.out_cap = needed_floats;
                        }
                        let mut dst = st.out_buf as *mut u8;
                        let conv = ff::swr_convert(
                            st.swr_ctx,
                            &mut dst,
                            max_out as i32,
                            (*st.frame).extended_data as *mut *const u8,
                            nb,
                        );
                        if conv > 0 {
                            let mut samples = std::slice::from_raw_parts(st.out_buf, (conv as usize) * 2).to_vec();
                            let s = self.settings.lock().clone();
                            if !s.game_audio_enabled {
                                samples.fill(0.0);
                            } else {
                                self.eq.lock().process_stereo_interleaved(&mut samples, s.game_volume);
                            }
                            let mut q = self.ring.lock();
                            // Cap jitter buffer at 80ms, trim bursts to 40ms
                            let max_frames = (st.out_rate as usize * 80) / 1000;
                            let target_frames = (st.out_rate as usize * 40) / 1000;
                            push_stereo_capped(&mut q, &samples, max_frames, target_frames);
                        }
                    }
                }
                ff::av_frame_unref(st.frame);
            }
        }
    }

    fn free_opus(st: &mut OpusState) {
        unsafe {
            if !st.out_buf.is_null() {
                ff::av_free(st.out_buf as *mut _);
                st.out_buf = ptr::null_mut();
            }
            if !st.swr_ctx.is_null() {
                ff::swr_free(&mut st.swr_ctx);
            }
            if !st.pkt.is_null() {
                ff::av_packet_free(&mut st.pkt);
            }
            if !st.frame.is_null() {
                ff::av_frame_free(&mut st.frame);
            }
            if !st.codec_ctx.is_null() {
                ff::avcodec_free_context(&mut st.codec_ctx);
            }
        }
    }
}

impl Drop for GameAudioPlayer {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::SeqCst);
        if let Some(mut st) = self.decoder.lock().take() {
            Self::free_opus(&mut st);
        }
    }
}

pub struct PcMicBridge {
    adb: AdbClient,
    serial: String,
    port: u16,
    play_port: Option<u16>,
    duplex_playback: bool,
    alive: Arc<AtomicBool>,
    ptt_held: Arc<AtomicBool>,
    settings: Arc<Mutex<MicSettings>>,
    server_child: Mutex<Option<tokio::process::Child>>,
}

impl PcMicBridge {
    pub fn is_duplex_playback_active(&self) -> bool {
        self.duplex_playback
    }

    pub async fn start<F>(
        adb: AdbClient,
        mic_jar_path: PathBuf,
        serial: String,
        settings: MicSettings,
        on_telemetry: F,
    ) -> Result<Self>
    where
        F: Fn(MicTelemetry) + Send + Sync + 'static,
    {
        Self::start_duplex(adb, mic_jar_path, serial, settings, true, None, on_telemetry).await
    }

    pub async fn start_duplex<F>(
        adb: AdbClient,
        mic_jar_path: PathBuf,
        serial: String,
        settings: MicSettings,
        enable_mic: bool,
        playback_player: Option<Arc<GameAudioPlayer>>,
        on_telemetry: F,
    ) -> Result<Self>
    where
        F: Fn(MicTelemetry) + Send + Sync + 'static,
    {
        let rate = if settings.sample_rate == 48000 { 48000 } else { 16000 };
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .subsec_nanos();

        let (sock_name, local_port) = if enable_mic {
            let sname = format!("wasd_mic_{id:08x}");
            let listener = TcpListener::bind("127.0.0.1:0")?;
            let lport = listener.local_addr()?.port();
            drop(listener);
            (sname, lport)
        } else {
            ("none".into(), 0)
        };

        let (play_sock_name, play_port) = if playback_player.is_some() {
            let psname = format!("wasd_play_{id:08x}");
            let listener = TcpListener::bind("127.0.0.1:0")?;
            let pport = listener.local_addr()?.port();
            drop(listener);
            (psname, Some(pport))
        } else {
            ("none".into(), None)
        };

        adb.push(&serial, &mic_jar_path, "/data/local/tmp/wasd-mic-server.jar").await?;
        let _ = adb.run(&["-s", &serial, "shell", "pkill -f com.wasdplus.mic.MicServer || true"]).await;
        if enable_mic {
            adb.forward(&serial, local_port, &sock_name).await?;
        }
        if let Some(pport) = play_port {
            adb.forward(&serial, pport, &play_sock_name).await?;
        }

        let cmd = format!(
            "CLASSPATH=/data/local/tmp/wasd-mic-server.jar app_process / com.wasdplus.mic.MicServer --duplex {sock_name} {play_sock_name} {rate}"
        );
        let mut child = adb.spawn_shell(&serial, &cmd)?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow::anyhow!("Missing mic server stdout"))?;
        let stderr = child.stderr.take();

        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel::<(bool, u32, u16)>();
        let mut ready_tx_opt = Some(ready_tx);
        let on_tel = Arc::new(on_telemetry);
        let pc_rms_shared = Arc::new(Mutex::new(0.0f64));
        let pc_rms_read = pc_rms_shared.clone();
        let alive = Arc::new(AtomicBool::new(true));
        let alive_read = alive.clone();

        if let Some(err) = stderr {
            let alive_err = alive.clone();
            tokio::spawn(async move {
                let mut lines = tokio::io::BufReader::new(err).lines();
                while alive_err.load(Ordering::Relaxed) {
                    if !matches!(lines.next_line().await, Ok(Some(_))) {
                        break;
                    }
                }
            });
        }

        tokio::spawn(async move {
            let mut reader = tokio::io::BufReader::new(stdout).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                if !alive_read.load(Ordering::Relaxed) {
                    break;
                }
                if line.starts_with("WASD_MIC_READY") {
                    let mut dup_ok = false;
                    let mut p_rate = 16000u32;
                    let mut p_ch = 1u16;
                    for tok in line.split_whitespace().skip(1) {
                        if let Some((k, v)) = tok.split_once('=') {
                            match k {
                                "duplexPlayback" => dup_ok = v == "1",
                                "playRate" => p_rate = v.parse().unwrap_or(16000),
                                "playCh" => p_ch = v.parse().unwrap_or(1),
                                _ => {}
                            }
                        }
                    }
                    if let Some(tx) = ready_tx_opt.take() {
                        let _ = tx.send((dup_ok, p_rate, p_ch));
                    }
                    continue;
                }
                if let Some(mut tel) = parse_mic_stats_line(&line) {
                    tel.server_running = true;
                    tel.pc_input_rms_norm = *pc_rms_read.lock();
                    tel.status_message = if tel.duplex_playback_active {
                        if tel.audio_mode == 3 {
                            "Full-Duplex USB (PUBG Voice Locked)".into()
                        } else {
                            "Full-Duplex USB Audio + Mic".into()
                        }
                    } else {
                        "Streaming PC Mic → Android".into()
                    };
                    on_tel(tel);
                }
            }
        });

        let (duplex_ok, play_rate, play_ch) = tokio::time::timeout(std::time::Duration::from_secs(6), ready_rx)
            .await
            .map_err(|_| anyhow::anyhow!("Timed out waiting for WASD_MIC_READY"))??;

        let settings_arc = Arc::new(Mutex::new(settings.clone()));
        let ptt_held = Arc::new(AtomicBool::new(false));

        if enable_mic {
            let (pcm_tx, pcm_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(4);
            let alive_tcp = alive.clone();
            std::thread::Builder::new()
                .name("wasd-mic-tcp-tx".into())
                .spawn(move || {
                    while alive_tcp.load(Ordering::Relaxed) {
                        let Ok(mut tcp) = TcpStream::connect(("127.0.0.1", local_port)) else {
                            std::thread::sleep(std::time::Duration::from_millis(200));
                            continue;
                        };
                        let _ = tcp.set_nodelay(true);
                        let _ = tcp.set_write_timeout(Some(std::time::Duration::from_millis(80)));
                        while alive_tcp.load(Ordering::Relaxed) {
                            match pcm_rx.recv_timeout(std::time::Duration::from_millis(100)) {
                                Ok(mut buf) => {
                                    // Coalesce stale mic frames if a brief stall queued multiple chunks
                                    let mut latest: Option<Vec<u8>> = None;
                                    while let Ok(newer) = pcm_rx.try_recv() {
                                        if let Some(prev) = latest.replace(newer) {
                                            buf = prev;
                                        }
                                    }
                                    if tcp.write_all(&buf).is_err() {
                                        break;
                                    }
                                    if let Some(last) = latest {
                                        if tcp.write_all(&last).is_err() {
                                            break;
                                        }
                                    }
                                }
                                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                            }
                        }
                    }
                })?;

            start_wasapi_mic_capture(
                &settings,
                rate,
                pcm_tx,
                pc_rms_shared,
                settings_arc.clone(),
                ptt_held.clone(),
                alive.clone(),
            )?;
        }

        let duplex_playback = duplex_ok && playback_player.is_some();
        if duplex_playback {
            if let (Some(pport), Some(player)) = (play_port, playback_player) {
                let alive_rx = alive.clone();
                let frame_bytes = (play_ch as usize).max(1) * 2;
                std::thread::Builder::new()
                    .name("wasd-play-tcp-rx".into())
                    .spawn(move || {
                        let mut buf = vec![0u8; 16384];
                        let mut rem: Vec<u8> = Vec::with_capacity(frame_bytes);
                        while alive_rx.load(Ordering::Relaxed) {
                            let Ok(mut ptcp) = TcpStream::connect(("127.0.0.1", pport)) else {
                                std::thread::sleep(std::time::Duration::from_millis(200));
                                continue;
                            };
                            let _ = ptcp.set_nodelay(true);
                            let _ = ptcp.set_read_timeout(Some(std::time::Duration::from_millis(200)));
                            rem.clear();
                            while alive_rx.load(Ordering::Relaxed) {
                                match ptcp.read(&mut buf) {
                                    Ok(0) => break,
                                    Ok(n) => {
                                        let data = if rem.is_empty() {
                                            let aligned = n - (n % frame_bytes);
                                            if aligned < n {
                                                rem.extend_from_slice(&buf[aligned..n]);
                                            }
                                            if aligned > 0 {
                                                player.submit_pcm16(&buf[..aligned], play_rate, play_ch);
                                            }
                                            continue;
                                        } else {
                                            rem.extend_from_slice(&buf[..n]);
                                            std::mem::take(&mut rem)
                                        };
                                        let aligned = data.len() - (data.len() % frame_bytes);
                                        if aligned < data.len() {
                                            rem.extend_from_slice(&data[aligned..]);
                                        }
                                        if aligned > 0 {
                                            player.submit_pcm16(&data[..aligned], play_rate, play_ch);
                                        }
                                    }
                                    Err(e)
                                        if e.kind() == std::io::ErrorKind::TimedOut
                                            || e.kind() == std::io::ErrorKind::WouldBlock => {}
                                    Err(_) => break,
                                }
                            }
                            if alive_rx.load(Ordering::Relaxed) {
                                std::thread::sleep(std::time::Duration::from_millis(150));
                            }
                        }
                    })?;
            }
        }

        Ok(Self {
            adb,
            serial,
            port: local_port,
            play_port,
            duplex_playback,
            alive,
            ptt_held,
            settings: settings_arc,
            server_child: Mutex::new(Some(child)),
        })
    }

    pub fn update_settings(&self, s: MicSettings) {
        *self.settings.lock() = s;
    }

    pub fn set_ptt_held(&self, held: bool) {
        self.ptt_held.store(held, Ordering::Relaxed);
    }

    pub async fn stop(&self) {
        self.alive.store(false, Ordering::SeqCst);
        let child = self.server_child.lock().take();
        if let Some(mut child) = child {
            let _ = child.kill().await;
        }
        let _ = self
            .adb
            .run(&["-s", &self.serial, "shell", "pkill -f com.wasdplus.mic.MicServer || true"])
            .await;
        if self.port > 0 {
            self.adb.remove_forward(&self.serial, self.port).await;
        }
        if let Some(pport) = self.play_port {
            self.adb.remove_forward(&self.serial, pport).await;
        }
    }
}

struct MicPipeline {
    in_channels: usize,
    target_rate: u32,
    pcm_tx: std::sync::mpsc::SyncSender<Vec<u8>>,
    pc_rms_out: Arc<Mutex<f64>>,
    settings: Arc<Mutex<MicSettings>>,
    ptt_held: Arc<AtomicBool>,
    denoise: Box<DenoiseState<'static>>,
    in_resampler: LinearResampler,
    out_resampler: LinearResampler,
    ring_48k: Vec<f32>,
    gate_hold_frames: u32,
}

impl MicPipeline {
    fn push_f32(&mut self, data: &[f32]) {
        if self.in_channels == 0 || data.is_empty() {
            return;
        }
        let s = self.settings.lock().clone();
        let ptt = self.ptt_held.load(Ordering::Relaxed);
        let muted = !s.enabled || s.muted || (s.push_to_talk && !ptt);

        let mono_in: Vec<f32> = data
            .chunks_exact(self.in_channels)
            .map(|ch| ch.iter().sum::<f32>() / (self.in_channels as f32))
            .collect();

        let resampled_48k = self.in_resampler.process(&mono_in);
        self.ring_48k.extend(resampled_48k);

        let mut frame_in = [0.0f32; DenoiseState::FRAME_SIZE];
        let mut frame_out = [0.0f32; DenoiseState::FRAME_SIZE];
        let gate_amp = 10.0f32.powf(s.noise_gate_db / 20.0);

        while self.ring_48k.len() >= DenoiseState::FRAME_SIZE {
            for (i, x) in self.ring_48k.drain(..DenoiseState::FRAME_SIZE).enumerate() {
                // Apply gain BEFORE RNNoise so quiet laptop mics are not treated as noise
                frame_in[i] = (x * s.gain).clamp(-1.0, 1.0) * 32767.0;
            }
            if s.ai_denoise {
                self.denoise.process_frame(&mut frame_out, &frame_in);
            } else {
                frame_out = frame_in;
            }
            let mut frame_norm = Vec::with_capacity(DenoiseState::FRAME_SIZE);
            let mut sum_sq = 0.0f32;
            for y in frame_out {
                let norm = (y / 32767.0).clamp(-1.0, 1.0);
                sum_sq += norm * norm;
                frame_norm.push(norm);
            }
            let rms = (sum_sq / DenoiseState::FRAME_SIZE as f32).sqrt();
            *self.pc_rms_out.lock() = if muted { 0.0 } else { ((rms as f64) * 3.0).clamp(0.0, 1.0) };

            if rms >= gate_amp {
                self.gate_hold_frames = 25; // ~250ms hold timer (10ms per frame)
            } else {
                self.gate_hold_frames = self.gate_hold_frames.saturating_sub(1);
            }

            let gate_open = !muted && self.gate_hold_frames > 0;
            let final_mono = if self.target_rate == 48000 {
                frame_norm
            } else {
                self.out_resampler.process(&frame_norm)
            };

            let mut pcm_bytes = Vec::with_capacity(final_mono.len() * 2);
            for sample in final_mono {
                let v: i16 = if gate_open {
                    (sample * 32767.0).round().clamp(-32768.0, 32767.0) as i16
                } else {
                    0
                };
                pcm_bytes.extend_from_slice(&v.to_le_bytes());
            }
            let _ = self.pcm_tx.try_send(pcm_bytes);
        }
    }
}

fn select_input_device(input_idx: i32) -> Result<cpal::Device> {
    let host = cpal::default_host();
    if input_idx >= 0 {
        host.input_devices()?
            .nth(input_idx as usize)
            .or_else(|| host.default_input_device())
    } else {
        host.default_input_device()
    }
    .ok_or_else(|| anyhow::anyhow!("No Windows microphone device available"))
}

fn build_f32_input_stream<F>(
    device: &cpal::Device,
    mut on_samples: F,
) -> Result<(cpal::Stream, String)>
where
    F: FnMut(&[f32]) + Send + 'static,
{
    let cfg = device.default_input_config()?;
    let fmt = cfg.sample_format();
    let desc = format!(
        "{} ({}Hz {}ch {:?})",
        device.name().unwrap_or_else(|_| "Mic".into()),
        cfg.sample_rate().0,
        cfg.channels(),
        fmt
    );
    let stream_cfg: cpal::StreamConfig = cfg.into();
    let stream = match fmt {
        cpal::SampleFormat::F32 => {
            device.build_input_stream(&stream_cfg, move |d: &[f32], _| on_samples(d), |_| {}, None)?
        }
        cpal::SampleFormat::I16 => device.build_input_stream(
            &stream_cfg,
            move |d: &[i16], _| {
                let buf: Vec<f32> = d.iter().map(|&v| v as f32 / 32768.0).collect();
                on_samples(&buf);
            },
            |_| {},
            None,
        )?,
        cpal::SampleFormat::U16 => device.build_input_stream(
            &stream_cfg,
            move |d: &[u16], _| {
                let buf: Vec<f32> = d.iter().map(|&v| (v as f32 - 32768.0) / 32768.0).collect();
                on_samples(&buf);
            },
            |_| {},
            None,
        )?,
        other => anyhow::bail!("Unsupported Windows microphone format: {other:?}"),
    };
    Ok((stream, desc))
}

pub fn probe_pc_mic_level(input_idx: i32, duration_ms: u64) -> Result<(f32, f32, String)> {
    let device = select_input_device(input_idx)?;
    let sum_sq = Arc::new(Mutex::new((0.0f64, 0u64, 0.0f32)));
    let acc = sum_sq.clone();
    let (stream, desc) = build_f32_input_stream(&device, move |data| {
        let mut g = acc.lock();
        for &s in data {
            g.0 += (s as f64) * (s as f64);
            g.1 += 1;
            let a = s.abs();
            if a > g.2 {
                g.2 = a;
            }
        }
    })?;
    stream.play()?;
    std::thread::sleep(std::time::Duration::from_millis(duration_ms.clamp(250, 2000)));
    drop(stream);

    let g = sum_sq.lock();
    let rms = if g.1 > 0 { (g.0 / g.1 as f64).sqrt() as f32 } else { 0.0 };
    Ok((rms, g.2, desc))
}

fn start_wasapi_mic_capture(
    init: &MicSettings,
    target_rate: u32,
    pcm_tx: std::sync::mpsc::SyncSender<Vec<u8>>,
    pc_rms_out: Arc<Mutex<f64>>,
    settings: Arc<Mutex<MicSettings>>,
    ptt_held: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
) -> Result<()> {
    let input_idx = init.input_device_index;
    let (init_tx, init_rx) = std::sync::mpsc::sync_channel::<Result<()>>(1);
    std::thread::Builder::new()
        .name("wasd-wasapi-mic".into())
        .spawn(move || {
            let res = (|| -> Result<cpal::Stream> {
                let device = select_input_device(input_idx)?;
                let cfg = device.default_input_config()?;
                let in_rate = cfg.sample_rate().0;
                let mut pipe = MicPipeline {
                    in_channels: cfg.channels() as usize,
                    target_rate,
                    pcm_tx,
                    pc_rms_out,
                    settings,
                    ptt_held,
                    denoise: DenoiseState::new(),
                    in_resampler: LinearResampler::new(in_rate, 48000),
                    out_resampler: LinearResampler::new(48000, target_rate),
                    ring_48k: Vec::with_capacity(2048),
                    gate_hold_frames: 0,
                };
                let (stream, _) = build_f32_input_stream(&device, move |d| pipe.push_f32(d))?;
                stream.play()?;
                Ok(stream)
            })();

            match res {
                Ok(stream) => {
                    let _ = init_tx.send(Ok(()));
                    while alive.load(Ordering::Relaxed) {
                        std::thread::sleep(std::time::Duration::from_millis(40));
                    }
                    drop(stream);
                }
                Err(e) => {
                    let _ = init_tx.send(Err(e));
                }
            }
        })?;
    init_rx.recv()??;
    Ok(())
}

pub fn resample_linear(input: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if input.is_empty() || src_rate == dst_rate {
        return input.to_vec();
    }
    let ratio = src_rate as f64 / dst_rate as f64;
    let out_len = ((input.len() as f64) / ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = (pos.floor() as usize).min(input.len() - 1);
        let next = (idx + 1).min(input.len() - 1);
        let frac = (pos - idx as f64) as f32;
        out.push(input[idx] * (1.0 - frac) + input[next] * frac);
    }
    out
}

pub fn parse_mic_stats_line(line: &str) -> Option<MicTelemetry> {
    if !line.starts_with("WASD_MIC_STATS ") {
        return None;
    }
    let mut t = MicTelemetry::default();
    for tok in line.split_whitespace().skip(1) {
        if let Some((k, v)) = tok.split_once('=') {
            match k {
                "connected" => t.android_socket_connected = v == "1",
                "rxBytes" => t.android_rx_bytes = v.parse().unwrap_or(0),
                "rxRms" => t.android_rx_rms = v.parse().unwrap_or(0),
                "rxPeak" => t.android_rx_peak = v.parse().unwrap_or(0),
                "activeRec" => t.active_android_recordings = v.parse().unwrap_or(0),
                "submixActive" => t.submix_active_on_android = v == "1",
                "audioMode" => t.audio_mode = v.parse().unwrap_or(0),
                "duplexPlay" => t.duplex_playback_active = v == "1",
                "playRms" => t.playback_rx_rms = v.parse().unwrap_or(0),
                "sources" => t.active_sources_raw = v.to_string(),
                _ => {}
            }
        }
    }
    Some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mic_stats_line() {
        let line = "WASD_MIC_STATS connected=1 rxBytes=32640 rxRms=11327 rxPeak=16000 activeRec=1 submixActive=1 audioMode=3 duplexPlay=1 playRms=4200 micQ=1 micDrop=0 playQ=1 playDrop=0 sources=7@25";
        let tel = parse_mic_stats_line(line).unwrap();
        assert!(tel.android_socket_connected);
        assert_eq!(tel.android_rx_bytes, 32640);
        assert_eq!(tel.android_rx_rms, 11327);
        assert_eq!(tel.audio_mode, 3);
        assert!(tel.duplex_playback_active);
        assert_eq!(tel.playback_rx_rms, 4200);
        assert_eq!(tel.active_sources_raw, "7@25");
    }

    #[test]
    fn stateful_linear_resampler_preserves_rate_without_drift() {
        let mut r1 = LinearResampler::new(16000, 48000);
        let mut batch1 = 0usize;
        for chunk in 0..100 {
            let inp: Vec<f32> = (0..160)
                .map(|i| (((chunk * 160 + i) as f32) * 0.05).sin())
                .collect();
            let out = r1.process(&inp);
            assert!(out.iter().all(|v| v.is_finite()));
            batch1 += out.len();
        }
        let expected1 = 100 * 160 * 3;
        // 1-input-sample causal lookahead holds at most ceil(dst/src) = 3 output samples on first batch
        assert!(
            batch1.abs_diff(expected1) <= 4,
            "16k->48k initial batch out of range: got {batch1}, expected {expected1}"
        );
        let mut batch1_next = 0usize;
        for chunk in 100..200 {
            let inp: Vec<f32> = (0..160)
                .map(|i| (((chunk * 160 + i) as f32) * 0.05).sin())
                .collect();
            let out = r1.process(&inp);
            assert!(out.iter().all(|v| v.is_finite()));
            batch1_next += out.len();
        }
        assert!(
            batch1_next.abs_diff(expected1) <= 1,
            "16k->48k steady-state drift detected: got {batch1_next}, expected {expected1}"
        );

        let mut r2 = LinearResampler::new(44100, 48000);
        let mut batch2 = 0usize;
        for chunk in 0..100 {
            let inp: Vec<f32> = (0..441)
                .map(|i| (((chunk * 441 + i) as f32) * 0.03).sin())
                .collect();
            let out = r2.process(&inp);
            assert!(out.iter().all(|v| v.is_finite()));
            batch2 += out.len();
        }
        let expected2 = 100 * 480;
        assert!(
            batch2.abs_diff(expected2) <= 2,
            "44.1k->48k initial batch out of range: got {batch2}, expected {expected2}"
        );
        let mut batch2_next = 0usize;
        for chunk in 100..200 {
            let inp: Vec<f32> = (0..441)
                .map(|i| (((chunk * 441 + i) as f32) * 0.03).sin())
                .collect();
            let out = r2.process(&inp);
            assert!(out.iter().all(|v| v.is_finite()));
            batch2_next += out.len();
        }
        assert!(
            batch2_next.abs_diff(expected2) <= 1,
            "44.1k->48k steady-state drift detected: got {batch2_next}, expected {expected2}"
        );
    }

    #[test]
    fn push_stereo_capped_aligns_frames_and_trims_giant_bursts() {
        let mut q = VecDeque::new();
        q.push_back(9.0); // Deliberately misaligned odd sample
        let small = vec![1.0, -1.0, 2.0, -2.0, 99.0]; // Trailing odd float ignored
        push_stereo_capped(&mut q, &small, 10, 5);
        assert_eq!(q.len(), 4);
        assert_eq!(q.iter().copied().collect::<Vec<_>>(), vec![1.0, -1.0, 2.0, -2.0]);

        // Overflow within max_frames keeps newest tail + alignment
        let extra: Vec<f32> = (1..=8).flat_map(|i| [i as f32, -(i as f32)]).collect();
        push_stereo_capped(&mut q, &extra, 8, 5);
        assert_eq!(q.len() % 2, 0);
        assert!(q.len() <= 10);
        assert_eq!(q.back().copied(), Some(-8.0));

        // 500ms giant burst trimmed cleanly to target_frames * 2 keeping newest tail
        let burst: Vec<f32> = (1..=24000).flat_map(|i| [i as f32, -(i as f32)]).collect();
        push_stereo_capped(&mut q, &burst, 2880, 1440);
        assert_eq!(q.len(), 1440 * 2);
        assert_eq!(q.front().copied(), Some((24000 - 1440 + 1) as f32));
        assert_eq!(q.back().copied(), Some(-24000.0));
    }

    #[test]
    fn mic_defaults_target_48k_and_usb() {
        let d = MicSettings::default();
        assert_eq!(d.sample_rate, 48000);
        assert!(d.noise_gate_db <= -55.0);
        assert!(d.gain >= 1.5);
    }

    #[test]
    fn eq_and_rnnoise_process_without_nan() {
        let mut eq = EqBank::new(48000.0, &EqSettings::default().bands_db);
        let mut buf: Vec<f32> = (0..960).map(|i| ((i as f32) * 0.05).sin() * 0.4).collect();
        eq.process_stereo_interleaved(&mut buf, 1.0);
        assert!(buf.iter().all(|s| s.is_finite()));

        let mut denoise = DenoiseState::new();
        let inp = [0.0f32; DenoiseState::FRAME_SIZE];
        let mut out = [0.0f32; DenoiseState::FRAME_SIZE];
        let vad = denoise.process_frame(&mut out, &inp);
        assert!(vad.is_finite());
    }
}
