use windows::Win32::Devices::Display::{
    DestroyPhysicalMonitors, GetMonitorBrightness, GetNumberOfPhysicalMonitorsFromHMONITOR,
    GetPhysicalMonitorsFromHMONITOR, SetMonitorBrightness, PHYSICAL_MONITOR,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTOPRIMARY};

pub fn try_get_brightness(hwnd: HWND) -> Option<i32> {
    unsafe {
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY);
        if hmon.is_invalid() {
            return None;
        }
        let mut count = 0u32;
        if GetNumberOfPhysicalMonitorsFromHMONITOR(hmon, &mut count).is_err() || count == 0 {
            return None;
        }
        let mut monitors = vec![PHYSICAL_MONITOR::default(); count as usize];
        if GetPhysicalMonitorsFromHMONITOR(hmon, &mut monitors).is_err() {
            return None;
        }
        let mut min_b = 0u32;
        let mut cur_b = 0u32;
        let mut max_b = 0u32;
        let ok = GetMonitorBrightness(monitors[0].hPhysicalMonitor, &mut min_b, &mut cur_b, &mut max_b) != 0;
        let _ = DestroyPhysicalMonitors(&monitors);
        if ok && max_b > min_b {
            let pct = (((cur_b - min_b) as f64 / (max_b - min_b) as f64) * 100.0).round() as i32;
            Some(pct.clamp(0, 100))
        } else {
            None
        }
    }
}

pub fn try_set_brightness(hwnd: HWND, percent: i32) -> bool {
    unsafe {
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY);
        if hmon.is_invalid() {
            return false;
        }
        let mut count = 0u32;
        if GetNumberOfPhysicalMonitorsFromHMONITOR(hmon, &mut count).is_err() || count == 0 {
            return false;
        }
        let mut monitors = vec![PHYSICAL_MONITOR::default(); count as usize];
        if GetPhysicalMonitorsFromHMONITOR(hmon, &mut monitors).is_err() {
            return false;
        }
        let mut min_b = 0u32;
        let mut cur_b = 0u32;
        let mut max_b = 0u32;
        let mut set_ok = false;
        if GetMonitorBrightness(monitors[0].hPhysicalMonitor, &mut min_b, &mut cur_b, &mut max_b) != 0 && max_b > min_b {
            let target = (min_b as f64 + (percent.clamp(0, 100) as f64 / 100.0) * (max_b - min_b) as f64).round() as u32;
            set_ok = SetMonitorBrightness(monitors[0].hPhysicalMonitor, target) != 0;
        }
        let _ = DestroyPhysicalMonitors(&monitors);
        set_ok
    }
}
