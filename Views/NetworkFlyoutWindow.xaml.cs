using System.Net.NetworkInformation;
using System.Net.Sockets;
using System.Windows;
using System.Windows.Forms;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Animation;
using NovaBar.Interop;
using NovaBar.Models;
using NovaBar.Services;
using Brush = System.Windows.Media.Brush;
using Color = System.Windows.Media.Color;

namespace NovaBar.Views;

public partial class NetworkFlyoutWindow : Window
{
    private readonly ConfigService _configService;
    private readonly ControlCenterService _ccService;
    private bool _isClosingAnimated;
    private DateTime _lastClosedUtc = DateTime.MinValue;

    public bool WasJustClosed => (DateTime.UtcNow - _lastClosedUtc).TotalMilliseconds < 320;

    public NetworkFlyoutWindow(ConfigService configService, ControlCenterService ccService)
    {
        InitializeComponent();
        _configService = configService;
        _ccService = ccService;

        SourceInitialized += (_, _) =>
        {
            IntPtr hwnd = new WindowInteropHelper(this).Handle;
            long exStyle = NativeMethods.GetWindowLongPtr(hwnd, NativeMethods.GWL_EXSTYLE).ToInt64();
            exStyle |= NativeMethods.WS_EX_TOOLWINDOW;
            NativeMethods.SetWindowLongPtr(hwnd, NativeMethods.GWL_EXSTYLE, new IntPtr(exStyle));
        };
    }

    public async void ShowNearTaskbar(Screen screen, TaskbarConfig cfg, double? anchorCenterDipX)
    {
        _isClosingAnimated = false;
        ApplyTheme(cfg);
        RefreshNetworkDetails();

        var source = PresentationSource.FromVisual(this);
        double dpiX = source?.CompositionTarget?.TransformToDevice.M11 ?? 1.0;
        double dpiY = source?.CompositionTarget?.TransformToDevice.M22 ?? 1.0;

        double scrLeft = screen.Bounds.Left / dpiX;
        double scrTop = screen.Bounds.Top / dpiY;
        double scrW = screen.Bounds.Width / dpiX;
        double scrH = screen.Bounds.Height / dpiY;

        Opacity = 0;
        Show();
        UpdateLayout();

        double panelW = ActualWidth > 0 ? ActualWidth : Width;
        double panelH = ActualHeight > 0 ? ActualHeight : 280;

        double targetLeft = anchorCenterDipX.HasValue
            ? anchorCenterDipX.Value - panelW / 2.0
            : scrLeft + scrW - panelW - 14;
        Left = Math.Clamp(targetLeft, scrLeft + 8, Math.Max(scrLeft + 8, scrLeft + scrW - panelW - 8));

        double barOffset = cfg.BarHeight + cfg.VerticalMargin + 6;
        Top = cfg.Position == BarPosition.Top
            ? scrTop + barOffset
            : scrTop + scrH - barOffset - panelH;

        Opacity = 1;
        Activate();
        double slideFromY = cfg.Position == BarPosition.Top ? -14 : 14;
        ThemeHelper.AnimateSmoothPopIn(PanelBorder, PanelTranslate, PanelScale, slideFromY, Math.Max(170, cfg.AnimationDurationMs + 25));

        await _ccService.RefreshRadiosAsync();
        if (IsVisible) RefreshNetworkDetails();
    }

    public void DismissAnimated()
    {
        if (!IsVisible || _isClosingAnimated) return;
        _isClosingAnimated = true;
        _lastClosedUtc = DateTime.UtcNow;

        var cfg = _configService.Current;
        double toY = cfg.Position == BarPosition.Top ? -12 : 12;
        ThemeHelper.AnimateSmoothPopOut(PanelBorder, PanelTranslate, PanelScale, toY, cfg.AnimationDurationMs, () =>
        {
            Hide();
            _isClosingAnimated = false;
        });
    }

    public void ApplyTheme(TaskbarConfig cfg)
    {
        Brush textBrush = ThemeHelper.ParseBrush(cfg.TextColorHex, Colors.White);
        Brush mutedBrush = ThemeHelper.ParseBrush(cfg.MutedTextColorHex, Color.FromRgb(167, 180, 204));
        Brush accentBrush = ThemeHelper.ParseBrush(cfg.AccentColorHex, Color.FromRgb(88, 166, 255));
        Brush cardBg = ThemeHelper.CreateGlassCardSurface(cfg, isActive: false);
        Brush subtleBorder = ThemeHelper.FreezeBrush(Color.FromArgb(30, 255, 255, 255));
        Brush btnBg = ThemeHelper.FreezeBrush(Color.FromArgb(20, 255, 255, 255));

        PanelBorder.Background = ThemeHelper.CreateLiquidGlassSurface(cfg, opacityMultiplier: 1.15);
        PanelBorder.BorderBrush = ThemeHelper.CreateLiquidGlassRimBorder(cfg);
        SheenOverlay.Background = ThemeHelper.CreateSubtleGlassSheen(cfg);

        CardActiveConn.Background = cardBg;
        CardActiveConn.BorderBrush = subtleBorder;
        CardWifi.Background = cardBg;
        CardWifi.BorderBrush = subtleBorder;

        GlyphTitle.Foreground = accentBrush;
        LblTitle.Foreground = textBrush;
        TxtConnTitle.Foreground = textBrush;
        TxtConnDetails.Foreground = mutedBrush;
        LblWifiRadio.Foreground = textBrush;
        TxtWifiState.Foreground = mutedBrush;
        TxtWifiBanner.Foreground = mutedBrush;

        BtnOpenWifiSettings.Background = btnBg;
        BtnOpenNetSettings.Background = btnBg;
        GlyphBtnWifi.Foreground = accentBrush;
        LblBtnWifi.Foreground = textBrush;
        GlyphBtnNet.Foreground = accentBrush;
        LblBtnNet.Foreground = textBrush;
    }

    private void RefreshNetworkDetails()
    {
        var cfg = _configService.Current;
        Brush accentBrush = ThemeHelper.ParseBrush(cfg.AccentColorHex, Color.FromRgb(88, 166, 255));
        Brush offlineBrush = ThemeHelper.FreezeBrush(Color.FromRgb(185, 70, 78));
        Brush offToggleBg = ThemeHelper.FreezeBrush(Color.FromArgb(36, 255, 255, 255));

        bool isOnline = NetworkInterface.GetIsNetworkAvailable();
        NetworkInterface? activeNic = null;
        try
        {
            activeNic = NetworkInterface.GetAllNetworkInterfaces()
                .FirstOrDefault(n =>
                    n.OperationalStatus == OperationalStatus.Up &&
                    n.NetworkInterfaceType != NetworkInterfaceType.Loopback &&
                    n.NetworkInterfaceType != NetworkInterfaceType.Tunnel &&
                    n.GetIPProperties().UnicastAddresses.Any(a => a.Address.AddressFamily == AddressFamily.InterNetwork));
        }
        catch { }

        bool isEthernet = activeNic != null && activeNic.NetworkInterfaceType != NetworkInterfaceType.Wireless80211;
        bool isWifiConnected = activeNic != null && activeNic.NetworkInterfaceType == NetworkInterfaceType.Wireless80211;

        BadgeOnline.Background = isOnline ? accentBrush : offlineBrush;
        TxtOnlineBadge.Text = isOnline ? "Bağlı" : "Çevrimdışı";
        IconBgConn.Background = isOnline ? accentBrush : offlineBrush;

        if (!isOnline || activeNic == null)
        {
            GlyphConn.Text = "\uEB55";
            TxtConnTitle.Text = "İnternet Bağlantısı Yok";
            TxtConnDetails.Text = "Aktif ağ bağdaştırıcısı bulunamadı";
        }
        else
        {
            string ip = activeNic.GetIPProperties().UnicastAddresses
                .FirstOrDefault(a => a.Address.AddressFamily == AddressFamily.InterNetwork)?.Address.ToString() ?? "";
            string speed = activeNic.Speed >= 1_000_000_000
                ? $"{activeNic.Speed / 1_000_000_000.0:0.#} Gbps"
                : activeNic.Speed > 0 ? $"{activeNic.Speed / 1_000_000.0:0} Mbps" : "";

            GlyphConn.Text = isWifiConnected ? "\uE701" : "\uE839";
            TxtConnTitle.Text = isWifiConnected ? $"Wi-Fi: {activeNic.Name}" : $"Ethernet ile Bağlı ({activeNic.Name})";
            TxtConnDetails.Text = string.Join(" • ", new[] { speed, string.IsNullOrEmpty(ip) ? "" : $"IP: {ip}" }.Where(s => !string.IsNullOrEmpty(s)));
        }

        // Wi-Fi Radio Section (always shown even if PC has no Wi-Fi card!)
        if (_ccService.HasWifi)
        {
            BtnWifiToggle.Visibility = Visibility.Visible;
            BtnWifiToggle.Background = _ccService.IsWifiOn ? accentBrush : offToggleBg;
            WifiKnobTransform.BeginAnimation(TranslateTransform.XProperty,
                new DoubleAnimation(_ccService.IsWifiOn ? 20 : 0, TimeSpan.FromMilliseconds(160))
                {
                    EasingFunction = new QuarticEase { EasingMode = EasingMode.EaseOut }
                });
            TxtWifiState.Text = _ccService.IsWifiOn ? "Wi-Fi açık" : "Wi-Fi kapalı";
            TxtWifiBanner.Text = isEthernet
                ? "Şu anda kablolu Ethernet bağlantısı aktif. Wi-Fi ağlarını yönetmek için alttaki Wi-Fi Ayarları'nı kullanabilirsiniz."
                : (_ccService.IsWifiOn ? "Kablosuz ağlara bağlanmak için alttaki Wi-Fi Ayarları'na tıklayın." : "Kablosuz ağları taramak için Wi-Fi'yi açın.");
        }
        else
        {
            BtnWifiToggle.Visibility = Visibility.Collapsed;
            TxtWifiState.Text = "Bu cihazda Wi-Fi aygıtı algılanmadı";
            TxtWifiBanner.Text = isEthernet
                ? "Bilgisayarınız şu anda doğrudan Ethernet kablosu üzerinden internete bağlı."
                : "Kablosuz (Wi-Fi) adaptör takılı değil; ağ ayarlarını aşağıdan açabilirsiniz.";
        }
    }

    private async void BtnWifiToggle_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        await _ccService.ToggleWifiAsync();
        RefreshNetworkDetails();
    }

    private void OpenWifiSettings_Click(object sender, MouseButtonEventArgs e)
    {
        DismissAnimated();
        ControlCenterService.OpenWindowsSetting("ms-settings:network-wifi");
    }

    private void OpenNetSettings_Click(object sender, MouseButtonEventArgs e)
    {
        DismissAnimated();
        ControlCenterService.OpenWindowsSetting("ms-settings:network");
    }

    private void Window_Deactivated(object? sender, EventArgs e) => DismissAnimated();

    private void Window_KeyDown(object sender, System.Windows.Input.KeyEventArgs e)
    {
        if (e.Key == Key.Escape) DismissAnimated();
    }
}
