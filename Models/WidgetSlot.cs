namespace NovaBar.Models;

public enum TaskbarZone
{
    Left,
    Center,
    Right
}

public static class WidgetIds
{
    public const string StartButton = "StartButton";
    public const string TaskItems = "TaskItems";
    public const string PinnedApps = "PinnedApps";
    public const string RunningApps = "RunningApps";
    public const string SystemVolume = "SystemVolume";
    public const string NetworkStatus = "NetworkStatus";
    public const string BatteryStatus = "BatteryStatus";
    public const string SystemTray = "SystemTray";
    public const string ControlCenter = "ControlCenter";
    public const string Clock = "Clock";
    public const string ShowDesktop = "ShowDesktop";
    public const string SettingsButton = "SettingsButton";
}

public class WidgetConfig
{
    public string Id { get; set; } = string.Empty;
    public string DisplayName { get; set; } = string.Empty;
    public TaskbarZone Zone { get; set; } = TaskbarZone.Left;
    public int Order { get; set; }
    public bool IsEnabled { get; set; } = true;
    public double Scale { get; set; } = 1.0;

    public WidgetConfig Clone() => new()
    {
        Id = Id,
        DisplayName = DisplayName,
        Zone = Zone,
        Order = Order,
        IsEnabled = IsEnabled,
        Scale = Scale
    };
}
