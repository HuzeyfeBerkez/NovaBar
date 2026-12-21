use crate::config::{widget_ids, BarPosition, BarWidthMode, IndicatorStyle, TaskbarConfig};
use crate::gfx::d2d::{GfxContext, HAlign, VAlign, Weight};
use crate::gfx::surface::DCompSurface;
use crate::gfx::theme::{
    draw_glyph, draw_text, draw_thin_scrollbar, ease_out_quart, fill_circle,
    fill_linear_gradient_rounded, fill_rounded_rect, lerp, stroke_rounded_rect, RectF, Rgba,
};
use crate::i18n::t;
use crate::ui::{create_normal_dcomp_window, register_window_class, HitRegion};
use crate::win32;
use std::collections::HashMap;
use std::time::Instant;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE};
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, PostMessageW, SetForegroundWindow, SetWindowPos, ShowWindow, HTCAPTION,
    SWP_NOZORDER, SW_MINIMIZE, SW_SHOW, WM_NCLBUTTONDOWN,
};

pub const SETTINGS_CLASS: &str = "NovaBar_Settings_Rust";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    General,
    Appearance,
    ControlCenter,
    System,
}

impl SettingsTab {
    fn index(self) -> usize {
        match self {
            SettingsTab::General => 0,
            SettingsTab::Appearance => 1,
            SettingsTab::ControlCenter => 2,
            SettingsTab::System => 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum SettingsAction {
    CloseWindow,
    MinimizeWindow,
    ToggleExpandWindow,
    DragHeader,
    SelectTab(SettingsTab),
    Toggle(String),
    ToggleWidgetById(String),
    Slider { id: String, rect: RectF, min: f64, max: f64 },
    SetPosition(BarPosition),
    SetWidthMode(BarWidthMode),
    SetIndicator(IndicatorStyle),
    SetLanguage(String),
    ApplyPreset(String),
    ResetDefaults,
}

struct MattePalette {
    font: String,
    text: Rgba,
    subtext: Rgba,
    section_hdr: Rgba,
    card_top: Rgba,
    card_bot: Rgba,
    card_border: Rgba,
    divider: Rgba,
    row_hover: Rgba,
    control_bg: Rgba,
    control_active: Rgba,
    control_active_border: Rgba,
    platinum: Rgba,
    knob_dark: Rgba,
    knob_muted: Rgba,
    danger: Rgba,
}

impl MattePalette {
    fn new(font: &str) -> Self {
        Self {
            font: if font.trim().is_empty() {
                "Segoe UI Variable".to_string()
            } else {
                font.to_string()
            },
            text: Rgba::from_u8(242, 244, 248, 255),
            subtext: Rgba::from_u8(136, 144, 158, 255),
            section_hdr: Rgba::from_u8(122, 130, 145, 255),
            card_top: Rgba::from_u8(24, 26, 31, 255),
            card_bot: Rgba::from_u8(29, 32, 38, 255),
            card_border: Rgba::from_u8(255, 255, 255, 22),
            divider: Rgba::from_u8(255, 255, 255, 14),
            row_hover: Rgba::from_u8(255, 255, 255, 10),
            control_bg: Rgba::from_u8(15, 17, 21, 255),
            control_active: Rgba::from_u8(44, 48, 57, 255),
            control_active_border: Rgba::from_u8(255, 255, 255, 42),
            platinum: Rgba::from_u8(226, 231, 239, 255),
            knob_dark: Rgba::from_u8(14, 16, 20, 255),
            knob_muted: Rgba::from_u8(146, 154, 168, 255),
            danger: Rgba::from_u8(248, 113, 113, 255),
        }
    }
}

pub struct SettingsWindow {
    pub hwnd: HWND,
    surface: Option<DCompSurface>,
    dpi_scale: f32,
    expanded: bool,
    active_tab: SettingsTab,

    // Smooth 120 FPS animation state + velocity tracking for motion blur
    opened_at: Instant,
    closing_at: Option<Instant>,
    tab_switched_at: Instant,
    sidebar_ind_y: f32,
    sidebar_ind_vel: f32,
    traffic_hover: bool,
    traffic_hover_t: f32,
    scroll_y: f32,
    target_scroll_y: f32,
    scroll_vel: f32,
    max_scroll_y: f32,
    toggle_anim: HashMap<String, f32>,
    toggle_vel: HashMap<String, f32>,
    seg_anim: HashMap<String, f32>,
    seg_vel: HashMap<String, f32>,
    last_anim_tick: Instant,

    hit_regions: Vec<HitRegion<SettingsAction>>,
    hover_idx: Option<usize>,
    dragging_slider: Option<(String, RectF, f64, f64)>,
}

impl SettingsWindow {
    pub fn new(wnd_proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT) -> Self {
        register_window_class(SETTINGS_CLASS, wnd_proc);
        Self {
            hwnd: HWND::default(),
            surface: None,
            dpi_scale: 1.0,
            expanded: false,
            active_tab: SettingsTab::General,
            opened_at: Instant::now(),
            closing_at: None,
            tab_switched_at: Instant::now(),
            sidebar_ind_y: 0.0,
            sidebar_ind_vel: 0.0,
            traffic_hover: false,
            traffic_hover_t: 0.0,
            scroll_y: 0.0,
            target_scroll_y: 0.0,
            scroll_vel: 0.0,
            max_scroll_y: 0.0,
            toggle_anim: HashMap::new(),
            toggle_vel: HashMap::new(),
            seg_anim: HashMap::new(),
            seg_vel: HashMap::new(),
            last_anim_tick: Instant::now(),
            hit_regions: Vec::new(),
            hover_idx: None,
            dragging_slider: None,
        }
    }

    pub fn is_open(&self) -> bool {
        !self.hwnd.is_invalid() && self.closing_at.is_none()
    }

    pub fn set_tab(&mut self, tab: SettingsTab) {
        self.active_tab = tab;
        self.sidebar_ind_y = tab.index() as f32 * 44.0;
        self.scroll_y = 0.0;
        self.target_scroll_y = 0.0;
    }

    pub fn open(&mut self, gfx: &GfxContext, cfg: &TaskbarConfig) {
        if !self.hwnd.is_invalid() {
            self.closing_at = None;
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOW);
                let _ = SetForegroundWindow(self.hwnd);
            }
            self.render(gfx, cfg);
            return;
        }

        let mon = win32::primary_monitor();
        let dpi = mon.as_ref().map(|m| m.dpi_scale).unwrap_or(1.0);
        self.dpi_scale = dpi;
        self.expanded = false;
        let w_dip = 748.0f32;
        let h_dip = 548.0f32;
        let w_px = (w_dip * dpi).round() as i32;
        let h_px = (h_dip * dpi).round() as i32;
        let (x_px, y_px) = if let Some(m) = mon {
            (
                m.bounds.left + ((m.bounds.right - m.bounds.left) - w_px) / 2,
                m.bounds.top + ((m.bounds.bottom - m.bounds.top) - h_px) / 2,
            )
        } else {
            (220, 140)
        };

        let win_title = t(cfg.is_tr(), "NovaBar Settings", "NovaBar Ayarları");
        if let Some(hwnd) =
            create_normal_dcomp_window(SETTINGS_CLASS, win_title, x_px, y_px, w_px, h_px)
        {
            if let Ok(surf) = DCompSurface::new(gfx, hwnd, w_px as u32, h_px as u32, dpi) {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_SHOW);
                    let _ = SetForegroundWindow(hwnd);
                }
                self.hwnd = hwnd;
                self.surface = Some(surf);
                self.opened_at = Instant::now();
                self.closing_at = None;
                self.tab_switched_at = Instant::now();
                self.sidebar_ind_y = self.active_tab.index() as f32 * 44.0;
                self.sidebar_ind_vel = 0.0;
                self.scroll_y = 0.0;
                self.target_scroll_y = 0.0;
                self.scroll_vel = 0.0;
                self.hover_idx = None;
                self.traffic_hover = false;
                self.traffic_hover_t = 0.0;
                self.dragging_slider = None;
                self.toggle_anim.clear();
                self.toggle_vel.clear();
                self.seg_anim.clear();
                self.seg_vel.clear();
                self.last_anim_tick = Instant::now();
                self.render(gfx, cfg);
            } else {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
        }
    }

    pub fn begin_close(&mut self) {
        if !self.hwnd.is_invalid() && self.closing_at.is_none() {
            self.closing_at = Some(Instant::now());
            self.dragging_slider = None;
        }
    }

    pub fn close_immediately(&mut self) {
        self.surface = None;
        if !self.hwnd.is_invalid() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }
        self.closing_at = None;
        self.hit_regions.clear();
        self.hover_idx = None;
        self.dragging_slider = None;
        win32::trim_working_set();
    }

    pub fn needs_animation(&self, cfg: &TaskbarConfig) -> bool {
        if self.hwnd.is_invalid() {
            return false;
        }
        if self.closing_at.is_some()
            || self.opened_at.elapsed().as_millis() < 290
            || self.tab_switched_at.elapsed().as_millis() < 280
        {
            return true;
        }
        let target_ind_y = self.active_tab.index() as f32 * 44.0;
        if (self.sidebar_ind_y - target_ind_y).abs() > 0.25 {
            return true;
        }
        let tgt_th = if self.traffic_hover { 1.0 } else { 0.0 };
        if (self.traffic_hover_t - tgt_th).abs() > 0.01 {
            return true;
        }
        if (self.scroll_y - self.target_scroll_y).abs() > 0.35 {
            return true;
        }
        for (k, &v) in &self.toggle_anim {
            let tgt = if read_toggle_bool(cfg, k) { 1.0 } else { 0.0 };
            if (v - tgt).abs() > 0.008 {
                return true;
            }
        }
        for (k, &v) in &self.seg_anim {
            let tgt = read_seg_index(cfg, k);
            if (v - tgt).abs() > 0.008 {
                return true;
            }
        }
        false
    }

    pub fn tick_and_render(&mut self, gfx: &GfxContext, cfg: &TaskbarConfig) {
        if self.hwnd.is_invalid() {
            return;
        }
        if let Some(closed) = self.closing_at {
            if closed.elapsed().as_millis() >= 200 {
                self.close_immediately();
                return;
            }
        }

        let now = Instant::now();
        let dt = now.duration_since(self.last_anim_tick).as_secs_f32().clamp(0.001, 0.04);
        self.last_anim_tick = now;
        let k_fast = 1.0 - (-17.0 * dt).exp();
        let k_med = 1.0 - (-14.5 * dt).exp();

        // Smooth sidebar indicator glide + instantaneous velocity for directional smear
        let target_ind_y = self.active_tab.index() as f32 * 44.0;
        let prev_ind_y = self.sidebar_ind_y;
        self.sidebar_ind_y += (target_ind_y - self.sidebar_ind_y) * k_fast;
        if (self.sidebar_ind_y - target_ind_y).abs() < 0.2 {
            self.sidebar_ind_y = target_ind_y;
            self.sidebar_ind_vel = 0.0;
        } else {
            self.sidebar_ind_vel = (self.sidebar_ind_y - prev_ind_y) / dt;
        }

        // Smooth macOS traffic-light hover glyph fade
        let tgt_th = if self.traffic_hover { 1.0 } else { 0.0 };
        self.traffic_hover_t += (tgt_th - self.traffic_hover_t) * k_fast;
        if (self.traffic_hover_t - tgt_th).abs() < 0.008 {
            self.traffic_hover_t = tgt_th;
        }

        // Smooth kinetic scrolling + vertical scroll velocity for viewport GPU motion blur
        let prev_scroll = self.scroll_y;
        self.scroll_y += (self.target_scroll_y - self.scroll_y) * k_med;
        if (self.scroll_y - self.target_scroll_y).abs() < 0.25 {
            self.scroll_y = self.target_scroll_y;
            self.scroll_vel = 0.0;
        } else {
            self.scroll_vel = (self.scroll_y - prev_scroll) / dt;
        }

        // Smooth toggle switch slides + horizontal velocity
        for (key, val) in self.toggle_anim.iter_mut() {
            let tgt = if read_toggle_bool(cfg, key) { 1.0 } else { 0.0 };
            let prev = *val;
            *val += (tgt - prev) * k_fast;
            if (*val - tgt).abs() < 0.006 {
                *val = tgt;
                self.toggle_vel.remove(key);
            } else {
                self.toggle_vel.insert(key.clone(), (*val - prev) / dt);
            }
        }

        // Smooth segmented control pill slides + horizontal velocity
        for (key, val) in self.seg_anim.iter_mut() {
            let tgt = read_seg_index(cfg, key);
            let prev = *val;
            *val += (tgt - prev) * k_fast;
            if (*val - tgt).abs() < 0.006 {
                *val = tgt;
                self.seg_vel.remove(key);
            } else {
                self.seg_vel.insert(key.clone(), (*val - prev) / dt);
            }
        }

        self.render(gfx, cfg);
    }

    pub fn on_mouse_move(
        &mut self,
        x_px: i32,
        y_px: i32,
        gfx: &GfxContext,
        cfg: &mut TaskbarConfig,
    ) -> (bool, bool) {
        let dx = x_px as f32 / self.dpi_scale;
        let dy = y_px as f32 / self.dpi_scale;

        if let Some((ref id, r, min, max)) = self.dragging_slider.clone() {
            let frac = ((dx - r.x) / r.w.max(1.0)).clamp(0.0, 1.0) as f64;
            let val = min + (max - min) * frac;
            apply_slider_value(cfg, id, val);
            self.render(gfx, cfg);
            return (true, false);
        }

        let surf_w = self.surface.as_ref().map(|s| s.dip_width()).unwrap_or(748.0);
        let traffic_zone = RectF::new(surf_w - 86.0, 14.0, 72.0, 32.0);
        let next_th = traffic_zone.contains(dx, dy);
        let mut anim_trigger = false;
        if next_th != self.traffic_hover {
            self.traffic_hover = next_th;
            self.last_anim_tick = Instant::now();
            anim_trigger = true;
        }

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
        (false, anim_trigger)
    }

    pub fn on_mouse_leave(&mut self, gfx: &GfxContext, cfg: &TaskbarConfig) -> bool {
        let mut anim = false;
        if self.traffic_hover {
            self.traffic_hover = false;
            self.last_anim_tick = Instant::now();
            anim = true;
        }
        if self.hover_idx.is_some() {
            self.hover_idx = None;
            self.render(gfx, cfg);
        }
        anim
    }

    pub fn on_mouse_down(
        &mut self,
        x_px: i32,
        y_px: i32,
        gfx: &GfxContext,
        cfg: &mut TaskbarConfig,
    ) -> (bool, bool) {
        let dx = x_px as f32 / self.dpi_scale;
        let dy = y_px as f32 / self.dpi_scale;
        let Some(act) = self
            .hit_regions
            .iter()
            .rev()
            .find(|r| r.rect.contains(dx, dy))
            .map(|r| r.action.clone())
        else {
            return (false, false);
        };

        let mut changed = false;
        let mut need_anim = false;
        match act {
            SettingsAction::CloseWindow => {
                self.begin_close();
                return (false, true);
            }
            SettingsAction::MinimizeWindow => {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
                }
                return (false, false);
            }
            SettingsAction::ToggleExpandWindow => {
                self.expanded = !self.expanded;
                let w_px = (748.0 * self.dpi_scale).round() as i32;
                let h_px = ((if self.expanded { 664.0 } else { 548.0 }) * self.dpi_scale).round() as i32;
                let mut r = windows::Win32::Foundation::RECT::default();
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowRect(self.hwnd, &mut r);
                    let _ = SetWindowPos(self.hwnd, HWND::default(), r.left, r.top, w_px, h_px, SWP_NOZORDER);
                }
                if let Some(ref mut surf) = self.surface {
                    surf.ensure_size(w_px as u32, h_px as u32, self.dpi_scale);
                }
                self.render(gfx, cfg);
                return (false, true);
            }
            SettingsAction::DragHeader => {
                unsafe {
                    let _ = ReleaseCapture();
                    let _ = PostMessageW(
                        self.hwnd,
                        WM_NCLBUTTONDOWN,
                        WPARAM(HTCAPTION as usize),
                        LPARAM(0),
                    );
                }
                return (false, false);
            }
            SettingsAction::SelectTab(tab) => {
                if self.active_tab != tab {
                    self.active_tab = tab;
                    self.tab_switched_at = Instant::now();
                    self.scroll_y = 0.0;
                    self.target_scroll_y = 0.0;
                    self.hover_idx = None;
                    self.last_anim_tick = Instant::now();
                    need_anim = true;
                }
            }
            SettingsAction::Toggle(id) => {
                let prev = if read_toggle_bool(cfg, &id) { 1.0 } else { 0.0 };
                self.toggle_anim.entry(id.clone()).or_insert(prev);
                apply_toggle(cfg, &id);
                self.last_anim_tick = Instant::now();
                changed = true;
                need_anim = true;
            }
            SettingsAction::ToggleWidgetById(id) => {
                let key = format!("w:{}", id);
                let prev = if read_toggle_bool(cfg, &key) { 1.0 } else { 0.0 };
                self.toggle_anim.entry(key).or_insert(prev);
                if let Some(w) = cfg.widgets.iter_mut().find(|w| w.id == id) {
                    w.is_enabled = !w.is_enabled;
                    changed = true;
                    need_anim = true;
                    self.last_anim_tick = Instant::now();
                }
            }
            SettingsAction::Slider { id, rect, min, max } => {
                let frac = ((dx - rect.x) / rect.w.max(1.0)).clamp(0.0, 1.0) as f64;
                let val = min + (max - min) * frac;
                apply_slider_value(cfg, &id, val);
                self.dragging_slider = Some((id, rect, min, max));
                changed = true;
            }
            SettingsAction::SetPosition(p) => {
                let prev = read_seg_index(cfg, "pos");
                self.seg_anim.entry("pos".into()).or_insert(prev);
                cfg.position = p;
                self.last_anim_tick = Instant::now();
                changed = true;
                need_anim = true;
            }
            SettingsAction::SetWidthMode(wm) => {
                let prev = read_seg_index(cfg, "width");
                self.seg_anim.entry("width".into()).or_insert(prev);
                cfg.width_mode = wm;
                self.last_anim_tick = Instant::now();
                changed = true;
                need_anim = true;
            }
            SettingsAction::SetIndicator(ind) => {
                let prev = read_seg_index(cfg, "ind");
                self.seg_anim.entry("ind".into()).or_insert(prev);
                cfg.active_indicator = ind;
                self.last_anim_tick = Instant::now();
                changed = true;
                need_anim = true;
            }
            SettingsAction::SetLanguage(lang) => {
                let prev = read_seg_index(cfg, "lang");
                self.seg_anim.entry("lang".into()).or_insert(prev);
                cfg.language = lang;
                self.last_anim_tick = Instant::now();
                changed = true;
                need_anim = true;
            }
            SettingsAction::ApplyPreset(name) => {
                cfg.apply_theme_preset(&name);
                self.last_anim_tick = Instant::now();
                changed = true;
                need_anim = true;
            }
            SettingsAction::ResetDefaults => {
                let pins = cfg.pinned_apps.clone();
                let order = cfg.custom_item_order.clone();
                *cfg = TaskbarConfig::default();
                cfg.has_imported_windows_pins = true;
                cfg.pinned_apps = pins;
                cfg.custom_item_order = order;
                self.last_anim_tick = Instant::now();
                changed = true;
                need_anim = true;
            }
        }

        if self.is_open() {
            self.render(gfx, cfg);
        }
        (changed, need_anim)
    }

    pub fn on_mouse_up(&mut self) -> bool {
        let was_drag = self.dragging_slider.is_some();
        self.dragging_slider = None;
        was_drag
    }

    pub fn on_mouse_wheel(&mut self, delta: i32) -> bool {
        if self.max_scroll_y > 0.5 {
            self.target_scroll_y = (self.target_scroll_y - (delta as f32 / 120.0) * 62.0)
                .clamp(0.0, self.max_scroll_y);
            self.last_anim_tick = Instant::now();
            return true;
        }
        false
    }

    fn push_hit(&mut self, rect: RectF, action: SettingsAction) -> bool {
        let idx = self.hit_regions.len();
        self.hit_regions.push(HitRegion { rect, action });
        self.hover_idx == Some(idx)
    }

    fn toggle_val(&mut self, key: &str, cfg: &TaskbarConfig) -> f32 {
        let target = if read_toggle_bool(cfg, key) { 1.0 } else { 0.0 };
        *self.toggle_anim.entry(key.to_string()).or_insert(target)
    }

    fn seg_val(&mut self, key: &str, cfg: &TaskbarConfig) -> f32 {
        let target = read_seg_index(cfg, key);
        *self.seg_anim.entry(key.to_string()).or_insert(target)
    }

    pub fn render(&mut self, gfx: &GfxContext, cfg: &TaskbarConfig) {
        let Some(surf) = self.surface.take() else {
            return;
        };
        let dc = surf.dc.clone();
        let mp = MattePalette::new(&cfg.font_family_name);
        let w = surf.dip_width();
        let h = surf.dip_height();

        // Smooth Window Open / Close Animation + Velocity-Driven GPU Directional Motion Blur
        let (win_op, win_y_off, win_blur_raw) = if let Some(closed) = self.closing_at {
            let t = (closed.elapsed().as_secs_f32() / 0.195).clamp(0.0, 1.0);
            let e = ease_out_quart(t);
            let vel = if t < 0.85 { 4.0 * (1.0 - t).powi(3) } else { 0.0 };
            (1.0 - e, e * 14.0, (vel * 1.15).min(3.9))
        } else {
            let t = (self.opened_at.elapsed().as_secs_f32() / 0.265).clamp(0.0, 1.0);
            let e = ease_out_quart(t);
            let vel = if t < 0.78 { 4.0 * (1.0 - t).powi(3) } else { 0.0 };
            (e, (1.0 - e) * 18.0, (vel * 1.25).min(4.3))
        };
        let win_blur = if cfg.enable_motion_blur { win_blur_raw } else { 0.0 };

        // Smooth Tab Content Transition + Viewport-Isolated GPU Motion Blur
        let tab_raw_t = (self.tab_switched_at.elapsed().as_secs_f32() / 0.255).clamp(0.0, 1.0);
        let tab_t = ease_out_quart(tab_raw_t);
        let tab_op = (tab_t * win_op).clamp(0.0, 1.0);
        let tab_y_off = (1.0 - tab_t) * 18.0;
        let tab_blur = if cfg.enable_motion_blur && tab_raw_t < 0.78 {
            (4.0 * (1.0 - tab_raw_t).powi(3) * 0.95).min(3.4)
        } else {
            0.0
        };
        let scroll_blur = if cfg.enable_motion_blur {
            (self.scroll_vel.abs() * 0.0042).min(2.6)
        } else {
            0.0
        };
        let content_blur = tab_blur.max(scroll_blur);

        let pad = 8.0;
        let outer = RectF::new(pad, pad + win_y_off, w - pad * 2.0, h - pad * 2.0);
        let side_w = 192.0;
        let side = RectF::new(outer.x, outer.y, side_w, outer.h);
        let cx = side.x + side_w + 26.0;
        let cw_full = outer.x + outer.w - cx - 24.0;
        let view = RectF::new(cx, outer.y + 74.0, cw_full, outer.h - 90.0);
        let cw = view.w - 10.0;

        self.hit_regions.clear();

        // When window chrome is settled and right viewport is switching tabs or fast-scrolling,
        // use 2-pass Subregion GPU DirectionalBlur so sidebar & traffic lights remain 100% razor-sharp!
        let use_subregion_blur = win_blur <= 0.14 && content_blur > 0.14 && surf.begin_subregion_blur();
        let mut total_h_cached = 0.0f32;
        if use_subregion_blur {
            let mut y = view.y - self.scroll_y + tab_y_off;
            let start_y = y;
            match self.active_tab {
                SettingsTab::General => self.render_general(&dc, gfx, &mp, cfg, view.x, &mut y, cw, tab_op),
                SettingsTab::Appearance => self.render_appearance(&dc, gfx, &mp, cfg, view.x, &mut y, cw, tab_op),
                SettingsTab::ControlCenter => self.render_control_center_tab(&dc, gfx, &mp, cfg, view.x, &mut y, cw, tab_op),
                SettingsTab::System => self.render_system(&dc, gfx, &mp, cfg, view.x, &mut y, cw, tab_op),
            }
            total_h_cached = y - start_y + 14.0;
            self.max_scroll_y = (total_h_cached - view.h).max(0.0);
            self.target_scroll_y = self.target_scroll_y.clamp(0.0, self.max_scroll_y);
            self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll_y);
            surf.finish_subregion_to_backbuffer();
        } else {
            surf.begin_draw_blurred(win_blur, 90.0);
        }

        for i in (1..=3).rev() {
            let ex = i as f32 * 2.5;
            fill_rounded_rect(
                &dc,
                RectF::new(outer.x - ex * 0.5, outer.y + ex * 0.4, outer.w + ex, outer.h + ex),
                16.0 + ex * 0.4,
                Rgba::new(0.0, 0.0, 0.0, 0.14 * (4 - i) as f32 / 3.0 * win_op),
            );
        }

        // Full-Matte Obsidian Black -> Dark Charcoal Gradient (100% opaque when settled)
        fill_linear_gradient_rounded(
            &dc,
            outer,
            16.0,
            (outer.x, outer.y),
            (outer.x + outer.w * 0.65, outer.y + outer.h),
            &[
                (0.0, Rgba::from_u8(12, 13, 16, (255.0 * win_op) as u8)),
                (0.52, Rgba::from_u8(19, 21, 26, (255.0 * win_op) as u8)),
                (1.0, Rgba::from_u8(28, 31, 37, (255.0 * win_op) as u8)),
            ],
        );

        // Left Sidebar — Deeper Matte Obsidian Gradient
        fill_linear_gradient_rounded(
            &dc,
            side,
            16.0,
            (side.x, side.y),
            (side.x, side.y + side.h),
            &[
                (0.0, Rgba::from_u8(9, 10, 13, (255.0 * win_op) as u8)),
                (1.0, Rgba::from_u8(15, 17, 21, (255.0 * win_op) as u8)),
            ],
        );
        fill_rounded_rect(
            &dc,
            RectF::new(side.x + side.w - 16.0, side.y + 1.0, 16.0, side.h - 2.0),
            0.0,
            Rgba::from_u8(12, 13, 17, (255.0 * win_op) as u8),
        );
        fill_rounded_rect(
            &dc,
            RectF::new(side.x + side.w - 1.0, side.y + 1.0, 1.0, side.h - 2.0),
            0.0,
            Rgba::from_u8(255, 255, 255, (18.0 * win_op) as u8),
        );

        stroke_rounded_rect(
            &dc,
            outer.inset(0.5),
            15.5,
            Rgba::from_u8(255, 255, 255, (28.0 * win_op) as u8),
            1.0,
        );

        // Draggable header bar (excluding top-right macOS traffic lights)
        self.push_hit(
            RectF::new(outer.x, outer.y, outer.w - 92.0, 52.0),
            SettingsAction::DragHeader,
        );

        // Minimal Sidebar Brand Header
        draw_text(
            &dc,
            gfx,
            "NovaBar",
            RectF::new(side.x + 20.0, side.y + 18.0, 96.0, 26.0),
            mp.text.scale_alpha(win_op),
            &mp.font,
            17.5,
            Weight::Bold,
            HAlign::Left,
            VAlign::Center,
            false,
        );
        let ver_r = RectF::new(side.x + 114.0, side.y + 22.0, 42.0, 18.0);
        fill_rounded_rect(&dc, ver_r, 9.0, Rgba::from_u8(255, 255, 255, (16.0 * win_op) as u8));
        draw_text(
            &dc,
            gfx,
            "v2.5",
            ver_r,
            mp.subtext.scale_alpha(win_op),
            &mp.font,
            10.0,
            Weight::SemiBold,
            HAlign::Center,
            VAlign::Center,
            false,
        );

        // Authentic macOS Traffic-Light Window Controls in Top-Right (Green Expand, Yellow Minimize, Red Close)
        let tl_y = outer.y + 25.0;
        let close_cx = outer.x + outer.w - 22.0;
        let min_cx = close_cx - 21.0;
        let exp_cx = min_cx - 21.0;
        let glyph_op = self.traffic_hover_t * win_op;

        let traffic_btns = [
            (
                exp_cx,
                Rgba::from_u8(40, 200, 64, (255.0 * win_op) as u8),
                Rgba::from_u8(16, 100, 28, (220.0 * glyph_op) as u8),
                if self.expanded { "−" } else { "+" },
                SettingsAction::ToggleExpandWindow,
            ),
            (
                min_cx,
                Rgba::from_u8(254, 188, 46, (255.0 * win_op) as u8),
                Rgba::from_u8(130, 86, 8, (220.0 * glyph_op) as u8),
                "–",
                SettingsAction::MinimizeWindow,
            ),
            (
                close_cx,
                Rgba::from_u8(255, 95, 87, (255.0 * win_op) as u8),
                Rgba::from_u8(120, 18, 14, (220.0 * glyph_op) as u8),
                "×",
                SettingsAction::CloseWindow,
            ),
        ];
        for (cx_dot, col, sym_col, sym, act) in traffic_btns {
            let hit_r = RectF::new(cx_dot - 8.5, tl_y - 8.5, 17.0, 17.0);
            let hov = self.push_hit(hit_r, act);
            let r = if hov { 6.6 } else { 6.1 };
            fill_circle(&dc, cx_dot, tl_y, r + 0.6, Rgba::new(0.0, 0.0, 0.0, 0.25 * win_op));
            fill_circle(&dc, cx_dot, tl_y, r, col);
            if glyph_op > 0.02 {
                draw_text(
                    &dc,
                    gfx,
                    sym,
                    RectF::new(cx_dot - 6.0, tl_y - 7.5, 12.0, 14.0),
                    sym_col,
                    &mp.font,
                    11.0,
                    Weight::Bold,
                    HAlign::Center,
                    VAlign::Center,
                    false,
                );
            }
        }

        // Smoothly Gliding Active Sidebar Highlight Pill + Vertical Motion Blur Trail
        let active_pill = RectF::new(side.x + 12.0, side.y + 68.0 + self.sidebar_ind_y, side_w - 24.0, 38.0);
        if cfg.enable_motion_blur && self.sidebar_ind_vel.abs() > 25.0 {
            let trail = (-self.sidebar_ind_vel * 0.014).clamp(-12.0, 12.0);
            let s = (trail.abs() / 7.0).clamp(0.2, 1.0);
            for &(frac, am) in &[(1.0f32, 0.16f32), (0.52f32, 0.30f32)] {
                let tr = RectF::new(active_pill.x, active_pill.y + trail * frac, active_pill.w, active_pill.h);
                fill_rounded_rect(&dc, tr, 10.0, Rgba::from_u8(38, 42, 50, (255.0 * am * s * win_op) as u8));
                fill_rounded_rect(
                    &dc,
                    RectF::new(tr.x + 3.0, tr.y + 10.0, 3.0, tr.h - 20.0),
                    1.5,
                    mp.platinum.scale_alpha(am * s * win_op),
                );
            }
        }
        fill_linear_gradient_rounded(
            &dc,
            active_pill,
            10.0,
            (active_pill.x, active_pill.y),
            (active_pill.x + active_pill.w, active_pill.y),
            &[
                (0.0, Rgba::from_u8(38, 42, 50, (255.0 * win_op) as u8)),
                (1.0, Rgba::from_u8(30, 33, 40, (255.0 * win_op) as u8)),
            ],
        );
        stroke_rounded_rect(
            &dc,
            active_pill.inset(0.5),
            9.5,
            Rgba::from_u8(255, 255, 255, (28.0 * win_op) as u8),
            1.0,
        );
        fill_rounded_rect(
            &dc,
            RectF::new(active_pill.x + 3.0, active_pill.y + 10.0, 3.0, active_pill.h - 20.0),
            1.5,
            mp.platinum.scale_alpha(win_op),
        );

        let tr = cfg.is_tr();
        let tabs = [
            (SettingsTab::General, "\u{E713}", t(tr, "General", "Genel")),
            (SettingsTab::Appearance, "\u{E790}", t(tr, "Appearance", "Görünüm")),
            (SettingsTab::ControlCenter, "\u{E9E9}", t(tr, "Control Center", "Kontrol Merkezi")),
            (SettingsTab::System, "\u{E765}", t(tr, "System", "Sistem")),
        ];
        for (i, (tab, glyph, label)) in tabs.into_iter().enumerate() {
            let tr = RectF::new(side.x + 12.0, side.y + 68.0 + i as f32 * 44.0, side_w - 24.0, 38.0);
            let active = self.active_tab == tab;
            let hov = self.push_hit(tr, SettingsAction::SelectTab(tab));
            if !active && hov {
                fill_rounded_rect(&dc, tr, 10.0, Rgba::from_u8(255, 255, 255, (11.0 * win_op) as u8));
            }
            let fg = if active { mp.text } else { mp.subtext }.scale_alpha(win_op);
            draw_glyph(&dc, gfx, glyph, RectF::new(tr.x + 12.0, tr.y, 20.0, tr.h), fg, 13.5);
            draw_text(
                &dc,
                gfx,
                label,
                RectF::new(tr.x + 39.0, tr.y, tr.w - 46.0, tr.h),
                fg,
                &mp.font,
                12.8,
                if active { Weight::SemiBold } else { Weight::Normal },
                HAlign::Left,
                VAlign::Center,
                false,
            );
        }

        draw_text(
            &dc,
            gfx,
            "Native Rust • Direct2D",
            RectF::new(side.x + 20.0, side.y + side.h - 32.0, side_w - 32.0, 18.0),
            Rgba::from_u8(94, 102, 116, (255.0 * win_op) as u8),
            &mp.font,
            10.2,
            Weight::Normal,
            HAlign::Left,
            VAlign::Center,
            false,
        );

        // Right Content Area Header (with smooth tab fade)
        let (title, subtitle) = match self.active_tab {
            SettingsTab::General => (
                t(tr, "General", "Genel"),
                t(tr, "Language, dock position, auto-hide and core behavior", "Dil, dock konumu, otomatik gizleme ve temel davranışlar"),
            ),
            SettingsTab::Appearance => (
                t(tr, "Appearance", "Görünüm"),
                t(tr, "Dock theme, glass effect, motion and clock style", "Dock teması, cam efekti, hareket ve saat biçimi"),
            ),
            SettingsTab::ControlCenter => (
                t(tr, "Control Center", "Kontrol Merkezi"),
                t(tr, "Control panel modules and dock utility icons", "Kontrol paneli modülleri ve dock simgeleri"),
            ),
            SettingsTab::System => (
                t(tr, "System", "Sistem"),
                t(tr, "Shortcuts and default settings", "Kısayollar ve varsayılan ayarlar"),
            ),
        };
        draw_text(&dc, gfx, title, RectF::new(cx, outer.y + 18.0, cw_full - 80.0, 26.0), mp.text.scale_alpha(tab_op), &mp.font, 18.5, Weight::Bold, HAlign::Left, VAlign::Center, false);
        draw_text(&dc, gfx, subtitle, RectF::new(cx, outer.y + 44.0, cw_full - 24.0, 18.0), mp.subtext.scale_alpha(tab_op), &mp.font, 11.2, Weight::Normal, HAlign::Left, VAlign::Center, false);

        let total_h = if use_subregion_blur {
            surf.composite_subregion_blur(view, content_blur, 90.0);
            total_h_cached
        } else {
            unsafe {
                dc.PushAxisAlignedClip(&view.to_d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }
            let mut y = view.y - self.scroll_y + tab_y_off;
            let start_y = y;

            match self.active_tab {
                SettingsTab::General => self.render_general(&dc, gfx, &mp, cfg, view.x, &mut y, cw, tab_op),
                SettingsTab::Appearance => self.render_appearance(&dc, gfx, &mp, cfg, view.x, &mut y, cw, tab_op),
                SettingsTab::ControlCenter => self.render_control_center_tab(&dc, gfx, &mp, cfg, view.x, &mut y, cw, tab_op),
                SettingsTab::System => self.render_system(&dc, gfx, &mp, cfg, view.x, &mut y, cw, tab_op),
            }

            let th = y - start_y + 14.0;
            self.max_scroll_y = (th - view.h).max(0.0);
            self.target_scroll_y = self.target_scroll_y.clamp(0.0, self.max_scroll_y);
            self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll_y);

            unsafe {
                dc.PopAxisAlignedClip();
            }
            th
        };

        if self.max_scroll_y > 0.5 {
            draw_thin_scrollbar(
                &dc,
                RectF::new(view.x + view.w - 6.0, view.y + 2.0, 5.0, view.h - 4.0),
                total_h,
                view.h,
                self.scroll_y,
                0.85 * win_op,
            );
        }

        surf.end_draw(gfx);
        self.surface = Some(surf);
    }

    // ─── TAB 1: GENEL ──────────────────────────────────────────────────────────
    #[allow(clippy::too_many_arguments)]
    fn render_general(
        &mut self,
        dc: &ID2D1DeviceContext,
        gfx: &GfxContext,
        mp: &MattePalette,
        cfg: &TaskbarConfig,
        x: f32,
        y: &mut f32,
        w: f32,
        op: f32,
    ) {
        let tr = cfg.is_tr();
        self.draw_section_label(dc, gfx, mp, x, y, w, t(tr, "LANGUAGE & STARTUP", "DİL VE BAŞLANGIÇ"), op);
        draw_matte_group_card(dc, RectF::new(x, *y, w, 52.0 + 50.0 * 3.0), mp, op);
        self.draw_group_segmented(
            dc, gfx, mp, cfg, x, y, w, t(tr, "Language", "Dil"), "lang",
            &[
                ("English", !tr, SettingsAction::SetLanguage("en".to_string())),
                ("Türkçe", tr, SettingsAction::SetLanguage("tr".to_string())),
            ],
            true, op,
        );
        self.draw_group_toggle(dc, gfx, mp, cfg, x, y, w, t(tr, "Launch at Windows Startup", "Windows Başlangıcında Çalıştır"), t(tr, "Starts automatically when Windows signs in", "Windows oturumu açıldığında otomatik başlar"), "RunAtStartup", true, op);
        self.draw_group_toggle(dc, gfx, mp, cfg, x, y, w, t(tr, "Show on All Monitors", "Tüm Monitörlerde Göster"), t(tr, "Independent dock on every connected display", "Çoklu monitörde her ekranda bağımsız dock"), "ShowOnAllMonitors", true, op);
        self.draw_group_toggle(dc, gfx, mp, cfg, x, y, w, t(tr, "Hide in Fullscreen", "Tam Ekranda Gizle"), t(tr, "Automatically hides during fullscreen games and videos", "Tam ekran oyun ve videolarda otomatik gizlenir"), "HideOnFullscreen", false, op);
        *y += 18.0;

        self.draw_section_label(dc, gfx, mp, x, y, w, t(tr, "POSITION & SIZE", "KONUM VE BOYUT"), op);
        draw_matte_group_card(dc, RectF::new(x, *y, w, 52.0 + 52.0 + 62.0), mp, op);
        self.draw_group_segmented(
            dc, gfx, mp, cfg, x, y, w, t(tr, "Dock Position", "Dock Konumu"), "pos",
            &[
                (t(tr, "Bottom", "Alt"), cfg.position == BarPosition::Bottom, SettingsAction::SetPosition(BarPosition::Bottom)),
                (t(tr, "Top", "Üst"), cfg.position == BarPosition::Top, SettingsAction::SetPosition(BarPosition::Top)),
            ],
            true, op,
        );
        self.draw_group_segmented(
            dc, gfx, mp, cfg, x, y, w, t(tr, "Width Mode", "Genişlik Modu"), "width",
            &[
                (t(tr, "Auto Fit", "Otomatik"), cfg.width_mode != BarWidthMode::FullWidth, SettingsAction::SetWidthMode(BarWidthMode::AutoFit)),
                (t(tr, "Full Width", "Tam Genişlik"), cfg.width_mode == BarWidthMode::FullWidth, SettingsAction::SetWidthMode(BarWidthMode::FullWidth)),
            ],
            true, op,
        );
        self.draw_group_slider(dc, gfx, mp, x, y, w, t(tr, "Dock Size", "Dock Boyutu"), &format!("{:.0} px", cfg.bar_height), "BarHeight", cfg.bar_height, 38.0, 64.0, false, op);
        *y += 18.0;

        self.draw_section_label(dc, gfx, mp, x, y, w, t(tr, "AUTO-HIDE & FEATURES", "OTOMATİK GİZLEME VE EKSTRALAR"), op);
        let auto_rows_h = if cfg.auto_hide { 50.0 + 62.0 + 50.0 * 4.0 } else { 50.0 * 5.0 };
        draw_matte_group_card(dc, RectF::new(x, *y, w, auto_rows_h), mp, op);
        self.draw_group_toggle(dc, gfx, mp, cfg, x, y, w, t(tr, "Auto-Hide (Bottom Indicator)", "Otomatik Gizle (Alt Çizgi)"), t(tr, "Reveals only when the cursor reaches the centered indicator", "Fare yalnızca ortadaki alt çizgiye gelince açılır"), "AutoHide", true, op);
        if cfg.auto_hide {
            self.draw_group_slider(dc, gfx, mp, x, y, w, t(tr, "Indicator Width", "Alt Çizgi Genişliği"), &format!("{:.0} px", cfg.home_indicator_width), "HomeIndicatorWidth", cfg.home_indicator_width, 80.0, 240.0, true, op);
        }
        self.draw_group_toggle(dc, gfx, mp, cfg, x, y, w, t(tr, "Live Window Previews", "Canlı Pencere Önizleme"), t(tr, "Shows live window thumbnails when hovering dock icons", "Açık uygulama simgesi üzerinde canlı önizleme kartı"), "EnableWindowPreviews", true, op);
        self.draw_group_toggle(dc, gfx, mp, cfg, x, y, w, t(tr, "Quick Search (Win+Alt+Space)", "Hızlı Arama (Win+Alt+Space)"), t(tr, "Spotlight launcher (automatically disabled in fullscreen games)", "Spotlight arama çubuğu (tam ekran oyunlarda otomatik kapanır)"), "EnableSpotlight", true, op);
        self.draw_group_toggle(dc, gfx, mp, cfg, x, y, w, t(tr, "Window Slide & Fade Animation", "Pencere Kayma ve Solma Animasyonu"), t(tr, "Smooth slide and fade when minimizing or restoring windows", "Küçültme ve açılışta yumuşak kayma ve solma efekti"), "EnableWindowGenieAnimation", true, op);
        self.draw_group_toggle(dc, gfx, mp, cfg, x, y, w, t(tr, "Floating Media Panel", "Sağ Medya Paneli"), t(tr, "Shows playing media in a separate panel beside the dock", "Çalan müziği dock sağında ayrı cam panelde gösterir"), "ShowFloatingMediaPanel", false, op);
    }

    // ─── TAB 2: APPEARANCE ─────────────────────────────────────────────────────
    #[allow(clippy::too_many_arguments)]
    fn render_appearance(
        &mut self,
        dc: &ID2D1DeviceContext,
        gfx: &GfxContext,
        mp: &MattePalette,
        cfg: &TaskbarConfig,
        x: f32,
        y: &mut f32,
        w: f32,
        op: f32,
    ) {
        let tr = cfg.is_tr();
        self.draw_section_label(dc, gfx, mp, x, y, w, t(tr, "DOCK THEME", "DOCK TEMASI"), op);

        // Two curated Dock theme cards with live miniature Dock previews
        let col_w = (w - 12.0) * 0.5;
        let themes = [
            (
                "Liquid Glass",
                t(tr, "Subtle translucent glass sheen", "Yumuşak saydam cam yansıması"),
                true,
                Rgba::from_u8(24, 34, 52, (235.0 * op) as u8),
                Rgba::from_u8(88, 166, 255, (255.0 * op) as u8),
            ),
            (
                "Soft Dark",
                t(tr, "Matte obsidian-charcoal gradient", "Siyah-kömür mat gradyan (Ayarlar teması)"),
                false,
                Rgba::from_u8(19, 21, 26, (255.0 * op) as u8),
                Rgba::from_u8(226, 231, 239, (255.0 * op) as u8),
            ),
        ];

        for (i, (name, desc, is_glass, dock_col, accent_col)) in themes.iter().enumerate() {
            let card = RectF::new(x + i as f32 * (col_w + 12.0), *y, col_w, 108.0);
            let active = cfg.active_theme_preset.eq_ignore_ascii_case(name);
            let hov = self.push_hit(card, SettingsAction::ApplyPreset((*name).to_string()));

            fill_linear_gradient_rounded(
                dc,
                card,
                13.0,
                (card.x, card.y),
                (card.x, card.y + card.h),
                &[
                    (0.0, if active { Rgba::from_u8(36, 40, 48, (255.0 * op) as u8) } else if hov { Rgba::from_u8(30, 33, 40, (255.0 * op) as u8) } else { mp.card_top.scale_alpha(op) }),
                    (1.0, if active { Rgba::from_u8(28, 32, 39, (255.0 * op) as u8) } else { mp.card_bot.scale_alpha(op) }),
                ],
            );
            stroke_rounded_rect(
                dc,
                card.inset(0.5),
                12.5,
                if active { mp.platinum.scale_alpha(0.85 * op) } else { mp.card_border.scale_alpha(op) },
                if active { 1.4 } else { 1.0 },
            );

            // Miniature desktop + dock visual preview inside card
            let prev = RectF::new(card.x + 12.0, card.y + 12.0, card.w - 24.0, 46.0);
            let prev_stops = if *is_glass {
                [
                    (0.0, Rgba::from_u8(16, 26, 46, (255.0 * op) as u8)),
                    (1.0, Rgba::from_u8(26, 42, 68, (255.0 * op) as u8)),
                ]
            } else {
                [
                    (0.0, Rgba::from_u8(10, 11, 14, (255.0 * op) as u8)),
                    (1.0, Rgba::from_u8(18, 20, 25, (255.0 * op) as u8)),
                ]
            };
            fill_linear_gradient_rounded(
                dc,
                prev,
                9.0,
                (prev.x, prev.y),
                (prev.x + prev.w, prev.y + prev.h),
                &prev_stops,
            );
            // Mini dock bar inside preview
            let mdock = RectF::new(prev.x + 18.0, prev.y + 17.0, prev.w - 36.0, 20.0);
            fill_rounded_rect(dc, mdock, 7.0, *dock_col);
            if *is_glass {
                fill_linear_gradient_rounded(
                    dc,
                    RectF::new(mdock.x + 1.0, mdock.y + 1.0, mdock.w - 2.0, 9.0),
                    6.0,
                    (mdock.x, mdock.y),
                    (mdock.x, mdock.y + 9.0),
                    &[
                        (0.0, Rgba::new(1.0, 1.0, 1.0, 0.16 * op)),
                        (1.0, Rgba::new(1.0, 1.0, 1.0, 0.0)),
                    ],
                );
            }
            stroke_rounded_rect(
                dc,
                mdock.inset(0.5),
                6.5,
                Rgba::new(1.0, 1.0, 1.0, if *is_glass { 0.34 } else { 0.16 } * op),
                0.8,
            );
            // Tiny app dots inside mini dock
            let dot_start = mdock.x + (mdock.w - 58.0) * 0.5;
            for d in 0..4 {
                let c = if d == 1 { *accent_col } else { Rgba::new(1.0, 1.0, 1.0, 0.55 * op) };
                fill_rounded_rect(dc, RectF::new(dot_start + d as f32 * 16.0, mdock.y + 5.0, 10.0, 10.0), 3.0, c);
            }

            draw_text(dc, gfx, name, RectF::new(card.x + 14.0, card.y + 64.0, card.w - 46.0, 18.0), mp.text.scale_alpha(op), &mp.font, 12.6, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
            draw_text(dc, gfx, desc, RectF::new(card.x + 14.0, card.y + 82.0, card.w - 28.0, 16.0), mp.subtext.scale_alpha(op), &mp.font, 10.2, Weight::Normal, HAlign::Left, VAlign::Center, false);

            if active {
                fill_circle(dc, card.x + card.w - 20.0, card.y + 73.0, 7.0, mp.platinum.scale_alpha(op));
                draw_glyph(dc, gfx, "\u{E73E}", RectF::new(card.x + card.w - 27.0, card.y + 66.0, 14.0, 14.0), mp.knob_dark.scale_alpha(op), 8.5);
            }
        }
        *y += 124.0;

        self.draw_section_label(dc, gfx, mp, x, y, w, t(tr, "GLASS & OPACITY", "CAM VE ŞEFFAFLIK"), op);
        draw_matte_group_card(dc, RectF::new(x, *y, w, 50.0 + 62.0 + 62.0), mp, op);
        self.draw_group_toggle(dc, gfx, mp, cfg, x, y, w, t(tr, "Liquid Glass Sheen", "Liquid Glass Cam Parlaklığı"), t(tr, "Subtle glass highlight on dock and flyout panels", "Dock ve açılır panellerde yumuşak cam yansıması"), "EnableLiquidGlass", true, op);
        self.draw_group_slider(dc, gfx, mp, x, y, w, t(tr, "Background Opacity", "Arka Plan Opaklığı"), &format!("{:.0}%", cfg.background_opacity * 100.0), "BackgroundOpacity", cfg.background_opacity, 0.30, 0.98, true, op);
        self.draw_group_slider(dc, gfx, mp, x, y, w, t(tr, "Corner Radius", "Köşe Yuvarlaklığı"), &format!("{:.0} px", cfg.corner_radius), "CornerRadius", cfg.corner_radius, 0.0, 24.0, false, op);
        *y += 18.0;

        self.draw_section_label(dc, gfx, mp, x, y, w, t(tr, "ICONS, MOTION & CLOCK", "SİMGE, HAREKET VE SAAT"), op);
        draw_matte_group_card(dc, RectF::new(x, *y, w, 52.0 + 50.0 * 4.0), mp, op);
        self.draw_group_segmented(
            dc, gfx, mp, cfg, x, y, w, t(tr, "Active App Indicator", "Aktif Uygulama Göstergesi"), "ind",
            &[
                (t(tr, "Pill", "Hap"), cfg.active_indicator == IndicatorStyle::Pill, SettingsAction::SetIndicator(IndicatorStyle::Pill)),
                (t(tr, "Line", "Çizgi"), cfg.active_indicator == IndicatorStyle::Underline, SettingsAction::SetIndicator(IndicatorStyle::Underline)),
                (t(tr, "Dot", "Nokta"), cfg.active_indicator == IndicatorStyle::Dot, SettingsAction::SetIndicator(IndicatorStyle::Dot)),
            ],
            true, op,
        );
        self.draw_group_toggle(dc, gfx, mp, cfg, x, y, w, t(tr, "Hover Scale Effect", "Hover Büyüme Efekti"), t(tr, "Smoothly enlarges dock icons under the cursor", "Fare simge üzerine gelince akıcı olarak büyür"), "HoverScaleAnimation", true, op);
        self.draw_group_toggle(dc, gfx, mp, cfg, x, y, w, t(tr, "Motion Blur", "Hareket Bulanıklığı (Motion Blur)"), t(tr, "Directional GPU blur during fast transitions", "Hızlı animasyon ve geçişlerde sinematik yönlü bulanıklık"), "EnableMotionBlur", true, op);
        self.draw_group_toggle(dc, gfx, mp, cfg, x, y, w, t(tr, "Show Date on Clock", "Saatte Tarihi Göster"), t(tr, "Displays date line below the clock", "Saat altında tarih satırı görünür"), "ShowDate", true, op);
        self.draw_group_toggle(dc, gfx, mp, cfg, x, y, w, t(tr, "Show Seconds", "Saniyeyi Göster"), t(tr, "Displays live seconds on the dock clock", "Saat üzerinde canlı saniye gösterimi"), "ShowSeconds", false, op);
    }

    // ─── TAB 3: CONTROL CENTER ─────────────────────────────────────────────────
    #[allow(clippy::too_many_arguments)]
    fn render_control_center_tab(
        &mut self,
        dc: &ID2D1DeviceContext,
        gfx: &GfxContext,
        mp: &MattePalette,
        cfg: &TaskbarConfig,
        x: f32,
        y: &mut f32,
        w: f32,
        op: f32,
    ) {
        let tr = cfg.is_tr();
        self.draw_section_label(dc, gfx, mp, x, y, w, t(tr, "CONTROL CENTER MODULES", "KONTROL MERKEZİ MODÜLLERİ"), op);
        draw_matte_group_card(dc, RectF::new(x, *y, w, 50.0 * 6.0), mp, op);
        self.draw_group_toggle(dc, gfx, mp, cfg, x, y, w, t(tr, "Wi-Fi & Bluetooth Cards", "Wi-Fi ve Bluetooth Kartları"), t(tr, "Quick wireless toggle tiles", "Hızlı kablosuz bağlantı kontrolleri"), "CcShowConnectivity", true, op);
        self.draw_group_toggle(dc, gfx, mp, cfg, x, y, w, t(tr, "Quick Actions", "Hızlı Eylemler"), t(tr, "Dark Mode, Keep Awake, Screenshot, Lock", "Koyu Tema, Uyanık Tut, Ekran Al, Kilitle"), "CcShowQuickActions", true, op);
        self.draw_group_toggle(dc, gfx, mp, cfg, x, y, w, t(tr, "Monitor Brightness", "Monitör Parlaklığı"), t(tr, "Hardware DDC/CI brightness slider", "Donanım DDC/CI parlaklık kaydırıcısı"), "CcShowBrightness", true, op);
        self.draw_group_toggle(dc, gfx, mp, cfg, x, y, w, t(tr, "Master Volume", "Ses Düzeyi"), t(tr, "Main volume slider and mute button", "Ana ses çubuğu ve sessize alma"), "CcShowVolume", true, op);
        self.draw_group_toggle(dc, gfx, mp, cfg, x, y, w, t(tr, "Now Playing Card", "Çalınan Medya Kartı"), t(tr, "Album art and playback controls", "Albüm kapağı ve müzik kontrolleri"), "CcShowMedia", true, op);
        self.draw_group_toggle(dc, gfx, mp, cfg, x, y, w, t(tr, "Live CPU & RAM", "Canlı CPU ve RAM"), t(tr, "Real-time system resource monitor", "Anlık sistem kaynak göstergesi"), "CcShowSystemStats", false, op);
        *y += 18.0;

        self.draw_section_label(dc, gfx, mp, x, y, w, t(tr, "DOCK UTILITY ICONS", "DOCK SAĞ ARAÇ SİMGELERİ"), op);
        let widget_list = [
            (widget_ids::SYSTEM_TRAY, t(tr, "Background Apps (^)", "Arka Plan Uygulamaları (^)"), t(tr, "Hidden system tray icons", "Gizli sistem tepsisi simgeleri")),
            (widget_ids::SYSTEM_VOLUME, t(tr, "Volume Icon", "Ses Simgesi"), t(tr, "Volume mixer and audio device selector", "Hızlı ses, uygulama mikseri ve cihaz seçimi")),
            (widget_ids::NETWORK_STATUS, t(tr, "Network Icon", "Ağ Simgesi"), t(tr, "Ethernet and Wi-Fi status panel", "Ethernet ve Wi-Fi durum paneli")),
            (widget_ids::CONTROL_CENTER, t(tr, "Control Center Icon", "Kontrol Merkezi Simgesi"), t(tr, "Quick system control panel", "Hızlı sistem kontrol paneli")),
            (widget_ids::CLOCK, t(tr, "Clock & Calendar", "Saat ve Takvim"), t(tr, "Clock, calendar and focus timer", "Saat, takvim ve Pomodoro")),
            (widget_ids::SHOW_DESKTOP, t(tr, "Show Desktop", "Masaüstünü Göster"), t(tr, "Slim desktop peek strip on the right edge", "Sağ kenardaki ince masaüstü çubuğu")),
        ];
        draw_matte_group_card(dc, RectF::new(x, *y, w, 50.0 * widget_list.len() as f32), mp, op);
        for (i, (wid, title, sub)) in widget_list.iter().enumerate() {
            let key = format!("w:{}", wid);
            let anim = self.toggle_val(&key, cfg);
            let vel = if cfg.enable_motion_blur {
                self.toggle_vel.get(&key).copied().unwrap_or(0.0)
            } else {
                0.0
            };
            self.draw_group_action_toggle(
                dc, gfx, mp, x, y, w, title, sub,
                SettingsAction::ToggleWidgetById((*wid).to_string()),
                anim,
                vel,
                i + 1 < widget_list.len(),
                op,
            );
        }
    }

    // ─── TAB 4: SYSTEM ─────────────────────────────────────────────────────────
    #[allow(clippy::too_many_arguments)]
    fn render_system(
        &mut self,
        dc: &ID2D1DeviceContext,
        gfx: &GfxContext,
        mp: &MattePalette,
        cfg: &TaskbarConfig,
        x: f32,
        y: &mut f32,
        w: f32,
        op: f32,
    ) {
        let tr = cfg.is_tr();
        self.draw_section_label(dc, gfx, mp, x, y, w, t(tr, "SHORTCUTS", "KISAYOLLAR"), op);
        draw_matte_group_card(dc, RectF::new(x, *y, w, 46.0 * cfg.hotkeys.len().max(1) as f32), mp, op);
        for (i, hk) in cfg.hotkeys.iter().enumerate() {
            let row = RectF::new(x, *y, w, 46.0);
            let label = match hk.action.as_str() {
                "Spotlight" => t(tr, "Quick Search (Spotlight)", "Hızlı Arama (Spotlight)"),
                "ToggleBar" => t(tr, "Show / Hide NovaBar", "NovaBar Göster / Gizle"),
                "OpenSettings" => t(tr, "Open NovaBar Settings", "NovaBar Ayarlarını Aç"),
                "RestoreWindowsTaskbar" => t(tr, "Exit NovaBar (Restore Windows Taskbar)", "NovaBar'dan Çık (Windows Çubuğuna Dön)"),
                other => other,
            };
            draw_text(dc, gfx, label, RectF::new(row.x + 16.0, row.y, row.w - 154.0, row.h), mp.text.scale_alpha(op), &mp.font, 12.2, Weight::Normal, HAlign::Left, VAlign::Center, false);
            let kchip = RectF::new(row.x + row.w - 134.0, row.y + 11.0, 118.0, 24.0);
            fill_rounded_rect(dc, kchip, 7.0, mp.control_bg.scale_alpha(op));
            stroke_rounded_rect(dc, kchip.inset(0.5), 6.5, mp.card_border.scale_alpha(op), 1.0);
            draw_text(dc, gfx, &hk.format_display(), kchip, mp.platinum.scale_alpha(op), &mp.font, 10.8, Weight::SemiBold, HAlign::Center, VAlign::Center, false);
            if i + 1 < cfg.hotkeys.len() {
                fill_rounded_rect(dc, RectF::new(row.x + 16.0, row.y + row.h - 1.0, row.w - 32.0, 1.0), 0.0, mp.divider.scale_alpha(op));
            }
            *y += 46.0;
        }
        *y += 18.0;

        self.draw_section_label(dc, gfx, mp, x, y, w, t(tr, "PROTECTION & SYNC", "OTOMATİK KORUMA VE SENKRONİZASYON"), op);
        let info = RectF::new(x, *y, w, 92.0);
        draw_matte_group_card(dc, info, mp, op);
        draw_text(dc, gfx, t(tr, "Auto-Pin Sync & Taskbar Watchdog", "Otomatik Sabitleme & Görev Çubuğu Koruması"), RectF::new(info.x + 16.0, info.y + 12.0, info.w - 32.0, 19.0), mp.text.scale_alpha(op), &mp.font, 12.4, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
        draw_text(
            dc,
            gfx,
            t(
                tr,
                "• Apps pinned to Windows automatically sync to the dock.\n• Drag and drop dock icons to freely reorder them.\n• Windows taskbar restores automatically whenever NovaBar exits.",
                "• Windows'a sabitlenen uygulamalar otomatik olarak dock'a eklenir.\n• Dock simgelerini sürükleyip bırakarak serbestçe sıralayabilirsin.\n• NovaBar kapandığında Windows görev çubuğu otomatik geri gelir.",
            ),
            RectF::new(info.x + 16.0, info.y + 34.0, info.w - 32.0, 50.0),
            mp.subtext.scale_alpha(op),
            &mp.font,
            10.8,
            Weight::Normal,
            HAlign::Left,
            VAlign::Top,
            true,
        );
        *y += 110.0;

        let reset_r = RectF::new(x, *y, w, 40.0);
        let rh = self.push_hit(reset_r, SettingsAction::ResetDefaults);
        fill_rounded_rect(
            dc,
            reset_r,
            11.0,
            if rh { Rgba::from_u8(239, 68, 68, (42.0 * op) as u8) } else { mp.card_top.scale_alpha(op) },
        );
        stroke_rounded_rect(
            dc,
            reset_r.inset(0.5),
            10.5,
            if rh { mp.danger.scale_alpha(0.65 * op) } else { mp.card_border.scale_alpha(op) },
            1.0,
        );
        draw_text(dc, gfx, t(tr, "Reset to Default Settings", "Varsayılan Ayarlara Sıfırla"), reset_r, mp.danger.scale_alpha(op), &mp.font, 12.0, Weight::SemiBold, HAlign::Center, VAlign::Center, false);
        *y += 48.0;
    }

    // ─── ANIMATED MATTE PRIMITIVES ─────────────────────────────────────────────
    #[allow(clippy::too_many_arguments)]
    fn draw_section_label(&self, dc: &ID2D1DeviceContext, gfx: &GfxContext, mp: &MattePalette, x: f32, y: &mut f32, w: f32, label: &str, op: f32) {
        draw_text(dc, gfx, label, RectF::new(x + 4.0, *y, w - 8.0, 18.0), mp.section_hdr.scale_alpha(op), &mp.font, 10.2, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
        *y += 23.0;
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_group_toggle(
        &mut self,
        dc: &ID2D1DeviceContext,
        gfx: &GfxContext,
        mp: &MattePalette,
        cfg: &TaskbarConfig,
        x: f32,
        y: &mut f32,
        w: f32,
        title: &str,
        sub: &str,
        id: &str,
        divider: bool,
        op: f32,
    ) {
        let anim = self.toggle_val(id, cfg);
        let vel = if cfg.enable_motion_blur {
            self.toggle_vel.get(id).copied().unwrap_or(0.0)
        } else {
            0.0
        };
        self.draw_group_action_toggle(dc, gfx, mp, x, y, w, title, sub, SettingsAction::Toggle(id.to_string()), anim, vel, divider, op);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_group_action_toggle(
        &mut self,
        dc: &ID2D1DeviceContext,
        gfx: &GfxContext,
        mp: &MattePalette,
        x: f32,
        y: &mut f32,
        w: f32,
        title: &str,
        sub: &str,
        action: SettingsAction,
        anim_t: f32,
        vel: f32,
        divider: bool,
        op: f32,
    ) {
        let row = RectF::new(x, *y, w, 50.0);
        let hov = self.push_hit(row, action);
        if hov {
            fill_rounded_rect(dc, row.inset(2.0), 9.0, mp.row_hover.scale_alpha(op));
        }
        draw_text(dc, gfx, title, RectF::new(row.x + 16.0, row.y + 7.0, row.w - 82.0, 18.0), mp.text.scale_alpha(op), &mp.font, 12.2, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
        draw_text(dc, gfx, sub, RectF::new(row.x + 16.0, row.y + 26.0, row.w - 82.0, 16.0), mp.subtext.scale_alpha(op), &mp.font, 10.4, Weight::Normal, HAlign::Left, VAlign::Center, false);
        draw_animated_matte_toggle(dc, row.x + row.w - 56.0, row.y + 14.0, anim_t, vel, mp, hov, op);
        if divider {
            fill_rounded_rect(dc, RectF::new(row.x + 16.0, row.y + row.h - 1.0, row.w - 32.0, 1.0), 0.0, mp.divider.scale_alpha(op));
        }
        *y += 50.0;
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_group_slider(
        &mut self,
        dc: &ID2D1DeviceContext,
        gfx: &GfxContext,
        mp: &MattePalette,
        x: f32,
        y: &mut f32,
        w: f32,
        title: &str,
        val_txt: &str,
        id: &str,
        val: f64,
        min: f64,
        max: f64,
        divider: bool,
        op: f32,
    ) {
        let row = RectF::new(x, *y, w, 62.0);
        draw_text(dc, gfx, title, RectF::new(row.x + 16.0, row.y + 8.0, row.w - 104.0, 18.0), mp.text.scale_alpha(op), &mp.font, 12.2, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
        draw_text(dc, gfx, val_txt, RectF::new(row.x + row.w - 88.0, row.y + 8.0, 72.0, 18.0), mp.subtext.scale_alpha(op), &mp.font, 11.2, Weight::SemiBold, HAlign::Right, VAlign::Center, false);

        let sr = RectF::new(row.x + 16.0, row.y + 32.0, row.w - 32.0, 22.0);
        let sh = self.push_hit(sr, SettingsAction::Slider { id: id.to_string(), rect: sr, min, max });
        let frac = ((val - min) / (max - min).max(0.001)).clamp(0.0, 1.0) as f32;
        draw_matte_slider(dc, sr, frac, mp, sh, op);
        if divider {
            fill_rounded_rect(dc, RectF::new(row.x + 16.0, row.y + row.h - 1.0, row.w - 32.0, 1.0), 0.0, mp.divider.scale_alpha(op));
        }
        *y += 62.0;
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_group_segmented(
        &mut self,
        dc: &ID2D1DeviceContext,
        gfx: &GfxContext,
        mp: &MattePalette,
        cfg: &TaskbarConfig,
        x: f32,
        y: &mut f32,
        w: f32,
        title: &str,
        seg_key: &str,
        options: &[(&str, bool, SettingsAction)],
        divider: bool,
        op: f32,
    ) {
        let row = RectF::new(x, *y, w, 52.0);
        draw_text(dc, gfx, title, RectF::new(row.x + 16.0, row.y, row.w - 252.0, row.h), mp.text.scale_alpha(op), &mp.font, 12.2, Weight::SemiBold, HAlign::Left, VAlign::Center, false);

        let seg_w = if options.len() >= 3 { 228.0 } else { 196.0 };
        let track = RectF::new(row.x + row.w - seg_w - 16.0, row.y + 10.0, seg_w, 32.0);
        fill_rounded_rect(dc, track, 9.0, mp.control_bg.scale_alpha(op));
        stroke_rounded_rect(dc, track.inset(0.5), 8.5, mp.card_border.scale_alpha(op), 1.0);

        let n = options.len().max(1) as f32;
        let btn_w = (track.w - 6.0) / n;

        // Smoothly sliding active matte pill across the segmented control + horizontal motion blur trail!
        let slide_idx = self.seg_val(seg_key, cfg).clamp(0.0, (n - 1.0).max(0.0));
        let seg_v = if cfg.enable_motion_blur {
            self.seg_vel.get(seg_key).copied().unwrap_or(0.0)
        } else {
            0.0
        };
        let pill = RectF::new(track.x + 3.0 + slide_idx * btn_w, track.y + 3.0, btn_w, track.h - 6.0);
        if seg_v.abs() > 0.55 {
            let trail = (-seg_v * btn_w * 0.016).clamp(-14.0, 14.0);
            let s = (trail.abs() / 7.0).clamp(0.2, 1.0);
            for &(frac, am) in &[(1.0f32, 0.16f32), (0.52f32, 0.30f32)] {
                let gr = RectF::new(
                    (pill.x + trail * frac).clamp(track.x + 3.0, track.x + track.w - 3.0 - pill.w),
                    pill.y,
                    pill.w,
                    pill.h,
                );
                fill_rounded_rect(dc, gr, 7.0, mp.control_active.scale_alpha(op * am * s));
            }
        }
        fill_rounded_rect(dc, pill, 7.0, mp.control_active.scale_alpha(op));
        stroke_rounded_rect(dc, pill.inset(0.5), 6.5, mp.control_active_border.scale_alpha(op), 0.9);

        for (i, (label, active, act)) in options.iter().enumerate() {
            let br = RectF::new(track.x + 3.0 + i as f32 * btn_w, track.y + 3.0, btn_w, track.h - 6.0);
            let bh = self.push_hit(br, act.clone());
            if !*active && bh {
                fill_rounded_rect(dc, br, 7.0, Rgba::from_u8(255, 255, 255, (10.0 * op) as u8));
            }
            draw_text(
                dc,
                gfx,
                label,
                br,
                if *active { mp.text } else { mp.subtext }.scale_alpha(op),
                &mp.font,
                11.2,
                if *active { Weight::SemiBold } else { Weight::Normal },
                HAlign::Center,
                VAlign::Center,
                false,
            );
        }

        if divider {
            fill_rounded_rect(dc, RectF::new(row.x + 16.0, row.y + row.h - 1.0, row.w - 32.0, 1.0), 0.0, mp.divider.scale_alpha(op));
        }
        *y += 52.0;
    }
}

fn draw_matte_group_card(dc: &ID2D1DeviceContext, rect: RectF, mp: &MattePalette, op: f32) {
    fill_linear_gradient_rounded(
        dc,
        rect,
        12.0,
        (rect.x, rect.y),
        (rect.x, rect.y + rect.h),
        &[(0.0, mp.card_top.scale_alpha(op)), (1.0, mp.card_bot.scale_alpha(op))],
    );
    stroke_rounded_rect(dc, rect.inset(0.5), 11.5, mp.card_border.scale_alpha(op), 1.0);
}

fn draw_animated_matte_toggle(
    dc: &ID2D1DeviceContext,
    x: f32,
    y: f32,
    t: f32,
    vel: f32,
    mp: &MattePalette,
    hovered: bool,
    op: f32,
) {
    let t = t.clamp(0.0, 1.0);
    let r = RectF::new(x, y, 40.0, 22.0);
    let off_bg = if hovered { Rgba::from_u8(48, 53, 64, 255) } else { Rgba::from_u8(38, 42, 51, 255) };
    let on_bg = if hovered { Rgba::from_u8(242, 245, 250, 255) } else { mp.platinum };
    let track = Rgba::new(
        lerp(off_bg.r, on_bg.r, t),
        lerp(off_bg.g, on_bg.g, t),
        lerp(off_bg.b, on_bg.b, t),
        op,
    );
    fill_rounded_rect(dc, r, 11.0, track);
    if t < 0.95 {
        stroke_rounded_rect(dc, r.inset(0.5), 10.5, Rgba::from_u8(255, 255, 255, (24.0 * (1.0 - t) * op) as u8), 1.0);
    }
    let kx = lerp(r.x + 11.0, r.x + r.w - 11.0, t);
    let knob = Rgba::new(
        lerp(mp.knob_muted.r, mp.knob_dark.r, t),
        lerp(mp.knob_muted.g, mp.knob_dark.g, t),
        lerp(mp.knob_muted.b, mp.knob_dark.b, t),
        op,
    );
    // Kinetic velocity stretch + subtle motion-blur echo as the toggle knob glides across the track!
    let speed = vel.abs();
    if speed > 0.65 {
        let stretch = (speed * 0.42).clamp(0.0, 4.6);
        let dir = if vel > 0.0 { -1.0 } else { 1.0 };
        let ghost_x = (kx + dir * (stretch * 0.95)).clamp(r.x + 10.0, r.x + r.w - 10.0);
        fill_circle(dc, ghost_x, r.y + 11.0, 7.2, knob.scale_alpha(0.24));
        let kw = 15.2 + stretch;
        let krect = RectF::new(
            (kx - kw * 0.5).clamp(r.x + 3.0, r.x + r.w - 3.0 - kw),
            r.y + 3.4,
            kw,
            15.2,
        );
        fill_rounded_rect(dc, krect, 7.6, knob);
    } else {
        fill_circle(dc, kx, r.y + 11.0, 7.6, knob);
    }
}

fn draw_matte_slider(
    dc: &ID2D1DeviceContext,
    rect: RectF,
    frac: f32,
    mp: &MattePalette,
    hovered: bool,
    op: f32,
) {
    let frac = frac.clamp(0.0, 1.0);
    let ty = rect.y + (rect.h - 5.0) * 0.5;
    fill_rounded_rect(dc, RectF::new(rect.x, ty, rect.w, 5.0), 2.5, Rgba::from_u8(42, 46, 56, (255.0 * op) as u8));
    let fw = (rect.w * frac).max(if frac > 0.01 { 5.0 } else { 0.0 });
    if fw > 0.5 {
        fill_rounded_rect(dc, RectF::new(rect.x, ty, fw, 5.0), 2.5, mp.platinum.scale_alpha(op));
    }
    let tx = rect.x + rect.w * frac;
    let cy = rect.y + rect.h * 0.5;
    let r = if hovered { 7.6 } else { 6.6 };
    fill_circle(dc, tx, cy, r + 1.5, Rgba::from_u8(0, 0, 0, (100.0 * op) as u8));
    fill_circle(dc, tx, cy, r, Rgba::from_u8(245, 247, 250, (255.0 * op) as u8));
}

fn read_toggle_bool(cfg: &TaskbarConfig, id: &str) -> bool {
    if let Some(wid) = id.strip_prefix("w:") {
        return cfg.widgets.iter().find(|w| w.id == wid).map(|w| w.is_enabled).unwrap_or(true);
    }
    match id {
        "RunAtStartup" => cfg.run_at_startup,
        "ShowOnAllMonitors" => cfg.show_on_all_monitors,
        "HideOnFullscreen" => cfg.hide_on_fullscreen,
        "AutoHide" => cfg.auto_hide,
        "EnableWindowGenieAnimation" => cfg.enable_window_genie_animation,
        "EnableWindowPreviews" => cfg.enable_window_previews,
        "EnableSpotlight" => cfg.enable_spotlight,
        "ShowFloatingMediaPanel" => cfg.show_floating_media_panel,
        "EnableLiquidGlass" => cfg.enable_liquid_glass,
        "HoverScaleAnimation" => cfg.hover_scale_animation,
        "EnableMotionBlur" => cfg.enable_motion_blur,
        "ShowDate" => cfg.show_date,
        "ShowSeconds" => cfg.show_seconds,
        "CcShowConnectivity" => cfg.cc_show_connectivity,
        "CcShowQuickActions" => cfg.cc_show_quick_actions,
        "CcShowBrightness" => cfg.cc_show_brightness,
        "CcShowVolume" => cfg.cc_show_volume,
        "CcShowMedia" => cfg.cc_show_media,
        "CcShowSystemStats" => cfg.cc_show_system_stats,
        _ => false,
    }
}

fn read_seg_index(cfg: &TaskbarConfig, key: &str) -> f32 {
    match key {
        "lang" => if cfg.is_tr() { 1.0 } else { 0.0 },
        "pos" => if cfg.position == BarPosition::Top { 1.0 } else { 0.0 },
        "width" => if cfg.width_mode == BarWidthMode::FullWidth { 1.0 } else { 0.0 },
        "ind" => match cfg.active_indicator {
            IndicatorStyle::Pill => 0.0,
            IndicatorStyle::Underline => 1.0,
            IndicatorStyle::Dot => 2.0,
            IndicatorStyle::BackgroundGlow => 0.0,
        },
        _ => 0.0,
    }
}

fn apply_toggle(cfg: &mut TaskbarConfig, id: &str) {
    match id {
        "RunAtStartup" => cfg.run_at_startup = !cfg.run_at_startup,
        "ShowOnAllMonitors" => cfg.show_on_all_monitors = !cfg.show_on_all_monitors,
        "HideOnFullscreen" => cfg.hide_on_fullscreen = !cfg.hide_on_fullscreen,
        "AutoHide" => cfg.auto_hide = !cfg.auto_hide,
        "EnableWindowGenieAnimation" => cfg.enable_window_genie_animation = !cfg.enable_window_genie_animation,
        "EnableWindowPreviews" => cfg.enable_window_previews = !cfg.enable_window_previews,
        "EnableSpotlight" => cfg.enable_spotlight = !cfg.enable_spotlight,
        "ShowFloatingMediaPanel" => cfg.show_floating_media_panel = !cfg.show_floating_media_panel,
        "EnableLiquidGlass" => cfg.enable_liquid_glass = !cfg.enable_liquid_glass,
        "HoverScaleAnimation" => cfg.hover_scale_animation = !cfg.hover_scale_animation,
        "EnableMotionBlur" => cfg.enable_motion_blur = !cfg.enable_motion_blur,
        "ShowDate" => cfg.show_date = !cfg.show_date,
        "ShowSeconds" => cfg.show_seconds = !cfg.show_seconds,
        "CcShowConnectivity" => cfg.cc_show_connectivity = !cfg.cc_show_connectivity,
        "CcShowQuickActions" => cfg.cc_show_quick_actions = !cfg.cc_show_quick_actions,
        "CcShowBrightness" => cfg.cc_show_brightness = !cfg.cc_show_brightness,
        "CcShowVolume" => cfg.cc_show_volume = !cfg.cc_show_volume,
        "CcShowMedia" => cfg.cc_show_media = !cfg.cc_show_media,
        "CcShowSystemStats" => cfg.cc_show_system_stats = !cfg.cc_show_system_stats,
        _ => {}
    }
}

fn apply_slider_value(cfg: &mut TaskbarConfig, id: &str, val: f64) {
    match id {
        "BarHeight" => {
            let h = val.round().clamp(38.0, 64.0);
            cfg.bar_height = h;
            cfg.item_height = (h - 10.0).clamp(28.0, 54.0);
            cfg.icon_size = (h - 18.0).round().clamp(18.0, 34.0);
        }
        "HomeIndicatorWidth" => cfg.home_indicator_width = val.round().clamp(80.0, 240.0),
        "BackgroundOpacity" => cfg.background_opacity = (val * 100.0).round() / 100.0,
        "CornerRadius" => cfg.corner_radius = val.round().clamp(0.0, 24.0),
        _ => {}
    }
}
