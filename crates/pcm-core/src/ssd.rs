//! An SSD's pace and how long it lasts at it. The drive says how much was
//! written in its life and how much of its rated endurance that used
//! ("percentage used"), so its endurance is written / used. The pace is
//! measured: PC Monitor keeps the first reading it saw of each drive (the
//! day and the bytes written) and divides what came since by the days; in
//! the first days it is guessed from the power-on hours at HOURS_A_DAY.

/// Hours a day a PC is assumed to run for the first guess.
pub const HOURS_A_DAY: f64 = 8.0;
/// From this many days of own records the pace is measured.
pub const MEASURED_DAYS: i64 = 3;
/// Beyond this it is "decades": no number.
pub const YEARS_MAX: f64 = 50.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Life {
    /// Bytes written a day.
    pub per_day: f64,
    /// Years left at that pace (None: wear under 1%, too early to tell).
    pub years_left: Option<f64>,
    /// From PC Monitor's own records (else from the power-on hours).
    pub measured: bool,
}

/// `first`: the first reading of this drive (day number, bytes written).
pub fn life(
    written: u64,
    wear: u8,
    hours: Option<u64>,
    first: Option<(i64, u64)>,
    today: i64,
) -> Option<Life> {
    let measured = first
        .filter(|(day, w)| today - day >= MEASURED_DAYS && written >= *w)
        .map(|(day, w)| (written - w) as f64 / (today - day) as f64);
    let (per_day, is_measured) = match measured {
        Some(p) => (p, true),
        None => {
            let h = hours.filter(|h| *h >= 24)?;
            (written as f64 / h as f64 * HOURS_A_DAY, false)
        }
    };
    let years_left = (wear >= 1 && per_day > 0.0).then(|| {
        let endurance = written as f64 / (wear as f64 / 100.0);
        ((endurance - written as f64).max(0.0) / per_day / 365.0).min(YEARS_MAX)
    });
    Some(Life { per_day, years_left, measured: is_measured })
}

/// The drive's own records: "model\tday\twritten" lines; a drive with
/// fewer bytes written than its record (another drive of the model, a
/// reset) starts over.
pub fn first_reading(records: &str, model: &str) -> Option<(i64, u64)> {
    records.lines().find_map(|l| {
        let mut f = l.split('\t');
        (f.next()? == model).then_some(())?;
        Some((f.next()?.parse().ok()?, f.next()?.parse().ok()?))
    })
}

/// The records with `model`'s first reading set to (`today`, `written`)
/// when it has none or its old one can't be right any more.
pub fn remember(records: &str, model: &str, today: i64, written: u64) -> Option<String> {
    if first_reading(records, model).is_some_and(|(_, w)| written >= w) {
        return None;
    }
    let mut out: Vec<String> =
        records.lines().filter(|l| l.split('\t').next() != Some(model)).map(str::to_string).collect();
    out.push(format!("{model}\t{today}\t{written}"));
    Some(out.join("\n") + "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const TB: u64 = 1_000_000_000_000;

    #[test]
    fn measured_pace_and_years() {
        // 10 TB written, 5% used: rated ~200 TB; 25 GB a day since 10 days ago
        let l = life(10 * TB, 5, Some(5000), Some((100, 10 * TB - 250_000_000_000)), 110).unwrap();
        assert!(l.measured);
        assert!((l.per_day - 25e9).abs() < 1.0);
        let years = l.years_left.unwrap();
        assert!((years - 190e12 / 25e9 / 365.0).abs() < 0.01, "{years}");
        // the first days: from the power-on hours (10 TB over 5000 h, 8 h a day)
        let l = life(10 * TB, 5, Some(5000), Some((108, 10 * TB)), 110).unwrap();
        assert!(!l.measured);
        assert!((l.per_day - 10e12 / 5000.0 * 8.0).abs() < 1.0);
        // new: no wear yet, no years; no hours, no pace
        assert_eq!(life(TB, 0, Some(100), None, 0).unwrap().years_left, None);
        assert_eq!(life(TB, 3, None, None, 0), None);
        // a pace of nothing at all is decades
        assert_eq!(life(10 * TB, 5, None, Some((0, 10 * TB)), 10).unwrap().years_left, None);
    }

    #[test]
    fn the_records() {
        let r = remember("", "Samsung 980", 100, 5 * TB).unwrap();
        assert_eq!(first_reading(&r, "Samsung 980"), Some((100, 5 * TB)));
        assert_eq!(remember(&r, "Samsung 980", 120, 6 * TB), None, "the first one stays");
        let r2 = remember(&r, "Samsung 980", 130, TB).unwrap();
        assert_eq!(first_reading(&r2, "Samsung 980"), Some((130, TB)), "fewer bytes: another drive");
        let r3 = remember(&r2, "WD SN570", 131, 2 * TB).unwrap();
        assert_eq!(first_reading(&r3, "Samsung 980"), Some((130, TB)));
        assert_eq!(first_reading(&r3, "WD SN570"), Some((131, 2 * TB)));
    }
}
