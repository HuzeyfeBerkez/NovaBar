use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_SET_VALUE, REG_SZ,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink, SLGP_RAWPATH};
use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;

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
            animation_duration_ms: 180.0,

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
            WidgetConfig { id: widget_ids::CONTROL_CENTER.into(), display_name: "Kontrol Merkezi (iOS Panel)".into(), zone: TaskbarZone::Right, order: 4, is_enabled: true, scale: 1.0 },
            WidgetConfig { id: widget_ids::CLOCK.into(), display_name: "Saat ve Tarih".into(), zone: TaskbarZone::Right, order: 5, is_enabled: true, scale: 1.0 },
            WidgetConfig { id: widget_ids::SETTINGS_BUTTON.into(), display_name: "Ayarlar Butonu".into(), zone: TaskbarZone::Right, order: 6, is_enabled: true, scale: 1.0 },
            WidgetConfig { id: widget_ids::SHOW_DESKTOP.into(), display_name: "Masaüstünü Göster".into(), zone: TaskbarZone::Right, order: 7, is_enabled: true, scale: 1.0 },
        ]
    }

    pub fn create_default_hotkeys() -> Vec<HotkeyBinding> {
        vec![
            HotkeyBinding { action: "ToggleBar".into(), ctrl: true, alt: true, shift: false, win: false, key: "B".into(), enabled: true },
            HotkeyBinding { action: "OpenSettings".into(), ctrl: true, alt: true, shift: false, win: false, key: "N".into(), enabled: true },
            HotkeyBinding { action: "RestoreWindowsTaskbar".into(), ctrl: true, alt: true, shift: true, win: false, key: "T".into(), enabled: true },
        ]
    }

    pub fn theme_presets() -> &'static [&'static str] {
        &[
            "Liquid Glass",
            "Liquid Glass Light",
            "Obsidian Glass",
            "Pitch Black OLED",
            "Frost Light",
            "Neon Cyber",
            "Minimal Transparent",
        ]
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
                self.accent_color_hex = "#58A6FF".into();
                self.text_color_hex = "#F5F8FF".into();
                self.muted_text_color_hex = "#A7B4CC".into();
                self.hover_color_hex = "#24FFFFFF".into();
                self.active_item_background_hex = "#2EFFFFFF".into();
            }
            "Liquid Glass Light" => {
                self.backdrop = BackdropStyle::TranslucentGlass;
                self.enable_liquid_glass = true;
                self.glass_sheen_intensity = 0.42;
                self.background_color_hex = "#EAF0FA".into();
                self.background_opacity = 0.78;
                self.border_color_hex = "#88FFFFFF".into();
                self.accent_color_hex = "#2563EB".into();
                self.text_color_hex = "#111827".into();
                self.muted_text_color_hex = "#475569".into();
                self.hover_color_hex = "#1A000000".into();
                self.active_item_background_hex = "#26000000".into();
            }
            "Obsidian Glass" => {
                self.backdrop = BackdropStyle::TranslucentGlass;
                self.enable_liquid_glass = true;
                self.glass_sheen_intensity = 0.25;
                self.background_color_hex = "#14171F".into();
                self.background_opacity = 0.84;
                self.border_color_hex = "#34FFFFFF".into();
                self.accent_color_hex = "#4F9CFF".into();
                self.text_color_hex = "#F3F5FA".into();
                self.muted_text_color_hex = "#9AA4B8".into();
                self.hover_color_hex = "#24FFFFFF".into();
                self.active_item_background_hex = "#2CFFFFFF".into();
            }
            "Pitch Black OLED" => {
                self.backdrop = BackdropStyle::Solid;
                self.enable_liquid_glass = false;
                self.glass_sheen_intensity = 0.0;
                self.background_color_hex = "#060709".into();
                self.background_opacity = 0.96;
                self.border_color_hex = "#22FFFFFF".into();
                self.accent_color_hex = "#00E5A3".into();
                self.text_color_hex = "#FFFFFF".into();
                self.muted_text_color_hex = "#8D96A8".into();
                self.hover_color_hex = "#1EFFFFFF".into();
                self.active_item_background_hex = "#2AFFFFFF".into();
            }
            "Frost Light" => {
                self.backdrop = BackdropStyle::AcrylicBlur;
                self.enable_liquid_glass = true;
                self.glass_sheen_intensity = 0.35;
                self.background_color_hex = "#EEF2F8".into();
                self.background_opacity = 0.82;
                self.border_color_hex = "#45000000".into();
                self.accent_color_hex = "#2563EB".into();
                self.text_color_hex = "#111827".into();
                self.muted_text_color_hex = "#4B5563".into();
                self.hover_color_hex = "#18000000".into();
                self.active_item_background_hex = "#24000000".into();
            }
            "Neon Cyber" => {
                self.backdrop = BackdropStyle::TranslucentGlass;
                self.enable_liquid_glass = true;
                self.glass_sheen_intensity = 0.32;
                self.background_color_hex = "#0E0B1E".into();
                self.background_opacity = 0.82;
                self.border_color_hex = "#66B44CFF".into();
                self.accent_color_hex = "#D946EF".into();
                self.text_color_hex = "#F8FAFC".into();
                self.muted_text_color_hex = "#A78BFA".into();
                self.hover_color_hex = "#28D946EF".into();
                self.active_item_background_hex = "#3AD946EF".into();
            }
            "Minimal Transparent" => {
                self.backdrop = BackdropStyle::TranslucentGlass;
                self.enable_liquid_glass = true;
                self.glass_sheen_intensity = 0.28;
                self.background_color_hex = "#0F1117".into();
                self.background_opacity = 0.45;
                self.border_color_hex = "#34FFFFFF".into();
                self.accent_color_hex = "#60A5FA".into();
                self.text_color_hex = "#FFFFFF".into();
                self.muted_text_color_hex = "#CBD5E1".into();
                self.hover_color_hex = "#26FFFFFF".into();
                self.active_item_background_hex = "#32FFFFFF".into();
            }
            _ => {}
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
        }
        if self.bar_height < 32.0 { self.bar_height = 48.0; }
        if self.icon_size < 14.0 { self.icon_size = 24.0; }
        if self.item_height < 24.0 { self.item_height = 36.0; }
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
    // 1. Zero-delay Windows Task Scheduler AtLogOn task (bypasses Explorer's 10s HKCU\Run StartupDelay!)
    apply_instant_logon_task(enable);

    // 2. Also keep HKCU\...\Run as lightweight fallback (single-instance mutex exits in <1ms if already launched by Task Scheduler)
    unsafe {
        let subkey = to_wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
        let val_name = to_wide("NovaBar");
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(subkey.as_ptr()), 0, KEY_SET_VALUE, &mut hkey).is_ok() {
            if enable {
                if let Ok(exe) = std::env::current_exe() {
                    let quoted = format!("\"{}\"", exe.to_string_lossy());
                    let wide = to_wide(&quoted);
                    let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
                    let _ = RegSetValueExW(hkey, PCWSTR(val_name.as_ptr()), 0, REG_SZ, Some(bytes));
                }
            } else {
                let _ = RegDeleteValueW(hkey, PCWSTR(val_name.as_ptr()));
            }
            let _ = RegCloseKey(hkey);
        }
    }
}

fn apply_instant_logon_task(enable: bool) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    if !enable {
        let _ = std::process::Command::new("schtasks.exe")
            .args(["/Delete", "/TN", "NovaBarInstantStart", "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        return;
    }

    let Ok(exe) = std::env::current_exe() else { return };
    let exe_str = exe.to_string_lossy().to_string();
    let work_dir = exe
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let user = std::env::var("USERNAME").unwrap_or_default();
    let domain = std::env::var("USERDOMAIN").unwrap_or_default();
    let user_id = if !domain.is_empty() && !user.is_empty() {
        format!("{}\\{}", domain, user)
    } else {
        user
    };

    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>NovaBar Instant Logon Startup (Zero Delay)</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user_id}</UserId>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user_id}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>false</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe_esc}</Command>
      <WorkingDirectory>{wd_esc}</WorkingDirectory>
    </Exec>
  </Actions>
</Task>"#,
        user_id = xml_escape(&user_id),
        exe_esc = xml_escape(&exe_str),
        wd_esc = xml_escape(&work_dir),
    );

    let tmp_xml = std::env::temp_dir().join("novabar_instant_task.xml");
    // Write UTF-16LE with BOM as required by schtasks /XML
    let mut utf16_bytes = Vec::with_capacity(2 + xml.len() * 2);
    utf16_bytes.extend_from_slice(&[0xFF, 0xFE]);
    for u in xml.encode_utf16() {
        utf16_bytes.extend_from_slice(&u.to_le_bytes());
    }
    if fs::write(&tmp_xml, &utf16_bytes).is_ok() {
        let _ = std::process::Command::new("schtasks.exe")
            .args([
                "/Create",
                "/TN",
                "NovaBarInstantStart",
                "/XML",
                &tmp_xml.to_string_lossy(),
                "/F",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        let _ = fs::remove_file(&tmp_xml);
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn sync_windows_pinned_apps(cfg: &mut TaskbarConfig) -> bool {
    cfg.has_imported_windows_pins = true;
    let mut changed = false;
    let pinned_dir = windows_pinned_folder();

    let win_dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let windows_explorer_exe = PathBuf::from(&win_dir).join("explorer.exe").to_string_lossy().to_string();

    if pinned_dir.exists() {
        let mut lnk_files: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
        if let Ok(entries) = fs::read_dir(&pinned_dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.extension().and_then(|x| x.to_str()).map(|x| x.eq_ignore_ascii_case("lnk")).unwrap_or(false) {
                    let ct = e.metadata().and_then(|m| m.created()).unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                    lnk_files.push((ct, p));
                }
            }
        }
        lnk_files.sort_by_key(|(t, _)| *t);

        let mut win_pins: Vec<PinnedAppEntry> = Vec::new();
        for (_, lnk_path) in lnk_files {
            let mut lnk_name = lnk_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Uygulama")
                .to_string();
            let resolved = resolve_shortcut(&lnk_path);
            let mut target = resolved.as_ref().map(|r| r.0.clone()).unwrap_or_default();
            let args = resolved.as_ref().map(|r| r.1.clone()).unwrap_or_default();
            let work_dir = resolved.as_ref().map(|r| r.2.clone()).unwrap_or_default();

            if target.trim().is_empty() || !Path::new(&target).exists() {
                if lnk_name.eq_ignore_ascii_case("File Explorer")
                    || lnk_name.eq_ignore_ascii_case("Dosya Gezgini")
                    || lnk_name.eq_ignore_ascii_case("Windows Explorer")
                {
                    target = windows_explorer_exe.clone();
                    lnk_name = "Dosya Gezgini".to_string();
                } else {
                    target = lnk_path.to_string_lossy().to_string();
                }
            }

            if target.trim().is_empty() || !Path::new(&target).exists() {
                continue;
            }
            if win_pins.iter().any(|p| p.executable_path.eq_ignore_ascii_case(&target)) {
                continue;
            }
            win_pins.push(PinnedAppEntry {
                name: lnk_name,
                executable_path: target,
                arguments: args,
                working_directory: work_dir,
                custom_icon_path: None,
                from_windows_sync: true,
            });
        }

        for wp in &win_pins {
            if let Some(existing) = cfg.pinned_apps.iter_mut().find(|p| p.executable_path.eq_ignore_ascii_case(&wp.executable_path)) {
                if !existing.from_windows_sync {
                    existing.from_windows_sync = true;
                }
            } else {
                cfg.pinned_apps.push(wp.clone());
                changed = true;
            }
        }

        let win_set: HashSet<String> = win_pins.iter().map(|w| w.executable_path.to_lowercase()).collect();
        let before = cfg.pinned_apps.len();
        cfg.pinned_apps.retain(|p| !p.from_windows_sync || win_set.contains(&p.executable_path.to_lowercase()));
        if cfg.pinned_apps.len() != before {
            changed = true;
        }
    }

    if cfg.pinned_apps.is_empty() && Path::new(&windows_explorer_exe).exists() {
        cfg.pinned_apps.push(PinnedAppEntry {
            name: "Dosya Gezgini".to_string(),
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
