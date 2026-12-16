//! The readers run on one background thread, once a second, and leave a
//! fresh `widget::Data` for the window, which they wake with a message.
//! Slow sources have their own pace: ping every 2 s on its own thread,
//! volumes every 5 s, battery every 5 s, SSD health every 60 s.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pcm_core::drain::Meter;
use pcm_core::leak::Leaks;
use pcm_core::link::{Link, Recent};
use pcm_core::model::{Snapshot, Temp};
use pcm_core::processes::{KEEP_RUNNING, Tracker};
use pcm_core::{merge, sensors};
use pcm_render::format::tr;
use pcm_render::format::{short_cpu_name, short_gpu_name};
use pcm_render::widget::{Data, Drive, HISTORY_LEN, ProcRow};
use pcm_win::*;

use crate::dash_drain;

/// What the window and the collector share.
pub struct Shared {
    pub data: Mutex<Option<Data>>,
    /// The window to wake (an HWND) with WM_APP_DATA.
    pub hwnd: AtomicIsize,
    /// The process list is open: sample processes.
    pub want_procs: AtomicBool,
    /// The PC Monitor window shows its process tab: every program.
    pub want_procs_all: AtomicBool,
    /// The hover card is up: the process list for its "больше всего".
    pub want_top: AtomicBool,
    /// A game is recorded (its PID, 0: none): the busiest other program
    /// each second, for "Почему лагало".
    pub game_pid: AtomicU32,
    pub stop: AtomicBool,
    pub ping_host: Mutex<String>,
    /// The router's address, to tell its delay from the internet's.
    pub gateway: Mutex<Option<String>>,
    /// The program's own PIDs (it and its helper), never offered for closing.
    pub pids: Mutex<Vec<u32>>,
}

/// The battery records are written this often while it's used.
const DRAIN_SAVE_S: u64 = 300;

pub const WM_APP_DATA: u32 = 0x8000 + 2;

impl Shared {
    pub fn new(ping_host: String) -> Arc<Shared> {
        Arc::new(Shared {
            data: Mutex::new(None),
            hwnd: AtomicIsize::new(0),
            want_procs: AtomicBool::new(false),
            want_procs_all: AtomicBool::new(false),
            want_top: AtomicBool::new(false),
            game_pid: AtomicU32::new(0),
            stop: AtomicBool::new(false),
            ping_host: Mutex::new(ping_host),
            gateway: Mutex::new(None),
            pids: Mutex::new(vec![std::process::id()]),
        })
    }
}

fn push<T>(q: &mut VecDeque<T>, v: T) {
    q.push_back(v);
    while q.len() > HISTORY_LEN {
        q.pop_front();
    }
}

/// What the ping thread found.
#[derive(Clone, Default)]
struct Pings {
    ready: bool,
    ms: Option<u32>,
    host: String,
    /// The usual ones of the last ten seconds.
    usual: Option<u32>,
    router: Option<u32>,
    asked: bool,
}

/// Ping on its own thread: a host that doesn't answer takes a whole second.
fn start_ping(shared: Arc<Shared>, out: Arc<Mutex<Pings>>) {
    std::thread::Builder::new()
        .name("ping".into())
        .spawn(move || {
            let Some(p) = ping::Pinger::new() else { return };
            let (mut far, mut near) = (Recent::default(), Recent::default());
            let (mut last_host, mut last_gateway) = (String::new(), None);
            while !shared.stop.load(Ordering::Relaxed) {
                let host = shared.ping_host.lock().map(|h| h.clone()).unwrap_or_default();
                let gateway = shared.gateway.lock().map(|g| g.clone()).unwrap_or_default();
                if host != last_host || gateway != last_gateway {
                    far.clear(); // another address or network: nothing to compare with
                    near.clear();
                    (last_host, last_gateway) = (host.clone(), gateway.clone());
                }
                let ms = p.ping(&host, 1000);
                far.add(ms);
                if let Some(g) = &gateway {
                    near.add(p.ping(g, 500));
                }
                if let Ok(mut o) = out.lock() {
                    *o = Pings {
                        ready: true,
                        ms,
                        host,
                        usual: far.usual(),
                        router: near.usual(),
                        asked: far.enough(),
                    };
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        })
        .ok();
}

pub fn start(shared: Arc<Shared>) {
    std::thread::Builder::new().name("collect".into()).spawn(move || run(shared)).ok();
}

fn run(shared: Arc<Shared>) {
    let ping = Arc::new(Mutex::new(Pings::default()));
    start_ping(shared.clone(), ping.clone());

    let mut cpu = cpu::CpuReader::new();
    let mut gpu = gpu::GpuReader::new();
    let mut disk_io = disk::DiskIoReader::new();
    let mut net = net::NetReader::default();
    let zones = thermal::ThermalZones::new();
    let mut procs = processes::ProcessReader::default();
    let mut tracker = Tracker::default();
    // each program's traffic while the process list is wanted (an ETW
    // session: admin rights); tried once each time the list is opened
    let mut traffic_session: Option<pcm_win::nettraffic::NetTraffic> = None;
    let mut net_tried = false;
    let mut net_at = now_s();
    let threads = system::threads();
    let cpu_name = system::cpu_name().map(|n| short_cpu_name(&n)).unwrap_or_default();
    let helper =
        sensors_helper::find().map(|p| sensors_helper::Helper::start(p, "cpu,gpu,board,storage", 1000));

    let mut own = processes::OwnUsage::default();
    let cpu_cores = system::cores();
    let windows = system::windows_name();
    let pawnio = system::pawnio_installed();
    let sticks = pcm_win::smbios::read().map(|t| t.memory).unwrap_or_default();
    let mut gpu_hist = VecDeque::new();
    let mut ram_hist = VecDeque::new();
    let mut io_hist = VecDeque::new();
    let mut cpu_hist = VecDeque::new();
    // each temperature's lowest, average and highest since the start
    let mut spans = pcm_core::span::Spans::default();
    let mut net_hist = VecDeque::new();
    let mut volumes = Vec::new();
    let mut drives = Vec::new();
    let mut battery = None;
    let (mut volumes_t, mut drives_t, mut battery_t) = (None::<Instant>, None::<Instant>, None::<Instant>);
    // each program's work while the laptop runs on its battery
    let mut meter = Meter::default();
    let mut drain = None;
    let (mut drain_t, mut drain_saved) = (None::<Instant>, None::<Instant>);
    let mut leaks = Leaks::default();
    let (mut leak, mut leak_t) = (None, None::<Instant>);
    let mut gpus = Vec::new();
    let mut gpu_t = None::<Instant>;
    let mut next = Instant::now();

    while !shared.stop.load(Ordering::Relaxed) {
        let now = Instant::now();
        let due = |t: Option<Instant>, every: u64| {
            t.is_none_or(|t| now.duration_since(t) >= Duration::from_secs(every))
        };
        let mut s = Snapshot::default();
        if let Some(c) = cpu.as_mut() {
            let l = c.read();
            s.cpu.load = l.load;
            s.cpu.per_core = l.per_core;
            s.cpu.clock_mhz = l.clock_mhz;
            s.cpu.limit = l.limit;
        }
        s.cpu.temp = zones.as_ref().and_then(|z| z.read());
        s.memory = memory::read();
        // the GPU's counters cost about as much as all the other readers together:
        // at idle every 3 s, under load (a game) every second, for the programs' list every 2
        let busy = gpus.iter().any(|g: &pcm_core::model::Gpu| g.load.is_some_and(|l| l > 30.0));
        let gpu_every = match (busy, shared.want_procs_all.load(Ordering::Relaxed)) {
            (true, _) => 1,
            (false, true) => 2,
            (false, false) => 3,
        };
        if due(gpu_t, gpu_every) {
            gpus = gpu.read();
            gpu_t = Some(now);
        }
        s.gpus = gpus.clone();
        if due(volumes_t, 5) {
            volumes = disk::volumes();
            volumes_t = Some(now);
        }
        let letters: Vec<String> =
            volumes.iter().map(|v: &pcm_core::model::Volume| v.letter.clone()).collect();
        if due(drives_t, 60) {
            drives = nvme::read_all(&letters);
            drives_t = Some(now);
        }
        s.drives = drives.clone();
        s.disk_io = disk_io.as_mut().and_then(|d| d.read());
        s.net = net.read();
        if let (Some(n), Ok(mut g)) = (&s.net, shared.gateway.lock())
            && *g != n.gateway
        {
            *g = n.gateway.clone();
        }
        if due(battery_t, 5) {
            battery = battery::read();
            battery_t = Some(now);
        }
        s.battery = battery.clone();
        let mut online = s.cpu.temp.is_some();
        let mut hint = None;
        if let Some(h) = &helper {
            if let Some(r) = h.latest() {
                merge::apply(&mut s, &sensors::summarize(&r.hardware), r.admin);
                online = true;
                if !r.admin {
                    hint = Some(tr("Температуры включаются в Настройках").to_string());
                } else if s.cpu.temp.is_none() && !system::pawnio_installed() {
                    hint = Some(tr("CPU и GPU: нужен PawnIO").to_string());
                }
            }
        } else {
            hint = Some(tr("Нет помощника датчиков рядом с программой").to_string());
        }
        for d in &mut s.drives {
            if d.letters.is_empty()
                && let Some(n) = d.drive
            {
                d.letters = nvme::letters_of(&letters, n);
            }
        }
        let want_procs = shared.want_procs.load(Ordering::Relaxed);
        let want_all =
            shared.want_procs_all.load(Ordering::Relaxed) || shared.want_top.load(Ordering::Relaxed);
        let mut proc_count = None;
        if want_all && traffic_session.is_none() && !net_tried {
            net_tried = true;
            traffic_session = pcm_win::nettraffic::NetTraffic::start().ok();
            net_at = now_s();
        } else if !want_all {
            traffic_session = None; // stops the session
            net_tried = false;
        }
        let traffic = traffic_session.as_ref().map(|n| n.take());
        let net_dt = (now_s() - net_at).max(0.5);
        net_at = now_s();
        let game_pid = shared.game_pid.load(Ordering::Relaxed);
        let unplugged = s.battery.as_ref().filter(|b| !b.on_ac && b.percent.is_some());
        if let Some(b) = unplugged {
            if due(drain_t, pcm_core::drain::EVERY_S) {
                drain_t = Some(now);
                let gpu_of = |pids: &[u32]| gpu.by_process().map_or(0.0, |g| g.of(pids));
                let work = meter.look(&procs.sample(), gpu_of, now_s(), threads);
                if let (Some((dt, work)), Some(today)) = (work, dash_drain::today()) {
                    drain.get_or_insert_with(dash_drain::load).add(today, dt, work, b.rate_w);
                    if due(drain_saved, DRAIN_SAVE_S) {
                        drain.iter().for_each(dash_drain::save);
                        drain_saved = Some(now);
                    }
                }
            }
        } else if drain_t.take().is_some() {
            // plugged in: nothing to count, the last minutes are written
            meter.stop();
            drain.take().iter().for_each(dash_drain::save);
        }
        if due(leak_t, pcm_core::leak::EVERY_S) {
            // not the game: what it loads while it's played is its own business
            let mut skip = shared.pids.lock().map(|p| p.clone()).unwrap_or_default();
            skip.push(game_pid);
            leak = leaks.look(&procs.sample(), &skip);
            leak_t = Some(now);
        }
        let mut rival = None;
        let (procs_list, procs_all) = if want_procs || want_all || game_pid != 0 {
            let own = shared.pids.lock().map(|p| p.clone()).unwrap_or_default();
            let list: Vec<_> = tracker
                .update(&procs.sample(), now_s(), threads)
                .into_iter()
                .filter(|g| !g.pids.iter().all(|p| own.contains(p)))
                .collect();
            // busiest first: the first that isn't the game
            if game_pid != 0 {
                rival = list.iter().find(|g| !g.pids.contains(&game_pid)).map(|g| (g.name.clone(), g.cpu));
            }
            let top: Option<Vec<(String, f32, u64)>> =
                want_procs.then(|| list.iter().take(5).map(|g| (g.name.clone(), g.cpu, g.memory)).collect());
            proc_count = want_all.then(|| list.iter().map(|g| g.pids.len() as u32).sum());
            let all: Option<Vec<ProcRow>> = want_all.then(|| {
                // the 80 busiest, and any other program that uses the network or
                // the graphics card (a download or a video can take little CPU)
                list.iter()
                    .map(|g| ProcRow {
                        name: g.name.clone(),
                        cpu: g.cpu,
                        memory: g.memory,
                        count: g.pids.len() as u32,
                        net: traffic.as_ref().map(|t| {
                            let bytes: u64 = g.pids.iter().filter_map(|p| t.get(p)).map(|(r, s)| r + s).sum();
                            bytes as f64 / net_dt
                        }),
                        gpu: gpu.by_process().map(|b| b.of(&g.pids)),
                    })
                    .enumerate()
                    .filter(|(i, r)| {
                        *i < 80 || r.net.is_some_and(|n| n >= 1024.0) || r.gpu.is_some_and(|g| g >= 1.0)
                    })
                    .map(|(_, r)| r)
                    .collect()
            });
            (top, all)
        } else {
            (None, None)
        };

        let load = s.cpu.load.unwrap_or(0.0);
        push(&mut cpu_hist, load);
        if let Some(n) = &s.net {
            push(&mut net_hist, (n.down_bps, n.up_bps));
        }
        // the GPU worth showing: the busiest (a game's), else the first
        let g = s.gpus.iter().max_by(|a, b| a.load.unwrap_or(0.0).total_cmp(&b.load.unwrap_or(0.0)));
        push(&mut gpu_hist, g.and_then(|g| g.load).unwrap_or(0.0));
        push(&mut ram_hist, s.memory.map_or(0.0, |m| m.percent()));
        push(&mut io_hist, s.disk_io.as_ref().map_or(0.0, |d| (d.read_bps + d.write_bps) as f32));
        let (own_cpu, own_mem) = own.read();
        let gpu_temp = g.and_then(|g| g.temp);
        let Pings { ready: ping_ready, ms: ping_ms, host: ping_host, usual, router, asked } =
            ping.lock().map(|p| p.clone()).unwrap_or_default();
        let ssd_temp = s.drives.iter().filter_map(|d| d.temp).reduce(f32::max);
        spans.add("cpu", s.cpu.temp.map(|t| t.celsius));
        spans.add("gpu", gpu_temp.filter(|t| !t.approx).map(|t| t.celsius));
        for d in &s.drives {
            if let Some(l) = d.letters.first() {
                spans.add(l, d.temp);
            }
        }
        let data = Data {
            cpu: load,
            cpu_hist: cpu_hist.iter().copied().collect(),
            cores: s.cpu.per_core.clone(),
            cpu_name: cpu_name.clone(),
            cpu_clock_ghz: s.cpu.clock_mhz.map(|m| m / 1000.0),
            cpu_limit: s.cpu.limit,
            cpu_power_w: s.cpu.power_w,
            ram_pct: s.memory.map_or(0.0, |m| m.percent()),
            ram_used: s.memory.map_or(0, |m| m.used),
            ram_total: s.memory.map_or(0, |m| m.total),
            disks: volumes
                .iter()
                .map(|v| {
                    (v.letter.clone(), v.used(), v.total, v.used() as f32 / v.total.max(1) as f32 * 100.0)
                })
                .collect(),
            io_read: s.disk_io.as_ref().map_or(0.0, |d| d.read_bps),
            io_write: s.disk_io.as_ref().map_or(0.0, |d| d.write_bps),
            net_down: s.net.as_ref().map_or(0.0, |n| n.down_bps),
            net_up: s.net.as_ref().map_or(0.0, |n| n.up_bps),
            net_hist: net_hist.iter().copied().collect(),
            battery: s.battery.as_ref().and_then(|b| Some((b.percent?, b.on_ac))),
            battery_left: s.battery.as_ref().and_then(|b| b.seconds_left),
            battery_wear: s.battery.as_ref().and_then(|b| b.wear()),
            battery_full: s.battery.as_ref().and_then(|b| b.full_wh),
            battery_design: s.battery.as_ref().and_then(|b| b.design_wh),
            battery_rate: s.battery.as_ref().and_then(|b| b.rate_w),
            uptime_s: system::uptime_s(),
            temp_cpu: s.cpu.temp.map(|t: Temp| t.celsius),
            temp_cpu_approx: s.cpu.temp.is_some_and(|t| t.approx),
            temp_gpu: gpu_temp.filter(|t| !t.approx).map(|t| t.celsius),
            temp_stats: spans.all(),
            gpu_shared: gpu_temp.is_some_and(|t| t.approx),
            temp_ssd: ssd_temp,
            gpu_load: g.and_then(|g| g.load),
            gpu_name: g.map(|g| short_gpu_name(&g.name)),
            vram_used_mb: g.and_then(|g| g.dedicated_used).map(|b| (b >> 20) as f32),
            vram_total_mb: g.and_then(|g| g.dedicated_total).map(|b| (b >> 20) as f32),
            gpu_clock: g.and_then(|g| g.clock_mhz),
            drives: s
                .drives
                .iter()
                .map(|d| Drive {
                    model: d.model.clone(),
                    letters: d.letters.clone(),
                    critical: d.critical,
                    temp: d.temp,
                    spare: d.spare.unwrap_or(100),
                    spare_min: d.spare_min.unwrap_or(0),
                    wear: d.wear,
                    written: d.written,
                    hours: d.hours,
                })
                .collect(),
            fans: s.fans.iter().take(3).map(|f| f.rpm).collect(),
            sensors_online: online || gpu_temp.is_some() || ssd_temp.is_some(),
            sensor_hint: hint,
            ping: ping_ms,
            ping_ready,
            ping_host,
            procs: procs_list,
            procs_armed: None,
            procs_all,
            keep_running: KEEP_RUNNING.iter().map(|s| s.to_string()).collect(),
            update: None,
            update_state: None,
            update_auto: false,
            cpu_cores,
            gpu_hist: gpu_hist.iter().copied().collect(),
            ram_hist: ram_hist.iter().copied().collect(),
            io_hist: io_hist.iter().copied().collect(),
            mem_kind: sticks.iter().find_map(|m| m.kind.clone()),
            mem_speed: sticks.iter().find_map(|m| m.speed_mts),
            mem_sticks: sticks.iter().map(|m| m.size).collect(),
            net_ip: s.net.as_ref().and_then(|n| n.ipv4.clone()),
            link: s.net.as_ref().and_then(|n| n.link.clone()).map(|l| Link {
                router_ms: router,
                ping_ms: usual,
                asked,
                ..l
            }),
            leak: leak.clone(),
            proc_count,
            fan_names: s.fans.iter().take(3).map(|f| f.name.clone()).collect(),
            windows: windows.clone(),
            pawnio,
            own_cpu,
            own_mem,
            rival,
        };
        if let Ok(mut d) = shared.data.lock() {
            *d = Some(data);
        }
        let hwnd = shared.hwnd.load(Ordering::Relaxed);
        if hwnd != 0 {
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(hwnd as _, WM_APP_DATA, 0, 0)
            };
        }
        // once a second, on the second (no drift)
        next += Duration::from_secs(1);
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else {
            next = now;
        }
    }
    // closed while on the battery: the last minutes too
    if drain_t.is_some() {
        drain.iter().for_each(dash_drain::save);
    }
}
