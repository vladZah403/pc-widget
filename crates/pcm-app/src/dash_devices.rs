//! "Оборудование" of the PC Monitor window (beta 2, in the home page's
//! style): a card per part — processor (its cores), graphics card, memory,
//! drives (and their health), network, power, the system and its sensors.
//! Painted with egui; the old card textures (stage 5) are gone from here.

use eframe::egui;
use egui::{Align2, Color32, Painter, Pos2, Rect, Shape, Stroke, Ui, pos2, vec2};
use pcm_core::link::{Signal, band, blame, signal};
use pcm_render::format::{dec, fmt_disk, fmt_left, fmt_mem, fmt_speed, fmt_uptime, tr, trf};
use pcm_render::theme::Scale;
use pcm_render::widget::Data;

use crate::dash_home::{alpha, bold, fit, icon, icon_font, pal, panel, rgb, text_font};
use crate::dash_kit::{GAP, bar, button_at, sparkline};
use crate::stress;
use pcm_core::battery_report::{self, Month, Outlook};
use pcm_win::diskuse::{Item, Place};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// "Что занимает диск C:": counted on a thread when asked.
#[derive(Default)]
struct DiskScan {
    running: bool,
    /// The items and the local time they were counted at ("21:04").
    done: Option<(Vec<Item>, String)>,
}

static SCAN: Mutex<DiskScan> = Mutex::new(DiskScan { running: false, done: None });
static SCAN_FILES: AtomicU64 = AtomicU64::new(0);
static SCAN_STOP: AtomicBool = AtomicBool::new(false);
/// Rows the card shows at most.
const DISK_ROWS: usize = 16;

fn start_scan() {
    let Ok(mut s) = SCAN.lock() else { return };
    if s.running {
        return;
    }
    s.running = true;
    SCAN_FILES.store(0, Ordering::Relaxed);
    let spawned = std::thread::Builder::new().name("disk use".into()).spawn(|| {
        let items = pcm_win::diskuse::scan(&SCAN_STOP, &SCAN_FILES);
        let when = pcm_win::system::local_time().get(11..16).unwrap_or("").to_string();
        if let Ok(mut s) = SCAN.lock() {
            s.done = Some((items, when));
            s.running = false;
        }
    });
    if spawned.is_err() {
        s.running = false;
    }
}

/// "Батарея по месяцам": Windows' battery report, read on a thread when the
/// page first shows (and again after BATTERY_AGAIN).
struct BatteryMonths {
    running: bool,
    /// The months (none: Windows gave no report) and when they were read.
    done: Option<(Vec<Month>, std::time::Instant)>,
}

static BATTERY: Mutex<BatteryMonths> = Mutex::new(BatteryMonths { running: false, done: None });
const BATTERY_AGAIN: std::time::Duration = std::time::Duration::from_secs(6 * 3600);
/// Months the chart shows at most.
const BATTERY_MONTHS: usize = 18;
const MONTH_NAMES: [&str; 12] =
    ["янв", "фев", "мар", "апр", "май", "июн", "июл", "авг", "сен", "окт", "ноя", "дек"];

fn read_battery() {
    let Ok(mut s) = BATTERY.lock() else { return };
    if s.running || s.done.as_ref().is_some_and(|(_, at)| at.elapsed() < BATTERY_AGAIN) {
        return;
    }
    s.running = true;
    let spawned = std::thread::Builder::new().name("battery report".into()).spawn(|| {
        let today = pcm_win::system::local_time();
        let months = pcm_win::battery_report::read()
            .map(|xml| battery_report::months(&battery_report::parse(&xml, &today)))
            .unwrap_or_default();
        if let Ok(mut s) = BATTERY.lock() {
            s.done = Some((months, std::time::Instant::now()));
            s.running = false;
        }
    });
    if spawned.is_err() {
        s.running = false;
    }
}

/// "июн" (and "июн 2026" with the year) for "2026-06".
fn month_name(m: &str, year: bool) -> String {
    let i = m.get(5..7).and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).clamp(1, 12);
    let name = tr(MONTH_NAMES[i - 1]);
    if year { format!("{name} {}", m.get(..4).unwrap_or("")) } else { name }
}

/// "35,4 из 42,0 Вт·ч"
fn wh_of(full: u32, design: u32) -> String {
    trf(
        "{a} из {b} Вт·ч",
        &[
            ("a", dec(format!("{:.1}", full as f32 / 1000.0))),
            ("b", dec(format!("{:.1}", design as f32 / 1000.0))),
        ],
    )
}

/// The card: the capacity as a line over the months, now and where it heads.
fn battery_months(ui: &mut Ui, w: f32, sc: &Scale) {
    read_battery();
    let (running, months) = match BATTERY.lock() {
        Ok(s) => (s.running, s.done.as_ref().map(|(m, _)| m.clone())),
        Err(_) => return,
    };
    let months: Vec<Month> = months.unwrap_or_default();
    let shown = &months[months.len().saturating_sub(BATTERY_MONTHS)..];
    let wide = w >= 760.0;
    let side_w = 300.0;
    let h = if shown.is_empty() {
        100.0
    } else if wide {
        270.0
    } else {
        270.0 + 4.0 * 26.0 + 12.0
    };
    let (r, _) = ui.allocate_exact_size(vec2(w, h), egui::Sense::hover());
    // test runs: show the card (PCM_BATTERY_MONTHS=1)
    if std::env::var_os("PCM_BATTERY_MONTHS").is_some() {
        ui.scroll_to_rect(r, Some(egui::Align::BOTTOM));
    }
    let p = ui.painter().clone();
    let sub = if running && months.is_empty() {
        tr("Читаю отчёт Windows о батарее…")
    } else if shown.is_empty() {
        tr("Windows не дала отчёт о батарее")
    } else {
        tr("Ёмкость полной зарядки от новой батареи, по отчёту Windows")
    };
    head(&p, r, icon::POWER, &tr("Батарея по месяцам"), &sub);
    if running {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
    }
    let Some(last) = shown.last() else { return };
    // the chart: from a little under the lowest month up to 100%
    let lowest = shown.iter().map(|m| m.health).fold(100.0, f32::min);
    // (whole tens, so the middle line is a round number too)
    let lo = (((lowest - 5.0) / 10.0).floor() * 10.0).clamp(0.0, 80.0);
    let (x0, x1) =
        (r.left() + 18.0 + 40.0, if wide { r.right() - 18.0 - side_w - 24.0 } else { r.right() - 18.0 });
    let g = Rect::from_min_max(pos2(x0, r.top() + 76.0), pos2(x1, r.top() + 226.0));
    let y_of = |v: f32| g.bottom() - g.height() * ((v - lo) / (100.0 - lo)).clamp(0.0, 1.0);
    for k in 0..=2 {
        let v = lo + (100.0 - lo) * k as f32 / 2.0;
        let y = y_of(v);
        p.line_segment([pos2(g.left(), y), pos2(g.right(), y)], Stroke::new(1.0, pal().grid));
        p.text(
            pos2(g.left() - 8.0, y),
            Align2::RIGHT_CENTER,
            format!("{v:.0}%"),
            text_font(11.0),
            pal().faint,
        );
    }
    // where a battery is worth replacing
    if battery_report::REPLACE_AT > lo {
        let y = y_of(battery_report::REPLACE_AT);
        let dash = Shape::dashed_line(
            &[pos2(g.left(), y), pos2(g.right(), y)],
            Stroke::new(1.0, pal().hot),
            5.0,
            4.0,
        );
        p.extend(dash);
        p.text(pos2(g.right(), y - 3.0), Align2::RIGHT_BOTTOM, tr("пора менять"), text_font(11.0), pal().hot);
    }
    let n = shown.len();
    let x_of =
        |i: usize| if n == 1 { g.center().x } else { g.left() + g.width() * i as f32 / (n - 1) as f32 };
    let pts: Vec<Pos2> = shown.iter().enumerate().map(|(i, m)| pos2(x_of(i), y_of(m.health))).collect();
    let col = pal().good;
    if n > 1 {
        // a soft fill under the line, a quad per month
        for w in pts.windows(2) {
            let quad = vec![w[0], w[1], pos2(w[1].x, g.bottom()), pos2(w[0].x, g.bottom())];
            p.add(Shape::convex_polygon(quad, alpha(col, 28), Stroke::NONE));
        }
        p.add(Shape::line(pts.clone(), Stroke::new(2.0, col)));
    }
    // a label every few months so they don't crowd; the year on the first and on January
    let every = ((n as f32 * 46.0 / g.width().max(1.0)).ceil() as usize).max(1);
    for (i, (m, pt)) in shown.iter().zip(&pts).enumerate() {
        let hover = ui
            .interact(
                Rect::from_center_size(*pt, vec2(18.0, 18.0)),
                ui.scope_id().with(("battery-month", i)),
                egui::Sense::hover(),
            )
            .on_hover_text(match m.cycles {
                Some(c) => trf(
                    "{month}: {v}% ({wh}), циклов: {c}",
                    &[
                        ("month", month_name(&m.month, true)),
                        ("v", format!("{:.0}", m.health)),
                        ("wh", wh_of(m.full_mwh, m.design_mwh)),
                        ("c", c.to_string()),
                    ],
                ),
                None => trf(
                    "{month}: {v}% ({wh})",
                    &[
                        ("month", month_name(&m.month, true)),
                        ("v", format!("{:.0}", m.health)),
                        ("wh", wh_of(m.full_mwh, m.design_mwh)),
                    ],
                ),
            })
            .hovered();
        p.circle_filled(*pt, if hover { 5.0 } else { 3.5 }, col);
        if i % every == 0 || i + 1 == n {
            let year = i == 0 || m.month.ends_with("-01");
            p.text(
                pos2(pt.x, g.bottom() + 8.0),
                Align2::CENTER_TOP,
                month_name(&m.month, year),
                text_font(11.0),
                pal().dim,
            );
        }
    }
    // now, the cycles, the year's change and the outlook
    let (kx0, kx1, mut y) = if wide {
        (r.right() - 18.0 - side_w, r.right() - 18.0, r.top() + 80.0)
    } else {
        (r.left() + 18.0, r.right() - 18.0, r.top() + 262.0)
    };
    kv(
        &p,
        kx0,
        kx1,
        y,
        &tr("Сейчас"),
        &format!("{:.0}% · {}", last.health, wh_of(last.full_mwh, last.design_mwh)),
        rgb(sc.at(1.0 - last.health / 100.0)),
    );
    y += 26.0;
    if let Some(c) = last.cycles {
        kv(&p, kx0, kx1, y, &tr("Циклов зарядки"), &c.to_string(), pal().text);
        y += 26.0;
    }
    if let Some(first) = months.get(months.len().saturating_sub(13)).filter(|f| f.month != last.month) {
        let d = last.health - first.health;
        let v = format!("{}{}%", if d < 0.0 { "−" } else { "+" }, dec(format!("{:.1}", d.abs())));
        let n = battery_report::months_between(&first.month, &last.month);
        kv(&p, kx0, kx1, y, &trf("За {n} мес.", &[("n", n.to_string())]), &v, pal().text);
        y += 26.0;
    }
    let (text, color) = match battery_report::outlook(&months) {
        Outlook::Unknown => (tr("мало данных"), pal().dim),
        Outlook::Steady => (tr("ёмкость почти не падает"), pal().good),
        Outlook::Worn => (tr("пора менять батарею"), pal().hot),
        Outlook::Falling { months: m, .. } if m > 120 => (tr("больше 10 лет до 70%"), pal().good),
        Outlook::Falling { months: m, .. } => (
            trf("70% ≈ {month}", &[("month", month_name(&battery_report::add_months(&last.month, m), true))]),
            if m <= 12 { pal().warn } else { pal().text },
        ),
    };
    kv(&p, kx0, kx1, y, &tr("Прогноз"), &text, color);
}

/// The stress test's length (minutes) and whether it loads the graphics card.
static STRESS_MIN: AtomicU64 = AtomicU64::new(3);
static STRESS_GPU: AtomicBool = AtomicBool::new(true);

/// "2:05"
fn mm_ss(s: f32) -> String {
    let s = s.max(0.0) as u32;
    format!("{}:{:02}", s / 60, s % 60)
}

/// The temperatures over the test: the processor's line, the graphics
/// card's dashed, the stop limit as a red dashed line.
fn stress_chart(p: &Painter, g: Rect, rep: &stress::Report) {
    let (lo, hi) = (30.0f32, rep.stop_at + 5.0);
    let y_of = |v: f32| g.bottom() - g.height() * ((v - lo) / (hi - lo)).clamp(0.0, 1.0);
    let x_of = |t: f32| g.left() + g.width() * (t / rep.length_s.max(1.0)).clamp(0.0, 1.0);
    for v in [40.0, 60.0, 80.0] {
        if v < hi {
            let y = y_of(v);
            p.line_segment([pos2(g.left(), y), pos2(g.right(), y)], Stroke::new(1.0, pal().grid));
            p.text(
                pos2(g.left() - 8.0, y),
                Align2::RIGHT_CENTER,
                format!("{v:.0}°"),
                text_font(11.0),
                pal().faint,
            );
        }
    }
    let y = y_of(rep.stop_at);
    p.extend(Shape::dashed_line(
        &[pos2(g.left(), y), pos2(g.right(), y)],
        Stroke::new(1.0, pal().hot),
        5.0,
        4.0,
    ));
    p.text(
        pos2(g.right(), y - 3.0),
        Align2::RIGHT_BOTTOM,
        trf("стоп {t}°", &[("t", format!("{:.0}", rep.stop_at))]),
        text_font(11.0),
        pal().hot,
    );
    let line = |pick: fn(&stress::Point) -> Option<f32>| -> Vec<Pos2> {
        rep.points.iter().filter_map(|pt| pick(pt).map(|v| pos2(x_of(pt.t), y_of(v)))).collect()
    };
    let cpu = line(|pt| pt.cpu_t);
    if cpu.len() > 1 {
        p.add(Shape::line(cpu, Stroke::new(2.0, pal().cpu_line)));
    } else if let Some(at) = cpu.first() {
        p.circle_filled(*at, 3.5, pal().cpu_line);
    }
    let gpu = line(|pt| pt.gpu_t);
    if gpu.len() > 1 {
        p.extend(Shape::dashed_line(&gpu, Stroke::new(2.0, pal().gpu_line), 6.0, 4.0));
    }
    p.text(pos2(g.left(), g.bottom() + 6.0), Align2::LEFT_TOP, "0:00", text_font(11.0), pal().faint);
    p.text(
        pos2(g.right(), g.bottom() + 6.0),
        Align2::RIGHT_TOP,
        mm_ss(rep.length_s),
        text_font(11.0),
        pal().faint,
    );
}

/// What the finished test says, and in which colour.
fn stress_verdict(rep: &stress::Report) -> (String, Color32) {
    use stress::End;
    let cool = rep.cpu_max().is_some_and(|t| t < rep.stop_at - 10.0)
        && rep.gpu_max().is_none_or(|t| t < rep.stop_at - 10.0);
    match rep.end {
        Some(End::Hot { t, .. }) => (
            trf(
                "Дошло до {t}°C — тест остановлен. Если так же в играх, почисти охлаждение от пыли и не ставь ноутбук на мягкое.",
                &[("t", format!("{t:.0}"))],
            ),
            pal().hot,
        ),
        Some(End::Throttled) => (
            tr(
                "Процессор сбрасывал частоту из-за перегрева — тест остановлен. Охлаждению не хватает запаса.",
            ),
            pal().hot,
        ),
        Some(End::Done) if cool && rep.limited_s() == 0 => {
            (tr("Охлаждение справляется с запасом."), pal().good)
        }
        Some(End::Done) if rep.limited_s() > 0 => (
            tr("Охлаждение справляется; частоту ограничивало питание — для ноутбука это обычно."),
            pal().warn,
        ),
        Some(End::Done) => (tr("Охлаждение справляется, но без большого запаса."), pal().warn),
        Some(End::Stopped) => (tr("Тест остановлен."), pal().dim),
        Some(End::Unplugged) => (tr("Тест остановлен: ноутбук перешёл на батарею."), pal().dim),
        Some(End::NoSensor) => (tr("Тест остановлен: пропала температура."), pal().dim),
        Some(End::NoData) => (tr("Тест остановлен: перестали приходить показания."), pal().dim),
        None => (String::new(), pal().dim),
    }
}

/// "Проверка охлаждения": the choice and "Запустить", the running test with
/// "Стоп", then what it found.
fn stress_card(ui: &mut Ui, w: f32, d: &Data, sc: &Scale, stop_at: f32) {
    let rep = stress::report();
    let running = rep.as_ref().is_some_and(|r| r.end.is_none());
    let wide = w >= 760.0;
    let side_w = 300.0;
    let h = match &rep {
        None => 196.0,
        Some(_) if wide && running => 300.0,
        Some(_) if wide => 356.0,
        Some(_) => 344.0 + 7.0 * 26.0,
    } + if wide { 0.0 } else { 44.0 };
    let (r, _) = ui.allocate_exact_size(vec2(w, h), egui::Sense::hover());
    // test runs: show the card (PCM_STRESS_CARD=1)
    if std::env::var_os("PCM_STRESS_CARD").is_some() {
        ui.scroll_to_rect(r, Some(egui::Align::BOTTOM));
    }
    let p = ui.painter().clone();
    let sub = match &rep {
        Some(rp) if running => trf("Идёт: осталось {t}", &[("t", mm_ss(rp.length_s - rp.elapsed_s))]),
        _ => tr("Стресс-тест на 1–5 минут: как греется ПК под полной нагрузкой"),
    };
    head(&p, r, icon::CPU, &tr("Проверка охлаждения"), &sub);
    let (x0, x1) = (r.left() + 18.0, r.right() - 18.0);
    let gpu_ok = stress::gpu_watched(d) && !stress::gpu_failed();
    // the buttons beside the title, or under it in a narrow window
    let (ctrl_y, body_y) =
        if wide { (r.top() + 18.0, r.top() + 72.0) } else { (r.top() + 66.0, r.top() + 116.0) };
    // the head's right: "Стоп" while it runs, else the lengths and "Запустить"
    if running {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        let b = Rect::from_min_size(pos2(x1 - 120.0, ctrl_y), vec2(120.0, 34.0));
        if button_at(ui, b, &tr("Стоп"), false, true, "stress-stop") {
            stress::stop(stress::End::Stopped);
        }
    } else {
        let why = stress::why_not(d, stop_at);
        let label =
            if rep.is_some() { tr("Запустить ещё раз") } else { tr("Запустить") };
        let bw = p.layout_no_wrap(label.clone(), bold(13.0), pal().text).size().x + 32.0;
        let b = Rect::from_min_size(pos2(x1 - bw, ctrl_y), vec2(bw, 34.0));
        let minutes = STRESS_MIN.load(Ordering::Relaxed) as u32;
        let mut bx = b.left() - 12.0;
        for m in stress::LENGTHS.iter().rev() {
            let t = trf("{m} мин", &[("m", m.to_string())]);
            let mw = p.layout_no_wrap(t.clone(), bold(12.0), pal().text).size().x + 22.0;
            let mr = Rect::from_min_size(pos2(bx - mw, ctrl_y + 3.0), vec2(mw, 28.0));
            if button_at(ui, mr, &t, *m == minutes, false, &format!("stress-len-{m}")) {
                STRESS_MIN.store(u64::from(*m), Ordering::Relaxed);
            }
            bx = mr.left() - 6.0;
        }
        if why.is_none() && button_at(ui, b, &label, true, false, "stress-start") {
            let gpu = gpu_ok && STRESS_GPU.load(Ordering::Relaxed);
            stress::start(minutes, gpu, stop_at);
        } else if why.is_some() {
            p.rect_stroke(b, 9.0, Stroke::new(1.0, pal().border), egui::StrokeKind::Inside);
            p.text(b.center(), Align2::CENTER_CENTER, &label, bold(13.0), pal().faint);
        }
        // what it does and when it stops; why it can't start now
        let mut y = body_y;
        if rep.is_none() {
            let text = trf(
                "Нагружает процессор (и видеокарту, если выбрано) и следит за температурой и частотой. ПК остаётся рабочим. Тест сам остановится при {t}°C (порог из «Предупреждений»), при сбросе частоты из-за перегрева или если отключить зарядку.",
                &[("t", format!("{stop_at:.0}"))],
            );
            y += note(&p, x0, y, (x1 - x0).min(900.0), &text) + 12.0;
        } else {
            y = r.bottom() - 40.0;
        }
        // "И видеокарту"
        let gr = Rect::from_min_size(pos2(x0, y), vec2(360.0, 26.0));
        if gpu_ok {
            let on = STRESS_GPU.load(Ordering::Relaxed);
            let resp = ui.interact(gr, ui.scope_id().with("stress-gpu"), egui::Sense::click());
            crate::dash_kit::switch(
                ui,
                &p,
                Rect::from_min_size(gr.min, vec2(38.0, 22.0)),
                on,
                "stress-gpu-sw",
            );
            p.text(
                pos2(gr.left() + 48.0, gr.top() + 11.0),
                Align2::LEFT_CENTER,
                tr("И видеокарту"),
                text_font(13.0),
                pal().text,
            );
            if resp.clicked() {
                STRESS_GPU.store(!on, Ordering::Relaxed);
            }
        } else {
            let t = if stress::gpu_failed() {
                tr("Видеокарту здесь не нагрузить (старый OpenGL) — только процессор")
            } else {
                tr("У видеокарты нет датчика температуры — её не нагружаю")
            };
            p.text(pos2(x0, gr.top() + 11.0), Align2::LEFT_CENTER, t, text_font(12.5), pal().dim);
        }
        if let Some(why) = why {
            p.text(pos2(x1, gr.top() + 11.0), Align2::RIGHT_CENTER, why, text_font(12.5), pal().warn);
        }
    }
    let Some(rep) = rep else { return };
    // the chart, and beside it (or under it) the numbers
    let top = body_y;
    let (cx1, kx0, kx1, mut ky) =
        if wide { (x1 - side_w - 24.0, x1 - side_w, x1, top + 4.0) } else { (x1, x0, x1, top + 214.0) };
    let g = Rect::from_min_max(pos2(x0 + 36.0, top + 8.0), pos2(cx1, top + 180.0));
    stress_chart(&p, g, &rep);
    let (first_clock, late_clock) = rep.clocks();
    let last = rep.points.last();
    let temp_kv = |p: &Painter, y: f32, label: &str, now: Option<f32>, max: Option<f32>| {
        let Some(max) = max else { return false };
        let v = match now.filter(|_| running) {
            Some(n) => trf("{n}°C · макс {m}°C", &[("n", format!("{n:.0}")), ("m", format!("{max:.0}"))]),
            None => trf("макс {m}°C", &[("m", format!("{max:.0}"))]),
        };
        kv(p, kx0, kx1, y, label, &v, rgb(sc.heat(max)));
        true
    };
    if temp_kv(&p, ky, &tr("Процессор"), last.and_then(|l| l.cpu_t), rep.cpu_max()) {
        ky += 26.0;
    }
    if temp_kv(&p, ky, &tr("Видеокарта"), last.and_then(|l| l.gpu_t), rep.gpu_max()) {
        ky += 26.0;
    }
    if let Some(now) = if running { last.and_then(|l| l.clock) } else { late_clock } {
        let v = match first_clock {
            Some(f) => {
                trf("{n} ГГц (было {f})", &[("n", dec(format!("{now:.2}"))), ("f", dec(format!("{f:.2}")))])
            }
            None => trf("{n} ГГц", &[("n", dec(format!("{now:.2}")))]),
        };
        kv(&p, kx0, kx1, ky, &tr("Частота под нагрузкой"), &v, pal().text);
        ky += 26.0;
    }
    if let Some(l) = last.filter(|_| running) {
        kv(&p, kx0, kx1, ky, &tr("Загрузка процессора"), &format!("{:.0}%", l.load), pal().text);
        ky += 26.0;
    }
    let limited = rep.limited_s();
    kv(
        &p,
        kx0,
        kx1,
        ky,
        &tr("Частота ограничивалась"),
        &if limited == 0 { tr("нет") } else { trf("{s} с", &[("s", limited.to_string())]) },
        if limited == 0 { pal().good } else { pal().warn },
    );
    ky += 26.0;
    if !running {
        kv(&p, kx0, kx1, ky, &tr("Длился"), &mm_ss(rep.elapsed_s), pal().text);
        ky += 26.0;
    }
    // the graphics card's load: drawn here, a moving pattern
    if running && rep.gpu {
        let gr = Rect::from_min_size(pos2(kx0, ky + 8.0), vec2(kx1 - kx0, 64.0));
        if let Some(cb) = stress::gpu_load(gr, pal().card_hi, pal().gpu_line) {
            p.add(cb);
            ui.ctx().request_repaint();
        }
        p.text(
            pos2(kx0, gr.bottom() + 4.0),
            Align2::LEFT_TOP,
            tr("Нагрузка на видеокарту — пока открыта эта страница"),
            text_font(11.0),
            pal().faint,
        );
    }
    if !running {
        let (text, color) = stress_verdict(&rep);
        let wrap = if wide { cx1 - x0 } else { x1 - x0 };
        let gy = if wide { g.bottom() + 30.0 } else { ky + 6.0 };
        let gal = p.layout(text, bold(13.0), color, wrap.min(760.0));
        p.galley(pos2(x0, gy), gal, color);
    }
}

/// "Очистить": what is ticked, a cleanup running, and what it freed.
struct Clean {
    asking: bool,
    bin: bool,
    temp: bool,
    updates: bool,
    running: bool,
    /// Bytes freed and files left (in use or fresh).
    result: Option<(u64, u32)>,
}

static CLEAN: Mutex<Clean> =
    Mutex::new(Clean { asking: false, bin: true, temp: true, updates: true, running: false, result: None });

/// Empty what is ticked on a thread, then count the drive again.
fn start_clean(bin: bool, temp: bool, updates: bool) {
    use pcm_win::cleanup;
    if let Ok(mut c) = CLEAN.lock() {
        if c.running {
            return;
        }
        c.running = true;
        c.asking = false;
    }
    let _ = std::thread::Builder::new().name("cleanup".into()).spawn(move || {
        let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        let (mut bytes, mut kept) = (0u64, 0u32);
        if bin && let Some(b) = cleanup::empty_recycle_bin(&drive) {
            bytes += b;
        }
        let admin = pcm_win::system::is_admin();
        for (on, dir) in [(temp, cleanup::temp_folder()), (updates && admin, cleanup::updates_folder())] {
            if let (true, Some(dir)) = (on, dir) {
                let f = cleanup::clean(&dir, cleanup::KEEP);
                bytes += f.bytes;
                kept += f.kept;
            }
        }
        if let Ok(mut c) = CLEAN.lock() {
            c.running = false;
            c.result = Some((bytes, kept));
        }
        start_scan();
    });
}

/// "12,4 ГБ" or "850 МБ".
fn size(bytes: u64) -> String {
    let gb = bytes as f64 / (1u64 << 30) as f64;
    if gb >= 1.0 {
        trf("{v} ГБ", &[("v", dec(format!("{gb:.1}")))])
    } else {
        trf("{v} МБ", &[("v", format!("{:.0}", bytes as f64 / 1048576.0))])
    }
}

/// The card: a button that counts, then the biggest places with "Открыть".
fn disk_use(ui: &mut Ui, w: f32) {
    let (running, done) = match SCAN.lock() {
        Ok(s) => (s.running, s.done.clone()),
        Err(_) => return,
    };
    let rows: Vec<Item> = done
        .as_ref()
        .map(|(items, _)| items.iter().filter(|i| i.bytes >= 1 << 20).take(DISK_ROWS).cloned().collect())
        .unwrap_or_default();
    let row_h = 36.0;
    let (asking, cleaning, result) =
        CLEAN.lock().map(|c| (c.asking, c.running, c.result)).unwrap_or_default();
    // the cleanable places and their sizes, from the count
    let size_of_named = |name: &str| {
        done.as_ref().and_then(|(items, _)| items.iter().find(|i| i.named && i.name == name)).map(|i| i.bytes)
    };
    let places = [
        ("Корзина", size_of_named("Корзина")),
        ("Временные файлы", size_of_named("Временные файлы")),
        ("Загрузки обновлений Windows", size_of_named("Загрузки обновлений Windows")),
    ];
    let ask_h = if asking { 3.0 * 34.0 + 64.0 } else { 0.0 };
    let h = 76.0 + ask_h + rows.len() as f32 * row_h + if rows.is_empty() { 0.0 } else { 8.0 };
    let (r, _) = ui.allocate_exact_size(vec2(w, h), egui::Sense::hover());
    // test runs: count right away and show the card (PCM_DISK_SCAN=1)
    if std::env::var_os("PCM_DISK_SCAN").is_some() {
        if !running && done.is_none() {
            start_scan();
        }
        ui.scroll_to_rect(r, Some(egui::Align::BOTTOM));
    }
    let p = ui.painter().clone();
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let sub = if cleaning {
        tr("Очищаю…")
    } else if let Some((bytes, kept)) = result.filter(|_| !running) {
        trf(
            "Освобождено {v}; оставлено файлов: {n} (заняты или свежие)",
            &[("v", size(bytes)), ("n", kept.to_string())],
        )
    } else if running {
        trf("Считаю… файлов: {n}", &[("n", SCAN_FILES.load(Ordering::Relaxed).to_string())])
    } else if let Some((_, when)) = &done {
        trf("Посчитано в {time}", &[("time", when.clone())])
    } else {
        tr("Нажми «Посчитать»: это займёт до минуты")
    };
    head(&p, r, icon::DISK, &trf("Что занимает диск {d}", &[("d", drive)]), &sub);
    let label = if done.is_some() { tr("Посчитать заново") } else { tr("Посчитать") };
    let bw = p.layout_no_wrap(label.clone(), bold(13.0), pal().text).size().x + 32.0;
    let b = Rect::from_min_size(pos2(r.right() - 18.0 - bw, r.top() + 18.0), vec2(bw, 32.0));
    if running || cleaning {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
    } else if button_at(ui, b, &label, done.is_none(), false, "disk-scan") {
        start_scan();
    }
    // "Очистить…": the places to empty, ticked, and a confirmation
    let (x0, x1) = (r.left() + 18.0, r.right() - 18.0);
    if done.is_some() && !running && !cleaning && !asking {
        let label = tr("Очистить…");
        let cw = p.layout_no_wrap(label.clone(), bold(13.0), pal().text).size().x + 32.0;
        let cb = Rect::from_min_size(pos2(b.left() - 10.0 - cw, b.top()), vec2(cw, 32.0));
        if button_at(ui, cb, &label, false, false, "disk-clean")
            && let Ok(mut c) = CLEAN.lock()
        {
            c.asking = true;
            c.result = None;
        }
    }
    // test runs: the confirmation open once the count is done (PCM_DISK_CLEAN=1)
    static ASKED_ONCE: AtomicBool = AtomicBool::new(false);
    if std::env::var_os("PCM_DISK_CLEAN").is_some()
        && done.is_some()
        && !ASKED_ONCE.swap(true, Ordering::Relaxed)
        && let Ok(mut c) = CLEAN.lock()
    {
        c.asking = true;
    }
    if asking {
        let admin = pcm_win::system::is_admin();
        let mut y = r.top() + 72.0;
        let Ok(mut c) = CLEAN.lock() else { return };
        for (k, (name, bytes)) in places.iter().enumerate() {
            let row = Rect::from_min_size(pos2(x0, y), vec2(x1 - x0, 30.0));
            let locked = k == 2 && !admin;
            let on = match k {
                0 => &mut c.bin,
                1 => &mut c.temp,
                _ => &mut c.updates,
            };
            let resp = ui.interact(row, ui.scope_id().with(("clean-row", k)), egui::Sense::click());
            if resp.clicked() && !locked {
                *on = !*on;
            }
            crate::dash_kit::switch(
                ui,
                &p,
                Rect::from_min_size(pos2(x0, y + 4.0), vec2(38.0, 22.0)),
                *on && !locked,
                ("clean-sw", k),
            );
            let text = match k {
                1 => trf("{name} (старше суток)", &[("name", tr(name))]),
                _ => tr(name),
            };
            p.text(
                pos2(x0 + 50.0, y + 15.0),
                Align2::LEFT_CENTER,
                text,
                text_font(13.0),
                if locked { pal().faint } else { pal().text },
            );
            let right = if locked {
                tr("нужны права администратора")
            } else {
                bytes.map_or_else(|| "—".into(), size)
            };
            p.text(pos2(x1, y + 15.0), Align2::RIGHT_CENTER, right, text_font(12.5), pal().dim);
            y += 34.0;
        }
        let (bin, temp, updates) = (c.bin, c.temp, c.updates && admin);
        drop(c);
        p.text(
            pos2(x0, y + 6.0),
            Align2::LEFT_TOP,
            tr("Удаляется насовсем, без корзины. Файлы, занятые программами, останутся."),
            text_font(12.0),
            pal().faint,
        );
        let go = Rect::from_min_size(pos2(x1 - 120.0, y + 2.0), vec2(120.0, 30.0));
        let cancel = Rect::from_min_size(pos2(go.left() - 110.0, y + 2.0), vec2(100.0, 30.0));
        if button_at(ui, go, &tr("Очистить"), false, true, "clean-go") && (bin || temp || updates) {
            start_clean(bin, temp, updates);
        }
        if button_at(ui, cancel, &tr("Отмена"), false, false, "clean-cancel")
            && let Ok(mut c) = CLEAN.lock()
        {
            c.asking = false;
        }
    }
    let max = rows.first().map_or(1, |i| i.bytes.max(1));
    let open_w = 96.0;
    let size_x = x1 - open_w - 16.0; // right edge of the size
    let bar_w = ((x1 - x0) * 0.22).clamp(80.0, 220.0);
    let bar_x = size_x - 84.0 - bar_w;
    let mut y = r.top() + 72.0 + ask_h;
    for (k, it) in rows.iter().enumerate() {
        let cy = y + row_h / 2.0;
        let name = if it.named { tr(&it.name) } else { it.name.clone() };
        p.text(
            pos2(x0, cy),
            Align2::LEFT_CENTER,
            fit(&p, &name, &text_font(13.0), bar_x - x0 - 16.0),
            text_font(13.0),
            pal().text,
        );
        bar(
            &p,
            Rect::from_min_size(pos2(bar_x, cy - 2.5), vec2(bar_w, 5.0)),
            it.bytes as f32 / max as f32,
            pal().gpu_line,
        );
        p.text(pos2(size_x, cy), Align2::RIGHT_CENTER, size(it.bytes), bold(13.0), pal().text);
        let ob = Rect::from_min_size(pos2(x1 - open_w, cy - 14.0), vec2(open_w, 28.0));
        match it.place {
            Place::Folder | Place::RecycleBin => {
                if button_at(ui, ob, &tr("Открыть"), false, false, &format!("disk-open-{k}")) {
                    pcm_win::autostart::open(&it.path.to_string_lossy());
                }
            }
            Place::SystemFile => {
                let tip = if it.path.to_string_lossy().to_lowercase().ends_with("hiberfil.sys") {
                    tr("Если гибернация не нужна, её выключает команда powercfg /h off (от администратора)")
                } else {
                    tr("Размер задаётся в «Параметры быстродействия → Дополнительно → Виртуальная память»")
                };
                let t =
                    p.text(ob.center(), Align2::CENTER_CENTER, tr("системный"), text_font(12.0), pal().faint);
                ui.interact(t.expand(6.0), ui.scope_id().with(("disk-tip", k)), egui::Sense::hover())
                    .on_hover_text(tip);
            }
        }
        y += row_h;
    }
}

/// A card's head: the icon in its box, the title and a line under it.
pub(crate) fn head(p: &Painter, r: Rect, glyph: &str, title: &str, sub: &str) {
    panel(p, r);
    let ib = Rect::from_min_size(pos2(r.left() + 18.0, r.top() + 16.0), vec2(34.0, 34.0));
    p.rect_filled(ib, 9.0, pal().card_hi);
    p.text(ib.center(), Align2::CENTER_CENTER, glyph, icon_font(16.0), pal().dim);
    let tx = ib.right() + 12.0;
    let room = r.right() - 18.0 - tx;
    p.text(
        pos2(tx, r.top() + 16.0),
        Align2::LEFT_TOP,
        fit(p, title, &bold(14.5), room),
        bold(14.5),
        pal().text,
    );
    if !sub.is_empty() {
        p.text(
            pos2(tx, r.top() + 36.0),
            Align2::LEFT_TOP,
            fit(p, sub, &text_font(12.0), room),
            text_font(12.0),
            pal().dim,
        );
    }
}

/// A ring: the track, the value's arc from the top, the number inside.
fn ring(p: &Painter, c: Pos2, rad: f32, t: Option<f32>, color: Color32, big: &str, unit: &str) {
    crate::dash_kit::dial(p, c, rad - 4.0, t, color, big, unit, 30.0);
}

/// "label ........ value" from x0 to x1.
fn kv(p: &Painter, x0: f32, x1: f32, y: f32, label: &str, value: &str, color: Color32) {
    p.text(pos2(x0, y), Align2::LEFT_TOP, label, text_font(12.5), pal().dim);
    let lw = p.layout_no_wrap(label.to_string(), text_font(12.5), pal().dim).size().x;
    let room = (x1 - x0 - lw - 12.0).max(20.0);
    p.text(pos2(x1, y), Align2::RIGHT_TOP, fit(p, value, &bold(12.5), room), bold(12.5), color);
}

/// A note in the card's empty space ("Батареи нет", a sensor hint).
fn note(p: &Painter, x: f32, y: f32, w: f32, text: &str) -> f32 {
    let g = p.layout(text.to_string(), text_font(12.5), pal().dim, w);
    let h = g.size().y;
    p.galley(pos2(x, y), g, pal().dim);
    h
}

fn gb(b: u64) -> String {
    dec(format!("{:.1}", b as f64 / (1u64 << 30) as f64))
}

fn temp(t: Option<f32>, approx: bool, sc: &Scale) -> (String, Color32) {
    match t {
        Some(t) => (format!("{}{t:.0}°C", if approx { "≈" } else { "" }), rgb(sc.heat(t))),
        None => ("—".into(), pal().faint),
    }
}

/// The cards' heights for this data (drives and fans make them grow).
fn heights(d: &Data) -> [f32; 7] {
    let drives = d.disks.len() as f32 * 46.0 + d.drives.len() as f32 * 44.0;
    let fans = d.fans.len().min(4) as f32 * 24.0;
    let link = link_rows(d, pal().text).len() as f32 * 24.0;
    let net = 240.0 + if link > 0.0 { link + 12.0 } else { 0.0 };
    [270.0, 270.0, 240.0, (100.0 + drives).max(240.0), net, 240.0, 220.0 + fans]
}

pub fn ui(ui: &mut Ui, d: Option<&Data>, sc: Option<&Scale>, stop_at: f32) {
    let (Some(d), Some(sc)) = (d, sc) else {
        ui.label(egui::RichText::new(tr("Жду данные от виджета…")).color(pal().dim));
        return;
    };
    let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]);
    // test runs may ask for a place further down
    if let Some(y) = std::env::var("PCM_DEVICES_SCROLL").ok().and_then(|v| v.parse().ok()) {
        area = area.vertical_scroll_offset(y);
    }
    area.show(ui, |ui| {
        let w = ui.available_width();
        let cols = if w >= 980.0 { 2 } else { 1 };
        let cw = (w - GAP * (cols - 1) as f32) / cols as f32;
        crate::dash_health::card(ui, w, d);
        ui.add_space(GAP);
        let hs = heights(d);
        let painters: [fn(&Painter, Rect, &Data, &Scale); 7] =
            [cpu, gpu, memory, drives, network, power, system];
        for (row, idx) in (0..7).collect::<Vec<_>>().chunks(cols).enumerate() {
            if row > 0 {
                ui.add_space(GAP);
            }
            let h = idx.iter().map(|&i| hs[i]).fold(0.0, f32::max);
            let (r, _) = ui.allocate_exact_size(vec2(w, h), egui::Sense::hover());
            let p = ui.painter();
            for (k, &i) in idx.iter().enumerate() {
                let cell = Rect::from_min_size(pos2(r.left() + k as f32 * (cw + GAP), r.top()), vec2(cw, h));
                painters[i](p, cell, d, sc);
            }
        }
        ui.add_space(GAP);
        crate::dash_speed::card(ui, w);
        ui.add_space(GAP);
        if d.battery.is_some() || std::env::var_os("PCM_BATTERY_MONTHS").is_some() {
            crate::dash_drain::card(ui, w);
            ui.add_space(GAP);
            battery_months(ui, w, sc);
            ui.add_space(GAP);
        }
        stress_card(ui, w, d, sc, stop_at);
        ui.add_space(GAP);
        disk_use(ui, w);
        ui.add_space(8.0);
    });
}

fn cpu(p: &Painter, r: Rect, d: &Data, sc: &Scale) {
    let mut sub = Vec::new();
    if let Some(c) = d.cpu_cores {
        sub.push(trf("ядер: {n}", &[("n", c.to_string())]));
    }
    if !d.cores.is_empty() {
        sub.push(trf("потоков: {n}", &[("n", d.cores.len().to_string())]));
    }
    let name = if d.cpu_name.is_empty() { tr("Процессор") } else { d.cpu_name.clone() };
    head(p, r, icon::CPU, &name, &sub.join(" · "));
    let col = rgb(sc.at(d.cpu / 100.0));
    let c = pos2(r.left() + 18.0 + 52.0, r.top() + 72.0 + 52.0);
    ring(p, c, 46.0, Some(d.cpu / 100.0), col, &format!("{:.0}", d.cpu), "%");
    // beside the ring; not across a wide card
    let (x0, x1) = (r.left() + 150.0, (r.right() - 18.0).min(r.left() + 470.0));
    let mut y = r.top() + 80.0;
    let clock = d.cpu_clock_ghz.map_or("—".into(), |g| trf("{v} ГГц", &[("v", dec(format!("{g:.2}")))]));
    kv(p, x0, x1, y, &tr("Частота"), &clock, pal().text);
    y += 26.0;
    let (t, tc) = temp(d.temp_cpu, d.temp_cpu_approx, sc);
    kv(p, x0, x1, y, &tr("Температура"), &t, tc);
    y += 26.0;
    let power = d.cpu_power_w.map_or("—".into(), |w| trf("{v} Вт", &[("v", dec(format!("{w:.1}")))]));
    kv(p, x0, x1, y, &tr("Мощность"), &power, pal().text);
    // the threads' load as bars along the bottom
    if !d.cores.is_empty() {
        let top = r.bottom() - 70.0;
        p.text(pos2(r.left() + 18.0, top - 2.0), Align2::LEFT_BOTTOM, tr("Ядра"), text_font(12.0), pal().dim);
        let max = d.cores.iter().copied().fold(0.0, f32::max);
        p.text(
            pos2(r.right() - 18.0, top - 2.0),
            Align2::RIGHT_BOTTOM,
            trf("макс {v}%", &[("v", format!("{max:.0}"))]),
            text_font(12.0),
            pal().dim,
        );
        let n = d.cores.len() as f32;
        let area =
            Rect::from_min_max(pos2(r.left() + 18.0, top + 6.0), pos2(r.right() - 18.0, r.bottom() - 18.0));
        let step = area.width() / n;
        for (i, v) in d.cores.iter().enumerate() {
            let x = area.left() + i as f32 * step;
            let col = Rect::from_min_max(pos2(x + 1.5, area.top()), pos2(x + step - 1.5, area.bottom()));
            p.rect_filled(col, 3.0, pal().grid);
            let h = (col.height() * (v / 100.0).clamp(0.0, 1.0)).max(2.0);
            p.rect_filled(
                Rect::from_min_max(pos2(col.left(), col.bottom() - h), col.max),
                3.0,
                rgb(sc.at(v / 100.0)),
            );
        }
    }
}

fn gpu(p: &Painter, r: Rect, d: &Data, sc: &Scale) {
    let name = d.gpu_name.clone().unwrap_or_else(|| tr("Видеокарта"));
    let sub = if d.gpu_shared { tr("встроенная") } else { tr("отдельная") };
    head(p, r, icon::GPU, &name, &sub);
    let t = d.gpu_load.map(|l| l / 100.0);
    let col = rgb(sc.at(t.unwrap_or(0.0)));
    let c = pos2(r.left() + 18.0 + 52.0, r.top() + 72.0 + 52.0);
    ring(
        p,
        c,
        46.0,
        t,
        col,
        &d.gpu_load.map_or("—".into(), |l| format!("{l:.0}")),
        if t.is_some() { "%" } else { "" },
    );
    // beside the ring; not across a wide card
    let (x0, x1) = (r.left() + 150.0, (r.right() - 18.0).min(r.left() + 470.0));
    let mut y = r.top() + 80.0;
    let (tt, tc) = match (d.temp_gpu, d.gpu_shared) {
        (Some(t), _) => temp(Some(t), false, sc),
        (None, true) => temp(d.temp_cpu, true, sc),
        _ => temp(None, false, sc),
    };
    kv(p, x0, x1, y, &tr("Температура"), &tt, tc);
    y += 26.0;
    let clock = d.gpu_clock.map_or("—".into(), |c| trf("{v} МГц", &[("v", format!("{c:.0}"))]));
    kv(p, x0, x1, y, &tr("Частота"), &clock, pal().text);
    y += 26.0;
    let mb = |v: f32| fmt_mem((v as f64 * 1048576.0) as u64);
    match (d.vram_used_mb, d.vram_total_mb) {
        (Some(u), Some(t)) if t > 0.0 => {
            kv(p, x0, x1, y, "VRAM", &format!("{} / {}", mb(u), mb(t)), pal().text);
            bar(p, Rect::from_min_size(pos2(x0, y + 24.0), vec2(x1 - x0, 6.0)), u / t, rgb(sc.at(u / t)));
        }
        (Some(u), _) => kv(p, x0, x1, y, "VRAM", &mb(u), pal().text),
        _ => {}
    }
    // the driver: its version and date
    if let Some(dr) = crate::dash_health::gpu_driver(d) {
        let y = if d.vram_used_mb.is_some() { y + 40.0 } else { y };
        kv(p, x0, x1, y, &tr("Драйвер"), &crate::dash_health::driver_text(dr), pal().text);
    }
    // the last minute of its load
    let spark = Rect::from_min_max(
        pos2(r.left() + 18.0, r.bottom() - 54.0),
        pos2(r.right() - 18.0, r.bottom() - 18.0),
    );
    p.text(
        pos2(spark.left(), spark.top() - 6.0),
        Align2::LEFT_BOTTOM,
        tr("Последняя минута"),
        text_font(12.0),
        pal().dim,
    );
    sparkline(p, spark, &d.gpu_hist, col);
}

fn memory(p: &Painter, r: Rect, d: &Data, sc: &Scale) {
    let mut sub = String::new();
    if let Some(k) = &d.mem_kind {
        sub = match d.mem_speed {
            Some(s) => format!("{k}-{s}"),
            None => k.clone(),
        };
    }
    if !d.mem_sticks.is_empty() {
        let first = d.mem_sticks[0];
        let size = |b: u64| trf("{v} ГБ", &[("v", (b >> 30).to_string())]);
        let sticks = if d.mem_sticks.len() > 1 && d.mem_sticks.iter().all(|s| *s == first) {
            format!("{} × {}", d.mem_sticks.len(), size(first))
        } else {
            d.mem_sticks.iter().map(|s| size(*s)).collect::<Vec<_>>().join(" + ")
        };
        sub = if sub.is_empty() { sticks } else { format!("{sub} · {sticks}") };
    }
    head(p, r, icon::RAM, &tr("Память"), &sub);
    let col = rgb(sc.at(d.ram_pct / 100.0));
    let c = pos2(r.left() + 18.0 + 52.0, r.top() + 72.0 + 52.0);
    ring(p, c, 46.0, Some(d.ram_pct / 100.0), col, &format!("{:.0}", d.ram_pct), "%");
    // beside the ring; not across a wide card
    let (x0, x1) = (r.left() + 150.0, (r.right() - 18.0).min(r.left() + 470.0));
    let mut y = r.top() + 80.0;
    kv(p, x0, x1, y, &tr("Занято"), &trf("{v} ГБ", &[("v", gb(d.ram_used))]), pal().text);
    y += 26.0;
    kv(
        p,
        x0,
        x1,
        y,
        &tr("Свободно"),
        &trf("{v} ГБ", &[("v", gb(d.ram_total.saturating_sub(d.ram_used)))]),
        pal().text,
    );
    y += 26.0;
    kv(p, x0, x1, y, &tr("Всего"), &trf("{v} ГБ", &[("v", gb(d.ram_total))]), pal().text);
    let spark = Rect::from_min_max(
        pos2(r.left() + 18.0, r.bottom() - 46.0),
        pos2(r.right() - 18.0, r.bottom() - 18.0),
    );
    sparkline(p, spark, &d.ram_hist, col);
}

fn drives(p: &Painter, r: Rect, d: &Data, sc: &Scale) {
    let sub =
        format!("{} {} · {} {}", tr("чтение"), fmt_speed(d.io_read), tr("запись"), fmt_speed(d.io_write));
    head(p, r, icon::DISK, &tr("Диски"), &sub);
    let (x0, x1) = (r.left() + 18.0, r.right() - 18.0);
    let mut y = r.top() + 70.0;
    for (letter, used, total, pct) in &d.disks {
        let col = rgb(sc.at(pct / 100.0));
        p.text(pos2(x0, y), Align2::LEFT_TOP, letter, bold(13.0), pal().text);
        p.text(
            pos2(x1, y),
            Align2::RIGHT_TOP,
            format!("{} · {pct:.0}%", fmt_disk(*used, *total)),
            text_font(12.5),
            pal().dim,
        );
        bar(p, Rect::from_min_size(pos2(x0, y + 22.0), vec2(x1 - x0, 6.0)), pct / 100.0, col);
        y += 46.0;
    }
    for x in &d.drives {
        y += 4.0;
        p.hline(x0..=x1, y - 4.0, Stroke::new(1.0, pal().grid));
        let name = if x.model.is_empty() {
            x.letters.join(" ")
        } else {
            format!("{} ({})", x.model, x.letters.join(" "))
        };
        p.text(
            pos2(x0, y + 4.0),
            Align2::LEFT_TOP,
            fit(p, &name, &bold(12.5), x1 - x0),
            bold(12.5),
            pal().text,
        );
        let health = 100u8.saturating_sub(x.wear);
        let mut parts = vec![trf("здоровье {v}%", &[("v", health.to_string())])];
        if let Some(t) = x.temp {
            parts.push(format!("{t:.0}°C"));
        }
        if let Some(w) = x.written {
            parts.push(trf("записано {v}", &[("v", fmt_tb(w))]));
        }
        if let Some(l) = crate::dash_health::ssd_life(x) {
            parts.push(crate::dash_health::ssd_text(&l));
        }
        if x.critical > 0 {
            parts.push(tr("есть предупреждения"));
        }
        let col = if x.critical > 0 || health < 50 { pal().hot } else { pal().good };
        p.text(pos2(x0, y + 23.0), Align2::LEFT_TOP, parts.join(" · "), text_font(12.0), col);
        y += 44.0;
    }
}

fn fmt_tb(bytes: u64) -> String {
    let tb = bytes as f64 / 1e12;
    if tb >= 1.0 {
        trf("{v} ТБ", &[("v", dec(format!("{tb:.1}")))])
    } else {
        trf("{v} ГБ", &[("v", format!("{:.0}", bytes as f64 / 1e9))])
    }
}

/// The way to the router, a row a reading; the last one says whose fault a
/// slow ping is. `good`: the colour of a good signal.
fn link_rows(d: &Data, good: Color32) -> Vec<(String, String, Color32)> {
    let Some(l) = &d.link else { return Vec::new() };
    let mut rows = Vec::new();
    if let Some(pct) = l.percent() {
        let col = match signal(pct) {
            Signal::Good => good,
            Signal::Fair => pal().warn,
            Signal::Weak => pal().hot,
        };
        let v = match l.dbm {
            Some(v) => {
                let v = v.to_string().replace('-', "−");
                trf("{p}% ({v} дБм)", &[("p", pct.to_string()), ("v", v)])
            }
            None => format!("{pct}%"),
        };
        rows.push((tr("Сигнал Wi-Fi"), v, col));
    }
    if let Some(c) = l.channel {
        let v = match band(c, l.mbps) {
            Some(b) => format!("{c} · {}", trf("{v} ГГц", &[("v", dec(b.to_string()))])),
            None => c.to_string(),
        };
        rows.push((tr("Канал"), v, pal().text));
    }
    if let Some(m) = l.mbps {
        rows.push((tr("Скорость связи с роутером"), format!("{m} {}", tr("Мбит/с")), pal().text));
    }
    if let Some(ms) = l.router_ms {
        rows.push((tr("Пинг до роутера"), trf("{v} мс", &[("v", ms.to_string())]), pal().text));
    }
    if blame(l).is_some()
        && let Some((t, col)) = crate::dash_kit::link_line(l, &d.ping_host)
    {
        rows.push((String::new(), t, col));
    }
    rows
}

fn network(p: &Painter, r: Rect, d: &Data, sc: &Scale) {
    let sub = d.net_ip.clone().unwrap_or_default();
    head(p, r, icon::NET, &tr("Сеть"), &sub);
    let (x0, x1) = (r.left() + 18.0, r.right() - 18.0);
    let cw = (x1 - x0) / 3.0;
    let ping = match (d.ping_ready, d.ping) {
        (false, _) => ("…".to_string(), pal().dim),
        (true, Some(ms)) => (trf("{v} мс", &[("v", ms.to_string())]), rgb(sc.ping(Some(ms)))),
        (true, None) => ("—".to_string(), pal().hot),
    };
    for (i, (label, value, col)) in [
        (tr("Загрузка ↓"), fmt_speed(d.net_down), pal().text),
        (tr("Отдача ↑"), fmt_speed(d.net_up), pal().text),
        (trf("Пинг {host}", &[("host", d.ping_host.clone())]), ping.0, ping.1),
    ]
    .into_iter()
    .enumerate()
    {
        let x = x0 + i as f32 * cw;
        p.text(
            pos2(x, r.top() + 70.0),
            Align2::LEFT_TOP,
            fit(p, &label, &text_font(12.0), cw - 6.0),
            text_font(12.0),
            pal().dim,
        );
        p.text(
            pos2(x, r.top() + 88.0),
            Align2::LEFT_TOP,
            fit(p, &value, &bold(18.0), cw - 6.0),
            bold(18.0),
            col,
        );
    }
    let rows = link_rows(d, pal().good);
    let mut y = r.top() + 126.0;
    for (label, value, col) in &rows {
        kv(p, x0, x1, y, label, value, *col);
        y += 24.0;
    }
    let top = if rows.is_empty() { r.top() + 150.0 } else { y + 36.0 };
    let g = Rect::from_min_max(pos2(x0, top), pos2(x1, r.bottom() - 18.0));
    let down: Vec<f32> = d.net_hist.iter().map(|v| v.0 as f32).collect();
    let up: Vec<f32> = d.net_hist.iter().map(|v| v.1 as f32).collect();
    p.text(
        pos2(g.left(), g.top() - 4.0),
        Align2::LEFT_BOTTOM,
        tr("Последняя минута"),
        text_font(12.0),
        pal().dim,
    );
    sparkline(p, g, &down, pal().cpu_line);
    sparkline(p, g, &up, pal().good);
}

fn power(p: &Painter, r: Rect, d: &Data, sc: &Scale) {
    let Some((pct, plugged)) = d.battery else {
        head(p, r, icon::POWER, &tr("Питание"), &tr("От сети"));
        let (x0, x1) = (r.left() + 18.0, r.right() - 18.0);
        let h = note(
            p,
            x0,
            r.top() + 72.0,
            x1 - x0,
            &tr("Батареи нет: это настольный компьютер или батарея не видна Windows."),
        );
        kv(p, x0, x1, r.top() + 84.0 + h, &tr("Без перезагрузки"), &fmt_uptime(d.uptime_s), pal().text);
        return;
    };
    let sub = if plugged { tr("Заряжается от сети") } else { tr("От батареи") };
    head(p, r, icon::POWER, &tr("Батарея"), &sub);
    let col = rgb(sc.at(1.0 - pct / 100.0));
    let c = pos2(r.left() + 18.0 + 52.0, r.top() + 72.0 + 52.0);
    ring(p, c, 46.0, Some(pct / 100.0), col, &format!("{pct:.0}"), "%");
    // beside the ring; not across a wide card
    let (x0, x1) = (r.left() + 150.0, (r.right() - 18.0).min(r.left() + 470.0));
    let mut y = r.top() + 80.0;
    if let Some(left) = d.battery_left {
        kv(p, x0, x1, y, &tr("Осталось"), &fmt_left(left), pal().text);
        y += 26.0;
    }
    if let Some(w) = d.battery_wear {
        kv(p, x0, x1, y, &tr("Износ"), &format!("{w:.0}%"), rgb(sc.at(w / 100.0)));
        y += 26.0;
    }
    if let (Some(full), Some(design)) = (d.battery_full, d.battery_design) {
        kv(
            p,
            x0,
            x1,
            y,
            &tr("Ёмкость"),
            &trf("{a} из {b} Вт·ч", &[("a", dec(format!("{full:.1}"))), ("b", dec(format!("{design:.1}")))]),
            pal().text,
        );
        y += 26.0;
    }
    if let Some(rate) = d.battery_rate.filter(|r| r.abs() > 0.05) {
        kv(
            p,
            x0,
            x1,
            y,
            &tr("Мощность"),
            &trf("{v} Вт", &[("v", dec(format!("{:.1}", rate.abs())))]),
            pal().text,
        );
    }
}

fn system(p: &Painter, r: Rect, d: &Data, sc: &Scale) {
    head(p, r, icon::DEVICES, &tr("Система"), &d.windows);
    let (x0, x1) = (r.left() + 18.0, r.right() - 18.0);
    let mut y = r.top() + 72.0;
    kv(p, x0, x1, y, &tr("Без перезагрузки"), &fmt_uptime(d.uptime_s), pal().text);
    y += 26.0;
    let (s, sc_col) = if d.sensors_online {
        (tr("отвечают"), pal().good)
    } else {
        (tr("не отвечают"), pal().warn)
    };
    kv(p, x0, x1, y, &tr("Датчики"), &s, sc_col);
    y += 26.0;
    let (pw, pc) = if d.pawnio {
        (tr("установлен"), pal().good)
    } else {
        (tr("не установлен"), pal().dim)
    };
    kv(p, x0, x1, y, "PawnIO", &pw, pc);
    y += 26.0;
    let (t, tc) = temp(d.temp_ssd, false, sc);
    kv(p, x0, x1, y, "SSD", &t, tc);
    y += 26.0;
    if let Some(h) = d.sensor_hint.as_ref().filter(|_| !d.sensors_online) {
        y += 4.0;
        y += note(p, x0, y, x1 - x0, h) + 6.0;
    }
    for (i, rpm) in d.fans.iter().take(4).enumerate() {
        let name = d
            .fan_names
            .get(i)
            .cloned()
            .unwrap_or_else(|| trf("Вентилятор {n}", &[("n", (i + 1).to_string())]));
        kv(p, x0, x1, y, &name, &trf("{v} об/мин", &[("v", format!("{rpm:.0}"))]), pal().text);
        y += 24.0;
    }
}
