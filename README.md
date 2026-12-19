# NovaBar (v2.5)

Windows 10 ve Windows 11 için **%100 Native Rust + Direct2D / DirectComposition** ile geliştirilmiş, ultra hafif (**~14 MB RAM**, **~%0.03 boşta CPU**, **~1 MB tek parça `.exe`**, sıfır .NET bağımlılığı), 120 FPS akıcı animasyonlu ve GPU hareket bulanıklığına sahip **Liquid Glass & Soft Dark Dock + Kontrol Merkezi** uygulaması.

---

## İndirme ve Kurulum (PowerShell veya .NET Gerekmez)

1. **[GitHub Releases sayfasına](https://github.com/HuzeyfeBerkez/NovaBar/releases/latest)** gidin.
2. **`NovaBar-v2.5.0-win-x64.exe`** dosyasını indirin *(sadece **~1 MB**, ek hiçbir kurulum veya .NET gerektirmez — tüm Windows 10/11 64-bit bilgisayarlarda doğrudan çalışır)*.
3. İndirdiğiniz dosyaya **sağ tıklayıp → "Yönetici olarak çalıştır"** seçeneğini seçin.
   - *Neden yönetici olarak?* Yönetici izinli çalışan oyun ve uygulamalarda pencere küçültme/odaklama, tam ekran algılama ve arka plan tepsi menülerinin eksiksiz çalışması için önerilir.
4. **Windows SmartScreen uyarısı çıkarsa:**
   - Açık kaynaklı ve imzasız bir uygulama olduğu için Windows *"Windows kişisel bilgisayarınızı korudu"* uyarısı gösterebilir.
   - **"Ek bilgi"** → **"Yine de çalıştır"** adımlarını izleyin.

---

## Öne Çıkan Özellikler

- **Liquid Glass & Soft Dark Dock:** Çoklu monitör desteği, cam yansıma veya siyah–kömür gri mat gradyan tema, sürükle-bırak simge sıralama ve GPU hareket bulanıklığı (Motion Blur).
- **İngilizce & Türkçe Dil Desteği:** İlk kurulumda İngilizce başlar; Ayarlar → Genel üzerinden tek tıkla anında Türkçe veya İngilizce arasında geçiş yapılabilir.
- **Alt Çizgi ile Otomatik Gizleme:** Dock gizlendiğinde ekranın alt ortasında ince bir çizgi kalır; fare yalnızca o çizgiye geldiğinde açılır.
- **Canlı Pencere Önizleme:** Dock'taki açık bir uygulamanın üzerine gelince DWM üzerinden gerçek zamanlı canlı pencere önizleme kartı açılır.
- **Yüzen Sağ Medya Paneli:** Albüm kapağından otomatik renk çeken arka plan ışıltısı, minimal canlı ekolayzer ve şarkı ilerleme çubuğu (WinRT SMTC).
- **Hızlı Arama (Spotlight — `Win + Alt + Space`):** Alt çizgiden doğan hızlı başlatıcı; uygulama arama, anlık hesap makinesi ve sistem komutları (Bluetooth, Wi-Fi, Koyu Tema, Kilitle, Uyku, Kapat, Yeniden Başlat). Tam ekran oyunlarda otomatik devre dışı kalır.
- **Kontrol Merkezi:** Wi-Fi & Bluetooth aç/kapat, Koyu Tema, Uyanık Tut, Ekran Alıntısı, Kilitle, Görev Yöneticisi, DDC/CI monitör parlaklığı, ses, medya ve canlı CPU/RAM göstergeleri.
- **Ses Paneli & Uygulama Ses Karıştırıcı:** Her uygulama için ayrı ses kaydırıcısı ve sessize alma, ayrıca animasyonlu Çıkış / Giriş cihazı seçimi.
- **Ağ, Takvim & Arka Plan Uygulamaları (`^`):** Ethernet/Wi-Fi detayları, Türkçe takvim + Pomodoro/kronometre ve yerel sağ tık menülü sistem tepsisi.
- **Süpürge (Genie) Pencere Animasyonu:** Pencere küçültme ve büyütmede 22 dilimli GPU hızlandırmalı süpürge efekti.
- **Tam Ekran Algılama & Otomatik Koruma (Watchdog):** Çerçevesiz ve özel tam ekran oyun/videolarda yalnızca ilgili monitördeki dock gizlenir; NovaBar kapandığında Windows görev çubuğu otomatik geri gelir.

---

## Kısayollar

- **`Win + Alt + Space`** — Hızlı Arama (Spotlight)
- **`Ctrl + Alt + B`** — NovaBar'ı gizle / göster
- **`Ctrl + Alt + N`** — NovaBar Ayarlarını aç
- **`Ctrl + Alt + Shift + T`** — NovaBar'dan çık ve Windows görev çubuğuna dön

---

## Kaynaktan Derleme

```powershell
cargo build --release
```
Derlenen tek parça bağımsız uygulama `target/release/NovaBar.exe` konumunda oluşur.
