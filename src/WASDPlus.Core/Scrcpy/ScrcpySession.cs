using System.Buffers.Binary;
using System.Diagnostics;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Security.Cryptography;
using System.Text;
using System.Threading.Channels;
using WASDPlus.Core.Adb;
using WASDPlus.Core.Models;

namespace WASDPlus.Core.Scrcpy;

public sealed class ScrcpySession : IAsyncDisposable
{
    private readonly AdbClient _adb;
    private readonly string _serial;
    private readonly string _serverPath;
    private readonly StreamSettings _streamSettings;
    private readonly AudioSettings _audioSettings;
    private readonly Channel<byte[]> _controlChannel = Channel.CreateUnbounded<byte[]>(new UnboundedChannelOptions
    {
        SingleReader = true,
        SingleWriter = false
    });

    private CancellationTokenSource? _cts;
    private Process? _serverProcess;
    private TcpClient? _videoClient;
    private TcpClient? _audioClient;
    private TcpClient? _controlClient;
    private int _forwardedPort;
    private int _disposed;

    public string DeviceName { get; private set; } = "";
    public int PhoneWidth { get; private set; } = 1080;
    public int PhoneHeight { get; private set; } = 2400;

    public event Action<string>? DeviceMetaReceived;
    public event Action<uint, int, int>? VideoSessionStarted;
    public event Action<byte[], bool, bool, ulong>? VideoPacketReceived;
    public event Action<uint>? AudioStreamStarted;
    public event Action<byte[], bool, ulong>? AudioPacketReceived;
    public event Action<string>? AudioDisabled;
    public event Action<string>? LogReceived;
    public event Action<string?>? SessionClosed;

    public ScrcpySession(
        AdbClient adb,
        string serial,
        string serverPath,
        StreamSettings streamSettings,
        AudioSettings audioSettings)
    {
        _adb = adb;
        _serial = serial;
        _serverPath = serverPath;
        _streamSettings = streamSettings;
        _audioSettings = audioSettings;
    }

    public async Task StartAsync(CancellationToken ct = default)
    {
        _cts = CancellationTokenSource.CreateLinkedTokenSource(ct);
        var token = _cts.Token;

        uint scid = (uint)RandomNumberGenerator.GetInt32(1, int.MaxValue);
        string scidHex = scid.ToString("x8");
        string socketName = $"scrcpy_{scidHex}";

        _forwardedPort = GetFreeTcpPort();
        await _adb.PushAsync(_serial, _serverPath, "/data/local/tmp/scrcpy-server.jar", token);
        await _adb.ForwardAsync(_serial, _forwardedPort, socketName, token);

        string safeAudioSource = _audioSettings.AudioSource.Equals("playback", StringComparison.OrdinalIgnoreCase)
            ? "output"
            : _audioSettings.AudioSource;

        var args = new List<string>
        {
            "CLASSPATH=/data/local/tmp/scrcpy-server.jar",
            "app_process",
            "/",
            "com.genymobile.scrcpy.Server",
            ScrcpyProtocol.ServerVersion,
            $"scid={scidHex}",
            "log_level=info",
            "tunnel_forward=true",
            "video=true",
            $"audio={(_audioSettings.GameAudioEnabled ? "true" : "false")}",
            "control=true",
            $"video_codec={_streamSettings.VideoCodec}",
            "audio_codec=opus",
            $"audio_source={safeAudioSource}",
            "audio_dup=false",
            $"max_size={_streamSettings.MaxSize}",
            $"max_fps={_streamSettings.MaxFps}",
            $"video_bit_rate={Math.Clamp(_streamSettings.VideoBitRateMbps, 2, 40) * 1_000_000}",
            $"video_codec_options=i-frame-interval={_streamSettings.IFrameIntervalSeconds}",
            "audio_bit_rate=64000",
            "send_dummy_byte=true",
            "send_device_meta=true",
            "send_stream_meta=true",
            "send_frame_meta=true",
            $"stay_awake={(_streamSettings.StayAwake ? "true" : "false")}",
            $"show_touches={(_streamSettings.ShowTouches ? "true" : "false")}",
            "power_off_on_close=false",
            "power_on=true",
            "cleanup=true"
        };

        if (_streamSettings.OrientationLock == OrientationLockMode.Landscape)
            args.Add("capture_orientation=@90");
        else if (_streamSettings.OrientationLock == OrientationLockMode.Portrait)
            args.Add("capture_orientation=@0");

        _serverProcess = _adb.SpawnServer(_serial, string.Join(" ", args));
        _ = Task.Run(() => PumpLogsAsync(_serverProcess.StandardOutput, token), CancellationToken.None);
        _ = Task.Run(() => PumpLogsAsync(_serverProcess.StandardError, token), CancellationToken.None);
        _serverProcess.EnableRaisingEvents = true;
        _serverProcess.Exited += (_, _) =>
        {
            if (!_cts.IsCancellationRequested)
                _ = StopInternalAsync($"scrcpy-server exited ({_serverProcess.ExitCode})");
        };

        _videoClient = await ConnectWithDummyByteAsync(_forwardedPort, token);

        if (_audioSettings.GameAudioEnabled)
            _audioClient = await ConnectTcpAsync(_forwardedPort, token);

        _controlClient = await ConnectTcpAsync(_forwardedPort, token);

        if (_streamSettings.TurnScreenOff)
            SendControl(ScrcpyProtocol.EncodeSetDisplayPower(false));

        _ = Task.Factory.StartNew(() => RunVideoLoopAsync(token), token, TaskCreationOptions.LongRunning, TaskScheduler.Default);
        if (_audioClient != null)
            _ = Task.Factory.StartNew(() => RunAudioLoopAsync(token), token, TaskCreationOptions.LongRunning, TaskScheduler.Default);
        _ = Task.Factory.StartNew(() => RunControlLoopAsync(token), token, TaskCreationOptions.LongRunning, TaskScheduler.Default);
    }

    public void SendControl(byte[] message)
    {
        if (_disposed == 0)
            _controlChannel.Writer.TryWrite(message);
    }

    private async Task<TcpClient> ConnectWithDummyByteAsync(int port, CancellationToken ct)
    {
        for (int attempt = 0; attempt < 45; attempt++)
        {
            ct.ThrowIfCancellationRequested();
            TcpClient? client = null;
            try
            {
                client = await ConnectTcpAsync(port, ct);
                var stream = client.GetStream();
                var dummy = new byte[1];
                await ReadExactAsync(stream, dummy, ct);
                return client;
            }
            catch (OperationCanceledException)
            {
                client?.Dispose();
                throw;
            }
            catch
            {
                client?.Dispose();
                await Task.Delay(100, ct);
            }
        }
        throw new TimeoutException("Timed out connecting to scrcpy-server video socket.");
    }

    private static async Task<TcpClient> ConnectTcpAsync(int port, CancellationToken ct)
    {
        var client = new TcpClient { NoDelay = true, ReceiveBufferSize = 1024 * 512, SendBufferSize = 1024 * 64 };
        await client.ConnectAsync(IPAddress.Loopback, port, ct);
        return client;
    }

    private async Task RunVideoLoopAsync(CancellationToken ct)
    {
        try
        {
            var stream = _videoClient!.GetStream();
            var deviceMeta = new byte[64];
            await ReadExactAsync(stream, deviceMeta, ct);
            int nullIdx = Array.IndexOf(deviceMeta, (byte)0);
            DeviceName = Encoding.UTF8.GetString(deviceMeta, 0, nullIdx >= 0 ? nullIdx : 64).Trim();
            DeviceMetaReceived?.Invoke(DeviceName);

            var codecBuf = new byte[4];
            await ReadExactAsync(stream, codecBuf, ct);
            uint codecId = BinaryPrimitives.ReadUInt32BigEndian(codecBuf);
            if (codecId != ScrcpyProtocol.CodecH264 && codecId != ScrcpyProtocol.CodecH265)
                throw new NotSupportedException($"Unsupported video codec 0x{codecId:x8}");

            var header12 = new byte[12];
            while (!ct.IsCancellationRequested)
            {
                await ReadExactAsync(stream, header12, ct);
                var parsed = ScrcpyProtocol.ParseFrameHeader(header12);
                if (parsed.Kind == ScrcpyFrameKind.Session)
                {
                    if (parsed.Width > 0 && parsed.Height > 0)
                    {
                        PhoneWidth = parsed.Width;
                        PhoneHeight = parsed.Height;
                        VideoSessionStarted?.Invoke(codecId, parsed.Width, parsed.Height);
                    }
                    continue;
                }

                if (parsed.PacketSize <= 0 || parsed.PacketSize > 32 * 1024 * 1024)
                    throw new InvalidDataException($"Invalid video packet size: {parsed.PacketSize}");

                var payload = new byte[parsed.PacketSize];
                await ReadExactAsync(stream, payload, ct);
                VideoPacketReceived?.Invoke(payload, parsed.IsConfig, parsed.IsKeyFrame, parsed.Pts);
            }
        }
        catch (Exception ex) when (!ct.IsCancellationRequested)
        {
            await StopInternalAsync(ex.Message);
        }
    }

    private async Task RunAudioLoopAsync(CancellationToken ct)
    {
        try
        {
            var stream = _audioClient!.GetStream();
            var codecBuf = new byte[4];
            await ReadExactAsync(stream, codecBuf, ct);
            uint codecId = BinaryPrimitives.ReadUInt32BigEndian(codecBuf);
            if (codecId == 0 || codecId == 1)
            {
                AudioDisabled?.Invoke("Android audio capture unavailable on device");
                return;
            }

            AudioStreamStarted?.Invoke(codecId);

            var header12 = new byte[12];
            while (!ct.IsCancellationRequested)
            {
                await ReadExactAsync(stream, header12, ct);
                var parsed = ScrcpyProtocol.ParseFrameHeader(header12);
                if (parsed.Kind != ScrcpyFrameKind.Media || parsed.PacketSize <= 0) continue;

                var payload = new byte[parsed.PacketSize];
                await ReadExactAsync(stream, payload, ct);
                AudioPacketReceived?.Invoke(payload, parsed.IsConfig, parsed.Pts);
            }
        }
        catch (Exception ex) when (!ct.IsCancellationRequested)
        {
            AudioDisabled?.Invoke(ex.Message);
        }
    }

    private async Task RunControlLoopAsync(CancellationToken ct)
    {
        try
        {
            var stream = _controlClient!.GetStream();
            await foreach (var packet in _controlChannel.Reader.ReadAllAsync(ct))
            {
                await stream.WriteAsync(packet, ct);
            }
        }
        catch
        {
            // Expected on shutdown
        }
    }

    private async Task PumpLogsAsync(StreamReader reader, CancellationToken ct)
    {
        try
        {
            while (!ct.IsCancellationRequested)
            {
                var line = await reader.ReadLineAsync(ct);
                if (line is null) break;
                if (!string.IsNullOrWhiteSpace(line))
                    LogReceived?.Invoke(line);
            }
        }
        catch { }
    }

    private static async Task ReadExactAsync(NetworkStream stream, byte[] buffer, CancellationToken ct)
    {
        int offset = 0;
        while (offset < buffer.Length)
        {
            int read = await stream.ReadAsync(buffer.AsMemory(offset, buffer.Length - offset), ct);
            if (read == 0)
                throw new EndOfStreamException($"Socket closed while reading {buffer.Length} bytes.");
            offset += read;
        }
    }

    private static int GetFreeTcpPort()
    {
        using var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        return ((IPEndPoint)listener.LocalEndpoint).Port;
    }

    private async Task StopInternalAsync(string? reason)
    {
        if (Interlocked.Exchange(ref _disposed, 1) != 0) return;

        _controlChannel.Writer.TryComplete();
        try { _cts?.Cancel(); } catch { }

        try { _videoClient?.Dispose(); } catch { }
        try { _audioClient?.Dispose(); } catch { }
        try { _controlClient?.Dispose(); } catch { }
        try
        {
            if (_serverProcess is { HasExited: false })
                _serverProcess.Kill(entireProcessTree: true);
        }
        catch { }

        if (_forwardedPort > 0)
            await _adb.RemoveForwardAsync(_serial, _forwardedPort);

        _cts?.Dispose();
        SessionClosed?.Invoke(reason);
    }

    public ValueTask DisposeAsync() => new(StopInternalAsync(null));
}
