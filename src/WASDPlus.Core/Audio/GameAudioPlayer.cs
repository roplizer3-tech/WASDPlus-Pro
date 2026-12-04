using FFmpeg.AutoGen;
using NAudio.CoreAudioApi;
using NAudio.Wave;

namespace WASDPlus.Core.Audio;

public sealed unsafe class GameAudioPlayer : IDisposable
{
    private readonly object _lock = new();
    private AVCodecContext* _codecCtx;
    private SwrContext* _swrCtx;
    private AVFrame* _frame;
    private AVPacket* _packet;
    private byte* _outBuffer;
    private int _outBufferCapacity;

    private BufferedWaveProvider? _waveProvider;
    private WasapiOut? _wasapiOut;
    private float _volume = 1.0f;
    private bool _muted;
    private bool _disposed;

    public float Volume
    {
        get => _volume;
        set => _volume = Math.Clamp(value, 0f, 1.5f);
    }

    public bool Muted
    {
        get => _muted;
        set => _muted = value;
    }

    public void Start()
    {
        lock (_lock)
        {
            StopInternal();

            var waveFormat = new WaveFormat(48000, 16, 2);
            _waveProvider = new BufferedWaveProvider(waveFormat)
            {
                DiscardOnBufferOverflow = true,
                BufferDuration = TimeSpan.FromMilliseconds(140)
            };

            _wasapiOut = new WasapiOut(AudioClientShareMode.Shared, true, 25);
            _wasapiOut.Init(_waveProvider);
            _wasapiOut.Play();

            InitOpusDecoder(null);
        }
    }

    private void InitOpusDecoder(byte[]? extradata)
    {
        DisposeDecoder();

        AVCodec* codec = ffmpeg.avcodec_find_decoder(AVCodecID.AV_CODEC_ID_OPUS);
        if (codec == null) return;

        _codecCtx = ffmpeg.avcodec_alloc_context3(codec);
        _codecCtx->sample_rate = 48000;
        AVChannelLayout layout;
        ffmpeg.av_channel_layout_default(&layout, 2);
        _codecCtx->ch_layout = layout;

        if (extradata is { Length: > 0 })
        {
            _codecCtx->extradata_size = extradata.Length;
            _codecCtx->extradata = (byte*)ffmpeg.av_malloc((nuint)(extradata.Length + ffmpeg.AV_INPUT_BUFFER_PADDING_SIZE));
            fixed (byte* src = extradata)
            {
                Buffer.MemoryCopy(src, _codecCtx->extradata, extradata.Length, extradata.Length);
            }
        }

        if (ffmpeg.avcodec_open2(_codecCtx, codec, null) < 0)
        {
            DisposeDecoder();
            return;
        }

        _frame = ffmpeg.av_frame_alloc();
        _packet = ffmpeg.av_packet_alloc();
    }

    public void SubmitPacket(byte[] payload, bool isConfig)
    {
        lock (_lock)
        {
            if (_disposed || _waveProvider is null) return;

            if (isConfig)
            {
                InitOpusDecoder(payload);
                return;
            }

            if (_codecCtx == null || _packet == null || _frame == null) return;

            fixed (byte* pData = payload)
            {
                ffmpeg.av_packet_unref(_packet);
                _packet->data = pData;
                _packet->size = payload.Length;

                if (ffmpeg.avcodec_send_packet(_codecCtx, _packet) < 0)
                    return;

                while (ffmpeg.avcodec_receive_frame(_codecCtx, _frame) >= 0)
                {
                    ResampleAndEnqueue(_frame);
                    ffmpeg.av_frame_unref(_frame);
                }
            }
        }
    }

    private void ResampleAndEnqueue(AVFrame* frame)
    {
        if (_waveProvider is null || frame->nb_samples <= 0) return;

        if (_swrCtx == null)
        {
            AVChannelLayout outLayout;
            ffmpeg.av_channel_layout_default(&outLayout, 2);
            SwrContext* swr = null;
            AVChannelLayout inLayout = frame->ch_layout;
            int ret = ffmpeg.swr_alloc_set_opts2(
                &swr,
                &outLayout,
                AVSampleFormat.AV_SAMPLE_FMT_S16,
                48000,
                &inLayout,
                (AVSampleFormat)frame->format,
                frame->sample_rate > 0 ? frame->sample_rate : 48000,
                0,
                null);
            if (ret < 0 || swr == null || ffmpeg.swr_init(swr) < 0)
            {
                if (swr != null) ffmpeg.swr_free(&swr);
                return;
            }
            _swrCtx = swr;
        }

        int outSamples = frame->nb_samples + 128;
        int neededBytes = outSamples * 2 * 2;
        if (neededBytes > _outBufferCapacity)
        {
            if (_outBuffer != null) ffmpeg.av_free(_outBuffer);
            _outBuffer = (byte*)ffmpeg.av_malloc((nuint)neededBytes);
            _outBufferCapacity = neededBytes;
        }

        byte* dstPtr = _outBuffer;
        int converted = ffmpeg.swr_convert(_swrCtx, &dstPtr, outSamples, frame->extended_data, frame->nb_samples);
        if (converted <= 0) return;

        int byteCount = converted * 4;
        var pcmBytes = new byte[byteCount];
        fixed (byte* pOut = pcmBytes)
        {
            Buffer.MemoryCopy(_outBuffer, pOut, byteCount, byteCount);
        }

        if (_muted || Math.Abs(_volume) < 0.001f)
        {
            Array.Clear(pcmBytes);
        }
        else if (Math.Abs(_volume - 1.0f) > 0.01f)
        {
            ScalePcm16(pcmBytes, _volume);
        }

        _waveProvider.AddSamples(pcmBytes, 0, byteCount);
    }

    public static void ScalePcm16(byte[] buffer, float gain)
    {
        for (int i = 0; i + 1 < buffer.Length; i += 2)
        {
            short sample = (short)(buffer[i] | (buffer[i + 1] << 8));
            int scaled = Math.Clamp((int)Math.Round(sample * gain), short.MinValue, short.MaxValue);
            buffer[i] = (byte)(scaled & 0xff);
            buffer[i + 1] = (byte)((scaled >> 8) & 0xff);
        }
    }

    private void DisposeDecoder()
    {
        if (_outBuffer != null)
        {
            ffmpeg.av_free(_outBuffer);
            _outBuffer = null;
            _outBufferCapacity = 0;
        }
        if (_swrCtx != null)
        {
            SwrContext* s = _swrCtx;
            ffmpeg.swr_free(&s);
            _swrCtx = null;
        }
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
    }

    private void StopInternal()
    {
        DisposeDecoder();
        _wasapiOut?.Stop();
        _wasapiOut?.Dispose();
        _wasapiOut = null;
        _waveProvider = null;
    }

    public void Dispose()
    {
        lock (_lock)
        {
            if (_disposed) return;
            _disposed = true;
            StopInternal();
        }
    }
}
