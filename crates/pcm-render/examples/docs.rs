//! The pictures of the README and the website, in one language:
//! `cargo run -p pcm-render --example docs -- OUT_DIR [en|ru|uk|de]`
//! (the PC Monitor window's pages come from `PC-Monitor.exe --dashboard
//! --offscreen --screenshot`).

use pcm_core::grid;
use pcm_render::canvas::{Align, Canvas, part};
use pcm_render::format::{dec, set_language, tr, trf};
use pcm_render::month::{month_card, sample_month};
use pcm_render::overlay::{Look, preview, sample_game};
use pcm_render::text::{Fonts, Style};
use pcm_render::theme::{DARK_INK, LIGHT_INK, Theme};
use pcm_render::widget::{Renderer, View, WidgetLook, hover_card_with, sample_data, tray_icon_filled};
use tiny_skia::{Color, Pixmap, PixmapPaint, Transform};

const BG: (u8, u8, u8) = (17, 20, 27);
const GAP: u32 = 24;

/// The pictures side by side (top-aligned) on the page background.
fn row(pics: &[Pixmap], scale: f32) -> Pixmap {
    let gap = (GAP as f32 * scale) as u32;
    let w = pics.iter().map(|p| p.width() + gap).sum::<u32>() + gap;
    let h = pics.iter().map(|p| p.height()).max().unwrap() + 2 * gap;
    let mut sheet = Pixmap::new(w, h).unwrap();
    sheet.fill(Color::from_rgba8(BG.0, BG.1, BG.2, 255));
    let mut x = gap;
    for p in pics {
        sheet.draw_pixmap(
            x as i32,
            gap as i32,
            p.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
        x += p.width() + gap;
    }
    sheet
}

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    set_language(&std::env::args().nth(2).unwrap_or_else(|| "en".into()));
    let s = 1.5; // sharp on high-DPI screens
    let mut fonts = Fonts::system();
    let save = |pm: &Pixmap, name: &str| {
        let path = format!("{out}/{name}.png");
        pm.save_png(&path).expect("png");
        println!("{path}: {}x{}", pm.width(), pm.height());
    };

    // the widget: cards dark and light, and compact
    let d = sample_data();
    let mut r = Renderer::new(&mut fonts);
    let cards = View { look: WidgetLook::Cards, ..View::default() };
    // the website's top: one widget, twice the size (shown at half)
    save(&r.render(&d, &View { scale: 2.0, ..cards.clone() }).expect("render").pm, "widget-2x");
    let mut shot = |v: View| r.render(&d, &View { scale: s, ..v }).expect("render").pm;
    let dark = shot(cards.clone());
    let light = shot(View { light: true, ..cards.clone() });
    let compact = shot(View { compact: true, ..cards.clone() });
    save(&row(&[dark, light, compact], s), "widget");
    // the gauges look, dark and light
    let gauges = View { look: WidgetLook::Gauges, ..View::default() };
    let gd = shot(gauges.clone());
    let gl = shot(View { light: true, ..gauges });
    save(&row(&[gd, gl], s), "widget-gauges");
    // cards of one's own: order, sizes, the ones to add
    let own = ["cpu:large", "gpu:half", "ram:half", "cores", "net_graph:half", "battery:half", "fans"];
    let big = ["gpu", "cpu", "temps", "ram", "net_graph:row"];
    let real = pcm_render::widget::Data {
        cores: [22.0, 48.0, 13.0, 71.0, 35.0, 9.0, 54.0, 18.0, 41.0, 27.0, 12.0, 33.0].into(),
        net_down: 1.9 * 1048576.0,
        ..d.clone()
    };
    let mut made = |cards: &[&str], v: View| {
        let cards = grid::parse(&cards.iter().map(|c| c.to_string()).collect::<Vec<_>>());
        r.render(&real, &View { scale: s, cards, ..v }).expect("render").pm
    };
    let pics = [
        made(&own, cards.clone()),
        made(&big, View { look: WidgetLook::Gauges, ..View::default() }),
        made(&["ram", "disks", "ssd", "uptime"], View { light: true, ..cards.clone() }),
    ];
    save(&row(&pics, s), "widget-grid");

    // the FPS panel over a game: the card and the one-line look
    let sc = Theme::Heat.scale();
    let info = sample_game();
    let card = preview(&mut fonts, s, 100, &sc, &info, Look::Card, 0.85, "tl").unwrap();
    let line = preview(&mut fonts, s, 100, &sc, &info, Look::Line, 0.5, "br").unwrap();
    save(&row(&[card, line], s), "fps");

    // the month as a picture to share, with made-up icons
    let month = sample_month();
    let icon = |program: &str| {
        let (fill, letter) = match program {
            "civilizationvi" => ((196, 148, 58), "C"),
            "terraria" => ((86, 160, 84), "T"),
            _ => ((92, 108, 190), "S"),
        };
        let mut c = Canvas::new(32, 32, 1.0)?;
        c.rrect(0.0, 0.0, 32.0, 32.0, 7.0, fill);
        let letter = [part(letter, Style::SemiBold, 21.0, (255, 255, 255))];
        c.rich(&mut Fonts::system(), 16.0, 23.5, &letter, Align::Center);
        Some(c.pm)
    };
    let pc =
        format!("Ryzen 5 5500U  ·  AMD Radeon Graphics  ·  {}", trf("ОЗУ {v} ГБ", &[("v", "22".into())]));
    save(&month_card(&mut fonts, 2.0, &sc, &month, &pc, icon).expect("month"), "month");

    // the tray: icons and the card shown when the mouse is over one
    let mut pics = Vec::new();
    for light in [false, true] {
        let sc = if light { Theme::Heat.scale_dark().on_light() } else { Theme::Heat.scale_dark() };
        let text = if light { LIGHT_INK.text } else { DARK_INK.text };
        let rows = vec![
            (tr("Нагрузка"), "12%".to_string(), sc.at(0.12)),
            (tr("Температура"), "42°C".to_string(), sc.heat(42.0)),
            (tr("Частота"), trf("{v} ГГц", &[("v", dec("3.84".to_string()))]), text),
            (tr("Больше всего"), format!("chrome · {}%", dec("1.6".to_string())), text),
        ];
        pics.push(
            hover_card_with(
                &mut fonts,
                s,
                &tr("Процессор"),
                &rows,
                &tr("Клик — открыть PC Monitor"),
                light,
                Some((&d.cpu_hist, sc.at(0.37))),
            )
            .unwrap(),
        );
    }
    let sc = Theme::Heat.scale_dark();
    let size = (32.0 * s) as u32;
    let mut icons = Pixmap::new(4 * (size + 8), size).unwrap();
    for (i, (t, v)) in [("12", 0.12), ("42", 0.42), ("97", 0.97), ("66°", 0.55)].iter().enumerate() {
        let icon = tray_icon_filled(&mut fonts, size, t, sc.at(*v)).unwrap();
        icons.draw_pixmap(
            (i as u32 * (size + 8)) as i32,
            0,
            icon.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    }
    pics.push(icons);
    save(&row(&pics, s), "tray");

    // the four palettes (the compact cards look) and the taskbar panel
    let mut r = Renderer::new(&mut fonts);
    // the processor's name as a real one reads (the sample's is a placeholder)
    let d = pcm_render::widget::Data { cpu_name: "Ryzen 5 5500U".into(), ..d.clone() };
    for (name, theme) in [
        ("theme-heat", Theme::Heat),
        ("theme-neon", Theme::Neon),
        ("theme-ice", Theme::Ice),
        ("theme-custom", Theme::Custom((90, 120, 255), (255, 80, 160))),
    ] {
        let pm =
            r.render(&d, &View { scale: 2.0, compact: true, theme, ..View::default() }).expect("render").pm;
        save(&pm, name);
    }
    let bar =
        pcm_render::widget::taskbar_panel(&mut fonts, 2.0, &d, &Theme::Heat, false, 80, None).expect("panel");
    save(&bar, "taskbar");
}
