//! A made-up 4-minute session with FPS drops of different causes, for the
//! report's "Почему лагало" in screenshots:
//! `cargo run -p pcm-core --example lag_demo -- OUT.pcms`

use pcm_core::session::{Sample, Session, SessionInfo, VERSION, fill_fps, frame_times, summarize};

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "lag-demo.pcms".into());
    // (from, to, FPS) of the drops: a virus scan, heat, the drive, a ping spike, the game itself
    let drops = [
        (40.0, 42.0, 38.0),
        (95.0, 97.0, 52.0),
        (150.0, 151.0, 45.0),
        (185.0, 186.0, 61.0),
        (215.0, 216.0, 40.0),
    ];
    let fps_at = |t: f64| drops.iter().find(|(a, b, _)| t >= *a && t < *b + 1.0).map_or(118.0, |d| d.2);
    let mut times = Vec::new();
    let mut t = 0.0f64;
    let mut i = 0u64;
    while t < 240.0 {
        let jitter = ((i * 7919) % 13) as f64 * 0.00005;
        t += 1.0 / fps_at(t) + jitter;
        times.push(t);
        i += 1;
    }
    let mut samples: Vec<Sample> = (1..=240)
        .map(|s| {
            let f = s as f32;
            let within = |a: f32, b: f32| (a..=b + 1.0).contains(&f);
            Sample {
                t: f,
                cpu: Some(if within(40.0, 42.0) { 88.0 } else { 46.0 }),
                gpu: Some(84.0),
                cpu_t: Some(if within(95.0, 97.0) { 93.0 } else { 74.0 }),
                gpu_t: Some(66.0),
                ram: Some(61.0),
                limit: within(95.0, 97.0).then_some(71.0),
                rival: Some(if within(40.0, 42.0) {
                    ("msmpeng".into(), 43.0)
                } else {
                    ("discord".into(), 2.0)
                }),
                disk: Some(if within(150.0, 151.0) { 210.0 } else { 4.0 }),
                net: Some(0.3),
                ping: Some(if within(185.0, 186.0) { 310 } else { 42 }),
                ..Sample::default()
            }
        })
        .collect();
    fill_fps(&mut samples, &times);
    let frame_ms = frame_times(&times);
    let summary = summarize(&frame_ms, &samples);
    let s = Session {
        info: SessionInfo {
            version: VERSION,
            game: "stalzonew".into(),
            title: "STALCRAFT: X".into(),
            started: "2026-12-03 19:30:00".into(),
            duration_s: 240.0,
            source: "dxgi".into(),
            width: 1920,
            height: 1080,
            refresh_hz: 144,
            cpu: "AMD Ryzen 5 5500U with Radeon Graphics".into(),
            gpu: "AMD Radeon(TM) Graphics".into(),
            ram_gb: 15.3,
            windows: "build 19045".into(),
            summary,
            samples,
        },
        frame_ms,
    };
    s.save(std::path::Path::new(&out)).expect("save");
    println!("{out}");
}
