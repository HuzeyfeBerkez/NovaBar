use crate::config::{BarPosition, TaskbarConfig};
use crate::gfx::d2d::{GfxContext, HAlign, VAlign, Weight};
use crate::gfx::surface::DCompSurface;
use crate::gfx::theme::{
    draw_cached_icon_bitmap, draw_glyph, draw_liquid_glass_panel, draw_text, ease_out_quart,
    fill_rounded_rect, lerp, stroke_rounded_rect, RectF, Rgba, ThemePalette,
};
use crate::i18n::t;
use crate::services::window_tracker::TaskbarItem;
use crate::ui::{create_dcomp_popup, register_window_class, HitRegion};
use crate::win32;
use crate::win32::icons::{self, IconBitmap};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE;
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_BACK, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, SetForegroundWindow, SetWindowPos, ShowWindow, HWND_TOPMOST, SWP_NOACTIVATE,
    SW_SHOW,
};

pub const SPOTLIGHT_CLASS: &str = "NovaBar_Spotlight_Rust";

#[derive(Debug, Clone)]
pub enum SpotlightAction {
    CopyText(String),
    FocusWindow(isize),
    LaunchPath { path: String, args: String, wd: String },
    ToggleBluetooth,
    ToggleWifi,
    ToggleDarkMode,
    TakeScreenshot,
    LockPc,
    SleepPc,
    ShutdownPc,
    RestartPc,
    OpenTaskManager,
    OpenNovaSettings,
    OpenSoundSettings,
}

#[derive(Debug, Clone)]
struct IndexedApp {
    name: String,
    name_lower: String,
    path: String,
    args: String,
    wd: String,
    hwnd: Option<isize>,
    subtitle: String,
    icon: Option<Arc<IconBitmap>>,
    boost: i32,
}

#[derive(Debug, Clone)]
struct SpotlightResult {
    title: String,
    subtitle: String,
    glyph: &'static str,
    icon: Option<Arc<IconBitmap>>,
    action: SpotlightAction,
    badge: &'static str,
}

pub struct SpotlightHost {
    pub hwnd: HWND,
    surface: Option<DCompSurface>,
    dpi_scale: f32,
    win_rect_px: (i32, i32, i32, i32),
    anchor_mon_bounds: (i32, i32, i32, i32),
    opened_at: Instant,
    closing_at: Option<Instant>,
    pub query: String,
    indexed: Vec<IndexedApp>,
    results: Vec<SpotlightResult>,
    selected_idx: usize,
    sel_visual_y: f32,
    sel_vel_y: f32,
    last_anim_tick: Instant,
    hit_regions: Vec<HitRegion<usize>>,
    hover_idx: Option<usize>,
}

impl SpotlightHost {
    pub fn new(wnd_proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT) -> Self {
        register_window_class(SPOTLIGHT_CLASS, wnd_proc);
        Self {
            hwnd: HWND::default(),
            surface: None,
            dpi_scale: 1.0,
            win_rect_px: (0, 0, 0, 0),
            anchor_mon_bounds: (0, 0, 1920, 1080),
            opened_at: Instant::now(),
            closing_at: None,
            query: String::new(),
            indexed: Vec::new(),
            results: Vec::new(),
            selected_idx: 0,
            sel_visual_y: 0.0,
            sel_vel_y: 0.0,
            last_anim_tick: Instant::now(),
            hit_regions: Vec::new(),
            hover_idx: None,
        }
    }

    pub fn is_open(&self) -> bool {
        !self.hwnd.is_invalid() && self.closing_at.is_none()
    }

    pub fn is_visible_or_animating(&self) -> bool {
        !self.hwnd.is_invalid()
    }

    pub fn can_close_on_deactivate(&self) -> bool {
        self.opened_at.elapsed().as_millis() >= 180
    }

    pub fn open(&mut self, gfx: &GfxContext, cfg: &TaskbarConfig, dock_items: &[TaskbarItem]) {
        if self.is_open() {
            self.begin_close();
            return;
        }
        self.destroy_immediately();

        let cursor = win32::get_cursor_pos();
        let mon = win32::monitor_from_point(cursor).or_else(win32::primary_monitor);
        let dpi = mon.as_ref().map(|m| m.dpi_scale).unwrap_or(1.0);
        let b = mon
            .as_ref()
            .map(|m| (m.bounds.left, m.bounds.top, m.bounds.right, m.bounds.bottom))
            .unwrap_or((0, 0, 1920, 1080));
        self.dpi_scale = dpi;
        self.anchor_mon_bounds = b;
        self.query.clear();
        self.selected_idx = 0;
        self.sel_visual_y = 0.0;
        self.sel_vel_y = 0.0;
        self.hover_idx = None;
        self.indexed = build_lightweight_app_index(dock_items, cfg.is_tr());
        self.rebuild_results(cfg.is_tr());

        let (x_px, y_px, w_px, h_px) = self.compute_window_rect_px(cfg);
        self.win_rect_px = (x_px, y_px, w_px, h_px);

        if let Some(hwnd) =
            create_dcomp_popup(SPOTLIGHT_CLASS, "NovaBar Spotlight", x_px, y_px, w_px, h_px, true)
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
                self.last_anim_tick = Instant::now();
                self.render(gfx, cfg);
            } else {
                unsafe { let _ = DestroyWindow(hwnd); }
            }
        }
    }

    pub fn begin_close(&mut self) {
        if !self.hwnd.is_invalid() && self.closing_at.is_none() {
            self.closing_at = Some(Instant::now());
        }
    }

    pub fn destroy_immediately(&mut self) {
        self.surface = None;
        if !self.hwnd.is_invalid() {
            unsafe { let _ = DestroyWindow(self.hwnd); }
            self.hwnd = HWND::default();
        }
        self.closing_at = None;
        self.query.clear();
        self.indexed.clear();
        self.results.clear();
        self.hit_regions.clear();
        self.hover_idx = None;
        win32::trim_working_set();
    }

    pub fn needs_animation(&self) -> bool {
        if self.hwnd.is_invalid() {
            return false;
        }
        if self.closing_at.is_some() || self.opened_at.elapsed().as_millis() < 330 {
            return true;
        }
        let target_y = self.selected_idx as f32 * 46.0;
        if (self.sel_visual_y - target_y).abs() > 0.25 {
            return true;
        }
        false
    }

    pub fn tick_and_render(&mut self, gfx: &GfxContext, cfg: &TaskbarConfig) {
        if self.hwnd.is_invalid() {
            return;
        }
        if let Some(closed) = self.closing_at {
            if closed.elapsed().as_millis() >= 225 {
                self.destroy_immediately();
                return;
            }
        }

        let now = Instant::now();
        let dt = now.duration_since(self.last_anim_tick).as_secs_f32().clamp(0.001, 0.04);
        self.last_anim_tick = now;
        let k = 1.0 - (-18.0 * dt).exp();
        let target_y = self.selected_idx as f32 * 46.0;
        let prev = self.sel_visual_y;
        self.sel_visual_y += (target_y - prev) * k;
        if (self.sel_visual_y - target_y).abs() < 0.25 {
            self.sel_visual_y = target_y;
            self.sel_vel_y = 0.0;
        } else {
            self.sel_vel_y = (self.sel_visual_y - prev) / dt;
        }

        self.render(gfx, cfg);
    }

    fn resting_edge_gap_dip(&self, cfg: &TaskbarConfig) -> f32 {
        if cfg.auto_hide {
            28.0 // Floats cleanly right above the centered bottom Home Indicator line!
        } else {
            (cfg.bar_height as f32 + cfg.vertical_margin as f32 + 16.0).clamp(58.0, 120.0)
        }
    }

    fn compute_window_rect_px(&self, cfg: &TaskbarConfig) -> (i32, i32, i32, i32) {
        let s = self.dpi_scale;
        let pad = 16.0;
        let edge_gap = self.resting_edge_gap_dip(cfg);
        let w_dip = 564.0 + pad * 2.0;
        let rows = self.results.len().min(6) as f32;
        let list_h = if rows > 0.0 { 10.0 + rows * 46.0 + 8.0 } else { 0.0 };
        let panel_h = 56.0 + list_h;
        // Extend window right to the monitor edge so the morph animation emerges directly out of the Home Indicator line!
        let h_dip = pad + panel_h + edge_gap;

        let w_px = (w_dip * s).round() as i32;
        let h_px = (h_dip * s).round() as i32;
        let (l, t, r, b) = self.anchor_mon_bounds;
        let x_px = l + ((r - l) - w_px) / 2;
        let y_px = if cfg.position == BarPosition::Top {
            t
        } else {
            b - h_px
        };
        (x_px, y_px, w_px, h_px)
    }

    fn sync_window_size(&mut self, cfg: &TaskbarConfig) {
        if self.hwnd.is_invalid() {
            return;
        }
        let next = self.compute_window_rect_px(cfg);
        if next != self.win_rect_px {
            self.win_rect_px = next;
            let (x, y, w, h) = next;
            unsafe {
                let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
            }
            if let Some(ref mut surf) = self.surface {
                surf.ensure_size(w as u32, h as u32, self.dpi_scale);
            }
        }
    }

    pub fn on_char(&mut self, ch: u32, gfx: &GfxContext, cfg: &TaskbarConfig) -> bool {
        if ch < 0x20 || ch == 0x7F {
            return false;
        }
        if let Some(c) = char::from_u32(ch) {
            if self.query.chars().count() < 64 {
                self.query.push(c);
                self.on_query_changed(gfx, cfg);
                return true;
            }
        }
        false
    }

    pub fn on_key_down(&mut self, vk: u16, gfx: &GfxContext, cfg: &TaskbarConfig) -> Option<SpotlightAction> {
        if vk == VK_ESCAPE.0 {
            self.begin_close();
            return None;
        }
        if vk == VK_BACK.0 {
            if !self.query.is_empty() {
                self.query.pop();
                self.on_query_changed(gfx, cfg);
            }
            return None;
        }
        if vk == VK_DOWN.0 || vk == VK_TAB.0 {
            if !self.results.is_empty() {
                self.selected_idx = (self.selected_idx + 1) % self.results.len();
                self.last_anim_tick = Instant::now();
                self.render(gfx, cfg);
            }
            return None;
        }
        if vk == VK_UP.0 {
            if !self.results.is_empty() {
                self.selected_idx = if self.selected_idx == 0 {
                    self.results.len() - 1
                } else {
                    self.selected_idx - 1
                };
                self.last_anim_tick = Instant::now();
                self.render(gfx, cfg);
            }
            return None;
        }
        if vk == VK_RETURN.0 {
            let act = self.results.get(self.selected_idx).map(|r| r.action.clone());
            self.begin_close();
            return act;
        }
        None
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
            if let Some(i) = next {
                self.selected_idx = i;
                self.last_anim_tick = Instant::now();
            }
            self.render(gfx, cfg);
        }
    }

    pub fn on_click(&mut self, x_px: i32, y_px: i32) -> Option<SpotlightAction> {
        let dx = x_px as f32 / self.dpi_scale;
        let dy = y_px as f32 / self.dpi_scale;
        let idx = self
            .hit_regions
            .iter()
            .find(|r| r.rect.contains(dx, dy))
            .map(|r| r.action)?;
        let act = self.results.get(idx).map(|r| r.action.clone());
        self.begin_close();
        act
    }

    fn on_query_changed(&mut self, gfx: &GfxContext, cfg: &TaskbarConfig) {
        self.rebuild_results(cfg.is_tr());
        self.selected_idx = 0;
        self.sel_visual_y = 0.0;
        self.sel_vel_y = 0.0;
        self.hover_idx = None;
        self.sync_window_size(cfg);
        self.render(gfx, cfg);
    }

    fn rebuild_results(&mut self, tr: bool) {
        self.results.clear();
        let q = self.query.trim();
        let ql = q.to_lowercase();

        // 1. Live Math Calculator
        if !q.is_empty() {
            if let Some(val) = eval_math_expr(q) {
                let formatted = format_math_result(val);
                let sub = if tr {
                    format!("{}  •  Enter ile panoya kopyala", q)
                } else {
                    format!("{}  •  Press Enter to copy", q)
                };
                self.results.push(SpotlightResult {
                    title: format!("= {}", formatted),
                    subtitle: sub,
                    glyph: "\u{E8EF}",
                    icon: None,
                    action: SpotlightAction::CopyText(formatted),
                    badge: t(tr, "Calc", "Hesap"),
                });
            }
        }

        // 2. Quick System Commands (matches both English & Turkish keywords in either UI language!)
        let sys_cmds: &[(&str, &str, &str, &'static str, SpotlightAction)] = &[
            (t(tr, "Toggle Bluetooth", "Bluetooth Aç / Kapat"), t(tr, "Turn wireless Bluetooth radio on or off", "Kablosuz Bluetooth radyosunu değiştir"), "bluetooth bt kulaklik", "\u{E702}", SpotlightAction::ToggleBluetooth),
            (t(tr, "Toggle Wi-Fi", "Wi-Fi Aç / Kapat"), t(tr, "Turn wireless network on or off", "Kablosuz ağı aç veya kapat"), "wifi wi-fi ag kablosuz wireless", "\u{E701}", SpotlightAction::ToggleWifi),
            (t(tr, "Toggle Dark / Light Mode", "Koyu / Açık Tema"), t(tr, "Switch Windows appearance theme", "Windows görünüm temasını değiştir"), "koyu acik dark light theme tema", "\u{E708}", SpotlightAction::ToggleDarkMode),
            (t(tr, "Take Screenshot", "Ekran Görüntüsü Al"), t(tr, "Launch Windows snipping overlay", "Ekran alıntısı aracını başlat"), "ekran goruntu ss screenshot snip", "\u{E722}", SpotlightAction::TakeScreenshot),
            (t(tr, "Lock PC", "Bilgisayarı Kilitle"), t(tr, "Lock Windows session immediately", "Oturumu hemen kilitle"), "kilitle lock kilit", "\u{E72E}", SpotlightAction::LockPc),
            (t(tr, "Sleep", "Uyku Modu"), t(tr, "Put PC into sleep mode", "Bilgisayarı uykuya al"), "uyku sleep suspend", "\u{E708}", SpotlightAction::SleepPc),
            (t(tr, "Shut Down PC", "Bilgisayarı Kapat"), t(tr, "Safely shut down the computer", "Sistemi güvenli şekilde kapat"), "kapat shutdown poweroff bilgisayari bilgisayarı", "\u{E7E8}", SpotlightAction::ShutdownPc),
            (t(tr, "Restart PC", "Yeniden Başlat"), t(tr, "Restart Windows", "Bilgisayarı yeniden başlat"), "yeniden baslat başlat restart reboot", "\u{E777}", SpotlightAction::RestartPc),
            (t(tr, "Task Manager", "Görev Yöneticisi"), t(tr, "Open Windows Task Manager", "Task Manager'ı aç"), "gorev görev task manager", "\u{E9D9}", SpotlightAction::OpenTaskManager),
            (t(tr, "NovaBar Settings", "NovaBar Ayarları"), t(tr, "Open NovaBar preferences", "NovaBar dock ve tema ayarları"), "ayar novabar settings preferences", "\u{E713}", SpotlightAction::OpenNovaSettings),
            (t(tr, "Windows Sound Settings", "Windows Ses Ayarları"), t(tr, "Open system sound settings", "Sistem ses ayarlarını aç"), "ses sound audio", "\u{E767}", SpotlightAction::OpenSoundSettings),
        ];

        let mut scored: Vec<(i32, SpotlightResult)> = Vec::new();

        if !ql.is_empty() {
            for (title, sub, kw, glyph, act) in sys_cmds {
                let tl = title.to_lowercase();
                if let Some(sc) = match_score(&ql, &tl, kw) {
                    scored.push((
                        sc + 15,
                        SpotlightResult {
                            title: (*title).to_string(),
                            subtitle: (*sub).to_string(),
                            glyph,
                            icon: None,
                            action: act.clone(),
                            badge: t(tr, "Command", "Komut"),
                        },
                    ));
                }
            }
        }

        // 3. Running Windows + Pinned & Start Menu Apps
        for app in &self.indexed {
            let sc = if ql.is_empty() {
                if app.boost > 0 { Some(app.boost) } else { None }
            } else {
                match_score(&ql, &app.name_lower, "").map(|s| s + app.boost)
            };
            if let Some(score) = sc {
                let (action, badge) = if let Some(h) = app.hwnd {
                    (SpotlightAction::FocusWindow(h), t(tr, "Open", "Açık"))
                } else {
                    (
                        SpotlightAction::LaunchPath {
                            path: app.path.clone(),
                            args: app.args.clone(),
                            wd: app.wd.clone(),
                        },
                        t(tr, "App", "Uygulama"),
                    )
                };
                scored.push((
                    score,
                    SpotlightResult {
                        title: app.name.clone(),
                        subtitle: app.subtitle.clone(),
                        glyph: "\u{E737}",
                        icon: app.icon.clone(),
                        action,
                        badge,
                    },
                ));
            }
        }

        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.title.cmp(&b.1.title)));
        let remain = 6usize.saturating_sub(self.results.len());
        for (_, mut r) in scored.into_iter().take(remain) {
            // Lazy-load Start Menu icons ONLY for the visible top 6 results (<4ms instant Spotlight open!)
            if r.icon.is_none() {
                if let SpotlightAction::LaunchPath { ref path, .. } = r.action {
                    if !path.is_empty() {
                        r.icon = icons::get_icon_for_file(path);
                    }
                }
            }
            self.results.push(r);
        }
    }

    pub fn render(&mut self, gfx: &GfxContext, cfg: &TaskbarConfig) {
        let Some(ref surf) = self.surface else { return };
        let pal = ThemePalette::from_config(cfg);
        let w = surf.dip_width();
        let h = surf.dip_height();
        let dc = &surf.dc;

        // Morph animation emerging directly out of the centered Home Indicator pill!
        let (morph_t, width_t, panel_op, trans_blur) = if let Some(closed) = self.closing_at {
            let raw = (closed.elapsed().as_secs_f32() / 0.215).clamp(0.0, 1.0);
            let e = ease_out_quart(raw);
            let vel = if raw < 0.85 { 4.0 * (1.0 - raw).powi(3) } else { 0.0 };
            let m = 1.0 - e;
            let wt = (1.0 - ease_out_quart((raw * 1.05).clamp(0.0, 1.0))).clamp(0.0, 1.0);
            let pop = (1.0 - raw.powf(1.8)).clamp(0.0, 1.0);
            (m, wt, pop, (vel * 1.25).min(4.4))
        } else {
            let raw = (self.opened_at.elapsed().as_secs_f32() / 0.295).clamp(0.0, 1.0);
            let e = ease_out_quart(raw);
            let vel = if raw < 0.78 { 4.0 * (1.0 - raw).powi(3) } else { 0.0 };
            // Width inflates smoothly out of the pill just slightly ahead of height for an organic Apple morph!
            let wt = ease_out_quart((raw * 1.12).clamp(0.0, 1.0));
            let pop = (raw * 2.6).clamp(0.0, 1.0);
            (e, wt, pop, (vel * 1.35).min(4.8))
        };

        let blur_sd = if cfg.enable_motion_blur { trans_blur } else { 0.0 };
        let pad = 16.0;
        let edge_gap = self.resting_edge_gap_dip(cfg);
        let rest_w = (w - pad * 2.0).max(200.0);
        let rest_h = (h - pad - edge_gap).max(56.0);
        let rest_y = if cfg.position == BarPosition::Top { edge_gap } else { pad };

        let pill_w = (cfg.home_indicator_width as f32).clamp(72.0, 240.0);
        let pill_h = 6.0f32;
        let pill_y = if cfg.position == BarPosition::Top { 4.0 } else { h - 10.0 };

        let cur_w = lerp(pill_w, rest_w, width_t);
        let cur_h = lerp(pill_h, rest_h, morph_t);
        let cur_x = (w - cur_w) * 0.5;
        let cur_y = if cfg.position == BarPosition::Top {
            lerp(pill_y, rest_y, morph_t)
        } else {
            let cur_bottom = lerp(pill_y + pill_h, rest_y + rest_h, morph_t);
            cur_bottom - cur_h
        };
        let cur_r = lerp(3.0, 18.0, morph_t).min(cur_h * 0.5);
        let panel = RectF::new(cur_x, cur_y, cur_w, cur_h);

        // Inner text & list fade cleanly once the pill has inflated past 24%
        let op = ((morph_t - 0.24) / 0.76).clamp(0.0, 1.0) * panel_op;

        self.hit_regions.clear();
        surf.begin_draw_blurred(blur_sd, 90.0);
        draw_liquid_glass_panel(dc, panel, cur_r, &pal, panel_op);

        // Subtle luminous birth sheen along the bottom edge while emerging from the indicator pill
        if morph_t > 0.04 && morph_t < 0.78 {
            let sheen = (1.0 - ((morph_t - 0.35).abs() / 0.43)).clamp(0.0, 1.0);
            stroke_rounded_rect(
                dc,
                panel.inset(0.6),
                (cur_r - 0.6).max(0.0),
                pal.accent.with_alpha(0.45 * sheen * panel_op),
                1.1,
            );
        }

        if op <= 0.01 {
            surf.end_draw(gfx);
            return;
        }

        unsafe {
            dc.PushAxisAlignedClip(&panel.to_d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }

        // Search input header row (stays cleanly anchored at top of expanding panel)
        let search_r = RectF::new(panel.x, panel.y, panel.w, 56.0);
        draw_glyph(
            dc,
            gfx,
            "\u{E721}",
            RectF::new(search_r.x + 14.0, search_r.y, 32.0, search_r.h),
            pal.accent.scale_alpha(op),
            17.0,
        );

        let text_r = RectF::new(search_r.x + 52.0, search_r.y, search_r.w - 118.0, search_r.h);
        if self.query.is_empty() {
            draw_text(
                dc,
                gfx,
                t(cfg.is_tr(), "Search apps, commands or calculate...", "Uygulama, komut veya hesaplama yazın..."),
                text_r,
                pal.muted.scale_alpha(0.85 * op),
                &pal.font_family,
                16.0,
                Weight::Normal,
                HAlign::Left,
                VAlign::Center,
                false,
            );
        } else {
            draw_text(
                dc,
                gfx,
                &self.query,
                text_r,
                pal.text.scale_alpha(op),
                &pal.font_family,
                16.5,
                Weight::SemiBold,
                HAlign::Left,
                VAlign::Center,
                false,
            );
            // Crisp vertical caret right after query text
            let tw = gfx.measure_text_width(&pal.font_family, 16.5, Weight::SemiBold, &self.query);
            let cx = (text_r.x + tw + 2.0).min(text_r.x + text_r.w - 2.0);
            fill_rounded_rect(
                dc,
                RectF::new(cx, search_r.y + 16.0, 2.0, 24.0),
                1.0,
                pal.accent.scale_alpha(op),
            );
        }

        // Subtle ESC hint chip on right
        let esc_r = RectF::new(search_r.x + search_r.w - 52.0, search_r.y + 17.0, 36.0, 22.0);
        fill_rounded_rect(dc, esc_r, 6.0, Rgba::new(1.0, 1.0, 1.0, 0.08 * op));
        stroke_rounded_rect(dc, esc_r.inset(0.5), 5.5, pal.border.scale_alpha(0.4 * op), 0.8);
        draw_text(
            dc,
            gfx,
            "ESC",
            esc_r,
            pal.muted.scale_alpha(op),
            &pal.font_family,
            9.5,
            Weight::SemiBold,
            HAlign::Center,
            VAlign::Center,
            false,
        );

        // Results List
        if !self.results.is_empty() {
            fill_rounded_rect(
                dc,
                RectF::new(panel.x + 14.0, panel.y + 56.0, panel.w - 28.0, 1.0),
                0.5,
                pal.border.scale_alpha(0.4 * op),
            );

            let list_top = panel.y + 64.0;
            let row_x = panel.x + 10.0;
            let row_w = panel.w - 20.0;

            // Gliding active selection highlight pill + localized vertical motion-blur trail!
            let pill = RectF::new(row_x, list_top + self.sel_visual_y, row_w, 42.0);
            if cfg.enable_motion_blur && self.sel_vel_y.abs() > 28.0 {
                let trail = (-self.sel_vel_y * 0.014).clamp(-14.0, 14.0);
                let s = (trail.abs() / 8.0).clamp(0.2, 1.0);
                for &(frac, am) in &[(1.0f32, 0.16f32), (0.52f32, 0.28f32)] {
                    let tr = RectF::new(pill.x, pill.y + trail * frac, pill.w, pill.h);
                    fill_rounded_rect(dc, tr, 10.0, pal.accent.with_alpha(0.22 * op * am * s));
                }
            }
            fill_rounded_rect(dc, pill, 10.0, pal.accent.with_alpha(0.24 * op));
            stroke_rounded_rect(dc, pill.inset(0.5), 9.5, pal.accent.with_alpha(0.52 * op), 0.9);

            for (i, res) in self.results.iter().enumerate() {
                let row = RectF::new(row_x, list_top + i as f32 * 46.0, row_w, 42.0);
                self.hit_regions.push(HitRegion { rect: row, action: i });

                let ic_r = RectF::new(row.x + 10.0, row.y + 9.0, 24.0, 24.0);
                if let Some(ref bmp) = res.icon {
                    draw_cached_icon_bitmap(surf, bmp, ic_r, op);
                } else {
                    fill_rounded_rect(dc, ic_r, 7.0, Rgba::new(1.0, 1.0, 1.0, 0.09 * op));
                    draw_glyph(dc, gfx, res.glyph, ic_r, pal.accent.scale_alpha(op), 13.0);
                }

                draw_text(
                    dc,
                    gfx,
                    &res.title,
                    RectF::new(row.x + 44.0, row.y + 4.0, row.w - 118.0, 19.0),
                    pal.text.scale_alpha(op),
                    &pal.font_family,
                    12.6,
                    Weight::SemiBold,
                    HAlign::Left,
                    VAlign::Center,
                    false,
                );
                draw_text(
                    dc,
                    gfx,
                    &res.subtitle,
                    RectF::new(row.x + 44.0, row.y + 22.0, row.w - 118.0, 15.0),
                    pal.muted.scale_alpha(op),
                    &pal.font_family,
                    10.2,
                    Weight::Normal,
                    HAlign::Left,
                    VAlign::Center,
                    false,
                );

                let badge_r = RectF::new(row.x + row.w - 68.0, row.y + 11.0, 58.0, 20.0);
                fill_rounded_rect(dc, badge_r, 6.0, Rgba::new(1.0, 1.0, 1.0, 0.08 * op));
                draw_text(
                    dc,
                    gfx,
                    res.badge,
                    badge_r,
                    pal.muted.scale_alpha(op),
                    &pal.font_family,
                    9.6,
                    Weight::SemiBold,
                    HAlign::Center,
                    VAlign::Center,
                    false,
                );
            }
        }

        unsafe {
            dc.PopAxisAlignedClip();
        }

        surf.end_draw(gfx);
    }
}

impl Drop for SpotlightHost {
    fn drop(&mut self) {
        self.destroy_immediately();
    }
}

pub fn copy_text_to_clipboard(text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes_len = wide.len() * 2;
    unsafe {
        if OpenClipboard(HWND::default()).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, bytes_len) {
            let ptr = GlobalLock(hmem);
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr() as *const u8, ptr as *mut u8, bytes_len);
                let _ = GlobalUnlock(hmem);
                const CF_UNICODETEXT: u32 = 13;
                let _ = SetClipboardData(
                    CF_UNICODETEXT,
                    windows::Win32::Foundation::HANDLE(hmem.0),
                );
            }
        }
        let _ = CloseClipboard();
    }
}

fn build_lightweight_app_index(dock_items: &[TaskbarItem], tr: bool) -> Vec<IndexedApp> {
    let mut list = Vec::new();
    let mut seen = HashSet::new();

    // 1. Running & pinned dock items first (instant focus/launch with cached icons!)
    for it in dock_items {
        let nl = it.app_name.to_lowercase();
        if seen.insert(nl.clone()) {
            list.push(IndexedApp {
                name: it.app_name.clone(),
                name_lower: nl,
                path: it.executable_path.clone(),
                args: it.arguments.clone(),
                wd: it.working_directory.clone(),
                hwnd: it.primary_hwnd().map(|h| h.0 as isize),
                subtitle: if it.is_running {
                    it.title.clone()
                } else {
                    t(tr, "Pinned app", "Sabitli uygulama").to_string()
                },
                icon: it.icon.clone(),
                boost: if it.is_running { 40 } else { 25 },
            });
        }
    }

    // 2. Fast read-only scan of Start Menu .lnk shortcuts (depth <= 2, <6ms!)
    let mut roots = Vec::new();
    if let Ok(appdata) = std::env::var("APPDATA") {
        roots.push(PathBuf::from(appdata).join("Microsoft\\Windows\\Start Menu\\Programs"));
    }
    if let Ok(progdata) = std::env::var("PROGRAMDATA") {
        roots.push(PathBuf::from(progdata).join("Microsoft\\Windows\\Start Menu\\Programs"));
    }

    let start_sub = t(tr, "Start Menu App", "Başlat Menüsü Uygulaması");
    for root in roots {
        scan_lnk_dir(&root, 0, start_sub, &mut seen, &mut list);
    }

    list
}

fn scan_lnk_dir(dir: &Path, depth: u8, start_sub: &str, seen: &mut HashSet<String>, out: &mut Vec<IndexedApp>) {
    if depth > 2 || out.len() > 260 {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            scan_lnk_dir(&p, depth + 1, start_sub, seen, out);
        } else if p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("lnk"))
            .unwrap_or(false)
        {
            let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else { continue };
            let low = stem.to_lowercase();
            if low.contains("uninstall") || low.contains("kaldır") || low.contains("readme") || low.contains("help") {
                continue;
            }
            if !seen.insert(low.clone()) {
                continue;
            }
            let pstr = p.to_string_lossy().to_string();
            out.push(IndexedApp {
                name: stem.to_string(),
                name_lower: low,
                path: pstr,
                args: String::new(),
                wd: String::new(),
                hwnd: None,
                subtitle: start_sub.to_string(),
                icon: None,
                boost: 0,
            });
        }
    }
}

fn match_score(query_lower: &str, name_lower: &str, keywords: &str) -> Option<i32> {
    if name_lower == query_lower {
        return Some(120);
    }
    if name_lower.starts_with(query_lower) {
        return Some(95);
    }
    if name_lower.split_whitespace().any(|w| w.starts_with(query_lower)) {
        return Some(80);
    }
    if name_lower.contains(query_lower) {
        return Some(60);
    }
    if !keywords.is_empty() && keywords.split_whitespace().any(|k| k.starts_with(query_lower) || k.contains(query_lower)) {
        return Some(55);
    }
    None
}

// ─── Minimal Safe Recursive-Descent Math Evaluator ─────────────────────────────
fn eval_math_expr(input: &str) -> Option<f64> {
    let s = input.replace(',', ".").replace('×', "*").replace('÷', "/");
    // Require at least one operator so plain numbers like "2026" don't show a pointless calculator row
    if !s.chars().any(|c| matches!(c, '+' | '-' | '*' | '/' | '^' | '%' | '(')) {
        return None;
    }
    if !s.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | '+' | '-' | '*' | '/' | '^' | '%' | '(' | ')' | ' ')) {
        return None;
    }
    let bytes = s.as_bytes();
    let mut pos = 0usize;
    let val = parse_add_sub(bytes, &mut pos)?;
    skip_ws(bytes, &mut pos);
    if pos == bytes.len() && val.is_finite() {
        Some(val)
    } else {
        None
    }
}

fn skip_ws(b: &[u8], pos: &mut usize) {
    while *pos < b.len() && b[*pos] == b' ' {
        *pos += 1;
    }
}

fn parse_add_sub(b: &[u8], pos: &mut usize) -> Option<f64> {
    let mut lhs = parse_mul_div(b, pos)?;
    loop {
        skip_ws(b, pos);
        if *pos >= b.len() {
            break;
        }
        match b[*pos] {
            b'+' => { *pos += 1; lhs += parse_mul_div(b, pos)?; }
            b'-' => { *pos += 1; lhs -= parse_mul_div(b, pos)?; }
            _ => break,
        }
    }
    Some(lhs)
}

fn parse_mul_div(b: &[u8], pos: &mut usize) -> Option<f64> {
    let mut lhs = parse_pow(b, pos)?;
    loop {
        skip_ws(b, pos);
        if *pos >= b.len() {
            break;
        }
        match b[*pos] {
            b'*' => { *pos += 1; lhs *= parse_pow(b, pos)?; }
            b'/' => {
                *pos += 1;
                let rhs = parse_pow(b, pos)?;
                if rhs.abs() < 1e-12 { return None; }
                lhs /= rhs;
            }
            b'%' => {
                *pos += 1;
                let rhs = parse_pow(b, pos)?;
                if rhs.abs() < 1e-12 { return None; }
                lhs %= rhs;
            }
            _ => break,
        }
    }
    Some(lhs)
}

fn parse_pow(b: &[u8], pos: &mut usize) -> Option<f64> {
    let base = parse_unary(b, pos)?;
    skip_ws(b, pos);
    if *pos < b.len() && b[*pos] == b'^' {
        *pos += 1;
        let exp = parse_pow(b, pos)?;
        Some(base.powf(exp))
    } else {
        Some(base)
    }
}

fn parse_unary(b: &[u8], pos: &mut usize) -> Option<f64> {
    skip_ws(b, pos);
    if *pos >= b.len() {
        return None;
    }
    if b[*pos] == b'-' {
        *pos += 1;
        return Some(-parse_unary(b, pos)?);
    }
    if b[*pos] == b'+' {
        *pos += 1;
        return parse_unary(b, pos);
    }
    if b[*pos] == b'(' {
        *pos += 1;
        let v = parse_add_sub(b, pos)?;
        skip_ws(b, pos);
        if *pos < b.len() && b[*pos] == b')' {
            *pos += 1;
            return Some(v);
        }
        return None;
    }
    let start = *pos;
    let mut has_dot = false;
    while *pos < b.len() && (b[*pos].is_ascii_digit() || (!has_dot && b[*pos] == b'.')) {
        if b[*pos] == b'.' {
            has_dot = true;
        }
        *pos += 1;
    }
    if *pos == start {
        return None;
    }
    std::str::from_utf8(&b[start..*pos]).ok()?.parse::<f64>().ok()
}

fn format_math_result(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 && v.abs() < 1e15 {
        format!("{}", v.round() as i64)
    } else {
        let s = format!("{:.6}", v);
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}
