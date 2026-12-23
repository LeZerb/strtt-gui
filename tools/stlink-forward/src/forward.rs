//! The network side: accepts strtt clients on `listen` and answers them like an ST-LINK server.
//! Each probe is used through the ST-LINK server on this PC where it offers the probe, otherwise
//! directly over USB (see hub.rs). Clients see one list and cannot tell the difference.

use crate::hub::{self, cmd, status, Held, Hub, Route};
use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use crate::log::log;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Stats {
    /// client (e.g. the phone) -> us
    pub up: AtomicU64,
    /// us -> client
    pub down: AtomicU64,
    pub active: AtomicUsize,
    /// connections that used an ST-LINK
    pub total: AtomicU64,
    /// connections that only asked for the list (strtt-gui does that often, e.g. for "Automatic")
    pub queries: AtomicU64,
    pub last_error: Mutex<Option<String>>,
}

impl Stats {
    fn error(&self, text: String) {
        *self.last_error.lock().unwrap() = Some(text);
    }
}

/// How often a waiting session checks for Stop
const STOP_POLL: Duration = Duration::from_millis(250);

/// At most this many clients at once
const MAX_CLIENTS: usize = 32;

/// Open client connections, so Stop can close them
type Conns = Arc<Mutex<HashMap<u64, TcpStream>>>;

pub struct Forwarder {
    pub stats: Arc<Stats>,
    stop: Arc<AtomicBool>,
    conns: Conns,
    accept: Option<thread::JoinHandle<()>>,
    sessions: Arc<Mutex<Vec<thread::JoinHandle<()>>>>,
}

impl Forwarder {
    /// `server`: the ST-LINK server on this PC (it may not be running, or start later)
    pub fn start(listen: SocketAddr, server: SocketAddr, hub: Arc<Hub>) -> std::io::Result<Forwarder> {
        let listener = TcpListener::bind(listen)?;
        listener.set_nonblocking(true)?;
        let stats = Arc::new(Stats::default());
        let stop = Arc::new(AtomicBool::new(false));
        let conns: Conns = Arc::default();
        let sessions: Arc<Mutex<Vec<thread::JoinHandle<()>>>> = Arc::default();
        let accept = {
            let (stats, stop, conns, sessions) = (stats.clone(), stop.clone(), conns.clone(), sessions.clone());
            thread::spawn(move || {
                let mut next_id = 0u64;
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        // safety net: a client that opens connections without end
                        Ok((client, peer)) if conns.lock().unwrap().len() >= MAX_CLIENTS => {
                            log!("{peer}: refused, already {MAX_CLIENTS} connections open");
                            drop(client);
                        }
                        Ok((client, peer)) => {
                            next_id += 1;
                            let id = next_id;
                            // registered here, before the session runs, so Stop always finds it
                            let _ = client.set_nonblocking(false);
                            if let Ok(reg) = client.try_clone() {
                                conns.lock().unwrap().insert(id, reg);
                            }
                            let (stats, conns, hub, stop) = (stats.clone(), conns.clone(), hub.clone(), stop.clone());
                            let h = thread::spawn(move || run(id, client, peer, server, hub, stats, conns, stop));
                            let mut s = sessions.lock().unwrap();
                            s.retain(|h| !h.is_finished());
                            s.push(h);
                        }
                        Err(e) if e.kind() == ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(50)),
                        Err(e) => {
                            stats.error(format!("accept failed: {e}"));
                            thread::sleep(Duration::from_millis(200));
                        }
                    }
                }
            })
        };
        Ok(Forwarder { stats, stop, conns, accept: Some(accept), sessions })
    }

    /// Close all connections and release the probes used directly. Sessions notice Stop within
    /// STOP_POLL even when a client sends nothing (on Windows, shutting a socket down does not end a
    /// read that waits on it); one that is still busy after 3 s is left to end by itself.
    pub fn stop(&mut self) {
        if self.stop.swap(true, Ordering::SeqCst) {
            return;
        }
        let t0 = Instant::now();
        log!("stop: started");
        if let Some(h) = self.accept.take() {
            let _ = h.join();
        }
        log!("stop: no longer listening ({} ms)", t0.elapsed().as_millis());
        let conns: Vec<_> = self.conns.lock().unwrap().drain().collect();
        for (_, c) in &conns {
            let _ = c.shutdown(Shutdown::Both);
        }
        log!("stop: {} connection(s) closed ({} ms)", conns.len(), t0.elapsed().as_millis());
        let sessions: Vec<_> = self.sessions.lock().unwrap().drain(..).collect();
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut left = sessions;
        while !left.is_empty() && Instant::now() < deadline {
            left.retain(|h| !h.is_finished());
            thread::sleep(Duration::from_millis(20));
        }
        let stuck = left.iter().filter(|h| !h.is_finished()).count();
        if stuck > 0 {
            log!("stop: {stuck} session(s) still busy after 3 s, left to end by themselves");
        }
        log!("stop: done ({} ms)", t0.elapsed().as_millis());
    }
}

impl Drop for Forwarder {
    fn drop(&mut self) {
        self.stop();
    }
}

/// What a client has opened (by the connect id we gave it)
enum Opened {
    /// through the server, with the server's connect id
    Server(u32),
    Direct(Arc<Held>),
}

/// One client connection
struct Session {
    client: TcpStream,
    peer: SocketAddr,
    server_addr: SocketAddr,
    /// our connection to the ST-LINK server (opened when the client asks for the list)
    server: Option<hub::ServerConn>,
    list: Vec<hub::Entry>,
    opened: HashMap<u32, Opened>,
    hub: Arc<Hub>,
    stats: Arc<Stats>,
    requests: u64,
    usb_cmds: u64,
    /// opened an ST-LINK
    used: bool,
    stop: Arc<AtomicBool>,
}

#[allow(clippy::too_many_arguments)]
fn run(id: u64, client: TcpStream, peer: SocketAddr, server: SocketAddr, hub: Arc<Hub>, stats: Arc<Stats>, conns: Conns, stop: Arc<AtomicBool>) {
    // many small request/response pairs: no Nagle delay
    let _ = client.set_nodelay(true);
    // reads wake up regularly to check for Stop (see Session::read)
    let _ = client.set_read_timeout(Some(STOP_POLL));
    // Our own connection to the "ST-LINK server" that came back to us (see hub::OWN_PORTS): closed
    // unanswered, so it can never become a loop, and not counted. Known once its first byte is here.
    // (A client that closes without asking anything isn't counted either, nor one that only opens
    // the connection, as browsers do ahead of time.)
    let mut first = [0u8; 1];
    let got = loop {
        match client.peek(&mut first) {
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) && !stop.load(Ordering::SeqCst) => continue,
            r => break r,
        }
    };
    if !matches!(got, Ok(1)) || hub::is_own(peer) {
        conns.lock().unwrap().remove(&id);
        return;
    }
    stats.active.fetch_add(1, Ordering::SeqCst);

    log!("{peer}: connected (#{id})");
    let t0 = Instant::now();
    let mut s = Session {
        client,
        peer,
        server_addr: server,
        server: None,
        list: vec![],
        opened: HashMap::new(),
        hub,
        stats,
        requests: 0,
        usb_cmds: 0,
        used: false,
        stop,
    };
    let end = match s.serve() {
        Ok(()) => "closed".to_string(),
        // the client hung up (strtt does when it is done, or when it gave up waiting): not an error
        Err(e) if e.kind() == ErrorKind::UnexpectedEof => "the client closed the connection".to_string(),
        Err(e) if e.kind() == ErrorKind::Interrupted => "Stop".to_string(),
        Err(e) if matches!(e.kind(), ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe) => {
            format!("the client broke off the connection ({e})")
        }
        Err(e) => {
            s.stats.error(format!("{peer}: {e}"));
            format!("error: {e}")
        }
    };
    log!(
        "{peer}: #{id} ended after {:.1} s, {} requests and {} USB commands: {end}",
        t0.elapsed().as_secs_f32(),
        s.requests,
        s.usb_cmds
    );
    s.close_all();
    if s.used {
        s.stats.total.fetch_add(1, Ordering::SeqCst);
    } else {
        s.stats.queries.fetch_add(1, Ordering::SeqCst);
    }

    conns.lock().unwrap().remove(&id);
    s.stats.active.fetch_sub(1, Ordering::SeqCst);
}

fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

impl Session {
    /// `n` bytes from the client. A client may wait any time between requests; Stop ends the wait.
    fn read(&mut self, n: usize) -> std::io::Result<Vec<u8>> {
        let mut b = vec![0u8; n];
        let mut got = 0;
        while got < n {
            match self.client.read(&mut b[got..]) {
                Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
                Ok(k) => got += k,
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    if self.stop.load(Ordering::SeqCst) {
                        return Err(std::io::Error::new(ErrorKind::Interrupted, "Stop"));
                    }
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        self.stats.up.fetch_add(n as u64, Ordering::Relaxed);
        Ok(b)
    }

    fn send(&mut self, b: &[u8]) -> std::io::Result<()> {
        self.client.write_all(b)?;
        self.stats.down.fetch_add(b.len() as u64, Ordering::Relaxed);
        Ok(())
    }

    /// status, then the rest (or zeros of `len` on errors, so the client always gets the full size)
    fn answer(&mut self, st: u32, rest: &[u8]) -> std::io::Result<()> {
        let mut b = st.to_le_bytes().to_vec();
        b.extend_from_slice(rest);
        self.send(&b)
    }

    fn serve(&mut self) -> std::io::Result<()> {
        loop {
            let c = self.read(1)?[0];
            // (timed from the first byte of the request)
            let t = Instant::now();
            self.requests += 1;
            if c == cmd::SEND_USB_CMD {
                self.usb_cmds += 1;
            }
            let r = self.request(c);
            let ms = t.elapsed().as_millis();
            match &r {
                // USB commands come by the thousand: only slow or failed ones
                Ok(st) if c == cmd::SEND_USB_CMD && (*st == status::OK && ms < 200) => {}
                Ok(st) => log!("{}: {} -> {} in {ms} ms", self.peer, name(c), status_text(*st)),
                Err(e) => log!("{}: {} -> {e} after {ms} ms", self.peer, name(c)),
            }
            r?;
        }
    }

    /// Read the rest of one request and answer it; returns the answer's status
    fn request(&mut self, c: u8) -> std::io::Result<u32> {
        {
            match c {
                cmd::GET_SERVER_VERSION => {
                    self.read(3)?;
                    // API 2 (what OpenOCD needs), version 1.0.0
                    let mut v = vec![];
                    for x in [2u32, 1, 0, 0] {
                        v.extend_from_slice(&x.to_le_bytes());
                    }
                    self.send(&v)?;
                    Ok(status::OK)
                }
                cmd::REFRESH_DEVICE_LIST => {
                    self.read(1)?;
                    self.refresh();
                    self.answer(status::OK, &[])?;
                    // the full scan (with test opens) for the window, after the client has its answer
                    self.hub.rescan(Some(self.server_addr));
                    Ok(status::OK)
                }
                cmd::GET_NB_DEV => {
                    let n = self.list.len() as u32;
                    self.send(&n.to_le_bytes())?;
                    Ok(status::OK)
                }
                cmd::GET_DEV_INFO => {
                    let q = self.read(7)?;
                    let idx = q[0] as usize;
                    match self.list.get(idx).cloned() {
                        Some(e) => {
                            let mut r = vec![0u8; 41];
                            r[0..4].copy_from_slice(&e.id.to_le_bytes());
                            let sb = e.serial.as_bytes();
                            r[4..4 + sb.len().min(31)].copy_from_slice(&sb[..sb.len().min(31)]);
                            r[36..38].copy_from_slice(&e.vid.to_le_bytes());
                            r[38..40].copy_from_slice(&e.pid.to_le_bytes());
                            r[40] = (e.route == Route::InUse) as u8;
                            self.answer(status::OK, &r)?;
                            Ok(status::OK)
                        }
                        None => {
                            self.answer(status::BAD_PARAMETER, &[0u8; 41])?;
                            Ok(status::BAD_PARAMETER)
                        }
                    }
                }
                cmd::OPEN_DEV => {
                    let q = self.read(7)?;
                    let dev = le32(&q[3..7]);
                    let (st, conn) = self.open(dev);
                    self.used |= st == status::OK;
                    self.answer(st, &conn.to_le_bytes())?;
                    Ok(st)
                }
                cmd::CLOSE_DEV => {
                    let q = self.read(7)?;
                    let conn = le32(&q[3..7]);
                    let st = self.close(conn);
                    self.answer(st, &[])?;
                    Ok(st)
                }
                cmd::SEND_USB_CMD => {
                    let h = self.read(31)?;
                    let mut head = vec![c];
                    head.extend_from_slice(&h);
                    let size = le32(&head[28..32]) as usize;
                    if size > 1024 * 1024 {
                        return Err(std::io::Error::other("USB command too large"));
                    }
                    let dir = head[24];
                    let data = if dir == crate::usb::DIR_WRITE { self.read(size)? } else { vec![] };
                    let resp = if dir == crate::usb::DIR_WRITE { 0 } else { size };
                    let (st, bytes) = self.usb_cmd(&head, &data, resp);
                    let mut out = bytes;
                    out.resize(resp, 0);
                    self.answer(st, &out)?;
                    Ok(st)
                }
                other => Err(std::io::Error::other(format!(
                    "unknown request 0x{other:02X} (not an ST-LINK client{})",
                    if other.is_ascii_uppercase() { ", maybe a web browser" } else { "" }
                ))),
            }
        }
    }

    /// New merged list for this client (also updates the window's count)
    fn refresh(&mut self) {
        // The server may have stopped or started since the last time: a broken connection is
        // replaced; no server means only USB probes
        // replaced; no server means only USB probes. All within SERVER_BUDGET: strtt waits at most
        // 1 s for the answer and hangs up after that.
        let deadline = Instant::now() + hub::SERVER_BUDGET;
        let mut srv = vec![];
        for _ in 0..2 {
            if self.server.is_none() {
                match hub::server_connect(self.server_addr, deadline) {
                    Ok(s) => self.server = Some(s),
                    Err(e) => {
                        log!("{}: ST-LINK server at {} not used: {e}", self.peer, self.server_addr);
                        break;
                    }
                }
            }
            let Some(s) = self.server.as_mut() else { break };
            match hub::server_list(s, deadline) {
                Ok(l) => {
                    srv = l;
                    break;
                }
                Err(e) => {
                    log!("{}: ST-LINK server list failed: {e}", self.peer);
                    self.server = None;
                }
            }
        }
        self.list = self.hub.scan(&srv, hub::Scan::Client);
    }

    fn open(&mut self, dev: u32) -> (u32, u32) {
        let Some(e) = self.list.iter().find(|e| e.id == dev).cloned() else { return (status::BAD_PARAMETER, 0) };
        match e.route {
            Route::Server(sid) => {
                let Some(s) = self.server.as_mut() else { return (status::TCP_ERROR, 0) };
                let mut q = [0u8; 8];
                q[0] = cmd::OPEN_DEV;
                q[4..8].copy_from_slice(&sid.to_le_bytes());
                match hub::request(s, &q, 8) {
                    Ok(r) if le32(&r) == status::OK => {
                        let id = self.hub.new_connect_id();
                        self.opened.insert(id, Opened::Server(le32(&r[4..8])));
                        (status::OK, id)
                    }
                    Ok(r) => (le32(&r), 0),
                    Err(_) => {
                        self.server = None;
                        (status::TCP_ERROR, 0)
                    }
                }
            }
            Route::Direct => match self.hub.acquire(&e.serial) {
                Ok(h) => {
                    let id = self.hub.new_connect_id();
                    self.opened.insert(id, Opened::Direct(h));
                    (status::OK, id)
                }
                Err(err) => {
                    self.stats.error(format!("{}: cannot open ST-LINK {} ({err})", self.peer, e.serial));
                    (status::OPEN_ERR, 0)
                }
            },
            Route::InUse => (status::OPEN_ERR, 0),
        }
    }

    fn close(&mut self, conn: u32) -> u32 {
        match self.opened.remove(&conn) {
            Some(Opened::Server(sid)) => {
                let Some(s) = self.server.as_mut() else { return status::OK };
                let mut q = [0u8; 8];
                q[0] = cmd::CLOSE_DEV;
                q[4..8].copy_from_slice(&sid.to_le_bytes());
                match hub::request(s, &q, 4) {
                    Ok(r) => le32(&r),
                    Err(_) => {
                        self.server = None;
                        status::OK
                    }
                }
            }
            Some(Opened::Direct(h)) => {
                self.hub.release(&h);
                status::OK
            }
            None => status::BAD_PARAMETER,
        }
    }

    /// Pass a USB command on: to the server (with its connect id) or to the USB probe
    fn usb_cmd(&mut self, head: &[u8], data: &[u8], resp: usize) -> (u32, Vec<u8>) {
        let conn = le32(&head[4..8]);
        match self.opened.get(&conn) {
            Some(Opened::Server(sid)) => {
                let sid = *sid;
                let Some(s) = self.server.as_mut() else { return (status::TCP_ERROR, vec![]) };
                let mut q = head.to_vec();
                q[4..8].copy_from_slice(&sid.to_le_bytes());
                q.extend_from_slice(data);
                match hub::request(s, &q, 4 + resp) {
                    Ok(r) => (le32(&r), r[4..].to_vec()),
                    Err(_) => {
                        self.server = None;
                        (status::TCP_ERROR, vec![])
                    }
                }
            }
            Some(Opened::Direct(h)) if h.gone.load(Ordering::SeqCst) => (status::TIMEOUT, vec![]),
            Some(Opened::Direct(h)) => {
                let mut dev = h.handle.lock().unwrap();
                match dev.xfer(&head[8..24], head[24], data, resp) {
                    Ok(b) => (status::OK, b),
                    Err(e) => {
                        self.stats.error(format!("ST-LINK {}: {e}", h.serial));
                        (status::TIMEOUT, vec![])
                    }
                }
            }
            None => (status::BAD_PARAMETER, vec![]),
        }
    }

    /// Connection ended (or Stop): release directly used probes; the server closes its own when
    /// our connection to it closes
    fn close_all(&mut self) {
        for (_, o) in self.opened.drain() {
            if let Opened::Direct(h) = o {
                self.hub.release(&h);
            }
        }
        if let Some(s) = self.server.take() {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
}

fn name(c: u8) -> &'static str {
    match c {
        cmd::REFRESH_DEVICE_LIST => "REFRESH",
        cmd::GET_NB_DEV => "COUNT",
        cmd::GET_DEV_INFO => "DEVICE INFO",
        cmd::OPEN_DEV => "OPEN",
        cmd::CLOSE_DEV => "CLOSE",
        cmd::SEND_USB_CMD => "USB COMMAND",
        cmd::GET_SERVER_VERSION => "VERSION",
        _ => "unknown request",
    }
}

fn status_text(st: u32) -> String {
    match st {
        status::OK => "OK".into(),
        status::TIMEOUT => "error (USB)".into(),
        status::BAD_PARAMETER => "error (bad parameter)".into(),
        status::OPEN_ERR => "error (cannot open)".into(),
        status::TCP_ERROR => "error (ST-LINK server gone)".into(),
        x => format!("status 0x{x:X}"),
    }
}
