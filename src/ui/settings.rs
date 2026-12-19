use crate::config::{widget_ids, BarPosition, BarWidthMode, IndicatorStyle, TaskbarConfig};
use crate::gfx::d2d::{GfxContext, HAlign, VAlign, Weight};
use crate::gfx::surface::DCompSurface;
use crate::gfx::theme::{
    draw_glyph, draw_text, draw_thin_scrollbar, fill_circle, fill_linear_gradient_rounded,
    fill_rounded_rect, stroke_rounded_rect, RectF, Rgba,
};
use crate::ui::{create_normal_dcomp_window, register_window_class, HitRegion};
use crate::win32;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE};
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
    System,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SettingsAction {
    CloseWindow,
    DragHeader,
    SelectTab(SettingsTab),
    Toggle(String),
    ToggleWidgetById(String),
    Slider { id: String, rect: RectF, min: f64, max: f64 },
    SetPosition(BarPosition),
    SetWidthMode(BarWidthMode),
    SetIndicator(IndicatorStyle),
    ApplyPreset(String),
    ResetDefaults,
}

/// Matte Black & Charcoal palette — 100% opaque, zero bleed-through, calm monochrome elegance.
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

    pub fn set_tab(&mut self, tab: SettingsTab) {
        self.active_tab = tab;
        self.scroll_y = 0.0;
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

        if let Some(hwnd) =
            create_normal_dcomp_window(SETTINGS_CLASS, "NovaBar Ayarları", x_px, y_px, w_px, h_px)
        {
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
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
        }
    }

    pub fn close(&mut self) {
        self.surface = None;
        if !self.hwnd.is_invalid() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }
        self.hit_regions.clear();
        self.hover_idx = None;
        self.dragging_slider = None;
        win32::trim_working_set();
    }

    pub fn on_mouse_move(
        &mut self,
        x_px: i32,
        y_px: i32,
        gfx: &GfxContext,
        cfg: &mut TaskbarConfig,
    ) -> bool {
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

    pub fn on_mouse_down(
        &mut self,
        x_px: i32,
        y_px: i32,
        gfx: &GfxContext,
        cfg: &mut TaskbarConfig,
    ) -> bool {
        let dx = x_px as f32 / self.dpi_scale;
        let dy = y_px as f32 / self.dpi_scale;
        let Some(act) = self
            .hit_regions
            .iter()
            .rev()
            .find(|r| r.rect.contains(dx, dy))
            .map(|r| r.action.clone())
        else {
            return false;
        };

        let mut changed = false;
        match act {
            SettingsAction::CloseWindow => {
                self.close();
                return false;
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
                return false;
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
            SettingsAction::ToggleWidgetById(id) => {
                if let Some(w) = cfg.widgets.iter_mut().find(|w| w.id == id) {
                    w.is_enabled = !w.is_enabled;
                    changed = true;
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
            SettingsAction::ResetDefaults => {
                let pins = cfg.pinned_apps.clone();
                let order = cfg.custom_item_order.clone();
                *cfg = TaskbarConfig::default();
                cfg.has_imported_windows_pins = true;
                cfg.pinned_apps = pins;
                cfg.custom_item_order = order;
                changed = true;
            }
        }

        if self.is_open() {
            self.render(gfx, cfg);
        }
        changed
    }

    pub fn on_mouse_up(&mut self) -> bool {
        let was_drag = self.dragging_slider.is_some();
        self.dragging_slider = None;
        was_drag
    }

    pub fn on_mouse_wheel(&mut self, delta: i32, gfx: &GfxContext, cfg: &TaskbarConfig) {
        if self.max_scroll_y > 0.5 {
            self.scroll_y =
                (self.scroll_y - (delta as f32 / 120.0) * 44.0).clamp(0.0, self.max_scroll_y);
            self.render(gfx, cfg);
        }
    }

    fn push_hit(&mut self, rect: RectF, action: SettingsAction) -> bool {
        let idx = self.hit_regions.len();
        self.hit_regions.push(HitRegion { rect, action });
        self.hover_idx == Some(idx)
    }

    pub fn render(&mut self, gfx: &GfxContext, cfg: &TaskbarConfig) {
        let Some(surf) = self.surface.take() else {
            return;
        };
        let dc = surf.dc.clone();
        let mp = MattePalette::new(&cfg.font_family_name);
        let w = surf.dip_width();
        let h = surf.dip_height();

        self.hit_regions.clear();
        surf.begin_draw();

        // Soft outer matte elevation shadow
        let pad = 8.0;
        let outer = RectF::new(pad, pad, w - pad * 2.0, h - pad * 2.0);
        for i in (1..=3).rev() {
            let ex = i as f32 * 2.5;
            fill_rounded_rect(
                &dc,
                RectF::new(outer.x - ex * 0.5, outer.y + ex * 0.4, outer.w + ex, outer.h + ex),
                16.0 + ex * 0.4,
                Rgba::new(0.0, 0.0, 0.0, 0.14 * (4 - i) as f32 / 3.0),
            );
        }

        // 100% Opaque Full-Matte Obsidian Black → Dark Charcoal Gradient
        fill_linear_gradient_rounded(
            &dc,
            outer,
            16.0,
            (outer.x, outer.y),
            (outer.x + outer.w * 0.65, outer.y + outer.h),
            &[
                (0.0, Rgba::from_u8(12, 13, 16, 255)),
                (0.52, Rgba::from_u8(19, 21, 26, 255)),
                (1.0, Rgba::from_u8(28, 31, 37, 255)),
            ],
        );

        // Left Sidebar — Deeper Matte Obsidian Gradient
        let side_w = 192.0;
        let side = RectF::new(outer.x, outer.y, side_w, outer.h);
        fill_linear_gradient_rounded(
            &dc,
            side,
            16.0,
            (side.x, side.y),
            (side.x, side.y + side.h),
            &[
                (0.0, Rgba::from_u8(9, 10, 13, 255)),
                (1.0, Rgba::from_u8(15, 17, 21, 255)),
            ],
        );
        // Square off sidebar's right-side corner radius cleanly
        fill_rounded_rect(
            &dc,
            RectF::new(side.x + side.w - 16.0, side.y + 1.0, 16.0, side.h - 2.0),
            0.0,
            Rgba::from_u8(12, 13, 17, 255),
        );
        // Subtle vertical matte separator line
        fill_rounded_rect(
            &dc,
            RectF::new(side.x + side.w - 1.0, side.y + 1.0, 1.0, side.h - 2.0),
            0.0,
            Rgba::from_u8(255, 255, 255, 18),
        );

        // Crisp outer hairline frame
        stroke_rounded_rect(
            &dc,
            outer.inset(0.5),
            15.5,
            Rgba::from_u8(255, 255, 255, 28),
            1.0,
        );

        // Draggable top bar across window (minus close button)
        self.push_hit(
            RectF::new(outer.x, outer.y, outer.w - 50.0, 52.0),
            SettingsAction::DragHeader,
        );

        // Minimal Brand Header in Sidebar
        draw_text(
            &dc,
            gfx,
            "NovaBar",
            RectF::new(side.x + 20.0, side.y + 18.0, 96.0, 26.0),
            mp.text,
            &mp.font,
            17.5,
            Weight::Bold,
            HAlign::Left,
            VAlign::Center,
            false,
        );
        let ver_r = RectF::new(side.x + 114.0, side.y + 22.0, 42.0, 18.0);
        fill_rounded_rect(&dc, ver_r, 9.0, Rgba::from_u8(255, 255, 255, 16));
        draw_text(
            &dc,
            gfx,
            "v2.2",
            ver_r,
            mp.subtext,
            &mp.font,
            10.0,
            Weight::SemiBold,
            HAlign::Center,
            VAlign::Center,
            false,
        );

        // Minimal Close Button
        let close_r = RectF::new(outer.x + outer.w - 42.0, outer.y + 14.0, 28.0, 28.0);
        let close_h = self.push_hit(close_r, SettingsAction::CloseWindow);
        if close_h {
            fill_rounded_rect(&dc, close_r, 8.0, Rgba::from_u8(255, 255, 255, 24));
        }
        draw_glyph(
            &dc,
            gfx,
            "\u{E8BB}",
            close_r,
            if close_h { mp.text } else { mp.subtext },
            10.5,
        );

        // 4 Streamlined Navigation Categories
        let tabs = [
            (SettingsTab::General, "\u{E713}", "Genel"),
            (SettingsTab::Appearance, "\u{E790}", "Görünüm"),
            (SettingsTab::ControlCenter, "\u{E9E9}", "Kontrol Merkezi"),
            (SettingsTab::System, "\u{E765}", "Sistem"),
        ];
        for (i, (tab, glyph, label)) in tabs.into_iter().enumerate() {
            let tr = RectF::new(side.x + 12.0, side.y + 68.0 + i as f32 * 44.0, side_w - 24.0, 38.0);
            let active = self.active_tab == tab;
            let hov = self.push_hit(tr, SettingsAction::SelectTab(tab));

            if active {
                fill_linear_gradient_rounded(
                    &dc,
                    tr,
                    10.0,
                    (tr.x, tr.y),
                    (tr.x + tr.w, tr.y),
                    &[
                        (0.0, Rgba::from_u8(38, 42, 50, 255)),
                        (1.0, Rgba::from_u8(30, 33, 40, 255)),
                    ],
                );
                stroke_rounded_rect(&dc, tr.inset(0.5), 9.5, Rgba::from_u8(255, 255, 255, 28), 1.0);
                // Crisp minimal platinum indicator bar on left edge
                fill_rounded_rect(
                    &dc,
                    RectF::new(tr.x + 3.0, tr.y + 10.0, 3.0, tr.h - 20.0),
                    1.5,
                    mp.platinum,
                );
            } else if hov {
                fill_rounded_rect(&dc, tr, 10.0, Rgba::from_u8(255, 255, 255, 11));
            }

            draw_glyph(
                &dc,
                gfx,
                glyph,
                RectF::new(tr.x + 12.0, tr.y, 20.0, tr.h),
                if active { mp.text } else { mp.subtext },
                13.5,
            );
            draw_text(
                &dc,
                gfx,
                label,
                RectF::new(tr.x + 39.0, tr.y, tr.w - 46.0, tr.h),
                if active { mp.text } else { mp.subtext },
                &mp.font,
                12.8,
                if active { Weight::SemiBold } else { Weight::Normal },
                HAlign::Left,
                VAlign::Center,
                false,
            );
        }

        // Subtle Footer Badge in Sidebar
        draw_text(
            &dc,
            gfx,
            "Native Rust • Direct2D",
            RectF::new(side.x + 20.0, side.y + side.h - 32.0, side_w - 32.0, 18.0),
            Rgba::from_u8(94, 102, 116, 255),
            &mp.font,
            10.2,
            Weight::Normal,
            HAlign::Left,
            VAlign::Center,
            false,
        );

        // Right Content Area
        let cx = side.x + side_w + 26.0;
        let cw_full = outer.x + outer.w - cx - 24.0;
        let (title, subtitle) = match self.active_tab {
            SettingsTab::General => ("Genel", "Dock konumu, otomatik gizleme ve temel davranışlar"),
            SettingsTab::Appearance => ("Görünüm", "Dock cam teması, saydamlık ve saat biçimi"),
            SettingsTab::ControlCenter => ("Kontrol Merkezi", "iOS panel modülleri ve dock simgeleri"),
            SettingsTab::System => ("Sistem", "Kısayollar ve varsayılan ayarlar"),
        };
        draw_text(
            &dc,
            gfx,
            title,
            RectF::new(cx, outer.y + 18.0, cw_full - 36.0, 26.0),
            mp.text,
            &mp.font,
            18.5,
            Weight::Bold,
            HAlign::Left,
            VAlign::Center,
            false,
        );
        draw_text(
            &dc,
            gfx,
            subtitle,
            RectF::new(cx, outer.y + 44.0, cw_full - 24.0, 18.0),
            mp.subtext,
            &mp.font,
            11.2,
            Weight::Normal,
            HAlign::Left,
            VAlign::Center,
            false,
        );

        let view = RectF::new(cx, outer.y + 74.0, cw_full, outer.h - 90.0);
        unsafe {
            dc.PushAxisAlignedClip(&view.to_d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }

        let cw = view.w - 10.0;
        let mut y = view.y - self.scroll_y;
        let start_y = y;

        match self.active_tab {
            SettingsTab::General => self.render_general(&dc, gfx, &mp, cfg, view.x, &mut y, cw),
            SettingsTab::Appearance => self.render_appearance(&dc, gfx, &mp, cfg, view.x, &mut y, cw),
            SettingsTab::ControlCenter => {
                self.render_control_center_tab(&dc, gfx, &mp, cfg, view.x, &mut y, cw)
            }
            SettingsTab::System => self.render_system(&dc, gfx, &mp, cfg, view.x, &mut y, cw),
        }

        let total_h = y - start_y + 14.0;
        self.max_scroll_y = (total_h - view.h).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll_y);

        unsafe {
            dc.PopAxisAlignedClip();
        }

        if self.max_scroll_y > 0.5 {
            draw_thin_scrollbar(
                &dc,
                RectF::new(view.x + view.w - 6.0, view.y + 2.0, 5.0, view.h - 4.0),
                total_h,
                view.h,
                self.scroll_y,
                0.85,
            );
        }

        surf.end_draw(gfx);
        self.surface = Some(surf);
    }

    // ─── TAB 1: GENEL ──────────────────────────────────────────────────────────
    fn render_general(
        &mut self,
        dc: &ID2D1DeviceContext,
        gfx: &GfxContext,
        mp: &MattePalette,
        cfg: &TaskbarConfig,
        x: f32,
        y: &mut f32,
        w: f32,
    ) {
        self.draw_section_label(dc, gfx, mp, x, y, w, "BAŞLANGIÇ VE EKRAN");
        let g1 = RectF::new(x, *y, w, 50.0 * 3.0);
        draw_matte_group_card(dc, g1, mp);
        self.draw_group_toggle(dc, gfx, mp, x, y, w, "Windows Başlangıcında Çalıştır", "Oturum açıldığında gecikmesiz başlar", "RunAtStartup", cfg.run_at_startup, true);
        self.draw_group_toggle(dc, gfx, mp, x, y, w, "Tüm Monitörlerde Göster", "Çoklu monitörde her ekranda bağımsız dock", "ShowOnAllMonitors", cfg.show_on_all_monitors, true);
        self.draw_group_toggle(dc, gfx, mp, x, y, w, "Tam Ekranda Gizle", "Tam ekran oyun ve videolarda otomatik gizlenir", "HideOnFullscreen", cfg.hide_on_fullscreen, false);
        *y += 18.0;

        self.draw_section_label(dc, gfx, mp, x, y, w, "KONUM VE BOYUT");
        let g2 = RectF::new(x, *y, w, 52.0 + 52.0 + 62.0);
        draw_matte_group_card(dc, g2, mp);
        self.draw_group_segmented(
            dc, gfx, mp, x, y, w, "Dock Konumu",
            &[
                ("Alt", cfg.position == BarPosition::Bottom, SettingsAction::SetPosition(BarPosition::Bottom)),
                ("Üst", cfg.position == BarPosition::Top, SettingsAction::SetPosition(BarPosition::Top)),
            ],
            true,
        );
        self.draw_group_segmented(
            dc, gfx, mp, x, y, w, "Genişlik Modu",
            &[
                ("Otomatik", cfg.width_mode != BarWidthMode::FullWidth, SettingsAction::SetWidthMode(BarWidthMode::AutoFit)),
                ("Tam Genişlik", cfg.width_mode == BarWidthMode::FullWidth, SettingsAction::SetWidthMode(BarWidthMode::FullWidth)),
            ],
            true,
        );
        self.draw_group_slider(dc, gfx, mp, x, y, w, "Dock Boyutu", &format!("{:.0} px", cfg.bar_height), "BarHeight", cfg.bar_height, 38.0, 64.0, false);
        *y += 18.0;

        self.draw_section_label(dc, gfx, mp, x, y, w, "OTOMATİK GİZLEME VE EKSTRALAR");
        let auto_rows_h = if cfg.auto_hide { 50.0 + 62.0 + 50.0 + 50.0 } else { 50.0 + 50.0 + 50.0 };
        let g3 = RectF::new(x, *y, w, auto_rows_h);
        draw_matte_group_card(dc, g3, mp);
        self.draw_group_toggle(dc, gfx, mp, x, y, w, "Otomatik Gizle (Alt Çizgi)", "Fare yalnızca ortadaki alt çizgiye gelince açılır", "AutoHide", cfg.auto_hide, true);
        if cfg.auto_hide {
            self.draw_group_slider(dc, gfx, mp, x, y, w, "Alt Çizgi Genişliği", &format!("{:.0} px", cfg.home_indicator_width), "HomeIndicatorWidth", cfg.home_indicator_width, 80.0, 240.0, true);
        }
        self.draw_group_toggle(dc, gfx, mp, x, y, w, "Süpürge Pencere Animasyonu", "Küçültme ve büyütmede yumuşak süpürge efekti", "EnableWindowGenieAnimation", cfg.enable_window_genie_animation, true);
        self.draw_group_toggle(dc, gfx, mp, x, y, w, "Sağ Medya Paneli", "Çalan müziği dock sağında ayrı cam panelde gösterir", "ShowFloatingMediaPanel", cfg.show_floating_media_panel, false);
    }

    // ─── TAB 2: GÖRÜNÜM ────────────────────────────────────────────────────────
    fn render_appearance(
        &mut self,
        dc: &ID2D1DeviceContext,
        gfx: &GfxContext,
        mp: &MattePalette,
        cfg: &TaskbarConfig,
        x: f32,
        y: &mut f32,
        w: f32,
    ) {
        self.draw_section_label(dc, gfx, mp, x, y, w, "DOCK TEMASI");
        let presets: [(&str, &str, Rgba, Rgba); 6] = [
            ("Liquid Glass", "Yumuşak koyu cam", Rgba::from_u8(24, 34, 52, 255), Rgba::from_u8(88, 166, 255, 255)),
            ("Obsidian Glass", "Koyu antrasit cam", Rgba::from_u8(22, 25, 33, 255), Rgba::from_u8(120, 160, 240, 255)),
            ("Pitch Black OLED", "Tam siyah mat", Rgba::from_u8(8, 9, 12, 255), Rgba::from_u8(0, 229, 163, 255)),
            ("Liquid Glass Light", "Açık buzlu cam", Rgba::from_u8(228, 236, 248, 255), Rgba::from_u8(37, 99, 235, 255)),
            ("Neon Cyber", "Mor gece camı", Rgba::from_u8(22, 16, 44, 255), Rgba::from_u8(217, 70, 239, 255)),
            ("Minimal Transparent", "İnce saydam cam", Rgba::from_u8(30, 34, 44, 255), Rgba::from_u8(148, 163, 184, 255)),
        ];

        let col_w = (w - 10.0) * 0.5;
        for (i, (name, desc, c1, c2)) in presets.iter().enumerate() {
            let r = i / 2;
            let c = i % 2;
            let pr = RectF::new(x + c as f32 * (col_w + 10.0), *y + r as f32 * 56.0, col_w, 48.0);
            let active = cfg.active_theme_preset.eq_ignore_ascii_case(name);
            let hov = self.push_hit(pr, SettingsAction::ApplyPreset((*name).to_string()));

            fill_linear_gradient_rounded(
                dc,
                pr,
                11.0,
                (pr.x, pr.y),
                (pr.x, pr.y + pr.h),
                &[
                    (0.0, if active { Rgba::from_u8(38, 42, 50, 255) } else if hov { Rgba::from_u8(31, 34, 41, 255) } else { mp.card_top }),
                    (1.0, if active { Rgba::from_u8(32, 36, 44, 255) } else { mp.card_bot }),
                ],
            );
            stroke_rounded_rect(
                dc,
                pr.inset(0.5),
                10.5,
                if active { mp.platinum.with_alpha(0.75) } else { mp.card_border },
                if active { 1.25 } else { 1.0 },
            );

            // Mini swatch preview pill
            let sw = RectF::new(pr.x + 12.0, pr.y + 12.0, 24.0, 24.0);
            fill_rounded_rect(dc, sw, 8.0, *c1);
            fill_circle(dc, sw.x + 17.0, sw.y + 17.0, 5.0, *c2);
            stroke_rounded_rect(dc, sw, 8.0, Rgba::from_u8(255, 255, 255, 48), 0.9);

            draw_text(dc, gfx, name, RectF::new(pr.x + 44.0, pr.y + 7.0, pr.w - 54.0, 18.0), mp.text, &mp.font, 12.0, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
            draw_text(dc, gfx, desc, RectF::new(pr.x + 44.0, pr.y + 25.0, pr.w - 54.0, 15.0), mp.subtext, &mp.font, 10.2, Weight::Normal, HAlign::Left, VAlign::Center, false);
        }
        *y += 3.0 * 56.0 + 12.0;

        self.draw_section_label(dc, gfx, mp, x, y, w, "CAM VE ŞEFFAFLIK");
        let g1 = RectF::new(x, *y, w, 50.0 + 62.0 + 62.0);
        draw_matte_group_card(dc, g1, mp);
        self.draw_group_toggle(dc, gfx, mp, x, y, w, "Liquid Glass Cam Parlaklığı", "Dock ve açılır panellerde yumuşak cam yansıması", "EnableLiquidGlass", cfg.enable_liquid_glass, true);
        self.draw_group_slider(dc, gfx, mp, x, y, w, "Arka Plan Opaklığı", &format!("{:.0}%", cfg.background_opacity * 100.0), "BackgroundOpacity", cfg.background_opacity, 0.30, 0.96, true);
        self.draw_group_slider(dc, gfx, mp, x, y, w, "Köşe Yuvarlaklığı", &format!("{:.0} px", cfg.corner_radius), "CornerRadius", cfg.corner_radius, 0.0, 24.0, false);
        *y += 18.0;

        self.draw_section_label(dc, gfx, mp, x, y, w, "SİMGE VE SAAT");
        let g2 = RectF::new(x, *y, w, 52.0 + 50.0 + 50.0 + 50.0);
        draw_matte_group_card(dc, g2, mp);
        self.draw_group_segmented(
            dc, gfx, mp, x, y, w, "Aktif Uygulama Göstergesi",
            &[
                ("Hap", cfg.active_indicator == IndicatorStyle::Pill, SettingsAction::SetIndicator(IndicatorStyle::Pill)),
                ("Çizgi", cfg.active_indicator == IndicatorStyle::Underline, SettingsAction::SetIndicator(IndicatorStyle::Underline)),
                ("Nokta", cfg.active_indicator == IndicatorStyle::Dot, SettingsAction::SetIndicator(IndicatorStyle::Dot)),
            ],
            true,
        );
        self.draw_group_toggle(dc, gfx, mp, x, y, w, "Hover Büyüme Efekti", "Fare simge üzerine gelince akıcı olarak büyür", "HoverScaleAnimation", cfg.hover_scale_animation, true);
        self.draw_group_toggle(dc, gfx, mp, x, y, w, "Saatte Tarihi Göster", "Saat altında tarih satırı görünür", "ShowDate", cfg.show_date, true);
        self.draw_group_toggle(dc, gfx, mp, x, y, w, "Saniyeyi Göster", "Saat üzerinde canlı saniye gösterimi", "ShowSeconds", cfg.show_seconds, false);
    }

    // ─── TAB 3: KONTROL MERKEZİ ────────────────────────────────────────────────
    fn render_control_center_tab(
        &mut self,
        dc: &ID2D1DeviceContext,
        gfx: &GfxContext,
        mp: &MattePalette,
        cfg: &TaskbarConfig,
        x: f32,
        y: &mut f32,
        w: f32,
    ) {
        self.draw_section_label(dc, gfx, mp, x, y, w, "iOS KONTROL MERKEZİ MODÜLLERİ");
        let g1 = RectF::new(x, *y, w, 50.0 * 6.0);
        draw_matte_group_card(dc, g1, mp);
        self.draw_group_toggle(dc, gfx, mp, x, y, w, "Wi-Fi ve Bluetooth Kartları", "Hızlı kablosuz bağlantı kontrolleri", "CcShowConnectivity", cfg.cc_show_connectivity, true);
        self.draw_group_toggle(dc, gfx, mp, x, y, w, "Hızlı Eylemler", "Koyu Tema, Uyanık Tut, Ekran Al, Kilitle", "CcShowQuickActions", cfg.cc_show_quick_actions, true);
        self.draw_group_toggle(dc, gfx, mp, x, y, w, "Monitör Parlaklığı", "Donanım DDC/CI parlaklık kaydırıcısı", "CcShowBrightness", cfg.cc_show_brightness, true);
        self.draw_group_toggle(dc, gfx, mp, x, y, w, "Ses Düzeyi", "Ana ses çubuğu ve sessize alma", "CcShowVolume", cfg.cc_show_volume, true);
        self.draw_group_toggle(dc, gfx, mp, x, y, w, "Çalınan Medya Kartı", "Albüm kapağı ve müzik kontrolleri", "CcShowMedia", cfg.cc_show_media, true);
        self.draw_group_toggle(dc, gfx, mp, x, y, w, "Canlı CPU ve RAM", "Anlık sistem kaynak göstergesi", "CcShowSystemStats", cfg.cc_show_system_stats, false);
        *y += 18.0;

        self.draw_section_label(dc, gfx, mp, x, y, w, "DOCK SAĞ ARAÇ SİMGELERİ");
        let widget_list = [
            (widget_ids::SYSTEM_TRAY, "Arka Plan Uygulamaları (^)", "Gizli sistem tepsisi simgeleri"),
            (widget_ids::SYSTEM_VOLUME, "Ses Simgesi", "Hızlı ses ve çıkış/giriş cihaz seçimi"),
            (widget_ids::NETWORK_STATUS, "Ağ Simgesi", "Ethernet ve Wi-Fi durum paneli"),
            (widget_ids::CONTROL_CENTER, "Kontrol Merkezi Simgesi", "iOS tarzı kontrol paneli"),
            (widget_ids::CLOCK, "Saat ve Takvim", "Saat, Türkçe takvim ve Pomodoro"),
            (widget_ids::SHOW_DESKTOP, "Masaüstünü Göster", "Sağ kenardaki ince masaüstü çubuğu"),
        ];
        let g2 = RectF::new(x, *y, w, 50.0 * widget_list.len() as f32);
        draw_matte_group_card(dc, g2, mp);
        for (i, (wid, title, sub)) in widget_list.iter().enumerate() {
            let enabled = cfg.widgets.iter().find(|wc| wc.id == *wid).map(|wc| wc.is_enabled).unwrap_or(true);
            let has_div = i + 1 < widget_list.len();
            self.draw_group_action_toggle(
                dc, gfx, mp, x, y, w, title, sub,
                SettingsAction::ToggleWidgetById((*wid).to_string()),
                enabled,
                has_div,
            );
        }
    }

    // ─── TAB 4: SİSTEM ─────────────────────────────────────────────────────────
    fn render_system(
        &mut self,
        dc: &ID2D1DeviceContext,
        gfx: &GfxContext,
        mp: &MattePalette,
        cfg: &TaskbarConfig,
        x: f32,
        y: &mut f32,
        w: f32,
    ) {
        self.draw_section_label(dc, gfx, mp, x, y, w, "KISAYOLLAR");
        let g1 = RectF::new(x, *y, w, 46.0 * cfg.hotkeys.len().max(1) as f32);
        draw_matte_group_card(dc, g1, mp);
        for (i, hk) in cfg.hotkeys.iter().enumerate() {
            let row = RectF::new(x, *y, w, 46.0);
            let label = match hk.action.as_str() {
                "ToggleBar" => "NovaBar Göster / Gizle",
                "OpenSettings" => "NovaBar Ayarlarını Aç",
                "RestoreWindowsTaskbar" => "NovaBar'dan Çık (Windows Çubuğuna Dön)",
                other => other,
            };
            draw_text(dc, gfx, label, RectF::new(row.x + 16.0, row.y, row.w - 154.0, row.h), mp.text, &mp.font, 12.2, Weight::Normal, HAlign::Left, VAlign::Center, false);
            let kchip = RectF::new(row.x + row.w - 134.0, row.y + 11.0, 118.0, 24.0);
            fill_rounded_rect(dc, kchip, 7.0, mp.control_bg);
            stroke_rounded_rect(dc, kchip.inset(0.5), 6.5, mp.card_border, 1.0);
            draw_text(dc, gfx, &hk.format_display(), kchip, mp.platinum, &mp.font, 10.8, Weight::SemiBold, HAlign::Center, VAlign::Center, false);
            if i + 1 < cfg.hotkeys.len() {
                fill_rounded_rect(dc, RectF::new(row.x + 16.0, row.y + row.h - 1.0, row.w - 32.0, 1.0), 0.0, mp.divider);
            }
            *y += 46.0;
        }
        *y += 18.0;

        self.draw_section_label(dc, gfx, mp, x, y, w, "OTOMATİK KORUMA VE SENKRONİZASYON");
        let info = RectF::new(x, *y, w, 92.0);
        draw_matte_group_card(dc, info, mp);
        draw_text(dc, gfx, "Otomatik Sabitleme & Görev Çubuğu Koruması", RectF::new(info.x + 16.0, info.y + 12.0, info.w - 32.0, 19.0), mp.text, &mp.font, 12.4, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
        draw_text(
            dc,
            gfx,
            "• Windows'a sabitlenen uygulamalar otomatik olarak dock'a eklenir.\n• Dock simgelerini sürükleyip bırakarak serbestçe sıralayabilirsin.\n• NovaBar kapandığında Windows görev çubuğu otomatik geri gelir.",
            RectF::new(info.x + 16.0, info.y + 34.0, info.w - 32.0, 50.0),
            mp.subtext,
            &mp.font,
            10.8,
            Weight::Normal,
            HAlign::Left,
            VAlign::Top,
            true,
        );
        *y += 110.0;

        // Clean Matte Reset Button
        let reset_r = RectF::new(x, *y, w, 40.0);
        let rh = self.push_hit(reset_r, SettingsAction::ResetDefaults);
        fill_rounded_rect(
            dc,
            reset_r,
            11.0,
            if rh { Rgba::from_u8(239, 68, 68, 42) } else { mp.card_top },
        );
        stroke_rounded_rect(
            dc,
            reset_r.inset(0.5),
            10.5,
            if rh { mp.danger.with_alpha(0.65) } else { mp.card_border },
            1.0,
        );
        draw_text(dc, gfx, "Varsayılan Ayarlara Sıfırla", reset_r, mp.danger, &mp.font, 12.0, Weight::SemiBold, HAlign::Center, VAlign::Center, false);
        *y += 48.0;
    }

    // ─── REUSABLE MATTE UI PRIMITIVES ──────────────────────────────────────────
    fn draw_section_label(
        &self,
        dc: &ID2D1DeviceContext,
        gfx: &GfxContext,
        mp: &MattePalette,
        x: f32,
        y: &mut f32,
        w: f32,
        label: &str,
    ) {
        draw_text(
            dc,
            gfx,
            label,
            RectF::new(x + 4.0, *y, w - 8.0, 18.0),
            mp.section_hdr,
            &mp.font,
            10.2,
            Weight::SemiBold,
            HAlign::Left,
            VAlign::Center,
            false,
        );
        *y += 23.0;
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_group_toggle(
        &mut self,
        dc: &ID2D1DeviceContext,
        gfx: &GfxContext,
        mp: &MattePalette,
        x: f32,
        y: &mut f32,
        w: f32,
        title: &str,
        sub: &str,
        id: &str,
        value: bool,
        divider: bool,
    ) {
        self.draw_group_action_toggle(
            dc,
            gfx,
            mp,
            x,
            y,
            w,
            title,
            sub,
            SettingsAction::Toggle(id.to_string()),
            value,
            divider,
        );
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
        value: bool,
        divider: bool,
    ) {
        let row = RectF::new(x, *y, w, 50.0);
        let hov = self.push_hit(row, action);
        if hov {
            fill_rounded_rect(dc, row.inset(2.0), 9.0, mp.row_hover);
        }
        draw_text(dc, gfx, title, RectF::new(row.x + 16.0, row.y + 7.0, row.w - 82.0, 18.0), mp.text, &mp.font, 12.2, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
        draw_text(dc, gfx, sub, RectF::new(row.x + 16.0, row.y + 26.0, row.w - 82.0, 16.0), mp.subtext, &mp.font, 10.4, Weight::Normal, HAlign::Left, VAlign::Center, false);
        draw_matte_pill_toggle(dc, row.x + row.w - 56.0, row.y + 14.0, value, mp, hov);
        if divider {
            fill_rounded_rect(dc, RectF::new(row.x + 16.0, row.y + row.h - 1.0, row.w - 32.0, 1.0), 0.0, mp.divider);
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
    ) {
        let row = RectF::new(x, *y, w, 62.0);
        draw_text(dc, gfx, title, RectF::new(row.x + 16.0, row.y + 8.0, row.w - 104.0, 18.0), mp.text, &mp.font, 12.2, Weight::SemiBold, HAlign::Left, VAlign::Center, false);
        draw_text(dc, gfx, val_txt, RectF::new(row.x + row.w - 88.0, row.y + 8.0, 72.0, 18.0), mp.subtext, &mp.font, 11.2, Weight::SemiBold, HAlign::Right, VAlign::Center, false);

        let sr = RectF::new(row.x + 16.0, row.y + 32.0, row.w - 32.0, 22.0);
        let sh = self.push_hit(sr, SettingsAction::Slider { id: id.to_string(), rect: sr, min, max });
        let frac = ((val - min) / (max - min).max(0.001)).clamp(0.0, 1.0) as f32;
        draw_matte_slider(dc, sr, frac, mp, sh);
        if divider {
            fill_rounded_rect(dc, RectF::new(row.x + 16.0, row.y + row.h - 1.0, row.w - 32.0, 1.0), 0.0, mp.divider);
        }
        *y += 62.0;
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_group_segmented(
        &mut self,
        dc: &ID2D1DeviceContext,
        gfx: &GfxContext,
        mp: &MattePalette,
        x: f32,
        y: &mut f32,
        w: f32,
        title: &str,
        options: &[(&str, bool, SettingsAction)],
        divider: bool,
    ) {
        let row = RectF::new(x, *y, w, 52.0);
        draw_text(dc, gfx, title, RectF::new(row.x + 16.0, row.y, row.w - 252.0, row.h), mp.text, &mp.font, 12.2, Weight::SemiBold, HAlign::Left, VAlign::Center, false);

        let seg_w = if options.len() >= 3 { 228.0 } else { 196.0 };
        let track = RectF::new(row.x + row.w - seg_w - 16.0, row.y + 10.0, seg_w, 32.0);
        fill_rounded_rect(dc, track, 9.0, mp.control_bg);
        stroke_rounded_rect(dc, track.inset(0.5), 8.5, mp.card_border, 1.0);

        let n = options.len().max(1) as f32;
        let btn_w = (track.w - 6.0) / n;
        for (i, (label, active, act)) in options.iter().enumerate() {
            let br = RectF::new(track.x + 3.0 + i as f32 * btn_w, track.y + 3.0, btn_w, track.h - 6.0);
            let bh = self.push_hit(br, act.clone());
            if *active {
                fill_rounded_rect(dc, br, 7.0, mp.control_active);
                stroke_rounded_rect(dc, br.inset(0.5), 6.5, mp.control_active_border, 0.9);
            } else if bh {
                fill_rounded_rect(dc, br, 7.0, Rgba::from_u8(255, 255, 255, 10));
            }
            draw_text(
                dc,
                gfx,
                label,
                br,
                if *active { mp.text } else { mp.subtext },
                &mp.font,
                11.2,
                if *active { Weight::SemiBold } else { Weight::Normal },
                HAlign::Center,
                VAlign::Center,
                false,
            );
        }

        if divider {
            fill_rounded_rect(dc, RectF::new(row.x + 16.0, row.y + row.h - 1.0, row.w - 32.0, 1.0), 0.0, mp.divider);
        }
        *y += 52.0;
    }
}

fn draw_matte_group_card(dc: &ID2D1DeviceContext, rect: RectF, mp: &MattePalette) {
    fill_linear_gradient_rounded(
        dc,
        rect,
        12.0,
        (rect.x, rect.y),
        (rect.x, rect.y + rect.h),
        &[(0.0, mp.card_top), (1.0, mp.card_bot)],
    );
    stroke_rounded_rect(dc, rect.inset(0.5), 11.5, mp.card_border, 1.0);
}

fn draw_matte_pill_toggle(
    dc: &ID2D1DeviceContext,
    x: f32,
    y: f32,
    on: bool,
    mp: &MattePalette,
    hovered: bool,
) {
    let r = RectF::new(x, y, 40.0, 22.0);
    let track = if on {
        if hovered { Rgba::from_u8(242, 245, 250, 255) } else { mp.platinum }
    } else if hovered {
        Rgba::from_u8(48, 53, 64, 255)
    } else {
        Rgba::from_u8(38, 42, 51, 255)
    };
    fill_rounded_rect(dc, r, 11.0, track);
    if !on {
        stroke_rounded_rect(dc, r.inset(0.5), 10.5, Rgba::from_u8(255, 255, 255, 24), 1.0);
    }
    let kx = if on { r.x + r.w - 11.0 } else { r.x + 11.0 };
    fill_circle(dc, kx, r.y + 11.0, 7.6, if on { mp.knob_dark } else { mp.knob_muted });
}

fn draw_matte_slider(
    dc: &ID2D1DeviceContext,
    rect: RectF,
    frac: f32,
    mp: &MattePalette,
    hovered: bool,
) {
    let frac = frac.clamp(0.0, 1.0);
    let ty = rect.y + (rect.h - 5.0) * 0.5;
    fill_rounded_rect(dc, RectF::new(rect.x, ty, rect.w, 5.0), 2.5, Rgba::from_u8(42, 46, 56, 255));
    let fw = (rect.w * frac).max(if frac > 0.01 { 5.0 } else { 0.0 });
    if fw > 0.5 {
        fill_rounded_rect(dc, RectF::new(rect.x, ty, fw, 5.0), 2.5, mp.platinum);
    }
    let tx = rect.x + rect.w * frac;
    let cy = rect.y + rect.h * 0.5;
    let r = if hovered { 7.6 } else { 6.6 };
    fill_circle(dc, tx, cy, r + 1.5, Rgba::from_u8(0, 0, 0, 100));
    fill_circle(dc, tx, cy, r, Rgba::from_u8(245, 247, 250, 255));
}

fn apply_toggle(cfg: &mut TaskbarConfig, id: &str) {
    match id {
        "RunAtStartup" => cfg.run_at_startup = !cfg.run_at_startup,
        "ShowOnAllMonitors" => cfg.show_on_all_monitors = !cfg.show_on_all_monitors,
        "HideOnFullscreen" => cfg.hide_on_fullscreen = !cfg.hide_on_fullscreen,
        "AutoHide" => cfg.auto_hide = !cfg.auto_hide,
        "EnableWindowGenieAnimation" => cfg.enable_window_genie_animation = !cfg.enable_window_genie_animation,
        "ShowFloatingMediaPanel" => cfg.show_floating_media_panel = !cfg.show_floating_media_panel,
        "EnableLiquidGlass" => cfg.enable_liquid_glass = !cfg.enable_liquid_glass,
        "HoverScaleAnimation" => cfg.hover_scale_animation = !cfg.hover_scale_animation,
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
        // Unified Dock Size automatically scales item_height & icon_size cleanly in proportion!
        "BarHeight" => {
            let h = val.round().clamp(38.0, 64.0);
            cfg.bar_height = h;
            cfg.item_height = (h - 12.0).clamp(28.0, 52.0);
            cfg.icon_size = (h * 0.5).round().clamp(20.0, 34.0);
        }
        "HomeIndicatorWidth" => cfg.home_indicator_width = val.round().clamp(80.0, 240.0),
        "BackgroundOpacity" => cfg.background_opacity = (val * 100.0).round() / 100.0,
        "CornerRadius" => cfg.corner_radius = val.round().clamp(0.0, 24.0),
        _ => {}
    }
}
