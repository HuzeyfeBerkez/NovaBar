use crate::config::{AppRuleAction, TaskbarConfig};
use crate::services::window_tracker::normalize_proc_name;
use crate::win32;
use std::collections::HashMap;
use std::path::Path;
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, WS_CAPTION, WS_THICKFRAME};

pub struct FullscreenRulesService {
    own_pid: u32,
    proc_cache: HashMap<u32, String>,
    pub should_hide: bool,
    pub active_reason: String,
}

impl FullscreenRulesService {
    pub fn new() -> Self {
        Self {
            own_pid: std::process::id(),
            proc_cache: HashMap::new(),
            should_hide: false,
            active_reason: String::new(),
        }
    }

    /// Returns true if visibility state changed.
    pub fn evaluate(&mut self, cfg: &TaskbarConfig) -> bool {
        let fg = win32::foreground_window();
        let mut next_hide = false;
        let mut reason = String::new();

        if !fg.is_invalid() && win32::is_visible(fg) {
            let pid = win32::get_window_pid(fg);
            if pid != 0 && pid != self.own_pid {
                let cls = win32::get_window_class_name(fg);
                let is_desktop = matches!(
                    cls.as_str(),
                    "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
                );
                if !is_desktop {
                    let proc_name = self.cached_proc_name(pid);

                    if let Some(rule) = cfg.app_rules.iter().find(|r| {
                        r.enabled
                            && !r.process_name.trim().is_empty()
                            && normalize_proc_name(&r.process_name).eq_ignore_ascii_case(&proc_name)
                    }) {
                        match rule.action {
                            AppRuleAction::HideTaskbar => {
                                next_hide = true;
                                reason = format!("Kural: {}", proc_name);
                            }
                            AppRuleAction::AlwaysShowTaskbar => {
                                next_hide = false;
                                reason.clear();
                            }
                            AppRuleAction::ExcludeFromTaskbar => {}
                        }
                    } else if cfg.hide_on_fullscreen && is_true_fullscreen_app(fg, cfg) {
                        next_hide = true;
                        reason = format!("Tam ekran: {}", proc_name);
                    }
                }
            }
        }

        if next_hide != self.should_hide || reason != self.active_reason {
            self.should_hide = next_hide;
            self.active_reason = reason;
            true
        } else {
            false
        }
    }

    fn cached_proc_name(&mut self, pid: u32) -> String {
        if let Some(s) = self.proc_cache.get(&pid) {
            return s.clone();
        }
        if self.proc_cache.len() > 100 {
            self.proc_cache.clear();
        }
        let exe = win32::get_process_exe_path(pid);
        let name = Path::new(&exe)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        self.proc_cache.insert(pid, name.clone());
        name
    }
}

fn is_true_fullscreen_app(hwnd: windows::Win32::Foundation::HWND, cfg: &TaskbarConfig) -> bool {
    let shell_fs = unsafe {
        SHQueryUserNotificationState()
            .map(|st| st == QUNS_RUNNING_D3D_FULL_SCREEN || st == QUNS_BUSY || st == QUNS_PRESENTATION_MODE)
            .unwrap_or(false)
    };
    if !shell_fs {
        return false;
    }

    let style = win32::window_style(hwnd) as u32;
    let has_caption = (style & WS_CAPTION.0) == WS_CAPTION.0;
    let has_thick = (style & WS_THICKFRAME.0) != 0;
    if has_caption && has_thick {
        return false;
    }
    if win32::is_maximized(hwnd) && has_thick {
        return false;
    }

    let mut r = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut r) }.is_err() {
        return false;
    }
    if r.right <= r.left || r.bottom <= r.top {
        return false;
    }

    let Some(mon) = win32::monitor_from_hwnd(hwnd) else {
        return false;
    };
    let b = mon.bounds;
    let covers = r.left <= b.left && r.top <= b.top && r.right >= b.right && r.bottom >= b.bottom;
    if !covers {
        return false;
    }

    if !cfg.show_on_all_monitors && !cfg.target_monitor_device.eq_ignore_ascii_case("Primary") {
        return mon.device_name.eq_ignore_ascii_case(&cfg.target_monitor_device);
    }

    true
}
