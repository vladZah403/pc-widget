//! Programs that start with Windows: what a Run command starts, whether
//! Windows has it switched off, and what to call it. The registry itself is
//! read in pcm-win.

/// Where Windows keeps a startup entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    /// HKCU\...\Run
    UserRun,
    /// HKLM\...\Run
    MachineRun,
    /// HKLM\...\WOW6432Node\...\Run (32-bit programs)
    MachineRun32,
    /// The user's Startup folder
    UserFolder,
    /// Everyone's Startup folder
    CommonFolder,
    /// An app from the Microsoft Store ("package family|task")
    Store,
}

pub const PLACES: [Place; 6] = [
    Place::UserRun,
    Place::MachineRun,
    Place::MachineRun32,
    Place::UserFolder,
    Place::CommonFolder,
    Place::Store,
];

impl Place {
    /// For every user of the PC: changing it takes admin rights.
    pub fn for_everyone(self) -> bool {
        matches!(self, Place::MachineRun | Place::MachineRun32 | Place::CommonFolder)
    }

    /// The name on our own command line.
    pub fn key(self) -> &'static str {
        match self {
            Place::UserRun => "user-run",
            Place::MachineRun => "machine-run",
            Place::MachineRun32 => "machine-run32",
            Place::UserFolder => "user-folder",
            Place::CommonFolder => "common-folder",
            Place::Store => "store",
        }
    }

    pub fn from_key(key: &str) -> Option<Place> {
        PLACES.into_iter().find(|p| p.key() == key)
    }
}

/// Is an entry on, by its StartupApproved value? The lowest bit of the first
/// byte means "off"; without a value the entry is on.
pub fn approved(value: Option<&[u8]>) -> bool {
    value.and_then(|v| v.first()).is_none_or(|b| b & 1 == 0)
}

/// The StartupApproved value that switches an entry on or off, as Task
/// Manager writes it: 02 and zeros, or 03 and the time it was switched off.
pub fn approved_value(on: bool, filetime: u64) -> [u8; 12] {
    let mut v = [0u8; 12];
    v[0] = if on { 2 } else { 3 };
    if !on {
        v[4..].copy_from_slice(&filetime.to_le_bytes());
    }
    v
}

/// The program file a Run command starts. `exists` tells a file from a
/// piece of a path: an unquoted "C:\Program Files\App\app.exe /min" is cut
/// at the first space that leaves a real file, as Windows does.
pub fn program_of(command: &str, exists: impl Fn(&str) -> bool) -> String {
    let c = command.trim();
    if let Some(rest) = c.strip_prefix('"') {
        return rest.split('"').next().unwrap_or("").trim().to_string();
    }
    let cuts = c.match_indices(' ').map(|(i, _)| i).chain(Some(c.len()));
    for i in cuts.clone() {
        let part = c[..i].trim_end();
        if exists(part) {
            return part.to_string();
        }
        let with_exe = format!("{part}.exe");
        if !part.to_lowercase().ends_with(".exe") && exists(&with_exe) {
            return with_exe;
        }
    }
    // no such file any more: up to ".exe", else the first word
    let lower = c.to_ascii_lowercase();
    if let Some(i) = lower.find(".exe ").map(|i| i + 4) {
        return c[..i].to_string();
    }
    if lower.ends_with(".exe") {
        return c.to_string();
    }
    c.split(' ').next().unwrap_or("").to_string()
}

/// "%windir%\x.exe" with the variables filled in (an unknown one stays).
pub fn expand(s: &str, var: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('%') {
            Some(j) if j > 0 => match var(&after[..j]) {
                Some(v) => {
                    out.push_str(&v);
                    rest = &after[j + 1..];
                }
                None => {
                    out.push('%');
                    rest = after;
                }
            },
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out + rest
}

/// Programs that only start another one: their own name says nothing.
const LAUNCHERS: [&str; 9] =
    ["rundll32", "cmd", "powershell", "pwsh", "wscript", "cscript", "explorer", "update", "conhost"];

/// "C:\Apps\Discord.exe" -> "discord"
pub fn stem(program: &str) -> String {
    let file = program.rsplit(['\\', '/']).next().unwrap_or("");
    let file = file.to_lowercase();
    file.strip_suffix(".exe").unwrap_or(&file).to_string()
}

/// What to call an entry: the program's own description (as Task Manager
/// does), unless the program is just a launcher; else the entry's name.
pub fn title(entry: &str, description: Option<&str>, program: &str) -> String {
    let d = description.unwrap_or("").trim();
    if !d.is_empty() && !LAUNCHERS.contains(&stem(program).as_str()) {
        return d.to_string();
    }
    // "agent.lnk" from a Startup folder: without the extension
    let e = entry.trim();
    match e.rsplit_once('.') {
        Some((name, ext)) if !name.is_empty() && ["lnk", "url", "exe"].contains(&&*ext.to_lowercase()) => {
            name.to_string()
        }
        _ => e.to_string(),
    }
}

/// An entry's name as one command-line word, and back.
pub fn to_hex(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02x}")).collect()
}

pub fn from_hex(s: &str) -> Option<String> {
    if !s.is_ascii() || !s.len().is_multiple_of(2) {
        return None;
    }
    let bytes: Option<Vec<u8>> =
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()).collect();
    String::from_utf8(bytes?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_and_off() {
        assert!(approved(None), "never touched: on");
        assert!(approved(Some(&[2, 0, 0, 0])));
        assert!(approved(Some(&[6, 0])));
        assert!(!approved(Some(&[3, 0, 0, 0, 1])));
        assert!(!approved(Some(&[1, 0, 0])), "as installers write it");
        assert!(approved(Some(&[])));
        assert_eq!(approved_value(true, 77), [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let off = approved_value(false, 0x0102);
        assert_eq!(off, [3, 0, 0, 0, 2, 1, 0, 0, 0, 0, 0, 0]);
        assert!(!approved(Some(&off)));
    }

    #[test]
    fn the_program_in_a_command() {
        let none = |_: &str| false;
        assert_eq!(program_of(r#""C:\A B\steam.exe" -silent"#, none), r"C:\A B\steam.exe");
        let here = |p: &str| p == r"C:\Program Files\App\My App.exe";
        assert_eq!(
            program_of(r"C:\Program Files\App\My App.exe /min", here),
            r"C:\Program Files\App\My App.exe"
        );
        assert_eq!(
            program_of(r"C:\Program Files\App\My App /min", here),
            r"C:\Program Files\App\My App.exe",
            "without the extension"
        );
        assert_eq!(program_of(r"C:\Gone Dir\x.exe -a b", none), r"C:\Gone Dir\x.exe", "not there any more");
        assert_eq!(program_of(r"C:\Gone Dir\x.EXE", none), r"C:\Gone Dir\x.EXE");
        assert_eq!(program_of("rundll32 shell32.dll,x", none), "rundll32");
        assert_eq!(program_of("", none), "");
    }

    #[test]
    fn variables() {
        let var = |n: &str| (n.eq_ignore_ascii_case("windir")).then(|| r"C:\Windows".to_string());
        assert_eq!(expand(r"%WinDir%\a.exe", var), r"C:\Windows\a.exe");
        assert_eq!(expand(r"%nope%\a 100% %windir%", var), r"%nope%\a 100% C:\Windows");
        assert_eq!(expand("plain", var), "plain");
        assert_eq!(expand("%%", var), "%%");
    }

    #[test]
    fn names() {
        let edge = "MicrosoftEdgeAutoLaunch_7440D4";
        assert_eq!(title(edge, Some("Microsoft Edge"), r"C:\E\msedge.exe"), "Microsoft Edge");
        assert_eq!(title("My script", Some("Windows Command Processor"), r"C:\W\cmd.exe"), "My script");
        assert_eq!(title("Steam", Some(" "), "steam.exe"), "Steam");
        assert_eq!(title("Notes.lnk", None, ""), "Notes");
        assert_eq!(title("agent.cmd", None, ""), "agent.cmd");
        assert_eq!(stem(r"C:\Apps\Discord.EXE"), "discord");
    }

    #[test]
    fn a_name_on_the_command_line() {
        for name in ["Proton VPN", "a \"quoted\" name", "Программа", ""] {
            let hex = to_hex(name);
            assert!(hex.bytes().all(|b| b.is_ascii_hexdigit()));
            assert_eq!(from_hex(&hex).as_deref(), Some(name));
        }
        assert_eq!(from_hex("zz"), None);
        assert_eq!(from_hex("abc"), None);
        assert_eq!(from_hex("ы1"), None);
        assert_eq!(from_hex("ff"), None, "not UTF-8");
    }

    #[test]
    fn places_by_key() {
        for p in PLACES {
            assert_eq!(Place::from_key(p.key()), Some(p));
        }
        assert_eq!(Place::from_key("else"), None);
    }
}
