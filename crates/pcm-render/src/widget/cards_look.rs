//! The widget's "cards" look (beta 2, Vlad's concept "Виджет"): a ring, a
//! name, a line and the last minute for the processor, the graphics card,
//! memory and the system drive, then the network and ping; dark or light.
//! Compact: one line a reading, with a bar.
//! Which cards there are, their order and size are the user's
//! (pcm_core::grid): half a row, a row, or a row with the minute big under it.
//!
//! The same readings as the PC Monitor window's home cards, smaller.
//!
//! The gauges look (WidgetLook::Gauges) shows the same readings as round
//! gauges, two a row, under the same header and over the same footer.

use super::*;
use crate::canvas::{Align, Canvas, part};
use crate::format::{dec, fmt_disk, fmt_left, fmt_mem, fmt_speed, fmt_uptime, fmt_written, tr, trf};
use crate::text::{Fonts, Style};
use crate::theme::{DARK_INK, Ink, LIGHT_INK, Rgb, lerp};
use pcm_core::grid::{Place, Size, place};
use tiny_skia::Pixmap;

/// Logical width of the card look (fixed: Ctrl + wheel scales it).
pub const CARDS_W: f32 = 280.0;
/// Logical width of the gauges look.
pub const GAUGES_W: f32 = 300.0;
const TILE_H: f32 = 122.0;
const TILE_GAP: f32 = 8.0;
pub const COMPACT_W: f32 = 264.0;
const HEAD_H: f32 = 46.0;
const ROW_H: f32 = 60.0;
/// A row with the last minute big under it.
const LARGE_H: f32 = 112.0;
/// Between two half cards.
const HALF_GAP: f32 = 16.0;
const FOOT_H: f32 = 38.0;
const LINE_H: f32 = 28.0;

/// What a card draws beside its text.
enum Graph {
    None,
    /// The last minute; `percent`: of 0..100, else of its own peak.
    Minute {
        values: Vec<f32>,
        percent: bool,
    },
    /// Each core's load, 0..100.
    Cores(Vec<f32>),
}

/// One reading of the card look.
struct Reading {
    /// History subject (rows a click opens the window from), if any.
    subject: Option<usize>,
    title: String,
    sub: String,
    /// 0..1 for the ring.
    t: f32,
    /// 0..1 for the colour.
    heat: f32,
    /// The ring's number, "12%".
    value: String,
    graph: Graph,
    /// The short name for the compact look and half cards ("CPU").
    short: String,
    /// The line of a half card.
    brief: String,
    /// The temperature under a gauge ("66°") and its colour's 0..1.
    temp: Option<(String, f32)>,
}

impl Default for Reading {
    fn default() -> Self {
        Reading {
            subject: None,
            title: String::new(),
            sub: String::new(),
            t: 0.0,
            heat: 0.0,
            value: String::new(),
            graph: Graph::None,
            short: String::new(),
            brief: String::new(),
            temp: None,
        }
    }
}

/// "66°" / "≈66°" and its place on the 30..100 ° scale.
fn temp_of(t: Option<f32>, approx: bool) -> Option<(String, f32)> {
    t.map(|t| (format!("{}{t:.0}°", if approx { "≈" } else { "" }), (t - 30.0) / 70.0))
}

/// Bytes per second as MB/s: "0", "2,5", "124".
fn mbs(bps: f64) -> String {
    let v = bps / 1048576.0;
    if v < 0.05 {
        "0".into()
    } else if v < 9.95 {
        dec(format!("{v:.1}"))
    } else {
        format!("{v:.0}")
    }
}

/// `v` of the minute's peak, at least 1 MB/s: the arc of a speed.
fn of_peak(v: f64, minute: &[f32]) -> f32 {
    let peak = minute.iter().copied().fold(1048576.0, f32::max).max(v as f32);
    v as f32 / peak
}

/// The card's reading; None when this PC has nothing for it.
fn reading(key: &str, d: &Data) -> Option<Reading> {
    let minute = |values: &[f32], percent| Graph::Minute { values: values.to_vec(), percent };
    // the system drive, else the first
    let disk = d.disks.iter().find(|x| x.0.eq_ignore_ascii_case("C:")).or(d.disks.first());
    let drive_of = |letter: &str| d.drives.iter().find(|x| x.letters.iter().any(|l| l == letter));
    Some(match key {
        "cpu" => {
            let temp = temp_of(d.temp_cpu, d.temp_cpu_approx);
            let mut sub = Vec::new();
            if let Some((t, _)) = &temp {
                sub.push(format!("{t}C"));
            }
            if let Some(ghz) = d.cpu_clock_ghz {
                sub.push(trf("{v} ГГц", &[("v", dec(format!("{ghz:.2}")))]));
            }
            Reading {
                subject: Some(SUBJECT_CPU),
                title: tr("Процессор"),
                brief: sub.first().cloned().unwrap_or_default(),
                sub: sub.join(" · "),
                t: d.cpu / 100.0,
                heat: d.cpu / 100.0,
                value: format!("{:.0}%", d.cpu),
                graph: minute(&d.cpu_hist, true),
                short: "CPU".into(),
                temp,
            }
        }
        "gpu" => {
            let load = d.gpu_load?;
            let temp = match (d.temp_gpu, d.gpu_shared) {
                (Some(t), _) => temp_of(Some(t), false),
                (None, true) => temp_of(d.temp_cpu, true),
                _ => None,
            };
            let mut sub = Vec::new();
            if let Some((t, _)) = &temp {
                sub.push(format!("{t}C"));
            }
            if let Some(u) = d.vram_used_mb {
                sub.push(format!("VRAM {}", fmt_mem((u as f64 * 1048576.0) as u64)));
            }
            Reading {
                subject: Some(SUBJECT_GPU),
                title: tr("Видеокарта"),
                brief: sub.first().cloned().unwrap_or_default(),
                sub: sub.join(" · "),
                t: load / 100.0,
                heat: load / 100.0,
                value: format!("{load:.0}%"),
                graph: minute(&d.gpu_hist, true),
                short: "GPU".into(),
                temp,
            }
        }
        "ram" => {
            let gb = |b: u64| dec(format!("{:.1}", b as f64 / (1u64 << 30) as f64));
            let total = (d.ram_total as f64 / (1u64 << 30) as f64).round();
            Reading {
                subject: Some(SUBJECT_RAM),
                title: tr("Память"),
                sub: trf(
                    "{used} из {total} ГБ",
                    &[("used", gb(d.ram_used)), ("total", format!("{total:.0}"))],
                ),
                brief: fmt_mem(d.ram_used),
                t: d.ram_pct / 100.0,
                heat: d.ram_pct / 100.0,
                value: format!("{:.0}%", d.ram_pct),
                graph: minute(&d.ram_hist, true),
                short: "RAM".into(),
                temp: None,
            }
        }
        "disks" => {
            let (letter, used, total, pct) = disk?;
            let drive = drive_of(letter);
            let temp = temp_of(drive.and_then(|x| x.temp), false);
            // the ring says how full it is; the line: the SSD's health (it must fit)
            let sub = match drive {
                Some(x) => trf("здоровье {v}%", &[("v", 100u8.saturating_sub(x.wear).to_string())]),
                None => fmt_disk(*used, *total),
            };
            Reading {
                title: trf("Диск {d}", &[("d", letter.clone())]),
                sub,
                brief: temp.as_ref().map_or(String::new(), |(t, _)| format!("{t}C")),
                t: pct / 100.0,
                heat: pct / 100.0,
                value: format!("{pct:.0}%"),
                graph: minute(&d.io_hist, false),
                short: letter.clone(),
                temp,
                ..Reading::default()
            }
        }
        "temps" => {
            let (value, t) = temp_of(d.temp_cpu, d.temp_cpu_approx)?;
            let span = d.temp_stats.iter().find(|(k, _)| k == "cpu").map(|(_, s)| *s);
            Reading {
                subject: Some(SUBJECT_CPU),
                title: tr("Температура CPU"),
                sub: span.map_or(String::new(), |[lo, _, hi]| {
                    trf("от {lo}° до {hi}°", &[("lo", format!("{lo:.0}")), ("hi", format!("{hi:.0}"))])
                }),
                brief: span.map_or(String::new(), |[lo, _, hi]| format!("{lo:.0}–{hi:.0}°")),
                t,
                heat: t,
                value,
                short: "CPU °C".into(),
                ..Reading::default()
            }
        }
        "cores" => {
            let top = d.cores.iter().copied().reduce(f32::max)?;
            Reading {
                subject: Some(SUBJECT_CPU),
                title: tr("Ядра"),
                sub: tr("самое занятое"),
                brief: tr("максимум"),
                t: top / 100.0,
                heat: top / 100.0,
                value: format!("{top:.0}%"),
                graph: Graph::Cores(d.cores.clone()),
                short: tr("Ядра"),
                ..Reading::default()
            }
        }
        "net_graph" => {
            let down: Vec<f32> = d.net_hist.iter().map(|v| v.0 as f32).collect();
            Reading {
                subject: Some(SUBJECT_NET),
                title: tr("Сеть, МБ/с"),
                sub: format!("↓ {} · ↑ {}", mbs(d.net_down), mbs(d.net_up)),
                brief: tr("↓ МБ/с"),
                t: of_peak(d.net_down, &down),
                value: mbs(d.net_down),
                graph: minute(&down, false),
                short: tr("Сеть"),
                ..Reading::default()
            }
        }
        "disk_io" => {
            let both = d.io_read + d.io_write;
            Reading {
                title: tr("Диск, МБ/с"),
                sub: trf("чт. {r} · зап. {w}", &[("r", mbs(d.io_read)), ("w", mbs(d.io_write))]),
                brief: trf("{v} МБ/с", &[("v", String::new())]).trim().to_string(),
                t: of_peak(both, &d.io_hist),
                value: mbs(both),
                graph: minute(&d.io_hist, false),
                short: tr("Диск"),
                ..Reading::default()
            }
        }
        "battery" => {
            let (pct, plugged) = d.battery?;
            let mut sub = Vec::new();
            match d.battery_left {
                _ if plugged => sub.push(tr("от сети")),
                Some(left) => sub.push(fmt_left(left)),
                None => {}
            }
            let wear = d.battery_wear.map(|w| trf("износ {v}%", &[("v", format!("{w:.0}"))]));
            sub.extend(wear);
            Reading {
                title: tr("Батарея"),
                brief: sub.first().cloned().unwrap_or_default(),
                sub: sub.join(" · "),
                t: pct / 100.0,
                // the emptier, the hotter
                heat: 1.0 - pct / 100.0,
                value: format!("{pct:.0}%"),
                short: tr("Батарея"),
                ..Reading::default()
            }
        }
        "ssd" => {
            let drive = disk.and_then(|x| drive_of(&x.0)).or(d.drives.first())?;
            let temp = temp_of(drive.temp, false).map(|(t, _)| format!("{t}C"));
            let written = drive.written.map(|b| trf("записано {v}", &[("v", fmt_written(b))]));
            let health = 100u8.saturating_sub(drive.wear);
            Reading {
                title: tr("Здоровье SSD"),
                sub: temp.iter().cloned().chain(written).collect::<Vec<_>>().join(" · "),
                brief: temp.unwrap_or_default(),
                t: health as f32 / 100.0,
                heat: 1.0 - health as f32 / 100.0,
                value: format!("{health}%"),
                short: "SSD".into(),
                ..Reading::default()
            }
        }
        "fans" => {
            let top = d.fans.iter().copied().reduce(f32::max)?;
            let all: Vec<String> = d.fans.iter().map(|v| format!("{v:.0}")).collect();
            // no fan tells its own limit: 5000 is a fast laptop's
            let t = top / 5000.0;
            Reading {
                title: tr("Вентиляторы"),
                sub: trf("{v} об/мин", &[("v", all.join(" · "))]),
                brief: tr("об/мин"),
                t,
                heat: t,
                value: format!("{top:.0}"),
                short: tr("Кулеры"),
                ..Reading::default()
            }
        }
        "uptime" => {
            let (days, hours) = (d.uptime_s / 86_400, d.uptime_s / 3600);
            Reading {
                title: tr("Без перезагрузки"),
                sub: fmt_uptime(d.uptime_s),
                t: d.uptime_s as f32 / (7.0 * 86_400.0),
                value: match (days, hours) {
                    (0, 0) => tr("<1 ч"),
                    (0, h) => trf("{h} ч", &[("h", h.to_string())]),
                    (days, _) => trf("{d} д", &[("d", days.to_string())]),
                },
                short: tr("Аптайм"),
                ..Reading::default()
            }
        }
        _ => return None,
    })
}

/// Has this PC something to show in that card?
pub fn has_card(key: &str, d: &Data) -> bool {
    reading(key, d).is_some()
}

/// The cards with a reading, and where each goes.
fn laid(d: &Data, view: &View) -> Vec<(Reading, Place)> {
    let gauges = view.look == WidgetLook::Gauges;
    let mut list: Vec<(Reading, Size)> =
        view.cards.iter().filter_map(|c| Some((reading(c.key, d)?, c.sized(gauges)))).collect();
    if list.is_empty() {
        // a card for something this PC no longer has: never an empty widget
        list.extend(reading("cpu", d).map(|r| (r, Size::Row)));
    }
    let places = place(&list.iter().map(|(_, s)| *s).collect::<Vec<_>>());
    list.into_iter().map(|(r, _)| r).zip(places).collect()
}

/// The rows' heights in the cards look.
fn row_heights(list: &[(Reading, Place)]) -> impl Iterator<Item = f32> {
    list.iter().filter(|(_, p)| p.col == 0).map(|(_, p)| if p.size == Size::Large { LARGE_H } else { ROW_H })
}

/// Compact: the processor's temperature as a line of its own, after the cards.
fn temp_line(d: &Data, view: &View) -> bool {
    d.temp_cpu.is_some() && !view.cards.iter().any(|c| c.key == "temps")
}

/// Height of the card look in logical px.
pub fn height(d: &Data, view: &View) -> f32 {
    let list = laid(d, view);
    if view.compact {
        let temp = temp_line(d, view) as u8 as f32;
        return 12.0 + (list.len() as f32 + temp) * LINE_H + 8.0;
    }
    let body = if view.look == WidgetLook::Gauges {
        let rows = list.last().map_or(0, |(_, p)| p.row + 1) as f32;
        rows * TILE_H + (rows - 1.0).max(0.0) * TILE_GAP + 4.0
    } else {
        row_heights(&list).sum()
    };
    HEAD_H + body + if footer(d, view).is_some() { FOOT_H } else { 10.0 }
}

pub fn width(view: &View) -> f32 {
    if view.compact {
        COMPACT_W
    } else if view.look == WidgetLook::Gauges {
        GAUGES_W
    } else {
        CARDS_W
    }
}

/// "↓ 24,5 МБ/с · ↑ 3,2 МБ/с" and "пинг 14 мс"; None when both are hidden.
fn footer(d: &Data, view: &View) -> Option<(String, String)> {
    let hidden = |k: &str| view.hidden.iter().any(|h| h == k);
    let net = (!hidden("net")).then(|| format!("↓ {} · ↑ {}", fmt_speed(d.net_down), fmt_speed(d.net_up)));
    let ping = (!hidden("ping")).then(|| match (d.ping_ready, d.ping) {
        (false, _) => format!("{} …", tr("пинг")),
        (true, Some(ms)) => format!("{} {ms} {}", tr("пинг"), tr("мс")),
        (true, None) => format!("{} —", tr("пинг")),
    });
    (net.is_some() || ping.is_some()).then(|| (net.unwrap_or_default(), ping.unwrap_or_default()))
}

pub fn render(fonts: &mut Fonts, d: &Data, view: &View) -> Option<Frame> {
    let s = view.scale;
    let w = width(view);
    let h = height(d, view);
    let (pw, ph) = ((w * s).round() as u32, (h * s).round() as u32);
    let ink = if view.light { LIGHT_INK } else { DARK_INK };
    let scale = if view.light { view.theme.scale_dark().on_light() } else { view.theme.scale_dark() };
    let mut x = Ctx { c: Canvas::new(pw, ph, s)?, f: fonts, w, scale, boxes: Boxes::default() };
    // the card: the border, then the fill inside it
    x.c.rrect(0.0, 0.0, w, h, RADIUS, ink.border);
    x.c.rrect(1.0 / s, 1.0 / s, w - 1.0 / s, h - 1.0 / s, RADIUS - 1.0 / s, ink.card);
    let list = laid(d, view);
    if view.compact {
        x.compact_lines(d, &list, temp_line(d, view), &ink);
    } else {
        x.card_header(view, &ink);
        let mut y = HEAD_H;
        if view.look == WidgetLook::Gauges {
            let tw = (w - 2.0 * PAD - TILE_GAP) / 2.0;
            let mut rows = 0;
            for (i, (r, p)) in list.iter().enumerate() {
                let x0 = PAD + p.col as f32 * (tw + TILE_GAP);
                let x1 = if p.size == Size::Half { x0 + tw } else { w - PAD };
                let y0 = HEAD_H + p.row as f32 * (TILE_H + TILE_GAP);
                x.gauge_tile(r, x0, y0, x1, y0 + TILE_H, view.hover_row == Some(i), &ink);
                rows = p.row + 1;
            }
            let rows = rows as f32;
            y += rows * TILE_H + (rows - 1.0).max(0.0) * TILE_GAP + 4.0;
        } else {
            let tops: Vec<f32> = row_heights(&list)
                .map(|h| {
                    y += h;
                    y - h
                })
                .collect();
            for (i, (r, p)) in list.iter().enumerate() {
                let (top, hover) = (tops[p.row], view.hover_row == Some(i));
                if p.size == Size::Half {
                    x.card_half(r, p.col, top, hover, &ink);
                } else {
                    x.card_row(r, top, p.size == Size::Large, hover, &ink);
                }
            }
        }
        if let Some((net, ping)) = footer(d, view) {
            x.c.rect(PAD, y + 4.0, w - PAD, y + 4.0 + 1.0 / s, ink.track);
            let base = y + 27.0;
            x.c.text(x.f, PAD, base, &net, Style::Regular, 11.5, ink.dim);
            x.c.rich(x.f, w - PAD, base, &[part(ping, Style::Regular, 11.5, ink.dim)], Align::Right);
        }
    }
    Some(Frame { pm: x.c.pm, boxes: x.boxes })
}

impl Ctx<'_> {
    /// "PC Monitor", the pin, "›" (opens the PC Monitor window) and the ×.
    fn card_header(&mut self, v: &View, ink: &Ink) {
        let w = self.w;
        if v.close_armed {
            self.c.text(
                self.f,
                PAD,
                29.0,
                &tr("Нажми ещё раз — закрыть"),
                Style::SemiBold,
                12.5,
                ink.close_hover,
            );
            self.c.rrect(
                w - PAD - 13.0,
                15.0,
                w - PAD + 5.0,
                33.0,
                5.0,
                lerp(ink.card, ink.close_hover, 0.2),
            );
        } else {
            self.c.text(self.f, PAD, 29.0, "PC Monitor", Style::SemiBold, 14.0, ink.text);
        }
        let cy = 24.0;
        let close_c = if v.close_hover || v.close_armed { ink.close_hover } else { ink.dim };
        self.close_icon(w - PAD - 4.0, cy, close_c, 4.2, 1.5);
        self.boxes.close = self.bx(w - PAD - 14.0, 12.0, w - PAD + 6.0, 36.0);
        // "›": the PC Monitor window
        let ox = w - PAD - 28.0;
        let open_c = if v.open_hover { ink.text } else { ink.dim };
        self.c.line(&[(ox - 2.2, cy - 5.0), (ox + 2.8, cy), (ox - 2.2, cy + 5.0)], 1.6, open_c);
        self.boxes.open = self.bx(ox - 10.0, 12.0, ox + 9.0, 36.0);
        let pin_x = w - PAD - 52.0;
        let mut pin_c = if v.pinned {
            self.scale.at(0.0)
        } else if v.pin_hover {
            ink.text
        } else {
            ink.faint
        };
        if v.pinned && v.pin_hover {
            pin_c = lerp(pin_c, ink.text, 0.35);
        }
        self.pin_icon(pin_x, cy, pin_c);
        self.boxes.pin = self.bx(pin_x - 10.0, 12.0, pin_x + 9.0, 36.0);
    }

    /// A card's place: lit under the mouse, and where a click lands.
    fn card_area(&mut self, r: &Reading, area: [f32; 4], hover: bool, ink: &Ink) {
        let [x0, y0, x1, y1] = area;
        if hover {
            self.c.rrect(x0, y0, x1, y1, 10.0, ink.row_hover);
        }
        // the drive has no history page of its own, the window still opens
        self.boxes.rows.push((r.subject.unwrap_or(usize::MAX), self.bx(x0, y0, x1, y1)));
    }

    /// A small dial: 270° open at the bottom, as the window's instruments,
    /// with the number in it.
    fn dial(&mut self, r: &Reading, cx: f32, cy: f32, ink: &Ink) {
        let (rad, t) = (19.5, r.t.clamp(0.0, 1.0));
        let col = self.scale.at(r.heat.clamp(0.0, 1.0));
        self.c.arc(cx, cy, rad, 135.0, 270.0, 3.5, true, ink.track);
        if t > 0.004 {
            self.c.arc(cx, cy, rad, 135.0, 270.0 * t, 3.5, true, col);
        }
        let num = [part(r.value.clone(), Style::SemiBold, 11.5, col)];
        self.c.rich(self.f, cx, cy + 4.2, &num, Align::Center);
    }

    /// The ring with its number, the name and its line, the last minute:
    /// beside them, or big under them.
    fn card_row(&mut self, r: &Reading, top: f32, large: bool, hover: bool, ink: &Ink) {
        let w = self.w;
        let h = if large { LARGE_H } else { ROW_H };
        self.card_area(r, [PAD - 8.0, top + 2.0, w - PAD + 8.0, top + h - 2.0], hover, ink);
        let cy = top + ROW_H / 2.0;
        self.dial(r, PAD + 22.0, cy, ink);
        let tx = PAD + 56.0;
        let spark_x0 = w - PAD - 76.0;
        let beside = !large && !matches!(r.graph, Graph::None);
        let room = if beside { spark_x0 - 10.0 } else { w - PAD } - tx;
        let title = self.c.ellipsize(self.f, &r.title, Style::SemiBold, 13.0, room);
        self.c.text(self.f, tx, top + 27.0, &title, Style::SemiBold, 13.0, ink.text);
        let sub = self.c.ellipsize(self.f, &r.sub, Style::Regular, 11.5, room);
        self.c.text(self.f, tx, top + 44.0, &sub, Style::Regular, 11.5, ink.dim);
        let col = self.scale.at(r.heat.clamp(0.0, 1.0));
        match &r.graph {
            Graph::None => {}
            Graph::Minute { values, percent } if large => {
                self.minute(PAD, top + ROW_H, w - PAD, top + LARGE_H - 12.0, values, *percent, col, ink);
            }
            Graph::Minute { values, .. } => {
                self.sparkline(spark_x0, cy - 8.0, w - PAD, cy + 8.0, values, col);
            }
            Graph::Cores(v) if large => self.cores(PAD, top + ROW_H, w - PAD, top + LARGE_H - 12.0, v, ink),
            Graph::Cores(v) => self.cores(spark_x0, cy - 12.0, w - PAD, cy + 12.0, v, ink),
        }
    }

    /// Half a row: the ring, the short name and one thing under it.
    fn card_half(&mut self, r: &Reading, col: usize, top: f32, hover: bool, ink: &Ink) {
        let hw = (self.w - 2.0 * PAD - HALF_GAP) / 2.0;
        let x0 = PAD + col as f32 * (hw + HALF_GAP);
        let x1 = x0 + hw;
        self.card_area(r, [x0 - 8.0, top + 2.0, x1 + 8.0, top + ROW_H - 2.0], hover, ink);
        self.dial(r, x0 + 22.0, top + ROW_H / 2.0, ink);
        let tx = x0 + 51.0;
        let name = self.c.ellipsize(self.f, &r.short, Style::SemiBold, 13.0, x1 + 4.0 - tx);
        let base = if r.brief.is_empty() { top + 34.5 } else { top + 27.0 };
        self.c.text(self.f, tx, base, &name, Style::SemiBold, 13.0, ink.text);
        let brief = self.c.ellipsize(self.f, &r.brief, Style::Regular, 11.5, x1 + 4.0 - tx);
        self.c.text(self.f, tx, top + 44.0, &brief, Style::Regular, 11.5, ink.dim);
    }

    /// The last minute, big: from zero, the area under the line lit.
    #[allow(clippy::too_many_arguments)]
    fn minute(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, values: &[f32], pct: bool, c: Rgb, ink: &Ink) {
        self.c.rrect(x0, y0, x1, y1, 6.0, lerp(ink.card, ink.text, 0.035));
        if values.len() < 2 {
            return;
        }
        let peak = values.iter().copied().fold(0.0, f32::max);
        // a calm minute still shows its moves, a busy one its ceiling
        let hi = if pct { (peak * 1.25).clamp(40.0, 100.0) } else { (peak * 1.15).max(1.0) };
        let (top, n) = (y0 + 3.0, values.len());
        let mut pts: Vec<(f32, f32)> = values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let x = x0 + (x1 - x0) * i as f32 / (n - 1) as f32;
                (x, y1 - 1.0 - (y1 - 1.0 - top) * (v / hi).clamp(0.0, 1.0))
            })
            .collect();
        let line = pts.clone();
        pts.extend([(x1, y1), (x0, y1)]);
        self.c.polygon(&pts, lerp(ink.card, c, 0.2));
        self.c.line(&line, 1.6, c);
    }

    /// A bar a core.
    fn cores(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, values: &[f32], ink: &Ink) {
        let n = values.len().max(1) as f32;
        let gap = if n > 16.0 { 1.0 } else { 2.0 };
        let bw = ((x1 - x0 - gap * (n - 1.0)) / n).min(22.0);
        let left = x1 - bw * n - gap * (n - 1.0);
        for (i, v) in values.iter().enumerate() {
            let (t, x) = ((v / 100.0).clamp(0.0, 1.0), left + i as f32 * (bw + gap));
            let r = (bw / 2.0).min(2.0);
            self.c.rrect(x, y0, x + bw, y1, r, ink.track);
            let y = (y1 - (y1 - y0) * t).min(y1 - 1.5);
            self.c.rrect(x, y, x + bw, y1, r.min((y1 - y) / 2.0), self.scale.at(t));
        }
    }

    /// A gauge tile: a 270° arc open at the bottom, the number in it, and
    /// under it the name with the temperature.
    #[allow(clippy::too_many_arguments)]
    fn gauge_tile(&mut self, r: &Reading, x0: f32, y0: f32, x1: f32, y1: f32, hover: bool, ink: &Ink) {
        let fill = if hover { ink.row_hover } else { lerp(ink.card, ink.text, 0.035) };
        self.c.rrect(x0, y0, x1, y1, 12.0, fill);
        let row = self.bx(x0, y0, x1, y1);
        self.boxes.rows.push((r.subject.unwrap_or(usize::MAX), row));
        let t = r.t.clamp(0.0, 1.0);
        let col = self.scale.at(r.heat.clamp(0.0, 1.0));
        let (cx, cy, rad) = ((x0 + x1) / 2.0, y0 + 50.0, 33.0);
        // the scale: a tick every 10%, lit up to the reading
        for i in 0..=10 {
            let a = (135.0 + 27.0 * i as f32).to_radians();
            let lit = t > 0.004 && i as f32 * 0.1 <= t + 1e-4;
            let (r0, r1) = (rad + 6.5, rad + if i % 5 == 0 { 11.5 } else { 9.5 });
            let p0 = (cx + r0 * a.cos(), cy + r0 * a.sin());
            let p1 = (cx + r1 * a.cos(), cy + r1 * a.sin());
            self.c.line(&[p0, p1], if i % 5 == 0 { 1.6 } else { 1.1 }, if lit { col } else { ink.border });
        }
        self.c.arc(cx, cy, rad, 135.0, 270.0, 7.0, true, ink.track);
        if t > 0.004 {
            self.c.arc(cx, cy, rad, 135.0, 270.0 * t, 7.0, true, col);
        }
        // "37" big, "%" small
        let (num, unit) = match r.value.find(['%', ' ']) {
            Some(i) => (r.value[..i].to_string(), r.value[i..].trim().to_string()),
            None => (r.value.clone(), String::new()),
        };
        self.c.rich(
            self.f,
            cx,
            cy + 8.0,
            &[part(num, Style::SemiBold, 22.0, col), part(unit, Style::Regular, 12.0, ink.dim)],
            Align::Center,
        );
        // the name and the temperature, in the arc's open bottom and under it
        let room = x1 - x0 - if r.temp.is_some() { 46.0 } else { 8.0 };
        let title = self.c.ellipsize(self.f, &r.title, Style::Regular, 11.5, room);
        let mut parts = vec![part(title, Style::Regular, 11.5, ink.dim)];
        if let Some((text, tt)) = &r.temp {
            parts.push(part(" · ".to_string(), Style::Regular, 11.5, ink.faint));
            parts.push(part(text.clone(), Style::SemiBold, 11.5, self.scale.at(tt.clamp(0.0, 1.0))));
        }
        self.c.rich(self.f, cx, y1 - 13.0, &parts, Align::Center);
    }

    /// The last minute as a thin line: its own range, so a calm minute still moves.
    fn sparkline(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, values: &[f32], c: Rgb) {
        if values.len() < 2 {
            self.c.line(&[(x0, (y0 + y1) / 2.0), (x1, (y0 + y1) / 2.0)], 1.4, c);
            return;
        }
        let lo = values.iter().copied().fold(f32::MAX, f32::min);
        let hi = values.iter().copied().fold(f32::MIN, f32::max);
        // at least a quarter of the peak (or 20 units) of range: noise stays small
        let span = (hi - lo).max(hi.abs() * 0.25).max(20.0);
        let mid = (hi + lo) / 2.0;
        let (lo, hi) = (mid - span / 2.0, mid + span / 2.0);
        let n = values.len();
        let pts: Vec<(f32, f32)> = values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let x = x0 + (x1 - x0) * i as f32 / (n - 1) as f32;
                (x, y1 - (y1 - y0) * ((v - lo) / (hi - lo)).clamp(0.0, 1.0))
            })
            .collect();
        self.c.line(&pts, 1.4, c);
    }

    /// Compact: "CPU ▬▬▬▬── 12%" a line, the CPU temperature last.
    fn compact_lines(&mut self, d: &Data, list: &[(Reading, Place)], temp: bool, ink: &Ink) {
        let w = self.w;
        let mut lines: Vec<(String, f32, f32, String)> =
            list.iter().map(|(r, _)| (r.short.clone(), r.t, r.heat, r.value.clone())).collect();
        if let Some((value, t)) = temp_of(d.temp_cpu, d.temp_cpu_approx).filter(|_| temp) {
            lines.push(("CPU °C".into(), t, t, value));
        }
        let (bar0, bar1) = (PAD + 64.0, w - PAD - 52.0);
        let mut y = 12.0;
        for (label, t, heat, value) in lines {
            let t = t.clamp(0.0, 1.0);
            let col = self.scale.at(heat.clamp(0.0, 1.0));
            let base = y + LINE_H / 2.0 + 4.0;
            let label = self.c.ellipsize(self.f, &label, Style::Regular, 12.0, bar0 - PAD - 6.0);
            self.c.text(self.f, PAD, base, &label, Style::Regular, 12.0, ink.dim);
            let cy = y + LINE_H / 2.0;
            // an instrument's scale: segments lit up to the reading
            let n = 16;
            let gap = 2.0;
            let sw = (bar1 - bar0 - gap * (n - 1) as f32) / n as f32;
            for i in 0..n {
                let x = bar0 + i as f32 * (sw + gap);
                let lit = t > 0.004 && (i as f32 + 0.5) / n as f32 <= t.max(0.5 / n as f32);
                self.c.rrect(x, cy - 3.5, x + sw, cy + 3.5, 1.5, if lit { col } else { ink.track });
            }
            self.c.rich(self.f, w - PAD, base, &[part(value, Style::SemiBold, 12.5, col)], Align::Right);
            y += LINE_H;
        }
    }
}

/// Logical width of the card shown over a tray icon or the taskbar panel.
pub const HOVER_W: f32 = 250.0;

/// The card over a tray icon or the taskbar panel (cards look): a title,
/// "label ...... value" lines and a hint at the bottom.
pub fn hover_card(
    fonts: &mut Fonts,
    scale: f32,
    title: &str,
    rows: &[(String, String, Rgb)],
    hint: &str,
    light: bool,
) -> Option<Pixmap> {
    hover_card_with(fonts, scale, title, rows, hint, light, None)
}

/// Height of the hover card's graph of the last minute.
const HOVER_GRAPH_H: f32 = 40.0;

/// The hover card with the last minute under its lines (iStat Menus' way):
/// `graph` = the values (0..100, oldest first) and their colour.
pub fn hover_card_with(
    fonts: &mut Fonts,
    scale: f32,
    title: &str,
    rows: &[(String, String, Rgb)],
    hint: &str,
    light: bool,
    graph: Option<(&[f32], Rgb)>,
) -> Option<Pixmap> {
    let ink = if light { LIGHT_INK } else { DARK_INK };
    let row_h = 24.0;
    let graph = graph.filter(|(v, _)| v.len() >= 2);
    let graph_h = if graph.is_some() { HOVER_GRAPH_H + 10.0 } else { 0.0 };
    let h = 46.0 + rows.len() as f32 * row_h + graph_h + if hint.is_empty() { 6.0 } else { 30.0 };
    let w = HOVER_W;
    let mut c = Canvas::new((w * scale).round() as u32, (h * scale).round() as u32, scale)?;
    c.rrect(0.0, 0.0, w, h, 12.0, ink.border);
    c.rrect(1.0 / scale, 1.0 / scale, w - 1.0 / scale, h - 1.0 / scale, 12.0 - 1.0 / scale, ink.card);
    c.text(fonts, PAD, 30.0, title, Style::SemiBold, 13.5, ink.text);
    let mut y = 56.0;
    for (label, value, color) in rows {
        let vw = c.width(fonts, value, Style::SemiBold, 12.5);
        let label = c.ellipsize(fonts, label, Style::Regular, 12.5, w - 2.0 * PAD - vw - 10.0);
        c.text(fonts, PAD, y, &label, Style::Regular, 12.5, ink.dim);
        c.rich(fonts, w - PAD, y, &[part(value.clone(), Style::SemiBold, 12.5, *color)], Align::Right);
        y += row_h;
    }
    if let Some((values, col)) = graph {
        // the last minute: a filled line on a soft track, 0..100
        let (x0, x1) = (PAD, w - PAD);
        let (top, bottom) = (y - 6.0, y - 6.0 + HOVER_GRAPH_H);
        c.rrect(x0, top, x1, bottom, 6.0, ink.track);
        let n = values.len();
        let pts: Vec<(f32, f32)> = values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let x = x0 + 3.0 + (x1 - x0 - 6.0) * i as f32 / (n - 1) as f32;
                (x, bottom - 3.0 - (bottom - top - 6.0) * (v / 100.0).clamp(0.0, 1.0))
            })
            .collect();
        let mut area = pts.clone();
        area.push((pts[n - 1].0, bottom - 3.0));
        area.push((pts[0].0, bottom - 3.0));
        c.polygon(&area, lerp(ink.track, col, 0.35));
        c.line(&pts, 1.5, col);
        y += HOVER_GRAPH_H + 10.0;
    }
    if !hint.is_empty() {
        c.text(fonts, PAD, y + 6.0, hint, Style::Regular, 11.5, ink.faint);
    }
    Some(c.pm)
}

/// A tray icon of the cards look: the number on a square of its colour.
pub fn tray_icon_filled(fonts: &mut Fonts, size: u32, text: &str, color: Rgb) -> Option<Pixmap> {
    let s = size as f32;
    let mut c = Canvas::new(size, size, 1.0)?;
    c.rrect(0.0, 0.0, s, s, s * 0.22, color);
    let luma = 0.299 * color.0 as f32 + 0.587 * color.1 as f32 + 0.114 * color.2 as f32;
    let ink = if luma > 150.0 { (18, 21, 28) } else { (255, 255, 255) };
    let mut px = (s * 0.8).round();
    while px > 6.0 && c.width(fonts, text, Style::SemiBoldCondensed, px) > s * 0.88 {
        px -= 1.0;
    }
    let tw = c.width(fonts, text, Style::SemiBoldCondensed, px);
    let baseline = (s + px * 0.70) / 2.0;
    c.text(fonts, (s - tw) / 2.0, baseline, text, Style::SemiBoldCondensed, px, ink);
    Some(c.pm)
}
