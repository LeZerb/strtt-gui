// strtt GUI: RTT-Terminal für ST-LINK mit integriertem strtt-Kern und Auto-Reconnect.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod core;
mod stlink;

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ConnectConfig {
    serial: String,
    tcp: bool,
    tcp_port: u16,
    ap: u8,
    ram_start: u32,
    ram_kb: u32,
    interval_ms: u64,
    log_level: i32,
    down_channel: i32,
    auto_reconnect: bool,
    retry_ms: u64,
    /// 0 = aus. Sonst: Neu verbinden, wenn so lange keine Daten vom Target kamen.
    watchdog_s: u64,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct StatusEvent {
    state: &'static str, // connecting | connected | waiting | disconnected
    attempt: u32,
    message: String,
}

#[derive(Serialize, Clone)]
struct LogEvent {
    level: &'static str, // info | warn | error | strtt
    text: String,
}

#[derive(Serialize, Clone)]
struct DataEvent {
    ch: i32,
    bytes: Vec<u8>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct StatsEvent {
    cycle_ms: f64,
    rx_bytes: u64,
    tx_bytes: u64,
}

struct Session {
    stop: Arc<AtomicBool>,
    tx: Arc<Mutex<VecDeque<u8>>>,
    connected: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

#[derive(Default)]
struct AppState {
    session: Mutex<Option<Session>>,
}

pub(crate) fn log(app: &AppHandle, level: &'static str, text: impl Into<String>) {
    let _ = app.emit("rtt-log", LogEvent { level, text: text.into() });
}

fn status(app: &AppHandle, state: &'static str, attempt: u32, message: impl Into<String>) {
    let _ = app.emit("rtt-status", StatusEvent { state, attempt, message: message.into() });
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

/// Eine Verbindung: öffnen, RTT suchen, lesen/schreiben bis Fehler, Stop oder Watchdog.
/// Rückgabe: (war verbunden, Grund für das Ende; None = durch Disconnect)
fn run_once(app: &AppHandle, cfg: &ConnectConfig, stop: &AtomicBool, tx: &Mutex<VecDeque<u8>>,
            connected: &AtomicBool) -> (bool, Option<String>) {
    core::buffer_logs();
    core::set_debug_level(cfg.log_level);
    core::set_serial(&cfg.serial);
    let mut rtt = match core::Rtt::new(cfg.ram_start, cfg.ap) {
        Some(r) => r,
        None => return (false, Some("strtt-Kern konnte nicht angelegt werden".into())),
    };
    if let Err(e) = rtt.open(cfg.tcp, cfg.tcp_port) {
        return (false, Some(format!("ST-LINK konnte nicht geöffnet werden ({})", core::err_text(e))));
    }
    if stop.load(Ordering::SeqCst) {
        return (false, None);
    }
    if let Err(e) = rtt.find(cfg.ram_kb) {
        return (false, Some(format!("RTT-Kontrollblock nicht gefunden ({})", core::err_text(e))));
    }

    // Beim (Neu-)Verbinden nichts Altes hinterherschicken
    tx.lock().unwrap().clear();
    connected.store(true, Ordering::SeqCst);
    for l in core::take_logs() {
        log(app, "strtt", l);
    }
    status(app, "connected", 0, "Verbunden");
    log(app, "info", "Verbunden.");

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
            let _ = app.emit("rtt-data", DataEvent { ch, bytes: data.to_vec() });
        }) {
            break Some(format!("Lesefehler ({})", core::err_text(e)));
        }
        if got > 0 {
            last_data = Instant::now();
            rx_total += got as u64;
        }

        // Ausstehende Sendedaten so weit schreiben, wie der Puffer im Target Platz hat
        let pending: Vec<u8> = tx.lock().unwrap().iter().copied().collect();
        if !pending.is_empty() {
            match rtt.write(cfg.down_channel, &pending) {
                Err(e) => break Some(format!("Schreibfehler ({})", core::err_text(e))),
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
            let _ = app.emit("rtt-stats", StatsEvent { cycle_ms: cyc_sum / cyc_n as f64, rx_bytes: rx_total, tx_bytes: tx_total });
            stats_at = Instant::now();
            cyc_sum = 0.0;
            cyc_n = 0;
        }

        if cfg.watchdog_s > 0 && last_data.elapsed() >= Duration::from_secs(cfg.watchdog_s) {
            break Some(format!("seit {} s keine Daten vom Target (Watchdog)", cfg.watchdog_s));
        }
        sleep_interruptible(stop, cfg.interval_ms);
    };
    connected.store(false, Ordering::SeqCst);
    drop(rtt); // schließt den ST-LINK
    (true, reason)
}

fn supervise(app: AppHandle, cfg: ConnectConfig, stop: Arc<AtomicBool>, tx: Arc<Mutex<VecDeque<u8>>>,
             connected: Arc<AtomicBool>) {
    let _hook = core::LogHook::install(app.clone());
    let mut attempt: u32 = 0;
    let mut last_fail: Option<String> = None;
    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        attempt += 1;
        status(&app, "connecting", attempt, format!("Verbinde (Versuch {attempt}) …"));
        let (was_connected, reason) = run_once(&app, &cfg, &stop, &tx, &connected);
        if was_connected {
            attempt = 0;
            last_fail = None;
        }
        let stopped = stop.load(Ordering::SeqCst);
        let buffered = core::take_logs();
        match reason {
            Some(r) if !stopped && was_connected => {
                log(&app, "error", format!("Verbindung verloren: {r}."));
                last_fail = None;
            }
            Some(r) if !stopped => {
                // Gleicher Fehler wie beim letzten Versuch: nicht erneut ausgeben
                if last_fail.as_deref() != Some(r.as_str()) {
                    for l in buffered {
                        log(&app, "strtt", l);
                    }
                    log(&app, "warn", format!("Verbindung fehlgeschlagen: {r}."));
                    if cfg.auto_reconnect {
                        log(&app, "info", "Versuche es weiter, bis es klappt oder Disconnect gedrückt wird …");
                    }
                    last_fail = Some(r);
                }
            }
            _ => {}
        }
        if stopped || !cfg.auto_reconnect {
            break;
        }
        status(&app, "waiting", attempt + 1, format!("Neuer Versuch in {} ms …", cfg.retry_ms));
        sleep_interruptible(&stop, cfg.retry_ms);
    }
    status(&app, "disconnected", 0, "Getrennt");
}

fn shutdown(state: &AppState) {
    let sess = state.session.lock().unwrap().take();
    if let Some(mut s) = sess {
        s.stop.store(true, Ordering::SeqCst);
        if let Some(h) = s.handle.take() {
            let _ = h.join();
        }
    }
}

#[tauri::command]
async fn connect(app: AppHandle, state: State<'_, AppState>, cfg: ConnectConfig) -> Result<(), String> {
    shutdown(&state);
    let stop = Arc::new(AtomicBool::new(false));
    let tx = Arc::new(Mutex::new(VecDeque::new()));
    let connected = Arc::new(AtomicBool::new(false));
    let handle = {
        let (stop, tx, connected) = (stop.clone(), tx.clone(), connected.clone());
        thread::spawn(move || supervise(app, cfg, stop, tx, connected))
    };
    *state.session.lock().unwrap() = Some(Session { stop, tx, connected, handle: Some(handle) });
    Ok(())
}

#[tauri::command]
async fn disconnect(state: State<'_, AppState>) -> Result<(), String> {
    if let Some(s) = state.session.lock().unwrap().as_ref() {
        s.stop.store(true, Ordering::SeqCst);
    }
    shutdown(&state);
    Ok(())
}

#[tauri::command]
fn send(state: State<'_, AppState>, data: Vec<u8>) -> Result<(), String> {
    let guard = state.session.lock().unwrap();
    let s = guard.as_ref().ok_or("Nicht verbunden.")?;
    if !s.connected.load(Ordering::SeqCst) {
        return Err("Nicht verbunden.".into());
    }
    let mut q = s.tx.lock().unwrap();
    if q.len() + data.len() > 1 << 20 {
        return Err("Sendepuffer voll (das Target liest den Down-Kanal nicht).".into());
    }
    q.extend(data);
    Ok(())
}

#[tauri::command]
async fn list_stlinks() -> Result<Vec<stlink::StLinkInfo>, String> {
    tauri::async_runtime::spawn_blocking(stlink::list).await.map_err(|e| e.to_string())
}

fn main() {
    tauri::Builder::default()
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![connect, disconnect, send, list_stlinks])
        .on_window_event(|win, ev| {
            if let tauri::WindowEvent::Destroyed = ev {
                use tauri::Manager;
                shutdown(&win.state::<AppState>());
            }
        })
        .run(tauri::generate_context!())
        .expect("Fehler beim Starten der GUI");
}
