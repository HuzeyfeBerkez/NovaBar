pub mod app;
pub mod context_menu;
pub mod dock;
pub mod flyouts;
pub mod preview;
pub mod settings;
pub mod spotlight;

use crate::config::to_wide;
use crate::gfx::theme::RectF;
use std::mem::size_of;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmExtendFrameIntoClientArea;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, LoadCursorW, RegisterClassExW, CS_HREDRAW, CS_VREDRAW, IDC_ARROW,
    WINDOW_EX_STYLE, WINDOW_STYLE, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

#[derive(Debug, Clone)]
pub struct HitRegion<T> {
    pub rect: RectF,
    pub action: T,
}

pub fn register_window_class(
    class_name: &str,
    wnd_proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
) {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let cls = to_wide(class_name);
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst.into(),
            hCursor: cursor,
            lpszClassName: PCWSTR(cls.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&wc);
    }
}

/// Creates a tiny hidden top-level Win32 controller window with zero GPU/DirectComposition resources.
/// Never destroyed across monitor or GPU driver resets, so it permanently receives broadcast messages
/// (`WM_DISPLAYCHANGE`, `TaskbarCreated`, `WM_POWERBROADCAST`), hotkeys, `SHELLHOOK`, and timers!
pub fn create_controller_window(class_name: &str) -> Option<HWND> {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let cls = to_wide(class_name);
        let ttl = to_wide("NovaBar_Controller");
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PCWSTR(cls.as_ptr()),
            PCWSTR(ttl.as_ptr()),
            WS_POPUP,
            -32000,
            -32000,
            1,
            1,
            HWND::default(),
            None,
            hinst,
            None,
        )
        .ok()
    }
}

pub fn create_dcomp_popup(
    class_name: &str,
    title: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    activatable: bool,
) -> Option<HWND> {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let cls = to_wide(class_name);
        let ttl = to_wide(title);
        let mut ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP;
        if !activatable {
            ex |= WS_EX_NOACTIVATE;
        }
        CreateWindowExW(
            ex,
            PCWSTR(cls.as_ptr()),
            PCWSTR(ttl.as_ptr()),
            WS_POPUP,
            x,
            y,
            w.max(2),
            h.max(2),
            HWND::default(),
            None,
            hinst,
            None,
        )
        .ok()
    }
}

/// Creates a transparent glass popup compatible with BOTH DirectComposition AND `DwmRegisterThumbnail`
/// (omits `WS_EX_NOREDIRECTIONBITMAP` and extends glass frame across the full client area).
pub fn create_dwm_thumb_popup(
    class_name: &str,
    title: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> Option<HWND> {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let cls = to_wide(class_name);
        let ttl = to_wide(title);
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
        let hwnd = CreateWindowExW(
            ex,
            PCWSTR(cls.as_ptr()),
            PCWSTR(ttl.as_ptr()),
            WS_POPUP,
            x,
            y,
            w.max(2),
            h.max(2),
            HWND::default(),
            None,
            hinst,
            None,
        )
        .ok()?;
        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        Some(hwnd)
    }
}

pub fn create_normal_dcomp_window(
    class_name: &str,
    title: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> Option<HWND> {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let cls = to_wide(class_name);
        let ttl = to_wide(title);
        let ex: WINDOW_EX_STYLE = WS_EX_NOREDIRECTIONBITMAP;
        let style: WINDOW_STYLE = WS_POPUP;
        CreateWindowExW(
            ex,
            PCWSTR(cls.as_ptr()),
            PCWSTR(ttl.as_ptr()),
            style,
            x,
            y,
            w.max(100),
            h.max(100),
            HWND::default(),
            None,
            hinst,
            None,
        )
        .ok()
    }
}

pub fn loword_i16(lparam: LPARAM) -> i32 {
    (lparam.0 as u32 & 0xFFFF) as i16 as i32
}

pub fn hiword_i16(lparam: LPARAM) -> i32 {
    ((lparam.0 as u32 >> 16) & 0xFFFF) as i16 as i32
}
