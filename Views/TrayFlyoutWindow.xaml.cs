using System.Windows;
using System.Windows.Controls;
using System.Windows.Forms;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Animation;
using NovaBar.Interop;
using NovaBar.Models;
using NovaBar.Services;
using Brush = System.Windows.Media.Brush;
using Brushes = System.Windows.Media.Brushes;
using Color = System.Windows.Media.Color;
using HorizontalAlignment = System.Windows.HorizontalAlignment;
using Image = System.Windows.Controls.Image;
using VerticalAlignment = System.Windows.VerticalAlignment;

namespace NovaBar.Views;

public partial class TrayFlyoutWindow : Window
{
    private readonly ConfigService _configService;
    private readonly SystemTrayService _trayService;
    private Screen _currentScreen = Screen.PrimaryScreen ?? Screen.AllScreens[0];
    private bool _isClosingAnimated;
    private bool _openingContextMenu;
    private DateTime _lastClosedUtc = DateTime.MinValue;

    public bool WasJustClosed => (DateTime.UtcNow - _lastClosedUtc).TotalMilliseconds < 320;

    public TrayFlyoutWindow(ConfigService configService, SystemTrayService trayService)
    {
        InitializeComponent();
        _configService = configService;
        _trayService = trayService;

        SourceInitialized += (_, _) =>
        {
            IntPtr hwnd = new WindowInteropHelper(this).Handle;
            long ex = NativeMethods.GetWindowLongPtr(hwnd, NativeMethods.GWL_EXSTYLE).ToInt64();
            ex |= NativeMethods.WS_EX_TOOLWINDOW;
            NativeMethods.SetWindowLongPtr(hwnd, NativeMethods.GWL_EXSTYLE, new IntPtr(ex));
        };
    }

    public void ShowNearTaskbar(Screen screen, TaskbarConfig cfg, double? anchorCenterDipX)
    {
        _currentScreen = screen;
        _isClosingAnimated = false;
        _openingContextMenu = false;

        ApplyTheme(cfg);
        PopulateTrayApps(cfg);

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
        double panelH = ActualHeight > 0 ? ActualHeight : 180;

        double targetLeft = anchorCenterDipX.HasValue
            ? anchorCenterDipX.Value - panelW / 2.0
            : scrLeft + scrW - panelW - 14;
        Left = Math.Clamp(targetLeft, scrLeft + 8, Math.Max(scrLeft + 8, scrLeft + scrW - panelW - 8));

        double barOffset = cfg.BarHeight + cfg.VerticalMargin + 6;
        Top = cfg.Position == BarPosition.Top
            ? scrTop + barOffset
            : scrTop + scrH - barOffset - panelH;

        Opacity = 1;
        Activate();
        double slideFromY = cfg.Position == BarPosition.Top ? -14 : 14;
        ThemeHelper.AnimateSmoothPopIn(PanelBorder, PanelTranslate, PanelScale, slideFromY, Math.Max(170, cfg.AnimationDurationMs + 25));
    }

    public void DismissAnimated()
    {
        if (!IsVisible || _isClosingAnimated) return;
        _isClosingAnimated = true;
        _lastClosedUtc = DateTime.UtcNow;

        var cfg = _configService.Current;
        double toY = cfg.Position == BarPosition.Top ? -12 : 12;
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

        PanelBorder.Background = ThemeHelper.CreateLiquidGlassSurface(cfg, opacityMultiplier: 1.15);
        PanelBorder.BorderBrush = ThemeHelper.CreateLiquidGlassRimBorder(cfg);
        SheenOverlay.Background = ThemeHelper.CreateSubtleGlassSheen(cfg);

        GridCard.Background = ThemeHelper.CreateGlassCardSurface(cfg, isActive: false);
        GridCard.BorderBrush = ThemeHelper.FreezeBrush(Color.FromArgb(28, 255, 255, 255));

        LblHeader.Foreground = textBrush;
        TxtCount.Foreground = accentBrush;
        TxtHoveredApp.Foreground = mutedBrush;
    }

    private void PopulateTrayApps(TaskbarConfig cfg)
    {
        IconsGrid.Children.Clear();
        var apps = _trayService.GetRunningTrayApps();
        TxtCount.Text = apps.Count.ToString();
        TxtHoveredApp.Text = apps.Count > 0
            ? "Sol tık: Aç • Sağ tık: Uygulama Menüsü"
            : "Arka planda çalışan tepsi uygulaması bulunamadı";

        // Tight symmetrical columns (3 or 4 columns matching exact item count so there is ZERO empty gap!)
        int cols = apps.Count switch
        {
            <= 1 => 1,
            2 => 2,
            3 or 6 or 9 => 3,
            _ => 4
        };
        IconsGrid.Columns = cols;
        Width = cols >= 4 ? 268 : 244;

        Brush hoverBg = ThemeHelper.FreezeBrush(Color.FromArgb(30, 255, 255, 255));
        Brush accentBrush = ThemeHelper.ParseBrush(cfg.AccentColorHex, Color.FromRgb(88, 166, 255));

        foreach (var app in apps)
        {
            var appRef = app;
            var tile = new Border
            {
                Height = 48,
                CornerRadius = new CornerRadius(11),
                Margin = new Thickness(2.5),
                Background = Brushes.Transparent,
                Cursor = System.Windows.Input.Cursors.Hand,
                RenderTransformOrigin = new System.Windows.Point(0.5, 0.5),
                RenderTransform = new ScaleTransform(1.0, 1.0)
            };

            if (app.Icon != null)
            {
                tile.Child = new Image
                {
                    Source = app.Icon,
                    Width = 24,
                    Height = 24,
                    Stretch = Stretch.Uniform,
                    HorizontalAlignment = HorizontalAlignment.Center,
                    VerticalAlignment = VerticalAlignment.Center
                };
            }
            else
            {
                tile.Child = new Border
                {
                    Width = 24,
                    Height = 24,
                    CornerRadius = new CornerRadius(7),
                    Background = accentBrush,
                    Child = new TextBlock
                    {
                        Text = string.IsNullOrEmpty(app.DisplayName) ? "?" : app.DisplayName[..1].ToUpperInvariant(),
                        Foreground = Brushes.White,
                        FontWeight = FontWeights.Bold,
                        FontSize = 11.5,
                        HorizontalAlignment = HorizontalAlignment.Center,
                        VerticalAlignment = VerticalAlignment.Center
                    }
                };
            }

            tile.MouseEnter += (_, _) =>
            {
                tile.Background = hoverBg;
                TxtHoveredApp.Text = appRef.DisplayName;
                if (tile.RenderTransform is ScaleTransform st) AnimateScale(st, 1.09, 100);
            };
            tile.MouseLeave += (_, _) =>
            {
                tile.Background = Brushes.Transparent;
                if (tile.RenderTransform is ScaleTransform st) AnimateScale(st, 1.0, 110);
            };
            tile.MouseLeftButtonUp += (_, e) =>
            {
                e.Handled = true;
                Hide();
                _lastClosedUtc = DateTime.UtcNow;
                if (appRef.NativeIcon == null || !TrayProxyService.SendNativeLeftClick(appRef.NativeIcon))
                {
                    SystemTrayService.ActivateOrOpenTrayApp(appRef);
                }
            };
            tile.MouseRightButtonUp += (_, e) =>
            {
                e.Handled = true;
                _openingContextMenu = true;
                Hide();
                _lastClosedUtc = DateTime.UtcNow;

                // Invoke the application's OWN NATIVE right-click tray menu right at the cursor!
                if (appRef.NativeIcon != null && TrayProxyService.SendNativeRightClick(appRef.NativeIcon))
                {
                    return;
                }

                // Graceful fallback for apps that didn't re-register on TaskbarCreated
                GlassContextMenuWindow.ShowAtCursor(_configService.Current, _currentScreen, new[]
                {
                    new GlassMenuItemEntry
                    {
                        Header = $"{appRef.DisplayName} Aç",
                        IconGlyph = "\uE8A7",
                        OnClick = () => SystemTrayService.ActivateOrOpenTrayApp(appRef)
                    },
                    new GlassMenuItemEntry
                    {
                        Header = "Dosya Konumunu Aç",
                        IconGlyph = "\uE8B7",
                        OnClick = () => SystemTrayService.OpenFileLocation(appRef)
                    },
                    GlassMenuItemEntry.Separator(),
                    new GlassMenuItemEntry
                    {
                        Header = "Arka Plan İşlemini Kapat",
                        IconGlyph = "\uE8BB",
                        IsDanger = true,
                        OnClick = () => SystemTrayService.TerminateTrayApp(appRef)
                    }
                });
            };

            IconsGrid.Children.Add(tile);
        }
    }

    private static void AnimateScale(ScaleTransform st, double to, double ms)
    {
        var anim = new DoubleAnimation(to, TimeSpan.FromMilliseconds(ms))
        {
            EasingFunction = new QuadraticEase { EasingMode = EasingMode.EaseOut }
        };
        st.BeginAnimation(ScaleTransform.ScaleXProperty, anim);
        st.BeginAnimation(ScaleTransform.ScaleYProperty, anim);
    }

    private void Window_Deactivated(object? sender, EventArgs e)
    {
        if (!_openingContextMenu) DismissAnimated();
    }

    private void Window_KeyDown(object sender, System.Windows.Input.KeyEventArgs e)
    {
        if (e.Key == Key.Escape) DismissAnimated();
    }
}
