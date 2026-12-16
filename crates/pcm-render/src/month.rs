//! "Мой месяц" as one picture to share (History's button): the
//! hours at the PC and in games, each day as a bar, the games played most.
//! 1200 × 630 at scale 2, as a game session's picture (share.rs).

use pcm_core::month::Month;
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

use crate::canvas::{Align, Canvas, part};
use crate::format::{dec, tr, trf};
use crate::overlay::fps_color;
use crate::share::{SHARE_H, SHARE_W};
use crate::text::{Fonts, Style};
use crate::theme::*;

const PAD: f32 = 26.0;
const RIGHT_X: f32 = 238.0;
const GAMES: usize = 4;

/// "2026-12-06" -> "06.12"
fn short(date: &str) -> String {
    format!("{}.{}", date.get(8..10).unwrap_or(""), date.get(5..7).unwrap_or(""))
}

/// "45 мин", "6 ч 10 мин"
fn time(s: f64) -> String {
    let m = (s / 60.0).round() as u64;
    if m < 60 {
        trf("{m} мин", &[("m", m.to_string())])
    } else {
        trf("{h} ч {m} мин", &[("h", (m / 60).to_string()), ("m", format!("{:02}", m % 60))])
    }
}

/// `pc`: the PC in a line; `icon`: a game's icon by its program name.
pub fn month_card(
    fonts: &mut Fonts,
    scale: f32,
    sc: &Scale,
    m: &Month,
    pc: &str,
    icon: impl Fn(&str) -> Option<Pixmap>,
) -> Option<Pixmap> {
    let (w, h) = (SHARE_W, SHARE_H);
    let mut c = Canvas::new((w * scale).round() as u32, (h * scale).round() as u32, scale)?;
    let (accent, bar) = (sc.at(0.05), ink().faint);
    // opaque all over: a chat shows it on any background
    c.rect(0.0, 0.0, w, h, ink().card);
    c.rect(0.0, 0.0, w, 4.0, accent);

    let title = c.ellipsize(fonts, &tr("Мой месяц"), Style::SemiBold, 21.0, RIGHT_X - PAD - 12.0);
    c.text(fonts, PAD, 44.0, &title, Style::SemiBold, 21.0, ink().text);
    if let (Some(a), Some(b)) = (m.days.first(), m.days.last()) {
        let span = format!("{} – {}.{}", short(&a.date), short(&b.date), b.date.get(..4).unwrap_or(""));
        c.text(fonts, PAD, 66.0, &span, Style::Regular, 12.5, ink().dim);
    }

    // the hours, big, and the numbers under them
    let hours = m.total.on_s / 3600.0;
    let big = if hours < 10.0 { dec(format!("{hours:.1}")) } else { format!("{hours:.0}") };
    c.rich(
        fonts,
        PAD,
        142.0,
        &[
            part(big, Style::SemiBoldCondensed, 64.0, accent),
            part(format!("  {}", tr("ч за ПК")), Style::Regular, 12.5, ink().dim),
        ],
        Align::Left,
    );
    let of = [("n", m.used().to_string()), ("all", m.days.len().to_string())];
    let mut rows: Vec<(String, String, Rgb)> = vec![
        (tr("В играх"), time(m.total.play_s), ink().text),
        (tr("Дней с ПК"), trf("{n} из {all}", &of), ink().text),
    ];
    if let Some(d) = m.longest() {
        rows.push((tr("Рекорд за день"), format!("{} · {}", time(d.on_s), short(&d.date)), ink().text));
    }
    if let Some(t) = m.total.cpu_t_max {
        rows.push((tr("Пик температуры"), format!("{t:.0}°C CPU"), sc.heat(t as f32)));
    }
    if m.total.down_bytes > 0.0 {
        let gb = m.total.down_bytes / (1u64 << 30) as f64;
        let v = if gb < 10.0 { dec(format!("{gb:.1}")) } else { format!("{gb:.0}") };
        rows.push((tr("Скачано"), trf("{v} ГБ", &[("v", v)]), ink().text));
    }
    let mut y = 178.0;
    let right = RIGHT_X - 22.0;
    for (label, value, col) in &rows {
        c.text(fonts, PAD, y, label, Style::Regular, 12.0, ink().dim);
        c.rich(fonts, right, y, &[part(value.clone(), Style::SemiBold, 12.0, *col)], Align::Right);
        y += 21.0;
    }

    // each day: the PC's hours, the games' part of them lit. Without games
    // the chart takes the whole height
    let games = &m.total.games[..m.total.games.len().min(GAMES)];
    let games_h = if games.is_empty() { 0.0 } else { games.len() as f32 * 21.0 + 8.0 };
    let (x0, y0, x1, y1) = (RIGHT_X, 30.0, w - PAD, 262.0 - games_h);
    c.rrect(x0, y0, x1, y1, 10.0, ink().hist_track);
    c.text(fonts, x0 + 12.0, y0 + 18.0, &tr("Часы по дням"), Style::SemiBold, 11.5, ink().dim);
    let mut lx = x1 - 12.0;
    for (name, col) in [(tr("в играх"), accent), (tr("за ПК"), bar)] {
        let tw = c.width(fonts, &name, Style::Regular, 11.0);
        c.text(fonts, lx - tw, y0 + 18.0, &name, Style::Regular, 11.0, ink().dim);
        c.rrect(lx - tw - 14.0, y0 + 10.0, lx - tw - 6.0, y0 + 18.0, 2.0, col);
        lx -= tw + 28.0;
    }
    let top = m.days.iter().map(|d| d.on_s.max(d.play_s) / 3600.0).fold(1.0, f64::max) as f32;
    let hi = if top <= 2.0 { 2.0 } else { (top / 4.0).ceil() * 4.0 };
    let (px0, py0, px1, py1) = (x0 + 30.0, y0 + 32.0, x1 - 12.0, y1 - 24.0);
    let y_of = |v: f32| py1 - (py1 - py0) * (v / hi).clamp(0.0, 1.0);
    for v in [0.0, hi / 2.0, hi] {
        let yy = y_of(v);
        c.rect(px0, yy - 0.5 / scale, px1, yy + 0.5 / scale, ink().track);
        let label = [part(format!("{v:.0}"), Style::Regular, 10.0, ink().faint)];
        c.rich(fonts, px0 - 6.0, yy + 3.5, &label, Align::Right);
    }
    let n = m.days.len().max(1) as f32;
    let slot = (px1 - px0) / n;
    let half = (slot * 0.36).max(1.0);
    for (i, d) in m.days.iter().enumerate() {
        let cx = px0 + (i as f32 + 0.5) * slot;
        let (on, play) = ((d.on_s.max(d.play_s) / 3600.0) as f32, (d.play_s / 3600.0) as f32);
        for (v, col) in [(on, bar), (play, accent)] {
            if v > 0.0 {
                let yy = y_of(v).min(py1 - 1.0);
                c.rrect(cx - half, yy, cx + half, py1, half.min(2.5).min((py1 - yy) / 2.0), col);
            }
        }
        // the first day, then each tenth, and the last
        if i == 0 || (i % 10 == 0 && i + 5 < m.days.len()) || i + 1 == m.days.len() {
            let label = [part(short(&d.date), Style::Regular, 10.0, ink().faint)];
            c.rich(fonts, cx, py1 + 14.0, &label, Align::Center);
        }
    }

    // the games played most: the icon, the name, the time and the FPS
    let mut gy = y1 + 23.0;
    for g in games {
        if let Some(pm) = icon(&g.program).filter(|p| p.width() > 0) {
            let size = 16.0 * scale;
            let k = size / pm.width().max(pm.height()) as f32;
            let (ix, iy) = (c.x(x0 + 2.0).round(), c.y(gy - 13.0).round());
            let paint = PixmapPaint { quality: FilterQuality::Bicubic, ..PixmapPaint::default() };
            c.pm.draw_pixmap(0, 0, pm.as_ref(), &paint, Transform::from_row(k, 0.0, 0.0, k, ix, iy), None);
        } else {
            c.rrect(x0 + 2.0, gy - 12.0, x0 + 17.0, gy + 3.0, 4.0, ink().track);
        }
        let fps = trf("{v} FPS", &[("v", format!("{:.0}", g.avg_fps))]);
        let fps = [part(fps, Style::SemiBold, 12.0, fps_color(sc, g.avg_fps))];
        c.rich(fonts, x1 - 2.0, gy, &fps, Align::Right);
        let played = [part(time(g.play_s), Style::SemiBold, 12.0, ink().text)];
        c.rich(fonts, x1 - 62.0, gy, &played, Align::Right);
        let name = c.ellipsize(fonts, &g.name, Style::Regular, 12.5, x1 - 160.0 - (x0 + 26.0));
        c.text(fonts, x0 + 26.0, gy, &name, Style::Regular, 12.5, ink().text);
        gy += 21.0;
    }

    // the PC, and where the picture comes from
    let brand = "PC Monitor";
    let bw = c.width(fonts, brand, Style::SemiBold, 12.0);
    let pc = c.ellipsize(fonts, pc, Style::Regular, 11.5, w - 2.0 * PAD - bw - 24.0);
    c.text(fonts, PAD, h - 20.0, &pc, Style::Regular, 11.5, ink().dim);
    c.text(fonts, w - PAD - bw, h - 20.0, brand, Style::SemiBold, 12.0, ink().faint);
    Some(c.pm)
}

/// A made-up month, for tests and the documentation's pictures.
pub fn sample_month() -> Month {
    use pcm_core::month::DayUse;
    use pcm_core::week::{GameTime, Week};
    let days: Vec<DayUse> = (0..30)
        .map(|i| {
            let (m, d) = if i < 13 { (11, 18 + i) } else { (12, i - 12) };
            let on = [3.2, 5.1, 0.0, 6.4, 7.9, 2.1, 4.4][i % 7] + (i % 4) as f64 * 0.4;
            let on = if i % 7 == 2 { 0.0 } else { on };
            let play = if i % 3 == 0 { on * 0.45 } else { on * 0.1 };
            DayUse { date: format!("2026-{m}-{d:02}"), on_s: on * 3600.0, play_s: play * 3600.0 }
        })
        .collect();
    let game = |program: &str, name: &str, hours: f64, sessions, avg_fps| GameTime {
        program: program.into(),
        name: name.into(),
        play_s: hours * 3600.0,
        sessions,
        avg_fps,
    };
    let games = vec![
        game("civilizationvi", "Sid Meier's Civilization VI", 17.3, 9, 58.0),
        game("stalzonew", "STALCRAFT: X", 8.2, 11, 64.0),
        game("terraria", "Terraria", 3.1, 4, 60.0),
    ];
    let total = Week {
        on_s: days.iter().map(|d| d.on_s).sum(),
        cpu_avg: Some(18.0),
        cpu_t_max: Some(88.0),
        down_bytes: 126.0 * (1u64 << 30) as f64,
        up_bytes: 9.0 * (1u64 << 30) as f64,
        play_s: games.iter().map(|g| g.play_s).sum(),
        games,
    };
    Month { total, sessions: 24, days }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_month_and_an_empty_one() {
        let mut fonts = Fonts::system();
        let sc = Theme::Heat.scale();
        let icon = |_: &str| Pixmap::new(32, 32);
        for m in [sample_month(), Month::default()] {
            let pm = month_card(&mut fonts, 2.0, &sc, &m, "Ryzen 5 5500U", icon).unwrap();
            assert_eq!((pm.width(), pm.height()), (1200, 630));
            assert!(pm.pixels().iter().all(|p| p.alpha() == 255), "opaque, for any chat");
        }
        assert_eq!(short("2026-12-06"), "06.12");
    }
}
