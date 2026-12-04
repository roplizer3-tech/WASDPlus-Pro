use anyhow::{Context, Result};
use ffmpeg_sys_next as ff;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;
use wasd_input::KeymapEngine;
use wasd_scrcpy::{encode_inject_scroll_event, encode_inject_touch_event, ScrcpyControlHandle, TouchAction};
use windows::core::{s, w, Interface, PCSTR};
use windows::Win32::Foundation::{HINSTANCE, HMODULE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D::{
    Fxc::D3DCompile, D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0,
    D3D_FEATURE_LEVEL_11_1, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP, D3D_SRV_DIMENSION_TEXTURE2D,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, HBRUSH, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Input::*;
use windows::Win32::UI::WindowsAndMessaging::*;

static VIDEO_CLASS_INIT: OnceLock<()> = OnceLock::new();

/// Exact FFmpeg 7.1 libavutil/hwcontext_d3d11va.h AVD3D11VADeviceContext layout
#[repr(C)]
struct AvD3d11VaDeviceContext {
    device: *mut c_void,
    device_context: *mut c_void,
    video_device: *mut c_void,
    video_context: *mut c_void,
    lock: Option<unsafe extern "C" fn(*mut c_void)>,
    unlock: Option<unsafe extern "C" fn(*mut c_void)>,
    lock_ctx: *mut c_void,
}

const HLSL_SOURCE: &str = r#"
cbuffer ShaderParams : register(b0) {
    float g_sharpen;
    float g_vibrance;
    float g_texelX;
    float g_texelY;
};

struct VSOut {
    float4 pos : SV_POSITION;
    float2 uv  : TEXCOORD0;
};

VSOut VSMain(uint vid : SV_VertexID) {
    VSOut o;
    float2 grid = float2((vid << 1) & 2, vid & 2);
    o.pos = float4(grid * float2(2.0f, -2.0f) + float2(-1.0f, 1.0f), 0.0f, 1.0f);
    o.uv = grid;
    return o;
}

Texture2D<float>  g_texY   : register(t0);
Texture2D<float2> g_texUV  : register(t1);
Texture2D<float>  g_texU   : register(t1);
Texture2D<float>  g_texV   : register(t2);
SamplerState      g_sam    : register(s0);

float3 YuvToRgb(float y, float u, float v) {
    float yy = saturate((y - 16.0f / 255.0f) * (255.0f / 219.0f));
    float uu = u - 0.5f;
    float vv = v - 0.5f;
    float r = yy + 1.5748f * vv;
    float g = yy - 0.1873f * uu - 0.4681f * vv;
    float b = yy + 1.8556f * uu;
    return saturate(float3(r, g, b));
}

float3 ApplyVibrance(float3 col, float vib) {
    float luma = dot(col, float3(0.2126f, 0.7152f, 0.0722f));
    float maxC = max(col.r, max(col.g, col.b));
    float minC = min(col.r, min(col.g, col.b));
    float sat = maxC - minC;
    float boost = vib * (1.0f - sat);
    return saturate(lerp(float3(luma, luma, luma), col, 1.0f + boost));
}

float SampleLumaNv12(float2 uv) {
    return g_texY.Sample(g_sam, uv);
}

float4 PSNv12(VSOut i) : SV_TARGET {
    float y = SampleLumaNv12(i.uv);
    if (g_sharpen > 0.01f) {
        float n = SampleLumaNv12(i.uv + float2(0.0f, -g_texelY));
        float s = SampleLumaNv12(i.uv + float2(0.0f,  g_texelY));
        float w = SampleLumaNv12(i.uv + float2(-g_texelX, 0.0f));
        float e = SampleLumaNv12(i.uv + float2( g_texelX, 0.0f));
        float avg = (n + s + w + e) * 0.25f;
        y = saturate(y + (y - avg) * (g_sharpen * 1.4f));
    }
    float2 uv = g_texUV.Sample(g_sam, i.uv);
    float3 rgb = YuvToRgb(y, uv.x, uv.y);
    return float4(ApplyVibrance(rgb, g_vibrance), 1.0f);
}

float4 PSYuv420(VSOut i) : SV_TARGET {
    float y = g_texY.Sample(g_sam, i.uv);
    if (g_sharpen > 0.01f) {
        float n = g_texY.Sample(g_sam, i.uv + float2(0.0f, -g_texelY));
        float s = g_texY.Sample(g_sam, i.uv + float2(0.0f,  g_texelY));
        float w = g_texY.Sample(g_sam, i.uv + float2(-g_texelX, 0.0f));
        float e = g_texY.Sample(g_sam, i.uv + float2( g_texelX, 0.0f));
        float avg = (n + s + w + e) * 0.25f;
        y = saturate(y + (y - avg) * (g_sharpen * 1.4f));
    }
    float u = g_texU.Sample(g_sam, i.uv);
    float v = g_texV.Sample(g_sam, i.uv);
    float3 rgb = YuvToRgb(y, u, v);
    return float4(ApplyVibrance(rgb, g_vibrance), 1.0f);
}
"#;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoTelemetry {
    pub fps: f64,
    pub decode_latency_ms: f64,
    pub video_width: u32,
    pub video_height: u32,
    pub decoder_mode: String,
    pub total_frames: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FitMode {
    Fit,
    Fill,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ShaderParams {
    sharpen: f32,
    vibrance: f32,
    texel_x: f32,
    texel_y: f32,
}

struct InputBridge {
    inner: Arc<Mutex<D3D11EngineInner>>,
    cursor_locked: bool,
    pointer_touch_active: bool,
    keymap: Option<KeymapEngine>,
    control: Option<ScrcpyControlHandle>,
    on_key: Option<Arc<dyn Fn(&str, bool) + Send + Sync>>,
}

struct D3D11EngineInner {
    hwnd: HWND,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    swap_chain: IDXGISwapChain1,
    allow_tearing: bool,
    rtv: Option<ID3D11RenderTargetView>,
    vs: ID3D11VertexShader,
    ps_nv12: ID3D11PixelShader,
    ps_yuv420: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
    cbuffer: ID3D11Buffer,

    nv12_tex: Option<ID3D11Texture2D>,
    srv_nv12_y: Option<ID3D11ShaderResourceView>,
    srv_nv12_uv: Option<ID3D11ShaderResourceView>,

    sw_tex_y: Option<ID3D11Texture2D>,
    sw_tex_u: Option<ID3D11Texture2D>,
    sw_tex_v: Option<ID3D11Texture2D>,
    srv_sw_y: Option<ID3D11ShaderResourceView>,
    srv_sw_u: Option<ID3D11ShaderResourceView>,
    srv_sw_v: Option<ID3D11ShaderResourceView>,

    host_w: u32,
    host_h: u32,
    tex_w: u32,
    tex_h: u32,
    fit_mode: FitMode,
    sharpen: f32,
    vibrance: f32,

    codec_ctx: *mut ff::AVCodecContext,
    hw_device_ctx: *mut ff::AVBufferRef,
    frame: *mut ff::AVFrame,
    packet: *mut ff::AVPacket,
    pending_config: Option<Vec<u8>>,
    last_config: Option<Vec<u8>>,
    codec_id: u32,
    hw_no_frame_packets: u32,
    using_hw: bool,
    decoder_ready: bool,
    decoder_mode: String,

    fps_timer: Instant,
    total_frames: u64,
    window_frames: u64,
    avg_decode_ms: f64,
    on_telemetry: Option<Arc<dyn Fn(VideoTelemetry) + Send + Sync>>,
}

unsafe impl Send for D3D11EngineInner {}

pub struct NativeVideoSurface {
    hwnd: HWND,
    inner: Arc<Mutex<D3D11EngineInner>>,
    bridge_ptr: isize,
    destroyed: AtomicBool,
}

unsafe impl Send for NativeVideoSurface {}
unsafe impl Sync for NativeVideoSurface {}

impl NativeVideoSurface {
    pub fn create(
        parent_hwnd: isize,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        on_telemetry: Arc<dyn Fn(VideoTelemetry) + Send + Sync>,
    ) -> Result<Self> {
        let w = width.max(64) as u32;
        let h = height.max(64) as u32;

        let parent = HWND(parent_hwnd as *mut c_void);
        let hwnd = unsafe {
            let hmod: HMODULE = GetModuleHandleW(None)?;
            VIDEO_CLASS_INIT.get_or_init(|| {
                let wc = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    style: CS_HREDRAW | CS_VREDRAW,
                    lpfnWndProc: Some(video_wndproc),
                    hInstance: HINSTANCE(hmod.0),
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    hbrBackground: HBRUSH(ptr::null_mut()),
                    lpszClassName: w!("WASDPlusVideoHostClass"),
                    ..Default::default()
                };
                let _ = RegisterClassExW(&wc);
            });

            let pstyle = GetWindowLongPtrW(parent, GWL_STYLE);
            SetWindowLongPtrW(parent, GWL_STYLE, pstyle | (WS_CLIPCHILDREN.0 as isize));

            unsafe extern "system" fn clip_sibling_cb(
                child: HWND,
                _lparam: LPARAM,
            ) -> windows::Win32::Foundation::BOOL {
                let style = GetWindowLongPtrW(child, GWL_STYLE);
                if (style & (WS_CLIPSIBLINGS.0 as isize)) == 0 {
                    SetWindowLongPtrW(child, GWL_STYLE, style | (WS_CLIPSIBLINGS.0 as isize));
                }
                windows::Win32::Foundation::BOOL(1)
            }
            let _ = EnumChildWindows(parent, Some(clip_sibling_cb), LPARAM(0));

            let hwnd_child = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("WASDPlusVideoHostClass"),
                w!("WASDPlusVideoSurface"),
                WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
                x,
                y,
                w as i32,
                h as i32,
                parent,
                None,
                HINSTANCE(hmod.0),
                None,
            )?;
            let _ = SetWindowPos(hwnd_child, HWND_TOP, x, y, w as i32, h as i32, SWP_NOACTIVATE);
            hwnd_child
        };

        let (device, context) = unsafe { create_d3d11_device()? };
        unsafe {
            if let Ok(mt) = device.cast::<ID3D11Multithread>() {
                let _ = mt.SetMultithreadProtected(true);
            }
        }

        let (swap_chain, allow_tearing) = unsafe { create_swap_chain(&device, hwnd, w, h)? };
        let rtv = unsafe { create_rtv(&device, &swap_chain)? };
        let (vs, ps_nv12, ps_yuv420, sampler, cbuffer) = unsafe { compile_pipeline(&device)? };

        let inner = Arc::new(Mutex::new(D3D11EngineInner {
            hwnd,
            device,
            context,
            swap_chain,
            allow_tearing,
            rtv: Some(rtv),
            vs,
            ps_nv12,
            ps_yuv420,
            sampler,
            cbuffer,
            nv12_tex: None,
            srv_nv12_y: None,
            srv_nv12_uv: None,
            sw_tex_y: None,
            sw_tex_u: None,
            sw_tex_v: None,
            srv_sw_y: None,
            srv_sw_u: None,
            srv_sw_v: None,
            host_w: w,
            host_h: h,
            tex_w: 0,
            tex_h: 0,
            fit_mode: FitMode::Fit,
            sharpen: 0.25,
            vibrance: 0.15,
            codec_ctx: ptr::null_mut(),
            hw_device_ctx: ptr::null_mut(),
            frame: ptr::null_mut(),
            packet: ptr::null_mut(),
            pending_config: None,
            last_config: None,
            codec_id: 0,
            hw_no_frame_packets: 0,
            using_hw: false,
            decoder_ready: false,
            decoder_mode: "Ready".into(),
            fps_timer: Instant::now(),
            total_frames: 0,
            window_frames: 0,
            avg_decode_ms: 0.0,
            on_telemetry: Some(on_telemetry),
        }));

        // Clear initial black -> deep obsidian
        {
            let guard = inner.lock();
            unsafe { clear_screen(&guard) };
        }

        // Attach InputBridge userdata & register raw mouse input
        let bridge = Box::new(InputBridge {
            inner: inner.clone(),
            cursor_locked: false,
            pointer_touch_active: false,
            keymap: None,
            control: None,
            on_key: None,
        });
        let bridge_ptr = Box::into_raw(bridge) as isize;
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, bridge_ptr);

            let rid = RAWINPUTDEVICE {
                usUsagePage: 0x01,
                usUsage: 0x02,
                dwFlags: RAWINPUTDEVICE_FLAGS(0),
                hwndTarget: hwnd,
            };
            let _ = RegisterRawInputDevices(&[rid], std::mem::size_of::<RAWINPUTDEVICE>() as u32);
        }

        Ok(Self {
            hwnd,
            inner,
            bridge_ptr,
            destroyed: AtomicBool::new(false),
        })
    }

    pub fn bind_input(
        &self,
        keymap: Option<KeymapEngine>,
        control: Option<ScrcpyControlHandle>,
        on_key: Option<Arc<dyn Fn(&str, bool) + Send + Sync>>,
    ) {
        if self.bridge_ptr == 0 || self.destroyed.load(Ordering::Relaxed) {
            return;
        }
        unsafe {
            let bridge = &mut *(self.bridge_ptr as *mut InputBridge);
            bridge.keymap = keymap;
            bridge.control = control;
            bridge.on_key = on_key;
        }
    }

    /// Must be called from the Win32 Main UI thread.
    pub fn set_cursor_lock_ui_thread(&self, locked: bool) {
        if self.bridge_ptr == 0 || self.destroyed.load(Ordering::Relaxed) {
            return;
        }
        unsafe {
            let bridge = &mut *(self.bridge_ptr as *mut InputBridge);
            bridge.cursor_locked = locked;
            if locked {
                let _ = SetFocus(self.hwnd);
                let mut rc = RECT::default();
                if GetWindowRect(self.hwnd, &mut rc).is_ok() {
                    let _ = SetCursorPos((rc.left + rc.right) / 2, (rc.top + rc.bottom) / 2);
                    let _ = ClipCursor(Some(&rc));
                }
                while ShowCursor(false) >= 0 {}
            } else {
                let _ = ClipCursor(None);
                while ShowCursor(true) < 0 {}
            }
        }
    }

    /// Must be called from the Win32 Main UI thread; does not lock `self.inner`.
    pub fn set_window_rect_ui_thread(&self, x: i32, y: i32, width: i32, height: i32, visible: bool) {
        if self.destroyed.load(Ordering::Relaxed) {
            return;
        }
        let w = width.max(32);
        let h = height.max(32);
        unsafe {
            let _ = ShowWindow(self.hwnd, if visible { SW_SHOW } else { SW_HIDE });
            let _ = SetWindowPos(self.hwnd, HWND_TOP, x, y, w, h, SWP_NOACTIVATE);
            if self.bridge_ptr != 0 {
                let bridge = &*(self.bridge_ptr as *const InputBridge);
                if bridge.cursor_locked {
                    let mut rc = RECT::default();
                    if GetWindowRect(self.hwnd, &mut rc).is_ok() {
                        let _ = ClipCursor(Some(&rc));
                    }
                }
            }
        }
    }

    pub fn set_shader_params(&self, sharpen: f32, vibrance: f32, fit_mode: FitMode) {
        let mut s = self.inner.lock();
        s.sharpen = sharpen.clamp(0.0, 1.0);
        s.vibrance = vibrance.clamp(0.0, 1.0);
        s.fit_mode = fit_mode;
    }

    pub fn viewport_rect(&self) -> (f32, f32, f32, f32) {
        self.inner.lock().compute_viewport()
    }

    pub fn resize(&self, width: u32, height: u32) {
        if width < 32 || height < 32 {
            return;
        }
        let mut s = self.inner.lock();
        if s.host_w == width && s.host_h == height {
            return;
        }
        s.host_w = width;
        s.host_h = height;
        s.rtv = None;
        unsafe {
            s.context.ClearState();
            let flags = if s.allow_tearing {
                DXGI_SWAP_CHAIN_FLAG(DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING.0)
            } else {
                DXGI_SWAP_CHAIN_FLAG(0)
            };
            let _ = s.swap_chain.ResizeBuffers(2, width, height, DXGI_FORMAT_B8G8R8A8_UNORM, flags);
            if let Ok(new_rtv) = create_rtv(&s.device, &s.swap_chain) {
                s.rtv = Some(new_rtv);
            }
            clear_screen(&s);
        }
    }

    pub fn init_decoder(&self, codec_id: u32) -> Result<()> {
        let mut s = self.inner.lock();
        unsafe {
            free_ffmpeg_decoder(&mut s);
            let ff_id = if codec_id == 0x6832_3635 {
                ff::AVCodecID::AV_CODEC_ID_HEVC
            } else {
                ff::AVCodecID::AV_CODEC_ID_H264
            };
            let codec = ff::avcodec_find_decoder(ff_id);
            if codec.is_null() {
                anyhow::bail!("FFmpeg video decoder not found");
            }
            s.frame = ff::av_frame_alloc();
            s.packet = ff::av_packet_alloc();
            s.codec_id = codec_id;
            s.hw_no_frame_packets = 0;

            if try_init_d3d11va(&mut s, codec) {
                s.using_hw = true;
                s.decoder_mode = "D3D11VA Hardware Zero-Copy".into();
            } else {
                init_software_decoder(&mut s, codec)?;
                s.using_hw = false;
                s.decoder_mode = "CPU YUV420P + GPU Shader".into();
            }
            s.pending_config = None;
            s.last_config = None;
            s.decoder_ready = true;
        }
        Ok(())
    }

    pub fn submit_packet(&self, payload: &[u8], is_config: bool, is_keyframe: bool) {
        let mut s = self.inner.lock();
        if !s.decoder_ready || s.codec_ctx.is_null() {
            return;
        }
        if is_config {
            s.last_config = Some(payload.to_vec());
            s.pending_config = Some(payload.to_vec());
            return;
        }

        let mut combined: Option<Vec<u8>> = None;
        let data = if is_keyframe {
            if let Some(cfg) = s.pending_config.take().or_else(|| {
                if s.total_frames == 0 {
                    s.last_config.clone()
                } else {
                    None
                }
            }) {
                let mut v = Vec::with_capacity(cfg.len() + payload.len());
                v.extend_from_slice(&cfg);
                v.extend_from_slice(payload);
                combined = Some(v);
                combined.as_deref().unwrap()
            } else {
                payload
            }
        } else {
            payload
        };

        let t0 = Instant::now();
        unsafe {
            ff::av_packet_unref(s.packet);
            if ff::av_new_packet(s.packet, data.len() as i32) < 0 {
                return;
            }
            if !data.is_empty() {
                ptr::copy_nonoverlapping(data.as_ptr(), (*s.packet).data, data.len());
            }
            let send_res = ff::avcodec_send_packet(s.codec_ctx, s.packet);
            ff::av_packet_unref(s.packet);

            let mut received_any = false;
            if send_res >= 0 {
                while ff::avcodec_receive_frame(s.codec_ctx, s.frame) >= 0 {
                    received_any = true;
                    render_avframe(&mut s, t0.elapsed().as_secs_f64() * 1000.0);
                    ff::av_frame_unref(s.frame);
                }
            }

            if s.using_hw && s.total_frames == 0 && !received_any {
                s.hw_no_frame_packets += 1;
                if send_res < 0 || s.hw_no_frame_packets >= 15 {
                    let ff_id = if s.codec_id == 0x6832_3635 {
                        ff::AVCodecID::AV_CODEC_ID_HEVC
                    } else {
                        ff::AVCodecID::AV_CODEC_ID_H264
                    };
                    let codec = ff::avcodec_find_decoder(ff_id);
                    if !codec.is_null() {
                        free_ffmpeg_decoder(&mut s);
                        s.frame = ff::av_frame_alloc();
                        s.packet = ff::av_packet_alloc();
                        if init_software_decoder(&mut s, codec).is_ok() {
                            s.using_hw = false;
                            s.decoder_ready = true;
                            s.decoder_mode = "CPU YUV420P + GPU Shader (Auto Fallback)".into();
                            s.pending_config = s.last_config.clone();
                            s.hw_no_frame_packets = 0;
                        }
                    }
                }
            }
        }
    }

    pub fn capture_screenshot(&self, output_path: &Path) -> Result<()> {
        let s = self.inner.lock();
        if let Some(parent) = output_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        unsafe {
            let back: ID3D11Texture2D = s.swap_chain.GetBuffer(0)?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            back.GetDesc(&mut desc);
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            desc.MiscFlags = 0;

            let mut staging: Option<ID3D11Texture2D> = None;
            s.device.CreateTexture2D(&desc, None, Some(&mut staging))?;
            let staging = staging.context("Missing staging texture")?;
            s.context.CopyResource(&staging, &back);

            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            s.context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let w = desc.Width as usize;
            let h = desc.Height as usize;
            let mut rgba = vec![0u8; w * h * 4];
            let src_ptr = mapped.pData as *const u8;
            let pitch = mapped.RowPitch as usize;
            for y in 0..h {
                let row = std::slice::from_raw_parts(src_ptr.add(y * pitch), w * 4);
                let dst = &mut rgba[y * w * 4..(y + 1) * w * 4];
                for x in 0..w {
                    dst[x * 4] = row[x * 4 + 2];
                    dst[x * 4 + 1] = row[x * 4 + 1];
                    dst[x * 4 + 2] = row[x * 4];
                    dst[x * 4 + 3] = 255;
                }
            }
            s.context.Unmap(&staging, 0);

            let file = std::fs::File::create(output_path)?;
            let mut enc = png::Encoder::new(std::io::BufWriter::new(file), desc.Width, desc.Height);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header()?;
            writer.write_image_data(&rgba)?;
        }
        Ok(())
    }

    /// Must be called from the Win32 Main UI thread.
    pub fn destroy_ui_thread(&self) {
        if self.destroyed.swap(true, Ordering::SeqCst) {
            return;
        }
        unsafe {
            let _ = ClipCursor(None);
            while ShowCursor(true) < 0 {}
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
        }
        if self.bridge_ptr != 0 {
            unsafe {
                drop(Box::from_raw(self.bridge_ptr as *mut InputBridge));
            }
        }
        let mut s = self.inner.lock();
        unsafe { free_ffmpeg_decoder(&mut s) };
    }
}

impl D3D11EngineInner {
    fn compute_viewport(&self) -> (f32, f32, f32, f32) {
        if self.tex_w == 0 || self.tex_h == 0 || self.host_w == 0 || self.host_h == 0 {
            return (0.0, 0.0, self.host_w as f32, self.host_h as f32);
        }
        let ha = (self.host_w as f32) / (self.host_h as f32);
        let va = (self.tex_w as f32) / (self.tex_h as f32);
        let (w, h) = match self.fit_mode {
            FitMode::Fill => {
                if va > ha {
                    let h = self.host_h as f32;
                    (h * va, h)
                } else {
                    let w = self.host_w as f32;
                    (w, w / va)
                }
            }
            FitMode::Fit => {
                if va > ha {
                    let w = self.host_w as f32;
                    (w, w / va)
                } else {
                    let h = self.host_h as f32;
                    (h * va, h)
                }
            }
        };
        let x = (self.host_w as f32 - w) * 0.5;
        let y = (self.host_h as f32 - h) * 0.5;
        (x, y, w, h)
    }

    fn host_to_phone(&self, hx: i32, hy: i32, phone_w: u16, phone_h: u16) -> (i32, i32) {
        let (vx, vy, vw, vh) = self.compute_viewport();
        let nx = ((hx as f32 - vx) / vw.max(1.0)).clamp(0.0, 1.0);
        let ny = ((hy as f32 - vy) / vh.max(1.0)).clamp(0.0, 1.0);
        (
            (nx * (phone_w.max(1) as f32)).round() as i32,
            (ny * (phone_h.max(1) as f32)).round() as i32,
        )
    }
}

unsafe fn create_d3d11_device() -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1];
    let mut dev: Option<ID3D11Device> = None;
    let mut ctx: Option<ID3D11DeviceContext> = None;

    let res = D3D11CreateDevice(
        None,
        D3D_DRIVER_TYPE_HARDWARE,
        HMODULE::default(),
        D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        Some(&levels),
        D3D11_SDK_VERSION,
        Some(&mut dev),
        None,
        Some(&mut ctx),
    );
    if res.is_err() || dev.is_none() {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            Some(&mut ctx),
        )?;
    }
    Ok((dev.unwrap(), ctx.unwrap()))
}

unsafe fn create_swap_chain(device: &ID3D11Device, hwnd: HWND, w: u32, h: u32) -> Result<(IDXGISwapChain1, bool)> {
    let dxgi_dev: IDXGIDevice = device.cast()?;
    let adapter: IDXGIAdapter = dxgi_dev.GetAdapter()?;
    let factory: IDXGIFactory2 = adapter.GetParent()?;

    let mut allow_tearing = false;
    if let Ok(f5) = factory.cast::<IDXGIFactory5>() {
        let mut support: u32 = 0;
        if f5
            .CheckFeatureSupport(
                DXGI_FEATURE_PRESENT_ALLOW_TEARING,
                &mut support as *mut u32 as *mut c_void,
                std::mem::size_of::<u32>() as u32,
            )
            .is_ok()
        {
            allow_tearing = support != 0;
        }
    }

    let desc = DXGI_SWAP_CHAIN_DESC1 {
        Width: w,
        Height: h,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        Stereo: false.into(),
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        Scaling: DXGI_SCALING_STRETCH,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        AlphaMode: DXGI_ALPHA_MODE_IGNORE,
        Flags: if allow_tearing {
            DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING.0 as u32
        } else {
            0
        },
    };

    let sc = factory.CreateSwapChainForHwnd(device, hwnd, &desc, None, None)?;
    let _ = factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER);
    Ok((sc, allow_tearing))
}

unsafe fn create_rtv(device: &ID3D11Device, sc: &IDXGISwapChain1) -> Result<ID3D11RenderTargetView> {
    let back: ID3D11Texture2D = sc.GetBuffer(0)?;
    let mut rtv: Option<ID3D11RenderTargetView> = None;
    device.CreateRenderTargetView(&back, None, Some(&mut rtv))?;
    rtv.context("CreateRenderTargetView failed")
}

unsafe fn compile_shader(entry: PCSTR, target: PCSTR) -> Result<Vec<u8>> {
    let mut blob = None;
    let mut err = None;
    D3DCompile(
        HLSL_SOURCE.as_ptr() as *const _,
        HLSL_SOURCE.len(),
        None,
        None,
        None,
        entry,
        target,
        1 << 15, // D3DCOMPILE_OPTIMIZATION_LEVEL3
        0,
        &mut blob,
        Some(&mut err),
    )?;
    let b = blob.context("Shader blob empty")?;
    let slice = std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize());
    Ok(slice.to_vec())
}

unsafe fn compile_pipeline(
    device: &ID3D11Device,
) -> Result<(
    ID3D11VertexShader,
    ID3D11PixelShader,
    ID3D11PixelShader,
    ID3D11SamplerState,
    ID3D11Buffer,
)> {
    let vs_bytes = compile_shader(s!("VSMain"), s!("vs_5_0"))?;
    let ps_nv12_bytes = compile_shader(s!("PSNv12"), s!("ps_5_0"))?;
    let ps_yuv_bytes = compile_shader(s!("PSYuv420"), s!("ps_5_0"))?;

    let mut vs = None;
    device.CreateVertexShader(&vs_bytes, None, Some(&mut vs))?;
    let mut ps_nv12 = None;
    device.CreatePixelShader(&ps_nv12_bytes, None, Some(&mut ps_nv12))?;
    let mut ps_yuv = None;
    device.CreatePixelShader(&ps_yuv_bytes, None, Some(&mut ps_yuv))?;

    let sam_desc = D3D11_SAMPLER_DESC {
        Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
        AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
        MaxLOD: f32::MAX,
        ..Default::default()
    };
    let mut sampler = None;
    device.CreateSamplerState(&sam_desc, Some(&mut sampler))?;

    let cb_desc = D3D11_BUFFER_DESC {
        ByteWidth: std::mem::size_of::<ShaderParams>() as u32,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        ..Default::default()
    };
    let mut cb = None;
    device.CreateBuffer(&cb_desc, None, Some(&mut cb))?;

    Ok((vs.unwrap(), ps_nv12.unwrap(), ps_yuv.unwrap(), sampler.unwrap(), cb.unwrap()))
}

unsafe fn try_init_d3d11va(s: &mut D3D11EngineInner, codec: *const ff::AVCodec) -> bool {
    let hw_ref = ff::av_hwdevice_ctx_alloc(ff::AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA);
    if hw_ref.is_null() {
        return false;
    }

    let hw_dev_ctx = (*hw_ref).data as *mut ff::AVHWDeviceContext;
    let d3d_ctx = (*hw_dev_ctx).hwctx as *mut AvD3d11VaDeviceContext;
    (*d3d_ctx).device = s.device.as_raw();
    (*d3d_ctx).device_context = s.context.as_raw();
    std::mem::forget(s.device.clone());
    std::mem::forget(s.context.clone());

    if ff::av_hwdevice_ctx_init(hw_ref) < 0 {
        let mut h = hw_ref;
        ff::av_buffer_unref(&mut h);
        return false;
    }

    let ctx = ff::avcodec_alloc_context3(codec);
    if ctx.is_null() {
        let mut h = hw_ref;
        ff::av_buffer_unref(&mut h);
        return false;
    }

    (*ctx).hw_device_ctx = ff::av_buffer_ref(hw_ref);
    (*ctx).flags |= ff::AV_CODEC_FLAG_LOW_DELAY as i32;
    (*ctx).flags2 |= ff::AV_CODEC_FLAG2_FAST as i32;
    (*ctx).thread_count = 1;

    if ff::avcodec_open2(ctx, codec, ptr::null_mut()) < 0 {
        let mut c = ctx;
        ff::avcodec_free_context(&mut c);
        let mut h = hw_ref;
        ff::av_buffer_unref(&mut h);
        return false;
    }

    s.hw_device_ctx = hw_ref;
    s.codec_ctx = ctx;
    true
}

unsafe fn init_software_decoder(s: &mut D3D11EngineInner, codec: *const ff::AVCodec) -> Result<()> {
    let ctx = ff::avcodec_alloc_context3(codec);
    if ctx.is_null() {
        anyhow::bail!("avcodec_alloc_context3 failed");
    }
    (*ctx).flags |= ff::AV_CODEC_FLAG_LOW_DELAY as i32;
    (*ctx).flags2 |= ff::AV_CODEC_FLAG2_FAST as i32;
    (*ctx).thread_count = 4;
    (*ctx).thread_type = ff::FF_THREAD_SLICE as i32;

    let err = ff::avcodec_open2(ctx, codec, ptr::null_mut());
    if err < 0 {
        let mut c = ctx;
        ff::avcodec_free_context(&mut c);
        anyhow::bail!("avcodec_open2 failed: {err}");
    }
    s.codec_ctx = ctx;
    Ok(())
}

unsafe fn recreate_textures(s: &mut D3D11EngineInner, w: u32, h: u32) -> Result<()> {
    let nv12_desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_NV12,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..Default::default()
    };
    let mut nv12 = None;
    s.device.CreateTexture2D(&nv12_desc, None, Some(&mut nv12))?;
    let nv12 = nv12.unwrap();

    let srv_y_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_R8_UNORM,
        ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D11_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1 },
        },
    };
    let srv_uv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_R8G8_UNORM,
        ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D11_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1 },
        },
    };
    let mut sy = None;
    let mut suv = None;
    s.device.CreateShaderResourceView(&nv12, Some(&srv_y_desc), Some(&mut sy))?;
    s.device.CreateShaderResourceView(&nv12, Some(&srv_uv_desc), Some(&mut suv))?;

    s.nv12_tex = Some(nv12);
    s.srv_nv12_y = sy;
    s.srv_nv12_uv = suv;

    let (ty, rvy) = create_dynamic_r8(&s.device, w, h)?;
    let (tu, rvu) = create_dynamic_r8(&s.device, (w / 2).max(1), (h / 2).max(1))?;
    let (tv, rvv) = create_dynamic_r8(&s.device, (w / 2).max(1), (h / 2).max(1))?;
    s.sw_tex_y = Some(ty);
    s.sw_tex_u = Some(tu);
    s.sw_tex_v = Some(tv);
    s.srv_sw_y = Some(rvy);
    s.srv_sw_u = Some(rvu);
    s.srv_sw_v = Some(rvv);
    Ok(())
}

unsafe fn create_dynamic_r8(device: &ID3D11Device, w: u32, h: u32) -> Result<(ID3D11Texture2D, ID3D11ShaderResourceView)> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        ..Default::default()
    };
    let mut tex = None;
    device.CreateTexture2D(&desc, None, Some(&mut tex))?;
    let tex = tex.unwrap();
    let mut srv = None;
    device.CreateShaderResourceView(&tex, None, Some(&mut srv))?;
    Ok((tex, srv.unwrap()))
}

unsafe fn render_avframe(s: &mut D3D11EngineInner, decode_ms: f64) {
    let fw = (*s.frame).width as u32;
    let fh = (*s.frame).height as u32;
    if fw == 0 || fh == 0 {
        return;
    }

    if fw != s.tex_w || fh != s.tex_h {
        s.tex_w = fw;
        s.tex_h = fh;
        let _ = recreate_textures(s, fw, fh);
    }

    let fmt = (*s.frame).format;
    let mut drawn = false;

    if fmt == ff::AVPixelFormat::AV_PIX_FMT_D3D11 as i32 {
        let raw_tex = (*s.frame).data[0] as *mut c_void;
        let slice = (*s.frame).data[1] as usize as u32;
        if !raw_tex.is_null() {
            if let (Some(nv12), Some(sy), Some(suv)) = (&s.nv12_tex, &s.srv_nv12_y, &s.srv_nv12_uv) {
                if let Some(src_tex) = ID3D11Texture2D::from_raw_borrowed(&raw_tex) {
                    let src_box = D3D11_BOX { left: 0, top: 0, front: 0, right: fw, bottom: fh, back: 1 };
                    s.context.CopySubresourceRegion(nv12, 0, 0, 0, 0, src_tex, slice, Some(&src_box));
                    draw_quad(s, &s.ps_nv12, &[Some(sy.clone()), Some(suv.clone()), None]);
                    drawn = true;
                }
            }
        }
    } else if fmt == ff::AVPixelFormat::AV_PIX_FMT_YUV420P as i32 {
        if let (Some(ty), Some(tu), Some(tv), Some(rvy), Some(rvu), Some(rvv)) =
            (&s.sw_tex_y, &s.sw_tex_u, &s.sw_tex_v, &s.srv_sw_y, &s.srv_sw_u, &s.srv_sw_v)
        {
            upload_plane(&s.context, ty, (*s.frame).data[0], (*s.frame).linesize[0], fw, fh);
            upload_plane(&s.context, tu, (*s.frame).data[1], (*s.frame).linesize[1], (fw / 2).max(1), (fh / 2).max(1));
            upload_plane(&s.context, tv, (*s.frame).data[2], (*s.frame).linesize[2], (fw / 2).max(1), (fh / 2).max(1));
            draw_quad(s, &s.ps_yuv420, &[Some(rvy.clone()), Some(rvu.clone()), Some(rvv.clone())]);
            drawn = true;
        }
    }

    if !drawn && s.using_hw {
        let sw = ff::av_frame_alloc();
        if !sw.is_null() {
            if ff::av_hwframe_transfer_data(sw, s.frame, 0) >= 0 {
                if (*sw).format == ff::AVPixelFormat::AV_PIX_FMT_NV12 as i32 {
                    upload_nv12_to_yuv(s, sw, fw, fh);
                } else if (*sw).format == ff::AVPixelFormat::AV_PIX_FMT_YUV420P as i32 {
                    if let (Some(ty), Some(tu), Some(tv), Some(rvy), Some(rvu), Some(rvv)) =
                        (&s.sw_tex_y, &s.sw_tex_u, &s.sw_tex_v, &s.srv_sw_y, &s.srv_sw_u, &s.srv_sw_v)
                    {
                        upload_plane(&s.context, ty, (*sw).data[0], (*sw).linesize[0], fw, fh);
                        upload_plane(&s.context, tu, (*sw).data[1], (*sw).linesize[1], (fw / 2).max(1), (fh / 2).max(1));
                        upload_plane(&s.context, tv, (*sw).data[2], (*sw).linesize[2], (fw / 2).max(1), (fh / 2).max(1));
                        draw_quad(s, &s.ps_yuv420, &[Some(rvy.clone()), Some(rvu.clone()), Some(rvv.clone())]);
                    }
                }
            }
            let mut f = sw;
            ff::av_frame_free(&mut f);
        }
    }

    s.total_frames += 1;
    s.window_frames += 1;
    s.avg_decode_ms = if s.avg_decode_ms == 0.0 {
        decode_ms
    } else {
        s.avg_decode_ms * 0.85 + decode_ms * 0.15
    };

    if s.fps_timer.elapsed().as_millis() >= 500 {
        let fps = (s.window_frames as f64) / s.fps_timer.elapsed().as_secs_f64();
        s.window_frames = 0;
        s.fps_timer = Instant::now();
        if let Some(cb) = &s.on_telemetry {
            cb(VideoTelemetry {
                fps: (fps * 10.0).round() / 10.0,
                decode_latency_ms: (s.avg_decode_ms * 100.0).round() / 100.0,
                video_width: s.tex_w,
                video_height: s.tex_h,
                decoder_mode: s.decoder_mode.clone(),
                total_frames: s.total_frames,
            });
        }
    }
}

unsafe fn upload_nv12_to_yuv(s: &D3D11EngineInner, sw: *const ff::AVFrame, fw: u32, fh: u32) {
    let (Some(ty), Some(tu), Some(tv), Some(rvy), Some(rvu), Some(rvv)) =
        (&s.sw_tex_y, &s.sw_tex_u, &s.sw_tex_v, &s.srv_sw_y, &s.srv_sw_u, &s.srv_sw_v)
    else {
        return;
    };
    upload_plane(&s.context, ty, (*sw).data[0], (*sw).linesize[0], fw, fh);

    let mut mu = D3D11_MAPPED_SUBRESOURCE::default();
    let mut mv = D3D11_MAPPED_SUBRESOURCE::default();
    if s.context.Map(tu, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mu)).is_ok()
        && s.context.Map(tv, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mv)).is_ok()
    {
        let cw = (fw / 2) as usize;
        let ch = (fh / 2) as usize;
        let pitch = (*sw).linesize[1] as usize;
        let src = (*sw).data[1];
        for y in 0..ch {
            let srow = std::slice::from_raw_parts(src.add(y * pitch), cw * 2);
            let du = std::slice::from_raw_parts_mut((mu.pData as *mut u8).add(y * mu.RowPitch as usize), cw);
            let dv = std::slice::from_raw_parts_mut((mv.pData as *mut u8).add(y * mv.RowPitch as usize), cw);
            for x in 0..cw {
                du[x] = srow[x * 2];
                dv[x] = srow[x * 2 + 1];
            }
        }
        s.context.Unmap(tu, 0);
        s.context.Unmap(tv, 0);
        draw_quad(s, &s.ps_yuv420, &[Some(rvy.clone()), Some(rvu.clone()), Some(rvv.clone())]);
    }
}

unsafe fn upload_plane(ctx: &ID3D11DeviceContext, tex: &ID3D11Texture2D, src: *const u8, stride: i32, w: u32, h: u32) {
    if src.is_null() {
        return;
    }
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    if ctx.Map(tex, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped)).is_ok() {
        for y in 0..(h as usize) {
            ptr::copy_nonoverlapping(
                src.add(y * (stride as usize)),
                (mapped.pData as *mut u8).add(y * (mapped.RowPitch as usize)),
                w as usize,
            );
        }
        ctx.Unmap(tex, 0);
    }
}

unsafe fn draw_quad(
    s: &D3D11EngineInner,
    ps: &ID3D11PixelShader,
    srvs: &[Option<ID3D11ShaderResourceView>; 3],
) {
    let Some(rtv) = &s.rtv else { return };
    let (vx, vy, vw, vh) = s.compute_viewport();

    let params = ShaderParams {
        sharpen: s.sharpen,
        vibrance: s.vibrance,
        texel_x: 1.0 / (s.tex_w.max(1) as f32),
        texel_y: 1.0 / (s.tex_h.max(1) as f32),
    };
    s.context.UpdateSubresource(&s.cbuffer, 0, None, &params as *const _ as *const _, 0, 0);

    let rtvs = [Some(rtv.clone())];
    s.context.OMSetRenderTargets(Some(&rtvs), None);
    s.context.ClearRenderTargetView(rtv, &[0.031, 0.043, 0.067, 1.0]);

    let vp = [D3D11_VIEWPORT {
        TopLeftX: vx,
        TopLeftY: vy,
        Width: vw.max(1.0),
        Height: vh.max(1.0),
        MinDepth: 0.0,
        MaxDepth: 1.0,
    }];
    s.context.RSSetViewports(Some(&vp));
    s.context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
    s.context.IASetInputLayout(None);
    s.context.VSSetShader(&s.vs, None);
    s.context.PSSetShader(ps, None);
    let cbs = [Some(s.cbuffer.clone())];
    s.context.PSSetConstantBuffers(0, Some(&cbs));
    let sams = [Some(s.sampler.clone())];
    s.context.PSSetSamplers(0, Some(&sams));
    s.context.PSSetShaderResources(0, Some(srvs));
    s.context.Draw(3, 0);
    s.context.PSSetShaderResources(0, Some(&[None, None, None]));

    let flags = if s.allow_tearing {
        DXGI_PRESENT_ALLOW_TEARING
    } else {
        DXGI_PRESENT(0)
    };
    let _ = s.swap_chain.Present(0, flags);
}

unsafe fn clear_screen(s: &D3D11EngineInner) {
    if let Some(rtv) = &s.rtv {
        let rtvs = [Some(rtv.clone())];
        s.context.OMSetRenderTargets(Some(&rtvs), None);
        s.context.ClearRenderTargetView(rtv, &[0.031, 0.043, 0.067, 1.0]);
        let _ = s.swap_chain.Present(1, DXGI_PRESENT(0));
    }
}

unsafe fn free_ffmpeg_decoder(s: &mut D3D11EngineInner) {
    s.decoder_ready = false;
    if !s.packet.is_null() {
        let mut p = s.packet;
        ff::av_packet_free(&mut p);
        s.packet = ptr::null_mut();
    }
    if !s.frame.is_null() {
        let mut f = s.frame;
        ff::av_frame_free(&mut f);
        s.frame = ptr::null_mut();
    }
    if !s.codec_ctx.is_null() {
        let mut c = s.codec_ctx;
        ff::avcodec_free_context(&mut c);
        s.codec_ctx = ptr::null_mut();
    }
    if !s.hw_device_ctx.is_null() {
        let mut h = s.hw_device_ctx;
        ff::av_buffer_unref(&mut h);
        s.hw_device_ctx = ptr::null_mut();
    }
}

pub fn vk_to_dom_code(vk: u32, lparam: isize) -> Option<&'static str> {
    let extended = (lparam & (1 << 24)) != 0;
    let scancode = ((lparam >> 16) & 0xFF) as u32;
    match vk {
        0x41 => Some("KeyA"),
        0x42 => Some("KeyB"),
        0x43 => Some("KeyC"),
        0x44 => Some("KeyD"),
        0x45 => Some("KeyE"),
        0x46 => Some("KeyF"),
        0x47 => Some("KeyG"),
        0x48 => Some("KeyH"),
        0x49 => Some("KeyI"),
        0x4A => Some("KeyJ"),
        0x4B => Some("KeyK"),
        0x4C => Some("KeyL"),
        0x4D => Some("KeyM"),
        0x4E => Some("KeyN"),
        0x4F => Some("KeyO"),
        0x50 => Some("KeyP"),
        0x51 => Some("KeyQ"),
        0x52 => Some("KeyR"),
        0x53 => Some("KeyS"),
        0x54 => Some("KeyT"),
        0x55 => Some("KeyU"),
        0x56 => Some("KeyV"),
        0x57 => Some("KeyW"),
        0x58 => Some("KeyX"),
        0x59 => Some("KeyY"),
        0x5A => Some("KeyZ"),
        0x30 => Some("Digit0"),
        0x31 => Some("Digit1"),
        0x32 => Some("Digit2"),
        0x33 => Some("Digit3"),
        0x34 => Some("Digit4"),
        0x35 => Some("Digit5"),
        0x36 => Some("Digit6"),
        0x37 => Some("Digit7"),
        0x38 => Some("Digit8"),
        0x39 => Some("Digit9"),
        0x20 => Some("Space"),
        0x09 => Some("Tab"),
        0x1B => Some("Escape"),
        0x0D => Some("Enter"),
        0x08 => Some("Backspace"),
        0x10 => Some(if scancode == 0x36 { "ShiftRight" } else { "ShiftLeft" }),
        0x11 => Some(if extended { "ControlRight" } else { "ControlLeft" }),
        0x12 => Some(if extended { "AltRight" } else { "AltLeft" }),
        0x70 => Some("F1"),
        0x71 => Some("F2"),
        0x72 => Some("F3"),
        0x73 => Some("F4"),
        0x74 => Some("F5"),
        0x75 => Some("F6"),
        0x76 => Some("F7"),
        0x77 => Some("F8"),
        0x78 => Some("F9"),
        0x79 => Some("F10"),
        0x7A => Some("F11"),
        0x7B => Some("F12"),
        0xC0 => Some("Backquote"),
        0x14 => Some("CapsLock"),
        0xDB => Some("BracketLeft"),
        0xDD => Some("BracketRight"),
        0xBD => Some("Minus"),
        0xBB => Some("Equal"),
        0x60 => Some("Numpad0"),
        0x61 => Some("Numpad1"),
        0x62 => Some("Numpad2"),
        0x63 => Some("Numpad3"),
        0x64 => Some("Numpad4"),
        0x65 => Some("Numpad5"),
        0x66 => Some("Numpad6"),
        0x67 => Some("Numpad7"),
        0x68 => Some("Numpad8"),
        0x69 => Some("Numpad9"),
        0x25 => Some("ArrowLeft"),
        0x26 => Some("ArrowUp"),
        0x27 => Some("ArrowRight"),
        0x28 => Some("ArrowDown"),
        _ => None,
    }
}

unsafe extern "system" fn video_wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
            return LRESULT(0);
        }
        _ => {}
    }

    let bridge_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
    if bridge_ptr == 0 {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let bridge = &mut *(bridge_ptr as *mut InputBridge);

    match msg {
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wparam.0 as u32;
            if msg == WM_SYSKEYDOWN && vk == 0x73 {
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
            if (lparam.0 & (1 << 30)) == 0 {
                if let Some(code) = vk_to_dom_code(vk, lparam.0) {
                    if let Some(cb) = &bridge.on_key {
                        cb(code, true);
                    }
                }
            }
            LRESULT(0)
        }
        WM_KEYUP | WM_SYSKEYUP => {
            let vk = wparam.0 as u32;
            if let Some(code) = vk_to_dom_code(vk, lparam.0) {
                if let Some(cb) = &bridge.on_key {
                    cb(code, false);
                }
            }
            LRESULT(0)
        }
        WM_INPUT if bridge.cursor_locked => {
            let mut size: u32 = 0;
            let hdr_size = std::mem::size_of::<RAWINPUTHEADER>() as u32;
            GetRawInputData(HRAWINPUT(lparam.0 as *mut _), RID_INPUT, None, &mut size, hdr_size);
            if size > 0 && size <= 512 {
                let mut buf = [0u8; 512];
                if GetRawInputData(
                    HRAWINPUT(lparam.0 as *mut _),
                    RID_INPUT,
                    Some(buf.as_mut_ptr() as *mut _),
                    &mut size,
                    hdr_size,
                ) == size
                {
                    let raw = &*(buf.as_ptr() as *const RAWINPUT);
                    if raw.header.dwType == RIM_TYPEMOUSE.0 && (raw.data.mouse.usFlags.0 & MOUSE_MOVE_ABSOLUTE.0) == 0 {
                        let dx = raw.data.mouse.lLastX;
                        let dy = raw.data.mouse.lLastY;
                        if (dx != 0 || dy != 0) && bridge.keymap.is_some() {
                            if let Some(km) = &bridge.keymap {
                                km.handle_raw_mouse_delta(dx, dy);
                            }
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let _ = SetFocus(hwnd);
            if bridge.cursor_locked {
                if let Some(km) = &bridge.keymap {
                    km.handle_mouse_button("MouseLeft", true);
                }
            } else {
                bridge.pointer_touch_active = true;
                SetCapture(hwnd);
                send_direct_touch(bridge, lparam, TouchAction::Down);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if bridge.cursor_locked {
                if let Some(km) = &bridge.keymap {
                    km.handle_mouse_button("MouseLeft", false);
                }
            } else if bridge.pointer_touch_active {
                bridge.pointer_touch_active = false;
                let _ = ReleaseCapture();
                send_direct_touch(bridge, lparam, TouchAction::Up);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (hx, hy) = unpack_point(lparam);
            if let Some(km) = &bridge.keymap {
                let (vx, vy, vw, vh) = bridge.inner.lock().compute_viewport();
                km.update_cursor_norm(((hx as f32 - vx) / vw.max(1.0)) as f64, ((hy as f32 - vy) / vh.max(1.0)) as f64);
            }
            if !bridge.cursor_locked && bridge.pointer_touch_active {
                send_direct_touch(bridge, lparam, TouchAction::Move);
            }
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            let _ = SetFocus(hwnd);
            if let Some(km) = &bridge.keymap {
                km.handle_mouse_button("MouseRight", true);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            if let Some(km) = &bridge.keymap {
                km.handle_mouse_button("MouseRight", false);
            }
            LRESULT(0)
        }
        WM_MBUTTONDOWN => {
            if let Some(km) = &bridge.keymap {
                km.handle_mouse_button("MouseMiddle", true);
            }
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            if let Some(km) = &bridge.keymap {
                km.handle_mouse_button("MouseMiddle", false);
            }
            LRESULT(0)
        }
        WM_XBUTTONDOWN => {
            let xbtn = (wparam.0 >> 16) & 0xFFFF;
            let key = if xbtn == 1 { "Mouse4" } else { "Mouse5" };
            if let Some(km) = &bridge.keymap {
                km.handle_mouse_button(key, true);
            }
            LRESULT(1)
        }
        WM_XBUTTONUP => {
            let xbtn = (wparam.0 >> 16) & 0xFFFF;
            let key = if xbtn == 1 { "Mouse4" } else { "Mouse5" };
            if let Some(km) = &bridge.keymap {
                km.handle_mouse_button(key, false);
            }
            LRESULT(1)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32 / 120.0;
            if bridge.cursor_locked {
                if let Some(km) = &bridge.keymap {
                    let key = if delta > 0.0 { "WheelUp" } else { "WheelDown" };
                    km.handle_mouse_button(key, true);
                    km.handle_mouse_button(key, false);
                }
            } else if let Some(ctrl) = &bridge.control {
                let (hx, hy) = unpack_point(lparam);
                let (pw, ph) = ctrl.dimensions();
                let (px, py) = bridge.inner.lock().host_to_phone(hx, hy, pw, ph);
                ctrl.send(encode_inject_scroll_event(px, py, pw, ph, 0.0, delta, 0));
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn send_direct_touch(bridge: &InputBridge, lparam: LPARAM, action: TouchAction) {
    let Some(ctrl) = &bridge.control else { return };
    let (hx, hy) = unpack_point(lparam);
    let (pw, ph) = ctrl.dimensions();
    let (px, py) = bridge.inner.lock().host_to_phone(hx, hy, pw, ph);
    let pressure = if action == TouchAction::Up { 0.0 } else { 1.0 };
    ctrl.send(encode_inject_touch_event(action, 99, px, py, pw, ph, pressure, 0, 0));
}

fn unpack_point(lparam: LPARAM) -> (i32, i32) {
    let x = (lparam.0 & 0xFFFF) as i16 as i32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::vk_to_dom_code;

    #[test]
    fn maps_win32_virtual_keys_to_dom_codes() {
        assert_eq!(vk_to_dom_code(0x57, 0), Some("KeyW"));
        assert_eq!(vk_to_dom_code(0x31, 0), Some("Digit1"));
        assert_eq!(vk_to_dom_code(0x20, 0), Some("Space"));
        assert_eq!(vk_to_dom_code(0x77, 0), Some("F8"));
        assert_eq!(vk_to_dom_code(0x11, 0), Some("ControlLeft"));
        assert_eq!(vk_to_dom_code(0x11, 1 << 24), Some("ControlRight"));
        assert_eq!(vk_to_dom_code(0x10, 0x2A << 16), Some("ShiftLeft"));
        assert_eq!(vk_to_dom_code(0x10, 0x36 << 16), Some("ShiftRight"));
    }
}
