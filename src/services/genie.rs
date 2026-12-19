use crate::config::{to_wide, BarPosition, TaskbarConfig};
use crate::gfx::d2d::GfxContext;
use crate::gfx::surface::DCompSurface;
use crate::gfx::theme::{ease_in_out_cubic, lerp, RectF};
use crate::win32;
use crate::win32::icons::IconBitmap;
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::time::Instant;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap1, ID2D1RenderTarget, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, StretchBlt, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    HALFTONE, SRCCOPY, SetStretchBltMode,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassExW, ShowWindow, SW_SHOWNOACTIVATE,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const STRIP_COUNT: usize = 22;
const MAX_CACHED_SNAPSHOTS: usize = 3;
const GENIE_CLASS: &str = "NovaBar_GenieOverlay_Rust";

struct CachedSnapshot {
    bitmap: IconBitmap,
    clipped_rect_px: RECT,
    monitor_device: String,
    captured_at: Instant,
}

struct ActiveGenie {
    hwnd: HWND,
    surface: DCompSurface,
    d2d_bmp: ID2D1Bitmap1,
    bmp_w: f32,
    bmp_h: f32,
    source_dip: RectF,
    anchor_dip_x: f32,
    anchor_dip_y: f32,
    icon_dip_w: f32,
    is_restore: bool,
    restore_fired: bool,
    target_hwnd: HWND,
    started_at: Instant,
    sweep_ms: f32,
    fade_ms: f32,
    enable_motion_blur: bool,
}

pub struct WindowGenieAnimator {
    class_registered: bool,
    cached: HashMap<isize, CachedSnapshot>,
    active: Option<ActiveGenie>,
}

unsafe extern "system" fn genie_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

impl WindowGenieAnimator {
    pub fn new() -> Self {
        Self {
            class_registered: false,
            cached: HashMap::new(),
            active: None,
        }
    }

    pub fn is_animating(&self) -> bool {
        self.active.is_some()
    }

    fn ensure_class(&mut self) {
        if self.class_registered {
            return;
        }
        unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let cls = to_wide(GENIE_CLASS);
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(genie_wnd_proc),
                hInstance: hinst.into(),
                lpszClassName: PCWSTR(cls.as_ptr()),
                ..Default::default()
            };
            RegisterClassExW(&wc);
            self.class_registered = true;
        }
    }

    /// Captures window visual, starts Genie sweep down, then minimizes natively behind overlay.
    pub fn play_minimize(
        &mut self,
        gfx: &GfxContext,
        cfg: &TaskbarConfig,
        target_hwnd: HWND,
        clicked_dock_device: &str,
        icon_center_px_x: f32,
        icon_center_px_y: f32,
    ) {
        if !cfg.enable_window_genie_animation || !win32::is_valid_window(target_hwnd) {
            win32::minimize_window(target_hwnd);
            return;
        }

        let Some((mon, clipped)) = visible_monitor_clipped_rect(target_hwnd) else {
            win32::minimize_window(target_hwnd);
            return;
        };

        let Some(bmp) = capture_region_downscaled(clipped, 640) else {
            win32::minimize_window(target_hwnd);
            return;
        };

        self.cache_snapshot(
            target_hwnd,
            CachedSnapshot {
                bitmap: bmp.clone(),
                clipped_rect_px: clipped,
                monitor_device: mon.device_name.clone(),
                captured_at: Instant::now(),
            },
        );

        self.start_overlay(
            gfx,
            cfg,
            &mon,
            clipped,
            clicked_dock_device,
            icon_center_px_x,
            icon_center_px_y,
            &bmp,
            false,
            target_hwnd,
        );
        win32::minimize_window(target_hwnd);
    }

    /// If a cached minimize snapshot exists, sweeps Genie UP first then hands off cleanly to native ShowWindow(SW_RESTORE)
    /// so Windows' native restore never clashes with Genie!
    pub fn play_restore(
        &mut self,
        gfx: &GfxContext,
        cfg: &TaskbarConfig,
        target_hwnd: HWND,
        clicked_dock_device: &str,
        icon_center_px_x: f32,
        icon_center_px_y: f32,
    ) {
        if !cfg.enable_window_genie_animation || !win32::is_valid_window(target_hwnd) {
            win32::restore_and_focus_window(target_hwnd);
            return;
        }

        if let Some(snap) = self.cached.remove(&(target_hwnd.0 as isize)) {
            if let Some(mon) = win32::enumerate_monitors()
                .into_iter()
                .find(|m| m.device_name.eq_ignore_ascii_case(&snap.monitor_device))
            {
                self.start_overlay(
                    gfx,
                    cfg,
                    &mon,
                    snap.clipped_rect_px,
                    clicked_dock_device,
                    icon_center_px_x,
                    icon_center_px_y,
                    &snap.bitmap,
                    true,
                    target_hwnd,
                );
                return;
            }
        }

        win32::restore_and_focus_window(target_hwnd);
    }

    fn cache_snapshot(&mut self, hwnd: HWND, snap: CachedSnapshot) {
        self.cached.retain(|&raw, _| win32::is_valid_window(HWND(raw as *mut c_void)));
        self.cached.insert(hwnd.0 as isize, snap);
        while self.cached.len() > MAX_CACHED_SNAPSHOTS {
            if let Some((&oldest_k, _)) = self.cached.iter().min_by_key(|(_, v)| v.captured_at) {
                self.cached.remove(&oldest_k);
            } else {
                break;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn start_overlay(
        &mut self,
        gfx: &GfxContext,
        cfg: &TaskbarConfig,
        mon: &win32::MonitorInfo,
        clipped: RECT,
        clicked_dock_device: &str,
        icon_center_px_x: f32,
        icon_center_px_y: f32,
        bmp: &IconBitmap,
        is_restore: bool,
        target_hwnd: HWND,
    ) {
        self.stop();
        self.ensure_class();

        let b = mon.bounds;
        let w_px = (b.right - b.left).max(16);
        let h_px = (b.bottom - b.top).max(16);

        let hwnd = unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let cls = to_wide(GENIE_CLASS);
            let title = to_wide("NovaBar_Genie");
            let ex = WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE
                | WS_EX_TOPMOST
                | WS_EX_TRANSPARENT
                | WS_EX_NOREDIRECTIONBITMAP
                | WS_EX_LAYERED;
            let Ok(h) = CreateWindowExW(
                ex,
                PCWSTR(cls.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_POPUP,
                b.left,
                b.top,
                w_px,
                h_px,
                HWND::default(),
                None,
                hinst,
                None,
            ) else {
                if is_restore {
                    win32::restore_and_focus_window(target_hwnd);
                }
                return;
            };
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            h
        };

        let Ok(surface) = DCompSurface::new(gfx, hwnd, w_px as u32, h_px as u32, mon.dpi_scale) else {
            unsafe { let _ = DestroyWindow(hwnd); }
            if is_restore {
                win32::restore_and_focus_window(target_hwnd);
            }
            return;
        };

        let Some(d2d_bmp) = GfxContext::create_bitmap_from_bgra(&surface.dc, bmp) else {
            drop(surface);
            unsafe { let _ = DestroyWindow(hwnd); }
            if is_restore {
                win32::restore_and_focus_window(target_hwnd);
            }
            return;
        };

        let s = mon.dpi_scale;
        let mon_dip_w = w_px as f32 / s;
        let mon_dip_h = h_px as f32 / s;
        let source_dip = RectF::new(
            (clipped.left - b.left) as f32 / s,
            (clipped.top - b.top) as f32 / s,
            (clipped.right - clipped.left) as f32 / s,
            (clipped.bottom - clipped.top) as f32 / s,
        );

        let (anchor_x, anchor_y) = if mon.device_name.eq_ignore_ascii_case(clicked_dock_device) {
            (
                ((icon_center_px_x - b.left as f32) / s).clamp(24.0, (mon_dip_w - 24.0).max(24.0)),
                ((icon_center_px_y - b.top as f32) / s).clamp(6.0, (mon_dip_h - 6.0).max(6.0)),
            )
        } else {
            (
                mon_dip_w * 0.5,
                if cfg.position == BarPosition::Top { 12.0 } else { mon_dip_h - 12.0 },
            )
        };

        let sweep_ms = (cfg.animation_duration_ms as f32 + 75.0).clamp(225.0, 365.0);
        let mut active = ActiveGenie {
            hwnd,
            surface,
            d2d_bmp,
            bmp_w: bmp.width as f32,
            bmp_h: bmp.height as f32,
            source_dip,
            anchor_dip_x: anchor_x,
            anchor_dip_y: anchor_y,
            icon_dip_w: (cfg.icon_size as f32 + 10.0).clamp(24.0, 56.0),
            is_restore,
            restore_fired: false,
            target_hwnd,
            started_at: Instant::now(),
            sweep_ms,
            fade_ms: if is_restore { 65.0 } else { 0.0 },
            enable_motion_blur: cfg.enable_motion_blur,
        };

        render_genie_frame(&mut active, gfx, if is_restore { 1.0 } else { 0.0 }, 1.0);
        self.active = Some(active);
    }

    pub fn tick(&mut self, gfx: &GfxContext) {
        let mut should_stop = false;
        if let Some(ref mut a) = self.active {
            let elapsed = a.started_at.elapsed().as_secs_f32() * 1000.0;
            if a.is_restore {
                let t = elapsed / a.sweep_ms;
                if t < 1.0 {
                    render_genie_frame(a, gfx, 1.0 - t, 1.0);
                } else {
                    if !a.restore_fired {
                        a.restore_fired = true;
                        win32::restore_and_focus_window(a.target_hwnd);
                    }
                    let fade_t = (elapsed - a.sweep_ms) / a.fade_ms.max(1.0);
                    if fade_t >= 1.0 {
                        should_stop = true;
                    } else {
                        render_genie_frame(a, gfx, 0.0, 1.0 - fade_t);
                    }
                }
            } else {
                let t = elapsed / a.sweep_ms;
                if t >= 1.0 {
                    should_stop = true;
                } else {
                    render_genie_frame(a, gfx, t, 1.0);
                }
            }
        }
        if should_stop {
            self.stop();
        }
    }

    pub fn stop(&mut self) {
        if let Some(a) = self.active.take() {
            if a.is_restore && !a.restore_fired {
                win32::restore_and_focus_window(a.target_hwnd);
            }
            let hwnd = a.hwnd;
            drop(a); // Releases DComp swapchain surface immediately (~0 MB overhead!)
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

impl Drop for WindowGenieAnimator {
    fn drop(&mut self) {
        self.stop();
    }
}

fn render_genie_frame(a: &mut ActiveGenie, gfx: &GfxContext, progress: f32, overlay_fade: f32) {
    let p = progress.clamp(0.0, 1.0);
    let ease = ease_in_out_cubic(p);

    let win_x = a.source_dip.x;
    let win_y = a.source_dip.y;
    let win_w = a.source_dip.w;
    let win_h = a.source_dip.h;
    if win_w < 4.0 || win_h < 4.0 {
        return;
    }

    let dock_below = a.anchor_dip_y >= win_y + win_h * 0.5;
    let half_icon = a.icon_dip_w * 0.5;
    let (top_y, bot_y) = if dock_below {
        (
            lerp(win_y, a.anchor_dip_y - 2.0, ease.powf(1.38)),
            lerp(win_y + win_h, a.anchor_dip_y, ease.powf(0.56)),
        )
    } else {
        (
            lerp(win_y, a.anchor_dip_y, ease.powf(0.56)),
            lerp(win_y + win_h, a.anchor_dip_y + 2.0, ease.powf(1.38)),
        )
    };

    let overall_op = ((1.0 - p.powf(2.6)) * overlay_fade).clamp(0.0, 1.0);
    let total_travel = (a.anchor_dip_y - if dock_below { win_y } else { win_y + win_h }).abs().max(1.0);

    // Velocity-driven GPU vertical Directional Motion Blur (peaks mid-sweep at p=0.5, 0 at start & handoff!)
    let blur_sd = if a.enable_motion_blur && overlay_fade > 0.95 {
        let cubic_vel = 6.0 * p * (1.0 - p); // 0..1.5
        (cubic_vel * 3.7).min(5.6)
    } else {
        0.0
    };
    a.surface.begin_draw_blurred(blur_sd, 90.0);
    if overall_op > 0.01 {
        let n = STRIP_COUNT;
        for i in 0..n {
            let u0 = i as f32 / n as f32;
            let u1 = (i + 1) as f32 / n as f32;
            let y0 = lerp(top_y, bot_y, u0);
            let y1 = lerp(top_y, bot_y, u1);
            let h = ((y1 - y0) + 0.85).max(1.2);

            let dist_norm = if dock_below {
                ((y0 - win_y) / total_travel).clamp(0.0, 1.0)
            } else {
                (((win_y + win_h) - y1) / total_travel).clamp(0.0, 1.0)
            };

            let s_curve = 0.5 - 0.5 * (std::f32::consts::PI * dist_norm.powf(1.15)).cos();
            let pinch = (s_curve * ease.powf(0.85) + ease.powf(2.2) * (1.0 - s_curve)).clamp(0.0, 1.0);

            let left = lerp(win_x, a.anchor_dip_x - half_icon, pinch);
            let right = lerp(win_x + win_w, a.anchor_dip_x + half_icon, pinch);
            let w = (right - left).max(2.0);

            let dst = RectF::new(left, y0, w, h).to_d2d();
            let src = RectF::new(0.0, u0 * a.bmp_h, a.bmp_w, (u1 - u0) * a.bmp_h).to_d2d();
            unsafe {
                ID2D1RenderTarget::DrawBitmap(
                    &a.surface.dc,
                    &a.d2d_bmp,
                    Some(&dst),
                    overall_op,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    Some(&src),
                );
            }
        }
    }
    a.surface.end_draw(gfx);
}

fn visible_monitor_clipped_rect(hwnd: HWND) -> Option<(win32::MonitorInfo, RECT)> {
    let mon = win32::monitor_from_hwnd(hwnd)?;
    let wr = win32::get_window_extended_bounds(hwnd)?;
    let b = mon.bounds;
    let clipped = RECT {
        left: wr.left.max(b.left),
        top: wr.top.max(b.top),
        right: wr.right.min(b.right),
        bottom: wr.bottom.min(b.bottom),
    };
    if clipped.right - clipped.left >= 80 && clipped.bottom - clipped.top >= 60 {
        Some((mon, clipped))
    } else {
        None
    }
}

fn capture_region_downscaled(rect: RECT, max_w: i32) -> Option<IconBitmap> {
    let src_w = rect.right - rect.left;
    let src_h = rect.bottom - rect.top;
    if src_w < 16 || src_h < 16 {
        return None;
    }
    let (dst_w, dst_h) = if src_w > max_w {
        let scale = max_w as f32 / src_w as f32;
        (max_w, ((src_h as f32 * scale).round() as i32).max(STRIP_COUNT as i32))
    } else {
        (src_w, src_h)
    };

    unsafe {
        let screen_dc = GetDC(HWND::default());
        if screen_dc.is_invalid() {
            return None;
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        let hbmp = CreateCompatibleBitmap(screen_dc, dst_w, dst_h);
        if mem_dc.is_invalid() || hbmp.is_invalid() {
            if !hbmp.is_invalid() { let _ = DeleteObject(hbmp); }
            if !mem_dc.is_invalid() { let _ = DeleteDC(mem_dc); }
            ReleaseDC(HWND::default(), screen_dc);
            return None;
        }
        let old = SelectObject(mem_dc, hbmp);
        if dst_w == src_w && dst_h == src_h {
            let _ = BitBlt(mem_dc, 0, 0, dst_w, dst_h, screen_dc, rect.left, rect.top, SRCCOPY);
        } else {
            SetStretchBltMode(mem_dc, HALFTONE);
            let _ = StretchBlt(
                mem_dc,
                0,
                0,
                dst_w,
                dst_h,
                screen_dc,
                rect.left,
                rect.top,
                src_w,
                src_h,
                SRCCOPY,
            );
        }

        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = dst_w;
        bmi.bmiHeader.biHeight = -dst_h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB.0;

        let mut pixels = vec![0u8; (dst_w * dst_h * 4) as usize];
        let _ = GetDIBits(
            mem_dc,
            hbmp,
            0,
            dst_h as u32,
            Some(pixels.as_mut_ptr() as *mut c_void),
            &mut bmi,
            DIB_RGB_COLORS,
        );

        SelectObject(mem_dc, old);
        let _ = DeleteObject(hbmp);
        let _ = DeleteDC(mem_dc);
        ReleaseDC(HWND::default(), screen_dc);

        // Set alpha = 255 (opaque screen capture)
        for px in pixels.chunks_exact_mut(4) {
            px[3] = 255;
        }

        Some(IconBitmap {
            width: dst_w as u32,
            height: dst_h as u32,
            bgra: pixels,
        })
    }
}
