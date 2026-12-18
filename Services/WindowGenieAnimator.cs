using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Forms;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using NovaBar.Interop;
using NovaBar.Models;
using Brushes = System.Windows.Media.Brushes;
using PixelFormat = System.Drawing.Imaging.PixelFormat;
using Rect = System.Windows.Rect;

namespace NovaBar.Services;

/// <summary>
/// Pure visual overlay macOS Genie / Sweep ("Süpürge") animator for window minimize and restore.
/// - NEVER alters real window position, size, or monitor placement.
/// - Caches minimized window snapshots so Restore sweeps UP smoothly FIRST, then hands off seamlessly to the real window
///   at the end of the sweep (eliminating double pop-in / Windows animation overlap!).
/// - Strictly scoped to the target window's own monitor (100% safe across mixed-orientation multi-monitor setups).
/// </summary>
public sealed class WindowGenieAnimator : IDisposable
{
    private const int StripCount = 22;
    private const int MaxCachedSnapshots = 3;

    private sealed class CachedWindowSnapshot
    {
        public CroppedBitmap[] Strips { get; init; } = Array.Empty<CroppedBitmap>();
        public Rectangle ClippedRectPx { get; init; }
        public string MonitorDeviceName { get; init; } = string.Empty;
        public DateTime CapturedUtc { get; init; }
    }

    private sealed class GenieCanvas : FrameworkElement
    {
        public CroppedBitmap[]? Strips;
        public Rect SourceDipRect;
        public double AnchorDipX;
        public double AnchorDipY;
        public double IconDipWidth = 34;
        public double Progress; // 0 = full window, 1 = sucked into dock icon
        public double OverlayFade = 1.0;

        protected override void OnRender(DrawingContext dc)
        {
            if (Strips == null || Strips.Length == 0) return;

            double p = Math.Clamp(Progress, 0.0, 1.0);
            double ease = EaseInOutCubic(p);

            double winX = SourceDipRect.X;
            double winY = SourceDipRect.Y;
            double winW = SourceDipRect.Width;
            double winH = SourceDipRect.Height;
            if (winW < 4 || winH < 4) return;

            bool dockIsBelow = AnchorDipY >= winY + winH * 0.5;
            double halfIconW = IconDipWidth * 0.5;

            double topY, botY;
            if (dockIsBelow)
            {
                topY = Lerp(winY, AnchorDipY - 2, Math.Pow(ease, 1.38));
                botY = Lerp(winY + winH, AnchorDipY, Math.Pow(ease, 0.56));
            }
            else
            {
                topY = Lerp(winY, AnchorDipY, Math.Pow(ease, 0.56));
                botY = Lerp(winY + winH, AnchorDipY + 2, Math.Pow(ease, 1.38));
            }

            double overallOpacity = Math.Clamp((1.0 - Math.Pow(p, 2.6)) * OverlayFade, 0.0, 1.0);
            if (overallOpacity <= 0.01) return;

            dc.PushOpacity(overallOpacity);

            int n = Strips.Length;
            double totalTravel = Math.Max(1.0, Math.Abs(AnchorDipY - (dockIsBelow ? winY : winY + winH)));

            for (int i = 0; i < n; i++)
            {
                double u0 = i / (double)n;
                double u1 = (i + 1) / (double)n;

                double y0 = Lerp(topY, botY, u0);
                double y1 = Lerp(topY, botY, u1);
                double h = Math.Max(1.2, (y1 - y0) + 0.85);

                double distNorm = dockIsBelow
                    ? Math.Clamp((y0 - winY) / totalTravel, 0.0, 1.0)
                    : Math.Clamp(((winY + winH) - y1) / totalTravel, 0.0, 1.0);

                double sCurve = 0.5 - 0.5 * Math.Cos(Math.PI * Math.Pow(distNorm, 1.15));
                double pinch = Math.Clamp(sCurve * Math.Pow(ease, 0.85) + Math.Pow(ease, 2.2) * (1.0 - sCurve), 0.0, 1.0);

                double left = Lerp(winX, AnchorDipX - halfIconW, pinch);
                double right = Lerp(winX + winW, AnchorDipX + halfIconW, pinch);
                double w = Math.Max(2.0, right - left);

                dc.DrawImage(Strips[i], new Rect(left, y0, w, h));
            }

            dc.Pop();
        }

        private static double Lerp(double a, double b, double t) => a + (b - a) * t;
        private static double EaseInOutCubic(double t)
            => t < 0.5 ? 4 * t * t * t : 1 - Math.Pow(-2 * t + 2, 3) / 2;
    }

    private readonly ConfigService _configService;
    private readonly Dictionary<IntPtr, CachedWindowSnapshot> _cachedSnapshots = new();
    private Window? _overlayWindow;
    private GenieCanvas? _canvas;
    private readonly Stopwatch _stopwatch = new();
    private double _sweepDurationMs = 215.0;
    private double _handoffCrossFadeMs = 45.0;
    private bool _isRestore;
    private bool _restoreActionFired;
    private Action? _pendingRestoreAction;
    private bool _isAnimating;
    private bool _disposed;

    public WindowGenieAnimator(ConfigService configService)
    {
        _configService = configService;
    }

    private void EnsureOverlayWindow()
    {
        if (_overlayWindow != null) return;

        _canvas = new GenieCanvas { IsHitTestVisible = false };
        _overlayWindow = new Window
        {
            Title = "NovaBar_GenieOverlay",
            WindowStyle = WindowStyle.None,
            AllowsTransparency = true,
            Background = Brushes.Transparent,
            Topmost = true,
            ShowInTaskbar = false,
            ShowActivated = false,
            ResizeMode = ResizeMode.NoResize,
            IsHitTestVisible = false,
            Content = _canvas
        };

        _overlayWindow.SourceInitialized += (_, _) =>
        {
            IntPtr hwnd = new WindowInteropHelper(_overlayWindow).Handle;
            long ex = NativeMethods.GetWindowLongPtr(hwnd, NativeMethods.GWL_EXSTYLE).ToInt64();
            ex |= NativeMethods.WS_EX_TOOLWINDOW | NativeMethods.WS_EX_NOACTIVATE | NativeMethods.WS_EX_TRANSPARENT;
            NativeMethods.SetWindowLongPtr(hwnd, NativeMethods.GWL_EXSTYLE, new IntPtr(ex));
        };
    }

    public void PlayMinimizeGenie(IntPtr targetHwnd, Screen clickedDockScreen, double iconCenterScreenPxX, double iconCenterScreenPxY, Action performMinimize)
    {
        if (_disposed || !_configService.Current.EnableWindowGenieAnimation || !NativeMethods.IsWindow(targetHwnd))
        {
            performMinimize();
            return;
        }

        try
        {
            if (!TryGetVisibleMonitorClippedRect(targetHwnd, out var winScreen, out var clippedRectPx))
            {
                performMinimize();
                return;
            }

            var strips = CaptureAndSlice(clippedRectPx);
            if (strips == null)
            {
                performMinimize();
                return;
            }

            // Cache snapshot for seamless zero-overlap Genie Restore later!
            CacheSnapshot(targetHwnd, new CachedWindowSnapshot
            {
                Strips = strips,
                ClippedRectPx = clippedRectPx,
                MonitorDeviceName = winScreen.DeviceName,
                CapturedUtc = DateTime.UtcNow
            });

            // Paint Genie overlay over window FIRST, then minimize natively immediately behind it
            StartOverlayAnimation(winScreen, clippedRectPx, clickedDockScreen, iconCenterScreenPxX, iconCenterScreenPxY, strips, isRestore: false, deferredRestoreAction: null);
            performMinimize();
        }
        catch
        {
            performMinimize();
            StopAnimation();
        }
    }

    public void PlayRestoreGenieAsync(IntPtr targetHwnd, Screen clickedDockScreen, double iconCenterScreenPxX, double iconCenterScreenPxY, Action performRestore)
    {
        if (_disposed || !_configService.Current.EnableWindowGenieAnimation || !NativeMethods.IsWindow(targetHwnd))
        {
            performRestore();
            return;
        }

        // Seamless pre-restore Genie sweep: ONLY animate when we have a cached snapshot from minimize!
        // That way the real window NEVER pops open prematurely before the sweep finishes!
        if (_cachedSnapshots.TryGetValue(targetHwnd, out var snap))
        {
            _cachedSnapshots.Remove(targetHwnd);
            Screen? winScreen = Screen.AllScreens.FirstOrDefault(s =>
                s.DeviceName.Equals(snap.MonitorDeviceName, StringComparison.OrdinalIgnoreCase));

            if (winScreen != null && snap.Strips.Length > 0)
            {
                try
                {
                    // Play Genie rising sweep FIRST while real window is still minimized;
                    // hand off to native performRestore() right as sweep reaches full shape!
                    StartOverlayAnimation(
                        winScreen,
                        snap.ClippedRectPx,
                        clickedDockScreen,
                        iconCenterScreenPxX,
                        iconCenterScreenPxY,
                        snap.Strips,
                        isRestore: true,
                        deferredRestoreAction: performRestore);
                    return;
                }
                catch
                {
                    StopAnimation();
                }
            }
        }

        // Fallback for windows minimized before NovaBar launched: clean instant native restore (zero double-animation!)
        performRestore();
    }

    private void CacheSnapshot(IntPtr hwnd, CachedWindowSnapshot snapshot)
    {
        PruneDeadSnapshots();
        _cachedSnapshots[hwnd] = snapshot;

        while (_cachedSnapshots.Count > MaxCachedSnapshots)
        {
            var oldest = _cachedSnapshots.OrderBy(kv => kv.Value.CapturedUtc).First().Key;
            _cachedSnapshots.Remove(oldest);
        }
    }

    private void PruneDeadSnapshots()
    {
        foreach (var h in _cachedSnapshots.Keys.Where(h => !NativeMethods.IsWindow(h)).ToArray())
        {
            _cachedSnapshots.Remove(h);
        }
    }

    private void StartOverlayAnimation(
        Screen winScreen,
        Rectangle clippedRectPx,
        Screen clickedDockScreen,
        double iconCenterScreenPxX,
        double iconCenterScreenPxY,
        CroppedBitmap[] strips,
        bool isRestore,
        Action? deferredRestoreAction)
    {
        StopAnimation();
        EnsureOverlayWindow();
        if (_overlayWindow == null || _canvas == null)
        {
            deferredRestoreAction?.Invoke();
            return;
        }

        var b = winScreen.Bounds;

        _overlayWindow.Left = b.Left;
        _overlayWindow.Top = b.Top;
        _overlayWindow.Width = b.Width;
        _overlayWindow.Height = b.Height;
        _overlayWindow.Show();

        var src = PresentationSource.FromVisual(_overlayWindow);
        double dpiX = src?.CompositionTarget?.TransformToDevice.M11 ?? 1.0;
        double dpiY = src?.CompositionTarget?.TransformToDevice.M22 ?? 1.0;

        _overlayWindow.Left = b.Left / dpiX;
        _overlayWindow.Top = b.Top / dpiY;
        _overlayWindow.Width = b.Width / dpiX;
        _overlayWindow.Height = b.Height / dpiY;

        double localWinX = (clippedRectPx.Left - b.Left) / dpiX;
        double localWinY = (clippedRectPx.Top - b.Top) / dpiY;
        double localWinW = clippedRectPx.Width / dpiX;
        double localWinH = clippedRectPx.Height / dpiY;

        double anchorLocalX;
        double anchorLocalY;
        if (winScreen.DeviceName.Equals(clickedDockScreen.DeviceName, StringComparison.OrdinalIgnoreCase))
        {
            anchorLocalX = Math.Clamp((iconCenterScreenPxX - b.Left) / dpiX, 24, _overlayWindow.Width - 24);
            anchorLocalY = Math.Clamp((iconCenterScreenPxY - b.Top) / dpiY, 6, _overlayWindow.Height - 6);
        }
        else
        {
            anchorLocalX = _overlayWindow.Width / 2.0;
            anchorLocalY = _configService.Current.Position == BarPosition.Top ? 12 : _overlayWindow.Height - 12;
        }

        _canvas.Strips = strips;
        _canvas.SourceDipRect = new Rect(localWinX, localWinY, localWinW, localWinH);
        _canvas.AnchorDipX = anchorLocalX;
        _canvas.AnchorDipY = anchorLocalY;
        _canvas.IconDipWidth = Math.Clamp(_configService.Current.IconSize + 10, 24, 56);
        _canvas.Progress = isRestore ? 1.0 : 0.0;
        _canvas.OverlayFade = 1.0;

        _isRestore = isRestore;
        _restoreActionFired = false;
        _pendingRestoreAction = deferredRestoreAction;
        _sweepDurationMs = Math.Clamp(_configService.Current.AnimationDurationMs + 35, 160, 290);
        _handoffCrossFadeMs = isRestore ? 50.0 : 0.0;

        _isAnimating = true;
        _stopwatch.Restart();
        CompositionTarget.Rendering += OnRenderFrame;
        _canvas.InvalidateVisual();
    }

    private void OnRenderFrame(object? sender, EventArgs e)
    {
        if (!_isAnimating || _canvas == null)
        {
            StopAnimation();
            return;
        }

        double elapsed = _stopwatch.Elapsed.TotalMilliseconds;

        if (_isRestore)
        {
            double t = elapsed / _sweepDurationMs;
            if (t < 1.0)
            {
                _canvas.Progress = 1.0 - t;
                _canvas.OverlayFade = 1.0;
                _canvas.InvalidateVisual();
                return;
            }

            // Sweep reached full window bounds! Restore real window seamlessly behind overlay, then cross-fade out
            if (!_restoreActionFired)
            {
                _restoreActionFired = true;
                _canvas.Progress = 0.0;
                var action = _pendingRestoreAction;
                _pendingRestoreAction = null;
                action?.Invoke();
            }

            double fadeT = (elapsed - _sweepDurationMs) / Math.Max(1.0, _handoffCrossFadeMs);
            if (fadeT >= 1.0)
            {
                StopAnimation();
                return;
            }

            _canvas.Progress = 0.0;
            _canvas.OverlayFade = 1.0 - fadeT;
            _canvas.InvalidateVisual();
        }
        else
        {
            double t = elapsed / _sweepDurationMs;
            if (t >= 1.0)
            {
                StopAnimation();
                return;
            }

            _canvas.Progress = t;
            _canvas.OverlayFade = 1.0;
            _canvas.InvalidateVisual();
        }
    }

    private void StopAnimation()
    {
        if (_isAnimating)
        {
            CompositionTarget.Rendering -= OnRenderFrame;
            _isAnimating = false;
            _stopwatch.Stop();
        }

        // Safety: if interrupted mid-restore, still invoke native restore so the window always opens!
        if (_isRestore && !_restoreActionFired && _pendingRestoreAction != null)
        {
            _restoreActionFired = true;
            var action = _pendingRestoreAction;
            _pendingRestoreAction = null;
            action.Invoke();
        }

        if (_canvas != null)
        {
            _canvas.Strips = null;
            _canvas.InvalidateVisual();
        }
        // Release the full-screen 32-bit DWM layered backing surface immediately after animation finishes (~30 MB saved!)
        if (_overlayWindow != null)
        {
            try { _overlayWindow.Close(); } catch { }
            _overlayWindow = null;
            _canvas = null;
        }
    }

    private static bool TryGetVisibleMonitorClippedRect(IntPtr hWnd, out Screen winScreen, out Rectangle clipped)
    {
        winScreen = Screen.FromHandle(hWnd);
        clipped = Rectangle.Empty;

        NativeMethods.RECT r;
        if (NativeMethods.DwmGetWindowAttribute(hWnd, NativeMethods.DWMWA_EXTENDED_FRAME_BOUNDS, out r, Marshal.SizeOf<NativeMethods.RECT>()) != 0)
        {
            if (!NativeMethods.GetWindowRect(hWnd, out r)) return false;
        }

        var winRect = Rectangle.FromLTRB(r.Left, r.Top, r.Right, r.Bottom);
        clipped = Rectangle.Intersect(winRect, winScreen.Bounds);
        return clipped.Width >= 80 && clipped.Height >= 60;
    }

    private static CroppedBitmap[]? CaptureAndSlice(Rectangle screenRectPx)
    {
        try
        {
            using var raw = new Bitmap(screenRectPx.Width, screenRectPx.Height, PixelFormat.Format32bppPArgb);
            using (var g = Graphics.FromImage(raw))
            {
                g.CopyFromScreen(screenRectPx.Left, screenRectPx.Top, 0, 0, screenRectPx.Size, CopyPixelOperation.SourceCopy);
            }

            int targetW = raw.Width;
            int targetH = raw.Height;
            const int maxW = 640;
            if (targetW > maxW)
            {
                double scale = maxW / (double)targetW;
                targetW = maxW;
                targetH = Math.Max(StripCount, (int)Math.Round(raw.Height * scale));
            }

            Bitmap sourceBmp = raw;
            Bitmap? resized = null;
            if (targetW != raw.Width)
            {
                resized = new Bitmap(targetW, targetH, PixelFormat.Format32bppPArgb);
                using var gr = Graphics.FromImage(resized);
                gr.InterpolationMode = InterpolationMode.Bilinear;
                gr.DrawImage(raw, 0, 0, targetW, targetH);
                sourceBmp = resized;
            }

            try
            {
                IntPtr hBitmap = sourceBmp.GetHbitmap();
                try
                {
                    var bmpSource = Imaging.CreateBitmapSourceFromHBitmap(
                        hBitmap, IntPtr.Zero, Int32Rect.Empty, BitmapSizeOptions.FromEmptyOptions());
                    bmpSource.Freeze();

                    int bmpW = bmpSource.PixelWidth;
                    int bmpH = bmpSource.PixelHeight;
                    int count = Math.Min(StripCount, Math.Max(4, bmpH / 4));
                    var strips = new CroppedBitmap[count];

                    for (int i = 0; i < count; i++)
                    {
                        int y0 = (int)Math.Floor(i * bmpH / (double)count);
                        int y1 = (int)Math.Floor((i + 1) * bmpH / (double)count);
                        int sh = Math.Max(1, Math.Min(bmpH - y0, y1 - y0));
                        var crop = new CroppedBitmap(bmpSource, new Int32Rect(0, y0, bmpW, sh));
                        crop.Freeze();
                        strips[i] = crop;
                    }
                    return strips;
                }
                finally
                {
                    NativeMethods.DeleteObject(hBitmap);
                }
            }
            finally
            {
                resized?.Dispose();
            }
        }
        catch
        {
            return null;
        }
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        StopAnimation();
        _cachedSnapshots.Clear();
        if (_overlayWindow != null)
        {
            _overlayWindow.Close();
            _overlayWindow = null;
        }
    }
}
