use crate::config::{to_wide, AppRuleAction, PinnedAppEntry, TaskbarConfig};
use crate::win32;
use crate::win32::icons::{self, IconBitmap};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Arc;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, GetAncestor, GetShellWindow, GetWindow, EVENT_SYSTEM_FOREGROUND,
    EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, GA_ROOTOWNER, GW_OWNER, OBJID_WINDOW,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW,
};

#[derive(Debug, Clone)]
pub struct WindowInfo {
    pub hwnd: HWND,
    pub title: String,
    pub process_name: String,
    pub executable_path: String,
    pub aumid: String,
    pub pid: u32,
    pub is_active: bool,
    pub is_minimized: bool,
    pub icon: Option<Arc<IconBitmap>>,
}

#[derive(Debug, Clone)]
pub struct TaskbarItem {
    pub key: String,
    pub app_name: String,
    pub title: String,
    pub executable_path: String,
    pub arguments: String,
    pub working_directory: String,
    pub process_name: String,
    pub windows: Vec<WindowInfo>,
    pub icon: Option<Arc<IconBitmap>>,
    pub is_active: bool,
    pub is_running: bool,
    pub is_pinned: bool,
    pub is_minimized: bool,
}

impl TaskbarItem {
    pub fn primary_hwnd(&self) -> Option<HWND> {
        self.windows.first().map(|w| w.hwnd)
    }
}

static LAST_EXTERNAL_FG: AtomicIsize = AtomicIsize::new(0);
static WINDOWS_DIRTY: AtomicBool = AtomicBool::new(true);
static OWN_PID_GLOBAL: AtomicIsize = AtomicIsize::new(0);

unsafe extern "system" fn win_event_callback(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object != OBJID_WINDOW.0 || hwnd.is_invalid() {
        return;
    }
    if event == EVENT_SYSTEM_FOREGROUND {
        let pid = win32::get_window_pid(hwnd);
        if pid != 0 && pid as isize != OWN_PID_GLOBAL.load(Ordering::Relaxed) {
            LAST_EXTERNAL_FG.store(hwnd.0 as isize, Ordering::Relaxed);
        }
    }
    WINDOWS_DIRTY.store(true, Ordering::Relaxed);
}

pub struct WindowTrackerService {
    own_pid: u32,
    hooks: Vec<HWINEVENTHOOK>,
    pid_cache: HashMap<u32, (String, String, String)>,
    first_seen_order: HashMap<isize, u64>,
    next_order_seq: u64,
    pub open_windows: Vec<WindowInfo>,
    pub paused: bool,
}

impl WindowTrackerService {
    pub fn new() -> Self {
        let own_pid = std::process::id();
        OWN_PID_GLOBAL.store(own_pid as isize, Ordering::Relaxed);
        Self {
            own_pid,
            hooks: Vec::new(),
            pid_cache: HashMap::new(),
            first_seen_order: HashMap::new(),
            next_order_seq: 0,
            open_windows: Vec::new(),
            paused: false,
        }
    }

    pub fn start_hooks(&mut self) {
        if !self.hooks.is_empty() {
            return;
        }
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        unsafe {
            let h1 = SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(win_event_callback),
                0,
                0,
                flags,
            );
            if !h1.is_invalid() {
                self.hooks.push(h1);
            }
            let h2 = SetWinEventHook(
                EVENT_SYSTEM_MINIMIZESTART,
                EVENT_SYSTEM_MINIMIZEEND,
                None,
                Some(win_event_callback),
                0,
                0,
                flags,
            );
            if !h2.is_invalid() {
                self.hooks.push(h2);
            }
        }
    }

    pub fn mark_dirty() {
        WINDOWS_DIRTY.store(true, Ordering::Relaxed);
    }

    pub fn take_dirty() -> bool {
        WINDOWS_DIRTY.swap(false, Ordering::Relaxed)
    }

    pub fn last_external_fg() -> HWND {
        HWND(LAST_EXTERNAL_FG.load(Ordering::Relaxed) as *mut std::ffi::c_void)
    }

    pub fn set_last_external_fg(hwnd: HWND) {
        LAST_EXTERNAL_FG.store(hwnd.0 as isize, Ordering::Relaxed);
    }

    pub fn is_window_currently_foreground(hwnd: HWND) -> bool {
        if !win32::is_valid_window(hwnd) || win32::is_minimized(hwnd) {
            return false;
        }
        let last = Self::last_external_fg();
        let active = if !last.is_invalid() && win32::is_valid_window(last) {
            last
        } else {
            win32::foreground_window()
        };
        if active == hwnd {
            return true;
        }
        let root = unsafe { GetAncestor(active, GA_ROOTOWNER) };
        root == hwnd
    }

    pub fn refresh_now(&mut self, cfg: &TaskbarConfig) {
        if self.paused {
            return;
        }
        let shell_wnd = unsafe { GetShellWindow() };
        let cur_fg = win32::foreground_window();
        if !cur_fg.is_invalid() {
            let fg_pid = win32::get_window_pid(cur_fg);
            if fg_pid != 0 && fg_pid != self.own_pid {
                Self::set_last_external_fg(cur_fg);
            }
        }
        let last = Self::last_external_fg();
        let active_fg = if !last.is_invalid() && win32::is_valid_window(last) {
            last
        } else {
            cur_fg
        };
        let active_root = if !active_fg.is_invalid() {
            unsafe { GetAncestor(active_fg, GA_ROOTOWNER) }
        } else {
            HWND::default()
        };

        let excluded: HashSet<String> = cfg
            .app_rules
            .iter()
            .filter(|r| r.enabled && r.action == AppRuleAction::ExcludeFromTaskbar && !r.process_name.trim().is_empty())
            .map(|r| normalize_proc_name(&r.process_name).to_lowercase())
            .collect();

        let mut raw_hwnds: Vec<HWND> = Vec::with_capacity(32);
        unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let vec = &mut *(lparam.0 as *mut Vec<HWND>);
            vec.push(hwnd);
            BOOL(1)
        }
        unsafe {
            let _ = EnumWindows(Some(enum_cb), LPARAM(&mut raw_hwnds as *mut _ as isize));
        }

        if self.pid_cache.len() > 140 {
            self.pid_cache.clear();
        }

        let core_cls_wide = to_wide("Windows.UI.Core.CoreWindow");
        let mut windows = Vec::with_capacity(24);

        for hwnd in raw_hwnds {
            if hwnd == shell_wnd || !is_taskbar_window(hwnd) {
                continue;
            }
            let pid = win32::get_window_pid(hwnd);
            if pid == 0 || pid == self.own_pid {
                continue;
            }
            let title = win32::get_window_title(hwnd);
            if title.trim().is_empty() {
                continue;
            }
            let class_name = win32::get_window_class_name(hwnd);
            if matches!(
                class_name.as_str(),
                "Progman"
                    | "WorkerW"
                    | "Shell_TrayWnd"
                    | "Shell_SecondaryTrayWnd"
                    | "Windows.UI.Core.CoreWindow"
                    | "ApplicationFrameInputSinkWindow"
            ) {
                continue;
            }

            let mut effective_pid = pid;
            if class_name == "ApplicationFrameWindow" {
                if let Ok(core) = unsafe {
                    FindWindowExW(hwnd, HWND::default(), PCWSTR(core_cls_wide.as_ptr()), PCWSTR::null())
                } {
                    if !core.is_invalid() {
                        let cpid = win32::get_window_pid(core);
                        if cpid != 0 {
                            effective_pid = cpid;
                        }
                    }
                }
            }

            let (exe_path, proc_name, aumid) = self.get_cached_proc_info(effective_pid);
            if proc_name.trim().is_empty() {
                continue;
            }
            let norm = normalize_proc_name(&proc_name).to_lowercase();
            if excluded.contains(&norm) {
                continue;
            }
            if matches!(
                norm.as_str(),
                "textinputhost" | "shellexperiencehost" | "searchhost" | "startmenuexperiencehost"
            ) {
                continue;
            }

            let icon = icons::get_icon_for_window(hwnd, &exe_path);
            let is_minimized = win32::is_minimized(hwnd);
            let is_active = !is_minimized && (hwnd == active_fg || hwnd == active_root);

            let key = hwnd.0 as isize;
            if !self.first_seen_order.contains_key(&key) {
                self.next_order_seq += 1;
                self.first_seen_order.insert(key, self.next_order_seq);
            }

            windows.push(WindowInfo {
                hwnd,
                title,
                process_name: proc_name,
                executable_path: exe_path,
                aumid,
                pid: effective_pid,
                is_active,
                is_minimized,
                icon,
            });
        }

        // Keep stable first-seen order so switching active apps NEVER jumps icons!
        windows.sort_by_key(|w| {
            self.first_seen_order
                .get(&(w.hwnd.0 as isize))
                .copied()
                .unwrap_or(u64::MAX)
        });

        if self.first_seen_order.len() > windows.len() + 24 {
            let alive: HashSet<isize> = windows.iter().map(|w| w.hwnd.0 as isize).collect();
            self.first_seen_order.retain(|k, _| alive.contains(k));
        }

        self.open_windows = windows;
    }

    fn get_cached_proc_info(&mut self, pid: u32) -> (String, String, String) {
        if let Some(c) = self.pid_cache.get(&pid) {
            return c.clone();
        }
        let exe_path = win32::get_process_exe_path(pid);
        let proc_name = if !exe_path.is_empty() {
            Path::new(&exe_path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string()
        } else {
            String::new()
        };
        let aumid = win32::get_process_aumid(pid);
        if !proc_name.is_empty() {
            self.pid_cache
                .insert(pid, (exe_path.clone(), proc_name.clone(), aumid.clone()));
        }
        (exe_path, proc_name, aumid)
    }

    pub fn build_combined_items(&self, cfg: &TaskbarConfig) -> Vec<TaskbarItem> {
        let mut items: Vec<TaskbarItem> = Vec::new();
        let mut index_by_key: HashMap<String, usize> = HashMap::new();

        // 1. Pinned apps first
        for pin in &cfg.pinned_apps {
            let key = crate::config::canonical_pin_key(
                &pin.executable_path,
                &pin.arguments,
                &pin.name,
            );
            let icon = pin
                .custom_icon_path
                .as_deref()
                .and_then(icons::get_icon_for_file)
                .or_else(|| icons::get_icon_for_file(&pin.executable_path));
            let proc_name = Path::new(&pin.executable_path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&pin.name)
                .to_string();

            let idx = items.len();
            items.push(TaskbarItem {
                key: key.clone(),
                app_name: pin.name.clone(),
                title: pin.name.clone(),
                executable_path: pin.executable_path.clone(),
                arguments: pin.arguments.clone(),
                working_directory: pin.working_directory.clone(),
                process_name: proc_name,
                windows: Vec::new(),
                icon,
                is_active: false,
                is_running: false,
                is_pinned: true,
                is_minimized: false,
            });
            index_by_key.insert(key, idx);
        }

        // 2. Running windows
        for win in &self.open_windows {
            let base_key = crate::config::canonical_pin_key(
                &win.executable_path,
                "",
                &win.process_name,
            );
            let aumid_key = if !win.aumid.is_empty() {
                Some(format!("shell:appsfolder\\{}", win.aumid.to_lowercase()))
            } else {
                None
            };
            let key = if cfg.group_same_app_windows {
                base_key.clone()
            } else {
                format!("{}#{}", base_key, win.hwnd.0 as isize)
            };

            // Try matching existing pinned or grouped item (exact exe stem, Squirrel target, Store AUMID, or app name)
            let matched_idx = if cfg.combine_pinned_and_running {
                index_by_key
                    .get(&key)
                    .copied()
                    .or_else(|| {
                        if cfg.group_same_app_windows {
                            index_by_key.get(&base_key).copied()
                        } else {
                            None
                        }
                    })
                    .or_else(|| {
                        aumid_key
                            .as_ref()
                            .and_then(|ak| index_by_key.get(ak).copied())
                    })
                    .or_else(|| {
                        // Fallback for pinned shortcuts whose display name or folder matches the running app
                        let win_norm = normalize_compact(&win.process_name);
                        let win_dir = Path::new(&win.executable_path)
                            .parent()
                            .map(|p| p.to_string_lossy().to_lowercase());
                        items.iter().position(|it| {
                            if !it.is_pinned {
                                return false;
                            }
                            let pin_norm = normalize_compact(&it.app_name);
                            if !win_norm.is_empty() && pin_norm == win_norm {
                                return true;
                            }
                            if let Some(ref wd) = win_dir {
                                if let Some(pd) = Path::new(&it.executable_path)
                                    .parent()
                                    .map(|p| p.to_string_lossy().to_lowercase())
                                {
                                    if !pd.is_empty() && pd == *wd && !win_norm.is_empty() && pin_norm.contains(&win_norm) {
                                        return true;
                                    }
                                }
                            }
                            false
                        })
                    })
            } else {
                index_by_key.get(&key).copied().filter(|&i| !items[i].is_pinned || items[i].is_running)
            };

            if let Some(idx) = matched_idx {
                let it = &mut items[idx];
                it.is_running = true;
                if win.is_active {
                    it.is_active = true;
                    it.title = win.title.clone();
                } else if it.windows.is_empty() {
                    it.title = win.title.clone();
                }
                if it.icon.is_none() && win.icon.is_some() {
                    it.icon = win.icon.clone();
                }
                it.windows.push(win.clone());
                it.is_minimized = it.windows.iter().all(|w| w.is_minimized);
            } else {
                let idx = items.len();
                items.push(TaskbarItem {
                    key: key.clone(),
                    app_name: win.process_name.clone(),
                    title: win.title.clone(),
                    executable_path: win.executable_path.clone(),
                    arguments: String::new(),
                    working_directory: String::new(),
                    process_name: win.process_name.clone(),
                    windows: vec![win.clone()],
                    icon: win.icon.clone(),
                    is_active: win.is_active,
                    is_running: true,
                    is_pinned: false,
                    is_minimized: win.is_minimized,
                });
                index_by_key.insert(key, idx);
            }
        }

        // Apply user's custom drag-and-drop order (works seamlessly across both pinned and running apps!)
        if !cfg.custom_item_order.is_empty() {
            let order_map: HashMap<String, usize> = cfg
                .custom_item_order
                .iter()
                .enumerate()
                .map(|(i, k)| (k.to_lowercase(), i))
                .collect();
            let mut indexed: Vec<(usize, TaskbarItem)> = items.into_iter().enumerate().collect();
            indexed.sort_by_key(|(orig_idx, item)| {
                let custom = order_map.get(&item.key.to_lowercase()).copied();
                (custom.unwrap_or(usize::MAX), *orig_idx)
            });
            items = indexed.into_iter().map(|(_, it)| it).collect();
        }

        items
    }
}

impl Drop for WindowTrackerService {
    fn drop(&mut self) {
        for h in self.hooks.drain(..) {
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
    }
}

fn is_taskbar_window(hwnd: HWND) -> bool {
    if !win32::is_visible(hwnd) || win32::is_window_cloaked(hwnd) {
        return false;
    }
    let ex = win32::window_ex_style(hwnd) as u32;
    if (ex & WS_EX_TOOLWINDOW.0) != 0 {
        return false;
    }
    if (ex & WS_EX_NOACTIVATE.0) != 0 && (ex & WS_EX_APPWINDOW.0) == 0 {
        return false;
    }
    let owner = unsafe { GetWindow(hwnd, GW_OWNER) }.unwrap_or_default();
    if !owner.is_invalid() && (ex & WS_EX_APPWINDOW.0) == 0 {
        return false;
    }
    true
}

pub fn normalize_proc_name(name: &str) -> String {
    let t = name.trim();
    t.strip_suffix(".exe")
        .or_else(|| t.strip_suffix(".EXE"))
        .unwrap_or(t)
        .to_string()
}

fn normalize_compact(s: &str) -> String {
    normalize_proc_name(s)
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

pub fn app_key_from_path(exe_path: &str, fallback_name: &str) -> String {
    if !exe_path.trim().is_empty() {
        let p = Path::new(exe_path);
        if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
            return stem.to_lowercase();
        }
        return exe_path.to_lowercase();
    }
    fallback_name.trim().to_lowercase()
}

pub fn make_pinned_entry_from_item(item: &TaskbarItem) -> PinnedAppEntry {
    PinnedAppEntry {
        name: if !item.app_name.is_empty() { item.app_name.clone() } else { item.process_name.clone() },
        executable_path: item.executable_path.clone(),
        arguments: item.arguments.clone(),
        working_directory: item.working_directory.clone(),
        custom_icon_path: None,
        from_windows_sync: false,
    }
}
