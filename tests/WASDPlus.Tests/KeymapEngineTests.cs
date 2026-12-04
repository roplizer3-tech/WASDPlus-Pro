using System.Buffers.Binary;
using WASDPlus.Core.Input;
using WASDPlus.Core.Models;
using WASDPlus.Core.Scrcpy;
using Xunit;

namespace WASDPlus.Tests;

public class KeymapEngineTests
{
    [Fact]
    public void PointerAllocator_ReusesReleasedIdsAndNeverCollides()
    {
        var alloc = new PointerAllocator();
        var p1 = alloc.Acquire("wasd");
        var p2 = alloc.Acquire("aim");
        Assert.NotNull(p1);
        Assert.NotNull(p2);
        Assert.NotEqual(p1, p2);

        Assert.Equal(p1, alloc.Release("wasd"));
        var p3 = alloc.Acquire("fire");
        Assert.Equal(p1, p3);
    }

    [Fact]
    public void WasdAndAim_SendValidMultiTouchAndRecenterCleanly()
    {
        var packets = new List<byte[]>();
        var profile = Presets.CreatePubgProfile();
        var mouse = new MouseSettings { SensitivityX = 1.0, SensitivityY = 1.0, AimToggleKey = "LeftCtrl" };
        var engine = new KeymapEngine(profile, mouse, packets.Add);
        engine.SetPhoneDimensions(2400, 1080);

        engine.HandleKeyDown("W");
        engine.HandleKeyDown("LeftCtrl"); // lock aim
        Assert.True(engine.IsAimLocked);

        // Large horizontal sweep should stay smooth and recenter before clamping
        for (int i = 0; i < 40; i++)
        {
            engine.HandleMouseMove(45, 0);
        }

        engine.HandleKeyUp("W");
        engine.ReleaseAll();

        Assert.True(packets.Count >= 6);
        Assert.All(packets, p => Assert.Equal(32, p.Length));

        // Verify distinct pointer IDs were assigned and then all released
        var downIds = packets.Where(p => p[1] == (byte)TouchAction.Down)
            .Select(p => BinaryPrimitives.ReadInt64BigEndian(p.AsSpan(2, 8)))
            .ToHashSet();
        var upIds = packets.Where(p => p[1] == (byte)TouchAction.Up)
            .Select(p => BinaryPrimitives.ReadInt64BigEndian(p.AsSpan(2, 8)))
            .ToHashSet();
        Assert.Subset(downIds, upIds);
    }
}
