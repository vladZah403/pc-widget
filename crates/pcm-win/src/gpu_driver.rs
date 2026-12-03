//! The graphics cards' drivers as Windows' device setup wrote them down
//! (the Display class's keys under HKLM\SYSTEM\...\Control\Class): the
//! card's name, the driver's maker, version and date. Any user may read it.

use std::ptr::null_mut;

use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW,
    RegOpenKeyExW,
};

use crate::wide;

const DISPLAY_CLASS: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Driver {
    /// "AMD Radeon(TM) Graphics"
    pub name: String,
    /// "Advanced Micro Devices, Inc."
    pub provider: String,
    /// "31.0.21924.61"
    pub version: String,
    /// "12-11-2025" (month first)
    pub date: String,
}

fn text(key: HKEY, value: &str) -> Option<String> {
    let v = wide(value);
    let mut buf = vec![0u16; 512];
    let mut size = (buf.len() * 2) as u32;
    let rc = unsafe {
        RegGetValueW(
            key,
            std::ptr::null(),
            v.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr() as *mut _,
            &mut size,
        )
    };
    if rc != 0 {
        return None;
    }
    let n = (size as usize / 2).saturating_sub(1).min(buf.len());
    Some(String::from_utf16_lossy(&buf[..n]).trim().to_string())
}

/// Every installed graphics driver (a laptop may have two cards).
pub fn installed() -> Vec<Driver> {
    let mut out = Vec::new();
    unsafe {
        let mut class: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, wide(DISPLAY_CLASS).as_ptr(), 0, KEY_READ, &mut class) != 0 {
            return out;
        }
        for i in 0..32 {
            let mut name = [0u16; 64];
            let mut len = name.len() as u32;
            let rc = RegEnumKeyExW(
                class,
                i,
                name.as_mut_ptr(),
                &mut len,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            );
            if rc != 0 {
                break;
            }
            let sub = String::from_utf16_lossy(&name[..len as usize]);
            // "0000", "0001": the devices ("Properties", "Configuration" are not)
            if !sub.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let mut key: HKEY = null_mut();
            if RegOpenKeyExW(class, wide(&sub).as_ptr(), 0, KEY_READ, &mut key) != 0 {
                continue;
            }
            if let (Some(name), Some(version)) = (text(key, "DriverDesc"), text(key, "DriverVersion")) {
                out.push(Driver {
                    name,
                    provider: text(key, "ProviderName").unwrap_or_default(),
                    version,
                    date: text(key, "DriverDate").unwrap_or_default(),
                });
            }
            RegCloseKey(key);
        }
        RegCloseKey(class);
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn this_pc_has_one() {
        // every Windows has a display driver, Microsoft's basic one at least
        let list = super::installed();
        assert!(!list.is_empty());
        assert!(list.iter().all(|d| !d.name.is_empty() && !d.version.is_empty()));
    }
}
