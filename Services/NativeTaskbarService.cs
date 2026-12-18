using System.Windows.Forms;
using System.Windows.Threading;
using NovaBar.Interop;
using NovaBar.Models;

namespace NovaBar.Services;

/// <summary>
/// Safely hides/restores the native Windows taskbar (per-monitor aware), prevents Explorer from popping it back up
/// when Start Menu is opened, and sets exact screen work area via SPI_SETWORKAREA without double-reservation gaps.
/// </summary>
public sealed class NativeTaskbarService : IDisposable
{
    private readonly DispatcherTimer _trayGuardTimer;
    private readonly uint _ownPid = (uint)Environment.ProcessId;
    private NativeMethods.RECT _originalPrimaryWorkArea;
    private bool _hasSavedWorkArea;
    private bool _workAreaModified;
    private bool _nativeHidden;
    private HashSet<string> _coveredMonitors = new(StringComparer.OrdinalIgnoreCase);
    private bool _disposed;

    public bool IsNativeTaskbarHidden => _nativeHidden;

    public NativeTaskbarService(Dispatcher dispatcher)
    {
        if (NativeMethods.SystemParametersInfo(NativeMethods.SPI_GETWORKAREA, 0, ref _originalPrimaryWorkArea, 0))
        {
            _hasSavedWorkArea = true;
        }

        // Ultra-lightweight guard (microsecond Win32 visibility check, zero allocations, zero global hook storm)
        // Ensures Windows Explorer cannot pop Shell_TrayWnd back over NovaBar when Start Menu or Win key is pressed.
        _trayGuardTimer = new DispatcherTimer(DispatcherPriority.Normal, dispatcher)
        {
            Interval = TimeSpan.FromMilliseconds(180)
        };
        _trayGuardTimer.Tick += (_, _) => EnforceHiddenIfNeeded();
    }

    public IntPtr FindExplorerPrimaryTray()
    {
        IntPtr candidate = IntPtr.Zero;
        while (true)
        {
            candidate = NativeMethods.FindWindowEx(IntPtr.Zero, candidate, "Shell_TrayWnd", null);
            if (candidate == IntPtr.Zero) return IntPtr.Zero;
            NativeMethods.GetWindowThreadProcessId(candidate, out uint pid);
            if (pid != 0 && pid != _ownPid) return candidate;
        }
    }

    private void EnforceHiddenIfNeeded()
    {
        if (!_nativeHidden || _disposed) return;

        IntPtr primaryTray = FindExplorerPrimaryTray();
        if (primaryTray != IntPtr.Zero && NativeMethods.IsWindowVisible(primaryTray) && IsTrayOnCoveredMonitor(primaryTray))
        {
            NativeMethods.ShowWindow(primaryTray, NativeMethods.SW_HIDE);
        }

        IntPtr secondary = IntPtr.Zero;
        while (true)
        {
            secondary = NativeMethods.FindWindowEx(IntPtr.Zero, secondary, "Shell_SecondaryTrayWnd", null);
            if (secondary == IntPtr.Zero) break;
            if (NativeMethods.IsWindowVisible(secondary) && IsTrayOnCoveredMonitor(secondary))
            {
                NativeMethods.ShowWindow(secondary, NativeMethods.SW_HIDE);
            }
        }
    }

    public void SetPaused(bool paused)
    {
        if (_disposed) return;
        if (paused)
        {
            _trayGuardTimer.Stop();
        }
        else if (_nativeHidden)
        {
            EnforceHiddenIfNeeded();
            if (!_trayGuardTimer.IsEnabled) _trayGuardTimer.Start();
        }
    }

    public void SetNativeTaskbarHidden(bool hide, IReadOnlyCollection<string>? coveredMonitorDevices = null)
    {
        _nativeHidden = hide;
        _coveredMonitors = coveredMonitorDevices != null
            ? new HashSet<string>(coveredMonitorDevices, StringComparer.OrdinalIgnoreCase)
            : new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        IntPtr primaryTray = FindExplorerPrimaryTray();
        if (primaryTray != IntPtr.Zero)
        {
            bool hideThis = hide && IsTrayOnCoveredMonitor(primaryTray);
            NativeMethods.ShowWindow(primaryTray, hideThis ? NativeMethods.SW_HIDE : NativeMethods.SW_SHOW);
        }

        IntPtr secondary = IntPtr.Zero;
        while (true)
        {
            secondary = NativeMethods.FindWindowEx(IntPtr.Zero, secondary, "Shell_SecondaryTrayWnd", null);
            if (secondary == IntPtr.Zero) break;
            bool hideThis = hide && IsTrayOnCoveredMonitor(secondary);
            NativeMethods.ShowWindow(secondary, hideThis ? NativeMethods.SW_HIDE : NativeMethods.SW_SHOW);
        }

        if (hide)
        {
            if (!_trayGuardTimer.IsEnabled) _trayGuardTimer.Start();
        }
        else
        {
            _trayGuardTimer.Stop();
        }
    }

    private bool IsTrayOnCoveredMonitor(IntPtr trayHwnd)
    {
        if (_coveredMonitors.Count == 0) return true;
        try
        {
            string dev = Screen.FromHandle(trayHwnd).DeviceName;
            return _coveredMonitors.Contains(dev);
        }
        catch
        {
            return true;
        }
    }

    public void UpdatePrimaryWorkArea(bool reserve, BarPosition position, int reservedHeightPx)
    {
        var primary = Screen.PrimaryScreen;
        if (primary == null) return;

        var b = primary.Bounds;
        NativeMethods.RECT target;

        if (!reserve || reservedHeightPx <= 0)
        {
            if (_nativeHidden)
            {
                target = new NativeMethods.RECT { Left = b.Left, Top = b.Top, Right = b.Right, Bottom = b.Bottom };
            }
            else if (_hasSavedWorkArea)
            {
                target = _originalPrimaryWorkArea;
            }
            else
            {
                return;
            }
        }
        else if (position == BarPosition.Top)
        {
            target = new NativeMethods.RECT
            {
                Left = b.Left,
                Top = b.Top + reservedHeightPx,
                Right = b.Right,
                Bottom = b.Bottom
            };
        }
        else
        {
            target = new NativeMethods.RECT
            {
                Left = b.Left,
                Top = b.Top,
                Right = b.Right,
                Bottom = b.Bottom - reservedHeightPx
            };
        }

        NativeMethods.RECT current = default;
        if (NativeMethods.SystemParametersInfo(NativeMethods.SPI_GETWORKAREA, 0, ref current, 0))
        {
            if (current.Left == target.Left && current.Top == target.Top &&
                current.Right == target.Right && current.Bottom == target.Bottom)
            {
                return;
            }
        }

        NativeMethods.SystemParametersInfo(NativeMethods.SPI_SETWORKAREA, 0, ref target, NativeMethods.SPIF_SENDCHANGE);
        _workAreaModified = true;
    }

    public void RestoreWindowsTaskbar()
    {
        try
        {
            _nativeHidden = false;
            _trayGuardTimer.Stop();
            SetNativeTaskbarHidden(false);

            if (_workAreaModified && _hasSavedWorkArea)
            {
                var restoreRect = _originalPrimaryWorkArea;
                NativeMethods.SystemParametersInfo(NativeMethods.SPI_SETWORKAREA, 0, ref restoreRect, NativeMethods.SPIF_SENDCHANGE);
                _workAreaModified = false;
            }
        }
        catch { }
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        _trayGuardTimer.Stop();
        RestoreWindowsTaskbar();
    }
}
