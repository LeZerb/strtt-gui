//! RTT worker: runs ONE connection attempt with the strtt core in a separate process.
//!
//! The GUI starts its own exe with `--rtt-worker`. Settings come as the first JSON line on stdin,
//! later lines carry data to send or a stop request. Everything the worker has to report goes as
//! JSON lines to stdout. If the C/C++ core crashes (e.g. on garbage in target RAM), only this
//! process dies; the GUI notices it and simply reconnects.
//!
//! Android does not allow starting the app's binary as a second process, so there `run` is
//! called in a thread of the app with pipes instead of stdin/stdout (a crash in the core then
//! ends the app).

use crate::core;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub const WORKER_ARG: &str = "--rtt-worker";
/// Error code of the core for "down channel does not exist"
const ERR_NO_DOWN_CHANNEL: i32 = -2000;

fn default_host() -> String {
    "127.0.0.1".into()
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ConnectConfig {
    pub serial: String,
    pub tcp: bool,
    pub tcp_port: u16,
    /// ST-LINK server address (name or IP), default 127.0.0.1
    #[serde(default = "default_host")]
    pub tcp_host: String,
    pub ap: u8,
    pub ram_start: u32,
    pub ram_kb: u32,
    pub interval_ms: u64,
    pub log_level: i32,
    pub down_channel: i32,
    pub auto_reconnect: bool,
    pub retry_ms: u64,
    /// 0 = off. Otherwise: reconnect when no data came from the target for this long.
    pub watchdog_s: u64,
}

/// Worker -> GUI
#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "t", rename_all = "camelCase")]
pub enum Event {
    /// `serial`: the ST-LINK in use
    Connected { serial: String },
    Log { level: String, text: String },
    Data { ch: i32, bytes: Vec<u8> },
    Stats { cycle_ms: f64, rx_bytes: u64, tx_bytes: u64 },
    /// Last message of a worker. `logs`: buffered core messages of a failed attempt.
    Ended { was_connected: bool, reason: Option<String>, logs: Vec<String> },
}

/// GUI -> worker
#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "t", rename_all = "camelCase")]
pub enum Command {
    Tx { bytes: Vec<u8> },
    Stop,
}

/// Where events go: stdout of the worker process, or the event pipe of the in-app worker.
/// Only one worker runs at a time.
static OUT: Mutex<Option<Box<dyn Write + Send>>> = Mutex::new(None);

fn send(ev: &Event) {
    let mut g = OUT.lock().unwrap_or_else(|e| e.into_inner());
    if let (Some(out), Ok(line)) = (g.as_mut(), serde_json::to_string(ev)) {
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
    }
}

fn log(level: &str, text: impl Into<String>) {
    send(&Event::Log { level: level.into(), text: text.into() });
}

fn sleep_interruptible(stop: &AtomicBool, ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    loop {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        thread::sleep(left.min(Duration::from_millis(10)));
    }
}

/// Entry point of the worker process.
#[cfg_attr(target_os = "android", allow(dead_code))]
pub fn main() -> ! {
    let code = run(std::io::BufReader::new(std::io::stdin()), std::io::stdout());
    std::process::exit(code);
}

/// One connection attempt: settings as the first JSON line of `input`, then commands;
/// events go as JSON lines to `out`. Returns the exit code of the worker process.
pub fn run(mut input: impl BufRead + Send + 'static, out: impl Write + Send + 'static) -> i32 {
    let mut first = String::new();
    let cfg: ConnectConfig = match input.read_line(&mut first).ok().and_then(|_| serde_json::from_str(&first).ok()) {
        Some(c) => c,
        None => return 2,
    };
    *OUT.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(out));
    core::tcp_abort(false);

    let stop = Arc::new(AtomicBool::new(false));
    let tx = Arc::new(Mutex::new(VecDeque::<u8>::new()));
    {
        let (stop, tx) = (stop.clone(), tx.clone());
        thread::spawn(move || {
            for line in input.lines() {
                let Ok(line) = line else { break };
                match serde_json::from_str::<Command>(&line) {
                    Ok(Command::Tx { bytes }) => tx.lock().unwrap().extend(bytes),
                    Ok(Command::Stop) => {
                        // also ends a wait for the ST-LINK server at once (on Android the worker
                        // is a thread that cannot be killed)
                        core::tcp_abort(true);
                        break;
                    }
                    Err(_) => {}
                }
            }
            // stop requested or the GUI is gone (stdin closed)
            stop.store(true, Ordering::SeqCst);
        });
    }

    let _hook = core::LogHook::install(|line| log("strtt", line));
    #[cfg(not(windows))]
    let (was_connected, reason) = if std::env::var_os("STRTT_GUI_DEMO").is_some() {
        run_demo(&stop, &tx)
    } else {
        run_once(&cfg, &stop, &tx)
    };
    #[cfg(windows)]
    let (was_connected, reason) = run_once(&cfg, &stop, &tx);
    send(&Event::Ended { was_connected, reason, logs: core::take_logs() });
    // closing the output tells the GUI that this worker is done
    *OUT.lock().unwrap_or_else(|e| e.into_inner()) = None;
    0
}

/// One connection: open, find RTT, read/write until error, stop or watchdog.
/// Returns (was connected, reason for the end; None = stopped by the user)
fn run_once(cfg: &ConnectConfig, stop: &AtomicBool, tx: &Mutex<VecDeque<u8>>) -> (bool, Option<String>) {
    core::buffer_logs();
    core::set_debug_level(cfg.log_level);
    core::set_serial(&cfg.serial);
    let mut rtt = match core::Rtt::new(cfg.ram_start, cfg.ap) {
        Some(r) => r,
        None => return (false, Some("could not create the strtt core".into())),
    };
    if cfg.tcp {
        match core::resolve_host(&cfg.tcp_host, cfg.tcp_port) {
            Ok(ip) => core::set_tcp_host(&ip),
            Err(e) => return (false, Some(e)),
        }
    }
    if let Err(e) = rtt.open(cfg.tcp, cfg.tcp_port) {
        if stop.load(Ordering::SeqCst) {
            return (false, None); // Disconnect broke it off
        }
        return (false, Some(format!("could not open the ST-LINK ({})", core::err_text(e))));
    }
    if stop.load(Ordering::SeqCst) {
        return (false, None);
    }
    if let Err(e) = rtt.find(cfg.ram_kb) {
        return (false, Some(format!("RTT control block not found ({})", core::err_text(e))));
    }

    // Connected: from now on core messages go straight to the GUI
    for l in core::take_logs() {
        log("strtt", l);
    }
    tx.lock().unwrap().clear();
    send(&Event::Connected { serial: core::opened_serial() });

    let mut last_data = Instant::now();
    let mut stats_at = Instant::now();
    let (mut rx_total, mut tx_total) = (0u64, 0u64);
    let (mut cyc_sum, mut cyc_n) = (0f64, 0u32);

    let reason = loop {
        if stop.load(Ordering::SeqCst) {
            break None;
        }
        let t0 = Instant::now();
        let mut got = 0usize;
        if let Err(e) = rtt.read(|ch, data| {
            got += data.len();
            send(&Event::Data { ch, bytes: data.to_vec() });
        }) {
            break Some(format!("read error ({})", core::err_text(e)));
        }
        if got > 0 {
            last_data = Instant::now();
            rx_total += got as u64;
        }

        // Write pending data as far as the target buffer has room
        let pending: Vec<u8> = tx.lock().unwrap().iter().copied().collect();
        if !pending.is_empty() {
            match rtt.write(cfg.down_channel, &pending) {
                Err(ERR_NO_DOWN_CHANNEL) => {
                    tx.lock().unwrap().clear();
                    log("error", format!("Down channel {} does not exist on the target, data discarded.", cfg.down_channel));
                }
                Err(e) => break Some(format!("write error ({})", core::err_text(e))),
                Ok(n) => {
                    let mut q = tx.lock().unwrap();
                    let n = n.min(q.len());
                    q.drain(..n);
                    tx_total += n as u64;
                }
            }
        }

        cyc_sum += t0.elapsed().as_secs_f64() * 1000.0;
        cyc_n += 1;
        if stats_at.elapsed() >= Duration::from_millis(500) {
            send(&Event::Stats { cycle_ms: cyc_sum / cyc_n as f64, rx_bytes: rx_total, tx_bytes: tx_total });
            stats_at = Instant::now();
            cyc_sum = 0.0;
            cyc_n = 0;
        }

        if cfg.watchdog_s > 0 && last_data.elapsed() >= Duration::from_secs(cfg.watchdog_s) {
            break Some(format!("no data from the target for {} s (watchdog)", cfg.watchdog_s));
        }
        sleep_interruptible(stop, cfg.interval_ms);
    };
    drop(rtt); // closes the ST-LINK
    (true, reason)
}

/// Linux only, for UI tests (STRTT_GUI_DEMO=1): a simulated target that prints lines and echoes input.
/// STRTT_GUI_DEMO=crash makes the worker crash after a few seconds.
#[cfg(not(windows))]
fn run_demo(stop: &AtomicBool, tx: &Mutex<VecDeque<u8>>) -> (bool, Option<String>) {
    let serial = crate::stlink::list().into_iter().map(|p| p.serial).find(|s| !s.is_empty()).unwrap_or_default();
    send(&Event::Connected { serial });
    log("info", "Demo target.");
    let crash = std::env::var("STRTT_GUI_DEMO").map(|v| v == "crash").unwrap_or(false);
    let start = Instant::now();
    let mut n = 0u32;
    while !stop.load(Ordering::SeqCst) {
        let echo: Vec<u8> = tx.lock().unwrap().drain(..).collect();
        if !echo.is_empty() {
            send(&Event::Data { ch: 0, bytes: echo });
        }
        if start.elapsed() >= Duration::from_millis(700 * n as u64) {
            let mut b = format!("tick {n}: temp=23.{n}C ").into_bytes();
            b.extend_from_slice(&[0x00, 0x01, 0x7f, 0xc3, 0xa4, b'\r', b'\n']);
            send(&Event::Data { ch: (n % 2) as i32, bytes: b });
            n += 1;
        }
        if crash && n == 4 {
            unsafe { std::ptr::null_mut::<u32>().write_volatile(1) }; // simulated crash in the core
        }
        thread::sleep(Duration::from_millis(20));
    }
    (true, None)
}
