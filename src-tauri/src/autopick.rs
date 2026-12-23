//! Which ST-LINK would "Automatic" pick? Mirrors what the core does when no
//! serial number is set:
//! - via the ST-LINK server: the first device in the server's list with a
//!   known VID:PID (and the connection fails if that one is in exclusive use),
//! - via USB: the first device in libusb order with a known VID:PID that can
//!   be opened.

use serde::Serialize;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

const ST_VID: u16 = 0x0483;
const PIDS: [u16; 10] = [0x3748, 0x374B, 0x3752, 0x374D, 0x374E, 0x374F, 0x3753, 0x3754, 0x3755, 0x3757];

#[derive(Serialize, Debug, Default)]
pub struct AutoPick {
    /// Serial number of the probe that would be picked (empty if none)
    pub serial: String,
    /// Probe is in exclusive use by another program (server mode only)
    pub used: bool,
    /// Explanation when nothing would be picked
    pub note: String,
}

extern "C" {
    fn strtt_usb_first_serial(out: *mut std::os::raw::c_char, out_len: std::os::raw::c_int) -> std::os::raw::c_int;
}

fn usb() -> AutoPick {
    let mut buf = [0 as std::os::raw::c_char; 128];
    let ok = unsafe { strtt_usb_first_serial(buf.as_mut_ptr(), buf.len() as _) };
    if ok == 0 {
        return AutoPick { note: "No free ST-LINK on USB".into(), ..Default::default() };
    }
    let s = unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) }.to_string_lossy().trim().to_string();
    AutoPick { serial: s, ..Default::default() }
}

fn cmd(s: &mut TcpStream, out: &[u8], resp: usize, status: bool) -> std::io::Result<Vec<u8>> {
    s.write_all(out)?;
    let mut r = vec![0u8; resp];
    s.read_exact(&mut r)?;
    // (the ST-LINK server's "OK" status is 1)
    if status && u32::from_le_bytes([r[0], r[1], r[2], r[3]]) != 1 {
        return Err(std::io::Error::other("server status error"));
    }
    Ok(r)
}

/// A probe in the ST-LINK server's list (also stlink-forward's)
pub struct ServerProbe {
    pub serial: String,
    pub vid: u16,
    pub pid: u16,
    /// in exclusive use by another client
    pub used: bool,
}

/// The ST-LINK server's probe list, in its order (only known ST-LINK models)
pub fn server_list(host: &str, port: u16) -> Result<Vec<ServerProbe>, String> {
    let run = || -> std::io::Result<Vec<ServerProbe>> {
        let ip = crate::core::resolve_host(host, port).map_err(std::io::Error::other)?;
        let addr = SocketAddr::new(ip.parse().map_err(std::io::Error::other)?, port);
        let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(1500))?;
        s.set_read_timeout(Some(Duration::from_secs(2)))?;
        s.set_nodelay(true)?;
        cmd(&mut s, &[0x06, 1, 0, 0], 16, false)?; // server version
        cmd(&mut s, &[0x00, 0], 4, true)?; // refresh device list (keep it)
        let n = cmd(&mut s, &[0x01], 4, false)?;
        let n = u32::from_le_bytes([n[0], n[1], n[2], n[3]]).min(255);
        let mut out = vec![];
        for i in 0..n {
            let mut q = [0u8; 8];
            q[0] = 0x02;
            q[1] = i as u8;
            q[4..8].copy_from_slice(&41u32.to_le_bytes());
            let r = cmd(&mut s, &q, 45, true)?;
            let vid = u16::from_le_bytes([r[40], r[41]]);
            let pid = u16::from_le_bytes([r[42], r[43]]);
            if vid != ST_VID || !PIDS.contains(&pid) {
                continue;
            }
            let raw = &r[8..40];
            let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
            let serial = String::from_utf8_lossy(&raw[..end]).trim().to_string();
            out.push(ServerProbe { serial, vid, pid, used: r[44] != 0 });
        }
        Ok(out)
    };
    run().map_err(|e| format!("ST-LINK server at {host}:{port}: {e}"))
}

fn server(host: &str, port: u16) -> AutoPick {
    match server_list(host, port) {
        Ok(l) => match l.into_iter().next() {
            Some(p) => AutoPick { serial: p.serial, used: p.used, note: String::new() },
            None => AutoPick { note: "No ST-LINK at the server".into(), ..Default::default() },
        },
        Err(_) => AutoPick { note: "ST-LINK server not reachable".into(), ..Default::default() },
    }
}

pub fn pick(tcp: bool, host: &str, port: u16) -> AutoPick {
    #[cfg(not(windows))]
    if std::env::var_os("STRTT_GUI_DEMO").is_some() {
        let first = crate::stlink::list().into_iter().find(|p| !p.serial.is_empty());
        return AutoPick { serial: first.map(|p| p.serial).unwrap_or_default(), ..Default::default() };
    }
    if tcp { server(host, port) } else { usb() }
}
