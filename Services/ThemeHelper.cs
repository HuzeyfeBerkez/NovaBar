using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Animation;
using NovaBar.Models;
using Brush = System.Windows.Media.Brush;
using Color = System.Windows.Media.Color;
using ColorConverter = System.Windows.Media.ColorConverter;
using Point = System.Windows.Point;

namespace NovaBar.Services;

/// <summary>
/// Shared subtle Liquid Glass palette, specular rim highlights, sheen gradients, and smooth spring-like easing
/// applied consistently across TaskbarWindow, ControlCenterWindow, SettingsWindow, and popups.
/// </summary>
public static class ThemeHelper
{
    public static Color ParseColor(string hex, Color fallback)
    {
        try
        {
            var obj = ColorConverter.ConvertFromString(hex);
            return obj is Color c ? c : fallback;
        }
        catch { return fallback; }
    }

    public static SolidColorBrush FreezeBrush(Color c)
    {
        var b = new SolidColorBrush(c);
        b.Freeze();
        return b;
    }

    public static SolidColorBrush ParseBrush(string hex, Color fallback)
        => FreezeBrush(ParseColor(hex, fallback));

    /// <summary>
    /// Creates a subtle translucent Liquid Glass surface fill (clean & airy, never heavy or muddy).
    /// </summary>
    public static Brush CreateLiquidGlassSurface(TaskbarConfig cfg, double opacityMultiplier = 1.0)
    {
        Color baseCol = ParseColor(cfg.BackgroundColorHex, Color.FromRgb(19, 24, 36));
        double opacity = Math.Clamp(cfg.BackgroundOpacity * opacityMultiplier, 0.12, 0.98);
        byte alpha = (byte)Math.Round(opacity * 255.0);

        if (!cfg.EnableLiquidGlass)
        {
            return FreezeBrush(Color.FromArgb(alpha, baseCol.R, baseCol.G, baseCol.B));
        }

        double sheen = Math.Clamp(cfg.GlassSheenIntensity, 0.0, 1.0);
        // Very subtle optical refraction top-to-bottom tint
        Color topTint = BlendTowards(baseCol, Colors.White, 0.08 * sheen);
        Color midTint = baseCol;
        Color bottomTint = BlendTowards(baseCol, Colors.Black, 0.10 * sheen);

        var grad = new LinearGradientBrush
        {
            StartPoint = new Point(0, 0),
            EndPoint = new Point(0, 1)
        };
        grad.GradientStops.Add(new GradientStop(Color.FromArgb(alpha, topTint.R, topTint.G, topTint.B), 0.0));
        grad.GradientStops.Add(new GradientStop(Color.FromArgb(alpha, midTint.R, midTint.G, midTint.B), 0.48));
        grad.GradientStops.Add(new GradientStop(Color.FromArgb((byte)Math.Min(255, alpha + 10), bottomTint.R, bottomTint.G, bottomTint.B), 1.0));
        grad.Freeze();
        return grad;
    }

    /// <summary>
    /// Creates the signature subtle Liquid Glass specular rim border (bright top edge, delicate sides, soft bottom catchlight).
    /// </summary>
    public static Brush CreateLiquidGlassRimBorder(TaskbarConfig cfg)
    {
        if (!cfg.EnableLiquidGlass)
        {
            return ParseBrush(cfg.BorderColorHex, Color.FromArgb(58, 255, 255, 255));
        }

        Color borderCol = ParseColor(cfg.BorderColorHex, Color.FromArgb(72, 255, 255, 255));
        double sheen = Math.Clamp(cfg.GlassSheenIntensity, 0.0, 1.0);

        byte topA = (byte)Math.Clamp((int)Math.Round(borderCol.A * (0.95 + 0.75 * sheen)), 28, 155);
        byte midA = (byte)Math.Clamp((int)Math.Round(borderCol.A * 0.42), 14, 70);
        byte botA = (byte)Math.Clamp((int)Math.Round(borderCol.A * 0.65), 18, 95);

        var grad = new LinearGradientBrush
        {
            StartPoint = new Point(0, 0),
            EndPoint = new Point(0, 1)
        };
        grad.GradientStops.Add(new GradientStop(Color.FromArgb(topA, borderCol.R, borderCol.G, borderCol.B), 0.0));
        grad.GradientStops.Add(new GradientStop(Color.FromArgb(midA, borderCol.R, borderCol.G, borderCol.B), 0.45));
        grad.GradientStops.Add(new GradientStop(Color.FromArgb(botA, borderCol.R, borderCol.G, borderCol.B), 1.0));
        grad.Freeze();
        return grad;
    }

    /// <summary>
    /// Creates a very delicate top-edge glass sheen overlay (never heavy or distracting).
    /// </summary>
    public static Brush CreateSubtleGlassSheen(TaskbarConfig cfg)
    {
        if (!cfg.EnableLiquidGlass || cfg.GlassSheenIntensity <= 0.01)
        {
            return FreezeBrush(Colors.Transparent);
        }

        double sheen = Math.Clamp(cfg.GlassSheenIntensity, 0.0, 1.0);
        byte topA = (byte)Math.Clamp((int)Math.Round(34 * sheen), 4, 42);
        byte midA = (byte)Math.Clamp((int)Math.Round(8 * sheen), 1, 14);

        var grad = new LinearGradientBrush
        {
            StartPoint = new Point(0, 0),
            EndPoint = new Point(0, 1)
        };
        grad.GradientStops.Add(new GradientStop(Color.FromArgb(topA, 255, 255, 255), 0.0));
        grad.GradientStops.Add(new GradientStop(Color.FromArgb(midA, 255, 255, 255), 0.36));
        grad.GradientStops.Add(new GradientStop(Color.FromArgb(0, 255, 255, 255), 0.72));
        grad.Freeze();
        return grad;
    }

    public static Brush CreateGlassCardSurface(TaskbarConfig cfg, bool isActive = false)
    {
        if (isActive)
        {
            Color accent = ParseColor(cfg.AccentColorHex, Color.FromRgb(88, 166, 255));
            var grad = new LinearGradientBrush { StartPoint = new Point(0, 0), EndPoint = new Point(1, 1) };
            grad.GradientStops.Add(new GradientStop(Color.FromArgb(205, accent.R, accent.G, accent.B), 0.0));
            Color deeper = BlendTowards(accent, Colors.Black, 0.18);
            grad.GradientStops.Add(new GradientStop(Color.FromArgb(185, deeper.R, deeper.G, deeper.B), 1.0));
            grad.Freeze();
            return grad;
        }

        Color bg = ParseColor(cfg.BackgroundColorHex, Color.FromRgb(19, 24, 36));
        bool isLight = (bg.R * 0.299 + bg.G * 0.587 + bg.B * 0.114) > 145;
        Color cardBase = isLight ? Colors.White : Colors.White;
        byte alpha = isLight ? (byte)115 : (byte)22;
        return FreezeBrush(Color.FromArgb(alpha, cardBase.R, cardBase.G, cardBase.B));
    }

    public static void AnimateSmoothPopIn(FrameworkElement element, TranslateTransform translate, ScaleTransform scale, double fromY, double durationMs = 220)
    {
        var dur = TimeSpan.FromMilliseconds(Math.Clamp(durationMs, 100, 420));
        var ease = new QuarticEase { EasingMode = EasingMode.EaseOut };

        element.Opacity = 0;
        translate.Y = fromY;
        scale.ScaleX = 0.95;
        scale.ScaleY = 0.95;

        element.BeginAnimation(UIElement.OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(dur.TotalMilliseconds * 0.75)) { EasingFunction = ease });
        translate.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(fromY, 0, dur) { EasingFunction = ease });
        scale.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(0.95, 1.0, dur) { EasingFunction = ease });
        scale.BeginAnimation(ScaleTransform.ScaleYProperty, new DoubleAnimation(0.95, 1.0, dur) { EasingFunction = ease });
    }

    public static void AnimateSmoothPopOut(FrameworkElement element, TranslateTransform translate, ScaleTransform scale, double toY, double durationMs, Action onCompleted)
    {
        var dur = TimeSpan.FromMilliseconds(Math.Clamp(durationMs * 0.75, 80, 220));
        var ease = new CubicEase { EasingMode = EasingMode.EaseIn };

        var op = new DoubleAnimation(element.Opacity, 0, dur) { EasingFunction = ease };
        op.Completed += (_, _) => onCompleted();
        element.BeginAnimation(UIElement.OpacityProperty, op);
        translate.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(translate.Y, toY, dur) { EasingFunction = ease });
        scale.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(scale.ScaleX, 0.96, dur) { EasingFunction = ease });
        scale.BeginAnimation(ScaleTransform.ScaleYProperty, new DoubleAnimation(scale.ScaleY, 0.96, dur) { EasingFunction = ease });
    }

    private static Color BlendTowards(Color a, Color b, double t)
    {
        t = Math.Clamp(t, 0, 1);
        return Color.FromRgb(
            (byte)Math.Round(a.R + (b.R - a.R) * t),
            (byte)Math.Round(a.G + (b.G - a.G) * t),
            (byte)Math.Round(a.B + (b.B - a.B) * t));
    }
}
