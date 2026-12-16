//! "Перед игрой" on the Games page: the memory, the background load, the
//! power, the heat and the network at a glance, and the programs worth
//! closing. "Закрыть" acts as the program's own ×, so unsaved work is asked
//! about; what stays in the background afterwards is said, not hidden.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use eframe::egui;
use egui::{Align2, Color32, Painter, Rect, Sense, Ui, pos2, vec2};
use pcm_core::pregame::{self, After, Busy, Offer, Program, Why};
use pcm_render::format::{dec, fmt_mem, fmt_speed, tr, trf};
use pcm_render::widget::{Data, ProcRow};

use crate::dash_home::{bold, fit, pal, panel, text_font};
use crate::dash_kit::{button_at, link_line};
use crate::dashboard::{FromDashboard, send};

/// A first click waits this long for the second.
const ARMED: Duration = Duration::from_secs(3);
/// The loads are averaged each second; the list is made anew every third.
const TICK: Duration = Duration::from_secs(1);
const TICKS_A_LIST: u32 = 3;
const SHOWN: usize = 5;
/// "Закрыто: …" is news for this long.
const NEWS: Duration = Duration::from_secs(60);
const ROW_H: f32 = 46.0;
const CHECK_H: f32 = 26.0;
const HEAD_H: f32 = 66.0;
/// `armed` for "Закрыть все".
const ALL: &str = "*";

struct Asked {
    name: String,
    at: Instant,
    /// Its memory then.
    memory: u64,
    /// Its window didn't take the message (it runs with admin rights).
    refused: bool,
}

#[derive(Default)]
pub struct Pregame {
    /// Each program's load, averaged: [CPU, GPU, network].
    load: HashMap<String, [f64; 3]>,
    ticked: Option<Instant>,
    ticks: u32,
    programs: Vec<Program>,
    windowed: Vec<String>,
    offers: Vec<Offer>,
    asked: Vec<Asked>,
    closed: Vec<String>,
    freed: u64,
    closed_at: Option<Instant>,
    armed: Option<(String, Instant)>,
}

/// The programs with a window; test runs name their own (PCM_PREGAME_WINDOWS=a,b).
fn windowed() -> Vec<String> {
    match std::env::var("PCM_PREGAME_WINDOWS") {
        Ok(v) => v.split(',').map(|s| s.trim().to_lowercase()).collect(),
        Err(_) => pcm_win::appwindows::programs(),
    }
}

fn pct(v: f32) -> String {
    dec(if v < 10.0 { format!("{v:.1}") } else { format!("{v:.0}") })
}

fn why_text(why: &[Why]) -> String {
    let one = |w: &Why| match *w {
        Why::Memory(b) => trf("{v} памяти", &[("v", fmt_mem(b))]),
        Why::Cpu(v) => trf("процессор {v}%", &[("v", pct(v))]),
        Why::Gpu(v) => trf("видеокарта {v}%", &[("v", pct(v))]),
        Why::Net(v) => trf("сеть {v}", &[("v", fmt_speed(v))]),
    };
    why.iter().map(one).collect::<Vec<_>>().join(" · ")
}

/// A line of the left column: what, its state, and whether it's fine.
type Check = (String, String, bool);

impl Pregame {
    fn tick(&mut self, rows: &[ProcRow], games: &[String], free: u64) {
        if self.ticked.is_some_and(|t| t.elapsed() < TICK) {
            return;
        }
        self.ticked = Some(Instant::now());
        self.ticks += 1;
        self.load.retain(|n, _| rows.iter().any(|r| r.name == *n));
        self.programs = rows
            .iter()
            .map(|r| {
                let now = [r.cpu as f64, r.gpu.unwrap_or(0.0) as f64, r.net.unwrap_or(0.0)];
                let l = self.load.entry(r.name.clone()).or_insert(now);
                for (l, now) in l.iter_mut().zip(now) {
                    *l += (now - *l) * 0.3;
                }
                Program {
                    name: r.name.clone(),
                    cpu: l[0] as f32,
                    gpu: l[1] as f32,
                    memory: r.memory,
                    net: l[2],
                }
            })
            .collect();
        // the list stays still under a button that waits for its second click
        if self.ticks.is_multiple_of(TICKS_A_LIST) && self.armed.is_none() {
            self.windowed = windowed();
            self.offers = pregame::offers(&self.programs, &self.windowed, games, free);
            // test runs: close one of them without a click (PCM_PREGAME_CLOSE=name)
            if let Ok(n) = std::env::var("PCM_PREGAME_CLOSE")
                && self.ticks == TICKS_A_LIST
                && self.offers.iter().any(|o| o.name == n)
            {
                self.close(&n);
            }
        }
        if self.closed_at.is_some_and(|t| t.elapsed() > NEWS) {
            self.closed.clear();
            self.freed = 0;
            self.closed_at = None;
        }
        let Pregame { asked, programs, windowed, closed, freed, closed_at, .. } = self;
        asked.retain(|a| match state(a, programs, windowed) {
            After::Gone => {
                closed.push(a.name.clone());
                *freed += a.memory;
                *closed_at = Some(Instant::now());
                false
            }
            After::Kept => false,
            _ => true,
        });
    }

    fn close(&mut self, name: &str) {
        let memory = self.programs.iter().find(|p| p.name == name).map_or(0, |p| p.memory);
        let refused = pcm_win::appwindows::close(name) == 0;
        self.asked.retain(|a| a.name != name);
        self.asked.push(Asked { name: name.to_string(), at: Instant::now(), memory, refused });
    }

    fn checks(&self, d: &Data, games: &[String]) -> Vec<Check> {
        let mut v = Vec::new();
        let free = d.ram_total.saturating_sub(d.ram_used);
        let low = pregame::memory_low(free);
        v.push((tr("Память"), trf("свободно {v}", &[("v", fmt_mem(free))]), !low));
        let bg = pregame::background(&self.programs, games);
        let high = pregame::background_high(bg);
        v.push((tr("Процессор"), trf("фон занимает {v}%", &[("v", pct(bg))]), !high));
        if let Some((_, plugged)) = d.battery {
            let t = if plugged {
                tr("От сети")
            } else {
                tr("от батареи, подключи зарядку")
            };
            v.push((tr("Питание"), t, plugged));
        }
        if let Some(t) = d.temp_cpu {
            let hot = pregame::already_hot(t);
            let deg = format!("{}{t:.0}°C", if d.temp_cpu_approx { "≈" } else { "" });
            v.push((tr("Температура"), if hot { trf("{t}, дай остыть", &[("t", deg)]) } else { deg }, !hot));
        }
        let bps = d.net_down + d.net_up;
        let blamed = d.link.as_ref().filter(|l| pcm_core::link::blame(l).is_some());
        if pregame::net_busy(bps) {
            v.push((tr("Сеть"), trf("уже занята: {v}", &[("v", fmt_speed(bps))]), false));
        } else if let Some((t, _)) = blamed.and_then(|l| link_line(l, &d.ping_host)) {
            v.push((tr("Сеть"), t, false));
        } else if let Some(ms) = d.ping {
            v.push((tr("Сеть"), trf("пинг {v} мс", &[("v", ms.to_string())]), true));
        }
        if let Some(b) = pregame::busy(&self.programs) {
            let t = match b {
                Busy::Updates => tr("ставит обновления, подожди"),
                Busy::Scan => tr("Защитник проверяет файлы, подожди"),
                Busy::Index => tr("обновляет поиск по файлам, подожди"),
            };
            v.push(("Windows".into(), t, false));
        }
        v
    }

    /// `games`: the programs known as games, never offered.
    pub fn ui(&mut self, ui: &mut Ui, w: f32, d: Option<&Data>, games: &[String]) {
        let Some(d) = d else { return };
        if self.armed.as_ref().is_some_and(|(_, t)| t.elapsed() > ARMED) {
            self.armed = None;
        }
        let free = d.ram_total.saturating_sub(d.ram_used);
        if let Some(rows) = &d.procs_all {
            self.tick(rows, games, free);
        }
        ui.ctx().request_repaint_after(TICK);
        let ready = self.ticks >= TICKS_A_LIST;
        let checks = if ready { self.checks(d, games) } else { Vec::new() };
        let offers: Vec<Offer> = self
            .offers
            .iter()
            .filter(|o| !self.asked.iter().any(|a| a.name == o.name))
            .take(SHOWN)
            .cloned()
            .collect();
        let n = offers.len() + self.asked.len();
        let calm = n == 0 && checks.iter().all(|c| c.2);
        // two columns, or one under the other; nothing to say: just the header
        let wide = w >= 720.0;
        let list_h = n as f32 * ROW_H + if offers.is_empty() { 0.0 } else { 22.0 };
        // nothing to close: the checks take both columns
        let spread = wide && n == 0;
        let lines = if spread { checks.len().div_ceil(2) } else { checks.len() };
        let checks_h = lines as f32 * CHECK_H;
        let body = match (calm || !ready, wide) {
            (true, _) => 0.0,
            (_, true) => checks_h.max(list_h) + 14.0,
            (_, false) => checks_h + list_h + if n > 0 { 26.0 } else { 14.0 },
        };
        let (card, _) = ui.allocate_exact_size(vec2(w, HEAD_H + body), Sense::hover());
        let p = ui.painter().clone();
        panel(&p, card);
        let (left, right) = (card.left() + 18.0, card.right() - 18.0);

        // the header: the verdict, and "Закрыть все" for two and more
        let (verdict, good) = if !ready {
            (tr("Смотрю, что сейчас работает…"), None)
        } else if !self.closed.is_empty() {
            let names = self.closed.join(", ");
            let v = [("names", names), ("v", fmt_mem(self.freed))];
            (trf("Закрыто: {names}. Освободилось ≈ {v}", &v), Some(true))
        } else if n > 0 {
            (tr("Закрой лишнее, и игра пойдёт ровнее"), Some(false))
        } else if calm {
            let v = [("v", fmt_mem(free)), ("p", pct(pregame::background(&self.programs, games)))];
            (trf("Всё готово: свободно {v}, фон занимает {p}% процессора", &v), Some(true))
        } else {
            (tr("Закрывать нечего, но кое-что стоит проверить"), Some(false))
        };
        let all_w = 138.0;
        let room = right - left - if offers.len() > 1 { all_w + 16.0 } else { 0.0 };
        p.text(pos2(left, card.top() + 14.0), Align2::LEFT_TOP, tr("Перед игрой"), bold(15.0), pal().text);
        let col = match good {
            Some(true) => pal().good,
            Some(false) => pal().warn,
            None => pal().dim,
        };
        let vy = card.top() + 37.0;
        p.text(
            pos2(left, vy),
            Align2::LEFT_TOP,
            fit(&p, &verdict, &text_font(13.0), room),
            text_font(13.0),
            col,
        );
        if offers.len() > 1 {
            let b = Rect::from_min_size(pos2(right - all_w, card.top() + 18.0), vec2(all_w, 30.0));
            if self.button(ui, b, ALL, &tr("Закрыть все"), true) {
                for o in &offers {
                    self.close(&o.name);
                }
            }
        }
        if calm || !ready {
            return;
        }

        let split = left + (right - left) * 0.4;
        let checks_right = if wide { split - 24.0 } else { right };
        let top = card.top() + HEAD_H;
        for (i, (label, value, ok)) in checks.iter().enumerate() {
            let y = top + (i % lines) as f32 * CHECK_H;
            let half = (right - left - 48.0) / 2.0;
            let (x0, x1) = match (spread, i / lines) {
                (false, _) => (left, checks_right),
                (true, 0) => (left, left + half),
                (true, _) => (right - half, right),
            };
            check_row(&p, x0, x1, y, label, value, *ok);
        }
        if n == 0 {
            return;
        }
        let y = top + checks_h;
        let x = if wide { split } else { left };
        let mut y = if wide { card.top() + HEAD_H - 8.0 } else { y + 8.0 };
        let now: Vec<(String, After, bool)> = self
            .asked
            .iter()
            .map(|a| (a.name.clone(), state(a, &self.programs, &self.windowed), a.refused))
            .collect();
        for (name, after, refused) in now {
            let memory = self.programs.iter().find(|p| p.name == name).map_or(0, |p| p.memory);
            let refused = refused && after != After::Background;
            let sub = match after {
                _ if refused => tr("Запущена с правами администратора, закрой её сам"),
                After::Background => trf("Окно закрыто, но работает в фоне: {v}", &[("v", fmt_mem(memory))]),
                After::Asks => tr("Ждёт ответа в своём окне"),
                _ => tr("Закрывается…"),
            };
            let end = after == After::Background;
            row_text(&p, x, right - if end { 134.0 } else { 0.0 }, y, &name, &sub);
            let b = Rect::from_min_size(pos2(right - 124.0, y + 8.0), vec2(124.0, 28.0));
            if end && self.button(ui, b, &name, &tr("Завершить"), false) {
                send(&FromDashboard::EndProgram(name));
            }
            y += ROW_H;
        }
        for o in &offers {
            row_text(&p, x, right - 134.0, y, &o.name, &why_text(&o.why));
            let b = Rect::from_min_size(pos2(right - 124.0, y + 8.0), vec2(124.0, 28.0));
            if self.button(ui, b, &o.name, &tr("Закрыть"), false) {
                self.close(&o.name);
            }
            y += ROW_H;
        }
        if offers.is_empty() {
            return;
        }
        let hint = tr("Закрывается как крестиком: программа спросит про несохранённое");
        p.text(
            pos2(x, y + 2.0),
            Align2::LEFT_TOP,
            fit(&p, &hint, &text_font(12.0), right - x),
            text_font(12.0),
            pal().faint,
        );
    }

    /// A button that acts on the second click.
    fn button(&mut self, ui: &mut Ui, r: Rect, key: &str, label: &str, accent: bool) -> bool {
        let armed = self.armed.as_ref().is_some_and(|(k, _)| k == key);
        let text = if armed { tr("Точно закрыть?") } else { label.to_string() };
        if !button_at(ui, r, &text, accent && !armed, armed, &format!("pregame-{key}")) {
            return false;
        }
        self.armed = (!armed).then(|| (key.to_string(), Instant::now()));
        armed
    }
}

/// How far a program that was asked to close has got.
fn state(a: &Asked, programs: &[Program], windowed: &[String]) -> After {
    let runs = programs.iter().any(|p| p.name == a.name);
    let window = windowed.iter().any(|w| w.eq_ignore_ascii_case(&a.name));
    pregame::after(runs, window, a.at.elapsed().as_secs_f32())
}

fn row_text(p: &Painter, x: f32, right: f32, y: f32, name: &str, sub: &str) {
    let room = right - x;
    p.text(pos2(x, y + 5.0), Align2::LEFT_TOP, fit(p, name, &bold(13.5), room), bold(13.5), pal().text);
    let f = text_font(12.0);
    p.text(pos2(x, y + 24.0), Align2::LEFT_TOP, fit(p, sub, &f, room), f, pal().dim);
}

fn check_row(p: &Painter, left: f32, right: f32, y: f32, label: &str, value: &str, ok: bool) {
    let cy = y + CHECK_H / 2.0 - 4.0;
    let (dot, ink): (Color32, Color32) = if ok { (pal().good, pal().text) } else { (pal().warn, pal().warn) };
    p.circle_filled(pos2(left + 4.0, cy), 4.0, dot);
    let lr = p.text(pos2(left + 18.0, cy), Align2::LEFT_CENTER, label, text_font(13.0), pal().dim);
    let room = (right - lr.right() - 12.0).max(20.0);
    p.text(pos2(right, cy), Align2::RIGHT_CENTER, fit(p, value, &bold(13.0), room), bold(13.0), ink);
}
