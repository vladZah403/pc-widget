//! What drawing the widget costs, whole and per card (each left out in
//! turn): `cargo run --release -p pcm-render --example cost`.

use std::time::Instant;

use pcm_core::grid::{CARDS, Card};
use pcm_render::text::Fonts;
use pcm_render::widget::{Renderer, View, sample_data};

fn time(fonts: &mut Fonts, view: &View) -> f64 {
    let d = sample_data();
    let mut r = Renderer::new(fonts);
    r.render(&d, view);
    let n = 50;
    let t = Instant::now();
    for _ in 0..n {
        r.render(&d, view);
    }
    t.elapsed().as_secs_f64() * 1000.0 / n as f64
}

fn main() {
    let mut fonts = Fonts::system();
    let all = time(&mut fonts, &View::default());
    println!("whole widget: {all:.2} ms");
    let every: Vec<Card> = CARDS.iter().filter_map(|(k, _)| Card::new(k)).collect();
    let all = time(&mut fonts, &View { cards: every.clone(), ..View::default() });
    println!("every card: {all:.2} ms");
    for c in &every {
        let cards = every.iter().copied().filter(|x| x != c).collect();
        let ms = time(&mut fonts, &View { cards, ..View::default() });
        println!("  without {:<10} {ms:.2} ms ({:+.2})", c.key, ms - all);
    }
    let compact = View { compact: true, ..View::default() };
    println!("compact: {:.2} ms", time(&mut fonts, &compact));
}
