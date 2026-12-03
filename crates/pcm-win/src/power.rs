//! "Ускорение игр": Windows' power plan or power mode, and a process's
//! priority. No admin rights needed: any user may pick a plan or a mode.
//!
//! A PC with the "High performance" (or "Ultimate performance") plan gets
//! it while a game runs. Most laptops have only "Balanced" and the power
//! mode slider instead (Windows 10 1709+, Settings -> Power mode): its
//! "Best performance" is set through powrprof's PowerSetActiveOverlayScheme,
//! which Windows' own slider uses (not in the SDK headers, looked up at run
//! time: an older Windows without it simply gets no boost). What was there
//! before comes back as a token ("scheme:<guid>" / "overlay:<guid>") the
//! caller keeps until the game is over, in the settings file too, so a
//! crash mid-game is undone at the next start.

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_SUCCESS};
use windows_sys::Win32::System::Power::{PowerGetActiveScheme, PowerSetActiveScheme};
use windows_sys::Win32::System::Threading::{
    GetPriorityClass, HIGH_PRIORITY_CLASS, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SET_INFORMATION, SetPriorityClass,
};
use windows_sys::core::GUID;

/// Windows' own plans and power modes.
pub const HIGH_PERFORMANCE: &str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";
pub const ULTIMATE_PERFORMANCE: &str = "e9a42b02-d5df-448d-aa00-03f14749eb61";
/// The power mode "Best performance" (the slider's right end).
pub const BEST_PERFORMANCE_MODE: &str = "ded574b5-45a0-4f42-8737-46345c09c238";

/// "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c" as a GUID.
pub fn parse_guid(s: &str) -> Option<GUID> {
    let hex: String = s.trim().trim_matches(['{', '}']).chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let n = u128::from_str_radix(&hex, 16).ok()?;
    Some(GUID::from_u128(n))
}

pub fn guid_text(g: &GUID) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        g.data1,
        g.data2,
        g.data3,
        g.data4[0],
        g.data4[1],
        g.data4[2],
        g.data4[3],
        g.data4[4],
        g.data4[5],
        g.data4[6],
        g.data4[7]
    )
}

/// The active power plan.
pub fn active_scheme() -> Option<String> {
    unsafe {
        let mut p: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(std::ptr::null_mut(), &mut p) != ERROR_SUCCESS || p.is_null() {
            return None;
        }
        let text = guid_text(&*p);
        windows_sys::Win32::Foundation::LocalFree(p as _);
        Some(text)
    }
}

fn set_scheme(guid: &str) -> bool {
    parse_guid(guid)
        .is_some_and(|g| unsafe { PowerSetActiveScheme(std::ptr::null_mut(), &g) } == ERROR_SUCCESS)
}

/// Is the plan among this PC's plans (Windows keeps the built-in ones
/// hidden on most laptops)?
fn has_scheme(guid: &str) -> bool {
    use windows_sys::Win32::System::Power::{ACCESS_SCHEME, PowerEnumerate};
    let Some(want) = parse_guid(guid) else { return false };
    for index in 0..64 {
        let mut g = GUID::from_u128(0);
        let mut size = size_of::<GUID>() as u32;
        let rc = unsafe {
            PowerEnumerate(
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                ACCESS_SCHEME,
                index,
                &mut g as *mut GUID as *mut u8,
                &mut size,
            )
        };
        if rc != ERROR_SUCCESS {
            return false;
        }
        if guid_text(&g) == guid_text(&want) {
            return true;
        }
    }
    false
}

type GetOverlay = unsafe extern "system" fn(*mut GUID) -> u32;
type SetOverlay = unsafe extern "system" fn(GUID) -> u32;

fn powrprof(name: &str) -> Option<unsafe extern "system" fn() -> isize> {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    unsafe {
        let lib = LoadLibraryW(crate::wide("powrprof.dll").as_ptr());
        if lib.is_null() {
            return None;
        }
        let n: Vec<u8> = name.bytes().chain(Some(0)).collect();
        GetProcAddress(lib, n.as_ptr())
    }
}

/// The power mode (an overlay on the plan); None where Windows has none.
pub fn overlay() -> Option<String> {
    let f = powrprof("PowerGetEffectiveOverlayScheme")?;
    let get: GetOverlay = unsafe { std::mem::transmute(f) };
    let mut g = GUID::from_u128(0);
    (unsafe { get(&mut g) } == ERROR_SUCCESS).then(|| guid_text(&g))
}

fn set_overlay(guid: &str) -> bool {
    let (Some(f), Some(g)) = (powrprof("PowerSetActiveOverlayScheme"), parse_guid(guid)) else {
        return false;
    };
    let set: SetOverlay = unsafe { std::mem::transmute(f) };
    unsafe { set(g) == ERROR_SUCCESS }
}

/// The fastest plan or mode this PC has, now. The token to put things
/// back, or None when nothing changed (already there, or no way to).
pub fn boost() -> Option<String> {
    let current = active_scheme()?;
    for best in [ULTIMATE_PERFORMANCE, HIGH_PERFORMANCE] {
        if current.eq_ignore_ascii_case(best) {
            return None;
        }
        if has_scheme(best) && set_scheme(best) {
            return Some(format!("scheme:{current}"));
        }
    }
    let mode = overlay()?;
    if mode.eq_ignore_ascii_case(BEST_PERFORMANCE_MODE) {
        return None;
    }
    set_overlay(BEST_PERFORMANCE_MODE).then(|| format!("overlay:{mode}"))
}

/// Put back what `boost` changed.
pub fn restore(token: &str) -> bool {
    match token.split_once(':') {
        Some(("scheme", g)) => set_scheme(g),
        Some(("overlay", g)) => set_overlay(g),
        _ => false,
    }
}

/// Give process `pid` a priority class; the one it had, or None when it
/// can't be changed (a game started as admin, a protected one).
pub fn set_priority(pid: u32, class: u32) -> Option<u32> {
    unsafe {
        let h = OpenProcess(PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let before = GetPriorityClass(h);
        let ok = before != 0 && SetPriorityClass(h, class) != 0;
        CloseHandle(h);
        ok.then_some(before)
    }
}

/// HIGH_PRIORITY_CLASS: above the other programs, below real-time.
pub const HIGH: u32 = HIGH_PRIORITY_CLASS;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guids_round_trip() {
        let g = parse_guid(HIGH_PERFORMANCE).unwrap();
        assert_eq!(guid_text(&g), HIGH_PERFORMANCE);
        assert_eq!(
            guid_text(&parse_guid("{DED574B5-45A0-4F42-8737-46345C09C238}").unwrap()),
            BEST_PERFORMANCE_MODE
        );
        assert!(parse_guid("not a guid").is_none());
    }

    #[test]
    fn reads_the_plan() {
        // every Windows has an active plan; reading changes nothing
        let plan = active_scheme().expect("the active plan");
        assert!(parse_guid(&plan).is_some());
        assert!(!restore("nonsense"));
    }

    #[test]
    fn our_own_priority() {
        use windows_sys::Win32::System::Threading::NORMAL_PRIORITY_CLASS;
        let me = std::process::id();
        let before = set_priority(me, NORMAL_PRIORITY_CLASS).expect("our own process");
        assert_eq!(set_priority(me, before), Some(NORMAL_PRIORITY_CLASS));
    }
}
