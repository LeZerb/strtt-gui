//! A small log file next to the exe, `stlink-forward.log`, to find out what happened on a PC we
//! can't look at: connections, each request and how long its answer took, scans, USB open errors.
//! Times are local, with milliseconds. Above 1 MB the file is moved to `stlink-forward.old.log`.

use std::io::Write;
use std::sync::Mutex;

static FILE: Mutex<Option<std::fs::File>> = Mutex::new(None);

pub fn init() {
    let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())) else { return };
    let path = dir.join("stlink-forward.log");
    if std::fs::metadata(&path).map(|m| m.len() > 1_000_000).unwrap_or(false) {
        let _ = std::fs::rename(&path, dir.join("stlink-forward.old.log"));
    }
    if let Ok(f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        *FILE.lock().unwrap() = Some(f);
    }
    line(&format!("---- stlink-forward {} started", env!("CARGO_PKG_VERSION")));
}

pub fn line(text: &str) {
    if let Some(f) = FILE.lock().unwrap().as_mut() {
        let _ = writeln!(f, "{} {text}", now());
    }
}

/// `log!("...", args)`: one line in the log file
macro_rules! log {
    ($($a:tt)*) => { $crate::log::line(&format!($($a)*)) };
}
pub(crate) use log;

#[cfg(windows)]
fn now() -> String {
    let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    )
}

/// (UTC elsewhere: only used for development)
#[cfg(not(windows))]
fn now() -> String {
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let (s, ms) = (d.as_secs(), d.subsec_millis());
    // days since 1970 to a date (Howard Hinnant's civil_from_days)
    let z = (s / 86400) as i64 + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + (month <= 2) as i64;
    let t = s % 86400;
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}.{ms:03} UTC", t / 3600, t / 60 % 60, t % 60)
}
