//! Rust wrapper around the built-in strtt core (strtt/strtt_ffi.cpp).

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::Mutex;

type DataCb = unsafe extern "C" fn(ctx: *mut c_void, channel: c_int, data: *const u8, len: usize);
type LogHookFn = unsafe extern "C" fn(level: c_int, text: *const c_char);

extern "C" {
    fn strtt_set_log_hook(hook: Option<LogHookFn>);
    fn strtt_set_debug_level(level: c_int);
    fn strtt_set_serial(serial: *const c_char);
    fn strtt_set_tcp_host(host: *const c_char);
    fn strtt_tcp_abort(on: c_int);
    fn strtt_opened_serial() -> *const c_char;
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

/// ST-LINK server address; must be an IPv4 address (see `resolve_host`)
pub fn set_tcp_host(ip: &str) {
    let s = CString::new(ip.trim()).unwrap_or_default();
    unsafe { strtt_set_tcp_host(s.as_ptr()) }
}

/// Serial number of the ST-LINK opened last (what "Automatic" really picked)
pub fn opened_serial() -> String {
    unsafe { CStr::from_ptr(strtt_opened_serial()) }.to_string_lossy().trim().to_string()
}

/// Break off a connection attempt or a wait for the ST-LINK server's answer (Disconnect), or
/// allow them again (a new attempt)
pub fn tcp_abort(on: bool) {
    unsafe { strtt_tcp_abort(on as c_int) }
}

/// Host name or address -> IPv4 address text (the core only speaks IPv4)
pub fn resolve_host(host: &str, port: u16) -> Result<String, String> {
    use std::net::ToSocketAddrs;
    let host = if host.trim().is_empty() { "127.0.0.1" } else { host.trim() };
    (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("cannot resolve {host}: {e}"))?
        .find(|a| a.is_ipv4())
        .map(|a| a.ip().to_string())
        .ok_or_else(|| format!("{host} has no IPv4 address"))
}

pub fn set_serial(serial: &str) {
    let s = CString::new(serial.trim()).unwrap_or_default();
    unsafe { strtt_set_serial(s.as_ptr()) }
}

pub fn err_text(code: i32) -> String {
    let t = match code {
        -4 => "general error",
        -5 => "probe busy",
        -6 => "timeout",
        -300 => "invalid target",
        -301 => "target initialization failed",
        -302 => "target not responding",
        -305 => "target failure",
        -307 => "memory access aborted",
        -1000 => "internal error",
        _ => "",
    };
    if t.is_empty() { format!("code {code}") } else { format!("{t}, code {code}") }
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
    /// Number of bytes written (0 if the buffer in the target is full)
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

// Messages of the core are passed to this sink (the worker forwards them to the GUI).
type Sink = Box<dyn Fn(String) + Send>;
static LOG_SINK: Mutex<Option<Sink>> = Mutex::new(None);
// Messages are buffered during a connection attempt so that repeated
// failed attempts do not flood the output.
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
        0 => "Error: ",
        1 => "Warning: ",
        3 | 4 => "Debug: ",
        _ => "",
    };
    let line = format!("{prefix}{s}");
    if let Some(buf) = LOG_BUF.lock().unwrap().as_mut() {
        buf.push(line);
        return;
    }
    if let Some(sink) = LOG_SINK.lock().unwrap().as_ref() {
        sink(line);
    }
}

pub struct LogHook;
impl LogHook {
    pub fn install(sink: impl Fn(String) + Send + 'static) -> LogHook {
        *LOG_SINK.lock().unwrap() = Some(Box::new(sink));
        unsafe { strtt_set_log_hook(Some(log_hook)) };
        LogHook
    }
}
impl Drop for LogHook {
    fn drop(&mut self) {
        unsafe { strtt_set_log_hook(None) };
        *LOG_SINK.lock().unwrap() = None;
    }
}
