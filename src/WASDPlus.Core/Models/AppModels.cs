using System.Text.Json.Serialization;

namespace WASDPlus.Core.Models;

public enum ConnectionKind
{
    Usb,
    Wifi
}

public sealed record DeviceInfo(
    string Serial,
    string Model,
    string AndroidVersion,
    ConnectionKind Connection,
    int BatteryLevel,
    int Width,
    int Height);

public enum OrientationLockMode
{
    Auto,
    Landscape,
    Portrait
}

public enum ViewportFitMode
{
    Fit,
    Fill
}

public sealed class StreamSettings
{
    public int MaxSize { get; set; } = 1280;
    public int MaxFps { get; set; } = 60;
    public int VideoBitRateMbps { get; set; } = 12;
    public int IFrameIntervalSeconds { get; set; } = 2;
    public string VideoCodec { get; set; } = "h264";
    public OrientationLockMode OrientationLock { get; set; } = OrientationLockMode.Auto;
    public ViewportFitMode ViewportFit { get; set; } = ViewportFitMode.Fit;
    public bool TurnScreenOff { get; set; } = false;
    public bool StayAwake { get; set; } = true;
    public bool ShowTouches { get; set; } = false;
}

public sealed class MouseSettings
{
    public double SensitivityX { get; set; } = 1.0;
    public double SensitivityY { get; set; } = 1.0;
    public double AdsMultiplier { get; set; } = 0.65;
    public string AimToggleKey { get; set; } = "MouseRight";
    public string FreeLookKey { get; set; } = "LeftAlt";
    public string ToggleOverlayKey { get; set; } = "F8";
    public string FullscreenKey { get; set; } = "F11";
    public bool InvertY { get; set; } = false;
}

public sealed class AudioSettings
{
    public bool GameAudioEnabled { get; set; } = true;
    public float GameVolume { get; set; } = 1.0f;
    public string AudioSource { get; set; } = "output";
}

public sealed class MicSettings
{
    public bool Enabled { get; set; } = true;
    public int InputDeviceIndex { get; set; } = -1; // -1 = system default WASAPI capture
    public int SampleRate { get; set; } = 16000; // 16000 matches Android VOICE_COMMUNICATION fast path
    public float Gain { get; set; } = 1.6f;
    public float NoiseGateDb { get; set; } = -48.0f;
    public bool PushToTalk { get; set; } = false;
    public string PushToTalkKey { get; set; } = "V";
    public bool Muted { get; set; } = false;
    public int PassthroughOutputDeviceNumber { get; set; } = -1; // Optional WASAPI hardware/BT fallback
}

[JsonConverter(typeof(JsonStringEnumConverter))]
public enum KeyNodeType
{
    Wasd,
    Aim,
    Fire,
    Scope,
    FreeLook,
    Tap,
    Swipe,
    Macro
}

public sealed class MacroStep
{
    public double X { get; set; }
    public double Y { get; set; }
    public int DelayMs { get; set; } = 50;
    public int HoldMs { get; set; } = 45;
}

public sealed class KeyNode
{
    public string Id { get; set; } = Guid.NewGuid().ToString("N")[..8];
    public string Label { get; set; } = "";
    public KeyNodeType Type { get; set; } = KeyNodeType.Tap;
    public string TriggerKey { get; set; } = "Space";
    public string? SecondaryKey { get; set; }
    public double X { get; set; } = 0.5;
    public double Y { get; set; } = 0.5;
    public double? EndX { get; set; }
    public double? EndY { get; set; }
    public double Radius { get; set; } = 0.08;
    public string Scene { get; set; } = "Combat";
    public List<MacroStep> MacroSteps { get; set; } = new();
}

public sealed class KeymapProfile
{
    public string Id { get; set; } = "pubg";
    public string Name { get; set; } = "PUBG Mobile";
    public string ActiveScene { get; set; } = "Combat";
    public Dictionary<string, string> SceneHotkeys { get; set; } = new()
    {
        ["F1"] = "Combat",
        ["F2"] = "Vehicle",
        ["F3"] = "Loot"
    };
    public List<KeyNode> Nodes { get; set; } = new();
}

public sealed class AppPreferences
{
    public string Language { get; set; } = "ar";
    public string SelectedProfileId { get; set; } = "pubg";
    public bool ShowHudOverlay { get; set; } = true;
    public bool ShowCrosshair { get; set; } = true;
    public double OverlayOpacity { get; set; } = 0.78;
    public StreamSettings Stream { get; set; } = new();
    public MouseSettings Mouse { get; set; } = new();
    public AudioSettings Audio { get; set; } = new();
    public MicSettings Mic { get; set; } = new();
}

public sealed record MicTelemetry(
    bool ServerRunning,
    bool AndroidSocketConnected,
    double PcInputRmsNorm,
    long AndroidRxBytes,
    int AndroidRxRms,
    int AndroidRxPeak,
    int ActiveAndroidRecordings,
    bool SubmixActiveOnAndroid,
    string ActiveSourcesRaw,
    string StatusMessage);

public sealed record VideoTelemetry(
    double Fps,
    double DecodeLatencyMs,
    int VideoWidth,
    int VideoHeight,
    string DecoderMode,
    long TotalFrames);
