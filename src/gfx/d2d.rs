use crate::config::to_wide;
use crate::win32::icons::IconBitmap;
use std::cell::RefCell;
use std::collections::HashMap;
use windows::core::{Interface, PCWSTR};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1,
    D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, D2D1_FACTORY_TYPE_SINGLE_THREADED,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0,
    D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectComposition::{DCompositionCreateDevice, IDCompositionDevice};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_FAR, DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, IDXGIDevice, IDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VAlign {
    Top,
    Center,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Weight {
    Normal,
    SemiBold,
    Bold,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct TextFormatKey {
    family: String,
    size_tenths: u32,
    weight: Weight,
    halign: HAlign,
    valign: VAlign,
    wrap: bool,
}

pub struct GfxContext {
    pub d3d_device: ID3D11Device,
    pub dxgi_device: IDXGIDevice,
    pub dxgi_factory: IDXGIFactory2,
    pub d2d_factory: ID2D1Factory1,
    pub d2d_device: ID2D1Device,
    pub dwrite: IDWriteFactory,
    pub dcomp: IDCompositionDevice,
    text_formats: RefCell<HashMap<TextFormatKey, IDWriteTextFormat>>,
    glyph_font_name: String,
}

impl GfxContext {
    pub fn new() -> windows::core::Result<Self> {
        unsafe {
            let feature_levels = [
                D3D_FEATURE_LEVEL_11_0,
                D3D_FEATURE_LEVEL_10_1,
                D3D_FEATURE_LEVEL_10_0,
            ];
            let mut d3d_device: Option<ID3D11Device> = None;
            let res = D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&feature_levels),
                D3D11_SDK_VERSION,
                Some(&mut d3d_device),
                None,
                None,
            );
            if res.is_err() {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_WARP,
                    None,
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&feature_levels),
                    D3D11_SDK_VERSION,
                    Some(&mut d3d_device),
                    None,
                    None,
                )?;
            }
            let d3d_device = d3d_device.expect("D3D11 device");
            let dxgi_device: IDXGIDevice = d3d_device.cast()?;
            let dxgi_factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let d2d_factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d_device = d2d_factory.CreateDevice(&dxgi_device)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)?;

            // Check whether Segoe Fluent Icons exists on Windows 11, fallback to Segoe MDL2 Assets
            let glyph_font = if has_font_family(&dwrite, "Segoe Fluent Icons") {
                "Segoe Fluent Icons".to_string()
            } else {
                "Segoe MDL2 Assets".to_string()
            };

            Ok(Self {
                d3d_device,
                dxgi_device,
                dxgi_factory,
                d2d_factory,
                d2d_device,
                dwrite,
                dcomp,
                text_formats: RefCell::new(HashMap::new()),
                glyph_font_name: glyph_font,
            })
        }
    }

    pub fn glyph_font(&self) -> &str {
        &self.glyph_font_name
    }

    /// Returns true if the GPU driver was reset/updated (e.g. NVIDIA/AMD driver install,
    /// Win+Ctrl+Shift+B, TDR) or DWM invalidated the DirectComposition device.
    pub fn is_device_lost(&self) -> bool {
        unsafe {
            if self.d3d_device.GetDeviceRemovedReason().is_err() {
                return true;
            }
            match self.dcomp.CheckDeviceState() {
                Ok(valid) => !valid.as_bool(),
                Err(_) => true,
            }
        }
    }

    pub fn text_format(
        &self,
        family: &str,
        size: f32,
        weight: Weight,
        halign: HAlign,
        valign: VAlign,
        wrap: bool,
    ) -> Option<IDWriteTextFormat> {
        let key = TextFormatKey {
            family: family.to_string(),
            size_tenths: (size.max(6.0) * 10.0).round() as u32,
            weight,
            halign,
            valign,
            wrap,
        };
        if let Some(cached) = self.text_formats.borrow().get(&key) {
            return Some(cached.clone());
        }
        unsafe {
            let fam_w = to_wide(family);
            let loc_w = to_wide("tr-TR");
            let dw_weight = match weight {
                Weight::Normal => DWRITE_FONT_WEIGHT_NORMAL,
                Weight::SemiBold => DWRITE_FONT_WEIGHT_SEMI_BOLD,
                Weight::Bold => DWRITE_FONT_WEIGHT_BOLD,
            };
            let fmt = self
                .dwrite
                .CreateTextFormat(
                    PCWSTR(fam_w.as_ptr()),
                    None,
                    dw_weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size.max(6.0),
                    PCWSTR(loc_w.as_ptr()),
                )
                .ok()?;

            let _ = fmt.SetTextAlignment(match halign {
                HAlign::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                HAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                HAlign::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            let _ = fmt.SetParagraphAlignment(match valign {
                VAlign::Top => DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
                VAlign::Center => DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                VAlign::Bottom => DWRITE_PARAGRAPH_ALIGNMENT_FAR,
            });
            let _ = fmt.SetWordWrapping(if wrap {
                DWRITE_WORD_WRAPPING_WRAP
            } else {
                DWRITE_WORD_WRAPPING_NO_WRAP
            });

            if !wrap {
                if let Ok(ellipsis) = self.dwrite.CreateEllipsisTrimmingSign(&fmt) {
                    let trimming = DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        delimiter: 0,
                        delimiterCount: 0,
                    };
                    let _ = fmt.SetTrimming(&trimming, &ellipsis);
                }
            }

            let mut map = self.text_formats.borrow_mut();
            if map.len() > 96 {
                map.clear();
            }
            map.insert(key, fmt.clone());
            Some(fmt)
        }
    }

    pub fn measure_text_width(&self, family: &str, size: f32, weight: Weight, text: &str) -> f32 {
        let Some(fmt) = self.text_format(family, size, weight, HAlign::Left, VAlign::Center, false) else {
            return text.len() as f32 * size * 0.55;
        };
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let Ok(layout) = self.dwrite.CreateTextLayout(&wide, &fmt, 2000.0, 200.0) else {
                return text.len() as f32 * size * 0.55;
            };
            let mut metrics = Default::default();
            if layout.GetMetrics(&mut metrics).is_ok() {
                metrics.widthIncludingTrailingWhitespace
            } else {
                text.len() as f32 * size * 0.55
            }
        }
    }

    pub fn create_bitmap_from_bgra(
        dc: &ID2D1DeviceContext,
        bmp: &IconBitmap,
    ) -> Option<ID2D1Bitmap1> {
        if bmp.width == 0 || bmp.height == 0 || bmp.bgra.len() < (bmp.width * bmp.height * 4) as usize {
            return None;
        }
        unsafe {
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                colorContext: std::mem::ManuallyDrop::new(None),
            };
            dc.CreateBitmap(
                windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U {
                    width: bmp.width,
                    height: bmp.height,
                },
                Some(bmp.bgra.as_ptr() as *const std::ffi::c_void),
                bmp.width * 4,
                &props,
            )
            .ok()
        }
    }
}

unsafe fn has_font_family(dwrite: &IDWriteFactory, name: &str) -> bool {
    let mut coll = None;
    if dwrite.GetSystemFontCollection(&mut coll, false).is_err() {
        return false;
    }
    let Some(coll) = coll else { return false };
    let w = to_wide(name);
    let mut idx = 0u32;
    let mut exists = windows::Win32::Foundation::BOOL(0);
    coll.FindFamilyName(PCWSTR(w.as_ptr()), &mut idx, &mut exists).is_ok() && exists.as_bool()
}
