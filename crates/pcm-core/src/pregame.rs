//! "Перед игрой": what is in a game's way right now, and which programs are
//! worth closing. Only programs with a window are offered (they close as by
//! their ×), and never what a game may need: launchers, voice chats,
//! recorders, the drivers' own panels.

use crate::processes::can_close;

const GB: u64 = 1 << 30;

/// With this much memory free a game has enough: closing programs for their
/// memory gives nothing.
const PLENTY: u64 = 8 * GB;
/// Below this games start to swap.
const LOW: u64 = 4 * GB;

/// A program as the process list shows it, its load averaged over seconds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Program {
    pub name: String,
    /// % of the whole PC.
    pub cpu: f32,
    pub gpu: f32,
    pub memory: u64,
    /// Bytes per second, both ways.
    pub net: f64,
}

/// Why closing a program helps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why {
    Memory(u64),
    Cpu(f32),
    Gpu(f32),
    Net(f64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub name: String,
    pub why: Vec<Why>,
    pub memory: u64,
}

/// Not offered, though they have windows.
const LEAVE: &[&str] = &[
    // launchers
    "steam",
    "steamwebhelper",
    "galaxyclient",
    "battle.net",
    "eadesktop",
    "origin",
    "upc",
    "ubisoftconnect",
    "riotclientservices",
    "riotclientux",
    "riot client",
    // voice
    "discord",
    "ts3client_win64",
    "teamspeak",
    "mumble",
    // recording and streaming
    "obs64",
    "obs32",
    "streamlabs desktop",
    "medal",
    // the graphics card's, the mouse's and the keyboard's panels
    "radeonsoftware",
    "nvidia app",
    "nvidia overlay",
    "nvidia share",
    "lghub",
    "icue",
    // a terminal may run somebody's work and doesn't ask before closing
    "windowsterminal",
    "cmd",
    "powershell",
    "pwsh",
    "openconsole",
    "mintty",
    "alacritty",
    "wezterm-gui",
    // Windows' own windows
    "applicationframehost",
    "systemsettings",
    "textinputhost",
    "shellexperiencehost",
    "startmenuexperiencehost",
    "searchapp",
    "searchhost",
    "lockapp",
    "taskmgr",
];

/// May be offered: not Windows' own, not a game, not what a game may need.
fn offered(name: &str, games: &[String]) -> bool {
    let n = name.to_lowercase();
    can_close(&n)
        && !n.contains("launcher")
        && !LEAVE.contains(&n.as_str())
        && !games.iter().any(|g| g.eq_ignore_ascii_case(&n))
}

/// The programs worth closing, the heaviest first. `windowed`: the programs
/// that have a window; `free`: free memory, bytes.
pub fn offers(programs: &[Program], windowed: &[String], games: &[String], free: u64) -> Vec<Offer> {
    let mut list: Vec<(f64, Offer)> = programs
        .iter()
        .filter(|p| windowed.iter().any(|w| w.eq_ignore_ascii_case(&p.name)) && offered(&p.name, games))
        .filter_map(|p| {
            let mut why = Vec::new();
            if free < PLENTY && p.memory >= 300 << 20 {
                why.push(Why::Memory(p.memory));
            }
            if p.cpu >= 2.0 {
                why.push(Why::Cpu(p.cpu));
            }
            if p.gpu >= 3.0 {
                why.push(Why::Gpu(p.gpu));
            }
            if p.net >= 300.0 * 1024.0 {
                why.push(Why::Net(p.net));
            }
            if why.is_empty() {
                return None;
            }
            // a gigabyte weighs as much as 5% of a processor or 1 MB/s
            let weight = why
                .iter()
                .map(|w| match *w {
                    Why::Memory(m) => m as f64 / GB as f64,
                    Why::Cpu(v) | Why::Gpu(v) => v as f64 / 5.0,
                    Why::Net(v) => v / (1 << 20) as f64,
                })
                .sum();
            Some((weight, Offer { name: p.name.clone(), why, memory: p.memory }))
        })
        .collect();
    list.sort_by(|a, b| b.0.total_cmp(&a.0));
    list.into_iter().map(|(_, o)| o).collect()
}

/// What Windows is busy with: it can only be waited for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Busy {
    Updates,
    Scan,
    Index,
}

pub fn busy(programs: &[Program]) -> Option<Busy> {
    let load = |names: &[&str]| -> f32 {
        programs.iter().filter(|p| names.iter().any(|n| p.name.eq_ignore_ascii_case(n))).map(|p| p.cpu).sum()
    };
    if load(&["tiworker", "trustedinstaller", "wuauclt", "mousocoreworker"]) >= 2.0 {
        Some(Busy::Updates)
    } else if load(&["msmpeng"]) >= 5.0 {
        Some(Busy::Scan)
    } else if load(&["searchindexer", "searchprotocolhost", "searchfilterhost"]) >= 5.0 {
        Some(Busy::Index)
    } else {
        None
    }
}

/// Everything but the games: % of the processor.
pub fn background(programs: &[Program], games: &[String]) -> f32 {
    let game = |p: &&Program| !games.iter().any(|g| g.eq_ignore_ascii_case(&p.name));
    programs.iter().filter(game).map(|p| p.cpu).sum::<f32>().min(100.0)
}

pub fn memory_low(free: u64) -> bool {
    free < LOW
}

pub fn background_high(pct: f32) -> bool {
    pct >= 15.0
}

/// Hot already, before the game has added anything.
pub fn already_hot(t: f32) -> bool {
    t >= 80.0
}

/// Something downloads or uploads enough to raise a game's ping.
pub fn net_busy(bps: f64) -> bool {
    bps >= 1024.0 * 1024.0
}

/// What became of a program that was asked to close.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum After {
    /// Asked a moment ago.
    Closing,
    Gone,
    /// Its window is still there: it asks something, most often to save.
    Asks,
    /// The window is closed, the program runs on in the background.
    Background,
    /// Nothing happened for long: it was kept open.
    Kept,
}

/// `runs`: it's still in the process list, `window`: it has a window,
/// `s`: seconds since it was asked.
pub fn after(runs: bool, window: bool, s: f32) -> After {
    match (runs, window) {
        (false, _) => After::Gone,
        _ if s < 3.0 => After::Closing,
        (true, true) if s < 60.0 => After::Asks,
        (true, true) => After::Kept,
        (true, false) => After::Background,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(name: &str, cpu: f32, gpu: f32, mb: u64, net: f64) -> Program {
        Program { name: name.into(), cpu, gpu, memory: mb << 20, net }
    }

    fn names(o: &[Offer]) -> Vec<&str> {
        o.iter().map(|o| o.name.as_str()).collect()
    }

    #[test]
    fn what_to_close() {
        let list = [
            p("chrome", 1.0, 0.0, 2048, 0.0),
            p("Spotify", 0.1, 0.0, 350, 0.0),
            p("notepad", 0.0, 0.0, 20, 0.0),
            p("photoshop", 12.0, 8.0, 100, 0.0),
            p("qbittorrent", 1.0, 0.0, 90, 5e6),
            p("updater", 9.0, 0.0, 900, 0.0), // no window
            p("Discord", 3.0, 2.0, 700, 0.0),
            p("EpicGamesLauncher", 4.0, 0.0, 900, 0.0),
            p("CivilizationVI", 40.0, 90.0, 4000, 0.0),
            p("explorer", 5.0, 0.0, 500, 0.0),
            p("WindowsTerminal", 5.0, 0.0, 500, 0.0),
        ];
        let windowed: Vec<String> =
            list.iter().map(|p| p.name.to_lowercase()).filter(|n| n != "updater").collect();
        let games = vec!["civilizationvi".to_string()];
        let tight = offers(&list, &windowed, &games, 5 * GB);
        assert_eq!(names(&tight), ["qbittorrent", "photoshop", "chrome", "Spotify"]);
        assert_eq!(tight[1].why, [Why::Cpu(12.0), Why::Gpu(8.0)]);
        assert_eq!(tight[2].why, [Why::Memory(2 * GB)]);
        // enough memory: nobody is closed for it
        assert_eq!(names(&offers(&list, &windowed, &games, 20 * GB)), ["qbittorrent", "photoshop"]);
        assert!(offers(&list, &[], &games, GB).is_empty(), "without a window nothing is offered");
    }

    #[test]
    fn windows_at_work() {
        assert_eq!(busy(&[p("TiWorker", 6.0, 0.0, 50, 0.0)]), Some(Busy::Updates));
        assert_eq!(busy(&[p("MsMpEng", 20.0, 0.0, 200, 0.0)]), Some(Busy::Scan));
        assert_eq!(busy(&[p("MsMpEng", 0.5, 0.0, 200, 0.0)]), None, "it always runs a little");
        let parts = [p("SearchIndexer", 3.0, 0.0, 9, 0.0), p("SearchProtocolHost", 3.0, 0.0, 9, 0.0)];
        assert_eq!(busy(&parts), Some(Busy::Index));
    }

    #[test]
    fn the_rest() {
        let list = [p("game", 50.0, 0.0, 1, 0.0), p("a", 10.0, 0.0, 1, 0.0), p("b", 6.0, 0.0, 1, 0.0)];
        assert_eq!(background(&list, &["Game".to_string()]), 16.0);
        assert!(background_high(16.0) && !background_high(8.0));
        assert!(memory_low(3 * GB) && !memory_low(5 * GB));
        assert!(already_hot(84.0) && !already_hot(66.0));
        assert!(net_busy(2e6) && !net_busy(2e5));
    }

    #[test]
    fn after_closing() {
        assert_eq!(after(false, false, 0.5), After::Gone);
        assert_eq!(after(true, true, 1.0), After::Closing);
        assert_eq!(after(true, false, 1.0), After::Closing, "its processes are ending");
        assert_eq!(after(true, true, 5.0), After::Asks);
        assert_eq!(after(true, true, 61.0), After::Kept);
        assert_eq!(after(true, false, 61.0), After::Background);
    }
}
