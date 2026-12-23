//! Which ST-LINKs can be offered, and how: through the ST-LINK server on this PC (so an IDE can share
//! the probe), directly over USB, or not at all (another program uses it).
//!
//! A probe is opened directly only while a client has it open, and shared by all clients that open
//! it. A scan never touches a probe that is in use: the server's probes are only listed, and a free
//! USB probe is opened just long enough to see that it can be.

use crate::usb;
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use crate::log::log;
use std::time::{Duration, Instant};

/// ST-LINK server protocol (the part OpenOCD-based clients such as strtt-gui use)
pub mod cmd {
    pub const REFRESH_DEVICE_LIST: u8 = 0x00;
    pub const GET_NB_DEV: u8 = 0x01;
    pub const GET_DEV_INFO: u8 = 0x02;
    pub const OPEN_DEV: u8 = 0x03;
    pub const CLOSE_DEV: u8 = 0x04;
    pub const SEND_USB_CMD: u8 = 0x05;
    pub const GET_SERVER_VERSION: u8 = 0x06;
}
pub mod status {
    pub const OK: u32 = 0x0000_0001;
    pub const TIMEOUT: u32 = 0x0000_1001;
    pub const BAD_PARAMETER: u32 = 0x0000_1002;
    pub const OPEN_ERR: u32 = 0x0000_1003;
    pub const TCP_ERROR: u32 = 0x0000_2001;
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Route {
    /// through the ST-LINK server (its device id)
    Server(u32),
    /// opened directly over USB
    Direct,
    /// used by another program
    InUse,
}

/// What a scan is for
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Scan {
    /// a client's list: quick, no test opens
    Client,
    /// for the window while started: with test opens
    Started,
    /// for the window while stopped: only listed
    Stopped,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub serial: String,
    pub vid: u16,
    pub pid: u16,
    pub route: Route,
    /// device id towards our clients
    pub id: u32,
    /// clients using it directly through us (Route::Direct)
    pub users: usize,
}

impl Entry {
    pub fn available(&self) -> bool {
        self.route != Route::InUse
    }
    pub fn model(&self) -> &'static str {
        usb::model(self.pid).unwrap_or("ST-LINK")
    }
}

/// A probe we have opened directly, shared by the clients that use it
pub struct Held {
    pub serial: String,
    pub handle: Mutex<usb::Handle>,
    users: AtomicUsize,
    /// unplugged: its clients get errors, a new open opens the probe again
    pub gone: AtomicBool,
}

#[derive(Default)]
pub struct Hub {
    held: Mutex<HashMap<String, Arc<Held>>>,
    ids: Mutex<HashMap<String, u32>>,
    next_conn: AtomicU32,
    /// Result of the last scan, for the window
    pub last: Mutex<Option<Vec<Entry>>>,
    scanning: AtomicUsize,
    /// USB probes that the last test open found in use by another program
    in_use: Mutex<std::collections::HashSet<String>>,
    /// another scan was asked for
    again: AtomicBool,
    /// Held while a probe is opened, so a scan's test open can't make a client's open fail
    usb_lock: Mutex<()>,
    /// clients waiting for usb_lock to open a probe
    opening: AtomicUsize,
    /// The ST-LINK server to ask while started (the last rescan's), for rescans on plug events
    server: Mutex<Option<SocketAddr>>,
}

/// A probe in the ST-LINK server's list
pub struct ServerDev {
    pub dev_id: u32,
    pub serial: String,
    pub vid: u16,
    pub pid: u16,
    pub used: bool,
}

/// Send a request to the ST-LINK server and read `resp` bytes
pub fn request(s: &mut TcpStream, out: &[u8], resp: usize) -> io::Result<Vec<u8>> {
    s.write_all(out)?;
    let mut r = vec![0u8; resp];
    s.read_exact(&mut r)?;
    Ok(r)
}

fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// How long a client's list may wait for the ST-LINK server: strtt (OpenOCD) waits at most 1 s for
/// each answer, the USB part of the list and the network need the rest
pub const SERVER_BUDGET: Duration = Duration::from_millis(500);
/// Read timeout towards the server once the list is done (USB commands passed on)
const SERVER_READ_TIMEOUT: Duration = Duration::from_secs(3);

/// The rest of the time until `deadline` as the read timeout (error once it is over)
fn budget(s: &TcpStream, deadline: Instant) -> io::Result<()> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left < Duration::from_millis(5) {
        return Err(io::Error::new(io::ErrorKind::TimedOut, "ST-LINK server too slow"));
    }
    s.set_read_timeout(Some(left))
}

/// Local ports of our open connections to the "ST-LINK server", and whether that connection came
/// back to our own listener. That happens when the forwarder listens on all interfaces with the
/// ST-LINK server's port while the server isn't running: 127.0.0.1:port then reaches us.
static OWN_PORTS: Mutex<Vec<(u16, bool)>> = Mutex::new(Vec::new());

/// A client connection that is our own connection to the ST-LINK server (see OWN_PORTS). Marks it,
/// so our side knows why the connection ends.
pub fn is_own(peer: SocketAddr) -> bool {
    if !peer.ip().is_loopback() {
        return false;
    }
    let mut own = OWN_PORTS.lock().unwrap();
    match own.iter_mut().find(|(p, _)| *p == peer.port()) {
        Some(e) => {
            e.1 = true;
            true
        }
        None => false,
    }
}

/// Our connection to the ST-LINK server
pub struct ServerConn {
    s: TcpStream,
    port: u16,
}

impl std::ops::Deref for ServerConn {
    type Target = TcpStream;
    fn deref(&self) -> &TcpStream {
        &self.s
    }
}
impl std::ops::DerefMut for ServerConn {
    fn deref_mut(&mut self) -> &mut TcpStream {
        &mut self.s
    }
}
impl Drop for ServerConn {
    fn drop(&mut self) {
        OWN_PORTS.lock().unwrap().retain(|(p, _)| *p != self.port);
    }
}

/// Connect to the ST-LINK server, done by `deadline` (it may not be running)
pub fn server_connect(addr: SocketAddr, deadline: Instant) -> io::Result<ServerConn> {
    let left = deadline.saturating_duration_since(Instant::now()).min(Duration::from_millis(150));
    let s = TcpStream::connect_timeout(&addr, left.max(Duration::from_millis(5)))?;
    // registered before anything is sent: our listener checks it on the first request
    let port = s.local_addr()?.port();
    OWN_PORTS.lock().unwrap().push((port, false));
    let mut s = ServerConn { s, port };
    s.set_nodelay(true)?;
    budget(&s, deadline)?;
    let v = match request(&mut s, &[cmd::GET_SERVER_VERSION, 1, 0, 0], 16) {
        Ok(v) => v,
        Err(_) if OWN_PORTS.lock().unwrap().iter().any(|&(p, back)| p == port && back) => {
            return Err(io::Error::other(
                "the out port leads back to this forwarder (it listens on all interfaces with that port), \
                 so there is no ST-LINK server",
            ))
        }
        Err(e) => return Err(e),
    };
    if le32(&v) < 2 {
        return Err(io::Error::other("ST-LINK server too old"));
    }
    s.set_read_timeout(Some(SERVER_READ_TIMEOUT))?;
    Ok(s)
}

/// The server's probe list, done by `deadline`
pub fn server_list(s: &mut TcpStream, deadline: Instant) -> io::Result<Vec<ServerDev>> {
    let r = server_list_inner(s, deadline);
    s.set_read_timeout(Some(SERVER_READ_TIMEOUT))?;
    r
}

fn server_list_inner(s: &mut TcpStream, deadline: Instant) -> io::Result<Vec<ServerDev>> {
    budget(s, deadline)?;
    request(s, &[cmd::REFRESH_DEVICE_LIST, 0], 4)?;
    budget(s, deadline)?;
    let n = le32(&request(s, &[cmd::GET_NB_DEV], 4)?).min(255);
    let mut out = vec![];
    for i in 0..n {
        let mut q = [0u8; 8];
        q[0] = cmd::GET_DEV_INFO;
        q[1] = i as u8;
        q[4..8].copy_from_slice(&41u32.to_le_bytes());
        budget(s, deadline)?;
        let r = request(s, &q, 45)?;
        if le32(&r) != status::OK {
            continue;
        }
        let raw = &r[8..40];
        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        out.push(ServerDev {
            dev_id: le32(&r[4..8]),
            serial: String::from_utf8_lossy(&raw[..end]).trim().to_string(),
            vid: u16::from_le_bytes([r[40], r[41]]),
            pid: u16::from_le_bytes([r[42], r[43]]),
            used: r[44] != 0,
        });
    }
    Ok(out)
}

impl Hub {
    fn id_for(&self, serial: &str) -> u32 {
        let mut ids = self.ids.lock().unwrap();
        let n = ids.len() as u32 + 1;
        *ids.entry(serial.to_string()).or_insert(n)
    }

    pub fn new_connect_id(&self) -> u32 {
        self.next_conn.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Merged list. `srv`: the ST-LINK server's list (empty when stopped, or the server is not
    /// running). Per probe: in direct use by us -> direct (shared); offered and free at the server ->
    /// server; can be opened on USB -> direct; otherwise in use.
    ///
    /// Only the started scan in the background opens each free USB probe to see whether another
    /// program uses it. That can take a while, so a client's list (it waits at most 1 s for the
    /// answer) is made without it: a USB probe counts as in use if the last test open found so.
    /// Stopped, nothing can be used from the network, so the probes are only listed.
    pub fn scan(&self, srv: &[ServerDev], mode: Scan) -> Vec<Entry> {
        let test_open = mode == Scan::Started;
        let t0 = Instant::now();
        let usb_devs = usb::list();
        let t_list = t0.elapsed();
        let held: HashMap<String, usize> =
            self.held.lock().unwrap().iter().map(|(k, h)| (k.clone(), h.users.load(Ordering::SeqCst))).collect();
        let was_in_use = self.in_use.lock().unwrap().clone();
        let mut out: Vec<Entry> = vec![];
        let mut seen = std::collections::HashSet::new();
        // the server's order first, then USB probes it does not know
        for d in srv {
            if d.serial.is_empty() || !seen.insert(d.serial.clone()) {
                continue;
            }
            let route = if held.contains_key(&d.serial) {
                Route::Direct
            } else if !d.used {
                Route::Server(d.dev_id)
            } else {
                Route::InUse
            };
            out.push(self.entry(&d.serial, d.vid, d.pid, route, &held));
        }
        for d in &usb_devs {
            if d.serial.is_empty() || !seen.insert(d.serial.clone()) {
                continue;
            }
            let free = if held.contains_key(&d.serial) {
                true
            } else if test_open && self.opening.load(Ordering::SeqCst) == 0 {
                // (a client waiting to open a probe goes first: the remaining test opens are left out)
                let _g = self.usb_lock.lock().unwrap();
                let t = Instant::now();
                let r = d.open();
                let ms = t.elapsed().as_millis();
                match &r {
                    Ok(_) => log!("scan: test open {} ok in {ms} ms", d.serial),
                    Err(e) => log!("scan: test open {} failed in {ms} ms: {e}", d.serial),
                }
                r.is_ok()
            } else {
                !was_in_use.contains(&d.serial)
            };
            let route = if free { Route::Direct } else { Route::InUse };
            out.push(self.entry(&d.serial, d.vid, d.pid, route, &held));
        }
        log!(
            "scan ({}): {} in {} ms (USB list {} ms): {}",
            match mode {
                Scan::Started => "full",
                Scan::Client => "quick, for a client",
                Scan::Stopped => "stopped, not checked whether they are free",
            },
            if srv.is_empty() { "no server probes".to_string() } else { format!("{} server probe(s)", srv.len()) },
            t0.elapsed().as_millis(),
            t_list.as_millis(),
            out.iter().map(|e| format!("{} {:?}", e.serial, e.route)).collect::<Vec<_>>().join(", ")
        );
        if test_open {
            *self.in_use.lock().unwrap() =
                out.iter().filter(|e| e.route == Route::InUse && !srv.iter().any(|d| d.serial == e.serial)).map(|e| e.serial.clone()).collect();
        }
        if mode != Scan::Client {
            *self.last.lock().unwrap() = Some(out.clone());
        }
        out
    }

    fn entry(&self, serial: &str, vid: u16, pid: u16, route: Route, held: &HashMap<String, usize>) -> Entry {
        Entry {
            serial: serial.to_string(),
            vid,
            pid,
            route,
            id: self.id_for(serial),
            users: if route == Route::Direct { held.get(serial).copied().unwrap_or(0) } else { 0 },
        }
    }

    /// Scan in the background (for the window): with the server at `server` when started
    /// (While a scan runs, one more is done after it: many requests at once make two scans at most.)
    pub fn rescan(self: &Arc<Self>, server: Option<SocketAddr>) {
        *self.server.lock().unwrap() = server;
        self.again.store(true, Ordering::SeqCst);
        if self.scanning.compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst).is_err() {
            return; // the running scan thread picks it up
        }
        let hub = self.clone();
        std::thread::spawn(move || {
            while hub.again.swap(false, Ordering::SeqCst) {
                let server = *hub.server.lock().unwrap();
                let srv = match server {
                    None => vec![],
                    Some(a) => {
                        let deadline = Instant::now() + Duration::from_secs(3);
                        match server_connect(a, deadline).and_then(|mut c| server_list(&mut c, deadline)) {
                            Ok(l) => l,
                            Err(e) => {
                                log!("scan: ST-LINK server at {a} not used: {e}");
                                vec![]
                            }
                        }
                    }
                };
                hub.scan(&srv, if server.is_some() { Scan::Started } else { Scan::Stopped });
            }
            hub.scanning.store(0, Ordering::SeqCst);
            // a request that came just now, after the last check
            if hub.again.load(Ordering::SeqCst) {
                let server = *hub.server.lock().unwrap();
                hub.rescan(server);
            }
        });
    }

    /// Rescan whenever an ST-LINK is plugged in or unplugged
    pub fn watch(self: &Arc<Self>) {
        let (tx, rx) = std::sync::mpsc::channel();
        if usb::watch(move |c| {
            let _ = tx.send(c);
        })
        .is_err()
        {
            return;
        }
        let hub = self.clone();
        std::thread::spawn(move || {
            use std::sync::mpsc::RecvTimeoutError;
            let handle = |c: usb::Change, plugged: &mut bool| match c {
                usb::Change::Plugged => {
                    log!("USB: an ST-LINK was plugged in");
                    *plugged = true
                }
                usb::Change::Unplugged(serial) => hub.unplugged(&serial),
            };
            while let Ok(c) = rx.recv() {
                let mut plugged = false;
                handle(c, &mut plugged);
                // One plug-in brings several events, and Windows may still be setting up the driver:
                // wait until things are quiet
                loop {
                    let wait = Duration::from_millis(if plugged { 1500 } else { 300 });
                    match rx.recv_timeout(wait) {
                        Ok(c) => handle(c, &mut plugged),
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                let server = *hub.server.lock().unwrap();
                hub.rescan(server);
            }
        });
    }

    /// A probe was unplugged: if we hold it, its clients get errors from now on, and the next open
    /// (once it is back) opens it afresh
    fn unplugged(&self, serial: &str) {
        log!("USB: {serial} unplugged");
        if let Some(h) = self.held.lock().unwrap().remove(serial) {
            h.gone.store(true, Ordering::SeqCst);
        }
    }

    pub fn is_scanning(&self) -> bool {
        self.scanning.load(Ordering::SeqCst) > 0
    }

    /// Open a probe directly, or share it if a client has it open already
    pub fn acquire(&self, serial: &str) -> Result<Arc<Held>, String> {
        self.opening.fetch_add(1, Ordering::SeqCst);
        let _g = self.usb_lock.lock().unwrap();
        self.opening.fetch_sub(1, Ordering::SeqCst);
        let mut held = self.held.lock().unwrap();
        let h = match held.get(serial) {
            Some(h) => {
                h.users.fetch_add(1, Ordering::SeqCst);
                h.clone()
            }
            None => {
                // the probe as it is on USB now (it may have been unplugged and plugged in again)
                let dev = usb::list().into_iter().find(|d| d.serial == serial).ok_or("not on USB any more")?;
                let t = Instant::now();
                let handle = dev.open().inspect_err(|e| log!("open {serial} failed in {} ms: {e}", t.elapsed().as_millis()))?;
                log!("open {serial}: opened directly in {} ms", t.elapsed().as_millis());
                let h = Arc::new(Held { serial: serial.to_string(), handle: Mutex::new(handle), users: AtomicUsize::new(1), gone: AtomicBool::new(false) });
                held.insert(serial.to_string(), h.clone());
                h
            }
        };
        self.note_users(&h);
        Ok(h)
    }

    /// A client is done with a directly used probe: closed when nobody uses it any more
    pub fn release(&self, h: &Arc<Held>) {
        let mut held = self.held.lock().unwrap();
        // (after an unplug the map may hold a newer handle for the same probe)
        if h.users.fetch_sub(1, Ordering::SeqCst) == 1 && held.get(&h.serial).is_some_and(|x| Arc::ptr_eq(x, h)) {
            held.remove(&h.serial);
            log!("{}: closed (no client uses it any more)", h.serial);
        }
        self.note_users(h);
    }

    /// Keep the user count in the window's list up to date
    fn note_users(&self, h: &Held) {
        if let Some(l) = self.last.lock().unwrap().as_mut() {
            for e in l.iter_mut().filter(|e| e.serial == h.serial && e.route == Route::Direct) {
                e.users = h.users.load(Ordering::SeqCst);
            }
        }
    }
}
