using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Forms;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Shapes;
using System.Windows.Threading;
using NovaBar.Interop;
using NovaBar.Models;
using NovaBar.Services;
using Brush = System.Windows.Media.Brush;
using Brushes = System.Windows.Media.Brushes;
using Color = System.Windows.Media.Color;
using ColorConverter = System.Windows.Media.ColorConverter;
using FontFamily = System.Windows.Media.FontFamily;
using HorizontalAlignment = System.Windows.HorizontalAlignment;
using Image = System.Windows.Controls.Image;
using MouseEventArgs = System.Windows.Input.MouseEventArgs;
using Orientation = System.Windows.Controls.Orientation;
using Path = System.IO.Path;
using VerticalAlignment = System.Windows.VerticalAlignment;

namespace NovaBar.Views;

public partial class TaskbarWindow : Window
{
    private sealed class TaskItemVisualSlot
    {
        public string Key { get; init; } = string.Empty;
        public TaskbarItemModel Model { get; set; } = null!;
        public Border Root { get; init; } = null!;
        public Image? IconImage { get; set; }
        public Border? FallbackBadge { get; set; }
        public TextBlock? TitleText { get; set; }
        public Border? CountBadge { get; set; }
        public TextBlock? CountBadgeText { get; set; }
        public FrameworkElement? Indicator { get; set; }
        public Brush NormalBackground { get; set; } = Brushes.Transparent;
        public bool IsHovered { get; set; }
    }

    private readonly ConfigService _configService;
    private readonly NativeTaskbarService _nativeTaskbarService;
    private readonly WindowTrackerService _windowTracker;
    private readonly SystemStatusService _statusService;
    private readonly MediaControlService _mediaService;
    private readonly FullscreenRulesService _rulesService;
    private readonly WindowGenieAnimator _genieAnimator;
    private readonly Screen _screen;
    private readonly bool _isPrimaryBar;
    private readonly Action _openSettingsAction;
    private readonly Action<Screen, double?> _toggleControlCenterAction;
    private readonly Action<Screen, double?> _toggleVolumeFlyoutAction;
    private readonly Action<Screen, double?> _toggleNetworkFlyoutAction;
    private readonly Action<Screen, double?> _toggleTrayFlyoutAction;
    private readonly Action<Screen, double?> _toggleCalendarFlyoutAction;
    private readonly Func<bool> _hasAnyFlyoutOpen;
    private readonly Action _exitAppAction;

    private readonly DispatcherTimer _autoHideTimer;
    private readonly DispatcherTimer _edgeProbeTimer;
    private readonly Dictionary<StackPanel, Dictionary<string, TaskItemVisualSlot>> _slotPools = new();

    private bool _isAutoHidden;
    private bool _isRuleHidden;
    private bool _isManuallyHidden;
    private bool _lastMediaPanelVisible;
    private IntPtr _hwnd;
    private HwndSource? _hwndSource;

    private StackPanel? _combinedTaskItemsPanel;
    private StackPanel? _pinnedAppsPanel;
    private StackPanel? _runningAppsPanel;
    private TextBlock? _clockTimeText;
    private TextBlock? _clockDateText;
    private TextBlock? _volumeGlyphText;
    private TextBlock? _volumePercentText;
    private TextBlock? _networkGlyphText;
    private Border? _networkContainer;
    private TextBlock? _batteryGlyphText;
    private TextBlock? _batteryPercentText;
    private Border? _batteryContainer;

    private Brush _textBrush = Brushes.White;
    private Brush _mutedTextBrush = Brushes.LightGray;
    private Brush _accentBrush = Brushes.DodgerBlue;
    private Brush _hoverBrush = new SolidColorBrush(Color.FromArgb(36, 255, 255, 255));
    private Brush _activeItemBgBrush = new SolidColorBrush(Color.FromArgb(46, 255, 255, 255));
    private Brush _accentGlowBgBrush = new SolidColorBrush(Color.FromArgb(70, 79, 156, 255));
    private FontFamily _uiFont = new("Segoe UI Variable");

    public IntPtr Handle => _hwnd;
    public string MonitorDeviceName => _screen.DeviceName;

    public TaskbarWindow(
        ConfigService configService,
        NativeTaskbarService nativeTaskbarService,
        WindowTrackerService windowTracker,
        SystemStatusService statusService,
        MediaControlService mediaService,
        FullscreenRulesService rulesService,
        WindowGenieAnimator genieAnimator,
        Screen screen,
        bool isPrimaryBar,
        Action openSettingsAction,
        Action<Screen, double?> toggleControlCenterAction,
        Action<Screen, double?> toggleVolumeFlyoutAction,
        Action<Screen, double?> toggleNetworkFlyoutAction,
        Action<Screen, double?> toggleTrayFlyoutAction,
        Action<Screen, double?> toggleCalendarFlyoutAction,
        Func<bool> hasAnyFlyoutOpen,
        Action exitAppAction)
    {
        InitializeComponent();

        _configService = configService;
        _nativeTaskbarService = nativeTaskbarService;
        _windowTracker = windowTracker;
        _statusService = statusService;
        _mediaService = mediaService;
        _rulesService = rulesService;
        _genieAnimator = genieAnimator;
        _screen = screen;
        _isPrimaryBar = isPrimaryBar;
        _openSettingsAction = openSettingsAction;
        _toggleControlCenterAction = toggleControlCenterAction;
        _toggleVolumeFlyoutAction = toggleVolumeFlyoutAction;
        _toggleNetworkFlyoutAction = toggleNetworkFlyoutAction;
        _toggleTrayFlyoutAction = toggleTrayFlyoutAction;
        _toggleCalendarFlyoutAction = toggleCalendarFlyoutAction;
        _hasAnyFlyoutOpen = hasAnyFlyoutOpen;
        _exitAppAction = exitAppAction;

        _autoHideTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(450) };
        _autoHideTimer.Tick += (_, _) =>
        {
            _autoHideTimer.Stop();
            if (_configService.Current.AutoHide && !IsMouseOver && !_hasAnyFlyoutOpen())
            {
                SetAutoHidden(true);
            }
        };

        _edgeProbeTimer = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromMilliseconds(95)
        };
        _edgeProbeTimer.Tick += EdgeProbeTimer_Tick;

        SourceInitialized += TaskbarWindow_SourceInitialized;
        Loaded += TaskbarWindow_Loaded;
        Closed += TaskbarWindow_Closed;

        _windowTracker.WindowsUpdated += OnWindowsUpdated;
        _statusService.PropertyChanged += OnStatusPropertyChanged;
        _mediaService.PropertyChanged += OnMediaPropertyChanged;
        _rulesService.VisibilityRuleChanged += OnVisibilityRuleChanged;
    }

    private void TaskbarWindow_SourceInitialized(object? sender, EventArgs e)
    {
        _hwnd = new WindowInteropHelper(this).Handle;

        long exStyle = NativeMethods.GetWindowLongPtr(_hwnd, NativeMethods.GWL_EXSTYLE).ToInt64();
        exStyle |= NativeMethods.WS_EX_TOOLWINDOW | NativeMethods.WS_EX_NOACTIVATE;
        NativeMethods.SetWindowLongPtr(_hwnd, NativeMethods.GWL_EXSTYLE, new IntPtr(exStyle));

        _hwndSource = HwndSource.FromHwnd(_hwnd);
        _hwndSource?.AddHook(WndProc);
    }

    private IntPtr WndProc(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
    {
        if (msg == NativeMethods.WM_MOUSEACTIVATE)
        {
            handled = true;
            return new IntPtr(NativeMethods.MA_NOACTIVATE);
        }
        return IntPtr.Zero;
    }

    private void TaskbarWindow_Loaded(object sender, RoutedEventArgs e)
    {
        ApplyConfig(_configService.Current);
        RebuildTaskItems(_windowTracker.OpenWindows);
        SyncStatusWidgets();
        SyncDockMediaPanel();
    }

    private void TaskbarWindow_Closed(object? sender, EventArgs e)
    {
        _autoHideTimer.Stop();
        _edgeProbeTimer.Stop();
        _windowTracker.WindowsUpdated -= OnWindowsUpdated;
        _statusService.PropertyChanged -= OnStatusPropertyChanged;
        _mediaService.PropertyChanged -= OnMediaPropertyChanged;
        _rulesService.VisibilityRuleChanged -= OnVisibilityRuleChanged;

        if (_hwndSource != null)
        {
            _hwndSource.RemoveHook(WndProc);
            _hwndSource = null;
        }
    }

    public void ToggleManualVisibility()
    {
        _isManuallyHidden = !_isManuallyHidden;
        ApplyVisibilityState();
    }

    public void ApplyConfig(TaskbarConfig cfg)
    {
        if (!IsLoaded) return;

        // 1. Theme colors & typography
        _textBrush = ParseBrush(cfg.TextColorHex, Colors.White);
        _mutedTextBrush = ParseBrush(cfg.MutedTextColorHex, Color.FromRgb(167, 180, 204));
        _accentBrush = ParseBrush(cfg.AccentColorHex, Color.FromRgb(88, 166, 255));
        _hoverBrush = ParseBrush(cfg.HoverColorHex, Color.FromArgb(36, 255, 255, 255));
        _activeItemBgBrush = ParseBrush(cfg.ActiveItemBackgroundHex, Color.FromArgb(46, 255, 255, 255));
        _accentGlowBgBrush = MakeTintedAccentBrush(cfg.AccentColorHex, 70);
        try { _uiFont = new FontFamily(string.IsNullOrWhiteSpace(cfg.FontFamilyName) ? "Segoe UI Variable" : cfg.FontFamilyName); }
        catch { _uiFont = new FontFamily("Segoe UI"); }

        Color bgBase = ParseColor(cfg.BackgroundColorHex, Color.FromRgb(19, 24, 36));
        byte alpha = (byte)Math.Clamp((int)Math.Round(cfg.BackgroundOpacity * 255.0), 10, 255);

        double surfaceOpacityMult = cfg.Backdrop switch
        {
            BackdropStyle.AcrylicBlur => 0.48,
            BackdropStyle.BlurBehind => 0.62,
            BackdropStyle.Solid => 1.5,
            _ => 1.0
        };

        Brush glassSurface = ThemeHelper.CreateLiquidGlassSurface(cfg, surfaceOpacityMult);
        Brush glassRim = ThemeHelper.CreateLiquidGlassRimBorder(cfg);
        Brush glassSheen = ThemeHelper.CreateSubtleGlassSheen(cfg);
        Thickness borderThick = new(Math.Clamp(cfg.BorderThickness, 0, 4));

        RootBorder.Background = glassSurface;
        RootBorder.BorderBrush = glassRim;
        RootBorder.BorderThickness = borderThick;

        MediaPanelBorder.Background = glassSurface;
        MediaPanelBorder.BorderBrush = glassRim;
        MediaPanelBorder.BorderThickness = borderThick;

        double barHeight = SafeClamp(cfg.BarHeight, 32, 96);
        double effectiveRadius = cfg.WidthMode == BarWidthMode.FullWidth && cfg.VerticalMargin <= 0
            ? 0
            : SafeClamp(cfg.CornerRadius, 0, barHeight / 2.0);
        RootBorder.CornerRadius = new CornerRadius(effectiveRadius);
        MediaPanelBorder.CornerRadius = new CornerRadius(effectiveRadius);

        GlassSheenOverlay.CornerRadius = new CornerRadius(Math.Max(0, effectiveRadius - 1));
        GlassSheenOverlay.Background = glassSheen;
        MediaSheenOverlay.CornerRadius = new CornerRadius(Math.Max(0, effectiveRadius - 1));
        MediaSheenOverlay.Background = glassSheen;

        // Style Media Panel text & glyphs
        DockMediaTitle.Foreground = _textBrush;
        DockMediaTitle.FontFamily = _uiFont;
        DockMediaArtist.Foreground = _mutedTextBrush;
        DockMediaArtist.FontFamily = _uiFont;
        DockMediaFallbackGlyph.Foreground = _textBrush;
        GlyphDockPrev.Foreground = _textBrush;
        GlyphDockPlay.Foreground = _textBrush;
        GlyphDockNext.Foreground = _textBrush;

        // Style iPhone Home Indicator Pill
        double pillW = SafeClamp(cfg.HomeIndicatorWidth, 70, 260);
        HomeIndicatorPill.Width = pillW;
        HomeIndicatorHitArea.Width = pillW + 24;
        HomeIndicatorHitArea.VerticalAlignment = cfg.Position == BarPosition.Top ? VerticalAlignment.Top : VerticalAlignment.Bottom;
        HomeIndicatorPill.VerticalAlignment = cfg.Position == BarPosition.Top ? VerticalAlignment.Top : VerticalAlignment.Bottom;
        HomeIndicatorPill.Margin = cfg.Position == BarPosition.Top ? new Thickness(0, 4, 0, 0) : new Thickness(0, 0, 0, 4);

        ContentGrid.Margin = new Thickness(Math.Clamp(cfg.ContentPaddingHorizontal, 2, 40), 0, Math.Clamp(cfg.ContentPaddingHorizontal, 2, 40), 0);

        // 2. Rebuild modular widgets & clear slot pools
        _slotPools.Clear();
        RebuildZones(cfg);

        // 3. Populate items, status & media BEFORE measuring AutoFit width
        RebuildTaskItems(_windowTracker.OpenWindows);
        SyncStatusWidgets();
        SyncDockMediaPanel(skipGeometryRefresh: true);

        // 4. Geometry, Work Area & Backdrop
        UpdateGeometryAndBackdrop(cfg, bgBase, alpha);

        // 5. Auto-hide setup with iPhone Home Indicator
        _autoHideTimer.Interval = TimeSpan.FromMilliseconds(SafeClamp(cfg.AutoHideDelayMs, 100, 3000));
        if (cfg.AutoHide)
        {
            _edgeProbeTimer.Start();
            if (!IsMouseOver && !_hasAnyFlyoutOpen()) SetAutoHidden(true);
        }
        else
        {
            _edgeProbeTimer.Stop();
            SetAutoHidden(false);
        }

        ApplyVisibilityState();
    }

    private bool ShouldShowMediaPanel(TaskbarConfig cfg)
    {
        if (!cfg.ShowFloatingMediaPanel) return false;
        if (cfg.MediaPanelOnlyWhenPlaying) return _mediaService.HasMedia && _mediaService.IsPlaying;
        return _mediaService.HasMedia;
    }

    private void UpdateGeometryAndBackdrop(TaskbarConfig cfg, Color bgBase, byte alpha)
    {
        var source = PresentationSource.FromVisual(this);
        double dpiScaleX = source?.CompositionTarget?.TransformToDevice.M11 ?? 1.0;
        double dpiScaleY = source?.CompositionTarget?.TransformToDevice.M22 ?? 1.0;

        double screenLeftDip = _screen.Bounds.Left / dpiScaleX;
        double screenTopDip = _screen.Bounds.Top / dpiScaleY;
        double screenWidthDip = _screen.Bounds.Width / dpiScaleX;
        double screenHeightDip = _screen.Bounds.Height / dpiScaleY;

        double barHeight = SafeClamp(cfg.BarHeight, 32, 96);
        double vMargin = Math.Max(0, cfg.VerticalMargin);
        double hMargin = Math.Max(0, cfg.HorizontalMargin);
        double maxAvailW = Math.Max(300, screenWidthDip - hMargin * 2);

        bool showMedia = ShouldShowMediaPanel(cfg);
        _lastMediaPanelVisible = showMedia;
        double mediaW = SafeClamp(cfg.MediaPanelWidth, 180, 340);
        MediaPanelBorder.Width = mediaW;
        MediaPanelBorder.Height = barHeight;
        MediaPanelBorder.Visibility = showMedia ? Visibility.Visible : Visibility.Collapsed;
        double mediaTotalW = showMedia ? (mediaW + 10) : 0;

        RootBorder.Height = barHeight;

        double dockWidth;
        if (cfg.WidthMode == BarWidthMode.FullWidth)
        {
            ColLeft.Width = new GridLength(1, GridUnitType.Star);
            ColRight.Width = new GridLength(1, GridUnitType.Star);
            CenterZone.Margin = new Thickness(0);
            dockWidth = Math.Max(260, maxAvailW - mediaTotalW);
        }
        else if (cfg.WidthMode == BarWidthMode.AutoFit)
        {
            ColLeft.Width = GridLength.Auto;
            ColRight.Width = GridLength.Auto;
            double gap = Math.Max(14, cfg.ModuleSpacing * 2);
            CenterZone.Margin = new Thickness(LeftZone.Children.Count > 0 ? gap : 0, 0, RightZone.Children.Count > 0 ? gap : 0, 0);
            var measureSize = new System.Windows.Size(double.PositiveInfinity, barHeight);
            LeftZone.Measure(measureSize);
            CenterZone.Measure(measureSize);
            RightZone.Measure(measureSize);

            double parts = LeftZone.DesiredSize.Width + CenterZone.DesiredSize.Width + RightZone.DesiredSize.Width;
            double desired = parts + cfg.ContentPaddingHorizontal * 2 + 14;
            double maxDock = Math.Max(220, maxAvailW - mediaTotalW);
            dockWidth = SafeClamp(desired, 220, maxDock);
        }
        else
        {
            ColLeft.Width = new GridLength(1, GridUnitType.Star);
            ColRight.Width = new GridLength(1, GridUnitType.Star);
            CenterZone.Margin = new Thickness(0);
            double pct = SafeClamp(cfg.CustomWidthPercent, 30, 100) / 100.0;
            double targetTotal = Math.Max(340, maxAvailW * pct);
            dockWidth = Math.Max(260, targetTotal - mediaTotalW);
        }

        RootBorder.Width = dockWidth;

        // Window includes vMargin edge strip so the iPhone Home Indicator sits flush at the screen edge!
        double windowW = Math.Max(dockWidth + mediaTotalW, HomeIndicatorHitArea.Width + 16);
        double windowH = barHeight + vMargin;

        DockRow.VerticalAlignment = cfg.Position == BarPosition.Top ? VerticalAlignment.Bottom : VerticalAlignment.Top;
        DockRow.Margin = new Thickness(0);

        Width = windowW;
        Height = windowH;
        Left = screenLeftDip + (screenWidthDip - windowW) / 2.0;
        Top = cfg.Position == BarPosition.Top
            ? screenTopDip
            : screenTopDip + screenHeightDip - windowH;

        if (_hwnd != IntPtr.Zero)
        {
            UpdateWorkAreaIfPrimary(cfg, dpiScaleY);
            ApplyOsBackdrop(cfg.Backdrop, bgBase, alpha);
        }
    }

    private void UpdateWorkAreaIfPrimary(TaskbarConfig cfg, double dpiScaleY)
    {
        if (!_screen.Primary) return;
        if (!cfg.HideNativeTaskbar) return;
        bool shouldReserve = cfg.ReserveScreenSpace && !cfg.AutoHide && !_isRuleHidden && !_isManuallyHidden;
        int reservedPx = (int)Math.Round((cfg.BarHeight + cfg.VerticalMargin + 4) * dpiScaleY);
        _nativeTaskbarService.UpdatePrimaryWorkArea(shouldReserve, cfg.Position, reservedPx);
    }

    private void ApplyOsBackdrop(BackdropStyle backdrop, Color bgBase, byte alpha)
    {
        if (_hwnd == IntPtr.Zero) return;

        // Note: When separate MediaPanel or AutoHide HomeIndicator is active, OS whole-HWND blur would blur the transparent gap!
        // Use clean WPF Liquid Glass unless solid/single-bar Acrylic is explicitly chosen without a gap.
        bool hasGap = _lastMediaPanelVisible || _configService.Current.AutoHide;
        var effectiveBackdrop = hasGap && backdrop is BackdropStyle.AcrylicBlur or BackdropStyle.BlurBehind
            ? BackdropStyle.TranslucentGlass
            : backdrop;

        var accent = new NativeMethods.AccentPolicy();
        if (effectiveBackdrop == BackdropStyle.AcrylicBlur)
        {
            byte blurAlpha = (byte)Math.Clamp((int)Math.Round(alpha * 0.72), 20, 225);
            uint abgr = ((uint)blurAlpha << 24) | ((uint)bgBase.B << 16) | ((uint)bgBase.G << 8) | bgBase.R;
            accent.AccentState = NativeMethods.AccentState.ACCENT_ENABLE_ACRYLICBLURBEHIND;
            accent.AccentFlags = 2;
            accent.GradientColor = abgr;
        }
        else if (effectiveBackdrop == BackdropStyle.BlurBehind)
        {
            accent.AccentState = NativeMethods.AccentState.ACCENT_ENABLE_BLURBEHIND;
            accent.AccentFlags = 2;
        }
        else
        {
            accent.AccentState = NativeMethods.AccentState.ACCENT_DISABLED;
        }

        int size = Marshal.SizeOf(accent);
        IntPtr ptr = Marshal.AllocHGlobal(size);
        try
        {
            Marshal.StructureToPtr(accent, ptr, false);
            var data = new NativeMethods.WindowCompositionAttributeData
            {
                Attribute = NativeMethods.WCA_ACCENT_POLICY,
                SizeOfData = size,
                Data = ptr
            };
            NativeMethods.SetWindowCompositionAttribute(_hwnd, ref data);
        }
        finally
        {
            Marshal.FreeHGlobal(ptr);
        }

        NativeMethods.SetWindowPos(_hwnd, NativeMethods.HWND_TOPMOST, 0, 0, 0, 0,
            NativeMethods.SWP_NOMOVE | NativeMethods.SWP_NOSIZE | NativeMethods.SWP_NOACTIVATE | NativeMethods.SWP_SHOWWINDOW);
    }

    private void RebuildZones(TaskbarConfig cfg)
    {
        LeftZone.Children.Clear();
        CenterZone.Children.Clear();
        RightZone.Children.Clear();

        _combinedTaskItemsPanel = null;
        _pinnedAppsPanel = null;
        _runningAppsPanel = null;
        _clockTimeText = null;
        _clockDateText = null;
        _volumeGlyphText = null;
        _volumePercentText = null;
        _networkGlyphText = null;
        _networkContainer = null;
        _batteryGlyphText = null;
        _batteryPercentText = null;
        _batteryContainer = null;

        double spacing = Math.Clamp(cfg.ModuleSpacing, 0, 32);

        foreach (TaskbarZone zone in new[] { TaskbarZone.Left, TaskbarZone.Center, TaskbarZone.Right })
        {
            StackPanel targetPanel = zone switch
            {
                TaskbarZone.Left => LeftZone,
                TaskbarZone.Center => CenterZone,
                _ => RightZone
            };

            var widgets = cfg.Widgets
                .Where(w => w.IsEnabled && w.Zone == zone)
                .OrderBy(w => w.Order)
                .ToList();

            for (int i = 0; i < widgets.Count; i++)
            {
                UIElement? elem = CreateWidgetElement(widgets[i], cfg);
                if (elem == null) continue;

                if (elem is FrameworkElement fe)
                {
                    fe.Margin = i < widgets.Count - 1 ? new Thickness(0, 0, spacing, 0) : new Thickness(0);
                }
                targetPanel.Children.Add(elem);
            }
        }
    }

    private UIElement? CreateWidgetElement(WidgetConfig widget, TaskbarConfig cfg)
    {
        return widget.Id switch
        {
            WidgetIds.StartButton => BuildStartButton(cfg),
            WidgetIds.TaskItems => BuildTaskItemsContainer(ref _combinedTaskItemsPanel),
            WidgetIds.PinnedApps => BuildTaskItemsContainer(ref _pinnedAppsPanel),
            WidgetIds.RunningApps => BuildTaskItemsContainer(ref _runningAppsPanel),
            WidgetIds.SystemVolume => BuildVolumeWidget(cfg),
            WidgetIds.NetworkStatus => BuildNetworkWidget(cfg),
            WidgetIds.BatteryStatus => BuildBatteryWidget(cfg),
            WidgetIds.SystemTray => BuildSystemTrayArrowButton(cfg),
            WidgetIds.ControlCenter => BuildControlCenterButton(cfg),
            WidgetIds.Clock => BuildClockWidget(cfg),
            WidgetIds.SettingsButton => BuildSettingsButton(cfg),
            WidgetIds.ShowDesktop => BuildShowDesktopButton(cfg),
            _ => null
        };
    }

    private double? GetAnchorCenterX(FrameworkElement pill)
    {
        try
        {
            var pt = pill.TransformToAncestor(this).Transform(new System.Windows.Point(pill.ActualWidth / 2.0, 0));
            return Left + pt.X;
        }
        catch { return null; }
    }

    private UIElement BuildStartButton(TaskbarConfig cfg)
    {
        var content = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            VerticalAlignment = VerticalAlignment.Center
        };

        var tilesGrid = new Grid { Width = 15, Height = 15, VerticalAlignment = VerticalAlignment.Center };
        tilesGrid.RowDefinitions.Add(new RowDefinition());
        tilesGrid.RowDefinitions.Add(new RowDefinition());
        tilesGrid.ColumnDefinitions.Add(new ColumnDefinition());
        tilesGrid.ColumnDefinitions.Add(new ColumnDefinition());

        for (int r = 0; r < 2; r++)
        {
            for (int c = 0; c < 2; c++)
            {
                var tile = new Border
                {
                    Background = _accentBrush,
                    CornerRadius = new CornerRadius(1.5),
                    Margin = new Thickness(1)
                };
                Grid.SetRow(tile, r);
                Grid.SetColumn(tile, c);
                tilesGrid.Children.Add(tile);
            }
        }
        content.Children.Add(tilesGrid);

        if (!string.IsNullOrWhiteSpace(cfg.StartButtonLabel))
        {
            content.Children.Add(new TextBlock
            {
                Text = cfg.StartButtonLabel,
                Foreground = _textBrush,
                FontFamily = _uiFont,
                FontSize = cfg.FontSize,
                FontWeight = FontWeights.SemiBold,
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(7, 0, 0, 0)
            });
        }

        var container = CreateInteractivePill(cfg, content, "Başlat Menüsü");
        container.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            NativeMethods.ToggleStartMenu();
        };
        return container;
    }

    private UIElement BuildTaskItemsContainer(ref StackPanel? targetField)
    {
        var panel = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            VerticalAlignment = VerticalAlignment.Center
        };
        targetField = panel;
        _slotPools[panel] = new Dictionary<string, TaskItemVisualSlot>(StringComparer.OrdinalIgnoreCase);
        return panel;
    }

    private UIElement BuildVolumeWidget(TaskbarConfig cfg)
    {
        var sp = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        _volumeGlyphText = new TextBlock
        {
            FontFamily = new FontFamily("Segoe MDL2 Assets"),
            FontSize = 14,
            Foreground = _textBrush,
            VerticalAlignment = VerticalAlignment.Center
        };
        _volumePercentText = new TextBlock
        {
            FontFamily = _uiFont,
            FontSize = Math.Max(10.5, cfg.FontSize - 0.5),
            Foreground = _mutedTextBrush,
            VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(5, 0, 0, 0)
        };
        sp.Children.Add(_volumeGlyphText);
        sp.Children.Add(_volumePercentText);

        var pill = CreateInteractivePill(cfg, sp, "Ses & Cihaz Seçici (Tıkla: Panel | Kaydır: Ses | Orta Tık: Sessiz)");

        pill.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            _toggleVolumeFlyoutAction(_screen, GetAnchorCenterX(pill));
        };
        pill.MouseWheel += (_, e) =>
        {
            e.Handled = true;
            _statusService.StepVolume(e.Delta > 0 ? 4 : -4);
        };
        pill.MouseDown += (_, e) =>
        {
            if (e.ChangedButton == MouseButton.Middle)
            {
                e.Handled = true;
                _statusService.ToggleMute();
            }
        };

        return pill;
    }

    private UIElement BuildNetworkWidget(TaskbarConfig cfg)
    {
        _networkGlyphText = new TextBlock
        {
            FontFamily = new FontFamily("Segoe MDL2 Assets"),
            FontSize = 14,
            Foreground = _textBrush,
            VerticalAlignment = VerticalAlignment.Center
        };

        var pill = CreateInteractivePill(cfg, _networkGlyphText, "Wi-Fi ve Ağ");
        _networkContainer = pill;
        pill.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            _toggleNetworkFlyoutAction(_screen, GetAnchorCenterX(pill));
        };
        return pill;
    }

    private UIElement BuildBatteryWidget(TaskbarConfig cfg)
    {
        var sp = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        _batteryGlyphText = new TextBlock
        {
            FontFamily = new FontFamily("Segoe MDL2 Assets"),
            FontSize = 14,
            Foreground = _textBrush,
            VerticalAlignment = VerticalAlignment.Center
        };
        _batteryPercentText = new TextBlock
        {
            FontFamily = _uiFont,
            FontSize = Math.Max(10.5, cfg.FontSize - 0.5),
            Foreground = _mutedTextBrush,
            VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(4, 0, 0, 0)
        };
        sp.Children.Add(_batteryGlyphText);
        sp.Children.Add(_batteryPercentText);

        var pill = CreateInteractivePill(cfg, sp, "Pil Durumu");
        _batteryContainer = pill;
        pill.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            try { Process.Start(new ProcessStartInfo("ms-settings:powersleep") { UseShellExecute = true }); } catch { }
        };
        return pill;
    }

    private UIElement BuildSystemTrayArrowButton(TaskbarConfig cfg)
    {
        var icon = new TextBlock
        {
            FontFamily = new FontFamily("Segoe MDL2 Assets"),
            FontSize = 11.5,
            Text = cfg.Position == BarPosition.Top ? "\uE70D" : "\uE70E",
            Foreground = _mutedTextBrush,
            VerticalAlignment = VerticalAlignment.Center
        };

        var pill = CreateInteractivePill(cfg, icon, "Arka Plan Uygulamaları");
        pill.Padding = new Thickness(6, 4, 6, 4);
        pill.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            _toggleTrayFlyoutAction(_screen, GetAnchorCenterX(pill));
        };
        return pill;
    }

    private UIElement BuildControlCenterButton(TaskbarConfig cfg)
    {
        var icon = new TextBlock
        {
            FontFamily = new FontFamily("Segoe MDL2 Assets"),
            FontSize = 14,
            Text = "\uE9E9",
            Foreground = _textBrush,
            VerticalAlignment = VerticalAlignment.Center
        };

        var pill = CreateInteractivePill(cfg, icon, "Kontrol Merkezi (Bluetooth, Wi-Fi, Medya, Parlaklık)");
        pill.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            _toggleControlCenterAction(_screen, GetAnchorCenterX(pill));
        };
        return pill;
    }

    private UIElement BuildClockWidget(TaskbarConfig cfg)
    {
        var sp = new StackPanel
        {
            Orientation = Orientation.Vertical,
            VerticalAlignment = VerticalAlignment.Center,
            HorizontalAlignment = HorizontalAlignment.Right
        };

        _clockTimeText = new TextBlock
        {
            FontFamily = _uiFont,
            FontSize = cfg.FontSize,
            FontWeight = FontWeights.SemiBold,
            Foreground = _textBrush,
            HorizontalAlignment = HorizontalAlignment.Right,
            LineHeight = cfg.FontSize + 2
        };
        sp.Children.Add(_clockTimeText);

        if (cfg.ShowDate)
        {
            _clockDateText = new TextBlock
            {
                FontFamily = _uiFont,
                FontSize = Math.Max(9.5, cfg.FontSize - 2.5),
                Foreground = _mutedTextBrush,
                HorizontalAlignment = HorizontalAlignment.Right,
                LineHeight = Math.Max(11, cfg.FontSize - 1)
            };
            sp.Children.Add(_clockDateText);
        }

        var pill = CreateInteractivePill(cfg, sp, "Saat, Takvim & Odak Zamanlayıcı");
        pill.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            _toggleCalendarFlyoutAction(_screen, GetAnchorCenterX(pill));
        };

        return pill;
    }

    private UIElement BuildSettingsButton(TaskbarConfig cfg)
    {
        var icon = new TextBlock
        {
            FontFamily = new FontFamily("Segoe MDL2 Assets"),
            FontSize = 14,
            Text = "\uE713",
            Foreground = _mutedTextBrush,
            VerticalAlignment = VerticalAlignment.Center
        };

        var pill = CreateInteractivePill(cfg, icon, "NovaBar Ayarları");
        pill.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            _openSettingsAction();
        };
        return pill;
    }

    private UIElement BuildShowDesktopButton(TaskbarConfig cfg)
    {
        var bar = new Border
        {
            Width = 5,
            Height = Math.Max(16, cfg.ItemHeight * 0.55),
            CornerRadius = new CornerRadius(2.5),
            Background = new SolidColorBrush(Color.FromArgb(90, 255, 255, 255)),
            VerticalAlignment = VerticalAlignment.Center,
            Cursor = System.Windows.Input.Cursors.Hand,
            ToolTip = cfg.ShowDockTooltips ? "Masaüstünü Göster" : null
        };

        bar.MouseEnter += (_, _) => bar.Background = _accentBrush;
        bar.MouseLeave += (_, _) => bar.Background = new SolidColorBrush(Color.FromArgb(90, 255, 255, 255));
        bar.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            NativeMethods.ToggleShowDesktop();
        };
        return bar;
    }

    private static double SafeClamp(double value, double min, double max)
    {
        if (min > max) return max;
        return Math.Clamp(value, min, max);
    }

    private Border CreateInteractivePill(TaskbarConfig cfg, UIElement child, string tooltip)
    {
        double barHeight = SafeClamp(cfg.BarHeight, 32, 96);
        double maxInner = Math.Max(20, barHeight - 4);
        double pillMinHeight = SafeClamp(cfg.ItemHeight, Math.Min(24, maxInner), maxInner);
        var pill = new Border
        {
            Background = Brushes.Transparent,
            CornerRadius = new CornerRadius(SafeClamp(cfg.ItemCornerRadius, 2, pillMinHeight / 2.0)),
            Padding = new Thickness(8, 4, 8, 4),
            MinHeight = pillMinHeight,
            VerticalAlignment = VerticalAlignment.Center,
            Cursor = System.Windows.Input.Cursors.Hand,
            ToolTip = cfg.ShowDockTooltips ? tooltip : null,
            Child = child
        };

        pill.MouseEnter += (_, _) => pill.Background = _hoverBrush;
        pill.MouseLeave += (_, _) => pill.Background = Brushes.Transparent;
        return pill;
    }

    // Separate Floating Right Media Panel sync & buttons
    private void OnMediaPropertyChanged(object? sender, System.ComponentModel.PropertyChangedEventArgs e)
    {
        if (!Dispatcher.CheckAccess())
        {
            Dispatcher.BeginInvoke(() => SyncDockMediaPanel());
            return;
        }
        SyncDockMediaPanel();
    }

    private void SyncDockMediaPanel(bool skipGeometryRefresh = false)
    {
        var cfg = _configService.Current;
        DockMediaTitle.Text = _mediaService.Title;
        DockMediaArtist.Text = _mediaService.Artist;
        GlyphDockPlay.Text = _mediaService.IsPlaying ? "\uE769" : "\uE768";
        DockMediaArt.Source = _mediaService.AlbumArt;
        DockMediaFallbackGlyph.Visibility = _mediaService.AlbumArt == null ? Visibility.Visible : Visibility.Collapsed;
        MediaPanelBorder.ToolTip = cfg.ShowDockTooltips
            ? (_mediaService.HasMedia ? $"{_mediaService.Title}\n{_mediaService.Artist} ({_mediaService.SourceApp})" : "Medya çalmıyor")
            : null;

        bool shouldShow = ShouldShowMediaPanel(cfg);
        if (!skipGeometryRefresh && shouldShow != _lastMediaPanelVisible && IsLoaded)
        {
            Color bgBase = ParseColor(cfg.BackgroundColorHex, Color.FromRgb(19, 24, 36));
            byte alpha = (byte)Math.Clamp((int)Math.Round(cfg.BackgroundOpacity * 255.0), 10, 255);
            UpdateGeometryAndBackdrop(cfg, bgBase, alpha);
        }
    }

    private async void BtnDockMediaPrev_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        await _mediaService.PreviousAsync();
    }

    private async void BtnDockMediaPlay_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        await _mediaService.PlayPauseAsync();
    }

    private async void BtnDockMediaNext_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        await _mediaService.NextAsync();
    }

    private void OnWindowsUpdated(IReadOnlyList<WindowInfo> windows)
    {
        if (!Dispatcher.CheckAccess())
        {
            Dispatcher.BeginInvoke(() => RebuildTaskItems(windows));
            return;
        }
        RebuildTaskItems(windows);
    }

    private void RebuildTaskItems(IReadOnlyList<WindowInfo> windows)
    {
        var cfg = _configService.Current;
        bool structuralChange = false;

        if (_combinedTaskItemsPanel != null)
        {
            structuralChange |= SyncTaskItemPanel(_combinedTaskItemsPanel, BuildCombinedItems(cfg, windows), cfg);
        }

        if (_pinnedAppsPanel != null)
        {
            structuralChange |= SyncTaskItemPanel(_pinnedAppsPanel, BuildPinnedOnlyItems(cfg, windows), cfg);
        }

        if (_runningAppsPanel != null)
        {
            structuralChange |= SyncTaskItemPanel(_runningAppsPanel, BuildRunningOnlyItems(cfg, windows), cfg);
        }

        if (structuralChange && cfg.WidthMode == BarWidthMode.AutoFit && IsLoaded)
        {
            Color bgBase = ParseColor(cfg.BackgroundColorHex, Color.FromRgb(19, 24, 36));
            byte alpha = (byte)Math.Clamp((int)Math.Round(cfg.BackgroundOpacity * 255.0), 10, 255);
            Dispatcher.BeginInvoke(
                () => UpdateGeometryAndBackdrop(cfg, bgBase, alpha),
                DispatcherPriority.Loaded);
        }
    }

    private bool SyncTaskItemPanel(StackPanel host, List<TaskbarItemModel> models, TaskbarConfig cfg)
    {
        if (!_slotPools.TryGetValue(host, out var pool))
        {
            pool = new Dictionary<string, TaskItemVisualSlot>(StringComparer.OrdinalIgnoreCase);
            _slotPools[host] = pool;
        }

        double barHeight = SafeClamp(cfg.BarHeight, 32, 96);
        double maxItemHeight = Math.Max(22, barHeight - 4);
        double spacing = SafeClamp(cfg.ItemSpacing, 0, 20);
        double iconSize = SafeClamp(cfg.IconSize, 14, Math.Max(14, maxItemHeight - 6));
        double itemHeight = SafeClamp(cfg.ItemHeight, Math.Min(iconSize + 4, maxItemHeight), maxItemHeight);
        double itemRadius = SafeClamp(cfg.ItemCornerRadius, 0, itemHeight / 2.0);

        bool changedStructure = false;
        var activeKeys = new HashSet<string>(models.Select(m => m.Key), StringComparer.OrdinalIgnoreCase);

        foreach (string staleKey in pool.Keys.Where(k => !activeKeys.Contains(k)).ToArray())
        {
            host.Children.Remove(pool[staleKey].Root);
            pool.Remove(staleKey);
            changedStructure = true;
        }

        for (int i = 0; i < models.Count; i++)
        {
            var model = models[i];
            if (!pool.TryGetValue(model.Key, out var slot))
            {
                slot = CreateTaskItemSlot(model, cfg, iconSize, itemHeight, itemRadius);
                pool[model.Key] = slot;
                host.Children.Insert(Math.Min(i, host.Children.Count), slot.Root);
                changedStructure = true;
            }
            else
            {
                int currentIdx = host.Children.IndexOf(slot.Root);
                if (currentIdx != i && currentIdx >= 0)
                {
                    host.Children.RemoveAt(currentIdx);
                    host.Children.Insert(Math.Min(i, host.Children.Count), slot.Root);
                    changedStructure = true;
                }
            }

            UpdateTaskItemSlotInPlace(slot, model, cfg, i < models.Count - 1 ? spacing : 0);
        }

        return changedStructure;
    }

    private TaskItemVisualSlot CreateTaskItemSlot(TaskbarItemModel item, TaskbarConfig cfg, double iconSize, double itemHeight, double itemRadius)
    {
        var root = new Border
        {
            Background = Brushes.Transparent,
            CornerRadius = new CornerRadius(itemRadius),
            Height = itemHeight,
            MinWidth = cfg.ShowWindowTitles ? itemHeight + 24 : itemHeight + 4,
            Padding = new Thickness(cfg.ShowWindowTitles ? 9 : 6, 0, cfg.ShowWindowTitles ? 10 : 6, 0),
            VerticalAlignment = VerticalAlignment.Center,
            Cursor = System.Windows.Input.Cursors.Hand,
            RenderTransformOrigin = new System.Windows.Point(0.5, 0.5),
            RenderTransform = new ScaleTransform(1.0, 1.0)
        };

        var grid = new Grid();
        var contentRow = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Center
        };

        var img = new Image
        {
            Width = iconSize,
            Height = iconSize,
            Stretch = Stretch.Uniform,
            VerticalAlignment = VerticalAlignment.Center
        };
        contentRow.Children.Add(img);

        var fallbackBadge = new Border
        {
            Width = iconSize,
            Height = iconSize,
            CornerRadius = new CornerRadius(6),
            Background = _accentBrush,
            Visibility = Visibility.Collapsed,
            Child = new TextBlock
            {
                Text = string.IsNullOrEmpty(item.AppName) ? "?" : item.AppName[..1].ToUpperInvariant(),
                Foreground = Brushes.White,
                FontWeight = FontWeights.Bold,
                FontSize = Math.Max(10, iconSize * 0.5),
                HorizontalAlignment = HorizontalAlignment.Center,
                VerticalAlignment = VerticalAlignment.Center
            }
        };
        contentRow.Children.Add(fallbackBadge);

        TextBlock? titleText = null;
        if (cfg.ShowWindowTitles)
        {
            titleText = new TextBlock
            {
                FontFamily = _uiFont,
                FontSize = Math.Max(10.5, cfg.FontSize - 0.5),
                VerticalAlignment = VerticalAlignment.Center,
                MaxWidth = Math.Clamp(cfg.MaxTitleWidth, 40, 260),
                TextTrimming = TextTrimming.CharacterEllipsis,
                Margin = new Thickness(7, 0, 0, 0)
            };
            contentRow.Children.Add(titleText);
        }

        grid.Children.Add(contentRow);

        var countBadgeText = new TextBlock
        {
            Foreground = Brushes.White,
            FontSize = 9,
            FontWeight = FontWeights.Bold,
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Center
        };
        var countBadge = new Border
        {
            Background = _accentBrush,
            CornerRadius = new CornerRadius(6),
            Padding = new Thickness(4, 0, 4, 0),
            MinWidth = 14,
            Height = 14,
            HorizontalAlignment = HorizontalAlignment.Right,
            VerticalAlignment = VerticalAlignment.Top,
            Margin = new Thickness(0, 2, -3, 0),
            Visibility = Visibility.Collapsed,
            Child = countBadgeText
        };
        grid.Children.Add(countBadge);

        FrameworkElement? indicator = null;
        if (cfg.ActiveIndicator != IndicatorStyle.BackgroundGlow)
        {
            indicator = cfg.ActiveIndicator switch
            {
                IndicatorStyle.Dot => new Ellipse
                {
                    Width = 4,
                    Height = 4,
                    HorizontalAlignment = HorizontalAlignment.Center,
                    VerticalAlignment = cfg.Position == BarPosition.Top ? VerticalAlignment.Top : VerticalAlignment.Bottom,
                    Margin = new Thickness(0, 2, 0, 2),
                    Visibility = Visibility.Collapsed
                },
                IndicatorStyle.Underline => new Border
                {
                    Height = 2.5,
                    HorizontalAlignment = HorizontalAlignment.Stretch,
                    Margin = new Thickness(3, 1, 3, 1),
                    CornerRadius = new CornerRadius(1.2),
                    VerticalAlignment = cfg.Position == BarPosition.Top ? VerticalAlignment.Top : VerticalAlignment.Bottom,
                    Visibility = Visibility.Collapsed
                },
                _ => new Border
                {
                    Width = 6,
                    Height = 3,
                    CornerRadius = new CornerRadius(1.5),
                    HorizontalAlignment = HorizontalAlignment.Center,
                    VerticalAlignment = cfg.Position == BarPosition.Top ? VerticalAlignment.Top : VerticalAlignment.Bottom,
                    Margin = new Thickness(0, 2, 0, 2),
                    Visibility = Visibility.Collapsed
                }
            };
            grid.Children.Add(indicator);
        }

        root.Child = grid;

        var slot = new TaskItemVisualSlot
        {
            Key = item.Key,
            Model = item,
            Root = root,
            IconImage = img,
            FallbackBadge = fallbackBadge,
            TitleText = titleText,
            CountBadge = countBadge,
            CountBadgeText = countBadgeText,
            Indicator = indicator
        };

        root.MouseEnter += (_, _) =>
        {
            slot.IsHovered = true;
            if (!slot.Model.IsActive) root.Background = _hoverBrush;
            if (_configService.Current.HoverScaleAnimation && root.RenderTransform is ScaleTransform st)
            {
                AnimateScale(st, 1.07, 100);
            }
        };
        root.MouseLeave += (_, _) =>
        {
            slot.IsHovered = false;
            root.Background = slot.NormalBackground;
            if (_configService.Current.HoverScaleAnimation && root.RenderTransform is ScaleTransform st)
            {
                AnimateScale(st, 1.0, 110);
            }
        };

        root.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            var cur = slot.Model;
            if (!cur.IsRunning)
            {
                WindowTrackerService.LaunchApplication(cur.ExecutablePath, cur.Arguments, cur.WorkingDirectory);
            }
            else if (cur.Windows.Count > 0)
            {
                WindowInfo targetWin = cur.Windows.Count == 1
                    ? cur.Windows[0]
                    : (cur.Windows.FindIndex(w => w.IsActive) is int idx && idx >= 0
                        ? cur.Windows[(idx + 1) % cur.Windows.Count]
                        : cur.Windows[0]);

                TriggerWindowClickWithGenie(targetWin, root);
            }
        };

        root.MouseDown += (_, e) =>
        {
            if (e.ChangedButton == MouseButton.Middle)
            {
                e.Handled = true;
                var cur = slot.Model;
                if (_configService.Current.MiddleClickOpensNewInstance && !string.IsNullOrWhiteSpace(cur.ExecutablePath))
                {
                    WindowTrackerService.LaunchApplication(cur.ExecutablePath, cur.Arguments, cur.WorkingDirectory);
                }
            }
        };

        root.MouseRightButtonUp += (_, e) =>
        {
            e.Handled = true;
            ShowTaskItemContextMenu(slot.Model, root);
        };

        return slot;
    }

    private void UpdateTaskItemSlotInPlace(TaskItemVisualSlot slot, TaskbarItemModel item, TaskbarConfig cfg, double rightMargin)
    {
        slot.Model = item;
        slot.Root.Margin = new Thickness(0, 0, rightMargin, 0);

        Brush normalBg = item.IsActive
            ? (cfg.ActiveIndicator == IndicatorStyle.BackgroundGlow ? _accentGlowBgBrush : _activeItemBgBrush)
            : Brushes.Transparent;
        slot.NormalBackground = normalBg;

        if (!slot.IsHovered || item.IsActive)
        {
            slot.Root.Background = normalBg;
        }

        string? desiredTip = cfg.ShowDockTooltips
            ? (item.WindowCount > 1 ? $"{item.AppName} ({item.WindowCount} pencere)\n{item.Title}" : item.Title)
            : null;
        if (!Equals(slot.Root.ToolTip, desiredTip))
        {
            slot.Root.ToolTip = desiredTip;
        }

        if (slot.IconImage != null && slot.FallbackBadge != null)
        {
            if (item.Icon != null)
            {
                if (!ReferenceEquals(slot.IconImage.Source, item.Icon))
                {
                    slot.IconImage.Source = item.Icon;
                }
                slot.IconImage.Opacity = item.IsRunning && item.IsMinimized ? 0.68 : 1.0;
                slot.IconImage.Visibility = Visibility.Visible;
                slot.FallbackBadge.Visibility = Visibility.Collapsed;
            }
            else
            {
                slot.IconImage.Visibility = Visibility.Collapsed;
                slot.FallbackBadge.Visibility = Visibility.Visible;
            }
        }

        if (slot.TitleText != null)
        {
            string displayTitle = string.IsNullOrWhiteSpace(item.Title) ? item.AppName : item.Title;
            if (slot.TitleText.Text != displayTitle) slot.TitleText.Text = displayTitle;
            slot.TitleText.Foreground = item.IsActive ? _textBrush : _mutedTextBrush;
            slot.TitleText.FontWeight = item.IsActive ? FontWeights.SemiBold : FontWeights.Normal;
        }

        if (slot.CountBadge != null && slot.CountBadgeText != null)
        {
            if (item.WindowCount > 1)
            {
                slot.CountBadgeText.Text = item.WindowCount.ToString();
                slot.CountBadge.Visibility = Visibility.Visible;
            }
            else
            {
                slot.CountBadge.Visibility = Visibility.Collapsed;
            }
        }

        if (slot.Indicator != null)
        {
            if (!item.IsRunning)
            {
                slot.Indicator.Visibility = Visibility.Collapsed;
            }
            else
            {
                slot.Indicator.Visibility = Visibility.Visible;
                Brush indBrush = item.IsActive ? _accentBrush : _mutedTextBrush;
                if (slot.Indicator is Ellipse dot)
                {
                    dot.Fill = indBrush;
                    dot.Width = item.IsActive ? 5.5 : 4;
                    dot.Height = item.IsActive ? 5.5 : 4;
                }
                else if (slot.Indicator is Border pill)
                {
                    pill.Background = indBrush;
                    if (cfg.ActiveIndicator == IndicatorStyle.Pill)
                    {
                        double targetW = item.IsActive ? 16 : 6;
                        if (Math.Abs(pill.Width - targetW) > 0.5)
                        {
                            pill.BeginAnimation(FrameworkElement.WidthProperty, new DoubleAnimation
                            {
                                To = targetW,
                                Duration = TimeSpan.FromMilliseconds(160),
                                EasingFunction = new QuarticEase { EasingMode = EasingMode.EaseOut }
                            });
                        }
                    }
                }
            }
        }
    }

    private List<TaskbarItemModel> BuildCombinedItems(TaskbarConfig cfg, IReadOnlyList<WindowInfo> windows)
    {
        var result = new List<TaskbarItemModel>();
        var matchedHandles = new HashSet<IntPtr>();

        foreach (var pin in cfg.PinnedApps)
        {
            string pinExe = pin.ExecutablePath;
            string pinProc = Path.GetFileNameWithoutExtension(pinExe);

            var matching = windows.Where(w =>
                (!string.IsNullOrEmpty(w.ExecutablePath) && w.ExecutablePath.Equals(pinExe, StringComparison.OrdinalIgnoreCase)) ||
                w.ProcessName.Equals(pinProc, StringComparison.OrdinalIgnoreCase))
                .ToList();

            foreach (var m in matching) matchedHandles.Add(m.Handle);

            result.Add(new TaskbarItemModel
            {
                Key = $"pin:{pinExe}",
                AppName = pin.Name,
                ExecutablePath = pinExe,
                Arguments = pin.Arguments,
                WorkingDirectory = pin.WorkingDirectory,
                ProcessName = pinProc,
                IsPinned = true,
                Windows = matching,
                IsRunning = matching.Count > 0,
                IsActive = matching.Any(w => w.IsActive),
                IsMinimized = matching.Count > 0 && matching.All(w => w.IsMinimized),
                WindowCount = matching.Count,
                Title = matching.Count > 0 ? matching[0].Title : pin.Name,
                Icon = matching.FirstOrDefault(w => w.Icon != null)?.Icon ?? _windowTracker.GetIconForExecutable(pinExe)
            });
        }

        var unpinnedWindows = windows.Where(w => !matchedHandles.Contains(w.Handle)).ToList();
        AppendRunningWindowModels(result, unpinnedWindows, cfg.GroupSameAppWindows);
        return result;
    }

    private List<TaskbarItemModel> BuildPinnedOnlyItems(TaskbarConfig cfg, IReadOnlyList<WindowInfo> windows)
    {
        var result = new List<TaskbarItemModel>();
        foreach (var pin in cfg.PinnedApps)
        {
            string pinProc = Path.GetFileNameWithoutExtension(pin.ExecutablePath);
            var matching = windows.Where(w =>
                (!string.IsNullOrEmpty(w.ExecutablePath) && w.ExecutablePath.Equals(pin.ExecutablePath, StringComparison.OrdinalIgnoreCase)) ||
                w.ProcessName.Equals(pinProc, StringComparison.OrdinalIgnoreCase))
                .ToList();

            result.Add(new TaskbarItemModel
            {
                Key = $"pinonly:{pin.ExecutablePath}",
                AppName = pin.Name,
                ExecutablePath = pin.ExecutablePath,
                Arguments = pin.Arguments,
                WorkingDirectory = pin.WorkingDirectory,
                ProcessName = pinProc,
                IsPinned = true,
                Windows = matching,
                IsRunning = matching.Count > 0,
                IsActive = matching.Any(w => w.IsActive),
                WindowCount = matching.Count,
                Title = pin.Name,
                Icon = matching.FirstOrDefault(w => w.Icon != null)?.Icon ?? _windowTracker.GetIconForExecutable(pin.ExecutablePath)
            });
        }
        return result;
    }

    private List<TaskbarItemModel> BuildRunningOnlyItems(TaskbarConfig cfg, IReadOnlyList<WindowInfo> windows)
    {
        var result = new List<TaskbarItemModel>();
        AppendRunningWindowModels(result, windows, cfg.GroupSameAppWindows);
        return result;
    }

    private static void AppendRunningWindowModels(List<TaskbarItemModel> target, IEnumerable<WindowInfo> windows, bool groupByApp)
    {
        if (groupByApp)
        {
            var groups = windows.GroupBy(w =>
                !string.IsNullOrEmpty(w.ExecutablePath) ? w.ExecutablePath.ToLowerInvariant() : w.ProcessName.ToLowerInvariant());

            foreach (var grp in groups)
            {
                var list = grp.ToList();
                var first = list[0];
                target.Add(new TaskbarItemModel
                {
                    Key = $"grp:{grp.Key}",
                    AppName = first.ProcessName,
                    ExecutablePath = first.ExecutablePath,
                    ProcessName = first.ProcessName,
                    IsPinned = false,
                    Windows = list,
                    IsRunning = true,
                    IsActive = list.Any(w => w.IsActive),
                    IsMinimized = list.All(w => w.IsMinimized),
                    WindowCount = list.Count,
                    Title = first.Title,
                    Icon = list.FirstOrDefault(w => w.Icon != null)?.Icon
                });
            }
        }
        else
        {
            foreach (var w in windows)
            {
                target.Add(new TaskbarItemModel
                {
                    Key = $"win:{w.Handle}",
                    AppName = w.ProcessName,
                    ExecutablePath = w.ExecutablePath,
                    ProcessName = w.ProcessName,
                    IsPinned = false,
                    Windows = new List<WindowInfo> { w },
                    IsRunning = true,
                    IsActive = w.IsActive,
                    IsMinimized = w.IsMinimized,
                    WindowCount = 1,
                    Title = w.Title,
                    Icon = w.Icon
                });
            }
        }
    }

    private void ShowTaskItemContextMenu(TaskbarItemModel item, FrameworkElement target)
    {
        var entries = new List<GlassMenuItemEntry>();

        if (item.Windows.Count > 1)
        {
            foreach (var win in item.Windows)
            {
                var winRef = win;
                entries.Add(new GlassMenuItemEntry
                {
                    Header = Truncate(win.Title, 38),
                    IconGlyph = "\uE8A7",
                    OnClick = () => _windowTracker.ActivateOrToggleWindow(winRef)
                });
            }
            entries.Add(GlassMenuItemEntry.Separator());
        }

        if (!string.IsNullOrWhiteSpace(item.ExecutablePath))
        {
            entries.Add(new GlassMenuItemEntry
            {
                Header = item.IsRunning ? "Yeni Pencere Aç" : $"{item.AppName} Başlat",
                IconGlyph = "\uE737",
                OnClick = () => WindowTrackerService.LaunchApplication(item.ExecutablePath, item.Arguments, item.WorkingDirectory)
            });
        }

        if (item.IsRunning && item.Windows.Count > 0)
        {
            IntPtr h = item.PrimaryHandle;
            entries.Add(new GlassMenuItemEntry
            {
                Header = "Küçült",
                IconGlyph = "\uE921",
                OnClick = () => WindowTrackerService.MinimizeWindow(h)
            });
            entries.Add(new GlassMenuItemEntry
            {
                Header = "Büyüt / Geri Yükle",
                IconGlyph = "\uE922",
                OnClick = () => WindowTrackerService.MaximizeOrRestoreWindow(h)
            });
        }

        entries.Add(GlassMenuItemEntry.Separator());

        if (!string.IsNullOrWhiteSpace(item.ExecutablePath))
        {
            entries.Add(new GlassMenuItemEntry
            {
                Header = item.IsPinned ? "Görev Çubuğundan Kaldır" : "Görev Çubuğuna Sabitle",
                IconGlyph = item.IsPinned ? "\uE77A" : "\uE718",
                OnClick = () => TogglePinForItem(item)
            });
        }

        if (!string.IsNullOrWhiteSpace(item.ProcessName))
        {
            entries.Add(new GlassMenuItemEntry
            {
                Header = $"'{item.ProcessName}' aktifken çubuğu gizle",
                IconGlyph = "\uED1A",
                OnClick = () => AddQuickAppRule(item.ProcessName, AppRuleAction.HideTaskbar)
            });
            entries.Add(new GlassMenuItemEntry
            {
                Header = $"'{item.ProcessName}' çubukta gösterme",
                IconGlyph = "\uE894",
                OnClick = () => AddQuickAppRule(item.ProcessName, AppRuleAction.ExcludeFromTaskbar)
            });
        }

        if (item.IsRunning && item.Windows.Count > 0)
        {
            entries.Add(GlassMenuItemEntry.Separator());
            entries.Add(new GlassMenuItemEntry
            {
                Header = item.Windows.Count > 1 ? "Tüm Pencereleri Kapat" : "Pencereyi Kapat",
                IconGlyph = "\uE8BB",
                IsDanger = true,
                OnClick = () =>
                {
                    foreach (var w in item.Windows) WindowTrackerService.CloseWindow(w.Handle);
                }
            });
        }

        GlassContextMenuWindow.ShowAtCursor(_configService.Current, _screen, entries);
    }

    private void TogglePinForItem(TaskbarItemModel item)
    {
        var cfg = _configService.Current;
        var existing = cfg.PinnedApps.FirstOrDefault(p =>
            p.ExecutablePath.Equals(item.ExecutablePath, StringComparison.OrdinalIgnoreCase));

        if (existing != null) cfg.PinnedApps.Remove(existing);
        else cfg.PinnedApps.Add(new PinnedAppEntry
        {
            Name = string.IsNullOrWhiteSpace(item.AppName) ? Path.GetFileNameWithoutExtension(item.ExecutablePath) : item.AppName,
            ExecutablePath = item.ExecutablePath
        });
        _configService.SaveAndNotify();
    }

    private void AddQuickAppRule(string procName, AppRuleAction action)
    {
        var cfg = _configService.Current;
        string normalized = WindowTrackerService.NormalizeProcessName(procName);
        var existing = cfg.AppRules.FirstOrDefault(r =>
            WindowTrackerService.NormalizeProcessName(r.ProcessName).Equals(normalized, StringComparison.OrdinalIgnoreCase));

        if (existing != null)
        {
            existing.Action = action;
            existing.Enabled = true;
        }
        else
        {
            cfg.AppRules.Add(new AppRuleEntry { ProcessName = normalized, Action = action, Enabled = true });
        }
        _configService.SaveAndNotify();
        _windowTracker.RefreshNow();
        _rulesService.EvaluateNow();
    }

    private void OnStatusPropertyChanged(object? sender, System.ComponentModel.PropertyChangedEventArgs e)
    {
        if (!Dispatcher.CheckAccess())
        {
            Dispatcher.BeginInvoke(SyncStatusWidgets);
            return;
        }
        SyncStatusWidgets();
    }

    private void SyncStatusWidgets()
    {
        if (_clockTimeText != null && _clockTimeText.Text != _statusService.TimeText)
            _clockTimeText.Text = _statusService.TimeText;
        if (_clockDateText != null && _clockDateText.Text != _statusService.DateText)
            _clockDateText.Text = _statusService.DateText;

        if (_volumeGlyphText != null && _volumeGlyphText.Text != _statusService.VolumeGlyph)
            _volumeGlyphText.Text = _statusService.VolumeGlyph;
        string volStr = _statusService.IsMuted ? "Sessiz" : $"{_statusService.VolumePercent}%";
        if (_volumePercentText != null && _volumePercentText.Text != volStr)
            _volumePercentText.Text = volStr;

        if (_networkGlyphText != null && _networkGlyphText.Text != _statusService.NetworkGlyph)
            _networkGlyphText.Text = _statusService.NetworkGlyph;
        if (_networkContainer != null)
        {
            object? tipVal = _configService.Current.ShowDockTooltips ? _statusService.NetworkTooltip : null;
            if (!Equals(_networkContainer.ToolTip, tipVal)) _networkContainer.ToolTip = tipVal;
        }

        if (_batteryContainer != null)
        {
            var vis = _statusService.HasBattery ? Visibility.Visible : Visibility.Collapsed;
            if (_batteryContainer.Visibility != vis) _batteryContainer.Visibility = vis;
            if (_statusService.HasBattery)
            {
                if (_batteryGlyphText != null) _batteryGlyphText.Text = _statusService.BatteryGlyph;
                if (_batteryPercentText != null) _batteryPercentText.Text = $"{_statusService.BatteryPercent}%";
                _batteryContainer.ToolTip = _configService.Current.ShowDockTooltips
                    ? (_statusService.IsCharging ? $"Pil: %{_statusService.BatteryPercent} (Şarj oluyor)" : $"Pil: %{_statusService.BatteryPercent}")
                    : null;
            }
        }
    }

    private void OnVisibilityRuleChanged(bool shouldHide, string reason)
    {
        if (!Dispatcher.CheckAccess())
        {
            Dispatcher.BeginInvoke(() =>
            {
                _isRuleHidden = shouldHide;
                ApplyVisibilityState();
            });
            return;
        }
        _isRuleHidden = shouldHide;
        ApplyVisibilityState();
    }

    private void ApplyVisibilityState()
    {
        bool hideNow = _isRuleHidden || _isManuallyHidden;
        var source = PresentationSource.FromVisual(this);
        double dpiY = source?.CompositionTarget?.TransformToDevice.M22 ?? 1.0;

        if (hideNow)
        {
            _autoHideTimer.Stop();
            _edgeProbeTimer.Stop();
            Visibility = Visibility.Hidden;
            UpdateWorkAreaIfPrimary(_configService.Current, dpiY);
        }
        else
        {
            Visibility = Visibility.Visible;
            if (_hwnd != IntPtr.Zero)
            {
                NativeMethods.SetWindowPos(_hwnd, NativeMethods.HWND_TOPMOST, 0, 0, 0, 0,
                    NativeMethods.SWP_NOMOVE | NativeMethods.SWP_NOSIZE | NativeMethods.SWP_NOACTIVATE | NativeMethods.SWP_SHOWWINDOW);
            }
            if (_configService.Current.AutoHide && !_edgeProbeTimer.IsEnabled)
            {
                _edgeProbeTimer.Start();
            }
            UpdateWorkAreaIfPrimary(_configService.Current, dpiY);
        }
    }

    private void HomeIndicator_MouseEnter(object sender, MouseEventArgs e)
    {
        if (_isAutoHidden)
        {
            _autoHideTimer.Stop();
            SetAutoHidden(false);
        }
    }

    private void Window_MouseEnter(object sender, MouseEventArgs e)
    {
        if (!_isAutoHidden)
        {
            _autoHideTimer.Stop();
        }
    }

    private void Window_MouseLeave(object sender, MouseEventArgs e)
    {
        if (_configService.Current.AutoHide && !_isAutoHidden && !_hasAnyFlyoutOpen())
        {
            _autoHideTimer.Stop();
            _autoHideTimer.Start();
        }
    }

    private void EdgeProbeTimer_Tick(object? sender, EventArgs e)
    {
        if (_isRuleHidden || _isManuallyHidden || !_configService.Current.AutoHide) return;
        if (!NativeMethods.GetCursorPos(out var pt)) return;

        var b = _screen.Bounds;
        var source = PresentationSource.FromVisual(this);
        double dpiX = source?.CompositionTarget?.TransformToDevice.M11 ?? 1.0;

        if (_isAutoHidden)
        {
            // STRICT iPhone Home Indicator trigger zone: ONLY opens when mouse hits the centered Home Indicator line!
            double halfPillPx = (SafeClamp(_configService.Current.HomeIndicatorWidth, 70, 260) / 2.0 + 10.0) * dpiX;
            double centerX = b.Left + b.Width / 2.0;
            bool inPillX = pt.X >= centerX - halfPillPx && pt.X <= centerX + halfPillPx;
            if (!inPillX) return;

            bool hitEdge = _configService.Current.Position == BarPosition.Top
                ? pt.Y <= b.Top + 10
                : pt.Y >= b.Bottom - 10;

            if (hitEdge)
            {
                _autoHideTimer.Stop();
                SetAutoHidden(false);
            }
        }
        else
        {
            if (IsMouseOver || _hasAnyFlyoutOpen())
            {
                _autoHideTimer.Stop();
                return;
            }

            bool inMonitorX = pt.X >= b.Left && pt.X <= b.Right;
            int band = (int)Math.Round(Height + 16);
            bool nearEdge = inMonitorX && (_configService.Current.Position == BarPosition.Top
                ? pt.Y <= b.Top + band
                : pt.Y >= b.Bottom - band);

            if (!nearEdge && !_autoHideTimer.IsEnabled)
            {
                _autoHideTimer.Start();
            }
        }
    }

    private void SetAutoHidden(bool hidden)
    {
        if (_isAutoHidden == hidden) return;
        _isAutoHidden = hidden;

        var cfg = _configService.Current;
        double dur = Math.Clamp(cfg.AnimationDurationMs, 80, 500);
        double offY = cfg.Position == BarPosition.Top ? -(Height + 8) : (Height + 8);

        var slideAnim = new DoubleAnimation
        {
            To = hidden ? offY : 0,
            Duration = TimeSpan.FromMilliseconds(dur),
            EasingFunction = new QuarticEase { EasingMode = EasingMode.EaseOut }
        };
        BarSlideTransform.BeginAnimation(TranslateTransform.YProperty, slideAnim);

        var dockOpAnim = new DoubleAnimation
        {
            To = hidden ? 0.0 : 1.0,
            Duration = TimeSpan.FromMilliseconds(dur * 0.8)
        };
        DockRow.BeginAnimation(OpacityProperty, dockOpAnim);
        DockRow.IsHitTestVisible = !hidden;

        // Smoothly fade in/out the centered iPhone Home Indicator pill when AutoHide is enabled
        if (hidden && cfg.AutoHide)
        {
            HomeIndicatorHitArea.Visibility = Visibility.Visible;
            HomeIndicatorHitArea.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(dur)));
        }
        else
        {
            var fadeOut = new DoubleAnimation(HomeIndicatorHitArea.Opacity, 0, TimeSpan.FromMilliseconds(dur * 0.6));
            fadeOut.Completed += (_, _) =>
            {
                if (!_isAutoHidden || !_configService.Current.AutoHide)
                {
                    HomeIndicatorHitArea.Visibility = Visibility.Collapsed;
                }
            };
            HomeIndicatorHitArea.BeginAnimation(OpacityProperty, fadeOut);
        }
    }

    private void Window_MouseRightButtonUp(object sender, MouseButtonEventArgs e)
    {
        var cfg = _configService.Current;
        var entries = new List<GlassMenuItemEntry>
        {
            new() { Header = "Kontrol Merkezi", IconGlyph = "\uE9E9", OnClick = () => _toggleControlCenterAction(_screen, null) },
            new() { Header = "NovaBar Ayarları...", IconGlyph = "\uE713", OnClick = _openSettingsAction },
            new()
            {
                Header = cfg.Position == BarPosition.Bottom ? "Üst Konuma Taşı" : "Alt Konuma Taşı",
                IconGlyph = "\uE74A",
                OnClick = () =>
                {
                    cfg.Position = cfg.Position == BarPosition.Bottom ? BarPosition.Top : BarPosition.Bottom;
                    _configService.SaveAndNotify();
                }
            },
            new()
            {
                Header = cfg.AutoHide ? "Otomatik Gizlemeyi Kapat" : "Otomatik Gizlemeyi Aç",
                IconGlyph = "\uE740",
                OnClick = () =>
                {
                    cfg.AutoHide = !cfg.AutoHide;
                    _configService.SaveAndNotify();
                }
            },
            GlassMenuItemEntry.Separator(),
            new()
            {
                Header = _nativeTaskbarService.IsNativeTaskbarHidden ? "Windows Görev Çubuğunu Geri Getir" : "Windows Görev Çubuğunu Gizle",
                IconGlyph = "\uE75B",
                OnClick = () =>
                {
                    cfg.HideNativeTaskbar = !_nativeTaskbarService.IsNativeTaskbarHidden;
                    _configService.SaveAndNotify();
                }
            },
            new()
            {
                Header = "Görev Yöneticisi",
                IconGlyph = "\uE9D9",
                OnClick = () => { try { Process.Start(new ProcessStartInfo("taskmgr.exe") { UseShellExecute = true }); } catch { } }
            },
            GlassMenuItemEntry.Separator(),
            new()
            {
                Header = "NovaBar'dan Çık",
                IconGlyph = "\uE7E8",
                IsDanger = true,
                OnClick = _exitAppAction
            }
        };

        GlassContextMenuWindow.ShowAtCursor(cfg, _screen, entries);
    }

    private void TriggerWindowClickWithGenie(WindowInfo win, FrameworkElement clickedIcon)
    {
        if (!_configService.Current.EnableWindowGenieAnimation)
        {
            _windowTracker.ActivateOrToggleWindow(win);
            return;
        }

        System.Windows.Point iconScreenPx;
        try
        {
            iconScreenPx = clickedIcon.PointToScreen(new System.Windows.Point(clickedIcon.ActualWidth / 2.0, clickedIcon.ActualHeight / 2.0));
        }
        catch
        {
            _windowTracker.ActivateOrToggleWindow(win);
            return;
        }

        if (NativeMethods.IsIconic(win.Handle))
        {
            _genieAnimator.PlayRestoreGenieAsync(win.Handle, _screen, iconScreenPx.X, iconScreenPx.Y,
                () => _windowTracker.ActivateOrToggleWindow(win));
        }
        else if (_windowTracker.IsWindowCurrentlyForeground(win))
        {
            _genieAnimator.PlayMinimizeGenie(win.Handle, _screen, iconScreenPx.X, iconScreenPx.Y,
                () => _windowTracker.ActivateOrToggleWindow(win));
        }
        else
        {
            // Switching between two already-visible windows: instant native focus switch
            _windowTracker.ActivateOrToggleWindow(win);
        }
    }

    private static void AnimateScale(ScaleTransform st, double to, double ms)
    {
        var anim = new DoubleAnimation
        {
            To = to,
            Duration = TimeSpan.FromMilliseconds(ms),
            EasingFunction = new QuadraticEase { EasingMode = EasingMode.EaseOut }
        };
        st.BeginAnimation(ScaleTransform.ScaleXProperty, anim);
        st.BeginAnimation(ScaleTransform.ScaleYProperty, anim);
    }

    private static Color ParseColor(string hex, Color fallback)
    {
        try
        {
            var obj = ColorConverter.ConvertFromString(hex);
            return obj is Color c ? c : fallback;
        }
        catch { return fallback; }
    }

    private static Brush ParseBrush(string hex, Color fallback)
    {
        var b = new SolidColorBrush(ParseColor(hex, fallback));
        b.Freeze();
        return b;
    }

    private static Brush MakeTintedAccentBrush(string hex, byte alpha)
    {
        Color c = ParseColor(hex, Color.FromRgb(88, 166, 255));
        var b = new SolidColorBrush(Color.FromArgb(alpha, c.R, c.G, c.B));
        b.Freeze();
        return b;
    }

    private static string Truncate(string s, int max)
        => s.Length <= max ? s : s[..(max - 1)] + "…";
}
