using System.Text.Json.Serialization;

namespace NovaBar.Models;

public enum BarPosition
{
    Bottom,
    Top
}

public enum BarWidthMode
{
    FullWidth,
    FloatingCustom,
    AutoFit
}

public enum BackdropStyle
{
    TranslucentGlass,
    AcrylicBlur,
    BlurBehind,
    Solid
}

public enum IndicatorStyle
{
    Pill,
    Underline,
    Dot,
    BackgroundGlow
}

public enum AppRuleAction
{
    HideTaskbar,
    ExcludeFromTaskbar,
    AlwaysShowTaskbar
}

public class PinnedAppEntry
{
    public string Name { get; set; } = string.Empty;
    public string ExecutablePath { get; set; } = string.Empty;
    public string Arguments { get; set; } = string.Empty;
    public string WorkingDirectory { get; set; } = string.Empty;
    public string? CustomIconPath { get; set; }
    public bool FromWindowsSync { get; set; } = false;
}

public class AppRuleEntry
{
    public string ProcessName { get; set; } = string.Empty;
    public AppRuleAction Action { get; set; } = AppRuleAction.HideTaskbar;
    public bool Enabled { get; set; } = true;
}

public class HotkeyBinding
{
    public string Action { get; set; } = string.Empty;
    public bool Ctrl { get; set; }
    public bool Alt { get; set; }
    public bool Shift { get; set; }
    public bool Win { get; set; }
    public string Key { get; set; } = string.Empty;
    public bool Enabled { get; set; } = true;

    public string FormatDisplay()
    {
        var parts = new List<string>();
        if (Ctrl) parts.Add("Ctrl");
        if (Alt) parts.Add("Alt");
        if (Shift) parts.Add("Shift");
        if (Win) parts.Add("Win");
        if (!string.IsNullOrWhiteSpace(Key)) parts.Add(Key.ToUpperInvariant());
        return parts.Count > 0 ? string.Join("+", parts) : "Atanmadı";
    }
}

public class TaskbarConfig
{
    // Core Windows Replacement
    public bool HideNativeTaskbar { get; set; } = true;
    public bool ReserveScreenSpace { get; set; } = true;
    public bool RunAtStartup { get; set; } = false;
    public bool ShowOnAllMonitors { get; set; } = true;
    public string TargetMonitorDevice { get; set; } = "Primary";

    // Geometry & Layout
    public BarPosition Position { get; set; } = BarPosition.Bottom;
    public BarWidthMode WidthMode { get; set; } = BarWidthMode.FloatingCustom;
    public double CustomWidthPercent { get; set; } = 96.0;
    public double BarHeight { get; set; } = 48.0;
    public double HorizontalMargin { get; set; } = 12.0;
    public double VerticalMargin { get; set; } = 8.0;
    public double CornerRadius { get; set; } = 14.0;
    public double ContentPaddingHorizontal { get; set; } = 10.0;
    public double ModuleSpacing { get; set; } = 8.0;

    // Auto-Hide & Behavior
    public bool AutoHide { get; set; } = false;
    public int AutoHideDelayMs { get; set; } = 450;
    public double HomeIndicatorWidth { get; set; } = 136.0;
    public bool HideOnFullscreen { get; set; } = true;
    public bool EnableGameFreezeMode { get; set; } = true;
    public double AnimationDurationMs { get; set; } = 180.0;

    // Separate Floating Media Panel (to the right of the dock bar)
    public bool ShowFloatingMediaPanel { get; set; } = true;
    public bool MediaPanelOnlyWhenPlaying { get; set; } = false;
    public double MediaPanelWidth { get; set; } = 248.0;

    // iOS Control Center Customization
    public double ControlCenterWidth { get; set; } = 372.0;
    public double ControlCenterCornerRadius { get; set; } = 22.0;
    public bool CcShowConnectivity { get; set; } = true;
    public bool CcShowMedia { get; set; } = true;
    public bool CcShowQuickActions { get; set; } = true;
    public bool CcShowVolume { get; set; } = true;
    public bool CcShowBrightness { get; set; } = true;
    public bool CcShowSystemStats { get; set; } = true;
    public bool CcShowFooterShortcuts { get; set; } = true;

    // Appearance & Theme
    public string ActiveThemePreset { get; set; } = "Liquid Glass";
    public BackdropStyle Backdrop { get; set; } = BackdropStyle.TranslucentGlass;
    public bool EnableLiquidGlass { get; set; } = true;
    public double GlassSheenIntensity { get; set; } = 0.35;
    public string BackgroundColorHex { get; set; } = "#131824";
    public double BackgroundOpacity { get; set; } = 0.72;
    public string BorderColorHex { get; set; } = "#48FFFFFF";
    public double BorderThickness { get; set; } = 1.0;
    public string AccentColorHex { get; set; } = "#58A6FF";
    public string TextColorHex { get; set; } = "#F5F8FF";
    public string MutedTextColorHex { get; set; } = "#A7B4CC";
    public string HoverColorHex { get; set; } = "#24FFFFFF";
    public string ActiveItemBackgroundHex { get; set; } = "#2EFFFFFF";
    public string FontFamilyName { get; set; } = "Segoe UI Variable";
    public double FontSize { get; set; } = 12.5;

    // Taskbar Items Customization
    public bool CombinePinnedAndRunning { get; set; } = true;
    public bool GroupSameAppWindows { get; set; } = true;
    public double IconSize { get; set; } = 24.0;
    public double ItemHeight { get; set; } = 36.0;
    public double ItemSpacing { get; set; } = 4.0;
    public double ItemCornerRadius { get; set; } = 9.0;
    public bool ShowWindowTitles { get; set; } = false;
    public double MaxTitleWidth { get; set; } = 120.0;
    public IndicatorStyle ActiveIndicator { get; set; } = IndicatorStyle.Pill;
    public bool MiddleClickOpensNewInstance { get; set; } = true;
    public bool HoverScaleAnimation { get; set; } = true;
    public bool ShowDockTooltips { get; set; } = false;
    public bool EnableWindowGenieAnimation { get; set; } = true;

    // Clock Customization
    public string ClockFormat { get; set; } = "HH:mm";
    public bool ShowDate { get; set; } = true;
    public string DateFormat { get; set; } = "dd.MM.yyyy";
    public bool ShowSeconds { get; set; } = false;

    // Start Button Customization
    public string StartButtonLabel { get; set; } = "";
    public string StartButtonIconGlyph { get; set; } = "\uE700"; // Modern grid / start icon fallback

    // Widgets & Layout Zones
    public List<WidgetConfig> Widgets { get; set; } = CreateDefaultWidgets();

    // Pinned Applications
    public bool HasImportedWindowsPins { get; set; } = false;
    public List<PinnedAppEntry> PinnedApps { get; set; } = new();

    // App-Specific Rules
    public List<AppRuleEntry> AppRules { get; set; } = new()
    {
        new AppRuleEntry { ProcessName = "cs2", Action = AppRuleAction.HideTaskbar, Enabled = true },
        new AppRuleEntry { ProcessName = "VALORANT-Win64-Shipping", Action = AppRuleAction.HideTaskbar, Enabled = true }
    };

    // Global Hotkeys
    public List<HotkeyBinding> Hotkeys { get; set; } = CreateDefaultHotkeys();

    [JsonIgnore]
    public string EffectiveClockFormat => ShowSeconds && !ClockFormat.Contains("ss") ? ClockFormat + ":ss" : ClockFormat;

    public static List<WidgetConfig> CreateDefaultWidgets() => new()
    {
        new WidgetConfig { Id = WidgetIds.StartButton, DisplayName = "Başlat Butonu", Zone = TaskbarZone.Left, Order = 0, IsEnabled = true },
        new WidgetConfig { Id = WidgetIds.TaskItems, DisplayName = "Uygulamalar (Birleşik)", Zone = TaskbarZone.Center, Order = 0, IsEnabled = true },
        new WidgetConfig { Id = WidgetIds.PinnedApps, DisplayName = "Sabit Uygulamalar (Ayrı)", Zone = TaskbarZone.Left, Order = 1, IsEnabled = false },
        new WidgetConfig { Id = WidgetIds.RunningApps, DisplayName = "Açık Pencereler (Ayrı)", Zone = TaskbarZone.Center, Order = 1, IsEnabled = false },
        new WidgetConfig { Id = WidgetIds.SystemTray, DisplayName = "Arka Plan Uygulamaları (^)", Zone = TaskbarZone.Right, Order = 0, IsEnabled = true },
        new WidgetConfig { Id = WidgetIds.SystemVolume, DisplayName = "Ses Kontrolü", Zone = TaskbarZone.Right, Order = 1, IsEnabled = true },
        new WidgetConfig { Id = WidgetIds.NetworkStatus, DisplayName = "Ağ Durumu", Zone = TaskbarZone.Right, Order = 2, IsEnabled = true },
        new WidgetConfig { Id = WidgetIds.BatteryStatus, DisplayName = "Pil Durumu", Zone = TaskbarZone.Right, Order = 3, IsEnabled = true },
        new WidgetConfig { Id = WidgetIds.ControlCenter, DisplayName = "Kontrol Merkezi (iOS Panel)", Zone = TaskbarZone.Right, Order = 4, IsEnabled = true },
        new WidgetConfig { Id = WidgetIds.Clock, DisplayName = "Saat ve Tarih", Zone = TaskbarZone.Right, Order = 5, IsEnabled = true },
        new WidgetConfig { Id = WidgetIds.SettingsButton, DisplayName = "Ayarlar Butonu", Zone = TaskbarZone.Right, Order = 6, IsEnabled = true },
        new WidgetConfig { Id = WidgetIds.ShowDesktop, DisplayName = "Masaüstünü Göster", Zone = TaskbarZone.Right, Order = 7, IsEnabled = true }
    };

    public static List<HotkeyBinding> CreateDefaultHotkeys() => new()
    {
        new HotkeyBinding { Action = "ToggleBar", Ctrl = true, Alt = true, Shift = false, Win = false, Key = "B", Enabled = true },
        new HotkeyBinding { Action = "OpenSettings", Ctrl = true, Alt = true, Shift = false, Win = false, Key = "N", Enabled = true },
        new HotkeyBinding { Action = "RestoreWindowsTaskbar", Ctrl = true, Alt = true, Shift = true, Win = false, Key = "T", Enabled = true }
    };
}
