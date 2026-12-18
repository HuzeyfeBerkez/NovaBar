using System.Globalization;
using System.Windows;
using System.Windows.Controls;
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
using HorizontalAlignment = System.Windows.HorizontalAlignment;
using VerticalAlignment = System.Windows.VerticalAlignment;

namespace NovaBar.Views;

public partial class CalendarFlyoutWindow : Window
{
    private static readonly CultureInfo TrCulture = new("tr-TR");
    private readonly ConfigService _configService;
    private readonly DispatcherTimer _tickTimer;

    private DateTime _displayedMonth = new(DateTime.Today.Year, DateTime.Today.Month, 1);
    private DateTime _selectedDate = DateTime.Today;
    private bool _isClosingAnimated;
    private DateTime _lastClosedUtc = DateTime.MinValue;

    // Timer / Stopwatch state (persists while flyout is closed!)
    private bool _isStopwatchMode;
    private bool _timerRunning;
    private TimeSpan _timerDuration = TimeSpan.FromMinutes(25);
    private TimeSpan _timerRemaining = TimeSpan.FromMinutes(25);
    private TimeSpan _stopwatchElapsed = TimeSpan.Zero;

    public bool WasJustClosed => (DateTime.UtcNow - _lastClosedUtc).TotalMilliseconds < 320;

    public CalendarFlyoutWindow(ConfigService configService)
    {
        InitializeComponent();
        _configService = configService;

        _tickTimer = new DispatcherTimer(DispatcherPriority.Normal, Dispatcher)
        {
            Interval = TimeSpan.FromSeconds(1)
        };
        _tickTimer.Tick += TickTimer_Tick;

        SourceInitialized += (_, _) =>
        {
            IntPtr hwnd = new WindowInteropHelper(this).Handle;
            long exStyle = NativeMethods.GetWindowLongPtr(hwnd, NativeMethods.GWL_EXSTYLE).ToInt64();
            exStyle |= NativeMethods.WS_EX_TOOLWINDOW;
            NativeMethods.SetWindowLongPtr(hwnd, NativeMethods.GWL_EXSTYLE, new IntPtr(exStyle));
        };

        BuildWeekdayHeaders();
    }

    public void ShowNearTaskbar(Screen screen, TaskbarConfig cfg, double? anchorCenterDipX)
    {
        _isClosingAnimated = false;
        _displayedMonth = new DateTime(_selectedDate.Year, _selectedDate.Month, 1);
        ApplyTheme(cfg);
        UpdateClockHeader();
        RenderCalendarDays(cfg);
        UpdateTimerUI();

        if (!_tickTimer.IsEnabled) _tickTimer.Start();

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
        double panelH = ActualHeight > 0 ? ActualHeight : 450;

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
        double slideFromY = cfg.Position == BarPosition.Top ? -16 : 16;
        ThemeHelper.AnimateSmoothPopIn(PanelBorder, PanelTranslate, PanelScale, slideFromY, Math.Max(170, cfg.AnimationDurationMs + 30));
    }

    public void DismissAnimated()
    {
        if (!IsVisible || _isClosingAnimated) return;
        _isClosingAnimated = true;
        _lastClosedUtc = DateTime.UtcNow;

        if (!_timerRunning) _tickTimer.Stop();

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
        Brush chipBg = ThemeHelper.FreezeBrush(Color.FromArgb(22, 255, 255, 255));

        PanelBorder.Background = ThemeHelper.CreateLiquidGlassSurface(cfg, opacityMultiplier: 1.15);
        PanelBorder.BorderBrush = ThemeHelper.CreateLiquidGlassRimBorder(cfg);
        SheenOverlay.Background = ThemeHelper.CreateSubtleGlassSheen(cfg);

        foreach (var card in new[] { CardClockHeader, CardCalendar, CardTimer })
        {
            card.Background = cardBg;
            card.BorderBrush = subtleBorder;
        }

        TxtBigTime.Foreground = textBrush;
        TxtBigSeconds.Foreground = mutedBrush;
        TxtFullDate.Foreground = mutedBrush;
        TxtWeekInfo.Foreground = accentBrush;
        TxtMonthYear.Foreground = textBrush;
        LblToday.Foreground = accentBrush;
        GlyphPrevMonth.Foreground = textBrush;
        GlyphNextMonth.Foreground = textBrush;
        GlyphTimer.Foreground = accentBrush;
        LblTimerTitle.Foreground = textBrush;
        TxtTimerDisplay.Foreground = textBrush;
        GlyphTimerReset.Foreground = textBrush;

        foreach (var btn in new[] { BtnToday, BtnPrevMonth, BtnNextMonth, Preset5, Preset15, Preset25, PresetSw, BtnTimerReset })
        {
            btn.Background = chipBg;
        }
        foreach (var lbl in new[] { LblP5, LblP15, LblP25, LblPSw })
        {
            lbl.Foreground = mutedBrush;
        }
        BtnTimerStartPause.Background = accentBrush;

        foreach (UIElement child in WeekdayHeaderGrid.Children)
        {
            if (child is TextBlock tb) tb.Foreground = mutedBrush;
        }

        RenderCalendarDays(cfg);
    }

    private void BuildWeekdayHeaders()
    {
        WeekdayHeaderGrid.Children.Clear();
        string[] days = { "Pzt", "Sal", "Çar", "Per", "Cum", "Cmt", "Paz" };
        foreach (string d in days)
        {
            WeekdayHeaderGrid.Children.Add(new TextBlock
            {
                Text = d,
                FontSize = 10.5,
                FontWeight = FontWeights.SemiBold,
                HorizontalAlignment = HorizontalAlignment.Center,
                Margin = new Thickness(0, 2, 0, 2)
            });
        }
    }

    private void RenderCalendarDays(TaskbarConfig cfg)
    {
        DaysGrid.Children.Clear();

        Brush textBrush = ThemeHelper.ParseBrush(cfg.TextColorHex, Colors.White);
        Brush mutedBrush = ThemeHelper.ParseBrush(cfg.MutedTextColorHex, Color.FromRgb(167, 180, 204));
        Brush dimBrush = ThemeHelper.FreezeBrush(Color.FromArgb(90, 167, 180, 204));
        Brush accentBrush = ThemeHelper.ParseBrush(cfg.AccentColorHex, Color.FromRgb(88, 166, 255));
        Brush hoverBg = ThemeHelper.FreezeBrush(Color.FromArgb(28, 255, 255, 255));
        Brush selectedBorder = ThemeHelper.FreezeBrush(Color.FromArgb(140, 255, 255, 255));

        TxtMonthYear.Text = TrCulture.TextInfo.ToTitleCase(_displayedMonth.ToString("MMMM yyyy", TrCulture));

        // Monday-based offset (Pzt=0 ... Paz=6)
        int firstDow = ((int)_displayedMonth.DayOfWeek + 6) % 7;
        DateTime gridStart = _displayedMonth.AddDays(-firstDow);

        for (int i = 0; i < 42; i++)
        {
            DateTime date = gridStart.AddDays(i);
            bool inMonth = date.Month == _displayedMonth.Month;
            bool isToday = date.Date == DateTime.Today;
            bool isSelected = date.Date == _selectedDate.Date;
            bool isWeekend = date.DayOfWeek is DayOfWeek.Saturday or DayOfWeek.Sunday;

            Brush normalBg = isToday ? accentBrush : Brushes.Transparent;
            var cell = new Border
            {
                Height = 32,
                CornerRadius = new CornerRadius(9),
                Margin = new Thickness(1.5),
                Background = normalBg,
                BorderBrush = isSelected && !isToday ? selectedBorder : Brushes.Transparent,
                BorderThickness = new Thickness(isSelected && !isToday ? 1 : 0),
                Cursor = System.Windows.Input.Cursors.Hand,
                Child = new TextBlock
                {
                    Text = date.Day.ToString(),
                    FontSize = 12,
                    FontWeight = isToday || isSelected ? FontWeights.Bold : FontWeights.Normal,
                    Foreground = isToday ? Brushes.White : (!inMonth ? dimBrush : (isWeekend ? mutedBrush : textBrush)),
                    HorizontalAlignment = HorizontalAlignment.Center,
                    VerticalAlignment = VerticalAlignment.Center
                }
            };

            DateTime captured = date;
            cell.MouseEnter += (_, _) => { if (!isToday) cell.Background = hoverBg; };
            cell.MouseLeave += (_, _) => cell.Background = normalBg;
            cell.MouseLeftButtonUp += (_, e) =>
            {
                e.Handled = true;
                _selectedDate = captured;
                if (captured.Month != _displayedMonth.Month)
                {
                    _displayedMonth = new DateTime(captured.Year, captured.Month, 1);
                }
                RenderCalendarDays(_configService.Current);
            };

            DaysGrid.Children.Add(cell);
        }
    }

    private void TickTimer_Tick(object? sender, EventArgs e)
    {
        if (IsVisible) UpdateClockHeader();

        if (_timerRunning)
        {
            if (_isStopwatchMode)
            {
                _stopwatchElapsed += TimeSpan.FromSeconds(1);
            }
            else if (_timerRemaining.TotalSeconds > 0)
            {
                _timerRemaining -= TimeSpan.FromSeconds(1);
                if (_timerRemaining.TotalSeconds <= 0)
                {
                    _timerRemaining = TimeSpan.Zero;
                    _timerRunning = false;
                    System.Media.SystemSounds.Exclamation.Play();
                }
            }
            if (IsVisible) UpdateTimerUI();
        }
    }

    private void UpdateClockHeader()
    {
        var now = DateTime.Now;
        TxtBigTime.Text = now.ToString("HH:mm");
        TxtBigSeconds.Text = now.ToString(":ss");
        TxtFullDate.Text = TrCulture.TextInfo.ToTitleCase(now.ToString("d MMMM yyyy, dddd", TrCulture));
        int week = ISOWeek.GetWeekOfYear(now);
        TxtWeekInfo.Text = $"{week}. Hafta • {now.DayOfYear}. Gün";
    }

    private void UpdateTimerUI()
    {
        TimeSpan val = _isStopwatchMode ? _stopwatchElapsed : _timerRemaining;
        TxtTimerDisplay.Text = val.TotalHours >= 1
            ? val.ToString(@"hh\:mm\:ss")
            : val.ToString(@"mm\:ss");
        TxtTimerStartPause.Text = _timerRunning ? "Duraklat" : "Başlat";
    }

    private void BtnPrevMonth_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        _displayedMonth = _displayedMonth.AddMonths(-1);
        RenderCalendarDays(_configService.Current);
    }

    private void BtnNextMonth_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        _displayedMonth = _displayedMonth.AddMonths(1);
        RenderCalendarDays(_configService.Current);
    }

    private void BtnToday_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        _selectedDate = DateTime.Today;
        _displayedMonth = new DateTime(DateTime.Today.Year, DateTime.Today.Month, 1);
        RenderCalendarDays(_configService.Current);
    }

    private void PresetTimer_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        if (sender is Border b && b.Tag is string minsStr && int.TryParse(minsStr, out int mins))
        {
            _isStopwatchMode = false;
            _timerRunning = false;
            _timerDuration = TimeSpan.FromMinutes(mins);
            _timerRemaining = _timerDuration;
            UpdateTimerUI();
        }
    }

    private void PresetStopwatch_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        _isStopwatchMode = true;
        _timerRunning = false;
        _stopwatchElapsed = TimeSpan.Zero;
        UpdateTimerUI();
    }

    private void BtnTimerStartPause_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        if (!_isStopwatchMode && _timerRemaining <= TimeSpan.Zero)
        {
            _timerRemaining = _timerDuration;
        }
        _timerRunning = !_timerRunning;
        if (_timerRunning && !_tickTimer.IsEnabled) _tickTimer.Start();
        UpdateTimerUI();
    }

    private void BtnTimerReset_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        _timerRunning = false;
        _timerRemaining = _timerDuration;
        _stopwatchElapsed = TimeSpan.Zero;
        UpdateTimerUI();
    }

    private void Window_Deactivated(object? sender, EventArgs e) => DismissAnimated();

    private void Window_KeyDown(object sender, System.Windows.Input.KeyEventArgs e)
    {
        if (e.Key == Key.Escape) DismissAnimated();
    }

    public void Cleanup()
    {
        _tickTimer.Stop();
    }
}
