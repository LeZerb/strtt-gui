//! ST-LINKs on USB, used directly (without the ST-LINK server). Uses nusb (pure Rust, WinUSB on
//! Windows), so the exe needs no libusb next to it.
//!
//! A client's "USB command" is passed on like the ST-LINK server does it: the 16-byte command to the
//! OUT endpoint, then either the data to write (OUT) or the answer to read (IN). A trace (SWO) read
//! only reads the trace endpoint. The ST-LINK/V1 (different USB framing) is not supported.

use std::time::Duration;

pub const ST_VID: u16 = 0x0483;
const TIMEOUT: Duration = Duration::from_millis(1000);

/// Direction byte of a USB command (as in the ST-LINK server protocol; 1 = read the answer)
pub const DIR_WRITE: u8 = 0;
pub const DIR_TRACE: u8 = 3;

/// Model name for the known ST-LINK product IDs (V2 and later)
pub fn model(pid: u16) -> Option<&'static str> {
    Some(match pid {
        0x3748 => "ST-LINK/V2",
        0x374A | 0x374B => "ST-LINK/V2-1",
        0x3752 => "ST-LINK/V2-1",
        0x374D => "STLINK-V3 (bootloader)",
        0x374E => "STLINK-V3E",
        0x374F => "STLINK-V3SET / V3MINI",
        0x3753 => "STLINK-V3",
        0x3754 => "STLINK-V3E",
        0x3755 => "STLINK-V3PWR (bootloader)",
        0x3757 => "STLINK-V3PWR",
        _ => return None,
    })
}

/// Endpoints (OUT, IN, trace IN): the ST-LINK/V2 differs from the later ones
fn endpoints(pid: u16) -> (u8, u8, u8) {
    if pid == 0x3748 { (0x02, 0x81, 0x83) } else { (0x01, 0x81, 0x82) }
}

/// An ST-LINK seen on USB
pub struct Device {
    pub serial: String,
    pub vid: u16,
    pub pid: u16,
    src: Src,
}

enum Src {
    Usb(nusb::DeviceInfo),
    #[cfg(feature = "sim")]
    Sim { busy: bool },
}

/// Serial number as the ST-LINK server reports it: old ST-LINK/V2 firmware has 12 raw bytes instead
/// of 24 hex digits, the server (and OpenOCD) show those bytes in hex
fn fix_serial(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() == 12 && !chars.iter().all(|c| c.is_ascii_alphanumeric()) {
        chars.iter().map(|&c| format!("{:02X}", c as u32 & 0xFF)).collect()
    } else {
        s.trim().to_string()
    }
}

/// All ST-LINKs on USB (whether they are free or not)
pub fn list() -> Vec<Device> {
    #[cfg(feature = "sim")]
    if let Some(l) = sim::list() {
        return l;
    }
    use nusb::MaybeFuture;
    let Ok(devs) = nusb::list_devices().wait() else { return vec![] };
    devs.filter(|d| d.vendor_id() == ST_VID && model(d.product_id()).is_some())
        .map(|d| Device {
            serial: fix_serial(d.serial_number().unwrap_or("")),
            vid: d.vendor_id(),
            pid: d.product_id(),
            src: Src::Usb(d),
        })
        .collect()
}

/// An ST-LINK plugged in, or unplugged (its serial number)
pub enum Change {
    Plugged,
    Unplugged(String),
}

fn is_stlink(d: &nusb::DeviceInfo) -> bool {
    d.vendor_id() == ST_VID && model(d.product_id()).is_some()
}

/// Call `f` from a thread of its own whenever an ST-LINK is plugged in or unplugged (other USB
/// devices are ignored). Uses the system's notifications, no polling.
pub fn watch(mut f: impl FnMut(Change) + Send + 'static) -> Result<(), String> {
    #[cfg(feature = "sim")]
    if std::env::var_os("STLINK_FORWARD_SIM").is_some() {
        return sim::watch(f);
    }
    use nusb::MaybeFuture;
    use std::collections::HashMap;
    let mut events = nusb::watch_devices().map_err(|e| e.to_string())?;
    // an unplug event only has the device id: remember which ids are ST-LINKs
    let mut known: HashMap<nusb::DeviceId, String> = HashMap::new();
    if let Ok(devs) = nusb::list_devices().wait() {
        for d in devs.filter(is_stlink) {
            known.insert(d.id(), fix_serial(d.serial_number().unwrap_or("")));
        }
    }
    std::thread::spawn(move || {
        while let Some(ev) = next_blocking(&mut events) {
            match ev {
                nusb::hotplug::HotplugEvent::Connected(d) if is_stlink(&d) => {
                    known.insert(d.id(), fix_serial(d.serial_number().unwrap_or("")));
                    f(Change::Plugged);
                }
                nusb::hotplug::HotplugEvent::Disconnected(id) => {
                    if let Some(serial) = known.remove(&id) {
                        f(Change::Unplugged(serial));
                    }
                }
                _ => {}
            }
        }
    });
    Ok(())
}

/// Wait for the next item of a stream (this thread does nothing else)
fn next_blocking<S: futures_core::Stream + Unpin>(s: &mut S) -> Option<S::Item> {
    use std::sync::Arc;
    use std::task::{Context, Poll, Wake, Waker};
    struct Unpark(std::thread::Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    loop {
        match std::pin::Pin::new(&mut *s).poll_next(&mut cx) {
            Poll::Ready(v) => return v,
            Poll::Pending => std::thread::park(),
        }
    }
}

/// An opened ST-LINK (its interface claimed: no other program can use it meanwhile)
pub struct Handle {
    inner: Inner,
}

enum Inner {
    Usb {
        out: nusb::Endpoint<nusb::transfer::Bulk, nusb::transfer::Out>,
        inp: nusb::Endpoint<nusb::transfer::Bulk, nusb::transfer::In>,
        trace: Option<nusb::Endpoint<nusb::transfer::Bulk, nusb::transfer::In>>,
        // keeps the interface claimed
        _iface: nusb::Interface,
    },
    #[cfg(feature = "sim")]
    Sim,
}

impl Device {
    /// Open and claim the probe. Fails if another program (the ST-LINK server, an IDE) has it.
    pub fn open(&self) -> Result<Handle, String> {
        match &self.src {
            Src::Usb(info) => {
                use nusb::MaybeFuture;
                let dev = info.open().wait().map_err(|e| format!("open: {e}"))?;
                let iface = dev.claim_interface(0).wait().map_err(|e| format!("claim: {e}"))?;
                let (tx, rx, tr) = endpoints(self.pid);
                let out = iface.endpoint(tx).map_err(|e| format!("endpoint {tx:#04x}: {e}"))?;
                let inp = iface.endpoint(rx).map_err(|e| format!("endpoint {rx:#04x}: {e}"))?;
                let trace = iface.endpoint(tr).ok();
                Ok(Handle { inner: Inner::Usb { out, inp, trace, _iface: iface } })
            }
            #[cfg(feature = "sim")]
            Src::Sim { busy } => {
                // STLINK_FORWARD_SIM_OPEN_MS: a slow open, as WinUSB's can be
                let ms = std::env::var("STLINK_FORWARD_SIM_OPEN_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
                std::thread::sleep(Duration::from_millis(ms));
                if *busy { Err("in use (simulated)".into()) } else { Ok(Handle { inner: Inner::Sim }) }
            }
        }
    }
}

fn read(ep: &mut nusb::Endpoint<nusb::transfer::Bulk, nusb::transfer::In>, size: usize) -> Result<Vec<u8>, String> {
    // IN transfers are requested in whole packets; the ST-LINK ends its answer with a short packet
    let mps = ep.max_packet_size().max(1);
    let c = ep.transfer_blocking(nusb::transfer::Buffer::new(size.div_ceil(mps).max(1) * mps), TIMEOUT);
    c.status.map_err(|e| format!("read: {e}"))?;
    let mut v = c.buffer.into_vec();
    if v.len() < size {
        return Err(format!("read: {} of {size} bytes", v.len()));
    }
    v.truncate(size);
    Ok(v)
}

fn write(ep: &mut nusb::Endpoint<nusb::transfer::Bulk, nusb::transfer::Out>, data: &[u8]) -> Result<(), String> {
    let c = ep.transfer_blocking(data.to_vec().into(), TIMEOUT);
    c.status.map_err(|e| format!("write: {e}"))
}

impl Handle {
    /// One USB command: `cmd` (16 bytes), then `data` written (DIR_WRITE) or `size` bytes read
    /// (DIR_READ); DIR_TRACE reads `size` bytes from the trace endpoint. Returns the bytes read.
    pub fn xfer(&mut self, cmd: &[u8], dir: u8, data: &[u8], size: usize) -> Result<Vec<u8>, String> {
        match &mut self.inner {
            Inner::Usb { out, inp, trace, .. } => {
                if dir == DIR_TRACE {
                    let ep = trace.as_mut().ok_or("no trace endpoint")?;
                    return read(ep, size);
                }
                write(out, cmd)?;
                if dir == DIR_WRITE {
                    if !data.is_empty() {
                        write(out, data)?;
                    }
                    Ok(vec![])
                } else if size > 0 {
                    read(inp, size)
                } else {
                    Ok(vec![])
                }
            }
            #[cfg(feature = "sim")]
            Inner::Sim => Ok(sim::answer(cmd, dir, size)),
        }
    }
}

/// Simulated ST-LINKs for tests without hardware (cargo feature "sim"): the file named by
/// STLINK_FORWARD_SIM lists one serial number per line, "!" after it marks a probe that another
/// program uses. The file is read on every scan, so probes can come and go. STLINK_FORWARD_SIM_OPEN_MS
/// makes each open take that long.
#[cfg(feature = "sim")]
mod sim {
    use super::*;
    pub fn list() -> Option<Vec<Device>> {
        let path = std::env::var_os("STLINK_FORWARD_SIM")?;
        let text = std::fs::read_to_string(path).unwrap_or_default();
        Some(
            text.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(|l| Device {
                    serial: l.trim_end_matches('!').to_string(),
                    vid: ST_VID,
                    pid: 0x374B,
                    src: Src::Sim { busy: l.ends_with('!') },
                })
                .collect(),
        )
    }
    /// Plug events from the file's changes (checked every 200 ms)
    pub fn watch(mut f: impl FnMut(Change) + Send + 'static) -> Result<(), String> {
        let serials = || -> Vec<String> { list().unwrap_or_default().into_iter().map(|d| d.serial).collect() };
        let mut before = serials();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(200));
            let now = serials();
            for s in before.iter().filter(|s| !now.contains(s)) {
                f(Change::Unplugged(s.clone()));
            }
            if now.iter().any(|s| !before.contains(s)) {
                f(Change::Plugged);
            }
            before = now;
        });
        Ok(())
    }
    /// Read answer: the command's first byte, then 0x5A, 0x5B, ... (written data is dropped)
    pub fn answer(cmd: &[u8], dir: u8, size: usize) -> Vec<u8> {
        if dir == DIR_WRITE {
            return vec![];
        }
        (0..size).map(|i| if i == 0 { cmd.first().copied().unwrap_or(0) } else { 0x59u8.wrapping_add(i as u8) }).collect()
    }
}
