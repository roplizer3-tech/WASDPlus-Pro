using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Shapes;
using WASDPlus.Core.Models;

namespace WASDPlus.App.Views;

public partial class HudOverlayWindow : Window
{
    private const int GWL_EXSTYLE = -20;
    private const int WS_EX_TRANSPARENT = 0x00000020;
    private const int WS_EX_TOOLWINDOW = 0x00000080;

    private KeymapProfile? _profile;
    private bool _isEditMode;
    private bool _overlayVisible = true;
    private bool _showCrosshair = true;
    private bool _aimLocked;
    private double _overlayOpacity = 0.78;
    private (float X, float Y, float W, float H) _videoRect = (0, 0, 960, 540);
    private double _dpiScaleX = 1.0;
    private double _dpiScaleY = 1.0;

    private KeyNode? _selectedNode;
    private KeyNode? _draggingNode;
    private Point _dragStart;
    private bool _awaitingRebind;

    public event Action<KeymapProfile>? ProfileSaved;

    public HudOverlayWindow()
    {
        InitializeComponent();
        SourceInitialized += (_, _) => UpdateHitTestStyle();
        PreviewKeyDown += OnOverlayKeyDown;
    }

    public void UpdateBounds(Rect screenDipBounds, (float X, float Y, float W, float H) videoPixelRect)
    {
        if (screenDipBounds.IsEmpty || screenDipBounds.Width < 32 || screenDipBounds.Height < 32) return;

        var src = PresentationSource.FromVisual(this);
        _dpiScaleX = src?.CompositionTarget?.TransformFromDevice.M11 ?? 1.0;
        _dpiScaleY = src?.CompositionTarget?.TransformFromDevice.M22 ?? 1.0;

        Left = screenDipBounds.Left;
        Top = screenDipBounds.Top;
        Width = screenDipBounds.Width;
        Height = screenDipBounds.Height;

        _videoRect = (
            (float)(videoPixelRect.X * _dpiScaleX),
            (float)(videoPixelRect.Y * _dpiScaleY),
            (float)(videoPixelRect.W * _dpiScaleX),
            (float)(videoPixelRect.H * _dpiScaleY)
        );
        RebuildNodes();
    }

    public void SetState(KeymapProfile? profile, bool overlayVisible, bool showCrosshair, bool aimLocked, double opacity, string aimHintText)
    {
        _profile = profile;
        _overlayVisible = overlayVisible;
        _showCrosshair = showCrosshair;
        _aimLocked = aimLocked;
        _overlayOpacity = Math.Clamp(opacity, 0.15, 1.0);

        AimPillText.Text = aimHintText;
        AimDot.Fill = new SolidColorBrush(aimLocked ? Color.FromRgb(0x00, 0xE6, 0x76) : Color.FromRgb(0x94, 0xA3, 0xB8));
        AimPill.BorderBrush = new SolidColorBrush(aimLocked ? Color.FromArgb(0xB0, 0x00, 0xE6, 0x76) : Color.FromArgb(0x66, 0x00, 0xE5, 0xFF));
        CrosshairCanvas.Visibility = (aimLocked && showCrosshair && !_isEditMode) ? Visibility.Visible : Visibility.Collapsed;

        RebuildNodes();
    }

    public void SetEditMode(bool editing)
    {
        _isEditMode = editing;
        EditorToolbar.Visibility = editing ? Visibility.Visible : Visibility.Collapsed;
        CrosshairCanvas.Visibility = (!editing && _aimLocked && _showCrosshair) ? Visibility.Visible : Visibility.Collapsed;
        _awaitingRebind = false;
        UpdateHitTestStyle();
        RebuildNodes();
        if (editing)
        {
            Focus();
        }
    }

    private void UpdateHitTestStyle()
    {
        var hwnd = new WindowInteropHelper(this).Handle;
        if (hwnd == nint.Zero) return;

        int exStyle = GetWindowLong(hwnd, GWL_EXSTYLE);
        exStyle |= WS_EX_TOOLWINDOW;
        if (_isEditMode)
            exStyle &= ~WS_EX_TRANSPARENT;
        else
            exStyle |= WS_EX_TRANSPARENT;
        SetWindowLong(hwnd, GWL_EXSTYLE, exStyle);
    }

    private void RebuildNodes()
    {
        OverlayCanvas.Children.Clear();
        if (_profile is null || (!_overlayVisible && !_isEditMode)) return;

        float vx = _videoRect.X;
        float vy = _videoRect.Y;
        float vw = Math.Max(64f, _videoRect.W);
        float vh = Math.Max(64f, _videoRect.H);

        foreach (var node in _profile.Nodes)
        {
            if (!string.Equals(node.Scene, _profile.ActiveScene, StringComparison.OrdinalIgnoreCase) &&
                !string.Equals(node.Scene, "Global", StringComparison.OrdinalIgnoreCase))
                continue;

            double cx = vx + node.X * vw;
            double cy = vy + node.Y * vh;
            bool isSelected = _isEditMode && _selectedNode?.Id == node.Id;

            if (node.Type == KeyNodeType.Wasd)
            {
                double r = Math.Max(34, node.Radius * vw);
                var ring = new Grid { Width = r * 2, Height = r * 2, Opacity = _isEditMode ? 0.95 : _overlayOpacity };
                ring.Children.Add(new Ellipse
                {
                    Stroke = new SolidColorBrush(isSelected ? Colors.Yellow : Color.FromRgb(0x00, 0xE5, 0xFF)),
                    StrokeThickness = isSelected ? 2.5 : 1.8,
                    Fill = new SolidColorBrush(Color.FromArgb(0x30, 0x00, 0xE5, 0xFF))
                });
                ring.Children.Add(new TextBlock
                {
                    Text = "W\nA  +  D\nS",
                    Foreground = Brushes.White,
                    FontWeight = FontWeights.Bold,
                    FontSize = 11,
                    TextAlignment = TextAlignment.Center,
                    HorizontalAlignment = HorizontalAlignment.Center,
                    VerticalAlignment = VerticalAlignment.Center
                });
                AttachDragBehavior(ring, node, r, r);
                Canvas.SetLeft(ring, cx - r);
                Canvas.SetTop(ring, cy - r);
                OverlayCanvas.Children.Add(ring);
                continue;
            }

            Color accent = node.Type switch
            {
                KeyNodeType.Aim => Color.FromRgb(0x00, 0xE6, 0x76),
                KeyNodeType.Fire => Color.FromRgb(0xFF, 0x4D, 0x6D),
                KeyNodeType.Scope => Color.FromRgb(0xFF, 0xB3, 0x00),
                _ => Color.FromRgb(0x00, 0xE5, 0xFF)
            };

            string keyBadge = ShortKeyLabel(node.TriggerKey);
            string text = string.IsNullOrWhiteSpace(node.Label) || node.Label == keyBadge
                ? keyBadge
                : $"{keyBadge}";

            var badge = new Border
            {
                MinWidth = 34,
                Height = 28,
                Padding = new Thickness(8, 2, 8, 2),
                CornerRadius = new CornerRadius(14),
                Background = new SolidColorBrush(Color.FromArgb(0xC8, 0x10, 0x16, 0x24)),
                BorderBrush = new SolidColorBrush(isSelected ? Colors.Yellow : accent),
                BorderThickness = new Thickness(isSelected ? 2.4 : 1.5),
                Opacity = _isEditMode ? 1.0 : _overlayOpacity,
                Cursor = _isEditMode ? Cursors.SizeAll : Cursors.Arrow,
                ToolTip = $"{node.Label} ({node.TriggerKey})",
                Child = new TextBlock
                {
                    Text = _isEditMode ? $"{keyBadge} · {node.Label}" : text,
                    Foreground = Brushes.White,
                    FontSize = 11,
                    FontWeight = FontWeights.Bold,
                    HorizontalAlignment = HorizontalAlignment.Center,
                    VerticalAlignment = VerticalAlignment.Center
                }
            };

            badge.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            double bw = badge.DesiredSize.Width;
            double bh = badge.DesiredSize.Height;
            AttachDragBehavior(badge, node, bw * 0.5, bh * 0.5);
            Canvas.SetLeft(badge, cx - bw * 0.5);
            Canvas.SetTop(badge, cy - bh * 0.5);
            OverlayCanvas.Children.Add(badge);
        }
    }

    private void AttachDragBehavior(FrameworkElement element, KeyNode node, double halfW, double halfH)
    {
        if (!_isEditMode) return;

        element.MouseLeftButtonDown += (s, e) =>
        {
            _selectedNode = node;
            _draggingNode = node;
            _dragStart = e.GetPosition(OverlayCanvas);
            _awaitingRebind = false;
            SelectedInfoText.Text = $"Selected: {node.Label} [{node.TriggerKey}]";
            element.CaptureMouse();
            RebuildNodes();
            e.Handled = true;
        };

        element.MouseMove += (s, e) =>
        {
            if (_draggingNode != node || e.LeftButton != MouseButtonState.Pressed) return;
            var pos = e.GetPosition(OverlayCanvas);
            float vw = Math.Max(64f, _videoRect.W);
            float vh = Math.Max(64f, _videoRect.H);
            node.X = Math.Clamp((pos.X - _videoRect.X) / vw, 0.02, 0.98);
            node.Y = Math.Clamp((pos.Y - _videoRect.Y) / vh, 0.02, 0.98);

            if (s is FrameworkElement fe)
            {
                Canvas.SetLeft(fe, _videoRect.X + node.X * vw - halfW);
                Canvas.SetTop(fe, _videoRect.Y + node.Y * vh - halfH);
            }
        };

        element.MouseLeftButtonUp += (s, e) =>
        {
            if (_draggingNode == node)
            {
                _draggingNode = null;
                element.ReleaseMouseCapture();
            }
        };
    }

    private void OnOverlayKeyDown(object sender, KeyEventArgs e)
    {
        if (!_isEditMode || !_awaitingRebind || _selectedNode is null) return;
        var key = e.Key == Key.System ? e.SystemKey : e.Key;
        _selectedNode.TriggerKey = key.ToString();
        _awaitingRebind = false;
        SelectedInfoText.Text = $"Bound {_selectedNode.Label} → {_selectedNode.TriggerKey}";
        RebuildNodes();
        e.Handled = true;
    }

    private void OnAddTapClick(object sender, RoutedEventArgs e)
    {
        if (_profile is null) return;
        var n = new KeyNode
        {
            Label = "Key",
            Type = KeyNodeType.Tap,
            TriggerKey = "G",
            X = 0.5,
            Y = 0.5,
            Radius = 0.035,
            Scene = _profile.ActiveScene
        };
        _profile.Nodes.Add(n);
        _selectedNode = n;
        SelectedInfoText.Text = "Added G key — drag it & click Rebind";
        RebuildNodes();
    }

    private void OnAddSwipeClick(object sender, RoutedEventArgs e)
    {
        if (_profile is null) return;
        var n = new KeyNode
        {
            Label = "Swipe",
            Type = KeyNodeType.Swipe,
            TriggerKey = "B",
            X = 0.5,
            Y = 0.7,
            EndX = 0.5,
            EndY = 0.3,
            Scene = _profile.ActiveScene
        };
        _profile.Nodes.Add(n);
        _selectedNode = n;
        RebuildNodes();
    }

    private void OnRebindSelectedClick(object sender, RoutedEventArgs e)
    {
        if (_selectedNode is null) return;
        _awaitingRebind = true;
        SelectedInfoText.Text = $"Press any keyboard key for '{_selectedNode.Label}'...";
    }

    private void OnDeleteSelectedClick(object sender, RoutedEventArgs e)
    {
        if (_profile is null || _selectedNode is null) return;
        _profile.Nodes.Remove(_selectedNode);
        _selectedNode = null;
        RebuildNodes();
    }

    private void OnSaveEditorClick(object sender, RoutedEventArgs e)
    {
        SetEditMode(false);
        if (_profile != null)
            ProfileSaved?.Invoke(_profile);
    }

    private static string ShortKeyLabel(string key) => key switch
    {
        "MouseLeft" => "LMB",
        "MouseRight" => "RMB",
        "MouseMiddle" => "MMB",
        "LeftCtrl" => "CTRL",
        "LeftAlt" => "ALT",
        "LeftShift" => "SHIFT",
        "Space" => "SPC",
        "D1" => "1",
        "D2" => "2",
        "D3" => "3",
        "D4" => "4",
        _ => key.Length > 5 ? key[..5].ToUpperInvariant() : key.ToUpperInvariant()
    };

    [DllImport("user32.dll")]
    private static extern int GetWindowLong(nint hWnd, int nIndex);

    [DllImport("user32.dll")]
    private static extern int SetWindowLong(nint hWnd, int nIndex, int dwNewLong);
}
