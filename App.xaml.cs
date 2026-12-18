using System.Drawing;
using System.Threading;
using System.Windows;
using System.Windows.Forms;
using Microsoft.Win32;
using NovaBar.Models;
using NovaBar.Services;
using NovaBar.Views;
using Application = System.Windows.Application;

namespace NovaBar;

public partial class App : Application
{
    private Mutex? _singleInstanceMutex;
    private ConfigService _configService = null!;
    private NativeTaskbarService _nativeTaskbarService = null!;
    private WindowTrackerService _windowTracker = null!;
    private SystemStatusService _statusService = null!;
    private FullscreenRulesService _rulesService = null!;
    private ControlCenterService _controlCenterService = null!;
    private MediaControlService _mediaService = null!;
    private TrayProxyService _trayProxyService = null!;
    private SystemTrayService _systemTrayService = null!;
    private WindowGenieAnimator _genieAnimator = null!;
    private HotkeyService _hotkeyService = null!;
    private NotifyIcon? _trayIcon;

    private readonly List<TaskbarWindow> _barWindows = new();
    private ControlCenterWindow? _controlCenterWindow;
    private VolumeFlyoutWindow? _volumeFlyoutWindow;
    private NetworkFlyoutWindow? _networkFlyoutWindow;
    private TrayFlyoutWindow? _trayFlyoutWindow;
    private CalendarFlyoutWindow? _calendarFlyoutWindow;
    private SettingsWindow? _settingsWindow;
    private bool _shuttingDown;

    protected override void OnStartup(StartupEventArgs e)
    {
        base.OnStartup(e);

        _singleInstanceMutex = new Mutex(true, "NovaBar_SingleInstance_Mutex_v1", out bool createdNew);
        if (!createdNew)
        {
            Shutdown();
            return;
        }

        AppDomain.CurrentDomain.UnhandledException += (_, args) =>
        {
            LogCrash(args.ExceptionObject as Exception);
            SafeRestoreTaskbar();
        };
        AppDomain.CurrentDomain.ProcessExit += (_, _) => SafeRestoreTaskbar();
        DispatcherUnhandledException += (_, args) =>
        {
            LogCrash(args.Exception);
            args.Handled = true;
        };
        SessionEnding += (_, _) => SafeRestoreTaskbar();
        SystemEvents.DisplaySettingsChanged += OnDisplaySettingsChanged;

        _configService = new ConfigService();
        _nativeTaskbarService = new NativeTaskbarService(Dispatcher);
        _windowTracker = new WindowTrackerService(_configService, Dispatcher);
        _statusService = new SystemStatusService(_configService, Dispatcher);
        _rulesService = new FullscreenRulesService(_configService, Dispatcher);
        _controlCenterService = new ControlCenterService();
        _mediaService = new MediaControlService(Dispatcher);
        _trayProxyService = new TrayProxyService(_nativeTaskbarService, _windowTracker);
        _systemTrayService = new SystemTrayService(_windowTracker, _trayProxyService);
        _genieAnimator = new WindowGenieAnimator(_configService);
        _hotkeyService = new HotkeyService();

        _hotkeyService.HotkeyTriggered += OnHotkeyTriggered;
        _configService.ConfigChanged += OnConfigChanged;
        _rulesService.VisibilityRuleChanged += OnGameFreezeModeChanged;

        SetupSafetyTrayIcon();
        RebuildBarWindows();

        _windowTracker.Start();
        _statusService.Start();
        _rulesService.Start();
        _trayProxyService.Start();
        _configService.StartWindowsPinAutoSync(Dispatcher);
        _ = _mediaService.StartAsync();

        ApplyNativeTaskbarVisibility();
        foreach (var bar in _barWindows)
        {
            bar.ApplyConfig(_configService.Current);
        }

        // Trim one-time WPF startup/JIT working set cleanly after settling
        var trimTimer = new System.Windows.Threading.DispatcherTimer(
            System.Windows.Threading.DispatcherPriority.Background, Dispatcher)
        {
            Interval = TimeSpan.FromSeconds(4)
        };
        trimTimer.Tick += (_, _) =>
        {
            trimTimer.Stop();
            Interop.NativeMethods.TrimProcessMemory();
        };
        trimTimer.Start();

        var primaryScr = Screen.PrimaryScreen ?? Screen.AllScreens[0];
        if (e.Args.Any(a => a.Equals("--open-settings", StringComparison.OrdinalIgnoreCase)))
        {
            Dispatcher.BeginInvoke(OpenSettings);
        }
        else if (e.Args.Any(a => a.Equals("--open-control-center", StringComparison.OrdinalIgnoreCase)))
        {
            Dispatcher.BeginInvoke(() => ToggleControlCenter(primaryScr, null));
        }
        else if (e.Args.Any(a => a.Equals("--open-volume", StringComparison.OrdinalIgnoreCase)))
        {
            Dispatcher.BeginInvoke(() => ToggleVolumeFlyout(primaryScr, null));
        }
        else if (e.Args.Any(a => a.Equals("--open-network", StringComparison.OrdinalIgnoreCase)))
        {
            Dispatcher.BeginInvoke(() => ToggleNetworkFlyout(primaryScr, null));
        }
        else if (e.Args.Any(a => a.Equals("--open-tray", StringComparison.OrdinalIgnoreCase)))
        {
            Dispatcher.BeginInvoke(() => ToggleTrayFlyout(primaryScr, null));
        }
        else if (e.Args.Any(a => a.Equals("--open-calendar", StringComparison.OrdinalIgnoreCase)))
        {
            Dispatcher.BeginInvoke(() => ToggleCalendarFlyout(primaryScr, null));
        }
    }

    private void ApplyNativeTaskbarVisibility()
    {
        var covered = _barWindows.Select(b => b.MonitorDeviceName).ToList();
        _nativeTaskbarService.SetNativeTaskbarHidden(_configService.Current.HideNativeTaskbar, covered);
    }

    private bool HasAnyFlyoutOpen()
        => GlassContextMenuWindow.IsAnyOpen ||
           (_controlCenterWindow?.IsVisible == true) ||
           (_volumeFlyoutWindow?.IsVisible == true) ||
           (_networkFlyoutWindow?.IsVisible == true) ||
           (_trayFlyoutWindow?.IsVisible == true) ||
           (_calendarFlyoutWindow?.IsVisible == true);

    private void RebuildBarWindows()
    {
        _hotkeyService.Detach();
        _windowTracker.DetachShellHook();

        foreach (var win in _barWindows)
        {
            win.Close();
        }
        _barWindows.Clear();

        var cfg = _configService.Current;
        var targetScreens = cfg.ShowOnAllMonitors
            ? Screen.AllScreens.ToList()
            : new List<Screen> { FullscreenRulesService.ResolveMonitor(cfg) };

        for (int i = 0; i < targetScreens.Count; i++)
        {
            bool isPrimary = i == 0;
            var bar = new TaskbarWindow(
                _configService,
                _nativeTaskbarService,
                _windowTracker,
                _statusService,
                _mediaService,
                _rulesService,
                _genieAnimator,
                targetScreens[i],
                isPrimary,
                OpenSettings,
                ToggleControlCenter,
                ToggleVolumeFlyout,
                ToggleNetworkFlyout,
                ToggleTrayFlyout,
                ToggleCalendarFlyout,
                HasAnyFlyoutOpen,
                ExitApplication);

            bar.Show();
            _barWindows.Add(bar);

            if (isPrimary && bar.Handle != IntPtr.Zero)
            {
                _hotkeyService.Attach(bar.Handle);
                _hotkeyService.ApplyHotkeys(cfg.Hotkeys);
                _windowTracker.AttachShellHook(bar.Handle);
            }
        }
    }

    private void DismissAllFlyoutsExcept(object? keep = null)
    {
        GlassContextMenuWindow.DismissActive();
        if (!ReferenceEquals(keep, _controlCenterWindow)) _controlCenterWindow?.DismissAnimated();
        if (!ReferenceEquals(keep, _volumeFlyoutWindow)) _volumeFlyoutWindow?.DismissAnimated();
        if (!ReferenceEquals(keep, _networkFlyoutWindow)) _networkFlyoutWindow?.DismissAnimated();
        if (!ReferenceEquals(keep, _trayFlyoutWindow)) _trayFlyoutWindow?.DismissAnimated();
        if (!ReferenceEquals(keep, _calendarFlyoutWindow)) _calendarFlyoutWindow?.DismissAnimated();
    }

    private void ToggleControlCenter(Screen screen, double? anchorCenterDipX)
    {
        _controlCenterWindow ??= new ControlCenterWindow(
            _configService, _controlCenterService, _statusService, _mediaService, OpenSettings);
        DismissAllFlyoutsExcept(_controlCenterWindow);

        if (_controlCenterWindow.IsVisible) { _controlCenterWindow.DismissAnimated(); return; }
        if (_controlCenterWindow.WasJustClosed) return;
        _controlCenterWindow.ShowNearTaskbar(screen, _configService.Current, anchorCenterDipX);
    }

    private void ToggleVolumeFlyout(Screen screen, double? anchorCenterDipX)
    {
        _volumeFlyoutWindow ??= new VolumeFlyoutWindow(_configService, _statusService);
        DismissAllFlyoutsExcept(_volumeFlyoutWindow);

        if (_volumeFlyoutWindow.IsVisible) { _volumeFlyoutWindow.DismissAnimated(); return; }
        if (_volumeFlyoutWindow.WasJustClosed) return;
        _volumeFlyoutWindow.ShowNearTaskbar(screen, _configService.Current, anchorCenterDipX);
    }

    private void ToggleNetworkFlyout(Screen screen, double? anchorCenterDipX)
    {
        _networkFlyoutWindow ??= new NetworkFlyoutWindow(_configService, _controlCenterService);
        DismissAllFlyoutsExcept(_networkFlyoutWindow);

        if (_networkFlyoutWindow.IsVisible) { _networkFlyoutWindow.DismissAnimated(); return; }
        if (_networkFlyoutWindow.WasJustClosed) return;
        _networkFlyoutWindow.ShowNearTaskbar(screen, _configService.Current, anchorCenterDipX);
    }

    private void ToggleTrayFlyout(Screen screen, double? anchorCenterDipX)
    {
        _trayFlyoutWindow ??= new TrayFlyoutWindow(_configService, _systemTrayService);
        DismissAllFlyoutsExcept(_trayFlyoutWindow);

        if (_trayFlyoutWindow.IsVisible) { _trayFlyoutWindow.DismissAnimated(); return; }
        if (_trayFlyoutWindow.WasJustClosed) return;
        _trayFlyoutWindow.ShowNearTaskbar(screen, _configService.Current, anchorCenterDipX);
    }

    private void ToggleCalendarFlyout(Screen screen, double? anchorCenterDipX)
    {
        _calendarFlyoutWindow ??= new CalendarFlyoutWindow(_configService);
        DismissAllFlyoutsExcept(_calendarFlyoutWindow);

        if (_calendarFlyoutWindow.IsVisible) { _calendarFlyoutWindow.DismissAnimated(); return; }
        if (_calendarFlyoutWindow.WasJustClosed) return;
        _calendarFlyoutWindow.ShowNearTaskbar(screen, _configService.Current, anchorCenterDipX);
    }

    private void OnGameFreezeModeChanged(bool shouldHide, string reason)
    {
        if (!_configService.Current.EnableGameFreezeMode) return;

        if (!Dispatcher.CheckAccess())
        {
            Dispatcher.BeginInvoke(() => OnGameFreezeModeChanged(shouldHide, reason));
            return;
        }

        try
        {
            if (shouldHide)
            {
                // Freeze all timers, dismiss flyouts, drop process priority & trim memory -> 0.00% CPU/GPU impact in games!
                DismissAllFlyoutsExcept();

                _statusService.SetPaused(true);
                _windowTracker.SetPaused(true);
                _nativeTaskbarService.SetPaused(true);

                using var proc = System.Diagnostics.Process.GetCurrentProcess();
                proc.PriorityClass = System.Diagnostics.ProcessPriorityClass.BelowNormal;
                Interop.NativeMethods.TrimProcessMemory();
            }
            else
            {
                using var proc = System.Diagnostics.Process.GetCurrentProcess();
                proc.PriorityClass = System.Diagnostics.ProcessPriorityClass.Normal;

                _nativeTaskbarService.SetPaused(false);
                _windowTracker.SetPaused(false);
                _statusService.SetPaused(false);
            }
        }
        catch { }
    }

    private void OnConfigChanged(TaskbarConfig cfg)
    {
        if (!Dispatcher.CheckAccess())
        {
            Dispatcher.BeginInvoke(() => OnConfigChanged(cfg));
            return;
        }

        try
        {
            int expectedScreens = cfg.ShowOnAllMonitors ? Screen.AllScreens.Length : 1;
            if (_barWindows.Count != expectedScreens)
            {
                RebuildBarWindows();
            }
            else
            {
                foreach (var bar in _barWindows)
                {
                    bar.ApplyConfig(cfg);
                }
                _hotkeyService.ApplyHotkeys(cfg.Hotkeys);
            }

            _controlCenterWindow?.ApplyTheme(cfg);
            _volumeFlyoutWindow?.ApplyTheme(cfg);
            _networkFlyoutWindow?.ApplyTheme(cfg);
            _trayFlyoutWindow?.ApplyTheme(cfg);
            _calendarFlyoutWindow?.ApplyTheme(cfg);

            ApplyNativeTaskbarVisibility();

            _statusService.UpdateClock();
            _windowTracker.RefreshNow();
            _rulesService.EvaluateNow();
        }
        catch (Exception ex)
        {
            LogCrash(ex);
        }
    }

    private void OnDisplaySettingsChanged(object? sender, EventArgs e)
    {
        Dispatcher.BeginInvoke(RebuildBarWindows);
    }

    private void OnHotkeyTriggered(string action)
    {
        switch (action)
        {
            case "ToggleBar":
                foreach (var bar in _barWindows) bar.ToggleManualVisibility();
                break;

            case "OpenSettings":
                OpenSettings();
                break;

            case "RestoreWindowsTaskbar":
                _configService.Current.HideNativeTaskbar = false;
                _nativeTaskbarService.RestoreWindowsTaskbar();
                _configService.SaveAndNotify();
                break;
        }
    }

    private void SetupSafetyTrayIcon()
    {
        var menu = new ContextMenuStrip();
        menu.Items.Add("Kontrol Merkezi", null, (_, _) => Dispatcher.BeginInvoke(() =>
            ToggleControlCenter(Screen.PrimaryScreen ?? Screen.AllScreens[0], null)));
        menu.Items.Add("NovaBar Ayarları", null, (_, _) => Dispatcher.BeginInvoke(OpenSettings));
        menu.Items.Add("Çubuğu Gizle / Göster", null, (_, _) => Dispatcher.BeginInvoke(() =>
        {
            foreach (var bar in _barWindows) bar.ToggleManualVisibility();
        }));
        menu.Items.Add("Windows Görev Çubuğunu Geri Getir", null, (_, _) => Dispatcher.BeginInvoke(() =>
        {
            _configService.Current.HideNativeTaskbar = false;
            _nativeTaskbarService.RestoreWindowsTaskbar();
            _configService.SaveAndNotify();
        }));
        menu.Items.Add(new ToolStripSeparator());
        menu.Items.Add("Çıkış", null, (_, _) => Dispatcher.BeginInvoke(ExitApplication));

        _trayIcon = new NotifyIcon
        {
            Text = "NovaBar — Özel Görev Çubuğu",
            Icon = SystemIcons.Application,
            ContextMenuStrip = menu,
            Visible = true
        };
        _trayIcon.DoubleClick += (_, _) => Dispatcher.BeginInvoke(OpenSettings);
    }

    private void OpenSettings()
    {
        if (_settingsWindow != null && _settingsWindow.IsLoaded)
        {
            if (_settingsWindow.WindowState == WindowState.Minimized)
            {
                _settingsWindow.WindowState = WindowState.Normal;
            }
            _settingsWindow.Topmost = true;
            _settingsWindow.Activate();
            _settingsWindow.Topmost = false;
            return;
        }

        _settingsWindow = new SettingsWindow(_configService, _nativeTaskbarService);
        _settingsWindow.Closed += (_, _) =>
        {
            _settingsWindow = null;
            Interop.NativeMethods.TrimProcessMemory();
        };
        _settingsWindow.Topmost = true;
        _settingsWindow.Show();
        _settingsWindow.Activate();
        _settingsWindow.Topmost = false;
    }

    private static void LogCrash(Exception? ex)
    {
        if (ex == null) return;
        try
        {
            string dir = System.IO.Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "NovaBar");
            System.IO.Directory.CreateDirectory(dir);
            System.IO.File.AppendAllText(
                System.IO.Path.Combine(dir, "error.log"),
                $"[{DateTime.Now:yyyy-MM-dd HH:mm:ss}] {ex}\n\n");
        }
        catch { }
    }

    private void SafeRestoreTaskbar()
    {
        try
        {
            _nativeTaskbarService?.RestoreWindowsTaskbar();
        }
        catch { }
    }

    private void ExitApplication()
    {
        if (_shuttingDown) return;
        _shuttingDown = true;

        SystemEvents.DisplaySettingsChanged -= OnDisplaySettingsChanged;
        _hotkeyService?.Dispose();
        _rulesService?.Dispose();
        _statusService?.Dispose();
        _windowTracker?.Dispose();
        _mediaService?.Dispose();
        _controlCenterService?.Dispose();
        _trayProxyService?.Dispose();
        _genieAnimator?.Dispose();
        _configService?.Dispose();

        GlassContextMenuWindow.DismissActive();
        if (_controlCenterWindow != null) { _controlCenterWindow.Cleanup(); _controlCenterWindow.Close(); _controlCenterWindow = null; }
        if (_volumeFlyoutWindow != null) { _volumeFlyoutWindow.Cleanup(); _volumeFlyoutWindow.Close(); _volumeFlyoutWindow = null; }
        if (_networkFlyoutWindow != null) { _networkFlyoutWindow.Close(); _networkFlyoutWindow = null; }
        if (_trayFlyoutWindow != null) { _trayFlyoutWindow.Close(); _trayFlyoutWindow = null; }
        if (_calendarFlyoutWindow != null) { _calendarFlyoutWindow.Cleanup(); _calendarFlyoutWindow.Close(); _calendarFlyoutWindow = null; }

        foreach (var bar in _barWindows.ToArray())
        {
            bar.Close();
        }
        _barWindows.Clear();

        _settingsWindow?.Close();

        if (_trayIcon != null)
        {
            _trayIcon.Visible = false;
            _trayIcon.Dispose();
            _trayIcon = null;
        }

        _nativeTaskbarService?.Dispose();
        _singleInstanceMutex?.ReleaseMutex();
        _singleInstanceMutex?.Dispose();

        Shutdown();
    }

    protected override void OnExit(ExitEventArgs e)
    {
        SafeRestoreTaskbar();
        base.OnExit(e);
    }
}
