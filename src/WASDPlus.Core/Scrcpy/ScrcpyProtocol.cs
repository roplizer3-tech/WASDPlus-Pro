using System.Buffers.Binary;

namespace WASDPlus.Core.Scrcpy;

public enum ScrcpyFrameKind
{
    Session,
    Media
}

public readonly record struct ParsedScrcpyHeader(
    ScrcpyFrameKind Kind,
    int Width,
    int Height,
    bool IsClientResize,
    bool IsConfig,
    bool IsKeyFrame,
    ulong Pts,
    int PacketSize);

public enum TouchAction : byte
{
    Down = 0,
    Up = 1,
    Move = 2
}

public enum KeyAction : byte
{
    Down = 0,
    Up = 1
}

public static class ScrcpyProtocol
{
    public const string ServerVersion = "5.0.1";

    public const uint CodecH264 = 0x68323634;
    public const uint CodecH265 = 0x68323635;
    public const uint CodecOpus = 0x6f707573;
    public const uint CodecRaw = 0x00726177;

    public const ulong PacketFlagConfig = 1UL << 62;
    public const ulong PacketFlagKeyFrame = 1UL << 61;
    public const ulong PtsMask = (1UL << 61) - 1UL;

    public const byte MsgInjectKeycode = 0;
    public const byte MsgInjectTouchEvent = 2;
    public const byte MsgInjectScrollEvent = 3;
    public const byte MsgBackOrScreenOn = 4;
    public const byte MsgSetDisplayPower = 10;
    public const byte MsgRotateDevice = 11;
    public const byte MsgResetVideo = 17;

    public static ParsedScrcpyHeader ParseFrameHeader(ReadOnlySpan<byte> header12)
    {
        if (header12.Length < 12)
            throw new ArgumentException($"Expected 12-byte scrcpy header, got {header12.Length}.", nameof(header12));

        uint firstWord = BinaryPrimitives.ReadUInt32BigEndian(header12[..4]);
        if ((firstWord & 0x8000_0000u) != 0)
        {
            int width = (int)BinaryPrimitives.ReadUInt32BigEndian(header12.Slice(4, 4));
            int height = (int)BinaryPrimitives.ReadUInt32BigEndian(header12.Slice(8, 4));
            return new ParsedScrcpyHeader(
                Kind: ScrcpyFrameKind.Session,
                Width: width,
                Height: height,
                IsClientResize: (firstWord & 1u) != 0,
                IsConfig: false,
                IsKeyFrame: false,
                Pts: 0,
                PacketSize: 0);
        }

        ulong ptsAndFlags = BinaryPrimitives.ReadUInt64BigEndian(header12[..8]);
        bool isConfig = (ptsAndFlags & PacketFlagConfig) != 0;
        bool isKeyFrame = (ptsAndFlags & PacketFlagKeyFrame) != 0;
        ulong pts = isConfig ? 0UL : (ptsAndFlags & PtsMask);
        int packetSize = (int)BinaryPrimitives.ReadUInt32BigEndian(header12.Slice(8, 4));

        return new ParsedScrcpyHeader(
            Kind: ScrcpyFrameKind.Media,
            Width: 0,
            Height: 0,
            IsClientResize: false,
            IsConfig: isConfig,
            IsKeyFrame: isKeyFrame,
            Pts: pts,
            PacketSize: packetSize);
    }

    public static byte[] EncodeInjectTouchEvent(
        TouchAction action,
        long pointerId,
        int x,
        int y,
        int screenWidth,
        int screenHeight,
        float pressure = 1.0f,
        int actionButton = 0,
        int buttons = 0)
    {
        var buf = new byte[32];
        ushort u16Pressure = (ushort)Math.Clamp((int)Math.Round(pressure * 0xffff), 0, 0xffff);
        int clampedX = Math.Clamp(x, 0, Math.Max(0, screenWidth - 1));
        int clampedY = Math.Clamp(y, 0, Math.Max(0, screenHeight - 1));

        buf[0] = MsgInjectTouchEvent;
        buf[1] = (byte)action;
        BinaryPrimitives.WriteInt64BigEndian(buf.AsSpan(2, 8), pointerId);
        BinaryPrimitives.WriteInt32BigEndian(buf.AsSpan(10, 4), clampedX);
        BinaryPrimitives.WriteInt32BigEndian(buf.AsSpan(14, 4), clampedY);
        BinaryPrimitives.WriteUInt16BigEndian(buf.AsSpan(18, 2), (ushort)Math.Max(1, screenWidth));
        BinaryPrimitives.WriteUInt16BigEndian(buf.AsSpan(20, 2), (ushort)Math.Max(1, screenHeight));
        BinaryPrimitives.WriteUInt16BigEndian(buf.AsSpan(22, 2), u16Pressure);
        BinaryPrimitives.WriteInt32BigEndian(buf.AsSpan(24, 4), actionButton);
        BinaryPrimitives.WriteInt32BigEndian(buf.AsSpan(28, 4), buttons);
        return buf;
    }

    public static byte[] EncodeInjectKeycode(KeyAction action, int androidKeycode, int repeat = 0, int metaState = 0)
    {
        var buf = new byte[14];
        buf[0] = MsgInjectKeycode;
        buf[1] = (byte)action;
        BinaryPrimitives.WriteInt32BigEndian(buf.AsSpan(2, 4), androidKeycode);
        BinaryPrimitives.WriteInt32BigEndian(buf.AsSpan(6, 4), repeat);
        BinaryPrimitives.WriteInt32BigEndian(buf.AsSpan(10, 4), metaState);
        return buf;
    }

    public static byte[] EncodeInjectScrollEvent(
        int x,
        int y,
        int screenWidth,
        int screenHeight,
        float hScroll,
        float vScroll,
        int buttons = 0)
    {
        var buf = new byte[21];
        short hFixed = (short)Math.Clamp((int)Math.Round(hScroll / 16f * 0x7fff), -0x7fff, 0x7fff);
        short vFixed = (short)Math.Clamp((int)Math.Round(vScroll / 16f * 0x7fff), -0x7fff, 0x7fff);

        buf[0] = MsgInjectScrollEvent;
        BinaryPrimitives.WriteInt32BigEndian(buf.AsSpan(1, 4), x);
        BinaryPrimitives.WriteInt32BigEndian(buf.AsSpan(5, 4), y);
        BinaryPrimitives.WriteUInt16BigEndian(buf.AsSpan(9, 2), (ushort)Math.Max(1, screenWidth));
        BinaryPrimitives.WriteUInt16BigEndian(buf.AsSpan(11, 2), (ushort)Math.Max(1, screenHeight));
        BinaryPrimitives.WriteInt16BigEndian(buf.AsSpan(13, 2), hFixed);
        BinaryPrimitives.WriteInt16BigEndian(buf.AsSpan(15, 2), vFixed);
        BinaryPrimitives.WriteInt32BigEndian(buf.AsSpan(17, 4), buttons);
        return buf;
    }

    public static byte[] EncodeBackOrScreenOn(KeyAction action) => [MsgBackOrScreenOn, (byte)action];
    public static byte[] EncodeSetDisplayPower(bool on) => [MsgSetDisplayPower, (byte)(on ? 1 : 0)];
    public static byte[] EncodeRotateDevice() => [MsgRotateDevice];
    public static byte[] EncodeResetVideo() => [MsgResetVideo];
}
