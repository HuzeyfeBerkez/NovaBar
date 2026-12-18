using System.Collections.Concurrent;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using NovaBar.Interop;
using NovaBar.Models;

namespace NovaBar.Services;

/// <summary>
/// High-performance, event-driven Win32 window tracker using SetWinEventHook + PID/HWND/Icon caching
/// + accurate external foreground tracking so taskbar clicks reliably toggle minimize/focus.
/// </summary>
public sealed class WindowTrackerService : IDisposable
{
    private readonly ConfigService _configService;
    private readonly Dispatcher _dispatcher;
    private readonly DispatcherTimer _debounceTimer;
    private readonly DispatcherTimer _fallbackTimer;
    private readonly ConcurrentDictionary<string, ImageSource> _exeIconCache = new(StringComparer.OrdinalIgnoreCase);
    private readonly ConcurrentDictionary<IntPtr, ImageSource> _hwndIconCache = new();
    private readonly ConcurrentDictionary<uint, (string ExePath, string ProcName)> _pidCache = new();
    private readonly Dictionary<IntPtr, long> _windowFirstSeenOrder = new();
    private long _nextOrderSeq;
    private readonly List<IntPtr> _hooks = new();
    private readonly NativeMethods.WinEventDelegate _winEventDelegate;
    private readonly uint _ownProcessId;
    private readonly uint _shellHookMsg;
    private IntPtr _shellHookHwnd;
    private HwndSource? _shellHookSource;
    private IntPtr _lastExternalForegroundHwnd;
    private bool _paused;
    private bool _disposed;

    public IReadOnlyList<WindowInfo> OpenWindows { get; private set; } = Array.Empty<WindowInfo>();
    public IntPtr LastExternalForegroundHwnd => _lastExternalForegroundHwnd;

    public event Action<IReadOnlyList<WindowInfo>>? WindowsUpdated;

    public WindowTrackerService(ConfigService configService, Dispatcher dispatcher)
    {
        _configService = configService;
        _dispatcher = dispatcher;
        _ownProcessId = (uint)Environment.ProcessId;
        _winEventDelegate = OnWinEvent;
        _shellHookMsg = NativeMethods.RegisterWindowMessage("SHELLHOOK");

        _debounceTimer = new DispatcherTimer(DispatcherPriority.Background, _dispatcher)
        {
            Interval = TimeSpan.FromMilliseconds(60)
        };
        _debounceTimer.Tick += (_, _) =>
        {
            _debounceTimer.Stop();
            RefreshNow();
        };

        // Low-frequency safety sync (15s) — RegisterShellHookWindow + foreground hooks handle live events instantaneously
        _fallbackTimer = new DispatcherTimer(DispatcherPriority.Background, _dispatcher)
        {
            Interval = TimeSpan.FromSeconds(15)
        };
        _fallbackTimer.Tick += (_, _) =>
        {
            PruneCaches();
            RefreshNow();
        };
    }

    public void AttachShellHook(IntPtr hwnd)
    {
        DetachShellHook();
        if (hwnd == IntPtr.Zero) return;

        _shellHookHwnd = hwnd;
        _shellHookSource = HwndSource.FromHwnd(hwnd);
        if (_shellHookSource != null && NativeMethods.RegisterShellHookWindow(hwnd))
        {
            _shellHookSource.AddHook(ShellHookWndProc);
        }
    }

    public void DetachShellHook()
    {
        if (_shellHookSource != null)
        {
            _shellHookSource.RemoveHook(ShellHookWndProc);
            _shellHookSource = null;
        }
        if (_shellHookHwnd != IntPtr.Zero)
        {
            NativeMethods.DeregisterShellHookWindow(_shellHookHwnd);
            _shellHookHwnd = IntPtr.Zero;
        }
    }

    private IntPtr ShellHookWndProc(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
    {
        if ((uint)msg == _shellHookMsg)
        {
            int code = wParam.ToInt32();
            if (code == NativeMethods.HSHELL_WINDOWDESTROYED && lParam != IntPtr.Zero)
            {
                _hwndIconCache.TryRemove(lParam, out _);
            }
            if (code is NativeMethods.HSHELL_WINDOWCREATED
                or NativeMethods.HSHELL_WINDOWDESTROYED
                or NativeMethods.HSHELL_WINDOWACTIVATED
                or NativeMethods.HSHELL_RUDEAPPACTIVATED
                or NativeMethods.HSHELL_REDRAW
                or NativeMethods.HSHELL_FLASH)
            {
                ScheduleRefresh();
            }
        }
        return IntPtr.Zero;
    }

    public void Start()
    {
        // Hook ONLY quiet system window events (never global EVENT_OBJECT_CREATE/NAMECHANGE which storm thousands/sec!)
        uint flags = NativeMethods.WINEVENT_OUTOFCONTEXT | NativeMethods.WINEVENT_SKIPOWNPROCESS;
        RegisterHook(NativeMethods.EVENT_SYSTEM_FOREGROUND, NativeMethods.EVENT_SYSTEM_FOREGROUND, flags);
        RegisterHook(NativeMethods.EVENT_SYSTEM_MINIMIZESTART, NativeMethods.EVENT_SYSTEM_MINIMIZEEND, flags);

        RefreshNow();
        _fallbackTimer.Start();
    }

    private void RegisterHook(uint minEvent, uint maxEvent, uint flags)
    {
        IntPtr hook = NativeMethods.SetWinEventHook(minEvent, maxEvent, IntPtr.Zero, _winEventDelegate, 0, 0, flags);
        if (hook != IntPtr.Zero)
        {
            _hooks.Add(hook);
        }
    }

    private void OnWinEvent(IntPtr hWinEventHook, uint eventType, IntPtr hwnd, int idObject, int idChild, uint dwEventThread, uint dwmsEventTime)
    {
        if (idObject != NativeMethods.OBJID_WINDOW || hwnd == IntPtr.Zero) return;

        // Track last non-NovaBar foreground window immediately
        if (eventType == NativeMethods.EVENT_SYSTEM_FOREGROUND)
        {
            NativeMethods.GetWindowThreadProcessId(hwnd, out uint fgPid);
            if (fgPid != 0 && fgPid != _ownProcessId)
            {
                _lastExternalForegroundHwnd = hwnd;
            }
            ScheduleRefresh();
            return;
        }

        // Ignore noisy NAMECHANGE/CREATE/SHOW events from invisible or non-top-level windows before scheduling
        if (eventType is NativeMethods.EVENT_OBJECT_NAMECHANGE or NativeMethods.EVENT_OBJECT_CREATE or NativeMethods.EVENT_OBJECT_SHOW)
        {
            if (!IsLikelyTopLevelTaskbarCandidate(hwnd)) return;
        }

        if (eventType == NativeMethods.EVENT_OBJECT_DESTROY)
        {
            _hwndIconCache.TryRemove(hwnd, out _);
        }

        ScheduleRefresh();
    }

    private static bool IsLikelyTopLevelTaskbarCandidate(IntPtr hWnd)
    {
        if (!NativeMethods.IsWindowVisible(hWnd)) return false;
        long exStyle = NativeMethods.GetWindowLongPtr(hWnd, NativeMethods.GWL_EXSTYLE).ToInt64();
        if ((exStyle & NativeMethods.WS_EX_TOOLWINDOW) != 0) return false;
        IntPtr owner = NativeMethods.GetWindow(hWnd, NativeMethods.GW_OWNER);
        if (owner != IntPtr.Zero && (exStyle & NativeMethods.WS_EX_APPWINDOW) == 0) return false;
        return true;
    }

    public void SetPaused(bool paused)
    {
        if (_disposed || _paused == paused) return;
        _paused = paused;
        if (paused)
        {
            _debounceTimer.Stop();
            _fallbackTimer.Stop();
        }
        else
        {
            if (!_fallbackTimer.IsEnabled) _fallbackTimer.Start();
            RefreshNow();
        }
    }

    public void ScheduleRefresh()
    {
        if (_disposed || _paused) return;
        _dispatcher.BeginInvoke(() =>
        {
            if (!_debounceTimer.IsEnabled)
            {
                _debounceTimer.Start();
            }
        }, DispatcherPriority.Background);
    }

    public void RefreshNow()
    {
        if (_disposed) return;

        IntPtr shellWnd = NativeMethods.GetShellWindow();
        IntPtr currentFg = NativeMethods.GetForegroundWindow();
        if (currentFg != IntPtr.Zero)
        {
            NativeMethods.GetWindowThreadProcessId(currentFg, out uint fgPid);
            if (fgPid != 0 && fgPid != _ownProcessId)
            {
                _lastExternalForegroundHwnd = currentFg;
            }
        }
        IntPtr activeFg = _lastExternalForegroundHwnd != IntPtr.Zero && NativeMethods.IsWindow(_lastExternalForegroundHwnd)
            ? _lastExternalForegroundHwnd
            : currentFg;
        IntPtr activeRootOwner = activeFg != IntPtr.Zero
            ? NativeMethods.GetAncestor(activeFg, NativeMethods.GA_ROOTOWNER)
            : IntPtr.Zero;

        var excludedProcesses = new HashSet<string>(
            _configService.Current.AppRules
                .Where(r => r.Enabled && r.Action == AppRuleAction.ExcludeFromTaskbar && !string.IsNullOrWhiteSpace(r.ProcessName))
                .Select(r => NormalizeProcessName(r.ProcessName)),
            StringComparer.OrdinalIgnoreCase);

        var windows = new List<WindowInfo>(24);

        NativeMethods.EnumWindows((hWnd, _) =>
        {
            if (hWnd == shellWnd) return true;
            if (!IsTaskbarWindow(hWnd)) return true;

            NativeMethods.GetWindowThreadProcessId(hWnd, out uint pid);
            if (pid == 0 || pid == _ownProcessId) return true;

            string title = NativeMethods.GetWindowTitle(hWnd);
            if (string.IsNullOrWhiteSpace(title)) return true;

            string className = NativeMethods.GetWindowClassName(hWnd);
            if (className is "Progman" or "WorkerW" or "Shell_TrayWnd" or "Shell_SecondaryTrayWnd"
                or "Windows.UI.Core.CoreWindow" or "ApplicationFrameInputSinkWindow")
            {
                return true;
            }

            uint effectivePid = pid;
            if (className == "ApplicationFrameWindow")
            {
                IntPtr coreChild = NativeMethods.FindWindowEx(hWnd, IntPtr.Zero, "Windows.UI.Core.CoreWindow", null);
                if (coreChild != IntPtr.Zero)
                {
                    NativeMethods.GetWindowThreadProcessId(coreChild, out uint childPid);
                    if (childPid != 0) effectivePid = childPid;
                }
            }

            var (exePath, procName) = GetCachedProcessInfo(effectivePid);
            if (string.IsNullOrWhiteSpace(procName)) return true;
            if (excludedProcesses.Contains(NormalizeProcessName(procName))) return true;
            if (procName.Equals("TextInputHost", StringComparison.OrdinalIgnoreCase) ||
                procName.Equals("ShellExperienceHost", StringComparison.OrdinalIgnoreCase) ||
                procName.Equals("SearchHost", StringComparison.OrdinalIgnoreCase) ||
                procName.Equals("StartMenuExperienceHost", StringComparison.OrdinalIgnoreCase))
            {
                return true;
            }

            var icon = GetWindowIcon(hWnd, exePath);
            bool isMinimized = NativeMethods.IsIconic(hWnd);
            bool isActive = !isMinimized && (hWnd == activeFg || hWnd == activeRootOwner);

            windows.Add(new WindowInfo
            {
                Handle = hWnd,
                Title = title,
                ProcessName = procName,
                ExecutablePath = exePath,
                ProcessId = effectivePid,
                IsActive = isActive,
                IsMinimized = isMinimized,
                Icon = icon
            });

            if (!_windowFirstSeenOrder.ContainsKey(hWnd))
            {
                _windowFirstSeenOrder[hWnd] = ++_nextOrderSeq;
            }

            return true;
        }, IntPtr.Zero);

        // Keep stable first-seen order so switching active windows NEVER jumps icons around on the taskbar!
        windows.Sort((a, b) =>
        {
            long oa = _windowFirstSeenOrder.TryGetValue(a.Handle, out var va) ? va : long.MaxValue;
            long ob = _windowFirstSeenOrder.TryGetValue(b.Handle, out var vb) ? vb : long.MaxValue;
            return oa.CompareTo(ob);
        });

        // Prune closed window handles from order tracking
        if (_windowFirstSeenOrder.Count > windows.Count + 20)
        {
            var aliveSet = new HashSet<IntPtr>(windows.Select(w => w.Handle));
            foreach (var h in _windowFirstSeenOrder.Keys.Where(k => !aliveSet.Contains(k)).ToArray())
            {
                _windowFirstSeenOrder.Remove(h);
            }
        }

        OpenWindows = windows;
        WindowsUpdated?.Invoke(OpenWindows);
    }

    private (string ExePath, string ProcName) GetCachedProcessInfo(uint pid)
    {
        if (_pidCache.TryGetValue(pid, out var cached)) return cached;

        string exePath = NativeMethods.GetProcessExecutablePath(pid);
        string procName = !string.IsNullOrEmpty(exePath)
            ? Path.GetFileNameWithoutExtension(exePath)
            : GetProcessNameFallback(pid);

        var info = (exePath, procName);
        if (!string.IsNullOrEmpty(procName))
        {
            _pidCache[pid] = info;
        }
        return info;
    }

    private void PruneCaches()
    {
        if (_pidCache.Count > 120) _pidCache.Clear();
        foreach (var h in _hwndIconCache.Keys)
        {
            if (!NativeMethods.IsWindow(h))
            {
                _hwndIconCache.TryRemove(h, out _);
            }
        }
    }

    private static bool IsTaskbarWindow(IntPtr hWnd)
    {
        if (!NativeMethods.IsWindowVisible(hWnd)) return false;
        if (NativeMethods.IsWindowCloaked(hWnd)) return false;

        long exStyle = NativeMethods.GetWindowLongPtr(hWnd, NativeMethods.GWL_EXSTYLE).ToInt64();
        if ((exStyle & NativeMethods.WS_EX_TOOLWINDOW) != 0) return false;
        if ((exStyle & NativeMethods.WS_EX_NOACTIVATE) != 0 && (exStyle & NativeMethods.WS_EX_APPWINDOW) == 0) return false;

        IntPtr owner = NativeMethods.GetWindow(hWnd, NativeMethods.GW_OWNER);
        if (owner != IntPtr.Zero && (exStyle & NativeMethods.WS_EX_APPWINDOW) == 0) return false;

        return true;
    }

    public ImageSource? GetIconForExecutable(string exePath)
    {
        if (string.IsNullOrWhiteSpace(exePath)) return null;
        if (_exeIconCache.TryGetValue(exePath, out var cached)) return cached;

        ImageSource? extracted = ExtractFileIcon(exePath);
        if (extracted != null)
        {
            _exeIconCache[exePath] = extracted;
        }
        return extracted;
    }

    private ImageSource? GetWindowIcon(IntPtr hWnd, string exePath)
    {
        if (!string.IsNullOrWhiteSpace(exePath) && _exeIconCache.TryGetValue(exePath, out var cachedExe))
        {
            return cachedExe;
        }
        if (_hwndIconCache.TryGetValue(hWnd, out var cachedHwnd))
        {
            return cachedHwnd;
        }

        IntPtr hIcon = IntPtr.Zero;
        if (NativeMethods.SendMessageTimeout(hWnd, NativeMethods.WM_GETICON, new IntPtr(NativeMethods.ICON_BIG), IntPtr.Zero,
            NativeMethods.SMTO_ABORTIFHUNG, 50, out IntPtr result) != IntPtr.Zero)
        {
            hIcon = result;
        }

        if (hIcon == IntPtr.Zero && NativeMethods.SendMessageTimeout(hWnd, NativeMethods.WM_GETICON, new IntPtr(NativeMethods.ICON_SMALL2), IntPtr.Zero,
            NativeMethods.SMTO_ABORTIFHUNG, 50, out result) != IntPtr.Zero)
        {
            hIcon = result;
        }

        if (hIcon == IntPtr.Zero)
        {
            hIcon = NativeMethods.GetClassLongPtr(hWnd, NativeMethods.GCLP_HICON);
        }

        ImageSource? img = null;
        if (hIcon != IntPtr.Zero)
        {
            img = ConvertHIconToImageSource(hIcon, destroyHandle: false);
        }

        if (img == null && !string.IsNullOrWhiteSpace(exePath))
        {
            img = ExtractFileIcon(exePath);
        }

        if (img != null)
        {
            _hwndIconCache[hWnd] = img;
            if (!string.IsNullOrWhiteSpace(exePath))
            {
                _exeIconCache[exePath] = img;
            }
        }

        return img;
    }

    private static ImageSource? ExtractFileIcon(string path)
    {
        try
        {
            if (!File.Exists(path)) return null;
            var shfi = new NativeMethods.SHFILEINFO();
            IntPtr res = NativeMethods.SHGetFileInfo(path, 0, ref shfi, (uint)Marshal.SizeOf(shfi),
                NativeMethods.SHGFI_ICON | NativeMethods.SHGFI_LARGEICON);

            if (res != IntPtr.Zero && shfi.hIcon != IntPtr.Zero)
            {
                return ConvertHIconToImageSource(shfi.hIcon, destroyHandle: true);
            }

            using var icon = Icon.ExtractAssociatedIcon(path);
            if (icon == null) return null;
            var src = Imaging.CreateBitmapSourceFromHIcon(icon.Handle, Int32Rect.Empty, BitmapSizeOptions.FromEmptyOptions());
            src.Freeze();
            return src;
        }
        catch
        {
            return null;
        }
    }

    private static ImageSource? ConvertHIconToImageSource(IntPtr hIcon, bool destroyHandle)
    {
        try
        {
            var src = Imaging.CreateBitmapSourceFromHIcon(hIcon, Int32Rect.Empty, BitmapSizeOptions.FromEmptyOptions());
            src.Freeze();
            return src;
        }
        catch
        {
            return null;
        }
        finally
        {
            if (destroyHandle)
            {
                NativeMethods.DestroyIcon(hIcon);
            }
        }
    }

    private static string GetProcessNameFallback(uint pid)
    {
        try
        {
            using var proc = Process.GetProcessById((int)pid);
            return proc.ProcessName;
        }
        catch
        {
            return string.Empty;
        }
    }

    public static string NormalizeProcessName(string name)
    {
        string trimmed = name.Trim();
        if (trimmed.EndsWith(".exe", StringComparison.OrdinalIgnoreCase))
        {
            trimmed = trimmed[..^4];
        }
        return trimmed;
    }

    public bool IsWindowCurrentlyForeground(WindowInfo win)
    {
        if (!NativeMethods.IsWindow(win.Handle) || NativeMethods.IsIconic(win.Handle)) return false;
        IntPtr currentActive = _lastExternalForegroundHwnd != IntPtr.Zero
            ? _lastExternalForegroundHwnd
            : NativeMethods.GetForegroundWindow();
        return currentActive == win.Handle ||
               NativeMethods.GetAncestor(currentActive, NativeMethods.GA_ROOTOWNER) == win.Handle;
    }

    public void ActivateOrToggleWindow(WindowInfo win)
    {
        if (!NativeMethods.IsWindow(win.Handle)) return;

        bool isMinimized = NativeMethods.IsIconic(win.Handle);
        IntPtr currentActive = _lastExternalForegroundHwnd != IntPtr.Zero
            ? _lastExternalForegroundHwnd
            : NativeMethods.GetForegroundWindow();

        // If this window is already the active non-minimized foreground window, minimize it cleanly
        if (!isMinimized && (currentActive == win.Handle ||
            NativeMethods.GetAncestor(currentActive, NativeMethods.GA_ROOTOWNER) == win.Handle))
        {
            NativeMethods.ShowWindow(win.Handle, NativeMethods.SW_MINIMIZE);
            ScheduleRefresh();
            return;
        }

        // Restore synchronously if minimized so SetForegroundWindow succeeds reliably
        if (isMinimized)
        {
            NativeMethods.ShowWindow(win.Handle, NativeMethods.SW_RESTORE);
        }

        NativeMethods.AllowSetForegroundWindow(-1);
        NativeMethods.BringWindowToTop(win.Handle);
        NativeMethods.SetForegroundWindow(win.Handle);
        _lastExternalForegroundHwnd = win.Handle;
        ScheduleRefresh();
    }

    public static void CloseWindow(IntPtr handle)
    {
        if (NativeMethods.IsWindow(handle))
        {
            NativeMethods.PostMessage(handle, NativeMethods.WM_CLOSE, IntPtr.Zero, IntPtr.Zero);
        }
    }

    public static void MinimizeWindow(IntPtr handle)
    {
        if (NativeMethods.IsWindow(handle))
        {
            NativeMethods.ShowWindowAsync(handle, NativeMethods.SW_MINIMIZE);
        }
    }

    public static void MaximizeOrRestoreWindow(IntPtr handle)
    {
        if (!NativeMethods.IsWindow(handle)) return;
        int cmd = NativeMethods.IsZoomed(handle) ? NativeMethods.SW_RESTORE : NativeMethods.SW_SHOWMAXIMIZED;
        NativeMethods.ShowWindow(handle, cmd);
        NativeMethods.SetForegroundWindow(handle);
    }

    public static void LaunchApplication(string exePath, string arguments = "", string workingDir = "")
    {
        if (string.IsNullOrWhiteSpace(exePath)) return;
        try
        {
            var psi = new ProcessStartInfo
            {
                FileName = exePath,
                Arguments = arguments,
                WorkingDirectory = string.IsNullOrWhiteSpace(workingDir)
                    ? (Path.GetDirectoryName(exePath) ?? string.Empty)
                    : workingDir,
                UseShellExecute = true
            };
            Process.Start(psi);
        }
        catch { }
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        _debounceTimer.Stop();
        _fallbackTimer.Stop();
        DetachShellHook();
        foreach (var h in _hooks)
        {
            NativeMethods.UnhookWinEvent(h);
        }
        _hooks.Clear();
    }
}
