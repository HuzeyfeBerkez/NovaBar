#![windows_subsystem = "windows"]
#![allow(dead_code)]

mod config;
mod gfx;
mod services;
mod ui;
mod win32;

use crate::config::to_wide;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, ShowWindow, SW_SHOW};

fn restore_taskbar_emergency() {
    unsafe {
        let p_cls = to_wide("Shell_TrayWnd");
        let own_pid = std::process::id();
        let mut cur = windows::Win32::Foundation::HWND::default();
        while let Ok(h) = FindWindowExW(windows::Win32::Foundation::HWND::default(), cur, PCWSTR(p_cls.as_ptr()), PCWSTR::null()) {
            if h.is_invalid() {
                break;
            }
            if win32::get_window_pid(h) != own_pid {
                let _ = ShowWindow(h, SW_SHOW);
            }
            cur = h;
        }
        let s_cls = to_wide("Shell_SecondaryTrayWnd");
        cur = windows::Win32::Foundation::HWND::default();
        while let Ok(h) = FindWindowExW(windows::Win32::Foundation::HWND::default(), cur, PCWSTR(s_cls.as_ptr()), PCWSTR::null()) {
            if h.is_invalid() {
                break;
            }
            let _ = ShowWindow(h, SW_SHOW);
            cur = h;
        }
    }
}

fn main() {
    // Panic safety hook: always restore Windows native taskbar if anything unexpected happens!
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_taskbar_emergency();
        let log_dir = config::config_dir();
        let _ = std::fs::create_dir_all(&log_dir);
        let _ = std::fs::write(log_dir.join("error.log"), format!("NovaBar Rust Panic: {}", info));
        prev_hook(info);
    }));

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    // Single-instance mutex (same name as v1.1.0 so C# and Rust instances never collide!)
    let mutex_name = to_wide("Global\\NovaBar_SingleInstance_Mutex_v1");
    let _mutex_guard = unsafe {
        let h = CreateMutexW(None, true, PCWSTR(mutex_name.as_ptr()));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        h.ok()
    };

    ui::app::run();
}
