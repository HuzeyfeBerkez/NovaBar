use crate::config::{to_wide, BarPosition, TaskbarConfig};
use crate::gfx::theme::ease_out_quart;
use crate::win32;
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::time::Instant;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmQueryThumbnailSourceSize, DwmRegisterThumbnail,
    DwmUnregisterThumbnail, DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY,
    DWM_TNP_RECTDESTINATION, DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
};
use windows::Win32::Graphics::Gdi::{GetStockObject, BLACK_BRUSH, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassExW, ShowWindow,
    SW_SHOWNOACTIVATE, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

const SLIDE_OVERLAY_CLASS: &str = "NovaBar_SlideFadeThumb_Rust";
const MAX_SAVED_RECTS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TransitionKind {
    Minimize,
    Restore,
    SwitchFocus,
}

struct SavedRect {
    rect: RECT,
    monitor_device: String,
    saved_at: Instant,
}

/// Ultra-lightweight, zero-copy, zero-motion-blur DWM Live Thumbnail Slide + Fade transition.
///
/// Uses Windows DWM's own live window texture (`DwmRegisterThumbnail`):
/// - 0% CPU pixel copies (no BitBlt, no PrintWindow, no swapchain, no bitmap RAM!)
/// - Works even for occluded background windows (switching App A -> App B!)
/// - Exact 1:1 pixel alignment with `DWMWA_EXTENDED_FRAME_BOUNDS` (zero end-of-animation jump!)
/// - Never alters target app window styles or interferes with games / Chromium / Electron / OBS!
struct ActiveSlideFade {
    overlay_hwnd: HWND,
    thumb_id: isize,
    target_hwnd: HWND,
    kind: TransitionKind,
    /// Destination rect inside `overlay_hwnd` client coords when settled (`dy = 0`).
    base_dest: RECT,
    slide_px: f32,
    started_at: Instant,
    duration_ms: f32,
    handoff_hold_ms: f32,
    handoff_fired: bool,
    dwm_transitions_suppressed: bool,
}

pub struct WindowGenieAnimator {
    class_registered: bool,
    last_known_rects: HashMap<isize, SavedRect>,
    active: Option<ActiveSlideFade>,
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

impl WindowGenieAnimator {
    pub fn new() -> Self {
        Self {
            class_registered: false,
            last_known_rects: HashMap::new(),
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
            let cls = to_wide(SLIDE_OVERLAY_CLASS);
            // Under DwmExtendFrameIntoClientArea(-1), pure BLACK_BRUSH (RGB 0,0,0) renders 100% transparent glass!
            let black_brush = HBRUSH(GetStockObject(BLACK_BRUSH).0);
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(overlay_wnd_proc),
                hInstance: hinst.into(),
                hbrBackground: black_brush,
                lpszClassName: PCWSTR(cls.as_ptr()),
                ..Default::default()
            };
            RegisterClassExW(&wc);
            self.class_registered = true;
        }
    }

    fn save_rect(&mut self, hwnd: HWND, rect: RECT, monitor_device: String) {
        self.last_known_rects
            .retain(|&raw, _| win32::is_valid_window(HWND(raw as *mut c_void)));
        self.last_known_rects.insert(
            hwnd.0 as isize,
            SavedRect {
                rect,
                monitor_device,
                saved_at: Instant::now(),
            },
        );
        while self.last_known_rects.len() > MAX_SAVED_RECTS {
            if let Some((&oldest_k, _)) = self
                .last_known_rects
                .iter()
                .min_by_key(|(_, v)| v.saved_at)
            {
                self.last_known_rects.remove(&oldest_k);
            } else {
                break;
            }
        }
    }

    /// Smoothly slides the foreground window DOWN + fades OUT, minimizing cleanly behind the live DWM overlay.
    pub fn play_minimize(&mut self, cfg: &TaskbarConfig, target_hwnd: HWND) {
        if !cfg.enable_window_genie_animation || !win32::is_valid_window(target_hwnd) {
            win32::minimize_window(target_hwnd);
            return;
        }
        let Some((mon, eb)) = visible_window_bounds(target_hwnd) else {
            win32::minimize_window(target_hwnd);
            return;
        };
        self.save_rect(target_hwnd, eb, mon.device_name.clone());

        if !self.start_transition(cfg, &mon, eb, target_hwnd, TransitionKind::Minimize) {
            win32::minimize_window(target_hwnd);
        }
    }

    /// Smoothly slides a minimized window UP + fades IN (just like NovaBar flyouts),
    /// then hands off cleanly with zero native animation clash or flicker.
    pub fn play_restore(&mut self, cfg: &TaskbarConfig, target_hwnd: HWND) {
        if !cfg.enable_window_genie_animation || !win32::is_valid_window(target_hwnd) {
            win32::restore_and_focus_window(target_hwnd);
            return;
        }

        let target_info = self
            .last_known_rects
            .get(&(target_hwnd.0 as isize))
            .and_then(|saved| {
                win32::enumerate_monitors()
                    .into_iter()
                    .find(|m| m.device_name.eq_ignore_ascii_case(&saved.monitor_device))
                    .map(|m| (m, saved.rect))
            })
            .or_else(|| win32::get_restored_window_rect(target_hwnd));

        let Some((mon, eb)) = target_info else {
            win32::restore_and_focus_window(target_hwnd);
            return;
        };

        if !self.start_transition(cfg, &mon, eb, target_hwnd, TransitionKind::Restore) {
            win32::restore_and_focus_window(target_hwnd);
        }
    }

    /// Smoothly slides an open background window UP + fades IN when switching from another app,
    /// then promotes it to the foreground right behind the pixel-identical live thumbnail (zero flicker!).
    pub fn play_switch(&mut self, cfg: &TaskbarConfig, target_hwnd: HWND) {
        if !cfg.enable_window_genie_animation || !win32::is_valid_window(target_hwnd) {
            win32::restore_and_focus_window(target_hwnd);
            return;
        }
        let Some((mon, eb)) = visible_window_bounds(target_hwnd) else {
            win32::restore_and_focus_window(target_hwnd);
            return;
        };
        self.save_rect(target_hwnd, eb, mon.device_name.clone());

        if !self.start_transition(cfg, &mon, eb, target_hwnd, TransitionKind::SwitchFocus) {
            win32::restore_and_focus_window(target_hwnd);
        }
    }

    fn start_transition(
        &mut self,
        cfg: &TaskbarConfig,
        mon: &win32::MonitorInfo,
        eb: RECT,
        target_hwnd: HWND,
        kind: TransitionKind,
    ) -> bool {
        self.stop();
        self.ensure_class();

        let s = mon.dpi_scale.max(1.0);
        let win_w = (eb.right - eb.left).max(16);
        let win_h = (eb.bottom - eb.top).max(16);

        // Minimalist flyout-identical vertical slide (22-24 DIP), zero motion blur
        let slide_dip = match kind {
            TransitionKind::Minimize => 22.0,
            TransitionKind::Restore => 24.0,
            TransitionKind::SwitchFocus => 20.0,
        };
        let slide_px_mag = (slide_dip * s).round();
        let slide_dir = if cfg.position == BarPosition::Top { -1.0 } else { 1.0 };
        let pad_px = slide_px_mag as i32 + 2;

        // Clamp overlay window strictly inside the window's monitor bounds so it never bleeds onto adjacent monitors!
        let mb = mon.bounds;
        let ov_x = eb.left.max(mb.left);
        let ov_r = eb.right.min(mb.right);
        let (ov_y_raw, ov_b_raw) = if slide_dir > 0.0 {
            (eb.top, eb.bottom + pad_px)
        } else {
            (eb.top - pad_px, eb.bottom)
        };
        let ov_y = ov_y_raw.max(mb.top);
        let ov_b = ov_b_raw.min(mb.bottom);
        let ov_w = (ov_r - ov_x).max(16);
        let ov_h = (ov_b - ov_y).max(16);

        // Exact destination rectangle in overlay client coordinates (0.0-pixel match with real window!)
        let base_dest = RECT {
            left: eb.left - ov_x,
            top: eb.top - ov_y,
            right: (eb.left - ov_x) + win_w,
            bottom: (eb.top - ov_y) + win_h,
        };

        let overlay_hwnd = unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let cls = to_wide(SLIDE_OVERLAY_CLASS);
            let title = to_wide("NovaBar_SlideFade");
            let ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TRANSPARENT;
            let Ok(h) = CreateWindowExW(
                ex,
                PCWSTR(cls.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_POPUP,
                ov_x,
                ov_y,
                ov_w,
                ov_h,
                HWND::default(),
                None,
                hinst,
                None,
            ) else {
                return false;
            };
            let margins = MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            };
            let _ = DwmExtendFrameIntoClientArea(h, &margins);
            h
        };

        let thumb_id = unsafe {
            let Ok(tid) = DwmRegisterThumbnail(overlay_hwnd, target_hwnd) else {
                let _ = DestroyWindow(overlay_hwnd);
                return false;
            };
            match DwmQueryThumbnailSourceSize(tid) {
                Ok(sz) if sz.cx >= 40 && sz.cy >= 40 => tid,
                _ => {
                    let _ = DwmUnregisterThumbnail(tid);
                    let _ = DestroyWindow(overlay_hwnd);
                    return false;
                }
            }
        };

        // Initial thumbnail state BEFORE showing overlay window so frame 0 has zero flash!
        let (init_op, init_dy) = match kind {
            TransitionKind::Minimize => (255u8, 0.0f32),
            TransitionKind::Restore | TransitionKind::SwitchFocus => (0u8, slide_px_mag * slide_dir),
        };
        update_thumb(thumb_id, base_dest, init_dy, init_op);

        unsafe {
            let _ = ShowWindow(overlay_hwnd, SW_SHOWNOACTIVATE);
        }

        // For minimize: suppress native Windows zoom animation (kept suppressed until animation ends!)
        // and minimize immediately behind our live opaque DWM thumbnail.
        let mut dwm_transitions_suppressed = false;
        if kind == TransitionKind::Minimize {
            win32::set_dwm_transitions_disabled(target_hwnd, true);
            dwm_transitions_suppressed = true;
            win32::minimize_window(target_hwnd);
        }

        let duration_ms = match kind {
            TransitionKind::Minimize => (cfg.animation_duration_ms as f32 - 30.0).clamp(150.0, 195.0),
            TransitionKind::Restore => (cfg.animation_duration_ms as f32 + 10.0).clamp(185.0, 235.0),
            TransitionKind::SwitchFocus => (cfg.animation_duration_ms as f32 - 15.0).clamp(165.0, 215.0),
        };

        // Brief opaque hold after promoting the real window behind the pixel-identical overlay
        // so DWM finishes painting the real window cleanly -> ZERO flicker / ZERO gitgel!
        let handoff_hold_ms = match kind {
            TransitionKind::Minimize => 0.0,
            TransitionKind::Restore => 48.0,
            TransitionKind::SwitchFocus => 24.0,
        };

        self.active = Some(ActiveSlideFade {
            overlay_hwnd,
            thumb_id,
            target_hwnd,
            kind,
            base_dest,
            slide_px: slide_px_mag * slide_dir,
            started_at: Instant::now(),
            duration_ms,
            handoff_hold_ms,
            handoff_fired: false,
            dwm_transitions_suppressed,
        });
        true
    }

    pub fn tick(&mut self) {
        let mut should_stop = false;
        if let Some(ref mut a) = self.active {
            let elapsed = a.started_at.elapsed().as_secs_f32() * 1000.0;
            let t = (elapsed / a.duration_ms).clamp(0.0, 1.0);
            let e = ease_out_quart(t);

            match a.kind {
                TransitionKind::Minimize => {
                    if t >= 1.0 {
                        should_stop = true;
                    } else {
                        let op = ((1.0 - e) * 255.0).round().clamp(0.0, 255.0) as u8;
                        let dy = e * a.slide_px;
                        update_thumb(a.thumb_id, a.base_dest, dy, op);
                    }
                }
                TransitionKind::Restore | TransitionKind::SwitchFocus => {
                    if t < 1.0 {
                        let op = (e * 255.0).round().clamp(0.0, 255.0) as u8;
                        let dy = (1.0 - e) * a.slide_px;
                        update_thumb(a.thumb_id, a.base_dest, dy, op);
                    } else {
                        // Lock overlay at exact pixel-identical settled state (dy=0, opacity=255)
                        if !a.handoff_fired {
                            a.handoff_fired = true;
                            update_thumb(a.thumb_id, a.base_dest, 0.0, 255);
                            if a.kind == TransitionKind::Restore {
                                win32::set_dwm_transitions_disabled(a.target_hwnd, true);
                                a.dwm_transitions_suppressed = true;
                                win32::restore_and_focus_window(a.target_hwnd);
                            } else {
                                win32::focus_window_no_restore(a.target_hwnd);
                            }
                        }
                        if elapsed >= a.duration_ms + a.handoff_hold_ms {
                            should_stop = true;
                        }
                    }
                }
            }
        }
        if should_stop {
            self.stop();
        }
    }

    pub fn stop(&mut self) {
        if let Some(a) = self.active.take() {
            if !a.handoff_fired && a.kind != TransitionKind::Minimize {
                if a.kind == TransitionKind::Restore {
                    win32::restore_and_focus_window(a.target_hwnd);
                } else {
                    win32::focus_window_no_restore(a.target_hwnd);
                }
            }
            unsafe {
                let _ = DwmUnregisterThumbnail(a.thumb_id);
                let _ = DestroyWindow(a.overlay_hwnd);
            }
            // ALWAYS restore DWM native transitions attribute cleanly so no app is ever left altered!
            if a.dwm_transitions_suppressed {
                win32::set_dwm_transitions_disabled(a.target_hwnd, false);
            }
        }
    }
}

impl Drop for WindowGenieAnimator {
    fn drop(&mut self) {
        self.stop();
    }
}

fn update_thumb(thumb_id: isize, base_dest: RECT, dy_px: f32, opacity: u8) {
    let dy = dy_px.round() as i32;
    let props = DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_RECTDESTINATION
            | DWM_TNP_OPACITY
            | DWM_TNP_VISIBLE
            | DWM_TNP_SOURCECLIENTAREAONLY,
        rcDestination: RECT {
            left: base_dest.left,
            top: base_dest.top + dy,
            right: base_dest.right,
            bottom: base_dest.bottom + dy,
        },
        opacity,
        fVisible: BOOL(1),
        fSourceClientAreaOnly: BOOL(0),
        ..Default::default()
    };
    unsafe {
        let _ = DwmUpdateThumbnailProperties(thumb_id, &props);
    }
}

fn visible_window_bounds(hwnd: HWND) -> Option<(win32::MonitorInfo, RECT)> {
    let mon = win32::monitor_from_hwnd(hwnd)?;
    let eb = win32::get_window_extended_bounds(hwnd)?;
    if eb.right - eb.left >= 80 && eb.bottom - eb.top >= 60 {
        Some((mon, eb))
    } else {
        None
    }
}
