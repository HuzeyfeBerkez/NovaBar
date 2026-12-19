use crate::config::TaskbarConfig;
use crate::gfx::d2d::{GfxContext, HAlign, VAlign, Weight};
use crate::gfx::surface::DCompSurface;
use crate::win32::icons::IconBitmap;
use std::sync::Arc;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_GRADIENT_STOP, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1RenderTarget, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_ROUNDED_RECT,
};

#[derive(Debug, Clone, Copy)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub fn from_u8(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: a as f32 / 255.0,
        }
    }

    pub fn with_alpha(self, a: f32) -> Self {
        Self { a: a.clamp(0.0, 1.0), ..self }
    }

    pub fn scale_alpha(self, factor: f32) -> Self {
        Self { a: (self.a * factor).clamp(0.0, 1.0), ..self }
    }

    pub fn to_d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F { r: self.r, g: self.g, b: self.b, a: self.a }
    }

    pub fn is_light(self) -> bool {
        (0.299 * self.r + 0.587 * self.g + 0.114 * self.b) > 0.58
    }

    pub fn parse_hex(hex: &str, fallback: Rgba) -> Rgba {
        let s = hex.trim().trim_start_matches('#');
        match s.len() {
            6 => {
                let r = u8::from_str_radix(&s[0..2], 16).ok();
                let g = u8::from_str_radix(&s[2..4], 16).ok();
                let b = u8::from_str_radix(&s[4..6], 16).ok();
                if let (Some(r), Some(g), Some(b)) = (r, g, b) {
                    return Self::from_u8(r, g, b, 255);
                }
            }
            8 => {
                let a = u8::from_str_radix(&s[0..2], 16).ok();
                let r = u8::from_str_radix(&s[2..4], 16).ok();
                let g = u8::from_str_radix(&s[4..6], 16).ok();
                let b = u8::from_str_radix(&s[6..8], 16).ok();
                if let (Some(a), Some(r), Some(g), Some(b)) = (a, r, g, b) {
                    return Self::from_u8(r, g, b, a);
                }
            }
            _ => {}
        }
        fallback
    }
}

#[derive(Debug, Clone)]
pub struct ThemePalette {
    pub bg: Rgba,
    pub bg_opacity: f32,
    pub border: Rgba,
    pub border_thickness: f32,
    pub accent: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub hover: Rgba,
    pub active_bg: Rgba,
    pub enable_liquid_glass: bool,
    pub is_obsidian_matte: bool,
    pub sheen_intensity: f32,
    pub is_light: bool,
    pub font_family: String,
    pub font_size: f32,
}

impl ThemePalette {
    pub fn from_config(cfg: &TaskbarConfig) -> Self {
        let bg = Rgba::parse_hex(&cfg.background_color_hex, Rgba::from_u8(19, 24, 36, 255));
        let is_light = bg.is_light();
        Self {
            bg,
            bg_opacity: (cfg.background_opacity as f32).clamp(0.15, 0.98),
            border: Rgba::parse_hex(&cfg.border_color_hex, Rgba::from_u8(255, 255, 255, 72)),
            border_thickness: (cfg.border_thickness as f32).clamp(0.0, 3.0),
            accent: Rgba::parse_hex(&cfg.accent_color_hex, Rgba::from_u8(88, 166, 255, 255)),
            text: Rgba::parse_hex(&cfg.text_color_hex, Rgba::from_u8(245, 248, 255, 255)),
            muted: Rgba::parse_hex(&cfg.muted_text_color_hex, Rgba::from_u8(167, 180, 204, 255)),
            hover: Rgba::parse_hex(&cfg.hover_color_hex, Rgba::from_u8(255, 255, 255, 36)),
            active_bg: Rgba::parse_hex(&cfg.active_item_background_hex, Rgba::from_u8(255, 255, 255, 46)),
            enable_liquid_glass: cfg.enable_liquid_glass,
            is_obsidian_matte: cfg.active_theme_preset.eq_ignore_ascii_case("Soft Dark")
                && !cfg.enable_liquid_glass,
            sheen_intensity: (cfg.glass_sheen_intensity as f32).clamp(0.0, 0.8),
            is_light,
            font_family: if cfg.font_family_name.trim().is_empty() {
                "Segoe UI Variable".to_string()
            } else {
                cfg.font_family_name.clone()
            },
            font_size: (cfg.font_size as f32).clamp(9.0, 20.0),
        }
    }

    /// High-contrast foreground color for icons/text rendered directly on top of a solid `accent` surface.
    pub fn on_accent(&self, op: f32) -> Rgba {
        if self.accent.is_light() {
            Rgba::from_u8(14, 16, 20, (255.0 * op.clamp(0.0, 1.0)) as u8)
        } else {
            Rgba::new(1.0, 1.0, 1.0, op.clamp(0.0, 1.0))
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }

    pub fn inset(&self, d: f32) -> Self {
        Self {
            x: self.x + d,
            y: self.y + d,
            w: (self.w - d * 2.0).max(0.0),
            h: (self.h - d * 2.0).max(0.0),
        }
    }

    pub fn to_d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.x,
            top: self.y,
            right: self.x + self.w,
            bottom: self.y + self.h,
        }
    }
}

pub fn ease_out_quart(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(4)
}

pub fn ease_in_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub fn fill_rounded_rect(dc: &ID2D1DeviceContext, rect: RectF, radius: f32, color: Rgba) {
    if color.a <= 0.002 || rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    unsafe {
        if let Ok(brush) = ID2D1RenderTarget::CreateSolidColorBrush(dc, &color.to_d2d(), None) {
            let rr = D2D1_ROUNDED_RECT {
                rect: rect.to_d2d(),
                radiusX: radius,
                radiusY: radius,
            };
            dc.FillRoundedRectangle(&rr, &brush);
        }
    }
}

pub fn stroke_rounded_rect(dc: &ID2D1DeviceContext, rect: RectF, radius: f32, color: Rgba, width: f32) {
    if color.a <= 0.002 || width <= 0.0 || rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    unsafe {
        if let Ok(brush) = ID2D1RenderTarget::CreateSolidColorBrush(dc, &color.to_d2d(), None) {
            let rr = D2D1_ROUNDED_RECT {
                rect: rect.to_d2d(),
                radiusX: radius,
                radiusY: radius,
            };
            dc.DrawRoundedRectangle(&rr, &brush, width, None);
        }
    }
}

pub fn fill_circle(dc: &ID2D1DeviceContext, cx: f32, cy: f32, r: f32, color: Rgba) {
    if color.a <= 0.002 || r <= 0.0 {
        return;
    }
    unsafe {
        if let Ok(brush) = ID2D1RenderTarget::CreateSolidColorBrush(dc, &color.to_d2d(), None) {
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: cx, y: cy },
                    radiusX: r,
                    radiusY: r,
                },
                &brush,
            );
        }
    }
}

pub fn fill_linear_gradient_rounded(
    dc: &ID2D1DeviceContext,
    rect: RectF,
    radius: f32,
    start: (f32, f32),
    end: (f32, f32),
    stops: &[(f32, Rgba)],
) {
    if rect.w <= 0.0 || rect.h <= 0.0 || stops.is_empty() {
        return;
    }
    unsafe {
        let d2d_stops: Vec<D2D1_GRADIENT_STOP> = stops
            .iter()
            .map(|&(pos, col)| D2D1_GRADIENT_STOP { position: pos, color: col.to_d2d() })
            .collect();
        let Ok(coll) = ID2D1RenderTarget::CreateGradientStopCollection(
            dc,
            &d2d_stops,
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        ) else {
            return;
        };
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: D2D_POINT_2F { x: start.0, y: start.1 },
            endPoint: D2D_POINT_2F { x: end.0, y: end.1 },
        };
        if let Ok(brush) = dc.CreateLinearGradientBrush(&props, None, &coll) {
            let rr = D2D1_ROUNDED_RECT {
                rect: rect.to_d2d(),
                radiusX: radius,
                radiusY: radius,
            };
            dc.FillRoundedRectangle(&rr, &brush);
        }
    }
}

/// Renders NovaBar's signature subtle, non-dense Liquid Glass panel (used by Dock, Media Panel, and all Flyouts).
pub fn draw_liquid_glass_panel(
    dc: &ID2D1DeviceContext,
    rect: RectF,
    radius: f32,
    pal: &ThemePalette,
    opacity_mult: f32,
) {
    let om = opacity_mult.clamp(0.0, 1.0);
    if om <= 0.01 {
        return;
    }

    // Soft outer shadow
    for i in (1..=3).rev() {
        let expand = i as f32 * 2.2;
        let shadow_r = RectF::new(
            rect.x - expand * 0.5,
            rect.y + expand * 0.5,
            rect.w + expand,
            rect.h + expand,
        );
        fill_rounded_rect(
            dc,
            shadow_r,
            radius + expand * 0.4,
            Rgba::new(0.0, 0.0, 0.0, 0.13 * (4 - i) as f32 / 3.0 * om),
        );
    }

    if pal.is_obsidian_matte {
        // Exact Settings window full-matte Obsidian Black -> Graphite -> Charcoal Gray diagonal gradient!
        let a = (255.0 * pal.bg_opacity * om).clamp(0.0, 255.0) as u8;
        fill_linear_gradient_rounded(
            dc,
            rect,
            radius,
            (rect.x, rect.y),
            (rect.x + rect.w * 0.65, rect.y + rect.h),
            &[
                (0.0, Rgba::from_u8(12, 13, 16, a)),
                (0.52, Rgba::from_u8(19, 21, 26, a)),
                (1.0, Rgba::from_u8(28, 31, 37, a)),
            ],
        );
        stroke_rounded_rect(
            dc,
            rect.inset(0.5),
            (radius - 0.5).max(0.0),
            Rgba::from_u8(255, 255, 255, (28.0 * om) as u8),
            1.0,
        );
        return;
    }

    // Translucent glass base gradient
    let base_a = pal.bg_opacity * om;
    let top_col = Rgba::new(
        (pal.bg.r + if pal.is_light { 0.04 } else { 0.05 }).min(1.0),
        (pal.bg.g + if pal.is_light { 0.04 } else { 0.06 }).min(1.0),
        (pal.bg.b + if pal.is_light { 0.05 } else { 0.08 }).min(1.0),
        (base_a * 0.96).min(0.98),
    );
    let bot_col = pal.bg.with_alpha((base_a * 1.05).min(0.98));

    fill_linear_gradient_rounded(
        dc,
        rect,
        radius,
        (rect.x, rect.y),
        (rect.x, rect.y + rect.h),
        &[(0.0, top_col), (1.0, bot_col)],
    );

    // Subtle Liquid Glass top specular sheen
    if pal.enable_liquid_glass && pal.sheen_intensity > 0.01 {
        let s = pal.sheen_intensity * om;
        let sheen_top = if pal.is_light {
            Rgba::new(1.0, 1.0, 1.0, 0.36 * s)
        } else {
            Rgba::new(0.92, 0.96, 1.0, 0.22 * s)
        };
        let sheen_mid = if pal.is_light {
            Rgba::new(1.0, 1.0, 1.0, 0.08 * s)
        } else {
            Rgba::new(0.85, 0.92, 1.0, 0.04 * s)
        };
        fill_linear_gradient_rounded(
            dc,
            rect.inset(0.5),
            (radius - 0.5).max(0.0),
            (rect.x, rect.y),
            (rect.x, rect.y + rect.h * 0.55),
            &[(0.0, sheen_top), (0.65, sheen_mid), (1.0, Rgba::new(1.0, 1.0, 1.0, 0.0))],
        );
    }

    // Specular rim border
    if pal.border_thickness > 0.05 {
        stroke_rounded_rect(
            dc,
            rect.inset(0.5),
            (radius - 0.5).max(0.0),
            pal.border.scale_alpha(om),
            pal.border_thickness,
        );
    }
}

/// Renders the Settings window's soft Obsidian-Black to Charcoal-Gray matte gradient (user's exact preference).
pub fn draw_obsidian_matte_panel(dc: &ID2D1DeviceContext, rect: RectF, radius: f32, opacity_mult: f32) {
    let om = opacity_mult.clamp(0.0, 1.0);
    fill_linear_gradient_rounded(
        dc,
        rect,
        radius,
        (rect.x, rect.y),
        (rect.x + rect.w * 0.4, rect.y + rect.h),
        &[
            (0.0, Rgba::from_u8(15, 17, 22, (250.0 * om) as u8)),
            (0.55, Rgba::from_u8(21, 24, 31, (250.0 * om) as u8)),
            (1.0, Rgba::from_u8(28, 31, 39, (250.0 * om) as u8)),
        ],
    );
    stroke_rounded_rect(
        dc,
        rect.inset(0.5),
        (radius - 0.5).max(0.0),
        Rgba::from_u8(255, 255, 255, (34.0 * om) as u8),
        1.0,
    );
}

pub fn draw_glass_card(
    dc: &ID2D1DeviceContext,
    rect: RectF,
    radius: f32,
    pal: &ThemePalette,
    active: bool,
    hovered: bool,
    opacity_mult: f32,
) {
    let om = opacity_mult.clamp(0.0, 1.0);
    if pal.is_obsidian_matte {
        let (top, bot) = if active {
            (
                Rgba::from_u8(44, 48, 57, (255.0 * om) as u8),
                Rgba::from_u8(34, 38, 46, (255.0 * om) as u8),
            )
        } else if hovered {
            (
                Rgba::from_u8(32, 35, 42, (255.0 * om) as u8),
                Rgba::from_u8(36, 40, 48, (255.0 * om) as u8),
            )
        } else {
            (
                Rgba::from_u8(24, 26, 31, (255.0 * om) as u8),
                Rgba::from_u8(29, 32, 38, (255.0 * om) as u8),
            )
        };
        fill_linear_gradient_rounded(
            dc,
            rect,
            radius,
            (rect.x, rect.y),
            (rect.x, rect.y + rect.h),
            &[(0.0, top), (1.0, bot)],
        );
        let border = if active {
            Rgba::from_u8(226, 231, 239, (90.0 * om) as u8)
        } else if hovered {
            Rgba::from_u8(255, 255, 255, (42.0 * om) as u8)
        } else {
            Rgba::from_u8(255, 255, 255, (22.0 * om) as u8)
        };
        stroke_rounded_rect(dc, rect.inset(0.5), (radius - 0.5).max(0.0), border, 1.0);
        return;
    }

    let fill = if active {
        pal.accent.with_alpha(if hovered { 0.34 } else { 0.25 } * om)
    } else if hovered {
        pal.hover.scale_alpha(om * 1.15)
    } else if pal.is_light {
        Rgba::new(0.0, 0.0, 0.0, 0.055 * om)
    } else {
        Rgba::new(1.0, 1.0, 1.0, 0.075 * om)
    };
    fill_rounded_rect(dc, rect, radius, fill);

    let border = if active {
        pal.accent.with_alpha(0.65 * om)
    } else if pal.is_light {
        Rgba::new(0.0, 0.0, 0.0, 0.12 * om)
    } else {
        Rgba::new(1.0, 1.0, 1.0, if hovered { 0.22 } else { 0.12 } * om)
    };
    stroke_rounded_rect(dc, rect.inset(0.5), (radius - 0.5).max(0.0), border, 1.0);
}

pub fn draw_pill_toggle(
    dc: &ID2D1DeviceContext,
    x: f32,
    y: f32,
    on: bool,
    accent: Rgba,
    hovered: bool,
) -> RectF {
    let r = RectF::new(x, y, 42.0, 22.0);
    let track = if on {
        accent.with_alpha(if hovered { 1.0 } else { 0.90 })
    } else {
        Rgba::from_u8(255, 255, 255, if hovered { 48 } else { 32 })
    };
    fill_rounded_rect(dc, r, 11.0, track);
    stroke_rounded_rect(dc, r.inset(0.5), 10.5, Rgba::from_u8(255, 255, 255, if on { 60 } else { 38 }), 1.0);
    let knob_x = if on { r.x + r.w - 11.0 } else { r.x + 11.0 };
    fill_circle(dc, knob_x, r.y + 11.0, 7.8, Rgba::new(1.0, 1.0, 1.0, 0.98));
    r
}

pub fn draw_modern_slider(
    dc: &ID2D1DeviceContext,
    rect: RectF,
    fraction: f32,
    accent: Rgba,
    hovered: bool,
    opacity_mult: f32,
) {
    let om = opacity_mult.clamp(0.0, 1.0);
    let frac = fraction.clamp(0.0, 1.0);
    let track_h = 6.0;
    let ty = rect.y + (rect.h - track_h) * 0.5;
    let track = RectF::new(rect.x, ty, rect.w, track_h);
    fill_rounded_rect(dc, track, 3.0, Rgba::new(1.0, 1.0, 1.0, 0.16 * om));

    let fill_w = (rect.w * frac).max(if frac > 0.01 { 6.0 } else { 0.0 });
    if fill_w > 0.5 {
        fill_rounded_rect(dc, RectF::new(rect.x, ty, fill_w, track_h), 3.0, accent.with_alpha(0.95 * om));
    }

    let thumb_x = rect.x + rect.w * frac;
    let thumb_y = rect.y + rect.h * 0.5;
    let r = if hovered { 8.0 } else { 6.8 };
    fill_circle(dc, thumb_x, thumb_y, r + 2.0, accent.with_alpha(0.24 * om));
    fill_circle(dc, thumb_x, thumb_y, r, Rgba::new(1.0, 1.0, 1.0, 0.98 * om));
}

pub fn draw_thin_scrollbar(
    dc: &ID2D1DeviceContext,
    track_rect: RectF,
    content_h: f32,
    view_h: f32,
    scroll_y: f32,
    opacity_mult: f32,
) {
    if content_h <= view_h + 1.0 || track_rect.h <= 10.0 {
        return;
    }
    let om = opacity_mult.clamp(0.0, 1.0);
    let max_scroll = (content_h - view_h).max(1.0);
    let ratio = (view_h / content_h).clamp(0.12, 1.0);
    let thumb_h = (track_rect.h * ratio).max(24.0);
    let frac = (scroll_y / max_scroll).clamp(0.0, 1.0);
    let thumb_y = track_rect.y + frac * (track_rect.h - thumb_h);

    let thumb = RectF::new(track_rect.x + (track_rect.w - 4.5) * 0.5, thumb_y, 4.5, thumb_h);
    fill_rounded_rect(dc, thumb, 2.25, Rgba::new(1.0, 1.0, 1.0, 0.32 * om));
}

pub fn draw_text(
    dc: &ID2D1DeviceContext,
    gfx: &GfxContext,
    text: &str,
    rect: RectF,
    color: Rgba,
    family: &str,
    size: f32,
    weight: Weight,
    halign: HAlign,
    valign: VAlign,
    wrap: bool,
) {
    if text.is_empty() || color.a <= 0.002 || rect.w <= 1.0 || rect.h <= 1.0 {
        return;
    }
    let Some(fmt) = gfx.text_format(family, size, weight, halign, valign, wrap) else {
        return;
    };
    let wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        if let Ok(brush) = ID2D1RenderTarget::CreateSolidColorBrush(dc, &color.to_d2d(), None) {
            dc.DrawText(
                &wide,
                &fmt,
                &rect.to_d2d(),
                &brush,
                windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP
                    | windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }
}

pub fn draw_glyph(
    dc: &ID2D1DeviceContext,
    gfx: &GfxContext,
    glyph: &str,
    rect: RectF,
    color: Rgba,
    size: f32,
) {
    draw_text(
        dc,
        gfx,
        glyph,
        rect,
        color,
        gfx.glyph_font(),
        size,
        Weight::Normal,
        HAlign::Center,
        VAlign::Center,
        false,
    );
}

pub fn draw_icon_bitmap(
    dc: &ID2D1DeviceContext,
    bmp: &IconBitmap,
    rect: RectF,
    opacity: f32,
) {
    if opacity <= 0.01 || rect.w <= 1.0 || rect.h <= 1.0 {
        return;
    }
    if let Some(d2d_bmp) = GfxContext::create_bitmap_from_bgra(dc, bmp) {
        unsafe {
            ID2D1RenderTarget::DrawBitmap(
                dc,
                &d2d_bmp,
                Some(&rect.to_d2d()),
                opacity.clamp(0.0, 1.0),
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
    }
}

/// Zero-upload GPU-cached bitmap draw (60-120 FPS animation fast path!).
pub fn draw_cached_icon_bitmap(
    surf: &DCompSurface,
    bmp: &Arc<IconBitmap>,
    rect: RectF,
    opacity: f32,
) {
    if opacity <= 0.01 || rect.w <= 1.0 || rect.h <= 1.0 {
        return;
    }
    if let Some(d2d_bmp) = surf.get_or_upload_bitmap(bmp) {
        unsafe {
            ID2D1RenderTarget::DrawBitmap(
                &surf.dc,
                &d2d_bmp,
                Some(&rect.to_d2d()),
                opacity.clamp(0.0, 1.0),
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
    }
}
