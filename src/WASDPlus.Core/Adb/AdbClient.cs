using System.Diagnostics;
using System.IO;
using System.Text.RegularExpressions;
using WASDPlus.Core.Models;

namespace WASDPlus.Core.Adb;

public sealed partial class AdbClient
{
    public string AdbPath { get; }

    public AdbClient(string? customAdbPath = null)
    {
        AdbPath = ResolveAdbPath(customAdbPath);
    }

    public static string ResolveAdbPath(string? customPath = null)
    {
        if (!string.IsNullOrWhiteSpace(customPath) && File.Exists(customPath))
            return customPath;

        var baseDir = AppContext.BaseDirectory;
        var candidates = new[]
        {
            Path.Combine(baseDir, "tools", "adb.exe"),
            Path.Combine(baseDir, "adb.exe"),
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Android", "Sdk", "platform-tools", "adb.exe"),
            Path.Combine(Environment.GetEnvironmentVariable("ANDROID_HOME") ?? "", "platform-tools", "adb.exe"),
            Path.Combine(Environment.GetEnvironmentVariable("ANDROID_SDK_ROOT") ?? "", "platform-tools", "adb.exe"),
        };

        foreach (var c in candidates)
        {
            if (!string.IsNullOrWhiteSpace(c) && File.Exists(c))
                return c;
        }

        return "adb.exe";
    }

    public async Task<(int ExitCode, string StdOut, string StdErr)> RunAsync(
        string[] args,
        CancellationToken ct = default,
        int timeoutMs = 15000)
    {
        var psi = new ProcessStartInfo
        {
            FileName = AdbPath,
            UseShellExecute = false,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            CreateNoWindow = true,
        };
        foreach (var a in args) psi.ArgumentList.Add(a);

        using var proc = Process.Start(psi) ?? throw new InvalidOperationException($"Failed to start {AdbPath}");
        using var cts = CancellationTokenSource.CreateLinkedTokenSource(ct);
        cts.CancelAfter(timeoutMs);

        var outTask = proc.StandardOutput.ReadToEndAsync(cts.Token);
        var errTask = proc.StandardError.ReadToEndAsync(cts.Token);
        await proc.WaitForExitAsync(cts.Token);

        return (proc.ExitCode, await outTask, await errTask);
    }

    public Process SpawnServer(string serial, string shellCommand)
    {
        var psi = new ProcessStartInfo
        {
            FileName = AdbPath,
            UseShellExecute = false,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            CreateNoWindow = true,
        };
        psi.ArgumentList.Add("-s");
        psi.ArgumentList.Add(serial);
        psi.ArgumentList.Add("shell");
        psi.ArgumentList.Add(shellCommand);
        return Process.Start(psi) ?? throw new InvalidOperationException("Failed to spawn adb shell process");
    }

    public async Task PushAsync(string serial, string localPath, string remotePath, CancellationToken ct = default)
    {
        if (!File.Exists(localPath))
            throw new FileNotFoundException($"Missing asset for ADB push: {localPath}", localPath);

        var (code, _, err) = await RunAsync(["-s", serial, "push", localPath, remotePath], ct, 20000);
        if (code != 0)
            throw new InvalidOperationException($"adb push failed ({code}): {err}");
    }

    public async Task ForwardAsync(string serial, int localPort, string remoteAbstractSocket, CancellationToken ct = default)
    {
        var (code, _, err) = await RunAsync(
            ["-s", serial, "forward", $"tcp:{localPort}", $"localabstract:{remoteAbstractSocket}"],
            ct,
            10000);
        if (code != 0)
            throw new InvalidOperationException($"adb forward failed ({code}): {err}");
    }

    public async Task RemoveForwardAsync(string serial, int localPort)
    {
        try
        {
            await RunAsync(["-s", serial, "forward", "--remove", $"tcp:{localPort}"], CancellationToken.None, 4000);
        }
        catch
        {
            // Ignore cleanup failure
        }
    }

    public async Task<IReadOnlyList<DeviceInfo>> ListDevicesAsync(CancellationToken ct = default)
    {
        var (code, stdout, _) = await RunAsync(["devices", "-l"], ct, 8000);
        if (code != 0) return Array.Empty<DeviceInfo>();

        var result = new List<DeviceInfo>();
        var lines = stdout.Split(['\r', '\n'], StringSplitOptions.RemoveEmptyEntries);
        foreach (var raw in lines)
        {
            var line = raw.Trim();
            if (line.StartsWith("List of devices", StringComparison.OrdinalIgnoreCase) || string.IsNullOrEmpty(line))
                continue;

            var parts = line.Split(' ', StringSplitOptions.RemoveEmptyEntries);
            if (parts.Length < 2 || parts[1] != "device")
                continue;

            var serial = parts[0];
            var modelMatch = ModelRegex().Match(line);
            var model = modelMatch.Success ? modelMatch.Groups[1].Value.Replace('_', ' ') : serial;
            var conn = serial.Contains(':') ? ConnectionKind.Wifi : ConnectionKind.Usb;

            var androidVer = await GetPropAsync(serial, "ro.build.version.release", ct);
            var (w, h) = await GetDisplaySizeAsync(serial, ct);
            var battery = await GetBatteryAsync(serial, ct);

            result.Add(new DeviceInfo(
                Serial: serial,
                Model: string.IsNullOrWhiteSpace(model) ? serial : model,
                AndroidVersion: string.IsNullOrWhiteSpace(androidVer) ? "?" : androidVer,
                Connection: conn,
                BatteryLevel: battery,
                Width: w,
                Height: h));
        }

        return result;
    }

    public async Task<string> EnableWifiAdbAsync(string usbSerial, CancellationToken ct = default)
    {
        var ipRes = await RunAsync(["-s", usbSerial, "shell", "ip route | awk '{for(i=1;i<=NF;i++) if($i==\"src\") print $(i+1)}' | head -n 1"], ct, 6000);
        var ip = ipRes.StdOut.Trim().Split(['\r', '\n', ' '], StringSplitOptions.RemoveEmptyEntries).FirstOrDefault();
        if (string.IsNullOrWhiteSpace(ip))
        {
            var addrRes = await RunAsync(["-s", usbSerial, "shell", "ip addr show wlan0"], ct, 6000);
            var m = InetRegex().Match(addrRes.StdOut);
            if (m.Success) ip = m.Groups[1].Value;
        }

        if (string.IsNullOrWhiteSpace(ip))
            throw new InvalidOperationException("Could not detect Wi-Fi IP address on phone (ensure Wi-Fi is connected).");

        var tcpRes = await RunAsync(["-s", usbSerial, "tcpip", "5555"], ct, 8000);
        if (tcpRes.ExitCode != 0)
            throw new InvalidOperationException($"adb tcpip 5555 failed: {tcpRes.StdErr}");

        await Task.Delay(1200, ct);
        var connRes = await RunAsync(["connect", $"{ip}:5555"], ct, 10000);
        if (connRes.ExitCode != 0 && !connRes.StdOut.Contains("connected", StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException($"adb connect failed: {connRes.StdOut} {connRes.StdErr}");

        return $"{ip}:5555";
    }

    private async Task<string> GetPropAsync(string serial, string prop, CancellationToken ct)
    {
        try
        {
            var (code, stdout, _) = await RunAsync(["-s", serial, "shell", "getprop", prop], ct, 4000);
            return code == 0 ? stdout.Trim() : "";
        }
        catch { return ""; }
    }

    private async Task<(int Width, int Height)> GetDisplaySizeAsync(string serial, CancellationToken ct)
    {
        try
        {
            var (code, stdout, _) = await RunAsync(["-s", serial, "shell", "wm size"], ct, 4000);
            if (code == 0)
            {
                var matches = WmSizeRegex().Matches(stdout);
                if (matches.Count > 0)
                {
                    var last = matches[^1];
                    return (int.Parse(last.Groups[1].Value), int.Parse(last.Groups[2].Value));
                }
            }
        }
        catch { }
        return (1080, 2400);
    }

    private async Task<int> GetBatteryAsync(string serial, CancellationToken ct)
    {
        try
        {
            var (code, stdout, _) = await RunAsync(["-s", serial, "shell", "dumpsys battery | grep level"], ct, 4000);
            if (code == 0)
            {
                var m = BatteryRegex().Match(stdout);
                if (m.Success) return int.Parse(m.Groups[1].Value);
            }
        }
        catch { }
        return -1;
    }

    [GeneratedRegex(@"model:([^\s]+)")]
    private static partial Regex ModelRegex();

    [GeneratedRegex(@"(\d+)x(\d+)")]
    private static partial Regex WmSizeRegex();

    [GeneratedRegex(@"level:\s*(\d+)")]
    private static partial Regex BatteryRegex();

    [GeneratedRegex(@"inet\s+(\d+\.\d+\.\d+\.\d+)")]
    private static partial Regex InetRegex();
}
