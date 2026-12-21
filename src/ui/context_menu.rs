use crate::config::{to_wide, TaskbarConfig};
use crate::gfx::d2d::{GfxContext, HAlign, VAlign, Weight};
use crate::gfx::surface::DCompSurface;
use crate::gfx::theme::{
    draw_cached_icon_bitmap, draw_glyph, draw_liquid_glass_panel, draw_text, ease_out_quart,
    fill_rounded_rect, RectF, Rgba, ThemePalette,
};
use crate::ui::{create_dcomp_popup, register_window_class, HitRegion};
use crate::win32;
use crate::win32::icons::IconBitmap;
use std::sync::Arc;
use std::time::Instant;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetSystemMetrics, SetLayeredWindowAttributes, SetWindowPos,
    ShowWindow, HWND_TOPMOST, LWA_ALPHA, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_SHOWNOACTIVATE,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

pub const CTX_BACKDROP_CLASS: &str = "NovaBar_CtxBackdrop_Rust";
pub const CTX_MENU_CLASS: &str = "NovaBar_CtxMenu_Rust";

#[derive(Debug, Clone)]
pub enum ContextMenuAction {
    LaunchOrFocus { exe: String, args: String, wd: String, hwnd: Option<isize> },
    NewWindow { exe: String, args: String, wd: String },
    RunJumpListItem { exe: String, args: String, wd: String, pidl: Vec<u8> },
    TogglePin { key: String, name: String, exe: String, args: String, wd: String, is_pinned: bool },
    MinimizeWindow(isize),
    MaximizeRestoreWindow(isize),
    CloseWindow(isize),
    CloseAllWindows(Vec<isize>),
    OpenSettings,
    ToggleAutoHide,
    ExitApp,
    TrayActivate(u32, String),
    TrayOpenFolder(String),
    TrayTerminate(u32),
}

#[derive(Debug, Clone)]
pub struct ContextMenuItem {
    pub label: String,
    pub glyph: String,
    pub icon: Option<Arc<IconBitmap>>,
    pub is_danger: bool,
    pub is_separator: bool,
    pub is_header: bool,
    pub action: Option<ContextMenuAction>,
}

impl ContextMenuItem {
    pub fn item(label: impl Into<String>, glyph: impl Into<String>, action: ContextMenuAction) -> Self {
        Self {
            label: label.into(),
            glyph: glyph.into(),
            icon: None,
            is_danger: false,
            is_separator: false,
            is_header: false,
            action: Some(action),
        }
    }

    pub fn item_with_icon(
        label: impl Into<String>,
        glyph: impl Into<String>,
        icon: Option<Arc<IconBitmap>>,
        action: ContextMenuAction,
    ) -> Self {
        Self {
            label: label.into(),
            glyph: glyph.into(),
            icon,
            is_danger: false,
            is_separator: false,
            is_header: false,
            action: Some(action),
        }
    }

    pub fn header(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            glyph: String::new(),
            icon: None,
            is_danger: false,
            is_separator: false,
            is_header: true,
            action: None,
        }
    }

    pub fn danger(label: impl Into<String>, glyph: impl Into<String>, action: ContextMenuAction) -> Self {
        Self {
            label: label.into(),
            glyph: glyph.into(),
            icon: None,
            is_danger: true,
            is_separator: false,
            is_header: false,
            action: Some(action),
        }
    }

    pub fn separator() -> Self {
        Self {
            label: String::new(),
            glyph: String::new(),
            icon: None,
            is_danger: false,
            is_separator: true,
            is_header: false,
            action: None,
        }
    }
}

pub struct GlassContextMenu {
    backdrop_hwnd: HWND,
    menu_hwnd: HWND,
    surface: Option<DCompSurface>,
    items: Vec<ContextMenuItem>,
    hit_regions: Vec<HitRegion<usize>>,
    hover_idx: Option<usize>,
    opened_at: Instant,
    closing_at: Option<Instant>,
    pub last_closed_at: Option<Instant>,
    dpi_scale: f32,
}

impl GlassContextMenu {
    pub fn new(
        backdrop_proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
        menu_proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
    ) -> Self {
        register_window_class(CTX_BACKDROP_CLASS, backdrop_proc);
        register_window_class(CTX_MENU_CLASS, menu_proc);
        Self {
            backdrop_hwnd: HWND::default(),
            menu_hwnd: HWND::default(),
            surface: None,
            items: Vec::new(),
            hit_regions: Vec::new(),
            hover_idx: None,
            opened_at: Instant::now(),
            closing_at: None,
            last_closed_at: None,
            dpi_scale: 1.0,
        }
    }

    pub fn is_open(&self) -> bool {
        !self.menu_hwnd.is_invalid() && self.closing_at.is_none()
    }

    pub fn is_visible_or_animating(&self) -> bool {
        !self.menu_hwnd.is_invalid()
    }

    pub fn menu_hwnd(&self) -> HWND {
        self.menu_hwnd
    }

    pub fn backdrop_hwnd(&self) -> HWND {
        self.backdrop_hwnd
    }

    pub fn open(
        &mut self,
        gfx: &GfxContext,
        cfg: &TaskbarConfig,
        anchor_px_x: i32,
        anchor_px_y: i32,
        items: Vec<ContextMenuItem>,
    ) {
        self.destroy_immediately();
        if items.is_empty() {
            return;
        }

        let mon = win32::monitor_from_point(windows::Win32::Foundation::POINT {
            x: anchor_px_x,
            y: anchor_px_y,
        })
        .or_else(win32::primary_monitor);

        let dpi = mon.as_ref().map(|m| m.dpi_scale).unwrap_or(1.0);
        self.dpi_scale = dpi;

        // Calculate compact Liquid Glass menu size in DIPs
        let pad = 10.0f32;
        let has_headers = items.iter().any(|i| i.is_header);
        let width_dip = if has_headers { 256.0f32 } else { 228.0f32 };
        let mut content_h = 12.0f32;
        for it in &items {
            content_h += if it.is_separator {
                9.0
            } else if it.is_header {
                22.0
            } else {
                32.0
            };
        }
        let total_w_dip = width_dip + pad * 2.0;
        let total_h_dip = content_h + pad * 2.0;
        let w_px = (total_w_dip * dpi).round() as i32;
        let h_px = (total_h_dip * dpi).round() as i32;

        // Position menu smartly above/below anchor inside monitor bounds
        let (mut x_px, mut y_px) = (anchor_px_x - (pad * dpi) as i32, anchor_px_y - h_px + (pad * dpi) as i32);
        if let Some(m) = mon {
            let b = m.bounds;
            if y_px < b.top + 8 {
                y_px = anchor_px_y;
            }
            if y_px + h_px > b.bottom - 8 {
                y_px = (b.bottom - h_px - 8).max(b.top + 8);
            }
            if x_px + w_px > b.right - 8 {
                x_px = (b.right - w_px - 8).max(b.left + 8);
            }
            if x_px < b.left + 8 {
                x_px = b.left + 8;
            }
        }

        // 1. Create zero-overhead invisible click-swallowing virtual-screen backdrop
        unsafe {
            let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1920);
            let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1080);
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let cls = to_wide(CTX_BACKDROP_CLASS);
            let ttl = to_wide("");
            if let Ok(bh) = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_LAYERED,
                PCWSTR(cls.as_ptr()),
                PCWSTR(ttl.as_ptr()),
                WS_POPUP,
                vx,
                vy,
                vw,
                vh,
                HWND::default(),
                None,
                hinst,
                None,
            ) {
                let _ = SetLayeredWindowAttributes(bh, COLORREF(0), 1, LWA_ALPHA);
                let _ = ShowWindow(bh, SW_SHOWNOACTIVATE);
                self.backdrop_hwnd = bh;
            }
        }

        // 2. Create Liquid Glass DComp menu window on top of backdrop
        if let Some(mh) = create_dcomp_popup(CTX_MENU_CLASS, "NovaBar_Menu", x_px, y_px, w_px, h_px, false) {
            unsafe {
                let _ = SetWindowPos(
                    mh,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                let _ = ShowWindow(mh, SW_SHOWNOACTIVATE);
            }
            if let Ok(surf) = DCompSurface::new(gfx, mh, w_px as u32, h_px as u32, dpi) {
                self.menu_hwnd = mh;
                self.surface = Some(surf);
                self.items = items;
                self.hover_idx = None;
                self.opened_at = Instant::now();
                self.closing_at = None;
                self.render(gfx, cfg);
            } else {
                unsafe { let _ = DestroyWindow(mh); }
                self.destroy_immediately();
            }
        } else {
            self.destroy_immediately();
        }
    }

    pub fn begin_close(&mut self) {
        if !self.menu_hwnd.is_invalid() && self.closing_at.is_none() {
            self.closing_at = Some(Instant::now());
            self.last_closed_at = Some(Instant::now());
            // Immediately destroy click-swallowing backdrop so user's NEXT click passes through!
            if !self.backdrop_hwnd.is_invalid() {
                unsafe { let _ = DestroyWindow(self.backdrop_hwnd); }
                self.backdrop_hwnd = HWND::default();
            }
        }
    }

    pub fn destroy_immediately(&mut self) {
        self.surface = None;
        if !self.menu_hwnd.is_invalid() {
            unsafe { let _ = DestroyWindow(self.menu_hwnd); }
            self.menu_hwnd = HWND::default();
        }
        if !self.backdrop_hwnd.is_invalid() {
            unsafe { let _ = DestroyWindow(self.backdrop_hwnd); }
            self.backdrop_hwnd = HWND::default();
        }
        self.items.clear();
        self.hit_regions.clear();
        self.hover_idx = None;
        self.closing_at = None;
    }

    pub fn needs_animation(&self) -> bool {
        if self.menu_hwnd.is_invalid() {
            return false;
        }
        if self.closing_at.is_some() {
            return true;
        }
        self.opened_at.elapsed().as_millis() < 255
    }

    pub fn on_mouse_move(&mut self, x_px: i32, y_px: i32, gfx: &GfxContext, cfg: &TaskbarConfig) {
        let dx = x_px as f32 / self.dpi_scale;
        let dy = y_px as f32 / self.dpi_scale;
        let next = self
            .hit_regions
            .iter()
            .find(|r| r.rect.contains(dx, dy))
            .map(|r| r.action);
        if next != self.hover_idx {
            self.hover_idx = next;
            self.render(gfx, cfg);
        }
    }

    pub fn on_mouse_leave(&mut self, gfx: &GfxContext, cfg: &TaskbarConfig) {
        if self.hover_idx.is_some() {
            self.hover_idx = None;
            self.render(gfx, cfg);
        }
    }

    pub fn on_click(&mut self, x_px: i32, y_px: i32) -> Option<ContextMenuAction> {
        let dx = x_px as f32 / self.dpi_scale;
        let dy = y_px as f32 / self.dpi_scale;
        let idx = self
            .hit_regions
            .iter()
            .find(|r| r.rect.contains(dx, dy))
            .map(|r| r.action)?;
        let act = self.items.get(idx).and_then(|i| i.action.clone());
        self.begin_close();
        act
    }

    pub fn tick_and_render(&mut self, gfx: &GfxContext, cfg: &TaskbarConfig) {
        if self.menu_hwnd.is_invalid() {
            return;
        }
        if let Some(closed) = self.closing_at {
            if closed.elapsed().as_millis() >= 170 {
                self.destroy_immediately();
                return;
            }
        }
        self.render(gfx, cfg);
    }

    pub fn render(&mut self, gfx: &GfxContext, cfg: &TaskbarConfig) {
        let Some(ref surf) = self.surface else { return };
        let pal = ThemePalette::from_config(cfg);
        let w = surf.dip_width();
        let h = surf.dip_height();

        let (op, y_off, trans_blur) = if let Some(closed) = self.closing_at {
            let t = (closed.elapsed().as_secs_f32() / 0.165).clamp(0.0, 1.0);
            let e = ease_out_quart(t);
            let vel = if t < 0.85 { 4.0 * (1.0 - t).powi(3) } else { 0.0 };
            (1.0 - e, e * 10.0, (vel * 1.1).min(3.5))
        } else {
            let t = (self.opened_at.elapsed().as_secs_f32() / 0.225).clamp(0.0, 1.0);
            let e = ease_out_quart(t);
            let vel = if t < 0.78 { 4.0 * (1.0 - t).powi(3) } else { 0.0 };
            (e, (1.0 - e) * 13.0, (vel * 1.15).min(3.9))
        };

        let blur_sd = if cfg.enable_motion_blur { trans_blur } else { 0.0 };
        let pad = 10.0;
        let panel = RectF::new(pad, pad + y_off, w - pad * 2.0, h - pad * 2.0);

        surf.begin_draw_blurred(blur_sd, 90.0);
        draw_liquid_glass_panel(&surf.dc, panel, 13.0, &pal, op);

        self.hit_regions.clear();
        let mut cy = panel.y + 6.0;
        for (idx, it) in self.items.iter().enumerate() {
            if it.is_separator {
                let sep = RectF::new(panel.x + 12.0, cy + 4.0, panel.w - 24.0, 1.0);
                fill_rounded_rect(&surf.dc, sep, 0.5, pal.border.scale_alpha(0.55 * op));
                cy += 9.0;
                continue;
            }
            if it.is_header {
                draw_text(
                    &surf.dc,
                    gfx,
                    &it.label,
                    RectF::new(panel.x + 14.0, cy + 2.0, panel.w - 28.0, 18.0),
                    pal.text.scale_alpha(0.58 * op),
                    &pal.font_family,
                    11.0,
                    Weight::SemiBold,
                    HAlign::Left,
                    VAlign::Center,
                    false,
                );
                cy += 22.0;
                continue;
            }
            let row = RectF::new(panel.x + 6.0, cy, panel.w - 12.0, 30.0);
            let hovered = self.hover_idx == Some(idx);
            if hovered {
                let bg = if it.is_danger {
                    Rgba::from_u8(239, 68, 68, (64.0 * op) as u8)
                } else {
                    pal.hover.scale_alpha(1.25 * op)
                };
                fill_rounded_rect(&surf.dc, row, 8.0, bg);
            }

            let fg = if it.is_danger {
                Rgba::from_u8(252, 129, 129, (255.0 * op) as u8)
            } else {
                pal.text.scale_alpha(op)
            };

            if let Some(ref bmp) = it.icon {
                let ico_r = RectF::new(row.x + 10.0, row.y + (row.h - 16.0) * 0.5, 16.0, 16.0);
                draw_cached_icon_bitmap(surf, bmp, ico_r, op);
            } else {
                draw_glyph(
                    &surf.dc,
                    gfx,
                    &it.glyph,
                    RectF::new(row.x + 8.0, row.y, 20.0, row.h),
                    fg,
                    13.0,
                );
            }
            draw_text(
                &surf.dc,
                gfx,
                &it.label,
                RectF::new(row.x + 34.0, row.y, row.w - 42.0, row.h),
                fg,
                &pal.font_family,
                12.5,
                Weight::Normal,
                HAlign::Left,
                VAlign::Center,
                false,
            );

            self.hit_regions.push(HitRegion { rect: row, action: idx });
            cy += 32.0;
        }

        surf.end_draw(gfx);
    }
}
