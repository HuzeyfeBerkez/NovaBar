use crate::config::{to_wide, BarPosition};
use crate::win32;
use std::collections::HashSet;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::FindWindowExW;

pub struct NativeTaskbarService {
    own_pid: u32,
    original_primary_work_area: Option<RECT>,
    work_area_modified: bool,
    native_hidden: bool,
    paused: bool,
    covered_monitors: HashSet<String>,
}

impl NativeTaskbarService {
    pub fn new() -> Self {
        Self {
            own_pid: std::process::id(),
            original_primary_work_area: win32::get_work_area(),
            work_area_modified: false,
            native_hidden: false,
            paused: false,
            covered_monitors: HashSet::new(),
        }
    }

    pub fn is_native_hidden(&self) -> bool {
        self.native_hidden
    }

    pub fn find_explorer_primary_tray(&self) -> Option<HWND> {
        let cls = to_wide("Shell_TrayWnd");
        let mut candidate = HWND::default();
        loop {
            let next = unsafe { FindWindowExW(HWND::default(), candidate, PCWSTR(cls.as_ptr()), PCWSTR::null()) };
            let Ok(h) = next else { return None };
            if h.is_invalid() {
                return None;
            }
            let pid = win32::get_window_pid(h);
            if pid != 0 && pid != self.own_pid {
                return Some(h);
            }
            candidate = h;
        }
    }

    fn is_tray_on_covered_monitor(&self, hwnd: HWND) -> bool {
        if self.covered_monitors.is_empty() {
            return true;
        }
        if let Some(m) = win32::monitor_from_hwnd(hwnd) {
            return self.covered_monitors.contains(&m.device_name.to_lowercase());
        }
        true
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        if !paused && self.native_hidden {
            self.enforce_hidden_if_needed();
        }
    }

    pub fn enforce_hidden_if_needed(&self) {
        if !self.native_hidden || self.paused {
            return;
        }
        if let Some(primary) = self.find_explorer_primary_tray() {
            if win32::is_visible(primary) && self.is_tray_on_covered_monitor(primary) {
                win32::show_window_hidden(primary, true);
            }
        }
        let sec_cls = to_wide("Shell_SecondaryTrayWnd");
        let mut sec = HWND::default();
        loop {
            let Ok(h) = (unsafe { FindWindowExW(HWND::default(), sec, PCWSTR(sec_cls.as_ptr()), PCWSTR::null()) }) else {
                break;
            };
            if h.is_invalid() {
                break;
            }
            if win32::is_visible(h) && self.is_tray_on_covered_monitor(h) {
                win32::show_window_hidden(h, true);
            }
            sec = h;
        }
    }

    pub fn set_native_taskbar_hidden(&mut self, hide: bool, covered_devices: &[String]) {
        self.native_hidden = hide;
        self.covered_monitors = covered_devices.iter().map(|s| s.to_lowercase()).collect();

        if let Some(primary) = self.find_explorer_primary_tray() {
            let hide_this = hide && self.is_tray_on_covered_monitor(primary);
            win32::show_window_hidden(primary, hide_this);
        }

        let sec_cls = to_wide("Shell_SecondaryTrayWnd");
        let mut sec = HWND::default();
        loop {
            let Ok(h) = (unsafe { FindWindowExW(HWND::default(), sec, PCWSTR(sec_cls.as_ptr()), PCWSTR::null()) }) else {
                break;
            };
            if h.is_invalid() {
                break;
            }
            let hide_this = hide && self.is_tray_on_covered_monitor(h);
            win32::show_window_hidden(h, hide_this);
            sec = h;
        }
    }

    pub fn update_primary_work_area(&mut self, reserve: bool, pos: BarPosition, reserved_height_px: i32) {
        let Some(primary) = win32::primary_monitor() else {
            return;
        };
        let b = primary.bounds;
        let target = if !reserve || reserved_height_px <= 0 {
            if self.native_hidden {
                b
            } else if let Some(orig) = self.original_primary_work_area {
                orig
            } else {
                return;
            }
        } else if pos == BarPosition::Top {
            RECT { left: b.left, top: b.top + reserved_height_px, right: b.right, bottom: b.bottom }
        } else {
            RECT { left: b.left, top: b.top, right: b.right, bottom: b.bottom - reserved_height_px }
        };

        if let Some(cur) = win32::get_work_area() {
            if cur == target {
                return;
            }
        }
        win32::set_work_area(target);
        self.work_area_modified = true;
    }

    pub fn restore_windows_taskbar(&mut self) {
        self.native_hidden = false;
        self.set_native_taskbar_hidden(false, &[]);
        if self.work_area_modified {
            if let Some(orig) = self.original_primary_work_area {
                win32::set_work_area(orig);
            }
            self.work_area_modified = false;
        }
    }
}

impl Drop for NativeTaskbarService {
    fn drop(&mut self) {
        self.restore_windows_taskbar();
    }
}
