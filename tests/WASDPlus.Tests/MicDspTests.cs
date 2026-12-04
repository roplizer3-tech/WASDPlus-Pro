using NAudio.Wave;
using WASDPlus.Core.Audio;
using WASDPlus.Core.Models;
using Xunit;

namespace WASDPlus.Tests;

public class MicDspTests
{
    [Fact]
    public void TryParseStatsLine_ParsesLiveTelemetryAccurately()
    {
        const string line = "WASD_MIC_STATS connected=1 rxBytes=32640 rxRms=11327 rxPeak=16000 activeRec=1 submixActive=1 sources=7@25";
        var telemetry = PcMicBridge.TryParseStatsLine(line, 0.72, true, "Streaming");

        Assert.NotNull(telemetry);
        Assert.True(telemetry!.AndroidSocketConnected);
        Assert.Equal(32640L, telemetry.AndroidRxBytes);
        Assert.Equal(11327, telemetry.AndroidRxRms);
        Assert.Equal(16000, telemetry.AndroidRxPeak);
        Assert.Equal(1, telemetry.ActiveAndroidRecordings);
        Assert.True(telemetry.SubmixActiveOnAndroid);
        Assert.Equal("7@25", telemetry.ActiveSourcesRaw);
    }

    [Fact]
    public void ProcessCapturedAudio_RespectsNoiseGateAndMute()
    {
        var fmt = WaveFormat.CreateIeeeFloatWaveFormat(48000, 1);
        int samples = 960;
        var raw = new byte[samples * 4];
        for (int i = 0; i < samples; i++)
        {
            float s = MathF.Sin(2f * MathF.PI * 440f * i / 48000f) * 0.4f;
            Buffer.BlockCopy(BitConverter.GetBytes(s), 0, raw, i * 4, 4);
        }

        var activeSettings = new MicSettings { Enabled = true, Muted = false, Gain = 1.0f, NoiseGateDb = -48f };
        var loudOut = PcMicBridge.ProcessCapturedAudio(raw, raw.Length, fmt, 16000, activeSettings, false, out double rms);
        Assert.True(rms > 0.1);
        Assert.Contains(loudOut, b => b != 0);

        var mutedSettings = new MicSettings { Enabled = true, Muted = true, Gain = 1.0f, NoiseGateDb = -48f };
        var mutedOut = PcMicBridge.ProcessCapturedAudio(raw, raw.Length, fmt, 16000, mutedSettings, false, out double mutedRms);
        Assert.Equal(0.0, mutedRms);
        Assert.All(mutedOut, b => Assert.Equal((byte)0, b));
    }
}
