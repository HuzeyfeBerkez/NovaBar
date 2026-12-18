# NovaBar — Native Liquid Glass Windows Taskbar & Control Center

**NovaBar**, Windows 10/11 için `.NET 8 / WPF` + yerel **Win32 / WinRT / CoreAudio COM** API'leri ile geliştirilmiş; düşük RAM/CPU tüketimli, tam özelleştirilebilir görev çubuğu (dock) ve iOS tarzı Kontrol Merkezi uygulamasıdır.

## Öne Çıkan Özellikler
- **Güvenli Windows Görev Çubuğu Değişimi:** Yerel Windows görev çubuğunu (`Shell_TrayWnd`) monitör bazlı gizler, `TrayGuard` ile Start menüsü açıldığında geri fırlamasını engeller, `SPI_SETWORKAREA` ile net çalışma alanı ayırır; çıkışta, çökmede veya `Ctrl+Alt+Shift+T` kısayolunda Windows çubuğunu otomatik geri yükler.
- **Liquid Glass Tasarımı & Akıcı Animasyonlar:** Hafif üst kenar yansımalı Liquid Glass dock ve paneller, yumuşak açılış/kapanış animasyonları, çift monitör güvenli **Süpürge (Genie)** pencere küçültme/geri açma efekti.
- **iPhone Alt Çizgisi (`AutoHide` Home Indicator):** Dock gizliyken alt ortada ince çizgi görünür; fare yalnızca o çizgiye geldiğinde dock açılır.
- **Yüzen Sağ Medya Paneli:** Dock'un sağında ayrı duran, Spotify/YouTube/tarayıcı (SMTC) destekli canlı albüm kapaklı medya oynatıcı.
- **iOS Tarzı Özelleştirilebilir Kontrol Merkezi:** Gerçek yerel WinRT **Bluetooth & Wi-Fi** aç/kapat, Windows Koyu Mod, Şimdi Çalınıyor kartı, Uyanık Tut (Caffeine), Oto Gizle, Ekran Al (`Win+Shift+S`), Ses & DDC/CI Ekran Parlaklığı kaydırıcıları ve canlı CPU/RAM göstergeleri.
- **Kapsamlı Açılır Paneller:**
  - **Ses & Cihaz Seçici:** Akordiyon tarzı açılır-kapanır **Çıkış (Hoparlör/Kulaklık)** ve **Giriş (Mikrofon)** cihaz değiştirici (`IPolicyConfig`).
  - **Wi-Fi ve Ağ Paneli:** Ethernet hız/IP detayı ve Wi-Fi radyo kontrolü.
  - **Saat, Türkçe Takvim & Odak Zamanlayıcı:** Saniyeli dijital saat, etkileşimli aylık takvim, 5/15/25 dk Pomodoro ve kronometre.
  - **Arka Plan Uygulamaları (`^`):** Win32 `Shell_TrayWnd` `WM_COPYDATA` proxy ile uygulamaların kendi özgün sağ tık menülerini açabilme.
- **Otomatik Windows Sabitleri & Sabit Pencere Sırası:** `User Pinned\TaskBar` canlı izleme (`FileSystemWatcher`) ve odak değişince zıplamayan ilk-açılış pencere sırası.
- **Otomatik Oyun Modu (Zero-Overhead Game Freeze):** Tam ekran oyunlarda tüm zamanlayıcıları dondurup işlem önceliğini düşürerek **%0 CPU / %0 GPU** etkisi sağlar.
- **Modern Koyu Mat Gradyan Ayarlar Menüsü:** Sol kenar menülü, canlı önizlemeli 6 bölümlü ayar arayüzü ve JSON profil yedekleme.

## Varsayılan Global Kısayollar
- `Ctrl + Alt + B` — NovaBar'ı gizle / göster
- `Ctrl + Alt + N` — NovaBar Ayarlarını aç
- `Ctrl + Alt + Shift + T` — **Acil Kurtarma:** Windows görev çubuğunu anında geri getir

## Derleme ve Yayınlama
```powershell
# Tek dosya (Single-File) taşınabilir derleme
dotnet publish NovaBar.csproj -c Release -r win-x64 --self-contained false -p:PublishSingleFile=true -o publish
.\publish\NovaBar.exe
```
