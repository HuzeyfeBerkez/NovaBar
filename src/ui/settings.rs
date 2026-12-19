use crate::config::{
    AppRuleAction, AppRuleEntry, BarPosition, BarWidthMode, IndicatorStyle, TaskbarConfig,
    TaskbarZone,
};
use crate::gfx::d2d::{GfxContext, HAlign, VAlign, Weight};
use crate::gfx::surface::DCompSurface;
use crate::gfx::theme::{
    draw_glyph, draw_modern_slider, draw_obsidian_matte_panel, draw_pill_toggle, draw_text,
    draw_thin_scrollbar, fill_rounded_rect, stroke_rounded_rect, RectF, Rgba, ThemePalette,
};
use crate::ui::{create_normal_dcomp_window, register_window_class, HitRegion};
use crate::win32;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE;
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, PostMessageW, SetForegroundWindow, ShowWindow, HTCAPTION, SW_SHOW,
    WM_NCLBUTTONDOWN,
};

pub const SETTINGS_CLASS: &str = "NovaBar_Settings_Rust";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    General,
    Appearance,
    ControlCenter,
    Items,
    Modules,
    HotkeysRules,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SettingsAction {
    CloseWindow,
    DragHeader,
    SelectTab(SettingsTab),
    Toggle(String),
    Slider { id: String, rect: RectF, min: f64, max: f64 },
    SetPosition(BarPosition),
    SetWidthMode(BarWidthMode),
    SetIndicator(IndicatorStyle),
    ApplyPreset(String),
    ToggleWidget(usize),
    CycleWidgetZone(usize),
    MoveWidget(usize, i32),
    ToggleRule(usize),
    DeleteRule(usize),
    AddPresetRule(String),
    ResetDefaults,
    RestoreWindowsTaskbar,
}

pub struct SettingsWindow {
    pub hwnd: HWND,
    surface: Option<DCompSurface>,
    dpi_scale: f32,
    active_tab: SettingsTab,
    scroll_y: f32,
    max_scroll_y: f32,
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
            active_tab: SettingsTab::General,
            scroll_y: 0.0,
            max_scroll_y: 0.0,
            hit_regions: Vec::new(),
            hover_idx: None,
            dragging_slider: None,
        }
    }

    pub fn is_open(&self) -> bool {
        !self.hwnd.is_invalid()
    }

    pub fn open(&mut self, gfx: &GfxContext, cfg: &TaskbarConfig) {
        if !self.hwnd.is_invalid() {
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
        let w_dip = 820.0f32;
        let h_dip = 590.0f32;
        let w_px = (w_dip * dpi).round() as i32;
        let h_px = (h_dip * dpi).round() as i32;
        let (x_px, y_px) = if let Some(m) = mon {
            (
                m.bounds.left + ((m.bounds.right - m.bounds.left) - w_px) / 2,
                m.bounds.top + ((m.bounds.bottom - m.bounds.top) - h_px) / 2,
            )
        } else {
            (200, 120)
        };

        if let Some(hwnd) = create_normal_dcomp_window(SETTINGS_CLASS, "NovaBar Ayarları", x_px, y_px, w_px, h_px) {
            if let Ok(surf) = DCompSurface::new(gfx, hwnd, w_px as u32, h_px as u32, dpi) {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_SHOW);
                    let _ = SetForegroundWindow(hwnd);
                }
                self.hwnd = hwnd;
                self.surface = Some(surf);
                self.scroll_y = 0.0;
                self.hover_idx = None;
                self.dragging_slider = None;
                self.render(gfx, cfg);
            } else {
                unsafe { let _ = DestroyWindow(hwnd); }
            }
        }
    }

    pub fn close(&mut self) {
        self.surface = None;
        if !self.hwnd.is_invalid() {
            unsafe { let _ = DestroyWindow(self.hwnd); }
            self.hwnd = HWND::default();
        }
        self.hit_regions.clear();
        self.hover_idx = None;
        self.dragging_slider = None;
        win32::trim_working_set();
    }

    pub fn on_mouse_move(&mut self, x_px: i32, y_px: i32, gfx: &GfxContext, cfg: &mut TaskbarConfig) -> bool {
        let dx = x_px as f32 / self.dpi_scale;
        let dy = y_px as f32 / self.dpi_scale;

        if let Some((ref id, r, min, max)) = self.dragging_slider.clone() {
            let frac = ((dx - r.x) / r.w.max(1.0)).clamp(0.0, 1.0) as f64;
            let val = min + (max - min) * frac;
            apply_slider_value(cfg, id, val);
            self.render(gfx, cfg);
            return true;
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
        false
    }

    /// Returns `(config_changed, restore_taskbar_requested)`.
    pub fn on_mouse_down(&mut self, x_px: i32, y_px: i32, gfx: &GfxContext, cfg: &mut TaskbarConfig) -> (bool, bool) {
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
        let mut restore_req = false;

        match act {
            SettingsAction::CloseWindow => {
                self.close();
                return (false, false);
            }
            SettingsAction::DragHeader => {
                unsafe {
                    let _ = ReleaseCapture();
                    let _ = PostMessageW(self.hwnd, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(0));
                }
                return (false, false);
            }
            SettingsAction::SelectTab(tab) => {
                self.active_tab = tab;
                self.scroll_y = 0.0;
                self.hover_idx = None;
            }
            SettingsAction::Toggle(id) => {
                apply_toggle(cfg, &id);
                changed = true;
            }
            SettingsAction::Slider { id, rect, min, max } => {
                let frac = ((dx - rect.x) / rect.w.max(1.0)).clamp(0.0, 1.0) as f64;
                let val = min + (max - min) * frac;
                apply_slider_value(cfg, &id, val);
                self.dragging_slider = Some((id, rect, min, max));
                changed = true;
            }
            SettingsAction::SetPosition(p) => {
                cfg.position = p;
                changed = true;
            }
            SettingsAction::SetWidthMode(wm) => {
                cfg.width_mode = wm;
                changed = true;
            }
            SettingsAction::SetIndicator(ind) => {
                cfg.active_indicator = ind;
                changed = true;
            }
            SettingsAction::ApplyPreset(name) => {
                cfg.apply_theme_preset(&name);
                changed = true;
            }
            SettingsAction::ToggleWidget(idx) => {
                if let Some(w) = cfg.widgets.get_mut(idx) {
                    w.is_enabled = !w.is_enabled;
                    changed = true;
                }
            }
            SettingsAction::CycleWidgetZone(idx) => {
                if let Some(w) = cfg.widgets.get_mut(idx) {
                    w.zone = match w.zone {
                        TaskbarZone::Left => TaskbarZone::Center,
                        TaskbarZone::Center => TaskbarZone::Right,
                        TaskbarZone::Right => TaskbarZone::Left,
                    };
                    changed = true;
                }
            }
            SettingsAction::MoveWidget(idx, delta) => {
                let target = idx as i32 + delta;
                if target >= 0 && (target as usize) < cfg.widgets.len() {
                    cfg.widgets.swap(idx, target as usize);
                    for (i, w) in cfg.widgets.iter_mut().enumerate() {
                        w.order = i as i32;
                    }
                    changed = true;
                }
            }
            SettingsAction::ToggleRule(idx) => {
                if let Some(r) = cfg.app_rules.get_mut(idx) {
                    r.enabled = !r.enabled;
                    changed = true;
                }
            }
            SettingsAction::DeleteRule(idx) => {
                if idx < cfg.app_rules.len() {
                    cfg.app_rules.remove(idx);
                    changed = true;
                }
            }
            SettingsAction::AddPresetRule(proc_name) => {
                if !cfg.app_rules.iter().any(|r| r.process_name.eq_ignore_ascii_case(&proc_name)) {
                    cfg.app_rules.push(AppRuleEntry {
                        process_name: proc_name,
                        action: AppRuleAction::HideTaskbar,
                        enabled: true,
                    });
                    changed = true;
                }
            }
            SettingsAction::ResetDefaults => {
                let pins = cfg.pinned_apps.clone();
                *cfg = TaskbarConfig::default();
                cfg.has_imported_windows_pins = true;
                cfg.pinned_apps = pins;
                changed = true;
            }
            SettingsAction::RestoreWindowsTaskbar => {
                restore_req = true;
            }
        }

        if self.is_open() {
            self.render(gfx, cfg);
        }
        (changed, restore_req)
    }

    pub fn on_mouse_up(&mut self) -> bool {
        let was_drag = self.dragging_slider.is_some();
        self.dragging_slider = None;
        was_drag
    }

    pub fn on_mouse_wheel(&mut self, delta: i32, gfx: &GfxContext, cfg: &TaskbarConfig) {
        if self.max_scroll_y > 0.5 {
            self.scroll_y = (self.scroll_y - (delta as f32 / 120.0) * 44.0).clamp(0.0, self.max_scroll_y);
            self.render(gfx, cfg);
        }
    }

    fn push_hit(&mut self, rect: RectF, action: SettingsAction) -> bool {
        let idx = self.hit_regions.len();
        self.hit_regions.push(HitRegion { rect, action });
        self.hover_idx == Some(idx)
    }

    pub fn render(&mut self, gfx: &GfxContext, cfg: &TaskbarConfig) {
        let Some(surf) = self.surface.take() else { return };
        let dc = surf.dc.clone();
        let pal = ThemePalette::from_config(cfg);
        let accent = pal.accent;
        let text_col = Rgba::from_u8(243, 245, 250, 255);
        let muted_col = Rgba::from_u8(152, 162, 182, 255);
        let card_bg = Rgba::from_u8(255, 255, 255, 11);
        let card_border = Rgba::from_u8(255, 255, 255, 24);
        let w = surf.dip_width();
        let h = surf.dip_height();

        self.hit_regions.clear();
        surf.begin_draw();

        // Soft Obsidian-Black to Charcoal-Gray Matte Gradient Background
        let outer = RectF::new(2.0, 2.0, w - 4.0, h - 4.0);
        draw_obsidian_matte_panel(&dc, outer, 16.0, 1.0);

        // Left Sidebar Panel
        let side_w = 210.0;
        let side_rect = RectF::new(outer.x + 1.0, outer.y + 1.0, side_w, outer.h - 2.0);
        fill_rounded_rect(&dc, side_rect, 15.0, Rgba::from_u8(10, 12, 16, 175));
        fill_rounded_rect(&dc, RectF::new(side_rect.x + side_rect.w - 1.0, side_rect.y + 12.0, 1.0, side_rect.h - 24.0), 0.5, Rgba::from_u8(255, 255, 255, 22));

        // Sidebar Brand Header + Drag area
        let drag_hdr = RectF::new(outer.x, outer.y, outer.w - 48.0, 48.0);
        self.push_hit(drag_hdr, SettingsAction::DragHeader);
        draw_text(&dc, gfx, "NovaBar", RectF::new(side_rect.x + 20.0, side_rect.y + 16.0, 120.0, 24.0), text_col, &pal.font_family, 18.0, Weight::Bold, HAlign::Left, VAlign::Center, false);
        let badge = RectF::new(side_rect.x + 114.0, side_rect.y + 19.0, 74.0, 19.0);
        fill_rounded_rect(&dc, badge, 9.5, accent.with_alpha(0.35));
        draw_text(&dc, gfx, "Rust v2.0", badge, text_col, &pal.font_family, 10.0, Weight::SemiBold, HAlign::Center, VAlign::Center, false);

        // Close Button (top-right)
        let close_r = RectF::new(outer.x + outer.w - 42.0, outer.y + 12.0, 30.0, 28.0);
        let close_h = self.push_hit(close_r, SettingsAction::CloseWindow);
        if close_h {
            fill_rounded_rect(&dc, close_r, 8.0, Rgba::from_u8(239, 68, 68, 180));
        }
        draw_glyph(&dc, gfx, "\u{E8BB}", close_r, text_col, 11.0);

        // Sidebar Navigation Tabs
        let tabs = [
            (SettingsTab::General, "\u{E713}", "Genel & Konum"),
            (SettingsTab::Appearance, "\u{E790}", "Görünüm & Tema"),
            (SettingsTab::ControlCenter, "\u{E9E9}", "Kontrol Merkezi"),
            (SettingsTab::Items, "\u{E737}", "Öğeler & Sabitler"),
            (SettingsTab::Modules, "\u{F0E2}", "Modül Düzeni"),
            (SettingsTab::HotkeysRules, "\u{E765}", "Kısayollar & Kurallar"),
        ];
        for (i, (tab, glyph, label)) in tabs.into_iter().enumerate() {
            let tr = RectF::new(side_rect.x + 12.0, side_rect.y + 64.0 + i as f32 * 42.0, side_w - 24.0, 36.0);
            let active = self.active_tab == tab;
            let hov = self.push_hit(tr, SettingsAction::SelectTab(tab));
            if active {
                fill_rounded_rect(&dc, tr, 10.0, accent.with_alpha(0.20));
                stroke_rounded_rect(&dc, tr.inset(0.5), 9.5, accent.with_alpha(0.50), 1.0);
            } else if hov {
                fill_rounded_rect(&dc, tr, 10.0, Rgba::from_u8(255, 255, 255, 16));
            }
            draw_glyph(&dc, gfx, glyph, RectF::new(tr.x + 8.0, tr.y, 22.0, tr.h), if active { accent } else { muted_col }, 13.5);
            draw_text(&dc, gfx, label, RectF::new(tr.x + 36.0, tr.y, tr.w - 42.0, tr.h), if active { text_col } else { muted_col }, &pal.font_family, 12.2, if active { Weight::SemiBold } else { Weight::Normal }, HAlign::Left, VAlign::Center, false);
        }

        // Sidebar bottom info card (Rust ultra-low overhead indicator)
        let info_r = RectF::new(side_rect.x + 12.0, side_rect.y + side_rect.h - 68.0, side_w - 24.0, 54.0);
        fill_rounded_rect(&dc, info_r, 10.0, Rgba::from_u8(255, 255, 255, 8));
        stroke_rounded_rect(&dc, info_r.inset(0.5), 9.5, card_border, 1.0);
        draw_text(&dc, gfx, "Native Rust Motoru", RectF::new(info_r.x + 10.0, info_r.y + 8.0, info_r.w - 20.0, 17.0), Rgba::from_u8(52, 211, 153, 255), &pal.font_family, 11.0, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
        draw_text(&dc, gfx, "Direct2D • 0 GC • Düşük RAM", RectF::new(info_r.x + 10.0, info_r.y + 27.0, info_r.w - 20.0, 16.0), muted_col, &pal.font_family, 10.0, Weight::Normal, HAlign::Left, VAlign::Center, false);

        // Content Viewport
        let content_x = side_rect.x + side_w + 22.0;
        let content_w = outer.x + outer.w - content_x - 24.0;
        let view = RectF::new(content_x, outer.y + 54.0, content_w, outer.h - 72.0);

        let tab_title = match self.active_tab {
            SettingsTab::General => "Genel & Konum",
            SettingsTab::Appearance => "Görünüm & Liquid Glass Tema",
            SettingsTab::ControlCenter => "iOS Kontrol Merkezi Özelleştirme",
            SettingsTab::Items => "Uygulama Öğeleri & Saat",
            SettingsTab::Modules => "Modül Düzeni (Sol / Orta / Sağ)",
            SettingsTab::HotkeysRules => "Kısayollar & Uygulama Kuralları",
        };
        draw_text(&dc, gfx, tab_title, RectF::new(content_x, outer.y + 16.0, content_w - 30.0, 28.0), text_col, &pal.font_family, 17.0, Weight::Bold, HAlign::Left, VAlign::Center, false);

        unsafe { dc.PushAxisAlignedClip(&view.to_d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE); }

        let cw = view.w - 12.0;
        let mut cy = view.y - self.scroll_y;
        let start_y = cy;

        match self.active_tab {
            SettingsTab::General => {
                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Windows Görev Çubuğunu Gizle", "Yerel görev çubuğu yerine NovaBar kullanılır", "HideNativeTaskbar", cfg.hide_native_taskbar, accent, card_bg, card_border, text_col, muted_col);
                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Ekran Çalışma Alanı Ayır", "Tam ekran pencereler dock altına taşmaz", "ReserveScreenSpace", cfg.reserve_screen_space, accent, card_bg, card_border, text_col, muted_col);
                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Windows Başlangıcında Çalıştır", "Bilgisayar açıldığında otomatik başlar", "RunAtStartup", cfg.run_at_startup, accent, card_bg, card_border, text_col, muted_col);
                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Tüm Monitörlerde Göster", "Çoklu monitörde her ekranda bağımsız dock", "ShowOnAllMonitors", cfg.show_on_all_monitors, accent, card_bg, card_border, text_col, muted_col);

                // Position chips
                self.draw_chips_row(
                    &dc, gfx, &pal, view.x, &mut cy, cw, "Konum",
                    &[
                        ("Alt (Bottom)", cfg.position == BarPosition::Bottom, SettingsAction::SetPosition(BarPosition::Bottom)),
                        ("Üst (Top)", cfg.position == BarPosition::Top, SettingsAction::SetPosition(BarPosition::Top)),
                    ],
                    accent, card_bg, card_border, text_col,
                );

                // Width Mode chips
                self.draw_chips_row(
                    &dc, gfx, &pal, view.x, &mut cy, cw, "Genişlik Modu",
                    &[
                        ("Otomatik Sığdır", cfg.width_mode == BarWidthMode::AutoFit, SettingsAction::SetWidthMode(BarWidthMode::AutoFit)),
                        ("Özel Yüzde", cfg.width_mode == BarWidthMode::FloatingCustom, SettingsAction::SetWidthMode(BarWidthMode::FloatingCustom)),
                        ("Tam Genişlik", cfg.width_mode == BarWidthMode::FullWidth, SettingsAction::SetWidthMode(BarWidthMode::FullWidth)),
                    ],
                    accent, card_bg, card_border, text_col,
                );

                self.draw_slider_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Dock Yüksekliği", &format!("{:.0} px", cfg.bar_height), "BarHeight", cfg.bar_height, 36.0, 76.0, accent, card_bg, card_border, text_col, muted_col);
                self.draw_slider_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Köşe Yuvarlaklığı", &format!("{:.0} px", cfg.corner_radius), "CornerRadius", cfg.corner_radius, 0.0, 28.0, accent, card_bg, card_border, text_col, muted_col);
                self.draw_slider_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Dikey Kenar Boşluğu", &format!("{:.0} px", cfg.vertical_margin), "VerticalMargin", cfg.vertical_margin, 0.0, 24.0, accent, card_bg, card_border, text_col, muted_col);

                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Otomatik Gizle (iPhone Çizgisi)", "Fare yalnızca ortadaki alt çizgiye gelince açılır", "AutoHide", cfg.auto_hide, accent, card_bg, card_border, text_col, muted_col);
                self.draw_slider_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Alt Çizgi Genişliği", &format!("{:.0} px", cfg.home_indicator_width), "HomeIndicatorWidth", cfg.home_indicator_width, 72.0, 260.0, accent, card_bg, card_border, text_col, muted_col);
                self.draw_slider_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Gizlenme Gecikmesi", &format!("{} ms", cfg.auto_hide_delay_ms), "AutoHideDelayMs", cfg.auto_hide_delay_ms as f64, 150.0, 1500.0, accent, card_bg, card_border, text_col, muted_col);

                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Tam Ekranda Gizle", "Tam ekran oyun ve videolarda otomatik gizlenir", "HideOnFullscreen", cfg.hide_on_fullscreen, accent, card_bg, card_border, text_col, muted_col);
                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Sıfır Yük Oyun Modu (Freeze)", "Tam ekran oyunda tüm arka plan taramalarını dondurur", "EnableGameFreezeMode", cfg.enable_game_freeze_mode, accent, card_bg, card_border, text_col, muted_col);
                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Süpürge Pencere Animasyonu (Genie)", "Pencere küçültme/büyütmede yumuşak macOS süpürge efekti", "EnableWindowGenieAnimation", cfg.enable_window_genie_animation, accent, card_bg, card_border, text_col, muted_col);
                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Ayrı Sağ Medya Paneli", "Çalan müziği dock sağında ayrı Liquid Glass panelde gösterir", "ShowFloatingMediaPanel", cfg.show_floating_media_panel, accent, card_bg, card_border, text_col, muted_col);
                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Sadece Medya Çalarken Göster", "Müzik/video yokken sağ medya panelini gizler", "MediaPanelOnlyWhenPlaying", cfg.media_panel_only_when_playing, accent, card_bg, card_border, text_col, muted_col);
                self.draw_slider_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Medya Paneli Genişliği", &format!("{:.0} px", cfg.media_panel_width), "MediaPanelWidth", cfg.media_panel_width, 180.0, 340.0, accent, card_bg, card_border, text_col, muted_col);
            }
            SettingsTab::Appearance => {
                // Theme Preset Cards Grid (2 columns)
                draw_text(&dc, gfx, "Hazır Tema Şablonları", RectF::new(view.x, cy, cw, 22.0), text_col, &pal.font_family, 13.0, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
                cy += 28.0;
                let presets = TaskbarConfig::theme_presets();
                let col_w = (cw - 10.0) * 0.5;
                for (i, &preset) in presets.iter().enumerate() {
                    let r = i / 2;
                    let c = i % 2;
                    let pr = RectF::new(view.x + c as f32 * (col_w + 10.0), cy + r as f32 * 44.0, col_w, 36.0);
                    let active = cfg.active_theme_preset.eq_ignore_ascii_case(preset);
                    let hov = self.push_hit(pr, SettingsAction::ApplyPreset(preset.to_string()));
                    fill_rounded_rect(&dc, pr, 10.0, if active { accent.with_alpha(0.24) } else if hov { Rgba::from_u8(255, 255, 255, 20) } else { card_bg });
                    stroke_rounded_rect(&dc, pr.inset(0.5), 9.5, if active { accent } else { card_border }, 1.0);
                    draw_text(&dc, gfx, preset, RectF::new(pr.x + 12.0, pr.y, pr.w - 24.0, pr.h), text_col, &pal.font_family, 12.0, if active { Weight::SemiBold } else { Weight::Normal }, HAlign::Left, VAlign::Center, false);
                }
                cy += ((presets.len() + 1) / 2) as f32 * 44.0 + 10.0;

                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Liquid Glass Cam Efekti", "Dock ve açılır panellerde yumuşak cam parlaklığı", "EnableLiquidGlass", cfg.enable_liquid_glass, accent, card_bg, card_border, text_col, muted_col);
                self.draw_slider_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Cam Parlaklık Yoğunluğu", &format!("{:.0}%", cfg.glass_sheen_intensity * 100.0), "GlassSheenIntensity", cfg.glass_sheen_intensity, 0.0, 0.75, accent, card_bg, card_border, text_col, muted_col);
                self.draw_slider_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Arka Plan Opaklığı", &format!("{:.0}%", cfg.background_opacity * 100.0), "BackgroundOpacity", cfg.background_opacity, 0.25, 0.98, accent, card_bg, card_border, text_col, muted_col);
                self.draw_slider_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Çerçeve Kalınlığı", &format!("{:.1} px", cfg.border_thickness), "BorderThickness", cfg.border_thickness, 0.0, 2.5, accent, card_bg, card_border, text_col, muted_col);
                self.draw_slider_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Animasyon Süresi", &format!("{:.0} ms", cfg.animation_duration_ms), "AnimationDurationMs", cfg.animation_duration_ms, 100.0, 420.0, accent, card_bg, card_border, text_col, muted_col);
                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Simge Hover Büyüme Efekti", "İmleç simgenin üzerine gelince hafif büyütür", "HoverScaleAnimation", cfg.hover_scale_animation, accent, card_bg, card_border, text_col, muted_col);
                self.draw_chips_row(
                    &dc, gfx, &pal, view.x, &mut cy, cw, "Aktif Uygulama Göstergesi",
                    &[
                        ("Hap (Pill)", cfg.active_indicator == IndicatorStyle::Pill, SettingsAction::SetIndicator(IndicatorStyle::Pill)),
                        ("Alt Çizgi", cfg.active_indicator == IndicatorStyle::Underline, SettingsAction::SetIndicator(IndicatorStyle::Underline)),
                        ("Nokta", cfg.active_indicator == IndicatorStyle::Dot, SettingsAction::SetIndicator(IndicatorStyle::Dot)),
                        ("Parlama", cfg.active_indicator == IndicatorStyle::BackgroundGlow, SettingsAction::SetIndicator(IndicatorStyle::BackgroundGlow)),
                    ],
                    accent, card_bg, card_border, text_col,
                );
            }
            SettingsTab::ControlCenter => {
                self.draw_slider_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Kontrol Merkezi Genişliği", &format!("{:.0} px", cfg.control_center_width), "ControlCenterWidth", cfg.control_center_width, 310.0, 460.0, accent, card_bg, card_border, text_col, muted_col);
                self.draw_slider_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Panel Köşe Yuvarlaklığı", &format!("{:.0} px", cfg.control_center_corner_radius), "ControlCenterCornerRadius", cfg.control_center_corner_radius, 10.0, 30.0, accent, card_bg, card_border, text_col, muted_col);
                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Bağlantı Kartları (Wi-Fi & Bluetooth)", "Hızlı kablosuz radyo aç/kapat butonları", "CcShowConnectivity", cfg.cc_show_connectivity, accent, card_bg, card_border, text_col, muted_col);
                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Hızlı Eylemler & Tema / Uyanık Tut", "Koyu Tema, Uyanık Tut, Ekran Alıntısı, Kilitle, Görev Y.", "CcShowQuickActions", cfg.cc_show_quick_actions, accent, card_bg, card_border, text_col, muted_col);
                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Ekran Parlaklık Çubuğu (DDC/CI)", "Monitör donanım parlaklık kontrolü", "CcShowBrightness", cfg.cc_show_brightness, accent, card_bg, card_border, text_col, muted_col);
                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Ses Kaydırıcısı", "Ana ses düzeyi ve sessize alma", "CcShowVolume", cfg.cc_show_volume, accent, card_bg, card_border, text_col, muted_col);
                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Medya Kartı", "Albüm kapağı ve çalma kontrolleri", "CcShowMedia", cfg.cc_show_media, accent, card_bg, card_border, text_col, muted_col);
                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Canlı CPU & RAM Göstergesi", "Anlık işlemci ve bellek kullanımı", "CcShowSystemStats", cfg.cc_show_system_stats, accent, card_bg, card_border, text_col, muted_col);
                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Alt Kısayol Çubuğu", "Windows Ses ve Ağ ayarları kısayolları", "CcShowFooterShortcuts", cfg.cc_show_footer_shortcuts, accent, card_bg, card_border, text_col, muted_col);
            }
            SettingsTab::Items => {
                // Automatic Windows Pin Sync Notice
                let note = RectF::new(view.x, cy, cw, 54.0);
                fill_rounded_rect(&dc, note, 11.0, accent.with_alpha(0.14));
                stroke_rounded_rect(&dc, note.inset(0.5), 10.5, accent.with_alpha(0.40), 1.0);
                draw_text(&dc, gfx, "Otomatik Windows Sabitleme Aktif", RectF::new(note.x + 14.0, note.y + 8.0, note.w - 28.0, 18.0), accent, &pal.font_family, 12.0, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
                draw_text(&dc, gfx, "Windows görev çubuğuna sabitlediğiniz uygulamalar (Dosya Gezgini dahil) otomatik eşitlenir.", RectF::new(note.x + 14.0, note.y + 27.0, note.w - 28.0, 18.0), muted_col, &pal.font_family, 10.8, Weight::Normal, HAlign::Left, VAlign::Center, false);
                cy += 64.0;

                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Sabit ve Açık Uygulamaları Birleştir", "Aynı uygulama tek simgede toplanır", "CombinePinnedAndRunning", cfg.combine_pinned_and_running, accent, card_bg, card_border, text_col, muted_col);
                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Aynı Uygulama Pencerelerini Grupla", "Birden fazla pencere tek simgede birleşir", "GroupSameAppWindows", cfg.group_same_app_windows, accent, card_bg, card_border, text_col, muted_col);
                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Pencere Başlıklarını Göster", "Simge yanında açık pencere adını yazar", "ShowWindowTitles", cfg.show_window_titles, accent, card_bg, card_border, text_col, muted_col);
                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Orta Tık Yeni Pencere Açar", "Simgeye orta tıklayınca yeni örnek başlatır", "MiddleClickOpensNewInstance", cfg.middle_click_opens_new_instance, accent, card_bg, card_border, text_col, muted_col);
                self.draw_slider_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Simge Boyutu", &format!("{:.0} px", cfg.icon_size), "IconSize", cfg.icon_size, 16.0, 42.0, accent, card_bg, card_border, text_col, muted_col);
                self.draw_slider_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Öğe Yüksekliği", &format!("{:.0} px", cfg.item_height), "ItemHeight", cfg.item_height, 26.0, 62.0, accent, card_bg, card_border, text_col, muted_col);
                self.draw_slider_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Simgeler Arası Boşluk", &format!("{:.0} px", cfg.item_spacing), "ItemSpacing", cfg.item_spacing, 1.0, 14.0, accent, card_bg, card_border, text_col, muted_col);
                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Saatte Tarihi Göster", "Saat altında tarih satırı görünür", "ShowDate", cfg.show_date, accent, card_bg, card_border, text_col, muted_col);
                self.draw_toggle_row(&dc, gfx, &pal, view.x, &mut cy, cw, "Saniyeyi Göster", "Saat üzerinde canlı saniye sayacı", "ShowSeconds", cfg.show_seconds, accent, card_bg, card_border, text_col, muted_col);
            }
            SettingsTab::Modules => {
                for (idx, wcfg) in cfg.widgets.iter().enumerate() {
                    let row = RectF::new(view.x, cy, cw, 46.0);
                    fill_rounded_rect(&dc, row, 10.0, card_bg);
                    stroke_rounded_rect(&dc, row.inset(0.5), 9.5, card_border, 1.0);
                    draw_text(&dc, gfx, &wcfg.display_name, RectF::new(row.x + 14.0, row.y, cw - 220.0, row.h), text_col, &pal.font_family, 12.2, Weight::SemiBold, HAlign::Left, VAlign::Center, false);

                    // Zone cycle chip
                    let ztxt = match wcfg.zone {
                        TaskbarZone::Left => "Sol",
                        TaskbarZone::Center => "Orta",
                        TaskbarZone::Right => "Sağ",
                    };
                    let zbtn = RectF::new(row.x + row.w - 190.0, row.y + 9.0, 58.0, 28.0);
                    let zh = self.push_hit(zbtn, SettingsAction::CycleWidgetZone(idx));
                    fill_rounded_rect(&dc, zbtn, 8.0, if zh { accent.with_alpha(0.32) } else { Rgba::from_u8(255, 255, 255, 16) });
                    draw_text(&dc, gfx, ztxt, zbtn, text_col, &pal.font_family, 11.0, Weight::SemiBold, HAlign::Center, VAlign::Center, false);

                    // Up / Down arrows
                    let up = RectF::new(row.x + row.w - 124.0, row.y + 9.0, 26.0, 28.0);
                    let dn = RectF::new(row.x + row.w - 94.0, row.y + 9.0, 26.0, 28.0);
                    let uh = self.push_hit(up, SettingsAction::MoveWidget(idx, -1));
                    let dh = self.push_hit(dn, SettingsAction::MoveWidget(idx, 1));
                    if uh { fill_rounded_rect(&dc, up, 7.0, Rgba::from_u8(255, 255, 255, 24)); }
                    if dh { fill_rounded_rect(&dc, dn, 7.0, Rgba::from_u8(255, 255, 255, 24)); }
                    draw_glyph(&dc, gfx, "\u{E70E}", up, muted_col, 10.0);
                    draw_glyph(&dc, gfx, "\u{E70D}", dn, muted_col, 10.0);

                    // Enable toggle
                    let t_rect = RectF::new(row.x + row.w - 56.0, row.y + 12.0, 42.0, 22.0);
                    let th = self.push_hit(t_rect, SettingsAction::ToggleWidget(idx));
                    draw_pill_toggle(&dc, t_rect.x, t_rect.y, wcfg.is_enabled, accent, th);

                    cy += 54.0;
                }
            }
            SettingsTab::HotkeysRules => {
                draw_text(&dc, gfx, "Global Kısayollar", RectF::new(view.x, cy, cw, 22.0), text_col, &pal.font_family, 13.0, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
                cy += 26.0;
                for hk in &cfg.hotkeys {
                    let row = RectF::new(view.x, cy, cw, 40.0);
                    fill_rounded_rect(&dc, row, 10.0, card_bg);
                    stroke_rounded_rect(&dc, row.inset(0.5), 9.5, card_border, 1.0);
                    let label = match hk.action.as_str() {
                        "ToggleBar" => "NovaBar Göster / Gizle",
                        "OpenSettings" => "NovaBar Ayarlarını Aç",
                        "RestoreWindowsTaskbar" => "Acil Kurtarma (Windows Görev Çubuğunu Geri Getir)",
                        other => other,
                    };
                    draw_text(&dc, gfx, label, RectF::new(row.x + 14.0, row.y, cw - 150.0, row.h), text_col, &pal.font_family, 12.0, Weight::Normal, HAlign::Left, VAlign::Center, false);
                    let kchip = RectF::new(row.x + row.w - 134.0, row.y + 8.0, 122.0, 24.0);
                    fill_rounded_rect(&dc, kchip, 7.0, accent.with_alpha(0.18));
                    draw_text(&dc, gfx, &hk.format_display(), kchip, accent, &pal.font_family, 11.0, Weight::SemiBold, HAlign::Center, VAlign::Center, false);
                    cy += 46.0;
                }

                cy += 10.0;
                draw_text(&dc, gfx, "Uygulama Gizleme Kuralları", RectF::new(view.x, cy, cw, 22.0), text_col, &pal.font_family, 13.0, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
                cy += 26.0;

                for (idx, r) in cfg.app_rules.iter().enumerate() {
                    let row = RectF::new(view.x, cy, cw, 42.0);
                    fill_rounded_rect(&dc, row, 10.0, card_bg);
                    stroke_rounded_rect(&dc, row.inset(0.5), 9.5, card_border, 1.0);
                    draw_text(&dc, gfx, &r.process_name, RectF::new(row.x + 14.0, row.y, cw - 140.0, row.h), text_col, &pal.font_family, 12.0, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
                    let tr = RectF::new(row.x + row.w - 94.0, row.y + 10.0, 42.0, 22.0);
                    let th = self.push_hit(tr, SettingsAction::ToggleRule(idx));
                    draw_pill_toggle(&dc, tr.x, tr.y, r.enabled, accent, th);
                    let del = RectF::new(row.x + row.w - 42.0, row.y + 7.0, 28.0, 28.0);
                    let dh = self.push_hit(del, SettingsAction::DeleteRule(idx));
                    if dh { fill_rounded_rect(&dc, del, 7.0, Rgba::from_u8(239, 68, 68, 120)); }
                    draw_glyph(&dc, gfx, "\u{E74D}", del, Rgba::from_u8(252, 129, 129, 255), 12.0);
                    cy += 48.0;
                }

                // Quick add popular games
                let quick_games = ["League of Legends", "GTA5", "FortniteClient-Win64-Shipping"];
                let qw = (cw - 16.0) / 3.0;
                for (i, g) in quick_games.into_iter().enumerate() {
                    let qr = RectF::new(view.x + i as f32 * (qw + 8.0), cy + 4.0, qw, 30.0);
                    let qh = self.push_hit(qr, SettingsAction::AddPresetRule(g.to_string()));
                    fill_rounded_rect(&dc, qr, 8.0, if qh { accent.with_alpha(0.24) } else { card_bg });
                    stroke_rounded_rect(&dc, qr.inset(0.5), 7.5, card_border, 1.0);
                    draw_text(&dc, gfx, &format!("+ {}", g), qr, muted_col, &pal.font_family, 10.5, Weight::Normal, HAlign::Center, VAlign::Center, false);
                }
                cy += 48.0;

                // Action buttons: Restore Windows Taskbar & Reset Defaults
                let b1 = RectF::new(view.x, cy, (cw - 10.0) * 0.5, 38.0);
                let b2 = RectF::new(b1.x + b1.w + 10.0, cy, b1.w, 38.0);
                let h1 = self.push_hit(b1, SettingsAction::RestoreWindowsTaskbar);
                fill_rounded_rect(&dc, b1, 10.0, if h1 { accent.with_alpha(0.28) } else { card_bg });
                stroke_rounded_rect(&dc, b1.inset(0.5), 9.5, accent.with_alpha(0.45), 1.0);
                draw_text(&dc, gfx, "Windows Görev Çubuğunu Geri Getir", b1, text_col, &pal.font_family, 11.5, Weight::SemiBold, HAlign::Center, VAlign::Center, false);

                let h2 = self.push_hit(b2, SettingsAction::ResetDefaults);
                fill_rounded_rect(&dc, b2, 10.0, if h2 { Rgba::from_u8(239, 68, 68, 90) } else { card_bg });
                stroke_rounded_rect(&dc, b2.inset(0.5), 9.5, Rgba::from_u8(239, 68, 68, 110), 1.0);
                draw_text(&dc, gfx, "Varsayılan Ayarlara Sıfırla", b2, Rgba::from_u8(252, 129, 129, 255), &pal.font_family, 11.5, Weight::SemiBold, HAlign::Center, VAlign::Center, false);
                cy += 48.0;
            }
        }

        let total_content_h = cy - start_y + 12.0;
        self.max_scroll_y = (total_content_h - view.h).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll_y);

        unsafe { dc.PopAxisAlignedClip(); }

        if self.max_scroll_y > 0.5 {
            draw_thin_scrollbar(
                &dc,
                RectF::new(view.x + view.w - 7.0, view.y + 4.0, 6.0, view.h - 8.0),
                total_content_h,
                view.h,
                self.scroll_y,
                1.0,
            );
        }

        surf.end_draw(gfx);
        self.surface = Some(surf);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_toggle_row(
        &mut self,
        dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext,
        gfx: &GfxContext,
        pal: &ThemePalette,
        x: f32,
        cy: &mut f32,
        w: f32,
        title: &str,
        sub: &str,
        id: &str,
        value: bool,
        accent: Rgba,
        card_bg: Rgba,
        card_border: Rgba,
        text_col: Rgba,
        muted_col: Rgba,
    ) {
        let r = RectF::new(x, *cy, w, 54.0);
        let hov = self.push_hit(r, SettingsAction::Toggle(id.to_string()));
        fill_rounded_rect(dc, r, 11.0, if hov { Rgba::from_u8(255, 255, 255, 18) } else { card_bg });
        stroke_rounded_rect(dc, r.inset(0.5), 10.5, card_border, 1.0);
        draw_text(dc, gfx, title, RectF::new(r.x + 14.0, r.y + 8.0, r.w - 80.0, 19.0), text_col, &pal.font_family, 12.4, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
        draw_text(dc, gfx, sub, RectF::new(r.x + 14.0, r.y + 28.0, r.w - 80.0, 17.0), muted_col, &pal.font_family, 10.6, Weight::Normal, HAlign::Left, VAlign::Center, false);
        draw_pill_toggle(dc, r.x + r.w - 56.0, r.y + 16.0, value, accent, hov);
        *cy += 62.0;
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_slider_row(
        &mut self,
        dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext,
        gfx: &GfxContext,
        pal: &ThemePalette,
        x: f32,
        cy: &mut f32,
        w: f32,
        title: &str,
        val_txt: &str,
        id: &str,
        val: f64,
        min: f64,
        max: f64,
        accent: Rgba,
        card_bg: Rgba,
        card_border: Rgba,
        text_col: Rgba,
        muted_col: Rgba,
    ) {
        let r = RectF::new(x, *cy, w, 62.0);
        fill_rounded_rect(dc, r, 11.0, card_bg);
        stroke_rounded_rect(dc, r.inset(0.5), 10.5, card_border, 1.0);
        draw_text(dc, gfx, title, RectF::new(r.x + 14.0, r.y + 8.0, r.w - 100.0, 19.0), text_col, &pal.font_family, 12.2, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
        draw_text(dc, gfx, val_txt, RectF::new(r.x + r.w - 94.0, r.y + 8.0, 80.0, 19.0), muted_col, &pal.font_family, 11.5, Weight::SemiBold, HAlign::Right, VAlign::Center, false);

        let sr = RectF::new(r.x + 14.0, r.y + 32.0, r.w - 28.0, 22.0);
        let sh = self.push_hit(sr, SettingsAction::Slider { id: id.to_string(), rect: sr, min, max });
        let frac = ((val - min) / (max - min).max(0.001)).clamp(0.0, 1.0) as f32;
        draw_modern_slider(dc, sr, frac, accent, sh, 1.0);
        *cy += 70.0;
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_chips_row(
        &mut self,
        dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext,
        gfx: &GfxContext,
        pal: &ThemePalette,
        x: f32,
        cy: &mut f32,
        w: f32,
        title: &str,
        options: &[(&str, bool, SettingsAction)],
        accent: Rgba,
        card_bg: Rgba,
        card_border: Rgba,
        text_col: Rgba,
    ) {
        let r = RectF::new(x, *cy, w, 72.0);
        fill_rounded_rect(dc, r, 11.0, card_bg);
        stroke_rounded_rect(dc, r.inset(0.5), 10.5, card_border, 1.0);
        draw_text(dc, gfx, title, RectF::new(r.x + 14.0, r.y + 7.0, r.w - 28.0, 18.0), text_col, &pal.font_family, 12.2, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
        let n = options.len().max(1) as f32;
        let cw = (r.w - 28.0 - (n - 1.0) * 8.0) / n;
        for (i, (label, active, act)) in options.iter().enumerate() {
            let cr = RectF::new(r.x + 14.0 + i as f32 * (cw + 8.0), r.y + 32.0, cw, 30.0);
            let ch = self.push_hit(cr, act.clone());
            fill_rounded_rect(dc, cr, 8.0, if *active { accent.with_alpha(0.28) } else if ch { Rgba::from_u8(255, 255, 255, 20) } else { Rgba::from_u8(255, 255, 255, 9) });
            stroke_rounded_rect(dc, cr.inset(0.5), 7.5, if *active { accent } else { card_border }, 1.0);
            draw_text(dc, gfx, label, cr, text_col, &pal.font_family, 11.3, if *active { Weight::SemiBold } else { Weight::Normal }, HAlign::Center, VAlign::Center, false);
        }
        *cy += 80.0;
    }
}

fn apply_toggle(cfg: &mut TaskbarConfig, id: &str) {
    match id {
        "HideNativeTaskbar" => cfg.hide_native_taskbar = !cfg.hide_native_taskbar,
        "ReserveScreenSpace" => cfg.reserve_screen_space = !cfg.reserve_screen_space,
        "RunAtStartup" => cfg.run_at_startup = !cfg.run_at_startup,
        "ShowOnAllMonitors" => cfg.show_on_all_monitors = !cfg.show_on_all_monitors,
        "AutoHide" => cfg.auto_hide = !cfg.auto_hide,
        "HideOnFullscreen" => cfg.hide_on_fullscreen = !cfg.hide_on_fullscreen,
        "EnableGameFreezeMode" => cfg.enable_game_freeze_mode = !cfg.enable_game_freeze_mode,
        "EnableWindowGenieAnimation" => cfg.enable_window_genie_animation = !cfg.enable_window_genie_animation,
        "ShowFloatingMediaPanel" => cfg.show_floating_media_panel = !cfg.show_floating_media_panel,
        "MediaPanelOnlyWhenPlaying" => cfg.media_panel_only_when_playing = !cfg.media_panel_only_when_playing,
        "EnableLiquidGlass" => cfg.enable_liquid_glass = !cfg.enable_liquid_glass,
        "HoverScaleAnimation" => cfg.hover_scale_animation = !cfg.hover_scale_animation,
        "CcShowConnectivity" => cfg.cc_show_connectivity = !cfg.cc_show_connectivity,
        "CcShowQuickActions" => cfg.cc_show_quick_actions = !cfg.cc_show_quick_actions,
        "CcShowBrightness" => cfg.cc_show_brightness = !cfg.cc_show_brightness,
        "CcShowVolume" => cfg.cc_show_volume = !cfg.cc_show_volume,
        "CcShowMedia" => cfg.cc_show_media = !cfg.cc_show_media,
        "CcShowSystemStats" => cfg.cc_show_system_stats = !cfg.cc_show_system_stats,
        "CcShowFooterShortcuts" => cfg.cc_show_footer_shortcuts = !cfg.cc_show_footer_shortcuts,
        "CombinePinnedAndRunning" => cfg.combine_pinned_and_running = !cfg.combine_pinned_and_running,
        "GroupSameAppWindows" => cfg.group_same_app_windows = !cfg.group_same_app_windows,
        "ShowWindowTitles" => cfg.show_window_titles = !cfg.show_window_titles,
        "MiddleClickOpensNewInstance" => cfg.middle_click_opens_new_instance = !cfg.middle_click_opens_new_instance,
        "ShowDate" => cfg.show_date = !cfg.show_date,
        "ShowSeconds" => cfg.show_seconds = !cfg.show_seconds,
        _ => {}
    }
}

fn apply_slider_value(cfg: &mut TaskbarConfig, id: &str, val: f64) {
    match id {
        "BarHeight" => {
            cfg.bar_height = val.round().clamp(36.0, 76.0);
            if cfg.item_height > cfg.bar_height - 6.0 {
                cfg.item_height = (cfg.bar_height - 6.0).max(26.0);
            }
            if cfg.icon_size > cfg.item_height - 6.0 {
                cfg.icon_size = (cfg.item_height - 6.0).max(16.0);
            }
        }
        "CornerRadius" => cfg.corner_radius = val.round().clamp(0.0, 28.0),
        "VerticalMargin" => cfg.vertical_margin = val.round().clamp(0.0, 24.0),
        "HomeIndicatorWidth" => cfg.home_indicator_width = val.round().clamp(72.0, 260.0),
        "AutoHideDelayMs" => cfg.auto_hide_delay_ms = val.round().clamp(150.0, 1500.0) as i32,
        "MediaPanelWidth" => cfg.media_panel_width = val.round().clamp(180.0, 340.0),
        "GlassSheenIntensity" => cfg.glass_sheen_intensity = (val * 100.0).round() / 100.0,
        "BackgroundOpacity" => cfg.background_opacity = (val * 100.0).round() / 100.0,
        "BorderThickness" => cfg.border_thickness = (val * 10.0).round() / 10.0,
        "AnimationDurationMs" => cfg.animation_duration_ms = val.round().clamp(100.0, 420.0),
        "ControlCenterWidth" => cfg.control_center_width = val.round().clamp(310.0, 460.0),
        "ControlCenterCornerRadius" => cfg.control_center_corner_radius = val.round().clamp(10.0, 30.0),
        "IconSize" => cfg.icon_size = val.round().clamp(16.0, (cfg.bar_height - 10.0).max(18.0)),
        "ItemHeight" => cfg.item_height = val.round().clamp(26.0, (cfg.bar_height - 4.0).max(28.0)),
        "ItemSpacing" => cfg.item_spacing = val.round().clamp(1.0, 14.0),
        _ => {}
    }
}
