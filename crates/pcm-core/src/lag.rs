//! "Почему лагало": a game session's FPS drops, each with what most likely
//! caused it, from the once-a-second readings recorded beside the frames.
//!
//! A drop is a run of seconds at least DROP below the session's usual
//! (median) FPS, at least DROP_MIN frames lower, past the first SKIP_S
//! seconds (loading) and with the game drawing at all (a pause, alt-tab or
//! menu at 0 FPS is not a drop). Its cause is looked for in those seconds
//! and the two before, in this order: the processor held back by heat,
//! another program busy, memory full, the drive busy, the network (a ping
//! spike or a download), the processor at its limit, the graphics card at
//! its limit; else nothing in the readings explains it (the game itself,
//! a level loading).

use crate::session::Sample;
use crate::throttle::{self, Cause as Held};

/// A second below this share of the usual FPS is a drop...
pub const DROP: f32 = 0.7;
/// ...and at least this many frames below it.
pub const DROP_MIN: f32 = 8.0;
/// The first seconds are loading.
pub const SKIP_S: f32 = 10.0;
/// Below this usual FPS drops aren't told apart from the game's own pace.
const USUAL_MIN: f32 = 15.0;
/// At most this many drops are listed.
pub const MAX_DROPS: usize = 30;

#[derive(Clone, Debug, PartialEq)]
pub enum Cause {
    /// The processor held its clock back from heat.
    Heat,
    /// Another program took this share of the processor (%).
    Program(String, f32),
    /// Memory this full (%).
    Memory(f32),
    /// The drive read and wrote this much (MB/s).
    Disk(f32),
    /// The ping jumped to this (ms).
    Ping(u32),
    /// Something downloaded this much (MB/s).
    Download(f32),
    /// The processor at its limit (%).
    CpuFull(f32),
    /// The graphics card at its limit (%): a heavy scene.
    GpuFull(f32),
    /// Nothing in the readings.
    Unknown,
}

/// One drop.
#[derive(Clone, Debug, PartialEq)]
pub struct Drop {
    /// Seconds from the start: the first and the last second of it.
    pub from: f32,
    pub to: f32,
    /// The session's usual FPS and the lowest second of the drop.
    pub usual: f32,
    pub low: f32,
    pub cause: Cause,
}

fn median(mut v: Vec<f32>) -> Option<f32> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f32::total_cmp);
    Some(v[v.len() / 2])
}

fn max_of(window: &[&Sample], f: impl Fn(&Sample) -> Option<f32>) -> Option<f32> {
    window.iter().filter_map(|s| f(s)).reduce(f32::max)
}

/// What explains the drop in `window` (its seconds and the two before),
/// against the session's usual readings.
fn cause_of(window: &[&Sample], all: &[Sample]) -> Cause {
    let usual =
        |f: &dyn Fn(&Sample) -> Option<f32>| median(all.iter().filter_map(f).collect()).unwrap_or(0.0);
    if window.iter().any(|s| throttle::check(s.limit, s.cpu_t, s.cpu).is_some_and(|h| h.cause == Held::Heat))
    {
        return Cause::Heat;
    }
    // the busiest other program, at its peak in the window
    let rival = window.iter().filter_map(|s| s.rival.as_ref()).max_by(|a, b| a.1.total_cmp(&b.1)).cloned();
    // (a second without one counts as nothing busy)
    let rival_usual = usual(&|s: &Sample| Some(s.rival.as_ref().map_or(0.0, |r| r.1)));
    if let Some((name, cpu)) = rival
        && cpu >= 20.0
        && cpu >= rival_usual + 10.0
    {
        return Cause::Program(name, cpu);
    }
    if let Some(ram) = max_of(window, |s| s.ram).filter(|r| *r >= 90.0) {
        return Cause::Memory(ram);
    }
    let disk_usual = usual(&|s: &Sample| s.disk);
    if let Some(d) = max_of(window, |s| s.disk).filter(|d| *d >= 30.0_f32.max(disk_usual * 3.0)) {
        return Cause::Disk(d);
    }
    let ping_usual = usual(&|s: &Sample| s.ping.map(|p| p as f32));
    if let Some(p) =
        max_of(window, |s| s.ping.map(|p| p as f32)).filter(|p| *p >= 100.0_f32.max(ping_usual * 2.0))
    {
        return Cause::Ping(p as u32);
    }
    let net_usual = usual(&|s: &Sample| s.net);
    if let Some(n) = max_of(window, |s| s.net).filter(|n| *n >= 5.0_f32.max(net_usual * 4.0)) {
        return Cause::Download(n);
    }
    if let Some(c) = max_of(window, |s| s.cpu).filter(|c| *c >= 95.0) {
        return Cause::CpuFull(c);
    }
    if let Some(g) = max_of(window, |s| s.gpu).filter(|g| *g >= 97.0) {
        return Cause::GpuFull(g);
    }
    Cause::Unknown
}

/// The session's drops, in time order (at most MAX_DROPS, the deepest kept).
pub fn drops(samples: &[Sample]) -> Vec<Drop> {
    let Some(usual) = median(samples.iter().filter_map(|s| s.fps).filter(|f| *f > 0.0).collect()) else {
        return Vec::new();
    };
    if usual < USUAL_MIN {
        return Vec::new();
    }
    let low = |s: &Sample| {
        s.t >= SKIP_S && s.fps.is_some_and(|f| f > 0.0 && f < usual * DROP && usual - f >= DROP_MIN)
    };
    let mut out: Vec<Drop> = Vec::new();
    let mut i = 0;
    while i < samples.len() {
        if !low(&samples[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i + 1 < samples.len() && low(&samples[i + 1]) {
            i += 1;
        }
        let window: Vec<&Sample> = samples[start.saturating_sub(2)..=i].iter().collect();
        let lowest = samples[start..=i].iter().filter_map(|s| s.fps).fold(f32::MAX, f32::min);
        out.push(Drop {
            from: samples[start].t,
            to: samples[i].t,
            usual,
            low: lowest,
            cause: cause_of(&window, samples),
        });
        i += 1;
    }
    if out.len() > MAX_DROPS {
        out.sort_by(|a, b| a.low.total_cmp(&b.low));
        out.truncate(MAX_DROPS);
        out.sort_by(|a, b| a.from.total_cmp(&b.from));
    }
    out
}

/// The cause seen most often among `drops` (Unknown last), with its count.
pub fn main_cause(drops: &[Drop]) -> Option<(Cause, usize)> {
    let mut counts: Vec<(Cause, usize)> = Vec::new();
    for d in drops {
        let key = match &d.cause {
            Cause::Program(name, _) => Cause::Program(name.clone(), 0.0),
            Cause::Memory(_) => Cause::Memory(0.0),
            Cause::Disk(_) => Cause::Disk(0.0),
            Cause::Ping(_) => Cause::Ping(0),
            Cause::Download(_) => Cause::Download(0.0),
            Cause::CpuFull(_) => Cause::CpuFull(0.0),
            Cause::GpuFull(_) => Cause::GpuFull(0.0),
            c => c.clone(),
        };
        match counts.iter_mut().find(|(k, _)| *k == key) {
            Some((_, n)) => *n += 1,
            None => counts.push((key, 1)),
        }
    }
    counts.sort_by_key(|(k, n)| (*k == Cause::Unknown, std::cmp::Reverse(*n)));
    counts.into_iter().next()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn second(t: f32, fps: f32) -> Sample {
        Sample { t, fps: Some(fps), cpu: Some(50.0), gpu: Some(70.0), ram: Some(60.0), ..Sample::default() }
    }

    fn session(drop_at: &[(usize, Sample)]) -> Vec<Sample> {
        let mut v: Vec<Sample> = (0..120).map(|i| second(i as f32, 100.0)).collect();
        for (i, s) in drop_at {
            v[*i] = Sample { t: *i as f32, ..s.clone() };
        }
        v
    }

    #[test]
    fn finds_drops_and_their_causes() {
        let busy = Sample { rival: Some(("msmpeng".into(), 45.0)), ..second(0.0, 40.0) };
        let hot = Sample { limit: Some(60.0), cpu_t: Some(92.0), ..second(0.0, 50.0) };
        let disk = Sample { disk: Some(180.0), ..second(0.0, 55.0) };
        let ping = Sample { ping: Some(240), ..second(0.0, 60.0) };
        let mut s = session(&[
            (5, second(0.0, 20.0)), // loading: skipped
            (30, busy.clone()),
            (31, busy),
            (50, hot),
            (70, disk),
            (90, ping),
            (100, second(0.0, 0.0)),  // a pause: not a drop
            (110, second(0.0, 95.0)), // a little lower: not a drop
            (115, second(0.0, 45.0)),
        ]);
        for x in &mut s {
            x.ping = x.ping.or(Some(40));
            x.disk = x.disk.or(Some(2.0));
        }
        let d = drops(&s);
        let causes: Vec<&Cause> = d.iter().map(|d| &d.cause).collect();
        assert_eq!(
            causes,
            [
                &Cause::Program("msmpeng".into(), 45.0),
                &Cause::Heat,
                &Cause::Disk(180.0),
                &Cause::Ping(240),
                &Cause::Unknown,
            ]
        );
        assert_eq!((d[0].from, d[0].to, d[0].usual, d[0].low), (30.0, 31.0, 100.0, 40.0));
        assert_eq!(main_cause(&d), Some((Cause::Program("msmpeng".into(), 0.0), 1)));
    }

    #[test]
    fn a_steady_or_slow_game_has_none() {
        assert!(drops(&session(&[])).is_empty());
        let slow: Vec<Sample> =
            (0..60).map(|i| second(i as f32, if i % 2 == 0 { 12.0 } else { 4.0 })).collect();
        assert!(drops(&slow).is_empty(), "under USUAL_MIN FPS");
        assert!(drops(&[]).is_empty());
        let full = Sample { cpu: Some(100.0), ..second(0.0, 30.0) };
        assert_eq!(drops(&session(&[(40, full)]))[0].cause, Cause::CpuFull(100.0));
        let heavy = Sample { gpu: Some(99.0), ..second(0.0, 30.0) };
        assert_eq!(drops(&session(&[(40, heavy)]))[0].cause, Cause::GpuFull(99.0));
        let unknown_only = drops(&session(&[(40, second(0.0, 30.0))]));
        assert_eq!(main_cause(&unknown_only), Some((Cause::Unknown, 1)));
    }
}
