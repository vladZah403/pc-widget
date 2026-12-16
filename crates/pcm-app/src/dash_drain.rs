//! "Что сажает батарею" on the Hardware page: the last week on the battery,
//! and each program's share of the work in that time. The widget's process
//! records it (collect.rs), this card reads the file.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use eframe::egui;
use egui::{Align2, Rect, Sense, Ui, pos2, vec2};
use pcm_core::drain::{Drain, ENOUGH_S, Summary, WINDOWS};
use pcm_render::format::{dec, fmt_left, tr, trf};

use crate::dash_devices::head;
use crate::dash_home::{bold, fit, icon, pal, text_font};
use crate::dash_kit::bar;

const AGAIN: Duration = Duration::from_secs(60);
const SHOWN: usize = 6;
const ROW_H: f32 = 30.0;

static READ: Mutex<Option<(Summary, Instant)>> = Mutex::new(None);

pub fn file() -> PathBuf {
    crate::widget_win::data_dir().join("battery-use.json")
}

/// The day's number since 1970, by this PC's clock.
pub fn today() -> Option<i64> {
    pcm_core::driver::age_days((1970, 1, 1), &pcm_win::system::local_time())
}

/// The records; a missing or broken file is an empty one.
pub fn load() -> Drain {
    std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Written beside and renamed: a crash in between leaves the old one.
pub fn save(d: &Drain) {
    let path = file();
    let new = path.with_extension("json.tmp");
    if let Ok(json) = serde_json::to_vec(d)
        && std::fs::write(&new, json).is_ok()
    {
        let _ = std::fs::rename(&new, &path);
    }
}

fn summary() -> Summary {
    let Ok(mut r) = READ.lock() else { return Summary::default() };
    if let Some((s, at)) = &*r
        && at.elapsed() < AGAIN
    {
        return s.clone();
    }
    let s = today().map(|t| load().summary(t)).unwrap_or_default();
    *r = Some((s.clone(), Instant::now()));
    s
}

pub fn card(ui: &mut Ui, w: f32) {
    let s = summary();
    let known = s.seconds >= ENOUGH_S && !s.programs.is_empty();
    let n = if known { s.programs.len().min(SHOWN) } else { 0 };
    let h = if known { 74.0 + n as f32 * ROW_H + 30.0 } else { 72.0 };
    let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let p = ui.painter().clone();
    let sub = if known {
        let mut v = vec![trf("за 7 дней без зарядки: {t}", &[("t", fmt_left(s.seconds as u32))])];
        if let Some(watts) = s.watts {
            v.push(trf("ушло {v} Вт·ч", &[("v", dec(format!("{:.1}", s.wh)))]));
            v.push(trf("в среднем {v} Вт", &[("v", dec(format!("{watts:.1}")))]));
        }
        v.join(" · ")
    } else {
        tr("Пока мало данных: поработай без зарядки хотя бы 5 минут")
    };
    head(&p, r, icon::POWER, &tr("Что сажает батарею"), &sub);
    if !known {
        return;
    }
    let (x0, x1) = (r.left() + 18.0, r.right() - 18.0);
    let name_w = (w * 0.3).clamp(130.0, 260.0);
    for (i, (name, share)) in s.programs.iter().take(n).enumerate() {
        let cy = r.top() + 74.0 + i as f32 * ROW_H + ROW_H / 2.0 - 4.0;
        let shown = if name == WINDOWS { tr("Сама Windows") } else { name.clone() };
        let f = bold(13.0);
        p.text(pos2(x0, cy), Align2::LEFT_CENTER, fit(&p, &shown, &f, name_w - 12.0), f, pal().text);
        let col = if i == 0 && *share >= 30.0 { pal().warn } else { pal().accent };
        let track = Rect::from_min_max(pos2(x0 + name_w, cy - 3.0), pos2(x1 - 64.0, cy + 3.0));
        bar(&p, track, share / 100.0, col);
        let pct = if *share < 10.0 { dec(format!("{share:.1}")) } else { format!("{share:.0}") };
        p.text(pos2(x1, cy), Align2::RIGHT_CENTER, format!("{pct}%"), bold(13.0), pal().text);
    }
    let hint =
        tr("Доля каждой программы в работе процессора и видеокарты. Экран и сам ноутбук сюда не входят");
    let f = text_font(12.0);
    p.text(
        pos2(x0, r.top() + 74.0 + n as f32 * ROW_H + 2.0),
        Align2::LEFT_TOP,
        fit(&p, &hint, &f, x1 - x0),
        f,
        pal().faint,
    );
}
