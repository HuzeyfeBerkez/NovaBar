use crate::config::{self, to_wide, BarWidthMode, TaskbarConfig};
use crate::gfx::d2d::GfxContext;
use crate::gfx::surface;
use crate::i18n::t;
use crate::services::fullscreen::FullscreenService;
use crate::services::genie::WindowGenieAnimator;
use crate::services::jumplist;
use crate::services::native_taskbar::NativeTaskbarService;
use crate::services::tray_proxy::{BackgroundTrayApp, TrayProxyService};
use crate::services::window_tracker::{
    make_pinned_entry_from_item, TaskbarItem, WindowTrackerService,
};
use crate::ui::context_menu::{ContextMenuAction, ContextMenuItem, GlassContextMenu};
use crate::ui::dock::{DockAction, DockStatusSnapshot, DockWindow, DragVisual};
use crate::ui::flyouts::{FlyoutAction, FlyoutData, FlyoutHost, FlyoutKind};
use crate::ui::preview::{PreviewAction, WindowPreviewHost};
use crate::ui::settings::SettingsWindow;
use crate::ui::spotlight::{copy_text_to_clipboard, SpotlightAction, SpotlightHost};
use crate::ui::{create_controller_window, hiword_i16, loword_i16, register_window_class};
use crate::win32;
use crate::win32::audio::{self, AppAudioSession, AudioDeviceInfo};
use crate::win32::brightness;
use crate::win32::media::MediaController;
use crate::win32::radios::{self, BatteryInfo, CpuSampler, NetworkInfo, RadioSnapshot, SystemMetrics};
use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use windows::core::PCWSTR;
use windows::Devices::Radios::RadioKind;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::Storage::FileSystem::{
    FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegNotifyChangeKeyValue, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_NOTIFY,
    REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME,
};
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, ReleaseCapture, SetCapture, TrackMouseEvent, UnregisterHotKey,
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, TME_LEAVE,
    TRACKMOUSEEVENT,
};
use windows::Win32::UI::Shell::{DragFinish, DragQueryFileW, DragQueryPoint, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DeregisterShellHookWindow, DestroyWindow, DispatchMessageW, GetMessageW,
    KillTimer, PostQuitMessage, RegisterShellHookWindow, RegisterWindowMessageW, SetTimer,
    TranslateMessage, HSHELL_REDRAW, HSHELL_WINDOWACTIVATED, HSHELL_WINDOWCREATED,
    HSHELL_WINDOWDESTROYED, MA_NOACTIVATE, MSG, WA_INACTIVE, WM_ACTIVATE, WM_CAPTURECHANGED,
    WM_CHAR, WM_CLOSE, WM_DISPLAYCHANGE, WM_DROPFILES, WM_ENDSESSION, WM_ERASEBKGND, WM_HOTKEY,
    WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_POWERBROADCAST, WM_QUERYENDSESSION, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_TIMER,
};

const CONTROLLER_CLASS: &str = "NovaBar_Controller_Rust";
const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;
const PBT_APMRESUMESUSPEND: usize = 0x0007;

const HSHELL_RUDEAPPACTIVATED: u32 = 0x8004;
const HSHELL_FLASH: u32 = 0x8006;
const WM_MOUSELEAVE: u32 = 0x02A3;

const TIMER_ANIM: usize = 1; // 8ms (~120 FPS) ONLY while animations are actively running!
const TIMER_FAST: usize = 2; // 120ms TrayGuard + Fullscreen + Auto-Hide + dirty windows + hover preview
const TIMER_SLOW: usize = 3; // 1000ms Clock + Flyout live refresh
const TIMER_EQ: usize = 4;   // 36ms (~28 FPS) lightweight Apple Music equalizer ONLY while playing & visible!

const HK_TOGGLE_BAR: i32 = 101;
const HK_OPEN_SETTINGS: i32 = 102;
const HK_EXIT_RESTORE: i32 = 103;
const HK_SPOTLIGHT: i32 = 104;

static PIN_FOLDER_DIRTY: AtomicBool = AtomicBool::new(false);
static WORKER_STOP: AtomicBool = AtomicBool::new(false);
static WORKER_PAUSED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static APP: RefCell<Option<AppController>> = const { RefCell::new(None) };
}

fn with_app<R>(f: impl FnOnce(&mut AppController) -> R) -> Option<R> {
    APP.with(|cell| {
        let Ok(mut borrow) = cell.try_borrow_mut() else {
            return None;
        };
        borrow.as_mut().map(f)
    })
}

#[derive(Clone)]
struct BgStatus {
    volume_percent: i32,
    is_muted: bool,
    network: NetworkInfo,
    battery: BatteryInfo,
}

impl Default for BgStatus {
    fn default() -> Self {
        Self {
            volume_percent: 50,
            is_muted: false,
            network: NetworkInfo::default(),
            battery: BatteryInfo::default(),
        }
    }
}

struct DockDragState {
    dock_hwnd: HWND,
    item_idx: usize,
    start_x_px: i32,
    cur_x_px: i32,
    is_dragging: bool,
    reordered: bool,
}

pub struct AppController {
    gfx: GfxContext,
    cfg: TaskbarConfig,
    last_startup_reg: bool,
    native_taskbar: NativeTaskbarService,
    window_tracker: WindowTrackerService,
    fullscreen: FullscreenService,
    tray_proxy: TrayProxyService,
    genie: WindowGenieAnimator,
    media_ctrl: MediaController,
    radios: Arc<Mutex<RadioSnapshot>>,
    bg_status: Arc<Mutex<BgStatus>>,
    cpu_sampler: CpuSampler,

    docks: Vec<DockWindow>,
    controller_hwnd: HWND,
    primary_hwnd: HWND,
    shell_hook_msg: u32,
    taskbar_created_msg: u32,
    items: Vec<TaskbarItem>,
    manual_hidden: bool,
    all_hidden_idle: bool,

    // Cached UI state (read lock-free from bg_status so UI thread NEVER blocks!)
    volume_percent: i32,
    is_muted: bool,
    volume_glyph: &'static str,
    brightness_percent: i32,
    brightness_supported: bool,
    is_dark_mode: bool,
    is_keep_awake: bool,
    network: NetworkInfo,
    battery: BatteryInfo,
    metrics: SystemMetrics,
    output_devices: Vec<AudioDeviceInfo>,
    input_devices: Vec<AudioDeviceInfo>,
    app_sessions: Vec<AppAudioSession>,
    tray_apps: Vec<BackgroundTrayApp>,
    slow_tick_count: u64,
    fast_tick_count: u64,
    anim_timer_active: bool,
    eq_timer_active: bool,
    last_eq_tick: std::time::Instant,
    high_res_timer_on: bool,

    context_menu: GlassContextMenu,
    flyout: FlyoutHost,
    preview: WindowPreviewHost,
    spotlight: SpotlightHost,
    settings: SettingsWindow,
    drag: Option<DockDragState>,
    last_windows_pin_keys: HashSet<String>,
}

impl AppController {
    fn new() -> windows::core::Result<Self> {
        let gfx = GfxContext::new()?;
        let mut cfg = config::load_or_create_config();
        // Always replace Windows taskbar while NovaBar is running (zero double-taskbar bug!).
        // Native Windows taskbar automatically comes back when NovaBar exits or is terminated!
        if !cfg.hide_native_taskbar {
            cfg.hide_native_taskbar = true;
            let _ = config::save_config(&cfg);
        }
        let last_startup_reg = cfg.run_at_startup;

        register_window_class(CONTROLLER_CLASS, controller_wnd_proc);
        let controller_hwnd = create_controller_window(CONTROLLER_CLASS).unwrap_or_default();

        DockWindow::register(dock_wnd_proc);
        let context_menu = GlassContextMenu::new(ctx_backdrop_proc, ctx_menu_proc);
        let flyout = FlyoutHost::new(flyout_wnd_proc);
        let preview = WindowPreviewHost::new(preview_wnd_proc);
        let spotlight = SpotlightHost::new(spotlight_wnd_proc);
        let settings = SettingsWindow::new(settings_wnd_proc);

        let shell_msg_w = to_wide("SHELLHOOK");
        let shell_hook_msg = unsafe { RegisterWindowMessageW(PCWSTR(shell_msg_w.as_ptr())) };
        let tb_created_w = to_wide("TaskbarCreated");
        let taskbar_created_msg = unsafe { RegisterWindowMessageW(PCWSTR(tb_created_w.as_ptr())) };

        let (vol, muted) = audio::get_master_volume();
        let initial_net = radios::query_network_info();
        let initial_bat = radios::query_battery();
        let bg_status = Arc::new(Mutex::new(BgStatus {
            volume_percent: vol,
            is_muted: muted,
            network: initial_net.clone(),
            battery: initial_bat.clone(),
        }));

        let radios = Arc::new(Mutex::new(RadioSnapshot::default()));
        radios::refresh_radios_async(Arc::clone(&radios));
        let media_ctrl = MediaController::new();
        media_ctrl.refresh_async();

        WORKER_STOP.store(false, Ordering::Relaxed);
        WORKER_PAUSED.store(false, Ordering::Relaxed);
        start_bg_status_worker(Arc::clone(&bg_status));

        let mut app = Self {
            gfx,
            cfg,
            last_startup_reg,
            native_taskbar: NativeTaskbarService::new(),
            window_tracker: WindowTrackerService::new(),
            fullscreen: FullscreenService::new(),
            tray_proxy: TrayProxyService::new(),
            genie: WindowGenieAnimator::new(),
            media_ctrl,
            radios,
            bg_status,
            cpu_sampler: CpuSampler::new(),
            docks: Vec::new(),
            controller_hwnd,
            primary_hwnd: HWND::default(),
            shell_hook_msg,
            taskbar_created_msg,
            items: Vec::new(),
            manual_hidden: false,
            all_hidden_idle: false,
            volume_percent: vol,
            is_muted: muted,
            volume_glyph: volume_glyph_for(vol, muted),
            brightness_percent: 80,
            brightness_supported: false,
            is_dark_mode: radios::is_windows_dark_mode(),
            is_keep_awake: false,
            network: initial_net,
            battery: initial_bat,
            metrics: SystemMetrics::default(),
            output_devices: Vec::new(),
            input_devices: Vec::new(),
            app_sessions: Vec::new(),
            tray_apps: Vec::new(),
            slow_tick_count: 0,
            fast_tick_count: 0,
            anim_timer_active: false,
            eq_timer_active: false,
            last_eq_tick: std::time::Instant::now(),
            high_res_timer_on: false,
            context_menu,
            flyout,
            preview,
            spotlight,
            settings,
            drag: None,
            last_windows_pin_keys: config::read_windows_taskbar_pins()
                .iter()
                .map(|p| config::canonical_pin_key(&p.executable_path, &p.arguments, &p.name))
                .collect(),
        };

        app.init_controller_window();
        app.rebuild_docks();
        app.tray_proxy.start();
        app.window_tracker.start_hooks();
        app.window_tracker.refresh_now(&app.cfg);
        app.items = app.window_tracker.build_combined_items(&app.cfg);
        app.fullscreen.evaluate(&app.cfg);
        app.apply_fullscreen_visibility();
        app.apply_native_taskbar_and_work_area();
        app.render_all_docks();
        app.start_pin_watcher_thread();

        win32::trim_working_set();
        Ok(app)
    }

    fn start_pin_watcher_thread(&self) {
        // 1. Watch Windows' authoritative Taskband registry key (catches EVERY "Pin to taskbar" /
        //    "Unpin from taskbar" action in Windows — BOTH Win32 apps AND Microsoft Store/UWP apps!)
        std::thread::spawn(move || {
            let subkey = to_wide("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Taskband");
            unsafe {
                let mut hkey = HKEY::default();
                if RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(subkey.as_ptr()),
                    0,
                    KEY_NOTIFY,
                    &mut hkey,
                )
                .is_err()
                {
                    return;
                }
                loop {
                    let res = RegNotifyChangeKeyValue(
                        hkey,
                        false,
                        REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_CHANGE_NAME,
                        None,
                        false,
                    );
                    if res.is_ok() {
                        // Wait for Explorer to finish flushing Favorites + .lnk before syncing
                        std::thread::sleep(std::time::Duration::from_millis(400));
                        PIN_FOLDER_DIRTY.store(true, Ordering::Relaxed);
                        std::thread::sleep(std::time::Duration::from_millis(700));
                        PIN_FOLDER_DIRTY.store(true, Ordering::Relaxed);
                    } else {
                        break;
                    }
                }
                let _ = RegCloseKey(hkey);
            }
        });

        // 2. Also watch User Pinned\TaskBar folder for direct .lnk changes
        let dir = config::windows_pinned_folder();
        if !dir.exists() {
            return;
        }
        std::thread::spawn(move || {
            let wide = to_wide(&dir.to_string_lossy());
            unsafe {
                let Ok(handle) = FindFirstChangeNotificationW(
                    PCWSTR(wide.as_ptr()),
                    false,
                    FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE,
                ) else {
                    return;
                };
                if handle.is_invalid() {
                    return;
                }
                loop {
                    let wait = WaitForSingleObject(handle, u32::MAX);
                    if wait.0 == 0 {
                        // Debounce BEFORE marking dirty so Explorer finishes writing the .lnk file
                        std::thread::sleep(std::time::Duration::from_millis(350));
                        PIN_FOLDER_DIRTY.store(true, Ordering::Relaxed);
                        std::thread::sleep(std::time::Duration::from_millis(650));
                        PIN_FOLDER_DIRTY.store(true, Ordering::Relaxed);
                        if FindNextChangeNotification(handle).is_err() {
                            break;
                        }
                    } else {
                        break;
                    }
                }
                let _ = FindCloseChangeNotification(handle);
            }
        });
    }

    fn init_controller_window(&self) {
        if self.controller_hwnd.is_invalid() {
            return;
        }
        unsafe {
            let _ = RegisterShellHookWindow(self.controller_hwnd);
            let _ = RegisterHotKey(
                self.controller_hwnd,
                HK_TOGGLE_BAR,
                HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_ALT.0),
                'B' as u32,
            );
            let _ = RegisterHotKey(
                self.controller_hwnd,
                HK_OPEN_SETTINGS,
                HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_ALT.0),
                'N' as u32,
            );
            let _ = RegisterHotKey(
                self.controller_hwnd,
                HK_EXIT_RESTORE,
                HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_ALT.0 | MOD_SHIFT.0),
                'T' as u32,
            );
            self.sync_spotlight_hotkey();
            let _ = SetTimer(self.controller_hwnd, TIMER_FAST, 120, None);
            let _ = SetTimer(self.controller_hwnd, TIMER_SLOW, 1000, None);
        }
    }

    /// Bulletproof recovery after GPU driver updates (NVIDIA/AMD/Intel), Win+Ctrl+Shift+B, TDR,
    /// display hotplug, or DWM/Explorer restarts. Tears down stale GPU surfaces, recreates GfxContext
    /// on the fresh adapter, rebuilds all docks, and re-applies native taskbar hiding once docks are live.
    fn recover_gpu_and_rebuild(&mut self, force_recreate_gfx: bool) {
        let need_gfx =
            force_recreate_gfx || self.gfx.is_device_lost() || surface::take_device_lost();
        let was_settings_open = !self.settings.hwnd.is_invalid();

        self.set_anim_timer(false);
        self.set_eq_timer(false);
        self.genie.stop();
        self.flyout.destroy_immediately();
        self.context_menu.destroy_immediately();
        self.preview.destroy_immediately();
        self.spotlight.destroy_immediately();
        self.settings.close_immediately();
        self.drag = None;
        self.docks.clear();
        self.primary_hwnd = HWND::default();

        if need_gfx {
            match GfxContext::new() {
                Ok(fresh) => {
                    self.gfx = fresh;
                }
                Err(_) => {
                    // Driver is still mid-reinstall; TIMER_SLOW on controller_hwnd will retry in 1s.
                    return;
                }
            }
        }

        self.rebuild_docks();
        if self.docks.is_empty() {
            // Monitor/GPU still resetting; TIMER_SLOW will retry automatically in 1s.
            return;
        }

        self.fullscreen.evaluate(&self.cfg);
        self.apply_fullscreen_visibility();
        self.apply_native_taskbar_and_work_area();
        self.window_tracker.refresh_now(&self.cfg);
        self.items = self.window_tracker.build_combined_items(&self.cfg);
        self.render_all_docks();
        if was_settings_open {
            self.settings.open(&self.gfx, &self.cfg);
        }
        self.ensure_anim_timer();
    }

    fn rebuild_docks(&mut self) {
        self.set_anim_timer(false);
        self.set_eq_timer(false);
        self.docks.clear();
        self.primary_hwnd = HWND::default();

        let all_mons = win32::enumerate_monitors();
        let target_mons: Vec<_> = if self.cfg.show_on_all_monitors {
            all_mons
        } else {
            let chosen = all_mons
                .iter()
                .find(|m| {
                    if self.cfg.target_monitor_device.eq_ignore_ascii_case("Primary") {
                        m.is_primary
                    } else {
                        m.device_name.eq_ignore_ascii_case(&self.cfg.target_monitor_device)
                    }
                })
                .cloned()
                .or_else(|| all_mons.into_iter().next());
            chosen.into_iter().collect()
        };

        for mon in target_mons {
            if let Some(dock) = DockWindow::new(&self.gfx, mon, &self.cfg) {
                if self.primary_hwnd.is_invalid() || dock.monitor.is_primary {
                    self.primary_hwnd = dock.hwnd;
                }
                self.docks.push(dock);
            }
        }
    }

    fn apply_native_taskbar_and_work_area(&mut self) {
        if self.docks.is_empty() {
            return;
        }
        let covered: Vec<String> = self.docks.iter().map(|d| d.monitor.device_name.clone()).collect();
        // Always keep Windows taskbar hidden while NovaBar is active
        self.native_taskbar.set_native_taskbar_hidden(true, &covered);

        let primary_dock = self.docks.iter().find(|d| d.monitor.is_primary);
        let primary_scale = primary_dock.map(|d| d.monitor.dpi_scale).unwrap_or(1.0);
        let primary_fs = primary_dock
            .map(|d| self.fullscreen.is_monitor_fullscreen(&d.monitor.device_name))
            .unwrap_or(false);
        let reserve = self.cfg.reserve_screen_space
            && !self.cfg.auto_hide
            && !self.manual_hidden
            && !primary_fs;
        let v_margin = if self.cfg.width_mode == BarWidthMode::FullWidth {
            0.0
        } else {
            self.cfg.vertical_margin
        };
        let reserve_px = ((self.cfg.bar_height + v_margin) * primary_scale as f64).round() as i32;
        self.native_taskbar
            .update_primary_work_area(reserve, self.cfg.position, reserve_px);
    }

    fn apply_fullscreen_visibility(&mut self) {
        let mut any_newly_hidden = false;
        let mut all_hidden = !self.docks.is_empty();
        for d in &mut self.docks {
            let hide = self.manual_hidden || self.fullscreen.is_monitor_fullscreen(&d.monitor.device_name);
            if hide && !d.hidden_by_rule {
                any_newly_hidden = true;
            }
            d.set_hidden_by_rule(hide);
            if !hide {
                all_hidden = false;
            }
        }

        if any_newly_hidden {
            self.flyout.destroy_immediately();
            self.context_menu.destroy_immediately();
            self.preview.destroy_immediately();
            self.spotlight.destroy_immediately();
        }

        // Automatically pause background status polling if all docks are hidden behind fullscreen
        if all_hidden != self.all_hidden_idle {
            self.all_hidden_idle = all_hidden;
            WORKER_PAUSED.store(all_hidden, Ordering::Relaxed);
            self.native_taskbar.set_paused(all_hidden);
            self.window_tracker.paused = all_hidden;
            if !all_hidden {
                self.window_tracker.refresh_now(&self.cfg);
                self.items = self.window_tracker.build_combined_items(&self.cfg);
                self.render_all_docks();
            }
        }
    }

    fn sync_from_bg_status(&mut self) -> bool {
        let Ok(g) = self.bg_status.try_lock() else {
            return false;
        };
        let changed = g.volume_percent != self.volume_percent
            || g.is_muted != self.is_muted
            || g.network.glyph != self.network.glyph
            || g.network.is_online != self.network.is_online
            || g.battery.percent != self.battery.percent
            || g.battery.has_battery != self.battery.has_battery;
        if changed {
            self.volume_percent = g.volume_percent;
            self.is_muted = g.is_muted;
            self.volume_glyph = volume_glyph_for(g.volume_percent, g.is_muted);
            self.network = g.network.clone();
            self.battery = g.battery.clone();
        }
        changed
    }

    fn status_snapshot(&self) -> DockStatusSnapshot {
        DockStatusSnapshot {
            volume_percent: self.volume_percent,
            is_muted: self.is_muted,
            volume_glyph: self.volume_glyph,
            network: self.network.clone(),
            battery: self.battery.clone(),
            media: self.media_ctrl.snapshot(),
        }
    }

    fn flyout_data(&self) -> FlyoutData {
        FlyoutData {
            volume_percent: self.volume_percent,
            is_muted: self.is_muted,
            volume_glyph: self.volume_glyph,
            brightness_percent: self.brightness_percent,
            brightness_supported: self.brightness_supported,
            is_dark_mode: self.is_dark_mode,
            is_keep_awake: self.is_keep_awake,
            radios: self.radios.lock().map(|g| g.clone()).unwrap_or_default(),
            network: self.network.clone(),
            media: self.media_ctrl.snapshot(),
            metrics: self.metrics.clone(),
            output_devices: self.output_devices.clone(),
            input_devices: self.input_devices.clone(),
            app_sessions: self.app_sessions.clone(),
            tray_apps: self.tray_apps.clone(),
        }
    }

    fn has_any_flyout_open(&self) -> bool {
        self.flyout.is_open()
            || self.context_menu.is_visible_or_animating()
            || self.preview.is_visible_or_animating()
            || self.drag.is_some()
    }

    fn render_all_docks(&mut self) {
        let status = self.status_snapshot();
        for dock in &mut self.docks {
            let dv = self.drag.as_ref().and_then(|dr| {
                if dr.is_dragging && dr.dock_hwnd == dock.hwnd {
                    Some(DragVisual {
                        item_idx: dr.item_idx,
                        cursor_x_dip: dr.cur_x_px as f32 / dock.monitor.dpi_scale,
                    })
                } else {
                    None
                }
            });
            dock.update_geometry_and_render(&self.gfx, &self.cfg, &self.items, &status, dv);
        }
    }

    /// Enables 1ms high-resolution multimedia timer + 8ms (~120 FPS) tick ONLY during active animations!
    /// Immediately releases `timeEndPeriod(1)` when idle -> 0.00% idle CPU & buttery 120 FPS animations!
    fn set_anim_timer(&mut self, enable: bool) {
        if enable == self.anim_timer_active {
            return;
        }
        if enable {
            if !self.controller_hwnd.is_invalid() {
                unsafe {
                    if !self.high_res_timer_on {
                        timeBeginPeriod(1);
                        self.high_res_timer_on = true;
                    }
                    let _ = SetTimer(self.controller_hwnd, TIMER_ANIM, 8, None);
                }
                self.anim_timer_active = true;
            }
        } else {
            unsafe {
                if !self.controller_hwnd.is_invalid() {
                    let _ = KillTimer(self.controller_hwnd, TIMER_ANIM);
                }
                if self.high_res_timer_on {
                    timeEndPeriod(1);
                    self.high_res_timer_on = false;
                }
            }
            self.anim_timer_active = false;
        }
    }

    fn set_eq_timer(&mut self, enable: bool) {
        if enable == self.eq_timer_active {
            return;
        }
        if enable {
            if !self.controller_hwnd.is_invalid() {
                unsafe {
                    let _ = SetTimer(self.controller_hwnd, TIMER_EQ, 36, None);
                }
                self.last_eq_tick = std::time::Instant::now();
                self.eq_timer_active = true;
            }
        } else {
            if !self.controller_hwnd.is_invalid() {
                unsafe {
                    let _ = KillTimer(self.controller_hwnd, TIMER_EQ);
                }
            }
            self.eq_timer_active = false;
        }
    }

    fn ensure_anim_timer(&mut self) {
        let needed = self.genie.is_animating()
            || self.context_menu.needs_animation()
            || self.flyout.needs_animation()
            || self.preview.needs_animation()
            || self.spotlight.needs_animation()
            || self.settings.needs_animation(&self.cfg)
            || self.docks.iter().any(|d| d.needs_animation(&self.items));
        self.set_anim_timer(needed);

        let eq_needed = !self.all_hidden_idle
            && self.cfg.show_floating_media_panel
            && self.docks.iter().any(|d| !d.hidden_by_rule && d.reveal_progress > 0.05)
            && (self.media_ctrl.snapshot().is_playing
                || self.docks.iter().any(|d| d.eq_level > 0.01));
        self.set_eq_timer(eq_needed);
    }

    fn sync_spotlight_hotkey(&self) {
        if self.controller_hwnd.is_invalid() {
            return;
        }
        unsafe {
            let _ = UnregisterHotKey(self.controller_hwnd, HK_SPOTLIGHT);
            if self.cfg.enable_spotlight {
                let ok = RegisterHotKey(
                    self.controller_hwnd,
                    HK_SPOTLIGHT,
                    HOT_KEY_MODIFIERS(MOD_WIN.0 | MOD_ALT.0 | MOD_NOREPEAT.0),
                    0x20,
                )
                .is_ok();
                if !ok {
                    let _ = RegisterHotKey(
                        self.controller_hwnd,
                        HK_SPOTLIGHT,
                        HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_ALT.0 | MOD_NOREPEAT.0),
                        'K' as u32,
                    );
                }
            }
        }
    }

    fn save_config_and_apply(&mut self, rebuild_monitors: bool) {
        self.cfg.hide_native_taskbar = true;
        if self.last_startup_reg != self.cfg.run_at_startup {
            let flag = self.cfg.run_at_startup;
            std::thread::spawn(move || config::apply_startup_registry(flag));
            self.last_startup_reg = flag;
        }
        let _ = config::save_config(&self.cfg);
        if rebuild_monitors {
            self.rebuild_docks();
        } else {
            self.sync_spotlight_hotkey();
        }
        if !self.cfg.enable_window_previews {
            self.preview.destroy_immediately();
        }
        if !self.cfg.enable_spotlight {
            self.spotlight.destroy_immediately();
        }
        self.items = self.window_tracker.build_combined_items(&self.cfg);
        self.fullscreen.evaluate(&self.cfg);
        self.apply_fullscreen_visibility();
        self.apply_native_taskbar_and_work_area();
        self.render_all_docks();
        if self.flyout.is_open() {
            let data = self.flyout_data();
            self.flyout.sync_window_size(&self.cfg, &data);
            self.flyout.render(&self.gfx, &self.cfg, &data);
        }
        self.ensure_anim_timer();
    }

    fn toggle_flyout(&mut self, kind: FlyoutKind, anchor_x: i32, anchor_y: i32) {
        if self.flyout.is_kind_open(kind) {
            self.flyout.begin_close();
            self.ensure_anim_timer();
            return;
        }
        if self.flyout.was_just_closed(kind) {
            return;
        }
        self.context_menu.destroy_immediately();
        self.preview.destroy_immediately();
        self.spotlight.destroy_immediately();

        match kind {
            FlyoutKind::ControlCenter => {
                radios::refresh_radios_async(Arc::clone(&self.radios));
                self.media_ctrl.refresh_async();
                self.is_dark_mode = radios::is_windows_dark_mode();
                self.metrics = self.cpu_sampler.sample();
                if let Some(b) = brightness::try_get_brightness(self.primary_hwnd) {
                    self.brightness_supported = true;
                    self.brightness_percent = b;
                }
            }
            FlyoutKind::Volume => {
                let (v, m) = audio::get_master_volume();
                self.volume_percent = v;
                self.is_muted = m;
                self.volume_glyph = volume_glyph_for(v, m);
                self.output_devices = audio::get_audio_devices(false);
                self.input_devices = audio::get_audio_devices(true);
                self.app_sessions = audio::get_app_audio_sessions();
            }
            FlyoutKind::Network => {
                self.network = radios::query_network_info();
                radios::refresh_radios_async(Arc::clone(&self.radios));
            }
            FlyoutKind::Tray => {
                self.tray_apps = self.tray_proxy.get_running_tray_apps();
            }
            FlyoutKind::Calendar => {}
        }

        let data = self.flyout_data();
        self.flyout.open(&self.gfx, &self.cfg, kind, anchor_x, anchor_y, &data);
        self.ensure_anim_timer();
    }

    fn handle_cli_args(&mut self) {
        let anchor = self
            .docks
            .first()
            .map(|d| {
                let b = d.monitor.bounds;
                ((b.left + b.right) / 2, b.bottom - 58)
            })
            .unwrap_or((960, 1020));

        let args: Vec<String> = std::env::args().skip(1).collect();
        for (idx, arg) in args.iter().enumerate() {
            match arg.as_str() {
                "--force-reveal" => {
                    self.cfg.auto_hide = false;
                    self.cfg.hide_on_fullscreen = false;
                    for d in &mut self.docks {
                        d.set_hidden_by_rule(false);
                        d.reveal_progress = 1.0;
                        d.target_revealed = true;
                    }
                    self.render_all_docks();
                }
                "--settings-tab" => {
                    if let Some(t) = args.get(idx + 1) {
                        use crate::ui::settings::SettingsTab;
                        let tab = match t.as_str() {
                            "1" => SettingsTab::Appearance,
                            "2" => SettingsTab::ControlCenter,
                            "3" => SettingsTab::System,
                            _ => SettingsTab::General,
                        };
                        self.settings.set_tab(tab);
                    }
                }
                "--open-settings" => {
                    self.settings.open(&self.gfx, &self.cfg);
                    self.ensure_anim_timer();
                }
                "--open-control-center" => self.toggle_flyout(FlyoutKind::ControlCenter, anchor.0, anchor.1),
                "--open-volume" => self.toggle_flyout(FlyoutKind::Volume, anchor.0, anchor.1),
                "--open-network" => self.toggle_flyout(FlyoutKind::Network, anchor.0, anchor.1),
                "--open-calendar" => self.toggle_flyout(FlyoutKind::Calendar, anchor.0, anchor.1),
                "--open-tray" => self.toggle_flyout(FlyoutKind::Tray, anchor.0, anchor.1),
                _ => {}
            }
        }
    }

    fn on_timer_anim(&mut self) {
        if self.genie.is_animating() {
            self.genie.tick();
        }
        if self.context_menu.is_visible_or_animating() {
            self.context_menu.tick_and_render(&self.gfx, &self.cfg);
        }
        if !self.flyout.hwnd.is_invalid() {
            let data = self.flyout_data();
            self.flyout.tick_and_render(&self.gfx, &self.cfg, &data);
        }
        if self.preview.is_visible_or_animating() {
            self.preview.tick_and_render(&self.gfx, &self.cfg);
        }
        if self.spotlight.is_visible_or_animating() {
            self.spotlight.tick_and_render(&self.gfx, &self.cfg);
        }
        if !self.settings.hwnd.is_invalid() && self.settings.needs_animation(&self.cfg) {
            self.settings.tick_and_render(&self.gfx, &self.cfg);
        }
        let any_open = self.has_any_flyout_open();
        let is_dragging = self.drag.is_some();
        let mut dock_changed = false;
        for d in &mut self.docks {
            if d.update_auto_hide(&self.cfg, any_open) {
                dock_changed = true;
            }
            if d.step_micro_animations(&self.items, is_dragging) {
                dock_changed = true;
            }
        }
        if dock_changed {
            self.render_all_docks();
        }
        self.ensure_anim_timer();
    }

    fn on_timer_eq(&mut self) {
        if self.all_hidden_idle || !self.cfg.show_floating_media_panel {
            self.set_eq_timer(false);
            return;
        }
        let now = std::time::Instant::now();
        let dt = now.duration_since(self.last_eq_tick).as_secs_f32().clamp(0.005, 0.08);
        self.last_eq_tick = now;
        let playing = self.media_ctrl.snapshot().is_playing;
        let mut any_moved = false;
        for d in &mut self.docks {
            if d.step_media_equalizer(playing, dt) {
                any_moved = true;
            }
        }
        if any_moved {
            self.render_all_docks();
        } else {
            self.set_eq_timer(false);
        }
    }

    fn update_hover_preview(&mut self) {
        if !self.cfg.enable_window_previews
            || self.all_hidden_idle
            || self.flyout.is_open()
            || self.context_menu.is_visible_or_animating()
            || self.spotlight.is_visible_or_animating()
            || self.drag.is_some()
        {
            self.preview.clear_pending();
            if self.preview.is_open() {
                self.preview.begin_close();
            }
            return;
        }

        // Check if any dock is currently hovering a running TaskItem
        let mut hovered_running: Option<(String, usize, (i32, i32))> = None;
        for d in &self.docks {
            if let Some(DockAction::TaskItem(idx)) = d.hover_action {
                if let Some(it) = self.items.get(idx) {
                    if it.is_running && !it.windows.is_empty() {
                        if let Some(hit) = d.hit_regions.iter().find(|h| h.action == DockAction::TaskItem(idx)) {
                            let anchor = d.dip_rect_to_anchor_px(hit.rect, &self.cfg);
                            hovered_running = Some((it.key.clone(), idx, anchor));
                            break;
                        }
                    }
                }
            }
        }

        if let Some((key, idx, anchor)) = hovered_running {
            self.preview.leave_since = None;
            if self.preview.is_open() {
                if self.preview.item_key.as_deref() != Some(key.as_str()) {
                    // Instant switch when gliding between running dock icons!
                    if let Some(it) = self.items.get(idx) {
                        self.preview.open(&self.gfx, &self.cfg, key, &it.windows, anchor.0, anchor.1);
                    }
                }
            } else {
                self.preview.set_pending(key.clone(), anchor);
                if let Some(since) = self.preview.pending_since {
                    if since.elapsed().as_millis() >= 280 {
                        if let Some(it) = self.items.get(idx) {
                            let a = self.preview.pending_anchor_px;
                            self.preview.open(&self.gfx, &self.cfg, key, &it.windows, a.0, a.1);
                            self.preview.clear_pending();
                        }
                    }
                }
            }
        } else {
            self.preview.clear_pending();
            if self.preview.is_open() {
                let pt = win32::get_cursor_pos();
                if self.preview.contains_screen_pt(pt) {
                    self.preview.leave_since = None;
                } else {
                    let since = *self.preview.leave_since.get_or_insert_with(std::time::Instant::now);
                    if since.elapsed().as_millis() >= 220 {
                        self.preview.begin_close();
                    }
                }
            }
        }
    }

    fn on_timer_fast(&mut self) {
        self.fast_tick_count += 1;

        // Instant GPU device-lost recovery (<120ms) if Present/EndDraw/Commit hit DXGI_ERROR_DEVICE_REMOVED
        if surface::take_device_lost() {
            self.recover_gpu_and_rebuild(true);
            return;
        }
        if self.docks.is_empty() {
            return;
        }

        // Instant fullscreen reaction happens via WindowTrackerService::take_dirty() below;
        // 600ms backstop catches borderless window resize transitions with near-zero idle CPU!
        if self.fast_tick_count % 5 == 0 {
            if self.fullscreen.evaluate(&self.cfg) {
                self.apply_fullscreen_visibility();
                self.apply_native_taskbar_and_work_area();
            }
        }

        if !self.all_hidden_idle {
            self.native_taskbar.enforce_hidden_if_needed();
        }

        if PIN_FOLDER_DIRTY.swap(false, Ordering::Relaxed) {
            if config::sync_windows_pinned_apps_live(&mut self.cfg, &mut self.last_windows_pin_keys) {
                let _ = config::save_config(&self.cfg);
                self.items = self.window_tracker.build_combined_items(&self.cfg);
                self.render_all_docks();
            }
        }

        let mut need_dock_redraw = false;
        if !self.all_hidden_idle && WindowTrackerService::take_dirty() {
            // Also re-check fullscreen instantaneously on window activation / foreground switch!
            if self.fullscreen.evaluate(&self.cfg) {
                self.apply_fullscreen_visibility();
                self.apply_native_taskbar_and_work_area();
            }
            self.window_tracker.refresh_now(&self.cfg);
            self.items = self.window_tracker.build_combined_items(&self.cfg);
            need_dock_redraw = true;
        }

        if !self.all_hidden_idle {
            let any_open = self.has_any_flyout_open();
            let is_dragging = self.drag.is_some();
            for d in &mut self.docks {
                if d.verify_cursor_still_inside(is_dragging) {
                    need_dock_redraw = true;
                }
                if d.update_auto_hide(&self.cfg, any_open) {
                    need_dock_redraw = true;
                }
            }
        }

        if need_dock_redraw {
            self.render_all_docks();
        }
        self.update_hover_preview();
        self.ensure_anim_timer();
    }

    fn on_timer_slow(&mut self) {
        self.slow_tick_count += 1;

        // Self-healing GPU / display-driver recovery (checks even while fullscreen or docks empty!)
        if self.docks.is_empty() || surface::take_device_lost() || self.gfx.is_device_lost() {
            self.recover_gpu_and_rebuild(true);
            if self.docks.is_empty() {
                return;
            }
        }

        if self.slow_tick_count == 3 {
            win32::trim_working_set();
        }
        if self.slow_tick_count == 6 {
            self.tray_proxy.rebroadcast_taskbar_created();
        }

        if self.all_hidden_idle {
            return;
        }

        // Pull background worker thread values with ZERO UI-thread blocking!
        let status_changed = self.sync_from_bg_status();

        // Media sync every 3s (async background thread)
        if self.slow_tick_count % 3 == 0
            && (self.cfg.show_floating_media_panel || self.flyout.is_kind_open(FlyoutKind::ControlCenter))
        {
            self.media_ctrl.refresh_async();
        }

        // Safety window sync every 15s
        if self.slow_tick_count % 15 == 0 {
            self.window_tracker.refresh_now(&self.cfg);
            self.items = self.window_tracker.build_combined_items(&self.cfg);
        }

        // Update Calendar stopwatch/pomodoro or ControlCenter CPU/RAM when open
        let timer_ticked = self.flyout.tick_timer();
        if self.flyout.is_kind_open(FlyoutKind::ControlCenter) {
            self.metrics = self.cpu_sampler.sample();
            let data = self.flyout_data();
            self.flyout.render(&self.gfx, &self.cfg, &data);
        } else if self.flyout.is_kind_open(FlyoutKind::Calendar) || timer_ticked {
            let data = self.flyout_data();
            self.flyout.render(&self.gfx, &self.cfg, &data);
        } else if status_changed && self.flyout.is_open() {
            let data = self.flyout_data();
            self.flyout.render(&self.gfx, &self.cfg, &data);
        }

        // Refresh dock clock & status (only redraw visible non-hidden docks!)
        let any_revealed = self.docks.iter().any(|d| !d.hidden_by_rule && d.reveal_progress > 0.02);
        if any_revealed || status_changed {
            self.render_all_docks();
        }
        self.ensure_anim_timer();
    }

    fn on_dock_drop_files(&mut self, dock_hwnd: HWND, hdrop: HDROP) {
        let mut drop_pt = POINT::default();
        let mut paths: Vec<PathBuf> = Vec::new();
        unsafe {
            let _ = DragQueryPoint(hdrop, &mut drop_pt);
            let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
            for i in 0..count {
                let needed = DragQueryFileW(hdrop, i, None);
                if needed > 0 {
                    let mut buf = vec![0u16; needed as usize + 1];
                    let got = DragQueryFileW(hdrop, i, Some(&mut buf));
                    if got > 0 {
                        let s = String::from_utf16_lossy(&buf[..got as usize]);
                        if !s.trim().is_empty() {
                            paths.push(PathBuf::from(s));
                        }
                    }
                }
            }
            DragFinish(hdrop);
        }
        if paths.is_empty() {
            return;
        }

        // Determine drop slot on the dock for natural left-to-right insertion
        let (scale, drop_hit, drop_slot_idx) = if let Some(d) = self.docks.iter().find(|d| d.hwnd == dock_hwnd) {
            let sc = d.monitor.dpi_scale;
            let hit = d.hit_test_px(drop_pt.x, drop_pt.y).map(|(a, _)| a);
            let cur_x_dip = drop_pt.x as f32 / sc;
            let mut slot = self.items.len();
            for hr in &d.hit_regions {
                if let DockAction::TaskItem(idx) = hr.action {
                    let mid = hr.rect.x + hr.rect.w * 0.5;
                    if cur_x_dip < mid {
                        slot = idx;
                        break;
                    }
                }
            }
            (sc, hit, slot)
        } else {
            (1.0, None, self.items.len())
        };
        let _ = scale;

        let mut pinned_any = false;
        let mut insert_at = drop_slot_idx;

        for p in paths {
            if let Some(entry) = config::resolve_dropped_path(&p) {
                let new_key =
                    config::canonical_pin_key(&entry.executable_path, &entry.arguments, &entry.name);
                if let Some(existing) = self.cfg.pinned_apps.iter_mut().find(|pin| {
                    config::canonical_pin_key(&pin.executable_path, &pin.arguments, &pin.name)
                        == new_key
                }) {
                    existing.name = entry.name;
                    existing.executable_path = entry.executable_path;
                    existing.arguments = entry.arguments;
                    existing.working_directory = entry.working_directory;
                } else {
                    self.cfg.pinned_apps.push(entry);
                }

                // Place at the exact dropped slot in custom_item_order
                let mut order: Vec<String> = self.items.iter().map(|it| it.key.clone()).collect();
                order.retain(|k| !k.eq_ignore_ascii_case(&new_key));
                let pos = insert_at.min(order.len());
                order.insert(pos, new_key);
                insert_at = pos + 1;
                self.cfg.custom_item_order = order;
                pinned_any = true;
            } else if let Some(DockAction::TaskItem(idx)) = drop_hit {
                // Dropping a regular file directly on an app icon opens it with that app
                if let Some(it) = self.items.get(idx) {
                    if !it.executable_path.is_empty() {
                        let arg = format!("\"{}\"", p.to_string_lossy());
                        win32::shell_execute(&it.executable_path, &arg, &it.working_directory);
                    }
                }
            }
        }

        if pinned_any {
            let _ = config::save_config(&self.cfg);
            self.items = self.window_tracker.build_combined_items(&self.cfg);
            self.render_all_docks();
            self.ensure_anim_timer();
        }
    }

    fn on_dock_mouse_down_left(&mut self, dock_hwnd: HWND, x_px: i32, y_px: i32) {
        let Some(dock_idx) = self.docks.iter().position(|d| d.hwnd == dock_hwnd) else {
            return;
        };
        if let Some((DockAction::TaskItem(idx), _)) = self.docks[dock_idx].hit_test_px(x_px, y_px) {
            self.drag = Some(DockDragState {
                dock_hwnd,
                item_idx: idx,
                start_x_px: x_px,
                cur_x_px: x_px,
                is_dragging: false,
                reordered: false,
            });
            unsafe {
                let _ = SetCapture(dock_hwnd);
            }
            return;
        }
        self.on_dock_click(dock_hwnd, x_px, y_px, 0);
    }

    fn on_dock_drag_move(&mut self, dock_hwnd: HWND, x_px: i32) -> bool {
        let Some(mut dr) = self.drag.take() else {
            return false;
        };
        if dr.dock_hwnd != dock_hwnd {
            self.drag = Some(dr);
            return false;
        }
        let Some(dock) = self.docks.iter().find(|d| d.hwnd == dock_hwnd) else {
            return false;
        };
        let scale = dock.monitor.dpi_scale;
        dr.cur_x_px = x_px;
        if !dr.is_dragging && (x_px - dr.start_x_px).abs() >= (6.0 * scale).round() as i32 {
            dr.is_dragging = true;
            self.flyout.destroy_immediately();
            self.context_menu.destroy_immediately();
            self.preview.destroy_immediately();
        }

        if dr.is_dragging {
            let cur_x_dip = x_px as f32 / scale;
            let mut target_idx = dr.item_idx;
            for hit in &dock.hit_regions {
                if let DockAction::TaskItem(idx) = hit.action {
                    let mid = hit.rect.x + hit.rect.w * 0.5;
                    if idx < dr.item_idx && cur_x_dip < mid {
                        target_idx = idx;
                        break;
                    }
                    if idx > dr.item_idx && cur_x_dip > mid {
                        target_idx = idx;
                    }
                }
            }

            if target_idx != dr.item_idx && dr.item_idx < self.items.len() && target_idx < self.items.len() {
                let moved = self.items.remove(dr.item_idx);
                self.items.insert(target_idx, moved);
                dr.item_idx = target_idx;
                dr.reordered = true;

                self.cfg.custom_item_order = self.items.iter().map(|it| it.key.clone()).collect();
                let order_keys: Vec<String> = self.cfg.custom_item_order.clone();
                self.cfg.pinned_apps.sort_by_key(|p| {
                    let k = crate::services::window_tracker::app_key_from_path(&p.executable_path, &p.name);
                    order_keys
                        .iter()
                        .position(|ok| ok.eq_ignore_ascii_case(&k))
                        .unwrap_or(usize::MAX)
                });
            }
            self.drag = Some(dr);
            self.render_all_docks();
            return true;
        }

        self.drag = Some(dr);
        true
    }

    fn on_dock_mouse_up_left(&mut self, dock_hwnd: HWND, x_px: i32, y_px: i32, canceled: bool) {
        let Some(dr) = self.drag.take() else {
            return;
        };
        unsafe {
            let _ = ReleaseCapture();
        }

        if dr.is_dragging {
            if dr.reordered {
                let _ = config::save_config(&self.cfg);
            }
            self.render_all_docks();
        } else if !canceled {
            self.on_dock_click(dock_hwnd, x_px, y_px, 0);
        }
    }

    fn on_dock_click(&mut self, dock_hwnd: HWND, x_px: i32, y_px: i32, button: u8) {
        let Some(dock_idx) = self.docks.iter().position(|d| d.hwnd == dock_hwnd) else {
            return;
        };
        let hit = self.docks[dock_idx].hit_test_px(x_px, y_px);

        if button == 2 && hit.is_none() {
            let tr = self.cfg.is_tr();
            let pt = win32::get_cursor_pos();
            let items = vec![
                ContextMenuItem::item(t(tr, "NovaBar Settings", "NovaBar Ayarları"), "\u{E713}", ContextMenuAction::OpenSettings),
                ContextMenuItem::item(
                    if self.cfg.auto_hide {
                        t(tr, "Disable Auto-Hide", "Otomatik Gizlemeyi Kapat")
                    } else {
                        t(tr, "Enable Auto-Hide", "Otomatik Gizlemeyi Aç")
                    },
                    "\u{E70D}",
                    ContextMenuAction::ToggleAutoHide,
                ),
                ContextMenuItem::separator(),
                ContextMenuItem::danger(t(tr, "Exit NovaBar", "NovaBar'dan Çık"), "\u{E7E8}", ContextMenuAction::ExitApp),
            ];
            self.context_menu.open(&self.gfx, &self.cfg, pt.x, pt.y, items);
            self.ensure_anim_timer();
            return;
        }

        let Some((act, rect)) = hit else { return };
        let (anchor_x, anchor_y) = self.docks[dock_idx].dip_rect_to_anchor_px(rect, &self.cfg);

        match act {
            DockAction::Start => {
                if button == 0 {
                    win32::trigger_start_menu();
                }
            }
            DockAction::ShowDesktop => {
                if button == 0 {
                    win32::trigger_show_desktop();
                }
            }
            DockAction::Settings => {
                if button == 0 {
                    self.flyout.destroy_immediately();
                    self.settings.open(&self.gfx, &self.cfg);
                    self.ensure_anim_timer();
                }
            }
            DockAction::SystemTray => {
                if button == 0 {
                    self.toggle_flyout(FlyoutKind::Tray, anchor_x, anchor_y);
                }
            }
            DockAction::Volume => {
                if button == 0 {
                    self.toggle_flyout(FlyoutKind::Volume, anchor_x, anchor_y);
                } else if button == 1 {
                    audio::toggle_mute();
                    let (v, m) = audio::get_master_volume();
                    self.volume_percent = v;
                    self.is_muted = m;
                    self.volume_glyph = volume_glyph_for(v, m);
                    self.render_all_docks();
                }
            }
            DockAction::Network => {
                if button == 0 {
                    self.toggle_flyout(FlyoutKind::Network, anchor_x, anchor_y);
                }
            }
            DockAction::Battery | DockAction::ControlCenter => {
                if button == 0 {
                    self.toggle_flyout(FlyoutKind::ControlCenter, anchor_x, anchor_y);
                }
            }
            DockAction::Clock => {
                if button == 0 {
                    self.toggle_flyout(FlyoutKind::Calendar, anchor_x, anchor_y);
                }
            }
            DockAction::MediaPrev => {
                if button == 0 { self.media_ctrl.previous(); }
            }
            DockAction::MediaPlayPause => {
                if button == 0 { self.media_ctrl.play_pause(); }
            }
            DockAction::MediaNext => {
                if button == 0 { self.media_ctrl.next(); }
            }
            DockAction::TaskItem(idx) => {
                self.preview.destroy_immediately();
                let Some(item) = self.items.get(idx).cloned() else { return };
                if button == 0 {
                    let active_win = item
                        .windows
                        .iter()
                        .find(|w| WindowTrackerService::is_window_currently_foreground(w.hwnd))
                        .map(|w| w.hwnd);
                    if let Some(fg_hwnd) = active_win {
                        self.genie.play_minimize(&self.cfg, fg_hwnd);
                        WindowTrackerService::mark_dirty();
                        self.ensure_anim_timer();
                    } else if let Some(hwnd) = item.primary_hwnd() {
                        if win32::is_minimized(hwnd) {
                            self.genie.play_restore(&self.cfg, hwnd);
                        } else {
                            self.genie.play_switch(&self.cfg, hwnd);
                        }
                        WindowTrackerService::set_last_external_fg(hwnd);
                        WindowTrackerService::mark_dirty();
                        self.ensure_anim_timer();
                    } else if !item.executable_path.is_empty() {
                        win32::shell_execute(&item.executable_path, &item.arguments, &item.working_directory);
                    }
                } else if button == 1 && self.cfg.middle_click_opens_new_instance {
                    win32::shell_execute(&item.executable_path, &item.arguments, &item.working_directory);
                } else if button == 2 {
                    let tr = self.cfg.is_tr();
                    self.flyout.destroy_immediately();
                    let mut menu = Vec::new();

                    // 1. Native Windows Jump List for ANY app (Tasks, Pinned, Recent, Custom Categories)
                    let jl_sections = jumplist::load_jumplist_for_item(&item, tr);
                    for (sec_i, sec) in jl_sections.into_iter().enumerate() {
                        if sec_i > 0 {
                            menu.push(ContextMenuItem::separator());
                        }
                        if !sec.title.trim().is_empty() {
                            menu.push(ContextMenuItem::header(sec.title));
                        }
                        for entry in sec.items {
                            if entry.is_separator {
                                menu.push(ContextMenuItem::separator());
                            } else {
                                menu.push(ContextMenuItem::item_with_icon(
                                    entry.title,
                                    "\u{E8A7}",
                                    entry.icon,
                                    ContextMenuAction::RunJumpListItem {
                                        exe: entry.target_path,
                                        args: entry.arguments,
                                        wd: entry.working_dir,
                                        pidl: entry.pidl_bytes,
                                    },
                                ));
                            }
                        }
                    }

                    if !menu.is_empty() {
                        menu.push(ContextMenuItem::separator());
                    }

                    // 2. Standard Windows Taskbar Footer: <App Name>, Pin/Unpin, Close window(s)
                    if !item.executable_path.is_empty() {
                        menu.push(ContextMenuItem::item_with_icon(
                            item.app_name.clone(),
                            "\u{E768}",
                            item.icon.clone(),
                            ContextMenuAction::NewWindow {
                                exe: item.executable_path.clone(),
                                args: item.arguments.clone(),
                                wd: item.working_directory.clone(),
                            },
                        ));
                        menu.push(ContextMenuItem::item(
                            if item.is_pinned {
                                t(tr, "Unpin from taskbar", "Görev çubuğundan kaldır")
                            } else {
                                t(tr, "Pin to taskbar", "Görev çubuğuna sabitle")
                            },
                            if item.is_pinned { "\u{E77A}" } else { "\u{E718}" },
                            ContextMenuAction::TogglePin {
                                key: item.key.clone(),
                                name: item.app_name.clone(),
                                exe: item.executable_path.clone(),
                                args: item.arguments.clone(),
                                wd: item.working_directory.clone(),
                                is_pinned: item.is_pinned,
                            },
                        ));
                    }

                    if !item.windows.is_empty() {
                        let hwnds: Vec<isize> = item.windows.iter().map(|w| w.hwnd.0 as isize).collect();
                        let close_lbl = if hwnds.len() > 1 {
                            t(tr, "Close all windows", "Tüm pencereleri kapat")
                        } else {
                            t(tr, "Close window", "Pencereyi kapat")
                        };
                        menu.push(ContextMenuItem::danger(
                            close_lbl,
                            "\u{E8BB}",
                            ContextMenuAction::CloseAllWindows(hwnds),
                        ));
                    }

                    let pt = win32::get_cursor_pos();
                    self.context_menu.open(&self.gfx, &self.cfg, pt.x, anchor_y.min(pt.y), menu);
                    self.ensure_anim_timer();
                }
            }
        }
    }

    fn execute_context_action(&mut self, act: ContextMenuAction) {
        match act {
            ContextMenuAction::LaunchOrFocus { exe, args, wd, hwnd } => {
                if let Some(raw) = hwnd {
                    win32::restore_and_focus_window(HWND(raw as *mut c_void));
                } else {
                    win32::shell_execute(&exe, &args, &wd);
                }
            }
            ContextMenuAction::NewWindow { exe, args, wd } => {
                win32::shell_execute(&exe, &args, &wd);
            }
            ContextMenuAction::RunJumpListItem { exe, args, wd, pidl } => {
                jumplist::launch_jumplist_entry(&exe, &args, &wd, &pidl);
            }
            ContextMenuAction::TogglePin { name, exe, args, wd, is_pinned, .. } => {
                let target_key = config::canonical_pin_key(&exe, &args, &name);
                if is_pinned {
                    let was_win_sync = self.cfg.pinned_apps.iter().any(|p| {
                        p.from_windows_sync
                            && (config::canonical_pin_key(&p.executable_path, &p.arguments, &p.name)
                                == target_key
                                || p.executable_path.eq_ignore_ascii_case(&exe))
                    });
                    self.cfg.pinned_apps.retain(|p| {
                        config::canonical_pin_key(&p.executable_path, &p.arguments, &p.name)
                            != target_key
                            && !p.executable_path.eq_ignore_ascii_case(&exe)
                    });
                    if was_win_sync {
                        config::unpin_from_windows_taskbar_async(exe, args, name);
                    }
                } else if !exe.is_empty() {
                    let already = self.cfg.pinned_apps.iter().any(|p| {
                        config::canonical_pin_key(&p.executable_path, &p.arguments, &p.name)
                            == target_key
                    });
                    if !already {
                        self.cfg.pinned_apps.push(make_pinned_entry_from_item(&TaskbarItem {
                            key: String::new(),
                            app_name: name,
                            title: String::new(),
                            executable_path: exe,
                            arguments: args,
                            working_directory: wd,
                            process_name: String::new(),
                            windows: Vec::new(),
                            icon: None,
                            is_active: false,
                            is_running: false,
                            is_pinned: true,
                            is_minimized: false,
                        }));
                    }
                }
                self.save_config_and_apply(false);
            }
            ContextMenuAction::MinimizeWindow(raw) => {
                win32::minimize_window(HWND(raw as *mut c_void));
            }
            ContextMenuAction::MaximizeRestoreWindow(raw) => {
                win32::maximize_or_restore(HWND(raw as *mut c_void));
            }
            ContextMenuAction::CloseWindow(raw) => {
                win32::close_window(HWND(raw as *mut c_void));
                WindowTrackerService::mark_dirty();
            }
            ContextMenuAction::CloseAllWindows(hwnds) => {
                for raw in hwnds {
                    win32::close_window(HWND(raw as *mut c_void));
                }
                WindowTrackerService::mark_dirty();
            }
            ContextMenuAction::OpenSettings => {
                self.settings.open(&self.gfx, &self.cfg);
                self.ensure_anim_timer();
            }
            ContextMenuAction::ToggleAutoHide => {
                self.cfg.auto_hide = !self.cfg.auto_hide;
                self.save_config_and_apply(false);
            }
            ContextMenuAction::ExitApp => {
                self.set_anim_timer(false);
                WORKER_STOP.store(true, Ordering::Relaxed);
                self.native_taskbar.restore_windows_taskbar();
                unsafe { PostQuitMessage(0); }
            }
            ContextMenuAction::TrayActivate(pid, exe) => {
                TrayProxyService::activate_or_open_tray_app(&BackgroundTrayApp {
                    display_name: String::new(),
                    process_name: String::new(),
                    executable_path: exe,
                    pid,
                    icon: None,
                    native_icon: None,
                });
            }
            ContextMenuAction::TrayOpenFolder(exe) => {
                if !exe.is_empty() {
                    win32::shell_execute("explorer.exe", &format!("/select,\"{}\"", exe), "");
                }
            }
            ContextMenuAction::TrayTerminate(pid) => {
                TrayProxyService::terminate_tray_app(&BackgroundTrayApp {
                    display_name: String::new(),
                    process_name: String::new(),
                    executable_path: String::new(),
                    pid,
                    icon: None,
                    native_icon: None,
                });
            }
        }
    }

    fn execute_flyout_action(&mut self, act: FlyoutAction, frac: f32) {
        match act {
            FlyoutAction::ToggleWifi => {
                radios::toggle_radio_async(RadioKind::WiFi, Arc::clone(&self.radios));
            }
            FlyoutAction::ToggleBluetooth => {
                radios::toggle_radio_async(RadioKind::Bluetooth, Arc::clone(&self.radios));
            }
            FlyoutAction::ToggleDarkMode => {
                self.is_dark_mode = radios::toggle_windows_dark_mode();
            }
            FlyoutAction::ToggleKeepAwake => {
                self.is_keep_awake = !self.is_keep_awake;
                radios::set_keep_awake(self.is_keep_awake);
            }
            FlyoutAction::TakeScreenshot => {
                self.flyout.destroy_immediately();
                win32::trigger_snipping_tool();
                return;
            }
            FlyoutAction::LockPc => {
                self.flyout.destroy_immediately();
                radios::lock_workstation();
                return;
            }
            FlyoutAction::OpenTaskManager => {
                self.flyout.destroy_immediately();
                win32::shell_execute("taskmgr.exe", "", "");
                return;
            }
            FlyoutAction::OpenDisplaySettings => {
                self.flyout.destroy_immediately();
                win32::shell_execute("ms-settings:display", "", "");
                return;
            }
            FlyoutAction::OpenSoundSettings => {
                self.flyout.destroy_immediately();
                win32::shell_execute("ms-settings:sound", "", "");
                return;
            }
            FlyoutAction::OpenNetworkSettings => {
                self.flyout.destroy_immediately();
                win32::shell_execute("ms-settings:network", "", "");
                return;
            }
            FlyoutAction::OpenNovaSettings => {
                self.flyout.destroy_immediately();
                self.settings.open(&self.gfx, &self.cfg);
                self.ensure_anim_timer();
                return;
            }
            FlyoutAction::MediaPrev => self.media_ctrl.previous(),
            FlyoutAction::MediaPlayPause => self.media_ctrl.play_pause(),
            FlyoutAction::MediaNext => self.media_ctrl.next(),
            FlyoutAction::ToggleMute => {
                audio::toggle_mute();
                let (v, m) = audio::get_master_volume();
                self.volume_percent = v;
                self.is_muted = m;
                self.volume_glyph = volume_glyph_for(v, m);
                self.render_all_docks();
            }
            FlyoutAction::SetVolumeSlider(_) => {
                let pct = (frac * 100.0).round() as i32;
                audio::set_master_volume(pct);
                self.volume_percent = pct;
                self.is_muted = pct == 0;
                self.volume_glyph = volume_glyph_for(pct, self.is_muted);
                self.render_all_docks();
            }
            FlyoutAction::SetBrightnessSlider(_) => {
                let pct = (frac * 100.0).round() as i32;
                self.brightness_percent = pct;
                let hwnd_raw = self.primary_hwnd.0 as isize;
                std::thread::spawn(move || {
                    brightness::try_set_brightness(HWND(hwnd_raw as *mut c_void), pct);
                });
            }
            FlyoutAction::ToggleAppsAccordion => {
                self.flyout.apps_expanded = !self.flyout.apps_expanded;
                if self.flyout.apps_expanded {
                    self.app_sessions = audio::get_app_audio_sessions();
                }
                self.ensure_anim_timer();
            }
            FlyoutAction::ToggleOutputAccordion => {
                self.flyout.output_expanded = !self.flyout.output_expanded;
                self.ensure_anim_timer();
            }
            FlyoutAction::ToggleInputAccordion => {
                self.flyout.input_expanded = !self.flyout.input_expanded;
                self.ensure_anim_timer();
            }
            FlyoutAction::SetAppVolumeSlider { key, is_sys, .. } => {
                let pct = (frac * 100.0).round() as i32;
                audio::set_app_session_volume(&key, is_sys, pct);
                if let Some(s) = self.app_sessions.iter_mut().find(|s| s.key == key && s.is_system_sounds == is_sys) {
                    s.volume_percent = pct;
                    s.is_muted = pct == 0;
                }
            }
            FlyoutAction::ToggleAppMute { key, is_sys } => {
                audio::toggle_app_session_mute(&key, is_sys);
                if let Some(s) = self.app_sessions.iter_mut().find(|s| s.key == key && s.is_system_sounds == is_sys) {
                    s.is_muted = !s.is_muted;
                }
            }
            FlyoutAction::SelectOutputDevice(id) => {
                audio::set_default_audio_device(&id);
                self.output_devices = audio::get_audio_devices(false);
                self.app_sessions = audio::get_app_audio_sessions();
                let (v, m) = audio::get_master_volume();
                self.volume_percent = v;
                self.is_muted = m;
                self.volume_glyph = volume_glyph_for(v, m);
                self.render_all_docks();
            }
            FlyoutAction::SelectInputDevice(id) => {
                audio::set_default_audio_device(&id);
                self.input_devices = audio::get_audio_devices(true);
            }
            FlyoutAction::CalPrevMonth => {
                if self.flyout.cal_month == 1 {
                    self.flyout.cal_month = 12;
                    self.flyout.cal_year -= 1;
                } else {
                    self.flyout.cal_month -= 1;
                }
            }
            FlyoutAction::CalNextMonth => {
                if self.flyout.cal_month == 12 {
                    self.flyout.cal_month = 1;
                    self.flyout.cal_year += 1;
                } else {
                    self.flyout.cal_month += 1;
                }
            }
            FlyoutAction::CalToday => {
                let now = win32::local_now();
                self.flyout.cal_year = now.year;
                self.flyout.cal_month = now.month;
            }
            FlyoutAction::TimerModePomodoro => {
                self.flyout.is_stopwatch = false;
                self.flyout.timer_running = false;
                self.flyout.timer_elapsed_secs = 0.0;
            }
            FlyoutAction::TimerModeStopwatch => {
                self.flyout.is_stopwatch = true;
                self.flyout.timer_running = false;
                self.flyout.timer_elapsed_secs = 0.0;
            }
            FlyoutAction::TimerStartStop => {
                self.flyout.timer_running = !self.flyout.timer_running;
                self.flyout.timer_last_tick = std::time::Instant::now();
            }
            FlyoutAction::TimerReset => {
                self.flyout.timer_running = false;
                self.flyout.timer_elapsed_secs = 0.0;
            }
            FlyoutAction::TimerPresetMinutes(m) => {
                self.flyout.pomodoro_target_secs = m * 60;
                self.flyout.timer_running = false;
                self.flyout.timer_elapsed_secs = 0.0;
            }
            FlyoutAction::TrayApp(idx) => {
                if let Some(app) = self.tray_apps.get(idx).cloned() {
                    self.flyout.destroy_immediately();
                    if let Some(ref native) = app.native_icon {
                        if TrayProxyService::send_native_left_click(native) {
                            return;
                        }
                    }
                    TrayProxyService::activate_or_open_tray_app(&app);
                    return;
                }
            }
        }

        if self.flyout.is_open() {
            let data = self.flyout_data();
            self.flyout.render(&self.gfx, &self.cfg, &data);
        }
    }

    fn on_flyout_right_click(&mut self, x_px: i32, y_px: i32) {
        if let Some(FlyoutAction::TrayApp(idx)) = self.flyout.on_right_click(x_px, y_px) {
            if let Some(app) = self.tray_apps.get(idx).cloned() {
                self.flyout.destroy_immediately();
                if let Some(ref native) = app.native_icon {
                    if TrayProxyService::send_native_right_click(native) {
                        return;
                    }
                }
                let tr = self.cfg.is_tr();
                let open_lbl = if tr {
                    format!("{} Aç", app.display_name)
                } else {
                    format!("Open {}", app.display_name)
                };
                let pt = win32::get_cursor_pos();
                let menu = vec![
                    ContextMenuItem::item(open_lbl, "\u{E8A7}", ContextMenuAction::TrayActivate(app.pid, app.executable_path.clone())),
                    ContextMenuItem::item(t(tr, "Open File Location", "Dosya Konumunu Aç"), "\u{E8B7}", ContextMenuAction::TrayOpenFolder(app.executable_path.clone())),
                    ContextMenuItem::separator(),
                    ContextMenuItem::danger(t(tr, "End Task", "Uygulamayı Sonlandır"), "\u{E8BB}", ContextMenuAction::TrayTerminate(app.pid)),
                ];
                self.context_menu.open(&self.gfx, &self.cfg, pt.x, pt.y, menu);
                self.ensure_anim_timer();
            }
        }
    }

    fn execute_preview_action(&mut self, act: PreviewAction) {
        match act {
            PreviewAction::FocusWindow(raw) => {
                self.preview.begin_close();
                let target = HWND(raw as *mut c_void);
                win32::restore_and_focus_window(target);
                WindowTrackerService::set_last_external_fg(target);
                WindowTrackerService::mark_dirty();
                self.ensure_anim_timer();
            }
            PreviewAction::CloseWindow(raw) => {
                let target = HWND(raw as *mut c_void);
                win32::close_window(target);
                self.preview.begin_close();
                WindowTrackerService::mark_dirty();
                self.ensure_anim_timer();
            }
        }
    }

    fn open_spotlight_safe(&mut self) {
        // ZERO-CONFLICT GUARD: never interrupt fullscreen games or fullscreen video!
        if !self.cfg.enable_spotlight || self.fullscreen.any_fullscreen() {
            return;
        }
        self.flyout.destroy_immediately();
        self.context_menu.destroy_immediately();
        self.preview.destroy_immediately();
        self.spotlight.open(&self.gfx, &self.cfg, &self.items);
        self.ensure_anim_timer();
    }

    fn execute_spotlight_action(&mut self, act: SpotlightAction) {
        match act {
            SpotlightAction::CopyText(txt) => copy_text_to_clipboard(&txt),
            SpotlightAction::FocusWindow(raw) => {
                let target = HWND(raw as *mut c_void);
                win32::restore_and_focus_window(target);
                WindowTrackerService::set_last_external_fg(target);
                WindowTrackerService::mark_dirty();
            }
            SpotlightAction::LaunchPath { path, args, wd } => {
                if !path.is_empty() {
                    win32::shell_execute(&path, &args, &wd);
                }
            }
            SpotlightAction::ToggleBluetooth => {
                radios::toggle_radio_async(RadioKind::Bluetooth, Arc::clone(&self.radios));
            }
            SpotlightAction::ToggleWifi => {
                radios::toggle_radio_async(RadioKind::WiFi, Arc::clone(&self.radios));
            }
            SpotlightAction::ToggleDarkMode => {
                self.is_dark_mode = radios::toggle_windows_dark_mode();
            }
            SpotlightAction::TakeScreenshot => {
                win32::trigger_snipping_tool();
            }
            SpotlightAction::LockPc => {
                radios::lock_workstation();
            }
            SpotlightAction::SleepPc => {
                win32::shell_execute("rundll32.exe", "powrprof.dll,SetSuspendState 0,1,0", "");
            }
            SpotlightAction::ShutdownPc => {
                win32::shell_execute("shutdown.exe", "/s /t 0", "");
            }
            SpotlightAction::RestartPc => {
                win32::shell_execute("shutdown.exe", "/r /t 0", "");
            }
            SpotlightAction::OpenTaskManager => {
                win32::shell_execute("taskmgr.exe", "", "");
            }
            SpotlightAction::OpenNovaSettings => {
                self.settings.open(&self.gfx, &self.cfg);
                self.ensure_anim_timer();
            }
            SpotlightAction::OpenSoundSettings => {
                win32::shell_execute("ms-settings:sound", "", "");
            }
        }
    }
}

impl Drop for AppController {
    fn drop(&mut self) {
        self.set_anim_timer(false);
        self.set_eq_timer(false);
        if !self.controller_hwnd.is_invalid() {
            unsafe {
                let _ = DeregisterShellHookWindow(self.controller_hwnd);
                let _ = UnregisterHotKey(self.controller_hwnd, HK_TOGGLE_BAR);
                let _ = UnregisterHotKey(self.controller_hwnd, HK_OPEN_SETTINGS);
                let _ = UnregisterHotKey(self.controller_hwnd, HK_EXIT_RESTORE);
                let _ = UnregisterHotKey(self.controller_hwnd, HK_SPOTLIGHT);
                let _ = KillTimer(self.controller_hwnd, TIMER_FAST);
                let _ = KillTimer(self.controller_hwnd, TIMER_SLOW);
                let _ = DestroyWindow(self.controller_hwnd);
            }
            self.controller_hwnd = HWND::default();
        }
        WORKER_STOP.store(true, Ordering::Relaxed);
    }
}

/// Dedicated background worker thread: polls CoreAudio, Network, Battery completely off the UI thread!
fn start_bg_status_worker(shared: Arc<Mutex<BgStatus>>) {
    std::thread::spawn(move || {
        let mut tick = 0u64;
        while !WORKER_STOP.load(Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            if WORKER_STOP.load(Ordering::Relaxed) {
                break;
            }
            if WORKER_PAUSED.load(Ordering::Relaxed) {
                continue;
            }
            tick += 1;
            let (vol, muted) = audio::get_master_volume();
            let (net, bat) = if tick % 4 == 0 {
                (Some(radios::query_network_info()), Some(radios::query_battery()))
            } else {
                (None, None)
            };
            if let Ok(mut g) = shared.lock() {
                g.volume_percent = vol;
                g.is_muted = muted;
                if let Some(n) = net {
                    g.network = n;
                }
                if let Some(b) = bat {
                    g.battery = b;
                }
            }
        }
    });
}

fn volume_glyph_for(vol: i32, muted: bool) -> &'static str {
    if muted || vol <= 0 {
        "\u{E74F}"
    } else if vol < 33 {
        "\u{E993}"
    } else if vol < 66 {
        "\u{E994}"
    } else {
        "\u{E767}"
    }
}

pub fn run() {
    let Ok(mut controller) = AppController::new() else {
        return;
    };
    controller.handle_cli_args();

    APP.with(|cell| {
        *cell.borrow_mut() = Some(controller);
    });

    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    APP.with(|cell| {
        let _ = cell.borrow_mut().take();
    });
}

unsafe extern "system" fn controller_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        controller_wnd_proc_inner(hwnd, msg, wparam, lparam)
    }))
    .unwrap_or_else(|_| DefWindowProcW(hwnd, msg, wparam, lparam))
}

unsafe fn controller_wnd_proc_inner(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_QUERYENDSESSION | WM_ENDSESSION => {
            with_app(|app| app.native_taskbar.restore_windows_taskbar());
            return LRESULT(1);
        }
        WM_DISPLAYCHANGE => {
            with_app(|app| {
                app.recover_gpu_and_rebuild(true);
            });
            return LRESULT(0);
        }
        WM_POWERBROADCAST => {
            if wparam.0 == PBT_APMRESUMEAUTOMATIC || wparam.0 == PBT_APMRESUMESUSPEND {
                with_app(|app| {
                    if app.docks.is_empty() || app.gfx.is_device_lost() {
                        app.recover_gpu_and_rebuild(true);
                    }
                });
            }
            return LRESULT(1);
        }
        WM_HOTKEY => {
            let id = wparam.0 as i32;
            with_app(|app| match id {
                HK_TOGGLE_BAR => {
                    app.manual_hidden = !app.manual_hidden;
                    app.apply_fullscreen_visibility();
                    app.apply_native_taskbar_and_work_area();
                }
                HK_OPEN_SETTINGS => {
                    app.settings.open(&app.gfx, &app.cfg);
                    app.ensure_anim_timer();
                }
                HK_EXIT_RESTORE => {
                    app.set_anim_timer(false);
                    app.set_eq_timer(false);
                    WORKER_STOP.store(true, Ordering::Relaxed);
                    app.native_taskbar.restore_windows_taskbar();
                    PostQuitMessage(0);
                }
                HK_SPOTLIGHT => {
                    app.open_spotlight_safe();
                }
                _ => {}
            });
            return LRESULT(0);
        }
        WM_TIMER => {
            let id = wparam.0;
            with_app(|app| match id {
                TIMER_ANIM => app.on_timer_anim(),
                TIMER_FAST => app.on_timer_fast(),
                TIMER_SLOW => app.on_timer_slow(),
                TIMER_EQ => app.on_timer_eq(),
                _ => {}
            });
            return LRESULT(0);
        }
        _ => {
            let handled = with_app(|app| {
                if msg == app.shell_hook_msg {
                    let code = wparam.0 as u32;
                    if code == HSHELL_WINDOWDESTROYED && lparam.0 != 0 {
                        crate::win32::icons::prune_hwnd_icon_cache(HWND(lparam.0 as *mut c_void));
                    }
                    if matches!(
                        code,
                        HSHELL_WINDOWCREATED
                            | HSHELL_WINDOWDESTROYED
                            | HSHELL_WINDOWACTIVATED
                            | HSHELL_RUDEAPPACTIVATED
                            | HSHELL_REDRAW
                            | HSHELL_FLASH
                    ) {
                        WindowTrackerService::mark_dirty();
                    }
                    return true;
                }
                if msg == app.taskbar_created_msg && app.taskbar_created_msg != 0 {
                    // Explorer restarted (common after GPU driver install or Windows Update!)
                    if app.docks.is_empty() || app.gfx.is_device_lost() {
                        app.recover_gpu_and_rebuild(true);
                    } else {
                        app.apply_native_taskbar_and_work_area();
                        app.render_all_docks();
                    }
                    return true;
                }
                false
            })
            .unwrap_or(false);
            if handled {
                return LRESULT(0);
            }
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn dock_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        dock_wnd_proc_inner(hwnd, msg, wparam, lparam)
    }))
    .unwrap_or_else(|_| DefWindowProcW(hwnd, msg, wparam, lparam))
}

unsafe fn dock_wnd_proc_inner(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_QUERYENDSESSION | WM_ENDSESSION => {
            with_app(|app| app.native_taskbar.restore_windows_taskbar());
            return LRESULT(1);
        }
        WM_DISPLAYCHANGE => {
            return LRESULT(0);
        }
        WM_DROPFILES => {
            with_app(|app| app.on_dock_drop_files(hwnd, HDROP(wparam.0 as *mut c_void)));
            return LRESULT(0);
        }
        WM_HOTKEY => {
            let id = wparam.0 as i32;
            with_app(|app| match id {
                HK_TOGGLE_BAR => {
                    app.manual_hidden = !app.manual_hidden;
                    app.apply_fullscreen_visibility();
                    app.apply_native_taskbar_and_work_area();
                }
                HK_OPEN_SETTINGS => {
                    app.settings.open(&app.gfx, &app.cfg);
                    app.ensure_anim_timer();
                }
                HK_EXIT_RESTORE => {
                    app.set_anim_timer(false);
                    app.set_eq_timer(false);
                    WORKER_STOP.store(true, Ordering::Relaxed);
                    app.native_taskbar.restore_windows_taskbar();
                    PostQuitMessage(0);
                }
                HK_SPOTLIGHT => {
                    app.open_spotlight_safe();
                }
                _ => {}
            });
            return LRESULT(0);
        }
        WM_TIMER => {
            let id = wparam.0;
            with_app(|app| match id {
                TIMER_ANIM => app.on_timer_anim(),
                TIMER_FAST => app.on_timer_fast(),
                TIMER_SLOW => app.on_timer_slow(),
                TIMER_EQ => app.on_timer_eq(),
                _ => {}
            });
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            let x = loword_i16(lparam);
            let y = hiword_i16(lparam);
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut tme);
            with_app(|app| {
                if app.on_dock_drag_move(hwnd, x) {
                    return;
                }
                let any = app.has_any_flyout_open();
                let mut changed = false;
                if let Some(d) = app.docks.iter_mut().find(|d| d.hwnd == hwnd) {
                    let next = d.hit_test_px(x, y).map(|(a, _)| a);
                    if next != d.hover_action {
                        d.hover_action = next;
                        d.last_anim_tick = std::time::Instant::now();
                        changed = true;
                    }
                    // Instant 0ms reveal when mouse touches the centered iPhone Home Indicator pill!
                    if app.cfg.auto_hide && !d.target_revealed {
                        d.set_revealed(true);
                        changed = true;
                    } else if app.cfg.auto_hide && d.update_auto_hide(&app.cfg, any) {
                        changed = true;
                    }
                }
                if changed {
                    app.render_all_docks();
                    app.ensure_anim_timer();
                }
            });
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            with_app(|app| {
                if let Some(d) = app.docks.iter_mut().find(|d| d.hwnd == hwnd) {
                    if d.hover_action.is_some() {
                        d.hover_action = None;
                        d.last_anim_tick = std::time::Instant::now();
                        app.render_all_docks();
                        app.ensure_anim_timer();
                    }
                }
            });
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let x = loword_i16(lparam);
            let y = hiword_i16(lparam);
            with_app(|app| app.on_dock_mouse_down_left(hwnd, x, y));
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let x = loword_i16(lparam);
            let y = hiword_i16(lparam);
            with_app(|app| app.on_dock_mouse_up_left(hwnd, x, y, false));
            return LRESULT(0);
        }
        WM_CAPTURECHANGED => {
            with_app(|app| app.on_dock_mouse_up_left(hwnd, 0, 0, true));
            return LRESULT(0);
        }
        WM_MBUTTONDOWN => {
            let x = loword_i16(lparam);
            let y = hiword_i16(lparam);
            with_app(|app| app.on_dock_click(hwnd, x, y, 1));
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            let x = loword_i16(lparam);
            let y = hiword_i16(lparam);
            with_app(|app| app.on_dock_click(hwnd, x, y, 2));
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as u16 as i16) as i32;
            with_app(|app| {
                let is_vol = app
                    .docks
                    .iter()
                    .find(|d| d.hwnd == hwnd)
                    .and_then(|d| d.hover_action.as_ref())
                    == Some(&DockAction::Volume);
                if is_vol {
                    let step = if delta > 0 { 4 } else { -4 };
                    let next = (app.volume_percent + step).clamp(0, 100);
                    audio::set_master_volume(next);
                    app.volume_percent = next;
                    app.is_muted = next == 0;
                    app.volume_glyph = volume_glyph_for(next, app.is_muted);
                    app.render_all_docks();
                }
            });
            return LRESULT(0);
        }
        _ => {
            let handled = with_app(|app| {
                if msg == app.shell_hook_msg {
                    let code = wparam.0 as u32;
                    if code == HSHELL_WINDOWDESTROYED && lparam.0 != 0 {
                        crate::win32::icons::prune_hwnd_icon_cache(HWND(lparam.0 as *mut c_void));
                    }
                    if matches!(
                        code,
                        HSHELL_WINDOWCREATED
                            | HSHELL_WINDOWDESTROYED
                            | HSHELL_WINDOWACTIVATED
                            | HSHELL_RUDEAPPACTIVATED
                            | HSHELL_REDRAW
                            | HSHELL_FLASH
                    ) {
                        WindowTrackerService::mark_dirty();
                    }
                    return true;
                }
                false
            })
            .unwrap_or(false);
            if handled {
                return LRESULT(0);
            }
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn ctx_backdrop_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        match msg {
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
                with_app(|app| {
                    app.context_menu.begin_close();
                    app.ensure_anim_timer();
                });
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }))
    .unwrap_or_else(|_| DefWindowProcW(hwnd, msg, wparam, lparam))
}

unsafe extern "system" fn ctx_menu_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        match msg {
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => {
                let x = loword_i16(lparam);
                let y = hiword_i16(lparam);
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
                with_app(|app| app.context_menu.on_mouse_move(x, y, &app.gfx, &app.cfg));
                return LRESULT(0);
            }
            WM_MOUSELEAVE => {
                with_app(|app| app.context_menu.on_mouse_leave(&app.gfx, &app.cfg));
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let x = loword_i16(lparam);
                let y = hiword_i16(lparam);
                with_app(|app| {
                    if let Some(act) = app.context_menu.on_click(x, y) {
                        app.execute_context_action(act);
                    }
                    app.ensure_anim_timer();
                });
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }))
    .unwrap_or_else(|_| DefWindowProcW(hwnd, msg, wparam, lparam))
}

unsafe extern "system" fn flyout_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        match msg {
            WM_ACTIVATE => {
                if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                    with_app(|app| {
                        if app.flyout.hwnd == hwnd && app.flyout.can_close_on_deactivate() {
                            app.flyout.begin_close();
                            app.ensure_anim_timer();
                        }
                    });
                }
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                let x = loword_i16(lparam);
                let y = hiword_i16(lparam);
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
                with_app(|app| {
                    let data = app.flyout_data();
                    if let Some((act, frac)) = app.flyout.on_mouse_move(x, y, &app.gfx, &app.cfg, &data) {
                        app.execute_flyout_action(act, frac);
                    }
                });
                return LRESULT(0);
            }
            WM_MOUSELEAVE => {
                with_app(|app| {
                    let data = app.flyout_data();
                    app.flyout.on_mouse_leave(&app.gfx, &app.cfg, &data);
                });
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let x = loword_i16(lparam);
                let y = hiword_i16(lparam);
                with_app(|app| {
                    if let Some((act, frac)) = app.flyout.on_mouse_down(x, y) {
                        app.execute_flyout_action(act, frac);
                    }
                });
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                with_app(|app| app.flyout.on_mouse_up());
                return LRESULT(0);
            }
            WM_RBUTTONUP => {
                let x = loword_i16(lparam);
                let y = hiword_i16(lparam);
                with_app(|app| app.on_flyout_right_click(x, y));
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) as u16 as i16) as i32;
                with_app(|app| {
                    let data = app.flyout_data();
                    if app.flyout.on_mouse_wheel(delta, &app.gfx, &app.cfg, &data) {
                        app.ensure_anim_timer();
                    }
                });
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }))
    .unwrap_or_else(|_| DefWindowProcW(hwnd, msg, wparam, lparam))
}

unsafe extern "system" fn settings_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        match msg {
            WM_MOUSEMOVE => {
                let x = loword_i16(lparam);
                let y = hiword_i16(lparam);
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
                with_app(|app| {
                    let (dock_dirty, anim) = app.settings.on_mouse_move(x, y, &app.gfx, &mut app.cfg);
                    if dock_dirty {
                        app.render_all_docks();
                    }
                    if anim {
                        app.ensure_anim_timer();
                    }
                });
                return LRESULT(0);
            }
            WM_MOUSELEAVE => {
                with_app(|app| {
                    if app.settings.on_mouse_leave(&app.gfx, &app.cfg) {
                        app.ensure_anim_timer();
                    }
                });
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let x = loword_i16(lparam);
                let y = hiword_i16(lparam);
                with_app(|app| {
                    let prev_all_mons = app.cfg.show_on_all_monitors;
                    let (changed, need_anim) = app.settings.on_mouse_down(x, y, &app.gfx, &mut app.cfg);
                    if changed {
                        let rebuild = prev_all_mons != app.cfg.show_on_all_monitors;
                        app.save_config_and_apply(rebuild);
                    }
                    if need_anim {
                        app.ensure_anim_timer();
                    }
                });
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                with_app(|app| {
                    if app.settings.on_mouse_up() {
                        app.save_config_and_apply(false);
                    }
                });
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) as u16 as i16) as i32;
                with_app(|app| {
                    if app.settings.on_mouse_wheel(delta) {
                        app.ensure_anim_timer();
                    }
                });
                return LRESULT(0);
            }
            WM_CLOSE => {
                with_app(|app| {
                    app.settings.begin_close();
                    app.ensure_anim_timer();
                });
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }))
    .unwrap_or_else(|_| DefWindowProcW(hwnd, msg, wparam, lparam))
}

unsafe extern "system" fn preview_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        match msg {
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_ERASEBKGND => return LRESULT(1),
            WM_MOUSEMOVE => {
                let x = loword_i16(lparam);
                let y = hiword_i16(lparam);
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
                with_app(|app| app.preview.on_mouse_move(x, y, &app.gfx, &app.cfg));
                return LRESULT(0);
            }
            WM_MOUSELEAVE => {
                with_app(|app| app.preview.on_mouse_leave(&app.gfx, &app.cfg));
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let x = loword_i16(lparam);
                let y = hiword_i16(lparam);
                with_app(|app| {
                    if let Some(act) = app.preview.on_click(x, y) {
                        app.execute_preview_action(act);
                    }
                });
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }))
    .unwrap_or_else(|_| DefWindowProcW(hwnd, msg, wparam, lparam))
}

unsafe extern "system" fn spotlight_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        match msg {
            WM_ACTIVATE => {
                if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                    with_app(|app| {
                        if app.spotlight.hwnd == hwnd && app.spotlight.can_close_on_deactivate() {
                            app.spotlight.begin_close();
                            app.ensure_anim_timer();
                        }
                    });
                }
                return LRESULT(0);
            }
            WM_CHAR => {
                let ch = wparam.0 as u32;
                with_app(|app| {
                    if app.spotlight.on_char(ch, &app.gfx, &app.cfg) {
                        app.ensure_anim_timer();
                    }
                });
                return LRESULT(0);
            }
            WM_KEYDOWN => {
                let vk = (wparam.0 & 0xFFFF) as u16;
                with_app(|app| {
                    if let Some(act) = app.spotlight.on_key_down(vk, &app.gfx, &app.cfg) {
                        app.execute_spotlight_action(act);
                    }
                    app.ensure_anim_timer();
                });
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                let x = loword_i16(lparam);
                let y = hiword_i16(lparam);
                with_app(|app| {
                    app.spotlight.on_mouse_move(x, y, &app.gfx, &app.cfg);
                    app.ensure_anim_timer();
                });
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let x = loword_i16(lparam);
                let y = hiword_i16(lparam);
                with_app(|app| {
                    if let Some(act) = app.spotlight.on_click(x, y) {
                        app.execute_spotlight_action(act);
                    }
                    app.ensure_anim_timer();
                });
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }))
    .unwrap_or_else(|_| DefWindowProcW(hwnd, msg, wparam, lparam))
}
