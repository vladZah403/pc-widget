//! "Здоровье ПК": each part's state as good / worth a look / bad, and one
//! score for the whole PC. The thresholds, in one place:
//!
//! - cooling: the hottest processor or graphics card reading, 85 °C a look,
//!   95 °C bad (laptop chips hold their clocks back around there);
//! - battery: lost capacity, 20% a look, 35% bad (makers replace from ~40%);
//! - drives: the SSD's own wear (percentage used) 70% a look, 90% bad, or
//!   any critical warning / spare under its limit bad;
//! - space: free on the system drive, 20% a look, 10% bad;
//! - crashes over 30 days: a blue screen or a hardware error bad; 2+
//!   sudden shutdowns, 2+ graphics driver resets or 10+ program crashes a look;
//! - memory: under 8 GB a look (games want more);
//! - uptime: a week without a restart a look (updates wait for it).

/// How a part is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Good,
    Look,
    Bad,
}

impl Level {
    fn points(self) -> u32 {
        match self {
            Level::Good => 100,
            Level::Look => 60,
            Level::Bad => 20,
        }
    }
}

fn by(v: f32, look: f32, bad: f32) -> Level {
    if v >= bad {
        Level::Bad
    } else if v >= look {
        Level::Look
    } else {
        Level::Good
    }
}

/// The hottest reading of the processor or the graphics card (°C).
pub fn cooling(hottest: f32) -> Level {
    by(hottest, 85.0, 95.0)
}

/// The battery's lost capacity (%).
pub fn battery(wear: f32) -> Level {
    by(wear, 20.0, 35.0)
}

/// An SSD: its wear (%), critical warning bits, spare left and its limit.
pub fn drive(wear: u8, critical: u8, spare: Option<(u8, u8)>) -> Level {
    if critical != 0 || spare.is_some_and(|(left, min)| left <= min) {
        return Level::Bad;
    }
    by(wear as f32, 70.0, 90.0)
}

/// Free space on the system drive (% of its size).
pub fn space(free_pct: f32) -> Level {
    if free_pct < 10.0 {
        Level::Bad
    } else if free_pct < 20.0 {
        Level::Look
    } else {
        Level::Good
    }
}

/// Windows' trouble over 30 days.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Trouble {
    pub blue_screens: u32,
    pub hardware: u32,
    pub power_losses: u32,
    pub driver_resets: u32,
    pub crashes: u32,
}

pub fn crashes(t: &Trouble) -> Level {
    if t.blue_screens > 0 || t.hardware > 0 {
        Level::Bad
    } else if t.power_losses >= 2 || t.driver_resets >= 2 || t.crashes >= 10 {
        Level::Look
    } else {
        Level::Good
    }
}

/// Installed memory (GB).
pub fn memory(total_gb: f32) -> Level {
    if total_gb < 7.5 { Level::Look } else { Level::Good }
}

/// Days since the last restart.
pub fn uptime(days: f32) -> Level {
    if days >= 7.0 { Level::Look } else { Level::Good }
}

/// One score, 0–100: the parts' points averaged (good 100, a look 60, bad
/// 20), so one bad part shows clearly.
pub fn score(levels: &[Level]) -> u32 {
    if levels.is_empty() {
        return 0;
    }
    let sum: u32 = levels.iter().map(|l| l.points()).sum();
    (sum as f32 / levels.len() as f32).round() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thresholds() {
        assert_eq!((cooling(70.0), cooling(85.0), cooling(96.0)), (Level::Good, Level::Look, Level::Bad));
        assert_eq!((battery(16.0), battery(25.0), battery(40.0)), (Level::Good, Level::Look, Level::Bad));
        assert_eq!(drive(3, 0, Some((100, 10))), Level::Good);
        assert_eq!(drive(75, 0, None), Level::Look);
        assert_eq!(drive(3, 1, None), Level::Bad, "a critical warning");
        assert_eq!(drive(3, 0, Some((9, 10))), Level::Bad, "spare under its limit");
        assert_eq!((space(45.0), space(15.0), space(5.0)), (Level::Good, Level::Look, Level::Bad));
        assert_eq!(crashes(&Trouble::default()), Level::Good);
        assert_eq!(crashes(&Trouble { crashes: 12, ..Trouble::default() }), Level::Look);
        assert_eq!(crashes(&Trouble { power_losses: 1, crashes: 3, ..Trouble::default() }), Level::Good);
        assert_eq!(crashes(&Trouble { blue_screens: 1, ..Trouble::default() }), Level::Bad);
        assert_eq!((memory(15.3), memory(4.0)), (Level::Good, Level::Look));
        assert_eq!((uptime(2.0), uptime(9.0)), (Level::Good, Level::Look));
    }

    #[test]
    fn one_score() {
        assert_eq!(score(&[Level::Good; 6]), 100);
        assert_eq!(score(&[Level::Good, Level::Good, Level::Look, Level::Bad]), 70);
        assert_eq!(score(&[]), 0);
    }
}
