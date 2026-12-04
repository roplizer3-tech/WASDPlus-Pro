using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using FFmpeg.AutoGen;
using Vortice;
using Vortice.D3DCompiler;
using Vortice.Direct3D;
using Vortice.Direct3D11;
using Vortice.DXGI;
using Vortice.Mathematics;
using WASDPlus.Core.Models;
using ID3D11Device = Vortice.Direct3D11.ID3D11Device;
using ID3D11DeviceContext = Vortice.Direct3D11.ID3D11DeviceContext;
using ID3D11Texture2D = Vortice.Direct3D11.ID3D11Texture2D;

namespace WASDPlus.Core.Video;

public sealed unsafe class D3D11VideoRenderer : IDisposable
{
    private const string HlslSource = """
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
            // BT.709 limited->full conversion
            float r = yy + 1.5748f * vv;
            float g = yy - 0.1873f * uu - 0.4681f * vv;
            float b = yy + 1.8556f * uu;
            return saturate(float3(r, g, b));
        }

        float4 PSNv12(VSOut i) : SV_TARGET {
            float y = g_texY.Sample(g_sam, i.uv);
            float2 uv = g_texUV.Sample(g_sam, i.uv);
            return float4(YuvToRgb(y, uv.x, uv.y), 1.0f);
        }

        float4 PSYuv420(VSOut i) : SV_TARGET {
            float y = g_texY.Sample(g_sam, i.uv);
            float u = g_texU.Sample(g_sam, i.uv);
            float v = g_texV.Sample(g_sam, i.uv);
            return float4(YuvToRgb(y, u, v), 1.0f);
        }
        """;

    private readonly object _renderLock = new();
    private readonly Stopwatch _fpsTimer = Stopwatch.StartNew();
    private readonly Stopwatch _decodeStopwatch = new();

    private ID3D11Device? _device;
    private ID3D11DeviceContext? _context;
    private IDXGISwapChain1? _swapChain;
    private ID3D11RenderTargetView? _rtv;
    private ID3D11VertexShader? _vs;
    private ID3D11PixelShader? _psNv12;
    private ID3D11PixelShader? _psYuv420;
    private ID3D11SamplerState? _sampler;

    // Zero-copy NV12 GPU target texture
    private ID3D11Texture2D? _nv12Tex;
    private ID3D11ShaderResourceView? _srvNv12Y;
    private ID3D11ShaderResourceView? _srvNv12UV;

    // Software YUV420P GPU upload fallback textures
    private ID3D11Texture2D? _swTexY;
    private ID3D11Texture2D? _swTexU;
    private ID3D11Texture2D? _swTexV;
    private ID3D11ShaderResourceView? _srvSwY;
    private ID3D11ShaderResourceView? _srvSwU;
    private ID3D11ShaderResourceView? _srvSwV;

    private int _texWidth;
    private int _texHeight;
    private int _hostWidth = 1280;
    private int _hostHeight = 720;
    private bool _allowTearing;
    private ViewportFitMode _fitMode = ViewportFitMode.Fit;

    // FFmpeg handles
    private AVCodecContext* _codecCtx;
    private AVBufferRef* _hwDeviceCtx;
    private AVFrame* _frame;
    private AVPacket* _packet;
    private byte[]? _pendingConfig;
    private bool _usingHwDecode;
    private bool _ffmpegInitialized;
    private bool _disposed;

    // Telemetry
    private long _totalFrames;
    private long _windowFrames;
    private double _currentFps;
    private double _avgDecodeMs;
    private string _decoderMode = "Initializing";

    public int VideoWidth => _texWidth;
    public int VideoHeight => _texHeight;
    public int HostWidth => _hostWidth;
    public int HostHeight => _hostHeight;
    public ViewportFitMode FitMode
    {
        get => _fitMode;
        set => _fitMode = value;
    }

    public event Action<VideoTelemetry>? TelemetryUpdated;
    public event Action<int, int>? VideoDimensionsChanged;

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool SetDllDirectory(string lpPathName);

    public D3D11VideoRenderer(string? ffmpegDir = null)
    {
        var resolvedDir = ResolveFfmpegDirectory(ffmpegDir);
        if (!string.IsNullOrEmpty(resolvedDir))
        {
            SetDllDirectory(resolvedDir);
            ffmpeg.RootPath = resolvedDir;
        }
    }

    public static string? ResolveFfmpegDirectory(string? customDir = null)
    {
        var candidates = new[]
        {
            customDir,
            Path.Combine(AppContext.BaseDirectory, "ffmpeg"),
            AppContext.BaseDirectory,
        };
        foreach (var c in candidates)
        {
            if (!string.IsNullOrWhiteSpace(c) && File.Exists(Path.Combine(c, "avcodec-61.dll")))
                return c;
        }
        return null;
    }

    public void Initialize(nint hwnd, int width, int height)
    {
        lock (_renderLock)
        {
            _hostWidth = Math.Max(64, width);
            _hostHeight = Math.Max(64, height);

            var featureLevels = new[]
            {
                FeatureLevel.Level_11_1,
                FeatureLevel.Level_11_0,
                FeatureLevel.Level_10_1
            };

            if (D3D11.D3D11CreateDevice(
                    null,
                    DriverType.Hardware,
                    DeviceCreationFlags.VideoSupport | DeviceCreationFlags.BgraSupport,
                    featureLevels,
                    out _device).Failure || _device is null)
            {
                D3D11.D3D11CreateDevice(
                    null,
                    DriverType.Hardware,
                    DeviceCreationFlags.BgraSupport,
                    featureLevels,
                    out _device).CheckError();
            }

            _context = _device!.ImmediateContext;

            using (var mt = _device.QueryInterfaceOrNull<ID3D11Multithread>())
            {
                mt?.SetMultithreadProtected(true);
            }

            using var dxgiDevice = _device.QueryInterface<IDXGIDevice>();
            using var adapter = dxgiDevice.GetAdapter();
            using var factory = adapter.GetParent<IDXGIFactory2>();

            using (var factory5 = factory.QueryInterfaceOrNull<IDXGIFactory5>())
            {
                _allowTearing = factory5?.PresentAllowTearing ?? false;
            }

            var scDesc = new SwapChainDescription1
            {
                Width = (uint)_hostWidth,
                Height = (uint)_hostHeight,
                Format = Format.B8G8R8A8_UNorm,
                Stereo = false,
                SampleDescription = new SampleDescription(1, 0),
                BufferUsage = Usage.RenderTargetOutput,
                BufferCount = 2,
                Scaling = Scaling.Stretch,
                SwapEffect = SwapEffect.FlipDiscard,
                AlphaMode = AlphaMode.Ignore,
                Flags = _allowTearing ? SwapChainFlags.AllowTearing : SwapChainFlags.None
            };

            _swapChain = factory.CreateSwapChainForHwnd(_device, hwnd, scDesc);
            factory.MakeWindowAssociation(hwnd, WindowAssociationFlags.IgnoreAltEnter);

            RecreateRenderTargetView();
            CompileShaders();
            ClearScreen();
        }
    }

    public void InitDecoder(uint codecId)
    {
        lock (_renderLock)
        {
            DisposeDecoder();

            var ffCodecId = codecId == 0x68323635 ? AVCodecID.AV_CODEC_ID_HEVC : AVCodecID.AV_CODEC_ID_H264;
            AVCodec* codec = ffmpeg.avcodec_find_decoder(ffCodecId);
            if (codec == null)
                throw new InvalidOperationException($"FFmpeg decoder not found for {ffCodecId}");

            _frame = ffmpeg.av_frame_alloc();
            _packet = ffmpeg.av_packet_alloc();

            if (TryCreateHardwareCodecContext(codec))
            {
                _usingHwDecode = true;
                _decoderMode = "D3D11VA Hardware Zero-Copy";
            }
            else
            {
                CreateSoftwareCodecContext(codec);
                _usingHwDecode = false;
                _decoderMode = "CPU YUV420P + GPU Shader";
            }

            _pendingConfig = null;
            _ffmpegInitialized = true;
        }
    }

    private bool TryCreateHardwareCodecContext(AVCodec* codec)
    {
        if (_device is null || _context is null) return false;

        AVBufferRef* hwRef = null;
        AVCodecContext* ctx = null;
        try
        {
            hwRef = ffmpeg.av_hwdevice_ctx_alloc(AVHWDeviceType.AV_HWDEVICE_TYPE_D3D11VA);
            if (hwRef == null) return false;

            var hwDevCtx = (AVHWDeviceContext*)hwRef->data;
            var d3d11Ctx = (AVD3D11VADeviceContext*)hwDevCtx->hwctx;

            d3d11Ctx->device = (FFmpeg.AutoGen.ID3D11Device*)_device.NativePointer;
            d3d11Ctx->device_context = (FFmpeg.AutoGen.ID3D11DeviceContext*)_context.NativePointer;
            Marshal.AddRef(_device.NativePointer);
            Marshal.AddRef(_context.NativePointer);

            if (ffmpeg.av_hwdevice_ctx_init(hwRef) < 0)
            {
                ffmpeg.av_buffer_unref(&hwRef);
                return false;
            }

            ctx = ffmpeg.avcodec_alloc_context3(codec);
            if (ctx == null)
            {
                ffmpeg.av_buffer_unref(&hwRef);
                return false;
            }

            ctx->hw_device_ctx = ffmpeg.av_buffer_ref(hwRef);
            ctx->flags |= ffmpeg.AV_CODEC_FLAG_LOW_DELAY;
            ctx->flags2 |= ffmpeg.AV_CODEC_FLAG2_FAST;
            ctx->thread_count = 1;

            if (ffmpeg.avcodec_open2(ctx, codec, null) < 0)
            {
                ffmpeg.avcodec_free_context(&ctx);
                ffmpeg.av_buffer_unref(&hwRef);
                return false;
            }

            _hwDeviceCtx = hwRef;
            _codecCtx = ctx;
            return true;
        }
        catch
        {
            if (ctx != null) ffmpeg.avcodec_free_context(&ctx);
            if (hwRef != null) ffmpeg.av_buffer_unref(&hwRef);
            return false;
        }
    }

    private void CreateSoftwareCodecContext(AVCodec* codec)
    {
        _codecCtx = ffmpeg.avcodec_alloc_context3(codec);
        if (_codecCtx == null)
            throw new InvalidOperationException("Failed to allocate software AVCodecContext.");

        _codecCtx->flags |= ffmpeg.AV_CODEC_FLAG_LOW_DELAY;
        _codecCtx->flags2 |= ffmpeg.AV_CODEC_FLAG2_FAST;
        _codecCtx->thread_count = 4;
        _codecCtx->thread_type = ffmpeg.FF_THREAD_SLICE;

        int err = ffmpeg.avcodec_open2(_codecCtx, codec, null);
        if (err < 0)
            throw new InvalidOperationException($"avcodec_open2 failed with error {err}");
    }

    public void Resize(int width, int height)
    {
        if (width < 32 || height < 32) return;
        lock (_renderLock)
        {
            if (_swapChain is null || (_hostWidth == width && _hostHeight == height)) return;
            _hostWidth = width;
            _hostHeight = height;

            _rtv?.Dispose();
            _rtv = null;
            _context?.ClearState();

            var flags = _allowTearing ? SwapChainFlags.AllowTearing : SwapChainFlags.None;
            _swapChain.ResizeBuffers(2, (uint)_hostWidth, (uint)_hostHeight, Format.B8G8R8A8_UNorm, flags);
            RecreateRenderTargetView();
            PresentLastOrClear();
        }
    }

    public void SubmitPacket(byte[] payload, bool isConfig, bool isKeyFrame)
    {
        if (_disposed || !_ffmpegInitialized || _codecCtx == null) return;

        if (isConfig)
        {
            _pendingConfig = payload;
            return;
        }

        byte[] dataToSend = payload;
        if (_pendingConfig != null && isKeyFrame)
        {
            dataToSend = new byte[_pendingConfig.Length + payload.Length];
            Buffer.BlockCopy(_pendingConfig, 0, dataToSend, 0, _pendingConfig.Length);
            Buffer.BlockCopy(payload, 0, dataToSend, _pendingConfig.Length, payload.Length);
            _pendingConfig = null;
        }

        lock (_renderLock)
        {
            if (_disposed || _codecCtx == null || _packet == null || _frame == null) return;

            _decodeStopwatch.Restart();
            fixed (byte* pData = dataToSend)
            {
                ffmpeg.av_packet_unref(_packet);
                _packet->data = pData;
                _packet->size = dataToSend.Length;

                int sendRet = ffmpeg.avcodec_send_packet(_codecCtx, _packet);
                if (sendRet < 0) return;

                while (true)
                {
                    int recvRet = ffmpeg.avcodec_receive_frame(_codecCtx, _frame);
                    if (recvRet == ffmpeg.AVERROR(ffmpeg.EAGAIN) || recvRet == ffmpeg.AVERROR_EOF || recvRet < 0)
                        break;

                    RenderFrame(_frame);
                    ffmpeg.av_frame_unref(_frame);
                }
            }
            _decodeStopwatch.Stop();
        }
    }

    private void RenderFrame(AVFrame* frame)
    {
        if (_device is null || _context is null || _swapChain is null || _rtv is null) return;

        int fw = frame->width;
        int fh = frame->height;
        if (fw <= 0 || fh <= 0) return;

        bool dimsChanged = fw != _texWidth || fh != _texHeight;
        if (dimsChanged)
        {
            _texWidth = fw;
            _texHeight = fh;
            RecreateVideoTextures(fw, fh);
            VideoDimensionsChanged?.Invoke(fw, fh);
        }

        var fmt = (AVPixelFormat)frame->format;
        bool rendered = false;

        if (fmt == AVPixelFormat.AV_PIX_FMT_D3D11 && _nv12Tex != null && _srvNv12Y != null && _srvNv12UV != null)
        {
            nint rawTexPtr = (nint)frame->data[0];
            uint sliceIndex = (uint)(nint)frame->data[1];
            if (rawTexPtr != nint.Zero)
            {
                Marshal.AddRef(rawTexPtr);
                using var srcTex = new Vortice.Direct3D11.ID3D11Texture2D(rawTexPtr);
                _context.CopySubresourceRegion(
                    _nv12Tex, 0, 0, 0, 0,
                    srcTex, sliceIndex,
                    new Box(0, 0, 0, fw, fh, 1));

                DrawQuad(_psNv12!, _srvNv12Y, _srvNv12UV, null);
                rendered = true;
            }
        }
        else if (fmt == AVPixelFormat.AV_PIX_FMT_NV12 && _nv12Tex != null && _srvNv12Y != null && _srvNv12UV != null)
        {
            // CPU-side NV12 upload fallback
            UpdateDynamicNv12OrFallback(frame);
            rendered = true;
        }
        else if (fmt == AVPixelFormat.AV_PIX_FMT_YUV420P && _swTexY != null)
        {
            UploadPlane(_swTexY, frame->data[0], frame->linesize[0], fw, fh);
            UploadPlane(_swTexU!, frame->data[1], frame->linesize[1], fw / 2, fh / 2);
            UploadPlane(_swTexV!, frame->data[2], frame->linesize[2], fw / 2, fh / 2);
            DrawQuad(_psYuv420!, _srvSwY!, _srvSwU, _srvSwV);
            rendered = true;
        }

        if (!rendered && _usingHwDecode)
        {
            // Fallback: transfer hw frame to system YUV420P if direct slice copy unsupported
            AVFrame* sw = ffmpeg.av_frame_alloc();
            try
            {
                if (ffmpeg.av_hwframe_transfer_data(sw, frame, 0) >= 0)
                {
                    if ((AVPixelFormat)sw->format == AVPixelFormat.AV_PIX_FMT_NV12)
                    {
                        UpdateDynamicNv12OrFallback(sw);
                    }
                    else if (_swTexY != null)
                    {
                        UploadPlane(_swTexY, sw->data[0], sw->linesize[0], fw, fh);
                        UploadPlane(_swTexU!, sw->data[1], sw->linesize[1], fw / 2, fh / 2);
                        UploadPlane(_swTexV!, sw->data[2], sw->linesize[2], fw / 2, fh / 2);
                        DrawQuad(_psYuv420!, _srvSwY!, _srvSwU, _srvSwV);
                    }
                }
            }
            finally
            {
                ffmpeg.av_frame_free(&sw);
            }
        }

        _totalFrames++;
        _windowFrames++;
        double decodeMs = _decodeStopwatch.Elapsed.TotalMilliseconds;
        _avgDecodeMs = _avgDecodeMs == 0 ? decodeMs : (_avgDecodeMs * 0.85 + decodeMs * 0.15);

        if (_fpsTimer.ElapsedMilliseconds >= 500)
        {
            _currentFps = _windowFrames / _fpsTimer.Elapsed.TotalSeconds;
            _windowFrames = 0;
            _fpsTimer.Restart();
            TelemetryUpdated?.Invoke(new VideoTelemetry(
                Math.Round(_currentFps, 1),
                Math.Round(_avgDecodeMs, 2),
                _texWidth,
                _texHeight,
                _decoderMode,
                _totalFrames));
        }
    }

    private void UpdateDynamicNv12OrFallback(AVFrame* frame)
    {
        if (_context is null || _swTexY is null || _swTexU is null || _swTexV is null) return;
        int fw = frame->width;
        int fh = frame->height;
        UploadPlane(_swTexY, frame->data[0], frame->linesize[0], fw, fh);
        // De-interleave NV12 UV into U and V if needed, or copy via staging NV12
        var uvSrc = frame->data[1];
        int pitch = frame->linesize[1];
        var mapU = _context.Map(_swTexU, 0, MapMode.WriteDiscard, Vortice.Direct3D11.MapFlags.None);
        var mapV = _context.Map(_swTexV, 0, MapMode.WriteDiscard, Vortice.Direct3D11.MapFlags.None);
        try
        {
            int cw = fw / 2;
            int ch = fh / 2;
            for (int y = 0; y < ch; y++)
            {
                byte* srcRow = uvSrc + y * pitch;
                byte* dstU = (byte*)mapU.DataPointer + y * mapU.RowPitch;
                byte* dstV = (byte*)mapV.DataPointer + y * mapV.RowPitch;
                for (int x = 0; x < cw; x++)
                {
                    dstU[x] = srcRow[x * 2];
                    dstV[x] = srcRow[x * 2 + 1];
                }
            }
        }
        finally
        {
            _context.Unmap(_swTexU, 0);
            _context.Unmap(_swTexV, 0);
        }
        DrawQuad(_psYuv420!, _srvSwY!, _srvSwU, _srvSwV);
    }

    private void UploadPlane(ID3D11Texture2D tex, byte* src, int srcStride, int width, int height)
    {
        if (_context is null || src == null) return;
        var mapped = _context.Map(tex, 0, MapMode.WriteDiscard, Vortice.Direct3D11.MapFlags.None);
        try
        {
            for (int y = 0; y < height; y++)
            {
                Buffer.MemoryCopy(src + y * srcStride, (byte*)mapped.DataPointer + y * mapped.RowPitch, mapped.RowPitch, width);
            }
        }
        finally
        {
            _context.Unmap(tex, 0);
        }
    }

    private void DrawQuad(
        ID3D11PixelShader ps,
        ID3D11ShaderResourceView srv0,
        ID3D11ShaderResourceView? srv1,
        ID3D11ShaderResourceView? srv2)
    {
        if (_context is null || _rtv is null || _swapChain is null) return;

        var (vpX, vpY, vpW, vpH) = ComputeViewportRect();

        _context.OMSetRenderTargets(_rtv);
        _context.ClearRenderTargetView(_rtv, new Color4(0.043f, 0.055f, 0.078f, 1.0f));
        _context.RSSetViewport(new Viewport(vpX, vpY, vpW, vpH));
        _context.IASetPrimitiveTopology(PrimitiveTopology.TriangleStrip);
        _context.IASetInputLayout(null);
        _context.VSSetShader(_vs);
        _context.PSSetShader(ps);
        _context.PSSetSampler(0, _sampler);
        _context.PSSetShaderResources(0, [srv0, srv1!, srv2!]);
        _context.Draw(4, 0);
        _context.PSSetShaderResources(0, [null!, null!, null!]);

        _swapChain.Present(0, _allowTearing ? PresentFlags.AllowTearing : PresentFlags.None);
    }

    public (float X, float Y, float W, float H) ComputeViewportRect()
    {
        if (_texWidth <= 0 || _texHeight <= 0 || _hostWidth <= 0 || _hostHeight <= 0)
            return (0, 0, _hostWidth, _hostHeight);

        double hostAspect = (double)_hostWidth / _hostHeight;
        double videoAspect = (double)_texWidth / _texHeight;

        float w, h;
        if (_fitMode == ViewportFitMode.Fill)
        {
            if (videoAspect > hostAspect)
            {
                h = _hostHeight;
                w = (float)(h * videoAspect);
            }
            else
            {
                w = _hostWidth;
                h = (float)(w / videoAspect);
            }
        }
        else
        {
            if (videoAspect > hostAspect)
            {
                w = _hostWidth;
                h = (float)(w / videoAspect);
            }
            else
            {
                h = _hostHeight;
                w = (float)(h * videoAspect);
            }
        }

        float x = (_hostWidth - w) * 0.5f;
        float y = (_hostHeight - h) * 0.5f;
        return (x, y, w, h);
    }

    public (int PhoneX, int PhoneY) HostToPhone(double hostX, double hostY, int phoneW, int phoneH)
    {
        var (vx, vy, vw, vh) = ComputeViewportRect();
        double nx = Math.Clamp((hostX - vx) / Math.Max(1f, vw), 0.0, 1.0);
        double ny = Math.Clamp((hostY - vy) / Math.Max(1f, vh), 0.0, 1.0);
        return ((int)Math.Round(nx * Math.Max(1, phoneW)), (int)Math.Round(ny * Math.Max(1, phoneH)));
    }

    private void ClearScreen()
    {
        if (_context is null || _rtv is null || _swapChain is null) return;
        _context.OMSetRenderTargets(_rtv);
        _context.ClearRenderTargetView(_rtv, new Color4(0.043f, 0.055f, 0.078f, 1.0f));
        _swapChain.Present(1, PresentFlags.None);
    }

    private void PresentLastOrClear()
    {
        if (_texWidth > 0 && _nv12Tex != null && _srvNv12Y != null && _srvNv12UV != null && _usingHwDecode)
        {
            DrawQuad(_psNv12!, _srvNv12Y, _srvNv12UV, null);
        }
        else
        {
            ClearScreen();
        }
    }

    private void RecreateRenderTargetView()
    {
        if (_device is null || _swapChain is null) return;
        using var backBuffer = _swapChain.GetBuffer<ID3D11Texture2D>(0);
        _rtv = _device.CreateRenderTargetView(backBuffer);
    }

    private void RecreateVideoTextures(int w, int h)
    {
        _srvNv12Y?.Dispose(); _srvNv12UV?.Dispose(); _nv12Tex?.Dispose();
        _srvSwY?.Dispose(); _srvSwU?.Dispose(); _srvSwV?.Dispose();
        _swTexY?.Dispose(); _swTexU?.Dispose(); _swTexV?.Dispose();

        if (_device is null) return;

        // Hardware NV12 GPU target texture
        var nv12Desc = new Texture2DDescription
        {
            Width = (uint)w,
            Height = (uint)h,
            MipLevels = 1,
            ArraySize = 1,
            Format = Format.NV12,
            SampleDescription = new SampleDescription(1, 0),
            Usage = ResourceUsage.Default,
            BindFlags = BindFlags.ShaderResource
        };
        _nv12Tex = _device.CreateTexture2D(nv12Desc);
        _srvNv12Y = _device.CreateShaderResourceView(_nv12Tex, new ShaderResourceViewDescription(_nv12Tex, ShaderResourceViewDimension.Texture2D, Format.R8_UNorm));
        _srvNv12UV = _device.CreateShaderResourceView(_nv12Tex, new ShaderResourceViewDescription(_nv12Tex, ShaderResourceViewDimension.Texture2D, Format.R8G8_UNorm));

        // Software fallback planar YUV420P dynamic textures
        _swTexY = CreateDynamicR8(w, h);
        _swTexU = CreateDynamicR8(Math.Max(1, w / 2), Math.Max(1, h / 2));
        _swTexV = CreateDynamicR8(Math.Max(1, w / 2), Math.Max(1, h / 2));
        _srvSwY = _device.CreateShaderResourceView(_swTexY);
        _srvSwU = _device.CreateShaderResourceView(_swTexU);
        _srvSwV = _device.CreateShaderResourceView(_swTexV);
    }

    private ID3D11Texture2D CreateDynamicR8(int w, int h) =>
        _device!.CreateTexture2D(new Texture2DDescription
        {
            Width = (uint)w,
            Height = (uint)h,
            MipLevels = 1,
            ArraySize = 1,
            Format = Format.R8_UNorm,
            SampleDescription = new SampleDescription(1, 0),
            Usage = ResourceUsage.Dynamic,
            BindFlags = BindFlags.ShaderResource,
            CPUAccessFlags = CpuAccessFlags.Write
        });

    private void CompileShaders()
    {
        if (_device is null) return;
        var vsBytes = Compiler.Compile(HlslSource, "VSMain", "nv12.hlsl", "vs_5_0");
        var psNv12Bytes = Compiler.Compile(HlslSource, "PSNv12", "nv12.hlsl", "ps_5_0");
        var psYuvBytes = Compiler.Compile(HlslSource, "PSYuv420", "nv12.hlsl", "ps_5_0");

        _vs = _device.CreateVertexShader(vsBytes.Span);
        _psNv12 = _device.CreatePixelShader(psNv12Bytes.Span);
        _psYuv420 = _device.CreatePixelShader(psYuvBytes.Span);

        _sampler = _device.CreateSamplerState(new SamplerDescription
        {
            Filter = Filter.MinMagMipLinear,
            AddressU = TextureAddressMode.Clamp,
            AddressV = TextureAddressMode.Clamp,
            AddressW = TextureAddressMode.Clamp
        });
    }

    private void DisposeDecoder()
    {
        _ffmpegInitialized = false;
        if (_packet != null)
        {
            AVPacket* p = _packet;
            ffmpeg.av_packet_free(&p);
            _packet = null;
        }
        if (_frame != null)
        {
            AVFrame* f = _frame;
            ffmpeg.av_frame_free(&f);
            _frame = null;
        }
        if (_codecCtx != null)
        {
            AVCodecContext* c = _codecCtx;
            ffmpeg.avcodec_free_context(&c);
            _codecCtx = null;
        }
        if (_hwDeviceCtx != null)
        {
            AVBufferRef* h = _hwDeviceCtx;
            ffmpeg.av_buffer_unref(&h);
            _hwDeviceCtx = null;
        }
    }

    public void Dispose()
    {
        lock (_renderLock)
        {
            if (_disposed) return;
            _disposed = true;
            DisposeDecoder();

            _srvNv12Y?.Dispose(); _srvNv12UV?.Dispose(); _nv12Tex?.Dispose();
            _srvSwY?.Dispose(); _srvSwU?.Dispose(); _srvSwV?.Dispose();
            _swTexY?.Dispose(); _swTexU?.Dispose(); _swTexV?.Dispose();
            _sampler?.Dispose();
            _psNv12?.Dispose();
            _psYuv420?.Dispose();
            _vs?.Dispose();
            _rtv?.Dispose();
            _swapChain?.Dispose();
            _context?.Dispose();
            _device?.Dispose();
        }
    }
}
