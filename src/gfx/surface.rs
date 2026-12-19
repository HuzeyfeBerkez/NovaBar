use crate::gfx::d2d::GfxContext;
use crate::win32::icons::IconBitmap;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap1, ID2D1DeviceContext, ID2D1RenderTarget, ID2D1SolidColorBrush,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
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
        unsafe {
            self.dc.SetTarget(None);
            self.target_bitmap = None;
            let _ = self.swapchain.ResizeBuffers(
                2,
                w,
                h,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                windows::Win32::Graphics::Dxgi::DXGI_SWAP_CHAIN_FLAG(0),
            );
            let _ = self.bind_backbuffer();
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

    pub fn begin_draw(&self) {
        unsafe {
            self.dc.BeginDraw();
            self.dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
        }
    }

    pub fn end_draw(&self, gfx: &GfxContext) {
        unsafe {
            let _ = self.dc.EndDraw(None, None);
            let _ = self.swapchain.Present(0, windows::Win32::Graphics::Dxgi::DXGI_PRESENT(0));
            let _ = gfx.dcomp.Commit();
        }
    }

    pub fn dip_width(&self) -> f32 {
        self.width_px as f32 / self.dpi_scale
    }

    pub fn dip_height(&self) -> f32 {
        self.height_px as f32 / self.dpi_scale
    }
}
