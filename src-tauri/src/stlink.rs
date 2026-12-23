//! Detects connected ST-LINK probes and collects all information that can be read
//! without opening the probe (the connection may be using it right now).

use serde::Serialize;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct StLinkInfo {
    /// Serial number (empty if the probe reports no valid serial number)
    pub serial: String,
    /// Model name from the USB product ID
    pub model: String,
    /// Short addition for the list, e.g. board name or COM port
    pub hint: String,
    /// All collected details as (label, value)
    pub details: Vec<(String, String)>,
}

pub const ST_VID: u16 = 0x0483;

pub fn model_for_pid(pid: u16) -> Option<&'static str> {
    Some(match pid {
        0x3744 => "ST-LINK/V1",
        0x3748 => "ST-LINK/V2",
        0x374A => "ST-LINK/V2-1",
        0x374B => "ST-LINK/V2-1",
        0x3752 => "ST-LINK/V2-1 (no mass storage)",
        0x374D => "STLINK-V3 (bootloader)",
        0x374E => "STLINK-V3E",
        0x374F => "STLINK-V3SET / V3MINI",
        0x3753 => "STLINK-V3 (2 VCP)",
        0x3754 => "STLINK-V3E (no mass storage)",
        0x3755 => "STLINK-V3PWR (bootloader)",
        0x3757 => "STLINK-V3PWR",
        _ => return None,
    })
}

/// Reads key/value lines from DETAILS.TXT and the board link from MBED.HTM.
#[allow(dead_code)]
pub fn read_drive_files(root: &std::path::Path, details: &mut Vec<(String, String)>) -> Option<String> {
    let mut board = None;
    if let Ok(txt) = std::fs::read_to_string(root.join("DETAILS.TXT")) {
        for line in txt.lines().take(30) {
            if let Some((k, v)) = line.split_once(':') {
                let (k, v) = (k.trim(), v.trim());
                if !k.is_empty() && !v.is_empty() {
                    let key = match k {
                        "Version" => "Firmware".to_string(),
                        "Build" => "Firmware build".to_string(),
                        _ => format!("DETAILS.TXT: {k}"),
                    };
                    details.push((key, v.to_string()));
                }
            }
        }
    }
    if let Ok(htm) = std::fs::read_to_string(root.join("MBED.HTM")) {
        if let Some(i) = htm.to_ascii_lowercase().find("url=") {
            let rest = &htm[i + 4..];
            let url: String = rest.chars().take_while(|c| !matches!(c, '"' | '\'' | '>' | ' ')).collect();
            if !url.is_empty() {
                let seg = url.trim_end_matches('/').rsplit('/').next().unwrap_or("");
                let seg = seg.trim_end_matches(".html").trim_end_matches(".htm");
                if !seg.is_empty() && !seg.contains('?') {
                    board = Some(seg.to_uppercase());
                }
                details.push(("Board link (MBED.HTM)".into(), url));
            }
        }
    }
    board
}

// ---------------------------------------------------------------------------
// Windows: device tree via cfgmgr32, drives via IOCTL_STORAGE_QUERY_PROPERTY
// ---------------------------------------------------------------------------
#[cfg(windows)]
pub fn list() -> Vec<StLinkInfo> {
    win::list()
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::collections::HashMap;
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
    use windows_sys::Win32::Devices::Properties::*;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW, FILE_SHARE_READ, FILE_SHARE_WRITE,
        OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Ioctl::{
        PropertyStandardQuery, StorageDeviceProperty, IOCTL_STORAGE_QUERY_PROPERTY, STORAGE_DEVICE_DESCRIPTOR,
        STORAGE_PROPERTY_QUERY,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;

    const DRIVE_REMOVABLE: u32 = 2;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }
    fn from_wide(buf: &[u16]) -> String {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    }

    fn prop_raw(dev: u32, key: &DEVPROPKEY) -> Option<(u32, Vec<u8>)> {
        unsafe {
            let mut ty: u32 = 0;
            let mut size: u32 = 0;
            let r = CM_Get_DevNode_PropertyW(dev, key, &mut ty, std::ptr::null_mut(), &mut size, 0);
            if r != CR_BUFFER_SMALL || size == 0 {
                return None;
            }
            let mut buf = vec![0u8; size as usize];
            if CM_Get_DevNode_PropertyW(dev, key, &mut ty, buf.as_mut_ptr(), &mut size, 0) != CR_SUCCESS {
                return None;
            }
            Some((ty, buf))
        }
    }
    fn u16s(buf: &[u8]) -> Vec<u16> {
        buf.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
    }
    fn prop_str(dev: u32, key: &DEVPROPKEY) -> Option<String> {
        let (ty, buf) = prop_raw(dev, key)?;
        let s = match ty {
            DEVPROP_TYPE_STRING => from_wide(&u16s(&buf)),
            DEVPROP_TYPE_STRING_LIST => u16s(&buf)
                .split(|&c| c == 0)
                .filter(|p| !p.is_empty())
                .map(String::from_utf16_lossy)
                .collect::<Vec<_>>()
                .join(", "),
            DEVPROP_TYPE_FILETIME if buf.len() >= 8 => {
                // FILETIME -> date (day only)
                let ft = u64::from_le_bytes(buf[..8].try_into().ok()?);
                let secs = (ft / 10_000_000) as i64 - 11_644_473_600;
                let days = secs.div_euclid(86_400);
                let (y, m, d) = civil_from_days(days);
                format!("{y:04}-{m:02}-{d:02}")
            }
            _ => return None,
        };
        let s = s.trim().to_string();
        (!s.is_empty()).then_some(s)
    }
    fn civil_from_days(z: i64) -> (i64, u32, u32) {
        let z = z + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        (if m <= 2 { y + 1 } else { y }, m, d)
    }

    fn device_ids(filter: &str) -> Vec<String> {
        let f = wide(filter);
        let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
        unsafe {
            for _ in 0..3 {
                let mut len: u32 = 0;
                if CM_Get_Device_ID_List_SizeW(&mut len, f.as_ptr(), flags) != CR_SUCCESS || len == 0 {
                    return vec![];
                }
                let mut buf = vec![0u16; len as usize];
                let r = CM_Get_Device_ID_ListW(f.as_ptr(), buf.as_mut_ptr(), len, flags);
                if r == CR_BUFFER_SMALL {
                    continue; // the list changed in the meantime
                }
                if r != CR_SUCCESS {
                    return vec![];
                }
                return buf
                    .split(|&c| c == 0)
                    .filter(|p| !p.is_empty())
                    .map(String::from_utf16_lossy)
                    .collect();
            }
        }
        vec![]
    }

    fn locate(id: &str) -> Option<u32> {
        let w = wide(id);
        let mut dev = 0u32;
        unsafe { (CM_Locate_DevNodeW(&mut dev, w.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) == CR_SUCCESS).then_some(dev) }
    }
    fn children(dev: u32) -> Vec<u32> {
        let mut out = vec![];
        unsafe {
            let mut c = 0u32;
            if CM_Get_Child(&mut c, dev, 0) != CR_SUCCESS {
                return out;
            }
            out.push(c);
            let mut s = c;
            while CM_Get_Sibling(&mut s, s, 0) == CR_SUCCESS {
                out.push(s);
                if out.len() > 32 {
                    break;
                }
            }
        }
        out
    }

    fn hex_after(id: &str, tag: &str) -> Option<u16> {
        let up = id.to_ascii_uppercase();
        let i = up.find(tag)? + tag.len();
        u16::from_str_radix(up.get(i..i + 4)?, 16).ok()
    }

    /// Serial number -> drive letter for all removable drives
    fn removable_drives() -> HashMap<String, String> {
        let mut map = HashMap::new();
        unsafe {
            let mask = GetLogicalDrives();
            for i in 0..26u32 {
                if mask & (1 << i) == 0 {
                    continue;
                }
                let letter = (b'A' + i as u8) as char;
                let root = wide(&format!("{letter}:\\"));
                if GetDriveTypeW(root.as_ptr()) != DRIVE_REMOVABLE {
                    continue;
                }
                let path = wide(&format!("\\\\.\\{letter}:"));
                let h = CreateFileW(path.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(),
                                    OPEN_EXISTING, 0, std::ptr::null_mut());
                if h == INVALID_HANDLE_VALUE {
                    continue;
                }
                let mut q: STORAGE_PROPERTY_QUERY = std::mem::zeroed();
                q.PropertyId = StorageDeviceProperty;
                q.QueryType = PropertyStandardQuery;
                let mut out = vec![0u8; 1024];
                let mut ret: u32 = 0;
                let ok = DeviceIoControl(h, IOCTL_STORAGE_QUERY_PROPERTY, &q as *const _ as *const _,
                                         std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
                                         out.as_mut_ptr() as *mut _, out.len() as u32, &mut ret,
                                         std::ptr::null_mut());
                CloseHandle(h);
                if ok == 0 || (ret as usize) < std::mem::size_of::<STORAGE_DEVICE_DESCRIPTOR>() {
                    continue;
                }
                let desc = &*(out.as_ptr() as *const STORAGE_DEVICE_DESCRIPTOR);
                let off = desc.SerialNumberOffset as usize;
                if off == 0 || off >= ret as usize {
                    continue;
                }
                let s: String = out[off..ret as usize].iter().take_while(|&&b| b != 0).map(|&b| b as char).collect();
                let s = s.trim().to_ascii_uppercase();
                if !s.is_empty() {
                    map.insert(s, format!("{letter}:"));
                }
            }
        }
        map
    }

    fn volume_label(drive: &str) -> Option<String> {
        let root = wide(&format!("{drive}\\"));
        let mut name = [0u16; 261];
        unsafe {
            if GetVolumeInformationW(root.as_ptr(), name.as_mut_ptr(), name.len() as u32, std::ptr::null_mut(),
                                     std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), 0) == 0 {
                return None;
            }
        }
        let s = from_wide(&name);
        (!s.is_empty()).then_some(s)
    }

    fn collect_interfaces(dev: u32, depth: u32, ifaces: &mut Vec<String>, coms: &mut Vec<String>) {
        if depth > 3 {
            return;
        }
        for c in children(dev) {
            let name = prop_str(c, &DEVPKEY_Device_FriendlyName)
                .or_else(|| prop_str(c, &DEVPKEY_Device_BusReportedDeviceDesc))
                .or_else(|| prop_str(c, &DEVPKEY_Device_DeviceDesc));
            if let Some(n) = name {
                if let Some(i) = n.find("(COM") {
                    let com: String = n[i + 1..].chars().take_while(|&ch| ch != ')').collect();
                    coms.push(com);
                }
                let svc = prop_str(c, &DEVPKEY_Device_Service).map(|s| format!(" [{s}]")).unwrap_or_default();
                ifaces.push(format!("{}{n}{svc}", "  ".repeat(depth as usize)));
            }
            collect_interfaces(c, depth + 1, ifaces, coms);
        }
    }

    pub fn list() -> Vec<StLinkInfo> {
        let drives = removable_drives();
        let mut out = vec![];
        for id in device_ids("USB") {
            let up = id.to_ascii_uppercase();
            if up.contains("&MI_") {
                continue; // interfaces of a composite device; the probe itself is listed separately
            }
            let (Some(vid), Some(pid)) = (hex_after(&up, "VID_"), hex_after(&up, "PID_")) else { continue };
            if vid != ST_VID {
                continue;
            }
            let Some(model) = model_for_pid(pid) else { continue };
            let Some(dev) = locate(&id) else { continue };

            let inst = id.rsplit('\\').next().unwrap_or("").to_string();
            // Windows creates a substitute ID containing '&' if the device reports no valid serial number
            let serial = if inst.contains('&') { String::new() } else { inst.clone() };

            let mut d: Vec<(String, String)> = vec![];
            d.push(("Model".into(), model.into()));
            d.push(("Serial number".into(),
                    if serial.is_empty() { format!("none valid (Windows ID {inst})") } else { serial.clone() }));
            d.push(("USB VID:PID".into(), format!("{vid:04X}:{pid:04X}")));
            if let Some(rev) = hex_after(&up, "REV_").or_else(|| {
                prop_str(dev, &DEVPKEY_Device_HardwareIds).and_then(|h| hex_after(&h.to_ascii_uppercase(), "REV_"))
            }) {
                d.push(("USB bcdDevice".into(), format!("{:X}.{:02X}", rev >> 8, rev & 0xFF)));
            }
            for (label, key) in [
                ("Product name (USB)", &DEVPKEY_Device_BusReportedDeviceDesc),
                ("Device name", &DEVPKEY_Device_FriendlyName),
                ("Description", &DEVPKEY_Device_DeviceDesc),
                ("Manufacturer", &DEVPKEY_Device_Manufacturer),
                ("Driver service", &DEVPKEY_Device_Service),
                ("Driver version", &DEVPKEY_Device_DriverVersion),
                ("Driver date", &DEVPKEY_Device_DriverDate),
                ("USB location", &DEVPKEY_Device_LocationInfo),
                ("Location path", &DEVPKEY_Device_LocationPaths),
            ] {
                if let Some(v) = prop_str(dev, key) {
                    if !d.iter().any(|(_, x)| *x == v) {
                        d.push((label.into(), v));
                    }
                }
            }

            let mut ifaces = vec![];
            let mut coms = vec![];
            collect_interfaces(dev, 0, &mut ifaces, &mut coms);
            if !coms.is_empty() {
                d.push(("Virtual COM port".into(), coms.join(", ")));
            }

            let mut board = None;
            if let Some(drive) = (!serial.is_empty()).then(|| drives.get(&serial.to_ascii_uppercase())).flatten() {
                d.push(("Drive".into(), drive.clone()));
                if let Some(l) = volume_label(drive) {
                    d.push(("Volume label".into(), l));
                }
                board = read_drive_files(std::path::Path::new(&format!("{drive}\\")), &mut d);
                if let Some(b) = &board {
                    d.push(("Board".into(), b.clone()));
                }
            }
            if !ifaces.is_empty() {
                d.push(("USB interfaces".into(), ifaces.join("\n")));
            }
            d.push(("Device instance".into(), id.clone()));

            let mut hint = vec![];
            if let Some(b) = board { hint.push(b) }
            if !coms.is_empty() { hint.push(coms.join("/")) }
            out.push(StLinkInfo { serial, model: model.into(), hint: hint.join(" · "), details: d });
        }
        out.sort_by(|a, b| a.serial.cmp(&b.serial));
        out
    }
}

// ---------------------------------------------------------------------------
// Linux: /sys/bus/usb/devices (STRTT_GUI_DEMO=1 shows example probes for UI tests)
// ---------------------------------------------------------------------------
#[cfg(not(windows))]
pub fn list() -> Vec<StLinkInfo> {
    if std::env::var_os("STRTT_GUI_DEMO").is_some() {
        let mut d = demo();
        // demo: STRTT_GUI_DEMO_UNPLUG names a file; while it exists the last probe is "unplugged"
        if std::env::var_os("STRTT_GUI_DEMO_UNPLUG").is_some_and(|f| std::path::Path::new(&f).exists()) {
            d.pop();
        }
        return d;
    }
    let mut out = vec![];
    let Ok(rd) = std::fs::read_dir("/sys/bus/usb/devices") else { return out };
    for e in rd.flatten() {
        let p = e.path();
        let rd = |f: &str| std::fs::read_to_string(p.join(f)).ok().map(|s| s.trim().to_string());
        let (Some(v), Some(pi)) = (rd("idVendor"), rd("idProduct")) else { continue };
        let (Ok(vid), Ok(pid)) = (u16::from_str_radix(&v, 16), u16::from_str_radix(&pi, 16)) else { continue };
        if vid != ST_VID { continue }
        let Some(model) = model_for_pid(pid) else { continue };
        let serial = rd("serial").unwrap_or_default();
        let mut d = vec![("Model".to_string(), model.to_string()), ("Serial number".into(), serial.clone()),
                         ("USB VID:PID".into(), format!("{vid:04X}:{pid:04X}"))];
        for (l, f) in [("USB bcdDevice", "bcdDevice"), ("Product name (USB)", "product"), ("Manufacturer", "manufacturer"),
                       ("USB speed (Mbit/s)", "speed")] {
            if let Some(x) = rd(f) { d.push((l.into(), x)) }
        }
        d.push(("USB location".into(), e.file_name().to_string_lossy().into_owned()));
        out.push(StLinkInfo { serial, model: model.into(), hint: String::new(), details: d });
    }
    out
}

#[cfg(not(windows))]
fn demo() -> Vec<StLinkInfo> {
    let mk = |serial: &str, model: &str, pid: &str, board: &str, com: &str, drive: &str, fw: &str| {
        let d = vec![
            ("Model".to_string(), model.to_string()),
            ("Serial number".into(), serial.into()),
            ("USB VID:PID".into(), format!("0483:{pid}")),
            ("USB bcdDevice".into(), "1.00".into()),
            ("Product name (USB)".into(), "STM32 STLink".into()),
            ("Manufacturer".into(), "STMicroelectronics".into()),
            ("Driver service".into(), "usbccgp".into()),
            ("Driver version".into(), "2.2.0.0".into()),
            ("USB location".into(), "Port_#0003.Hub_#0001".into()),
            ("Virtual COM port".into(), com.into()),
            ("Drive".into(), drive.into()),
            ("Volume label".into(), format!("NOD_{}", board.trim_start_matches("NUCLEO-"))),
            ("Firmware".into(), fw.into()),
            ("Firmware build".into(), "Mar 18 2024 10:12:43".into()),
            ("Board link (MBED.HTM)".into(), format!("https://www.st.com/en/evaluation-tools/{}.html", board.to_lowercase())),
            ("Board".into(), board.into()),
            ("USB interfaces".into(), format!("ST-Link Debug [STLinkWinUSB]\nUSB Mass Storage Device [USBSTOR]\nSTMicroelectronics STLink Virtual COM Port ({com}) [usbser]")),
            ("Device instance".into(), format!("USB\\VID_0483&PID_{pid}\\{serial}")),
        ];
        StLinkInfo { serial: serial.into(), model: model.into(), hint: format!("{board} · {com}"), details: d }
    };
    vec![
        mk("066EFF303435554157105544", "ST-LINK/V2-1", "374B", "NUCLEO-G431RB", "COM5", "E:", "V2J45M31"),
        mk("0029003F3532510C33333430", "STLINK-V3SET / V3MINI", "374F", "NUCLEO-H563ZI", "COM7", "F:", "V3J15M7"),
    ]
}

/// The probes the ST-LINK server (or stlink-forward) offers: what a connection through it can use.
/// A probe on this PC's USB too keeps the details read from there (not on Android: no USB).
pub fn list_server(host: &str, port: u16) -> Result<Vec<StLinkInfo>, String> {
    let local = if cfg!(target_os = "android") { vec![] } else { list() };
    let srv = match crate::autopick::server_list(host, port) {
        Ok(l) => l,
        Err(e) if cfg!(target_os = "android") => return Err(e),
        // the ST-LINK server isn't running (yet): show what is on this PC's USB
        Err(_) => return Ok(local),
    };
    let at = format!("{host}:{port}");
    Ok(srv
        .into_iter()
        .map(|p| {
            let state = if p.used { "in use by another program" } else { "free" };
            match local.iter().find(|l| l.serial.eq_ignore_ascii_case(&p.serial)) {
                Some(l) => {
                    let mut l = l.clone();
                    l.details.push(("ST-LINK server".into(), at.clone()));
                    l.details.push(("State at the server".into(), state.into()));
                    l
                }
                None => {
                    let model = model_for_pid(p.pid).unwrap_or("ST-LINK").to_string();
                    StLinkInfo {
                        serial: p.serial.clone(),
                        model: model.clone(),
                        hint: if p.used { "in use".into() } else { String::new() },
                        details: vec![
                            ("Model".into(), model),
                            ("Serial number".into(), p.serial),
                            ("USB VID:PID".into(), format!("{:04X}:{:04X}", p.vid, p.pid)),
                            ("ST-LINK server".into(), at.clone()),
                            ("State at the server".into(), state.into()),
                        ],
                    }
                }
            }
        })
        .collect())
}
