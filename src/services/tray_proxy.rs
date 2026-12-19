use crate::config::{from_wide, to_wide};
use crate::win32;
use crate::win32::icons::{self, IconBitmap};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_ENUMERATE_SUB_KEYS, KEY_QUERY_VALUE,
};
use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DestroyWindow, EnumWindows,
    FindWindowExW, PostMessageW, RegisterClassExW, RegisterWindowMessageW, SendMessageTimeoutW,
    SendNotifyMessageW, SetForegroundWindow, SetWindowPos, HICON, HWND_BROADCAST, HWND_TOPMOST,
    SMTO_ABORTIFHUNG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WM_CONTEXTMENU, WM_COPYDATA,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP, WNDCLASSEXW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

const NIM_DELETE: u32 = 2;
const NIM_SETVERSION: u32 = 4;
const NIF_MESSAGE: u32 = 0x0000_0001;
const NIF_ICON: u32 = 0x0000_0002;
const NIF_TIP: u32 = 0x0000_0004;
const NIF_STATE: u32 = 0x0000_0008;
const NIS_HIDDEN: u32 = 0x0000_0001;
const NIN_SELECT: u32 = 0x0400;

#[derive(Debug, Clone)]
pub struct NativeTrayIconData {
    pub owner_hwnd: isize,
    pub uid: u32,
    pub callback_message: u32,
    pub version: u32,
    pub pid: u32,
    pub process_name: String,
    pub executable_path: String,
    pub tooltip: String,
    pub icon: Option<Arc<IconBitmap>>,
    pub is_hidden_state: bool,
}

impl NativeTrayIconData {
    pub fn hwnd(&self) -> HWND {
        HWND(self.owner_hwnd as *mut c_void)
    }
}

#[derive(Debug, Clone)]
pub struct BackgroundTrayApp {
    pub display_name: String,
    pub process_name: String,
    pub executable_path: String,
    pub pid: u32,
    pub icon: Option<Arc<IconBitmap>>,
    pub native_icon: Option<NativeTrayIconData>,
}

static TRAY_ICONS: OnceLock<Mutex<HashMap<(isize, u32), NativeTrayIconData>>> = OnceLock::new();
static EXPLORER_TRAY_HWND: OnceLock<Mutex<isize>> = OnceLock::new();
static PROXY_HWND_GLOBAL: OnceLock<Mutex<isize>> = OnceLock::new();

fn tray_icons() -> &'static Mutex<HashMap<(isize, u32), NativeTrayIconData>> {
    TRAY_ICONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn find_explorer_tray_skip_self() -> HWND {
    let own_pid = std::process::id();
    let cls = to_wide("Shell_TrayWnd");
    let mut cur = HWND::default();
    loop {
        let Ok(h) = (unsafe { FindWindowExW(HWND::default(), cur, PCWSTR(cls.as_ptr()), PCWSTR::null()) }) else {
            return HWND::default();
        };
        if h.is_invalid() {
            return HWND::default();
        }
        let pid = win32::get_window_pid(h);
        if pid != 0 && pid != own_pid {
            return h;
        }
        cur = h;
    }
}

unsafe extern "system" fn proxy_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if msg == WM_COPYDATA && lparam.0 != 0 {
            let cds = &*(lparam.0 as *const COPYDATASTRUCT);
            if cds.dwData == 1 && cds.cbData >= 36 && !cds.lpData.is_null() {
                parse_shell_tray_data(cds.lpData as *const u8, cds.cbData as usize);
            }

            // Always forward to Explorer's real Shell_TrayWnd so native Windows tray stays 100% synced
            let mut exp_raw = EXPLORER_TRAY_HWND
                .get_or_init(|| Mutex::new(0))
                .lock()
                .map(|g| *g)
                .unwrap_or(0);
            let mut exp = HWND(exp_raw as *mut c_void);
            if exp.is_invalid() || !win32::is_valid_window(exp) {
                exp = find_explorer_tray_skip_self();
                exp_raw = exp.0 as isize;
                if let Ok(mut g) = EXPLORER_TRAY_HWND.get_or_init(|| Mutex::new(0)).lock() {
                    *g = exp_raw;
                }
            }
            let my_raw = PROXY_HWND_GLOBAL
                .get_or_init(|| Mutex::new(0))
                .lock()
                .map(|g| *g)
                .unwrap_or(0);
            if !exp.is_invalid() && exp.0 as isize != my_raw {
                let mut fwd_res = 0usize;
                let _ = SendMessageTimeoutW(
                    exp,
                    WM_COPYDATA,
                    wparam,
                    lparam,
                    SMTO_ABORTIFHUNG,
                    120,
                    Some(&mut fwd_res),
                );
                return LRESULT(if fwd_res != 0 { fwd_res as isize } else { 1 });
            }
            return LRESULT(1);
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }))
    .unwrap_or_else(|_| DefWindowProcW(hwnd, msg, wparam, lparam))
}

unsafe fn read_u32(ptr: *const u8, off: usize) -> u32 {
    std::ptr::read_unaligned(ptr.add(off) as *const u32)
}

unsafe fn read_i32(ptr: *const u8, off: usize) -> i32 {
    std::ptr::read_unaligned(ptr.add(off) as *const i32)
}

unsafe fn parse_shell_tray_data(ptr: *const u8, cb_data: usize) {
    let nim_msg = read_u32(ptr, 4);
    let raw_hwnd32 = read_i32(ptr, 12);
    let owner_hwnd = HWND(raw_hwnd32 as isize as *mut c_void);
    let uid = read_u32(ptr, 16);
    let u_flags = read_u32(ptr, 20);
    let callback_msg = read_u32(ptr, 24);
    let raw_icon32 = read_i32(ptr, 28);
    let hicon = HICON(raw_icon32 as isize as *mut c_void);

    if owner_hwnd.is_invalid() {
        return;
    }
    let key = (owner_hwnd.0 as isize, uid);

    if nim_msg == NIM_DELETE {
        if let Ok(mut map) = tray_icons().lock() {
            map.remove(&key);
        }
        return;
    }

    let pid = win32::get_window_pid(owner_hwnd);
    if pid == 0 || pid == std::process::id() {
        return;
    }

    let icon_bmp = if (u_flags & NIF_ICON) != 0 && !hicon.is_invalid() {
        icons::hicon_to_bitmap(hicon).map(Arc::new)
    } else {
        None
    };

    let mut map = match tray_icons().lock() {
        Ok(m) => m,
        Err(_) => return,
    };

    let entry = map.entry(key).or_insert_with(|| {
        let exe_path = win32::get_process_exe_path(pid);
        let proc_name = Path::new(&exe_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        NativeTrayIconData {
            owner_hwnd: owner_hwnd.0 as isize,
            uid,
            callback_message: 0,
            version: 0,
            pid,
            process_name: proc_name,
            executable_path: exe_path,
            tooltip: String::new(),
            icon: None,
            is_hidden_state: false,
        }
    });

    if (u_flags & NIF_MESSAGE) != 0 && callback_msg != 0 {
        entry.callback_message = callback_msg;
    }
    if (u_flags & NIF_TIP) != 0 && cb_data >= 288 {
        let mut chars = [0u16; 128];
        for i in 0..128 {
            let c = std::ptr::read_unaligned(ptr.add(32 + i * 2) as *const u16);
            if c == 0 {
                break;
            }
            chars[i] = c;
        }
        let tip = from_wide(&chars).trim().to_string();
        if !tip.is_empty() {
            entry.tooltip = tip;
        }
    }
    if (u_flags & NIF_STATE) != 0 && cb_data >= 296 {
        let state = read_u32(ptr, 288);
        let mask = read_u32(ptr, 292);
        if (mask & NIS_HIDDEN) != 0 {
            entry.is_hidden_state = (state & NIS_HIDDEN) != 0;
        }
    }
    if nim_msg == NIM_SETVERSION && cb_data >= 812 {
        entry.version = read_u32(ptr, 808);
    }
    if icon_bmp.is_some() {
        entry.icon = icon_bmp;
    } else if entry.icon.is_none() && !entry.executable_path.is_empty() {
        entry.icon = icons::get_icon_for_file(&entry.executable_path);
    }
}

pub struct TrayProxyService {
    proxy_hwnd: HWND,
    taskbar_created_msg: u32,
}

impl TrayProxyService {
    pub fn new() -> Self {
        let msg_name = to_wide("TaskbarCreated");
        let msg = unsafe { RegisterWindowMessageW(PCWSTR(msg_name.as_ptr())) };
        Self {
            proxy_hwnd: HWND::default(),
            taskbar_created_msg: msg,
        }
    }

    pub fn start(&mut self) {
        if !self.proxy_hwnd.is_invalid() {
            return;
        }
        unsafe {
            let exp = find_explorer_tray_skip_self();
            if let Ok(mut g) = EXPLORER_TRAY_HWND.get_or_init(|| Mutex::new(0)).lock() {
                *g = exp.0 as isize;
            }

            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let cls_name = to_wide("Shell_TrayWnd");
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(proxy_wnd_proc),
                hInstance: hinst.into(),
                lpszClassName: PCWSTR(cls_name.as_ptr()),
                ..Default::default()
            };
            RegisterClassExW(&wc);

            let empty = to_wide("");
            let Ok(hwnd) = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                PCWSTR(cls_name.as_ptr()),
                PCWSTR(empty.as_ptr()),
                WS_POPUP,
                0,
                0,
                1,
                1,
                HWND::default(),
                None,
                hinst,
                None,
            ) else {
                return;
            };
            self.proxy_hwnd = hwnd;
            if let Ok(mut g) = PROXY_HWND_GLOBAL.get_or_init(|| Mutex::new(0)).lock() {
                *g = hwnd.0 as isize;
            }
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            let _ = SendNotifyMessageW(HWND_BROADCAST, self.taskbar_created_msg, WPARAM(0), LPARAM(0));
        }
    }

    pub fn rebroadcast_taskbar_created(&self) {
        if !self.proxy_hwnd.is_invalid() {
            unsafe {
                let _ = SendNotifyMessageW(HWND_BROADCAST, self.taskbar_created_msg, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn get_running_tray_apps(&self) -> Vec<BackgroundTrayApp> {
        let ignored: HashSet<&str> = [
            "explorer", "novabar", "svchost", "rundll32", "dllhost", "sihost", "ctfmon",
            "searchhost", "startmenuexperiencehost", "shellexperiencehost", "textinputhost",
            "runtimebroker", "applicationframehost", "taskmgr", "conhost", "dwm", "csrss",
            "phoneexperiencehost", "narrator", "securityhealthsystray",
        ]
        .into_iter()
        .collect();

        let mut results = Vec::new();
        let mut seen_exes: HashSet<String> = HashSet::new();

        // 1. Live captured icons via TrayProxy (full native right-click menu!)
        let live: Vec<NativeTrayIconData> = {
            if let Ok(mut map) = tray_icons().lock() {
                map.retain(|&(raw_h, _), _| win32::is_valid_window(HWND(raw_h as *mut c_void)));
                map.values().filter(|v| !v.is_hidden_state).cloned().collect()
            } else {
                Vec::new()
            }
        };

        for native in &live {
            if ignored.contains(native.process_name.to_lowercase().as_str()) {
                continue;
            }
            let dedupe = if !native.executable_path.is_empty() {
                native.executable_path.to_lowercase()
            } else {
                format!("{}:{}", native.owner_hwnd, native.uid)
            };
            if !seen_exes.insert(dedupe) {
                continue;
            }
            let display = if !native.tooltip.trim().is_empty() {
                clean_tooltip(&native.tooltip)
            } else if !native.process_name.is_empty() {
                native.process_name.clone()
            } else {
                "Uygulama".into()
            };
            results.push(BackgroundTrayApp {
                display_name: display,
                process_name: native.process_name.clone(),
                executable_path: native.executable_path.clone(),
                pid: native.pid,
                icon: native.icon.clone().or_else(|| icons::get_icon_for_file(&native.executable_path)),
                native_icon: Some(native.clone()),
            });
        }

        // 2. Fallback merge from HKCU\Control Panel\NotifyIconSettings for apps that ignored TaskbarCreated
        let (by_path, by_name) = read_notify_icon_registry();
        let pids = enumerate_running_pids();
        for pid in pids {
            if pid == 0 || pid == std::process::id() {
                continue;
            }
            let exe = win32::get_process_exe_path(pid);
            if exe.is_empty() {
                continue;
            }
            let exe_low = exe.to_lowercase();
            if seen_exes.contains(&exe_low) {
                continue;
            }
            let proc_name = Path::new(&exe)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            if ignored.contains(proc_name.to_lowercase().as_str()) {
                continue;
            }
            let file_name = Path::new(&exe)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_lowercase();
            let tip = by_path
                .get(&exe_low)
                .or_else(|| by_name.get(&file_name));
            let Some(tip_str) = tip else {
                continue;
            };
            seen_exes.insert(exe_low);
            let display = if !tip_str.trim().is_empty() {
                clean_tooltip(tip_str)
            } else {
                proc_name.clone()
            };
            let native_fallback = live.iter().find(|n| {
                (!n.executable_path.is_empty() && n.executable_path.eq_ignore_ascii_case(&exe))
                    || n.process_name.eq_ignore_ascii_case(&proc_name)
            }).cloned();

            results.push(BackgroundTrayApp {
                display_name: display,
                process_name: proc_name,
                executable_path: exe.clone(),
                pid,
                icon: native_fallback.as_ref().and_then(|n| n.icon.clone()).or_else(|| icons::get_icon_for_file(&exe)),
                native_icon: native_fallback,
            });
        }

        results.sort_by(|a, b| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()));
        results
    }

    pub fn send_native_right_click(icon: &NativeTrayIconData) -> bool {
        let oh = icon.hwnd();
        if oh.is_invalid() || icon.callback_message == 0 || !win32::is_valid_window(oh) {
            return false;
        }
        unsafe {
            let pt = win32::get_cursor_pos();
            let _ = AllowSetForegroundWindow(icon.pid);
            let _ = SetForegroundWindow(oh);
            if icon.version >= 4 {
                let wp = WPARAM(make_packed(pt.x, pt.y) as usize);
                let _ = PostMessageW(oh, icon.callback_message, wp, LPARAM(make_packed(WM_RBUTTONDOWN as i32, icon.uid as i32)));
                let _ = PostMessageW(oh, icon.callback_message, wp, LPARAM(make_packed(WM_RBUTTONUP as i32, icon.uid as i32)));
                let _ = PostMessageW(oh, icon.callback_message, wp, LPARAM(make_packed(WM_CONTEXTMENU as i32, icon.uid as i32)));
            } else {
                let wp = WPARAM(icon.uid as usize);
                let _ = PostMessageW(oh, icon.callback_message, wp, LPARAM(WM_RBUTTONDOWN as isize));
                let _ = PostMessageW(oh, icon.callback_message, wp, LPARAM(WM_RBUTTONUP as isize));
                let _ = PostMessageW(oh, icon.callback_message, wp, LPARAM(WM_CONTEXTMENU as isize));
            }
        }
        true
    }

    pub fn send_native_left_click(icon: &NativeTrayIconData) -> bool {
        let oh = icon.hwnd();
        if oh.is_invalid() || icon.callback_message == 0 || !win32::is_valid_window(oh) {
            return false;
        }
        unsafe {
            let pt = win32::get_cursor_pos();
            let _ = AllowSetForegroundWindow(icon.pid);
            let _ = SetForegroundWindow(oh);
            if icon.version >= 4 {
                let wp = WPARAM(make_packed(pt.x, pt.y) as usize);
                let _ = PostMessageW(oh, icon.callback_message, wp, LPARAM(make_packed(WM_LBUTTONDOWN as i32, icon.uid as i32)));
                let _ = PostMessageW(oh, icon.callback_message, wp, LPARAM(make_packed(WM_LBUTTONUP as i32, icon.uid as i32)));
                let _ = PostMessageW(oh, icon.callback_message, wp, LPARAM(make_packed(NIN_SELECT as i32, icon.uid as i32)));
            } else {
                let wp = WPARAM(icon.uid as usize);
                let _ = PostMessageW(oh, icon.callback_message, wp, LPARAM(WM_LBUTTONDOWN as isize));
                let _ = PostMessageW(oh, icon.callback_message, wp, LPARAM(WM_LBUTTONUP as isize));
                let _ = PostMessageW(oh, icon.callback_message, wp, LPARAM(WM_LBUTTONDBLCLK as isize));
            }
        }
        true
    }

    pub fn activate_or_open_tray_app(app: &BackgroundTrayApp) {
        struct Search {
            pid: u32,
            found: HWND,
        }
        unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> windows::Win32::Foundation::BOOL {
            let s = &mut *(lparam.0 as *mut Search);
            if win32::get_window_pid(hwnd) == s.pid {
                let title = win32::get_window_title(hwnd);
                if !title.trim().is_empty() {
                    let ex = win32::window_ex_style(hwnd) as u32;
                    if (ex & WS_EX_TOOLWINDOW.0) == 0 {
                        s.found = hwnd;
                        return windows::Win32::Foundation::BOOL(0);
                    }
                }
            }
            windows::Win32::Foundation::BOOL(1)
        }
        let mut search = Search { pid: app.pid, found: HWND::default() };
        unsafe {
            let _ = EnumWindows(Some(cb), LPARAM(&mut search as *mut _ as isize));
        }
        if !search.found.is_invalid() {
            win32::restore_and_focus_window(search.found);
        } else {
            win32::shell_execute(&app.executable_path, "", "");
        }
    }

    pub fn terminate_tray_app(app: &BackgroundTrayApp) {
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, app.pid) {
                let _ = TerminateProcess(h, 0);
                let _ = windows::Win32::Foundation::CloseHandle(h);
            }
        }
    }
}

impl Drop for TrayProxyService {
    fn drop(&mut self) {
        if !self.proxy_hwnd.is_invalid() {
            unsafe {
                let _ = DestroyWindow(self.proxy_hwnd);
                let _ = SendNotifyMessageW(HWND_BROADCAST, self.taskbar_created_msg, WPARAM(0), LPARAM(0));
            }
            self.proxy_hwnd = HWND::default();
        }
    }
}

fn make_packed(low: i32, high: i32) -> isize {
    (((high & 0xFFFF) << 16) | (low & 0xFFFF)) as isize
}

fn clean_tooltip(raw: &str) -> String {
    let first = raw.lines().next().unwrap_or(raw).trim();
    if first.chars().count() > 34 {
        let mut s: String = first.chars().take(33).collect();
        s.push('…');
        s
    } else {
        first.to_string()
    }
}

fn enumerate_running_pids() -> Vec<u32> {
    use windows::Win32::System::ProcessStatus::EnumProcesses;
    let mut pids = vec![0u32; 1024];
    let mut needed = 0u32;
    unsafe {
        if EnumProcesses(pids.as_mut_ptr(), (pids.len() * size_of::<u32>()) as u32, &mut needed).is_ok() {
            pids.truncate(needed as usize / size_of::<u32>());
        }
    }
    pids
}

fn read_notify_icon_registry() -> (HashMap<String, String>, HashMap<String, String>) {
    let mut by_path = HashMap::new();
    let mut by_name = HashMap::new();
    unsafe {
        let root_path = to_wide("Control Panel\\NotifyIconSettings");
        let mut hroot = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(root_path.as_ptr()),
            0,
            KEY_ENUMERATE_SUB_KEYS | KEY_QUERY_VALUE,
            &mut hroot,
        )
        .is_err()
        {
            return (by_path, by_name);
        }

        let mut idx = 0u32;
        let mut name_buf = [0u16; 256];
        loop {
            let mut name_len = name_buf.len() as u32;
            if RegEnumKeyExW(
                hroot,
                idx,
                windows::core::PWSTR(name_buf.as_mut_ptr()),
                &mut name_len,
                None,
                windows::core::PWSTR::null(),
                None,
                None,
            )
            .is_err()
            {
                break;
            }
            idx += 1;

            let sub_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
            let sub_w = to_wide(&sub_name);
            let mut hsub = HKEY::default();
            if RegOpenKeyExW(hroot, PCWSTR(sub_w.as_ptr()), 0, KEY_QUERY_VALUE, &mut hsub).is_ok() {
                if let Some(exe) = reg_read_string(hsub, "ExecutablePath") {
                    let tip = reg_read_string(hsub, "InitialTooltip").unwrap_or_default();
                    let low = exe.to_lowercase();
                    let fname = Path::new(&exe)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_lowercase();
                    if !by_path.contains_key(&low) || !tip.is_empty() {
                        by_path.insert(low, tip.clone());
                    }
                    if !fname.is_empty() && (!by_name.contains_key(&fname) || !tip.is_empty()) {
                        by_name.insert(fname, tip);
                    }
                }
                let _ = RegCloseKey(hsub);
            }
        }
        let _ = RegCloseKey(hroot);
    }
    (by_path, by_name)
}

unsafe fn reg_read_string(hkey: HKEY, name: &str) -> Option<String> {
    let wname = to_wide(name);
    let mut buf = [0u16; 512];
    let mut byte_len = (buf.len() * 2) as u32;
    if RegQueryValueExW(
        hkey,
        PCWSTR(wname.as_ptr()),
        None,
        None,
        Some(buf.as_mut_ptr() as *mut u8),
        Some(&mut byte_len),
    )
    .is_ok()
    {
        let chars = (byte_len as usize / 2).min(buf.len());
        let s = from_wide(&buf[..chars]).trim().to_string();
        if !s.is_empty() {
            return Some(s);
        }
    }
    None
}
