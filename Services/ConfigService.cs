using System.IO;
using System.Text.Json;
using System.Windows.Threading;
using Microsoft.Win32;
using NovaBar.Interop;
using NovaBar.Models;

namespace NovaBar.Services;

public sealed class ConfigService : IDisposable
{
    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        WriteIndented = true,
        PropertyNameCaseInsensitive = true
    };

    private const string StartupRegPath = @"Software\Microsoft\Windows\CurrentVersion\Run";
    private const string StartupValueName = "NovaBar";

    private FileSystemWatcher? _pinWatcher;
    private DispatcherTimer? _pinDebounceTimer;
    private bool _disposed;

    public string ConfigDirectory { get; }
    public string ConfigPath { get; }
    public TaskbarConfig Current { get; private set; }

    public event Action<TaskbarConfig>? ConfigChanged;

    public ConfigService()
    {
        ConfigDirectory = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData),
            "NovaBar");
        ConfigPath = Path.Combine(ConfigDirectory, "config.json");
        Current = LoadOrCreate();
    }

    private TaskbarConfig LoadOrCreate()
    {
        try
        {
            if (File.Exists(ConfigPath))
            {
                string json = File.ReadAllText(ConfigPath);
                var loaded = JsonSerializer.Deserialize<TaskbarConfig>(json, JsonOptions);
                if (loaded != null)
                {
                    EnsureDefaults(loaded);
                    return loaded;
                }
            }
        }
        catch { }

        var fresh = new TaskbarConfig();
        ImportWindowsPinnedApps(fresh);
        EnsureDefaults(fresh);
        SaveInternal(fresh);
        return fresh;
    }

    private static void EnsureDefaults(TaskbarConfig cfg)
    {
        if (cfg.Widgets == null || cfg.Widgets.Count == 0)
        {
            cfg.Widgets = TaskbarConfig.CreateDefaultWidgets();
        }
        else
        {
            var defaults = TaskbarConfig.CreateDefaultWidgets();
            foreach (var def in defaults)
            {
                if (!cfg.Widgets.Any(w => w.Id == def.Id))
                {
                    cfg.Widgets.Add(def);
                }
            }
        }

        if (cfg.Hotkeys == null || cfg.Hotkeys.Count == 0)
        {
            cfg.Hotkeys = TaskbarConfig.CreateDefaultHotkeys();
        }

        if (!cfg.HasImportedWindowsPins && cfg.PinnedApps.Count == 0)
        {
            ImportWindowsPinnedApps(cfg);
        }
    }

    public static string WindowsPinnedFolder => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData),
        @"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar");

    public void StartWindowsPinAutoSync(Dispatcher dispatcher)
    {
        // Initial automatic sync on startup
        if (SyncWindowsPinnedApps(Current))
        {
            SaveInternal(Current);
            ConfigChanged?.Invoke(Current);
        }

        try
        {
            string dir = WindowsPinnedFolder;
            if (!Directory.Exists(dir)) return;

            _pinDebounceTimer = new DispatcherTimer(DispatcherPriority.Background, dispatcher)
            {
                Interval = TimeSpan.FromMilliseconds(400)
            };
            _pinDebounceTimer.Tick += (_, _) =>
            {
                _pinDebounceTimer.Stop();
                if (_disposed) return;
                if (SyncWindowsPinnedApps(Current))
                {
                    SaveInternal(Current);
                    ConfigChanged?.Invoke(Current);
                }
            };

            _pinWatcher = new FileSystemWatcher(dir, "*.lnk")
            {
                NotifyFilter = NotifyFilters.FileName | NotifyFilters.LastWrite | NotifyFilters.CreationTime,
                EnableRaisingEvents = true
            };

            FileSystemEventHandler onChange = (_, _) => SchedulePinSync(dispatcher);
            RenamedEventHandler onRename = (_, _) => SchedulePinSync(dispatcher);
            _pinWatcher.Created += onChange;
            _pinWatcher.Deleted += onChange;
            _pinWatcher.Changed += onChange;
            _pinWatcher.Renamed += onRename;
        }
        catch { }
    }

    private void SchedulePinSync(Dispatcher dispatcher)
    {
        if (_disposed) return;
        _ = dispatcher.BeginInvoke(() =>
        {
            if (_pinDebounceTimer != null)
            {
                _pinDebounceTimer.Stop();
                _pinDebounceTimer.Start();
            }
        });
    }

    public static bool SyncWindowsPinnedApps(TaskbarConfig cfg)
    {
        cfg.HasImportedWindowsPins = true;
        bool changed = false;
        try
        {
            string pinnedDir = WindowsPinnedFolder;
            if (!Directory.Exists(pinnedDir)) return false;

            var winPins = new List<PinnedAppEntry>();
            string windowsExplorerExe = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "explorer.exe");

            foreach (string lnk in Directory.GetFiles(pinnedDir, "*.lnk").OrderBy(f => File.GetCreationTimeUtc(f)))
            {
                string lnkName = Path.GetFileNameWithoutExtension(lnk);
                var resolved = ShellShortcutResolver.ResolveShortcut(lnk);

                string target = resolved?.TargetPath ?? string.Empty;
                string args = resolved?.Arguments ?? string.Empty;
                string workDir = resolved?.WorkingDirectory ?? string.Empty;

                // Special case: Windows "File Explorer.lnk" uses a Shell PIDL with empty GetPath()
                if (string.IsNullOrWhiteSpace(target) || !File.Exists(target))
                {
                    if (lnkName.Equals("File Explorer", StringComparison.OrdinalIgnoreCase) ||
                        lnkName.Equals("Dosya Gezgini", StringComparison.OrdinalIgnoreCase) ||
                        lnkName.Equals("Windows Explorer", StringComparison.OrdinalIgnoreCase))
                    {
                        target = windowsExplorerExe;
                        lnkName = "Dosya Gezgini";
                    }
                    else
                    {
                        // Store / UWP / Shell namespace shortcut: keep the .lnk itself so it pins, extracts icon, and launches cleanly!
                        target = lnk;
                    }
                }

                if (string.IsNullOrWhiteSpace(target) || !File.Exists(target)) continue;
                if (winPins.Any(p => p.ExecutablePath.Equals(target, StringComparison.OrdinalIgnoreCase)))
                    continue;

                winPins.Add(new PinnedAppEntry
                {
                    Name = lnkName,
                    ExecutablePath = target,
                    Arguments = args,
                    WorkingDirectory = workDir,
                    FromWindowsSync = true
                });
            }

            // Add any newly pinned Windows apps
            foreach (var wp in winPins)
            {
                var existing = cfg.PinnedApps.FirstOrDefault(p =>
                    p.ExecutablePath.Equals(wp.ExecutablePath, StringComparison.OrdinalIgnoreCase));
                if (existing == null)
                {
                    cfg.PinnedApps.Add(wp);
                    changed = true;
                }
                else if (!existing.FromWindowsSync)
                {
                    existing.FromWindowsSync = true;
                }
            }

            // Remove previously Windows-synced apps that were unpinned in Windows
            var winExeSet = new HashSet<string>(winPins.Select(w => w.ExecutablePath), StringComparer.OrdinalIgnoreCase);
            int removed = cfg.PinnedApps.RemoveAll(p => p.FromWindowsSync && !winExeSet.Contains(p.ExecutablePath));
            if (removed > 0) changed = true;
        }
        catch { }

        if (cfg.PinnedApps.Count == 0)
        {
            string explorer = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "explorer.exe");
            if (File.Exists(explorer))
            {
                cfg.PinnedApps.Add(new PinnedAppEntry
                {
                    Name = "Dosya Gezgini",
                    ExecutablePath = explorer,
                    FromWindowsSync = true
                });
                changed = true;
            }
        }
        return changed;
    }

    public static void ImportWindowsPinnedApps(TaskbarConfig cfg)
    {
        SyncWindowsPinnedApps(cfg);
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        _pinDebounceTimer?.Stop();
        if (_pinWatcher != null)
        {
            _pinWatcher.EnableRaisingEvents = false;
            _pinWatcher.Dispose();
            _pinWatcher = null;
        }
    }

    private bool? _lastAppliedStartupState;

    public void SaveAndNotify()
    {
        if (_lastAppliedStartupState != Current.RunAtStartup)
        {
            ApplyStartupRegistry(Current.RunAtStartup);
            _lastAppliedStartupState = Current.RunAtStartup;
        }
        SaveInternal(Current);
        ConfigChanged?.Invoke(Current);
    }

    public void ExportToFile(string filePath)
    {
        string json = JsonSerializer.Serialize(Current, JsonOptions);
        File.WriteAllText(filePath, json);
    }

    public bool ImportFromFile(string filePath)
    {
        try
        {
            string json = File.ReadAllText(filePath);
            var loaded = JsonSerializer.Deserialize<TaskbarConfig>(json, JsonOptions);
            if (loaded == null) return false;
            EnsureDefaults(loaded);
            Current = loaded;
            SaveAndNotify();
            return true;
        }
        catch
        {
            return false;
        }
    }

    public void ApplyThemePreset(string presetName)
    {
        Current.ActiveThemePreset = presetName;
        switch (presetName)
        {
            case "Liquid Glass":
                Current.Backdrop = BackdropStyle.TranslucentGlass;
                Current.EnableLiquidGlass = true;
                Current.GlassSheenIntensity = 0.36;
                Current.BackgroundColorHex = "#131824";
                Current.BackgroundOpacity = 0.72;
                Current.BorderColorHex = "#52FFFFFF";
                Current.AccentColorHex = "#58A6FF";
                Current.TextColorHex = "#F5F8FF";
                Current.MutedTextColorHex = "#A7B4CC";
                Current.HoverColorHex = "#24FFFFFF";
                Current.ActiveItemBackgroundHex = "#2EFFFFFF";
                break;

            case "Liquid Glass Light":
                Current.Backdrop = BackdropStyle.TranslucentGlass;
                Current.EnableLiquidGlass = true;
                Current.GlassSheenIntensity = 0.42;
                Current.BackgroundColorHex = "#EAF0FA";
                Current.BackgroundOpacity = 0.78;
                Current.BorderColorHex = "#88FFFFFF";
                Current.AccentColorHex = "#2563EB";
                Current.TextColorHex = "#111827";
                Current.MutedTextColorHex = "#475569";
                Current.HoverColorHex = "#1A000000";
                Current.ActiveItemBackgroundHex = "#26000000";
                break;

            case "Obsidian Glass":
                Current.Backdrop = BackdropStyle.TranslucentGlass;
                Current.EnableLiquidGlass = true;
                Current.GlassSheenIntensity = 0.25;
                Current.BackgroundColorHex = "#14171F";
                Current.BackgroundOpacity = 0.84;
                Current.BorderColorHex = "#34FFFFFF";
                Current.AccentColorHex = "#4F9CFF";
                Current.TextColorHex = "#F3F5FA";
                Current.MutedTextColorHex = "#9AA4B8";
                Current.HoverColorHex = "#24FFFFFF";
                Current.ActiveItemBackgroundHex = "#2CFFFFFF";
                break;

            case "Pitch Black OLED":
                Current.Backdrop = BackdropStyle.Solid;
                Current.EnableLiquidGlass = false;
                Current.GlassSheenIntensity = 0.0;
                Current.BackgroundColorHex = "#060709";
                Current.BackgroundOpacity = 0.96;
                Current.BorderColorHex = "#22FFFFFF";
                Current.AccentColorHex = "#00E5A3";
                Current.TextColorHex = "#FFFFFF";
                Current.MutedTextColorHex = "#8D96A8";
                Current.HoverColorHex = "#1EFFFFFF";
                Current.ActiveItemBackgroundHex = "#2AFFFFFF";
                break;

            case "Frost Light":
                Current.Backdrop = BackdropStyle.AcrylicBlur;
                Current.EnableLiquidGlass = true;
                Current.GlassSheenIntensity = 0.35;
                Current.BackgroundColorHex = "#EEF2F8";
                Current.BackgroundOpacity = 0.82;
                Current.BorderColorHex = "#45000000";
                Current.AccentColorHex = "#2563EB";
                Current.TextColorHex = "#111827";
                Current.MutedTextColorHex = "#4B5563";
                Current.HoverColorHex = "#18000000";
                Current.ActiveItemBackgroundHex = "#24000000";
                break;

            case "Neon Cyber":
                Current.Backdrop = BackdropStyle.TranslucentGlass;
                Current.EnableLiquidGlass = true;
                Current.GlassSheenIntensity = 0.32;
                Current.BackgroundColorHex = "#0E0B1E";
                Current.BackgroundOpacity = 0.82;
                Current.BorderColorHex = "#66B44CFF";
                Current.AccentColorHex = "#D946EF";
                Current.TextColorHex = "#F8FAFC";
                Current.MutedTextColorHex = "#A78BFA";
                Current.HoverColorHex = "#28D946EF";
                Current.ActiveItemBackgroundHex = "#3AD946EF";
                break;

            case "Minimal Transparent":
                Current.Backdrop = BackdropStyle.TranslucentGlass;
                Current.EnableLiquidGlass = true;
                Current.GlassSheenIntensity = 0.28;
                Current.BackgroundColorHex = "#0F1117";
                Current.BackgroundOpacity = 0.45;
                Current.BorderColorHex = "#34FFFFFF";
                Current.AccentColorHex = "#60A5FA";
                Current.TextColorHex = "#FFFFFF";
                Current.MutedTextColorHex = "#CBD5E1";
                Current.HoverColorHex = "#26FFFFFF";
                Current.ActiveItemBackgroundHex = "#32FFFFFF";
                break;
        }
        SaveAndNotify();
    }

    public void ResetToDefaults()
    {
        var pins = Current.PinnedApps;
        Current = new TaskbarConfig
        {
            HasImportedWindowsPins = true,
            PinnedApps = pins
        };
        SaveAndNotify();
    }

    private void SaveInternal(TaskbarConfig cfg)
    {
        try
        {
            Directory.CreateDirectory(ConfigDirectory);
            string json = JsonSerializer.Serialize(cfg, JsonOptions);
            File.WriteAllText(ConfigPath, json);
        }
        catch { }
    }

    private static void ApplyStartupRegistry(bool enable)
    {
        try
        {
            using var key = Registry.CurrentUser.OpenSubKey(StartupRegPath, writable: true);
            if (key == null) return;
            if (enable)
            {
                string? exePath = Environment.ProcessPath;
                if (!string.IsNullOrWhiteSpace(exePath))
                {
                    key.SetValue(StartupValueName, $"\"{exePath}\"");
                }
            }
            else
            {
                if (key.GetValue(StartupValueName) != null)
                {
                    key.DeleteValue(StartupValueName, throwOnMissingValue: false);
                }
            }
        }
        catch { }
    }
}
