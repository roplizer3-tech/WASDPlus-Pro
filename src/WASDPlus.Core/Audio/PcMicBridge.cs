using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Security.Cryptography;
using NAudio.CoreAudioApi;
using NAudio.Wave;
using NAudio.Wave.SampleProviders;
using WASDPlus.Core.Adb;
using WASDPlus.Core.Models;

namespace WASDPlus.Core.Audio;

public sealed record AudioDeviceOption(int Index, string Id, string Name);

public sealed class PcMicBridge : IAsyncDisposable
{
    private readonly AdbClient _adb;
    private readonly string _micJarPath;
    private readonly string _serial;
    private readonly MicSettings _settings;

    private CancellationTokenSource? _cts;
    private Process? _serverProcess;
    private int _forwardedPort;
    private TcpClient? _tcpClient;
    private NetworkStream? _tcpStream;
    private WasapiCapture? _capture;
    private WasapiOut? _passthroughOut;
    private BufferedWaveProvider? _passthroughBuffer;
    private readonly object _streamLock = new();

    private volatile bool _serverReady;
    private volatile bool _pttHeld;
    private volatile bool _androidConnected;
    private long _androidRxBytes;
    private int _androidRxRms;
    private int _androidRxPeak;
    private int _activeRecCount;
    private bool _submixActive;
    private string _activeSources = "none";
    private double _pcRmsNorm;
    private string _statusMessage = "Idle";
    private int _disposed;

    public event Action<MicTelemetry>? TelemetryUpdated;
    public event Action<string>? LogReceived;

    public PcMicBridge(AdbClient adb, string micJarPath, string serial, MicSettings settings)
    {
        _adb = adb;
        _micJarPath = micJarPath;
        _serial = serial;
        _settings = settings;
    }

    public void SetPushToTalkHeld(bool held) => _pttHeld = held;

    public static IReadOnlyList<AudioDeviceOption> ListCaptureDevices()
    {
        var list = new List<AudioDeviceOption> { new(-1, "default", "System Default Microphone") };
        using var enumerator = new MMDeviceEnumerator();
        var devices = enumerator.EnumerateAudioEndPoints(DataFlow.Capture, DeviceState.Active);
        for (int i = 0; i < devices.Count; i++)
        {
            list.Add(new AudioDeviceOption(i, devices[i].ID, devices[i].FriendlyName));
        }
        return list;
    }

    public static IReadOnlyList<AudioDeviceOption> ListRenderDevices()
    {
        var list = new List<AudioDeviceOption> { new(-1, "disabled", "Disabled (Android AudioPolicy Direct)") };
        using var enumerator = new MMDeviceEnumerator();
        var devices = enumerator.EnumerateAudioEndPoints(DataFlow.Render, DeviceState.Active);
        for (int i = 0; i < devices.Count; i++)
        {
            list.Add(new AudioDeviceOption(i, devices[i].ID, devices[i].FriendlyName));
        }
        return list;
    }

    public async Task StartAsync(CancellationToken ct = default)
    {
        _cts = CancellationTokenSource.CreateLinkedTokenSource(ct);
        var token = _cts.Token;

        int rate = _settings.SampleRate is 48000 or 16000 ? _settings.SampleRate : 16000;
        uint id = (uint)RandomNumberGenerator.GetInt32(1, int.MaxValue);
        string socketName = $"wasd_mic_{id:x8}";

        _forwardedPort = GetFreeTcpPort();
        await _adb.PushAsync(_serial, _micJarPath, "/data/local/tmp/wasd-mic-server.jar", token);
        await _adb.ForwardAsync(_serial, _forwardedPort, socketName, token);

        string cmd = $"CLASSPATH=/data/local/tmp/wasd-mic-server.jar app_process / com.wasdplus.mic.MicServer {socketName} {rate}";
        _serverProcess = _adb.SpawnServer(_serial, cmd);

        var readyTcs = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        _ = Task.Run(() => ReadStdoutLoopAsync(_serverProcess.StandardOutput, readyTcs, token), CancellationToken.None);
        _ = Task.Run(() => ReadStderrLoopAsync(_serverProcess.StandardError, readyTcs, token), CancellationToken.None);

        using var timeoutCts = CancellationTokenSource.CreateLinkedTokenSource(token);
        timeoutCts.CancelAfter(6000);
        await using (timeoutCts.Token.Register(() => readyTcs.TrySetException(new TimeoutException("Timed out waiting for WASD_MIC_READY."))))
        {
            await readyTcs.Task;
        }

        _serverReady = true;
        _tcpClient = new TcpClient { NoDelay = true, SendBufferSize = 16384 };
        await _tcpClient.ConnectAsync(IPAddress.Loopback, _forwardedPort, token);
        _tcpStream = _tcpClient.GetStream();

        StartWasapiCapture(rate);
        StartOptionalPassthrough(rate);
        _statusMessage = "Streaming PC Mic → Android";
        EmitTelemetry();
    }

    private void StartWasapiCapture(int targetSampleRate)
    {
        using var enumerator = new MMDeviceEnumerator();
        MMDevice? mmDevice = null;
        if (_settings.InputDeviceIndex >= 0)
        {
            var all = enumerator.EnumerateAudioEndPoints(DataFlow.Capture, DeviceState.Active);
            if (_settings.InputDeviceIndex < all.Count)
                mmDevice = all[_settings.InputDeviceIndex];
        }
        mmDevice ??= enumerator.GetDefaultAudioEndpoint(DataFlow.Capture, Role.Communications);

        _capture = new WasapiCapture(mmDevice, false, 20);
        var srcFormat = _capture.WaveFormat;

        _capture.DataAvailable += (_, args) =>
        {
            if (args.BytesRecorded <= 0 || _disposed != 0) return;

            var pcm = ProcessCapturedAudio(args.Buffer, args.BytesRecorded, srcFormat, targetSampleRate, _settings, _pttHeld, out double rmsNorm);
            _pcRmsNorm = rmsNorm;

            lock (_streamLock)
            {
                try
                {
                    _tcpStream?.Write(pcm, 0, pcm.Length);
                    _passthroughBuffer?.AddSamples(pcm, 0, pcm.Length);
                }
                catch
                {
                    // Handled on telemetry / shutdown
                }
            }
        };

        _capture.StartRecording();
    }

    private void StartOptionalPassthrough(int rate)
    {
        if (_settings.PassthroughOutputDeviceNumber < 0) return;
        try
        {
            using var enumerator = new MMDeviceEnumerator();
            var outputs = enumerator.EnumerateAudioEndPoints(DataFlow.Render, DeviceState.Active);
            if (_settings.PassthroughOutputDeviceNumber >= outputs.Count) return;

            _passthroughBuffer = new BufferedWaveProvider(new WaveFormat(rate, 16, 1))
            {
                DiscardOnBufferOverflow = true,
                BufferDuration = TimeSpan.FromMilliseconds(120)
            };
            _passthroughOut = new WasapiOut(outputs[_settings.PassthroughOutputDeviceNumber], AudioClientShareMode.Shared, true, 25);
            _passthroughOut.Init(_passthroughBuffer);
            _passthroughOut.Play();
        }
        catch (Exception ex)
        {
            LogReceived?.Invoke($"WASAPI passthrough warning: {ex.Message}");
        }
    }

    public static byte[] ProcessCapturedAudio(
        byte[] rawBytes,
        int bytesRecorded,
        WaveFormat sourceFormat,
        int targetRate,
        MicSettings settings,
        bool pttHeld,
        out double rmsNorm)
    {
        var rawProvider = new RawSourceWaveStream(rawBytes, 0, bytesRecorded, sourceFormat);
        ISampleProvider samples = rawProvider.ToSampleProvider();

        if (sourceFormat.Channels > 1)
            samples = new StereoToMonoSampleProvider(samples) { LeftVolume = 0.5f, RightVolume = 0.5f };

        if (sourceFormat.SampleRate != targetRate)
            samples = new WdlResamplingSampleProvider(samples, targetRate);

        int maxOutSamples = (int)Math.Ceiling((double)bytesRecorded / Math.Max(1, sourceFormat.BlockAlign) * targetRate / Math.Max(1, sourceFormat.SampleRate)) + 16;
        var floatBuf = new float[Math.Max(64, maxOutSamples)];
        int read = samples.Read(floatBuf, 0, floatBuf.Length);

        bool muted = !settings.Enabled || settings.Muted || (settings.PushToTalk && !pttHeld);
        double gateAmplitude = Math.Pow(10.0, settings.NoiseGateDb / 20.0);

        double sumSq = 0;
        for (int i = 0; i < read; i++)
        {
            double val = floatBuf[i] * settings.Gain;
            sumSq += val * val;
        }
        double rms = read > 0 ? Math.Sqrt(sumSq / read) : 0;
        rmsNorm = muted ? 0 : Math.Clamp(rms * 2.5, 0.0, 1.0);

        bool gateOpen = !muted && rms >= gateAmplitude;
        var pcm16 = new byte[read * 2];
        for (int i = 0; i < read; i++)
        {
            short s = gateOpen
                ? (short)Math.Clamp((int)Math.Round(floatBuf[i] * settings.Gain * 32767.0), short.MinValue, short.MaxValue)
                : (short)0;
            pcm16[i * 2] = (byte)(s & 0xff);
            pcm16[i * 2 + 1] = (byte)((s >> 8) & 0xff);
        }

        return pcm16;
    }

    public static MicTelemetry? TryParseStatsLine(string line, double pcRmsNorm, bool serverReady, string status)
    {
        if (!line.StartsWith("WASD_MIC_STATS ", StringComparison.Ordinal))
            return null;

        bool connected = false;
        long rxBytes = 0;
        int rxRms = 0;
        int rxPeak = 0;
        int activeRec = 0;
        bool submix = false;
        string sources = "none";

        var tokens = line.Split(' ', StringSplitOptions.RemoveEmptyEntries);
        for (int i = 1; i < tokens.Length; i++)
        {
            int eq = tokens[i].IndexOf('=');
            if (eq <= 0) continue;
            string key = tokens[i][..eq];
            string val = tokens[i][(eq + 1)..];
            switch (key)
            {
                case "connected": connected = val == "1"; break;
                case "rxBytes": long.TryParse(val, NumberStyles.Integer, CultureInfo.InvariantCulture, out rxBytes); break;
                case "rxRms": int.TryParse(val, NumberStyles.Integer, CultureInfo.InvariantCulture, out rxRms); break;
                case "rxPeak": int.TryParse(val, NumberStyles.Integer, CultureInfo.InvariantCulture, out rxPeak); break;
                case "activeRec": int.TryParse(val, NumberStyles.Integer, CultureInfo.InvariantCulture, out activeRec); break;
                case "submixActive": submix = val == "1"; break;
                case "sources": sources = val; break;
            }
        }

        return new MicTelemetry(
            serverReady,
            connected,
            pcRmsNorm,
            rxBytes,
            rxRms,
            rxPeak,
            activeRec,
            submix,
            sources,
            status);
    }

    public static async Task<string> RunAndroidSelfTestAsync(AdbClient adb, string micJarPath, string serial, int sampleRate = 16000, CancellationToken ct = default)
    {
        await adb.PushAsync(serial, micJarPath, "/data/local/tmp/wasd-mic-server.jar", ct);
        var (code, stdout, stderr) = await adb.RunAsync(
            ["-s", serial, "shell", $"CLASSPATH=/data/local/tmp/wasd-mic-server.jar app_process / com.wasdplus.mic.MicServer --selftest {sampleRate}"],
            ct,
            15000);
        if (code != 0)
            return $"Self-test failed ({code}): {stderr}";
        return string.IsNullOrWhiteSpace(stdout) ? stderr : stdout.Trim();
    }

    private async Task ReadStdoutLoopAsync(StreamReader reader, TaskCompletionSource readyTcs, CancellationToken ct)
    {
        try
        {
            while (!ct.IsCancellationRequested)
            {
                var line = await reader.ReadLineAsync(ct);
                if (line is null) break;

                if (line.StartsWith("WASD_MIC_READY", StringComparison.Ordinal))
                {
                    readyTcs.TrySetResult();
                    LogReceived?.Invoke(line);
                    continue;
                }

                var parsed = TryParseStatsLine(line, _pcRmsNorm, _serverReady, _statusMessage);
                if (parsed != null)
                {
                    _androidConnected = parsed.AndroidSocketConnected;
                    _androidRxBytes = parsed.AndroidRxBytes;
                    _androidRxRms = parsed.AndroidRxRms;
                    _androidRxPeak = parsed.AndroidRxPeak;
                    _activeRecCount = parsed.ActiveAndroidRecordings;
                    _submixActive = parsed.SubmixActiveOnAndroid;
                    _activeSources = parsed.ActiveSourcesRaw;
                    TelemetryUpdated?.Invoke(parsed);
                }
                else
                {
                    LogReceived?.Invoke(line);
                }
            }
        }
        catch (Exception ex) when (!ct.IsCancellationRequested)
        {
            readyTcs.TrySetException(ex);
        }
    }

    private async Task ReadStderrLoopAsync(StreamReader reader, TaskCompletionSource readyTcs, CancellationToken ct)
    {
        try
        {
            while (!ct.IsCancellationRequested)
            {
                var line = await reader.ReadLineAsync(ct);
                if (line is null) break;
                LogReceived?.Invoke($"[MicServer] {line}");
                if (line.StartsWith("WASD_MIC_ERROR", StringComparison.Ordinal))
                    readyTcs.TrySetException(new InvalidOperationException(line));
            }
        }
        catch { }
    }

    private void EmitTelemetry()
    {
        TelemetryUpdated?.Invoke(new MicTelemetry(
            _serverReady,
            _androidConnected,
            _pcRmsNorm,
            _androidRxBytes,
            _androidRxRms,
            _androidRxPeak,
            _activeRecCount,
            _submixActive,
            _activeSources,
            _statusMessage));
    }

    private static int GetFreeTcpPort()
    {
        using var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        return ((IPEndPoint)listener.LocalEndpoint).Port;
    }

    public async ValueTask DisposeAsync()
    {
        if (Interlocked.Exchange(ref _disposed, 1) != 0) return;

        try { _capture?.StopRecording(); } catch { }
        _capture?.Dispose();
        try { _passthroughOut?.Stop(); } catch { }
        _passthroughOut?.Dispose();

        lock (_streamLock)
        {
            _tcpStream?.Dispose();
            _tcpClient?.Dispose();
        }

        try { _cts?.Cancel(); } catch { }
        try
        {
            if (_serverProcess is { HasExited: false })
                _serverProcess.Kill(entireProcessTree: true);
        }
        catch { }

        if (_forwardedPort > 0)
            await _adb.RemoveForwardAsync(_serial, _forwardedPort);

        _cts?.Dispose();
        TelemetryUpdated?.Invoke(new MicTelemetry(false, false, 0, 0, 0, 0, 0, false, "none", "Stopped"));
    }
}
