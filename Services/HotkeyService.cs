using System.Windows.Input;
using System.Windows.Interop;
using NovaBar.Interop;
using NovaBar.Models;

namespace NovaBar.Services;

/// <summary>
/// Manages global Win32 hotkeys registered against the primary taskbar HwndSource.
/// </summary>
public sealed class HotkeyService : IDisposable
{
    private readonly Dictionary<int, string> _registeredActions = new();
    private HwndSource? _hwndSource;
    private IntPtr _hwnd;
    private int _nextId = 4100;

    public event Action<string>? HotkeyTriggered;

    public void Attach(IntPtr hwnd)
    {
        Detach();
        _hwnd = hwnd;
        _hwndSource = HwndSource.FromHwnd(hwnd);
        _hwndSource?.AddHook(WndProc);
    }

    public void ApplyHotkeys(IEnumerable<HotkeyBinding> bindings)
    {
        UnregisterAll();
        if (_hwnd == IntPtr.Zero) return;

        foreach (var binding in bindings)
        {
            if (!binding.Enabled || string.IsNullOrWhiteSpace(binding.Key)) continue;
            if (!TryParseVirtualKey(binding.Key, out uint vk)) continue;

            uint modifiers = NativeMethods.MOD_NOREPEAT;
            if (binding.Ctrl) modifiers |= NativeMethods.MOD_CONTROL;
            if (binding.Alt) modifiers |= NativeMethods.MOD_ALT;
            if (binding.Shift) modifiers |= NativeMethods.MOD_SHIFT;
            if (binding.Win) modifiers |= NativeMethods.MOD_WIN;

            int id = _nextId++;
            if (NativeMethods.RegisterHotKey(_hwnd, id, modifiers, vk))
            {
                _registeredActions[id] = binding.Action;
            }
        }
    }

    private IntPtr WndProc(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
    {
        if (msg == NativeMethods.WM_HOTKEY)
        {
            int id = wParam.ToInt32();
            if (_registeredActions.TryGetValue(id, out string? action))
            {
                HotkeyTriggered?.Invoke(action);
                handled = true;
            }
        }
        return IntPtr.Zero;
    }

    private static bool TryParseVirtualKey(string keyName, out uint vk)
    {
        vk = 0;
        if (string.IsNullOrWhiteSpace(keyName)) return false;

        string cleaned = keyName.Trim();
        if (cleaned.Length == 1 && char.IsDigit(cleaned[0]))
        {
            cleaned = "D" + cleaned;
        }

        if (Enum.TryParse<Key>(cleaned, ignoreCase: true, out var wpfKey))
        {
            int virtualKey = KeyInterop.VirtualKeyFromKey(wpfKey);
            if (virtualKey > 0)
            {
                vk = (uint)virtualKey;
                return true;
            }
        }
        return false;
    }

    public void UnregisterAll()
    {
        if (_hwnd != IntPtr.Zero)
        {
            foreach (int id in _registeredActions.Keys)
            {
                NativeMethods.UnregisterHotKey(_hwnd, id);
            }
        }
        _registeredActions.Clear();
    }

    public void Detach()
    {
        UnregisterAll();
        if (_hwndSource != null)
        {
            _hwndSource.RemoveHook(WndProc);
            _hwndSource = null;
        }
        _hwnd = IntPtr.Zero;
    }

    public void Dispose()
    {
        Detach();
    }
}
