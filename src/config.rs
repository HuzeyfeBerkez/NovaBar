use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use windows::core::{GUID, PCWSTR, PSTR, PWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_BINARY, REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
use windows::Win32::UI::Shell::{
    IContextMenu, IShellFolder, IShellItem2, IShellLinkW, SHBindToParent, SHCreateItemFromIDList,
    SHCreateItemFromParsingName, SHParseDisplayName, ShellLink, CMF_NORMAL, CMINVOKECOMMANDINFO,
    GCS_VERBW, SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_FILESYSPATH, SIGDN_NORMALDISPLAY, SLGP_RAWPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, DestroyMenu, GetMenuItemCount, GetMenuItemID, SW_SHOWNORMAL,
};

macro_rules! int_enum {
    ($name:ident { $($variant:ident = $val:expr),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[repr(u8)]
        pub enum $name {
            $($variant = $val),+
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_u8(*self as u8)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                struct Vis;
                impl<'de> serde::de::Visitor<'de> for Vis {
                    type Value = $name;
                    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                        write!(f, "integer or enum variant name for {}", stringify!($name))
                    }
                    fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
                        match v {
                            $($val => Ok($name::$variant),)+
                            _ => Ok($name::default()),
                        }
                    }
                    fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
                        self.visit_u64(v.max(0) as u64)
                    }
                    fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                        $(
                            if v.eq_ignore_ascii_case(stringify!($variant)) {
                                return Ok($name::$variant);
                            }
                        )+
                        Ok($name::default())
                    }
                }
                deserializer.deserialize_any(Vis)
            }
        }
    };
}

int_enum!(BarPosition { Bottom = 0, Top = 1 });
impl Default for BarPosition { fn default() -> Self { Self::Bottom } }

int_enum!(BarWidthMode { FullWidth = 0, FloatingCustom = 1, AutoFit = 2 });
impl Default for BarWidthMode { fn default() -> Self { Self::FloatingCustom } }

int_enum!(BackdropStyle { TranslucentGlass = 0, AcrylicBlur = 1, BlurBehind = 2, Solid = 3 });
impl Default for BackdropStyle { fn default() -> Self { Self::TranslucentGlass } }

int_enum!(IndicatorStyle { Pill = 0, Underline = 1, Dot = 2, BackgroundGlow = 3 });
impl Default for IndicatorStyle { fn default() -> Self { Self::Pill } }

int_enum!(AppRuleAction { HideTaskbar = 0, ExcludeFromTaskbar = 1, AlwaysShowTaskbar = 2 });
impl Default for AppRuleAction { fn default() -> Self { Self::HideTaskbar } }

int_enum!(TaskbarZone { Left = 0, Center = 1, Right = 2 });
impl Default for TaskbarZone { fn default() -> Self { Self::Left } }

pub mod widget_ids {
    pub const START_BUTTON: &str = "StartButton";
    pub const TASK_ITEMS: &str = "TaskItems";
    pub const PINNED_APPS: &str = "PinnedApps";
    pub const RUNNING_APPS: &str = "RunningApps";
    pub const SYSTEM_TRAY: &str = "SystemTray";
    pub const SYSTEM_VOLUME: &str = "SystemVolume";
    pub const NETWORK_STATUS: &str = "NetworkStatus";
    pub const BATTERY_STATUS: &str = "BatteryStatus";
    pub const CONTROL_CENTER: &str = "ControlCenter";
    pub const CLOCK: &str = "Clock";
    pub const SETTINGS_BUTTON: &str = "SettingsButton";
    pub const SHOW_DESKTOP: &str = "ShowDesktop";
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct WidgetConfig {
    pub id: String,
    pub display_name: String,
    pub zone: TaskbarZone,
    pub order: i32,
    pub is_enabled: bool,
    pub scale: f64,
}

impl Default for WidgetConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            display_name: String::new(),
            zone: TaskbarZone::Left,
            order: 0,
            is_enabled: true,
            scale: 1.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct PinnedAppEntry {
    pub name: String,
    pub executable_path: String,
    pub arguments: String,
    pub working_directory: String,
    pub custom_icon_path: Option<String>,
    pub from_windows_sync: bool,
}

impl Default for PinnedAppEntry {
    fn default() -> Self {
        Self {
            name: String::new(),
            executable_path: String::new(),
            arguments: String::new(),
            working_directory: String::new(),
            custom_icon_path: None,
            from_windows_sync: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct AppRuleEntry {
    pub process_name: String,
    pub action: AppRuleAction,
    pub enabled: bool,
}

impl Default for AppRuleEntry {
    fn default() -> Self {
        Self {
            process_name: String::new(),
            action: AppRuleAction::HideTaskbar,
            enabled: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct HotkeyBinding {
    pub action: String,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub key: String,
    pub enabled: bool,
}

impl Default for HotkeyBinding {
    fn default() -> Self {
        Self {
            action: String::new(),
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
            key: String::new(),
            enabled: true,
        }
    }
}

impl HotkeyBinding {
    pub fn format_display(&self) -> String {
        let mut parts = Vec::new();
        if self.ctrl { parts.push("Ctrl"); }
        if self.alt { parts.push("Alt"); }
        if self.shift { parts.push("Shift"); }
        if self.win { parts.push("Win"); }
        let k = self.key.trim().to_uppercase();
        if !k.is_empty() {
            let mut s = parts.join("+");
            if !s.is_empty() { s.push('+'); }
            s.push_str(&k);
            return s;
        }
        if parts.is_empty() { "Atanmadı".to_string() } else { parts.join("+") }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct TaskbarConfig {
    pub language: String,
    pub hide_native_taskbar: bool,
    pub reserve_screen_space: bool,
    pub run_at_startup: bool,
    pub show_on_all_monitors: bool,
    pub target_monitor_device: String,

    pub position: BarPosition,
    pub width_mode: BarWidthMode,
    pub custom_width_percent: f64,
    pub bar_height: f64,
    pub horizontal_margin: f64,
    pub vertical_margin: f64,
    pub corner_radius: f64,
    pub content_padding_horizontal: f64,
    pub module_spacing: f64,

    pub auto_hide: bool,
    pub auto_hide_delay_ms: i32,
    pub home_indicator_width: f64,
    pub hide_on_fullscreen: bool,
    pub enable_game_freeze_mode: bool,
    pub animation_duration_ms: f64,
    pub enable_motion_blur: bool,

    pub show_floating_media_panel: bool,
    pub media_panel_only_when_playing: bool,
    pub media_panel_width: f64,

    pub control_center_width: f64,
    pub control_center_corner_radius: f64,
    pub cc_show_connectivity: bool,
    pub cc_show_media: bool,
    pub cc_show_quick_actions: bool,
    pub cc_show_volume: bool,
    pub cc_show_brightness: bool,
    pub cc_show_system_stats: bool,
    pub cc_show_footer_shortcuts: bool,

    pub active_theme_preset: String,
    pub backdrop: BackdropStyle,
    pub enable_liquid_glass: bool,
    pub glass_sheen_intensity: f64,
    pub background_color_hex: String,
    pub background_opacity: f64,
    pub border_color_hex: String,
    pub border_thickness: f64,
    pub accent_color_hex: String,
    pub text_color_hex: String,
    pub muted_text_color_hex: String,
    pub hover_color_hex: String,
    pub active_item_background_hex: String,
    pub font_family_name: String,
    pub font_size: f64,

    pub combine_pinned_and_running: bool,
    pub group_same_app_windows: bool,
    pub icon_size: f64,
    pub item_height: f64,
    pub item_spacing: f64,
    pub item_corner_radius: f64,
    pub show_window_titles: bool,
    pub max_title_width: f64,
    pub active_indicator: IndicatorStyle,
    pub middle_click_opens_new_instance: bool,
    pub hover_scale_animation: bool,
    pub show_dock_tooltips: bool,
    pub enable_window_genie_animation: bool,
    pub enable_window_previews: bool,
    pub enable_spotlight: bool,

    pub clock_format: String,
    pub show_date: bool,
    pub date_format: String,
    pub show_seconds: bool,

    pub start_button_label: String,
    pub start_button_icon_glyph: String,

    pub widgets: Vec<WidgetConfig>,
    pub has_imported_windows_pins: bool,
    pub pinned_apps: Vec<PinnedAppEntry>,
    pub custom_item_order: Vec<String>,
    pub app_rules: Vec<AppRuleEntry>,
    pub hotkeys: Vec<HotkeyBinding>,
}

impl Default for TaskbarConfig {
    fn default() -> Self {
        Self {
            language: "en".to_string(),
            hide_native_taskbar: true,
            reserve_screen_space: true,
            run_at_startup: false,
            show_on_all_monitors: true,
            target_monitor_device: "Primary".to_string(),

            position: BarPosition::Bottom,
            width_mode: BarWidthMode::FloatingCustom,
            custom_width_percent: 96.0,
            bar_height: 48.0,
            horizontal_margin: 12.0,
            vertical_margin: 8.0,
            corner_radius: 14.0,
            content_padding_horizontal: 10.0,
            module_spacing: 8.0,

            auto_hide: false,
            auto_hide_delay_ms: 450,
            home_indicator_width: 136.0,
            hide_on_fullscreen: true,
            enable_game_freeze_mode: true,
            animation_duration_ms: 230.0,
            enable_motion_blur: true,

            show_floating_media_panel: true,
            media_panel_only_when_playing: false,
            media_panel_width: 248.0,

            control_center_width: 372.0,
            control_center_corner_radius: 22.0,
            cc_show_connectivity: true,
            cc_show_media: true,
            cc_show_quick_actions: true,
            cc_show_volume: true,
            cc_show_brightness: true,
            cc_show_system_stats: true,
            cc_show_footer_shortcuts: true,

            active_theme_preset: "Liquid Glass".to_string(),
            backdrop: BackdropStyle::TranslucentGlass,
            enable_liquid_glass: true,
            glass_sheen_intensity: 0.35,
            background_color_hex: "#131824".to_string(),
            background_opacity: 0.72,
            border_color_hex: "#48FFFFFF".to_string(),
            border_thickness: 1.0,
            accent_color_hex: "#58A6FF".to_string(),
            text_color_hex: "#F5F8FF".to_string(),
            muted_text_color_hex: "#A7B4CC".to_string(),
            hover_color_hex: "#24FFFFFF".to_string(),
            active_item_background_hex: "#2EFFFFFF".to_string(),
            font_family_name: "Segoe UI Variable".to_string(),
            font_size: 12.5,

            combine_pinned_and_running: true,
            group_same_app_windows: true,
            icon_size: 24.0,
            item_height: 36.0,
            item_spacing: 4.0,
            item_corner_radius: 9.0,
            show_window_titles: false,
            max_title_width: 120.0,
            active_indicator: IndicatorStyle::Pill,
            middle_click_opens_new_instance: true,
            hover_scale_animation: true,
            show_dock_tooltips: false,
            enable_window_genie_animation: true,
            enable_window_previews: true,
            enable_spotlight: true,

            clock_format: "HH:mm".to_string(),
            show_date: true,
            date_format: "dd.MM.yyyy".to_string(),
            show_seconds: false,

            start_button_label: String::new(),
            start_button_icon_glyph: "\u{E700}".to_string(),

            widgets: Self::create_default_widgets(),
            has_imported_windows_pins: false,
            pinned_apps: Vec::new(),
            custom_item_order: Vec::new(),
            app_rules: vec![
                AppRuleEntry { process_name: "cs2".to_string(), action: AppRuleAction::HideTaskbar, enabled: true },
                AppRuleEntry { process_name: "VALORANT-Win64-Shipping".to_string(), action: AppRuleAction::HideTaskbar, enabled: true },
            ],
            hotkeys: Self::create_default_hotkeys(),
        }
    }
}

impl TaskbarConfig {
    #[inline]
    pub fn is_tr(&self) -> bool {
        self.language.eq_ignore_ascii_case("tr")
    }

    pub fn create_default_widgets() -> Vec<WidgetConfig> {
        vec![
            WidgetConfig { id: widget_ids::START_BUTTON.into(), display_name: "Başlat Butonu".into(), zone: TaskbarZone::Left, order: 0, is_enabled: true, scale: 1.0 },
            WidgetConfig { id: widget_ids::TASK_ITEMS.into(), display_name: "Uygulamalar (Birleşik)".into(), zone: TaskbarZone::Center, order: 0, is_enabled: true, scale: 1.0 },
            WidgetConfig { id: widget_ids::PINNED_APPS.into(), display_name: "Sabit Uygulamalar (Ayrı)".into(), zone: TaskbarZone::Left, order: 1, is_enabled: false, scale: 1.0 },
            WidgetConfig { id: widget_ids::RUNNING_APPS.into(), display_name: "Açık Pencereler (Ayrı)".into(), zone: TaskbarZone::Center, order: 1, is_enabled: false, scale: 1.0 },
            WidgetConfig { id: widget_ids::SYSTEM_TRAY.into(), display_name: "Arka Plan Uygulamaları (^)".into(), zone: TaskbarZone::Right, order: 0, is_enabled: true, scale: 1.0 },
            WidgetConfig { id: widget_ids::SYSTEM_VOLUME.into(), display_name: "Ses Kontrolü".into(), zone: TaskbarZone::Right, order: 1, is_enabled: true, scale: 1.0 },
            WidgetConfig { id: widget_ids::NETWORK_STATUS.into(), display_name: "Ağ Durumu".into(), zone: TaskbarZone::Right, order: 2, is_enabled: true, scale: 1.0 },
            WidgetConfig { id: widget_ids::BATTERY_STATUS.into(), display_name: "Pil Durumu".into(), zone: TaskbarZone::Right, order: 3, is_enabled: true, scale: 1.0 },
            WidgetConfig { id: widget_ids::CONTROL_CENTER.into(), display_name: "Kontrol Merkezi".into(), zone: TaskbarZone::Right, order: 4, is_enabled: true, scale: 1.0 },
            WidgetConfig { id: widget_ids::CLOCK.into(), display_name: "Saat ve Tarih".into(), zone: TaskbarZone::Right, order: 5, is_enabled: true, scale: 1.0 },
            WidgetConfig { id: widget_ids::SETTINGS_BUTTON.into(), display_name: "Ayarlar Butonu".into(), zone: TaskbarZone::Right, order: 6, is_enabled: true, scale: 1.0 },
            WidgetConfig { id: widget_ids::SHOW_DESKTOP.into(), display_name: "Masaüstünü Göster".into(), zone: TaskbarZone::Right, order: 7, is_enabled: true, scale: 1.0 },
        ]
    }

    pub fn create_default_hotkeys() -> Vec<HotkeyBinding> {
        vec![
            HotkeyBinding { action: "Spotlight".into(), ctrl: false, alt: true, shift: false, win: true, key: "Space".into(), enabled: true },
            HotkeyBinding { action: "ToggleBar".into(), ctrl: true, alt: true, shift: false, win: false, key: "B".into(), enabled: true },
            HotkeyBinding { action: "OpenSettings".into(), ctrl: true, alt: true, shift: false, win: false, key: "N".into(), enabled: true },
            HotkeyBinding { action: "RestoreWindowsTaskbar".into(), ctrl: true, alt: true, shift: true, win: false, key: "T".into(), enabled: true },
        ]
    }

    pub fn theme_presets() -> &'static [&'static str] {
        &["Liquid Glass", "Soft Dark"]
    }

    pub fn apply_theme_preset(&mut self, preset: &str) {
        self.active_theme_preset = preset.to_string();
        match preset {
            "Liquid Glass" => {
                self.backdrop = BackdropStyle::TranslucentGlass;
                self.enable_liquid_glass = true;
                self.glass_sheen_intensity = 0.36;
                self.background_color_hex = "#131824".into();
                self.background_opacity = 0.72;
                self.border_color_hex = "#52FFFFFF".into();
                self.border_thickness = 1.0;
                self.accent_color_hex = "#58A6FF".into();
                self.text_color_hex = "#F5F8FF".into();
                self.muted_text_color_hex = "#A7B4CC".into();
                self.hover_color_hex = "#24FFFFFF".into();
                self.active_item_background_hex = "#2EFFFFFF".into();
            }
            "Soft Dark" => {
                self.backdrop = BackdropStyle::Solid;
                self.enable_liquid_glass = false;
                self.glass_sheen_intensity = 0.0;
                self.background_color_hex = "#0C0D10".into();
                self.background_opacity = 0.98;
                self.border_color_hex = "#1CFFFFFF".into();
                self.border_thickness = 1.0;
                self.accent_color_hex = "#E2E7EF".into();
                self.text_color_hex = "#F2F4F8".into();
                self.muted_text_color_hex = "#88909E".into();
                self.hover_color_hex = "#16FFFFFF".into();
                self.active_item_background_hex = "#E8262A32".into();
            }
            _ => {
                self.apply_theme_preset("Liquid Glass");
            }
        }
    }

    pub fn ensure_defaults(&mut self) {
        let defaults = Self::create_default_widgets();
        if self.widgets.is_empty() {
            self.widgets = defaults;
        } else {
            for def in defaults {
                if !self.widgets.iter().any(|w| w.id == def.id) {
                    self.widgets.push(def);
                }
            }
        }
        if self.hotkeys.is_empty() {
            self.hotkeys = Self::create_default_hotkeys();
        } else if let Some(sp) = self.hotkeys.iter_mut().find(|h| h.action == "Spotlight") {
            // Migrate old Ctrl+Alt+Space binding to conflict-free Win+Alt+Space
            if sp.ctrl && sp.alt && !sp.win && sp.key.eq_ignore_ascii_case("Space") {
                sp.ctrl = false;
                sp.win = true;
            }
        } else {
            self.hotkeys.insert(
                0,
                HotkeyBinding { action: "Spotlight".into(), ctrl: false, alt: true, shift: false, win: true, key: "Space".into(), enabled: true },
            );
        }
        if !self.language.eq_ignore_ascii_case("tr") && !self.language.eq_ignore_ascii_case("en") {
            self.language = "en".to_string();
        }
        if self.bar_height < 32.0 { self.bar_height = 48.0; }
        if self.icon_size < 14.0 { self.icon_size = 24.0; }
        if self.item_height < 24.0 { self.item_height = 36.0; }
        // Auto-migrate legacy Soft Dark hex to exact Settings Obsidian Matte palette
        if self.active_theme_preset.eq_ignore_ascii_case("Soft Dark")
            && self.background_color_hex.eq_ignore_ascii_case("#16181D")
        {
            self.apply_theme_preset("Soft Dark");
        }
    }
}

pub fn config_dir() -> PathBuf {
    let appdata = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(appdata).join("NovaBar")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

pub fn windows_pinned_folder() -> PathBuf {
    let appdata = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(appdata)
        .join("Microsoft")
        .join("Internet Explorer")
        .join("Quick Launch")
        .join("User Pinned")
        .join("TaskBar")
}

pub fn load_or_create_config() -> TaskbarConfig {
    let path = config_path();
    if let Ok(text) = fs::read_to_string(&path) {
        if let Ok(mut cfg) = serde_json::from_str::<TaskbarConfig>(&text) {
            cfg.ensure_defaults();
            if sync_windows_pinned_apps(&mut cfg) {
                let _ = save_config(&cfg);
            }
            return cfg;
        }
    }
    let mut fresh = TaskbarConfig::default();
    sync_windows_pinned_apps(&mut fresh);
    fresh.ensure_defaults();
    let _ = save_config(&fresh);
    fresh
}

pub fn save_config(cfg: &TaskbarConfig) -> std::io::Result<()> {
    let dir = config_dir();
    fs::create_dir_all(&dir)?;
    let json = serde_json::to_string_pretty(cfg)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
    fs::write(config_path(), json)
}

pub fn apply_startup_registry(enable: bool) {
    // Standard HKCU\...\Run startup entry (read-before-write so we avoid redundant registry writes).
    unsafe {
        let subkey = to_wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
        let val_name = to_wide("NovaBar");
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_QUERY_VALUE | KEY_SET_VALUE,
            &mut hkey,
        )
        .is_ok()
        {
            if enable {
                if let Ok(exe) = std::env::current_exe() {
                    let quoted = format!("\"{}\"", exe.to_string_lossy());
                    let wide = to_wide(&quoted);
                    let bytes =
                        std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);

                    let mut existing = vec![0u8; 2048];
                    let mut len = existing.len() as u32;
                    let mut ty = REG_VALUE_TYPE::default();
                    let already_matches = RegQueryValueExW(
                        hkey,
                        PCWSTR(val_name.as_ptr()),
                        None,
                        Some(&mut ty),
                        Some(existing.as_mut_ptr()),
                        Some(&mut len),
                    )
                    .is_ok()
                        && ty == REG_SZ
                        && &existing[..len as usize] == bytes;

                    if !already_matches {
                        let _ =
                            RegSetValueExW(hkey, PCWSTR(val_name.as_ptr()), 0, REG_SZ, Some(bytes));
                    }
                }
            } else {
                let _ = RegDeleteValueW(hkey, PCWSTR(val_name.as_ptr()));
            }
            let _ = RegCloseKey(hkey);
        }
    }
}

/// Computes a unified app key shared between pinned entries and running windows.
/// Handles Squirrel/Electron launchers (`Update.exe --processStart Discord.exe` -> `"discord"`),
/// Store/UWP apps (`shell:AppsFolder\<AUMID>`), and standard executables.
pub fn canonical_pin_key(exe_path: &str, args: &str, fallback_name: &str) -> String {
    let trimmed = exe_path.trim();
    if trimmed.to_ascii_lowercase().starts_with("shell:") {
        return trimmed.to_lowercase();
    }
    if !trimmed.is_empty() {
        let p = Path::new(trimmed);
        if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
            let stem_low = stem.to_lowercase();
            // Squirrel / Electron launcher shortcuts (Discord, Slack, Teams, GitHub Desktop, etc.)
            if stem_low == "update" || stem_low == "squirrel" {
                if let Some(target_app) = extract_process_start_target(args) {
                    return target_app;
                }
                if !fallback_name.trim().is_empty() {
                    return fallback_name.trim().to_lowercase();
                }
            }
            return stem_low;
        }
        return trimmed.to_lowercase();
    }
    fallback_name.trim().to_lowercase()
}

fn extract_process_start_target(args: &str) -> Option<String> {
    let lower = args.to_ascii_lowercase();
    let idx = lower.find("--processstart")?;
    let rest = args[idx + "--processstart".len()..].trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim_start();
    if rest.is_empty() {
        return None;
    }
    let token = if let Some(after_q) = rest.strip_prefix('"') {
        after_q.split('"').next().unwrap_or("")
    } else {
        rest.split_whitespace().next().unwrap_or("")
    };
    let stem = Path::new(token)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(token)
        .trim();
    if stem.is_empty() {
        None
    } else {
        Some(stem.to_lowercase())
    }
}

/// Resolves a file, shortcut (`.lnk`), or folder dropped onto NovaBar from File Explorer / Desktop.
/// Returns `Some(PinnedAppEntry)` for pinnable items (`.exe`, `.lnk`, `.url`, `.bat`, `.cmd`,
/// `.appref-ms`, `.msc`, or directories), or `None` for regular documents.
pub fn resolve_dropped_path(path: &Path) -> Option<PinnedAppEntry> {
    if !path.exists() {
        return None;
    }
    let win_dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let windows_explorer_exe = PathBuf::from(&win_dir)
        .join("explorer.exe")
        .to_string_lossy()
        .to_string();

    if path.is_dir() {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Folder")
            .to_string();
        return Some(PinnedAppEntry {
            name,
            executable_path: path.to_string_lossy().to_string(),
            arguments: String::new(),
            working_directory: String::new(),
            custom_icon_path: None,
            from_windows_sync: false,
        });
    }

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if ext == "lnk" {
        return resolve_lnk_to_pinned_entry(path, &windows_explorer_exe, false);
    }

    if matches!(ext.as_str(), "exe" | "bat" | "cmd" | "url" | "appref-ms" | "msc") {
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("App")
            .to_string();
        let wd = path
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        return Some(PinnedAppEntry {
            name,
            executable_path: path.to_string_lossy().to_string(),
            arguments: String::new(),
            working_directory: wd,
            custom_icon_path: None,
            from_windows_sync: false,
        });
    }

    None
}

fn resolve_lnk_to_pinned_entry(
    lnk_path: &Path,
    windows_explorer_exe: &str,
    from_windows_sync: bool,
) -> Option<PinnedAppEntry> {
    let mut lnk_name = lnk_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("App")
        .to_string();
    let resolved = resolve_shortcut(lnk_path);
    let mut target = resolved.as_ref().map(|r| r.0.clone()).unwrap_or_default();
    let args = resolved.as_ref().map(|r| r.1.clone()).unwrap_or_default();
    let work_dir = resolved.as_ref().map(|r| r.2.clone()).unwrap_or_default();

    if target.trim().is_empty() || !Path::new(&target).exists() {
        if lnk_name.eq_ignore_ascii_case("File Explorer")
            || lnk_name.eq_ignore_ascii_case("Dosya Gezgini")
            || lnk_name.eq_ignore_ascii_case("Windows Explorer")
        {
            target = windows_explorer_exe.to_string();
            lnk_name = "File Explorer".to_string();
        } else if let Some(aumid) = read_shell_item_aumid_from_path(lnk_path) {
            if aumid.eq_ignore_ascii_case("Microsoft.Windows.Explorer") {
                target = windows_explorer_exe.to_string();
                lnk_name = "File Explorer".to_string();
            } else {
                target = format!("shell:AppsFolder\\{}", aumid);
            }
        } else if lnk_path.exists() {
            target = lnk_path.to_string_lossy().to_string();
        }
    }

    if target.trim().is_empty() {
        return None;
    }
    if !target.to_ascii_lowercase().starts_with("shell:") && !Path::new(&target).exists() {
        return None;
    }

    Some(PinnedAppEntry {
        name: lnk_name,
        executable_path: target,
        arguments: args,
        working_directory: work_dir,
        custom_icon_path: None,
        from_windows_sync,
    })
}

const PKEY_APPUSERMODEL_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3),
    pid: 5,
};

fn read_shell_item_aumid_from_path(path: &Path) -> Option<String> {
    unsafe {
        let hr_init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let out = (|| -> Option<String> {
            let wide = to_wide(&path.to_string_lossy());
            let item: IShellItem2 =
                SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()?;
            let s = item.GetString(&PKEY_APPUSERMODEL_ID).ok()?;
            let text = pwstr_to_string(s);
            CoTaskMemFree(Some(s.0 as *const _));
            if text.trim().is_empty() {
                None
            } else {
                Some(text)
            }
        })();
        if hr_init.is_ok() {
            CoUninitialize();
        }
        out
    }
}

/// Reads Windows' authoritative pinned taskbar list by merging:
/// 1. Live `.lnk` files currently on disk in `%APPDATA%\...\User Pinned\TaskBar\` (Explorer creates/deletes
///    these IMMEDIATELY when the user clicks "Pin to taskbar" / "Unpin from taskbar" on any Win32 app,
///    even before flushing `Taskband\Favorites` to the registry!).
/// 2. `HKCU\...\Explorer\Taskband\Favorites` PIDLs (preserves Windows' exact pin order AND includes
///    Microsoft Store / UWP apps that don't create `.lnk` files, while skipping stale `.lnk` PIDLs
///    whose file was already deleted on disk!).
pub fn read_windows_taskbar_pins() -> Vec<PinnedAppEntry> {
    let win_dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let windows_explorer_exe = PathBuf::from(&win_dir)
        .join("explorer.exe")
        .to_string_lossy()
        .to_string();

    // 1. Read all live `.lnk` files on disk in User Pinned\TaskBar
    let pinned_dir = windows_pinned_folder();
    let mut disk_lnks: Vec<(std::time::SystemTime, String, PinnedAppEntry)> = Vec::new();
    let mut live_lnk_keys: HashSet<String> = HashSet::new();
    if pinned_dir.exists() {
        if let Ok(entries) = fs::read_dir(&pinned_dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.extension()
                    .and_then(|x| x.to_str())
                    .map(|x| x.eq_ignore_ascii_case("lnk"))
                    .unwrap_or(false)
                {
                    let ct = e
                        .metadata()
                        .and_then(|m| m.created())
                        .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                    if let Some(entry) =
                        resolve_lnk_to_pinned_entry(&p, &windows_explorer_exe, true)
                    {
                        let k = canonical_pin_key(
                            &entry.executable_path,
                            &entry.arguments,
                            &entry.name,
                        );
                        live_lnk_keys.insert(k.clone());
                        disk_lnks.push((ct, k, entry));
                    }
                }
            }
        }
        disk_lnks.sort_by_key(|(t, _, _)| *t);
    }

    let mut merged: Vec<PinnedAppEntry> = Vec::new();
    let mut seen_keys: HashSet<String> = HashSet::new();

    // 2. Pull ordered pins from Taskband\Favorites (keeping live Win32 pins + all Store/UWP pins)
    if let Some(reg_pins) = read_taskband_favorites(&windows_explorer_exe) {
        for entry in reg_pins {
            let k = canonical_pin_key(&entry.executable_path, &entry.arguments, &entry.name);
            let is_store_app = entry
                .executable_path
                .to_ascii_lowercase()
                .starts_with("shell:");
            // Keep if it's a Store/UWP app OR its `.lnk` still exists on disk right now!
            if (is_store_app || live_lnk_keys.contains(&k)) && seen_keys.insert(k) {
                merged.push(entry);
            }
        }
    }

    // 3. Append any newly pinned `.lnk` on disk that Explorer hasn't flushed to Taskband\Favorites yet!
    for (_, k, entry) in disk_lnks {
        if seen_keys.insert(k) {
            merged.push(entry);
        }
    }

    merged
}

fn read_taskband_favorites(windows_explorer_exe: &str) -> Option<Vec<PinnedAppEntry>> {
    let bytes = unsafe {
        let subkey = to_wide("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Taskband");
        let val_name = to_wide("Favorites");
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        )
        .is_err()
        {
            return None;
        }
        let mut len: u32 = 0;
        let mut ty = REG_VALUE_TYPE::default();
        let q1 = RegQueryValueExW(
            hkey,
            PCWSTR(val_name.as_ptr()),
            None,
            Some(&mut ty),
            None,
            Some(&mut len),
        );
        let mut buf = Vec::new();
        if q1.is_ok() && ty == REG_BINARY && len > 0 && len < 2 * 1024 * 1024 {
            buf.resize(len as usize, 0u8);
            let mut read_len = len;
            if RegQueryValueExW(
                hkey,
                PCWSTR(val_name.as_ptr()),
                None,
                Some(&mut ty),
                Some(buf.as_mut_ptr()),
                Some(&mut read_len),
            )
            .is_err()
            {
                buf.clear();
            } else {
                buf.truncate(read_len as usize);
            }
        }
        let _ = RegCloseKey(hkey);
        buf
    };

    if bytes.is_empty() {
        return None;
    }

    let mut out = Vec::new();
    let mut seen_keys = HashSet::new();

    unsafe {
        let hr_init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let mut i = 0usize;
        while i < bytes.len() {
            let flag = bytes[i];
            i += 1;
            if flag == 0xFF {
                break;
            }
            if i + 4 > bytes.len() {
                break;
            }
            let pidl_len = u32::from_le_bytes([
                bytes[i],
                bytes[i + 1],
                bytes[i + 2],
                bytes[i + 3],
            ]) as usize;
            i += 4;
            if pidl_len == 0 || i + pidl_len > bytes.len() {
                break;
            }
            let pidl_slice = &bytes[i..i + pidl_len];
            i += pidl_len;

            if let Some(entry) = parse_taskband_pidl(pidl_slice, windows_explorer_exe) {
                let k = canonical_pin_key(&entry.executable_path, &entry.arguments, &entry.name);
                if seen_keys.insert(k) {
                    out.push(entry);
                }
            }
        }
        if hr_init.is_ok() {
            CoUninitialize();
        }
    }

    Some(out)
}

unsafe fn parse_taskband_pidl(
    pidl_bytes: &[u8],
    windows_explorer_exe: &str,
) -> Option<PinnedAppEntry> {
    let pidl = pidl_bytes.as_ptr() as *const ITEMIDLIST;
    let item: IShellItem2 = SHCreateItemFromIDList(pidl).ok()?;

    let display_name = item
        .GetDisplayName(SIGDN_NORMALDISPLAY)
        .ok()
        .map(|p| {
            let s = pwstr_to_string(p);
            CoTaskMemFree(Some(p.0 as *const _));
            s
        })
        .unwrap_or_default();

    // 1. Classic filesystem .lnk / .exe path
    if let Ok(fs_p) = item.GetDisplayName(SIGDN_FILESYSPATH) {
        let fs_path = pwstr_to_string(fs_p);
        CoTaskMemFree(Some(fs_p.0 as *const _));
        let p = Path::new(&fs_path);
        if p.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("lnk"))
            .unwrap_or(false)
        {
            if let Some(mut entry) = resolve_lnk_to_pinned_entry(p, windows_explorer_exe, true) {
                if !display_name.trim().is_empty() && entry.name.eq_ignore_ascii_case("App") {
                    entry.name = display_name;
                }
                return Some(entry);
            }
        } else if p.exists() {
            let name = if !display_name.trim().is_empty() {
                display_name
            } else {
                p.file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("App")
                    .to_string()
            };
            let wd = p
                .parent()
                .map(|d| d.to_string_lossy().to_string())
                .unwrap_or_default();
            return Some(PinnedAppEntry {
                name,
                executable_path: fs_path,
                arguments: String::new(),
                working_directory: wd,
                custom_icon_path: None,
                from_windows_sync: true,
            });
        }
    }

    // 2. Packaged Store / UWP AppUserModelId (WhatsApp, Terminal, Calculator, Spotify Store, etc.)
    let aumid = item
        .GetString(&PKEY_APPUSERMODEL_ID)
        .ok()
        .map(|p| {
            let s = pwstr_to_string(p);
            CoTaskMemFree(Some(p.0 as *const _));
            s
        })
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)
                .ok()
                .map(|p| {
                    let s = pwstr_to_string(p);
                    CoTaskMemFree(Some(p.0 as *const _));
                    s
                })
                .filter(|s| !s.trim().is_empty() && !s.starts_with("::{"))
        })?;

    if aumid.eq_ignore_ascii_case("Microsoft.Windows.Explorer") {
        return Some(PinnedAppEntry {
            name: if !display_name.trim().is_empty() {
                display_name
            } else {
                "File Explorer".to_string()
            },
            executable_path: windows_explorer_exe.to_string(),
            arguments: String::new(),
            working_directory: String::new(),
            custom_icon_path: None,
            from_windows_sync: true,
        });
    }

    let shell_path = if aumid.to_ascii_lowercase().starts_with("shell:") {
        aumid
    } else {
        format!("shell:AppsFolder\\{}", aumid)
    };
    let name = if !display_name.trim().is_empty() {
        display_name
    } else {
        "App".to_string()
    };

    Some(PinnedAppEntry {
        name,
        executable_path: shell_path,
        arguments: String::new(),
        working_directory: String::new(),
        custom_icon_path: None,
        from_windows_sync: true,
    })
}

/// Synchronizes Windows' pinned taskbar list on startup.
pub fn sync_windows_pinned_apps(cfg: &mut TaskbarConfig) -> bool {
    cfg.has_imported_windows_pins = true;
    let mut changed = false;
    let win_dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let windows_explorer_exe = PathBuf::from(&win_dir)
        .join("explorer.exe")
        .to_string_lossy()
        .to_string();

    let win_pins = read_windows_taskbar_pins();
    if !win_pins.is_empty() {
        for wp in &win_pins {
            let wp_key = canonical_pin_key(&wp.executable_path, &wp.arguments, &wp.name);
            if let Some(existing) = cfg.pinned_apps.iter_mut().find(|p| {
                canonical_pin_key(&p.executable_path, &p.arguments, &p.name) == wp_key
                    || p.executable_path.eq_ignore_ascii_case(&wp.executable_path)
            }) {
                if !existing.from_windows_sync {
                    existing.from_windows_sync = true;
                    changed = true;
                }
                // Upgrade stale .lnk fallback to resolved target if available now
                if existing.executable_path.to_ascii_lowercase().ends_with(".lnk")
                    && !wp.executable_path.to_ascii_lowercase().ends_with(".lnk")
                {
                    existing.executable_path = wp.executable_path.clone();
                    existing.arguments = wp.arguments.clone();
                    existing.working_directory = wp.working_directory.clone();
                    changed = true;
                }
            } else {
                cfg.pinned_apps.push(wp.clone());
                changed = true;
            }
        }

        let win_set: HashSet<String> = win_pins
            .iter()
            .map(|w| canonical_pin_key(&w.executable_path, &w.arguments, &w.name))
            .collect();
        let before = cfg.pinned_apps.len();
        cfg.pinned_apps.retain(|p| {
            !p.from_windows_sync
                || win_set.contains(&canonical_pin_key(&p.executable_path, &p.arguments, &p.name))
        });
        if cfg.pinned_apps.len() != before {
            changed = true;
        }
    }

    if cfg.pinned_apps.is_empty() && Path::new(&windows_explorer_exe).exists() {
        cfg.pinned_apps.push(PinnedAppEntry {
            name: "File Explorer".to_string(),
            executable_path: windows_explorer_exe,
            arguments: String::new(),
            working_directory: String::new(),
            custom_icon_path: None,
            from_windows_sync: true,
        });
        changed = true;
    }

    changed
}

/// Diff-aware live sync called whenever Windows' `Taskband\Favorites` or `User Pinned\TaskBar` changes:
/// - Any app newly pinned in Windows ("Pin to taskbar") is immediately added to NovaBar.
/// - Any app unpinned in Windows ("Unpin from taskbar") is immediately removed from NovaBar.
/// - Preserves apps manually dragged onto NovaBar AND prevents unpinned-in-NovaBar apps from bouncing back.
pub fn sync_windows_pinned_apps_live(
    cfg: &mut TaskbarConfig,
    prev_win_keys: &mut HashSet<String>,
) -> bool {
    let win_pins = read_windows_taskbar_pins();
    let new_win_keys: HashSet<String> = win_pins
        .iter()
        .map(|w| canonical_pin_key(&w.executable_path, &w.arguments, &w.name))
        .collect();

    if prev_win_keys.is_empty() {
        *prev_win_keys = new_win_keys;
        return sync_windows_pinned_apps(cfg);
    }

    let mut changed = false;

    // 1. Newly pinned in Windows -> add immediately to NovaBar!
    for wp in &win_pins {
        let k = canonical_pin_key(&wp.executable_path, &wp.arguments, &wp.name);
        if !prev_win_keys.contains(&k) {
            if let Some(existing) = cfg.pinned_apps.iter_mut().find(|p| {
                canonical_pin_key(&p.executable_path, &p.arguments, &p.name) == k
            }) {
                existing.from_windows_sync = true;
                existing.executable_path = wp.executable_path.clone();
                existing.arguments = wp.arguments.clone();
                existing.working_directory = wp.working_directory.clone();
            } else {
                cfg.pinned_apps.push(wp.clone());
            }
            changed = true;
        }
    }

    // 2. Unpinned in Windows -> remove immediately from NovaBar!
    for old_k in prev_win_keys.iter() {
        if !new_win_keys.contains(old_k) {
            let before = cfg.pinned_apps.len();
            cfg.pinned_apps.retain(|p| {
                canonical_pin_key(&p.executable_path, &p.arguments, &p.name) != *old_k
            });
            if cfg.pinned_apps.len() != before {
                changed = true;
            }
        }
    }

    *prev_win_keys = new_win_keys;
    changed
}

/// Invokes Windows' real Shell `IContextMenu` `"taskbarunpin"` verb on the matching shortcut in
/// `User Pinned\TaskBar` so unpinning from NovaBar unpins natively from Windows Taskbar too.
pub fn unpin_from_windows_taskbar_async(exe_path: String, args: String, app_name: String) {
    std::thread::spawn(move || {
        let target_key = canonical_pin_key(&exe_path, &args, &app_name);
        let pinned_dir = windows_pinned_folder();
        let win_dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        let windows_explorer_exe = PathBuf::from(&win_dir)
            .join("explorer.exe")
            .to_string_lossy()
            .to_string();

        if let Ok(entries) = fs::read_dir(&pinned_dir) {
            for e in entries.flatten() {
                let p = e.path();
                if !p
                    .extension()
                    .and_then(|x| x.to_str())
                    .map(|x| x.eq_ignore_ascii_case("lnk"))
                    .unwrap_or(false)
                {
                    continue;
                }
                if let Some(resolved) =
                    resolve_lnk_to_pinned_entry(&p, &windows_explorer_exe, true)
                {
                    let k = canonical_pin_key(
                        &resolved.executable_path,
                        &resolved.arguments,
                        &resolved.name,
                    );
                    if k == target_key {
                        invoke_shell_context_verb(&p, "taskbarunpin");
                        break;
                    }
                }
            }
        }
    });
}

fn invoke_shell_context_verb(path: &Path, target_verb: &str) {
    unsafe {
        let hr_init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let wide = to_wide(&path.to_string_lossy());
        let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        if SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut pidl, 0, None).is_ok()
            && !pidl.is_null()
        {
            let mut child_pidl: *mut ITEMIDLIST = std::ptr::null_mut();
            if let Ok(folder) =
                SHBindToParent::<IShellFolder>(pidl, Some(&mut child_pidl))
            {
                if !child_pidl.is_null() {
                    let children = [child_pidl as *const ITEMIDLIST];
                    if let Ok(ctx) =
                        folder.GetUIObjectOf::<_, IContextMenu>(HWND::default(), &children, None)
                    {
                        if let Ok(hmenu) = CreatePopupMenu() {
                            if ctx.QueryContextMenu(hmenu, 0, 1, 0x7FFF, CMF_NORMAL).is_ok() {
                                let count = GetMenuItemCount(hmenu);
                                for i in 0..count {
                                    let cmd_id = GetMenuItemID(hmenu, i);
                                    if cmd_id == u32::MAX || cmd_id < 1 {
                                        continue;
                                    }
                                    let mut verb_buf = [0u16; 128];
                                    if ctx
                                        .GetCommandString(
                                            (cmd_id - 1) as usize,
                                            GCS_VERBW,
                                            None,
                                            PSTR(verb_buf.as_mut_ptr() as *mut u8),
                                            verb_buf.len() as u32,
                                        )
                                        .is_ok()
                                    {
                                        let verb = from_wide(&verb_buf);
                                        if verb.eq_ignore_ascii_case(target_verb) {
                                            let cmi = CMINVOKECOMMANDINFO {
                                                cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>()
                                                    as u32,
                                                hwnd: HWND::default(),
                                                lpVerb: windows::core::PCSTR(
                                                    (cmd_id - 1) as usize as *const u8,
                                                ),
                                                nShow: SW_SHOWNORMAL.0,
                                                ..Default::default()
                                            };
                                            let _ = ctx.InvokeCommand(&cmi);
                                            break;
                                        }
                                    }
                                }
                            }
                            let _ = DestroyMenu(hmenu);
                        }
                    }
                }
            }
            CoTaskMemFree(Some(pidl as *const _));
        }
        if hr_init.is_ok() {
            CoUninitialize();
        }
    }
}

fn resolve_shortcut(lnk: &Path) -> Option<(String, String, String)> {
    unsafe {
        let hr_init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let result = (|| -> Option<(String, String, String)> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            let persist: IPersistFile = windows_core::Interface::cast(&link).ok()?;
            let wide = to_wide(&lnk.to_string_lossy());
            persist.Load(PCWSTR(wide.as_ptr()), windows::Win32::System::Com::STGM(0)).ok()?;

            let mut path_buf = [0u16; 1024];
            let mut fd = WIN32_FIND_DATAW::default();
            let _ = link.GetPath(&mut path_buf, &mut fd, SLGP_RAWPATH.0 as u32);
            let mut target = from_wide(&path_buf);
            if target.contains('%') {
                target = expand_env_vars(&target);
            }

            let mut args_buf = [0u16; 1024];
            let _ = link.GetArguments(&mut args_buf);
            let args = from_wide(&args_buf);

            let mut wd_buf = [0u16; 1024];
            let _ = link.GetWorkingDirectory(&mut wd_buf);
            let wd = from_wide(&wd_buf);

            Some((target, args, wd))
        })();
        if hr_init.is_ok() {
            CoUninitialize();
        }
        result
    }
}

fn expand_env_vars(s: &str) -> String {
    use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
    unsafe {
        let wide = to_wide(s);
        let mut buf = [0u16; 1024];
        let n = ExpandEnvironmentStringsW(PCWSTR(wide.as_ptr()), Some(&mut buf));
        if n > 0 && (n as usize) <= buf.len() {
            from_wide(&buf)
        } else {
            s.to_string()
        }
    }
}

pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn from_wide(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

#[allow(dead_code)]
pub fn pwstr_to_string(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe { p.to_string().unwrap_or_default() }
}
