//! "Скорость интернета" on the Hardware page: a speed test on a click
//! (pcm_win::speedtest, against speed.cloudflare.com), the result with a
//! word on what it is enough for, and the last few tests (speedtest.tsv in
//! the data folder, newest last).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use eframe::egui;
use egui::{Align2, Color32, Rect, Sense, Ui, pos2, vec2};
use pcm_render::format::{dec, tr, trf};
use pcm_win::speedtest::{Phase, Speed};

use crate::dash_home::{bold, icon, icon_font, pal, panel, text_font};
use crate::dash_kit::button_at;

/// The tests kept in the file.
const KEEP: usize = 20;
const FILE: &str = "speedtest.tsv";

struct State {
    running: bool,
    phase: Option<Phase>,
    error: Option<String>,
    /// (local time "2026-12-03 20:30", the result), oldest first.
    history: Option<Vec<(String, Speed)>>,
}

static STATE: Mutex<State> = Mutex::new(State { running: false, phase: None, error: None, history: None });
static STOP: AtomicBool = AtomicBool::new(false);

fn file() -> std::path::PathBuf {
    crate::widget_win::data_dir().join(FILE)
}

/// "2026-12-03 20:30\t30.0\t17.8\t58\t14" per line.
fn parse(text: &str) -> Vec<(String, Speed)> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            let when = f.next()?.to_string();
            let mut n = || f.next()?.trim().parse::<f32>().ok();
            let (down_mbps, up_mbps, ping_ms, jitter_ms) = (n()?, n()?, n()?, n()?);
            Some((when, Speed { ping_ms, jitter_ms, down_mbps, up_mbps }))
        })
        .collect()
}

fn save(history: &[(String, Speed)]) {
    let text: String = history
        .iter()
        .map(|(w, s)| {
            format!("{w}\t{:.1}\t{:.1}\t{:.0}\t{:.0}\n", s.down_mbps, s.up_mbps, s.ping_ms, s.jitter_ms)
        })
        .collect();
    let _ = std::fs::write(file(), text);
}

fn start() {
    {
        let Ok(mut s) = STATE.lock() else { return };
        if s.running {
            return;
        }
        s.running = true;
        s.phase = Some(Phase::Ping);
        s.error = None;
    }
    STOP.store(false, Ordering::Relaxed);
    let _ = std::thread::Builder::new().name("speed test".into()).spawn(|| {
        let agent = format!("PC-Monitor/{}", crate::APP_VERSION);
        let result = pcm_win::speedtest::run(&agent, &STOP, &mut |p| {
            if let Ok(mut s) = STATE.lock() {
                s.phase = Some(p);
            }
        });
        let Ok(mut s) = STATE.lock() else { return };
        s.running = false;
        s.phase = None;
        match result {
            Ok(speed) => {
                let when = pcm_win::system::local_time().get(..16).unwrap_or("").to_string();
                let h = s.history.get_or_insert_with(Vec::new);
                h.push((when, speed));
                let excess = h.len().saturating_sub(KEEP);
                h.drain(..excess);
                save(h);
            }
            Err(e) if STOP.load(Ordering::Relaxed) => {
                let _ = e;
            }
            Err(e) => s.error = Some(e),
        }
    });
}

/// "30" / "8,4" Mbit/s.
fn mbit(v: f32) -> String {
    if v >= 10.0 { format!("{v:.0}") } else { dec(format!("{v:.1}")) }
}

/// What the speed is enough for.
fn verdict(s: &Speed) -> (String, Color32) {
    let (text, col) = if s.down_mbps >= 50.0 {
        (tr("Хватит на всё: игры, 4K-видео и быстрые загрузки"), pal().good)
    } else if s.down_mbps >= 15.0 {
        (tr("Хватит для игр и видео в Full HD; большие игры качаются не быстро"), pal().good)
    } else if s.down_mbps >= 5.0 {
        (tr("Для игр хватит, видео в высоком качестве может подтормаживать"), pal().warn)
    } else {
        (tr("Медленно: видео и загрузки будут тормозить"), pal().hot)
    };
    if s.ping_ms >= 100.0 {
        (format!("{text}. {}", tr("Пинг высокий для онлайн-игр")), pal().warn)
    } else {
        (text, col)
    }
}

pub fn card(ui: &mut Ui, w: f32) {
    let (running, phase, error, history) = {
        let Ok(mut s) = STATE.lock() else { return };
        if s.history.is_none() {
            s.history = Some(std::fs::read_to_string(file()).map(|t| parse(&t)).unwrap_or_default());
        }
        (s.running, s.phase, s.error.clone(), s.history.clone().unwrap_or_default())
    };
    let last = history.last().cloned();
    let earlier: Vec<_> = history.iter().rev().skip(1).take(4).cloned().collect();
    let h = 76.0
        + if last.is_some() { 110.0 } else { 0.0 }
        + earlier.len() as f32 * 22.0
        + if error.is_some() { 24.0 } else { 0.0 };
    let (r, _) = ui.allocate_exact_size(vec2(w, h.max(100.0)), Sense::hover());
    // test runs: show the card (PCM_SPEED_CARD=1)
    if std::env::var_os("PCM_SPEED_CARD").is_some() {
        ui.scroll_to_rect(r, Some(egui::Align::BOTTOM));
    }
    let p = ui.painter().clone();
    panel(&p, r);
    let ib = Rect::from_min_size(pos2(r.left() + 18.0, r.top() + 16.0), vec2(34.0, 34.0));
    p.rect_filled(ib, 9.0, pal().card_hi);
    p.text(ib.center(), Align2::CENTER_CENTER, icon::NET, icon_font(16.0), pal().dim);
    p.text(
        pos2(ib.right() + 12.0, r.top() + 16.0),
        Align2::LEFT_TOP,
        tr("Скорость интернета"),
        bold(14.5),
        pal().text,
    );
    let sub = match phase {
        Some(Phase::Ping) => tr("Меряю пинг…"),
        Some(Phase::Down(v)) => trf("Загрузка: {v} Мбит/с…", &[("v", mbit(v))]),
        Some(Phase::Up(v)) => trf("Отдача: {v} Мбит/с…", &[("v", mbit(v))]),
        None => tr("Через speed.cloudflare.com, около 15 секунд и до 100 МБ трафика"),
    };
    p.text(pos2(ib.right() + 12.0, r.top() + 36.0), Align2::LEFT_TOP, sub, text_font(12.0), pal().dim);
    let label = if running { tr("Стоп") } else { tr("Проверить скорость") };
    let bw = p.layout_no_wrap(label.clone(), bold(13.0), pal().text).size().x + 32.0;
    let b = Rect::from_min_size(pos2(r.right() - 18.0 - bw, r.top() + 18.0), vec2(bw, 34.0));
    if button_at(ui, b, &label, !running, running, "speed-test") {
        if running {
            STOP.store(true, Ordering::Relaxed);
        } else {
            start();
        }
    }
    if running {
        ui.ctx().request_repaint_after(Duration::from_millis(300));
    }
    let (x0, x1) = (r.left() + 18.0, r.right() - 18.0);
    let mut y = r.top() + 72.0;
    if let Some(e) = &error {
        p.text(
            pos2(x0, y),
            Align2::LEFT_TOP,
            trf("Не получилось: {e}", &[("e", e.clone())]),
            text_font(12.5),
            pal().warn,
        );
        y += 24.0;
    }
    if let Some((when, s)) = &last {
        // four numbers in a row
        let cells = [
            (tr("Загрузка"), mbit(s.down_mbps), tr("Мбит/с")),
            (tr("Отдача"), mbit(s.up_mbps), tr("Мбит/с")),
            (tr("Пинг"), format!("{:.0}", s.ping_ms), tr("мс")),
            (tr("Джиттер"), format!("{:.0}", s.jitter_ms), tr("мс")),
        ];
        let cw = (x1 - x0) / 4.0;
        for (i, (name, value, unit)) in cells.iter().enumerate() {
            let x = x0 + i as f32 * cw;
            p.text(pos2(x, y), Align2::LEFT_TOP, name, text_font(12.0), pal().dim);
            let g = p.layout_no_wrap(value.clone(), crate::dash_home::num_font(30.0), pal().text);
            let vw = g.size().x;
            p.galley(pos2(x, y + 16.0), g, pal().text);
            p.text(pos2(x + vw + 6.0, y + 44.0), Align2::LEFT_BOTTOM, unit, text_font(12.0), pal().dim);
        }
        let (text, col) = verdict(s);
        p.text(pos2(x0, y + 60.0), Align2::LEFT_TOP, text, bold(12.5), col);
        p.text(pos2(x1, y), Align2::RIGHT_TOP, when, text_font(11.5), pal().faint);
        y += 92.0;
        for (when, s) in &earlier {
            let line = trf(
                "{when} — {down} / {up} Мбит/с, пинг {ping} мс",
                &[
                    ("when", when.clone()),
                    ("down", mbit(s.down_mbps)),
                    ("up", mbit(s.up_mbps)),
                    ("ping", format!("{:.0}", s.ping_ms)),
                ],
            );
            p.text(pos2(x0, y), Align2::LEFT_TOP, line, text_font(12.0), pal().faint);
            y += 22.0;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn history_file() {
        let h = super::parse(
            "2026-12-03 20:30\t30.0\t17.8\t58\t14\nbroken line\n2026-12-04 09:00\t8.4\t2.1\t120\t30\n",
        );
        assert_eq!(h.len(), 2);
        assert_eq!((h[1].0.as_str(), h[1].1.down_mbps, h[1].1.ping_ms), ("2026-12-04 09:00", 8.4, 120.0));
    }
}
