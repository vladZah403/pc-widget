//! What drains the battery: while the laptop runs on it, how much of the
//! processor and the graphics card each program took, by day, next to the
//! energy the battery really gave. The energy can't be measured for one
//! program: its share of the work is what is shown.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::processes::{Sample, can_close};

/// Seconds between two looks.
pub const EVERY_S: u64 = 60;
/// A longer gap is sleep, not work.
const GAP_S: f64 = 150.0;
/// Days kept, and shown.
pub const DAYS: i64 = 7;
/// Programs kept for a day; the rest is summed under "".
const PROGRAMS: usize = 50;
/// Too little to tell anything from.
pub const ENOUGH_S: f64 = 300.0;
/// Windows' own processes together.
pub const WINDOWS: &str = "Windows";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Day {
    /// Time on the battery.
    pub seconds: f64,
    /// What the battery gave, and for how long that was known.
    pub wh: f64,
    pub metered_s: f64,
    /// Each program's work: seconds of the whole processor plus seconds of
    /// the whole graphics card.
    pub work: BTreeMap<String, f64>,
}

/// By the day's number since 1970.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Drain {
    pub days: BTreeMap<i64, Day>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub seconds: f64,
    pub wh: f64,
    /// On average (None: the battery doesn't tell its power).
    pub watts: Option<f64>,
    /// Each program's share of the work, %, the biggest first.
    pub programs: Vec<(String, f32)>,
}

impl Drain {
    pub fn add(&mut self, today: i64, seconds: f64, work: HashMap<String, f64>, rate_w: Option<f32>) {
        self.days.retain(|d, _| (today - DAYS + 1..=today).contains(d));
        let day = self.days.entry(today).or_default();
        day.seconds += seconds;
        if let Some(w) = rate_w.filter(|w| *w > 0.0) {
            day.wh += w as f64 * seconds / 3600.0;
            day.metered_s += seconds;
        }
        for (name, s) in work {
            *day.work.entry(name).or_insert(0.0) += s;
        }
        if day.work.len() > PROGRAMS * 2 {
            let mut list: Vec<(String, f64)> = std::mem::take(&mut day.work).into_iter().collect();
            list.sort_by(|a, b| b.1.total_cmp(&a.1));
            let rest: f64 = list.drain(PROGRAMS..).map(|(_, s)| s).sum();
            day.work = list.into_iter().collect();
            *day.work.entry(String::new()).or_insert(0.0) += rest;
        }
    }

    /// The last DAYS days together.
    pub fn summary(&self, today: i64) -> Summary {
        let mut out = Summary::default();
        let mut metered = 0.0;
        let mut work: HashMap<&str, f64> = HashMap::new();
        for (_, d) in self.days.range(today - DAYS + 1..=today) {
            out.seconds += d.seconds;
            out.wh += d.wh;
            metered += d.metered_s;
            for (n, s) in &d.work {
                *work.entry(n).or_insert(0.0) += s;
            }
        }
        out.watts = (metered > 0.0).then(|| out.wh * 3600.0 / metered);
        let all: f64 = work.values().sum();
        if all > 0.0 {
            out.programs = work
                .into_iter()
                .filter(|(n, _)| !n.is_empty())
                .map(|(n, s)| (n.to_string(), (s / all * 100.0) as f32))
                .collect();
            out.programs.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        }
        out
    }
}

/// Counts the work between two looks at the processes.
#[derive(Debug, Default)]
pub struct Meter {
    /// Each process's creation and CPU time at the last look.
    prev: HashMap<u32, (i64, u64)>,
    at: Option<f64>,
}

impl Meter {
    /// On mains: nothing is counted until two more looks.
    pub fn stop(&mut self) {
        self.prev.clear();
        self.at = None;
    }

    /// At `t` (s), on a PC with `threads` logical processors; `gpu`: a
    /// program's load now, %, for its processes. Returns the seconds since the
    /// last look and each program's work in them; None the first time and
    /// after a sleep.
    pub fn look(
        &mut self,
        samples: &[Sample],
        gpu: impl Fn(&[u32]) -> f32,
        t: f64,
        threads: u32,
    ) -> Option<(f64, HashMap<String, f64>)> {
        let dt = self.at.map(|a| t - a).filter(|d| *d > 0.0 && *d <= GAP_S);
        let mut work: HashMap<String, f64> = HashMap::new();
        let mut pids: HashMap<String, Vec<u32>> = HashMap::new();
        let mut now = HashMap::with_capacity(samples.len());
        for s in samples.iter().filter(|s| s.pid != 0) {
            now.insert(s.pid, (s.created, s.cpu_time));
            let name = s.image.strip_suffix(".exe").or(s.image.strip_suffix(".EXE")).unwrap_or(&s.image);
            let ours = name.eq_ignore_ascii_case("pc-monitor") || name.eq_ignore_ascii_case("pcm-sensors");
            let name = match name {
                _ if ours => "PC Monitor",
                n if !can_close(n) => WINDOWS,
                n => n,
            };
            // a process that wasn't there did all its work since
            let before = self.prev.get(&s.pid).filter(|p| p.0 == s.created).map_or(0, |p| p.1);
            let cpu = s.cpu_time.saturating_sub(before) as f64 / 1e7 / threads.max(1) as f64;
            *work.entry(name.to_string()).or_insert(0.0) += cpu;
            pids.entry(name.to_string()).or_default().push(s.pid);
        }
        self.prev = now;
        self.at = Some(t);
        let dt = dt?;
        // Windows' share of the graphics card is drawing the desktop, a few %
        // at its lowest clock: that belongs to the screen
        for (name, pids) in pids.into_iter().filter(|(n, _)| n != WINDOWS) {
            let g = gpu(&pids) as f64 / 100.0 * dt;
            if let Some(w) = work.get_mut(&name) {
                *w += g;
            }
        }
        work.retain(|_, w| *w > 0.0);
        Some((dt, work))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(pid: u32, image: &str, cpu_s: f64) -> Sample {
        Sample {
            pid,
            image: image.into(),
            cpu_time: (cpu_s * 1e7) as u64,
            private_ws: 0,
            commit: 0,
            created: 1,
        }
    }

    #[test]
    fn the_work_of_a_minute() {
        let mut m = Meter::default();
        let gpu = |pids: &[u32]| if pids.contains(&2) || pids.contains(&4) { 50.0 } else { 0.0 };
        let first = [s(1, "chrome.exe", 100.0), s(2, "game.exe", 10.0), s(4, "System", 500.0)];
        assert_eq!(m.look(&first, gpu, 0.0, 4), None, "nothing to compare with");
        let next = [
            s(1, "chrome.exe", 112.0),
            s(5, "chrome.exe", 4.0), // started in this minute
            s(2, "game.exe", 10.0),
            s(4, "System", 508.0),
            s(6, "svchost.exe", 0.0),
            s(7, "PC-Monitor.exe", 0.4),
        ];
        let (dt, w) = m.look(&next, gpu, 60.0, 4).unwrap();
        assert_eq!(dt, 60.0);
        assert!((w["chrome"] - 4.0).abs() < 1e-6, "16 s on 1 of 4 threads");
        assert!((w["game"] - 30.0).abs() < 1e-6, "half the graphics card");
        assert!((w[WINDOWS] - 2.0).abs() < 1e-6, "without drawing the desktop");
        assert!((w["PC Monitor"] - 0.1).abs() < 1e-6);
        assert_eq!(w.len(), 4);
        // the lid was closed for an hour
        assert_eq!(m.look(&next, gpu, 3700.0, 4), None);
        assert!(m.look(&next, gpu, 3760.0, 4).is_some());
        m.stop();
        assert_eq!(m.look(&next, gpu, 3820.0, 4), None);
    }

    #[test]
    fn a_week() {
        let work = |list: &[(&str, f64)]| list.iter().map(|(n, s)| (n.to_string(), *s)).collect();
        let mut d = Drain::default();
        d.add(100, 600.0, work(&[("old", 900.0)]), Some(10.0));
        d.add(106, 3600.0, work(&[("chrome", 30.0), ("Windows", 10.0)]), Some(8.0));
        d.add(107, 1800.0, work(&[("chrome", 30.0), ("code", 30.0)]), None);
        assert!(!d.days.contains_key(&100), "more than a week ago");
        let s = d.summary(107);
        assert_eq!(s.seconds, 5400.0);
        assert!((s.wh - 8.0).abs() < 1e-6 && (s.watts.unwrap() - 8.0).abs() < 1e-3);
        assert_eq!(
            s.programs,
            [("chrome".to_string(), 60.0), ("code".to_string(), 30.0), ("Windows".to_string(), 10.0)]
        );
        let json = serde_json::to_string(&d).unwrap();
        assert_eq!(serde_json::from_str::<Drain>(&json).unwrap(), d);
        assert_eq!(d.summary(200), Summary::default());
    }

    #[test]
    fn a_day_stays_small() {
        let mut d = Drain::default();
        let many = (0..150).map(|i| (format!("p{i:03}"), 1000.0 - i as f64)).collect();
        d.add(1, 60.0, many, None);
        assert_eq!(d.days[&1].work.len(), PROGRAMS + 1);
        let s = d.summary(1);
        assert_eq!((s.programs.len(), s.programs[0].0.as_str()), (PROGRAMS, "p000"));
        assert!(s.programs.iter().map(|p| p.1).sum::<f32>() < 50.0, "the rest still counts in the whole");
    }
}
