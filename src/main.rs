#![windows_subsystem = "windows"]
#![allow(dead_code)]

mod config;
mod gfx;
mod i18n;
mod services;
mod ui;
mod win32;

use crate::config::to_wide;
use std::os::windows::process::CommandExt;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HWND, RECT};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::{
    CreateMutexW, OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, ShowWindow, SW_SHOW};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn restore_taskbar_emergency(work_area: Option<RECT>) {
    unsafe {
        let p_cls = to_wide("Shell_TrayWnd");
        let own_pid = std::process::id();
        let mut cur = HWND::default();
        while let Ok(h) = FindWindowExW(HWND::default(), cur, PCWSTR(p_cls.as_ptr()), PCWSTR::null()) {
            if h.is_invalid() {
                break;
            }
            if win32::get_window_pid(h) != own_pid {
                let _ = ShowWindow(h, SW_SHOW);
            }
            cur = h;
        }
        let s_cls = to_wide("Shell_SecondaryTrayWnd");
        cur = HWND::default();
        while let Ok(h) = FindWindowExW(HWND::default(), cur, PCWSTR(s_cls.as_ptr()), PCWSTR::null()) {
            if h.is_invalid() {
                break;
            }
            let _ = ShowWindow(h, SW_SHOW);
            cur = h;
        }
    }
    if let Some(wa) = work_area {
        win32::set_work_area(wa);
    }
}

/// Zero-CPU kernel watchdog: sleeps inside WaitForSingleObject(parent, INFINITE) using 0.00% CPU.
/// The exact millisecond NovaBar exits (even if force-killed in Task Manager!), Windows' native taskbar is restored!
fn run_watchdog_if_requested() -> bool {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|s| s.as_str()) != Some("--watchdog") {
        return false;
    }
    let parent_pid: u32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
    let orig_wa = if args.len() >= 7 {
        match (
            args[3].parse::<i32>(),
            args[4].parse::<i32>(),
            args[5].parse::<i32>(),
            args[6].parse::<i32>(),
        ) {
            (Ok(left), Ok(top), Ok(right), Ok(bottom)) => Some(RECT { left, top, right, bottom }),
            _ => None,
        }
    } else {
        None
    };

    if parent_pid != 0 {
        win32::trim_working_set();
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, parent_pid) {
                let _ = WaitForSingleObject(h, INFINITE);
                let _ = CloseHandle(h);
            }
        }
    }

    // Small safety wait to let a clean shutdown finish, then guarantee Windows taskbar is visible
    std::thread::sleep(std::time::Duration::from_millis(80));
    restore_taskbar_emergency(orig_wa);
    true
}

fn spawn_watchdog(orig_wa: Option<RECT>) {
    let Ok(exe) = std::env::current_exe() else { return };
    let pid = std::process::id().to_string();
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--watchdog").arg(&pid);
    if let Some(wa) = orig_wa {
        cmd.arg(wa.left.to_string())
            .arg(wa.top.to_string())
            .arg(wa.right.to_string())
            .arg(wa.bottom.to_string());
    }
    let _ = cmd.creation_flags(CREATE_NO_WINDOW).spawn();
}

fn main() {
    if run_watchdog_if_requested() {
        return;
    }

    let orig_wa = win32::get_work_area();

    // Panic safety hook: always restore Windows native taskbar if anything unexpected happens!
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_taskbar_emergency(orig_wa);
        let log_dir = config::config_dir();
        let _ = std::fs::create_dir_all(&log_dir);
        let _ = std::fs::write(log_dir.join("error.log"), format!("NovaBar Rust Panic: {}", info));
        prev_hook(info);
    }));

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    // Single-instance mutex
    let mutex_name = to_wide("Global\\NovaBar_SingleInstance_Mutex_v1");
    let _mutex_guard = unsafe {
        let h = CreateMutexW(None, true, PCWSTR(mutex_name.as_ptr()));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        h.ok()
    };

    // Spawn zero-CPU watchdog so even force-killing NovaBar immediately restores Windows' taskbar!
    let is_test_flag = std::env::args().any(|a| a.starts_with("--force-reveal") || a.starts_with("--open-"));
    if !is_test_flag {
        spawn_watchdog(orig_wa);
    }

    ui::app::run();
}
