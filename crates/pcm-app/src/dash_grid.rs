//! Settings' "Карточки виджета": the widget's cards as tiles, laid out as the
//! widget has them. A tile is dragged to another place, its first button
//! changes the size, the second takes it out of the widget.

use eframe::egui;
use egui::{Align2, CursorIcon, Painter, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use pcm_core::grid::{Card, Size, place};
use pcm_render::format::tr;
use pcm_render::widget::{Data, has_card};

use crate::dash_home::{alpha, bold, fit, icon_font, pal, text_font};

const GAP: f32 = 8.0;
const TILE_H: f32 = 44.0;
const LARGE_H: f32 = 66.0;
const MAX_W: f32 = 460.0;
const BUTTON: f32 = 26.0;

/// The cards with the one at `from` moved to where the one at `to` is.
fn moved(cards: &[Card], from: usize, to: usize) -> Vec<Card> {
    let mut out = cards.to_vec();
    if from < out.len() && to < out.len() {
        let c = out.remove(from);
        out.insert(to, c);
    }
    out
}

/// Each card's rect in a grid `w` wide, from (0, 0), and the grid's height.
fn rects(cards: &[Card], gauges: bool, w: f32) -> (Vec<(Rect, Size)>, f32) {
    let sizes: Vec<Size> = cards.iter().map(|c| c.sized(gauges)).collect();
    let half = (w - GAP) / 2.0;
    let (mut top, mut row, mut h) = (0.0, 0, 0.0);
    let mut out = Vec::new();
    for p in place(&sizes) {
        if p.row != row {
            top += h + GAP;
            row = p.row;
        }
        h = if p.size == Size::Large { LARGE_H } else { TILE_H };
        let tw = if p.size == Size::Half { half } else { w };
        let at = pos2(p.col as f32 * (half + GAP), top);
        out.push((Rect::from_min_size(at, vec2(tw, h)), p.size));
    }
    (out, top + h)
}

/// The card a size further than it is shown: a half alone in its row looks
/// like a whole one, so the click that would make it one goes on.
fn next_size(c: &Card, shown: Size, gauges: bool) -> Card {
    let next = c.resized(gauges);
    let after = next.resized(gauges);
    let same = next.sized(gauges) == shown && after.sized(gauges) != c.sized(gauges);
    if same { after } else { next }
}

/// The size as a picture: how much of a row it takes.
fn size_icon(p: &Painter, r: Rect, size: Size, c: egui::Color32) {
    let b = Rect::from_center_size(r.center(), vec2(15.0, 12.0));
    p.rect_stroke(b, 2.5, Stroke::new(1.2, c), StrokeKind::Inside);
    let i = b.shrink(3.0);
    let (w, h) = match size {
        Size::Half => (i.width() / 2.0 - 0.5, i.height() / 2.0),
        Size::Row => (i.width(), i.height() / 2.0),
        Size::Large => (i.width(), i.height()),
    };
    p.rect_filled(Rect::from_min_size(i.min, vec2(w, h)), 1.0, c);
}

/// The tiles; the new cards when something was changed.
pub fn editor(ui: &mut Ui, cards: &[Card], gauges: bool, data: Option<&Data>) -> Option<Vec<Card>> {
    let w = ui.available_width().min(MAX_W);
    let (still, _) = rects(cards, gauges, w);
    let drag_id = ui.scope_id().with("widget-card-dragged");
    // the dragged card by its key: the list may change under it
    let dragged: Option<&'static str> = ui.data(|d| d.get_temp(drag_id));
    let from = dragged.and_then(|k| cards.iter().position(|c| c.key == k));
    let origin = ui.next_widget_position();
    // over which tile it is, by where they all are without the drag: so the
    // tiles that make room don't change the answer
    let pointer = ui.input(|i| i.pointer.interact_pos());
    let to = from.and_then(|from| {
        let at = pointer? - origin.to_vec2();
        let near = |r: &Rect| r.distance_sq_to_pos(at);
        let best =
            (0..still.len()).min_by(|a, b| near(&still[*a].0).total_cmp(&near(&still[*b].0))).unwrap_or(from);
        Some(best)
    });
    let shown = match (from, to) {
        (Some(from), Some(to)) => moved(cards, from, to),
        _ => cards.to_vec(),
    };
    let (tiles, h) = rects(&shown, gauges, w);
    let (area, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let active = ui.is_enabled();
    let mut out = None;
    for (card, (r, size)) in shown.iter().zip(&tiles) {
        let r = r.translate(area.min.to_vec2());
        let id = ui.scope_id().with(("widget-card", card.key));
        let resp = ui.interact(r, id, if active { Sense::drag() } else { Sense::hover() });
        let held = dragged == Some(card.key);
        let p = ui.painter().clone();
        let hover = active && resp.hovered() && dragged.is_none();
        p.rect_filled(r, 9.0, if hover || held { pal().card_hi } else { pal().bg });
        let edge = if held { pal().accent } else { pal().border };
        p.rect_stroke(r, 9.0, Stroke::new(if held { 1.5 } else { 1.0 }, edge), StrokeKind::Inside);
        // the grip: two columns of dots
        for i in 0..6 {
            let at = pos2(r.left() + 11.0 + (i % 2) as f32 * 4.5, r.center().y + (i / 2 - 1) as f32 * 5.0);
            p.circle_filled(at, 1.2, if hover || held { pal().dim } else { pal().faint });
        }
        // the buttons, over the tile's own drag
        let last = cards.len() == 1;
        let bs = [
            Rect::from_center_size(pos2(r.right() - 48.0, r.center().y), vec2(BUTTON, BUTTON)),
            Rect::from_center_size(pos2(r.right() - 20.0, r.center().y), vec2(BUTTON, BUTTON)),
        ];
        for (i, b) in bs.into_iter().enumerate() {
            let live = active && dragged.is_none() && !(i == 1 && last);
            // a drag too, else a press here would start the tile's
            let sense = if active { Sense::click_and_drag() } else { Sense::hover() };
            let resp = ui.interact(b, id.with(i), sense);
            let over = live && resp.hovered();
            if over {
                p.rect_filled(b, 6.0, alpha(pal().dim, 40));
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            let c = if over { pal().text } else { pal().dim };
            let tip = if i == 0 {
                size_icon(&p, b, *size, c);
                match size {
                    Size::Half => tr("Размер: половина ряда"),
                    Size::Row => tr("Размер: весь ряд"),
                    Size::Large => tr("Размер: весь ряд с большим графиком"),
                }
            } else {
                let c = if last { alpha(pal().faint, 90) } else { c };
                p.text(b.center(), Align2::CENTER_CENTER, "\u{E711}", icon_font(10.0), c);
                tr("Убрать из виджета")
            };
            if live && resp.clicked() {
                out = Some(if i == 0 {
                    cards
                        .iter()
                        .map(|c| if c.key == card.key { next_size(c, *size, gauges) } else { *c })
                        .collect()
                } else {
                    cards.iter().copied().filter(|c| c.key != card.key).collect()
                });
            }
            if live {
                resp.on_hover_text(tip);
            }
        }
        // its name, and why it isn't in the widget
        let x = r.left() + 26.0;
        let room = bs[0].left() - 6.0 - x;
        let none = data.is_some_and(|d| !has_card(card.key, d));
        let f = bold(12.5);
        let name = fit(&p, &tr(card.name()), &f, room);
        let dy = if none { 8.0 } else { 0.0 };
        p.text(pos2(x, r.center().y - dy), Align2::LEFT_CENTER, name, f, pal().text);
        if none {
            let f = text_font(11.0);
            let t = fit(&p, &tr("нет данных"), &f, room);
            p.text(pos2(x, r.center().y + 8.0), Align2::LEFT_CENTER, t, f, pal().faint);
        }
        if resp.drag_started() {
            ui.data_mut(|d| d.insert_temp(drag_id, card.key));
        }
        if resp.drag_stopped() {
            ui.data_mut(|d| d.remove_temp::<&'static str>(drag_id));
            if from != to {
                out = Some(shown.clone());
            }
        }
        if held {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        } else if hover && !bs.iter().any(|b| pointer.is_some_and(|p| b.contains(p))) {
            ui.ctx().set_cursor_icon(CursorIcon::Grab);
        }
    }
    // the drag ended elsewhere (the window lost it): nothing is held
    if dragged.is_some() && !ui.input(|i| i.pointer.any_down() || i.pointer.any_released()) {
        ui.data_mut(|d| d.remove_temp::<&'static str>(drag_id));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput};
    use pcm_core::grid::{parse, store, usual};

    /// The settings' tiles in a window of their own, driven by a made-up mouse.
    struct Window {
        ctx: egui::Context,
        cards: Vec<Card>,
        time: f64,
    }

    impl Window {
        fn new(cards: Vec<Card>) -> Window {
            let ctx = egui::Context::default();
            ctx.set_fonts(crate::dashboard::fonts());
            let mut w = Window { ctx, cards, time: 0.0 };
            w.frame(vec![]);
            w.frame(vec![]);
            w
        }

        fn frame(&mut self, events: Vec<Event>) {
            self.time += 0.1;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 500.0))),
                time: Some(self.time),
                events,
                ..RawInput::default()
            };
            let cards = self.cards.clone();
            let mut new = None;
            let mut shown = self.ctx.run_ui(input, |ui| new = editor(ui, &cards, false, None));
            shown.textures_delta.clear(); // nothing is drawn here
            if let Some(new) = new {
                self.cards = new;
            }
        }

        fn button(&mut self, at: Pos2, pressed: bool) {
            let button = PointerButton::Primary;
            self.frame(vec![Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE }]);
        }

        fn go(&mut self, path: &[Pos2]) {
            self.frame(vec![Event::PointerMoved(path[0])]);
            self.button(path[0], true);
            for p in &path[1..] {
                self.frame(vec![Event::PointerMoved(*p)]);
            }
            self.button(path[path.len() - 1], false);
            self.frame(vec![]);
        }

        fn tile(&self, i: usize) -> Rect {
            rects(&self.cards, false, 400.0).0[i].0
        }
    }

    #[test]
    fn dragged_and_clicked() {
        let mut w = Window::new(usual());
        // the memory over the processor
        let (a, b) = (w.tile(2).center(), w.tile(0).center());
        w.go(&[a, a - vec2(0.0, 20.0), b]);
        assert_eq!(store(&w.cards), ["ram", "cpu", "gpu", "disks"]);
        // put back where it was: nothing changes
        let a = w.tile(1).center();
        w.go(&[a, a + vec2(0.0, 60.0), a]);
        assert_eq!(store(&w.cards), ["ram", "cpu", "gpu", "disks"]);
        // the size of the first: a row, then large; of the second: half
        let size = |r: Rect| pos2(r.right() - 48.0, r.center().y);
        w.go(&[size(w.tile(0))]);
        assert_eq!(store(&w.cards)[0], "ram:large");
        w.go(&[size(w.tile(1))]);
        w.go(&[size(w.tile(1))]);
        assert_eq!(store(&w.cards), ["ram:large", "cpu:half", "gpu", "disks"]);
        // out of the widget, down to the last one, which stays
        for _ in 0..5 {
            let r = w.tile(0);
            w.go(&[pos2(r.right() - 20.0, r.center().y)]);
        }
        assert_eq!(store(&w.cards), ["disks"]);
    }

    #[test]
    fn tiles_as_the_widget_has_them() {
        let cards = parse(&["cpu:large", "gpu:half", "ram:half", "fans:half"].map(String::from));
        let (r, h) = rects(&cards, false, 408.0);
        let at: Vec<_> = r.iter().map(|(r, _)| (r.left(), r.top(), r.width())).collect();
        assert_eq!(at, [(0.0, 0.0, 408.0), (0.0, 74.0, 200.0), (208.0, 74.0, 200.0), (0.0, 126.0, 408.0)]);
        assert_eq!(h, 170.0);
        assert_eq!(moved(&cards, 3, 0)[0].key, "fans");
        assert_eq!(moved(&cards, 0, 9), cards);
        // a half alone: large at once; with nothing to draw big, a row
        let size = |c: &Card, shown| next_size(c, shown, false).sized(false);
        assert_eq!((size(&cards[1], Size::Row), size(&cards[1], Size::Half)), (Size::Large, Size::Row));
        assert_eq!(size(&cards[3], Size::Row), Size::Row);
    }
}
