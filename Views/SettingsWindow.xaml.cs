using System.Diagnostics;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Forms;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using NovaBar.Models;
using NovaBar.Services;
using Color = System.Windows.Media.Color;
using ColorConverter = System.Windows.Media.ColorConverter;
using Fonts = System.Windows.Media.Fonts;
using MessageBox = System.Windows.MessageBox;
using OpenFileDialog = Microsoft.Win32.OpenFileDialog;
using SaveFileDialog = Microsoft.Win32.SaveFileDialog;

namespace NovaBar.Views;

public partial class SettingsWindow : Window
{
    private sealed record SelectOption<T>(T Key, string Value)
    {
        public override string ToString() => Value;
    }

    private readonly ConfigService _configService;
    private readonly NativeTaskbarService _nativeTaskbarService;
    private readonly System.Windows.Threading.DispatcherTimer _sliderApplyTimer;
    private bool _loading = true;

    public SettingsWindow(ConfigService configService, NativeTaskbarService nativeTaskbarService)
    {
        _loading = true;
        InitializeComponent();
        _configService = configService;
        _nativeTaskbarService = nativeTaskbarService;

        _sliderApplyTimer = new System.Windows.Threading.DispatcherTimer
        {
            Interval = TimeSpan.FromMilliseconds(45)
        };
        _sliderApplyTimer.Tick += (_, _) =>
        {
            _sliderApplyTimer.Stop();
            ApplyUIToConfigAndSave();
        };

        Closed += (_, _) =>
        {
            if (_sliderApplyTimer.IsEnabled)
            {
                _sliderApplyTimer.Stop();
                ApplyUIToConfigAndSave();
            }
        };

        PopulateStaticDropdowns();
        LoadFromConfig();

        Loaded += (_, _) =>
        {
            ThemeHelper.AnimateSmoothPopIn(WindowRootBorder, SettingsTranslate, SettingsScale, 14, 210);
        };
    }

    private void Header_DragMove(object sender, MouseButtonEventArgs e)
    {
        if (e.ButtonState == MouseButtonState.Pressed)
        {
            DragMove();
        }
    }

    private void Minimize_Click(object sender, RoutedEventArgs e) => WindowState = WindowState.Minimized;

    private void NavItem_Checked(object sender, RoutedEventArgs e)
    {
        if (PagesHost == null) return;

        UIElement? target = null;
        if (ReferenceEquals(sender, NavGeneral)) target = PageGeneral;
        else if (ReferenceEquals(sender, NavAppearance)) target = PageAppearance;
        else if (ReferenceEquals(sender, NavControlCenter)) target = PageControlCenter;
        else if (ReferenceEquals(sender, NavItems)) target = PageItems;
        else if (ReferenceEquals(sender, NavWidgets)) target = PageWidgets;
        else if (ReferenceEquals(sender, NavRules)) target = PageRules;

        foreach (UIElement page in new UIElement[] { PageGeneral, PageAppearance, PageControlCenter, PageItems, PageWidgets, PageRules })
        {
            page.Visibility = ReferenceEquals(page, target) ? Visibility.Visible : Visibility.Collapsed;
        }

        if (target != null)
        {
            target.BeginAnimation(OpacityProperty, new DoubleAnimation(0.25, 1.0, TimeSpan.FromMilliseconds(160))
            {
                EasingFunction = new QuadraticEase { EasingMode = EasingMode.EaseOut }
            });
        }
    }

    private void PopulateStaticDropdowns()
    {
        _loading = true;

        CmbMonitor.Items.Clear();
        CmbMonitor.Items.Add("Primary");
        foreach (var scr in Screen.AllScreens) CmbMonitor.Items.Add(scr.DeviceName);

        CmbPosition.ItemsSource = new[]
        {
            new SelectOption<BarPosition>(BarPosition.Bottom, "Alt (Bottom)"),
            new SelectOption<BarPosition>(BarPosition.Top, "Üst (Top)")
        };
        CmbPosition.DisplayMemberPath = "Value";
        CmbPosition.SelectedValuePath = "Key";

        CmbWidthMode.ItemsSource = new[]
        {
            new SelectOption<BarWidthMode>(BarWidthMode.AutoFit, "İçeriğe Göre Otomatik (Dock)"),
            new SelectOption<BarWidthMode>(BarWidthMode.FloatingCustom, "Yüzen Çubuk (Özel Genişlik %)"),
            new SelectOption<BarWidthMode>(BarWidthMode.FullWidth, "Tam Genişlik (Docked)")
        };
        CmbWidthMode.DisplayMemberPath = "Value";
        CmbWidthMode.SelectedValuePath = "Key";

        CmbBackdrop.ItemsSource = new[]
        {
            new SelectOption<BackdropStyle>(BackdropStyle.TranslucentGlass, "Liquid Glass (En Hafif & Akıcı)"),
            new SelectOption<BackdropStyle>(BackdropStyle.AcrylicBlur, "Acrylic Cam Bulanıklık"),
            new SelectOption<BackdropStyle>(BackdropStyle.BlurBehind, "Standart Bulanıklık (Blur)"),
            new SelectOption<BackdropStyle>(BackdropStyle.Solid, "Düz Opak Renk")
        };
        CmbBackdrop.DisplayMemberPath = "Value";
        CmbBackdrop.SelectedValuePath = "Key";

        CmbIndicator.ItemsSource = new[]
        {
            new SelectOption<IndicatorStyle>(IndicatorStyle.Pill, "Kapsül Çizgi (Win11)"),
            new SelectOption<IndicatorStyle>(IndicatorStyle.Underline, "Tam Alt Çizgi"),
            new SelectOption<IndicatorStyle>(IndicatorStyle.Dot, "Nokta (macOS)"),
            new SelectOption<IndicatorStyle>(IndicatorStyle.BackgroundGlow, "Renkli Arka Plan Vurgusu")
        };
        CmbIndicator.DisplayMemberPath = "Value";
        CmbIndicator.SelectedValuePath = "Key";

        CmbWidgetZone.ItemsSource = new[]
        {
            new SelectOption<TaskbarZone>(TaskbarZone.Left, "Sol"),
            new SelectOption<TaskbarZone>(TaskbarZone.Center, "Orta"),
            new SelectOption<TaskbarZone>(TaskbarZone.Right, "Sağ")
        };
        CmbWidgetZone.DisplayMemberPath = "Value";
        CmbWidgetZone.SelectedValuePath = "Key";

        CmbNewRuleAction.ItemsSource = new[]
        {
            new SelectOption<AppRuleAction>(AppRuleAction.HideTaskbar, "Çubuğu Gizle"),
            new SelectOption<AppRuleAction>(AppRuleAction.ExcludeFromTaskbar, "Çubukta Gösterme"),
            new SelectOption<AppRuleAction>(AppRuleAction.AlwaysShowTaskbar, "Her Zaman Göster")
        };
        CmbNewRuleAction.DisplayMemberPath = "Value";
        CmbNewRuleAction.SelectedValuePath = "Key";
        CmbNewRuleAction.SelectedIndex = 0;

        var fonts = Fonts.SystemFontFamilies.Select(f => f.Source).OrderBy(n => n).ToList();
        if (!fonts.Contains("Segoe UI Variable")) fonts.Insert(0, "Segoe UI Variable");
        CmbFontFamily.ItemsSource = fonts;

        _loading = false;
    }

    private void LoadFromConfig()
    {
        _loading = true;
        var c = _configService.Current;

        // Page 1: General
        ChkHideNative.IsChecked = c.HideNativeTaskbar;
        ChkReserveSpace.IsChecked = c.ReserveScreenSpace;
        ChkStartup.IsChecked = c.RunAtStartup;
        ChkAllMonitors.IsChecked = c.ShowOnAllMonitors;
        CmbMonitor.SelectedItem = CmbMonitor.Items.Contains(c.TargetMonitorDevice) ? c.TargetMonitorDevice : "Primary";

        ChkFloatingMedia.IsChecked = c.ShowFloatingMediaPanel;
        ChkMediaOnlyPlaying.IsChecked = c.MediaPanelOnlyWhenPlaying;
        SldMediaPanelW.Value = c.MediaPanelWidth;

        CmbPosition.SelectedValue = c.Position;
        CmbWidthMode.SelectedValue = c.WidthMode;
        SldWidthPct.Value = c.CustomWidthPercent;
        SldBarHeight.Value = c.BarHeight;
        SldCornerRadius.Value = c.CornerRadius;
        SldVMargin.Value = c.VerticalMargin;
        SldHMargin.Value = c.HorizontalMargin;
        SldInnerPad.Value = c.ContentPaddingHorizontal;
        SldModuleSpacing.Value = c.ModuleSpacing;

        ChkAutoHide.IsChecked = c.AutoHide;
        SldHomePillW.Value = c.HomeIndicatorWidth;
        SldAutoHideDelay.Value = c.AutoHideDelayMs;
        SldAnimMs.Value = c.AnimationDurationMs;

        // Page 2: Appearance
        ChkLiquidGlass.IsChecked = c.EnableLiquidGlass;
        SldGlassSheen.Value = c.GlassSheenIntensity;
        CmbBackdrop.SelectedValue = c.Backdrop;
        SldOpacity.Value = c.BackgroundOpacity;
        SldBorderThick.Value = c.BorderThickness;
        TxtBgHex.Text = c.BackgroundColorHex;
        TxtAccentHex.Text = c.AccentColorHex;
        TxtBorderHex.Text = c.BorderColorHex;
        TxtTextHex.Text = c.TextColorHex;
        TxtMutedHex.Text = c.MutedTextColorHex;
        CmbFontFamily.SelectedItem = c.FontFamilyName;
        SldFontSize.Value = c.FontSize;

        // Page 3: Control Center
        SldCcWidth.Value = c.ControlCenterWidth;
        SldCcRadius.Value = c.ControlCenterCornerRadius;
        ChkCcConn.IsChecked = c.CcShowConnectivity;
        ChkCcMedia.IsChecked = c.CcShowMedia;
        ChkCcQuick.IsChecked = c.CcShowQuickActions;
        ChkCcVol.IsChecked = c.CcShowVolume;
        ChkCcBright.IsChecked = c.CcShowBrightness;
        ChkCcStats.IsChecked = c.CcShowSystemStats;
        ChkCcFooter.IsChecked = c.CcShowFooterShortcuts;

        // Page 4: Items
        ChkGroupApps.IsChecked = c.GroupSameAppWindows;
        ChkShowTitles.IsChecked = c.ShowWindowTitles;
        ChkHoverScale.IsChecked = c.HoverScaleAnimation;
        ChkMiddleClickNew.IsChecked = c.MiddleClickOpensNewInstance;
        ChkShowDockTooltips.IsChecked = c.ShowDockTooltips;
        ChkWindowGenie.IsChecked = c.EnableWindowGenieAnimation;
        SldIconSize.Value = c.IconSize;
        SldItemHeight.Value = c.ItemHeight;
        SldItemSpacing.Value = c.ItemSpacing;
        SldItemRadius.Value = c.ItemCornerRadius;
        SldMaxTitleW.Value = c.MaxTitleWidth;
        CmbIndicator.SelectedValue = c.ActiveIndicator;
        TxtStartLabel.Text = c.StartButtonLabel;
        ChkShowSeconds.IsChecked = c.ShowSeconds;
        ChkShowDate.IsChecked = c.ShowDate;
        TxtClockFormat.Text = c.ClockFormat;
        TxtDateFormat.Text = c.DateFormat;

        // Page 6: Rules
        ChkHideFullscreen.IsChecked = c.HideOnFullscreen;
        ChkGameFreezeMode.IsChecked = c.EnableGameFreezeMode;

        RefreshSliderLabels();
        RefreshSwatches();
        RefreshWidgetList();
        RefreshRulesList();
        RefreshHotkeysList();

        _loading = false;
    }

    private void RefreshSliderLabels()
    {
        ValMediaPanelW.Text = $"{Math.Round(SldMediaPanelW.Value)} px";
        ValWidthPct.Text = $"{Math.Round(SldWidthPct.Value)}%";
        ValBarHeight.Text = $"{Math.Round(SldBarHeight.Value)} px";
        ValCornerRadius.Text = $"{Math.Round(SldCornerRadius.Value)} px";
        ValVMargin.Text = $"{Math.Round(SldVMargin.Value)} px";
        ValHMargin.Text = $"{Math.Round(SldHMargin.Value)} px";
        ValInnerPad.Text = $"{Math.Round(SldInnerPad.Value)} px";
        ValModuleSpacing.Text = $"{Math.Round(SldModuleSpacing.Value)} px";
        ValHomePillW.Text = $"{Math.Round(SldHomePillW.Value)} px";
        ValAutoHideDelay.Text = $"{Math.Round(SldAutoHideDelay.Value)} ms";
        ValAnimMs.Text = $"{Math.Round(SldAnimMs.Value)} ms";
        ValGlassSheen.Text = $"{Math.Round(SldGlassSheen.Value * 100)}%";
        ValOpacity.Text = $"{Math.Round(SldOpacity.Value * 100)}%";
        ValBorderThick.Text = $"{SldBorderThick.Value:0.0} px";
        ValFontSize.Text = $"{SldFontSize.Value:0.0}";
        ValCcWidth.Text = $"{Math.Round(SldCcWidth.Value)} px";
        ValCcRadius.Text = $"{Math.Round(SldCcRadius.Value)} px";
        ValIconSize.Text = $"{Math.Round(SldIconSize.Value)} px";
        ValItemHeight.Text = $"{Math.Round(SldItemHeight.Value)} px";
        ValItemSpacing.Text = $"{Math.Round(SldItemSpacing.Value)} px";
        ValItemRadius.Text = $"{Math.Round(SldItemRadius.Value)} px";
        ValMaxTitleW.Text = $"{Math.Round(SldMaxTitleW.Value)} px";
    }

    private void RefreshSwatches()
    {
        SwatchBg.Background = SafeBrush(TxtBgHex.Text);
        SwatchAccent.Background = SafeBrush(TxtAccentHex.Text);
        SwatchBorder.Background = SafeBrush(TxtBorderHex.Text);
        SwatchText.Background = SafeBrush(TxtTextHex.Text);
        SwatchMuted.Background = SafeBrush(TxtMutedHex.Text);
    }

    private void ApplyUIToConfigAndSave()
    {
        if (_loading) return;
        var c = _configService.Current;

        c.HideNativeTaskbar = ChkHideNative.IsChecked == true;
        c.ReserveScreenSpace = ChkReserveSpace.IsChecked == true;
        c.RunAtStartup = ChkStartup.IsChecked == true;
        c.ShowOnAllMonitors = ChkAllMonitors.IsChecked == true;
        c.TargetMonitorDevice = CmbMonitor.SelectedItem?.ToString() ?? "Primary";

        c.ShowFloatingMediaPanel = ChkFloatingMedia.IsChecked == true;
        c.MediaPanelOnlyWhenPlaying = ChkMediaOnlyPlaying.IsChecked == true;
        c.MediaPanelWidth = Math.Round(SldMediaPanelW.Value);

        if (CmbPosition.SelectedValue is BarPosition pos) c.Position = pos;
        if (CmbWidthMode.SelectedValue is BarWidthMode wm) c.WidthMode = wm;

        c.CustomWidthPercent = Math.Round(SldWidthPct.Value);
        c.BarHeight = Math.Round(SldBarHeight.Value);
        c.CornerRadius = Math.Round(SldCornerRadius.Value);
        c.VerticalMargin = Math.Round(SldVMargin.Value);
        c.HorizontalMargin = Math.Round(SldHMargin.Value);
        c.ContentPaddingHorizontal = Math.Round(SldInnerPad.Value);
        c.ModuleSpacing = Math.Round(SldModuleSpacing.Value);

        c.AutoHide = ChkAutoHide.IsChecked == true;
        c.HomeIndicatorWidth = Math.Round(SldHomePillW.Value);
        c.AutoHideDelayMs = (int)Math.Round(SldAutoHideDelay.Value);
        c.AnimationDurationMs = Math.Round(SldAnimMs.Value);

        c.EnableLiquidGlass = ChkLiquidGlass.IsChecked == true;
        c.GlassSheenIntensity = Math.Round(SldGlassSheen.Value, 2);
        if (CmbBackdrop.SelectedValue is BackdropStyle bd) c.Backdrop = bd;
        c.BackgroundOpacity = Math.Round(SldOpacity.Value, 2);
        c.BorderThickness = SldBorderThick.Value;
        c.BackgroundColorHex = TxtBgHex.Text.Trim();
        c.AccentColorHex = TxtAccentHex.Text.Trim();
        c.BorderColorHex = TxtBorderHex.Text.Trim();
        c.TextColorHex = TxtTextHex.Text.Trim();
        c.MutedTextColorHex = TxtMutedHex.Text.Trim();
        if (CmbFontFamily.SelectedItem is string font) c.FontFamilyName = font;
        c.FontSize = Math.Round(SldFontSize.Value, 1);

        c.ControlCenterWidth = Math.Round(SldCcWidth.Value);
        c.ControlCenterCornerRadius = Math.Round(SldCcRadius.Value);
        c.CcShowConnectivity = ChkCcConn.IsChecked == true;
        c.CcShowMedia = ChkCcMedia.IsChecked == true;
        c.CcShowQuickActions = ChkCcQuick.IsChecked == true;
        c.CcShowVolume = ChkCcVol.IsChecked == true;
        c.CcShowBrightness = ChkCcBright.IsChecked == true;
        c.CcShowSystemStats = ChkCcStats.IsChecked == true;
        c.CcShowFooterShortcuts = ChkCcFooter.IsChecked == true;

        c.GroupSameAppWindows = ChkGroupApps.IsChecked == true;
        c.ShowWindowTitles = ChkShowTitles.IsChecked == true;
        c.HoverScaleAnimation = ChkHoverScale.IsChecked == true;
        c.MiddleClickOpensNewInstance = ChkMiddleClickNew.IsChecked == true;
        c.ShowDockTooltips = ChkShowDockTooltips.IsChecked == true;
        c.EnableWindowGenieAnimation = ChkWindowGenie.IsChecked == true;
        c.IconSize = Math.Round(SldIconSize.Value);
        c.ItemHeight = Math.Round(SldItemHeight.Value);
        c.ItemSpacing = Math.Round(SldItemSpacing.Value);
        c.ItemCornerRadius = Math.Round(SldItemRadius.Value);
        c.MaxTitleWidth = Math.Round(SldMaxTitleW.Value);
        if (CmbIndicator.SelectedValue is IndicatorStyle ind) c.ActiveIndicator = ind;
        c.StartButtonLabel = TxtStartLabel.Text;
        c.ShowSeconds = ChkShowSeconds.IsChecked == true;
        c.ShowDate = ChkShowDate.IsChecked == true;
        c.ClockFormat = string.IsNullOrWhiteSpace(TxtClockFormat.Text) ? "HH:mm" : TxtClockFormat.Text.Trim();
        c.DateFormat = string.IsNullOrWhiteSpace(TxtDateFormat.Text) ? "dd.MM.yyyy" : TxtDateFormat.Text.Trim();

        c.HideOnFullscreen = ChkHideFullscreen.IsChecked == true;
        c.EnableGameFreezeMode = ChkGameFreezeMode.IsChecked == true;

        _configService.SaveAndNotify();
        TxtFooterStatus.Text = $"Kaydedildi ({DateTime.Now:HH:mm:ss})";
    }

    private void AnySettingChanged(object sender, RoutedEventArgs e)
    {
        if (_loading) return;
        ApplyUIToConfigAndSave();
    }

    private void AnySliderChanged(object sender, RoutedPropertyChangedEventArgs<double> e)
    {
        if (_loading) return;
        RefreshSliderLabels();
        _sliderApplyTimer.Stop();
        _sliderApplyTimer.Start();
    }

    private void AnyTextChanged(object sender, TextChangedEventArgs e)
    {
        if (_loading) return;
        ApplyUIToConfigAndSave();
    }

    private void ColorText_Changed(object sender, TextChangedEventArgs e)
    {
        if (_loading) return;
        RefreshSwatches();
        ApplyUIToConfigAndSave();
    }

    private void PickColor_Click(object sender, MouseButtonEventArgs e)
    {
        if (sender is not Border b || b.Tag is not string tag) return;

        using var dlg = new ColorDialog { FullOpen = true };
        if (dlg.ShowDialog() == System.Windows.Forms.DialogResult.OK)
        {
            var col = dlg.Color;
            string hex = $"#{col.R:X2}{col.G:X2}{col.B:X2}";
            switch (tag)
            {
                case "Bg": TxtBgHex.Text = hex; break;
                case "Accent": TxtAccentHex.Text = hex; break;
                case "Border": TxtBorderHex.Text = $"#55{col.R:X2}{col.G:X2}{col.B:X2}"; break;
                case "Text": TxtTextHex.Text = hex; break;
                case "Muted": TxtMutedHex.Text = hex; break;
            }
        }
    }

    private void Preset_Click(object sender, RoutedEventArgs e)
    {
        if (sender is System.Windows.Controls.Button btn && btn.Tag is string preset)
        {
            _configService.ApplyThemePreset(preset);
            LoadFromConfig();
            TxtFooterStatus.Text = $"Tema: {preset}";
        }
    }

    // Widget Layout
    private void RefreshWidgetList(string? reselectId = null)
    {
        var ordered = _configService.Current.Widgets
            .OrderBy(w => w.Zone)
            .ThenBy(w => w.Order)
            .ToList();
        _configService.Current.Widgets = ordered;

        LstWidgets.ItemsSource = null;
        LstWidgets.ItemsSource = ordered;

        if (!string.IsNullOrEmpty(reselectId))
        {
            var match = ordered.FirstOrDefault(w => w.Id == reselectId);
            if (match != null) LstWidgets.SelectedItem = match;
        }
    }

    private void LstWidgets_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (LstWidgets.SelectedItem is not WidgetConfig w) return;
        _loading = true;
        ChkWidgetEnabled.IsChecked = w.IsEnabled;
        CmbWidgetZone.SelectedValue = w.Zone;
        _loading = false;
    }

    private void WidgetEdit_Changed(object sender, RoutedEventArgs e)
    {
        if (_loading || LstWidgets.SelectedItem is not WidgetConfig w) return;
        w.IsEnabled = ChkWidgetEnabled.IsChecked == true;
        _configService.SaveAndNotify();
        RefreshWidgetList(w.Id);
    }

    private void WidgetZone_Changed(object sender, SelectionChangedEventArgs e)
    {
        if (_loading || LstWidgets.SelectedItem is not WidgetConfig w) return;
        if (CmbWidgetZone.SelectedValue is TaskbarZone z && w.Zone != z)
        {
            w.Zone = z;
            w.Order = _configService.Current.Widgets.Count(x => x.Zone == z);
            NormalizeWidgetOrders();
            _configService.SaveAndNotify();
            RefreshWidgetList(w.Id);
        }
    }

    private void WidgetUp_Click(object sender, RoutedEventArgs e)
    {
        if (LstWidgets.SelectedItem is not WidgetConfig w) return;
        var sameZone = _configService.Current.Widgets.Where(x => x.Zone == w.Zone).OrderBy(x => x.Order).ToList();
        int idx = sameZone.IndexOf(w);
        if (idx <= 0) return;
        (sameZone[idx - 1].Order, sameZone[idx].Order) = (sameZone[idx].Order, sameZone[idx - 1].Order);
        NormalizeWidgetOrders();
        _configService.SaveAndNotify();
        RefreshWidgetList(w.Id);
    }

    private void WidgetDown_Click(object sender, RoutedEventArgs e)
    {
        if (LstWidgets.SelectedItem is not WidgetConfig w) return;
        var sameZone = _configService.Current.Widgets.Where(x => x.Zone == w.Zone).OrderBy(x => x.Order).ToList();
        int idx = sameZone.IndexOf(w);
        if (idx < 0 || idx >= sameZone.Count - 1) return;
        (sameZone[idx + 1].Order, sameZone[idx].Order) = (sameZone[idx].Order, sameZone[idx + 1].Order);
        NormalizeWidgetOrders();
        _configService.SaveAndNotify();
        RefreshWidgetList(w.Id);
    }

    private void NormalizeWidgetOrders()
    {
        foreach (TaskbarZone z in new[] { TaskbarZone.Left, TaskbarZone.Center, TaskbarZone.Right })
        {
            var list = _configService.Current.Widgets.Where(x => x.Zone == z).OrderBy(x => x.Order).ToList();
            for (int i = 0; i < list.Count; i++) list[i].Order = i;
        }
    }

    // App Rules
    private void RefreshRulesList()
    {
        LstAppRules.ItemsSource = null;
        LstAppRules.ItemsSource = _configService.Current.AppRules;
    }

    private void AddAppRule_Click(object sender, RoutedEventArgs e)
    {
        string proc = WindowTrackerService.NormalizeProcessName(TxtNewRuleProcess.Text);
        if (string.IsNullOrWhiteSpace(proc)) return;

        var action = CmbNewRuleAction.SelectedValue is AppRuleAction a ? a : AppRuleAction.HideTaskbar;
        _configService.Current.AppRules.Add(new AppRuleEntry
        {
            ProcessName = proc,
            Action = action,
            Enabled = true
        });
        TxtNewRuleProcess.Text = string.Empty;
        _configService.SaveAndNotify();
        RefreshRulesList();
    }

    private void RemoveAppRule_Click(object sender, RoutedEventArgs e)
    {
        if (LstAppRules.SelectedItem is not AppRuleEntry rule) return;
        _configService.Current.AppRules.Remove(rule);
        _configService.SaveAndNotify();
        RefreshRulesList();
    }

    // Hotkeys
    private void RefreshHotkeysList(int selectIdx = -1)
    {
        LstHotkeys.Items.Clear();
        foreach (var hk in _configService.Current.Hotkeys)
        {
            string label = hk.Action switch
            {
                "ToggleBar" => "Görev Çubuğunu Gizle / Göster",
                "OpenSettings" => "NovaBar Ayarlarını Aç",
                "RestoreWindowsTaskbar" => "Acil: Windows Görev Çubuğunu Geri Getir",
                _ => hk.Action
            };
            LstHotkeys.Items.Add($"{label}   [{hk.FormatDisplay()}]");
        }
        if (selectIdx >= 0 && selectIdx < LstHotkeys.Items.Count)
        {
            LstHotkeys.SelectedIndex = selectIdx;
        }
    }

    private void LstHotkeys_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        int idx = LstHotkeys.SelectedIndex;
        if (idx < 0 || idx >= _configService.Current.Hotkeys.Count) return;
        var hk = _configService.Current.Hotkeys[idx];
        ChkHkCtrl.IsChecked = hk.Ctrl;
        ChkHkAlt.IsChecked = hk.Alt;
        ChkHkShift.IsChecked = hk.Shift;
        TxtHkKey.Text = hk.Key;
    }

    private void SaveHotkey_Click(object sender, RoutedEventArgs e)
    {
        int idx = LstHotkeys.SelectedIndex;
        if (idx < 0 || idx >= _configService.Current.Hotkeys.Count) return;
        var hk = _configService.Current.Hotkeys[idx];
        hk.Ctrl = ChkHkCtrl.IsChecked == true;
        hk.Alt = ChkHkAlt.IsChecked == true;
        hk.Shift = ChkHkShift.IsChecked == true;
        hk.Key = TxtHkKey.Text.Trim().ToUpperInvariant();
        _configService.SaveAndNotify();
        RefreshHotkeysList(idx);
        TxtFooterStatus.Text = $"Kısayol: {hk.FormatDisplay()}";
    }

    // Profile Backup
    private void ExportConfig_Click(object sender, RoutedEventArgs e)
    {
        var dlg = new SaveFileDialog
        {
            Title = "NovaBar Profilini Dışa Aktar",
            Filter = "JSON Dosyası (*.json)|*.json",
            FileName = "novabar-profile.json"
        };
        if (dlg.ShowDialog() == true)
        {
            _configService.ExportToFile(dlg.FileName);
            TxtFooterStatus.Text = "Profil dışa aktarıldı.";
        }
    }

    private void ImportConfig_Click(object sender, RoutedEventArgs e)
    {
        var dlg = new OpenFileDialog
        {
            Title = "NovaBar Profili İçe Aktar",
            Filter = "JSON Dosyası (*.json)|*.json"
        };
        if (dlg.ShowDialog() == true)
        {
            if (_configService.ImportFromFile(dlg.FileName))
            {
                LoadFromConfig();
                TxtFooterStatus.Text = "Profil içe aktarıldı.";
            }
            else
            {
                MessageBox.Show("Profil dosyası okunamadı.", "Hata", MessageBoxButton.OK, MessageBoxImage.Error);
            }
        }
    }

    private void OpenConfigFolder_Click(object sender, RoutedEventArgs e)
    {
        try
        {
            Directory.CreateDirectory(_configService.ConfigDirectory);
            Process.Start(new ProcessStartInfo("explorer.exe", _configService.ConfigDirectory) { UseShellExecute = true });
        }
        catch { }
    }

    private void ResetDefaults_Click(object sender, RoutedEventArgs e)
    {
        if (MessageBox.Show("Tüm görünüm ve düzen ayarları varsayılanlara sıfırlansın mı?", "NovaBar",
            MessageBoxButton.YesNo, MessageBoxImage.Question) == MessageBoxResult.Yes)
        {
            _configService.ResetToDefaults();
            LoadFromConfig();
            TxtFooterStatus.Text = "Ayarlar sıfırlandı.";
        }
    }

    private void RestoreWindowsTaskbar_Click(object sender, RoutedEventArgs e)
    {
        _configService.Current.HideNativeTaskbar = false;
        _nativeTaskbarService.RestoreWindowsTaskbar();
        _configService.SaveAndNotify();
        LoadFromConfig();
        TxtFooterStatus.Text = "Windows çubuğu geri getirildi.";
    }

    private void Close_Click(object sender, RoutedEventArgs e) => Close();

    private static SolidColorBrush SafeBrush(string hex)
    {
        try
        {
            var obj = ColorConverter.ConvertFromString(hex);
            if (obj is Color c) return new SolidColorBrush(c);
        }
        catch { }
        return new SolidColorBrush(Colors.Transparent);
    }
}
