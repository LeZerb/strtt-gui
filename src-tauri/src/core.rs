//! Rust-Hülle um den eingebauten strtt-Kern (strtt/strtt_ffi.cpp).

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::Mutex;
use tauri::AppHandle;

type DataCb = unsafe extern "C" fn(ctx: *mut c_void, channel: c_int, data: *const u8, len: usize);
type LogHookFn = unsafe extern "C" fn(level: c_int, text: *const c_char);

extern "C" {
    fn strtt_set_log_hook(hook: Option<LogHookFn>);
    fn strtt_set_debug_level(level: c_int);
    fn strtt_set_serial(serial: *const c_char);
    fn strtt_create(ram_start: u32, ap: u8) -> *mut c_void;
    fn strtt_destroy(h: *mut c_void);
    fn strtt_open(h: *mut c_void, use_tcp: c_int, tcp_port: u16) -> c_int;
    fn strtt_find(h: *mut c_void, ram_kb: u32) -> c_int;
    fn strtt_read(h: *mut c_void, cb: DataCb, ctx: *mut c_void) -> c_int;
    fn strtt_write(h: *mut c_void, channel: c_int, data: *const u8, len: usize) -> c_int;
}

pub fn set_debug_level(level: i32) {
    unsafe { strtt_set_debug_level(level) }
}

pub fn set_serial(serial: &str) {
    let s = CString::new(serial.trim()).unwrap_or_default();
    unsafe { strtt_set_serial(s.as_ptr()) }
}

pub fn err_text(code: i32) -> String {
    let t = match code {
        -4 => "allgemeiner Fehler",
        -5 => "Probe beschäftigt",
        -6 => "Zeitüberschreitung",
        -300 => "ungültiges Target",
        -301 => "Target-Initialisierung fehlgeschlagen",
        -302 => "Target antwortet nicht",
        -305 => "Target-Fehler",
        -307 => "Speicherzugriff abgebrochen",
        -1000 => "interner Fehler",
        _ => "",
    };
    if t.is_empty() { format!("Code {code}") } else { format!("{t}, Code {code}") }
}

pub struct Rtt(*mut c_void);

impl Rtt {
    pub fn new(ram_start: u32, ap: u8) -> Option<Self> {
        let h = unsafe { strtt_create(ram_start, ap) };
        (!h.is_null()).then_some(Rtt(h))
    }
    pub fn open(&mut self, tcp: bool, port: u16) -> Result<(), i32> {
        match unsafe { strtt_open(self.0, tcp as c_int, port) } {
            0 => Ok(()),
            e => Err(e),
        }
    }
    pub fn find(&mut self, ram_kb: u32) -> Result<(), i32> {
        match unsafe { strtt_find(self.0, ram_kb) } {
            0 => Ok(()),
            e => Err(e),
        }
    }
    pub fn read<F: FnMut(i32, &[u8])>(&mut self, mut f: F) -> Result<(), i32> {
        unsafe extern "C" fn tramp<F: FnMut(i32, &[u8])>(ctx: *mut c_void, ch: c_int, d: *const u8, n: usize) {
            let f = &mut *(ctx as *mut F);
            f(ch, std::slice::from_raw_parts(d, n));
        }
        match unsafe { strtt_read(self.0, tramp::<F>, &mut f as *mut F as *mut c_void) } {
            e if e < 0 => Err(e),
            _ => Ok(()),
        }
    }
    /// Anzahl geschriebener Bytes (0, wenn der Puffer im Target voll ist)
    pub fn write(&mut self, channel: i32, data: &[u8]) -> Result<usize, i32> {
        match unsafe { strtt_write(self.0, channel, data.as_ptr(), data.len()) } {
            e if e < 0 => Err(e),
            n => Ok(n as usize),
        }
    }
}

impl Drop for Rtt {
    fn drop(&mut self) {
        unsafe { strtt_destroy(self.0) }
    }
}

// Meldungen des Kerns landen über diesen Hook in der GUI.
static LOG_APP: Mutex<Option<AppHandle>> = Mutex::new(None);
// Während eines Verbindungsversuchs werden Meldungen gepuffert, damit sich wiederholende
// Fehlversuche das Terminal nicht fluten.
static LOG_BUF: Mutex<Option<Vec<String>>> = Mutex::new(None);

pub fn buffer_logs() {
    *LOG_BUF.lock().unwrap() = Some(vec![]);
}
pub fn take_logs() -> Vec<String> {
    LOG_BUF.lock().unwrap().take().unwrap_or_default()
}

unsafe extern "C" fn log_hook(level: c_int, text: *const c_char) {
    if text.is_null() {
        return;
    }
    let s = CStr::from_ptr(text).to_string_lossy();
    let s = s.trim_end();
    if s.is_empty() {
        return;
    }
    let prefix = match level {
        0 => "Fehler: ",
        1 => "Warnung: ",
        3 | 4 => "Debug: ",
        _ => "",
    };
    let line = format!("{prefix}{s}");
    if let Some(buf) = LOG_BUF.lock().unwrap().as_mut() {
        buf.push(line);
        return;
    }
    if let Some(app) = LOG_APP.lock().unwrap().as_ref() {
        crate::log(app, "strtt", line);
    }
}

pub struct LogHook;
impl LogHook {
    pub fn install(app: AppHandle) -> LogHook {
        *LOG_APP.lock().unwrap() = Some(app);
        unsafe { strtt_set_log_hook(Some(log_hook)) };
        LogHook
    }
}
impl Drop for LogHook {
    fn drop(&mut self) {
        unsafe { strtt_set_log_hook(None) };
        *LOG_APP.lock().unwrap() = None;
    }
}
