using System.ComponentModel;
using System.Net.NetworkInformation;
using System.Runtime.CompilerServices;
using System.Windows.Forms;
using System.Windows.Threading;
using NovaBar.Interop;

namespace NovaBar.Services;

/// <summary>
/// Ultra-lightweight status provider for Clock, Volume, Network, and Battery widgets.
/// Uses cached CoreAudio COM + event-driven NetworkChange to minimize idle CPU and handle churn.
/// </summary>
public sealed class SystemStatusService : INotifyPropertyChanged, IDisposable
{
    private readonly ConfigService _configService;
    private readonly Dispatcher _dispatcher;
    private readonly DispatcherTimer _clockTimer;
    private readonly DispatcherTimer _volumeTimer;
    private readonly DispatcherTimer _slowHardwareTimer;

    private string _timeText = string.Empty;
    private string _dateText = string.Empty;
    private int _volumePercent = 50;
    private bool _isMuted;
    private string _volumeGlyph = "\uE767";
    private bool _hasBattery;
    private int _batteryPercent = 100;
    private bool _isCharging;
    private string _batteryGlyph = "\uE83F";
    private bool _isOnline = true;
    private bool _isWifi;
    private string _networkGlyph = "\uE839";
    private string _networkTooltip = "Bağlı";
    private bool _disposed;

    public string TimeText { get => _timeText; private set => SetField(ref _timeText, value); }
    public string DateText { get => _dateText; private set => SetField(ref _dateText, value); }
    public int VolumePercent { get => _volumePercent; private set => SetField(ref _volumePercent, value); }
    public bool IsMuted { get => _isMuted; private set => SetField(ref _isMuted, value); }
    public string VolumeGlyph { get => _volumeGlyph; private set => SetField(ref _volumeGlyph, value); }
    public bool HasBattery { get => _hasBattery; private set => SetField(ref _hasBattery, value); }
    public int BatteryPercent { get => _batteryPercent; private set => SetField(ref _batteryPercent, value); }
    public bool IsCharging { get => _isCharging; private set => SetField(ref _isCharging, value); }
    public string BatteryGlyph { get => _batteryGlyph; private set => SetField(ref _batteryGlyph, value); }
    public bool IsOnline { get => _isOnline; private set => SetField(ref _isOnline, value); }
    public bool IsWifi { get => _isWifi; private set => SetField(ref _isWifi, value); }
    public string NetworkGlyph { get => _networkGlyph; private set => SetField(ref _networkGlyph, value); }
    public string NetworkTooltip { get => _networkTooltip; private set => SetField(ref _networkTooltip, value); }

    public event PropertyChangedEventHandler? PropertyChanged;

    public SystemStatusService(ConfigService configService, Dispatcher dispatcher)
    {
        _configService = configService;
        _dispatcher = dispatcher;

        _clockTimer = new DispatcherTimer(DispatcherPriority.Normal, dispatcher)
        {
            Interval = TimeSpan.FromSeconds(1)
        };
        _clockTimer.Tick += (_, _) => UpdateClock();

        // Fast cached COM read (microseconds, zero allocations)
        _volumeTimer = new DispatcherTimer(DispatcherPriority.Background, dispatcher)
        {
            Interval = TimeSpan.FromSeconds(1.5)
        };
        _volumeTimer.Tick += (_, _) => UpdateVolumeOnly();

        // Slow poll for battery & network details (5s instead of 1.8s)
        _slowHardwareTimer = new DispatcherTimer(DispatcherPriority.Background, dispatcher)
        {
            Interval = TimeSpan.FromSeconds(6)
        };
        _slowHardwareTimer.Tick += (_, _) => UpdateBatteryAndNetwork();

        NetworkChange.NetworkAvailabilityChanged += OnNetworkAvailabilityChanged;
    }

    private void OnNetworkAvailabilityChanged(object? sender, NetworkAvailabilityEventArgs e)
    {
        if (_disposed) return;
        _dispatcher.BeginInvoke(UpdateBatteryAndNetwork, DispatcherPriority.Background);
    }

    public void Start()
    {
        UpdateClock();
        UpdateHardwareStatus();
        _clockTimer.Start();
        _volumeTimer.Start();
        _slowHardwareTimer.Start();
    }

    public void SetPaused(bool paused)
    {
        if (_disposed) return;
        if (paused)
        {
            _clockTimer.Stop();
            _volumeTimer.Stop();
            _slowHardwareTimer.Stop();
        }
        else
        {
            UpdateClock();
            UpdateHardwareStatus();
            if (!_clockTimer.IsEnabled) _clockTimer.Start();
            if (!_volumeTimer.IsEnabled) _volumeTimer.Start();
            if (!_slowHardwareTimer.IsEnabled) _slowHardwareTimer.Start();
        }
    }

    public void UpdateClock()
    {
        var now = DateTime.Now;
        var cfg = _configService.Current;
        try { TimeText = now.ToString(cfg.EffectiveClockFormat); }
        catch { TimeText = now.ToString("HH:mm"); }

        try { DateText = now.ToString(cfg.DateFormat); }
        catch { DateText = now.ToString("dd.MM.yyyy"); }
    }

    public void UpdateHardwareStatus()
    {
        UpdateVolumeOnly();
        UpdateBatteryAndNetwork();
    }

    private void UpdateVolumeOnly()
    {
        var (vol, muted) = CoreAudioInterop.GetMasterVolume();
        VolumePercent = vol;
        IsMuted = muted;
        VolumeGlyph = muted || vol == 0 ? "\uE74F"
            : vol < 33 ? "\uE993"
            : vol < 66 ? "\uE994"
            : "\uE767";
    }

    private void UpdateBatteryAndNetwork()
    {
        // Battery
        var power = SystemInformation.PowerStatus;
        HasBattery = power.BatteryChargeStatus != BatteryChargeStatus.NoSystemBattery &&
                     power.BatteryChargeStatus != BatteryChargeStatus.Unknown;
        if (HasBattery)
        {
            BatteryPercent = (int)Math.Round(Math.Clamp(power.BatteryLifePercent, 0f, 1f) * 100f);
            IsCharging = power.PowerLineStatus == PowerLineStatus.Online;
            BatteryGlyph = IsCharging ? "\uE83E"
                : BatteryPercent >= 90 ? "\uE83F"
                : BatteryPercent >= 60 ? "\uE858"
                : BatteryPercent >= 30 ? "\uE854"
                : "\uE851";
        }

        // Network
        try
        {
            bool online = NetworkInterface.GetIsNetworkAvailable();
            IsOnline = online;
            if (!online)
            {
                IsWifi = false;
                NetworkGlyph = "\uEB55";
                NetworkTooltip = "İnternet bağlantısı yok";
            }
            else
            {
                var active = NetworkInterface.GetAllNetworkInterfaces()
                    .FirstOrDefault(n =>
                        n.OperationalStatus == OperationalStatus.Up &&
                        n.NetworkInterfaceType != NetworkInterfaceType.Loopback &&
                        n.NetworkInterfaceType != NetworkInterfaceType.Tunnel);

                if (active != null && active.NetworkInterfaceType == NetworkInterfaceType.Wireless80211)
                {
                    IsWifi = true;
                    NetworkGlyph = "\uE701";
                    NetworkTooltip = $"Wi-Fi: {active.Name}";
                }
                else
                {
                    IsWifi = false;
                    NetworkGlyph = "\uE839";
                    NetworkTooltip = active != null ? $"Ethernet: {active.Name}" : "Bağlı";
                }
            }
        }
        catch
        {
            IsOnline = true;
            NetworkGlyph = "\uE839";
            NetworkTooltip = "Ağ aktif";
        }
    }

    public void SetVolume(int percent)
    {
        CoreAudioInterop.SetMasterVolume(percent);
        UpdateVolumeOnly();
    }

    public void StepVolume(int delta)
    {
        SetVolume(Math.Clamp(VolumePercent + delta, 0, 100));
    }

    public void ToggleMute()
    {
        CoreAudioInterop.ToggleMute();
        UpdateVolumeOnly();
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
        if (_disposed) return;
        _disposed = true;
        NetworkChange.NetworkAvailabilityChanged -= OnNetworkAvailabilityChanged;
        _clockTimer.Stop();
        _volumeTimer.Stop();
        _slowHardwareTimer.Stop();
        CoreAudioInterop.Release();
    }
}
