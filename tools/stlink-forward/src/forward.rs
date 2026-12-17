//! TCP forwarder: accepts connections on `listen` and connects each one to `target`,
//! copying data both ways and counting the bytes.

use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Default)]
pub struct Stats {
    /// client (e.g. the phone) -> target (the ST-LINK server)
    pub up: AtomicU64,
    /// target -> client
    pub down: AtomicU64,
    pub active: AtomicUsize,
    pub total: AtomicU64,
    pub last_error: Mutex<Option<String>>,
}

impl Stats {
    fn error(&self, text: String) {
        *self.last_error.lock().unwrap() = Some(text);
    }
}

/// Open connections (client, target), so Stop can close them
type Conns = Arc<Mutex<HashMap<u64, (TcpStream, TcpStream)>>>;

pub struct Forwarder {
    pub stats: Arc<Stats>,
    stop: Arc<AtomicBool>,
    conns: Conns,
    accept: Option<thread::JoinHandle<()>>,
}

impl Forwarder {
    pub fn start(listen: SocketAddr, target: SocketAddr) -> std::io::Result<Forwarder> {
        let listener = TcpListener::bind(listen)?;
        listener.set_nonblocking(true)?;
        let stats = Arc::new(Stats::default());
        let stop = Arc::new(AtomicBool::new(false));
        let conns: Conns = Arc::default();
        let accept = {
            let (stats, stop, conns) = (stats.clone(), stop.clone(), conns.clone());
            thread::spawn(move || accept_loop(listener, target, stats, stop, conns))
        };
        Ok(Forwarder { stats, stop, conns, accept: Some(accept) })
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        for (_, (c, t)) in self.conns.lock().unwrap().drain() {
            let _ = c.shutdown(Shutdown::Both);
            let _ = t.shutdown(Shutdown::Both);
        }
        if let Some(h) = self.accept.take() {
            let _ = h.join();
        }
    }
}

impl Drop for Forwarder {
    fn drop(&mut self) {
        self.stop();
    }
}

fn accept_loop(listener: TcpListener, target: SocketAddr, stats: Arc<Stats>, stop: Arc<AtomicBool>, conns: Conns) {
    let mut next_id = 0u64;
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((client, peer)) => {
                next_id += 1;
                let id = next_id;
                let (stats, conns) = (stats.clone(), conns.clone());
                thread::spawn(move || handle(id, client, peer, target, stats, conns));
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(50)),
            Err(e) => {
                stats.error(format!("accept failed: {e}"));
                thread::sleep(Duration::from_millis(200));
            }
        }
    }
}

fn handle(id: u64, client: TcpStream, peer: SocketAddr, target: SocketAddr, stats: Arc<Stats>, conns: Conns) {
    let _ = client.set_nonblocking(false);
    let server = match TcpStream::connect_timeout(&target, Duration::from_secs(2)) {
        Ok(s) => s,
        Err(e) => {
            stats.error(format!("{peer}: cannot reach {target} ({e}). Is the ST-LINK server running?"));
            return;
        }
    };
    // The ST-LINK protocol sends many small request/response pairs: no Nagle delay
    let _ = client.set_nodelay(true);
    let _ = server.set_nodelay(true);
    let clone = |s: &TcpStream| s.try_clone().ok();
    let (Some(c_up), Some(s_up), Some(c_reg), Some(s_reg)) = (clone(&client), clone(&server), clone(&client), clone(&server)) else {
        stats.error(format!("{peer}: could not set up the connection"));
        return;
    };
    conns.lock().unwrap().insert(id, (c_reg, s_reg));
    stats.active.fetch_add(1, Ordering::SeqCst);
    stats.total.fetch_add(1, Ordering::SeqCst);

    let up = {
        let stats = stats.clone();
        thread::spawn(move || pump(c_up, s_up, &stats.up))
    };
    pump(server, client, &stats.down);
    let _ = up.join();

    conns.lock().unwrap().remove(&id);
    stats.active.fetch_sub(1, Ordering::SeqCst);
}

/// Copy `from` -> `to` until one side closes, then close both (so the other direction ends too)
fn pump(mut from: TcpStream, mut to: TcpStream, counter: &AtomicU64) {
    let mut buf = [0u8; 16 * 1024];
    loop {
        match from.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if to.write_all(&buf[..n]).is_err() {
                    break;
                }
                counter.fetch_add(n as u64, Ordering::Relaxed);
            }
        }
    }
    let _ = from.shutdown(Shutdown::Both);
    let _ = to.shutdown(Shutdown::Both);
}
