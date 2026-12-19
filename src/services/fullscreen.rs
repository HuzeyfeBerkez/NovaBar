use crate::config::TaskbarConfig;
use crate::win32;
use std::collections::HashSet;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowRect, WS_CAPTION, WS_EX_TOOLWINDOW, WS_THICKFRAME,
};

/// Pure Windows-identical per-monitor fullscreen detector.
/// - Detects borderless fullscreen games (PoE2, Valorant, CS2, Unity/Unreal, etc.),
///   exclusive DirectX/Vulkan fullscreen games, and F11 browser/YouTube fullscreen videos.
/// - NEVER false-triggers on normal maximized desktop apps (Chrome, Antigravity, Discord, Spotify, Explorer).
/// - Works independently per monitor (fullscreen on Monitor 1 hides Monitor 1's dock without breaking Monitor 2).
pub struct FullscreenService {
    own_pid: u32,
    pub fullscreen_monitors: HashSet<String>,
}

impl FullscreenService {
    pub fn new() -> Self {
        Self {
            own_pid: std::process::id(),
            fullscreen_monitors: HashSet::new(),
        }
    }

    pub fn is_monitor_fullscreen(&self, device_name: &str) -> bool {
        self.fullscreen_monitors
            .contains(&device_name.to_lowercase())
    }

    pub fn any_fullscreen(&self) -> bool {
        !self.fullscreen_monitors.is_empty()
    }

    /// Evaluates which monitors currently have a fullscreen window covering them.
    /// Returns `true` if the set of fullscreen monitors changed.
    pub fn evaluate(&mut self, cfg: &TaskbarConfig) -> bool {
        let mut next: HashSet<String> = HashSet::new();

        if cfg.hide_on_fullscreen {
            let monitors = win32::enumerate_monitors();
            if !monitors.is_empty() {
                let shell_d3d_fs = unsafe {
                    SHQueryUserNotificationState()
                        .map(|st| {
                            st == QUNS_RUNNING_D3D_FULL_SCREEN
                                || st == QUNS_BUSY
                                || st == QUNS_PRESENTATION_MODE
                        })
                        .unwrap_or(false)
                };

                // EnumWindows walks top-level windows in exact top-to-bottom Z-order!
                // For each monitor, the FIRST substantial non-NovaBar visible window determines
                // whether that monitor is currently occupied by a fullscreen app or a normal desktop app.
                let mut decided_monitors: HashSet<String> = HashSet::new();
                let mut raw_hwnds: Vec<HWND> = Vec::with_capacity(48);
                unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
                    let v = &mut *(lparam.0 as *mut Vec<HWND>);
                    v.push(hwnd);
                    BOOL(1)
                }
                unsafe {
                    let _ = EnumWindows(Some(enum_cb), LPARAM(&mut raw_hwnds as *mut _ as isize));
                }

                let fg = win32::foreground_window();

                for hwnd in raw_hwnds {
                    if decided_monitors.len() >= monitors.len() {
                        break;
                    }
                    if !win32::is_visible(hwnd)
                        || win32::is_minimized(hwnd)
                        || win32::is_window_cloaked(hwnd)
                    {
                        continue;
                    }
                    let pid = win32::get_window_pid(hwnd);
                    if pid == 0 || pid == self.own_pid {
                        continue;
                    }

                    let ex = win32::window_ex_style(hwnd) as u32;
                    // Skip invisible/helper toolbars & tiny overlays
                    if (ex & WS_EX_TOOLWINDOW.0) != 0 {
                        continue;
                    }

                    let cls = win32::get_window_class_name(hwnd);
                    if is_desktop_or_shell_class(&cls) {
                        // Reached the desktop wallpaper on remaining monitors -> not fullscreen
                        continue;
                    }

                    let mut r = RECT::default();
                    if unsafe { GetWindowRect(hwnd, &mut r) }.is_err() {
                        continue;
                    }
                    let w = r.right - r.left;
                    let h = r.bottom - r.top;
                    if w < 300 || h < 200 {
                        continue;
                    }

                    // Determine which monitor this window primarily occupies
                    let Some(mon) = win32::monitor_from_hwnd(hwnd) else {
                        continue;
                    };
                    let mon_key = mon.device_name.to_lowercase();
                    if decided_monitors.contains(&mon_key) {
                        continue;
                    }

                    let b = mon.bounds;
                    let covers_monitor = r.left <= b.left + 1
                        && r.top <= b.top + 1
                        && r.right >= b.right - 1
                        && r.bottom >= b.bottom - 1;

                    if covers_monitor && is_window_fullscreen_style(hwnd, hwnd == fg && shell_d3d_fs)
                    {
                        next.insert(mon_key.clone());
                        decided_monitors.insert(mon_key);
                    } else {
                        // A normal non-fullscreen window is above everything else on this monitor.
                        // However, ignore small floating overlays/notifications (< 50% monitor area)
                        // so a Discord overlay or small popup doesn't falsely un-hide the dock over a fullscreen game!
                        let mon_area = ((b.right - b.left) as i64 * (b.bottom - b.top) as i64).max(1);
                        let win_area = (w as i64 * h as i64).max(0);
                        let is_topmost = (ex & windows::Win32::UI::WindowsAndMessaging::WS_EX_TOPMOST.0) != 0;
                        if !is_topmost && (win_area * 100 / mon_area) >= 45 {
                            decided_monitors.insert(mon_key);
                        }
                    }
                }
            }
        }

        if next != self.fullscreen_monitors {
            self.fullscreen_monitors = next;
            true
        } else {
            false
        }
    }
}

fn is_desktop_or_shell_class(cls: &str) -> bool {
    matches!(
        cls,
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Windows.UI.Core.CoreWindow"
            | "ApplicationManager_DesktopShellWindow"
            | "EdgeUiInputTopWndClass"
            | "ForegroundStaging"
            | "TaskListThumbnailWnd"
    )
}

/// Exact Windows Shell fullscreen style discrimination:
/// - Normal maximized desktop apps (Chrome, Antigravity, Discord, Spotify, VS Code, Explorer)
///   ALWAYS have WS_CAPTION (0x00C00000) and/or WS_THICKFRAME (0x00040000) + IsZoomed.
/// - Borderless fullscreen games (PoE2, Valorant, CS2, Unreal/Unity) & F11 browser videos
///   strip WS_CAPTION and WS_THICKFRAME and fill the entire monitor bounds.
fn is_window_fullscreen_style(hwnd: HWND, shell_reports_d3d_fs: bool) -> bool {
    let style = win32::window_style(hwnd) as u32;
    let has_caption = (style & WS_CAPTION.0) == WS_CAPTION.0;
    let has_thick_frame = (style & WS_THICKFRAME.0) != 0;
    let is_zoomed = win32::is_maximized(hwnd);

    // Normal desktop window with titlebar + resize frame -> NEVER fullscreen
    if has_caption && has_thick_frame {
        return false;
    }
    // Normal maximized window with resize frame -> NEVER fullscreen
    if is_zoomed && has_thick_frame {
        return false;
    }

    // If Shell explicitly confirms exclusive D3D fullscreen / presentation mode -> TRUE
    if shell_reports_d3d_fs {
        return true;
    }

    // Borderless fullscreen game or F11 fullscreen app: covers 100% of monitor AND has NO caption and NO thick resize frame!
    if !has_caption && !has_thick_frame {
        return true;
    }

    false
}
