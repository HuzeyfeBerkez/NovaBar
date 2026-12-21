pub mod audio;
pub mod brightness;
pub mod icons;
pub mod media;
pub mod radios;

use crate::config::{from_wide, to_wide};
use std::ffi::c_void;
use std::mem::size_of;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
    DWMWA_TRANSITIONS_FORCEDISABLED,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HDC, HMONITOR,
    MONITORINFOEXW, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    VIRTUAL_KEY, VK_D, VK_LWIN, VK_S, VK_SHIFT,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, GetClassNameW, GetCursorPos, GetForegroundWindow,
    GetWindowLongPtrW, GetWindowPlacement, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, IsZoomed, PostMessageW,
    SetForegroundWindow, ShowWindow, SystemParametersInfoW, GWL_EXSTYLE, GWL_STYLE,
    SPIF_SENDCHANGE, SPI_GETWORKAREA, SPI_SETWORKAREA, SW_HIDE, SW_MINIMIZE, SW_RESTORE, SW_SHOW,
    SW_SHOWMAXIMIZED, SW_SHOWNORMAL, WINDOWPLACEMENT, WM_CLOSE, WPF_RESTORETOMAXIMIZED,
};

#[derive(Debug, Clone)]
pub struct MonitorInfo {
    pub handle: HMONITOR,
    pub device_name: String,
    pub bounds: RECT,
    pub work_area: RECT,
    pub is_primary: bool,
    pub dpi_scale: f32,
}

impl MonitorInfo {
    pub fn width(&self) -> i32 {
        self.bounds.right - self.bounds.left
    }
    pub fn height(&self) -> i32 {
        self.bounds.bottom - self.bounds.top
    }
}

pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    unsafe extern "system" fn cb(hmon: HMONITOR, _hdc: HDC, _rect: *mut RECT, data: LPARAM) -> BOOL {
        let list = &mut *(data.0 as *mut Vec<MonitorInfo>);
        if let Some(info) = get_monitor_info(hmon) {
            list.push(info);
        }
        BOOL(1)
    }

    let mut list: Vec<MonitorInfo> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(HDC::default(), None, Some(cb), LPARAM(&mut list as *mut _ as isize));
    }
    list.sort_by_key(|m| (!m.is_primary, m.bounds.left, m.bounds.top));
    list
}

pub fn get_monitor_info(hmon: HMONITOR) -> Option<MonitorInfo> {
    unsafe {
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if !GetMonitorInfoW(hmon, &mut mi.monitorInfo as *mut _).as_bool() {
            return None;
        }
        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        let scale = (dpi_x as f32 / 96.0).max(1.0);
        Some(MonitorInfo {
            handle: hmon,
            device_name: from_wide(&mi.szDevice),
            bounds: mi.monitorInfo.rcMonitor,
            work_area: mi.monitorInfo.rcWork,
            is_primary: (mi.monitorInfo.dwFlags & 1) != 0,
            dpi_scale: scale,
        })
    }
}

pub fn monitor_from_hwnd(hwnd: HWND) -> Option<MonitorInfo> {
    unsafe {
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY);
        get_monitor_info(hmon)
    }
}

pub fn monitor_from_point(pt: POINT) -> Option<MonitorInfo> {
    unsafe {
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
        get_monitor_info(hmon)
    }
}

pub fn primary_monitor() -> Option<MonitorInfo> {
    enumerate_monitors().into_iter().find(|m| m.is_primary)
}

pub fn get_cursor_pos() -> POINT {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    pt
}

pub fn get_work_area() -> Option<RECT> {
    let mut r = RECT::default();
    unsafe {
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut r as *mut _ as *mut c_void), Default::default()).is_ok() {
            return Some(r);
        }
    }
    None
}

pub fn set_work_area(mut rect: RECT) {
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_SETWORKAREA,
            0,
            Some(&mut rect as *mut _ as *mut c_void),
            SPIF_SENDCHANGE,
        );
    }
}

pub fn get_window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    unsafe {
        let n = GetWindowTextW(hwnd, &mut buf);
        if n > 0 {
            String::from_utf16_lossy(&buf[..n as usize])
        } else {
            String::new()
        }
    }
}

pub fn get_window_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    unsafe {
        let n = GetClassNameW(hwnd, &mut buf);
        if n > 0 {
            String::from_utf16_lossy(&buf[..n as usize])
        } else {
            String::new()
        }
    }
}

pub fn get_window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    pid
}

pub fn is_window_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut _ as *mut c_void,
            size_of::<u32>() as u32,
        )
        .is_ok()
            && cloaked != 0
    }
}

pub fn get_window_extended_bounds(hwnd: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe {
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut _ as *mut c_void,
            size_of::<RECT>() as u32,
        )
        .is_ok()
        {
            return Some(r);
        }
        if GetWindowRect(hwnd, &mut r).is_ok() {
            return Some(r);
        }
    }
    None
}

pub fn get_process_exe_path(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut size).is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(handle);
        if ok && size > 0 {
            String::from_utf16_lossy(&buf[..size as usize])
        } else {
            String::new()
        }
    }
}

/// Returns the packaged AppUserModelId (AUMID) for Store/UWP processes, or empty string for Win32 apps.
pub fn get_process_aumid(pid: u32) -> String {
    use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
    if pid == 0 {
        return String::new();
    }
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut len: u32 = 260;
        let mut buf = [0u16; 260];
        let err = GetApplicationUserModelId(handle, &mut len, PWSTR(buf.as_mut_ptr()));
        let _ = windows::Win32::Foundation::CloseHandle(handle);
        if err.0 == 0 && len > 1 {
            let n = (len as usize).saturating_sub(1).min(buf.len());
            String::from_utf16_lossy(&buf[..n])
        } else {
            String::new()
        }
    }
}

pub fn shell_execute(file: &str, args: &str, dir: &str) {
    if file.trim().is_empty() {
        return;
    }
    // Store/UWP apps pinned as `shell:AppsFolder\<AUMID>` launch most reliably via explorer.exe
    if file.to_ascii_lowercase().starts_with("shell:") {
        unsafe {
            let verb = to_wide("open");
            let exp = to_wide("explorer.exe");
            let arg = to_wide(file);
            let _ = ShellExecuteW(
                HWND::default(),
                PCWSTR(verb.as_ptr()),
                PCWSTR(exp.as_ptr()),
                PCWSTR(arg.as_ptr()),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
        }
        return;
    }
    unsafe {
        let verb = to_wide("open");
        let f = to_wide(file);
        let a = to_wide(args);
        let d = to_wide(dir);
        let _ = ShellExecuteW(
            HWND::default(),
            PCWSTR(verb.as_ptr()),
            PCWSTR(f.as_ptr()),
            if args.is_empty() { PCWSTR::null() } else { PCWSTR(a.as_ptr()) },
            if dir.is_empty() { PCWSTR::null() } else { PCWSTR(d.as_ptr()) },
            SW_SHOWNORMAL,
        );
    }
}

pub fn trigger_start_menu() {
    send_key_combo(&[VK_LWIN]);
}

pub fn trigger_show_desktop() {
    send_key_combo(&[VK_LWIN, VK_D]);
}

pub fn trigger_snipping_tool() {
    send_key_combo(&[VK_LWIN, VK_SHIFT, VK_S]);
}

fn send_key_combo(keys: &[VIRTUAL_KEY]) {
    let mut inputs = Vec::with_capacity(keys.len() * 2);
    for &vk in keys {
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: KEYBD_EVENT_FLAGS(0),
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
    }
    for &vk in keys.iter().rev() {
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
    }
    unsafe {
        let _ = SendInput(&inputs, size_of::<INPUT>() as i32);
    }
}

pub fn trim_working_set() {
    unsafe {
        let _ = EmptyWorkingSet(GetCurrentProcess());
    }
}

pub fn is_valid_window(hwnd: HWND) -> bool {
    unsafe { IsWindow(hwnd).as_bool() }
}

pub fn is_visible(hwnd: HWND) -> bool {
    unsafe { IsWindowVisible(hwnd).as_bool() }
}

pub fn is_minimized(hwnd: HWND) -> bool {
    unsafe { IsIconic(hwnd).as_bool() }
}

pub fn is_maximized(hwnd: HWND) -> bool {
    unsafe { IsZoomed(hwnd).as_bool() }
}

pub fn foreground_window() -> HWND {
    unsafe { GetForegroundWindow() }
}

pub fn window_style(hwnd: HWND) -> isize {
    unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) }
}

pub fn window_ex_style(hwnd: HWND) -> isize {
    unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) }
}

pub fn close_window(hwnd: HWND) {
    if is_valid_window(hwnd) {
        unsafe {
            let _ = PostMessageW(hwnd, WM_CLOSE, windows::Win32::Foundation::WPARAM(0), LPARAM(0));
        }
    }
}

pub fn set_dwm_transitions_disabled(hwnd: HWND, disabled: bool) {
    if !is_valid_window(hwnd) {
        return;
    }
    unsafe {
        let val: u32 = if disabled { 1 } else { 0 };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            &val as *const u32 as *const c_void,
            size_of::<u32>() as u32,
        );
    }
}

/// Brings an already-restored (non-minimized) window to the foreground cleanly without invoking ShowWindow.
pub fn focus_window_no_restore(hwnd: HWND) {
    if !is_valid_window(hwnd) {
        return;
    }
    unsafe {
        let _ = AllowSetForegroundWindow(u32::MAX);
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Estimates the restored screen bounds of a minimized window via `GetWindowPlacement`.
pub fn get_restored_window_rect(hwnd: HWND) -> Option<(MonitorInfo, RECT)> {
    if !is_valid_window(hwnd) {
        return None;
    }
    unsafe {
        let mut wp = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        if GetWindowPlacement(hwnd, &mut wp).is_err() {
            return None;
        }
        let nr = wp.rcNormalPosition;
        let center = POINT {
            x: (nr.left + nr.right) / 2,
            y: (nr.top + nr.bottom) / 2,
        };
        let mon = monitor_from_point(center)
            .or_else(|| monitor_from_hwnd(hwnd))
            .or_else(primary_monitor)?;

        let will_maximize = (wp.flags.0 & WPF_RESTORETOMAXIMIZED.0) != 0
            || wp.showCmd == SW_SHOWMAXIMIZED.0 as u32;
        if will_maximize {
            return Some((mon.clone(), mon.work_area));
        }

        // rcNormalPosition is in workspace coordinates; translate to screen coordinates
        let dx = mon.work_area.left - mon.bounds.left;
        let dy = mon.work_area.top - mon.bounds.top;
        let r = RECT {
            left: nr.left + dx,
            top: nr.top + dy,
            right: nr.right + dx,
            bottom: nr.bottom + dy,
        };
        if r.right - r.left >= 80 && r.bottom - r.top >= 60 {
            Some((mon, r))
        } else {
            None
        }
    }
}

pub fn minimize_window(hwnd: HWND) {
    if is_valid_window(hwnd) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
        }
    }
}

pub fn restore_and_focus_window(hwnd: HWND) {
    if !is_valid_window(hwnd) {
        return;
    }
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = AllowSetForegroundWindow(u32::MAX);
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
    }
}

pub fn maximize_or_restore(hwnd: HWND) {
    if !is_valid_window(hwnd) {
        return;
    }
    unsafe {
        let cmd = if IsZoomed(hwnd).as_bool() { SW_RESTORE } else { SW_SHOWMAXIMIZED };
        let _ = ShowWindow(hwnd, cmd);
        let _ = SetForegroundWindow(hwnd);
    }
}

pub fn show_window_hidden(hwnd: HWND, hide: bool) {
    unsafe {
        let _ = ShowWindow(hwnd, if hide { SW_HIDE } else { SW_SHOW });
    }
}

#[derive(Debug, Clone, Copy)]
pub struct LocalDateTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub weekday_mon0: u32, // 0 = Monday .. 6 = Sunday
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

pub fn local_now() -> LocalDateTime {
    let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    // SYSTEMTIME wDayOfWeek: 0=Sunday, 1=Monday..6=Saturday -> convert to Mon=0..Sun=6
    let mon0 = if st.wDayOfWeek == 0 { 6 } else { (st.wDayOfWeek - 1) as u32 };
    LocalDateTime {
        year: st.wYear as i32,
        month: st.wMonth as u32,
        day: st.wDay as u32,
        weekday_mon0: mon0,
        hour: st.wHour as u32,
        minute: st.wMinute as u32,
        second: st.wSecond as u32,
    }
}

pub fn is_leap_year(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0)
}

pub fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if is_leap_year(y) { 29 } else { 28 },
        _ => 30,
    }
}

pub fn day_of_year(y: i32, m: u32, d: u32) -> u32 {
    let mut sum = d;
    for mm in 1..m {
        sum += days_in_month(y, mm);
    }
    sum
}

/// Sakamoto algorithm: returns 0 = Monday .. 6 = Sunday for any Gregorian date.
pub fn weekday_mon0_for_date(y: i32, m: u32, d: u32) -> u32 {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let yy = if m < 3 { y - 1 } else { y };
    let sun0 = (yy + yy / 4 - yy / 100 + yy / 400 + T[(m.clamp(1, 12) - 1) as usize] + d as i32).rem_euclid(7) as u32;
    if sun0 == 0 { 6 } else { sun0 - 1 }
}

pub fn iso_week_number(y: i32, m: u32, d: u32) -> u32 {
    let doy = day_of_year(y, m, d) as i32;
    let dow = weekday_mon0_for_date(y, m, d) as i32 + 1; // 1..7
    ((doy - dow + 10) / 7).clamp(1, 53) as u32
}

