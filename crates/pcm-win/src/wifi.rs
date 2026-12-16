//! The Wi-Fi's signal and channel from Windows' WLAN service. Asking for
//! the current connection (it names the network and its access point) makes
//! Windows 11 24H2 and later show a location prompt: there it is never
//! asked. The signal's strength and the channel need no such access.

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows_sys::core::GUID;

use crate::wide;

const CHANNEL: i32 = 8; // wlan_intf_opcode_channel_number
const RSSI: i32 = 0x1000_0102; // wlan_intf_opcode_rssi
const CURRENT_CONNECTION: i32 = 7; // wlan_intf_opcode_current_connection
/// wlanSignalQuality in WLAN_CONNECTION_ATTRIBUTES: after the state, the
/// mode, the profile's name (256 UTF-16), the SSID (36 bytes), the network's
/// type, the BSSID (6 + 2), the PHY's type and index.
const QUALITY_AT: usize = 4 + 4 + 512 + 36 + 4 + 8 + 4 + 4;
/// Windows 11 24H2: from here on the current connection is location data.
const ASKS_LOCATION: u32 = 26100;
const CLIENT_VERSION: u32 = 2; // Vista and later

type OpenHandle = unsafe extern "system" fn(u32, *const c_void, *mut u32, *mut HANDLE) -> u32;
type CloseHandle = unsafe extern "system" fn(HANDLE, *const c_void) -> u32;
type Query = unsafe extern "system" fn(
    HANDLE,
    *const GUID,
    i32,
    *const c_void,
    *mut u32,
    *mut *mut c_void,
    *mut i32,
) -> u32;
type Free = unsafe extern "system" fn(*const c_void);

/// A session with the WLAN service. The library is loaded when there is a
/// Wi-Fi adapter: a Windows without the service (Server) has no wlanapi.dll.
pub struct Wlan {
    handle: HANDLE,
    close: CloseHandle,
    query: Query,
    free: Free,
}

impl Wlan {
    pub fn open() -> Option<Wlan> {
        unsafe {
            let lib = LoadLibraryExW(wide("wlanapi.dll").as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            if lib.is_null() {
                return None;
            }
            let open = GetProcAddress(lib, c"WlanOpenHandle".as_ptr() as _)?;
            let close = GetProcAddress(lib, c"WlanCloseHandle".as_ptr() as _)?;
            let query = GetProcAddress(lib, c"WlanQueryInterface".as_ptr() as _)?;
            let free = GetProcAddress(lib, c"WlanFreeMemory".as_ptr() as _)?;
            // SAFETY: the signatures are wlanapi.h's
            let open = std::mem::transmute::<unsafe extern "system" fn() -> isize, OpenHandle>(open);
            let close = std::mem::transmute::<unsafe extern "system" fn() -> isize, CloseHandle>(close);
            let query = std::mem::transmute::<unsafe extern "system" fn() -> isize, Query>(query);
            let free = std::mem::transmute::<unsafe extern "system" fn() -> isize, Free>(free);
            let (mut version, mut handle) = (0u32, null_mut());
            if open(CLIENT_VERSION, null(), &mut version, &mut handle) != 0 || handle.is_null() {
                return None;
            }
            Some(Wlan { handle, close, query, free })
        }
    }

    /// The 4 bytes at `at` of an answer; None when the driver doesn't know, or the service is gone.
    fn ask(&self, adapter: &GUID, what: i32, at: usize) -> Option<i32> {
        unsafe {
            let (mut size, mut data) = (0u32, null_mut());
            let rc = (self.query)(self.handle, adapter, what, null(), &mut size, &mut data, null_mut());
            if rc != 0 || data.is_null() {
                return None;
            }
            let v =
                (size as usize >= at + 4).then(|| (data as *const u8).add(at).cast::<i32>().read_unaligned());
            (self.free)(data);
            v
        }
    }

    /// The signal of this adapter's connection, dBm. Some drivers answer 0: unknown.
    pub fn rssi(&self, adapter: &GUID) -> Option<i32> {
        self.ask(adapter, RSSI, 0).filter(|v| (-120..0).contains(v))
    }

    /// The signal in %, only on a Windows where asking shows no prompt.
    pub fn quality(&self, adapter: &GUID) -> Option<u32> {
        if crate::system::windows_build().is_none_or(|b| b >= ASKS_LOCATION) {
            return None;
        }
        let v = self.ask(adapter, CURRENT_CONNECTION, QUALITY_AT)?;
        u32::try_from(v).ok().filter(|q| *q <= 100)
    }

    pub fn channel(&self, adapter: &GUID) -> Option<u32> {
        self.ask(adapter, CHANNEL, 0).and_then(|v| u32::try_from(v).ok()).filter(|c| (1..=233).contains(c))
    }
}

impl Drop for Wlan {
    fn drop(&mut self) {
        unsafe { (self.close)(self.handle, null()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_such_adapter() {
        // a PC without the WLAN service has no session: nothing to ask
        if let Some(w) = Wlan::open() {
            let none = GUID { data1: 1, data2: 2, data3: 3, data4: [4; 8] };
            assert_eq!((w.rssi(&none), w.channel(&none), w.quality(&none)), (None, None, None));
        }
    }
}
