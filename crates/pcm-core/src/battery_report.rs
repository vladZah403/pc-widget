//! The battery's capacity month by month, from Windows' own battery report
//! (`powercfg /batteryreport /xml`): Windows writes down the full-charge
//! capacity about once a week since it was installed, so the history is
//! there from the first start. Parsed by hand: the report is flat, and its
//! names (not its words) are the same in every Windows language.

/// One of the report's weekly entries.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Local date of the entry's end, "2026-06-22".
    pub date: String,
    pub design_mwh: u32,
    pub full_mwh: u32,
    pub cycles: Option<u32>,
}

/// A month: its last capacity.
#[derive(Clone, Debug, PartialEq)]
pub struct Month {
    /// "2026-06"
    pub month: String,
    /// Full-charge capacity as % of the design capacity.
    pub health: f32,
    pub full_mwh: u32,
    pub design_mwh: u32,
    pub cycles: Option<u32>,
}

/// What the capacity is heading for.
#[derive(Clone, Debug, PartialEq)]
pub enum Outlook {
    /// Too few months to tell.
    Unknown,
    /// It loses less than 0.1% a month.
    Steady,
    /// It is at or under REPLACE_AT already.
    Worn,
    /// It loses `per_month` % a month and reaches REPLACE_AT in `months`.
    Falling { per_month: f32, months: u32 },
}

/// Under this much of its design capacity a battery is worth replacing
/// (what laptop makers and Windows' own report go by).
pub const REPLACE_AT: f32 = 70.0;

/// The value of ` name="…"` in a tag's text.
fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let key = format!(" {name}=\"");
    let at = tag.find(&key)? + key.len();
    let end = tag[at..].find('"')?;
    Some(&tag[at..at + end])
}

/// The text of the first `<name>…</name>` in `xml`.
fn element<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let at = xml.find(&open)? + open.len();
    let end = xml[at..].find(&format!("</{name}>"))?;
    Some(xml[at..at + end].trim())
}

fn number(s: Option<&str>) -> Option<u32> {
    s?.trim().parse().ok()
}

/// The weekly entries, oldest first, since the battery was last changed;
/// then the battery as it is now (dated `today`), if the report has it.
pub fn parse(xml: &str, today: &str) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    let history = xml.find("<History>").map_or("", |a| {
        let rest = &xml[a..];
        &rest[..rest.find("</History>").unwrap_or(rest.len())]
    });
    for chunk in history.split("<HistoryEntry").skip(1) {
        let tag = &chunk[..chunk.find("/>").unwrap_or(chunk.len())];
        let tag = tag.replace(['\r', '\n', '\t'], " ");
        let date = attr(&tag, "LocalEndDate").or(attr(&tag, "EndDate")).unwrap_or("");
        let (Some(design), Some(full)) =
            (number(attr(&tag, "DesignCapacity")), number(attr(&tag, "FullChargeCapacity")))
        else {
            continue;
        };
        if date.len() < 10 || design == 0 || full == 0 {
            continue;
        }
        // another battery: its story starts here
        if attr(&tag, "BatteryChanged") == Some("1") || out.last().is_some_and(|e| e.design_mwh != design) {
            out.clear();
        }
        out.push(Entry {
            date: date[..10].to_string(),
            design_mwh: design,
            full_mwh: full,
            cycles: number(attr(&tag, "CycleCount")).filter(|c| *c > 0),
        });
    }
    // the battery now (one battery; a second one's numbers follow it)
    if let Some(b) = element(xml, "Batteries").and_then(|b| element(b, "Battery"))
        && let (Some(design), Some(full)) =
            (number(element(b, "DesignCapacity")), number(element(b, "FullChargeCapacity")))
        && design > 0
        && full > 0
        && today.len() >= 10
    {
        if out.last().is_some_and(|e| e.design_mwh != design) {
            out.clear();
        }
        out.push(Entry {
            date: today[..10].to_string(),
            design_mwh: design,
            full_mwh: full,
            cycles: number(element(b, "CycleCount")).filter(|c| *c > 0),
        });
    }
    out
}

/// Each month's last entry, oldest first.
pub fn months(entries: &[Entry]) -> Vec<Month> {
    let mut out: Vec<Month> = Vec::new();
    for e in entries {
        let m = Month {
            month: e.date[..7].to_string(),
            health: (e.full_mwh as f32 / e.design_mwh as f32 * 100.0).min(100.0),
            full_mwh: e.full_mwh,
            design_mwh: e.design_mwh,
            cycles: e.cycles,
        };
        match out.last_mut() {
            Some(last) if last.month == m.month => *last = m,
            _ => out.push(m),
        }
    }
    out
}

/// "2026-06" as a count of months.
fn month_index(m: &str) -> Option<i32> {
    let (y, mo) = m.split_once('-')?;
    Some(y.parse::<i32>().ok()? * 12 + mo.parse::<i32>().ok()? - 1)
}

/// Months from `a` to `b` ("2026-06", "2026-12": 6).
pub fn months_between(a: &str, b: &str) -> i32 {
    month_index(b).unwrap_or(0) - month_index(a).unwrap_or(0)
}

/// "2026-06" + n months.
pub fn add_months(m: &str, n: u32) -> String {
    let i = month_index(m).unwrap_or(0) + n as i32;
    format!("{:04}-{:02}", i / 12, i % 12 + 1)
}

/// Where the last year's months point (a straight line through them).
pub fn outlook(months: &[Month]) -> Outlook {
    let Some(last) = months.last() else { return Outlook::Unknown };
    if last.health <= REPLACE_AT {
        return Outlook::Worn;
    }
    let recent = &months[months.len().saturating_sub(12)..];
    let pts: Vec<(f32, f32)> =
        recent.iter().filter_map(|m| Some((month_index(&m.month)? as f32, m.health))).collect();
    if pts.len() < 3 {
        return Outlook::Unknown;
    }
    let n = pts.len() as f32;
    let (mx, my) = (pts.iter().map(|p| p.0).sum::<f32>() / n, pts.iter().map(|p| p.1).sum::<f32>() / n);
    let sxx: f32 = pts.iter().map(|p| (p.0 - mx).powi(2)).sum();
    if sxx <= 0.0 {
        return Outlook::Unknown;
    }
    let slope = pts.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum::<f32>() / sxx;
    if slope > -0.1 {
        return Outlook::Steady;
    }
    let per_month = -slope;
    let months = ((last.health - REPLACE_AT) / per_month).ceil().max(1.0) as u32;
    Outlook::Falling { per_month, months }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(end: &str, full: u32, cycles: u32, changed: bool) -> String {
        format!(
            "<HistoryEntry\n      StartDate=\"x\"\n      LocalEndDate=\"{end}T10:03:15\"\n      \
             DesignCapacity=\"42000\"\n      FullChargeCapacity=\"{full}\"\n      CycleCount=\"{cycles}\"\n      \
             BatteryChanged=\"{}\"\n      />",
            changed as u8
        )
    }

    fn report(entries: &[String], now_full: u32) -> String {
        format!(
            "<BatteryReport><Batteries><Battery><Id>L21</Id><DesignCapacity>42000</DesignCapacity>\
             <FullChargeCapacity>{now_full}</FullChargeCapacity><CycleCount>301</CycleCount></Battery>\
             </Batteries><RuntimeEstimates><DesignCapacity><Capacity>1</Capacity></DesignCapacity>\
             </RuntimeEstimates><History>{}</History></BatteryReport>",
            entries.join("\n")
        )
    }

    #[test]
    fn weeks_become_months() {
        let xml = report(
            &[
                entry("2026-06-22", 36125, 289, false),
                entry("2026-06-29", 35790, 290, false),
                entry("2026-07-06", 35790, 291, false),
                entry("2026-07-13", 0, 0, false), // no numbers: left out
            ],
            35440,
        );
        let e = parse(&xml, "2026-12-03 18:00:00");
        assert_eq!(e.len(), 4, "three weeks and today");
        assert_eq!(
            e[3],
            Entry { date: "2026-12-03".into(), design_mwh: 42000, full_mwh: 35440, cycles: Some(301) }
        );
        let m = months(&e);
        assert_eq!(m.iter().map(|m| m.month.as_str()).collect::<Vec<_>>(), ["2026-06", "2026-07", "2026-12"]);
        assert_eq!(m[0].full_mwh, 35790, "the month's last week");
        assert!((m[2].health - 84.38).abs() < 0.01);
    }

    #[test]
    fn a_new_battery_starts_over() {
        let xml =
            report(&[entry("2026-01-05", 20000, 900, false), entry("2026-02-02", 41000, 3, true)], 41000);
        let e = parse(&xml, "2026-03-01");
        assert_eq!(e.iter().map(|e| e.full_mwh).collect::<Vec<_>>(), [41000, 41000]);
        assert!(parse("<html>not a report</html>", "2026-03-01").is_empty());
    }

    #[test]
    fn where_it_is_heading() {
        let m = |month: &str, health: f32| Month {
            month: month.into(),
            health,
            full_mwh: 0,
            design_mwh: 0,
            cycles: None,
        };
        assert_eq!(outlook(&[m("2026-01", 90.0), m("2026-02", 89.0)]), Outlook::Unknown);
        let steady = [m("2026-01", 90.0), m("2026-02", 90.1), m("2026-03", 89.95)];
        assert_eq!(outlook(&steady), Outlook::Steady);
        // 1% a month from 80%: 70% in 10 months
        let falling = [m("2025-11", 82.0), m("2025-12", 81.0), m("2026-01", 80.0)];
        match outlook(&falling) {
            Outlook::Falling { per_month, months } => {
                assert!((per_month - 1.0).abs() < 0.01);
                assert_eq!(months, 10);
                assert_eq!(add_months("2026-01", months), "2026-11");
            }
            o => panic!("{o:?}"),
        }
        assert_eq!(outlook(&[m("2026-01", 69.0)]), Outlook::Worn);
        assert_eq!(add_months("2026-11", 3), "2027-02");
        assert_eq!(months_between("2025-11", "2026-02"), 3);
    }
}
