namespace WASDPlus.App.Localization;

public sealed class AppStrings
{
    public bool IsArabic { get; }

    public AppStrings(string language)
    {
        IsArabic = string.Equals(language, "ar", StringComparison.OrdinalIgnoreCase);
    }

    public string AppTitle => IsArabic ? "WASD+ Pro — منصة اللعب الاحترافية" : "WASD+ Pro — Esports Gaming Bridge";
    public string Subtitle => IsArabic ? "بث عتادي D3D11VA • ماوس Raw Input • مايك الكمبيوتر عبر WASAPI" : "Zero-Copy D3D11VA • Raw Input Mouse • WASAPI PC Mic";
    public string ConnectedDevices => IsArabic ? "الأجهزة المتصلة" : "Connected Devices";
    public string Refresh => IsArabic ? "تحديث" : "Refresh";
    public string EnableWifi => IsArabic ? "تفعيل Wi-Fi" : "Enable Wi-Fi";
    public string GameProfile => IsArabic ? "بروفايل اللعبة" : "Game Profile";
    public string LaunchGame => IsArabic ? "ابدأ اللعب الآن" : "Launch Game";
    public string Connecting => IsArabic ? "جارٍ الاتصال..." : "Connecting...";
    public string NoDevicesHint => IsArabic
        ? "وصّل موبايلك بكابل USB وفعّل تصحيح أخطاء USB (USB Debugging) ثم اضغط تحديث."
        : "Connect your Android device via USB with USB Debugging enabled, then click Refresh.";
    public string Disconnect => IsArabic ? "إنهاء" : "Disconnect";
    public string HideKeys => IsArabic ? "إخفاء الأزرار (F8)" : "Hide Keys (F8)";
    public string ShowKeys => IsArabic ? "إظهار الأزرار (F8)" : "Show Keys (F8)";
    public string EditKeymap => IsArabic ? "تعديل الأزرار" : "Keymap Studio";
    public string SaveKeymap => IsArabic ? "حفظ الأزرار" : "Save Keymap";
    public string ScreenOff => IsArabic ? "إطفاء شاشة الموبايل" : "Phone Screen Off";
    public string Settings => IsArabic ? "الإعدادات" : "Settings";
    public string Fullscreen => IsArabic ? "ملء الشاشة (F11)" : "Fullscreen (F11)";
    public string MicActive => IsArabic ? "مايك PC نشط" : "PC Mic Live";
    public string MicMuted => IsArabic ? "مايك صامت" : "Mic Muted";
    public string AimLockedHint => IsArabic ? "التصويب مقفول — اضغط Ctrl للتحرير" : "Aim Locked — Press Ctrl to unlock";
    public string AimUnlockedHint => IsArabic ? "اضغط Ctrl لقفل الماوس للتصويب" : "Press Ctrl to lock mouse aim";
    public string TabVideo => IsArabic ? "الفيديو والأداء" : "Video & Performance";
    public string TabMouse => IsArabic ? "الماوس والتحكم" : "Mouse & Controls";
    public string TabAudio => IsArabic ? "الصوت ومايك الكمبيوتر" : "Audio & PC Mic";
    public string TabGeneral => IsArabic ? "عام" : "General";
    public string TestAndroidMic => IsArabic ? "اختبار مايك الأندرويد الآن" : "Test Android Mic Now";
    public string SaveAndApply => IsArabic ? "حفظ وتطبيق" : "Save & Apply";
    public string Cancel => IsArabic ? "إلغاء" : "Cancel";
}
