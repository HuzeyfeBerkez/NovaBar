use crate::gfx::d2d::GfxContext;
use crate::gfx::theme::RectF;
use crate::win32::icons::IconBitmap;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

static DEVICE_LOST_FLAG: AtomicBool = AtomicBool::new(false);

pub fn mark_device_lost() {
    DEVICE_LOST_FLAG.store(true, Ordering::Relaxed);
}

pub fn take_device_lost() -> bool {
    DEVICE_LOST_FLAG.swap(false, Ordering::Relaxed)
}

fn is_device_lost_hr(err: &windows::core::Error) -> bool {
    let code = err.code().0 as u32;
    // D2DERR_RECREATE_TARGET, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET,
    // DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DRIVER_INTERNAL_ERROR, DCOMPOSITION surface/device lost
    matches!(
        code,
        0x8899_000C | 0x887A_0005 | 0x887A_0007 | 0x887A_0006 | 0x887A_0020 | 0x8898_0406
    )
}
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BORDER_MODE_SOFT, D2D1_COLOR_F,
    D2D1_COMPOSITE_MODE_SOURCE_OVER, D2D1_PIXEL_FORMAT, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1DirectionalBlur, ID2D1Bitmap1, ID2D1DeviceContext, ID2D1Effect, ID2D1RenderTarget,
    ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_DIRECTIONALBLUR_OPTIMIZATION_SPEED, D2D1_DIRECTIONALBLUR_PROP_ANGLE,
    D2D1_DIRECTIONALBLUR_PROP_BORDER_MODE, D2D1_DIRECTIONALBLUR_PROP_OPTIMIZATION,
    D2D1_DIRECTIONALBLUR_PROP_STANDARD_DEVIATION, D2D1_INTERPOLATION_MODE_LINEAR,
    D2D1_PROPERTY_TYPE_ENUM, D2D1_PROPERTY_TYPE_FLOAT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectComposition::{IDCompositionTarget, IDCompositionVisual};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGISurface, IDXGISwapChain1, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};

pub struct DCompSurface {
    pub hwnd: HWND,
    pub swapchain: IDXGISwapChain1,
    pub dc: ID2D1DeviceContext,
    pub target_bitmap: Option<ID2D1Bitmap1>,
    pub dcomp_target: IDCompositionTarget,
    pub dcomp_visual: IDCompositionVisual,
    pub width_px: u32,
    pub height_px: u32,
    pub dpi_scale: f32,
    /// Single reusable GPU solid brush (eliminates ~150 COM allocations per frame!)
    pub solid_brush: ID2D1SolidColorBrush,
    /// Per-surface GPU bitmap cache keyed by Arc::as_ptr(IconBitmap) (0 texture uploads during animations!)
    bitmap_cache: RefCell<HashMap<usize, ID2D1Bitmap1>>,
    /// Lazily allocated offscreen GPU bitmap & DirectionalBlur effect for hardware motion blur (auto-freed when idle!)
    blur_scratch: RefCell<Option<ID2D1Bitmap1>>,
    blur_effect: RefCell<Option<ID2D1Effect>>,
    active_blur: Cell<Option<(f32, f32)>>,
    last_blur_used: Cell<Option<Instant>>,
}

impl DCompSurface {
    pub fn new(
        gfx: &GfxContext,
        hwnd: HWND,
        width_px: u32,
        height_px: u32,
        dpi_scale: f32,
    ) -> windows::core::Result<Self> {
        let w = width_px.max(2);
        let h = height_px.max(2);
        unsafe {
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: w,
                Height: h,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: 0,
            };

            let swapchain = gfx
                .dxgi_factory
                .CreateSwapChainForComposition(&gfx.dxgi_device, &desc, None)?;
            let dc = gfx
                .d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

            let solid_brush = ID2D1RenderTarget::CreateSolidColorBrush(
                &dc,
                &D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },
                None,
            )?;

            let dcomp_target = gfx.dcomp.CreateTargetForHwnd(hwnd, true)?;
            let dcomp_visual = gfx.dcomp.CreateVisual()?;
            dcomp_visual.SetContent(&swapchain)?;
            dcomp_target.SetRoot(&dcomp_visual)?;
            gfx.dcomp.Commit()?;

            let mut surf = Self {
                hwnd,
                swapchain,
                dc,
                target_bitmap: None,
                dcomp_target,
                dcomp_visual,
                width_px: w,
                height_px: h,
                dpi_scale: dpi_scale.max(1.0),
                solid_brush,
                bitmap_cache: RefCell::new(HashMap::new()),
                blur_scratch: RefCell::new(None),
                blur_effect: RefCell::new(None),
                active_blur: Cell::new(None),
                last_blur_used: Cell::new(None),
            };
            surf.bind_backbuffer()?;
            Ok(surf)
        }
    }

    fn bind_backbuffer(&mut self) -> windows::core::Result<()> {
        unsafe {
            self.dc.SetTarget(None);
            self.target_bitmap = None;
            let dxgi_surface: IDXGISurface = self.swapchain.GetBuffer(0)?;
            let dpi = 96.0 * self.dpi_scale;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi,
                dpiY: dpi,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: std::mem::ManuallyDrop::new(None),
            };
            let bmp = self.dc.CreateBitmapFromDxgiSurface(&dxgi_surface, Some(&props))?;
            self.dc.SetTarget(&bmp);
            self.dc.SetDpi(dpi, dpi);
            self.target_bitmap = Some(bmp);
            Ok(())
        }
    }

    pub fn ensure_size(&mut self, width_px: u32, height_px: u32, dpi_scale: f32) {
        let w = width_px.max(2);
        let h = height_px.max(2);
        let scale = dpi_scale.max(1.0);
        if w == self.width_px && h == self.height_px && (scale - self.dpi_scale).abs() < 0.01 {
            return;
        }
        self.width_px = w;
        self.height_px = h;
        self.dpi_scale = scale;
        // Release old offscreen blur scratch so it matches the new surface dimensions on demand
        *self.blur_scratch.borrow_mut() = None;
        self.active_blur.set(None);
        unsafe {
            self.dc.SetTarget(None);
            self.target_bitmap = None;
            if let Err(e) = self.swapchain.ResizeBuffers(
                2,
                w,
                h,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                windows::Win32::Graphics::Dxgi::DXGI_SWAP_CHAIN_FLAG(0),
            ) {
                if is_device_lost_hr(&e) {
                    mark_device_lost();
                }
                return;
            }
            if let Err(e) = self.bind_backbuffer() {
                if is_device_lost_hr(&e) {
                    mark_device_lost();
                }
            }
        }
    }

    pub fn get_or_upload_bitmap(&self, bmp: &Arc<IconBitmap>) -> Option<ID2D1Bitmap1> {
        let key = Arc::as_ptr(bmp) as usize;
        if let Some(cached) = self.bitmap_cache.borrow().get(&key) {
            return Some(cached.clone());
        }
        let created = GfxContext::create_bitmap_from_bgra(&self.dc, bmp)?;
        let mut cache = self.bitmap_cache.borrow_mut();
        if cache.len() > 96 {
            cache.clear();
        }
        cache.insert(key, created.clone());
        Some(created)
    }

    fn ensure_blur_resources(&self) -> bool {
        unsafe {
            if self.blur_effect.borrow().is_none() {
                match self.dc.CreateEffect(&CLSID_D2D1DirectionalBlur) {
                    Ok(eff) => {
                        let opt = D2D1_DIRECTIONALBLUR_OPTIMIZATION_SPEED.0;
                        let bm = D2D1_BORDER_MODE_SOFT.0;
                        let _ = eff.SetValue(
                            D2D1_DIRECTIONALBLUR_PROP_OPTIMIZATION.0 as u32,
                            D2D1_PROPERTY_TYPE_ENUM,
                            &opt.to_ne_bytes(),
                        );
                        let _ = eff.SetValue(
                            D2D1_DIRECTIONALBLUR_PROP_BORDER_MODE.0 as u32,
                            D2D1_PROPERTY_TYPE_ENUM,
                            &bm.to_ne_bytes(),
                        );
                        *self.blur_effect.borrow_mut() = Some(eff);
                    }
                    Err(_) => return false,
                }
            }
            if self.blur_scratch.borrow().is_none() {
                let dpi = 96.0 * self.dpi_scale;
                let props = D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: dpi,
                    dpiY: dpi,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
                    colorContext: std::mem::ManuallyDrop::new(None),
                };
                match self.dc.CreateBitmap(
                    D2D_SIZE_U { width: self.width_px.max(2), height: self.height_px.max(2) },
                    None,
                    0,
                    &props,
                ) {
                    Ok(bmp) => {
                        *self.blur_scratch.borrow_mut() = Some(bmp);
                    }
                    Err(_) => return false,
                }
            }
            self.last_blur_used.set(Some(Instant::now()));
            true
        }
    }

    fn maybe_release_idle_blur(&self) {
        if let Some(last) = self.last_blur_used.get() {
            if last.elapsed().as_secs_f32() > 2.0 {
                *self.blur_scratch.borrow_mut() = None;
                self.last_blur_used.set(None);
            }
        }
    }

    fn draw_blur_scratch_to_current_target(&self, std_dev: f32, angle_deg: f32) {
        let scratch = self.blur_scratch.borrow().clone();
        let effect = self.blur_effect.borrow().clone();
        if let (Some(bmp), Some(eff)) = (scratch, effect) {
            unsafe {
                eff.SetInput(0, &bmp, true);
                let sd = std_dev.clamp(0.0, 7.0);
                let ang = angle_deg;
                let _ = eff.SetValue(
                    D2D1_DIRECTIONALBLUR_PROP_STANDARD_DEVIATION.0 as u32,
                    D2D1_PROPERTY_TYPE_FLOAT,
                    &sd.to_ne_bytes(),
                );
                let _ = eff.SetValue(
                    D2D1_DIRECTIONALBLUR_PROP_ANGLE.0 as u32,
                    D2D1_PROPERTY_TYPE_FLOAT,
                    &ang.to_ne_bytes(),
                );
                if let Ok(out_img) = eff.GetOutput() {
                    self.dc.DrawImage(
                        &out_img,
                        None,
                        None,
                        D2D1_INTERPOLATION_MODE_LINEAR,
                        D2D1_COMPOSITE_MODE_SOURCE_OVER,
                    );
                }
            }
        }
    }

    pub fn begin_draw(&self) {
        self.begin_draw_blurred(0.0, 90.0);
    }

    /// Starts a Direct2D frame with optional GPU hardware Directional Motion Blur (`CLSID_D2D1DirectionalBlur`).
    /// When `std_dev <= 0.14`, renders directly to the swapchain backbuffer with ZERO overhead!
    pub fn begin_draw_blurred(&self, std_dev: f32, angle_deg: f32) {
        let sd = std_dev.clamp(0.0, 7.0);
        if sd > 0.14 && self.ensure_blur_resources() {
            let scratch = self.blur_scratch.borrow().clone();
            if let Some(bmp) = scratch {
                self.active_blur.set(Some((sd, angle_deg)));
                unsafe {
                    self.dc.SetTarget(&bmp);
                    self.dc.BeginDraw();
                    self.dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
                }
                return;
            }
        }

        self.active_blur.set(None);
        self.maybe_release_idle_blur();
        unsafe {
            if let Some(ref target) = self.target_bitmap {
                self.dc.SetTarget(target);
            }
            self.dc.BeginDraw();
            self.dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
        }
    }

    /// Begins Pass 1 into the offscreen blur scratch buffer so a specific viewport (e.g. Settings content area)
    /// can be GPU-motion-blurred while keeping the surrounding chrome (sidebar, header, traffic lights) 100% razor-sharp!
    pub fn begin_subregion_blur(&self) -> bool {
        if !self.ensure_blur_resources() {
            return false;
        }
        let scratch = self.blur_scratch.borrow().clone();
        if let Some(bmp) = scratch {
            self.active_blur.set(None);
            unsafe {
                self.dc.SetTarget(&bmp);
                self.dc.BeginDraw();
                self.dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
            }
            true
        } else {
            false
        }
    }

    /// Ends Pass 1 on the offscreen scratch buffer and begins Pass 2 directly on the swapchain backbuffer.
    pub fn finish_subregion_to_backbuffer(&self) {
        unsafe {
            let _ = self.dc.EndDraw(None, None);
            if let Some(ref target) = self.target_bitmap {
                self.dc.SetTarget(target);
            }
            self.dc.BeginDraw();
            self.dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
        }
    }

    /// Composites the Pass 1 offscreen scratch buffer through GPU DirectionalBlur clipped strictly to `clip_rect`.
    pub fn composite_subregion_blur(&self, clip_rect: RectF, std_dev: f32, angle_deg: f32) {
        unsafe {
            self.dc
                .PushAxisAlignedClip(&clip_rect.to_d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            self.draw_blur_scratch_to_current_target(std_dev, angle_deg);
            self.dc.PopAxisAlignedClip();
        }
    }

    pub fn end_draw(&self, gfx: &GfxContext) {
        unsafe {
            let mut end_res = Ok(());
            if let Some((sd, ang)) = self.active_blur.take() {
                let _ = self.dc.EndDraw(None, None);
                if let Some(ref target) = self.target_bitmap {
                    self.dc.SetTarget(target);
                    self.dc.BeginDraw();
                    self.dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
                    self.draw_blur_scratch_to_current_target(sd, ang);
                    end_res = self.dc.EndDraw(None, None);
                }
            } else {
                end_res = self.dc.EndDraw(None, None);
            }
            if let Err(ref e) = end_res {
                if is_device_lost_hr(e) {
                    mark_device_lost();
                    return;
                }
            }
            let pres_hr = self
                .swapchain
                .Present(0, windows::Win32::Graphics::Dxgi::DXGI_PRESENT(0));
            if pres_hr.is_err() {
                let e = windows::core::Error::from(pres_hr);
                if is_device_lost_hr(&e) {
                    mark_device_lost();
                    return;
                }
            }
            if let Err(e) = gfx.dcomp.Commit() {
                if is_device_lost_hr(&e) || gfx.is_device_lost() {
                    mark_device_lost();
                }
            }
        }
    }

    pub fn dip_width(&self) -> f32 {
        self.width_px as f32 / self.dpi_scale
    }

    pub fn dip_height(&self) -> f32 {
        self.height_px as f32 / self.dpi_scale
    }
}
