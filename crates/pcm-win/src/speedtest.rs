//! The internet's speed, measured against Cloudflare's speed test
//! (speed.cloudflare.com, as its own page does): the ping and its jitter
//! from small requests on one connection, the download from a few parallel
//! streams of /__down, the upload from a few parallel POSTs to /__up. Each
//! direction runs a few seconds or up to a cap of data, whichever comes
//! first, so a test costs some tens of megabytes at most.

use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use windows_sys::Win32::Networking::WinHttp::*;

use crate::wide;

const HOST: &str = "speed.cloudflare.com";
const STREAMS: usize = 4;
const DOWN_TIME: Duration = Duration::from_secs(8);
const DOWN_CAP: u64 = 80 << 20;
const UP_TIME: Duration = Duration::from_secs(6);
const UP_CAP: u64 = 30 << 20;
/// One upload's body (the streams send several until the time is up).
const UP_BODY: u32 = 8 << 20;

/// What the test found.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Speed {
    pub ping_ms: f32,
    pub jitter_ms: f32,
    /// Megabits per second.
    pub down_mbps: f32,
    pub up_mbps: f32,
}

/// Where the test is, for its progress.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    Ping,
    /// The speed so far (Mbit/s).
    Down(f32),
    Up(f32),
}

struct Handle(*mut core::ffi::c_void);

// WinHTTP handles may be used from any thread
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

fn err(what: &str) -> String {
    let code = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
    format!("{what} failed (WinHTTP {code})")
}

fn session(agent: &str) -> Result<Handle, String> {
    let agent = wide(agent);
    let s = Handle(unsafe {
        WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0)
    });
    if s.0.is_null() {
        return Err(err("WinHttpOpen"));
    }
    unsafe { WinHttpSetTimeouts(s.0, 10_000, 10_000, 15_000, 15_000) };
    Ok(s)
}

fn connect(s: &Handle) -> Result<Handle, String> {
    let host = wide(HOST);
    let c = Handle(unsafe { WinHttpConnect(s.0, host.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0) });
    if c.0.is_null() { Err(err("connecting")) } else { Ok(c) }
}

/// Send a request (with `body_len` bytes written by `write`, a POST) and
/// read its answer, counting the bytes into `got`; reading stops when
/// `until` passes. The time to the answer's first byte.
fn request(
    c: &Handle,
    path: &str,
    body_len: u32,
    write: &mut dyn FnMut(&Handle) -> bool,
    got: &AtomicU64,
    until: Instant,
) -> Result<Duration, String> {
    let verb = wide(if body_len > 0 { "POST" } else { "GET" });
    let path = wide(path);
    let r = Handle(unsafe {
        WinHttpOpenRequest(c.0, verb.as_ptr(), path.as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE)
    });
    if r.0.is_null() {
        return Err(err("the request"));
    }
    let t0 = Instant::now();
    if unsafe { WinHttpSendRequest(r.0, null(), 0, null(), 0, body_len, 0) } == 0 {
        return Err(err("sending"));
    }
    if body_len > 0 && !write(&r) {
        return Ok(t0.elapsed()); // the time ran out mid-upload
    }
    if unsafe { WinHttpReceiveResponse(r.0, null_mut()) } == 0 {
        return Err(err("the answer"));
    }
    let first = t0.elapsed();
    let mut status = 0u32;
    let mut len = 4u32;
    unsafe {
        WinHttpQueryHeaders(
            r.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            &mut status as *mut u32 as *mut _,
            &mut len,
            null_mut(),
        )
    };
    if status != 200 {
        return Err(format!("HTTP {status}"));
    }
    let mut buf = vec![0u8; 64 * 1024];
    while Instant::now() < until {
        let mut read = 0u32;
        if unsafe { WinHttpReadData(r.0, buf.as_mut_ptr() as *mut _, buf.len() as u32, &mut read) } == 0 {
            return Err(err("reading"));
        }
        if read == 0 {
            break;
        }
        got.fetch_add(read as u64, Ordering::Relaxed);
    }
    Ok(first)
}

/// One stream's request: it adds what it moves to the counter, until the time.
type Job = dyn Fn(&AtomicU64, Instant) -> Result<(), String> + Send + Sync;

fn mbps(bytes: u64, secs: f32) -> f32 {
    if secs <= 0.0 { 0.0 } else { bytes as f32 * 8.0 / 1e6 / secs }
}

/// `STREAMS` threads doing `job` until `time` or `cap` bytes; the speed,
/// told to `progress` twice a second.
fn streams(
    time: Duration,
    cap: u64,
    stop: &AtomicBool,
    job: Arc<Job>,
    progress: &mut dyn FnMut(f32),
) -> Result<f32, String> {
    let bytes = Arc::new(AtomicU64::new(0));
    let start = Instant::now();
    let until = start + time;
    let failed = Arc::new(std::sync::Mutex::new(None::<String>));
    let mut threads = Vec::new();
    for _ in 0..STREAMS {
        let (bytes, job, failed) = (bytes.clone(), job.clone(), failed.clone());
        threads.push(std::thread::spawn(move || {
            while Instant::now() < until && bytes.load(Ordering::Relaxed) < cap {
                if let Err(e) = job(&bytes, until) {
                    *failed.lock().unwrap_or_else(|p| p.into_inner()) = Some(e);
                    break;
                }
            }
        }));
    }
    while Instant::now() < until && bytes.load(Ordering::Relaxed) < cap && !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(500));
        progress(mbps(bytes.load(Ordering::Relaxed), start.elapsed().as_secs_f32()));
        if threads.iter().all(|t| t.is_finished()) {
            break;
        }
    }
    let secs = start.elapsed().as_secs_f32();
    let total = bytes.load(Ordering::Relaxed);
    for t in threads {
        let _ = t.join();
    }
    if total == 0 {
        return Err(failed
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
            .unwrap_or_else(|| "no data".into()));
    }
    Ok(mbps(total, secs))
}

/// The whole test (about 15–20 s); `stop` ends it early.
pub fn run(agent: &str, stop: &AtomicBool, progress: &mut dyn FnMut(Phase)) -> Result<Speed, String> {
    let s = Arc::new(session(agent)?);
    // the ping: small requests on one connection (the first opens it)
    progress(Phase::Ping);
    let c = connect(&s)?;
    let none = AtomicU64::new(0);
    let far = Instant::now() + Duration::from_secs(30);
    let mut times = Vec::new();
    for i in 0..9 {
        let t = request(&c, "/__down?bytes=0", 0, &mut |_| true, &none, far)?;
        if i > 0 {
            times.push(t.as_secs_f32() * 1000.0);
        }
    }
    let jitter = times.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>() / (times.len() - 1) as f32;
    let mut sorted = times.clone();
    sorted.sort_by(f32::total_cmp);
    let ping = sorted[sorted.len() / 2];
    if stop.load(Ordering::Relaxed) {
        return Err("stopped".into());
    }
    // the download
    let s2 = s.clone();
    let down = streams(
        DOWN_TIME,
        DOWN_CAP,
        stop,
        Arc::new(move |bytes: &AtomicU64, until: Instant| {
            let c = connect(&s2)?;
            request(&c, "/__down?bytes=25000000", 0, &mut |_| true, bytes, until).map(|_| ())
        }),
        &mut |v| progress(Phase::Down(v)),
    )?;
    if stop.load(Ordering::Relaxed) {
        return Err("stopped".into());
    }
    // the upload
    let s3 = s.clone();
    let up = streams(
        UP_TIME,
        UP_CAP,
        stop,
        Arc::new(move |bytes: &AtomicU64, until: Instant| {
            let c = connect(&s3)?;
            let chunk = vec![0x5au8; 256 * 1024];
            let none = AtomicU64::new(0);
            let mut write = |r: &Handle| {
                let mut sent = 0u32;
                while sent < UP_BODY {
                    if Instant::now() >= until {
                        return false;
                    }
                    let n = (UP_BODY - sent).min(chunk.len() as u32);
                    let mut wrote = 0u32;
                    if unsafe { WinHttpWriteData(r.0, chunk.as_ptr() as *const _, n, &mut wrote) } == 0 {
                        return false;
                    }
                    sent += wrote;
                    bytes.fetch_add(wrote as u64, Ordering::Relaxed);
                }
                true
            };
            request(&c, "/__up", UP_BODY, &mut write, &none, until).map(|_| ())
        }),
        &mut |v| progress(Phase::Up(v)),
    )?;
    Ok(Speed { ping_ms: ping, jitter_ms: jitter, down_mbps: down, up_mbps: up })
}

#[cfg(test)]
mod tests {
    /// On the network: `cargo test -p pcm-win speed -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn measures_this_connection() {
        let stop = std::sync::atomic::AtomicBool::new(false);
        let s = super::run("PC-Monitor/test", &stop, &mut |p| eprintln!("{p:?}")).expect("the test");
        eprintln!("{s:?}");
        assert!(s.ping_ms > 0.0 && s.down_mbps > 0.0 && s.up_mbps > 0.0);
    }
}
