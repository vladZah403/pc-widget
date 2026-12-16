//! Which programs have a window, and closing a program as its × does: the
//! program gets WM_CLOSE, asks about unsaved work itself, and may refuse.

use std::ptr::null;

use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, GW_OWNER, GWL_EXSTYLE, GetClassNameW, GetWindow, GetWindowLongW,
    GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
    WS_EX_TOOLWINDOW,
};
use windows_sys::core::BOOL;

use crate::{from_wide, wide};

unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> BOOL {
    // SAFETY: `list` is the Vec of windows()
    unsafe { (*(list as *mut Vec<HWND>)).push(hwnd) };
    1
}

/// A window somebody works in: visible, with a title, on this desktop, not a
/// dialog and not a tool panel.
fn is_app_window(hwnd: HWND) -> bool {
    unsafe {
        if IsWindowVisible(hwnd) == 0
            || !GetWindow(hwnd, GW_OWNER).is_null()
            || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0
            || GetWindowTextLengthW(hwnd) == 0
        {
            return false;
        }
        // a suspended Store app's window is "visible", but hidden by the shell
        let mut cloaked = 0u32;
        DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, &mut cloaked as *mut u32 as *mut _, 4);
        cloaked == 0
    }
}

/// The program a window belongs to ("chrome"). A Store app's frame is
/// Windows' own process: the app is behind the window inside it.
fn program_of(hwnd: HWND) -> Option<String> {
    let mut owner = hwnd;
    unsafe {
        let mut class = [0u16; 64];
        let n = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        if n > 0 && from_wide(&class) == "ApplicationFrameWindow" {
            let core = wide("Windows.UI.Core.CoreWindow");
            let inner = FindWindowExW(hwnd, std::ptr::null_mut(), core.as_ptr(), null());
            if !inner.is_null() {
                owner = inner;
            }
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(owner, &mut pid);
        (pid != 0).then(|| crate::processes::image_name(pid)).flatten()
    }
}

/// Every program's windows: (its name in lower case, the window).
fn windows() -> Vec<(String, HWND)> {
    let mut all: Vec<HWND> = Vec::new();
    unsafe { EnumWindows(Some(collect), &mut all as *mut Vec<HWND> as LPARAM) };
    all.into_iter().filter(|h| is_app_window(*h)).filter_map(|h| Some((program_of(h)?, h))).collect()
}

/// The programs that have a window, in lower case, each once.
pub fn programs() -> Vec<String> {
    let mut list: Vec<String> = windows().into_iter().map(|(n, _)| n).collect();
    list.sort();
    list.dedup();
    list
}

/// Ask each window of the program `name` to close. Returns how many took the
/// message: 0 means it has no window, or runs with admin rights and this
/// program doesn't. Windows' own programs and this one are never asked.
pub fn close(name: &str) -> usize {
    if !pcm_core::processes::can_close(name) {
        return 0;
    }
    windows()
        .into_iter()
        .filter(|(n, _)| n.eq_ignore_ascii_case(name))
        .filter(|(_, h)| unsafe { PostMessageW(*h, WM_CLOSE, 0, 0) } != 0)
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::null_mut;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, MSG, PM_REMOVE, PeekMessageW, SW_SHOWNOACTIVATE, ShowWindow,
        WS_EX_NOACTIVATE, WS_POPUP,
    };

    /// On a window of this test alone, far off the screen.
    #[test]
    fn closes_as_the_cross_does() {
        let me = crate::processes::image_name(std::process::id()).expect("our own name");
        let (class, title) = (wide("Static"), wide("pcm test"));
        let h = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                -30000,
                -30000,
                50,
                50,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            )
        };
        if h.is_null() {
            return; // no desktop here
        }
        assert!(!windows().iter().any(|(_, w)| *w == h), "not shown yet");
        unsafe { ShowWindow(h, SW_SHOWNOACTIVATE) };
        assert!(programs().contains(&me));
        assert_eq!(close(&me.to_uppercase()), 1);
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        let got = unsafe { PeekMessageW(&mut msg, h, WM_CLOSE, WM_CLOSE, PM_REMOVE) } != 0;
        unsafe { DestroyWindow(h) };
        assert!(got, "the window was asked, not killed");
        assert_eq!(close(&me), 0, "no window any more");
        assert_eq!(close("explorer"), 0, "never Windows' own");
    }
}
