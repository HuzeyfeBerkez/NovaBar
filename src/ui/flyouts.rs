use crate::config::{BarPosition, TaskbarConfig};
use crate::gfx::d2d::{GfxContext, HAlign, VAlign, Weight};
use crate::gfx::surface::DCompSurface;
use crate::gfx::theme::{
    draw_cached_icon_bitmap, draw_glass_card, draw_glyph, draw_liquid_glass_panel,
    draw_modern_slider, draw_text, draw_thin_scrollbar, ease_out_quart, fill_circle,
    fill_rounded_rect, lerp, stroke_rounded_rect, RectF, Rgba, ThemePalette,
};
use crate::i18n::{month_name, t, weekday_name, weekday_short_headers};
use crate::services::tray_proxy::BackgroundTrayApp;
use crate::ui::{create_dcomp_popup, register_window_class, HitRegion};
use crate::win32;
use crate::win32::audio::{AppAudioSession, AudioDeviceInfo};
use crate::win32::media::MediaState;
use crate::win32::radios::{NetworkInfo, RadioSnapshot, SystemMetrics};
use std::time::Instant;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE;
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, SetForegroundWindow, SetWindowPos, ShowWindow, HWND_TOPMOST, SWP_NOACTIVATE,
    SW_SHOW,
};

pub const FLYOUT_CLASS: &str = "NovaBar_Flyout_Rust";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlyoutKind {
    ControlCenter,
    Volume,
    Network,
    Calendar,
    Tray,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FlyoutAction {
    // Control Center
    ToggleWifi,
    ToggleBluetooth,
    ToggleDarkMode,
    ToggleKeepAwake,
    TakeScreenshot,
    LockPc,
    OpenTaskManager,
    OpenDisplaySettings,
    OpenSoundSettings,
    OpenNetworkSettings,
    OpenNovaSettings,
    MediaPrev,
    MediaPlayPause,
    MediaNext,
    SetVolumeSlider(RectF),
    SetBrightnessSlider(RectF),
    ToggleMute,
    // Volume accordions + Per-App Volume Mixer
    ToggleAppsAccordion,
    ToggleOutputAccordion,
    ToggleInputAccordion,
    SetAppVolumeSlider { key: String, is_sys: bool, rect: RectF },
    ToggleAppMute { key: String, is_sys: bool },
    SelectOutputDevice(String),
    SelectInputDevice(String),
    // Calendar & Pomodoro / Stopwatch
    CalPrevMonth,
    CalNextMonth,
    CalToday,
    TimerModePomodoro,
    TimerModeStopwatch,
    TimerStartStop,
    TimerReset,
    TimerPresetMinutes(i32),
    // Tray grid
    TrayApp(usize),
}

pub struct FlyoutData {
    pub volume_percent: i32,
    pub is_muted: bool,
    pub volume_glyph: &'static str,
    pub brightness_percent: i32,
    pub brightness_supported: bool,
    pub is_dark_mode: bool,
    pub is_keep_awake: bool,
    pub radios: RadioSnapshot,
    pub network: NetworkInfo,
    pub media: MediaState,
    pub metrics: SystemMetrics,
    pub output_devices: Vec<AudioDeviceInfo>,
    pub input_devices: Vec<AudioDeviceInfo>,
    pub app_sessions: Vec<AppAudioSession>,
    pub tray_apps: Vec<BackgroundTrayApp>,
}

pub struct FlyoutHost {
    pub kind: Option<FlyoutKind>,
    pub hwnd: HWND,
    surface: Option<DCompSurface>,
    anchor_px: (i32, i32),
    win_rect_px: (i32, i32, i32, i32),
    dpi_scale: f32,
    opened_at: Instant,
    closing_at: Option<Instant>,
    last_closed_kind: Option<FlyoutKind>,
    last_closed_at: Option<Instant>,
    pub hit_regions: Vec<HitRegion<FlyoutAction>>,
    hover_idx: Option<usize>,
    dragging_slider: Option<FlyoutAction>,

    // Volume accordion smooth animation state
    pub apps_expanded: bool,
    pub output_expanded: bool,
    pub input_expanded: bool,
    apps_anim: f32,
    output_anim: f32,
    input_anim: f32,
    accordion_vel: f32,
    last_anim_tick: Instant,
    pub scroll_y: f32,
    target_scroll_y: f32,
    scroll_vel: f32,
    max_scroll_y: f32,

    // Calendar & Timer state
    pub cal_year: i32,
    pub cal_month: u32,
    pub is_stopwatch: bool,
    pub timer_running: bool,
    pub pomodoro_target_secs: i32,
    pub timer_elapsed_secs: f32,
    pub timer_last_tick: Instant,
}

impl FlyoutHost {
    pub fn new(wnd_proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT) -> Self {
        register_window_class(FLYOUT_CLASS, wnd_proc);
        let now = win32::local_now();
        Self {
            kind: None,
            hwnd: HWND::default(),
            surface: None,
            anchor_px: (0, 0),
            win_rect_px: (0, 0, 0, 0),
            dpi_scale: 1.0,
            opened_at: Instant::now(),
            closing_at: None,
            last_closed_kind: None,
            last_closed_at: None,
            hit_regions: Vec::new(),
            hover_idx: None,
            dragging_slider: None,
            apps_expanded: false,
            output_expanded: false,
            input_expanded: false,
            apps_anim: 0.0,
            output_anim: 0.0,
            input_anim: 0.0,
            accordion_vel: 0.0,
            last_anim_tick: Instant::now(),
            scroll_y: 0.0,
            target_scroll_y: 0.0,
            scroll_vel: 0.0,
            max_scroll_y: 0.0,
            cal_year: now.year,
            cal_month: now.month,
            is_stopwatch: false,
            timer_running: false,
            pomodoro_target_secs: 25 * 60,
            timer_elapsed_secs: 0.0,
            timer_last_tick: Instant::now(),
        }
    }

    pub fn is_open(&self) -> bool {
        !self.hwnd.is_invalid() && self.closing_at.is_none()
    }

    pub fn can_close_on_deactivate(&self) -> bool {
        self.opened_at.elapsed().as_millis() >= 140
    }

    pub fn is_kind_open(&self, kind: FlyoutKind) -> bool {
        self.is_open() && self.kind == Some(kind)
    }

    /// 320ms toggle-close guard so clicking the same taskbar icon cleanly closes instead of immediately reopening!
    pub fn was_just_closed(&self, kind: FlyoutKind) -> bool {
        if self.last_closed_kind != Some(kind) {
            return false;
        }
        self.last_closed_at
            .map(|t| t.elapsed().as_millis() < 320)
            .unwrap_or(false)
    }

    pub fn open(
        &mut self,
        gfx: &GfxContext,
        cfg: &TaskbarConfig,
        kind: FlyoutKind,
        anchor_x_px: i32,
        anchor_y_px: i32,
        data: &FlyoutData,
    ) {
        self.destroy_immediately();

        let mon = win32::monitor_from_point(POINT { x: anchor_x_px, y: anchor_y_px })
            .or_else(win32::primary_monitor);
        let dpi = mon.as_ref().map(|m| m.dpi_scale).unwrap_or(1.0);
        self.dpi_scale = dpi;
        self.anchor_px = (anchor_x_px, anchor_y_px);
        self.kind = Some(kind);
        self.apps_expanded = false;
        self.output_expanded = false;
        self.input_expanded = false;
        self.apps_anim = 0.0;
        self.output_anim = 0.0;
        self.input_anim = 0.0;
        self.accordion_vel = 0.0;
        self.scroll_y = 0.0;
        self.target_scroll_y = 0.0;
        self.scroll_vel = 0.0;
        self.hover_idx = None;
        self.dragging_slider = None;

        if kind == FlyoutKind::Calendar {
            let now = win32::local_now();
            self.cal_year = now.year;
            self.cal_month = now.month;
        }

        let (w_dip, h_dip) = self.compute_desired_size_dip(cfg, data);
        let (x_px, y_px, w_px, h_px) = self.compute_window_rect_px(cfg, w_dip, h_dip, mon.as_ref());
        self.win_rect_px = (x_px, y_px, w_px, h_px);

        // Activatable = true so WM_ACTIVATE(WA_INACTIVE) cleanly detects outside clicks!
        if let Some(hwnd) = create_dcomp_popup(FLYOUT_CLASS, "NovaBar_Flyout", x_px, y_px, w_px, h_px, true) {
            if let Ok(surf) = DCompSurface::new(gfx, hwnd, w_px as u32, h_px as u32, dpi) {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_SHOW);
                    let _ = SetForegroundWindow(hwnd);
                }
                self.hwnd = hwnd;
                self.surface = Some(surf);
                self.opened_at = Instant::now();
                self.closing_at = None;
                self.render(gfx, cfg, data);
            } else {
                unsafe { let _ = DestroyWindow(hwnd); }
                self.kind = None;
            }
        } else {
            self.kind = None;
        }
    }

    pub fn begin_close(&mut self) {
        if !self.hwnd.is_invalid() && self.closing_at.is_none() {
            self.closing_at = Some(Instant::now());
            self.last_closed_kind = self.kind;
            self.last_closed_at = Some(Instant::now());
            self.dragging_slider = None;
        }
    }

    pub fn destroy_immediately(&mut self) {
        self.surface = None;
        if !self.hwnd.is_invalid() {
            unsafe { let _ = DestroyWindow(self.hwnd); }
            self.hwnd = HWND::default();
        }
        self.kind = None;
        self.closing_at = None;
        self.hit_regions.clear();
        self.hover_idx = None;
        self.dragging_slider = None;
    }

    pub fn needs_animation(&self) -> bool {
        if self.hwnd.is_invalid() {
            return false;
        }
        if self.closing_at.is_some() || self.opened_at.elapsed().as_millis() < 295 {
            return true;
        }
        if self.kind == Some(FlyoutKind::Volume) {
            let at = if self.apps_expanded { 1.0 } else { 0.0 };
            let ot = if self.output_expanded { 1.0 } else { 0.0 };
            let it = if self.input_expanded { 1.0 } else { 0.0 };
            if (self.apps_anim - at).abs() > 0.008
                || (self.output_anim - ot).abs() > 0.008
                || (self.input_anim - it).abs() > 0.008
                || (self.scroll_y - self.target_scroll_y).abs() > 0.35
            {
                return true;
            }
        }
        false
    }

    pub fn tick_timer(&mut self) -> bool {
        let now = Instant::now();
        let dt = now.duration_since(self.timer_last_tick).as_secs_f32().min(1.0);
        self.timer_last_tick = now;
        if self.timer_running {
            self.timer_elapsed_secs += dt;
            if !self.is_stopwatch && self.timer_elapsed_secs >= self.pomodoro_target_secs as f32 {
                self.timer_elapsed_secs = self.pomodoro_target_secs as f32;
                self.timer_running = false;
            }
            return self.kind == Some(FlyoutKind::Calendar);
        }
        false
    }

    pub fn tick_and_render(&mut self, gfx: &GfxContext, cfg: &TaskbarConfig, data: &FlyoutData) {
        if self.hwnd.is_invalid() {
            return;
        }
        if let Some(closed) = self.closing_at {
            if closed.elapsed().as_millis() >= 190 {
                self.destroy_immediately();
                return;
            }
        }

        // Frame-rate-independent smooth 120fps accordion & kinetic scroll animation for Volume Flyout!
        if self.kind == Some(FlyoutKind::Volume) {
            let now = Instant::now();
            let dt = now.duration_since(self.last_anim_tick).as_secs_f32().clamp(0.001, 0.05);
            self.last_anim_tick = now;
            let k = 1.0 - (-13.5 * dt).exp();
            let k_scroll = 1.0 - (-15.0 * dt).exp();
            let at = if self.apps_expanded { 1.0 } else { 0.0 };
            let ot = if self.output_expanded { 1.0 } else { 0.0 };
            let it = if self.input_expanded { 1.0 } else { 0.0 };
            let mut changed = false;
            let mut acc_v = 0.0f32;
            if (self.apps_anim - at).abs() > 0.004 {
                let prev = self.apps_anim;
                self.apps_anim += (at - self.apps_anim) * k;
                if (self.apps_anim - at).abs() <= 0.007 {
                    self.apps_anim = at;
                }
                acc_v = acc_v.max(((self.apps_anim - prev) / dt).abs());
                changed = true;
            }
            if (self.output_anim - ot).abs() > 0.004 {
                let prev = self.output_anim;
                self.output_anim += (ot - self.output_anim) * k;
                if (self.output_anim - ot).abs() <= 0.007 {
                    self.output_anim = ot;
                }
                acc_v = acc_v.max(((self.output_anim - prev) / dt).abs());
                changed = true;
            }
            if (self.input_anim - it).abs() > 0.004 {
                let prev = self.input_anim;
                self.input_anim += (it - self.input_anim) * k;
                if (self.input_anim - it).abs() <= 0.007 {
                    self.input_anim = it;
                }
                acc_v = acc_v.max(((self.input_anim - prev) / dt).abs());
                changed = true;
            }
            self.accordion_vel = acc_v;

            if (self.scroll_y - self.target_scroll_y).abs() > 0.25 {
                let prev_s = self.scroll_y;
                self.scroll_y += (self.target_scroll_y - self.scroll_y) * k_scroll;
                if (self.scroll_y - self.target_scroll_y).abs() <= 0.35 {
                    self.scroll_y = self.target_scroll_y;
                }
                self.scroll_vel = ((self.scroll_y - prev_s) / dt).abs();
            } else {
                self.scroll_vel = 0.0;
            }

            if changed {
                self.sync_window_size(cfg, data);
            }
        } else {
            self.accordion_vel = 0.0;
            self.scroll_vel = 0.0;
        }

        self.render(gfx, cfg, data);
    }

    pub fn sync_window_size(&mut self, cfg: &TaskbarConfig, data: &FlyoutData) {
        if self.hwnd.is_invalid() {
            return;
        }
        let mon = win32::monitor_from_point(POINT { x: self.anchor_px.0, y: self.anchor_px.1 })
            .or_else(win32::primary_monitor);
        let (w_dip, h_dip) = self.compute_desired_size_dip(cfg, data);
        let (x_px, y_px, w_px, h_px) = self.compute_window_rect_px(cfg, w_dip, h_dip, mon.as_ref());
        if (x_px, y_px, w_px, h_px) != self.win_rect_px {
            self.win_rect_px = (x_px, y_px, w_px, h_px);
            unsafe {
                let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, x_px, y_px, w_px, h_px, SWP_NOACTIVATE);
            }
            if let Some(ref mut surf) = self.surface {
                surf.ensure_size(w_px as u32, h_px as u32, self.dpi_scale);
            }
        }
    }

    fn compute_desired_size_dip(&self, cfg: &TaskbarConfig, data: &FlyoutData) -> (f32, f32) {
        let pad = 24.0; // outer shadow pad (12 each side)
        match self.kind {
            Some(FlyoutKind::ControlCenter) => {
                let w = (cfg.control_center_width as f32).clamp(300.0, 480.0);
                let mut h = 50.0f32; // header
                if cfg.cc_show_connectivity { h += 82.0; }
                if cfg.cc_show_quick_actions { h += 132.0; }
                if cfg.cc_show_brightness { h += 68.0; }
                if cfg.cc_show_volume { h += 68.0; }
                if cfg.cc_show_media { h += 84.0; }
                if cfg.cc_show_system_stats { h += 66.0; }
                if cfg.cc_show_footer_shortcuts { h += 46.0; }
                (w + pad, h.clamp(160.0, 680.0) + pad)
            }
            Some(FlyoutKind::Volume) => {
                let w = 336.0;
                let app_rows = data.app_sessions.len().max(1) as f32;
                let out_rows = data.output_devices.len().max(1) as f32;
                let in_rows = data.input_devices.len().max(1) as f32;
                let apps_h = (app_rows * 48.0 + 10.0).min(198.0) * self.apps_anim;
                let out_h = (out_rows * 34.0 + 10.0).min(156.0) * self.output_anim;
                let in_h = (in_rows * 34.0 + 10.0).min(156.0) * self.input_anim;
                let h = 112.0 + 52.0 + apps_h + 52.0 + out_h + 52.0 + in_h + 40.0;
                (w + pad, h.min(580.0) + pad)
            }
            Some(FlyoutKind::Network) => (336.0 + pad, 250.0 + pad),
            Some(FlyoutKind::Calendar) => (356.0 + pad, 468.0 + pad),
            Some(FlyoutKind::Tray) => {
                let count = data.tray_apps.len();
                let cols = if count <= 6 { 3 } else { 4 };
                let rows = ((count.max(1) + cols - 1) / cols).min(5);
                let cell = 60.0;
                let w = cols as f32 * cell + 28.0;
                let h = 44.0 + rows as f32 * cell + 18.0;
                (w.max(210.0) + pad, h + pad)
            }
            None => (300.0, 200.0),
        }
    }

    fn compute_window_rect_px(
        &self,
        cfg: &TaskbarConfig,
        w_dip: f32,
        h_dip: f32,
        mon: Option<&win32::MonitorInfo>,
    ) -> (i32, i32, i32, i32) {
        let s = self.dpi_scale;
        let w_px = (w_dip * s).round() as i32;
        let h_px = (h_dip * s).round() as i32;
        let mut x = self.anchor_px.0 - w_px / 2;
        let mut y = if cfg.position == BarPosition::Top {
            self.anchor_px.1 - (8.0 * s) as i32
        } else {
            self.anchor_px.1 - h_px + (10.0 * s) as i32
        };

        if let Some(m) = mon {
            let b = m.bounds;
            let margin = (8.0 * s) as i32;
            if x + w_px > b.right - margin {
                x = b.right - w_px - margin;
            }
            if x < b.left + margin {
                x = b.left + margin;
            }
            if y < b.top + margin {
                y = b.top + margin;
            }
            if y + h_px > b.bottom - margin {
                y = (b.bottom - h_px - margin).max(b.top + margin);
            }
        }
        (x, y, w_px, h_px)
    }

    pub fn on_mouse_move(&mut self, x_px: i32, y_px: i32, gfx: &GfxContext, cfg: &TaskbarConfig, data: &FlyoutData) -> Option<(FlyoutAction, f32)> {
        let dx = x_px as f32 / self.dpi_scale;
        let dy = y_px as f32 / self.dpi_scale;

        if let Some(ref drag) = self.dragging_slider {
            match drag {
                FlyoutAction::SetVolumeSlider(r)
                | FlyoutAction::SetBrightnessSlider(r)
                | FlyoutAction::SetAppVolumeSlider { rect: r, .. } => {
                    let frac = ((dx - r.x) / r.w.max(1.0)).clamp(0.0, 1.0);
                    return Some((drag.clone(), frac));
                }
                _ => {}
            }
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
            self.render(gfx, cfg, data);
        }
        None
    }

    pub fn on_mouse_down(&mut self, x_px: i32, y_px: i32) -> Option<(FlyoutAction, f32)> {
        let dx = x_px as f32 / self.dpi_scale;
        let dy = y_px as f32 / self.dpi_scale;
        let act = self
            .hit_regions
            .iter()
            .rev()
            .find(|r| r.rect.contains(dx, dy))
            .map(|r| r.action.clone())?;

        match &act {
            FlyoutAction::SetVolumeSlider(r)
            | FlyoutAction::SetBrightnessSlider(r)
            | FlyoutAction::SetAppVolumeSlider { rect: r, .. } => {
                let frac = ((dx - r.x) / r.w.max(1.0)).clamp(0.0, 1.0);
                self.dragging_slider = Some(act.clone());
                Some((act, frac))
            }
            _ => Some((act, 0.0)),
        }
    }

    pub fn on_right_click(&self, x_px: i32, y_px: i32) -> Option<FlyoutAction> {
        let dx = x_px as f32 / self.dpi_scale;
        let dy = y_px as f32 / self.dpi_scale;
        self.hit_regions
            .iter()
            .rev()
            .find(|r| r.rect.contains(dx, dy))
            .map(|r| r.action.clone())
    }

    pub fn on_mouse_up(&mut self) {
        self.dragging_slider = None;
    }

    pub fn on_mouse_leave(&mut self, gfx: &GfxContext, cfg: &TaskbarConfig, data: &FlyoutData) {
        if self.hover_idx.is_some() {
            self.hover_idx = None;
            self.render(gfx, cfg, data);
        }
    }

    pub fn on_mouse_wheel(&mut self, delta: i32, _gfx: &GfxContext, _cfg: &TaskbarConfig, _data: &FlyoutData) -> bool {
        if self.max_scroll_y > 0.5 {
            self.target_scroll_y = (self.target_scroll_y - (delta as f32 / 120.0) * 52.0)
                .clamp(0.0, self.max_scroll_y);
            self.last_anim_tick = Instant::now();
            return true;
        }
        false
    }

    pub fn render(&mut self, gfx: &GfxContext, cfg: &TaskbarConfig, data: &FlyoutData) {
        let Some(surf) = self.surface.take() else { return };
        let Some(kind) = self.kind else {
            self.surface = Some(surf);
            return;
        };
        let pal = ThemePalette::from_config(cfg);
        let w = surf.dip_width();
        let h = surf.dip_height();
        let dc = surf.dc.clone();

        let (op, y_off, trans_blur) = if let Some(closed) = self.closing_at {
            let t = (closed.elapsed().as_secs_f32() / 0.185).clamp(0.0, 1.0);
            let e = ease_out_quart(t);
            let vel = if t < 0.85 { 4.0 * (1.0 - t).powi(3) } else { 0.0 };
            (1.0 - e, e * 14.0, (vel * 1.25).min(4.2))
        } else {
            let t = (self.opened_at.elapsed().as_secs_f32() / 0.265).clamp(0.0, 1.0);
            let e = ease_out_quart(t);
            let vel = if t < 0.78 { 4.0 * (1.0 - t).powi(3) } else { 0.0 };
            (e, (1.0 - e) * 18.0, (vel * 1.35).min(4.6))
        };

        let acc_blur = (self.accordion_vel * 0.45).min(2.8);
        let scr_blur = (self.scroll_vel * 0.0045).min(2.2);
        let blur_sd = if cfg.enable_motion_blur {
            trans_blur.max(acc_blur).max(scr_blur)
        } else {
            0.0
        };

        let pad = 12.0;
        let panel = RectF::new(pad, pad + y_off, w - pad * 2.0, h - pad * 2.0);
        let radius = if kind == FlyoutKind::ControlCenter {
            (cfg.control_center_corner_radius as f32).clamp(10.0, 32.0)
        } else {
            18.0
        };

        self.hit_regions.clear();
        self.max_scroll_y = 0.0;

        surf.begin_draw_blurred(blur_sd, 90.0);
        draw_liquid_glass_panel(&surf.dc, panel, radius, &pal, op);

        let tr = cfg.is_tr();
        match kind {
            FlyoutKind::ControlCenter => self.render_control_center(&surf, gfx, cfg, &pal, panel, data, op),
            FlyoutKind::Volume => self.render_volume(&surf, gfx, &pal, panel, data, tr, op),
            FlyoutKind::Network => self.render_network(&dc, gfx, &pal, panel, data, tr, op),
            FlyoutKind::Calendar => self.render_calendar(&dc, gfx, &pal, panel, tr, op),
            FlyoutKind::Tray => self.render_tray(&surf, gfx, &pal, panel, data, tr, op),
        }

        surf.end_draw(gfx);
        self.surface = Some(surf);
    }

    fn is_hovered(&self, idx: usize) -> bool {
        self.hover_idx == Some(idx)
    }

    fn push_hit(&mut self, rect: RectF, action: FlyoutAction) -> bool {
        let idx = self.hit_regions.len();
        self.hit_regions.push(HitRegion { rect, action });
        self.is_hovered(idx)
    }

    fn render_control_center(
        &mut self,
        surf: &DCompSurface,
        gfx: &GfxContext,
        cfg: &TaskbarConfig,
        pal: &ThemePalette,
        panel: RectF,
        data: &FlyoutData,
        op: f32,
    ) {
        let tr = cfg.is_tr();
        let dc = &surf.dc;
        let x = panel.x + 16.0;
        let cw = panel.w - 32.0;
        let mut y = panel.y + 14.0;

        // Header
        draw_text(&dc, gfx, t(tr, "Control Center", "Kontrol Merkezi"), RectF::new(x, y, cw - 36.0, 26.0), pal.text.scale_alpha(op), &pal.font_family, 14.5, Weight::Bold, HAlign::Left, VAlign::Center, false);
        let gear_r = RectF::new(x + cw - 28.0, y, 28.0, 26.0);
        let gear_hov = self.push_hit(gear_r, FlyoutAction::OpenNovaSettings);
        if gear_hov {
            fill_rounded_rect(&dc, gear_r, 8.0, pal.hover.scale_alpha(op));
        }
        draw_glyph(&dc, gfx, "\u{E713}", gear_r, pal.muted.scale_alpha(op), 13.0);
        y += 34.0;

        // 1. Connectivity (Wi-Fi + Bluetooth Pill Cards)
        if cfg.cc_show_connectivity {
            let half = (cw - 10.0) * 0.5;
            let wifi_r = RectF::new(x, y, half, 68.0);
            let bt_r = RectF::new(x + half + 10.0, y, half, 68.0);

            let wifi_hov = self.push_hit(wifi_r, FlyoutAction::ToggleWifi);
            let wifi_active = data.radios.wifi_on || data.network.is_online;
            draw_glass_card(&dc, wifi_r, 14.0, pal, wifi_active, wifi_hov, op);
            fill_circle(&dc, wifi_r.x + 24.0, wifi_r.y + 34.0, 15.0, if wifi_active { pal.accent.scale_alpha(op) } else { Rgba::new(1.0, 1.0, 1.0, 0.14 * op) });
            draw_glyph(&dc, gfx, data.network.glyph, RectF::new(wifi_r.x + 9.0, wifi_r.y + 19.0, 30.0, 30.0), if wifi_active { pal.on_accent(op) } else { Rgba::new(1.0, 1.0, 1.0, op) }, 14.0);
            draw_text(&dc, gfx, if data.radios.has_wifi { "Wi-Fi" } else { t(tr, "Network", "Ağ") }, RectF::new(wifi_r.x + 46.0, wifi_r.y + 15.0, wifi_r.w - 52.0, 19.0), pal.text.scale_alpha(op), &pal.font_family, 12.5, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
            let wsub = if data.radios.has_wifi {
                if data.radios.wifi_on { t(tr, "On", "Açık") } else { t(tr, "Off", "Kapalı") }
            } else if data.network.is_online {
                "Ethernet"
            } else {
                t(tr, "Disconnected", "Bağlı değil")
            };
            draw_text(&dc, gfx, wsub, RectF::new(wifi_r.x + 46.0, wifi_r.y + 35.0, wifi_r.w - 52.0, 16.0), pal.muted.scale_alpha(op), &pal.font_family, 10.5, Weight::Normal, HAlign::Left, VAlign::Center, false);

            let bt_hov = self.push_hit(bt_r, FlyoutAction::ToggleBluetooth);
            draw_glass_card(&dc, bt_r, 14.0, pal, data.radios.bluetooth_on, bt_hov, op);
            fill_circle(&dc, bt_r.x + 24.0, bt_r.y + 34.0, 15.0, if data.radios.bluetooth_on { pal.accent.scale_alpha(op) } else { Rgba::new(1.0, 1.0, 1.0, 0.14 * op) });
            draw_glyph(&dc, gfx, "\u{E702}", RectF::new(bt_r.x + 9.0, bt_r.y + 19.0, 30.0, 30.0), if data.radios.bluetooth_on { pal.on_accent(op) } else { Rgba::new(1.0, 1.0, 1.0, op) }, 14.0);
            draw_text(&dc, gfx, "Bluetooth", RectF::new(bt_r.x + 46.0, bt_r.y + 15.0, bt_r.w - 52.0, 19.0), pal.text.scale_alpha(op), &pal.font_family, 12.5, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
            let bsub = if !data.radios.has_bluetooth {
                t(tr, "Not found", "Bulunamadı")
            } else if data.radios.bluetooth_on {
                t(tr, "On", "Açık")
            } else {
                t(tr, "Off", "Kapalı")
            };
            draw_text(&dc, gfx, bsub, RectF::new(bt_r.x + 46.0, bt_r.y + 35.0, bt_r.w - 52.0, 16.0), pal.muted.scale_alpha(op), &pal.font_family, 10.5, Weight::Normal, HAlign::Left, VAlign::Center, false);
            y += 78.0;
        }

        // 2. Quick Actions (Dark Mode, Keep Awake + Screenshot, Lock, TaskMgr, Display)
        if cfg.cc_show_quick_actions {
            let half = (cw - 10.0) * 0.5;
            let dark_r = RectF::new(x, y, half, 54.0);
            let awake_r = RectF::new(x + half + 10.0, y, half, 54.0);

            let dh = self.push_hit(dark_r, FlyoutAction::ToggleDarkMode);
            draw_glass_card(&dc, dark_r, 13.0, pal, data.is_dark_mode, dh, op);
            draw_glyph(&dc, gfx, "\u{E708}", RectF::new(dark_r.x + 10.0, dark_r.y, 26.0, 54.0), pal.text.scale_alpha(op), 15.0);
            draw_text(&dc, gfx, t(tr, "Dark Mode", "Koyu Tema"), RectF::new(dark_r.x + 40.0, dark_r.y + 10.0, dark_r.w - 46.0, 18.0), pal.text.scale_alpha(op), &pal.font_family, 12.0, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
            draw_text(&dc, gfx, if data.is_dark_mode { t(tr, "Active", "Aktif") } else { t(tr, "Light Mode", "Açık Mod") }, RectF::new(dark_r.x + 40.0, dark_r.y + 28.0, dark_r.w - 46.0, 16.0), pal.muted.scale_alpha(op), &pal.font_family, 10.0, Weight::Normal, HAlign::Left, VAlign::Center, false);

            let ah = self.push_hit(awake_r, FlyoutAction::ToggleKeepAwake);
            draw_glass_card(&dc, awake_r, 13.0, pal, data.is_keep_awake, ah, op);
            draw_glyph(&dc, gfx, "\u{E706}", RectF::new(awake_r.x + 10.0, awake_r.y, 26.0, 54.0), pal.text.scale_alpha(op), 15.0);
            draw_text(&dc, gfx, t(tr, "Keep Awake", "Uyanık Tut"), RectF::new(awake_r.x + 40.0, awake_r.y + 10.0, awake_r.w - 46.0, 18.0), pal.text.scale_alpha(op), &pal.font_family, 12.0, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
            draw_text(&dc, gfx, if data.is_keep_awake { t(tr, "On", "Açık") } else { t(tr, "Off", "Kapalı") }, RectF::new(awake_r.x + 40.0, awake_r.y + 28.0, awake_r.w - 46.0, 16.0), pal.muted.scale_alpha(op), &pal.font_family, 10.0, Weight::Normal, HAlign::Left, VAlign::Center, false);
            y += 62.0;

            let q_w = (cw - 24.0) / 4.0;
            let quicks = [
                ("\u{F407}", t(tr, "Snip", "Ekran Al"), FlyoutAction::TakeScreenshot),
                ("\u{E72E}", t(tr, "Lock", "Kilitle"), FlyoutAction::LockPc),
                ("\u{E9D9}", t(tr, "Task Mgr", "Görev Y."), FlyoutAction::OpenTaskManager),
                ("\u{E7F4}", t(tr, "Display", "Ekran"), FlyoutAction::OpenDisplaySettings),
            ];
            for (i, (glyph, label, act)) in quicks.into_iter().enumerate() {
                let qr = RectF::new(x + i as f32 * (q_w + 8.0), y, q_w, 58.0);
                let qh = self.push_hit(qr, act);
                draw_glass_card(&dc, qr, 12.0, pal, false, qh, op);
                draw_glyph(&dc, gfx, glyph, RectF::new(qr.x, qr.y + 6.0, qr.w, 26.0), pal.text.scale_alpha(op), 15.0);
                draw_text(&dc, gfx, label, RectF::new(qr.x + 2.0, qr.y + 34.0, qr.w - 4.0, 18.0), pal.muted.scale_alpha(op), &pal.font_family, 10.0, Weight::Normal, HAlign::Center, VAlign::Center, false);
            }
            y += 68.0;
        }

        // 3. Brightness Slider (DDC/CI)
        if cfg.cc_show_brightness {
            let card = RectF::new(x, y, cw, 58.0);
            draw_glass_card(&dc, card, 14.0, pal, false, false, op);
            draw_text(&dc, gfx, t(tr, "Brightness", "Parlaklık"), RectF::new(card.x + 14.0, card.y + 6.0, 120.0, 18.0), pal.text.scale_alpha(op), &pal.font_family, 11.5, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
            let btxt = if data.brightness_supported { format!("{}%", data.brightness_percent) } else { t(tr, "No DDC/CI", "DDC/CI yok").into() };
            draw_text(&dc, gfx, &btxt, RectF::new(card.x + card.w - 94.0, card.y + 6.0, 80.0, 18.0), pal.muted.scale_alpha(op), &pal.font_family, 11.0, Weight::Normal, HAlign::Right, VAlign::Center, false);
            draw_glyph(&dc, gfx, "\u{E706}", RectF::new(card.x + 10.0, card.y + 28.0, 24.0, 22.0), pal.text.scale_alpha(op), 13.5);
            let srect = RectF::new(card.x + 40.0, card.y + 28.0, card.w - 54.0, 22.0);
            let sh = self.push_hit(srect, FlyoutAction::SetBrightnessSlider(srect));
            draw_modern_slider(&dc, srect, data.brightness_percent as f32 / 100.0, pal.accent, sh, op);
            y += 66.0;
        }

        // 4. Volume Slider
        if cfg.cc_show_volume {
            let card = RectF::new(x, y, cw, 58.0);
            draw_glass_card(&dc, card, 14.0, pal, false, false, op);
            draw_text(&dc, gfx, t(tr, "Volume", "Ses Düzeyi"), RectF::new(card.x + 14.0, card.y + 6.0, 120.0, 18.0), pal.text.scale_alpha(op), &pal.font_family, 11.5, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
            let vtxt = if data.is_muted { t(tr, "Muted", "Sessiz").into() } else { format!("{}%", data.volume_percent) };
            draw_text(&dc, gfx, &vtxt, RectF::new(card.x + card.w - 74.0, card.y + 6.0, 60.0, 18.0), pal.muted.scale_alpha(op), &pal.font_family, 11.0, Weight::Normal, HAlign::Right, VAlign::Center, false);
            let mrect = RectF::new(card.x + 8.0, card.y + 26.0, 28.0, 26.0);
            let mh = self.push_hit(mrect, FlyoutAction::ToggleMute);
            if mh { fill_rounded_rect(&dc, mrect, 8.0, pal.hover.scale_alpha(op)); }
            draw_glyph(&dc, gfx, data.volume_glyph, mrect, pal.text.scale_alpha(op), 14.0);
            let srect = RectF::new(card.x + 40.0, card.y + 28.0, card.w - 54.0, 22.0);
            let sh = self.push_hit(srect, FlyoutAction::SetVolumeSlider(srect));
            draw_modern_slider(&dc, srect, if data.is_muted { 0.0 } else { data.volume_percent as f32 / 100.0 }, pal.accent, sh, op);
            y += 66.0;
        }

        // 5. Media Card
        if cfg.cc_show_media {
            let card = RectF::new(x, y, cw, 74.0);
            draw_glass_card(&dc, card, 14.0, pal, false, false, op);
            let art_r = RectF::new(card.x + 10.0, card.y + 12.0, 50.0, 50.0);
            fill_rounded_rect(&dc, art_r, 9.0, Rgba::new(1.0, 1.0, 1.0, 0.08 * op));
            if let Some(ref bmp) = data.media.album_art {
                draw_cached_icon_bitmap(surf, bmp, art_r, op);
            } else {
                draw_glyph(&dc, gfx, "\u{E8D6}", art_r, pal.accent.scale_alpha(op), 18.0);
            }
            let next_r = RectF::new(card.x + card.w - 36.0, card.y + 22.0, 28.0, 28.0);
            let play_r = RectF::new(next_r.x - 32.0, card.y + 20.0, 32.0, 32.0);
            let prev_r = RectF::new(play_r.x - 30.0, card.y + 22.0, 28.0, 28.0);

            let tx = art_r.x + art_r.w + 10.0;
            let tw = (prev_r.x - tx - 6.0).max(24.0);
            let m_title = if data.media.has_media { data.media.title.as_str() } else { t(tr, "No media playing", "Medya çalmıyor") };
            let m_artist = if data.media.has_media { data.media.artist.as_str() } else { t(tr, "Spotify, YouTube or browser", "Spotify, YouTube veya tarayıcı") };
            draw_text(&dc, gfx, m_title, RectF::new(tx, card.y + 15.0, tw, 22.0), pal.text.scale_alpha(op), &pal.font_family, 12.5, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
            draw_text(&dc, gfx, m_artist, RectF::new(tx, card.y + 37.0, tw, 18.0), pal.muted.scale_alpha(op), &pal.font_family, 11.0, Weight::Normal, HAlign::Left, VAlign::Center, false);

            for (r, g, act, is_p) in [
                (prev_r, "\u{E892}", FlyoutAction::MediaPrev, false),
                (play_r, if data.media.is_playing { "\u{E769}" } else { "\u{E768}" }, FlyoutAction::MediaPlayPause, true),
                (next_r, "\u{E893}", FlyoutAction::MediaNext, false),
            ] {
                let h = self.push_hit(r, act);
                if is_p {
                    fill_rounded_rect(&dc, r, 16.0, if h { pal.accent.with_alpha(0.45 * op) } else { pal.hover.scale_alpha(op) });
                } else if h {
                    fill_rounded_rect(&dc, r, 14.0, pal.hover.scale_alpha(op));
                }
                draw_glyph(&dc, gfx, g, r, pal.text.scale_alpha(op), if is_p { 13.0 } else { 11.5 });
            }
            y += 82.0;
        }

        // 6. CPU & RAM Monitor
        if cfg.cc_show_system_stats {
            let half = (cw - 10.0) * 0.5;
            let cpu_r = RectF::new(x, y, half, 56.0);
            let ram_r = RectF::new(x + half + 10.0, y, half, 56.0);

            draw_glass_card(&dc, cpu_r, 12.0, pal, false, false, op);
            draw_text(&dc, gfx, "CPU", RectF::new(cpu_r.x + 12.0, cpu_r.y + 7.0, 50.0, 18.0), pal.muted.scale_alpha(op), &pal.font_family, 11.0, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
            draw_text(&dc, gfx, &format!("{}%", data.metrics.cpu_percent), RectF::new(cpu_r.x + 50.0, cpu_r.y + 7.0, cpu_r.w - 62.0, 18.0), pal.text.scale_alpha(op), &pal.font_family, 12.0, Weight::Bold, HAlign::Right, VAlign::Center, false);
            fill_rounded_rect(&dc, RectF::new(cpu_r.x + 12.0, cpu_r.y + 34.0, cpu_r.w - 24.0, 6.0), 3.0, Rgba::new(1.0, 1.0, 1.0, 0.14 * op));
            fill_rounded_rect(&dc, RectF::new(cpu_r.x + 12.0, cpu_r.y + 34.0, (cpu_r.w - 24.0) * (data.metrics.cpu_percent as f32 / 100.0).clamp(0.02, 1.0), 6.0), 3.0, pal.accent.scale_alpha(op));

            draw_glass_card(&dc, ram_r, 12.0, pal, false, false, op);
            draw_text(&dc, gfx, "RAM", RectF::new(ram_r.x + 12.0, ram_r.y + 7.0, 50.0, 18.0), pal.muted.scale_alpha(op), &pal.font_family, 11.0, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
            draw_text(&dc, gfx, &data.metrics.ram_detail, RectF::new(ram_r.x + 44.0, ram_r.y + 7.0, ram_r.w - 56.0, 18.0), pal.text.scale_alpha(op), &pal.font_family, 10.5, Weight::SemiBold, HAlign::Right, VAlign::Center, false);
            fill_rounded_rect(&dc, RectF::new(ram_r.x + 12.0, ram_r.y + 34.0, ram_r.w - 24.0, 6.0), 3.0, Rgba::new(1.0, 1.0, 1.0, 0.14 * op));
            fill_rounded_rect(&dc, RectF::new(ram_r.x + 12.0, ram_r.y + 34.0, (ram_r.w - 24.0) * (data.metrics.ram_percent as f32 / 100.0).clamp(0.02, 1.0), 6.0), 3.0, Rgba::from_u8(52, 211, 153, (255.0 * op) as u8));
            y += 64.0;
        }

        // 7. Footer Shortcuts
        if cfg.cc_show_footer_shortcuts {
            let half = (cw - 8.0) * 0.5;
            let f1 = RectF::new(x, y, half, 32.0);
            let f2 = RectF::new(x + half + 8.0, y, half, 32.0);
            let h1 = self.push_hit(f1, FlyoutAction::OpenSoundSettings);
            draw_glass_card(&dc, f1, 10.0, pal, false, h1, op);
            draw_text(&dc, gfx, t(tr, "Sound Settings", "Ses Ayarları"), f1, pal.muted.scale_alpha(op), &pal.font_family, 11.0, Weight::Normal, HAlign::Center, VAlign::Center, false);
            let h2 = self.push_hit(f2, FlyoutAction::OpenNetworkSettings);
            draw_glass_card(&dc, f2, 10.0, pal, false, h2, op);
            draw_text(&dc, gfx, t(tr, "Network Settings", "Ağ Ayarları"), f2, pal.muted.scale_alpha(op), &pal.font_family, 11.0, Weight::Normal, HAlign::Center, VAlign::Center, false);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_volume(
        &mut self,
        surf: &DCompSurface,
        gfx: &GfxContext,
        pal: &ThemePalette,
        panel: RectF,
        data: &FlyoutData,
        tr: bool,
        op: f32,
    ) {
        let dc = &surf.dc;
        let x = panel.x + 14.0;
        let cw = panel.w - 28.0;
        let mut y = panel.y + 14.0;

        // Top Volume Slider Card
        draw_text(dc, gfx, t(tr, "Volume Control", "Ses Kontrolü"), RectF::new(x, y, cw - 70.0, 22.0), pal.text.scale_alpha(op), &pal.font_family, 14.0, Weight::Bold, HAlign::Left, VAlign::Center, false);
        let pct_txt = if data.is_muted { t(tr, "Muted", "Sessiz").into() } else { format!("{}%", data.volume_percent) };
        draw_text(dc, gfx, &pct_txt, RectF::new(x + cw - 70.0, y, 70.0, 22.0), pal.accent.scale_alpha(op), &pal.font_family, 13.5, Weight::Bold, HAlign::Right, VAlign::Center, false);
        y += 30.0;

        let scard = RectF::new(x, y, cw, 46.0);
        draw_glass_card(dc, scard, 13.0, pal, false, false, op);
        let mbtn = RectF::new(scard.x + 8.0, scard.y + 8.0, 30.0, 30.0);
        let mh = self.push_hit(mbtn, FlyoutAction::ToggleMute);
        if mh { fill_rounded_rect(dc, mbtn, 8.0, pal.hover.scale_alpha(op)); }
        draw_glyph(dc, gfx, data.volume_glyph, mbtn, pal.text.scale_alpha(op), 15.0);
        let srect = RectF::new(scard.x + 44.0, scard.y + 11.0, scard.w - 58.0, 24.0);
        let sh = self.push_hit(srect, FlyoutAction::SetVolumeSlider(srect));
        draw_modern_slider(dc, srect, if data.is_muted { 0.0 } else { data.volume_percent as f32 / 100.0 }, pal.accent, sh, op);
        y += 56.0;

        // Scrollable Accordion Area for Per-App Mixer + Output & Input Devices (with thin arrowless modern scrollbar!)
        let footer_h = 34.0;
        let view_rect = RectF::new(x, y, cw, (panel.y + panel.h - footer_h - 10.0 - y).max(60.0));

        let apps_rows_h = (data.app_sessions.len().max(1) as f32 * 48.0 + 8.0) * self.apps_anim;
        let out_rows_h = (data.output_devices.len().max(1) as f32 * 34.0 + 8.0) * self.output_anim;
        let in_rows_h = (data.input_devices.len().max(1) as f32 * 34.0 + 8.0) * self.input_anim;
        let content_h = 46.0 + apps_rows_h + 8.0 + 46.0 + out_rows_h + 8.0 + 46.0 + in_rows_h;
        self.max_scroll_y = (content_h - view_rect.h).max(0.0);
        self.target_scroll_y = self.target_scroll_y.clamp(0.0, self.max_scroll_y);
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll_y);

        let inner_w = if self.max_scroll_y > 0.5 { view_rect.w - 10.0 } else { view_rect.w };

        unsafe {
            dc.PushAxisAlignedClip(&view_rect.to_d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }

        let mut cy = view_rect.y - self.scroll_y;

        // 1. Per-App Volume Mixer Accordion Header
        let apps_sub = if data.app_sessions.is_empty() {
            t(tr, "No active audio streams", "Aktif ses akışı yok").to_string()
        } else if tr {
            format!("{} aktif uygulama", data.app_sessions.len())
        } else {
            format!("{} active apps", data.app_sessions.len())
        };
        let ahdr = RectF::new(view_rect.x, cy, inner_w, 44.0);
        let ah = self.push_hit(ahdr, FlyoutAction::ToggleAppsAccordion);
        draw_glass_card(dc, ahdr, 12.0, pal, self.apps_expanded, ah, op);
        draw_glyph(dc, gfx, "\u{E9E9}", RectF::new(ahdr.x + 8.0, ahdr.y, 26.0, 44.0), pal.accent.scale_alpha(op), 14.0);
        draw_text(dc, gfx, t(tr, "App Volumes", "Uygulama Sesleri"), RectF::new(ahdr.x + 38.0, ahdr.y + 5.0, ahdr.w - 68.0, 17.0), pal.text.scale_alpha(op), &pal.font_family, 12.0, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
        draw_text(dc, gfx, &apps_sub, RectF::new(ahdr.x + 38.0, ahdr.y + 22.0, ahdr.w - 68.0, 16.0), pal.muted.scale_alpha(op), &pal.font_family, 10.2, Weight::Normal, HAlign::Left, VAlign::Center, false);
        draw_glyph(dc, gfx, if self.apps_expanded { "\u{E70E}" } else { "\u{E70D}" }, RectF::new(ahdr.x + ahdr.w - 28.0, ahdr.y, 22.0, 44.0), pal.muted.scale_alpha(op), 10.5);
        cy += 46.0;

        if self.apps_anim > 0.05 {
            let clip_r = RectF::new(view_rect.x, cy, inner_w, apps_rows_h);
            unsafe { dc.PushAxisAlignedClip(&clip_r.to_d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE); }
            let mut ry = cy + 4.0;
            let aop = op * self.apps_anim;
            if data.app_sessions.is_empty() {
                draw_text(dc, gfx, t(tr, "No apps currently playing audio", "Ses çalan uygulama bulunamadı"), RectF::new(view_rect.x + 8.0, ry + 6.0, inner_w - 16.0, 26.0), pal.muted.scale_alpha(aop), &pal.font_family, 11.0, Weight::Normal, HAlign::Center, VAlign::Center, false);
            } else {
                for sess in &data.app_sessions {
                    let row = RectF::new(view_rect.x + 2.0, ry, inner_w - 4.0, 44.0);
                    fill_rounded_rect(dc, row, 10.0, Rgba::new(1.0, 1.0, 1.0, 0.05 * aop));

                    // App icon / mute button on left
                    let icon_btn = RectF::new(row.x + 6.0, row.y + 9.0, 26.0, 26.0);
                    let ib_hov = self.push_hit(icon_btn, FlyoutAction::ToggleAppMute { key: sess.key.clone(), is_sys: sess.is_system_sounds });
                    if ib_hov {
                        fill_rounded_rect(dc, icon_btn, 7.0, pal.hover.scale_alpha(aop));
                    }
                    if let Some(ref bmp) = sess.icon {
                        draw_cached_icon_bitmap(surf, bmp, icon_btn.inset(3.0), if sess.is_muted { 0.45 * aop } else { aop });
                    } else {
                        let g = if sess.is_muted { "\u{E74F}" } else { "\u{E767}" };
                        draw_glyph(dc, gfx, g, icon_btn, if sess.is_muted { pal.muted } else { pal.text }.scale_alpha(aop), 13.0);
                    }

                    // Name + percent
                    let right_x = row.x + 36.0;
                    let right_w = row.w - 44.0;
                    let sname = if sess.is_system_sounds { t(tr, "System Sounds", "Sistem Sesleri") } else { sess.name.as_str() };
                    draw_text(dc, gfx, sname, RectF::new(right_x, row.y + 3.0, right_w - 42.0, 16.0), pal.text.scale_alpha(aop), &pal.font_family, 11.2, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
                    let vtxt = if sess.is_muted { t(tr, "Muted", "Sessiz").to_string() } else { format!("{}%", sess.volume_percent) };
                    draw_text(dc, gfx, &vtxt, RectF::new(right_x + right_w - 42.0, row.y + 3.0, 42.0, 16.0), if sess.is_muted { pal.muted } else { pal.accent }.scale_alpha(aop), &pal.font_family, 10.4, Weight::SemiBold, HAlign::Right, VAlign::Center, false);

                    // Per-app volume slider
                    let asr = RectF::new(right_x, row.y + 20.0, right_w, 20.0);
                    let ash = self.push_hit(asr, FlyoutAction::SetAppVolumeSlider { key: sess.key.clone(), is_sys: sess.is_system_sounds, rect: asr });
                    draw_modern_slider(dc, asr, if sess.is_muted { 0.0 } else { sess.volume_percent as f32 / 100.0 }, pal.accent, ash, aop);

                    ry += 48.0;
                }
            }
            unsafe { dc.PopAxisAlignedClip(); }
            cy += apps_rows_h;
        }

        cy += 8.0;

        // 2. Output Devices Accordion Header
        let active_out = data
            .output_devices
            .iter()
            .find(|d| d.is_default)
            .map(|d| d.name.as_str())
            .unwrap_or(t(tr, "Default output", "Varsayılan çıkış"));
        let ohdr = RectF::new(view_rect.x, cy, inner_w, 44.0);
        let oh = self.push_hit(ohdr, FlyoutAction::ToggleOutputAccordion);
        draw_glass_card(&dc, ohdr, 12.0, pal, self.output_expanded, oh, op);
        draw_glyph(&dc, gfx, "\u{E7F5}", RectF::new(ohdr.x + 8.0, ohdr.y, 26.0, 44.0), pal.accent.scale_alpha(op), 14.0);
        draw_text(&dc, gfx, t(tr, "Output Device", "Çıkış Cihazı"), RectF::new(ohdr.x + 38.0, ohdr.y + 5.0, ohdr.w - 68.0, 17.0), pal.text.scale_alpha(op), &pal.font_family, 12.0, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
        draw_text(&dc, gfx, active_out, RectF::new(ohdr.x + 38.0, ohdr.y + 22.0, ohdr.w - 68.0, 16.0), pal.muted.scale_alpha(op), &pal.font_family, 10.2, Weight::Normal, HAlign::Left, VAlign::Center, false);
        draw_glyph(&dc, gfx, if self.output_expanded { "\u{E70E}" } else { "\u{E70D}" }, RectF::new(ohdr.x + ohdr.w - 28.0, ohdr.y, 22.0, 44.0), pal.muted.scale_alpha(op), 10.5);
        cy += 46.0;

        if self.output_anim > 0.05 {
            let clip_r = RectF::new(view_rect.x, cy, inner_w, out_rows_h);
            unsafe { dc.PushAxisAlignedClip(&clip_r.to_d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE); }
            let mut ry = cy + 4.0;
            for dev in &data.output_devices {
                let rr = RectF::new(view_rect.x + 4.0, ry, inner_w - 8.0, 30.0);
                let rh = self.push_hit(rr, FlyoutAction::SelectOutputDevice(dev.id.clone()));
                if dev.is_default {
                    fill_rounded_rect(&dc, rr, 8.0, pal.accent.with_alpha(0.24 * op * self.output_anim));
                } else if rh {
                    fill_rounded_rect(&dc, rr, 8.0, pal.hover.scale_alpha(op * self.output_anim));
                }
                if dev.is_default {
                    draw_glyph(&dc, gfx, "\u{E73E}", RectF::new(rr.x + 6.0, rr.y, 20.0, rr.h), pal.accent.scale_alpha(op * self.output_anim), 11.0);
                }
                draw_text(&dc, gfx, &dev.name, RectF::new(rr.x + 28.0, rr.y, rr.w - 34.0, rr.h), pal.text.scale_alpha(op * self.output_anim), &pal.font_family, 11.3, if dev.is_default { Weight::SemiBold } else { Weight::Normal }, HAlign::Left, VAlign::Center, false);
                ry += 34.0;
            }
            unsafe { dc.PopAxisAlignedClip(); }
            cy += out_rows_h;
        }

        cy += 8.0;

        // Input Devices Accordion Header
        let active_in = data
            .input_devices
            .iter()
            .find(|d| d.is_default)
            .map(|d| d.name.as_str())
            .unwrap_or(t(tr, "Default microphone", "Varsayılan mikrofon"));
        let ihdr = RectF::new(view_rect.x, cy, inner_w, 44.0);
        let ih = self.push_hit(ihdr, FlyoutAction::ToggleInputAccordion);
        draw_glass_card(&dc, ihdr, 12.0, pal, self.input_expanded, ih, op);
        draw_glyph(&dc, gfx, "\u{E720}", RectF::new(ihdr.x + 8.0, ihdr.y, 26.0, 44.0), pal.accent.scale_alpha(op), 14.0);
        draw_text(&dc, gfx, t(tr, "Input Device", "Giriş Cihazı"), RectF::new(ihdr.x + 38.0, ihdr.y + 5.0, ihdr.w - 68.0, 17.0), pal.text.scale_alpha(op), &pal.font_family, 12.0, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
        draw_text(&dc, gfx, active_in, RectF::new(ihdr.x + 38.0, ihdr.y + 22.0, ihdr.w - 68.0, 16.0), pal.muted.scale_alpha(op), &pal.font_family, 10.2, Weight::Normal, HAlign::Left, VAlign::Center, false);
        draw_glyph(&dc, gfx, if self.input_expanded { "\u{E70E}" } else { "\u{E70D}" }, RectF::new(ihdr.x + ihdr.w - 28.0, ihdr.y, 22.0, 44.0), pal.muted.scale_alpha(op), 10.5);
        cy += 46.0;

        if self.input_anim > 0.05 {
            let clip_r = RectF::new(view_rect.x, cy, inner_w, in_rows_h);
            unsafe { dc.PushAxisAlignedClip(&clip_r.to_d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE); }
            let mut ry = cy + 4.0;
            for dev in &data.input_devices {
                let rr = RectF::new(view_rect.x + 4.0, ry, inner_w - 8.0, 30.0);
                let rh = self.push_hit(rr, FlyoutAction::SelectInputDevice(dev.id.clone()));
                if dev.is_default {
                    fill_rounded_rect(&dc, rr, 8.0, pal.accent.with_alpha(0.24 * op * self.input_anim));
                } else if rh {
                    fill_rounded_rect(&dc, rr, 8.0, pal.hover.scale_alpha(op * self.input_anim));
                }
                if dev.is_default {
                    draw_glyph(&dc, gfx, "\u{E73E}", RectF::new(rr.x + 6.0, rr.y, 20.0, rr.h), pal.accent.scale_alpha(op * self.input_anim), 11.0);
                }
                draw_text(&dc, gfx, &dev.name, RectF::new(rr.x + 28.0, rr.y, rr.w - 34.0, rr.h), pal.text.scale_alpha(op * self.input_anim), &pal.font_family, 11.3, if dev.is_default { Weight::SemiBold } else { Weight::Normal }, HAlign::Left, VAlign::Center, false);
                ry += 34.0;
            }
            unsafe { dc.PopAxisAlignedClip(); }
        }

        unsafe { dc.PopAxisAlignedClip(); }

        // Thin modern arrowless scrollbar when overflowing
        if self.max_scroll_y > 0.5 {
            draw_thin_scrollbar(
                &dc,
                RectF::new(view_rect.x + view_rect.w - 7.0, view_rect.y + 2.0, 6.0, view_rect.h - 4.0),
                content_h,
                view_rect.h,
                self.scroll_y,
                op,
            );
        }

        // Footer Windows Sound Settings
        let fbtn = RectF::new(x, panel.y + panel.h - 38.0, cw, 28.0);
        let fh = self.push_hit(fbtn, FlyoutAction::OpenSoundSettings);
        draw_glass_card(&dc, fbtn, 9.0, pal, false, fh, op);
        draw_text(&dc, gfx, t(tr, "Windows Sound Settings", "Windows Ses Ayarları"), fbtn, pal.muted.scale_alpha(op), &pal.font_family, 11.0, Weight::Normal, HAlign::Center, VAlign::Center, false);
    }

    #[allow(clippy::too_many_arguments)]
    fn render_network(
        &mut self,
        dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext,
        gfx: &GfxContext,
        pal: &ThemePalette,
        panel: RectF,
        data: &FlyoutData,
        tr: bool,
        op: f32,
    ) {
        let x = panel.x + 16.0;
        let cw = panel.w - 32.0;
        let mut y = panel.y + 14.0;

        draw_text(&dc, gfx, t(tr, "Wi-Fi & Network", "Wi-Fi ve Ağ"), RectF::new(x, y, cw, 24.0), pal.text.scale_alpha(op), &pal.font_family, 14.5, Weight::Bold, HAlign::Left, VAlign::Center, false);
        y += 32.0;

        // Active Connection Card (explicitly states Ethernet if connected via Ethernet!)
        let conn_card = RectF::new(x, y, cw, 74.0);
        draw_glass_card(&dc, conn_card, 14.0, pal, data.network.is_online, false, op);
        fill_circle(&dc, conn_card.x + 26.0, conn_card.y + 37.0, 16.0, if data.network.is_online { pal.accent.scale_alpha(op) } else { Rgba::new(1.0, 1.0, 1.0, 0.14 * op) });
        draw_glyph(&dc, gfx, data.network.glyph, RectF::new(conn_card.x + 10.0, conn_card.y + 21.0, 32.0, 32.0), if data.network.is_online { pal.on_accent(op) } else { Rgba::new(1.0, 1.0, 1.0, op) }, 15.0);
        let title = if !data.network.is_online {
            t(tr, "No Internet Connection", "İnternet Bağlantısı Yok").to_string()
        } else if data.network.is_wifi {
            if tr { format!("Wi-Fi Bağlı ({})", data.network.adapter_name) } else { format!("Connected via Wi-Fi ({})", data.network.adapter_name) }
        } else if tr {
            format!("Ethernet ile Bağlı ({})", data.network.adapter_name)
        } else {
            format!("Connected via Ethernet ({})", data.network.adapter_name)
        };
        draw_text(&dc, gfx, &title, RectF::new(conn_card.x + 52.0, conn_card.y + 14.0, conn_card.w - 62.0, 20.0), pal.text.scale_alpha(op), &pal.font_family, 12.5, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
        let detail = if data.network.is_online {
            let spd = if data.network.link_speed_mbps >= 1000 {
                format!("{:.1} Gbps", data.network.link_speed_mbps as f64 / 1000.0)
            } else if data.network.link_speed_mbps > 0 {
                format!("{} Mbps", data.network.link_speed_mbps)
            } else {
                t(tr, "Active", "Aktif").into()
            };
            if !data.network.ip_address.is_empty() {
                format!("IP: {}  •  {}", data.network.ip_address, spd)
            } else {
                spd
            }
        } else {
            t(tr, "Waiting for Ethernet or Wi-Fi connection", "Ağ kablosu veya Wi-Fi bağlantısı bekleniyor").into()
        };
        draw_text(&dc, gfx, &detail, RectF::new(conn_card.x + 52.0, conn_card.y + 38.0, conn_card.w - 62.0, 18.0), pal.muted.scale_alpha(op), &pal.font_family, 11.0, Weight::Normal, HAlign::Left, VAlign::Center, false);
        y += 84.0;

        // Wi-Fi Radio Card (shows toggle if Wi-Fi adapter exists, or clear note if PC has Ethernet only)
        let wifi_card = RectF::new(x, y, cw, 62.0);
        let wh = self.push_hit(wifi_card, FlyoutAction::ToggleWifi);
        draw_glass_card(&dc, wifi_card, 13.0, pal, data.radios.has_wifi && data.radios.wifi_on, wh, op);
        draw_glyph(&dc, gfx, "\u{E701}", RectF::new(wifi_card.x + 12.0, wifi_card.y, 26.0, 62.0), pal.text.scale_alpha(op), 15.0);
        if data.radios.has_wifi {
            draw_text(&dc, gfx, t(tr, "Wi-Fi Radio", "Wi-Fi Radyosu"), RectF::new(wifi_card.x + 44.0, wifi_card.y + 12.0, wifi_card.w - 110.0, 19.0), pal.text.scale_alpha(op), &pal.font_family, 12.5, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
            let wsub = if data.radios.wifi_on { t(tr, "On", "Açık") } else { t(tr, "Off", "Kapalı") };
            draw_text(&dc, gfx, wsub, RectF::new(wifi_card.x + 44.0, wifi_card.y + 33.0, wifi_card.w - 110.0, 16.0), pal.muted.scale_alpha(op), &pal.font_family, 10.5, Weight::Normal, HAlign::Left, VAlign::Center, false);
            let pill = RectF::new(wifi_card.x + wifi_card.w - 58.0, wifi_card.y + 19.0, 44.0, 24.0);
            fill_rounded_rect(&dc, pill, 12.0, if data.radios.wifi_on { pal.accent.scale_alpha(op) } else { Rgba::new(1.0, 1.0, 1.0, 0.16 * op) });
            fill_circle(&dc, if data.radios.wifi_on { pill.x + pill.w - 12.0 } else { pill.x + 12.0 }, pill.y + 12.0, 8.5, if data.radios.wifi_on { pal.on_accent(op) } else { Rgba::new(1.0, 1.0, 1.0, op) });
        } else {
            draw_text(&dc, gfx, t(tr, "No Wi-Fi Adapter Found", "Wi-Fi Aygıtı Bulunamadı"), RectF::new(wifi_card.x + 44.0, wifi_card.y + 12.0, wifi_card.w - 54.0, 19.0), pal.text.scale_alpha(op), &pal.font_family, 12.0, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
            draw_text(&dc, gfx, t(tr, "No wireless adapter on this PC (Ethernet active)", "Bu bilgisayarda kablosuz bağdaştırıcı yok (Ethernet aktif)"), RectF::new(wifi_card.x + 44.0, wifi_card.y + 32.0, wifi_card.w - 54.0, 18.0), pal.muted.scale_alpha(op), &pal.font_family, 10.2, Weight::Normal, HAlign::Left, VAlign::Center, false);
        }
        y += 74.0;

        // Open Windows Network Settings
        let btn = RectF::new(x, y, cw, 32.0);
        let bh = self.push_hit(btn, FlyoutAction::OpenNetworkSettings);
        draw_glass_card(&dc, btn, 10.0, pal, false, bh, op);
        draw_text(&dc, gfx, t(tr, "Windows Network & Internet Settings", "Windows Ağ ve İnternet Ayarları"), btn, pal.muted.scale_alpha(op), &pal.font_family, 11.5, Weight::Normal, HAlign::Center, VAlign::Center, false);
    }

    #[allow(clippy::too_many_arguments)]
    fn render_calendar(
        &mut self,
        dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext,
        gfx: &GfxContext,
        pal: &ThemePalette,
        panel: RectF,
        tr: bool,
        op: f32,
    ) {
        let now = win32::local_now();
        let x = panel.x + 16.0;
        let cw = panel.w - 32.0;
        let mut y = panel.y + 14.0;

        // Live Digital Clock + Localized Full Date + Week/Day Badge
        let clock_str = format!("{:02}:{:02}:{:02}", now.hour, now.minute, now.second);
        draw_text(&dc, gfx, &clock_str, RectF::new(x, y, 180.0, 38.0), pal.text.scale_alpha(op), &pal.font_family, 30.0, Weight::Bold, HAlign::Left, VAlign::Center, false);

        let week = win32::iso_week_number(now.year, now.month, now.day);
        let doy = win32::day_of_year(now.year, now.month, now.day);
        let badge = RectF::new(x + cw - 118.0, y + 6.0, 118.0, 24.0);
        fill_rounded_rect(&dc, badge, 12.0, pal.accent.with_alpha(0.35 * op));
        let badge_txt = if tr {
            format!("Hafta {} • Gün {}", week, doy)
        } else {
            format!("Week {} • Day {}", week, doy)
        };
        draw_text(&dc, gfx, &badge_txt, badge, pal.text.scale_alpha(op), &pal.font_family, 10.5, Weight::SemiBold, HAlign::Center, VAlign::Center, false);
        y += 38.0;

        let full_date = if tr {
            format!("{} {} {}, {}", now.day, month_name(true, now.month), now.year, weekday_name(true, now.weekday_mon0))
        } else {
            format!("{}, {} {}, {}", weekday_name(false, now.weekday_mon0), month_name(false, now.month), now.day, now.year)
        };
        draw_text(&dc, gfx, &full_date, RectF::new(x, y, cw, 20.0), pal.muted.scale_alpha(op), &pal.font_family, 12.0, Weight::Normal, HAlign::Left, VAlign::Center, false);
        y += 28.0;

        // Calendar Card
        let cal_card = RectF::new(x, y, cw, 236.0);
        draw_glass_card(&dc, cal_card, 14.0, pal, false, false, op);

        // Month Nav Header
        let nav_y = cal_card.y + 8.0;
        let prev_r = RectF::new(cal_card.x + 10.0, nav_y, 26.0, 26.0);
        let next_r = RectF::new(cal_card.x + cal_card.w - 36.0, nav_y, 26.0, 26.0);
        let today_r = RectF::new(cal_card.x + 42.0, nav_y, cal_card.w - 84.0, 26.0);

        let ph = self.push_hit(prev_r, FlyoutAction::CalPrevMonth);
        if ph { fill_rounded_rect(&dc, prev_r, 8.0, pal.hover.scale_alpha(op)); }
        draw_glyph(&dc, gfx, "\u{E76B}", prev_r, pal.text.scale_alpha(op), 11.0);

        let th = self.push_hit(today_r, FlyoutAction::CalToday);
        if th { fill_rounded_rect(&dc, today_r, 8.0, pal.hover.scale_alpha(op)); }
        draw_text(&dc, gfx, &format!("{} {}", month_name(tr, self.cal_month), self.cal_year), today_r, pal.text.scale_alpha(op), &pal.font_family, 12.5, Weight::SemiBold, HAlign::Center, VAlign::Center, false);

        let nh = self.push_hit(next_r, FlyoutAction::CalNextMonth);
        if nh { fill_rounded_rect(&dc, next_r, 8.0, pal.hover.scale_alpha(op)); }
        draw_glyph(&dc, gfx, "\u{E76C}", next_r, pal.text.scale_alpha(op), 11.0);

        // Weekday headers
        let col_w = (cal_card.w - 20.0) / 7.0;
        let days_hdr = weekday_short_headers(tr);
        for (i, d) in days_hdr.iter().enumerate() {
            draw_text(&dc, gfx, d, RectF::new(cal_card.x + 10.0 + i as f32 * col_w, nav_y + 30.0, col_w, 20.0), pal.muted.scale_alpha(0.85 * op), &pal.font_family, 10.5, Weight::SemiBold, HAlign::Center, VAlign::Center, false);
        }

        // Day Grid (6 rows x 7 cols)
        let start_col = win32::weekday_mon0_for_date(self.cal_year, self.cal_month, 1) as i32;
        let days_in_month = win32::days_in_month(self.cal_year, self.cal_month);

        for day in 1..=days_in_month {
            let slot = start_col + (day as i32 - 1);
            let r = slot / 7;
            let c = slot % 7;
            let cell = RectF::new(
                cal_card.x + 10.0 + c as f32 * col_w + 3.0,
                nav_y + 52.0 + r as f32 * 28.0 + 1.0,
                col_w - 6.0,
                25.0,
            );
            let is_today = self.cal_year == now.year && self.cal_month == now.month && day == now.day;
            if is_today {
                fill_rounded_rect(&dc, cell, 8.0, pal.accent.scale_alpha(op));
            }
            let col = if is_today { pal.on_accent(op) } else { pal.text.scale_alpha(0.92 * op) };
            draw_text(&dc, gfx, &day.to_string(), cell, col, &pal.font_family, 11.5, if is_today { Weight::Bold } else { Weight::Normal }, HAlign::Center, VAlign::Center, false);
        }
        y += 246.0;

        // Built-in Pomodoro & Stopwatch Card
        let tcard = RectF::new(x, y, cw, 118.0);
        draw_glass_card(&dc, tcard, 14.0, pal, false, false, op);

        // Mode tabs (Odak / Kronometre)
        let tab_w = (tcard.w - 28.0) * 0.5;
        let t1 = RectF::new(tcard.x + 10.0, tcard.y + 8.0, tab_w, 24.0);
        let t2 = RectF::new(t1.x + tab_w + 8.0, tcard.y + 8.0, tab_w, 24.0);
        let h1 = self.push_hit(t1, FlyoutAction::TimerModePomodoro);
        draw_glass_card(&dc, t1, 8.0, pal, !self.is_stopwatch, h1, op);
        draw_text(&dc, gfx, t(tr, "Focus (Pomodoro)", "Odak (Pomodoro)"), t1, pal.text.scale_alpha(op), &pal.font_family, 10.5, Weight::SemiBold, HAlign::Center, VAlign::Center, false);
        let h2 = self.push_hit(t2, FlyoutAction::TimerModeStopwatch);
        draw_glass_card(&dc, t2, 8.0, pal, self.is_stopwatch, h2, op);
        draw_text(&dc, gfx, t(tr, "Stopwatch", "Kronometre"), t2, pal.text.scale_alpha(op), &pal.font_family, 10.5, Weight::SemiBold, HAlign::Center, VAlign::Center, false);

        // Timer readout
        let display_secs = if self.is_stopwatch {
            self.timer_elapsed_secs as i32
        } else {
            (self.pomodoro_target_secs - self.timer_elapsed_secs as i32).max(0)
        };
        let mm = display_secs / 60;
        let ss = display_secs % 60;
        draw_text(&dc, gfx, &format!("{:02}:{:02}", mm, ss), RectF::new(tcard.x + 12.0, tcard.y + 38.0, 118.0, 34.0), pal.text.scale_alpha(op), &pal.font_family, 24.0, Weight::Bold, HAlign::Left, VAlign::Center, false);

        // Start/Pause + Reset buttons
        let start_r = RectF::new(tcard.x + tcard.w - 140.0, tcard.y + 42.0, 74.0, 28.0);
        let reset_r = RectF::new(tcard.x + tcard.w - 60.0, tcard.y + 42.0, 50.0, 28.0);
        let sh = self.push_hit(start_r, FlyoutAction::TimerStartStop);
        draw_glass_card(&dc, start_r, 9.0, pal, self.timer_running, sh, op);
        draw_text(&dc, gfx, if self.timer_running { t(tr, "Pause", "Duraklat") } else { t(tr, "Start", "Başlat") }, start_r, pal.text.scale_alpha(op), &pal.font_family, 11.0, Weight::SemiBold, HAlign::Center, VAlign::Center, false);
        let rh = self.push_hit(reset_r, FlyoutAction::TimerReset);
        draw_glass_card(&dc, reset_r, 9.0, pal, false, rh, op);
        draw_text(&dc, gfx, t(tr, "Reset", "Sıfırla"), reset_r, pal.muted.scale_alpha(op), &pal.font_family, 10.5, Weight::Normal, HAlign::Center, VAlign::Center, false);

        // 5 / 15 / 25 min preset chips when in Pomodoro mode
        if !self.is_stopwatch {
            let presets = [5, 15, 25];
            let pw = (tcard.w - 36.0) / 3.0;
            for (i, mins) in presets.into_iter().enumerate() {
                let pr = RectF::new(tcard.x + 10.0 + i as f32 * (pw + 8.0), tcard.y + 82.0, pw, 24.0);
                let active = self.pomodoro_target_secs == mins * 60;
                let ph = self.push_hit(pr, FlyoutAction::TimerPresetMinutes(mins));
                draw_glass_card(&dc, pr, 8.0, pal, active, ph, op);
                let unit = t(tr, "min", "dk");
                draw_text(&dc, gfx, &format!("{} {}", mins, unit), pr, pal.text.scale_alpha(op), &pal.font_family, 10.5, Weight::SemiBold, HAlign::Center, VAlign::Center, false);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_tray(
        &mut self,
        surf: &DCompSurface,
        gfx: &GfxContext,
        pal: &ThemePalette,
        panel: RectF,
        data: &FlyoutData,
        tr: bool,
        op: f32,
    ) {
        let dc = &surf.dc;
        let x = panel.x + 14.0;
        let cw = panel.w - 28.0;
        let y = panel.y + 12.0;

        draw_text(&dc, gfx, t(tr, "Background Apps", "Arka Plan Uygulamaları"), RectF::new(x, y, cw, 22.0), pal.text.scale_alpha(op), &pal.font_family, 12.5, Weight::SemiBold, HAlign::Left, VAlign::Center, false);

        if data.tray_apps.is_empty() {
            draw_text(&dc, gfx, t(tr, "No background apps running", "Arka planda çalışan uygulama yok"), RectF::new(x, y + 32.0, cw, 30.0), pal.muted.scale_alpha(op), &pal.font_family, 11.0, Weight::Normal, HAlign::Center, VAlign::Center, false);
            return;
        }

        // Symmetrical gapless UniformGrid (3 or 4 columns dynamically, zero right gap!)
        let count = data.tray_apps.len();
        let cols = if count <= 6 { 3 } else { 4 };
        let cell_w = cw / cols as f32;
        let cell_h = 56.0;
        let grid_y = y + 30.0;

        for (i, app) in data.tray_apps.iter().enumerate() {
            let r = i / cols;
            let c = i % cols;
            let cell = RectF::new(x + c as f32 * cell_w + 3.0, grid_y + r as f32 * cell_h + 3.0, cell_w - 6.0, cell_h - 6.0);
            let hov = self.push_hit(cell, FlyoutAction::TrayApp(i));
            if hov {
                fill_rounded_rect(&dc, cell, 11.0, pal.hover.scale_alpha(1.2 * op));
                stroke_rounded_rect(&dc, cell.inset(0.5), 10.5, pal.border.scale_alpha(0.55 * op), 0.9);
            } else {
                fill_rounded_rect(&dc, cell, 11.0, Rgba::new(1.0, 1.0, 1.0, 0.04 * op));
            }

            let icon_r = RectF::new(cell.x + (cell.w - 24.0) * 0.5, cell.y + 6.0, 24.0, 24.0);
            if let Some(ref bmp) = app.icon {
                draw_cached_icon_bitmap(surf, bmp, icon_r, op);
            } else {
                draw_glyph(&dc, gfx, "\u{E737}", icon_r, pal.text.scale_alpha(op), 16.0);
            }
            draw_text(&dc, gfx, &app.display_name, RectF::new(cell.x + 2.0, cell.y + 32.0, cell.w - 4.0, 16.0), pal.muted.scale_alpha(op), &pal.font_family, 9.2, Weight::Normal, HAlign::Center, VAlign::Center, false);
        }
    }
}

#[allow(dead_code)]
fn _keep_lerp() {
    let _ = lerp(0.0, 1.0, 0.5);
}
