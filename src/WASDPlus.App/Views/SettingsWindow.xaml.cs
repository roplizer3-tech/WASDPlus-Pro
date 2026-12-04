using System.IO;
using System.Windows;
using System.Windows.Controls;
using WASDPlus.App.Localization;
using WASDPlus.Core.Adb;
using WASDPlus.Core.Audio;
using WASDPlus.Core.Models;

namespace WASDPlus.App.Views;

public partial class SettingsWindow : Window
{
    private readonly AppPreferences _prefs;
    private readonly AdbClient _adb;
    private readonly string? _activeSerial;
    private bool _loading = true;

    public SettingsWindow(AppPreferences prefs, AdbClient adb, string? activeSerial)
    {
        _prefs = prefs;
        _adb = adb;
        _activeSerial = activeSerial;
        InitializeComponent();

        var s = new AppStrings(prefs.Language);
        FlowDirection = s.IsArabic ? FlowDirection.RightToLeft : FlowDirection.LeftToRight;
        TabVideoItem.Header = s.TabVideo;
        TabMouseItem.Header = s.TabMouse;
        TabAudioItem.Header = s.TabAudio;
        TabGeneralItem.Header = s.TabGeneral;
        BtnTestMic.Content = s.TestAndroidMic;
        BtnSave.Content = s.SaveAndApply;
        BtnCancel.Content = s.Cancel;

        LoadAudioDevices();
        LoadValues();
        _loading = false;
        UpdateLabels();
    }

    private void LoadAudioDevices()
    {
        try
        {
            CmbMicDevices.ItemsSource = PcMicBridge.ListCaptureDevices();
            CmbPassthrough.ItemsSource = PcMicBridge.ListRenderDevices();
        }
        catch { }
    }

    private void LoadValues()
    {
        SelectByTag(CmbResolution, _prefs.Stream.MaxSize.ToString());
        SelectByTag(CmbMaxFps, _prefs.Stream.MaxFps.ToString());
        SldBitrate.Value = _prefs.Stream.VideoBitRateMbps;
        SelectByTag(CmbFitMode, _prefs.Stream.ViewportFit.ToString());
        ChkTurnScreenOff.IsChecked = _prefs.Stream.TurnScreenOff;
        ChkStayAwake.IsChecked = _prefs.Stream.StayAwake;
        ChkShowTouches.IsChecked = _prefs.Stream.ShowTouches;

        SldSensX.Value = _prefs.Mouse.SensitivityX;
        SldSensY.Value = _prefs.Mouse.SensitivityY;
        SldAds.Value = _prefs.Mouse.AdsMultiplier;
        SelectByTag(CmbAimKey, _prefs.Mouse.AimToggleKey);
        ChkInvertY.IsChecked = _prefs.Mouse.InvertY;
        ChkShowCrosshair.IsChecked = _prefs.ShowCrosshair;
        ChkShowHud.IsChecked = _prefs.ShowHudOverlay;

        ChkGameAudio.IsChecked = _prefs.Audio.GameAudioEnabled;
        SldGameVol.Value = _prefs.Audio.GameVolume;
        ChkMicEnabled.IsChecked = _prefs.Mic.Enabled;
        SelectByTag(CmbMicRate, _prefs.Mic.SampleRate.ToString());
        SldMicGain.Value = _prefs.Mic.Gain;
        SldNoiseGate.Value = _prefs.Mic.NoiseGateDb;
        ChkPtt.IsChecked = _prefs.Mic.PushToTalk;

        if (CmbMicDevices.ItemsSource is IEnumerable<AudioDeviceOption> caps)
            CmbMicDevices.SelectedItem = caps.FirstOrDefault(d => d.Index == _prefs.Mic.InputDeviceIndex) ?? caps.FirstOrDefault();

        if (CmbPassthrough.ItemsSource is IEnumerable<AudioDeviceOption> outs)
            CmbPassthrough.SelectedItem = outs.FirstOrDefault(d => d.Index == _prefs.Mic.PassthroughOutputDeviceNumber) ?? outs.FirstOrDefault();

        SelectByTag(CmbLanguage, _prefs.Language);
    }

    private void OnSliderChanged(object sender, RoutedPropertyChangedEventArgs<double> e)
    {
        if (!_loading) UpdateLabels();
    }

    private void UpdateLabels()
    {
        TxtBitrateVal.Text = $"{(int)SldBitrate.Value}";
        TxtSensX.Text = $"{SldSensX.Value:F2}";
        TxtSensY.Text = $"{SldSensY.Value:F2}";
        TxtAds.Text = $"{SldAds.Value:F2}";
        TxtGameVol.Text = $"{(int)(SldGameVol.Value * 100)}%";
        TxtMicGain.Text = $"{SldMicGain.Value:F1}x";
        TxtNoiseGate.Text = $"{(int)SldNoiseGate.Value} dB";
    }

    private async void OnTestMicClick(object sender, RoutedEventArgs e)
    {
        if (string.IsNullOrWhiteSpace(_activeSerial))
        {
            var devices = await _adb.ListDevicesAsync();
            if (devices.Count == 0)
            {
                TxtMicTestResult.Text = "No Android device connected.";
                return;
            }
            await RunSelfTestOnSerialAsync(devices[0].Serial);
            return;
        }
        await RunSelfTestOnSerialAsync(_activeSerial);
    }

    private async Task RunSelfTestOnSerialAsync(string serial)
    {
        BtnTestMic.IsEnabled = false;
        TxtMicTestResult.Text = "Running Android AudioPolicy injection test...";
        try
        {
            string jar = Path.Combine(AppContext.BaseDirectory, "resources", "wasd-mic-server.jar");
            int rate = GetSelectedInt(CmbMicRate, 16000);
            string res = await PcMicBridge.RunAndroidSelfTestAsync(_adb, jar, serial, rate);
            TxtMicTestResult.Text = res;
        }
        catch (Exception ex)
        {
            TxtMicTestResult.Text = ex.Message;
        }
        finally
        {
            BtnTestMic.IsEnabled = true;
        }
    }

    private void OnSaveClick(object sender, RoutedEventArgs e)
    {
        _prefs.Stream.MaxSize = GetSelectedInt(CmbResolution, 1280);
        _prefs.Stream.MaxFps = GetSelectedInt(CmbMaxFps, 60);
        _prefs.Stream.VideoBitRateMbps = (int)SldBitrate.Value;
        _prefs.Stream.ViewportFit = GetSelectedTag(CmbFitMode) == "Fill" ? ViewportFitMode.Fill : ViewportFitMode.Fit;
        _prefs.Stream.TurnScreenOff = ChkTurnScreenOff.IsChecked == true;
        _prefs.Stream.StayAwake = ChkStayAwake.IsChecked == true;
        _prefs.Stream.ShowTouches = ChkShowTouches.IsChecked == true;

        _prefs.Mouse.SensitivityX = Math.Round(SldSensX.Value, 2);
        _prefs.Mouse.SensitivityY = Math.Round(SldSensY.Value, 2);
        _prefs.Mouse.AdsMultiplier = Math.Round(SldAds.Value, 2);
        _prefs.Mouse.AimToggleKey = GetSelectedTag(CmbAimKey) ?? "LeftCtrl";
        _prefs.Mouse.InvertY = ChkInvertY.IsChecked == true;
        _prefs.ShowCrosshair = ChkShowCrosshair.IsChecked == true;
        _prefs.ShowHudOverlay = ChkShowHud.IsChecked == true;

        _prefs.Audio.GameAudioEnabled = ChkGameAudio.IsChecked == true;
        _prefs.Audio.GameVolume = (float)SldGameVol.Value;
        _prefs.Mic.Enabled = ChkMicEnabled.IsChecked == true;
        _prefs.Mic.SampleRate = GetSelectedInt(CmbMicRate, 16000);
        _prefs.Mic.Gain = (float)Math.Round(SldMicGain.Value, 2);
        _prefs.Mic.NoiseGateDb = (float)SldNoiseGate.Value;
        _prefs.Mic.PushToTalk = ChkPtt.IsChecked == true;
        if (CmbMicDevices.SelectedItem is AudioDeviceOption micOpt)
            _prefs.Mic.InputDeviceIndex = micOpt.Index;
        if (CmbPassthrough.SelectedItem is AudioDeviceOption outOpt)
            _prefs.Mic.PassthroughOutputDeviceNumber = outOpt.Index;

        _prefs.Language = GetSelectedTag(CmbLanguage) ?? "ar";

        DialogResult = true;
        Close();
    }

    private void OnCancelClick(object sender, RoutedEventArgs e)
    {
        DialogResult = false;
        Close();
    }

    private static void SelectByTag(ComboBox box, string tag)
    {
        foreach (var item in box.Items.OfType<ComboBoxItem>())
        {
            if (string.Equals(item.Tag?.ToString(), tag, StringComparison.OrdinalIgnoreCase))
            {
                box.SelectedItem = item;
                return;
            }
        }
        if (box.Items.Count > 0) box.SelectedIndex = 0;
    }

    private static string? GetSelectedTag(ComboBox box) =>
        (box.SelectedItem as ComboBoxItem)?.Tag?.ToString();

    private static int GetSelectedInt(ComboBox box, int fallback) =>
        int.TryParse(GetSelectedTag(box), out int v) ? v : fallback;
}
