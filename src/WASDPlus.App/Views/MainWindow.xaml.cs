using System.IO;
using System.Windows;
using System.Windows.Input;
using System.Windows.Threading;
using WASDPlus.App.Controls;
using WASDPlus.App.Localization;
using WASDPlus.Core.Adb;
using WASDPlus.Core.Audio;
using WASDPlus.Core.Input;
using WASDPlus.Core.Models;
using WASDPlus.Core.Scrcpy;
using WASDPlus.Core.Video;
using TouchAction = WASDPlus.Core.Scrcpy.TouchAction;

namespace WASDPlus.App.Views;

public partial class MainWindow : Window
{
    private readonly ProfileStore _store = new();
    private readonly AdbClient _adb = new();
    private AppPreferences _prefs;
    private List<KeymapProfile> _profiles;
    private KeymapProfile _activeProfile;

    private D3D11VideoRenderer? _renderer;
    private D3D11VideoHost? _videoHost;
    private ScrcpySession? _scrcpy;
    private GameAudioPlayer? _audioPlayer;
    private PcMicBridge? _micBridge;
    private KeymapEngine? _keymap;
    private HudOverlayWindow? _hudOverlay;

    private string? _activeSerial;
    private bool _isFullscreen;
    private WindowState _prevWindowState;
    private WindowStyle _prevWindowStyle;
    private bool _screenOffState;
    private long _directPointerActiveId = -1;

    public MainWindow()
    {
        InitializeComponent();
        _prefs = _store.LoadPreferences();
        _profiles = _store.LoadProfiles();
        _activeProfile = _profiles.FirstOrDefault(p => p.Id == _prefs.SelectedProfileId) ?? _profiles[0];

        CmbProfiles.ItemsSource = _profiles;
        CmbProfiles.SelectedItem = _activeProfile;
        CmbProfiles.SelectionChanged += (_, _) =>
        {
            if (CmbProfiles.SelectedItem is KeymapProfile kp)
            {
                _activeProfile = kp;
                _prefs.SelectedProfileId = kp.Id;
                _store.SavePreferences(_prefs);
                _keymap?.UpdateProfile(kp);
                SyncOverlayState();
            }
        };

        ApplyLocalization();

        LocationChanged += (_, _) => SyncOverlayBounds();
        SizeChanged += (_, _) => SyncOverlayBounds();
        StateChanged += (_, _) =>
        {
            if (_hudOverlay != null)
            {
                _hudOverlay.Visibility = (WindowState == WindowState.Minimized || ViewportContainer.Visibility != Visibility.Visible)
                    ? Visibility.Collapsed
                    : Visibility.Visible;
                SyncOverlayBounds();
            }
        };
        Deactivated += (_, _) =>
        {
            _keymap?.SetAimLocked(false);
            _keymap?.ReleaseAll();
        };
        PreviewKeyDown += OnMainPreviewKeyDown;
        PreviewKeyUp += OnMainPreviewKeyUp;
        Loaded += async (_, _) => await RefreshDevicesAsync();
        Closed += async (_, _) => await DisconnectSessionAsync();
    }

    private void ApplyLocalization()
    {
        var s = new AppStrings(_prefs.Language);
        FlowDirection = s.IsArabic ? FlowDirection.RightToLeft : FlowDirection.LeftToRight;
        Title = s.AppTitle;
        TxtHubTitle.Text = s.AppTitle;
        TxtHubSubtitle.Text = s.Subtitle;
        TxtDevicesLabel.Text = s.ConnectedDevices;
        BtnRefresh.Content = s.Refresh;
        BtnWifi.Content = s.EnableWifi;
        TxtNoDeviceHint.Text = s.NoDevicesHint;
        TxtProfileLabel.Text = s.GameProfile;
        BtnLaunch.Content = s.LaunchGame;
        BtnDisconnect.Content = s.Disconnect;
        BtnSettings.Content = s.Settings;
        BtnEditKeymap.Content = s.EditKeymap;
        BtnToggleKeys.Content = _prefs.ShowHudOverlay ? s.HideKeys : s.ShowKeys;
        BtnScreenOff.Content = s.ScreenOff;
    }

    private async Task RefreshDevicesAsync()
    {
        BtnRefresh.IsEnabled = false;
        try
        {
            var devices = await _adb.ListDevicesAsync();
            LstDevices.ItemsSource = devices;
            if (devices.Count > 0 && LstDevices.SelectedIndex < 0)
                LstDevices.SelectedIndex = 0;
            TxtTopStatus.Text = devices.Count > 0 ? $"{devices[0].Model} ({devices[0].Serial})" : "No Android devices";
            AppendLog($"ADB scan: found {devices.Count} device(s) using {_adb.AdbPath}");
        }
        catch (Exception ex)
        {
            AppendLog($"ADB scan error: {ex.Message}");
        }
        finally
        {
            BtnRefresh.IsEnabled = true;
        }
    }

    private async void OnRefreshDevicesClick(object sender, RoutedEventArgs e) => await RefreshDevicesAsync();

    private async void OnEnableWifiClick(object sender, RoutedEventArgs e)
    {
        if (LstDevices.SelectedItem is not DeviceInfo dev) return;
        BtnWifi.IsEnabled = false;
        try
        {
            var wifiTarget = await _adb.EnableWifiAdbAsync(dev.Serial);
            AppendLog($"Wi-Fi ADB enabled: {wifiTarget}");
            await RefreshDevicesAsync();
        }
        catch (Exception ex)
        {
            MessageBox.Show(ex.Message, "Wi-Fi ADB", MessageBoxButton.OK, MessageBoxImage.Warning);
        }
        finally
        {
            BtnWifi.IsEnabled = true;
        }
    }

    private async void OnLaunchClick(object sender, RoutedEventArgs e)
    {
        if (LstDevices.SelectedItem is not DeviceInfo selectedDev)
        {
            await RefreshDevicesAsync();
            if (LstDevices.SelectedItem is not DeviceInfo refreshedDev)
            {
                MessageBox.Show("Connect an Android device with USB Debugging enabled first.", "WASD+ Pro");
                return;
            }
            selectedDev = refreshedDev;
        }
        var dev = selectedDev;

        BtnLaunch.IsEnabled = false;
        TxtTopStatus.Text = new AppStrings(_prefs.Language).Connecting;

        try
        {
            await StartSessionAsync(dev);
        }
        catch (Exception ex)
        {
            AppendLog($"Launch error: {ex}");
            await DisconnectSessionAsync();
            MessageBox.Show(ex.Message, "Connection Failed", MessageBoxButton.OK, MessageBoxImage.Error);
        }
        finally
        {
            BtnLaunch.IsEnabled = true;
        }
    }

    private async Task StartSessionAsync(DeviceInfo dev)
    {
        _activeSerial = dev.Serial;
        _screenOffState = _prefs.Stream.TurnScreenOff;

        _renderer = new D3D11VideoRenderer { FitMode = _prefs.Stream.ViewportFit };
        _renderer.TelemetryUpdated += t => Dispatcher.BeginInvoke(() =>
        {
            TxtPerfStats.Text = $"{t.Fps:0} FPS • {t.DecodeLatencyMs:0.0}ms • {t.VideoWidth}×{t.VideoHeight} • {t.DecoderMode}";
        });
        _renderer.VideoDimensionsChanged += (vw, vh) => Dispatcher.BeginInvoke(() =>
        {
            _keymap?.SetPhoneDimensions(vw, vh);
            SyncOverlayBounds();
        });

        _videoHost = new D3D11VideoHost(_renderer);
        VideoHostSlot.Content = _videoHost;

        HubView.Visibility = Visibility.Collapsed;
        ViewportContainer.Visibility = Visibility.Visible;
        ShowGamingChrome(true);

        _hudOverlay = new HudOverlayWindow { Owner = this };
        _hudOverlay.ProfileSaved += saved =>
        {
            _store.SaveProfiles(_profiles);
            _keymap?.UpdateProfile(saved);
            SyncOverlayState();
        };
        _hudOverlay.Show();
        SyncOverlayBounds();

        string scrcpyServer = Path.Combine(AppContext.BaseDirectory, "resources", "scrcpy-server");
        _scrcpy = new ScrcpySession(_adb, dev.Serial, scrcpyServer, _prefs.Stream, _prefs.Audio);

        _keymap = new KeymapEngine(_activeProfile, _prefs.Mouse, msg => _scrcpy?.SendControl(msg));
        _keymap.SetPhoneDimensions(dev.Width, dev.Height);
        _keymap.AimLockChanged += locked => Dispatcher.BeginInvoke(() =>
        {
            _videoHost?.SetCursorLock(locked);
            SyncOverlayState();
        });
        _keymap.SceneChanged += _ => Dispatcher.BeginInvoke(SyncOverlayState);

        _videoHost.RawMouseDelta += (dx, dy) => _keymap?.HandleMouseMove(dx, dy);
        _videoHost.MouseButtonEvent += (btn, down) => _keymap?.HandleMouseButton(btn, down);
        _videoHost.HostBoundsChanged += () => Dispatcher.BeginInvoke(SyncOverlayBounds);
        _videoHost.DirectPointerDown += (hx, hy, down) =>
        {
            if (_scrcpy is null || _renderer is null) return;
            var (px, py) = _renderer.HostToPhone(hx, hy, _scrcpy.PhoneWidth, _scrcpy.PhoneHeight);
            _directPointerActiveId = 99L;
            _scrcpy.SendControl(ScrcpyProtocol.EncodeInjectTouchEvent(
                down ? TouchAction.Down : TouchAction.Up, 99L, px, py, _scrcpy.PhoneWidth, _scrcpy.PhoneHeight, 1f));
        };
        _videoHost.DirectPointerMove += (hx, hy) =>
        {
            if (_directPointerActiveId < 0 || _scrcpy is null || _renderer is null) return;
            var (px, py) = _renderer.HostToPhone(hx, hy, _scrcpy.PhoneWidth, _scrcpy.PhoneHeight);
            _scrcpy.SendControl(ScrcpyProtocol.EncodeInjectTouchEvent(
                TouchAction.Move, 99L, px, py, _scrcpy.PhoneWidth, _scrcpy.PhoneHeight, 1f));
        };
        _videoHost.DirectPointerUp += (hx, hy) =>
        {
            if (_directPointerActiveId < 0 || _scrcpy is null || _renderer is null) return;
            var (px, py) = _renderer.HostToPhone(hx, hy, _scrcpy.PhoneWidth, _scrcpy.PhoneHeight);
            _scrcpy.SendControl(ScrcpyProtocol.EncodeInjectTouchEvent(
                TouchAction.Up, 99L, px, py, _scrcpy.PhoneWidth, _scrcpy.PhoneHeight, 0f));
            _directPointerActiveId = -1;
        };
        _videoHost.DirectScroll += (hx, hy, delta) =>
        {
            if (_scrcpy is null || _renderer is null) return;
            var (px, py) = _renderer.HostToPhone(hx, hy, _scrcpy.PhoneWidth, _scrcpy.PhoneHeight);
            _scrcpy.SendControl(ScrcpyProtocol.EncodeInjectScrollEvent(
                px, py, _scrcpy.PhoneWidth, _scrcpy.PhoneHeight, 0, delta));
        };

        _scrcpy.VideoSessionStarted += (codecId, w, h) =>
        {
            _renderer?.InitDecoder(codecId);
            _keymap?.SetPhoneDimensions(w, h);
        };
        _scrcpy.VideoPacketReceived += (payload, isCfg, isKey, _) =>
        {
            _renderer?.SubmitPacket(payload, isCfg, isKey);
        };

        if (_prefs.Audio.GameAudioEnabled)
        {
            _audioPlayer = new GameAudioPlayer { Volume = _prefs.Audio.GameVolume };
            _scrcpy.AudioStreamStarted += _ => _audioPlayer?.Start();
            _scrcpy.AudioPacketReceived += (payload, isCfg, _) => _audioPlayer?.SubmitPacket(payload, isCfg);
        }

        _scrcpy.LogReceived += line => Dispatcher.BeginInvoke(() => AppendLog(line));
        _scrcpy.SessionClosed += reason => Dispatcher.BeginInvoke(async () =>
        {
            if (!string.IsNullOrEmpty(reason))
                AppendLog($"Session ended: {reason}");
            await DisconnectSessionAsync();
        });

        await _scrcpy.StartAsync();
        TxtTopStatus.Text = $"{dev.Model} • Connected";

        if (_prefs.Mic.Enabled)
        {
            await StartMicBridgeAsync(dev.Serial);
        }

        SyncOverlayState();
        SyncOverlayBounds();
    }

    private async Task StartMicBridgeAsync(string serial)
    {
        try
        {
            string micJar = Path.Combine(AppContext.BaseDirectory, "resources", "wasd-mic-server.jar");
            _micBridge = new PcMicBridge(_adb, micJar, serial, _prefs.Mic);
            _micBridge.LogReceived += line => Dispatcher.BeginInvoke(() => AppendLog(line));
            _micBridge.TelemetryUpdated += mt => Dispatcher.BeginInvoke(() => UpdateMicUi(mt));
            await _micBridge.StartAsync();
            PillMic.Visibility = Visibility.Visible;
            BtnMuteMic.Visibility = Visibility.Visible;
        }
        catch (Exception ex)
        {
            AppendLog($"PC Mic warning: {ex.Message}");
            TxtMicStatus.Text = "Mic Error";
        }
    }

    private void UpdateMicUi(MicTelemetry mt)
    {
        var s = new AppStrings(_prefs.Language);
        TxtMicStatus.Text = _prefs.Mic.Muted
            ? s.MicMuted
            : (mt.AndroidSocketConnected ? $"{s.MicActive} ({mt.AndroidRxRms})" : s.MicActive);
        MicPcBar.Width = Math.Clamp(mt.PcInputRmsNorm * 42.0, 0, 42);
        double phoneNorm = Math.Clamp(mt.AndroidRxRms / 8000.0, 0.0, 1.0);
        MicPhoneBar.Width = phoneNorm * 42.0;
    }

    private async Task DisconnectSessionAsync()
    {
        _keymap?.SetAimLocked(false);
        _keymap?.ReleaseAll();
        _videoHost?.SetCursorLock(false);

        if (_hudOverlay != null)
        {
            _hudOverlay.Close();
            _hudOverlay = null;
        }

        if (_micBridge != null)
        {
            await _micBridge.DisposeAsync();
            _micBridge = null;
        }

        if (_scrcpy != null)
        {
            await _scrcpy.DisposeAsync();
            _scrcpy = null;
        }

        _audioPlayer?.Dispose();
        _audioPlayer = null;

        VideoHostSlot.Content = null;
        _videoHost?.Dispose();
        _videoHost = null;

        _renderer?.Dispose();
        _renderer = null;
        _activeSerial = null;

        if (_isFullscreen) ToggleFullscreen();
        ShowGamingChrome(false);
        ViewportContainer.Visibility = Visibility.Collapsed;
        HubView.Visibility = Visibility.Visible;
        TxtTopStatus.Text = "Disconnected";
    }

    private void ShowGamingChrome(bool gaming)
    {
        var vis = gaming ? Visibility.Visible : Visibility.Collapsed;
        PillPerf.Visibility = vis;
        BtnToggleKeys.Visibility = vis;
        BtnEditKeymap.Visibility = vis;
        BtnBack.Visibility = vis;
        BtnHome.Visibility = vis;
        BtnScreenOff.Visibility = vis;
        BtnFullscreen.Visibility = vis;
        BtnDisconnect.Visibility = vis;
        if (!gaming)
        {
            PillMic.Visibility = Visibility.Collapsed;
            BtnMuteMic.Visibility = Visibility.Collapsed;
        }
    }

    private void SyncOverlayBounds()
    {
        if (_hudOverlay is null || _videoHost is null || _renderer is null) return;
        Dispatcher.InvokeAsync(() =>
        {
            if (_hudOverlay is null || _videoHost is null || _renderer is null) return;
            var rect = _videoHost.GetScreenBoundsDip();
            if (!rect.IsEmpty)
                _hudOverlay.UpdateBounds(rect, _renderer.ComputeViewportRect());
        }, DispatcherPriority.Render);
    }

    private void SyncOverlayState()
    {
        if (_hudOverlay is null) return;
        var s = new AppStrings(_prefs.Language);
        bool locked = _keymap?.IsAimLocked ?? false;
        string hint = locked ? s.AimLockedHint : s.AimUnlockedHint;
        _hudOverlay.SetState(_activeProfile, _prefs.ShowHudOverlay, _prefs.ShowCrosshair, locked, _prefs.OverlayOpacity, hint);
    }

    private void OnMainPreviewKeyDown(object sender, KeyEventArgs e)
    {
        if (ViewportContainer.Visibility != Visibility.Visible) return;
        var key = e.Key == Key.System ? e.SystemKey : e.Key;
        string keyStr = key.ToString();

        if (key == Key.F8)
        {
            OnToggleKeysClick(this, new RoutedEventArgs());
            e.Handled = true;
            return;
        }
        if (key == Key.F11)
        {
            ToggleFullscreen();
            e.Handled = true;
            return;
        }
        if (_prefs.Mic.PushToTalk && string.Equals(keyStr, _prefs.Mic.PushToTalkKey, StringComparison.OrdinalIgnoreCase))
        {
            _micBridge?.SetPushToTalkHeld(true);
        }

        if (_keymap != null && _keymap.HandleKeyDown(keyStr))
        {
            e.Handled = true;
        }
    }

    private void OnMainPreviewKeyUp(object sender, KeyEventArgs e)
    {
        if (ViewportContainer.Visibility != Visibility.Visible) return;
        var key = e.Key == Key.System ? e.SystemKey : e.Key;
        string keyStr = key.ToString();

        if (_prefs.Mic.PushToTalk && string.Equals(keyStr, _prefs.Mic.PushToTalkKey, StringComparison.OrdinalIgnoreCase))
        {
            _micBridge?.SetPushToTalkHeld(false);
        }

        if (_keymap != null && _keymap.HandleKeyUp(keyStr))
        {
            e.Handled = true;
        }
    }

    private void OnToggleKeysClick(object sender, RoutedEventArgs e)
    {
        _prefs.ShowHudOverlay = !_prefs.ShowHudOverlay;
        _store.SavePreferences(_prefs);
        var s = new AppStrings(_prefs.Language);
        BtnToggleKeys.Content = _prefs.ShowHudOverlay ? s.HideKeys : s.ShowKeys;
        SyncOverlayState();
    }

    private void OnEditKeymapClick(object sender, RoutedEventArgs e)
    {
        if (_hudOverlay is null) return;
        _keymap?.SetAimLocked(false);
        _hudOverlay.SetEditMode(true);
    }

    private void OnToggleMicMuteClick(object sender, RoutedEventArgs e)
    {
        _prefs.Mic.Muted = !_prefs.Mic.Muted;
        BtnMuteMic.Content = _prefs.Mic.Muted ? "Mic Muted" : "Mic On";
        _store.SavePreferences(_prefs);
    }

    private void OnAndroidBackClick(object sender, RoutedEventArgs e)
    {
        _scrcpy?.SendControl(ScrcpyProtocol.EncodeBackOrScreenOn(KeyAction.Down));
        _scrcpy?.SendControl(ScrcpyProtocol.EncodeBackOrScreenOn(KeyAction.Up));
    }

    private void OnAndroidHomeClick(object sender, RoutedEventArgs e)
    {
        _scrcpy?.SendControl(ScrcpyProtocol.EncodeInjectKeycode(KeyAction.Down, 3));
        _scrcpy?.SendControl(ScrcpyProtocol.EncodeInjectKeycode(KeyAction.Up, 3));
    }

    private void OnToggleScreenOffClick(object sender, RoutedEventArgs e)
    {
        _screenOffState = !_screenOffState;
        _scrcpy?.SendControl(ScrcpyProtocol.EncodeSetDisplayPower(!_screenOffState));
    }

    private void OnFullscreenClick(object sender, RoutedEventArgs e) => ToggleFullscreen();

    private void ToggleFullscreen()
    {
        if (!_isFullscreen)
        {
            _prevWindowState = WindowState;
            _prevWindowStyle = WindowStyle;
            WindowStyle = WindowStyle.None;
            WindowState = WindowState.Maximized;
            TopBarRow.Height = new GridLength(36);
            _isFullscreen = true;
        }
        else
        {
            WindowStyle = _prevWindowStyle;
            WindowState = _prevWindowState;
            TopBarRow.Height = new GridLength(54);
            _isFullscreen = false;
        }
        SyncOverlayBounds();
    }

    private void OnOpenSettingsClick(object sender, RoutedEventArgs e)
    {
        _keymap?.SetAimLocked(false);
        var dlg = new SettingsWindow(_prefs, _adb, _activeSerial) { Owner = this };
        if (dlg.ShowDialog() == true)
        {
            _store.SavePreferences(_prefs);
            ApplyLocalization();
            if (_renderer != null) _renderer.FitMode = _prefs.Stream.ViewportFit;
            if (_audioPlayer != null) _audioPlayer.Volume = _prefs.Audio.GameVolume;
            _keymap?.UpdateMouseSettings(_prefs.Mouse);
            SyncOverlayState();
        }
    }

    private async void OnDisconnectClick(object sender, RoutedEventArgs e) => await DisconnectSessionAsync();

    private void AppendLog(string msg)
    {
        TxtLogBox.AppendText($"[{DateTime.Now:HH:mm:ss}] {msg}{Environment.NewLine}");
        TxtLogBox.ScrollToEnd();
    }
}
