//! stlink-forward: makes the ST-LINK server on this PC reachable from the network.
//!
//! ST's ST-LINK server only accepts connections from the PC itself (127.0.0.1). This tool listens
//! on a network interface and passes every connection on to the local server, for example so that
//! strtt-gui on an Android phone can use an ST-LINK plugged into this PC.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod forward;
mod settings;

use eframe::egui;
use forward::Forwarder;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::Ordering;
use std::time::Duration;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("ST-LINK server forwarder")
            .with_inner_size([460.0, 360.0])
            .with_min_inner_size([400.0, 320.0]),
        ..Default::default()
    };
    eframe::run_native("stlink-forward", options, Box::new(|_cc| Ok(Box::new(App::new()))))
}

/// A listen address choice: IP and a label for the drop-down
#[derive(Clone, PartialEq)]
struct Iface {
    ip: IpAddr,
    /// adapter name ("" for all interfaces)
    name: String,
    /// Some("Ethernet" / "Wi-Fi") for a connected physical adapter, None for virtual ones (VPN, Hyper-V,
    /// WSL, VirtualBox, …) and "all interfaces"
    kind: Option<&'static str>,
    label: String,
}

/// "Ethernet" or "Wi-Fi" if the adapter is real, connected hardware of that kind
#[cfg(windows)]
fn physical_kind(i: &if_addrs::Interface) -> Option<&'static str> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetIfEntry2, IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211, MIB_IF_ROW2};
    use windows_sys::Win32::NetworkManagement::Ndis::MediaConnectStateConnected;
    let mut row: MIB_IF_ROW2 = unsafe { std::mem::zeroed() };
    row.InterfaceIndex = i.index?;
    if unsafe { GetIfEntry2(&mut row) } != 0 {
        return None;
    }
    // InterfaceAndOperStatusFlags: bit 0 HardwareInterface, bit 1 FilterInterface
    let flags = row.InterfaceAndOperStatusFlags._bitfield;
    if flags & 0x01 == 0 || flags & 0x02 != 0 || row.MediaConnectState != MediaConnectStateConnected {
        return None;
    }
    match row.Type {
        IF_TYPE_ETHERNET_CSMACD => Some("Ethernet"),
        IF_TYPE_IEEE80211 => Some("Wi-Fi"),
        _ => None,
    }
}

/// Linux: physical adapters have a device behind them in sysfs
#[cfg(not(windows))]
fn physical_kind(i: &if_addrs::Interface) -> Option<&'static str> {
    let base = std::path::Path::new("/sys/class/net").join(&i.name);
    if !base.join("device").exists() {
        return None;
    }
    Some(if base.join("wireless").exists() || base.join("phy80211").exists() { "Wi-Fi" } else { "Ethernet" })
}

/// "All interfaces" first, then connected physical adapters (Ethernet before Wi-Fi), then the others
fn interfaces() -> Vec<Iface> {
    let mut out = vec![Iface {
        ip: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        name: String::new(),
        kind: None,
        label: "All interfaces (0.0.0.0)".into(),
    }];
    let mut list: Vec<_> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| i.ip().is_ipv4() && !i.is_loopback() && i.is_oper_up())
        .map(|i| {
            let kind = physical_kind(&i);
            let label = match kind {
                Some(k) => format!("{} ({}, {k})", i.ip(), i.name),
                None => format!("{} ({}, virtual)", i.ip(), i.name),
            };
            Iface { ip: i.ip(), name: i.name, kind, label }
        })
        .collect();
    let rank = |i: &Iface| match i.kind {
        Some("Ethernet") => 0,
        Some(_) => 1,
        None => 2,
    };
    list.sort_by_key(|i| (rank(i), i.ip));
    out.extend(list);
    out
}

/// Default when nothing (usable) was saved: the first connected physical adapter, else the first
/// other address; "all interfaces" only if there is nothing else (it may also clash with the
/// ST-LINK server's own port)
fn default_iface(ifaces: &[Iface]) -> usize {
    ifaces
        .iter()
        .position(|f| f.kind.is_some())
        .unwrap_or(if ifaces.len() > 1 { 1 } else { 0 })
}

struct App {
    ifaces: Vec<Iface>,
    iface: usize,
    in_port: String,
    out_port: String,
    fwd: Option<Forwarder>,
    running_text: String,
    error: Option<String>,
}

impl App {
    fn new() -> Self {
        let ifaces = interfaces();
        let saved = settings::load();
        // The saved interface: same address, else the same adapter (its address may have changed, e.g. by
        // DHCP). Otherwise a connected physical adapter (see default_iface).
        let by_ip = |s: &settings::Settings| {
            let ip = s.interface.parse::<IpAddr>().ok()?;
            ifaces.iter().position(|f| f.ip == ip)
        };
        let by_name = |s: &settings::Settings| {
            (!s.interface_name.is_empty()).then(|| ifaces.iter().position(|f| f.name == s.interface_name)).flatten()
        };
        let iface = saved
            .as_ref()
            .and_then(|s| by_ip(s).or_else(|| by_name(s)))
            .unwrap_or_else(|| default_iface(&ifaces));
        let port = |p: Option<u16>| p.filter(|&p| p != 0).unwrap_or(settings::DEFAULT_PORT).to_string();
        App {
            iface,
            in_port: port(saved.as_ref().map(|s| s.in_port)),
            out_port: port(saved.as_ref().map(|s| s.out_port)),
            ifaces,
            fwd: None,
            running_text: String::new(),
            error: None,
        }
    }

    /// Remember the current choices for the next run (ports only if they are valid)
    fn save(&self) {
        let port = |t: &str| t.trim().parse::<u16>().ok().filter(|&p| p != 0).unwrap_or(settings::DEFAULT_PORT);
        let s = settings::Settings {
            interface: self.ifaces[self.iface].ip.to_string(),
            interface_name: self.ifaces[self.iface].name.clone(),
            in_port: port(&self.in_port),
            out_port: port(&self.out_port),
        };
        if let Err(e) = settings::save(&s) {
            eprintln!("{e}");
        }
    }

    fn start(&mut self) {
        self.error = None;
        let (Ok(in_port), Ok(out_port)) = (self.in_port.trim().parse::<u16>(), self.out_port.trim().parse::<u16>()) else {
            self.error = Some("Ports must be numbers from 1 to 65535.".into());
            return;
        };
        if in_port == 0 || out_port == 0 {
            self.error = Some("Ports must be numbers from 1 to 65535.".into());
            return;
        }
        let ip = self.ifaces[self.iface].ip;
        let listen = SocketAddr::new(ip, in_port);
        let target = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), out_port);
        if ip.is_loopback() && in_port == out_port {
            self.error = Some("Listening on 127.0.0.1 with the same port would forward to itself.".into());
            return;
        }
        self.save();
        match Forwarder::start(listen, target) {
            Ok(f) => {
                self.running_text = format!("Forwarding {listen} → {target}");
                self.fwd = Some(f);
            }
            Err(e) => {
                self.error = Some(format!(
                    "Cannot listen on {listen}: {e}. If the port is in use (e.g. by the ST-LINK server itself on \
                     all interfaces), pick a single interface or another listen port."
                ));
            }
        }
    }

    fn stop(&mut self) {
        if let Some(mut f) = self.fwd.take() {
            f.stop();
        }
    }
}

fn bytes(n: u64) -> String {
    const UNITS: [&str; 4] = ["bytes", "KB", "MB", "GB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 { format!("{n} bytes") } else { format!("{v:.1} {} ({n} bytes)", UNITS[u]) }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("ST-LINK server forwarder");
            ui.label("Makes the ST-LINK server on this PC reachable from the network, e.g. for strtt-gui on Android.");
            ui.add_space(8.0);

            let running = self.fwd.is_some();
            ui.add_enabled_ui(!running, |ui| {
                egui::Grid::new("form").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                    ui.label("Listen on interface");
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt("iface")
                            .width(240.0)
                            .selected_text(self.ifaces[self.iface].label.clone())
                            .show_ui(ui, |ui| {
                                for (i, f) in self.ifaces.iter().enumerate() {
                                    ui.selectable_value(&mut self.iface, i, f.label.clone());
                                }
                            });
                        if ui.button("⟳").on_hover_text("Read the network interfaces again").clicked() {
                            let current = self.ifaces[self.iface].clone();
                            self.ifaces = interfaces();
                            self.iface = self.ifaces.iter().position(|f| *f == current).unwrap_or(0);
                        }
                    });
                    ui.end_row();

                    ui.label("Listen port (in)");
                    ui.add(egui::TextEdit::singleline(&mut self.in_port).desired_width(80.0))
                        .on_hover_text("Port the phone connects to (enter it in strtt-gui as the server port).");
                    ui.end_row();

                    ui.label("ST-LINK server port (out)");
                    ui.add(egui::TextEdit::singleline(&mut self.out_port).desired_width(80.0))
                        .on_hover_text("Port of the ST-LINK server on this PC (default 7184).");
                    ui.end_row();
                });
            });

            ui.add_space(8.0);
            if running {
                if ui.button("Stop").clicked() {
                    self.stop();
                }
            } else if ui.button("Start").clicked() {
                self.start();
            }
            ui.add_space(8.0);

            if let Some(f) = &self.fwd {
                let s = &f.stats;
                ui.label(&self.running_text);
                egui::Grid::new("stats").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                    ui.label("Up (to the server)");
                    ui.monospace(bytes(s.up.load(Ordering::Relaxed)));
                    ui.end_row();
                    ui.label("Down (from the server)");
                    ui.monospace(bytes(s.down.load(Ordering::Relaxed)));
                    ui.end_row();
                    ui.label("Connections");
                    ui.monospace(format!(
                        "{} open, {} in total",
                        s.active.load(Ordering::Relaxed),
                        s.total.load(Ordering::Relaxed)
                    ));
                    ui.end_row();
                });
                if let Some(e) = s.last_error.lock().unwrap().clone() {
                    ui.colored_label(egui::Color32::from_rgb(220, 80, 60), format!("Last problem: {e}"));
                }
                ui.ctx().request_repaint_after(Duration::from_millis(250));
            }
            if let Some(e) = &self.error {
                ui.colored_label(egui::Color32::from_rgb(220, 80, 60), e);
            }

            ui.add_space(8.0);
            ui.small(
                "The ST-LINK server has no password: anyone who can reach this port can use the probe. \
                 Use it only in a trusted network. Windows may ask to allow the program through the firewall.",
            );
        });
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.stop();
        self.save();
    }
}
