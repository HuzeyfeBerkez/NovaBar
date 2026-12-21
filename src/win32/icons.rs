use crate::config::to_wide;
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::{Arc, Mutex, OnceLock};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, SelectObject, BITMAP,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON,
    SHGFI_LARGEICON, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY, SIIGBF_RESIZETOFIT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, DrawIconEx, GetClassLongPtrW, GetIconInfo, SendMessageTimeoutW, DI_NORMAL,
    GCLP_HICON, HICON, ICONINFO, ICON_BIG, ICON_SMALL2, SMTO_ABORTIFHUNG, WM_GETICON,
};

/// Premultiplied BGRA32 icon bitmap in CPU RAM, ready for instant upload to any Direct2D render target.
#[derive(Debug, Clone)]
pub struct IconBitmap {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

static EXE_ICON_CACHE: OnceLock<Mutex<HashMap<String, Arc<IconBitmap>>>> = OnceLock::new();
static HWND_ICON_CACHE: OnceLock<Mutex<HashMap<isize, Arc<IconBitmap>>>> = OnceLock::new();

fn exe_cache() -> &'static Mutex<HashMap<String, Arc<IconBitmap>>> {
    EXE_ICON_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn hwnd_cache() -> &'static Mutex<HashMap<isize, Arc<IconBitmap>>> {
    HWND_ICON_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn prune_hwnd_icon_cache(hwnd: HWND) {
    if let Ok(mut map) = hwnd_cache().lock() {
        map.remove(&(hwnd.0 as isize));
    }
}

pub fn get_icon_for_file(path: &str) -> Option<Arc<IconBitmap>> {
    if path.trim().is_empty() {
        return None;
    }
    let key = path.to_lowercase();
    if let Ok(map) = exe_cache().lock() {
        if let Some(cached) = map.get(&key) {
            return Some(Arc::clone(cached));
        }
    }
    let bmp = extract_file_icon(path).map(Arc::new)?;
    if let Ok(mut map) = exe_cache().lock() {
        if map.len() > 128 {
            map.clear();
        }
        map.insert(key, Arc::clone(&bmp));
    }
    Some(bmp)
}

pub fn get_icon_for_window(hwnd: HWND, exe_path: &str) -> Option<Arc<IconBitmap>> {
    if !exe_path.trim().is_empty() {
        let key = exe_path.to_lowercase();
        if let Ok(map) = exe_cache().lock() {
            if let Some(cached) = map.get(&key) {
                return Some(Arc::clone(cached));
            }
        }
    }
    let hkey = hwnd.0 as isize;
    if let Ok(map) = hwnd_cache().lock() {
        if let Some(cached) = map.get(&hkey) {
            return Some(Arc::clone(cached));
        }
    }

    let mut hicon = HICON::default();
    unsafe {
        let mut res: usize = 0;
        if SendMessageTimeoutW(
            hwnd,
            WM_GETICON,
            WPARAM(ICON_BIG as usize),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            50,
            Some(&mut res),
        )
        .0 != 0
            && res != 0
        {
            hicon = HICON(res as *mut c_void);
        }
        if hicon.is_invalid() {
            res = 0;
            if SendMessageTimeoutW(
                hwnd,
                WM_GETICON,
                WPARAM(ICON_SMALL2 as usize),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                50,
                Some(&mut res),
            )
            .0 != 0
                && res != 0
            {
                hicon = HICON(res as *mut c_void);
            }
        }
        if hicon.is_invalid() {
            let cls = GetClassLongPtrW(hwnd, GCLP_HICON);
            if cls != 0 {
                hicon = HICON(cls as *mut c_void);
            }
        }
    }

    let mut img = if !hicon.is_invalid() {
        hicon_to_bitmap(hicon).map(Arc::new)
    } else {
        None
    };

    if img.is_none() && !exe_path.trim().is_empty() {
        img = extract_file_icon(exe_path).map(Arc::new);
    }

    if let Some(ref bmp) = img {
        if let Ok(mut map) = hwnd_cache().lock() {
            if map.len() > 128 {
                map.clear();
            }
            map.insert(hkey, Arc::clone(bmp));
        }
        if !exe_path.trim().is_empty() {
            if let Ok(mut map) = exe_cache().lock() {
                map.insert(exe_path.to_lowercase(), Arc::clone(bmp));
            }
        }
    }

    img
}

pub fn extract_file_icon(path: &str) -> Option<IconBitmap> {
    if path.trim().is_empty() {
        return None;
    }
    // Packaged Store / UWP apps (`shell:AppsFolder\<AUMID>`) use IShellItemImageFactory
    if path.to_ascii_lowercase().starts_with("shell:") {
        return extract_shell_item_icon(path);
    }
    unsafe {
        let wide = to_wide(path);
        let mut shfi = SHFILEINFOW::default();
        let res = SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            Default::default(),
            Some(&mut shfi),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if res != 0 && !shfi.hIcon.is_invalid() {
            let bmp = hicon_to_bitmap(shfi.hIcon);
            let _ = DestroyIcon(shfi.hIcon);
            if bmp.is_some() {
                return bmp;
            }
        }
    }
    extract_shell_item_icon(path)
}

fn extract_shell_item_icon(parsing_name: &str) -> Option<IconBitmap> {
    unsafe {
        let wide = to_wide(parsing_name);
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()?;
        let sz = SIZE { cx: 64, cy: 64 };
        let hbmp = factory
            .GetImage(sz, SIIGBF_BIGGERSIZEOK | SIIGBF_RESIZETOFIT)
            .or_else(|_| factory.GetImage(sz, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK))
            .ok()?;
        let out = hbitmap_to_bitmap(hbmp);
        let _ = DeleteObject(hbmp);
        out
    }
}

fn hbitmap_to_bitmap(hbmp: HBITMAP) -> Option<IconBitmap> {
    if hbmp.is_invalid() {
        return None;
    }
    unsafe {
        let mut bm = BITMAP::default();
        if GetObjectW(hbmp, size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut c_void)) == 0
        {
            return None;
        }
        let width = bm.bmWidth.clamp(16, 128);
        let height = bm.bmHeight.abs().clamp(16, 128);

        let hdc = CreateCompatibleDC(None);
        if hdc.is_invalid() {
            return None;
        }
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let byte_len = (width * height * 4) as usize;
        let mut pixels = vec![0u8; byte_len];
        let rows = GetDIBits(
            hdc,
            hbmp,
            0,
            height as u32,
            Some(pixels.as_mut_ptr() as *mut c_void),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(hdc);
        if rows == 0 {
            return None;
        }

        let mut any_alpha = false;
        for chunk in pixels.chunks_exact(4) {
            if chunk[3] != 0 {
                any_alpha = true;
                break;
            }
        }
        if !any_alpha {
            for chunk in pixels.chunks_exact_mut(4) {
                if chunk[0] != 0 || chunk[1] != 0 || chunk[2] != 0 {
                    chunk[3] = 255;
                }
            }
        } else {
            for chunk in pixels.chunks_exact_mut(4) {
                let a = chunk[3] as u16;
                if a < 255 {
                    chunk[0] = ((chunk[0] as u16 * a) / 255) as u8;
                    chunk[1] = ((chunk[1] as u16 * a) / 255) as u8;
                    chunk[2] = ((chunk[2] as u16 * a) / 255) as u8;
                }
            }
        }

        Some(IconBitmap {
            width: width as u32,
            height: height as u32,
            bgra: pixels,
        })
    }
}

pub fn hicon_to_bitmap(hicon: HICON) -> Option<IconBitmap> {
    if hicon.is_invalid() {
        return None;
    }
    unsafe {
        let mut info = ICONINFO::default();
        if GetIconInfo(hicon, &mut info).is_err() {
            return None;
        }
        let mut width = 32i32;
        let mut height = 32i32;
        if !info.hbmColor.is_invalid() {
            let mut bm = BITMAP::default();
            if GetObjectW(info.hbmColor, size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut c_void)) > 0 {
                if bm.bmWidth > 0 && bm.bmHeight > 0 {
                    width = bm.bmWidth.clamp(16, 64);
                    height = bm.bmHeight.clamp(16, 64);
                }
            }
        }
        if !info.hbmColor.is_invalid() {
            let _ = DeleteObject(info.hbmColor);
        }
        if !info.hbmMask.is_invalid() {
            let _ = DeleteObject(info.hbmMask);
        }

        // Render icon into a clean 32-bit top-down DIB via DrawIconEx so alpha & mask icons both work cleanly
        let hdc = CreateCompatibleDC(None);
        if hdc.is_invalid() {
            return None;
        }
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = width;
        bmi.bmiHeader.biHeight = -height; // top-down
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB.0;

        let mut bits_ptr: *mut c_void = std::ptr::null_mut();
        let Ok(hbmp) = windows::Win32::Graphics::Gdi::CreateDIBSection(
            hdc,
            &bmi,
            DIB_RGB_COLORS,
            &mut bits_ptr,
            None,
            0,
        ) else {
            let _ = DeleteDC(hdc);
            return None;
        };

        let old = SelectObject(hdc, hbmp);
        let byte_len = (width * height * 4) as usize;
        std::ptr::write_bytes(bits_ptr as *mut u8, 0, byte_len);

        let _ = DrawIconEx(hdc, 0, 0, hicon, width, height, 0, None, DI_NORMAL);

        let mut pixels = vec![0u8; byte_len];
        let _ = GetDIBits(
            hdc,
            hbmp,
            0,
            height as u32,
            Some(pixels.as_mut_ptr() as *mut c_void),
            &mut bmi,
            DIB_RGB_COLORS,
        );

        SelectObject(hdc, old);
        let _ = DeleteObject(hbmp);
        let _ = DeleteDC(hdc);

        // Check if icon has any non-zero alpha; if all alphas are 0 (legacy mask icon), set opaque for non-black pixels
        let mut any_alpha = false;
        for chunk in pixels.chunks_exact(4) {
            if chunk[3] != 0 {
                any_alpha = true;
                break;
            }
        }
        if !any_alpha {
            for chunk in pixels.chunks_exact_mut(4) {
                if chunk[0] != 0 || chunk[1] != 0 || chunk[2] != 0 {
                    chunk[3] = 255;
                }
            }
        } else {
            // Premultiply RGB by alpha for Direct2D D2D1_ALPHA_MODE_PREMULTIPLIED
            for chunk in pixels.chunks_exact_mut(4) {
                let a = chunk[3] as u16;
                if a < 255 {
                    chunk[0] = ((chunk[0] as u16 * a) / 255) as u8;
                    chunk[1] = ((chunk[1] as u16 * a) / 255) as u8;
                    chunk[2] = ((chunk[2] as u16 * a) / 255) as u8;
                }
            }
        }

        Some(IconBitmap {
            width: width as u32,
            height: height as u32,
            bgra: pixels,
        })
    }
}
