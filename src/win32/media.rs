use crate::win32::icons::IconBitmap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Storage::Streams::{Buffer, InputStreamOptions};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::UI::Shell::SHCreateMemStream;

#[derive(Debug, Clone)]
pub struct MediaState {
    pub has_media: bool,
    pub is_playing: bool,
    pub title: String,
    pub artist: String,
    pub source_app: String,
    pub album_art: Option<Arc<IconBitmap>>,
    pub dominant_rgb: Option<(f32, f32, f32)>,
    pub position_secs: f32,
    pub duration_secs: f32,
    pub timeline_sampled_at: Instant,
    pub art_key: String,
}

impl MediaState {
    /// Returns live interpolated playback progress in 0.0..=1.0 when duration is known.
    pub fn live_progress(&self) -> Option<f32> {
        if !self.has_media || self.duration_secs <= 1.0 {
            return None;
        }
        let elapsed = if self.is_playing {
            self.timeline_sampled_at.elapsed().as_secs_f32().clamp(0.0, 600.0)
        } else {
            0.0
        };
        Some(((self.position_secs + elapsed) / self.duration_secs).clamp(0.0, 1.0))
    }
}

impl Default for MediaState {
    fn default() -> Self {
        Self {
            has_media: false,
            is_playing: false,
            title: "Medya çalmıyor".to_string(),
            artist: "Spotify, YouTube veya tarayıcı".to_string(),
            source_app: String::new(),
            album_art: None,
            dominant_rgb: None,
            position_secs: 0.0,
            duration_secs: 0.0,
            timeline_sampled_at: Instant::now(),
            art_key: String::new(),
        }
    }
}

pub struct MediaController {
    state: Arc<Mutex<MediaState>>,
}

impl MediaController {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(MediaState::default())),
        }
    }

    pub fn snapshot(&self) -> MediaState {
        self.state.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn refresh_async(&self) {
        let state = Arc::clone(&self.state);
        std::thread::spawn(move || {
            let (prev_art_key, prev_art, prev_dom) = state
                .lock()
                .map(|g| (g.art_key.clone(), g.album_art.clone(), g.dominant_rgb))
                .unwrap_or_default();
            let next = query_media_blocking(&prev_art_key, prev_art, prev_dom);
            if let Ok(mut g) = state.lock() {
                *g = next;
            }
        });
    }

    pub fn play_pause(&self) {
        let state = Arc::clone(&self.state);
        std::thread::spawn(move || {
            if let Ok(mgr) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                .and_then(|op| op.get())
            {
                if let Ok(session) = mgr.GetCurrentSession() {
                    let _ = session.TryTogglePlayPauseAsync().and_then(|op| op.get());
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(120));
            let (prev_art_key, prev_art, prev_dom) = state
                .lock()
                .map(|g| (g.art_key.clone(), g.album_art.clone(), g.dominant_rgb))
                .unwrap_or_default();
            let next = query_media_blocking(&prev_art_key, prev_art, prev_dom);
            if let Ok(mut g) = state.lock() {
                *g = next;
            }
        });
    }

    pub fn next(&self) {
        let state = Arc::clone(&self.state);
        std::thread::spawn(move || {
            if let Ok(mgr) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                .and_then(|op| op.get())
            {
                if let Ok(session) = mgr.GetCurrentSession() {
                    let _ = session.TrySkipNextAsync().and_then(|op| op.get());
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(220));
            let next = query_media_blocking("", None, None);
            if let Ok(mut g) = state.lock() {
                *g = next;
            }
        });
    }

    pub fn previous(&self) {
        let state = Arc::clone(&self.state);
        std::thread::spawn(move || {
            if let Ok(mgr) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                .and_then(|op| op.get())
            {
                if let Ok(session) = mgr.GetCurrentSession() {
                    let _ = session.TrySkipPreviousAsync().and_then(|op| op.get());
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(220));
            let next = query_media_blocking("", None, None);
            if let Ok(mut g) = state.lock() {
                *g = next;
            }
        });
    }
}

fn query_media_blocking(
    prev_art_key: &str,
    prev_art: Option<Arc<IconBitmap>>,
    prev_dom: Option<(f32, f32, f32)>,
) -> MediaState {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let Ok(mgr_op) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync() else {
        return MediaState::default();
    };
    let Ok(mgr) = mgr_op.get() else {
        return MediaState::default();
    };
    let Ok(session) = mgr.GetCurrentSession() else {
        return MediaState::default();
    };

    let is_playing = session
        .GetPlaybackInfo()
        .and_then(|p| p.PlaybackStatus())
        .map(|s| s == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
        .unwrap_or(false);

    let aumid = session
        .SourceAppUserModelId()
        .map(|h| h.to_string())
        .unwrap_or_default();
    let source_app = clean_source_name(&aumid);

    let props = session.TryGetMediaPropertiesAsync().and_then(|op| op.get()).ok();
    let title = props
        .as_ref()
        .and_then(|p| p.Title().ok())
        .map(|h| h.to_string().trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Bilinmeyen Parça".to_string());

    let raw_artist = props
        .as_ref()
        .and_then(|p| p.Artist().ok())
        .map(|h| h.to_string().trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            props
                .as_ref()
                .and_then(|p| p.AlbumTitle().ok())
                .map(|h| h.to_string().trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| source_app.clone());

    let art_key = format!("{}|{}|{}", title, raw_artist, source_app);
    let (album_art, dominant_rgb) = if art_key == prev_art_key && prev_art.is_some() {
        (prev_art, prev_dom)
    } else {
        let art = props
            .as_ref()
            .and_then(|p| p.Thumbnail().ok())
            .and_then(|thumb| decode_thumbnail(thumb))
            .map(Arc::new);
        let dom = art.as_deref().and_then(extract_vibrant_color);
        (art, dom)
    };

    // Query live playback timeline (Position & Duration) for smooth progress bar
    let (position_secs, duration_secs) = session
        .GetTimelineProperties()
        .ok()
        .map(|tl| {
            let start = tl.StartTime().map(|t| t.Duration).unwrap_or(0) as f64 / 10_000_000.0;
            let end = tl.EndTime().map(|t| t.Duration).unwrap_or(0) as f64 / 10_000_000.0;
            let pos = tl.Position().map(|t| t.Duration).unwrap_or(0) as f64 / 10_000_000.0;
            let dur = (end - start).max(0.0) as f32;
            let rel_pos = (pos - start).max(0.0) as f32;
            (rel_pos, dur)
        })
        .unwrap_or((0.0, 0.0));

    MediaState {
        has_media: true,
        is_playing,
        title,
        artist: raw_artist,
        source_app,
        album_art,
        dominant_rgb,
        position_secs,
        duration_secs,
        timeline_sampled_at: Instant::now(),
        art_key,
    }
}

/// Extracts a pleasant, saturation-weighted dominant RGB accent color (0..1) from an album cover.
fn extract_vibrant_color(bmp: &IconBitmap) -> Option<(f32, f32, f32)> {
    let px_count = (bmp.width * bmp.height) as usize;
    if px_count == 0 || bmp.bgra.len() < px_count * 4 {
        return None;
    }
    let step = (px_count / 256).max(1);
    let mut r_sum = 0.0f32;
    let mut g_sum = 0.0f32;
    let mut b_sum = 0.0f32;
    let mut w_sum = 0.0f32;

    for idx in (0..px_count).step_by(step) {
        let base = idx * 4;
        let a = bmp.bgra[base + 3] as f32 / 255.0;
        if a < 0.25 {
            continue;
        }
        let b = (bmp.bgra[base] as f32 / 255.0 / a).clamp(0.0, 1.0);
        let g = (bmp.bgra[base + 1] as f32 / 255.0 / a).clamp(0.0, 1.0);
        let r = (bmp.bgra[base + 2] as f32 / 255.0 / a).clamp(0.0, 1.0);

        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let sat = if max_c > 0.01 { (max_c - min_c) / max_c } else { 0.0 };
        let lum = 0.299 * r + 0.587 * g + 0.114 * b;
        // Favor colorful mid-bright tones; avoid pure black/white pixels
        if lum < 0.08 || lum > 0.94 {
            continue;
        }
        let weight = 0.15 + sat * sat * 2.4;
        r_sum += r * weight;
        g_sum += g * weight;
        b_sum += b * weight;
        w_sum += weight;
    }
    if w_sum < 0.01 {
        return None;
    }
    let mut r = (r_sum / w_sum).clamp(0.0, 1.0);
    let mut g = (g_sum / w_sum).clamp(0.0, 1.0);
    let mut b = (b_sum / w_sum).clamp(0.0, 1.0);
    // Gently lift luminance so dark album art still produces a clean ambient glow on dark glass
    let lum = 0.299 * r + 0.587 * g + 0.114 * b;
    if lum < 0.36 {
        let boost = (0.36 - lum) * 0.75;
        r = (r + boost).min(1.0);
        g = (g + boost).min(1.0);
        b = (b + boost).min(1.0);
    }
    Some((r, g, b))
}

fn decode_thumbnail(thumb: windows::Storage::Streams::IRandomAccessStreamReference) -> Option<IconBitmap> {
    let ras = thumb.OpenReadAsync().ok()?.get().ok()?;
    let size = ras.Size().ok()? as usize;
    if size == 0 || size > 8 * 1024 * 1024 {
        return None;
    }
    let buf = Buffer::Create(size as u32).ok()?;
    let read_buf = ras
        .ReadAsync(&buf, size as u32, InputStreamOptions::None)
        .ok()?
        .get()
        .ok()?;
    let len = read_buf.Length().ok()? as usize;
    if len == 0 {
        return None;
    }

    // Read raw image bytes from IBuffer via DataReader
    let reader = windows::Storage::Streams::DataReader::FromBuffer(&read_buf).ok()?;
    let mut bytes = vec![0u8; len];
    reader.ReadBytes(&mut bytes).ok()?;

    decode_image_bytes_wic(&bytes, 128)
}

fn decode_image_bytes_wic(bytes: &[u8], max_dim: u32) -> Option<IconBitmap> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = SHCreateMemStream(Some(bytes))?;
        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;

        let mut src_w = 0u32;
        let mut src_h = 0u32;
        frame.GetSize(&mut src_w, &mut src_h).ok()?;
        if src_w == 0 || src_h == 0 {
            return None;
        }

        let (dst_w, dst_h) = if src_w > max_dim || src_h > max_dim {
            let scale = (max_dim as f32) / (src_w.max(src_h) as f32);
            ((src_w as f32 * scale).round().max(1.0) as u32, (src_h as f32 * scale).round().max(1.0) as u32)
        } else {
            (src_w, src_h)
        };

        let scaler = factory.CreateBitmapScaler().ok()?;
        scaler
            .Initialize(
                &frame,
                dst_w,
                dst_h,
                windows::Win32::Graphics::Imaging::WICBitmapInterpolationModeFant,
            )
            .ok()?;

        let converter = factory.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                &scaler,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;

        let stride = dst_w * 4;
        let mut pixels = vec![0u8; (stride * dst_h) as usize];
        converter.CopyPixels(std::ptr::null(), stride, &mut pixels).ok()?;

        Some(IconBitmap {
            width: dst_w,
            height: dst_h,
            bgra: pixels,
        })
    }
}

fn clean_source_name(aumid: &str) -> String {
    if aumid.trim().is_empty() {
        return "Medya".to_string();
    }
    let lower = aumid.to_lowercase();
    if lower.contains("spotify") { return "Spotify".into(); }
    if lower.contains("chrome") { return "Chrome".into(); }
    if lower.contains("msedge") || lower.contains("edge") { return "Edge".into(); }
    if lower.contains("firefox") { return "Firefox".into(); }
    if lower.contains("brave") { return "Brave".into(); }
    if lower.contains("opera") { return "Opera".into(); }
    if lower.contains("vlc") { return "VLC".into(); }
    let clean = aumid.split('!').next().unwrap_or(aumid);
    clean.strip_suffix(".exe").or_else(|| clean.strip_suffix(".EXE")).unwrap_or(clean).to_string()
}
