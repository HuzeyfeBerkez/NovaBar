using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using Microsoft.Win32;
using NovaBar.Interop;
using Windows.Devices.Radios;

namespace NovaBar.Services;

/// <summary>
/// Native Windows Control Center backend: real WinRT Bluetooth & Wi-Fi radio toggles,
/// Windows Dark Mode toggle, Keep Awake (Caffeine), DDC/CI brightness, and on-demand CPU/RAM metrics.
/// </summary>
public sealed class ControlCenterService : INotifyPropertyChanged, IDisposable
{
    private Radio? _bluetoothRadio;
    private Radio? _wifiRadio;
    private ulong _prevIdle;
    private ulong _prevKernel;
    private ulong _prevUser;
    private bool _hasPrevCpu;

    private bool _hasBluetooth;
    private bool _isBluetoothOn;
    private string _bluetoothSubtitle = "Kontrol ediliyor...";

    private bool _hasWifi;
    private bool _isWifiOn;
    private string _wifiSubtitle = "Ethernet / Ağ";

    private bool _isDarkMode = true;
    private bool _isKeepAwake;
    private bool _isBrightnessSupported;
    private int _brightnessPercent = 75;
    private int _cpuPercent;
    private int _ramPercent;
    private string _ramDetailText = "";

    public bool HasBluetooth { get => _hasBluetooth; private set => SetField(ref _hasBluetooth, value); }
    public bool IsBluetoothOn { get => _isBluetoothOn; private set => SetField(ref _isBluetoothOn, value); }
    public string BluetoothSubtitle { get => _bluetoothSubtitle; private set => SetField(ref _bluetoothSubtitle, value); }

    public bool HasWifi { get => _hasWifi; private set => SetField(ref _hasWifi, value); }
    public bool IsWifiOn { get => _isWifiOn; private set => SetField(ref _isWifiOn, value); }
    public string WifiSubtitle { get => _wifiSubtitle; private set => SetField(ref _wifiSubtitle, value); }

    public bool IsDarkMode { get => _isDarkMode; private set => SetField(ref _isDarkMode, value); }
    public bool IsKeepAwake { get => _isKeepAwake; private set => SetField(ref _isKeepAwake, value); }
    public bool IsBrightnessSupported { get => _isBrightnessSupported; private set => SetField(ref _isBrightnessSupported, value); }
    public int BrightnessPercent { get => _brightnessPercent; private set => SetField(ref _brightnessPercent, value); }
    public int CpuPercent { get => _cpuPercent; private set => SetField(ref _cpuPercent, value); }
    public int RamPercent { get => _ramPercent; private set => SetField(ref _ramPercent, value); }
    public string RamDetailText { get => _ramDetailText; private set => SetField(ref _ramDetailText, value); }

    public event PropertyChangedEventHandler? PropertyChanged;

    public async Task RefreshRadiosAsync()
    {
        try
        {
            var access = await Radio.RequestAccessAsync();
            if (access != RadioAccessStatus.Allowed)
            {
                HasBluetooth = false;
                BluetoothSubtitle = "İzin gerekli";
                return;
            }

            var radios = await Radio.GetRadiosAsync();
            _bluetoothRadio = radios.FirstOrDefault(r => r.Kind == RadioKind.Bluetooth);
            _wifiRadio = radios.FirstOrDefault(r => r.Kind == RadioKind.WiFi);

            if (_bluetoothRadio != null)
            {
                HasBluetooth = true;
                IsBluetoothOn = _bluetoothRadio.State == RadioState.On;
                BluetoothSubtitle = IsBluetoothOn ? "Açık" : "Kapalı";
            }
            else
            {
                HasBluetooth = false;
                IsBluetoothOn = false;
                BluetoothSubtitle = "Donanım yok";
            }

            if (_wifiRadio != null)
            {
                HasWifi = true;
                IsWifiOn = _wifiRadio.State == RadioState.On;
                WifiSubtitle = IsWifiOn ? "Açık" : "Kapalı";
            }
            else
            {
                HasWifi = false;
                IsWifiOn = false;
                WifiSubtitle = "Ethernet";
            }
        }
        catch
        {
            HasBluetooth = false;
            BluetoothSubtitle = "Ayarları aç";
        }
    }

    public async Task ToggleBluetoothAsync()
    {
        try
        {
            if (_bluetoothRadio == null) await RefreshRadiosAsync();
            if (_bluetoothRadio == null)
            {
                OpenWindowsSetting("ms-settings:bluetooth");
                return;
            }

            var next = _bluetoothRadio.State == RadioState.On ? RadioState.Off : RadioState.On;
            var res = await _bluetoothRadio.SetStateAsync(next);
            if (res == RadioAccessStatus.Allowed)
            {
                IsBluetoothOn = next == RadioState.On;
                BluetoothSubtitle = IsBluetoothOn ? "Açık" : "Kapalı";
            }
            else
            {
                OpenWindowsSetting("ms-settings:bluetooth");
            }
        }
        catch
        {
            OpenWindowsSetting("ms-settings:bluetooth");
        }
    }

    public async Task ToggleWifiAsync()
    {
        try
        {
            if (_wifiRadio == null) await RefreshRadiosAsync();
            if (_wifiRadio == null)
            {
                OpenWindowsSetting("ms-settings:network");
                return;
            }

            var next = _wifiRadio.State == RadioState.On ? RadioState.Off : RadioState.On;
            var res = await _wifiRadio.SetStateAsync(next);
            if (res == RadioAccessStatus.Allowed)
            {
                IsWifiOn = next == RadioState.On;
                WifiSubtitle = IsWifiOn ? "Açık" : "Kapalı";
            }
            else
            {
                OpenWindowsSetting("ms-settings:network-wifi");
            }
        }
        catch
        {
            OpenWindowsSetting("ms-settings:network");
        }
    }

    public void RefreshThemeState()
    {
        try
        {
            using var key = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
            if (key != null && key.GetValue("AppsUseLightTheme") is int val)
            {
                IsDarkMode = val == 0;
            }
        }
        catch { }
    }

    public void ToggleWindowsDarkMode()
    {
        try
        {
            int nextLight = IsDarkMode ? 1 : 0;
            using var key = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", writable: true);
            if (key != null)
            {
                key.SetValue("AppsUseLightTheme", nextLight, RegistryValueKind.DWord);
                key.SetValue("SystemUsesLightTheme", nextLight, RegistryValueKind.DWord);
                IsDarkMode = nextLight == 0;
            }
        }
        catch { }
    }

    public void ToggleKeepAwake()
    {
        IsKeepAwake = !IsKeepAwake;
        if (IsKeepAwake)
        {
            NativeMethods.SetThreadExecutionState(
                NativeMethods.ES_CONTINUOUS | NativeMethods.ES_SYSTEM_REQUIRED | NativeMethods.ES_DISPLAY_REQUIRED);
        }
        else
        {
            NativeMethods.SetThreadExecutionState(NativeMethods.ES_CONTINUOUS);
        }
    }

    public void RefreshBrightness(IntPtr hwnd)
    {
        if (BrightnessInterop.TryGetBrightness(hwnd, out int pct))
        {
            IsBrightnessSupported = true;
            BrightnessPercent = pct;
        }
        else
        {
            IsBrightnessSupported = false;
        }
    }

    public void SetBrightness(IntPtr hwnd, int percent)
    {
        int clamped = Math.Clamp(percent, 0, 100);
        BrightnessPercent = clamped;
        _ = Task.Run(() => BrightnessInterop.TrySetBrightness(hwnd, clamped));
    }

    public void SampleCpuAndRam()
    {
        // Native GetSystemTimes CPU %
        if (NativeMethods.GetSystemTimes(out var idleFt, out var kernelFt, out var userFt))
        {
            ulong idle = idleFt.ToUInt64();
            ulong kernel = kernelFt.ToUInt64();
            ulong user = userFt.ToUInt64();

            if (_hasPrevCpu)
            {
                ulong idleDiff = idle - _prevIdle;
                ulong totalDiff = (kernel - _prevKernel) + (user - _prevUser);
                if (totalDiff > 0)
                {
                    double busy = (1.0 - (idleDiff / (double)totalDiff)) * 100.0;
                    CpuPercent = (int)Math.Round(Math.Clamp(busy, 0, 100));
                }
            }
            _prevIdle = idle;
            _prevKernel = kernel;
            _prevUser = user;
            _hasPrevCpu = true;
        }

        // Native GlobalMemoryStatusEx RAM %
        var mem = new NativeMethods.MEMORYSTATUSEX { dwLength = (uint)Marshal.SizeOf<NativeMethods.MEMORYSTATUSEX>() };
        if (NativeMethods.GlobalMemoryStatusEx(ref mem))
        {
            RamPercent = (int)Math.Clamp(mem.dwMemoryLoad, 0u, 100u);
            double totalGb = mem.ullTotalPhys / (1024.0 * 1024.0 * 1024.0);
            double usedGb = (mem.ullTotalPhys - mem.ullAvailPhys) / (1024.0 * 1024.0 * 1024.0);
            RamDetailText = $"{usedGb:0.0} / {totalGb:0.0} GB";
        }
    }

    public static void OpenWindowsSetting(string uri)
    {
        try { Process.Start(new ProcessStartInfo(uri) { UseShellExecute = true }); } catch { }
    }

    public static void LockPc()
    {
        try { NativeMethods.LockWorkStation(); } catch { }
    }

    public static void TakeScreenshot()
    {
        try { NativeMethods.TriggerSnippingTool(); } catch { }
    }

    private void SetField<T>(ref T field, T value, [CallerMemberName] string? prop = null)
    {
        if (!EqualityComparer<T>.Default.Equals(field, value))
        {
            field = value;
            PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(prop));
        }
    }

    public void Dispose()
    {
        if (_isKeepAwake)
        {
            NativeMethods.SetThreadExecutionState(NativeMethods.ES_CONTINUOUS);
            _isKeepAwake = false;
        }
    }
}
