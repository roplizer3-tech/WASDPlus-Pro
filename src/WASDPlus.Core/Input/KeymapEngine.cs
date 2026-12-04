using WASDPlus.Core.Models;
using WASDPlus.Core.Scrcpy;

namespace WASDPlus.Core.Input;

public sealed class KeymapEngine
{
    private readonly Action<byte[]> _sendControl;
    private readonly PointerAllocator _allocator = new();
    private readonly HashSet<string> _pressedKeys = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, (int X, int Y)> _activePositions = new(StringComparer.Ordinal);
    private readonly object _lock = new();

    private KeymapProfile _profile;
    private MouseSettings _mouseSettings;
    private int _phoneWidth = 2400;
    private int _phoneHeight = 1080;

    private bool _aimLocked;
    private bool _scopeHeld;
    private bool _freeLookHeld;

    // Sub-pixel FPS aim state
    private double _aimAccumX;
    private double _aimAccumY;
    private int _aimCenterX;
    private int _aimCenterY;
    private bool _aimPointerDown;

    // Free-look state
    private double _freeAccumX;
    private double _freeAccumY;
    private bool _freePointerDown;

    // WASD state
    private bool _wasdPointerDown;

    public bool IsAimLocked => _aimLocked;
    public event Action<bool>? AimLockChanged;
    public event Action<string>? SceneChanged;

    public KeymapEngine(KeymapProfile profile, MouseSettings mouseSettings, Action<byte[]> sendControl)
    {
        _profile = profile;
        _mouseSettings = mouseSettings;
        _sendControl = sendControl;
    }

    public void UpdateProfile(KeymapProfile profile)
    {
        lock (_lock)
        {
            ReleaseAllInternal();
            _profile = profile;
        }
    }

    public void UpdateMouseSettings(MouseSettings settings)
    {
        lock (_lock)
        {
            _mouseSettings = settings;
        }
    }

    public void SetPhoneDimensions(int width, int height)
    {
        if (width <= 0 || height <= 0) return;
        lock (_lock)
        {
            _phoneWidth = width;
            _phoneHeight = height;
        }
    }

    public void SetAimLocked(bool locked)
    {
        lock (_lock)
        {
            if (_aimLocked == locked) return;
            _aimLocked = locked;
            if (!locked)
            {
                EndAimPointer();
                EndFreeLookPointer();
                _scopeHeld = false;
            }
        }
        AimLockChanged?.Invoke(locked);
    }

    public void ToggleAimLock() => SetAimLocked(!_aimLocked);

    public bool HandleKeyDown(string keyName)
    {
        if (string.IsNullOrWhiteSpace(keyName)) return false;

        lock (_lock)
        {
            if (!_pressedKeys.Add(keyName))
                return true; // suppress key repeat

            if (MatchesKey(keyName, _mouseSettings.AimToggleKey))
            {
                _aimLocked = !_aimLocked;
                if (!_aimLocked)
                {
                    EndAimPointer();
                    EndFreeLookPointer();
                }
                AimLockChanged?.Invoke(_aimLocked);
                return true;
            }

            if (_profile.SceneHotkeys.TryGetValue(keyName, out var newScene) &&
                !string.Equals(_profile.ActiveScene, newScene, StringComparison.OrdinalIgnoreCase))
            {
                ReleaseAllInternal();
                _profile.ActiveScene = newScene;
                SceneChanged?.Invoke(newScene);
                return true;
            }

            if (MatchesKey(keyName, _mouseSettings.FreeLookKey) && _aimLocked)
            {
                _freeLookHeld = true;
                StartFreeLookPointer();
                return true;
            }

            if (IsWasdKey(keyName) || MatchesKey(keyName, "LeftShift"))
            {
                UpdateWasdStick();
                return true;
            }

            foreach (var node in ActiveNodes())
            {
                if (!MatchesNodeKey(node, keyName)) continue;
                switch (node.Type)
                {
                    case KeyNodeType.Tap:
                    case KeyNodeType.Fire:
                    case KeyNodeType.Scope:
                        if (node.Type == KeyNodeType.Scope) _scopeHeld = true;
                        TouchDown($"node:{node.Id}", node.X, node.Y);
                        return true;

                    case KeyNodeType.FreeLook:
                        _freeLookHeld = true;
                        StartFreeLookPointer(node);
                        return true;

                    case KeyNodeType.Swipe:
                        _ = RunSwipeAsync(node);
                        return true;

                    case KeyNodeType.Macro:
                        _ = RunMacroAsync(node);
                        return true;
                }
            }
        }
        return false;
    }

    public bool HandleKeyUp(string keyName)
    {
        if (string.IsNullOrWhiteSpace(keyName)) return false;

        lock (_lock)
        {
            _pressedKeys.Remove(keyName);

            if (MatchesKey(keyName, _mouseSettings.FreeLookKey))
            {
                _freeLookHeld = false;
                EndFreeLookPointer();
                return true;
            }

            if (IsWasdKey(keyName) || MatchesKey(keyName, "LeftShift"))
            {
                UpdateWasdStick();
                return true;
            }

            foreach (var node in ActiveNodes())
            {
                if (!MatchesNodeKey(node, keyName)) continue;
                if (node.Type is KeyNodeType.Tap or KeyNodeType.Fire or KeyNodeType.Scope)
                {
                    if (node.Type == KeyNodeType.Scope) _scopeHeld = false;
                    TouchUp($"node:{node.Id}");
                    return true;
                }
                if (node.Type == KeyNodeType.FreeLook)
                {
                    _freeLookHeld = false;
                    EndFreeLookPointer();
                    return true;
                }
            }
        }
        return false;
    }

    public void HandleMouseMove(int deltaX, int deltaY)
    {
        if (deltaX == 0 && deltaY == 0) return;

        lock (_lock)
        {
            if (!_aimLocked) return;

            double scaleBase = Math.Min(_phoneWidth, _phoneHeight) / 950.0;
            double adsFactor = _scopeHeld ? _mouseSettings.AdsMultiplier : 1.0;
            double dx = deltaX * _mouseSettings.SensitivityX * scaleBase * adsFactor;
            double dy = deltaY * _mouseSettings.SensitivityY * scaleBase * adsFactor * (_mouseSettings.InvertY ? -1.0 : 1.0);

            if (_freeLookHeld)
            {
                var freeNode = FindNode(KeyNodeType.FreeLook);
                if (freeNode is null) return;
                if (!_freePointerDown) StartFreeLookPointer(freeNode);

                _freeAccumX += dx;
                _freeAccumY += dy;

                int maxOffset = (int)(Math.Min(_phoneWidth, _phoneHeight) * 0.25);
                int cx = NormToX(freeNode.X);
                int cy = NormToY(freeNode.Y);
                int tx = Math.Clamp(cx + (int)Math.Round(_freeAccumX), Math.Max(4, cx - maxOffset), Math.Min(_phoneWidth - 4, cx + maxOffset));
                int ty = Math.Clamp(cy + (int)Math.Round(_freeAccumY), Math.Max(4, cy - maxOffset), Math.Min(_phoneHeight - 4, cy + maxOffset));
                TouchMove("freelook", tx, ty);
                return;
            }

            var aimNode = FindNode(KeyNodeType.Aim);
            if (aimNode is null) return;

            if (!_aimPointerDown)
            {
                _aimCenterX = NormToX(aimNode.X);
                _aimCenterY = NormToY(aimNode.Y);
                _aimAccumX = _aimCenterX;
                _aimAccumY = _aimCenterY;
                TouchDown("aim", _aimCenterX, _aimCenterY);
                _aimPointerDown = true;
            }

            double nextX = _aimAccumX + dx;
            double nextY = _aimAccumY + dy;

            int minX = (int)(_phoneWidth * 0.28);
            int maxX = (int)(_phoneWidth * 0.96);
            int minY = (int)(_phoneHeight * 0.08);
            int maxY = (int)(_phoneHeight * 0.92);

            // Smooth auto-recenter before hitting bounds so 360° aiming never stalls
            if (nextX < minX || nextX > maxX || nextY < minY || nextY > maxY)
            {
                TouchUp("aim");
                _aimCenterX = NormToX(aimNode.X);
                _aimCenterY = NormToY(aimNode.Y);
                _aimAccumX = _aimCenterX + dx;
                _aimAccumY = _aimCenterY + dy;
                TouchDown("aim", _aimCenterX, _aimCenterY);
                TouchMove("aim", (int)Math.Round(_aimAccumX), (int)Math.Round(_aimAccumY));
            }
            else
            {
                _aimAccumX = nextX;
                _aimAccumY = nextY;
                TouchMove("aim", (int)Math.Round(_aimAccumX), (int)Math.Round(_aimAccumY));
            }
        }
    }

    public void HandleMouseButton(string buttonName, bool isDown)
    {
        if (MatchesKey(buttonName, _mouseSettings.AimToggleKey))
        {
            if (isDown) ToggleAimLock();
            return;
        }

        lock (_lock)
        {
            if (!_aimLocked) return;

            var targetNode = FindNodeByTrigger(buttonName);
            if (targetNode is null) return;

            if (targetNode.Type == KeyNodeType.Scope)
                _scopeHeld = isDown;

            if (isDown)
                TouchDown($"node:{targetNode.Id}", targetNode.X, targetNode.Y);
            else
                TouchUp($"node:{targetNode.Id}");
        }
    }

    public void ReleaseAll()
    {
        lock (_lock)
        {
            ReleaseAllInternal();
        }
    }

    private void ReleaseAllInternal()
    {
        _pressedKeys.Clear();
        _wasdPointerDown = false;
        _aimPointerDown = false;
        _freePointerDown = false;
        _freeLookHeld = false;
        _scopeHeld = false;

        foreach (var (_, id) in _allocator.ReleaseAll())
        {
            _sendControl(ScrcpyProtocol.EncodeInjectTouchEvent(
                TouchAction.Up, id, _phoneWidth / 2, _phoneHeight / 2, _phoneWidth, _phoneHeight, 0f));
        }
        _activePositions.Clear();
    }

    private void UpdateWasdStick()
    {
        var wasd = FindNode(KeyNodeType.Wasd);
        if (wasd is null) return;

        double vx = 0, vy = 0;
        if (_pressedKeys.Contains("W")) vy -= 1;
        if (_pressedKeys.Contains("S")) vy += 1;
        if (_pressedKeys.Contains("A")) vx -= 1;
        if (_pressedKeys.Contains("D")) vx += 1;

        if (vx == 0 && vy == 0)
        {
            if (_wasdPointerDown)
            {
                TouchUp("wasd");
                _wasdPointerDown = false;
            }
            return;
        }

        double len = Math.Sqrt(vx * vx + vy * vy);
        vx /= len;
        vy /= len;

        bool sprint = _pressedKeys.Contains("LeftShift") && vy < -0.5;
        double radiusNorm = wasd.Radius * (sprint ? 1.45 : 1.0);
        double targetNormX = Math.Clamp(wasd.X + vx * radiusNorm, 0.01, 0.99);
        double targetNormY = Math.Clamp(wasd.Y + vy * radiusNorm * ((double)_phoneWidth / Math.Max(1, _phoneHeight)), 0.01, 0.99);

        if (!_wasdPointerDown)
        {
            TouchDown("wasd", wasd.X, wasd.Y);
            _wasdPointerDown = true;
        }
        TouchMove("wasd", NormToX(targetNormX), NormToY(targetNormY));
    }

    private void StartFreeLookPointer(KeyNode? node = null)
    {
        node ??= FindNode(KeyNodeType.FreeLook);
        if (node is null) return;
        _freeAccumX = 0;
        _freeAccumY = 0;
        if (!_freePointerDown)
        {
            TouchDown("freelook", node.X, node.Y);
            _freePointerDown = true;
        }
    }

    private void EndFreeLookPointer()
    {
        if (!_freePointerDown) return;
        TouchUp("freelook");
        _freePointerDown = false;
    }

    private void EndAimPointer()
    {
        if (!_aimPointerDown) return;
        TouchUp("aim");
        _aimPointerDown = false;
    }

    private async Task RunSwipeAsync(KeyNode node)
    {
        string tag = $"swipe:{node.Id}";
        int sx, sy, ex, ey;
        lock (_lock)
        {
            sx = NormToX(node.X);
            sy = NormToY(node.Y);
            ex = NormToX(node.EndX ?? Math.Clamp(node.X, 0.05, 0.95));
            ey = NormToY(node.EndY ?? Math.Clamp(node.Y - 0.2, 0.05, 0.95));
            TouchDownRaw(tag, sx, sy);
        }

        const int steps = 8;
        for (int i = 1; i <= steps; i++)
        {
            await Task.Delay(14);
            double t = (double)i / steps;
            int px = (int)Math.Round(sx + (ex - sx) * t);
            int py = (int)Math.Round(sy + (ey - sy) * t);
            lock (_lock)
            {
                TouchMove(tag, px, py);
            }
        }

        lock (_lock)
        {
            TouchUp(tag);
        }
    }

    private async Task RunMacroAsync(KeyNode node)
    {
        if (node.MacroSteps.Count == 0) return;
        for (int i = 0; i < node.MacroSteps.Count; i++)
        {
            var step = node.MacroSteps[i];
            if (step.DelayMs > 0) await Task.Delay(step.DelayMs);
            string tag = $"macro:{node.Id}:{i}";
            lock (_lock) { TouchDown(tag, step.X, step.Y); }
            await Task.Delay(Math.Max(20, step.HoldMs));
            lock (_lock) { TouchUp(tag); }
        }
    }

    private void TouchDown(string tag, double normX, double normY) =>
        TouchDownRaw(tag, NormToX(normX), NormToY(normY));

    private void TouchDownRaw(string tag, int x, int y)
    {
        long? id = _allocator.Acquire(tag);
        if (id is null) return;
        _activePositions[tag] = (x, y);
        _sendControl(ScrcpyProtocol.EncodeInjectTouchEvent(
            TouchAction.Down, id.Value, x, y, _phoneWidth, _phoneHeight, 1.0f));
    }

    private void TouchMove(string tag, int x, int y)
    {
        long? id = _allocator.Get(tag);
        if (id is null) return;
        _activePositions[tag] = (x, y);
        _sendControl(ScrcpyProtocol.EncodeInjectTouchEvent(
            TouchAction.Move, id.Value, x, y, _phoneWidth, _phoneHeight, 1.0f));
    }

    private void TouchUp(string tag)
    {
        long? id = _allocator.Release(tag);
        if (id is null) return;
        var (x, y) = _activePositions.TryGetValue(tag, out var pos) ? pos : (_phoneWidth / 2, _phoneHeight / 2);
        _activePositions.Remove(tag);
        _sendControl(ScrcpyProtocol.EncodeInjectTouchEvent(
            TouchAction.Up, id.Value, x, y, _phoneWidth, _phoneHeight, 0f));
    }

    private IEnumerable<KeyNode> ActiveNodes() =>
        _profile.Nodes.Where(n =>
            string.Equals(n.Scene, _profile.ActiveScene, StringComparison.OrdinalIgnoreCase) ||
            string.Equals(n.Scene, "Global", StringComparison.OrdinalIgnoreCase));

    private KeyNode? FindNode(KeyNodeType type) =>
        ActiveNodes().FirstOrDefault(n => n.Type == type);

    private KeyNode? FindNodeByTrigger(string trigger) =>
        ActiveNodes().FirstOrDefault(n =>
            MatchesKey(trigger, n.TriggerKey) ||
            (!string.IsNullOrEmpty(n.SecondaryKey) && MatchesKey(trigger, n.SecondaryKey)));

    private int NormToX(double nx) => Math.Clamp((int)Math.Round(nx * _phoneWidth), 1, Math.Max(1, _phoneWidth - 1));
    private int NormToY(double ny) => Math.Clamp((int)Math.Round(ny * _phoneHeight), 1, Math.Max(1, _phoneHeight - 1));

    private static bool IsWasdKey(string key) =>
        key.Equals("W", StringComparison.OrdinalIgnoreCase) ||
        key.Equals("A", StringComparison.OrdinalIgnoreCase) ||
        key.Equals("S", StringComparison.OrdinalIgnoreCase) ||
        key.Equals("D", StringComparison.OrdinalIgnoreCase);

    private static bool MatchesNodeKey(KeyNode node, string key) =>
        MatchesKey(key, node.TriggerKey) ||
        (!string.IsNullOrWhiteSpace(node.SecondaryKey) && MatchesKey(key, node.SecondaryKey));

    private static bool MatchesKey(string a, string b) =>
        string.Equals(a, b, StringComparison.OrdinalIgnoreCase);
}
