using System.ComponentModel;
using System.Runtime.CompilerServices;
using System.Windows.Media;

namespace NovaBar.Models;

public class WindowInfo
{
    public IntPtr Handle { get; set; }
    public string Title { get; set; } = string.Empty;
    public string ProcessName { get; set; } = string.Empty;
    public string ExecutablePath { get; set; } = string.Empty;
    public uint ProcessId { get; set; }
    public bool IsActive { get; set; }
    public bool IsMinimized { get; set; }
    public ImageSource? Icon { get; set; }
}

public class TaskbarItemModel : INotifyPropertyChanged
{
    private string _title = string.Empty;
    private ImageSource? _icon;
    private bool _isActive;
    private bool _isRunning;
    private bool _isPinned;
    private bool _isMinimized;
    private int _windowCount;

    public string Key { get; set; } = string.Empty;
    public string AppName { get; set; } = string.Empty;
    public string ExecutablePath { get; set; } = string.Empty;
    public string Arguments { get; set; } = string.Empty;
    public string WorkingDirectory { get; set; } = string.Empty;
    public string ProcessName { get; set; } = string.Empty;
    public List<WindowInfo> Windows { get; set; } = new();

    public IntPtr PrimaryHandle => Windows.Count > 0 ? Windows[0].Handle : IntPtr.Zero;

    public string Title
    {
        get => _title;
        set { if (_title != value) { _title = value; OnPropertyChanged(); } }
    }

    public ImageSource? Icon
    {
        get => _icon;
        set { if (_icon != value) { _icon = value; OnPropertyChanged(); } }
    }

    public bool IsActive
    {
        get => _isActive;
        set { if (_isActive != value) { _isActive = value; OnPropertyChanged(); } }
    }

    public bool IsRunning
    {
        get => _isRunning;
        set { if (_isRunning != value) { _isRunning = value; OnPropertyChanged(); } }
    }

    public bool IsPinned
    {
        get => _isPinned;
        set { if (_isPinned != value) { _isPinned = value; OnPropertyChanged(); } }
    }

    public bool IsMinimized
    {
        get => _isMinimized;
        set { if (_isMinimized != value) { _isMinimized = value; OnPropertyChanged(); } }
    }

    public int WindowCount
    {
        get => _windowCount;
        set { if (_windowCount != value) { _windowCount = value; OnPropertyChanged(); } }
    }

    public event PropertyChangedEventHandler? PropertyChanged;
    private void OnPropertyChanged([CallerMemberName] string? name = null)
        => PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));
}
