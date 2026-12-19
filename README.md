# NovaBar (Rust v2.3)

Windows 10 ve Windows 11 için **%100 Native Rust + Direct2D / DirectComposition** ile sıfırdan yazılmış, ultra hafif (**~15 MB RAM**, **~%0.03 boşta CPU**, **<1 MB tek parça `.exe`**, sıfır .NET bağımlılığı), 120 FPS akıcı animasyonlu **Liquid Glass & Soft Dark Dock + iOS Kontrol Merkezi** uygulaması.

---

## İndirme ve Kurulum (PowerShell veya .NET Gerekmez!)

1. **[GitHub Releases sayfasına](https://github.com/HuzeyfeBerkez/NovaBar/releases/latest)** gidin.
2. **`NovaBar-v2.3.0-win-x64.exe`** dosyasını indirin *(sadece **~948 KB**, ek hiçbir kurulum veya .NET gerektirmez — tüm Windows 10/11 64-bit bilgisayarlarda doğrudan çalışır)*.
3. İndirdiğiniz `NovaBar-v2.3.0-win-x64.exe` dosyasına **sağ tıklayıp → "Yönetici olarak çalıştır"** seçeneğini seçin.
   - *Neden yönetici olarak?* Yönetici izinli çalışan oyun ve uygulamalarda pencere küçültme/odaklama, tam ekran algılama ve arka plan tepsi menülerinin eksiksiz çalışması için önerilir.
4. **Windows SmartScreen uyarısı çıkarsa:**
   - Açık kaynaklı ve imzasız yeni bir uygulama olduğu için Windows *"Windows kişisel bilgisayarınızı korudu"* uyarısı gösterebilir.
   - **"Ek bilgi"** yazısına tıklayın → **"Yine de çalıştır"** butonuna basın.

---

## Rust v2.0 Performans Kazanımları

| Metrik | Eski C# / WPF (v1.1) | Yeni Native Rust (v2.0) |
|---|---|---|
| Bağımsız EXE Boyutu | 74.4 MB | **0.84 MB (90x daha küçük)** |
| Çalışma Belleği (Working Set RAM) | ~165 MB | **~13 MB (12x daha az)** |
| Boşta CPU Kullanımı | %0.04 | **%0.00** |
| Çöp Toplayıcı (GC) Takılması | Var | **Yok (0 GC, 0 JIT)** |
| Ek Kurulum (.NET Runtime) | Gerekli / 74 MB paket | **Hiçbir şey gerekmez** |

---

## Öne Çıkan Özellikler

- **Subtle Liquid Glass Dock & Çoklu Monitör:** Yumuşak cam yansıması, çoklu monitör desteği, 3 bölgeli (Sol / Orta / Sağ) özelleştirilebilir modül düzeni ve 7 hazır tema.
- **iPhone Alt Çizgi Otomatik Gizleme:** Dock gizlendiğinde ekranın tam alt ortasında ince iPhone çizgisi kalır; fare yalnızca o çizgiye geldiğinde açılır (sol alttaki uygulama menülerini engellemez).
- **Ayrı Yüzen Sağ Medya Paneli:** Spotify, YouTube ve tarayıcı medyalarını albüm kapağıyla birlikte dock'un sağında ayrı cam panelde gösterir (WinRT SMTC).
- **Özelleştirilebilir iOS Kontrol Merkezi:** Wi-Fi & Bluetooth WinRT aç/kapat, Koyu Tema, Uyanık Tut, Ekran Alıntısı, Kilitle, Görev Yöneticisi, DDC/CI monitör parlaklığı, ses, medya ve canlı CPU/RAM göstergeleri.
- **Akordeon Ses Paneli:** Çıkış (hoparlör/kulaklık) ve giriş (mikrofon) cihazları için animasyonlu açılır-kapanır kategoriler ve tek tıkla varsayılan aygıt değiştirme (`IPolicyConfig` COM).
- **Wi-Fi & Ethernet Ağ Paneli:** Ethernet bağlantı hızı ve IP bilgisi + Wi-Fi adaptörü kontrolü.
- **Kapsamlı Saat, Takvim, Pomodoro & Kronometre:** Canlı saniyeli saat, hafta/yılın günü rozeti, aylık Türkçe takvim ve yerleşik 5/15/25 dk Pomodoro + kronometre.
- **Arka Plan Uygulamaları (`^`) & Yerel Sağ Tık Menüleri:** `Shell_TrayWnd` proxy ile Discord, Steam, NVIDIA, Wallpaper Engine vb. uygulamaların kendi orijinal sağ tık menülerini açar.
- **Süpürge (Genie) Pencere Animasyonu:** Pencere küçültme ve büyütmede 22 dilimli akıcı macOS süpürge efekti (gerçek pencere konumlarına dokunmaz).
- **Windows ile Birebir Monitör Bazlı Tam Ekran Algılama:** Çerçevesiz tam ekran (Borderless) oyunlar, DirectX/Vulkan oyunlar ve F11 tam ekran videolarda yalnızca ilgili monitördeki dock otomatik gizlenir; normal büyütülmüş pencerelerde asla yanlış gizlenmez.
- **Otomatik Görev Çubuğu Koruması (Watchdog):** NovaBar kapandığında veya Görev Yöneticisi'nden zorla sonlandırılsa bile Windows'un kendi görev çubuğu anında otomatik olarak geri gelir.
- **Sürükle-Bırak Sıralama & 120 FPS GPU Motoru:** Dock simgelerini sürükleyip bırakarak serbestçe sıralayın; GPU önbellekli simge/kapak render motoru ve yüksek çözünürlüklü animasyon zamanlayıcısıyla akıcı geçişler.
- **Gecikmesiz Anında Açılış:** Windows Görev Zamanlayıcı (`AtLogOn`) ile bilgisayar açıldığı anda gecikmesiz başlar.
- **Otomatik Windows Sabitleme Senkronizasyonu:** Windows görev çubuğuna sabitlediğiniz tüm uygulamalar (Dosya Gezgini dahil) otomatik eşitlenir.
- **Obsidian Mat Ayarlar Penceresi:** Siyah–koyu gri yumuşak mat gradyan, sol kenar çubuğu, modern pill anahtarlar ve ince modern kaydırma çubuğu.

---

## Acil Kurtarma & Kısayollar

- **`Ctrl + Alt + B`** — NovaBar'ı gizle / göster
- **`Ctrl + Alt + N`** — NovaBar Ayarlarını aç
- **`Ctrl + Alt + Shift + T`** — Acil Kurtarma: Windows'un yerel görev çubuğunu anında geri getirir

---

## Kaynaktan Derleme (Geliştiriciler İçin)

```powershell
cargo build --release
```
Derlenen tek parça bağımsız uygulama `target/release/NovaBar.exe` konumunda oluşur.
