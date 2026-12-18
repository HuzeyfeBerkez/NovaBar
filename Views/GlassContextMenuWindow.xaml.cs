using System.Windows;
using System.Windows.Controls;
using System.Windows.Forms;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using NovaBar.Interop;
using NovaBar.Models;
using NovaBar.Services;
using Brush = System.Windows.Media.Brush;
using Brushes = System.Windows.Media.Brushes;
using Color = System.Windows.Media.Color;
using FontFamily = System.Windows.Media.FontFamily;
using VerticalAlignment = System.Windows.VerticalAlignment;

namespace NovaBar.Views;

public sealed class GlassMenuItemEntry
{
    public string Header { get; init; } = string.Empty;
    public string? IconGlyph { get; init; }
    public bool IsSeparator { get; init; }
    public bool IsDanger { get; init; }
    public Action? OnClick { get; init; }

    public static GlassMenuItemEntry Separator() => new() { IsSeparator = true };
}

/// <summary>
/// Soft-animated Liquid Glass right-click menu with a full-virtual-screen invisible click-catcher.
/// Clicking anywhere outside swallows that first click (preventing accidental clicks on underlying apps)
/// and smoothly animates the menu closed.
/// </summary>
public partial class GlassContextMenuWindow : Window
{
    private static GlassContextMenuWindow? _activeInstance;
    private readonly TaskbarConfig _cfg;
    private bool _isClosing;

    public static bool IsAnyOpen => _activeInstance != null && _activeInstance.IsVisible;

    private GlassContextMenuWindow(TaskbarConfig cfg, IEnumerable<GlassMenuItemEntry> entries)
    {
        InitializeComponent();
        _cfg = cfg;

        SourceInitialized += (_, _) =>
        {
            IntPtr hwnd = new WindowInteropHelper(this).Handle;
            long ex = NativeMethods.GetWindowLongPtr(hwnd, NativeMethods.GWL_EXSTYLE).ToInt64();
            ex |= NativeMethods.WS_EX_TOOLWINDOW;
            NativeMethods.SetWindowLongPtr(hwnd, NativeMethods.GWL_EXSTYLE, new IntPtr(ex));
        };

        BuildMenuVisuals(cfg, entries);
    }

    public static void ShowAtCursor(TaskbarConfig cfg, Screen screen, IEnumerable<GlassMenuItemEntry> entries)
    {
        if (_activeInstance != null)
        {
            try { _activeInstance.Close(); } catch { }
            _activeInstance = null;
        }

        var win = new GlassContextMenuWindow(cfg, entries);
        _activeInstance = win;
        win.Closed += (_, _) =>
        {
            if (ReferenceEquals(_activeInstance, win)) _activeInstance = null;
        };
        win.OpenPositioned(screen);
    }

    public static void DismissActive()
    {
        _activeInstance?.DismissAnimated();
    }

    private void BuildMenuVisuals(TaskbarConfig cfg, IEnumerable<GlassMenuItemEntry> entries)
    {
        Brush textBrush = ThemeHelper.ParseBrush(cfg.TextColorHex, Colors.White);
        Brush mutedBrush = ThemeHelper.ParseBrush(cfg.MutedTextColorHex, Color.FromRgb(167, 180, 204));
        Brush dangerBrush = ThemeHelper.FreezeBrush(Color.FromRgb(255, 130, 140));
        Brush hoverBrush = ThemeHelper.FreezeBrush(Color.FromArgb(34, 255, 255, 255));
        Brush dangerHoverBrush = ThemeHelper.FreezeBrush(Color.FromArgb(42, 235, 75, 90));
        Brush sepBrush = ThemeHelper.FreezeBrush(Color.FromArgb(26, 255, 255, 255));

        MenuCard.Background = ThemeHelper.CreateLiquidGlassSurface(cfg, opacityMultiplier: 1.24);
        MenuCard.BorderBrush = ThemeHelper.CreateLiquidGlassRimBorder(cfg);
        MenuSheen.Background = ThemeHelper.CreateSubtleGlassSheen(cfg);

        foreach (var entry in entries)
        {
            if (entry.IsSeparator)
            {
                ItemsStack.Children.Add(new Border
                {
                    Height = 1,
                    Background = sepBrush,
                    Margin = new Thickness(8, 4, 8, 4)
                });
                continue;
            }

            var itemRef = entry;
            var row = new Border
            {
                Background = Brushes.Transparent,
                CornerRadius = new CornerRadius(8),
                Padding = new Thickness(10, 7, 12, 7),
                Margin = new Thickness(1, 1, 1, 1),
                Cursor = System.Windows.Input.Cursors.Hand
            };

            var dock = new DockPanel();
            if (!string.IsNullOrEmpty(entry.IconGlyph))
            {
                var glyph = new TextBlock
                {
                    FontFamily = new FontFamily("Segoe MDL2 Assets"),
                    Text = entry.IconGlyph,
                    FontSize = 12.5,
                    Width = 18,
                    Foreground = entry.IsDanger ? dangerBrush : mutedBrush,
                    VerticalAlignment = VerticalAlignment.Center,
                    Margin = new Thickness(0, 0, 8, 0)
                };
                DockPanel.SetDock(glyph, Dock.Left);
                dock.Children.Add(glyph);
            }

            var label = new TextBlock
            {
                Text = entry.Header,
                FontSize = 12.5,
                Foreground = entry.IsDanger ? dangerBrush : textBrush,
                VerticalAlignment = VerticalAlignment.Center,
                TextTrimming = TextTrimming.CharacterEllipsis
            };
            dock.Children.Add(label);
            row.Child = dock;

            row.MouseEnter += (_, _) => row.Background = itemRef.IsDanger ? dangerHoverBrush : hoverBrush;
            row.MouseLeave += (_, _) => row.Background = Brushes.Transparent;
            row.MouseLeftButtonUp += (_, e) =>
            {
                e.Handled = true;
                var act = itemRef.OnClick;
                DismissAnimated(() => act?.Invoke());
            };

            ItemsStack.Children.Add(row);
        }
    }

    private void OpenPositioned(Screen screen)
    {
        // Cover the entire virtual desktop across all monitors so any outside click is swallowed cleanly
        Left = SystemParameters.VirtualScreenLeft;
        Top = SystemParameters.VirtualScreenTop;
        Width = SystemParameters.VirtualScreenWidth;
        Height = SystemParameters.VirtualScreenHeight;

        Opacity = 0;
        Show();
        UpdateLayout();

        var src = PresentationSource.FromVisual(this);
        double dpiX = src?.CompositionTarget?.TransformToDevice.M11 ?? 1.0;
        double dpiY = src?.CompositionTarget?.TransformToDevice.M22 ?? 1.0;

        NativeMethods.GetCursorPos(out var cursorPx);
        double cursorDipX = cursorPx.X / dpiX;
        double cursorDipY = cursorPx.Y / dpiY;

        double scrLeft = screen.Bounds.Left / dpiX;
        double scrTop = screen.Bounds.Top / dpiY;
        double scrRight = screen.Bounds.Right / dpiX;
        double scrBottom = screen.Bounds.Bottom / dpiY;

        MenuCard.Measure(new System.Windows.Size(300, 700));
        double cardW = Math.Max(MenuCard.DesiredSize.Width, 210);
        double cardH = Math.Max(MenuCard.DesiredSize.Height, 60);

        double barClearance = _cfg.BarHeight + _cfg.VerticalMargin + 8;
        double desiredScreenX = cursorDipX - cardW * 0.35;
        double desiredScreenY = _cfg.Position == BarPosition.Top
            ? Math.Max(cursorDipY + 8, scrTop + barClearance)
            : Math.Min(cursorDipY - cardH - 10, scrBottom - barClearance - cardH);

        double clampedX = Math.Clamp(desiredScreenX, scrLeft + 8, Math.Max(scrLeft + 8, scrRight - cardW - 8));
        double clampedY = Math.Clamp(desiredScreenY, scrTop + 8, Math.Max(scrTop + 8, scrBottom - cardH - 8));

        // Convert screen DIP coordinates into local Canvas coordinates (relative to VirtualScreenLeft/Top)
        Canvas.SetLeft(MenuCard, clampedX - Left);
        Canvas.SetTop(MenuCard, clampedY - Top);

        Opacity = 1;
        Activate();

        double slideFromY = _cfg.Position == BarPosition.Top ? -12 : 12;
        ThemeHelper.AnimateSmoothPopIn(MenuCard, MenuTranslate, MenuScale, slideFromY, Math.Max(155, _cfg.AnimationDurationMs));
    }

    public void DismissAnimated(Action? afterClose = null)
    {
        if (_isClosing) return;
        _isClosing = true;

        double toY = _cfg.Position == BarPosition.Top ? -10 : 10;
        ThemeHelper.AnimateSmoothPopOut(MenuCard, MenuTranslate, MenuScale, toY, _cfg.AnimationDurationMs, () =>
        {
            try { Close(); } catch { }
            afterClose?.Invoke();
        });
    }

    private void MenuCard_MouseDown(object sender, MouseButtonEventArgs e)
    {
        // Keep clicks inside the menu card from triggering backdrop dismissal
        e.Handled = true;
    }

    private void Backdrop_MouseDown(object sender, MouseButtonEventArgs e)
    {
        // SWALLOW the outside click so underlying apps/buttons do NOT activate; just smoothly dismiss the menu!
        e.Handled = true;
        DismissAnimated();
    }

    private void Window_Deactivated(object? sender, EventArgs e)
    {
        DismissAnimated();
    }

    private void Window_KeyDown(object sender, System.Windows.Input.KeyEventArgs e)
    {
        if (e.Key == Key.Escape)
        {
            e.Handled = true;
            DismissAnimated();
        }
    }
}
