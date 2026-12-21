use crate::config::{
    widget_ids, BarPosition, BarWidthMode, IndicatorStyle, TaskbarConfig, TaskbarZone,
};
use crate::gfx::d2d::{GfxContext, HAlign, VAlign, Weight};
use crate::gfx::surface::DCompSurface;
use crate::gfx::theme::{
    draw_cached_icon_bitmap, draw_glyph, draw_liquid_glass_panel, draw_text, ease_out_quart,
    fill_circle, fill_linear_gradient_rounded, fill_rounded_rect, lerp, stroke_rounded_rect, RectF,
    Rgba, ThemePalette,
};
use crate::i18n::t;
use crate::services::window_tracker::TaskbarItem;
use crate::ui::{create_dcomp_popup, register_window_class, HitRegion};
use crate::win32;
use crate::win32::media::MediaState;
use crate::win32::radios::{BatteryInfo, NetworkInfo};
use std::collections::HashMap;
use std::time::Instant;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::Shell::DragAcceptFiles;
use windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, DestroyWindow, SetWindowPos, ShowWindow, HWND_TOPMOST,
    MSGFLT_ALLOW, SWP_NOACTIVATE, SW_HIDE, SW_SHOWNOACTIVATE, WM_DROPFILES,
};

pub const DOCK_CLASS: &str = "NovaBar_Dock_Rust";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DockAction {
    Start,
    TaskItem(usize),
    SystemTray,
    Volume,
    Network,
    Battery,
    ControlCenter,
    Clock,
    Settings,
    ShowDesktop,
    MediaPrev,
    MediaPlayPause,
    MediaNext,
}

#[derive(Debug, Clone)]
pub struct DockStatusSnapshot {
    pub volume_percent: i32,
    pub is_muted: bool,
    pub volume_glyph: &'static str,
    pub network: NetworkInfo,
    pub battery: BatteryInfo,
    pub media: MediaState,
}

#[derive(Debug, Clone, Copy)]
pub struct DragVisual {
    pub item_idx: usize,
    pub cursor_x_dip: f32,
}

pub struct DockWindow {
    pub monitor: win32::MonitorInfo,
    pub hwnd: HWND,
    surface: Option<DCompSurface>,
    pub hit_regions: Vec<HitRegion<DockAction>>,
    pub hover_action: Option<DockAction>,
    /// Current screen rect of the window (px)
    pub win_x_px: i32,
    pub win_y_px: i32,
    pub win_w_px: i32,
    pub win_h_px: i32,
    /// Auto-hide animation state: 0.0 = hidden (only iPhone pill visible), 1.0 = fully revealed
    pub reveal_progress: f32,
    pub target_revealed: bool,
    pub reveal_anim_start: Instant,
    pub reveal_anim_from: f32,
    pub mouse_leave_since: Option<Instant>,
    pub hidden_by_rule: bool,
    /// Measured pill X range in DIPs inside this dock window for strict Home-Indicator auto-hide trigger!
    pub pill_rect_dip: RectF,
    pub main_dock_rect_dip: RectF,
    pub media_panel_rect_dip: Option<RectF>,
    /// Per-icon smooth 120fps hover animation progress (0.0 .. 1.0)
    pub hover_lerp: HashMap<String, f32>,
    /// Per-icon instantaneous hover velocity for localized vertical motion blur
    pub hover_vel: HashMap<String, f32>,
    /// Per-widget smooth hover alpha fade (Start, Volume, Tray, Clock, Media buttons, etc.)
    pub widget_hover_lerp: HashMap<u8, f32>,
    /// Per-icon smooth horizontal slide position & velocity for drag-and-drop reordering
    pub slot_visual_x: HashMap<String, f32>,
    pub slot_vel_x: HashMap<String, f32>,
    pub drag_prev_x_dip: Option<f32>,
    pub drag_vel_x: f32,
    pub reveal_blur_sd: f32,
    pub eq_phase: f32,
    pub eq_level: f32,
    pub last_anim_tick: Instant,
}

impl DockWindow {
    pub fn register(wnd_proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT) {
        register_window_class(DOCK_CLASS, wnd_proc);
    }

    pub fn new(gfx: &GfxContext, monitor: win32::MonitorInfo, cfg: &TaskbarConfig) -> Option<Self> {
        let initial_revealed = !cfg.auto_hide;
        let b = monitor.bounds;
        let w_px = (b.right - b.left).max(300);
        let h_px = ((cfg.bar_height as f32 + cfg.vertical_margin as f32 + 24.0) * monitor.dpi_scale).round() as i32;
        let y_px = if cfg.position == BarPosition::Top { b.top } else { b.bottom - h_px };

        let hwnd = create_dcomp_popup(DOCK_CLASS, "NovaBar", b.left, y_px, w_px, h_px, false)?;
        let surface = match DCompSurface::new(gfx, hwnd, w_px as u32, h_px as u32, monitor.dpi_scale) {
            Ok(s) => s,
            Err(_) => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return None;
            }
        };

        unsafe {
            DragAcceptFiles(hwnd, true);
            let _ = ChangeWindowMessageFilterEx(hwnd, WM_DROPFILES, MSGFLT_ALLOW, None);
            let _ = ChangeWindowMessageFilterEx(hwnd, 0x0049, MSGFLT_ALLOW, None); // WM_COPYGLOBALDATA
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }

        Some(Self {
            monitor,
            hwnd,
            surface: Some(surface),
            hit_regions: Vec::new(),
            hover_action: None,
            win_x_px: b.left,
            win_y_px: y_px,
            win_w_px: w_px,
            win_h_px: h_px,
            reveal_progress: if initial_revealed { 1.0 } else { 0.0 },
            target_revealed: initial_revealed,
            reveal_anim_start: Instant::now(),
            reveal_anim_from: if initial_revealed { 1.0 } else { 0.0 },
            mouse_leave_since: None,
            hidden_by_rule: false,
            pill_rect_dip: RectF::default(),
            main_dock_rect_dip: RectF::default(),
            media_panel_rect_dip: None,
            hover_lerp: HashMap::new(),
            hover_vel: HashMap::new(),
            widget_hover_lerp: HashMap::new(),
            slot_visual_x: HashMap::new(),
            slot_vel_x: HashMap::new(),
            drag_prev_x_dip: None,
            drag_vel_x: 0.0,
            reveal_blur_sd: 0.0,
            eq_phase: 0.0,
            eq_level: 0.0,
            last_anim_tick: Instant::now(),
        })
    }

    pub fn set_hidden_by_rule(&mut self, hide: bool) {
        if self.hidden_by_rule == hide {
            return;
        }
        self.hidden_by_rule = hide;
        unsafe {
            let _ = ShowWindow(self.hwnd, if hide { SW_HIDE } else { SW_SHOWNOACTIVATE });
        }
    }

    pub fn set_revealed(&mut self, revealed: bool) {
        if self.target_revealed == revealed {
            return;
        }
        self.target_revealed = revealed;
        self.reveal_anim_from = self.reveal_progress;
        self.reveal_anim_start = Instant::now();
    }

    fn hover_target_for_index(&self, idx: usize) -> f32 {
        match self.hover_action {
            Some(DockAction::TaskItem(h)) => {
                if idx == h {
                    1.0
                } else if (idx as isize - h as isize).abs() == 1 {
                    0.32 // Gentle macOS Dock neighbor wave
                } else {
                    0.0
                }
            }
            _ => 0.0,
        }
    }

    fn hovered_widget_code(&self) -> Option<u8> {
        self.hover_action.as_ref().and_then(widget_hover_code)
    }

    pub fn step_media_equalizer(&mut self, is_playing: bool, dt: f32) -> bool {
        if self.hidden_by_rule {
            return false;
        }
        let tgt = if is_playing { 1.0 } else { 0.0 };
        let k = 1.0 - (-10.0 * dt).exp();
        let diff = tgt - self.eq_level;
        if is_playing {
            self.eq_phase = (self.eq_phase + dt * 2.15) % (std::f32::consts::TAU * 100.0);
            self.eq_level += diff * k;
            if (tgt - self.eq_level).abs() < 0.005 {
                self.eq_level = tgt;
            }
            true
        } else if diff.abs() > 0.005 {
            self.eq_level += diff * k;
            if (tgt - self.eq_level).abs() <= 0.005 {
                self.eq_level = 0.0;
            }
            true
        } else {
            false
        }
    }

    pub fn needs_animation(&self, items: &[TaskbarItem]) -> bool {
        let target = if self.target_revealed { 1.0 } else { 0.0 };
        if (self.reveal_progress - target).abs() > 0.002 {
            return true;
        }
        // Check EVERY dock item against its LIVE target (fixes frozen/stuck hover bug!)
        for (i, it) in items.iter().enumerate() {
            let tgt = self.hover_target_for_index(i);
            let cur = self.hover_lerp.get(&it.key).copied().unwrap_or(0.0);
            if (cur - tgt).abs() > 0.004 {
                return true;
            }
        }
        for (k, &v) in &self.hover_lerp {
            if v > 0.004 && !items.iter().any(|it| &it.key == k) {
                return true;
            }
        }
        // Check widget hover fades
        let hw = self.hovered_widget_code();
        if let Some(code) = hw {
            if self.widget_hover_lerp.get(&code).copied().unwrap_or(0.0) < 0.995 {
                return true;
            }
        }
        for (&code, &v) in &self.widget_hover_lerp {
            let tgt = if hw == Some(code) { 1.0 } else { 0.0 };
            if (v - tgt).abs() > 0.004 {
                return true;
            }
        }
        // Keep animating briefly while slot-reorder glide or velocity trails settle to 0
        if self.slot_vel_x.values().any(|&v| v.abs() > 0.4) || self.drag_vel_x.abs() > 0.4 {
            return true;
        }
        false
    }

    /// Ensures hover never stays stuck even if Windows drops WM_MOUSELEAVE on a fast mouse swipe.
    pub fn verify_cursor_still_inside(&mut self, is_dragging: bool) -> bool {
        if is_dragging || self.hover_action.is_none() {
            return false;
        }
        let pt = win32::get_cursor_pos();
        let inside = pt.x >= self.win_x_px
            && pt.x < self.win_x_px + self.win_w_px
            && pt.y >= self.win_y_px
            && pt.y < self.win_y_px + self.win_h_px;
        if !inside {
            self.hover_action = None;
            self.last_anim_tick = Instant::now();
            return true;
        }
        false
    }

    /// Advances smooth 120 FPS per-icon macOS wave hover, widget hover fades, and drag-slot gliding.
    pub fn step_micro_animations(&mut self, items: &[TaskbarItem], is_dragging: bool) -> bool {
        let mut moved = self.verify_cursor_still_inside(is_dragging);
        let now = Instant::now();
        let dt = now.duration_since(self.last_anim_tick).as_secs_f32().clamp(0.001, 0.04);
        self.last_anim_tick = now;

        // Tastefully paced macOS-style spring-like exponential ease (~210ms) with instantaneous velocity tracking
        let alpha_up = 1.0 - (-16.5 * dt).exp();
        let alpha_down = 1.0 - (-13.0 * dt).exp();

        for (i, it) in items.iter().enumerate() {
            let target = self.hover_target_for_index(i);
            let cur = self.hover_lerp.entry(it.key.clone()).or_insert(0.0);
            let prev = *cur;
            let diff = target - prev;
            if diff.abs() > 0.003 {
                let a = if diff > 0.0 { alpha_up } else { alpha_down };
                *cur += diff * a;
                if (target - *cur).abs() <= 0.004 {
                    *cur = target;
                }
                let inst_vel = (*cur - prev) / dt;
                self.hover_vel.insert(it.key.clone(), inst_vel);
                moved = true;
            } else {
                self.hover_vel.remove(&it.key);
            }
        }
        // Decay & prune closed items
        self.hover_lerp.retain(|k, v| {
            if items.iter().any(|it| &it.key == k) {
                true
            } else {
                *v *= 1.0 - alpha_down;
                if *v > 0.005 {
                    moved = true;
                    true
                } else {
                    self.hover_vel.remove(k);
                    false
                }
            }
        });
        if !is_dragging {
            self.drag_prev_x_dip = None;
            if self.drag_vel_x.abs() > 0.25 {
                self.drag_vel_x *= 1.0 - alpha_up;
                moved = true;
            } else {
                self.drag_vel_x = 0.0;
            }
        }
        // Decay slot-glide velocities when settled
        self.slot_vel_x.retain(|_, v| {
            *v *= 1.0 - alpha_up;
            if v.abs() > 0.35 {
                moved = true;
                true
            } else {
                false
            }
        });

        // Smooth widget hover background fades
        let hw = self.hovered_widget_code();
        if let Some(code) = hw {
            self.widget_hover_lerp.entry(code).or_insert(0.0);
        }
        for (&code, val) in self.widget_hover_lerp.iter_mut() {
            let target = if hw == Some(code) { 1.0 } else { 0.0 };
            let diff = target - *val;
            if diff.abs() > 0.003 {
                *val += diff * alpha_up;
                if (target - *val).abs() <= 0.004 {
                    *val = target;
                }
                moved = true;
            }
        }
        self.widget_hover_lerp.retain(|&c, v| hw == Some(c) || *v > 0.004);

        moved
    }

    pub fn update_auto_hide(&mut self, cfg: &TaskbarConfig, any_flyout_open: bool) -> bool {
        if self.hidden_by_rule {
            return false;
        }
        if !cfg.auto_hide {
            self.mouse_leave_since = None;
            if !self.target_revealed || self.reveal_progress < 0.999 {
                self.set_revealed(true);
                return true;
            }
            return false;
        }

        let pt = win32::get_cursor_pos();
        let s = self.monitor.dpi_scale;
        let local_x = (pt.x - self.win_x_px) as f32 / s;
        let local_y = (pt.y - self.win_y_px) as f32 / s;
        let b = self.monitor.bounds;
        let on_this_monitor = pt.x >= b.left && pt.x < b.right && pt.y >= b.top && pt.y < b.bottom;

        if any_flyout_open {
            self.mouse_leave_since = None;
            self.set_revealed(true);
        } else if !self.target_revealed {
            // STRICT iPhone Home Indicator trigger: mouse must enter the centered pill X-range at screen edge!
            let edge_band = 14.0;
            let at_edge = if cfg.position == BarPosition::Top {
                on_this_monitor && local_y >= -2.0 && local_y <= edge_band
            } else {
                let win_h_dip = self.win_h_px as f32 / s;
                on_this_monitor && local_y >= win_h_dip - edge_band && local_y <= win_h_dip + 2.0
            };
            let in_pill_x = local_x >= self.pill_rect_dip.x - 10.0
                && local_x <= self.pill_rect_dip.x + self.pill_rect_dip.w + 10.0;
            // While dragging a file from File Explorer with LMB held down, allow edge reveal across the whole dock width!
            let dragging_external =
                unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 };
            if at_edge && (in_pill_x || dragging_external) {
                self.mouse_leave_since = None;
                self.set_revealed(true);
            }
        } else {
            // Dock is revealed: stay open while mouse is over main dock or floating media panel
            let over_main = self.main_dock_rect_dip.inset(-6.0).contains(local_x, local_y);
            let over_media = self
                .media_panel_rect_dip
                .map(|r| r.inset(-6.0).contains(local_x, local_y))
                .unwrap_or(false);
            if on_this_monitor && (over_main || over_media) {
                self.mouse_leave_since = None;
            } else {
                let since = *self.mouse_leave_since.get_or_insert_with(Instant::now);
                let delay = cfg.auto_hide_delay_ms.clamp(100, 3000) as u128;
                if since.elapsed().as_millis() >= delay {
                    self.mouse_leave_since = None;
                    self.set_revealed(false);
                }
            }
        }

        // Advance smooth QuarticEase animation + analytical velocity-driven directional motion blur
        let target = if self.target_revealed { 1.0 } else { 0.0 };
        if (self.reveal_progress - target).abs() > 0.002 {
            let dur = (cfg.animation_duration_ms as f32 + 45.0).clamp(210.0, 480.0) / 1000.0;
            let t = (self.reveal_anim_start.elapsed().as_secs_f32() / dur).clamp(0.0, 1.0);
            let e = ease_out_quart(t);
            self.reveal_progress = lerp(self.reveal_anim_from, target, e);
            let vel_norm = 4.0 * (1.0 - t).powi(3) * (target - self.reveal_anim_from).abs();
            self.reveal_blur_sd = if cfg.enable_motion_blur && t < 0.78 {
                (vel_norm * 1.45).min(4.8)
            } else {
                0.0
            };
            if t >= 1.0 {
                self.reveal_progress = target;
                self.reveal_blur_sd = 0.0;
            }
            true
        } else {
            self.reveal_blur_sd = 0.0;
            false
        }
    }

    pub fn update_geometry_and_render(
        &mut self,
        gfx: &GfxContext,
        cfg: &TaskbarConfig,
        items: &[TaskbarItem],
        status: &DockStatusSnapshot,
        drag_visual: Option<DragVisual>,
    ) {
        if self.hidden_by_rule {
            return;
        }
        let s = self.monitor.dpi_scale;
        let b = self.monitor.bounds;
        let mon_w_dip = (b.right - b.left) as f32 / s;
        let bar_h = (cfg.bar_height as f32).clamp(34.0, 96.0);
        let v_margin = if cfg.width_mode == BarWidthMode::FullWidth {
            0.0
        } else {
            (cfg.vertical_margin as f32).clamp(0.0, 32.0)
        };
        let shadow_pad = 14.0f32;

        // Shrink window height to just the home indicator pill when completely auto-hidden so bottom-left/right clicks NEVER get blocked!
        let fully_hidden_pill_only = cfg.auto_hide && self.reveal_progress <= 0.01 && !self.target_revealed;
        let pill_w = (cfg.home_indicator_width as f32).clamp(64.0, 320.0);

        let (win_x_px, win_y_px, win_w_px, win_h_px) = if fully_hidden_pill_only {
            let pw_px = ((pill_w + 24.0) * s).round() as i32;
            let ph_px = (14.0 * s).round() as i32;
            let px = b.left + ((b.right - b.left) - pw_px) / 2;
            let py = if cfg.position == BarPosition::Top {
                b.top
            } else {
                b.bottom - ph_px
            };
            (px, py, pw_px, ph_px)
        } else {
            let wh_dip = bar_h + v_margin + shadow_pad;
            let wh_px = (wh_dip * s).round() as i32;
            let ww_px = (b.right - b.left).max(300);
            let py = if cfg.position == BarPosition::Top {
                b.top
            } else {
                b.bottom - wh_px
            };
            (b.left, py, ww_px, wh_px)
        };

        if win_x_px != self.win_x_px
            || win_y_px != self.win_y_px
            || win_w_px != self.win_w_px
            || win_h_px != self.win_h_px
        {
            self.win_x_px = win_x_px;
            self.win_y_px = win_y_px;
            self.win_w_px = win_w_px;
            self.win_h_px = win_h_px;
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    win_x_px,
                    win_y_px,
                    win_w_px,
                    win_h_px,
                    SWP_NOACTIVATE,
                );
            }
            if let Some(ref mut surf) = self.surface {
                surf.ensure_size(win_w_px as u32, win_h_px as u32, s);
            }
        }

        if let Some(dv) = drag_visual {
            if let Some(prev_x) = self.drag_prev_x_dip {
                let dx = dv.cursor_x_dip - prev_x;
                self.drag_vel_x = lerp(self.drag_vel_x, dx.clamp(-24.0, 24.0), 0.55);
            }
            self.drag_prev_x_dip = Some(dv.cursor_x_dip);
        }

        let Some(ref surf) = self.surface else { return };
        let pal = ThemePalette::from_config(cfg);
        let win_w_dip = surf.dip_width();
        let win_h_dip = surf.dip_height();

        let blur_sd = if cfg.enable_motion_blur && !fully_hidden_pill_only {
            self.reveal_blur_sd
        } else {
            0.0
        };
        self.hit_regions.clear();
        surf.begin_draw_blurred(blur_sd, 90.0);

        // Always compute centered Home Indicator pill rect (in this window's DIP space)
        let pill_x = (win_w_dip - pill_w) * 0.5;
        let pill_y = if cfg.position == BarPosition::Top { 4.0 } else { win_h_dip - 9.0 };
        self.pill_rect_dip = RectF::new(pill_x, pill_y, pill_w, 5.0);

        // Draw iPhone Home Indicator pill when auto-hide is enabled & dock is hidden/hiding
        if cfg.auto_hide && self.reveal_progress < 0.75 {
            let pill_op = (1.0 - self.reveal_progress / 0.75).clamp(0.0, 1.0);
            let pcol = if pal.is_light {
                Rgba::new(0.12, 0.15, 0.22, 0.55 * pill_op)
            } else {
                Rgba::new(0.95, 0.97, 1.0, 0.58 * pill_op)
            };
            fill_rounded_rect(&surf.dc, self.pill_rect_dip, 2.5, pcol);
            stroke_rounded_rect(
                &surf.dc,
                self.pill_rect_dip,
                2.5,
                Rgba::new(0.0, 0.0, 0.0, 0.22 * pill_op),
                0.75,
            );
        }

        if fully_hidden_pill_only {
            self.main_dock_rect_dip = RectF::default();
            self.media_panel_rect_dip = None;
            surf.end_draw(gfx);
            return;
        }

        // Slide animation offset for smooth Auto-Hide reveal/hide
        let slide_dist = bar_h + v_margin + 10.0;
        let slide_y = if cfg.position == BarPosition::Top {
            -(1.0 - self.reveal_progress) * slide_dist
        } else {
            (1.0 - self.reveal_progress) * slide_dist
        };
        let dock_op = self.reveal_progress.clamp(0.0, 1.0);

        // Measure 3 zones (Left, Center, Right) to support AutoFit, CustomPercent, and FullWidth!
        let (left_widgets, center_widgets, right_widgets) = split_zones(cfg);
        let pad_h = (cfg.content_padding_horizontal as f32).clamp(4.0, 28.0);
        let mod_sp = (cfg.module_spacing as f32).clamp(0.0, 24.0);
        let left_w = measure_zone_width(gfx, cfg, &left_widgets, items, status, mod_sp);
        let center_w = measure_zone_width(gfx, cfg, &center_widgets, items, status, mod_sp);
        let right_w = measure_zone_width(gfx, cfg, &right_widgets, items, status, mod_sp);

        let show_media = cfg.show_floating_media_panel
            && (!cfg.media_panel_only_when_playing || status.media.has_media);
        let media_w = if show_media {
            (cfg.media_panel_width as f32).clamp(170.0, 360.0)
        } else {
            0.0
        };
        let media_gap = if show_media { 10.0 } else { 0.0 };

        let h_margin = if cfg.width_mode == BarWidthMode::FullWidth {
            0.0
        } else {
            (cfg.horizontal_margin as f32).clamp(0.0, 80.0)
        };
        let max_total_w = (mon_w_dip - h_margin * 2.0).max(260.0);

        let content_need_w = pad_h * 2.0 + left_w + center_w + right_w + 28.0;
        let dock_w = match cfg.width_mode {
            BarWidthMode::FullWidth => (mon_w_dip - media_w - media_gap).max(260.0),
            BarWidthMode::FloatingCustom => {
                let pct = (cfg.custom_width_percent as f32).clamp(25.0, 100.0) / 100.0;
                ((mon_w_dip * pct).max(content_need_w)).min(max_total_w - media_w - media_gap).max(240.0)
            }
            BarWidthMode::AutoFit => {
                content_need_w.min(max_total_w - media_w - media_gap).max(240.0)
            }
        };

        let combined_w = dock_w + media_gap + media_w;
        let dock_x = if cfg.width_mode == BarWidthMode::FullWidth {
            0.0
        } else {
            ((win_w_dip - combined_w) * 0.5).max(h_margin)
        };
        let dock_y = if cfg.position == BarPosition::Top {
            v_margin + slide_y
        } else {
            win_h_dip - v_margin - bar_h + slide_y
        };
        let corner_r = if cfg.width_mode == BarWidthMode::FullWidth {
            0.0
        } else {
            (cfg.corner_radius as f32).clamp(0.0, bar_h * 0.5)
        };

        let dock_rect = RectF::new(dock_x, dock_y, dock_w, bar_h);
        self.main_dock_rect_dip = dock_rect;

        // Draw Main Liquid Glass Dock Surface
        draw_liquid_glass_panel(&surf.dc, dock_rect, corner_r, &pal, dock_op);

        // Layout Left, Center, Right zones cleanly inside dock_rect
        let inner_left = dock_rect.x + pad_h;
        let inner_right = dock_rect.x + dock_rect.w - pad_h;

        let mut lx = inner_left;
        render_zone(
            surf,
            gfx,
            cfg,
            &pal,
            &left_widgets,
            items,
            status,
            &mut lx,
            dock_rect.y,
            bar_h,
            mod_sp,
            dock_op,
            &self.hover_lerp,
            &self.hover_vel,
            &self.widget_hover_lerp,
            &mut self.slot_visual_x,
            &mut self.slot_vel_x,
            self.drag_vel_x,
            drag_visual,
            &mut self.hit_regions,
        );

        let rx_start = (inner_right - right_w).max(lx + 8.0);
        let mut rx = rx_start;
        render_zone(
            surf,
            gfx,
            cfg,
            &pal,
            &right_widgets,
            items,
            status,
            &mut rx,
            dock_rect.y,
            bar_h,
            mod_sp,
            dock_op,
            &self.hover_lerp,
            &self.hover_vel,
            &self.widget_hover_lerp,
            &mut self.slot_visual_x,
            &mut self.slot_vel_x,
            self.drag_vel_x,
            drag_visual,
            &mut self.hit_regions,
        );

        let avail_center = (rx_start - lx - 12.0).max(0.0);
        let cx_start = if avail_center > center_w {
            // Try true visual center of dock if it doesn't collide with left/right
            let ideal = dock_rect.x + (dock_rect.w - center_w) * 0.5;
            ideal.clamp(lx + 6.0, (rx_start - center_w - 6.0).max(lx + 6.0))
        } else {
            lx + 6.0
        };
        let mut cx = cx_start;
        render_zone(
            surf,
            gfx,
            cfg,
            &pal,
            &center_widgets,
            items,
            status,
            &mut cx,
            dock_rect.y,
            bar_h,
            mod_sp,
            dock_op,
            &self.hover_lerp,
            &self.hover_vel,
            &self.widget_hover_lerp,
            &mut self.slot_visual_x,
            &mut self.slot_vel_x,
            self.drag_vel_x,
            drag_visual,
            &mut self.hit_regions,
        );

        // Draw Separate Floating Right Liquid Glass Media Panel (with Ambient Album Glow, Live Equalizer & Progress Line!)
        if show_media {
            let mrect = RectF::new(dock_rect.x + dock_rect.w + media_gap, dock_rect.y, media_w, bar_h);
            self.media_panel_rect_dip = Some(mrect);
            render_floating_media_panel(
                surf,
                gfx,
                &pal,
                mrect,
                corner_r.max(12.0),
                &status.media,
                cfg.is_tr(),
                dock_op,
                self.eq_phase,
                self.eq_level,
                &self.widget_hover_lerp,
                &mut self.hit_regions,
            );
        } else {
            self.media_panel_rect_dip = None;
        }

        surf.end_draw(gfx);
    }

    pub fn hit_test_px(&self, x_px: i32, y_px: i32) -> Option<(DockAction, RectF)> {
        let dx = x_px as f32 / self.monitor.dpi_scale;
        let dy = y_px as f32 / self.monitor.dpi_scale;
        self.hit_regions
            .iter()
            .rev()
            .find(|r| r.rect.contains(dx, dy))
            .map(|r| (r.action.clone(), r.rect))
    }

    /// Converts a DIP rect inside this dock window to screen pixel coordinates (cx, cy).
    pub fn dip_rect_to_screen_center_px(&self, r: RectF) -> (f32, f32) {
        let s = self.monitor.dpi_scale;
        (
            self.win_x_px as f32 + (r.x + r.w * 0.5) * s,
            self.win_y_px as f32 + (r.y + r.h * 0.5) * s,
        )
    }

    pub fn dip_rect_to_anchor_px(&self, r: RectF, cfg: &TaskbarConfig) -> (i32, i32) {
        let s = self.monitor.dpi_scale;
        let cx = self.win_x_px + ((r.x + r.w * 0.5) * s).round() as i32;
        let ay = if cfg.position == BarPosition::Top {
            self.win_y_px + ((self.main_dock_rect_dip.y + self.main_dock_rect_dip.h + 8.0) * s).round() as i32
        } else {
            self.win_y_px + ((self.main_dock_rect_dip.y - 8.0) * s).round() as i32
        };
        (cx, ay)
    }
}

impl Drop for DockWindow {
    fn drop(&mut self) {
        self.surface = None;
        if !self.hwnd.is_invalid() {
            unsafe { let _ = DestroyWindow(self.hwnd); }
        }
    }
}

fn split_zones(cfg: &TaskbarConfig) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut left = Vec::new();
    let mut center = Vec::new();
    let mut right = Vec::new();
    let mut enabled: Vec<_> = cfg.widgets.iter().filter(|w| w.is_enabled).collect();
    enabled.sort_by_key(|w| w.order);
    for w in enabled {
        match w.zone {
            TaskbarZone::Left => left.push(w.id.clone()),
            TaskbarZone::Center => center.push(w.id.clone()),
            TaskbarZone::Right => right.push(w.id.clone()),
        }
    }
    (left, center, right)
}

fn item_slot_width(cfg: &TaskbarConfig, item: &TaskbarItem) -> f32 {
    let icon_sz = (cfg.icon_size as f32).clamp(16.0, (cfg.bar_height as f32 - 8.0).max(18.0));
    if cfg.show_window_titles && item.is_running {
        icon_sz + 24.0 + (cfg.max_title_width as f32).clamp(60.0, 200.0) * 0.72
    } else {
        (icon_sz + 14.0).max(34.0)
    }
}

fn measure_widget_width(
    gfx: &GfxContext,
    cfg: &TaskbarConfig,
    id: &str,
    items: &[TaskbarItem],
    status: &DockStatusSnapshot,
) -> f32 {
    let sp = (cfg.item_spacing as f32).clamp(1.0, 18.0);
    match id {
        widget_ids::START_BUTTON => {
            if cfg.start_button_label.trim().is_empty() {
                34.0
            } else {
                36.0 + gfx.measure_text_width(&cfg.font_family_name, 12.0, Weight::SemiBold, &cfg.start_button_label)
            }
        }
        widget_ids::TASK_ITEMS => {
            if items.is_empty() {
                0.0
            } else {
                items.iter().map(|i| item_slot_width(cfg, i)).sum::<f32>()
                    + sp * (items.len().saturating_sub(1) as f32)
            }
        }
        widget_ids::PINNED_APPS => {
            let pins: Vec<_> = items.iter().filter(|i| i.is_pinned).collect();
            if pins.is_empty() {
                0.0
            } else {
                pins.iter().map(|i| item_slot_width(cfg, i)).sum::<f32>()
                    + sp * (pins.len().saturating_sub(1) as f32)
            }
        }
        widget_ids::RUNNING_APPS => {
            let runs: Vec<_> = items.iter().filter(|i| i.is_running).collect();
            if runs.is_empty() {
                0.0
            } else {
                runs.iter().map(|i| item_slot_width(cfg, i)).sum::<f32>()
                    + sp * (runs.len().saturating_sub(1) as f32)
            }
        }
        widget_ids::SYSTEM_TRAY => 28.0,
        widget_ids::SYSTEM_VOLUME => 32.0,
        widget_ids::NETWORK_STATUS => 32.0,
        widget_ids::BATTERY_STATUS => if status.battery.has_battery { 54.0 } else { 0.0 },
        widget_ids::CONTROL_CENTER => 32.0,
        widget_ids::CLOCK => if cfg.show_seconds { 86.0 } else { 76.0 },
        widget_ids::SETTINGS_BUTTON => 30.0,
        widget_ids::SHOW_DESKTOP => 10.0,
        _ => 0.0,
    }
}

fn measure_zone_width(
    gfx: &GfxContext,
    cfg: &TaskbarConfig,
    widgets: &[String],
    items: &[TaskbarItem],
    status: &DockStatusSnapshot,
    mod_sp: f32,
) -> f32 {
    let mut sum = 0.0f32;
    let mut count = 0;
    for id in widgets {
        let w = measure_widget_width(gfx, cfg, id, items, status);
        if w > 0.5 {
            if count > 0 {
                sum += mod_sp.max(3.0);
            }
            sum += w;
            count += 1;
        }
    }
    sum
}

fn widget_hover_code(act: &DockAction) -> Option<u8> {
    match act {
        DockAction::Start => Some(1),
        DockAction::SystemTray => Some(2),
        DockAction::Volume => Some(3),
        DockAction::Network => Some(4),
        DockAction::Battery => Some(5),
        DockAction::ControlCenter => Some(6),
        DockAction::Clock => Some(7),
        DockAction::Settings => Some(8),
        DockAction::ShowDesktop => Some(9),
        DockAction::MediaPrev => Some(10),
        DockAction::MediaPlayPause => Some(11),
        DockAction::MediaNext => Some(12),
        DockAction::TaskItem(_) => None,
    }
}

fn widget_hov(map: &HashMap<u8, f32>, act: &DockAction) -> f32 {
    widget_hover_code(act)
        .and_then(|c| map.get(&c).copied())
        .unwrap_or(0.0)
}

#[allow(clippy::too_many_arguments)]
fn render_zone(
    surf: &DCompSurface,
    gfx: &GfxContext,
    cfg: &TaskbarConfig,
    pal: &ThemePalette,
    widgets: &[String],
    items: &[TaskbarItem],
    status: &DockStatusSnapshot,
    cursor_x: &mut f32,
    dock_y: f32,
    bar_h: f32,
    mod_sp: f32,
    op: f32,
    hover_lerp: &HashMap<String, f32>,
    hover_vel: &HashMap<String, f32>,
    widget_hover_lerp: &HashMap<u8, f32>,
    slot_visual_x: &mut HashMap<String, f32>,
    slot_vel_x: &mut HashMap<String, f32>,
    drag_vel_x: f32,
    drag_visual: Option<DragVisual>,
    hits: &mut Vec<HitRegion<DockAction>>,
) {
    let dc = &surf.dc;
    let sp = mod_sp.max(3.0);
    let btn_h = (bar_h - 10.0).clamp(26.0, 44.0);
    let btn_y = dock_y + (bar_h - btn_h) * 0.5;
    let btn_r = (cfg.item_corner_radius as f32).clamp(4.0, 14.0);

    for id in widgets {
        let w = measure_widget_width(gfx, cfg, id, items, status);
        if w <= 0.5 {
            continue;
        }
        match id.as_str() {
            widget_ids::START_BUTTON => {
                let rect = RectF::new(*cursor_x, btn_y, w, btn_h);
                let ht = widget_hov(widget_hover_lerp, &DockAction::Start);
                if ht > 0.01 {
                    fill_rounded_rect(dc, rect, btn_r, pal.hover.scale_alpha(op * ht));
                }
                let glyph = if cfg.start_button_icon_glyph.trim().is_empty() {
                    "\u{E700}"
                } else {
                    &cfg.start_button_icon_glyph
                };
                draw_glyph(dc, gfx, glyph, RectF::new(rect.x, rect.y, 34.0, rect.h), pal.accent.scale_alpha(op), 16.0);
                if !cfg.start_button_label.trim().is_empty() {
                    draw_text(
                        dc,
                        gfx,
                        &cfg.start_button_label,
                        RectF::new(rect.x + 32.0, rect.y, rect.w - 36.0, rect.h),
                        pal.text.scale_alpha(op),
                        &pal.font_family,
                        12.0,
                        Weight::SemiBold,
                        HAlign::Left,
                        VAlign::Center,
                        false,
                    );
                }
                hits.push(HitRegion { rect, action: DockAction::Start });
                *cursor_x += w + sp;
            }
            widget_ids::TASK_ITEMS | widget_ids::PINNED_APPS | widget_ids::RUNNING_APPS => {
                let item_sp = (cfg.item_spacing as f32).clamp(1.0, 18.0);
                let item_h = (cfg.item_height as f32).clamp(26.0, (bar_h - 4.0).max(28.0));
                let iy = dock_y + (bar_h - item_h) * 0.5;
                let max_icon_for_bar = (bar_h - 13.0).max(16.0);
                let icon_sz = (cfg.icon_size as f32).clamp(16.0, max_icon_for_bar);

                let mut floating_drag: Option<(RectF, &TaskbarItem)> = None;
                let items_start_x = *cursor_x;
                for (idx, it) in items.iter().enumerate() {
                    if id == widget_ids::PINNED_APPS && !it.is_pinned {
                        continue;
                    }
                    if id == widget_ids::RUNNING_APPS && !it.is_running {
                        continue;
                    }
                    let iw = item_slot_width(cfg, it);
                    let target_x = *cursor_x;
                    // Smooth horizontal slot glide during drag-reordering or app open/close!
                    let vis_x = match slot_visual_x.get_mut(&it.key) {
                        Some(vx) => {
                            let diff = target_x - *vx;
                            if diff.abs() > 0.35 && diff.abs() < 260.0 {
                                let step = diff * 0.24;
                                *vx += step;
                                slot_vel_x.insert(it.key.clone(), step);
                            } else {
                                *vx = target_x;
                            }
                            *vx
                        }
                        None => {
                            slot_visual_x.insert(it.key.clone(), target_x);
                            target_x
                        }
                    };
                    let hit_rect = RectF::new(target_x, iy, iw, item_h);
                    let rect = RectF::new(vis_x, iy, iw, item_h);
                    let act = DockAction::TaskItem(idx);
                    let is_dragged_slot = drag_visual.map(|d| d.item_idx == idx).unwrap_or(false);

                    if is_dragged_slot {
                        fill_rounded_rect(dc, hit_rect.inset(2.0), btn_r, pal.accent.with_alpha(0.14 * op));
                        stroke_rounded_rect(dc, hit_rect.inset(2.5), (btn_r - 0.5).max(0.0), pal.accent.with_alpha(0.42 * op), 1.0);
                        floating_drag = Some((hit_rect, it));
                    } else {
                        let hov_t = hover_lerp.get(&it.key).copied().unwrap_or(0.0).clamp(0.0, 1.0);
                        let hov_v = hover_vel.get(&it.key).copied().unwrap_or(0.0);
                        let slot_vx = slot_vel_x.get(&it.key).copied().unwrap_or(0.0);
                        if it.is_active {
                            let bg = if cfg.active_indicator == IndicatorStyle::BackgroundGlow {
                                pal.accent.with_alpha(0.32 * op)
                            } else {
                                pal.active_bg.scale_alpha(op)
                            };
                            fill_rounded_rect(dc, rect, btn_r, bg);
                            stroke_rounded_rect(dc, rect.inset(0.5), (btn_r - 0.5).max(0.0), pal.border.scale_alpha(0.45 * op), 0.9);
                        } else if hov_t > 0.01 {
                            fill_rounded_rect(dc, rect, btn_r, pal.hover.scale_alpha(op * hov_t * 0.95));
                        }

                        // Buttery 120fps macOS Dock wave lift & scale (shifted slightly up for crisp gap above running dot!)
                        let lift = if cfg.hover_scale_animation { 3.2 * hov_t } else { 0.0 };
                        let draw_sz = icon_sz + lift * 1.45;
                        let ix = if cfg.show_window_titles && it.is_running {
                            rect.x + 8.0
                        } else {
                            rect.x + (rect.w - draw_sz) * 0.5
                        };
                        let icon_y = rect.y + (rect.h - draw_sz) * 0.5 - 1.2 - lift * 0.65;
                        let icon_rect = RectF::new(ix, icon_y, draw_sz, draw_sz);

                        let icon_op = if it.is_minimized { 0.72 * op } else { op };
                        if let Some(ref bmp) = it.icon {
                            // Localized velocity-driven motion blur trail ONLY on this moving icon (keeps static dock items razor-sharp!)
                            if cfg.enable_motion_blur {
                                let trail_dx = (-slot_vx * 0.55).clamp(-6.5, 6.5);
                                let trail_dy = if cfg.hover_scale_animation {
                                    (hov_v * 0.42).clamp(-3.4, 3.4)
                                } else {
                                    0.0
                                };
                                let mag = (trail_dx * trail_dx + trail_dy * trail_dy).sqrt();
                                if mag > 0.55 {
                                    let s = (mag / 4.2).clamp(0.18, 1.0);
                                    for &(frac, alpha_mul) in &[(1.0f32, 0.13f32), (0.52f32, 0.25f32)] {
                                        let gr = RectF::new(
                                            icon_rect.x + trail_dx * frac,
                                            icon_rect.y + trail_dy * frac,
                                            icon_rect.w,
                                            icon_rect.h,
                                        );
                                        draw_cached_icon_bitmap(surf, bmp, gr, icon_op * alpha_mul * s);
                                    }
                                }
                            }
                            draw_cached_icon_bitmap(surf, bmp, icon_rect, icon_op);
                        } else {
                            draw_glyph(dc, gfx, "\u{E737}", icon_rect, pal.text.scale_alpha(0.85 * op), 16.0);
                        }

                        if cfg.show_window_titles && it.is_running {
                            draw_text(
                                dc,
                                gfx,
                                &it.title,
                                RectF::new(ix + draw_sz + 6.0, rect.y, rect.w - draw_sz - 16.0, rect.h),
                                pal.text.scale_alpha(op),
                                &pal.font_family,
                                11.5,
                                Weight::Normal,
                                HAlign::Left,
                                VAlign::Center,
                                false,
                            );
                        }

                        if it.is_running {
                            // Crisp, balanced ~2.5-3px gap directly under the icon (resting inside dock, not on bottom rim)
                            let rest_icon_bottom = rect.y + (rect.h + icon_sz) * 0.5 - 1.2;
                            let ind_y = (rest_icon_bottom + 3.2).min(dock_y + bar_h - 4.2);
                            match cfg.active_indicator {
                                IndicatorStyle::Dot => {
                                    let col = if it.is_active { pal.accent } else { pal.muted };
                                    fill_circle(dc, rect.x + rect.w * 0.5, ind_y, if it.is_active { 2.2 } else { 1.7 }, col.scale_alpha(op));
                                }
                                IndicatorStyle::Underline => {
                                    let uw = if it.is_active { rect.w * 0.52 } else { 8.0 };
                                    let col = if it.is_active { pal.accent } else { pal.muted };
                                    fill_rounded_rect(dc, RectF::new(rect.x + (rect.w - uw) * 0.5, ind_y - 1.0, uw, 2.3), 1.15, col.scale_alpha(op));
                                }
                                _ => {
                                    let pw = if it.is_active { 13.0 } else { 5.0 };
                                    let col = if it.is_active { pal.accent } else { pal.muted };
                                    fill_rounded_rect(dc, RectF::new(rect.x + (rect.w - pw) * 0.5, ind_y - 1.1, pw, 2.5), 1.25, col.scale_alpha(op));
                                }
                            }
                        }
                    }

                    hits.push(HitRegion { rect: hit_rect, action: act });
                    *cursor_x += iw + item_sp;
                }

                let items_end_x = (*cursor_x - item_sp).max(items_start_x + 34.0);
                if let (Some(dv), Some((slot_r, it))) = (drag_visual, floating_drag) {
                    let min_cx = items_start_x + slot_r.w * 0.5;
                    let max_cx = (items_end_x - slot_r.w * 0.5).max(min_cx);
                    let clamped_cx = dv.cursor_x_dip.clamp(min_cx, max_cx);
                    let lift_r = RectF::new(
                        clamped_cx - slot_r.w * 0.5,
                        slot_r.y - 3.5,
                        slot_r.w,
                        slot_r.h,
                    );
                    let draw_sz = icon_sz + 3.5;
                    let icon_rect = RectF::new(
                        lift_r.x + (lift_r.w - draw_sz) * 0.5,
                        lift_r.y + (lift_r.h - draw_sz) * 0.5,
                        draw_sz,
                        draw_sz,
                    );
                    // Horizontal directional motion-blur trail while dragging dock icons quickly
                    if cfg.enable_motion_blur && drag_vel_x.abs() > 1.0 {
                        let trail = (-drag_vel_x * 0.75).clamp(-11.0, 11.0);
                        let s = (trail.abs() / 6.0).clamp(0.2, 1.0);
                        for &(frac, am) in &[(1.0f32, 0.14f32), (0.55f32, 0.26f32)] {
                            let gr = RectF::new(lift_r.x + trail * frac, lift_r.y, lift_r.w, lift_r.h);
                            fill_rounded_rect(dc, gr, btn_r + 1.0, pal.active_bg.scale_alpha(0.8 * op * am * s));
                            if let Some(ref bmp) = it.icon {
                                let ir = RectF::new(icon_rect.x + trail * frac, icon_rect.y, icon_rect.w, icon_rect.h);
                                draw_cached_icon_bitmap(surf, bmp, ir, op * am * s);
                            }
                        }
                    }
                    fill_rounded_rect(dc, lift_r, btn_r + 1.0, pal.active_bg.scale_alpha(1.25 * op));
                    stroke_rounded_rect(dc, lift_r.inset(0.5), btn_r, pal.accent.with_alpha(0.75 * op), 1.1);
                    if let Some(ref bmp) = it.icon {
                        draw_cached_icon_bitmap(surf, bmp, icon_rect, op);
                    } else {
                        draw_glyph(dc, gfx, "\u{E737}", icon_rect, pal.text.scale_alpha(op), 16.0);
                    }
                }
                *cursor_x += (sp - item_sp).max(0.0);
            }
            widget_ids::SYSTEM_TRAY => {
                let rect = RectF::new(*cursor_x, btn_y, w, btn_h);
                let ht = widget_hov(widget_hover_lerp, &DockAction::SystemTray);
                if ht > 0.01 {
                    fill_rounded_rect(dc, rect, btn_r, pal.hover.scale_alpha(op * ht));
                }
                draw_glyph(dc, gfx, "\u{E70E}", rect, pal.text.scale_alpha(0.9 * op), 11.5);
                hits.push(HitRegion { rect, action: DockAction::SystemTray });
                *cursor_x += w + sp;
            }
            widget_ids::SYSTEM_VOLUME => {
                let rect = RectF::new(*cursor_x, btn_y, w, btn_h);
                let ht = widget_hov(widget_hover_lerp, &DockAction::Volume);
                if ht > 0.01 {
                    fill_rounded_rect(dc, rect, btn_r, pal.hover.scale_alpha(op * ht));
                }
                let col = if status.is_muted { pal.muted } else { pal.text };
                draw_glyph(dc, gfx, status.volume_glyph, rect, col.scale_alpha(op), 14.5);
                hits.push(HitRegion { rect, action: DockAction::Volume });
                *cursor_x += w + sp;
            }
            widget_ids::NETWORK_STATUS => {
                let rect = RectF::new(*cursor_x, btn_y, w, btn_h);
                let ht = widget_hov(widget_hover_lerp, &DockAction::Network);
                if ht > 0.01 {
                    fill_rounded_rect(dc, rect, btn_r, pal.hover.scale_alpha(op * ht));
                }
                let col = if status.network.is_online { pal.text } else { pal.muted };
                draw_glyph(dc, gfx, status.network.glyph, rect, col.scale_alpha(op), 14.5);
                hits.push(HitRegion { rect, action: DockAction::Network });
                *cursor_x += w + sp;
            }
            widget_ids::BATTERY_STATUS => {
                let rect = RectF::new(*cursor_x, btn_y, w, btn_h);
                let ht = widget_hov(widget_hover_lerp, &DockAction::Battery);
                if ht > 0.01 {
                    fill_rounded_rect(dc, rect, btn_r, pal.hover.scale_alpha(op * ht));
                }
                draw_glyph(dc, gfx, status.battery.glyph, RectF::new(rect.x + 2.0, rect.y, 20.0, rect.h), pal.text.scale_alpha(op), 13.5);
                draw_text(
                    dc,
                    gfx,
                    &format!("{}%", status.battery.percent),
                    RectF::new(rect.x + 22.0, rect.y, rect.w - 24.0, rect.h),
                    pal.text.scale_alpha(op),
                    &pal.font_family,
                    11.0,
                    Weight::SemiBold,
                    HAlign::Left,
                    VAlign::Center,
                    false,
                );
                hits.push(HitRegion { rect, action: DockAction::Battery });
                *cursor_x += w + sp;
            }
            widget_ids::CONTROL_CENTER => {
                let rect = RectF::new(*cursor_x, btn_y, w, btn_h);
                let ht = widget_hov(widget_hover_lerp, &DockAction::ControlCenter);
                if ht > 0.01 {
                    fill_rounded_rect(dc, rect, btn_r, pal.hover.scale_alpha(op * ht));
                }
                draw_glyph(dc, gfx, "\u{E9E9}", rect, pal.text.scale_alpha(op), 14.5);
                hits.push(HitRegion { rect, action: DockAction::ControlCenter });
                *cursor_x += w + sp;
            }
            widget_ids::CLOCK => {
                let rect = RectF::new(*cursor_x, btn_y, w, btn_h);
                let ht = widget_hov(widget_hover_lerp, &DockAction::Clock);
                if ht > 0.01 {
                    fill_rounded_rect(dc, rect, btn_r, pal.hover.scale_alpha(op * ht));
                }
                let now = win32::local_now();
                let time_str = if cfg.show_seconds {
                    format!("{:02}:{:02}:{:02}", now.hour, now.minute, now.second)
                } else {
                    format!("{:02}:{:02}", now.hour, now.minute)
                };
                if cfg.show_date {
                    let date_str = format!("{:02}.{:02}.{:04}", now.day, now.month, now.year);
                    draw_text(
                        dc,
                        gfx,
                        &time_str,
                        RectF::new(rect.x, rect.y + 1.0, rect.w, rect.h * 0.54),
                        pal.text.scale_alpha(op),
                        &pal.font_family,
                        12.0,
                        Weight::SemiBold,
                        HAlign::Center,
                        VAlign::Center,
                        false,
                    );
                    draw_text(
                        dc,
                        gfx,
                        &date_str,
                        RectF::new(rect.x, rect.y + rect.h * 0.52, rect.w, rect.h * 0.46),
                        pal.muted.scale_alpha(op),
                        &pal.font_family,
                        10.0,
                        Weight::Normal,
                        HAlign::Center,
                        VAlign::Center,
                        false,
                    );
                } else {
                    draw_text(
                        dc,
                        gfx,
                        &time_str,
                        rect,
                        pal.text.scale_alpha(op),
                        &pal.font_family,
                        13.0,
                        Weight::SemiBold,
                        HAlign::Center,
                        VAlign::Center,
                        false,
                    );
                }
                hits.push(HitRegion { rect, action: DockAction::Clock });
                *cursor_x += w + sp;
            }
            widget_ids::SETTINGS_BUTTON => {
                let rect = RectF::new(*cursor_x, btn_y, w, btn_h);
                let ht = widget_hov(widget_hover_lerp, &DockAction::Settings);
                if ht > 0.01 {
                    fill_rounded_rect(dc, rect, btn_r, pal.hover.scale_alpha(op * ht));
                }
                draw_glyph(dc, gfx, "\u{E713}", rect, pal.text.scale_alpha(0.9 * op), 14.0);
                hits.push(HitRegion { rect, action: DockAction::Settings });
                *cursor_x += w + sp;
            }
            widget_ids::SHOW_DESKTOP => {
                let rect = RectF::new(*cursor_x, btn_y + 4.0, 6.0, btn_h - 8.0);
                let ht = widget_hov(widget_hover_lerp, &DockAction::ShowDesktop);
                let col = Rgba::new(
                    lerp(pal.border.r, pal.accent.r, ht),
                    lerp(pal.border.g, pal.accent.g, ht),
                    lerp(pal.border.b, pal.accent.b, ht),
                    lerp(pal.border.a * 0.75, pal.accent.a, ht) * op,
                );
                fill_rounded_rect(dc, rect, 3.0, col);
                hits.push(HitRegion { rect: RectF::new(*cursor_x - 2.0, btn_y, 12.0, btn_h), action: DockAction::ShowDesktop });
                *cursor_x += w + sp;
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_floating_media_panel(
    surf: &DCompSurface,
    gfx: &GfxContext,
    pal: &ThemePalette,
    rect: RectF,
    radius: f32,
    media: &MediaState,
    tr: bool,
    op: f32,
    eq_phase: f32,
    eq_level: f32,
    widget_hover_lerp: &HashMap<u8, f32>,
    hits: &mut Vec<HitRegion<DockAction>>,
) {
    let dc = &surf.dc;
    draw_liquid_glass_panel(dc, rect, radius, pal, op);

    // 1. Subtle Ambient Album-Art Color Glow softly bleeding across the glass surface
    let glow_col = if let Some((r, g, b)) = media.dominant_rgb {
        Rgba::new(r, g, b, 1.0)
    } else {
        pal.accent
    };
    if media.has_media {
        fill_linear_gradient_rounded(
            dc,
            rect.inset(0.8),
            (radius - 0.8).max(0.0),
            (rect.x, rect.y + rect.h * 0.5),
            (rect.x + rect.w * 0.78, rect.y + rect.h * 0.5),
            &[
                (0.0, glow_col.with_alpha(0.24 * op)),
                (0.42, glow_col.with_alpha(0.09 * op)),
                (1.0, glow_col.with_alpha(0.0)),
            ],
        );
        // Subtle tinted rim accent on the left edge
        stroke_rounded_rect(
            dc,
            rect.inset(0.6),
            (radius - 0.6).max(0.0),
            glow_col.with_alpha(0.22 * op),
            0.85,
        );
    }

    let art_sz = (rect.h - 15.0).clamp(24.0, 38.0);
    let art_rect = RectF::new(rect.x + 8.0, rect.y + (rect.h - art_sz) * 0.5 - 0.6, art_sz, art_sz);
    fill_rounded_rect(dc, art_rect, 7.0, Rgba::new(1.0, 1.0, 1.0, 0.08 * op));
    if let Some(ref bmp) = media.album_art {
        draw_cached_icon_bitmap(surf, bmp, art_rect, op);
    } else {
        draw_glyph(dc, gfx, "\u{E8D6}", art_rect, glow_col.scale_alpha(0.9 * op), 15.0);
    }

    let btn_sz = 24.0;
    let by = rect.y + (rect.h - btn_sz) * 0.5 - 0.6;
    let next_r = RectF::new(rect.x + rect.w - btn_sz - 7.0, by, btn_sz, btn_sz);
    let play_r = RectF::new(next_r.x - btn_sz - 2.0, by, btn_sz, btn_sz);
    let prev_r = RectF::new(play_r.x - btn_sz - 2.0, by, btn_sz, btn_sz);

    // 2. Minimal 4-Bar Apple Music Style Live Equalizer right beside the track info
    let eq_w = if media.has_media { 18.0 } else { 0.0 };
    let eq_x = prev_r.x - eq_w - 3.0;
    if media.has_media {
        let eq_base_y = rect.y + rect.h * 0.5 + 5.5;
        let max_bar_h = 12.0;
        let freqs = [3.1f32, 4.4, 3.6, 5.1];
        let phases = [0.0f32, 1.45, 2.8, 4.15];
        for i in 0..4 {
            let wave = 0.5 + 0.5 * (eq_phase * freqs[i] + phases[i]).sin();
            let h = lerp(2.4, 3.2 + wave * (max_bar_h - 3.2), eq_level);
            let bx = eq_x + i as f32 * 4.0;
            let bar_r = RectF::new(bx, eq_base_y - h, 2.2, h);
            let alpha = lerp(0.38, 0.92, eq_level) * op;
            fill_rounded_rect(dc, bar_r, 1.1, glow_col.with_alpha(alpha));
        }
    }

    let text_x = art_rect.x + art_rect.w + 8.0;
    let text_w = (eq_x - text_x - 4.0).max(20.0);

    let m_title = if media.has_media { media.title.as_str() } else { t(tr, "No media playing", "Medya çalmıyor") };
    let m_artist = if media.has_media { media.artist.as_str() } else { t(tr, "Spotify, YouTube or browser", "Spotify, YouTube veya tarayıcı") };
    draw_text(
        dc,
        gfx,
        m_title,
        RectF::new(text_x, rect.y + 5.0, text_w, rect.h * 0.44),
        pal.text.scale_alpha(op),
        &pal.font_family,
        11.5,
        Weight::SemiBold,
        HAlign::Left,
        VAlign::Center,
        false,
    );
    draw_text(
        dc,
        gfx,
        m_artist,
        RectF::new(text_x, rect.y + rect.h * 0.46, text_w, rect.h * 0.40),
        pal.muted.scale_alpha(op),
        &pal.font_family,
        10.0,
        Weight::Normal,
        HAlign::Left,
        VAlign::Center,
        false,
    );

    let btns = [
        (prev_r, "\u{E892}", DockAction::MediaPrev, false),
        (play_r, if media.is_playing { "\u{E769}" } else { "\u{E768}" }, DockAction::MediaPlayPause, true),
        (next_r, "\u{E893}", DockAction::MediaNext, false),
    ];
    for (br, glyph, act, is_play) in btns {
        let ht = widget_hov(widget_hover_lerp, &act);
        if is_play {
            let bg = Rgba::new(
                lerp(pal.hover.r, glow_col.r, ht),
                lerp(pal.hover.g, glow_col.g, ht),
                lerp(pal.hover.b, glow_col.b, ht),
                lerp(pal.hover.a * 0.9, 0.46, ht) * op,
            );
            fill_rounded_rect(dc, br, 12.0, bg);
        } else if ht > 0.01 {
            fill_rounded_rect(dc, br, 12.0, pal.hover.scale_alpha(op * ht));
        }
        draw_glyph(dc, gfx, glyph, br, pal.text.scale_alpha(op), if is_play { 11.5 } else { 10.5 });
        hits.push(HitRegion { rect: br, action: act });
    }

    // 3. Sleek Bottom-Edge Song Progress Line (interpolated smoothly from SMTC timeline!)
    if let Some(prog) = media.live_progress() {
        let pad_x = (radius * 0.72).clamp(10.0, 18.0);
        let track_w = (rect.w - pad_x * 2.0).max(20.0);
        let bar_y = rect.y + rect.h - 3.6;
        let track_r = RectF::new(rect.x + pad_x, bar_y, track_w, 2.2);
        fill_rounded_rect(dc, track_r, 1.1, Rgba::new(1.0, 1.0, 1.0, 0.13 * op));
        let fill_w = (track_w * prog).clamp(0.0, track_w);
        if fill_w > 1.0 {
            fill_rounded_rect(
                dc,
                RectF::new(track_r.x, track_r.y, fill_w, track_r.h),
                1.1,
                glow_col.with_alpha(0.92 * op),
            );
        }
    }
}
