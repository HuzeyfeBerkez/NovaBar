using System.IO;
using System.Windows.Forms;
using System.Windows.Threading;
using NovaBar.Interop;
using NovaBar.Models;

namespace NovaBar.Services;

/// <summary>
/// Evaluates true fullscreen apps/games (never normal maximized windows) and user-defined per-application visibility rules.
/// </summary>
public sealed class FullscreenRulesService : IDisposable
{
    private readonly ConfigService _configService;
    private readonly DispatcherTimer _timer;
    private readonly uint _ownPid;
    private readonly Dictionary<uint, string> _procNameCache = new();
    private bool _shouldHide;
    private string _activeReason = string.Empty;

    public bool ShouldHideTaskbar => _shouldHide;
    public string ActiveReason => _activeReason;

    public event Action<bool, string>? VisibilityRuleChanged;

    public FullscreenRulesService(ConfigService configService, Dispatcher dispatcher)
    {
        _configService = configService;
        _ownPid = (uint)Environment.ProcessId;

        _timer = new DispatcherTimer(DispatcherPriority.Background, dispatcher)
        {
            Interval = TimeSpan.FromMilliseconds(950)
        };
        _timer.Tick += (_, _) => EvaluateNow();
    }

    public void Start()
    {
        EvaluateNow();
        _timer.Start();
    }

    public void EvaluateNow()
    {
        var cfg = _configService.Current;
        IntPtr fg = NativeMethods.GetForegroundWindow();

        bool nextHide = false;
        string reason = string.Empty;

        if (fg != IntPtr.Zero && NativeMethods.IsWindowVisible(fg))
        {
            NativeMethods.GetWindowThreadProcessId(fg, out uint pid);
            if (pid != 0 && pid != _ownPid)
            {
                string className = NativeMethods.GetWindowClassName(fg);
                bool isDesktop = className is "Progman" or "WorkerW" or "Shell_TrayWnd" or "Shell_SecondaryTrayWnd";

                if (!isDesktop)
                {
                    if (!_procNameCache.TryGetValue(pid, out string? procName))
                    {
                        if (_procNameCache.Count > 100) _procNameCache.Clear();
                        string exePath = NativeMethods.GetProcessExecutablePath(pid);
                        procName = !string.IsNullOrEmpty(exePath)
                            ? Path.GetFileNameWithoutExtension(exePath)
                            : string.Empty;
                        _procNameCache[pid] = procName;
                    }

                    // 1. Check explicit per-app rules first
                    var matchedRule = cfg.AppRules.FirstOrDefault(r =>
                        r.Enabled &&
                        !string.IsNullOrWhiteSpace(r.ProcessName) &&
                        WindowTrackerService.NormalizeProcessName(r.ProcessName)
                            .Equals(procName, StringComparison.OrdinalIgnoreCase));

                    if (matchedRule != null)
                    {
                        if (matchedRule.Action == AppRuleAction.HideTaskbar)
                        {
                            nextHide = true;
                            reason = $"Kural: {procName}";
                        }
                        else if (matchedRule.Action == AppRuleAction.AlwaysShowTaskbar)
                        {
                            nextHide = false;
                            reason = string.Empty;
                        }
                    }
                    else if (cfg.HideOnFullscreen && IsTrueFullscreenApp(fg, cfg))
                    {
                        nextHide = true;
                        reason = $"Tam ekran: {procName}";
                    }
                }
            }
        }

        if (nextHide != _shouldHide || reason != _activeReason)
        {
            _shouldHide = nextHide;
            _activeReason = reason;
            // In Game Freeze Mode, slow down foreground poll to 1.5s for near-zero CPU wakeups
            _timer.Interval = TimeSpan.FromMilliseconds(_shouldHide ? 1500 : 950);
            VisibilityRuleChanged?.Invoke(_shouldHide, _activeReason);
        }
    }

    private static bool IsTrueFullscreenApp(IntPtr hWnd, TaskbarConfig cfg)
    {
        // Ask Windows Shell directly first: normal maximized apps report QUNS_ACCEPTS_NOTIFICATIONS,
        // while true DirectX/OpenGL/Vulkan fullscreen games and F11 fullscreen presentations report D3D_FULL_SCREEN / BUSY / PRESENTATION_MODE.
        bool shellReportsFullscreen = false;
        if (NativeMethods.SHQueryUserNotificationState(out var state) == 0)
        {
            shellReportsFullscreen = state is
                NativeMethods.QUERY_USER_NOTIFICATION_STATE.QUNS_RUNNING_D3D_FULL_SCREEN or
                NativeMethods.QUERY_USER_NOTIFICATION_STATE.QUNS_BUSY or
                NativeMethods.QUERY_USER_NOTIFICATION_STATE.QUNS_PRESENTATION_MODE;
        }

        if (!shellReportsFullscreen) return false;

        // Double-check: never treat a normal maximized desktop window (with resize frame/caption or WS_MAXIMIZE) as fullscreen
        long style = NativeMethods.GetWindowLongPtr(hWnd, NativeMethods.GWL_STYLE).ToInt64();
        bool hasCaption = (style & NativeMethods.WS_CAPTION) == NativeMethods.WS_CAPTION;
        bool hasThickFrame = (style & NativeMethods.WS_THICKFRAME) != 0;
        if (hasCaption && hasThickFrame) return false;
        if (NativeMethods.IsZoomed(hWnd) && hasThickFrame) return false;

        if (!NativeMethods.GetWindowRect(hWnd, out var rect)) return false;
        if (rect.Width <= 0 || rect.Height <= 0) return false;

        Screen winScreen = Screen.FromHandle(hWnd);
        var bounds = winScreen.Bounds;

        bool coversMonitor =
            rect.Left <= bounds.Left &&
            rect.Top <= bounds.Top &&
            rect.Right >= bounds.Right &&
            rect.Bottom >= bounds.Bottom;

        if (!coversMonitor) return false;

        // If showing only on one monitor, only hide if the fullscreen window is on that monitor
        if (!cfg.ShowOnAllMonitors)
        {
            Screen target = ResolveMonitor(cfg);
            return target.DeviceName.Equals(winScreen.DeviceName, StringComparison.OrdinalIgnoreCase);
        }

        return true;
    }

    public static Screen ResolveMonitor(TaskbarConfig cfg)
    {
        if (!string.IsNullOrWhiteSpace(cfg.TargetMonitorDevice) &&
            !cfg.TargetMonitorDevice.Equals("Primary", StringComparison.OrdinalIgnoreCase))
        {
            var found = Screen.AllScreens.FirstOrDefault(s =>
                s.DeviceName.Equals(cfg.TargetMonitorDevice, StringComparison.OrdinalIgnoreCase));
            if (found != null) return found;
        }
        return Screen.PrimaryScreen ?? Screen.AllScreens[0];
    }

    public void Dispose()
    {
        _timer.Stop();
    }
}
