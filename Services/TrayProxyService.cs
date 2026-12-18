using System.Collections.Concurrent;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using NovaBar.Interop;

namespace NovaBar.Services;

public sealed class NativeTrayIconData
{
    public IntPtr OwnerHwnd { get; set; }
    public uint Uid { get; set; }
    public uint CallbackMessage { get; set; }
    public uint Version { get; set; }
    public uint ProcessId { get; set; }
    public string ProcessName { get; set; } = string.Empty;
    public string ExecutablePath { get; set; } = string.Empty;
    public string Tooltip { get; set; } = string.Empty;
    public ImageSource? Icon { get; set; }
    public bool IsHiddenState { get; set; }
}

/// <summary>
/// Safe user-mode Shell_TrayWnd WM_COPYDATA proxy (zero DLL injection, zero admin rights).
/// Captures real Shell_NotifyIcon registrations from running apps and forwards every message to Explorer's
/// real Shell_TrayWnd, enabling genuine app-native right-click context menus (Discord, Steam, NVIDIA, Nusa, etc.).
/// </summary>
public sealed class TrayProxyService : IDisposable
{
    private const int WM_COPYDATA = 0x004A;
    private const int WM_LBUTTONDOWN = 0x0201;
    private const int WM_LBUTTONUP = 0x0202;
    private const int WM_LBUTTONDBLCLK = 0x0203;
    private const int WM_RBUTTONDOWN = 0x0204;
    private const int WM_RBUTTONUP = 0x0205;
    private const int WM_CONTEXTMENU = 0x007B;
    private const int NIN_SELECT = 0x0400;

    private const uint NIM_ADD = 0;
    private const uint NIM_MODIFY = 1;
    private const uint NIM_DELETE = 2;
    private const uint NIM_SETVERSION = 4;

    private const uint NIF_MESSAGE = 0x00000001;
    private const uint NIF_ICON = 0x00000002;
    private const uint NIF_TIP = 0x00000004;
    private const uint NIF_STATE = 0x00000008;
    private const uint NIS_HIDDEN = 0x00000001;

    private static readonly IntPtr HWND_BROADCAST = new(0xFFFF);

    [StructLayout(LayoutKind.Sequential)]
    private struct COPYDATASTRUCT
    {
        public IntPtr dwData;
        public int cbData;
        public IntPtr lpData;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct WNDCLASSEX
    {
        public uint cbSize;
        public uint style;
        public WndProcDelegate lpfnWndProc;
        public int cbClsExtra;
        public int cbWndExtra;
        public IntPtr hInstance;
        public IntPtr hIcon;
        public IntPtr hCursor;
        public IntPtr hbrBackground;
        public string? lpszMenuName;
        public string lpszClassName;
        public IntPtr hIconSm;
    }

    private delegate IntPtr WndProcDelegate(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);

    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern ushort RegisterClassEx(ref WNDCLASSEX lpwcx);

    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr CreateWindowEx(
        uint dwExStyle, string lpClassName, string lpWindowName, uint dwStyle,
        int x, int y, int nWidth, int nHeight, IntPtr hWndParent, IntPtr hMenu, IntPtr hInstance, IntPtr lpParam);

    [DllImport("user32.dll")]
    private static extern bool DestroyWindow(IntPtr hWnd);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern IntPtr DefWindowProc(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
    private static extern IntPtr GetModuleHandle(string? lpModuleName);

    [DllImport("user32.dll", SetLastError = true)]
    private static extern bool SendNotifyMessage(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);

    private readonly NativeTaskbarService _nativeTaskbarService;
    private readonly WindowTrackerService _windowTracker;
    private readonly ConcurrentDictionary<(IntPtr Hwnd, uint Uid), NativeTrayIconData> _icons = new();
    private readonly WndProcDelegate _wndProcDelegate;
    private readonly uint _taskbarCreatedMsg;
    private IntPtr _proxyHwnd;
    private IntPtr _explorerTrayHwnd;
    private bool _disposed;

    public TrayProxyService(NativeTaskbarService nativeTaskbarService, WindowTrackerService windowTracker)
    {
        _nativeTaskbarService = nativeTaskbarService;
        _windowTracker = windowTracker;
        _wndProcDelegate = ProxyWndProc;
        _taskbarCreatedMsg = NativeMethods.RegisterWindowMessage("TaskbarCreated");
    }

    public void Start()
    {
        if (_proxyHwnd != IntPtr.Zero) return;

        try
        {
            _explorerTrayHwnd = _nativeTaskbarService.FindExplorerPrimaryTray();
            IntPtr hInst = GetModuleHandle(null);

            var wc = new WNDCLASSEX
            {
                cbSize = (uint)Marshal.SizeOf<WNDCLASSEX>(),
                lpfnWndProc = _wndProcDelegate,
                hInstance = hInst,
                lpszClassName = "Shell_TrayWnd"
            };
            RegisterClassEx(ref wc);

            // Create hidden top-level proxy window (WS_POPUP = 0x80000000, not visible, placed topmost in Z-order so FindWindow sees it first)
            _proxyHwnd = CreateWindowEx(
                (uint)(NativeMethods.WS_EX_TOOLWINDOW | NativeMethods.WS_EX_NOACTIVATE),
                "Shell_TrayWnd",
                "",
                0x80000000u,
                0, 0, 1, 1,
                IntPtr.Zero, IntPtr.Zero, hInst, IntPtr.Zero);

            if (_proxyHwnd != IntPtr.Zero)
            {
                // Keep proxy ahead of Explorer's Shell_TrayWnd in Z-order without showing it
                NativeMethods.SetWindowPos(_proxyHwnd, NativeMethods.HWND_TOPMOST, 0, 0, 0, 0,
                    NativeMethods.SWP_NOMOVE | NativeMethods.SWP_NOSIZE | NativeMethods.SWP_NOACTIVATE);

                // Ask all running tray apps (Discord, Steam, NVIDIA, Nusa, Spotify, etc.) to re-register their tray icons!
                SendNotifyMessage(HWND_BROADCAST, _taskbarCreatedMsg, IntPtr.Zero, IntPtr.Zero);
            }
        }
        catch { }
    }

    private IntPtr ProxyWndProc(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam)
    {
        if (msg == WM_COPYDATA && lParam != IntPtr.Zero)
        {
            try
            {
                var cds = Marshal.PtrToStructure<COPYDATASTRUCT>(lParam);
                if (cds.dwData == new IntPtr(1) && cds.cbData >= 36 && cds.lpData != IntPtr.Zero)
                {
                    ParseShellTrayData(cds.lpData, cds.cbData);
                }

                // Always forward to Explorer's real Shell_TrayWnd so native Windows tray stays 100% in sync!
                if (_explorerTrayHwnd == IntPtr.Zero || !NativeMethods.IsWindow(_explorerTrayHwnd))
                {
                    _explorerTrayHwnd = _nativeTaskbarService.FindExplorerPrimaryTray();
                }
                if (_explorerTrayHwnd != IntPtr.Zero && _explorerTrayHwnd != _proxyHwnd)
                {
                    NativeMethods.SendMessageTimeout(_explorerTrayHwnd, WM_COPYDATA, wParam, lParam,
                        NativeMethods.SMTO_ABORTIFHUNG, 120, out IntPtr fwdResult);
                    return fwdResult != IntPtr.Zero ? fwdResult : new IntPtr(1);
                }
                return new IntPtr(1);
            }
            catch
            {
                return new IntPtr(1);
            }
        }

        return DefWindowProc(hWnd, msg, wParam, lParam);
    }

    private void ParseShellTrayData(IntPtr ptr, int cbData)
    {
        // SHELLTRAYDATA wire format (32-bit packed handles even on x64 Windows):
        // [0..3]  signature (0x34753423)
        // [4..7]  dwMessage (NIM_ADD=0, NIM_MODIFY=1, NIM_DELETE=2, NIM_SETVERSION=4)
        // [8..11] cbSize
        // [12..15] hWnd (32-bit sign-extended)
        // [16..19] uID
        // [20..23] uFlags
        // [24..27] uCallbackMessage
        // [28..31] hIcon (32-bit sign-extended)
        // [32..287] szTip (128 WCHARs)
        // [288..291] dwState
        // [292..295] dwStateMask
        // [808..811] uVersion
        uint nimMessage = (uint)Marshal.ReadInt32(ptr, 4);
        int rawHwnd32 = Marshal.ReadInt32(ptr, 12);
        IntPtr ownerHwnd = new(rawHwnd32);
        uint uid = (uint)Marshal.ReadInt32(ptr, 16);
        uint uFlags = (uint)Marshal.ReadInt32(ptr, 20);
        uint callbackMsg = (uint)Marshal.ReadInt32(ptr, 24);
        int rawIcon32 = Marshal.ReadInt32(ptr, 28);
        IntPtr hIcon = new(rawIcon32);

        if (ownerHwnd == IntPtr.Zero) return;
        var key = (ownerHwnd, uid);

        if (nimMessage == NIM_DELETE)
        {
            _icons.TryRemove(key, out _);
            return;
        }

        NativeMethods.GetWindowThreadProcessId(ownerHwnd, out uint pid);
        if (pid == 0 || pid == (uint)Environment.ProcessId) return;

        var entry = _icons.GetOrAdd(key, _ =>
        {
            string exePath = NativeMethods.GetProcessExecutablePath(pid);
            string procName = !string.IsNullOrEmpty(exePath) ? Path.GetFileNameWithoutExtension(exePath) : string.Empty;
            return new NativeTrayIconData
            {
                OwnerHwnd = ownerHwnd,
                Uid = uid,
                ProcessId = pid,
                ExecutablePath = exePath,
                ProcessName = procName
            };
        });

        if ((uFlags & NIF_MESSAGE) != 0 && callbackMsg != 0)
        {
            entry.CallbackMessage = callbackMsg;
        }

        if ((uFlags & NIF_TIP) != 0 && cbData >= 288)
        {
            string tip = ReadUtf16String(ptr, 32, 128);
            if (!string.IsNullOrWhiteSpace(tip)) entry.Tooltip = tip;
        }

        if ((uFlags & NIF_STATE) != 0 && cbData >= 296)
        {
            uint state = (uint)Marshal.ReadInt32(ptr, 288);
            uint mask = (uint)Marshal.ReadInt32(ptr, 292);
            if ((mask & NIS_HIDDEN) != 0)
            {
                entry.IsHiddenState = (state & NIS_HIDDEN) != 0;
            }
        }

        if (nimMessage == NIM_SETVERSION && cbData >= 812)
        {
            entry.Version = (uint)Marshal.ReadInt32(ptr, 808);
        }

        if ((uFlags & NIF_ICON) != 0 && hIcon != IntPtr.Zero)
        {
            try
            {
                var src = Imaging.CreateBitmapSourceFromHIcon(hIcon, Int32Rect.Empty, BitmapSizeOptions.FromEmptyOptions());
                src.Freeze();
                entry.Icon = src;
            }
            catch { }
        }

        if (entry.Icon == null && !string.IsNullOrEmpty(entry.ExecutablePath))
        {
            entry.Icon = _windowTracker.GetIconForExecutable(entry.ExecutablePath);
        }
    }

    private static string ReadUtf16String(IntPtr basePtr, int byteOffset, int maxChars)
    {
        var sb = new StringBuilder(maxChars);
        for (int i = 0; i < maxChars; i++)
        {
            char c = (char)Marshal.ReadInt16(basePtr, byteOffset + i * 2);
            if (c == '\0') break;
            sb.Append(c);
        }
        return sb.ToString().Trim();
    }

    public List<NativeTrayIconData> GetLiveCapturedIcons()
    {
        var alive = new List<NativeTrayIconData>();
        foreach (var kv in _icons.ToArray())
        {
            if (!NativeMethods.IsWindow(kv.Key.Hwnd))
            {
                _icons.TryRemove(kv.Key, out _);
                continue;
            }
            if (!kv.Value.IsHiddenState)
            {
                alive.Add(kv.Value);
            }
        }
        return alive;
    }

    public NativeTrayIconData? FindCapturedIconForProcess(string executablePath, string processName)
    {
        foreach (var icon in GetLiveCapturedIcons())
        {
            if (!string.IsNullOrEmpty(executablePath) &&
                !string.IsNullOrEmpty(icon.ExecutablePath) &&
                icon.ExecutablePath.Equals(executablePath, StringComparison.OrdinalIgnoreCase))
            {
                return icon;
            }
            if (!string.IsNullOrEmpty(processName) &&
                icon.ProcessName.Equals(processName, StringComparison.OrdinalIgnoreCase))
            {
                return icon;
            }
        }
        return null;
    }

    /// <summary>
    /// Invokes the tray application's OWN NATIVE right-click context menu right at the current cursor position!
    /// </summary>
    public static bool SendNativeRightClick(NativeTrayIconData icon)
    {
        if (icon.OwnerHwnd == IntPtr.Zero || icon.CallbackMessage == 0 || !NativeMethods.IsWindow(icon.OwnerHwnd))
            return false;

        try
        {
            NativeMethods.GetCursorPos(out var pt);
            NativeMethods.AllowSetForegroundWindow((int)icon.ProcessId);
            NativeMethods.SetForegroundWindow(icon.OwnerHwnd);

            if (icon.Version >= 4)
            {
                IntPtr wParam = MakeLParam(pt.X, pt.Y);
                NativeMethods.PostMessage(icon.OwnerHwnd, icon.CallbackMessage, wParam, MakeLParam(WM_RBUTTONDOWN, (int)icon.Uid));
                NativeMethods.PostMessage(icon.OwnerHwnd, icon.CallbackMessage, wParam, MakeLParam(WM_RBUTTONUP, (int)icon.Uid));
                NativeMethods.PostMessage(icon.OwnerHwnd, icon.CallbackMessage, wParam, MakeLParam(WM_CONTEXTMENU, (int)icon.Uid));
            }
            else
            {
                IntPtr wParam = new((int)icon.Uid);
                NativeMethods.PostMessage(icon.OwnerHwnd, icon.CallbackMessage, wParam, new IntPtr(WM_RBUTTONDOWN));
                NativeMethods.PostMessage(icon.OwnerHwnd, icon.CallbackMessage, wParam, new IntPtr(WM_RBUTTONUP));
                NativeMethods.PostMessage(icon.OwnerHwnd, icon.CallbackMessage, wParam, new IntPtr(WM_CONTEXTMENU));
            }
            return true;
        }
        catch
        {
            return false;
        }
    }

    public static bool SendNativeLeftClick(NativeTrayIconData icon)
    {
        if (icon.OwnerHwnd == IntPtr.Zero || icon.CallbackMessage == 0 || !NativeMethods.IsWindow(icon.OwnerHwnd))
            return false;

        try
        {
            NativeMethods.GetCursorPos(out var pt);
            NativeMethods.AllowSetForegroundWindow((int)icon.ProcessId);
            NativeMethods.SetForegroundWindow(icon.OwnerHwnd);

            if (icon.Version >= 4)
            {
                IntPtr wParam = MakeLParam(pt.X, pt.Y);
                NativeMethods.PostMessage(icon.OwnerHwnd, icon.CallbackMessage, wParam, MakeLParam(WM_LBUTTONDOWN, (int)icon.Uid));
                NativeMethods.PostMessage(icon.OwnerHwnd, icon.CallbackMessage, wParam, MakeLParam(WM_LBUTTONUP, (int)icon.Uid));
                NativeMethods.PostMessage(icon.OwnerHwnd, icon.CallbackMessage, wParam, MakeLParam(NIN_SELECT, (int)icon.Uid));
            }
            else
            {
                IntPtr wParam = new((int)icon.Uid);
                NativeMethods.PostMessage(icon.OwnerHwnd, icon.CallbackMessage, wParam, new IntPtr(WM_LBUTTONDOWN));
                NativeMethods.PostMessage(icon.OwnerHwnd, icon.CallbackMessage, wParam, new IntPtr(WM_LBUTTONUP));
                NativeMethods.PostMessage(icon.OwnerHwnd, icon.CallbackMessage, wParam, new IntPtr(WM_LBUTTONDBLCLK));
            }
            return true;
        }
        catch
        {
            return false;
        }
    }

    private static IntPtr MakeLParam(int low, int high)
        => new(((high & 0xFFFF) << 16) | (low & 0xFFFF));

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        if (_proxyHwnd != IntPtr.Zero)
        {
            DestroyWindow(_proxyHwnd);
            _proxyHwnd = IntPtr.Zero;
            // Re-sync running apps back to Explorer's real Shell_TrayWnd cleanly on exit
            SendNotifyMessage(HWND_BROADCAST, _taskbarCreatedMsg, IntPtr.Zero, IntPtr.Zero);
        }
        _icons.Clear();
    }
}
