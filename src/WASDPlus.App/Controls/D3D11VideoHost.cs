using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using WASDPlus.Core.Video;

namespace WASDPlus.App.Controls;

public sealed class D3D11VideoHost : HwndHost
{
    private const int WS_CHILD = 0x40000000;
    private const int WS_VISIBLE = 0x10000000;
    private const int WS_CLIPSIBLINGS = 0x04000000;
    private const int WM_INPUT = 0x00FF;
    private const int WM_SIZE = 0x0005;
    private const int WM_LBUTTONDOWN = 0x0201;
    private const int WM_LBUTTONUP = 0x0202;
    private const int WM_RBUTTONDOWN = 0x0204;
    private const int WM_RBUTTONUP = 0x0205;
    private const int WM_MBUTTONDOWN = 0x0207;
    private const int WM_MBUTTONUP = 0x0208;
    private const int WM_MOUSEMOVE = 0x0200;
    private const int WM_MOUSEWHEEL = 0x020A;

    private const uint RID_INPUT = 0x10000003;
    private const int RIM_TYPEMOUSE = 0;
    private const ushort MOUSE_MOVE_ABSOLUTE = 0x0001;
    private const uint RIDEV_INPUTSINK = 0x00000100;

    private readonly D3D11VideoRenderer _renderer;
    private nint _hwnd;
    private bool _cursorLocked;
    private bool _pointerTouchActive;

    public nint ChildHwnd => _hwnd;

    public event Action<int, int>? RawMouseDelta;
    public event Action<string, bool>? MouseButtonEvent;
    public event Action<int, int, bool>? DirectPointerDown;
    public event Action<int, int>? DirectPointerMove;
    public event Action<int, int>? DirectPointerUp;
    public event Action<int, int, float>? DirectScroll;
    public event Action? HostBoundsChanged;

    public D3D11VideoHost(D3D11VideoRenderer renderer)
    {
        _renderer = renderer;
    }

    public void SetCursorLock(bool locked)
    {
        _cursorLocked = locked;
        if (_hwnd == nint.Zero) return;

        if (locked)
        {
            if (GetWindowRect(_hwnd, out var rect))
            {
                ClipCursor(ref rect);
            }
            while (ShowCursor(false) >= 0) { }
        }
        else
        {
            ClipCursor(nint.Zero);
            while (ShowCursor(true) < 0) { }
        }
    }

    public void RefreshCursorClip()
    {
        if (_cursorLocked && _hwnd != nint.Zero && GetWindowRect(_hwnd, out var rect))
        {
            ClipCursor(ref rect);
        }
    }

    public Rect GetScreenBoundsDip()
    {
        if (_hwnd == nint.Zero || !GetWindowRect(_hwnd, out var rect))
            return Rect.Empty;

        var source = PresentationSource.FromVisual(this);
        double scaleX = source?.CompositionTarget?.TransformFromDevice.M11 ?? 1.0;
        double scaleY = source?.CompositionTarget?.TransformFromDevice.M22 ?? 1.0;
        return new Rect(
            rect.Left * scaleX,
            rect.Top * scaleY,
            (rect.Right - rect.Left) * scaleX,
            (rect.Bottom - rect.Top) * scaleY);
    }

    protected override HandleRef BuildWindowCore(HandleRef hwndParent)
    {
        int w = Math.Max(64, (int)Math.Ceiling(ActualWidth > 0 ? ActualWidth : 960));
        int h = Math.Max(64, (int)Math.Ceiling(ActualHeight > 0 ? ActualHeight : 540));

        _hwnd = CreateWindowExW(
            0,
            "Static",
            "",
            WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
            0, 0, w, h,
            hwndParent.Handle,
            nint.Zero,
            GetModuleHandleW(null),
            nint.Zero);

        _renderer.Initialize(_hwnd, w, h);

        var rid = new RAWINPUTDEVICE
        {
            usUsagePage = 0x01,
            usUsage = 0x02,
            dwFlags = 0,
            hwndTarget = _hwnd
        };
        RegisterRawInputDevices([rid], 1, Marshal.SizeOf<RAWINPUTDEVICE>());

        return new HandleRef(this, _hwnd);
    }

    protected override void DestroyWindowCore(HandleRef hwnd)
    {
        SetCursorLock(false);
        if (_hwnd != nint.Zero)
        {
            DestroyWindow(_hwnd);
            _hwnd = nint.Zero;
        }
    }

    protected override nint WndProc(nint hwnd, int msg, nint wParam, nint lParam, ref bool handled)
    {
        switch (msg)
        {
            case WM_SIZE:
            {
                int w = unchecked((short)((long)lParam & 0xFFFF));
                int h = unchecked((short)(((long)lParam >> 16) & 0xFFFF));
                if (w >= 32 && h >= 32)
                {
                    _renderer.Resize(w, h);
                    RefreshCursorClip();
                    HostBoundsChanged?.Invoke();
                }
                break;
            }
            case WM_INPUT when _cursorLocked:
            {
                ProcessRawInput(lParam);
                handled = true;
                return nint.Zero;
            }
            case WM_LBUTTONDOWN:
            {
                SetFocus(_hwnd);
                if (_cursorLocked)
                    MouseButtonEvent?.Invoke("MouseLeft", true);
                else
                {
                    _pointerTouchActive = true;
                    SetCapture(_hwnd);
                    var (x, y) = UnpackPoint(lParam);
                    DirectPointerDown?.Invoke(x, y, true);
                }
                handled = true;
                return nint.Zero;
            }
            case WM_LBUTTONUP:
            {
                if (_cursorLocked)
                    MouseButtonEvent?.Invoke("MouseLeft", false);
                else if (_pointerTouchActive)
                {
                    _pointerTouchActive = false;
                    ReleaseCapture();
                    var (x, y) = UnpackPoint(lParam);
                    DirectPointerUp?.Invoke(x, y);
                }
                handled = true;
                return nint.Zero;
            }
            case WM_MOUSEMOVE:
            {
                if (!_cursorLocked && _pointerTouchActive)
                {
                    var (x, y) = UnpackPoint(lParam);
                    DirectPointerMove?.Invoke(x, y);
                }
                break;
            }
            case WM_RBUTTONDOWN:
                SetFocus(_hwnd);
                MouseButtonEvent?.Invoke("MouseRight", true);
                handled = true;
                return nint.Zero;
            case WM_RBUTTONUP:
                MouseButtonEvent?.Invoke("MouseRight", false);
                handled = true;
                return nint.Zero;
            case WM_MBUTTONDOWN:
                MouseButtonEvent?.Invoke("MouseMiddle", true);
                handled = true;
                return nint.Zero;
            case WM_MBUTTONUP:
                MouseButtonEvent?.Invoke("MouseMiddle", false);
                handled = true;
                return nint.Zero;
            case WM_MOUSEWHEEL:
            {
                int delta = unchecked((short)(((long)wParam >> 16) & 0xFFFF));
                var (x, y) = UnpackPoint(lParam);
                DirectScroll?.Invoke(x, y, delta / 120f);
                handled = true;
                return nint.Zero;
            }
        }
        return base.WndProc(hwnd, msg, wParam, lParam, ref handled);
    }

    private unsafe void ProcessRawInput(nint lParam)
    {
        uint size = 0;
        uint headerSize = (uint)Marshal.SizeOf<RAWINPUTHEADER>();
        GetRawInputData(lParam, RID_INPUT, nint.Zero, ref size, headerSize);
        if (size == 0 || size > 1024) return;

        byte* buf = stackalloc byte[(int)size];
        if (GetRawInputData(lParam, RID_INPUT, (nint)buf, ref size, headerSize) != size)
            return;

        var raw = (RAWINPUT*)buf;
        if (raw->header.dwType != RIM_TYPEMOUSE) return;

        if ((raw->mouse.usFlags & MOUSE_MOVE_ABSOLUTE) == 0)
        {
            int dx = raw->mouse.lLastX;
            int dy = raw->mouse.lLastY;
            if (dx != 0 || dy != 0)
                RawMouseDelta?.Invoke(dx, dy);
        }
    }

    private static (int X, int Y) UnpackPoint(nint lParam) =>
        (unchecked((short)((long)lParam & 0xFFFF)), unchecked((short)(((long)lParam >> 16) & 0xFFFF)));

    [StructLayout(LayoutKind.Sequential)]
    private struct RECT
    {
        public int Left, Top, Right, Bottom;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct RAWINPUTDEVICE
    {
        public ushort usUsagePage;
        public ushort usUsage;
        public uint dwFlags;
        public nint hwndTarget;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct RAWINPUTHEADER
    {
        public uint dwType;
        public uint dwSize;
        public nint hDevice;
        public nint wParam;
    }

    [StructLayout(LayoutKind.Explicit)]
    private struct RAWMOUSE
    {
        [FieldOffset(0)] public ushort usFlags;
        [FieldOffset(4)] public uint ulButtons;
        [FieldOffset(4)] public ushort usButtonFlags;
        [FieldOffset(6)] public ushort usButtonData;
        [FieldOffset(8)] public uint ulRawButtons;
        [FieldOffset(12)] public int lLastX;
        [FieldOffset(16)] public int lLastY;
        [FieldOffset(20)] public uint ulExtraInformation;
    }

    [StructLayout(LayoutKind.Explicit)]
    private struct RAWINPUT
    {
        [FieldOffset(0)] public RAWINPUTHEADER header;
        [FieldOffset(24)] public RAWMOUSE mouse;
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern nint CreateWindowExW(
        int dwExStyle, string lpClassName, string lpWindowName, int dwStyle,
        int x, int y, int nWidth, int nHeight, nint hWndParent, nint hMenu, nint hInstance, nint lpParam);

    [DllImport("user32.dll")]
    private static extern bool DestroyWindow(nint hwnd);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
    private static extern nint GetModuleHandleW(string? lpModuleName);

    [DllImport("user32.dll")]
    private static extern bool RegisterRawInputDevices(RAWINPUTDEVICE[] pRawInputDevices, uint uiNumDevices, int cbSize);

    [DllImport("user32.dll")]
    private static extern uint GetRawInputData(nint hRawInput, uint uiCommand, nint pData, ref uint pcbSize, uint cbSizeHeader);

    [DllImport("user32.dll")]
    private static extern bool GetWindowRect(nint hWnd, out RECT lpRect);

    [DllImport("user32.dll")]
    private static extern bool ClipCursor(ref RECT lpRect);

    [DllImport("user32.dll")]
    private static extern bool ClipCursor(nint lpRect);

    [DllImport("user32.dll")]
    private static extern int ShowCursor(bool bShow);

    [DllImport("user32.dll")]
    private static extern nint SetFocus(nint hWnd);

    [DllImport("user32.dll")]
    private static extern nint SetCapture(nint hWnd);

    [DllImport("user32.dll")]
    private static extern bool ReleaseCapture();
}
