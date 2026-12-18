using System.ComponentModel;
using System.IO;
using System.Runtime.CompilerServices;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using Windows.Media.Control;

namespace NovaBar.Services;

/// <summary>
/// Event-driven native WinRT SMTC media controller (Spotify, Chrome/YouTube, Edge, VLC, etc.) with 0% idle CPU.
/// </summary>
public sealed class MediaControlService : INotifyPropertyChanged, IDisposable
{
    private readonly Dispatcher _dispatcher;
    private GlobalSystemMediaTransportControlsSessionManager? _manager;
    private GlobalSystemMediaTransportControlsSession? _session;
    private bool _disposed;

    private bool _hasMedia;
    private bool _isPlaying;
    private string _title = "Medya çalmıyor";
    private string _artist = "Spotify, YouTube veya tarayıcı";
    private string _sourceApp = "";
    private ImageSource? _albumArt;

    public bool HasMedia { get => _hasMedia; private set => SetField(ref _hasMedia, value); }
    public bool IsPlaying { get => _isPlaying; private set => SetField(ref _isPlaying, value); }
    public string Title { get => _title; private set => SetField(ref _title, value); }
    public string Artist { get => _artist; private set => SetField(ref _artist, value); }
    public string SourceApp { get => _sourceApp; private set => SetField(ref _sourceApp, value); }
    public ImageSource? AlbumArt { get => _albumArt; private set => SetField(ref _albumArt, value); }

    public event PropertyChangedEventHandler? PropertyChanged;

    public MediaControlService(Dispatcher dispatcher)
    {
        _dispatcher = dispatcher;
    }

    public async Task StartAsync()
    {
        try
        {
            _manager = await GlobalSystemMediaTransportControlsSessionManager.RequestAsync();
            if (_manager == null || _disposed) return;

            _manager.CurrentSessionChanged += Manager_CurrentSessionChanged;
            AttachSession(_manager.GetCurrentSession());
            await RefreshMediaStateAsync();
        }
        catch { }
    }

    private void Manager_CurrentSessionChanged(GlobalSystemMediaTransportControlsSessionManager sender, CurrentSessionChangedEventArgs args)
    {
        if (_disposed) return;
        AttachSession(sender.GetCurrentSession());
        _ = RefreshMediaStateAsync();
    }

    private void AttachSession(GlobalSystemMediaTransportControlsSession? next)
    {
        if (_session != null)
        {
            try
            {
                _session.MediaPropertiesChanged -= Session_Changed;
                _session.PlaybackInfoChanged -= Session_Changed;
            }
            catch { }
        }

        _session = next;

        if (_session != null)
        {
            try
            {
                _session.MediaPropertiesChanged += Session_Changed;
                _session.PlaybackInfoChanged += Session_Changed;
            }
            catch { }
        }
    }

    private void Session_Changed(GlobalSystemMediaTransportControlsSession sender, object args)
    {
        if (_disposed) return;
        _ = RefreshMediaStateAsync();
    }

    public async Task RefreshMediaStateAsync()
    {
        if (_disposed) return;
        var session = _session ?? _manager?.GetCurrentSession();
        if (session == null)
        {
            _ = _dispatcher.BeginInvoke(() =>
            {
                HasMedia = false;
                IsPlaying = false;
                Title = "Medya çalmıyor";
                Artist = "Spotify, YouTube veya tarayıcı";
                SourceApp = "";
                AlbumArt = null;
            });
            return;
        }

        try
        {
            var playback = session.GetPlaybackInfo();
            bool playing = playback?.PlaybackStatus == GlobalSystemMediaTransportControlsSessionPlaybackStatus.Playing;
            var props = await session.TryGetMediaPropertiesAsync();

            string title = string.IsNullOrWhiteSpace(props?.Title) ? "Bilinmeyen Parça" : props.Title.Trim();
            string artist = string.IsNullOrWhiteSpace(props?.Artist) ? (props?.AlbumTitle ?? "") : props.Artist.Trim();
            string app = CleanSourceName(session.SourceAppUserModelId);

            ImageSource? art = null;
            if (props?.Thumbnail != null)
            {
                try
                {
                    using var ras = await props.Thumbnail.OpenReadAsync();
                    using var netStream = ras.AsStreamForRead();
                    using var ms = new MemoryStream();
                    await netStream.CopyToAsync(ms);
                    ms.Position = 0;

                    var bmp = new BitmapImage();
                    bmp.BeginInit();
                    bmp.CacheOption = BitmapCacheOption.OnLoad;
                    bmp.DecodePixelWidth = 128;
                    bmp.StreamSource = ms;
                    bmp.EndInit();
                    bmp.Freeze();
                    art = bmp;
                }
                catch { }
            }

            _ = _dispatcher.BeginInvoke(() =>
            {
                HasMedia = true;
                IsPlaying = playing;
                Title = title;
                Artist = string.IsNullOrWhiteSpace(artist) ? app : artist;
                SourceApp = app;
                AlbumArt = art;
            });
        }
        catch { }
    }

    public async Task PlayPauseAsync()
    {
        try
        {
            var s = _session ?? _manager?.GetCurrentSession();
            if (s != null) await s.TryTogglePlayPauseAsync();
        }
        catch { }
    }

    public async Task NextAsync()
    {
        try
        {
            var s = _session ?? _manager?.GetCurrentSession();
            if (s != null) await s.TrySkipNextAsync();
        }
        catch { }
    }

    public async Task PreviousAsync()
    {
        try
        {
            var s = _session ?? _manager?.GetCurrentSession();
            if (s != null) await s.TrySkipPreviousAsync();
        }
        catch { }
    }

    private static string CleanSourceName(string? aumid)
    {
        if (string.IsNullOrWhiteSpace(aumid)) return "Medya";
        string lower = aumid.ToLowerInvariant();
        if (lower.Contains("spotify")) return "Spotify";
        if (lower.Contains("chrome")) return "Chrome";
        if (lower.Contains("msedge") || lower.Contains("edge")) return "Edge";
        if (lower.Contains("firefox")) return "Firefox";
        if (lower.Contains("brave")) return "Brave";
        if (lower.Contains("opera")) return "Opera";
        if (lower.Contains("vlc")) return "VLC";
        int bang = aumid.IndexOf('!');
        string clean = bang > 0 ? aumid[..bang] : aumid;
        if (clean.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)) clean = clean[..^4];
        return clean;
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
        AttachSession(null);
        if (_manager != null)
        {
            _manager.CurrentSessionChanged -= Manager_CurrentSessionChanged;
            _manager = null;
        }
    }
}
