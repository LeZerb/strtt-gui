// strtt GUI: RTT terminal for ST-LINK with built-in strtt core and auto-reconnect.
// The app is a library so that it also builds for Android; main.rs starts it on the desktop.

mod autopick;
mod core;
mod stlink;
mod worker;

use serde::Serialize;
use std::io::{BufRead, BufReader, Read, Write};
#[cfg(not(target_os = "android"))]
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};
use worker::{ConnectConfig, Event};

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct StatusEvent {
    state: &'static str, // connecting | connected | waiting | disconnected
    attempt: u32,
    message: String,
    /// the ST-LINK in use (state "connected")
    serial: String,
}

#[derive(Serialize, Clone)]
struct LogEvent {
    level: String, // info | warn | error | strtt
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

/// Connection to the worker of the current attempt
#[derive(Default)]
struct Link {
    stdin: Option<Box<dyn Write + Send>>,
    connected: bool,
}

struct Session {
    cfg: Arc<Mutex<ConnectConfig>>,
    stop: Arc<AtomicBool>,
    link: Arc<Mutex<Link>>,
    handle: Option<thread::JoinHandle<()>>,
}

#[derive(Default)]
struct AppState {
    session: Mutex<Option<Session>>,
}

fn log(app: &AppHandle, level: &str, text: impl Into<String>) {
    let _ = app.emit("rtt-log", LogEvent { level: level.into(), text: text.into() });
}

fn status(app: &AppHandle, state: &'static str, attempt: u32, message: impl Into<String>) {
    let _ = app.emit("rtt-status", StatusEvent { state, attempt, message: message.into(), serial: String::new() });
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

fn write_cmd(stdin: &mut (dyn Write + Send), cmd: &worker::Command) -> std::io::Result<()> {
    let line = serde_json::to_string(cmd).map_err(std::io::Error::other)?;
    writeln!(stdin, "{line}")?;
    stdin.flush()
}

/// The worker of one attempt: a separate process on the desktop, a thread on Android
enum Worker {
    #[cfg(not(target_os = "android"))]
    Process(Child),
    #[cfg(target_os = "android")]
    Thread(thread::JoinHandle<i32>),
}

type WorkerIo = (Worker, Box<dyn Write + Send>, Box<dyn Read + Send>);

impl Worker {
    /// Some(exit code) once the worker has ended
    fn try_done(&mut self) -> Option<Option<i32>> {
        match self {
            #[cfg(not(target_os = "android"))]
            Worker::Process(c) => c.try_wait().ok().flatten().map(|s| s.code()),
            #[cfg(target_os = "android")]
            Worker::Thread(h) => h.is_finished().then_some(None),
        }
    }
    /// Kill a worker that does not react to Stop. A thread cannot be killed: it is left
    /// to end when the core returns.
    fn kill(&mut self) -> Option<i32> {
        match self {
            #[cfg(not(target_os = "android"))]
            Worker::Process(c) => {
                let _ = c.kill();
                c.wait().ok().and_then(|s| s.code())
            }
            #[cfg(target_os = "android")]
            Worker::Thread(_) => None,
        }
    }
}

#[cfg(not(target_os = "android"))]
fn spawn_worker() -> std::io::Result<WorkerIo> {
    let exe = std::env::current_exe()?;
    let mut cmd = Command::new(exe);
    cmd.arg(worker::WORKER_ARG).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn()?;
    let stdin = child.stdin.take().ok_or_else(|| std::io::Error::other("no stdin"))?;
    let stdout = child.stdout.take().ok_or_else(|| std::io::Error::other("no stdout"))?;
    Ok((Worker::Process(child), Box::new(stdin), Box::new(stdout)))
}

#[cfg(target_os = "android")]
fn spawn_worker() -> std::io::Result<WorkerIo> {
    let (cmd_r, cmd_w) = std::io::pipe()?;
    let (ev_r, ev_w) = std::io::pipe()?;
    let h = thread::spawn(move || worker::run(BufReader::new(cmd_r), ev_w));
    Ok((Worker::Thread(h), Box::new(cmd_w), Box::new(ev_r)))
}

/// One connection attempt in a worker process. Returns (was connected, reason, buffered core logs).
fn run_attempt(app: &AppHandle, cfg: &ConnectConfig, stop: &AtomicBool, link: &Arc<Mutex<Link>>)
               -> (bool, Option<String>, Vec<String>) {
    let (mut child, mut stdin, stdout) = match spawn_worker() {
        Ok(c) => c,
        Err(e) => return (false, Some(format!("could not start the RTT worker ({e})")), vec![]),
    };
    if let Err(e) = serde_json::to_string(cfg).map_err(std::io::Error::other)
        .and_then(|l| writeln!(stdin, "{l}").and_then(|_| stdin.flush())) {
        drop(stdin);
        let _ = child.kill();
        return (false, Some(format!("could not talk to the RTT worker ({e})")), vec![]);
    }
    *link.lock().unwrap() = Link { stdin: Some(stdin), connected: false };

    // Read the worker's events in a thread; the result is its final message (if any)
    let app_r = app.clone();
    let link_r = link.clone();
    let reader = thread::spawn(move || {
        let link = link_r;
        let mut ended = None;
        let mut was_connected = false;
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            match serde_json::from_str::<Event>(&line) {
                Ok(Event::Connected { serial }) => {
                    was_connected = true;
                    link.lock().unwrap().connected = true;
                    let _ = app_r.emit("rtt-status", StatusEvent { state: "connected", attempt: 0, message: "Connected".into(), serial });
                    log(&app_r, "info", "Connected.");
                }
                Ok(Event::Log { level, text }) => log(&app_r, &level, text),
                Ok(Event::Data { ch, bytes }) => {
                    let _ = app_r.emit("rtt-data", DataEvent { ch, bytes });
                }
                Ok(Event::Stats { cycle_ms, rx_bytes, tx_bytes }) => {
                    let _ = app_r.emit("rtt-stats", StatsEvent { cycle_ms, rx_bytes, tx_bytes });
                }
                Ok(Event::Ended { was_connected, reason, logs }) => ended = Some((was_connected, reason, logs)),
                Err(_) => {}
            }
        }
        (was_connected, ended)
    });

    // Wait for the worker to finish; on Disconnect ask it to stop, kill it if it does not react
    let mut stop_sent: Option<Instant> = None;
    let exit = loop {
        if let Some(code) = child.try_done() {
            break code;
        }
        if stop.load(Ordering::SeqCst) {
            match stop_sent {
                None => {
                    if let Some(si) = link.lock().unwrap().stdin.as_deref_mut() {
                        let _ = write_cmd(si, &worker::Command::Stop);
                    }
                    stop_sent = Some(Instant::now());
                }
                Some(t) if t.elapsed() > Duration::from_secs(3) => {
                    break child.kill();
                }
                _ => {}
            }
        }
        thread::sleep(Duration::from_millis(20));
    };
    *link.lock().unwrap() = Link::default();
    let (seen_connected, ended) = reader.join().unwrap_or((false, None));
    match ended {
        Some((was_connected, reason, logs)) => (was_connected, reason, logs),
        None if stop.load(Ordering::SeqCst) => (seen_connected, None, vec![]),
        None => {
            let code = exit.map(|c| format!("0x{:X}", c as u32)).unwrap_or_else(|| "?".into());
            (seen_connected, Some(format!("the ST-LINK core crashed (exit code {code})")), vec![])
        }
    }
}

fn supervise(app: AppHandle, shared_cfg: Arc<Mutex<ConnectConfig>>, stop: Arc<AtomicBool>, link: Arc<Mutex<Link>>) {
    let mut attempt: u32 = 0;
    let mut last_fail: Option<String> = None;
    let mut last_cfg: Option<ConnectConfig> = None;
    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        // Always take the latest settings, so changes made in the GUI apply to the next attempt
        let cfg = shared_cfg.lock().unwrap().clone();
        if last_cfg.as_ref() != Some(&cfg) {
            last_fail = None; // new settings: report the next failure again
            last_cfg = Some(cfg.clone());
        }
        attempt += 1;
        status(&app, "connecting", attempt, format!("Connecting (attempt {attempt}) …"));
        let (was_connected, reason, buffered) = run_attempt(&app, &cfg, &stop, &link);
        if was_connected {
            attempt = 0;
            last_fail = None;
        }
        let stopped = stop.load(Ordering::SeqCst);
        match reason {
            Some(r) if !stopped && was_connected => log(&app, "error", format!("Connection lost: {r}.")),
            Some(r) if !stopped => {
                // Same error as in the previous attempt: do not report it again
                if last_fail.as_deref() != Some(r.as_str()) {
                    for l in buffered {
                        log(&app, "strtt", l);
                    }
                    log(&app, "warn", format!("Connection failed: {r}."));
                    if cfg.auto_reconnect {
                        log(&app, "info", "Retrying until it works or Disconnect is clicked …");
                    }
                    last_fail = Some(r);
                }
            }
            _ => {}
        }
        let cfg = shared_cfg.lock().unwrap().clone();
        if stopped || !cfg.auto_reconnect {
            break;
        }
        status(&app, "waiting", attempt + 1, format!("Next attempt in {} ms …", cfg.retry_ms));
        sleep_interruptible(&stop, cfg.retry_ms);
    }
    status(&app, "disconnected", 0, "Disconnected");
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
    let link = Arc::new(Mutex::new(Link::default()));
    let cfg = Arc::new(Mutex::new(cfg));
    let handle = {
        let (cfg, stop, link) = (cfg.clone(), stop.clone(), link.clone());
        thread::spawn(move || supervise(app, cfg, stop, link))
    };
    *state.session.lock().unwrap() = Some(Session { cfg, stop, link, handle: Some(handle) });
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

/// New settings while a session is running: used from the next connection attempt on.
#[tauri::command]
fn update_config(state: State<'_, AppState>, cfg: ConnectConfig) -> Result<(), String> {
    if let Some(s) = state.session.lock().unwrap().as_ref() {
        *s.cfg.lock().unwrap() = cfg;
    }
    Ok(())
}

#[tauri::command]
fn send(state: State<'_, AppState>, data: Vec<u8>) -> Result<(), String> {
    let guard = state.session.lock().unwrap();
    let s = guard.as_ref().ok_or("Not connected.")?;
    let mut link = s.link.lock().unwrap();
    if !link.connected {
        return Err("Not connected.".into());
    }
    let stdin = link.stdin.as_deref_mut().ok_or("Not connected.")?;
    write_cmd(stdin, &worker::Command::Tx { bytes: data }).map_err(|e| format!("Send failed: {e}"))
}

// ---------------------------------------------------------------------------
// Settings and nicknames are JSON files in data_dir()
// ---------------------------------------------------------------------------

/// Android: the app's own config folder, set at startup
#[cfg(target_os = "android")]
static APP_DATA_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Folder for the JSON files. Windows: next to the exe (portable). Linux: `$XDG_CONFIG_HOME/strtt-gui`
/// or `~/.config/strtt-gui`, because the program folder (/usr/bin, the AppImage mount) is read-only.
/// Android: the app's config folder.
fn data_dir() -> Result<std::path::PathBuf, String> {
    #[cfg(target_os = "android")]
    {
        APP_DATA_DIR.get().cloned().ok_or_else(|| "no app folder".to_string())
    }
    #[cfg(windows)]
    {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        Ok(exe.parent().ok_or("no exe folder")?.to_path_buf())
    }
    #[cfg(all(not(windows), not(target_os = "android")))]
    {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")))
            .ok_or("no config folder (HOME is not set)")?;
        Ok(base.join("strtt-gui"))
    }
}

// Nicknames: serial -> nickname
const NICK_FILE: &str = "strtt-gui-nicknames.json";

fn nick_path() -> Result<std::path::PathBuf, String> {
    Ok(data_dir()?.join(NICK_FILE))
}

fn load_nicks() -> std::collections::BTreeMap<String, String> {
    nick_path()
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

#[tauri::command]
fn get_nicknames() -> std::collections::BTreeMap<String, String> {
    load_nicks()
}

#[tauri::command]
fn set_nickname(serial: String, nickname: String) -> Result<(), String> {
    let serial = serial.trim().to_string();
    if serial.is_empty() {
        return Err("No serial number selected.".into());
    }
    let mut map = load_nicks();
    let nick = nickname.trim();
    if nick.is_empty() {
        map.remove(&serial);
    } else {
        map.insert(serial, nick.to_string());
    }
    let text = serde_json::to_string_pretty(&map).map_err(|e| e.to_string())?;
    write_data_file(NICK_FILE, &text)
}

const SETTINGS_FILE: &str = "strtt-gui-settings.json";

/// Write a file in data_dir() via a temporary file, so a crash never leaves half a file
fn write_data_file(name: &str, text: &str) -> Result<(), String> {
    let dir = data_dir()?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    let path = dir.join(name);
    let tmp = dir.join(format!("{name}.tmp"));
    std::fs::write(&tmp, text)
        .and_then(|_| std::fs::rename(&tmp, &path))
        .map_err(|e| format!("Could not save {}: {e}", path.display()))
}

#[tauri::command]
fn get_settings() -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(data_dir().ok()?.join(SETTINGS_FILE)).ok()?;
    serde_json::from_str(&text).ok()
}

#[tauri::command]
fn set_settings(settings: serde_json::Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
    write_data_file(SETTINGS_FILE, &text)
}

/// "windows", "linux", "android", …
#[tauri::command]
fn platform() -> &'static str {
    std::env::consts::OS
}

#[tauri::command]
fn app_version() -> (String, String) {
    (env!("STRTT_GUI_VERSION").to_string(), env!("STRTT_GUI_COMMIT").to_string())
}

#[tauri::command]
async fn auto_pick(tcp: bool, tcp_host: String, tcp_port: u16) -> Result<autopick::AutoPick, String> {
    tauri::async_runtime::spawn_blocking(move || autopick::pick(tcp, &tcp_host, tcp_port)).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_stlinks(tcp: Option<bool>, tcp_host: Option<String>, tcp_port: Option<u16>) -> Result<Vec<stlink::StLinkInfo>, String> {
    let (host, port) = (tcp_host.unwrap_or_else(|| "127.0.0.1".into()), tcp_port.unwrap_or(7184));
    tauri::async_runtime::spawn_blocking(move || {
        if tcp.unwrap_or(false) { stlink::list_server(&host, port) } else { Ok(stlink::list()) }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(not(target_os = "android"))]
    if std::env::args().nth(1).as_deref() == Some(worker::WORKER_ARG) {
        worker::main();
    }
    tauri::Builder::default()
        .setup(|_app| {
            #[cfg(target_os = "android")]
            {
                use tauri::Manager;
                let _ = APP_DATA_DIR.set(_app.path().app_config_dir()?);
            }
            Ok(())
        })
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![connect, disconnect, send, update_config, list_stlinks, auto_pick, get_nicknames, set_nickname, get_settings, set_settings, app_version, platform])
        .on_window_event(|win, ev| {
            if let tauri::WindowEvent::Destroyed = ev {
                use tauri::Manager;
                shutdown(&win.state::<AppState>());
            }
        })
        .run(tauri::generate_context!())
        .expect("failed to start the GUI");
}
