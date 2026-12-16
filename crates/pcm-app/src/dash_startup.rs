//! "Автозагрузка" on the Processes page: what starts with Windows, what it
//! takes right now, and a switch for each program. The list is read, and the
//! switches written, on threads of their own (files, a UAC prompt).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use eframe::egui;
use egui::{Align2, CursorIcon, Rect, RichText, Sense, Stroke, pos2, vec2};
use pcm_core::startup::{Place, from_hex, stem, to_hex};
use pcm_render::format::{fmt_mem, tr};
use pcm_render::widget::ProcRow;
use pcm_win::startup::{Item, list, set};

use crate::dash_home::{bold, fit, icon, icon_font, pal, panel, text_font};
use crate::dash_kit::{GAP, Tile, empty_state, stat_tiles, switch};

/// Our own program started with admin rights to change one entry:
/// `--startup-set PLACE on|off NAME_IN_HEX`.
pub const SET_ARG: &str = "--startup-set";
const ROW_H: f32 = 54.0;
const ICON_PX: u32 = 48;
/// The list is read again this often while it's shown (Task Manager or an
/// installer may change it).
const FRESH: Duration = Duration::from_secs(10);
const UAC_WAIT: Duration = Duration::from_secs(120);

/// What the threads bring to the window.
struct Shared {
    items: Option<Vec<Item>>,
    /// A program's icon as RGBA (None: it has none).
    icons: Vec<(String, Option<Vec<u8>>)>,
    read_at: Option<Instant>,
    reading: bool,
    /// Being switched: the entry and its new state.
    changing: Option<(Place, String, bool)>,
    /// The last change Windows refused.
    refused: Option<(Place, String)>,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared {
    items: None,
    icons: Vec::new(),
    read_at: None,
    reading: false,
    changing: None,
    refused: None,
});

fn shared() -> std::sync::MutexGuard<'static, Shared> {
    SHARED.lock().unwrap_or_else(|e| e.into_inner())
}

/// PC Monitor itself has its switch in Settings (it may start by a task).
fn ours(i: &Item) -> bool {
    i.place == Place::UserRun && i.id == crate::elevation::RUN_NAME
}

/// Read the list now, on this (background) thread.
fn read(ctx: &egui::Context) {
    let items: Vec<Item> = list().into_iter().filter(|i| !ours(i)).collect();
    let known: Vec<String> = shared().icons.iter().map(|(p, _)| p.clone()).collect();
    let mut icons = Vec::new();
    for i in &items {
        if !i.program.is_empty()
            && !known.contains(&i.program)
            && !icons.iter().any(|(p, _): &(String, _)| *p == i.program)
        {
            let px = pcm_win::icons::exe_icon(std::path::Path::new(&i.program), ICON_PX);
            icons.push((i.program.clone(), px));
        }
    }
    let mut s = shared();
    s.items = Some(items);
    s.icons.extend(icons);
    s.read_at = Some(Instant::now());
    s.reading = false;
    ctx.request_repaint();
}

fn refresh(ctx: &egui::Context) {
    {
        let mut s = shared();
        let fresh = s.read_at.is_some_and(|t| t.elapsed() < FRESH);
        if s.reading || s.changing.is_some() || fresh {
            return;
        }
        s.reading = true;
    }
    let c = ctx.clone();
    if std::thread::Builder::new().name("startup list".into()).spawn(move || read(&c)).is_err() {
        shared().reading = false;
    }
}

/// Entries for every user, without admin rights: ours is started once more,
/// with them (Windows asks), to change this one entry.
fn set_as_admin(place: Place, id: &str, on: bool) {
    let Ok(exe) = std::env::current_exe() else { return };
    let args = format!("{SET_ARG} {} {} {}", place.key(), if on { "on" } else { "off" }, to_hex(id));
    let owner = pcm_win::autostart::foreground_window();
    pcm_win::autostart::run_as_admin_and_wait(&exe, &args, owner, UAC_WAIT);
}

fn change(ctx: &egui::Context, i: &Item, on: bool) {
    let (place, id) = (i.place, i.id.clone());
    {
        let mut s = shared();
        if s.changing.is_some() {
            return; // one at a time: its UAC prompt may be open
        }
        s.changing = Some((place, id.clone(), on));
        s.refused = None;
    }
    let c = ctx.clone();
    let started = std::thread::Builder::new().name("startup switch".into()).spawn(move || {
        if place.for_everyone() && !pcm_win::system::is_admin() {
            set_as_admin(place, &id, on);
        } else {
            set(place, &id, on);
        }
        // what Windows has now, not what was asked for
        read(&c);
        let mut s = shared();
        let now = s.items.iter().flatten().find(|i| i.place == place && i.id == id).map(|i| i.on);
        s.refused = (now.is_some_and(|n| n != on)).then_some((place, id));
        s.changing = None;
        c.request_repaint();
    });
    if started.is_err() {
        shared().changing = None;
    }
}

/// `--startup-set`, with admin rights: only entries for every user (the
/// user's own need none, and an admin may be another user).
pub fn set_from_args(args: &[String]) -> i32 {
    let Some(i) = args.iter().position(|a| a == SET_ARG) else { return 2 };
    let word = |n: usize| args.get(i + n).map(String::as_str);
    let place = word(1).and_then(Place::from_key).filter(|p| p.for_everyone());
    let on = match word(2) {
        Some("on") => true,
        Some("off") => false,
        _ => return 2,
    };
    match (place, word(3).and_then(from_hex)) {
        (Some(place), Some(id)) => i32::from(!set(place, &id, on)),
        _ => 2,
    }
}

#[derive(Default)]
pub struct StartupView {
    icons: HashMap<String, Option<egui::TextureHandle>>,
}

impl StartupView {
    fn icon(&mut self, ctx: &egui::Context, program: &str) -> Option<egui::TextureId> {
        if !self.icons.contains_key(program) {
            let s = shared();
            let (_, px) = s.icons.iter().find(|(p, _)| p == program)?;
            let side = ICON_PX as usize;
            let tex = px.as_ref().map(|px| {
                let img = egui::ColorImage::from_rgba_unmultiplied([side, side], px);
                ctx.load_texture(format!("startup-{program}"), img, egui::TextureOptions::LINEAR)
            });
            self.icons.insert(program.to_string(), tex);
        }
        self.icons.get(program)?.as_ref().map(|t| t.id())
    }

    /// `rows`: the running programs, to say what each takes right now.
    pub fn ui(&mut self, ui: &mut egui::Ui, rows: Option<&Vec<ProcRow>>) {
        refresh(ui.ctx());
        ui.ctx().request_repaint_after(FRESH);
        let (items, changing, refused) = {
            let s = shared();
            (s.items.clone(), s.changing.clone(), s.refused.clone())
        };
        let Some(items) = items else {
            ui.label(RichText::new(tr("Читаю список автозагрузки…")).color(pal().dim));
            return;
        };
        if items.is_empty() {
            let text = tr("Ни одна программа не включается сама");
            empty_state(ui, icon::POWER, &tr("Автозагрузка пустая"), &text, None, "startup-empty");
            return;
        }
        // an entry being switched already shows its new state
        let on = |i: &Item| match &changing {
            Some((p, id, on)) if *p == i.place && *id == i.id => *on,
            _ => i.on,
        };
        let memory = |i: &Item| -> Option<u64> {
            let name = stem(&i.program);
            rows?.iter().find(|r| !name.is_empty() && r.name.to_lowercase() == name).map(|r| r.memory)
        };
        let count_on = items.iter().filter(|i| on(i)).count();
        // two entries of one program: its memory once
        let mut seen: Vec<String> = Vec::new();
        let mut total = 0u64;
        for i in items.iter().filter(|i| on(i)) {
            let name = stem(&i.program);
            if let Some(m) = memory(i).filter(|_| !seen.contains(&name)) {
                total += m;
                seen.push(name);
            }
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let w = ui.available_width();
            let off = items.len() - count_on;
            // the running programs aren't known yet: no number rather than 0
            let total = if rows.is_some() { fmt_mem(total) } else { "—".to_string() };
            let tiles: Vec<Tile> = vec![
                (tr("Включаются сами"), count_on.to_string(), String::new(), pal().text, None),
                (tr("Выключены"), off.to_string(), String::new(), pal().text, None),
                (tr("Их память"), total, String::new(), pal().text, None),
            ];
            stat_tiles(ui, w, &tiles);
            ui.add_space(GAP);
            let (card, _) =
                ui.allocate_exact_size(vec2(w, 48.0 + items.len() as f32 * ROW_H + 8.0), Sense::hover());
            let p = ui.painter().clone();
            panel(&p, card);
            let (left, right) = (card.left() + 18.0, card.right() - 18.0);
            let text_x = left + 42.0;
            let mem_x = right - 130.0; // right edge of the memory column
            let show_mem = card.width() >= 560.0;
            let name_w = if show_mem { mem_x - 110.0 - text_x } else { right - 60.0 - text_x };
            let head = card.top() + 16.0;
            p.text(pos2(left, head), Align2::LEFT_TOP, tr("Программа"), text_font(12.5), pal().dim);
            if show_mem {
                let t = tr("Память сейчас");
                p.text(pos2(mem_x, head), Align2::RIGHT_TOP, t, text_font(12.5), pal().dim);
            }
            p.hline(left..=right, card.top() + 42.0, Stroke::new(1.0, pal().border));
            for (n, i) in items.iter().enumerate() {
                let top = card.top() + 46.0 + n as f32 * ROW_H;
                let row = Rect::from_min_size(pos2(card.left() + 6.0, top), vec2(card.width() - 12.0, ROW_H));
                let busy = changing.as_ref().is_some_and(|(p, id, _)| *p == i.place && *id == i.id);
                let can = !i.locked && changing.is_none();
                let id = ui.scope_id().with(("startup", i.place.key(), &i.id));
                let resp = ui.interact(row, id, if can { Sense::click() } else { Sense::hover() });
                if resp.hovered() {
                    p.rect_filled(row, 8.0, pal().card_hi);
                    if can {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                }
                let cy = row.center().y;
                let on = on(i);
                // the icon; a Store app's package has none to read
                let ib = Rect::from_center_size(pos2(left + 14.0, cy), vec2(28.0, 28.0));
                match self.icon(ui.ctx(), &i.program) {
                    Some(t) => {
                        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                        p.image(t, ib, uv, egui::Color32::WHITE.gamma_multiply(if on { 1.0 } else { 0.45 }));
                    }
                    None => {
                        p.text(ib.center(), Align2::CENTER_CENTER, icon::LIST, icon_font(16.0), pal().faint);
                    }
                }
                let name = fit(&p, &i.title, &bold(13.5), name_w);
                let name_col = if on { pal().text } else { pal().dim };
                p.text(pos2(text_x, cy - 1.0), Align2::LEFT_BOTTOM, name, bold(13.5), name_col);
                // under it: what's wrong, else whose program it is
                let failed = refused.as_ref().is_some_and(|(p, id)| *p == i.place && *id == i.id);
                let (line, col) = if failed {
                    (tr("Не получилось: Windows не дала это изменить"), pal().hot)
                } else if busy && i.place.for_everyone() {
                    (tr("Windows спрашивает разрешение администратора…"), pal().warn)
                } else if i.missing {
                    (tr("Файла уже нет: запись ничего не запускает"), pal().warn)
                } else {
                    (about(i), pal().faint)
                };
                let line = fit(&p, &line, &text_font(12.0), name_w);
                p.text(pos2(text_x, cy + 2.0), Align2::LEFT_TOP, line, text_font(12.0), col);
                if show_mem && let Some(m) = memory(i) {
                    p.text(pos2(mem_x, cy), Align2::RIGHT_CENTER, fmt_mem(m), text_font(13.0), pal().text);
                }
                let sw = Rect::from_center_size(pos2(right - 20.0, cy), vec2(40.0, 22.0));
                switch(ui, &p, sw, on, id.with("switch"));
                if i.locked {
                    p.rect_filled(sw, 11.0, pal().card.gamma_multiply(0.6));
                }
                let resp = if i.command.is_empty() { resp } else { resp.on_hover_text(&i.command) };
                if can && resp.clicked() {
                    change(ui.ctx(), i, !i.on);
                }
            }
            ui.add_space(12.0);
            let note = tr(
                "Изменения сработают при следующем входе в Windows. Сам PC Monitor включается в Настройках → Запуск и закрытие",
            );
            ui.label(RichText::new(note).font(text_font(12.0)).color(pal().faint));
            ui.add_space(12.0);
        });
    }
}

/// The line under a program's name.
fn about(i: &Item) -> String {
    let mut parts = Vec::new();
    if i.place == Place::Store {
        parts.push(tr("из Microsoft Store"));
    } else if !i.company.is_empty() {
        parts.push(i.company.clone());
    } else {
        parts.push(i.program.rsplit(['\\', '/']).next().unwrap_or("").to_string());
    }
    if i.place.for_everyone() {
        parts.push(tr("для всех пользователей"));
    }
    if i.locked {
        parts.push(tr("задано администратором"));
    }
    parts.retain(|p| !p.is_empty());
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_elevated_copy_takes_only_whole_orders() {
        let name = to_hex("pcm no such entry");
        for bad in [
            &["--startup-set"][..],
            &["--startup-set", "machine-run", "on"],
            &["--startup-set", "machine-run", "maybe", &name],
            &["--startup-set", "somewhere", "on", &name],
            // the user's own entries are never changed with admin rights
            &["--startup-set", "user-run", "off", &name],
            &["--startup-set", "store", "off", &name],
            &["--startup-set", "machine-run", "off", "zz"],
        ] {
            assert_eq!(set_from_args(&args(bad)), 2, "{bad:?}");
        }
        // a whole order for an entry that isn't there changes nothing
        assert_eq!(set_from_args(&args(&["--startup-set", "machine-run", "off", &name])), 1);
    }
}
