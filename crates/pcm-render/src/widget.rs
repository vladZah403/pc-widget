//! The desktop widget, a port of 1.8's `Renderer`: a header, the CPU block,
//! then rows in three groups (resources, sensors, network) and a footer. A
//! narrow widget stacks the groups; a wide one puts them side by side in 2
//! or 3 columns. All sizes are logical px; `View::scale` makes them physical.

use pcm_core::grid::Card;
use serde::{Deserialize, Serialize};
use tiny_skia::Pixmap;

use crate::canvas::{Align, Canvas, Part, part};
use crate::format::*;
use crate::text::{Fonts, Style};
use crate::theme::*;

mod cards_look;
pub use cards_look::{CARDS_W, COMPACT_W, HOVER_W, has_card, hover_card, hover_card_with, tray_icon_filled};

pub const PAD: f32 = 16.0;
pub const RADIUS: f32 = 14.0;
pub const HISTORY_LEN: usize = 60;

/// History subjects a row opens on a click (1.8's HISTORY_ROWS).
pub const SUBJECT_CPU: usize = 0;
pub const SUBJECT_GPU: usize = 1;
pub const SUBJECT_RAM: usize = 2;
pub const SUBJECT_NET: usize = 3;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Drive {
    /// "Samsung SSD 980 PRO 1TB"
    pub model: String,
    pub letters: Vec<String>,
    pub critical: u8,
    pub temp: Option<f32>,
    pub spare: u8,
    pub spare_min: u8,
    pub wear: u8,
    pub written: Option<u64>,
    /// Power-on hours.
    #[serde(default)]
    pub hours: Option<u64>,
}

/// A program in the PC Monitor window's process list.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ProcRow {
    pub name: String,
    /// % of the whole PC.
    pub cpu: f32,
    /// Private bytes of all its processes.
    pub memory: u64,
    /// How many processes it has.
    pub count: u32,
    /// Bytes per second it sends and receives (None: unknown, no admin rights).
    #[serde(default)]
    pub net: Option<f64>,
    /// % of the graphics card, its busiest engine (None: no such counters).
    #[serde(default)]
    pub gpu: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum UpdateState {
    Download(f32),
    Install,
}

/// Everything the widget shows (1.8's `_collect()` dict).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Data {
    pub cpu: f32,
    /// The last minute, oldest first (up to 60).
    pub cpu_hist: Vec<f32>,
    pub cores: Vec<f32>,
    pub cpu_name: String,
    pub cpu_clock_ghz: Option<f32>,
    /// Windows' "% Performance Limit" of the processor (100: not held back).
    pub cpu_limit: Option<f32>,
    pub cpu_power_w: Option<f32>,
    pub ram_pct: f32,
    pub ram_used: u64,
    pub ram_total: u64,
    /// (name "C:", used, total, percent)
    pub disks: Vec<(String, u64, u64, f32)>,
    pub io_read: f64,
    pub io_write: f64,
    pub net_down: f64,
    pub net_up: f64,
    pub net_hist: Vec<(f64, f64)>,
    /// (percent, plugged in)
    pub battery: Option<(f32, bool)>,
    pub battery_left: Option<u32>,
    pub battery_wear: Option<f32>,
    pub battery_full: Option<f32>,
    pub battery_design: Option<f32>,
    pub battery_rate: Option<f32>,
    pub uptime_s: u64,
    pub temp_cpu: Option<f32>,
    pub temp_cpu_approx: bool,
    pub temp_gpu: Option<f32>,
    /// Each temperature's [min, average, max] since PC Monitor started:
    /// "cpu", "gpu" and the drives by letter ("C:").
    #[serde(default)]
    pub temp_stats: Vec<(String, [f32; 3])>,
    /// Integrated graphics without a sensor: shows the CPU's temperature "≈".
    pub gpu_shared: bool,
    pub temp_ssd: Option<f32>,
    pub gpu_load: Option<f32>,
    pub gpu_name: Option<String>,
    /// That GPU's video memory (MB) and clock (MHz), for the FPS panel.
    pub vram_used_mb: Option<f32>,
    pub vram_total_mb: Option<f32>,
    pub gpu_clock: Option<f32>,
    pub drives: Vec<Drive>,
    pub fans: Vec<f32>,
    /// A temperature source answers (1.8's lhm_online).
    pub sensors_online: bool,
    pub sensor_hint: Option<String>,
    pub ping: Option<u32>,
    pub ping_ready: bool,
    pub ping_host: String,
    /// The process list, shown after a click on the CPU block.
    pub procs: Option<Vec<(String, f32, u64)>>,
    /// A program whose × was clicked once (the next click closes it).
    pub procs_armed: Option<String>,
    /// Every program (busiest first), while the window's process tab is open.
    pub procs_all: Option<Vec<ProcRow>>,
    /// Programs that can't be closed from the list.
    pub keep_running: Vec<String>,
    pub update: Option<String>,
    pub update_state: Option<UpdateState>,
    pub update_auto: bool,
    // --- for the PC Monitor window (the widget doesn't draw these) ---
    /// Physical cores.
    pub cpu_cores: Option<u32>,
    /// The GPU's load over the last minute, oldest first (up to 60).
    pub gpu_hist: Vec<f32>,
    /// Memory in use (%) and disk reads + writes (bytes/s) over the last minute.
    pub ram_hist: Vec<f32>,
    pub io_hist: Vec<f32>,
    /// RAM from SMBIOS: "DDR4", MT/s, each stick's size in bytes.
    pub mem_kind: Option<String>,
    pub mem_speed: Option<u32>,
    pub mem_sticks: Vec<u64>,
    /// The main adapter's IPv4 address.
    pub net_ip: Option<String>,
    /// The connection to the router: Wi-Fi's signal, speed, pings.
    #[serde(default)]
    pub link: Option<pcm_core::link::Link>,
    /// A program that only takes memory for hours, for five minutes after it's found.
    #[serde(default)]
    pub leak: Option<pcm_core::leak::Leak>,
    /// Processes running (while the window asks for the process list).
    pub proc_count: Option<u32>,
    /// The fans' names, as `fans`.
    pub fan_names: Vec<String>,
    /// "Windows 11 Pro"
    pub windows: String,
    pub pawnio: bool,
    /// PC Monitor's own CPU (% of the PC) and private memory.
    pub own_cpu: Option<f32>,
    pub own_mem: Option<u64>,
    /// While a game is recorded: the busiest other program and its share
    /// of the processor (%).
    pub rival: Option<(String, f32)>,
}

/// How the widget looks: the cards or round gauges (1.8's rows went in 2.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WidgetLook {
    #[default]
    Cards,
    /// Four round gauges in a grid (NZXT CAM's way), the card look's header and footer.
    Gauges,
}

impl WidgetLook {
    /// "cards" / "gauges" (the settings' names); anything else, 1.8's
    /// "classic" too, is the cards.
    pub fn from_name(name: &str) -> WidgetLook {
        match name {
            "gauges" => WidgetLook::Gauges,
            _ => WidgetLook::Cards,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub look: WidgetLook,
    /// Light colours.
    pub light: bool,
    /// The mouse is over "›" (the cards look's way to the PC Monitor window).
    pub open_hover: bool,
    pub theme: Theme,
    pub scale: f32,
    pub compact: bool,
    /// The cards in their order (Config::cards()).
    pub cards: Vec<Card>,
    /// Of the line under them, switched off: "net", "ping".
    pub hidden: Vec<String>,
    pub pinned: bool,
    pub pin_hover: bool,
    pub close_hover: bool,
    pub close_armed: bool,
    pub hover_row: Option<usize>,
}

impl Default for View {
    fn default() -> Self {
        View {
            look: WidgetLook::Cards,
            light: false,
            open_hover: false,
            theme: Theme::Heat,
            scale: 1.0,
            compact: false,
            cards: pcm_core::grid::usual(),
            hidden: Vec::new(),
            pinned: false,
            pin_hover: false,
            close_hover: false,
            close_armed: false,
            hover_row: None,
        }
    }
}

/// [left, top, right, bottom] in physical px of the frame.
pub type BoxPx = [f32; 4];

/// Where the clickable things are in the frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Boxes {
    pub close: BoxPx,
    /// "›" in the cards look: open the PC Monitor window.
    pub open: BoxPx,
    pub pin: BoxPx,
    /// (history subject, row) for the rows a click opens the history of
    pub rows: Vec<(usize, BoxPx)>,
}

pub struct Frame {
    pub pm: Pixmap,
    pub boxes: Boxes,
}

/// The state of one render: the canvas, the column width, the colours.
struct Ctx<'f> {
    c: Canvas,
    f: &'f mut Fonts,
    /// Width of the column being drawn (the whole widget outside columns).
    w: f32,
    scale: Scale,
    boxes: Boxes,
}

const T: Style = Style::Regular;
const SB: Style = Style::SemiBold;

impl Ctx<'_> {
    fn s(&self) -> f32 {
        self.c.s
    }

    fn bx(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> BoxPx {
        let s = self.s();
        [(x0 + self.c.ox) * s, y0 * s, (x1 + self.c.ox) * s, y1 * s]
    }

    fn pin_icon(&mut self, cx: f32, cy: f32, color: Rgb) {
        // upright push pin, ~10 x 14
        self.c.rrect(cx - 4.0, cy - 7.0, cx + 4.0, cy - 4.6, 1.2, color);
        self.c.polygon(
            &[(cx - 2.4, cy - 4.8), (cx + 2.4, cy - 4.8), (cx + 3.4, cy + 0.6), (cx - 3.4, cy + 0.6)],
            color,
        );
        self.c.rrect(cx - 5.0, cy + 0.4, cx + 5.0, cy + 2.2, 0.8, color);
        self.c.rect(cx - 0.6, cy + 2.0, cx + 0.6, cy + 7.5, color);
    }

    fn close_icon(&mut self, cx: f32, cy: f32, color: Rgb, a: f32, width: f32) {
        self.c.line(&[(cx - a, cy - a), (cx + a, cy + a)], width, color);
        self.c.line(&[(cx - a, cy + a), (cx + a, cy - a)], width, color);
    }
}

/// Draws the widget (the cards or the gauges look; 1.8's classic look
/// went in 2.1).
pub struct Renderer<'a> {
    pub fonts: &'a mut Fonts,
}

impl Renderer<'_> {
    pub fn new(fonts: &mut Fonts) -> Renderer<'_> {
        Renderer { fonts }
    }

    pub fn render(&mut self, data: &Data, view: &View) -> Option<Frame> {
        cards_look::render(self.fonts, data, view)
    }
}

/// Sample data: the same as 1.8's tests (conftest.fake_data), for snapshot
/// tests and previews.
pub fn sample_data() -> Data {
    Data {
        cpu: 37.0,
        cpu_hist: (0..60).map(|i| 30.0 + (i % 25) as f32).collect(),
        cores: vec![5.0, 12.0, 3.0, 97.0, 8.0, 20.0, 1.0, 40.0],
        cpu_name: "Процессор".into(),
        cpu_clock_ghz: Some(3.21),
        cpu_power_w: Some(12.4),
        ram_pct: 64.0,
        ram_used: (14.2 * (1u64 << 30) as f64) as u64,
        ram_total: (22.3 * (1u64 << 30) as f64) as u64,
        disks: vec![("C:".into(), 300 << 30, 476 << 30, 63.0)],
        io_read: 1.2 * 1048576.0,
        io_write: 300.0 * 1024.0,
        net_down: 2.5 * 1048576.0,
        net_up: 120.0 * 1024.0,
        net_hist: (0..60).map(|i| (3e6 * (i % 7) as f64 / 7.0, 4e5 * (i % 5) as f64 / 5.0)).collect(),
        battery: Some((87.0, false)),
        battery_left: Some(2 * 3600 + 15 * 60),
        battery_wear: Some(16.0),
        battery_full: Some(35.3),
        battery_design: Some(42.0),
        battery_rate: Some(8.2),
        uptime_s: 3 * 3600 + 12 * 60,
        temp_cpu: Some(66.0),
        temp_cpu_approx: false,
        temp_gpu: None,
        gpu_shared: true,
        temp_ssd: Some(41.0),
        gpu_load: Some(23.0),
        gpu_name: Some("AMD Radeon Graphics".into()),
        drives: vec![Drive {
            letters: vec!["C:".into()],
            critical: 0,
            temp: Some(32.0),
            spare: 100,
            spare_min: 10,
            wear: 3,
            written: Some(38_900_000_000_000),
            model: "Samsung SSD 980 1TB".into(),
            hours: Some(4100),
        }],
        fans: vec![1450.0, 820.0],
        sensors_online: true,
        sensor_hint: None,
        ping: Some(23),
        ping_ready: true,
        ping_host: "1.1.1.1".into(),
        link: Some(pcm_core::link::Link {
            wifi: true,
            dbm: Some(-58),
            quality: None,
            channel: Some(44),
            mbps: Some(433),
            router_ms: Some(2),
            ping_ms: Some(23),
            asked: true,
        }),
        procs: None,
        procs_armed: None,
        keep_running: vec![],
        update: None,
        update_state: None,
        update_auto: false,
        // the minute the cards look draws beside each ring
        gpu_hist: (0..60).map(|i| 20.0 + 6.0 * ((i as f32) / 4.0).sin()).collect(),
        ram_hist: (0..60).map(|i| 41.0 + ((i as f32) / 9.0).sin()).collect(),
        io_hist: (0..60).map(|i| 4e5 * (1.0 + ((i as f32) / 3.0).cos())).collect(),
        ..Data::default()
    }
}

/// Logical size of the side tab.
pub const TAB_W: f32 = 14.0;
pub const TAB_H: f32 = 60.0;

/// The side tab (1.8's SideTab): rounded on the side away from `edge_right`'s
/// screen edge, flat on it. Beside the widget its arrow points where the
/// widget goes; docked at the screen edge it points back and shows a CPU meter.
pub fn side_tab(
    scale: f32,
    edge_right: bool,
    docked: bool,
    hover: bool,
    cpu: Option<f32>,
    theme: &Theme,
    light: bool,
) -> Option<Pixmap> {
    // light with the cards look's light theme, like the widget it belongs to
    let ink = if light { LIGHT_INK } else { DARK_INK };
    let (pw, ph) = ((TAB_W * scale).round() as u32, (TAB_H * scale).round() as u32);
    let mut c = Canvas::new(pw, ph, scale)?;
    let r = 7.0;
    // the flat side reaches past the image, so only the other side is rounded
    let (x0, x1) = if edge_right { (0.0, TAB_W + r) } else { (-r, TAB_W) };
    c.rrect(x0, 0.0, x1, TAB_H, r, ink.border);
    let bw = 1.0 / scale * scale.round().max(1.0);
    let fill = if hover { lerp(ink.card, ink.text, 0.08) } else { ink.card };
    c.rrect(x0 + bw, bw, x1 - bw, TAB_H - bw, r - bw, fill);
    let to_right = edge_right != docked;
    let dx = if to_right { 1.8 } else { -1.8 };
    let (cx, cy) = (TAB_W / 2.0, if docked { 13.0 } else { TAB_H / 2.0 });
    c.line(
        &[(cx - dx, cy - 4.0), (cx + dx, cy), (cx - dx, cy + 4.0)],
        1.6,
        if hover { ink.text } else { ink.dim },
    );
    if docked && let Some(cpu) = cpu {
        let (top, bottom) = (24.0, TAB_H - 10.0);
        c.rrect(cx - 2.0, top, cx + 2.0, bottom, 2.0, ink.track);
        let fill = 4.0f32.max((bottom - top) * cpu.clamp(0.0, 100.0) / 100.0);
        let sc = if light { theme.scale_dark().on_light() } else { theme.scale_dark() };
        c.rrect(cx - 2.0, bottom - fill, cx + 2.0, bottom, 2.0, sc.at(cpu / 100.0));
    }
    Some(c.pm)
}

/// A tray icon `size` px square: a reading ("37", "64°") in its scale
/// colour on a dark rounded plate, readable on light and dark taskbars.
pub fn tray_icon(fonts: &mut Fonts, size: u32, text: &str, color: Rgb) -> Option<Pixmap> {
    let s = size as f32;
    let mut c = Canvas::new(size, size, 1.0)?;
    c.rrect(0.0, 0.0, s, s, s * 0.22, CARD);
    // the largest size the text fits at (two digits fill the icon)
    let mut px = (s * 0.86).round();
    while px > 6.0 && c.width(fonts, text, Style::SemiBoldCondensed, px) > s * 0.94 {
        px -= 1.0;
    }
    let w = c.width(fonts, text, Style::SemiBoldCondensed, px);
    // digits are ~0.7 em tall: centre them
    let baseline = (s + px * 0.70) / 2.0;
    c.text(fonts, (s - w) / 2.0, baseline, text, Style::SemiBoldCondensed, px, color);
    Some(c.pm)
}

/// Logical width of an alert card.
pub const CARD_W: f32 = 300.0;

/// An alert card (1.8's Toast): a coloured bar, the title, the text wrapped
/// in lines.
pub fn alert_card(fonts: &mut Fonts, scale: f32, title: &str, body: &str, accent: Rgb) -> Option<Pixmap> {
    alert_card_with(fonts, scale, title, body, accent, &[]).map(|(pm, _)| pm)
}

/// An alert card with buttons along its bottom (wrapping when they don't
/// fit): the card and each button's rectangle, physical px (x0, y0, x1, y1).
pub fn alert_card_with(
    fonts: &mut Fonts,
    scale: f32,
    title: &str,
    body: &str,
    accent: Rgb,
    buttons: &[String],
) -> Option<(Pixmap, Vec<[f32; 4]>)> {
    // wrap the text at the card's inner width
    let probe = Canvas::new(1, 1, scale)?;
    let max = CARD_W - 46.0;
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    for word in body.split_whitespace() {
        let trial = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
        if !line.is_empty() && probe.width(fonts, &trial, Style::Regular, 12.0) > max {
            lines.push(std::mem::replace(&mut line, word.to_string()));
        } else {
            line = trial;
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    // the buttons: left to right under the text, a new row when one doesn't fit
    const BTN_H: f32 = 28.0;
    const BTN_ROW: f32 = 34.0;
    let mut placed: Vec<(f32, usize, f32)> = Vec::new();
    let (mut x, mut row) = (30.0f32, 0usize);
    for b in buttons {
        let w = probe.width(fonts, b, Style::SemiBold, 12.0) + 24.0;
        if x > 30.0 && x + w > CARD_W - 16.0 {
            x = 30.0;
            row += 1;
        }
        placed.push((x, row, w));
        x += w + 8.0;
    }
    let text_h = 46.0 + 17.0 * lines.len() as f32;
    let h = if buttons.is_empty() { text_h } else { text_h + 2.0 + (row + 1) as f32 * BTN_ROW + 8.0 };
    let mut c = Canvas::new((CARD_W * scale).round() as u32, (h * scale).round() as u32, scale)?;
    c.rrect(0.0, 0.0, CARD_W, h, 12.0, BORDER);
    let bw = 1.0 / scale * scale.round().max(1.0);
    c.rrect(bw, bw, CARD_W - bw, h - bw, 12.0 - bw, CARD);
    c.rrect(14.0, 16.0, 18.0, h - 16.0, 2.0, accent);
    c.text(fonts, 30.0, 29.0, title, Style::SemiBold, 14.0, TEXT);
    for (i, l) in lines.iter().enumerate() {
        c.text(fonts, 30.0, 48.0 + 17.0 * i as f32, l, Style::Regular, 12.0, DIM);
    }
    let mut rects = Vec::new();
    for (b, (x, row, w)) in buttons.iter().zip(&placed) {
        let y = text_h + 2.0 + *row as f32 * BTN_ROW;
        c.rrect_stroke(*x, y, x + w, y + BTN_H, 8.0, 1.0, BORDER);
        c.text(fonts, x + 12.0, y + 18.5, b, Style::SemiBold, 12.0, TEXT);
        rects.push([x * scale, y * scale, (x + w) * scale, (y + BTN_H) * scale]);
    }
    Some((c.pm, rects))
}

/// The two-line readout on the taskbar (1.8's TaskbarPanel): CPU/RAM load,
/// network speed, ping and, when there are any, CPU/GPU temperatures.
/// `height` = the taskbar's height (physical px); the background stays
/// transparent (alpha 1, so the mouse still reaches the window).
/// `max_width` (physical px, Windows 11's taskbar buttons leave only so
/// much): columns are left out, ping first, then network and load, the
/// temperatures last; None when not even one fits.
pub fn taskbar_panel(
    fonts: &mut Fonts,
    scale: f32,
    d: &Data,
    theme: &Theme,
    light: bool,
    height: u32,
    max_width: Option<u32>,
) -> Option<Pixmap> {
    let sc = theme.scale();
    let probe = Canvas::new(1, 1, scale)?;
    let w = |fonts: &mut Fonts, t: &str, st: Style| probe.width(fonts, t, st, 12.0);
    let speed_w = w(fonts, &fmt_speed(1023.0 * 1024.0), T).max(w(fonts, &fmt_speed(99.9 * 1048576.0), T));
    let col_a = w(fonts, "CPU ", T).max(w(fonts, "RAM ", T)) + w(fonts, "100%", SB);
    let col_b = w(fonts, "↓ ", T) + speed_w;
    let col_c = w(fonts, "CPU ", T).max(w(fonts, "GPU ", T)) + w(fonts, "≈", T) + w(fonts, "100°", SB);
    let col_d = w(fonts, &tr("пинг"), T).max(w(fonts, &trf("{v} мс", &[("v", "999".into())]), SB));
    let gap = 14.0;
    let temps = d.temp_cpu.is_some() || d.temp_gpu.is_some();
    // shown columns, left to right: load, network, ping, temperatures
    let mut show = [true, true, true, temps];
    let widths = [col_a, col_b, col_d, col_c];
    let total = |show: &[bool; 4]| {
        let cols = widths.iter().zip(show).filter(|(_, s)| **s).map(|(w, _)| *w);
        let n = show.iter().filter(|s| **s).count();
        cols.sum::<f32>() + gap * n.saturating_sub(1) as f32 + 2.0
    };
    if let Some(max) = max_width {
        let max = max as f32 / scale;
        for drop in [2, 1, 0, 3] {
            if total(&show) <= max {
                break;
            }
            if show.iter().filter(|s| **s).count() == 1 {
                return None;
            }
            show[drop] = false;
        }
        if total(&show) > max {
            return None;
        }
    }
    let mut xs = [0.0f32; 4];
    let mut x = 0.0;
    for i in 0..4 {
        if show[i] {
            xs[i] = x;
            x += widths[i] + gap;
        }
    }
    let [x_a, x_b, x_d, x_c] = xs;
    let width = total(&show);
    let hl = height as f32 / scale;
    let mut c = Canvas::new((width * scale).ceil() as u32, height, scale)?;
    // almost transparent: clicks still land on the window
    c.pm.fill(tiny_skia::Color::from_rgba8(0, 0, 0, 1));
    let label = if light { (88, 88, 92) } else { (158, 163, 172) };
    let text = if light { (24, 24, 24) } else { (240, 240, 242) };
    let tone = |t: f32| if light { lerp(sc.at(t), (0, 0, 0), 0.4) } else { sc.at(t) };
    // text baselines for two rows centred on the bar
    let off = 8.0f32.min(hl * 0.24);
    let rows = [hl / 2.0 - off + 4.0, hl / 2.0 + off + 4.0];
    let right = |c: &mut Canvas, fonts: &mut Fonts, x: f32, y: f32, parts: &[Part]| {
        c.rich(fonts, x, y, parts, Align::Right)
    };
    if show[0] {
        for (y, name, pct) in [(rows[0], "CPU", d.cpu), (rows[1], "RAM", d.ram_pct)] {
            c.text(fonts, x_a, y, name, T, 12.0, label);
            right(&mut c, fonts, x_a + col_a, y, &[part(format!("{pct:.0}%"), SB, 12.0, tone(pct / 100.0))]);
        }
    }
    if show[1] {
        for (y, arrow, color, speed) in
            [(rows[0], "↓", tone(0.0), d.net_down), (rows[1], "↑", tone(0.75), d.net_up)]
        {
            c.text(fonts, x_b, y, arrow, T, 12.0, color);
            right(&mut c, fonts, x_b + col_b, y, &[part(fmt_speed(speed), T, 12.0, text)]);
        }
    }
    if show[2] {
        right(&mut c, fonts, x_d + col_d, rows[0], &[part(tr("пинг"), T, 12.0, label)]);
        let (value, color) = if !d.ping_ready {
            ("…".to_string(), label)
        } else {
            match d.ping {
                None => (tr("нет"), tone(1.0)),
                Some(ms) => {
                    let t = if ms < 50 {
                        0.05
                    } else if ms < 100 {
                        0.55
                    } else {
                        0.95
                    };
                    (trf("{v} мс", &[("v", ms.to_string())]), tone(t))
                }
            }
        };
        right(&mut c, fonts, x_d + col_d, rows[1], &[part(value, SB, 12.0, color)]);
    }
    if show[3] {
        let shared = d.gpu_shared && d.temp_gpu.is_none() && d.temp_cpu.is_some();
        let gpu = if shared { d.temp_cpu } else { d.temp_gpu };
        for (y, name, t, approx) in
            [(rows[0], "CPU", d.temp_cpu, d.temp_cpu_approx), (rows[1], "GPU", gpu, shared)]
        {
            c.text(fonts, x_c, y, name, T, 12.0, label);
            let parts = match t {
                None => vec![part("—", SB, 12.0, label)],
                Some(t) => {
                    let col = tone((t - 30.0) / 70.0);
                    let mut v = Vec::new();
                    if approx {
                        v.push(part("≈", T, 12.0, col));
                    }
                    v.push(part(format!("{t:.0}°"), SB, 12.0, col));
                    v
                }
            };
            right(&mut c, fonts, x_c + col_c, y, &parts);
        }
    }
    Some(c.pm)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn alert_cards_wrap() {
        let mut fonts = Fonts::system();
        let short = alert_card(&mut fonts, 1.0, "Батарея садится", "Осталось 12%.", (200, 100, 0)).unwrap();
        // buttons make it taller and say where they are
        let names = ["Изменить порог".to_string(), "Не показывать час".to_string()];
        let (with, rects) =
            alert_card_with(&mut fonts, 1.5, "Батарея садится", "Осталось 12%.", (200, 100, 0), &names)
                .unwrap();
        assert_eq!(rects.len(), 2);
        assert!(with.height() > short.height() * 3 / 2, "a row of buttons under the text");
        for r in &rects {
            assert!(r[0] >= 0.0 && r[2] <= with.width() as f32 && r[3] <= with.height() as f32, "{r:?}");
        }
        let long_text = "Свободно 9,8 ГБ (2%). Очисти корзину и «Загрузки» или удали ненужные программы.";
        let long = alert_card(&mut fonts, 1.0, "Мало места на диске C:", long_text, (200, 100, 0)).unwrap();
        assert_eq!(short.width(), 300);
        assert_eq!(short.height(), 63, "one line");
        assert!(long.height() >= 80, "the text wraps: {}", long.height());
    }

    #[test]
    fn taskbar_panel_has_the_bar_height() {
        let mut fonts = Fonts::system();
        let d = sample_data();
        let with = taskbar_panel(&mut fonts, 1.0, &d, &Theme::Heat, true, 40, None).unwrap();
        let without = taskbar_panel(
            &mut fonts,
            1.0,
            &Data { temp_cpu: None, ..d.clone() },
            &Theme::Heat,
            false,
            40,
            None,
        )
        .unwrap();
        assert_eq!(with.height(), 40);
        assert!(with.width() > without.width(), "the temperature column only with temperatures");
    }

    #[test]
    fn taskbar_panel_narrows_to_its_room() {
        let mut fonts = Fonts::system();
        let d = Data { temp_cpu: Some(61.0), ..sample_data() };
        let full = taskbar_panel(&mut fonts, 1.0, &d, &Theme::Heat, false, 48, None).unwrap().width();
        // the room it needs: the same width
        let room = taskbar_panel(&mut fonts, 1.0, &d, &Theme::Heat, false, 48, Some(full)).unwrap();
        assert_eq!(room.width(), full);
        // less room: fewer columns, never wider than the room
        let mut last = full;
        for max in [full - 1, full * 3 / 4, full / 2, full / 4] {
            let Some(pm) = taskbar_panel(&mut fonts, 1.0, &d, &Theme::Heat, false, 48, Some(max)) else {
                break;
            };
            assert!(pm.width() <= max && pm.width() <= last, "{max}: {}", pm.width());
            last = pm.width();
        }
        // the temperatures alone are the last ones
        assert!(last < full / 3);
        // not even them: none
        assert!(taskbar_panel(&mut fonts, 1.0, &d, &Theme::Heat, false, 48, Some(10)).is_none());
        // twice the scale needs twice the room
        assert!(
            taskbar_panel(&mut fonts, 2.0, &d, &Theme::Heat, false, 96, Some(full)).unwrap().width()
                < full * 2
        );
    }

    #[test]
    fn tray_icons_fit() {
        let mut fonts = Fonts::system();
        for size in [16, 20, 24, 32] {
            let pm = tray_icon(&mut fonts, size, "100", (255, 0, 0)).unwrap();
            assert_eq!((pm.width(), pm.height()), (size, size));
        }
    }

    #[test]
    fn renders_and_reports_boxes() {
        let mut fonts = Fonts::system();
        let d = sample_data();
        let mut r = Renderer::new(&mut fonts);
        let f = r.render(&d, &View { scale: 1.5, ..View::default() }).unwrap();
        assert_eq!(f.pm.width(), (CARDS_W * 1.5).round() as u32, "the cards look");
        assert_eq!(f.pm.pixel(0, 0).unwrap().alpha(), 0, "rounded corner");
        assert!(f.boxes.close[2] > f.boxes.close[0] && f.boxes.rows.len() >= 4);
    }
}
