using System.Windows;
using System.Windows.Forms;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Threading;
using NovaBar.Interop;
using NovaBar.Models;
using NovaBar.Services;
using Brush = System.Windows.Media.Brush;
using Brushes = System.Windows.Media.Brushes;
using Color = System.Windows.Media.Color;

namespace NovaBar.Views;

public partial class ControlCenterWindow : Window
{
    private readonly ConfigService _configService;
    private readonly ControlCenterService _ccService;
    private readonly SystemStatusService _statusService;
    private readonly MediaControlService _mediaService;
    private readonly Action _openSettingsAction;
    private readonly DispatcherTimer _metricsTimer;

    private bool _updatingSliders;
    private bool _isClosingAnimated;
    private IntPtr _hwnd;
    private DateTime _lastClosedUtc = DateTime.MinValue;

    public bool WasJustClosed => (DateTime.UtcNow - _lastClosedUtc).TotalMilliseconds < 320;

    public ControlCenterWindow(
        ConfigService configService,
        ControlCenterService ccService,
        SystemStatusService statusService,
        MediaControlService mediaService,
        Action openSettingsAction)
    {
        InitializeComponent();
        _configService = configService;
        _ccService = ccService;
        _statusService = statusService;
        _mediaService = mediaService;
        _openSettingsAction = openSettingsAction;

        _metricsTimer = new DispatcherTimer(DispatcherPriority.Background, Dispatcher)
        {
            Interval = TimeSpan.FromSeconds(1.2)
        };
        _metricsTimer.Tick += (_, _) =>
        {
            if (IsVisible)
            {
                _ccService.SampleCpuAndRam();
                SyncAllUI();
            }
        };

        SourceInitialized += (_, _) =>
        {
            _hwnd = new WindowInteropHelper(this).Handle;
            long exStyle = NativeMethods.GetWindowLongPtr(_hwnd, NativeMethods.GWL_EXSTYLE).ToInt64();
            exStyle |= NativeMethods.WS_EX_TOOLWINDOW;
            NativeMethods.SetWindowLongPtr(_hwnd, NativeMethods.GWL_EXSTYLE, new IntPtr(exStyle));
        };

        _ccService.PropertyChanged += OnBackendChanged;
        _statusService.PropertyChanged += OnBackendChanged;
        _mediaService.PropertyChanged += OnBackendChanged;
    }

    public async void ShowNearTaskbar(Screen screen, TaskbarConfig cfg, double? anchorCenterDipX = null)
    {
        _isClosingAnimated = false;
        ApplyTheme(cfg);
        SyncAllUI();

        _ccService.RefreshThemeState();
        _ccService.SampleCpuAndRam();
        _ = _ccService.RefreshRadiosAsync();
        _ = _mediaService.RefreshMediaStateAsync();

        var source = PresentationSource.FromVisual(this);
        double dpiX = source?.CompositionTarget?.TransformToDevice.M11 ?? 1.0;
        double dpiY = source?.CompositionTarget?.TransformToDevice.M22 ?? 1.0;

        double scrLeft = screen.Bounds.Left / dpiX;
        double scrTop = screen.Bounds.Top / dpiY;
        double scrW = screen.Bounds.Width / dpiX;
        double scrH = screen.Bounds.Height / dpiY;

        Opacity = 0;
        Show();
        UpdateLayout();

        double panelW = ActualWidth > 0 ? ActualWidth : Width;
        double panelH = ActualHeight > 0 ? ActualHeight : 440;

        double targetLeft = anchorCenterDipX.HasValue
            ? anchorCenterDipX.Value - panelW / 2.0
            : scrLeft + scrW - panelW - 14;
        Left = Math.Clamp(targetLeft, scrLeft + 8, Math.Max(scrLeft + 8, scrLeft + scrW - panelW - 8));

        double barOffset = cfg.BarHeight + cfg.VerticalMargin + 6;
        Top = cfg.Position == BarPosition.Top
            ? scrTop + barOffset
            : scrTop + scrH - barOffset - panelH;

        IntPtr targetHwnd = _hwnd;
        _ = Task.Run(() =>
        {
            _ccService.RefreshBrightness(targetHwnd);
            Dispatcher.BeginInvoke(SyncAllUI);
        });

        _metricsTimer.Start();
        Opacity = 1;
        Activate();

        double slideFromY = cfg.Position == BarPosition.Top ? -18 : 18;
        ThemeHelper.AnimateSmoothPopIn(PanelBorder, PanelTranslate, PanelScale, slideFromY, Math.Max(180, cfg.AnimationDurationMs + 40));

        await Task.Delay(350);
        if (IsVisible)
        {
            _ccService.SampleCpuAndRam();
            SyncAllUI();
        }
    }

    public void DismissAnimated()
    {
        if (!IsVisible || _isClosingAnimated) return;
        _isClosingAnimated = true;
        _lastClosedUtc = DateTime.UtcNow;
        _metricsTimer.Stop();

        var cfg = _configService.Current;
        double toY = cfg.Position == BarPosition.Top ? -14 : 14;
        ThemeHelper.AnimateSmoothPopOut(PanelBorder, PanelTranslate, PanelScale, toY, cfg.AnimationDurationMs, () =>
        {
            Hide();
            _isClosingAnimated = false;
        });
    }

    public void ApplyTheme(TaskbarConfig cfg)
    {
        Brush textBrush = ThemeHelper.ParseBrush(cfg.TextColorHex, Colors.White);
        Brush mutedBrush = ThemeHelper.ParseBrush(cfg.MutedTextColorHex, Color.FromRgb(167, 180, 204));
        Brush accentBrush = ThemeHelper.ParseBrush(cfg.AccentColorHex, Color.FromRgb(88, 166, 255));
        Brush cardBg = ThemeHelper.CreateGlassCardSurface(cfg, isActive: false);
        Brush cardBorder = ThemeHelper.CreateLiquidGlassRimBorder(cfg);

        Resources["ControlAccentBrush"] = accentBrush;

        Width = Math.Clamp(cfg.ControlCenterWidth, 320, 460);
        double ccRad = Math.Clamp(cfg.ControlCenterCornerRadius, 8, 30);
        PanelBorder.CornerRadius = new CornerRadius(ccRad);
        SheenOverlay.CornerRadius = new CornerRadius(Math.Max(0, ccRad - 1));

        PanelBorder.Background = ThemeHelper.CreateLiquidGlassSurface(cfg, opacityMultiplier: 1.12);
        PanelBorder.BorderBrush = cardBorder;
        SheenOverlay.Background = ThemeHelper.CreateSubtleGlassSheen(cfg);

        foreach (var card in new[] { CardConnectivity, CardMedia, CardSliders, CardSystem })
        {
            card.Background = cardBg;
            card.BorderBrush = ThemeHelper.FreezeBrush(Color.FromArgb(30, 255, 255, 255));
        }

        foreach (var tb in new[]
        {
            LblBluetooth, LblWifi, LblDarkMode, TxtMediaTitle, LblVolTitle, LblBrightTitle, LblCpu, LblRam,
            GlyphPrev, GlyphPlay, GlyphNext, GlyphVol, GlyphBright, GlyphFootBt, GlyphFootSound, GlyphFootLock, GlyphFootSettings,
            MediaFallbackGlyph
        })
        {
            tb.Foreground = textBrush;
        }

        foreach (var tb in new[] { SubBluetooth, SubWifi, SubDarkMode, TxtMediaArtist, TxtMediaSource, TxtVolPercent, TxtBrightPercent, TxtCpuVal, TxtRamVal })
        {
            tb.Foreground = mutedBrush;
        }

        BarCpuFill.Background = accentBrush;
        BarRamFill.Background = accentBrush;

        foreach (var foot in new[] { BtnFootBt, BtnFootSound, BtnFootLock, BtnFootSettings })
        {
            foot.Background = ThemeHelper.FreezeBrush(Color.FromArgb(18, 255, 255, 255));
        }

        ApplySectionVisibility(cfg);
        SyncAllUI();
    }

    private void ApplySectionVisibility(TaskbarConfig cfg)
    {
        bool showConn = cfg.CcShowConnectivity;
        bool showMedia = cfg.CcShowMedia;
        RowTopCards.Visibility = (showConn || showMedia) ? Visibility.Visible : Visibility.Collapsed;
        CardConnectivity.Visibility = showConn ? Visibility.Visible : Visibility.Collapsed;
        CardMedia.Visibility = showMedia ? Visibility.Visible : Visibility.Collapsed;
        ColConn.Width = showConn ? new GridLength(1, GridUnitType.Star) : new GridLength(0);
        ColTopGap.Width = (showConn && showMedia) ? new GridLength(10) : new GridLength(0);
        ColMedia.Width = showMedia ? new GridLength(1, GridUnitType.Star) : new GridLength(0);

        RowQuickActions.Visibility = cfg.CcShowQuickActions ? Visibility.Visible : Visibility.Collapsed;

        VolumeSection.Visibility = cfg.CcShowVolume ? Visibility.Visible : Visibility.Collapsed;
        bool showBright = cfg.CcShowBrightness && _ccService.IsBrightnessSupported;
        BrightnessSection.Visibility = showBright ? Visibility.Visible : Visibility.Collapsed;
        CardSliders.Visibility = (cfg.CcShowVolume || showBright) ? Visibility.Visible : Visibility.Collapsed;

        SystemMetricsRow.Visibility = cfg.CcShowSystemStats ? Visibility.Visible : Visibility.Collapsed;
        FooterShortcutsRow.Visibility = cfg.CcShowFooterShortcuts ? Visibility.Visible : Visibility.Collapsed;
        CardSystem.Visibility = (cfg.CcShowSystemStats || cfg.CcShowFooterShortcuts) ? Visibility.Visible : Visibility.Collapsed;
    }

    private void OnBackendChanged(object? sender, System.ComponentModel.PropertyChangedEventArgs e)
    {
        if (!IsVisible) return;
        if (!Dispatcher.CheckAccess())
        {
            Dispatcher.BeginInvoke(SyncAllUI);
            return;
        }
        SyncAllUI();
    }

    private void SyncAllUI()
    {
        var cfg = _configService.Current;
        Brush accentBrush = ThemeHelper.ParseBrush(cfg.AccentColorHex, Color.FromRgb(88, 166, 255));
        Brush inactiveIconBg = ThemeHelper.FreezeBrush(Color.FromArgb(32, 255, 255, 255));
        Brush textBrush = ThemeHelper.ParseBrush(cfg.TextColorHex, Colors.White);

        ApplySectionVisibility(cfg);

        IconBgBluetooth.Background = _ccService.IsBluetoothOn ? accentBrush : inactiveIconBg;
        IconBluetooth.Foreground = _ccService.IsBluetoothOn ? Brushes.White : textBrush;
        SubBluetooth.Text = _ccService.BluetoothSubtitle;

        bool netActive = _ccService.HasWifi ? _ccService.IsWifiOn : _statusService.IsOnline;
        IconBgWifi.Background = netActive ? accentBrush : inactiveIconBg;
        IconWifi.Foreground = netActive ? Brushes.White : textBrush;
        IconWifi.Text = _statusService.NetworkGlyph;
        SubWifi.Text = _ccService.HasWifi ? _ccService.WifiSubtitle : _statusService.NetworkTooltip;

        IconBgDarkMode.Background = _ccService.IsDarkMode ? accentBrush : inactiveIconBg;
        IconDarkMode.Foreground = _ccService.IsDarkMode ? Brushes.White : textBrush;
        SubDarkMode.Text = _ccService.IsDarkMode ? "Açık" : "Kapalı";

        StyleQuickTile(TileKeepAwake, GlyphKeepAwake, LblKeepAwake, _ccService.IsKeepAwake, cfg);
        StyleQuickTile(TileAutoHide, GlyphAutoHide, LblAutoHide, cfg.AutoHide, cfg);
        StyleQuickTile(TileScreenshot, GlyphScreenshot, LblScreenshot, false, cfg);

        TxtMediaTitle.Text = _mediaService.Title;
        TxtMediaArtist.Text = _mediaService.Artist;
        TxtMediaSource.Text = string.IsNullOrWhiteSpace(_mediaService.SourceApp) ? "Medya" : _mediaService.SourceApp;
        GlyphPlay.Text = _mediaService.IsPlaying ? "\uE769" : "\uE768";
        ImgAlbumArt.Source = _mediaService.AlbumArt;
        MediaFallbackGlyph.Visibility = _mediaService.AlbumArt == null ? Visibility.Visible : Visibility.Collapsed;

        _updatingSliders = true;
        SliderVolume.Value = _statusService.VolumePercent;
        TxtVolPercent.Text = _statusService.IsMuted ? "Sessiz" : $"{_statusService.VolumePercent}%";
        GlyphVol.Text = _statusService.VolumeGlyph;

        if (cfg.CcShowBrightness && _ccService.IsBrightnessSupported)
        {
            SliderBrightness.Value = _ccService.BrightnessPercent;
            TxtBrightPercent.Text = $"{_ccService.BrightnessPercent}%";
        }
        _updatingSliders = false;

        TxtCpuVal.Text = $"{_ccService.CpuPercent}%";
        TxtRamVal.Text = string.IsNullOrEmpty(_ccService.RamDetailText) ? $"{_ccService.RamPercent}%" : $"{_ccService.RamPercent}% ({_ccService.RamDetailText})";
        BarCpuFill.Width = Math.Max(4, (_ccService.CpuPercent / 100.0) * 140.0);
        BarRamFill.Width = Math.Max(4, (_ccService.RamPercent / 100.0) * 140.0);
    }

    private static void StyleQuickTile(System.Windows.Controls.Border tile, System.Windows.Controls.TextBlock glyph, System.Windows.Controls.TextBlock label, bool isActive, TaskbarConfig cfg)
    {
        tile.Background = ThemeHelper.CreateGlassCardSurface(cfg, isActive);
        tile.BorderBrush = ThemeHelper.FreezeBrush(isActive ? Color.FromArgb(110, 255, 255, 255) : Color.FromArgb(30, 255, 255, 255));
        Brush fg = isActive ? Brushes.White : ThemeHelper.ParseBrush(cfg.TextColorHex, Colors.White);
        glyph.Foreground = fg;
        label.Foreground = fg;
    }

    private async void TileBluetooth_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        await _ccService.ToggleBluetoothAsync();
        SyncAllUI();
    }

    private void TileBluetooth_RightClick(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        DismissAnimated();
        ControlCenterService.OpenWindowsSetting("ms-settings:bluetooth");
    }

    private async void TileWifi_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        await _ccService.ToggleWifiAsync();
        SyncAllUI();
    }

    private void TileWifi_RightClick(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        DismissAnimated();
        ControlCenterService.OpenWindowsSetting("ms-settings:network");
    }

    private void TileDarkMode_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        _ccService.ToggleWindowsDarkMode();
        SyncAllUI();
    }

    private void TileKeepAwake_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        _ccService.ToggleKeepAwake();
        SyncAllUI();
    }

    private void TileAutoHide_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        _configService.Current.AutoHide = !_configService.Current.AutoHide;
        _configService.SaveAndNotify();
        SyncAllUI();
    }

    private async void TileScreenshot_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        DismissAnimated();
        await Task.Delay(220);
        ControlCenterService.TakeScreenshot();
    }

    private async void BtnMediaPrev_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        await _mediaService.PreviousAsync();
    }

    private async void BtnMediaPlay_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        await _mediaService.PlayPauseAsync();
    }

    private async void BtnMediaNext_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        await _mediaService.NextAsync();
    }

    private void BtnMuteToggle_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        _statusService.ToggleMute();
        SyncAllUI();
    }

    private void SliderVolume_ValueChanged(object sender, RoutedPropertyChangedEventArgs<double> e)
    {
        if (_updatingSliders) return;
        int val = (int)Math.Round(e.NewValue);
        _statusService.SetVolume(val);
        TxtVolPercent.Text = $"{val}%";
        GlyphVol.Text = _statusService.VolumeGlyph;
    }

    private void SliderBrightness_ValueChanged(object sender, RoutedPropertyChangedEventArgs<double> e)
    {
        if (_updatingSliders) return;
        int val = (int)Math.Round(e.NewValue);
        _ccService.SetBrightness(_hwnd, val);
        TxtBrightPercent.Text = $"{val}%";
    }

    private void FootBtSettings_Click(object sender, MouseButtonEventArgs e)
    {
        DismissAnimated();
        ControlCenterService.OpenWindowsSetting("ms-settings:bluetooth");
    }

    private void FootSoundSettings_Click(object sender, MouseButtonEventArgs e)
    {
        DismissAnimated();
        ControlCenterService.OpenWindowsSetting("ms-settings:sound");
    }

    private void FootLock_Click(object sender, MouseButtonEventArgs e)
    {
        DismissAnimated();
        ControlCenterService.LockPc();
    }

    private void FootSettings_Click(object sender, MouseButtonEventArgs e)
    {
        DismissAnimated();
        _openSettingsAction();
    }

    private void Window_Deactivated(object? sender, EventArgs e) => DismissAnimated();

    private void Window_KeyDown(object sender, System.Windows.Input.KeyEventArgs e)
    {
        if (e.Key == Key.Escape) DismissAnimated();
    }

    public void Cleanup()
    {
        _metricsTimer.Stop();
        _ccService.PropertyChanged -= OnBackendChanged;
        _statusService.PropertyChanged -= OnBackendChanged;
        _mediaService.PropertyChanged -= OnBackendChanged;
    }
}
