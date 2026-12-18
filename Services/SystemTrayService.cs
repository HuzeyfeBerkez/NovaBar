using System.Diagnostics;
using System.IO;
using System.Windows.Media;
using Microsoft.Win32;
using NovaBar.Interop;

namespace NovaBar.Services;

public sealed class BackgroundTrayApp
{
    public string DisplayName { get; init; } = string.Empty;
    public string ProcessName { get; init; } = string.Empty;
    public string ExecutablePath { get; init; } = string.Empty;
    public int ProcessId { get; init; }
    public ImageSource? Icon { get; init; }
    public NativeTrayIconData? NativeIcon { get; init; }
}

/// <summary>
/// Discovers live background system-tray applications on Windows 11 by cross-referencing
/// HKCU\Control Panel\NotifyIconSettings with currently running user-session processes.
/// </summary>
public sealed class SystemTrayService
{
    private static readonly HashSet<string> IgnoredProcesses = new(StringComparer.OrdinalIgnoreCase)
    {
        "explorer", "NovaBar", "svchost", "rundll32", "dllhost", "sihost", "ctfmon",
        "SearchHost", "StartMenuExperienceHost", "ShellExperienceHost", "TextInputHost",
        "RuntimeBroker", "ApplicationFrameHost", "Taskmgr", "conhost", "dwm", "csrss",
        "PhoneExperienceHost", "Narrator", "SecurityHealthSystray"
    };

    private readonly WindowTrackerService _windowTracker;
    private readonly TrayProxyService _trayProxy;

    public SystemTrayService(WindowTrackerService windowTracker, TrayProxyService trayProxy)
    {
        _windowTracker = windowTracker;
        _trayProxy = trayProxy;
    }

    public List<BackgroundTrayApp> GetRunningTrayApps()
    {
        var results = new List<BackgroundTrayApp>();
        var seenExes = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        // 1. Live native Shell_NotifyIcon icons captured via TrayProxyService (full native right-click menu support!)
        foreach (var native in _trayProxy.GetLiveCapturedIcons())
        {
            if (IgnoredProcesses.Contains(native.ProcessName)) continue;
            string dedupeKey = !string.IsNullOrEmpty(native.ExecutablePath)
                ? native.ExecutablePath
                : $"{native.OwnerHwnd}:{native.Uid}";
            if (!seenExes.Add(dedupeKey)) continue;

            string displayName = !string.IsNullOrWhiteSpace(native.Tooltip)
                ? CleanTooltip(native.Tooltip)
                : (!string.IsNullOrEmpty(native.ProcessName) ? native.ProcessName : "Uygulama");

            results.Add(new BackgroundTrayApp
            {
                DisplayName = displayName,
                ProcessName = native.ProcessName,
                ExecutablePath = native.ExecutablePath,
                ProcessId = (int)native.ProcessId,
                Icon = native.Icon ?? _windowTracker.GetIconForExecutable(native.ExecutablePath),
                NativeIcon = native
            });
        }

        // 2. Fallback merge from Windows 11 NotifyIconSettings for apps that ignore TaskbarCreated broadcast
        var registeredByExePath = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        var registeredByFileName = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);

        try
        {
            using var root = Registry.CurrentUser.OpenSubKey(@"Control Panel\NotifyIconSettings");
            if (root != null)
            {
                foreach (string subName in root.GetSubKeyNames())
                {
                    using var sub = root.OpenSubKey(subName);
                    if (sub == null) continue;
                    string? rawPath = sub.GetValue("ExecutablePath") as string;
                    if (string.IsNullOrWhiteSpace(rawPath)) continue;

                    string tip = (sub.GetValue("InitialTooltip") as string)?.Trim() ?? string.Empty;
                    string fileName = Path.GetFileName(rawPath);

                    if (!registeredByExePath.ContainsKey(rawPath) || !string.IsNullOrEmpty(tip))
                        registeredByExePath[rawPath] = tip;
                    if (!string.IsNullOrEmpty(fileName) && (!registeredByFileName.ContainsKey(fileName) || !string.IsNullOrEmpty(tip)))
                        registeredByFileName[fileName] = tip;
                }
            }
        }
        catch { }

        int currentSession = Process.GetCurrentProcess().SessionId;

        foreach (var proc in Process.GetProcesses())
        {
            try
            {
                if (proc.SessionId != currentSession) continue;
                if (IgnoredProcesses.Contains(proc.ProcessName)) continue;

                string exePath = NativeMethods.GetProcessExecutablePath((uint)proc.Id);
                if (string.IsNullOrWhiteSpace(exePath)) continue;
                if (seenExes.Contains(exePath)) continue;

                string fileName = Path.GetFileName(exePath);
                bool matched = registeredByExePath.TryGetValue(exePath, out string? tip);
                if (!matched) matched = registeredByFileName.TryGetValue(fileName, out tip);
                if (!matched) continue;

                seenExes.Add(exePath);

                string displayName = !string.IsNullOrWhiteSpace(tip)
                    ? CleanTooltip(tip)
                    : Path.GetFileNameWithoutExtension(exePath);

                var nativeFallback = _trayProxy.FindCapturedIconForProcess(exePath, proc.ProcessName);

                results.Add(new BackgroundTrayApp
                {
                    DisplayName = displayName,
                    ProcessName = proc.ProcessName,
                    ExecutablePath = exePath,
                    ProcessId = proc.Id,
                    Icon = nativeFallback?.Icon ?? _windowTracker.GetIconForExecutable(exePath),
                    NativeIcon = nativeFallback
                });
            }
            catch { }
            finally
            {
                proc.Dispose();
            }
        }

        return results.OrderBy(a => a.DisplayName, StringComparer.CurrentCultureIgnoreCase).ToList();
    }

    public static void ActivateOrOpenTrayApp(BackgroundTrayApp app)
    {
        // 1. Check if the process already owns a top-level window (even hidden or minimized) and bring it forward
        IntPtr foundWindow = IntPtr.Zero;
        NativeMethods.EnumWindows((hWnd, _) =>
        {
            NativeMethods.GetWindowThreadProcessId(hWnd, out uint pid);
            if ((int)pid != app.ProcessId) return true;

            string title = NativeMethods.GetWindowTitle(hWnd);
            if (string.IsNullOrWhiteSpace(title)) return true;

            long ex = NativeMethods.GetWindowLongPtr(hWnd, NativeMethods.GWL_EXSTYLE).ToInt64();
            if ((ex & NativeMethods.WS_EX_TOOLWINDOW) != 0) return true;

            foundWindow = hWnd;
            return false;
        }, IntPtr.Zero);

        if (foundWindow != IntPtr.Zero)
        {
            NativeMethods.ShowWindow(foundWindow, NativeMethods.IsIconic(foundWindow) ? NativeMethods.SW_RESTORE : NativeMethods.SW_SHOW);
            NativeMethods.AllowSetForegroundWindow(-1);
            NativeMethods.BringWindowToTop(foundWindow);
            NativeMethods.SetForegroundWindow(foundWindow);
            return;
        }

        // 2. Otherwise launch the executable (single-instance tray apps like Discord/Steam/Spotify/Nusa/NVIDIA open their UI!)
        WindowTrackerService.LaunchApplication(app.ExecutablePath);
    }

    public static void OpenFileLocation(BackgroundTrayApp app)
    {
        try
        {
            if (File.Exists(app.ExecutablePath))
            {
                Process.Start(new ProcessStartInfo("explorer.exe", $"/select,\"{app.ExecutablePath}\"") { UseShellExecute = true });
            }
        }
        catch { }
    }

    public static void TerminateTrayApp(BackgroundTrayApp app)
    {
        try
        {
            foreach (var p in Process.GetProcessesByName(app.ProcessName))
            {
                try
                {
                    if (!p.CloseMainWindow())
                    {
                        p.Kill();
                    }
                }
                catch { }
                finally { p.Dispose(); }
            }
        }
        catch { }
    }

    private static string CleanTooltip(string raw)
    {
        // Take first line only and cap length cleanly
        int nl = raw.IndexOfAny(new[] { '\r', '\n' });
        string first = nl >= 0 ? raw[..nl].Trim() : raw.Trim();
        return first.Length > 34 ? first[..33] + "…" : first;
    }
}
