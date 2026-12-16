//! "Мой месяц": the last 30 days by day, for the picture to share.

use std::collections::HashMap;

use crate::history::{Point, STEP_S};
use crate::session::SessionInfo;
use crate::week::{Week, summarize as totals};

pub const DAYS: usize = 30;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DayUse {
    /// "2026-12-06"
    pub date: String,
    pub on_s: f64,
    pub play_s: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Month {
    pub total: Week,
    pub sessions: u32,
    /// Every day of the period, oldest first, the idle ones too.
    pub days: Vec<DayUse>,
}

impl Month {
    /// Days the PC was used at all.
    pub fn used(&self) -> usize {
        self.days.iter().filter(|d| d.on_s > 0.0).count()
    }

    /// The day with the most PC time.
    pub fn longest(&self) -> Option<&DayUse> {
        self.days.iter().filter(|d| d.on_s > 0.0).max_by(|a, b| a.on_s.total_cmp(&b.on_s))
    }
}

/// The last DAYS dates up to `now` (unix s); `local` gives a time's local
/// "2026-12-06 13:05:41".
pub fn dates(now: i64, local: impl Fn(i64) -> String) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    // every 6 hours: a change of the clocks neither skips nor repeats a day
    for k in (0..=(DAYS as i64 + 1) * 4).rev() {
        let d: String = local(now - k * 21_600).chars().take(10).collect();
        if out.last() != Some(&d) {
            out.push(d);
        }
    }
    out.split_off(out.len().saturating_sub(DAYS))
}

/// These points and sessions over `dates` (from dates()).
pub fn summarize(
    points: &[Point],
    sessions: &[SessionInfo],
    dates: &[String],
    local: impl Fn(i64) -> String,
) -> Month {
    let mut days: Vec<DayUse> =
        dates.iter().map(|d| DayUse { date: d.clone(), ..DayUse::default() }).collect();
    let index: HashMap<&str, usize> = dates.iter().enumerate().map(|(i, d)| (d.as_str(), i)).collect();
    // no time zone changes its date inside a quarter of an hour
    let mut quarter = (i64::MIN, None);
    let mut inside: Vec<Point> = Vec::with_capacity(points.len());
    for p in points {
        let q = p.t.div_euclid(900);
        if quarter.0 != q {
            quarter = (q, local(q * 900).get(..10).and_then(|d| index.get(d).copied()));
        }
        if let Some(i) = quarter.1 {
            days[i].on_s += STEP_S as f64;
            inside.push(*p);
        }
    }
    let played: Vec<(&SessionInfo, usize)> =
        sessions.iter().filter_map(|s| Some((s, *index.get(s.started.get(..10)?)?))).collect();
    for (s, i) in &played {
        days[*i].play_s += s.summary.active_s;
    }
    let sessions = played.len() as u32;
    Month { total: totals(&inside, played.into_iter().map(|(s, _)| s)), sessions, days }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Days counted from 2026-12-01 = day 0, in a zone 2 hours ahead.
    fn local(t: i64) -> String {
        let t = t + 7200;
        let day = t.div_euclid(86_400);
        let (m, d) = if day < 0 { (11, 31 + day) } else { (12, 1 + day) };
        format!("2026-{m:02}-{d:02} {:02}:00:00", t.rem_euclid(86_400) / 3600)
    }

    #[test]
    fn thirty_dates() {
        let d = dates(16 * 86_400 + 79_200, local); // 24:00 there: the 18th has begun
        assert_eq!(d.len(), DAYS);
        assert_eq!((d[0].as_str(), d[29].as_str()), ("2026-11-19", "2026-12-18"));
        assert!(d.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn by_day() {
        let now = 16 * 86_400;
        let dates = dates(now, local);
        let hour =
            |start: i64| (0..360).map(move |i| Point { t: start + i * 10, cpu: 10.0, ..Default::default() });
        // an hour on the 10th, an hour around midnight, and one before the period
        let points: Vec<Point> =
            hour(9 * 86_400).chain(hour(12 * 86_400 - 7200 - 1800)).chain(hour(-20 * 86_400)).collect();
        let session = |started: &str, active_s: f64| {
            let mut s = SessionInfo { game: "civ".into(), started: started.into(), ..Default::default() };
            s.summary.active_s = active_s;
            s.summary.frames = (active_s * 60.0) as u64;
            s
        };
        let sessions = [session("2026-12-10 03:00:00", 1200.0), session("2026-10-01 10:00:00", 9000.0)];
        let m = summarize(&points, &sessions, &dates, local);
        assert_eq!(m.total.on_s, 7200.0, "the old hour isn't counted");
        assert_eq!((m.sessions, m.total.play_s), (1, 1200.0));
        assert_eq!(m.used(), 3);
        let day = |d: &str| m.days.iter().find(|x| x.date == d).unwrap().clone();
        assert_eq!((day("2026-12-10").on_s, day("2026-12-10").play_s), (3600.0, 1200.0));
        assert_eq!((day("2026-12-12").on_s, day("2026-12-13").on_s), (1800.0, 1800.0));
        assert_eq!(m.longest().unwrap().date, "2026-12-10");
        assert_eq!(Month::default().longest(), None);
    }
}
