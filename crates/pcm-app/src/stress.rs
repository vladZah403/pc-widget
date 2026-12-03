//! "Проверка охлаждения": a stress test of a few minutes that watches the
//! temperatures and the processor's clock under full load. Careful by
//! design, since it runs on people's own (often laptop) hardware:
//!
//! - at most 5 minutes; the load threads stop themselves STOP_GRACE after
//!   that even if the window hangs, and run below normal priority, so the
//!   PC stays usable;
//! - it doesn't start without the processor's temperature, on battery, or
//!   with the processor already near the limit;
//! - it stops by itself at the user's temperature limit (Settings →
//!   alerts, 70–95 °C), when the processor holds its clock back from heat
//!   for HEAT_HOLD, when the charger is pulled, when a temperature or the
//!   widget's readings go missing, and when the window closes;
//! - the graphics card is loaded only when its temperature is watched (an
//!   integrated one shares the processor's), and only by small draws that
//!   adapt to stay ~25 ms, far from Windows' 2 s driver reset.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use eframe::glow::{self, HasContext};
use pcm_core::throttle::{self, Cause};
use pcm_render::widget::Data;

/// The test's lengths offered, minutes.
pub const LENGTHS: [u32; 3] = [1, 3, 5];
/// The stop temperature: the alert limit, but within these.
pub const STOP_MIN: f32 = 70.0;
pub const STOP_MAX: f32 = 95.0;
/// It won't start this close to the stop temperature (°C).
const COOL_MARGIN: f32 = 10.0;
/// Heat throttling this long stops it (s).
const HEAT_HOLD: f32 = 5.0;
/// Readings this old (or a temperature missing this long) stop it (s).
const STALE: f32 = 6.0;
/// The load threads give up by themselves this long after the end.
const STOP_GRACE: Duration = Duration::from_secs(15);

/// Why the test ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum End {
    /// It ran its time.
    Done,
    /// "Стоп".
    Stopped,
    /// A temperature reached the stop limit (the graphics card's if `gpu`).
    Hot { gpu: bool, t: f32 },
    /// The processor held its clock back from heat.
    Throttled,
    /// The laptop went on battery.
    Unplugged,
    /// A temperature stopped coming.
    NoSensor,
    /// The widget's readings stopped coming.
    NoData,
}

/// One second of the test.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Point {
    pub t: f32,
    pub cpu_t: Option<f32>,
    pub gpu_t: Option<f32>,
    pub clock: Option<f32>,
    pub load: f32,
    /// Held back (by heat or by a power budget).
    pub limited: bool,
}

/// A test, running or over.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub points: Vec<Point>,
    /// None while it runs.
    pub end: Option<End>,
    pub stop_at: f32,
    pub gpu: bool,
    pub length_s: f32,
    pub elapsed_s: f32,
}

impl Report {
    pub fn cpu_max(&self) -> Option<f32> {
        self.points.iter().filter_map(|p| p.cpu_t).reduce(f32::max)
    }
    pub fn gpu_max(&self) -> Option<f32> {
        self.points.iter().filter_map(|p| p.gpu_t).reduce(f32::max)
    }
    /// The clock before the load and its average over the last half of the test.
    pub fn clocks(&self) -> (Option<f32>, Option<f32>) {
        let first = self.points.first().and_then(|p| p.clock);
        let half = self.points.len() / 2;
        let late: Vec<f32> = self.points[half..].iter().filter_map(|p| p.clock).collect();
        let avg = (!late.is_empty()).then(|| late.iter().sum::<f32>() / late.len() as f32);
        (first, avg)
    }
    /// Seconds the processor was held back.
    pub fn limited_s(&self) -> usize {
        self.points.iter().filter(|p| p.limited).count()
    }
}

struct Run {
    stop: Arc<AtomicBool>,
    started: Instant,
    report: Report,
    last_point: Option<Instant>,
    /// The widget's uptime reading and when it last changed.
    fresh: Option<(u64, Instant)>,
    heat_since: Option<Instant>,
    no_temp_since: Option<Instant>,
}

struct State {
    run: Option<Run>,
    last: Option<Report>,
}

static STATE: Mutex<State> = Mutex::new(State { run: None, last: None });
/// The widget's latest readings while a test runs (the feed thread puts
/// them here; the watch thread reads them, minimized window or not).
static LATEST: Mutex<Option<Data>> = Mutex::new(None);

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The stop temperature for the alert limit.
pub fn stop_at(alert_temp: u32) -> f32 {
    (alert_temp as f32).clamp(STOP_MIN, STOP_MAX)
}

/// Does the graphics card have its own temperature to watch? (An integrated
/// one is the processor's chip: its temperature is watched already.)
pub fn gpu_watched(d: &Data) -> bool {
    d.gpu_shared || d.temp_gpu.is_some()
}

/// Why the test can't start now (None: it can).
pub fn why_not(d: &Data, stop_at: f32) -> Option<String> {
    use pcm_render::format::{tr, trf};
    if d.battery.is_some_and(|(_, plugged)| !plugged) {
        return Some(tr("Подключи зарядку: на батарее тест не запускается"));
    }
    let Some(t) = d.temp_cpu else {
        return Some(tr("Нет температуры процессора: без неё тест не запускается"));
    };
    if t >= stop_at - COOL_MARGIN || d.temp_gpu.is_some_and(|g| g >= stop_at - COOL_MARGIN) {
        return Some(trf(
            "Процессор или видеокарта уже горячие ({t}°C): дай им остыть",
            &[("t", format!("{t:.0}"))],
        ));
    }
    None
}

/// Start the load: every logical processor, and the graphics card if `gpu`.
pub fn start(minutes: u32, gpu: bool, stop_at: f32) {
    let mut s = state();
    if s.run.is_some() {
        return;
    }
    let length = Duration::from_secs(u64::from(minutes.clamp(1, 5)) * 60);
    let stop = Arc::new(AtomicBool::new(false));
    let deadline = Instant::now() + length + STOP_GRACE;
    let n = std::thread::available_parallelism().map_or(4, |n| n.get());
    for i in 0..n {
        let stop = stop.clone();
        let _ = std::thread::Builder::new().name(format!("stress {i}")).spawn(move || burn(&stop, deadline));
    }
    *LATEST.lock().unwrap_or_else(|e| e.into_inner()) = None;
    // the stop checks run on their own thread: a minimized or busy window
    // doesn't paint, but the test must still stop in time
    let _ = std::thread::Builder::new().name("stress watch".into()).spawn(|| {
        loop {
            std::thread::sleep(Duration::from_millis(500));
            if running().is_none() {
                break;
            }
            let d = LATEST.lock().unwrap_or_else(|e| e.into_inner()).clone();
            tick(d.as_ref());
        }
    });
    s.run = Some(Run {
        stop,
        started: Instant::now(),
        report: Report {
            points: Vec::new(),
            end: None,
            stop_at,
            gpu,
            length_s: length.as_secs_f32(),
            elapsed_s: 0.0,
        },
        last_point: None,
        fresh: None,
        heat_since: None,
        no_temp_since: None,
    });
}

/// Stop it (the load threads end within a few milliseconds).
pub fn stop(end: End) {
    let mut s = state();
    if let Some(mut run) = s.run.take() {
        run.stop.store(true, Ordering::Relaxed);
        run.report.end = Some(end);
        run.report.elapsed_s = run.started.elapsed().as_secs_f32();
        s.last = Some(run.report);
    }
}

/// The test running (elapsed, length in s), for the top bar's "Стоп".
pub fn running() -> Option<(f32, f32)> {
    state().run.as_ref().map(|r| (r.started.elapsed().as_secs_f32(), r.report.length_s))
}

/// The running test, else the last one.
pub fn report() -> Option<Report> {
    let s = state();
    match &s.run {
        Some(r) => Some(Report { elapsed_s: r.started.elapsed().as_secs_f32(), ..r.report.clone() }),
        None => s.last.clone(),
    }
}

/// The widget's newest readings (from the feed thread), kept while a test runs.
pub fn feed(d: &Data) {
    if running().is_some() {
        *LATEST.lock().unwrap_or_else(|e| e.into_inner()) = Some(d.clone());
    }
}

/// Twice a second on the watch thread: a point a second and the stop checks.
fn tick(d: Option<&Data>) {
    let end = {
        let mut s = state();
        let Some(run) = s.run.as_mut() else { return };
        let now = Instant::now();
        let elapsed = (now - run.started).as_secs_f32();
        check(run, d, now, elapsed)
    };
    if let Some(end) = end {
        stop(end);
    }
}

fn check(run: &mut Run, d: Option<&Data>, now: Instant, elapsed: f32) -> Option<End> {
    if elapsed >= run.report.length_s {
        return Some(End::Done);
    }
    // the widget's readings must keep coming (its uptime moves every second)
    let uptime = d.map(|d| d.uptime_s);
    match (&run.fresh, uptime) {
        (Some((u, _)), Some(n)) if *u == n => {}
        (_, Some(n)) => run.fresh = Some((n, now)),
        _ => {}
    }
    let since = run.fresh.map_or(run.started, |(_, at)| at);
    if (now - since).as_secs_f32() > STALE {
        return Some(End::NoData);
    }
    let d = d?;
    // the second's point first: a stop shows what stopped it
    let held = throttle::check(d.cpu_limit, d.temp_cpu, Some(d.cpu));
    if run.last_point.is_none_or(|at| now - at >= Duration::from_secs(1)) {
        run.last_point = Some(now);
        run.report.points.push(Point {
            t: elapsed,
            cpu_t: d.temp_cpu,
            gpu_t: if d.gpu_shared { None } else { d.temp_gpu },
            clock: d.cpu_clock_ghz,
            load: d.cpu,
            limited: held.is_some(),
        });
    }
    if d.battery.is_some_and(|(_, plugged)| !plugged) {
        return Some(End::Unplugged);
    }
    let stop_at = run.report.stop_at;
    match d.temp_cpu {
        Some(t) if t >= stop_at => return Some(End::Hot { gpu: false, t }),
        Some(_) => run.no_temp_since = None,
        None => {
            let since = *run.no_temp_since.get_or_insert(now);
            if (now - since).as_secs_f32() > STALE {
                return Some(End::NoSensor);
            }
        }
    }
    if let Some(t) = d.temp_gpu.filter(|t| *t >= stop_at) {
        return Some(End::Hot { gpu: true, t });
    }
    if held.is_some_and(|h| h.cause == Cause::Heat) {
        let since = *run.heat_since.get_or_insert(now);
        if (now - since).as_secs_f32() >= HEAT_HOLD {
            return Some(End::Throttled);
        }
    } else {
        run.heat_since = None;
    }
    None
}

/// A load thread: floating-point work in short rounds, below normal priority.
fn burn(stop: &AtomicBool, deadline: Instant) {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
    };
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
    let mut x = [0.5f64; 64];
    for (i, v) in x.iter_mut().enumerate() {
        *v += i as f64 * 0.01;
    }
    while !stop.load(Ordering::Relaxed) && Instant::now() < deadline {
        for _ in 0..2_000 {
            for v in x.iter_mut() {
                *v = (*v * 1.000_001 + 0.25).sqrt().sin().abs() + 0.5;
            }
        }
        std::hint::black_box(&x);
    }
}

// ---- the graphics card ------------------------------------------------------------------

/// The shader and how much it does per pixel, kept between frames.
struct Gpu {
    program: glow::Program,
    vao: glow::VertexArray,
    iters: i32,
    started: Instant,
}

/// Unavailable after a failed setup (old OpenGL).
static GPU_FAILED: AtomicBool = AtomicBool::new(false);
static GPU: Mutex<Option<Gpu>> = Mutex::new(None);

const VERTEX: &str = r#"#version 330 core
const vec2 verts[4] = vec2[4](vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(-1.0, 1.0), vec2(1.0, 1.0));
out vec2 v_uv;
void main() {
    v_uv = verts[gl_VertexID] * 0.5 + 0.5;
    gl_Position = vec4(verts[gl_VertexID], 0.0, 1.0);
}
"#;

const FRAGMENT: &str = r#"#version 330 core
uniform float u_time;
uniform int u_iters;
uniform vec3 u_low;
uniform vec3 u_high;
in vec2 v_uv;
out vec4 out_color;
void main() {
    // the work: a chaotic map per pixel, u_iters steps (its sum feeds the
    // colour a little, so the driver can't leave it out)
    vec2 q = v_uv * vec2(6.0, 2.0);
    float a = 0.0;
    for (int i = 0; i < u_iters; i++) {
        q = vec2(sin(q.y * 1.31 + u_time * 0.2), cos(q.x * 1.17 - u_time * 0.15)) * 1.7;
        a += q.x * q.y;
    }
    // the look: slow plasma waves
    float w = sin(v_uv.x * 9.0 + u_time * 0.8) + sin(v_uv.y * 5.0 - u_time * 0.6)
        + sin((v_uv.x + v_uv.y) * 7.0 + u_time * 0.4);
    float v = 0.5 + 0.5 * sin(w + a * 1e-5);
    out_color = vec4(mix(u_low, u_high, v * v), 1.0);
}
"#;

unsafe fn setup(gl: &glow::Context) -> Option<Gpu> {
    unsafe {
        let program = gl.create_program().ok()?;
        let mut shaders = Vec::new();
        for (kind, src) in [(glow::VERTEX_SHADER, VERTEX), (glow::FRAGMENT_SHADER, FRAGMENT)] {
            let s = gl.create_shader(kind).ok()?;
            gl.shader_source(s, src);
            gl.compile_shader(s);
            if !gl.get_shader_compile_status(s) {
                gl.delete_shader(s);
                gl.delete_program(program);
                return None;
            }
            gl.attach_shader(program, s);
            shaders.push(s);
        }
        gl.link_program(program);
        for s in shaders {
            gl.detach_shader(program, s);
            gl.delete_shader(s);
        }
        if !gl.get_program_link_status(program) {
            gl.delete_program(program);
            return None;
        }
        let vao = gl.create_vertex_array().ok()?;
        Some(Gpu { program, vao, iters: 16, started: Instant::now() })
    }
}

/// Draw the load into `rect` (a moving pattern): a paint callback for the
/// card, while the test runs with the graphics card.
pub fn gpu_load(rect: egui::Rect, low: egui::Color32, high: egui::Color32) -> Option<egui::PaintCallback> {
    if GPU_FAILED.load(Ordering::Relaxed) {
        return None;
    }
    let rgb = |c: egui::Color32| [c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0];
    let (low, high) = (rgb(low), rgb(high));
    let cb = eframe::egui_glow::CallbackFn::new(move |_info, painter| {
        let gl = painter.gl();
        let mut slot = GPU.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_none() {
            match unsafe { setup(gl) } {
                Some(g) => *slot = Some(g),
                None => {
                    GPU_FAILED.store(true, Ordering::Relaxed);
                    return;
                }
            }
        }
        let Some(g) = slot.as_mut() else { return };
        // nothing more while the test isn't running (the last frame drawn after "Стоп")
        if running().is_none() {
            return;
        }
        let t0 = Instant::now();
        unsafe {
            gl.use_program(Some(g.program));
            gl.bind_vertex_array(Some(g.vao));
            gl.uniform_1_f32(
                gl.get_uniform_location(g.program, "u_time").as_ref(),
                g.started.elapsed().as_secs_f32(),
            );
            gl.uniform_1_i32(gl.get_uniform_location(g.program, "u_iters").as_ref(), g.iters);
            gl.uniform_3_f32_slice(gl.get_uniform_location(g.program, "u_low").as_ref(), &low);
            gl.uniform_3_f32_slice(gl.get_uniform_location(g.program, "u_high").as_ref(), &high);
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            gl.bind_vertex_array(None);
            gl.finish();
        }
        // keep each frame's work around 25 ms: busy, never near a driver reset
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        g.iters = if ms < 18.0 {
            (g.iters + g.iters / 4 + 1).min(6000)
        } else if ms > 32.0 {
            (g.iters * 3 / 4).max(4)
        } else {
            g.iters
        };
    });
    Some(egui::PaintCallback { rect, callback: Arc::new(cb) })
}

/// The graphics card's load could not be set up here.
pub fn gpu_failed() -> bool {
    GPU_FAILED.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(t: f32) -> Data {
        Data { temp_cpu: Some(t), cpu: 100.0, uptime_s: 1, ..Data::default() }
    }

    fn run(stop_at: f32) -> Run {
        Run {
            stop: Arc::new(AtomicBool::new(false)),
            started: Instant::now(),
            report: Report {
                points: Vec::new(),
                end: None,
                stop_at,
                gpu: false,
                length_s: 60.0,
                elapsed_s: 0.0,
            },
            last_point: None,
            fresh: None,
            heat_since: None,
            no_temp_since: None,
        }
    }

    #[test]
    fn it_stops_by_itself() {
        let now = Instant::now();
        let mut r = run(90.0);
        assert_eq!(check(&mut r, Some(&data(70.0)), now, 1.0), None);
        assert_eq!(r.report.points.len(), 1);
        let later = now + Duration::from_secs(2);
        assert_eq!(check(&mut r, Some(&data(91.0)), later, 2.0), Some(End::Hot { gpu: false, t: 91.0 }));
        assert_eq!(r.report.points.last().and_then(|p| p.cpu_t), Some(91.0), "the hot second is kept");
        let gpu_hot = Data { temp_gpu: Some(90.0), ..data(60.0) };
        assert_eq!(check(&mut run(90.0), Some(&gpu_hot), now, 1.0), Some(End::Hot { gpu: true, t: 90.0 }));
        let unplugged = Data { battery: Some((80.0, false)), ..data(60.0) };
        assert_eq!(check(&mut run(90.0), Some(&unplugged), now, 1.0), Some(End::Unplugged));
        assert_eq!(check(&mut run(90.0), Some(&data(60.0)), now, 60.0), Some(End::Done));
        // heat throttling (Windows' limit down, the chip hot) for HEAT_HOLD
        let mut r = run(95.0);
        let held = Data { cpu_limit: Some(60.0), ..data(88.0) };
        assert_eq!(check(&mut r, Some(&held), now, 1.0), None);
        let later = now + Duration::from_secs(6);
        assert_eq!(
            check(&mut r, Some(&Data { uptime_s: 7, ..held.clone() }), later, 7.0),
            Some(End::Throttled)
        );
        // no temperature, or the readings frozen, for STALE
        let mut r = run(90.0);
        let blind = Data { temp_cpu: None, ..data(0.0) };
        assert_eq!(check(&mut r, Some(&blind), now, 1.0), None);
        assert_eq!(
            check(&mut r, Some(&Data { uptime_s: 8, ..blind }), later + Duration::from_secs(1), 8.0),
            Some(End::NoSensor)
        );
        let mut r = run(90.0);
        assert_eq!(check(&mut r, Some(&data(60.0)), now, 1.0), None);
        assert_eq!(check(&mut r, Some(&data(60.0)), later + Duration::from_secs(1), 8.0), Some(End::NoData));
    }

    #[test]
    fn it_wont_start_unsafely() {
        assert!(why_not(&data(60.0), 90.0).is_none());
        assert!(why_not(&data(82.0), 90.0).is_some(), "too warm already");
        assert!(why_not(&Data { temp_cpu: None, ..data(0.0) }, 90.0).is_some());
        assert!(why_not(&Data { battery: Some((90.0, false)), ..data(50.0) }, 90.0).is_some());
        assert!(why_not(&Data { battery: Some((90.0, true)), ..data(50.0) }, 90.0).is_none());
        assert_eq!((stop_at(105), stop_at(60), stop_at(85)), (95.0, 70.0, 85.0));
    }
}
