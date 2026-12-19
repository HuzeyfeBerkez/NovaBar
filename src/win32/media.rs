use crate::win32::icons::IconBitmap;
use std::sync::{Arc, Mutex};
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
    pub art_key: String,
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
            let prev_art_key = state.lock().map(|g| g.art_key.clone()).unwrap_or_default();
            let prev_art = state.lock().ok().and_then(|g| g.album_art.clone());
            let next = query_media_blocking(&prev_art_key, prev_art);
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
            let prev_art_key = state.lock().map(|g| g.art_key.clone()).unwrap_or_default();
            let prev_art = state.lock().ok().and_then(|g| g.album_art.clone());
            let next = query_media_blocking(&prev_art_key, prev_art);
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
            let next = query_media_blocking("", None);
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
            let next = query_media_blocking("", None);
            if let Ok(mut g) = state.lock() {
                *g = next;
            }
        });
    }
}

fn query_media_blocking(prev_art_key: &str, prev_art: Option<Arc<IconBitmap>>) -> MediaState {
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
    let album_art = if art_key == prev_art_key && prev_art.is_some() {
        prev_art
    } else {
        props
            .as_ref()
            .and_then(|p| p.Thumbnail().ok())
            .and_then(|thumb| decode_thumbnail(thumb))
            .map(Arc::new)
    };

    MediaState {
        has_media: true,
        is_playing,
        title,
        artist: raw_artist,
        source_app,
        album_art,
        art_key,
    }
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
