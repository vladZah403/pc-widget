//! Windows' battery report as XML (`powercfg /batteryreport /xml`): no
//! admin rights needed, a second or two. pcm_core::battery_report reads it.

use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The report's text, or None when Windows wouldn't write one (no battery,
/// powercfg missing or stuck past 30 s).
pub fn read() -> Option<String> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::env::temp_dir().join(format!("pcm-battery-{}.xml", std::process::id()));
    let _ = std::fs::remove_file(&out);
    // by its full path: a bare name would be looked up in the current folder too
    let mut child = Command::new(crate::autostart::system32().join("powercfg.exe"))
        .arg("/batteryreport")
        .arg("/xml")
        .arg("/output")
        .arg(&out)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()?;
    let since = Instant::now();
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if since.elapsed() < Duration::from_secs(30) => {
                std::thread::sleep(Duration::from_millis(100))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let text = if ok { std::fs::read(&out).ok() } else { None };
    let _ = std::fs::remove_file(&out);
    // UTF-8, with or without a byte order mark
    let text = String::from_utf8_lossy(&text?).trim_start_matches('\u{feff}').to_string();
    Some(text)
}
