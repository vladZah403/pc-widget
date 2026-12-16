//! A memory leak: a program that for hours only takes memory and never
//! gives any back. Opening a project or more tabs is no leak: that is one
//! jump, or more processes; a leak grows evenly with the same ones.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::processes::{Sample, can_close};

/// Seconds between two looks.
pub const EVERY_S: u64 = 300;
/// The spans looked at: 2, 4 and 8 hours of the PC being awake.
const SPANS: [usize; 3] = [24, 48, 96];
const KEEP: usize = SPANS[2] + 1;
/// Less is not worth a message.
const GROWTH: u64 = 500 << 20;
/// Programs below this are not followed.
const SMALL: u64 = 100 << 20;
/// Given back at least this part of its most: it's alive, start anew.
const GAVE_BACK: f64 = 0.05;
/// Looks between two messages.
const QUIET: u32 = 3;

/// Virtual machines take what they were given, on purpose.
const MACHINES: &[&str] = &["vmmem", "vmmemwsl", "vmwp", "vmware-vmx", "virtualboxvm", "qemu-system-x86_64"];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Leak {
    pub name: String,
    /// Its memory then and now, bytes.
    pub from: u64,
    pub to: u64,
    pub minutes: u32,
}

#[derive(Clone, Copy, Debug)]
struct Look {
    memory: u64,
    processes: u32,
}

#[derive(Debug, Default)]
pub struct Leaks {
    history: HashMap<String, Vec<Look>>,
    quiet: u32,
}

impl Leaks {
    /// Call every EVERY_S with all processes, without the ones in `skip` (the
    /// game being played, PC Monitor itself). Returns a program that leaks,
    /// once: it must grow for two more hours to be named again.
    pub fn look(&mut self, samples: &[Sample], skip: &[u32]) -> Option<Leak> {
        let mut now: HashMap<String, Look> = HashMap::new();
        for s in samples.iter().filter(|s| s.pid != 0 && !skip.contains(&s.pid)) {
            let name = s.image.strip_suffix(".exe").or(s.image.strip_suffix(".EXE")).unwrap_or(&s.image);
            let l = now.entry(name.to_string()).or_insert(Look { memory: 0, processes: 0 });
            l.memory += s.commit;
            l.processes += 1;
        }
        now.retain(|n, l| {
            l.memory >= SMALL && can_close(n) && !MACHINES.contains(&n.to_lowercase().as_str())
        });
        self.history.retain(|n, _| now.contains_key(n));
        for (name, l) in now {
            let h = self.history.entry(name).or_default();
            let most = h.iter().map(|x| x.memory).max().unwrap_or(0);
            if (l.memory as f64) < most as f64 * (1.0 - GAVE_BACK) {
                h.clear();
            }
            h.push(l);
            if h.len() > KEEP {
                h.remove(0);
            }
        }
        if self.quiet > 0 {
            self.quiet -= 1;
            return None;
        }
        let worst = self
            .history
            .iter()
            .filter_map(|(n, h)| {
                SPANS.iter().find_map(|s| grows(h, *s)).map(|l| Leak { name: n.clone(), ..l })
            })
            .max_by_key(|l| l.to - l.from)?;
        self.history.remove(&worst.name);
        self.quiet = QUIET;
        Some(worst)
    }
}

/// The last `span` steps grow evenly: every quarter adds its part.
fn grows(h: &[Look], span: usize) -> Option<Leak> {
    let w = &h[h.len().checked_sub(span + 1)?..];
    let (first, last) = (w[0], w[span]);
    let growth = last.memory.checked_sub(first.memory)?;
    if growth < GROWTH || last.memory < first.memory / 2 * 3 || last.processes > first.processes {
        return None;
    }
    let q = span / 4;
    let even = (0..4).all(|i| w[(i + 1) * q].memory.saturating_sub(w[i * q].memory) >= growth / 10);
    even.then(|| Leak {
        name: String::new(),
        from: first.memory,
        to: last.memory,
        minutes: (span as u64 * EVERY_S / 60) as u32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(pid: u32, image: &str, mb: u64) -> Sample {
        Sample { pid, image: image.into(), cpu_time: 0, private_ws: 0, commit: mb << 20, created: 1 }
    }

    /// The first leak found while `mb(step)` gives each look's processes.
    fn run(steps: u64, mb: impl Fn(u64) -> Vec<Sample>) -> Option<(u64, Leak)> {
        let mut l = Leaks::default();
        (0..steps).find_map(|i| l.look(&mb(i), &[99]).map(|x| (i, x)))
    }

    #[test]
    fn an_even_growth() {
        let (at, l) = run(60, |i| vec![s(1, "app.exe", 400 + i * 40), s(2, "calm.exe", 900)]).unwrap();
        assert_eq!((at, l.name.as_str(), l.minutes), (24, "app", 120));
        assert_eq!((l.from >> 20, l.to >> 20), (400, 1360));
        // 12 MB a look: too little in 2 hours, enough in 4
        let (at, l) = run(60, |i| vec![s(1, "slow.exe", 300 + i * 12)]).unwrap();
        assert_eq!((at, l.minutes), (48, 240));
    }

    #[test]
    fn what_is_no_leak() {
        let none = |f: &dyn Fn(u64) -> Vec<Sample>| run(120, f).is_none();
        assert!(none(&|i| vec![s(1, "editor.exe", if i < 30 { 400 } else { 2400 })]), "a project opened");
        assert!(none(&|i| vec![s(1, "app.exe", 400 + i % 12 * 100)]), "it gives memory back");
        assert!(none(&|i| (0..=i as u32).map(|k| s(k + 1, "chrome.exe", 60)).collect()), "more tabs");
        assert!(none(&|i| vec![s(1, "svchost.exe", 400 + i * 40)]), "Windows' own");
        assert!(none(&|i| vec![s(1, "vmmemWSL", 400 + i * 40)]), "a virtual machine");
        assert!(none(&|i| vec![s(99, "game.exe", 400 + i * 40)]), "the game being played");
        assert!(none(&|i| vec![s(1, "big.exe", 9000 + i * 25)]), "a small part of it");
    }

    #[test]
    fn told_once_and_one_at_a_time() {
        let mut l = Leaks::default();
        let mut told = Vec::new();
        for i in 0..45 {
            let both = [s(1, "a.exe", 400 + i * 40), s(2, "b.exe", 400 + i * 30)];
            told.extend(l.look(&both, &[]).map(|x| (i, x.name)));
        }
        assert_eq!(told, [(24, "a".to_string()), (28, "b".to_string())]);
    }
}
