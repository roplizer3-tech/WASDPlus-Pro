using System.Buffers.Binary;
using WASDPlus.Core.Scrcpy;
using Xunit;

namespace WASDPlus.Tests;

public class ScrcpyProtocolTests
{
    [Fact]
    public void ParseSessionHeader_DecodesDimensionsWithZeroPayload()
    {
        var header = new byte[12];
        BinaryPrimitives.WriteUInt32BigEndian(header.AsSpan(0, 4), 0x8000_0001u);
        BinaryPrimitives.WriteUInt32BigEndian(header.AsSpan(4, 4), 2400);
        BinaryPrimitives.WriteUInt32BigEndian(header.AsSpan(8, 4), 1080);

        var parsed = ScrcpyProtocol.ParseFrameHeader(header);

        Assert.Equal(ScrcpyFrameKind.Session, parsed.Kind);
        Assert.True(parsed.IsClientResize);
        Assert.Equal(2400, parsed.Width);
        Assert.Equal(1080, parsed.Height);
        Assert.Equal(0, parsed.PacketSize);
    }

    [Fact]
    public void ParseMediaHeader_DecodesKeyFrameConfigAndSize()
    {
        var header = new byte[12];
        ulong ptsAndFlags = ScrcpyProtocol.PacketFlagKeyFrame | 123456UL;
        BinaryPrimitives.WriteUInt64BigEndian(header.AsSpan(0, 8), ptsAndFlags);
        BinaryPrimitives.WriteUInt32BigEndian(header.AsSpan(8, 4), 4096);

        var parsed = ScrcpyProtocol.ParseFrameHeader(header);

        Assert.Equal(ScrcpyFrameKind.Media, parsed.Kind);
        Assert.False(parsed.IsConfig);
        Assert.True(parsed.IsKeyFrame);
        Assert.Equal(123456UL, parsed.Pts);
        Assert.Equal(4096, parsed.PacketSize);
    }

    [Fact]
    public void EncodeInjectTouchEvent_Produces32BytesBigEndian()
    {
        var pkt = ScrcpyProtocol.EncodeInjectTouchEvent(
            TouchAction.Down,
            pointerId: 3,
            x: 1200,
            y: 540,
            screenWidth: 2400,
            screenHeight: 1080,
            pressure: 1.0f);

        Assert.Equal(32, pkt.Length);
        Assert.Equal(ScrcpyProtocol.MsgInjectTouchEvent, pkt[0]);
        Assert.Equal((byte)TouchAction.Down, pkt[1]);
        Assert.Equal(3L, BinaryPrimitives.ReadInt64BigEndian(pkt.AsSpan(2, 8)));
        Assert.Equal(1200, BinaryPrimitives.ReadInt32BigEndian(pkt.AsSpan(10, 4)));
        Assert.Equal(540, BinaryPrimitives.ReadInt32BigEndian(pkt.AsSpan(14, 4)));
        Assert.Equal(2400, BinaryPrimitives.ReadUInt16BigEndian(pkt.AsSpan(18, 2)));
        Assert.Equal(1080, BinaryPrimitives.ReadUInt16BigEndian(pkt.AsSpan(20, 2)));
        Assert.Equal(0xffff, BinaryPrimitives.ReadUInt16BigEndian(pkt.AsSpan(22, 2)));
    }
}
