//! The programs that start with Windows, as Task Manager lists them: the
//! Run keys, the Startup folders and the Microsoft Store's apps. Switching
//! one off writes the same mark Task Manager writes; the entry itself stays.

use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use pcm_core::startup::{self, Place};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_BINARY, REG_DWORD, REG_EXPAND_SZ, REG_SZ,
    RegCloseKey, RegEnumKeyExW, RegEnumValueW, RegOpenKeyExW, RegQueryInfoKeyW, RegSetKeyValueW,
};

use crate::autostart::{RUN_KEY, known_folder};
use crate::{from_wide, wide};

const RUN_KEY_32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
const APP_MODEL: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel";

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub place: Place,
    /// The Run value's or the file's name; "family|task" for a Store app.
    pub id: String,
    /// What to show: "Microsoft Edge"
    pub title: String,
    /// "Microsoft Corporation", or empty
    pub company: String,
    /// The program file (empty: unknown, a Store app)
    pub program: String,
    /// The whole command, or the file in the Startup folder
    pub command: String,
    pub on: bool,
    /// The program file is gone: the entry starts nothing.
    pub missing: bool,
    /// Set by the PC's administrator (group policy): can't be changed here.
    pub locked: bool,
}

// ---------- the registry ----------

struct Key(HKEY);

impl Key {
    fn open(root: HKEY, path: &str) -> Option<Key> {
        let mut h = null_mut();
        let rc = unsafe { RegOpenKeyExW(root, wide(path).as_ptr(), 0, KEY_READ, &mut h) };
        (rc == 0).then_some(Key(h))
    }

    /// Every value: name, type, data.
    fn values(&self) -> Vec<(String, u32, Vec<u8>)> {
        let (mut max_name, mut max_data) = (0u32, 0u32);
        let rc = unsafe {
            RegQueryInfoKeyW(
                self.0,
                null_mut(),
                null_mut(),
                null(),
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                &mut max_name,
                &mut max_data,
                null_mut(),
                null_mut(),
            )
        };
        let mut out = Vec::new();
        if rc != 0 {
            return out;
        }
        for i in 0..1000 {
            let mut name = vec![0u16; max_name as usize + 1];
            let mut data = vec![0u8; max_data as usize + 2];
            let (mut nl, mut dl, mut kind) = (name.len() as u32, data.len() as u32, 0u32);
            let rc = unsafe {
                RegEnumValueW(
                    self.0,
                    i,
                    name.as_mut_ptr(),
                    &mut nl,
                    null(),
                    &mut kind,
                    data.as_mut_ptr(),
                    &mut dl,
                )
            };
            if rc != 0 {
                break; // no more (or it grew meanwhile: the next look gets it)
            }
            data.truncate(dl as usize);
            out.push((String::from_utf16_lossy(&name[..nl as usize]), kind, data));
        }
        out
    }

    fn subkeys(&self) -> Vec<String> {
        let mut out = Vec::new();
        for i in 0..10_000 {
            let mut name = [0u16; 256]; // a key's name has at most 255
            let mut len = name.len() as u32;
            let rc = unsafe {
                RegEnumKeyExW(
                    self.0,
                    i,
                    name.as_mut_ptr(),
                    &mut len,
                    null(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            };
            if rc != 0 {
                break;
            }
            out.push(String::from_utf16_lossy(&name[..len as usize]));
        }
        out
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}

fn values(root: HKEY, path: &str) -> Vec<(String, u32, Vec<u8>)> {
    Key::open(root, path).map(|k| k.values()).unwrap_or_default()
}

fn text(data: &[u8]) -> String {
    let units: Vec<u16> = data.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
    from_wide(&units)
}

fn dword(data: &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(..4)?.try_into().ok()?))
}

fn set_value(root: HKEY, path: &str, name: &str, kind: u32, data: &[u8]) -> bool {
    let (k, n) = (wide(path), wide(name));
    unsafe {
        RegSetKeyValueW(root, k.as_ptr(), n.as_ptr(), kind, data.as_ptr() as *const _, data.len() as u32) == 0
    }
}

/// Where a place's on/off marks are.
fn approved_key(place: Place) -> Option<(HKEY, String)> {
    let (root, sub) = match place {
        Place::UserRun => (HKEY_CURRENT_USER, "Run"),
        Place::MachineRun => (HKEY_LOCAL_MACHINE, "Run"),
        Place::MachineRun32 => (HKEY_LOCAL_MACHINE, "Run32"),
        Place::UserFolder => (HKEY_CURRENT_USER, "StartupFolder"),
        Place::CommonFolder => (HKEY_LOCAL_MACHINE, "StartupFolder"),
        Place::Store => return None,
    };
    Some((root, format!(r"{APPROVED}\{sub}")))
}

/// The marks of a place: name (lower case) and value.
type Marks = Vec<(String, Vec<u8>)>;

fn marks(root: HKEY, path: &str) -> Marks {
    values(root, path).into_iter().map(|(n, _, d)| (n.to_lowercase(), d)).collect()
}

fn is_on(marks: &Marks, name: &str) -> bool {
    let name = name.to_lowercase();
    startup::approved(marks.iter().find(|(n, _)| *n == name).map(|(_, d)| d.as_slice()))
}

fn write_mark(root: HKEY, path: &str, name: &str, on: bool) -> bool {
    use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
    let now = unsafe {
        let mut t = std::mem::zeroed();
        GetSystemTimeAsFileTime(&mut t);
        (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
    };
    set_value(root, path, name, REG_BINARY, &startup::approved_value(on, now))
}

// ---------- the program files ----------

/// A program's "file description" and company from its version information.
fn version_info(file: &str) -> (Option<String>, Option<String>) {
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    };
    let path = wide(file);
    unsafe {
        let size = GetFileVersionInfoSizeW(path.as_ptr(), null_mut());
        if size == 0 {
            return (None, None);
        }
        let mut block = vec![0u8; size as usize];
        if GetFileVersionInfoW(path.as_ptr(), 0, size, block.as_mut_ptr() as *mut _) == 0 {
            return (None, None);
        }
        let (mut p, mut len) = (null_mut(), 0u32);
        // the languages it is written in: pairs of (language, code page)
        let mut langs = Vec::new();
        let key = wide(r"\VarFileInfo\Translation");
        if VerQueryValueW(block.as_ptr() as *const _, key.as_ptr(), &mut p, &mut len) != 0 && !p.is_null() {
            let pairs = std::slice::from_raw_parts(p as *const u8, len as usize);
            for c in pairs.as_chunks::<4>().0 {
                langs.push((u16::from_le_bytes([c[0], c[1]]), u16::from_le_bytes([c[2], c[3]])));
            }
        }
        langs.extend([(0x0409, 1200), (0x0409, 1252), (0, 1200)]);
        let read = |what: &str| {
            langs.iter().find_map(|(lang, page)| {
                let key = wide(&format!(r"\StringFileInfo\{lang:04x}{page:04x}\{what}"));
                let (mut p, mut len) = (null_mut(), 0u32);
                let ok = VerQueryValueW(block.as_ptr() as *const _, key.as_ptr(), &mut p, &mut len) != 0;
                if !ok || p.is_null() || len == 0 {
                    return None;
                }
                let s = from_wide(std::slice::from_raw_parts(p as *const u16, len as usize));
                Some(s.trim().to_string()).filter(|s| !s.is_empty())
            })
        };
        (read("FileDescription"), read("CompanyName"))
    }
}

/// The file a shortcut points at.
fn shortcut_target(link: &Path) -> Option<String> {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile,
        STGM_READ,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::{HSTRING, Interface};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); // already done: fine too
        let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = sl.cast().ok()?;
        file.Load(&HSTRING::from(link.as_os_str()), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        sl.GetPath(&mut buf, null_mut(), 0).ok()?;
        Some(from_wide(&buf)).filter(|s| !s.is_empty())
    }
}

fn is_file(p: &str) -> bool {
    Path::new(p).is_file()
}

/// A bare "rundll32" is looked up in the system folder.
fn located(program: String) -> String {
    if program.is_empty() || program.contains(['\\', '/']) {
        return program;
    }
    let dir = crate::autostart::system32();
    for name in [program.clone(), format!("{program}.exe")] {
        let p = dir.join(&name);
        if p.is_file() {
            return p.to_string_lossy().into_owned();
        }
    }
    program
}

fn item(place: Place, id: String, program: String, command: String, on: bool) -> Item {
    let (description, company) = if program.is_empty() { (None, None) } else { version_info(&program) };
    // an app's alias in WindowsApps is no ordinary file: it can't be opened, only seen
    let there = is_file(&program) || std::fs::symlink_metadata(&program).is_ok();
    let full_path = program.contains(['\\', '/']);
    Item {
        place,
        title: startup::title(&id, description.as_deref(), &program),
        company: company.unwrap_or_default(),
        missing: full_path && !there,
        id,
        program,
        command,
        on,
        locked: false,
    }
}

// ---------- the list ----------

fn from_run(place: Place, root: HKEY, path: &str, out: &mut Vec<Item>) {
    let Some((aroot, apath)) = approved_key(place) else { return };
    let marks = marks(aroot, &apath);
    for (name, kind, data) in values(root, path) {
        if name.is_empty() || (kind != REG_SZ && kind != REG_EXPAND_SZ) {
            continue;
        }
        let command = startup::expand(&text(&data), |n| std::env::var(n).ok());
        if command.trim().is_empty() {
            continue;
        }
        let program = located(startup::program_of(&command, is_file));
        let on = is_on(&marks, &name);
        out.push(item(place, name, program, command, on));
    }
}

fn folder(place: Place) -> Option<PathBuf> {
    use windows_sys::Win32::UI::Shell::{FOLDERID_CommonStartup, FOLDERID_Startup};
    match place {
        Place::UserFolder => known_folder(&FOLDERID_Startup),
        Place::CommonFolder => known_folder(&FOLDERID_CommonStartup),
        _ => None,
    }
}

fn from_folder(place: Place, out: &mut Vec<Item>) {
    let (Some(dir), Some((aroot, apath))) = (folder(place), approved_key(place)) else { return };
    let marks = marks(aroot, &apath);
    let Ok(files) = std::fs::read_dir(dir) else { return };
    for f in files.flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        if name.eq_ignore_ascii_case("desktop.ini") || !f.path().is_file() {
            continue;
        }
        let path = f.path();
        let is_link = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
        let program = if is_link { shortcut_target(&path) } else { None };
        let command = path.to_string_lossy().into_owned();
        let on = is_on(&marks, &name);
        out.push(item(place, name, program.unwrap_or_else(|| command.clone()), command, on));
    }
}

/// A Store app's name: "@{...ms-resource...}" is looked up in its package.
fn resource_text(s: &str) -> Option<String> {
    use windows_sys::Win32::UI::Shell::SHLoadIndirectString;
    if !s.starts_with('@') {
        return Some(s.trim().to_string()).filter(|s| !s.is_empty());
    }
    let mut buf = [0u16; 512];
    let hr =
        unsafe { SHLoadIndirectString(wide(s).as_ptr(), buf.as_mut_ptr(), buf.len() as u32, null_mut()) };
    (hr == 0).then(|| from_wide(&buf).trim().to_string()).filter(|s| !s.is_empty())
}

/// Is "Name_1.2.3_x64__hash" a package of the family "Name_hash"?
fn of_family(full: &str, family: &str) -> bool {
    let Some((name, hash)) = family.rsplit_once('_') else { return false };
    full.split('_').next().is_some_and(|n| n.eq_ignore_ascii_case(name))
        && full.rsplit('_').next().is_some_and(|h| h.eq_ignore_ascii_case(hash))
}

fn from_store(out: &mut Vec<Item>) {
    let data = format!(r"{APP_MODEL}\SystemAppData");
    let repository = format!(r"{APP_MODEL}\Repository\Packages");
    let Some(families) = Key::open(HKEY_CURRENT_USER, &data) else { return };
    let mut packages: Option<Vec<String>> = None;
    for family in families.subkeys() {
        let Some(k) = Key::open(HKEY_CURRENT_USER, &format!(r"{data}\{family}")) else { continue };
        for task in k.subkeys() {
            let path = format!(r"{data}\{family}\{task}");
            let state = values(HKEY_CURRENT_USER, &path)
                .into_iter()
                .find(|(n, t, _)| n.eq_ignore_ascii_case("State") && *t == REG_DWORD);
            let Some(state) = state.and_then(|(_, _, d)| dword(&d)) else { continue };
            // the package may be uninstalled already, its state left behind
            let packages = packages.get_or_insert_with(|| {
                Key::open(HKEY_CURRENT_USER, &repository).map(|k| k.subkeys()).unwrap_or_default()
            });
            let Some(name) = packages.iter().filter(|p| of_family(p, &family)).find_map(|p| {
                let shown = values(HKEY_CURRENT_USER, &format!(r"{repository}\{p}"));
                let (_, _, d) = shown.into_iter().find(|(n, _, _)| n.eq_ignore_ascii_case("DisplayName"))?;
                resource_text(&text(&d))
            }) else {
                continue;
            };
            out.push(Item {
                place: Place::Store,
                id: format!("{family}|{task}"),
                title: name,
                company: String::new(),
                program: String::new(),
                command: family.clone(),
                // 0 off, 1 off by the user, 2 on, 3 and 4 off and on by policy
                on: state == 2 || state == 4,
                missing: false,
                locked: state > 2,
            });
        }
    }
}

/// Everything that starts with Windows, by name. Reads many files: not for
/// the window's own thread.
pub fn list() -> Vec<Item> {
    let mut out = Vec::new();
    from_run(Place::UserRun, HKEY_CURRENT_USER, RUN_KEY, &mut out);
    from_run(Place::MachineRun, HKEY_LOCAL_MACHINE, RUN_KEY, &mut out);
    from_run(Place::MachineRun32, HKEY_LOCAL_MACHINE, RUN_KEY_32, &mut out);
    from_folder(Place::UserFolder, &mut out);
    from_folder(Place::CommonFolder, &mut out);
    from_store(&mut out);
    out.sort_by_key(|i| i.title.to_lowercase());
    out
}

/// Switch an entry on or off. False: there is no such entry, a policy holds
/// it, or Windows refused (entries for every user need admin rights).
pub fn set(place: Place, id: &str, on: bool) -> bool {
    let there = match place {
        Place::UserRun => has_value(HKEY_CURRENT_USER, RUN_KEY, id),
        Place::MachineRun => has_value(HKEY_LOCAL_MACHINE, RUN_KEY, id),
        Place::MachineRun32 => has_value(HKEY_LOCAL_MACHINE, RUN_KEY_32, id),
        Place::UserFolder | Place::CommonFolder => {
            !id.contains(['\\', '/']) && folder(place).is_some_and(|d| d.join(id).is_file())
        }
        Place::Store => return set_store(id, on),
    };
    if !there {
        return false;
    }
    approved_key(place).is_some_and(|(root, path)| write_mark(root, &path, id, on))
}

fn has_value(root: HKEY, path: &str, name: &str) -> bool {
    values(root, path).iter().any(|(n, _, _)| n == name)
}

fn set_store(id: &str, on: bool) -> bool {
    let Some((family, task)) = id.split_once('|') else { return false };
    if family.contains('\\') || task.contains('\\') {
        return false;
    }
    let path = format!(r"{APP_MODEL}\SystemAppData\{family}\{task}");
    let state = values(HKEY_CURRENT_USER, &path)
        .into_iter()
        .find(|(n, _, _)| n.eq_ignore_ascii_case("State"))
        .and_then(|(_, _, d)| dword(&d));
    if !state.is_some_and(|s| s <= 2) {
        return false;
    }
    let state = if on { 2u32 } else { 1 };
    let done = set_value(HKEY_CURRENT_USER, &path, "State", REG_DWORD, &state.to_le_bytes());
    if done && on {
        set_value(HKEY_CURRENT_USER, &path, "UserEnabledStartupOnce", REG_DWORD, &1u32.to_le_bytes());
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_pcs_list() {
        let list = list();
        for i in &list {
            assert!(!i.title.is_empty() && !i.id.is_empty(), "{i:?}");
            assert!(!i.title.starts_with('@'), "{i:?}");
        }
        let mut keys: Vec<_> = list.iter().map(|i| (i.place, i.id.clone())).collect();
        let n = keys.len();
        keys.sort_by_key(|(p, i)| (p.key(), i.clone()));
        keys.dedup();
        assert_eq!(keys.len(), n, "an entry once");
    }

    /// In a key of our own: the PC's startup entries aren't touched.
    #[test]
    fn a_mark_written_and_read() {
        use windows_sys::Win32::System::Registry::RegDeleteTreeW;
        let path = format!(r"Software\PCMonitorTest-{}", std::process::id());
        let root = HKEY_CURRENT_USER;
        assert!(is_on(&marks(root, &path), "My App"), "no mark: on");
        assert!(write_mark(root, &path, "My App", false));
        assert!(!is_on(&marks(root, &path), "my app"), "names without case");
        assert!(is_on(&marks(root, &path), "Other"));
        let all = values(root, &path);
        assert_eq!((all.len(), all[0].1, all[0].2.len()), (1, REG_BINARY, 12));
        assert!(all[0].2[4..].iter().any(|b| *b != 0), "when it was switched off");
        assert!(write_mark(root, &path, "My App", true));
        assert!(is_on(&marks(root, &path), "My App"));
        unsafe { RegDeleteTreeW(root, wide(&path).as_ptr()) };
        assert!(Key::open(root, &path).is_none());
    }

    #[test]
    fn nothing_is_written_for_unknown_entries() {
        assert!(!set(Place::UserRun, "pcm no such entry", false));
        assert!(!set(Place::UserFolder, r"..\x.lnk", false));
        assert!(!set(Place::Store, r"a\b|c", true));
        assert!(!set(Place::Store, "No.Such_hash|task", true));
    }

    #[test]
    fn a_programs_description() {
        let exe = crate::autostart::system32().join("cmd.exe");
        let (name, company) = version_info(&exe.to_string_lossy());
        assert!(name.is_some_and(|n| !n.is_empty()));
        assert_eq!(company.as_deref(), Some("Microsoft Corporation"));
        assert_eq!(version_info(r"C:\no\such.exe"), (None, None));
    }

    #[test]
    fn families() {
        assert!(of_family("MSTeams_25.1.2.3_x64__8wekyb3d8bbwe", "MSTeams_8wekyb3d8bbwe"));
        assert!(!of_family("MSTeamsX_25.1.2.3_x64__8wekyb3d8bbwe", "MSTeams_8wekyb3d8bbwe"));
        assert!(!of_family("MSTeams_25.1.2.3_x64__other", "MSTeams_8wekyb3d8bbwe"));
    }
}
