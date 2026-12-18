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
using VerticalAlignment = System.Windows.VerticalAlignment;

namespace NovaBar.Views;

public partial class VolumeFlyoutWindow : Window
{
    private readonly ConfigService _configService;
    private readonly SystemStatusService _statusService;
    private bool _updatingSlider;
    private bool _isClosingAnimated;
    private bool _outputsExpanded;
    private bool _inputsExpanded;
    private double _anchorBottomDipY;
    private double _anchorTopDipY;
    private BarPosition _anchorBarPos;
    private DateTime _lastClosedUtc = DateTime.MinValue;

    public bool WasJustClosed => (DateTime.UtcNow - _lastClosedUtc).TotalMilliseconds < 320;

    public VolumeFlyoutWindow(ConfigService configService, SystemStatusService statusService)
    {
        InitializeComponent();
        _configService = configService;
        _statusService = statusService;

        SourceInitialized += (_, _) =>
        {
            IntPtr hwnd = new WindowInteropHelper(this).Handle;
            long exStyle = NativeMethods.GetWindowLongPtr(hwnd, NativeMethods.GWL_EXSTYLE).ToInt64();
            exStyle |= NativeMethods.WS_EX_TOOLWINDOW;
            NativeMethods.SetWindowLongPtr(hwnd, NativeMethods.GWL_EXSTYLE, new IntPtr(exStyle));
        };

        // Keep bottom-docked panel smoothly pinned above the taskbar as accordions expand/collapse!
        SizeChanged += (_, _) =>
        {
            if (IsVisible && _anchorBarPos == BarPosition.Bottom && _anchorBottomDipY > 0)
            {
                Top = _anchorBottomDipY - ActualHeight;
            }
        };

        _statusService.PropertyChanged += OnStatusChanged;
    }

    public void ShowNearTaskbar(Screen screen, TaskbarConfig cfg, double? anchorCenterDipX)
    {
        _isClosingAnimated = false;
        _outputsExpanded = false;
        _inputsExpanded = false;

        // Reset accordions cleanly collapsed for a compact initial open
        ResetAccordionInstant(OutputsExpandHost, ChevronOutRotate);
        ResetAccordionInstant(InputsExpandHost, ChevronInRotate);

        ApplyTheme(cfg);
        _statusService.UpdateHardwareStatus();
        SyncVolumeUI();
        PopulateDevices(cfg);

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
        double panelH = ActualHeight > 0 ? ActualHeight : 230;

        double targetLeft = anchorCenterDipX.HasValue
            ? anchorCenterDipX.Value - panelW / 2.0
            : scrLeft + scrW - panelW - 14;
        Left = Math.Clamp(targetLeft, scrLeft + 8, Math.Max(scrLeft + 8, scrLeft + scrW - panelW - 8));

        double barOffset = cfg.BarHeight + cfg.VerticalMargin + 6;
        _anchorBarPos = cfg.Position;
        _anchorTopDipY = scrTop + barOffset;
        _anchorBottomDipY = scrTop + scrH - barOffset;

        Top = cfg.Position == BarPosition.Top
            ? _anchorTopDipY
            : _anchorBottomDipY - panelH;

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
        Brush cardBg = ThemeHelper.CreateGlassCardSurface(cfg, isActive: false);
        Brush subtleBorder = ThemeHelper.FreezeBrush(Color.FromArgb(30, 255, 255, 255));

        Resources["VolAccentBrush"] = accentBrush;

        PanelBorder.Background = ThemeHelper.CreateLiquidGlassSurface(cfg, opacityMultiplier: 1.15);
        PanelBorder.BorderBrush = ThemeHelper.CreateLiquidGlassRimBorder(cfg);
        SheenOverlay.Background = ThemeHelper.CreateSubtleGlassSheen(cfg);

        foreach (var card in new[] { CardVol, CardOutputs, CardInputs })
        {
            card.Background = cardBg;
            card.BorderBrush = subtleBorder;
        }

        LblVolHeader.Foreground = textBrush;
        TxtVolPct.Foreground = mutedBrush;
        GlyphVol.Foreground = textBrush;

        GlyphOutHeader.Foreground = accentBrush;
        LblOutHeader.Foreground = textBrush;
        SubActiveOutput.Foreground = mutedBrush;
        ChevronOutputs.Foreground = mutedBrush;

        GlyphInHeader.Foreground = accentBrush;
        LblInHeader.Foreground = textBrush;
        SubActiveInput.Foreground = mutedBrush;
        ChevronInputs.Foreground = mutedBrush;

        LblSoundSettings.Foreground = mutedBrush;
        GlyphSoundArrow.Foreground = mutedBrush;
        BtnSoundSettings.Background = ThemeHelper.FreezeBrush(Color.FromArgb(16, 255, 255, 255));
    }

    private void HeaderOutputs_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        _outputsExpanded = !_outputsExpanded;
        AnimateAccordion(OutputsExpandHost, OutputDevicesPanel, ChevronOutRotate, _outputsExpanded, 145);
    }

    private void HeaderInputs_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        _inputsExpanded = !_inputsExpanded;
        AnimateAccordion(InputsExpandHost, InputDevicesPanel, ChevronInRotate, _inputsExpanded, 130);
    }

    private static void ResetAccordionInstant(Border host, RotateTransform chevronRotate)
    {
        host.BeginAnimation(HeightProperty, null);
        host.BeginAnimation(OpacityProperty, null);
        chevronRotate.BeginAnimation(RotateTransform.AngleProperty, null);
        host.Height = 0;
        host.Opacity = 0;
        chevronRotate.Angle = 0;
    }

    private static void AnimateAccordion(Border host, StackPanel content, RotateTransform chevronRotate, bool expand, double maxHeight)
    {
        double targetH = 0;
        if (expand)
        {
            content.Measure(new System.Windows.Size(270, double.PositiveInfinity));
            targetH = Math.Min(maxHeight, content.DesiredSize.Height + 10);
        }

        var ease = new QuarticEase { EasingMode = EasingMode.EaseOut };
        var dur = TimeSpan.FromMilliseconds(200);

        host.BeginAnimation(HeightProperty, new DoubleAnimation(host.ActualHeight, targetH, dur) { EasingFunction = ease });
        host.BeginAnimation(OpacityProperty, new DoubleAnimation(host.Opacity, expand ? 1.0 : 0.0, TimeSpan.FromMilliseconds(170)));
        chevronRotate.BeginAnimation(RotateTransform.AngleProperty, new DoubleAnimation(chevronRotate.Angle, expand ? 180 : 0, dur) { EasingFunction = ease });
    }

    private void PopulateDevices(TaskbarConfig cfg)
    {
        var outputs = CoreAudioInterop.GetAudioDevices(inputDevices: false);
        var inputs = CoreAudioInterop.GetAudioDevices(inputDevices: true);

        SubActiveOutput.Text = outputs.FirstOrDefault(d => d.IsDefault)?.Name ?? "Aktif çıkış cihazı yok";
        SubActiveInput.Text = inputs.FirstOrDefault(d => d.IsDefault)?.Name ?? "Aktif mikrofon yok";

        RenderDeviceList(OutputDevicesPanel, outputs, cfg);
        RenderDeviceList(InputDevicesPanel, inputs, cfg);
    }

    private void RenderDeviceList(StackPanel panel, List<AudioDeviceInfo> devices, TaskbarConfig cfg)
    {
        panel.Children.Clear();
        Brush textBrush = ThemeHelper.ParseBrush(cfg.TextColorHex, Colors.White);
        Brush mutedBrush = ThemeHelper.ParseBrush(cfg.MutedTextColorHex, Color.FromRgb(167, 180, 204));
        Brush accentBrush = ThemeHelper.ParseBrush(cfg.AccentColorHex, Color.FromRgb(88, 166, 255));
        Brush hoverBg = ThemeHelper.FreezeBrush(Color.FromArgb(28, 255, 255, 255));
        Color ac = ThemeHelper.ParseColor(cfg.AccentColorHex, Color.FromRgb(88, 166, 255));
        Brush activeBg = ThemeHelper.FreezeBrush(Color.FromArgb(46, ac.R, ac.G, ac.B));

        if (devices.Count == 0)
        {
            panel.Children.Add(new TextBlock
            {
                Text = "Aktif cihaz bulunamadı",
                Foreground = mutedBrush,
                FontSize = 11.5,
                Margin = new Thickness(4, 4, 4, 4)
            });
            return;
        }

        foreach (var dev in devices)
        {
            var deviceRef = dev;
            Brush normalBg = dev.IsDefault ? activeBg : Brushes.Transparent;

            var row = new Border
            {
                Background = normalBg,
                CornerRadius = new CornerRadius(9),
                Padding = new Thickness(8, 6, 8, 6),
                Margin = new Thickness(0, 0, 0, 3),
                Cursor = System.Windows.Input.Cursors.Hand
            };

            var dock = new DockPanel();
            var check = new TextBlock
            {
                FontFamily = new System.Windows.Media.FontFamily("Segoe MDL2 Assets"),
                Text = dev.IsDefault ? "\uE73E" : "\uE915",
                FontSize = dev.IsDefault ? 12 : 8,
                Foreground = dev.IsDefault ? accentBrush : mutedBrush,
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(0, 0, 8, 0),
                Width = 14,
                TextAlignment = TextAlignment.Center
            };
            DockPanel.SetDock(check, Dock.Left);
            dock.Children.Add(check);

            var nameTxt = new TextBlock
            {
                Text = dev.Name,
                Foreground = dev.IsDefault ? textBrush : mutedBrush,
                FontWeight = dev.IsDefault ? FontWeights.SemiBold : FontWeights.Normal,
                FontSize = 11.5,
                TextTrimming = TextTrimming.CharacterEllipsis,
                VerticalAlignment = VerticalAlignment.Center
            };
            dock.Children.Add(nameTxt);
            row.Child = dock;

            row.MouseEnter += (_, _) => { if (!deviceRef.IsDefault) row.Background = hoverBg; };
            row.MouseLeave += (_, _) => row.Background = normalBg;
            row.MouseLeftButtonUp += (_, e) =>
            {
                e.Handled = true;
                if (CoreAudioInterop.SetDefaultAudioDevice(deviceRef.Id))
                {
                    _statusService.UpdateHardwareStatus();
                    SyncVolumeUI();
                    PopulateDevices(_configService.Current);
                }
            };

            panel.Children.Add(row);
        }
    }

    private void OnStatusChanged(object? sender, System.ComponentModel.PropertyChangedEventArgs e)
    {
        if (!IsVisible) return;
        if (!Dispatcher.CheckAccess())
        {
            Dispatcher.BeginInvoke(SyncVolumeUI);
            return;
        }
        SyncVolumeUI();
    }

    private void SyncVolumeUI()
    {
        _updatingSlider = true;
        SliderVol.Value = _statusService.VolumePercent;
        TxtVolPct.Text = _statusService.IsMuted ? "Sessiz" : $"{_statusService.VolumePercent}%";
        GlyphVol.Text = _statusService.VolumeGlyph;
        _updatingSlider = false;
    }

    private void SliderVol_ValueChanged(object sender, RoutedPropertyChangedEventArgs<double> e)
    {
        if (_updatingSlider) return;
        int val = (int)Math.Round(e.NewValue);
        _statusService.SetVolume(val);
        TxtVolPct.Text = $"{val}%";
        GlyphVol.Text = _statusService.VolumeGlyph;
    }

    private void BtnMute_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        _statusService.ToggleMute();
        SyncVolumeUI();
    }

    private void BtnSoundSettings_Click(object sender, MouseButtonEventArgs e)
    {
        DismissAnimated();
        ControlCenterService.OpenWindowsSetting("ms-settings:sound");
    }

    private void Window_Deactivated(object? sender, EventArgs e) => DismissAnimated();

    private void Window_KeyDown(object sender, System.Windows.Input.KeyEventArgs e)
    {
        if (e.Key == Key.Escape) DismissAnimated();
    }

    public void Cleanup()
    {
        _statusService.PropertyChanged -= OnStatusChanged;
    }
}
