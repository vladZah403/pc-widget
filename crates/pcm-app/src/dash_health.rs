//! "Здоровье ПК", the first card of the Hardware page: one score for the
//! whole PC and a row per part (cooling, battery, drives, space on the
//! system drive, Windows' crashes, memory, the last restart), each good /
//! worth a look / bad (pcm_core::health) with a tip when it isn't good.
//! "Поделиться" puts the card as a picture on the clipboard and in
//! Pictures\PC Monitor.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use eframe::egui;
use egui::{Align2, Color32, Rect, Sense, Shape, Stroke, Ui, pos2, vec2};
use pcm_core::health::{self, Level, Trouble};
use pcm_render::format::{dec, fmt_disk, tr, trf};
use pcm_render::widget::Data;

use crate::dash_home::{bold, fit, link, pal, panel, text_font};
use crate::dash_kit::button_at;

/// Windows' events of 30 days, read on a thread once per hour.
struct Events {
    running: bool,
    done: Option<(Trouble, Instant)>,
}

static EVENTS: Mutex<Events> = Mutex::new(Events { running: false, done: None });
const EVENTS_AGAIN: Duration = Duration::from_secs(3600);
/// What "Поделиться" did, and when.
static SHARED: Mutex<Option<(String, bool, Instant)>> = Mutex::new(None);

fn read_events() -> Option<Trouble> {
    let mut s = EVENTS.lock().ok()?;
    let fresh = s.done.as_ref().is_some_and(|(_, at)| at.elapsed() < EVENTS_AGAIN);
    if !s.running && !fresh {
        s.running = true;
        let spawned = std::thread::Builder::new().name("health events".into()).spawn(|| {
            use pcm_win::eventlog::Kind;
            let mut t = Trouble::default();
            for e in pcm_win::eventlog::recent(30, 1000) {
                match e.kind {
                    Kind::BlueScreen => t.blue_screens += 1,
                    Kind::Hardware => t.hardware += 1,
                    Kind::PowerLoss => t.power_losses += 1,
                    Kind::DriverReset => t.driver_resets += 1,
                    Kind::Crash | Kind::Hang => t.crashes += 1,
                    Kind::Firmware => {}
                }
            }
            if let Ok(mut s) = EVENTS.lock() {
                s.done = Some((t, Instant::now()));
                s.running = false;
            }
        });
        if spawned.is_err() {
            s.running = false;
        }
    }
    s.done.as_ref().map(|(t, _)| *t)
}

/// A part's row.
struct Row {
    name: String,
    level: Level,
    detail: String,
    tip: Option<String>,
    /// A link on the tip's line: its text and the page.
    link: Option<(String, &'static str)>,
}

/// ssd.tsv: each drive's first reading PC Monitor saw (pcm_core::ssd).
static SSD_RECORDS: Mutex<Option<String>> = Mutex::new(None);

/// How fast `x` is written and how long it lasts at that pace; its first
/// reading is noted the first time it is seen.
pub fn ssd_life(x: &pcm_render::widget::Drive) -> Option<pcm_core::ssd::Life> {
    use pcm_core::ssd;
    let written = x.written?;
    let today = pcm_core::driver::age_days((1970, 1, 1), &pcm_win::system::local_time())?;
    let key = if x.model.is_empty() { x.letters.join(" ") } else { x.model.clone() };
    let file = crate::widget_win::data_dir().join("ssd.tsv");
    let mut records = SSD_RECORDS.lock().ok()?;
    let text = records.get_or_insert_with(|| std::fs::read_to_string(&file).unwrap_or_default());
    if let Some(new) = ssd::remember(text, &key, today, written) {
        let _ = std::fs::write(&file, &new);
        *text = new;
    }
    ssd::life(written, x.wear, x.hours, ssd::first_reading(text, &key), today)
}

/// "25 ГБ" / "1,2 ТБ" (decimal, as drives count).
fn per_day_text(bytes: f64) -> String {
    if bytes >= 1e12 {
        trf("{v} ТБ", &[("v", dec(format!("{:.1}", bytes / 1e12)))])
    } else if bytes >= 1e9 {
        trf("{v} ГБ", &[("v", format!("{:.0}", bytes / 1e9))])
    } else {
        trf("{v} МБ", &[("v", format!("{:.0}", bytes / 1e6))])
    }
}

/// "≈ 25 ГБ в день · хватит ≈ на 30 лет"
pub fn ssd_text(l: &pcm_core::ssd::Life) -> String {
    let pace = trf("{v} в день", &[("v", per_day_text(l.per_day))]);
    let pace = if l.measured { pace } else { format!("≈ {pace}") };
    match l.years_left {
        Some(y) if y >= pcm_core::ssd::YEARS_MAX => format!("{pace} · {}", tr("хватит на десятки лет")),
        Some(y) => format!("{pace} · {}", trf("хватит ≈ на {v} лет", &[("v", format!("{y:.0}"))])),
        None if l.per_day < 1e8 => tr("почти не пишется"),
        None => format!("{pace} · {}", tr("износ меньше 1%")),
    }
}

/// The graphics drivers, read once (the registry; they change with a
/// driver install, which a restart of the window picks up).
fn drivers() -> &'static [pcm_win::gpu_driver::Driver] {
    static LIST: std::sync::OnceLock<Vec<pcm_win::gpu_driver::Driver>> = std::sync::OnceLock::new();
    LIST.get_or_init(pcm_win::gpu_driver::installed)
}

/// The driver of the card the widget shows (by name), else the first
/// maker's one.
pub fn gpu_driver(d: &Data) -> Option<&'static pcm_win::gpu_driver::Driver> {
    let list = drivers();
    let shown = d.gpu_name.as_deref().unwrap_or("").to_lowercase();
    list.iter()
        .find(|dr| !shown.is_empty() && dr.name.to_lowercase() == shown)
        .or_else(|| list.iter().find(|dr| !pcm_core::driver::is_basic(&dr.name)))
        .or_else(|| list.first())
}

/// "AMD 31.0.21924.61 · 11.12.2025" (NVIDIA's own number for NVIDIA).
pub fn driver_text(dr: &pcm_win::gpu_driver::Driver) -> String {
    use pcm_core::driver;
    let maker = driver::vendor(&dr.provider, &dr.name).map(|v| v.0);
    let version = match maker {
        Some("NVIDIA") => driver::nvidia_version(&dr.version).unwrap_or_else(|| dr.version.clone()),
        _ => dr.version.clone(),
    };
    let date = driver::parse_date(&dr.date).map(|(y, m, d)| format!("{d:02}.{m:02}.{y}"));
    match date {
        Some(date) => format!("{version} · {date}"),
        None => version,
    }
}

/// One of the makers' driver pages in the browser (never another address).
fn open_site(url: &'static str) {
    if pcm_win::system::is_admin() {
        // not as admin: Explorer opens it as the user
        let windir =
            pcm_win::autostart::system32().parent().map(std::path::Path::to_path_buf).unwrap_or_default();
        let _ = std::process::Command::new(windir.join("explorer.exe")).arg(url).spawn();
    } else {
        pcm_win::autostart::open(url);
    }
}

fn level_color(l: Level) -> Color32 {
    match l {
        Level::Good => pal().good,
        Level::Look => pal().warn,
        Level::Bad => pal().hot,
    }
}

/// The parts PC Monitor can judge on this PC.
fn rows(d: &Data) -> Vec<Row> {
    let mut out = Vec::new();
    // cooling: the hottest since PC Monitor started, and the last cooling check
    let max_of = |key: &str| d.temp_stats.iter().find(|(k, _)| k == key).map(|(_, s)| s[2]);
    let test = crate::stress::report().filter(|r| r.end.is_some());
    let hottest = [
        max_of("cpu"),
        max_of("gpu"),
        test.as_ref().and_then(|r| r.cpu_max()),
        test.as_ref().and_then(|r| r.gpu_max()),
    ]
    .into_iter()
    .flatten()
    .reduce(f32::max);
    if let Some(t) = hottest {
        let level = health::cooling(t);
        out.push(Row {
            name: tr("Охлаждение"),
            level,
            detail: trf("до {t}°C", &[("t", format!("{t:.0}"))]),
            tip: (level != Level::Good)
                .then(|| tr("Почисти систему охлаждения от пыли; ноутбук ставь на твёрдую поверхность")),
            link: None,
        });
    }
    // the graphics driver: installed, and not too old
    if let Some(dr) = gpu_driver(d) {
        use pcm_core::driver;
        let site = driver::vendor(&dr.provider, &dr.name);
        let today = pcm_win::system::local_time();
        let age = driver::parse_date(&dr.date).and_then(|date| driver::age_days(date, &today));
        let (level, tip) = if driver::is_basic(&dr.name) {
            (
                Level::Bad,
                Some(tr("Нет драйвера видеокарты: игры будут тормозить. Поставь его с сайта производителя")),
            )
        } else if age.is_some_and(|a| a > driver::OLD_DAYS) {
            (Level::Look, Some(tr("Драйвер старше года: в новых версиях исправления и прирост в играх")))
        } else {
            (Level::Good, None)
        };
        let link =
            site.map(|(maker, url)| (trf("Свежий драйвер {maker}", &[("maker", maker.to_string())]), url));
        out.push(Row {
            name: tr("Драйвер видеокарты"), level, detail: driver_text(dr), tip, link
        });
    }
    if let Some(w) = d.battery_wear {
        let level = health::battery(w);
        out.push(Row {
            name: tr("Батарея"),
            level,
            detail: trf("износ {v}%", &[("v", format!("{w:.0}"))]),
            tip: match level {
                Level::Good => None,
                Level::Look => Some(tr("Батарея стареет: не держи её всё время на 100% и в жаре")),
                Level::Bad => Some(tr("Пора подумать о замене батареи")),
            },
            link: None,
        });
    }
    // drives: the worst SSD
    if let Some((level, dr)) = d
        .drives
        .iter()
        .map(|dr| (health::drive(dr.wear, dr.critical, Some((dr.spare, dr.spare_min))), dr))
        .max_by_key(|(l, dr)| (*l, dr.wear))
    {
        let name = if dr.letters.is_empty() { dr.model.clone() } else { dr.letters.join(" ") };
        out.push(Row {
            name: tr("Диски"),
            level,
            detail: trf("{drive} · износ {v}%", &[("drive", name), ("v", dr.wear.to_string())]),
            tip: match level {
                Level::Good => None,
                Level::Look => Some(tr("Сделай копию важных файлов")),
                Level::Bad => Some(tr("Скопируй важное и замени диск")),
            },
            link: None,
        });
    }
    // the SSD's pace: the most written drive with a count
    if let Some((x, l)) = d
        .drives
        .iter()
        .filter_map(|x| Some((x, ssd_life(x)?)))
        .max_by(|a, b| a.1.per_day.total_cmp(&b.1.per_day))
    {
        let level = match l.years_left {
            Some(y) if y < 1.0 => Level::Bad,
            Some(y) if y < 3.0 => Level::Look,
            _ => Level::Good,
        };
        let name = if x.letters.is_empty() {
            tr("Ресурс SSD")
        } else {
            trf("Ресурс SSD {d}", &[("d", x.letters.join(" "))])
        };
        out.push(Row {
            name,
            level,
            detail: ssd_text(&l),
            tip: (level != Level::Good)
                .then(|| tr("Сделай копию важных файлов: при таком темпе диск скоро выработает ресурс")),
            link: None,
        });
    }
    let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    if let Some((name, used, total, _)) = d.disks.iter().find(|(n, ..)| n.eq_ignore_ascii_case(&system)) {
        let free = total.saturating_sub(*used);
        let pct = if *total > 0 { free as f32 / *total as f32 * 100.0 } else { 100.0 };
        let level = health::space(pct);
        out.push(Row {
            name: trf("Место на {d}", &[("d", name.clone())]),
            level,
            detail: trf("свободно {v} ({p}%)", &[("v", fmt_disk(free, *total)), ("p", format!("{pct:.0}"))]),
            tip: (level != Level::Good).then(|| tr("Освободи место: ниже есть «Что занимает диск»")),
            link: None,
        });
    }
    match read_events() {
        Some(t) => {
            let level = health::crashes(&t);
            let mut parts = Vec::new();
            for (n, what) in [
                (t.blue_screens, "синих экранов: {n}"),
                (t.hardware, "аппаратных ошибок: {n}"),
                (t.power_losses, "внезапных выключений: {n}"),
                (t.driver_resets, "сбоев видеодрайвера: {n}"),
                (t.crashes, "вылетов программ: {n}"),
            ] {
                if n > 0 {
                    parts.push(trf(what, &[("n", n.to_string())]));
                }
            }
            out.push(Row {
                name: tr("Сбои Windows за 30 дней"),
                level,
                detail: if parts.is_empty() { tr("не было") } else { parts.join(", ") },
                tip: (level != Level::Good).then(|| tr("Подробности — в «Истории» → «События Windows»")),
                link: None,
            });
        }
        None => out.push(Row {
            name: tr("Сбои Windows за 30 дней"),
            level: Level::Good,
            detail: tr("смотрю журнал…"),
            tip: None,
            link: None,
        }),
    }
    if d.ram_total > 0 {
        let gb = d.ram_total as f32 / (1u64 << 30) as f32;
        let level = health::memory(gb);
        out.push(Row {
            name: tr("Память"),
            level,
            detail: trf("{v} ГБ", &[("v", dec(format!("{gb:.0}")))]),
            tip: (level != Level::Good).then(|| tr("Для игр мало: комфортно от 16 ГБ")),
            link: None,
        });
    }
    let days = d.uptime_s as f32 / 86400.0;
    let level = health::uptime(days);
    out.push(Row {
        name: tr("Перезагрузка"),
        level,
        detail: if days < 1.0 {
            tr("сегодня")
        } else {
            trf("{n} дн. назад", &[("n", format!("{days:.0}"))])
        },
        tip: (level != Level::Good).then(|| tr("Перезагрузи ПК: обновления и драйверы ждут этого")),
        link: None,
    });
    out
}

/// The score's word.
fn verdict(score: u32) -> (String, Color32) {
    if score >= 85 {
        (tr("Отлично"), pal().good)
    } else if score >= 65 {
        (tr("Нормально"), pal().warn)
    } else {
        (tr("Стоит заняться"), pal().hot)
    }
}

/// The card's pixels from a screenshot of the window: on the clipboard
/// and in Pictures\PC Monitor.
fn share(img: &egui::ColorImage, r: Rect, ppp: f32) {
    let (x0, y0) = ((r.left() * ppp).max(0.0) as usize, (r.top() * ppp).max(0.0) as usize);
    let (w, h) = (
        ((r.width() * ppp) as usize).min(img.size[0].saturating_sub(x0)),
        ((r.height() * ppp) as usize).min(img.size[1].saturating_sub(y0)),
    );
    let note = (|| {
        let mut px = Vec::with_capacity(w * h * 4);
        for y in y0..y0 + h {
            for p in &img.pixels[y * img.size[0] + x0..y * img.size[0] + x0 + w] {
                // the card is opaque: premultiplied = straight
                px.extend_from_slice(&[p.r(), p.g(), p.b(), 255]);
            }
        }
        let size = tiny_skia::IntSize::from_wh(w as u32, h as u32)?;
        let pm = tiny_skia::Pixmap::from_vec(px, size)?;
        let png = pm.encode_png().ok()?;
        let copied = pcm_win::clipboard::set_image(pm.data(), pm.width(), pm.height(), &png);
        let day = pcm_win::system::local_time().get(..10).unwrap_or("").to_string();
        let saved = pcm_win::clipboard::pictures_dir().map(|d| d.join("PC Monitor")).and_then(|dir| {
            std::fs::create_dir_all(&dir).ok()?;
            let file = dir.join(format!("health-{day}.png"));
            std::fs::write(&file, &png).ok().map(|_| file)
        });
        Some(match (copied, saved) {
            (true, Some(_)) => {
                (tr("Картинка скопирована: вставь в чат (Ctrl+V). Файл — в «Изображения\\PC Monitor»."), true)
            }
            (true, None) => (tr("Картинка скопирована: вставь в чат (Ctrl+V)."), true),
            (false, Some(f)) => (
                trf(
                    "Не удалось скопировать; картинка сохранена: {file}",
                    &[("file", f.display().to_string())],
                ),
                false,
            ),
            (false, None) => (tr("Не удалось сделать картинку."), false),
        })
    })()
    .unwrap_or((tr("Не удалось сделать картинку."), false));
    if let Ok(mut s) = SHARED.lock() {
        *s = Some((note.0, note.1, Instant::now()));
    }
}

pub fn card(ui: &mut Ui, w: f32, d: &Data) {
    let rows = rows(d);
    let levels: Vec<Level> =
        rows.iter().filter(|r| r.detail != tr("смотрю журнал…")).map(|r| r.level).collect();
    let score = health::score(&levels);
    let wide = w >= 760.0;
    let left_w = if wide { 220.0 } else { 0.0 };
    let row_h = 46.0;
    let top_h = if wide { 72.0 } else { 222.0 };
    let h = top_h + rows.len() as f32 * row_h + 20.0;
    let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let p = ui.painter().clone();
    panel(&p, r);
    p.text(r.left_top() + vec2(18.0, 16.0), Align2::LEFT_TOP, tr("Здоровье ПК"), bold(15.0), pal().text);
    p.text(
        r.left_top() + vec2(18.0, 38.0),
        Align2::LEFT_TOP,
        tr("Что стоит проверить, по датчикам и журналу Windows"),
        text_font(12.0),
        pal().dim,
    );
    // "Поделиться" and what it did
    let label = tr("Поделиться");
    let bw = p.layout_no_wrap(label.clone(), bold(13.0), pal().text).size().x + 32.0;
    let b = Rect::from_min_size(pos2(r.right() - 18.0 - bw, r.top() + 16.0), vec2(bw, 32.0));
    if button_at(ui, b, &label, false, false, "health-share") {
        let (rect, ppp) = (r, ui.ctx().pixels_per_point());
        ui.ctx().request_screenshot(move |img| share(&img, rect, ppp));
    }
    if let Some((text, good, at)) = SHARED.lock().ok().and_then(|s| s.clone())
        && at.elapsed() < Duration::from_secs(6)
    {
        let col = if good { pal().good } else { pal().warn };
        p.text(
            pos2(b.left() - 12.0, b.center().y),
            Align2::RIGHT_CENTER,
            fit(&p, &text, &text_font(12.0), b.left() - r.left() - 260.0),
            text_font(12.0),
            col,
        );
        ui.ctx().request_repaint_after(Duration::from_millis(500));
    }
    // the score: a ring and its word
    let (word, col) = verdict(score);
    let c = if wide {
        pos2(r.left() + 18.0 + 92.0, r.top() + 72.0 + 92.0)
    } else {
        pos2(r.center().x, r.top() + 72.0 + 58.0)
    };
    let rad = if wide { 64.0 } else { 46.0 };
    p.circle_stroke(c, rad, Stroke::new(10.0, pal().grid));
    let t = score as f32 / 100.0;
    let steps = ((t * 120.0).ceil() as usize).max(2);
    let pts: Vec<_> = (0..=steps)
        .map(|i| {
            let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * t * i as f32 / steps as f32;
            pos2(c.x + rad * a.cos(), c.y + rad * a.sin())
        })
        .collect();
    p.add(Shape::line(pts, Stroke::new(10.0, col)));
    p.text(
        c - vec2(0.0, 6.0),
        Align2::CENTER_CENTER,
        score.to_string(),
        crate::dash_home::num_font(if wide { 40.0 } else { 30.0 }),
        col,
    );
    p.text(
        c + vec2(0.0, if wide { 22.0 } else { 16.0 }),
        Align2::CENTER_CENTER,
        "/ 100",
        text_font(12.0),
        pal().dim,
    );
    p.text(pos2(c.x, c.y + rad + 18.0), Align2::CENTER_CENTER, &word, bold(14.0), col);
    // the parts
    let (x0, x1) = (r.left() + 18.0 + left_w, r.right() - 18.0);
    let mut y = r.top() + top_h;
    for (k, row) in rows.iter().enumerate() {
        if k % 2 == 1 {
            p.rect_filled(
                Rect::from_min_max(pos2(x0 - 8.0, y), pos2(x1 + 8.0, y + row_h)),
                6.0,
                crate::dash_home::alpha(pal().card_hi, 90),
            );
        }
        let lc = level_color(row.level);
        let two = row.tip.is_some() || row.link.is_some();
        let cy = if two { y + 15.0 } else { y + row_h / 2.0 };
        p.circle_filled(pos2(x0 + 4.0, cy), 4.5, lc);
        p.text(pos2(x0 + 16.0, cy), Align2::LEFT_CENTER, &row.name, bold(13.0), pal().text);
        let detail_room = (x1 - x0) * 0.55;
        p.text(
            pos2(x1, cy),
            Align2::RIGHT_CENTER,
            fit(&p, &row.detail, &text_font(12.5), detail_room),
            text_font(12.5),
            if row.level == Level::Good { pal().dim } else { lc },
        );
        let mut link_w = 0.0;
        if let Some((text, url)) = &row.link {
            link_w = p.layout_no_wrap(text.clone(), text_font(12.5), pal().accent).size().x + 16.0;
            if link(ui, pos2(x1, y + 33.0), Align2::RIGHT_CENTER, text, &format!("health-link-{k}")) {
                open_site(url);
            }
        }
        if let Some(tip) = &row.tip {
            p.text(
                pos2(x0 + 16.0, y + 33.0),
                Align2::LEFT_CENTER,
                fit(&p, tip, &text_font(12.0), x1 - x0 - 16.0 - link_w),
                text_font(12.0),
                pal().faint,
            );
        }
        y += row_h;
    }
    if EVENTS.lock().is_ok_and(|s| s.running) {
        ui.ctx().request_repaint_after(Duration::from_millis(400));
    }
}
