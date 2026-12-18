# NovaBar — Native Liquid Glass Windows Taskbar & Control Center

**NovaBar**, Windows 10/11 için `.NET 8 / WPF` + yerel **Win32 / WinRT / CoreAudio COM** API'leri ile geliştirilmiş; düşük RAM/CPU tüketimli, tam özelleştirilebilir görev çubuğu (dock) ve iOS tarzı Kontrol Merkezi uygulamasıdır.

---

## İndirme ve Kurulum (PowerShell / Kod Gerekmez!)

Tek tıkla hazır çalıştırılabilir dosyayı [**GitHub Releases (v1.1.0)**](https://github.com/HuzeyfeBerkez/NovaBar/releases/latest) sayfasından indirebilirsiniz:

| Paket | Kimler İçin? | Dosya |
| :--- | :--- | :--- |
| **Tam Bağımsız Sürüm (Önerilen)** | Bilgisayarında .NET yüklü olmayanlar dahil **her Windows 10/11 (64-bit) PC'de** ek kurulum gerektirmeden doğrudan çalışır. | `NovaBar-v1.1.0-Standalone-win-x64.exe` |
| **Hafif (Lite) Sürüm** | Bilgisayarında [.NET 8 Desktop Runtime](https://dotnet.microsoft.com/en-us/download/dotnet/8.0) zaten kurulu olanlar için (~300 KB). | `NovaBar-v1.1.0-Lite-win-x64.exe` |

### Başlatmadan Önce Dikkat Edilmesi Gerekenler (Önemli!)

1. **Yönetici Olarak Çalıştırın (Önerilen):**
   - İndirdiğiniz `.exe` dosyasına **sağ tıklayıp → "Yönetici olarak çalıştır"** seçeneğini seçin.
   - *Neden?* Yönetici yetkisiyle çalışan oyunlar ve sistem uygulamaları (ör. Görev Yöneticisi, anti-cheat kullanan oyunlar, donanım kontrol yazılımları) üzerinde pencere takibi, klavye kısayolları ve sistem tepsisi senkronizasyonunun sorunsuz çalışması için yönetici izni önerilir.
   - Her seferinde sormaması için: Dosyaya **Sağ Tık → Özellikler → Uyumluluk → "Bu programı yönetici olarak çalıştır"** kutusunu işaretleyebilirsiniz.
2. **Windows SmartScreen ("Windows bilgisayarınızı korudu") Uyarısı:**
   - NovaBar ücretsiz ve açık kaynaklı bir proje olduğu için ücretli Microsoft EV dijital imzası içermez; bu nedenle Windows ilk çalıştırmada mavi SmartScreen uyarısı gösterebilir.
   - Açılan pencerede **"Ek bilgi" → "Yine de çalıştır"** adımlarını izleyerek güvenle açabilirsiniz. Tüm kaynak kod bu repoda herkese açıktır ve isteğe bağlı olarak kendiniz de derleyebilirsiniz.
3. **Güvenli Çıkış & Acil Kurtarma:**
   - Dock'a sağ tıklayıp **"NovaBar'dan Çık"** dediğinizde veya acil kurtarma kısayolu **`Ctrl + Alt + Shift + T`** tuşlarına bastığınızda yerel Windows görev çubuğu anında geri gelir.
4. **Kaldırma:**
   - Sistem dosyalarına müdahale etmez. NovaBar'dan çıkın ve indirdiğiniz `.exe` dosyasını silin (isteğe bağlı olarak `%APPDATA%\NovaBar` ayar klasörünü de silebilirsiniz).

---

## Öne Çıkan Özellikler
- **Güvenli Windows Görev Çubuğu Değişimi:** Yerel Windows görev çubuğunu (`Shell_TrayWnd`) monitör bazlı gizler, `TrayGuard` ile Start menüsü açıldığında geri fırlamasını engeller, `SPI_SETWORKAREA` ile net çalışma alanı ayırır; çıkışta veya çökmede Windows çubuğunu otomatik geri yükler.
- **Liquid Glass Tasarımı & Akıcı Animasyonlar:** Hafif üst kenar yansımalı Liquid Glass dock ve paneller, yumuşak açılış/kapanış animasyonları, çift monitör güvenli **Süpürge (Genie)** pencere küçültme/geri açma efekti.
- **iPhone Alt Çizgisi (`AutoHide` Home Indicator):** Dock gizliyken alt ortada ince çizgi görünür; fare yalnızca o çizgiye geldiğinde dock açılır.
- **Yüzen Sağ Medya Paneli:** Dock'un sağında ayrı duran, Spotify/YouTube/tarayıcı (SMTC) destekli canlı albüm kapaklı medya oynatıcı.
- **iOS Tarzı Özelleştirilebilir Kontrol Merkezi:** Gerçek yerel WinRT **Bluetooth & Wi-Fi** aç/kapat, Windows Koyu Mod, Şimdi Çalınıyor kartı, Uyanık Tut (Caffeine), Oto Gizle, Ekran Al (`Win+Shift+S`), Ses & DDC/CI Ekran Parlaklığı kaydırıcıları ve canlı CPU/RAM göstergeleri.
- **Kapsamlı Açılır Paneller:**
  - **Ses & Cihaz Seçici:** Akordiyon tarzı açılır-kapanır **Çıkış (Hoparlör/Kulaklık)** ve **Giriş (Mikrofon)** cihaz değiştirici (`IPolicyConfig`).
  - **Wi-Fi ve Ağ Paneli:** Ethernet hız/IP detayı ve Wi-Fi radyo kontrolü.
  - **Saat, Türkçe Takvim & Odak Zamanlayıcı:** Saniyeli dijital saat, etkileşimli aylık takvim, 5/15/25 dk Pomodoro ve kronometre.
  - **Arka Plan Uygulamaları (`^`):** Win32 `Shell_TrayWnd` `WM_COPYDATA` proxy ile uygulamaların kendi özgün sağ tık menülerini açabilme.
- **Otomatik Windows Sabitleri & Sabit Pencere Sırası:** `User Pinned\TaskBar` canlı izleme (`FileSystemWatcher` — Dosya Gezgini ve Store uygulamaları dahil) ve odak değişince zıplamayan ilk-açılış pencere sırası.
- **Otomatik Oyun Modu (Zero-Overhead Game Freeze):** Tam ekran oyunlarda tüm zamanlayıcıları dondurup işlem önceliğini düşürerek **%0 CPU / %0 GPU** etkisi sağlar.
- **Modern Koyu Mat Gradyan Ayarlar Menüsü:** Sol kenar menülü, modern ToggleSwitch ve koyu dropdown bileşenli 6 bölümlü ayar arayüzü + JSON profil yedekleme.

---

## Varsayılan Global Kısayollar
- `Ctrl + Alt + B` — NovaBar'ı gizle / göster
- `Ctrl + Alt + N` — NovaBar Ayarlarını aç
- `Ctrl + Alt + Shift + T` — **Acil Kurtarma:** Windows görev çubuğunu anında geri getir

---

## Geliştiriciler İçin Kaynak Koddan Derleme
```powershell
# Tam bağımsız tek dosya (Self-Contained)
dotnet publish NovaBar.csproj -c Release -r win-x64 --self-contained true -p:PublishSingleFile=true -p:IncludeNativeLibrariesForSelfExtract=true -p:EnableCompressionInSingleFile=true -o release_standalone
```
