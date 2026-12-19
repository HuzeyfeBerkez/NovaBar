use crate::config::{BarPosition, TaskbarConfig};
use crate::gfx::d2d::{GfxContext, HAlign, VAlign, Weight};
use crate::gfx::surface::DCompSurface;
use crate::gfx::theme::{
    draw_cached_icon_bitmap, draw_glyph, draw_liquid_glass_panel, draw_text, ease_out_quart,
    fill_rounded_rect, stroke_rounded_rect, RectF, Rgba, ThemePalette,
};
use crate::services::window_tracker::WindowInfo;
use crate::ui::{create_dwm_thumb_popup, register_window_class, HitRegion};
use crate::win32;
use std::time::Instant;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
    DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY,
    DWM_TNP_RECTDESTINATION, DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, ShowWindow, SW_SHOWNOACTIVATE};

pub const PREVIEW_CLASS: &str = "NovaBar_Preview_Rust";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewAction {
    FocusWindow(isize),
    CloseWindow(isize),
}

struct RegisteredThumb {
    win: WindowInfo,
    thumb_id: Option<isize>,
    src_size: SIZE,
}

pub struct WindowPreviewHost {
    pub hwnd: HWND,
    surface: Option<DCompSurface>,
    pub item_key: Option<String>,
    thumbs: Vec<RegisteredThumb>,
    hit_regions: Vec<HitRegion<PreviewAction>>,
    hover_idx: Option<usize>,
    dpi_scale: f32,
    win_rect_px: (i32, i32, i32, i32),
    opened_at: Instant,
    closing_at: Option<Instant>,
    pub cursor_inside: bool,
    pub leave_since: Option<Instant>,

    // Pending hover timer (280ms delay before opening first preview)
    pub pending_key: Option<String>,
    pub pending_anchor_px: (i32, i32),
    pub pending_since: Option<Instant>,
}

impl WindowPreviewHost {
    pub fn new(wnd_proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT) -> Self {
        register_window_class(PREVIEW_CLASS, wnd_proc);
        Self {
            hwnd: HWND::default(),
            surface: None,
            item_key: None,
            thumbs: Vec::new(),
            hit_regions: Vec::new(),
            hover_idx: None,
            dpi_scale: 1.0,
            win_rect_px: (0, 0, 0, 0),
            opened_at: Instant::now(),
            closing_at: None,
            cursor_inside: false,
            leave_since: None,
            pending_key: None,
            pending_anchor_px: (0, 0),
            pending_since: None,
        }
    }

    pub fn is_open(&self) -> bool {
        !self.hwnd.is_invalid() && self.closing_at.is_none()
    }

    pub fn is_visible_or_animating(&self) -> bool {
        !self.hwnd.is_invalid()
    }

    pub fn clear_pending(&mut self) {
        self.pending_key = None;
        self.pending_since = None;
    }

    pub fn set_pending(&mut self, key: String, anchor_px: (i32, i32)) {
        if self.pending_key.as_deref() != Some(key.as_str()) {
            self.pending_key = Some(key);
            self.pending_since = Some(Instant::now());
        }
        self.pending_anchor_px = anchor_px;
    }

    pub fn contains_screen_pt(&self, pt: POINT) -> bool {
        if self.hwnd.is_invalid() {
            return false;
        }
        let (x, y, w, h) = self.win_rect_px;
        pt.x >= x - 6 && pt.x <= x + w + 6 && pt.y >= y - 6 && pt.y <= y + h + 14
    }

    pub fn open(
        &mut self,
        gfx: &GfxContext,
        cfg: &TaskbarConfig,
        item_key: String,
        windows: &[WindowInfo],
        anchor_x_px: i32,
        anchor_y_px: i32,
    ) {
        self.destroy_immediately();
        if windows.is_empty() {
            return;
        }

        let mon = win32::monitor_from_point(POINT { x: anchor_x_px, y: anchor_y_px })
            .or_else(win32::primary_monitor);
        let dpi = mon.as_ref().map(|m| m.dpi_scale).unwrap_or(1.0);
        self.dpi_scale = dpi;

        let shown: Vec<WindowInfo> = windows.iter().take(5).cloned().collect();
        let count = shown.len() as f32;
        let pad = 12.0f32;
        let inner_pad = 10.0f32;
        let card_w = 216.0f32;
        let card_h = 154.0f32;
        let gap = 10.0f32;

        let panel_w = inner_pad * 2.0 + count * card_w + (count - 1.0).max(0.0) * gap;
        let panel_h = inner_pad * 2.0 + card_h;
        let total_w_dip = panel_w + pad * 2.0;
        let total_h_dip = panel_h + pad * 2.0;

        let w_px = (total_w_dip * dpi).round() as i32;
        let h_px = (total_h_dip * dpi).round() as i32;
        let mut x_px = anchor_x_px - w_px / 2;
        let mut y_px = if cfg.position == BarPosition::Top {
            anchor_y_px - (6.0 * dpi) as i32
        } else {
            anchor_y_px - h_px + (8.0 * dpi) as i32
        };

        if let Some(m) = mon {
            let b = m.bounds;
            let margin = (8.0 * dpi) as i32;
            if x_px + w_px > b.right - margin {
                x_px = b.right - w_px - margin;
            }
            if x_px < b.left + margin {
                x_px = b.left + margin;
            }
            if y_px < b.top + margin {
                y_px = b.top + margin;
            }
            if y_px + h_px > b.bottom - margin {
                y_px = (b.bottom - h_px - margin).max(b.top + margin);
            }
        }

        let Some(hwnd) = create_dwm_thumb_popup(PREVIEW_CLASS, "NovaBar_Preview", x_px, y_px, w_px, h_px) else {
            return;
        };
        let Ok(surf) = DCompSurface::new(gfx, hwnd, w_px as u32, h_px as u32, dpi) else {
            unsafe { let _ = DestroyWindow(hwnd); }
            return;
        };

        // Register real-time GPU DWM thumbnails for each window (0% CPU!)
        let mut reg_thumbs = Vec::with_capacity(shown.len());
        for w in shown {
            let (tid, sz) = unsafe {
                match DwmRegisterThumbnail(hwnd, w.hwnd) {
                    Ok(id) => {
                        let s = DwmQueryThumbnailSourceSize(id).unwrap_or(SIZE { cx: 16, cy: 9 });
                        (Some(id), s)
                    }
                    Err(_) => (None, SIZE { cx: 16, cy: 9 }),
                }
            };
            reg_thumbs.push(RegisteredThumb { win: w, thumb_id: tid, src_size: sz });
        }

        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }

        self.hwnd = hwnd;
        self.surface = Some(surf);
        self.item_key = Some(item_key);
        self.thumbs = reg_thumbs;
        self.win_rect_px = (x_px, y_px, w_px, h_px);
        self.opened_at = Instant::now();
        self.closing_at = None;
        self.hover_idx = None;
        self.cursor_inside = false;
        self.leave_since = None;
        self.render(gfx, cfg);
    }

    pub fn begin_close(&mut self) {
        if !self.hwnd.is_invalid() && self.closing_at.is_none() {
            self.closing_at = Some(Instant::now());
            self.cursor_inside = false;
        }
    }

    pub fn destroy_immediately(&mut self) {
        for t in self.thumbs.drain(..) {
            if let Some(id) = t.thumb_id {
                unsafe { let _ = DwmUnregisterThumbnail(id); }
            }
        }
        self.surface = None;
        if !self.hwnd.is_invalid() {
            unsafe { let _ = DestroyWindow(self.hwnd); }
            self.hwnd = HWND::default();
        }
        self.item_key = None;
        self.hit_regions.clear();
        self.hover_idx = None;
        self.closing_at = None;
        self.cursor_inside = false;
        self.leave_since = None;
    }

    pub fn needs_animation(&self) -> bool {
        if self.hwnd.is_invalid() {
            return false;
        }
        if self.closing_at.is_some() {
            return true;
        }
        self.opened_at.elapsed().as_millis() < 260
    }

    pub fn tick_and_render(&mut self, gfx: &GfxContext, cfg: &TaskbarConfig) {
        if self.hwnd.is_invalid() {
            return;
        }
        if let Some(closed) = self.closing_at {
            if closed.elapsed().as_millis() >= 175 {
                self.destroy_immediately();
                return;
            }
        }
        self.render(gfx, cfg);
    }

    pub fn on_mouse_move(&mut self, x_px: i32, y_px: i32, gfx: &GfxContext, cfg: &TaskbarConfig) {
        self.cursor_inside = true;
        self.leave_since = None;
        let dx = x_px as f32 / self.dpi_scale;
        let dy = y_px as f32 / self.dpi_scale;
        let next = self
            .hit_regions
            .iter()
            .enumerate()
            .rev()
            .find(|(_, r)| r.rect.contains(dx, dy))
            .map(|(i, _)| i);
        if next != self.hover_idx {
            self.hover_idx = next;
            self.render(gfx, cfg);
        }
    }

    pub fn on_mouse_leave(&mut self, gfx: &GfxContext, cfg: &TaskbarConfig) {
        self.cursor_inside = false;
        if self.hover_idx.is_some() {
            self.hover_idx = None;
            self.render(gfx, cfg);
        }
    }

    pub fn on_click(&mut self, x_px: i32, y_px: i32) -> Option<PreviewAction> {
        let dx = x_px as f32 / self.dpi_scale;
        let dy = y_px as f32 / self.dpi_scale;
        self.hit_regions
            .iter()
            .rev()
            .find(|r| r.rect.contains(dx, dy))
            .map(|r| r.action.clone())
    }

    pub fn render(&mut self, gfx: &GfxContext, cfg: &TaskbarConfig) {
        let Some(ref surf) = self.surface else { return };
        let pal = ThemePalette::from_config(cfg);
        let w = surf.dip_width();
        let h = surf.dip_height();
        let dc = &surf.dc;

        let (op, y_off, trans_blur) = if let Some(closed) = self.closing_at {
            let t = (closed.elapsed().as_secs_f32() / 0.17).clamp(0.0, 1.0);
            let e = ease_out_quart(t);
            let vel = if t < 0.85 { 4.0 * (1.0 - t).powi(3) } else { 0.0 };
            (1.0 - e, e * 12.0, (vel * 1.1).min(3.6))
        } else {
            let t = (self.opened_at.elapsed().as_secs_f32() / 0.235).clamp(0.0, 1.0);
            let e = ease_out_quart(t);
            let vel = if t < 0.78 { 4.0 * (1.0 - t).powi(3) } else { 0.0 };
            (e, (1.0 - e) * 14.0, (vel * 1.15).min(3.9))
        };

        let blur_sd = if cfg.enable_motion_blur { trans_blur } else { 0.0 };
        let pad = 12.0;
        let panel = RectF::new(pad, pad + y_off, w - pad * 2.0, h - pad * 2.0);

        self.hit_regions.clear();
        surf.begin_draw_blurred(blur_sd, 90.0);
        draw_liquid_glass_panel(dc, panel, 16.0, &pal, op);

        let inner_pad = 10.0;
        let card_w = 216.0;
        let card_h = 154.0;
        let gap = 10.0;
        let s = self.dpi_scale;

        for (i, item) in self.thumbs.iter().enumerate() {
            let cx = panel.x + inner_pad + i as f32 * (card_w + gap);
            let cy = panel.y + inner_pad;
            let card = RectF::new(cx, cy, card_w, card_h);

            let focus_idx = self.hit_regions.len();
            self.hit_regions.push(HitRegion {
                rect: card,
                action: PreviewAction::FocusWindow(item.win.hwnd.0 as isize),
            });
            let close_r = RectF::new(card.x + card.w - 26.0, card.y + 4.0, 22.0, 22.0);
            let close_idx = self.hit_regions.len();
            self.hit_regions.push(HitRegion {
                rect: close_r,
                action: PreviewAction::CloseWindow(item.win.hwnd.0 as isize),
            });

            let card_hov = self.hover_idx == Some(focus_idx) || self.hover_idx == Some(close_idx);
            let close_hov = self.hover_idx == Some(close_idx);

            let bg = if card_hov {
                Rgba::new(1.0, 1.0, 1.0, 0.13 * op)
            } else if item.win.is_active {
                pal.accent.with_alpha(0.14 * op)
            } else {
                Rgba::new(1.0, 1.0, 1.0, 0.06 * op)
            };
            fill_rounded_rect(dc, card, 11.0, bg);
            stroke_rounded_rect(
                dc,
                card.inset(0.5),
                10.5,
                if card_hov || item.win.is_active {
                    pal.accent.with_alpha(0.55 * op)
                } else {
                    pal.border.scale_alpha(0.45 * op)
                },
                0.9,
            );

            // Header: app icon + window title + close '×'
            let ic_r = RectF::new(card.x + 8.0, card.y + 7.0, 16.0, 16.0);
            if let Some(ref bmp) = item.win.icon {
                draw_cached_icon_bitmap(surf, bmp, ic_r, op);
            } else {
                draw_glyph(dc, gfx, "\u{E737}", ic_r, pal.text.scale_alpha(0.8 * op), 12.0);
            }
            draw_text(
                dc,
                gfx,
                &item.win.title,
                RectF::new(card.x + 28.0, card.y + 4.0, card.w - 58.0, 22.0),
                pal.text.scale_alpha(op),
                &pal.font_family,
                11.0,
                Weight::SemiBold,
                HAlign::Left,
                VAlign::Center,
                false,
            );
            if close_hov {
                fill_rounded_rect(dc, close_r, 6.0, Rgba::from_u8(239, 68, 68, (185.0 * op) as u8));
            }
            draw_text(
                dc,
                gfx,
                "×",
                close_r,
                if close_hov {
                    Rgba::new(1.0, 1.0, 1.0, op)
                } else {
                    pal.muted.scale_alpha(op)
                },
                &pal.font_family,
                13.0,
                Weight::Bold,
                HAlign::Center,
                VAlign::Center,
                false,
            );

            // Live DWM Thumbnail destination slot (preserving exact aspect ratio inside slot!)
            let slot = RectF::new(card.x + 8.0, card.y + 30.0, card.w - 16.0, card.h - 38.0);
            fill_rounded_rect(dc, slot, 7.0, Rgba::new(0.0, 0.0, 0.0, 0.34 * op));

            if let Some(tid) = item.thumb_id {
                let sw = item.src_size.cx.max(1) as f32;
                let sh = item.src_size.cy.max(1) as f32;
                let scale = (slot.w / sw).min(slot.h / sh);
                let tw = (sw * scale).max(8.0);
                let th = (sh * scale).max(8.0);
                let tx = slot.x + (slot.w - tw) * 0.5;
                let ty = slot.y + (slot.h - th) * 0.5;
                let dest = RECT {
                    left: (tx * s).round() as i32,
                    top: (ty * s).round() as i32,
                    right: ((tx + tw) * s).round() as i32,
                    bottom: ((ty + th) * s).round() as i32,
                };
                let props = DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: DWM_TNP_RECTDESTINATION
                        | DWM_TNP_VISIBLE
                        | DWM_TNP_OPACITY
                        | DWM_TNP_SOURCECLIENTAREAONLY,
                    rcDestination: dest,
                    rcSource: RECT::default(),
                    opacity: (op * 255.0).round().clamp(0.0, 255.0) as u8,
                    fVisible: BOOL(if op > 0.03 { 1 } else { 0 }),
                    fSourceClientAreaOnly: BOOL(0),
                };
                unsafe {
                    let _ = DwmUpdateThumbnailProperties(tid, &props);
                }
            }
        }

        surf.end_draw(gfx);
    }
}

impl Drop for WindowPreviewHost {
    fn drop(&mut self) {
        self.destroy_immediately();
    }
}
