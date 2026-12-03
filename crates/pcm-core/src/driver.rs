//! The graphics driver: its date's age, the maker's download page, and
//! NVIDIA's own version number (what its site shows) from Windows' one.

/// Older than this a driver is worth updating (games get fixes monthly).
pub const OLD_DAYS: i64 = 365;

/// "12-11-2025" (Windows' DriverDate, month first) -> (2025, 12, 11).
pub fn parse_date(s: &str) -> Option<(i32, u32, u32)> {
    let mut p = s.trim().split(['-', '/', '.']);
    let m: u32 = p.next()?.parse().ok()?;
    let d: u32 = p.next()?.parse().ok()?;
    let y: i32 = p.next()?.parse().ok()?;
    ((1..=12).contains(&m) && (1..=31).contains(&d) && (1990..3000).contains(&y)).then_some((y, m, d))
}

/// Days from 1970-01-01 (the civil calendar).
fn days(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y } as i64;
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// How old the driver is on `today` ("2026-12-03 ..." local time), in days.
pub fn age_days(date: (i32, u32, u32), today: &str) -> Option<i64> {
    let y: i32 = today.get(0..4)?.parse().ok()?;
    let m: u32 = today.get(5..7)?.parse().ok()?;
    let d: u32 = today.get(8..10)?.parse().ok()?;
    Some(days(y, m, d) - days(date.0, date.1, date.2))
}

/// The maker ("NVIDIA", "AMD", "Intel") and its driver download page, from
/// the driver's provider and the card's name. None: Microsoft's basic
/// driver or an unknown maker.
pub fn vendor(provider: &str, name: &str) -> Option<(&'static str, &'static str)> {
    let both = format!("{provider} {name}").to_lowercase();
    if both.contains("nvidia") {
        Some(("NVIDIA", "https://www.nvidia.com/en-us/drivers/"))
    } else if both.contains("advanced micro devices") || both.contains("amd") || both.contains("radeon") {
        Some(("AMD", "https://www.amd.com/en/support/download/drivers.html"))
    } else if both.contains("intel") {
        Some(("Intel", "https://www.intel.com/content/www/us/en/support/detect.html"))
    } else {
        None
    }
}

/// Microsoft's basic display driver: no maker's driver is installed.
pub fn is_basic(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains("basic display") || n.contains("базовый видеоадаптер")
}

/// NVIDIA's number from Windows' "31.0.15.5222": the last five digits of
/// the last two parts, "552.22".
pub fn nvidia_version(v: &str) -> Option<String> {
    let parts: Vec<&str> = v.split('.').collect();
    let [_, _, third, fourth] = parts.as_slice() else { return None };
    let digits = format!("{third}{fourth:0>4}");
    if digits.len() < 5 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let last = &digits[digits.len() - 5..];
    Some(format!("{}.{}", &last[..3], &last[3..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_age() {
        assert_eq!(parse_date("12-11-2025"), Some((2025, 12, 11)));
        assert_eq!(parse_date("6/21/2006"), Some((2006, 6, 21)));
        assert_eq!(parse_date("21-06-2006"), None, "Windows writes the month first");
        assert_eq!(age_days((2025, 12, 11), "2026-12-03 18:00:00"), Some(357));
        assert_eq!(age_days((2024, 2, 28), "2024-03-01"), Some(2), "a leap year");
    }

    #[test]
    fn makers() {
        assert_eq!(
            vendor("Advanced Micro Devices, Inc.", "AMD Radeon(TM) Graphics").map(|v| v.0),
            Some("AMD")
        );
        assert_eq!(vendor("NVIDIA", "NVIDIA GeForce RTX 3060").map(|v| v.0), Some("NVIDIA"));
        assert_eq!(vendor("Intel Corporation", "Intel(R) UHD Graphics").map(|v| v.0), Some("Intel"));
        assert_eq!(vendor("Microsoft", "Microsoft Basic Display Adapter"), None);
        assert!(is_basic("Microsoft Basic Display Adapter"));
    }

    #[test]
    fn nvidia_numbers() {
        assert_eq!(nvidia_version("31.0.15.5222").as_deref(), Some("552.22"));
        assert_eq!(nvidia_version("32.0.15.6094").as_deref(), Some("560.94"));
        assert_eq!(nvidia_version("27.21.14.5671").as_deref(), Some("456.71"));
        assert_eq!(nvidia_version("1.2"), None);
    }
}
