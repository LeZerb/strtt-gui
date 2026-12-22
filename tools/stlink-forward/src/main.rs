//! stlink-forward: makes the ST-LINK server on this PC reachable from the network.
//!
//! ST's ST-LINK server only accepts connections from the PC itself (127.0.0.1). This tool listens
//! on a network interface and passes every connection on to the local server, for example so that
//! strtt-gui on an Android phone can use an ST-LINK plugged into this PC.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod forward;
mod settings;

use eframe::egui;
use forward::{Forwarder, Stats};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::Ordering;
use std::time::Duration;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("ST-LINK server forwarder")
            // Not resizable: the window sizes itself to its content (see fit_window), this is only
            // the size of the first frame
            .with_inner_size([470.0, 330.0])
            .with_resizable(false),
        ..Default::default()
    };
    eframe::run_native(
        "stlink-forward",
        options,
        Box::new(|cc| {
            cc.egui_ctx.set_fonts(fonts());
            Ok(Box::new(App::new()))
        }),
    )
}

/// egui's built-in fonts, with Hack (also built in, otherwise only used for monospace text) as the
/// last fallback for normal text. Ubuntu-Light, the main font, has no arrows. Checked in the font
/// files' character tables: the refresh symbol U+27F3 comes from emoji-icon-font (an egui fallback
/// font, enabled by the "monochrome_emoji_fonts" feature), the arrow U+2192 in the status line from
/// Hack (none of the fonts before it has one).
fn fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        f.push("Hack".to_owned());
    }
    fonts
}

/// A listen address choice: IP and a label for the drop-down
#[derive(Clone, PartialEq)]
struct Iface {
    ip: IpAddr,
    /// adapter name ("" for all interfaces)
    name: String,
    /// Some("Ethernet" / "Wi-Fi") for a connected physical adapter, None for virtual ones (VPN, Hyper-V,
    /// WSL, VirtualBox, ...) and "all interfaces"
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
    /// Counters of the current or last run (shown also when stopped)
    stats: std::sync::Arc<Stats>,
    error: Option<String>,
    /// Width of the interface row (drop-down and refresh button) in the last frame: the content
    /// width that the texts wrap to, and where the Start/Stop button ends
    row_width: f32,
}

/// Size of the "Not forwarding" / "Forwarding ..." line, between the normal text (12.5) and the
/// heading (18)
const STATUS_SIZE: f32 = 15.0;
/// Start and Stop have the same width, so the button doesn't move
const START_STOP_WIDTH: f32 = 60.0;
/// Width of the interface drop-down
const COMBO_WIDTH: f32 = 240.0;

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
            stats: Default::default(),
            error: None,
            row_width: 380.0,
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
                // U+2192 (arrow) comes from the Hack font (see fonts())
                self.running_text = format!("Forwarding {listen} \u{2192} {target}");
                self.stats = f.stats.clone();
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

/// Narrow square refresh button next to the interface list. The circular arrow U+27F3 comes from
/// emoji-icon-font (see fonts()).
fn refresh_button(ui: &mut egui::Ui) -> egui::Response {
    let h = ui.spacing().interact_size.y;
    ui.add(egui::Button::new("\u{27F3}").min_size(egui::vec2(h, h))).on_hover_text("Refresh")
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
            let running = self.fwd.is_some();
            ui.vertical(|ui| {
                // Texts wrap to the width of the form below (measured in the last frame)
                ui.set_max_width(self.row_width);
                ui.heading("ST-LINK server forwarder");
                ui.label("Makes the ST-LINK server on this PC reachable from the network, e.g. for strtt-gui on Android.");
            });
            ui.add_space(8.0);

            let mut start_stop = false;
            let form = egui::Grid::new("form").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                ui.add_enabled(!running, egui::Label::new("Listen on interface"));
                let row = ui.add_enabled_ui(!running, |ui| {
                    ui.horizontal(|ui| {
                        let full = self.ifaces[self.iface].label.clone();
                        // Long adapter names end in "…" instead of widening the window: the combo box
                        // only truncates to the space it is given, so give it a fixed width
                        let size = egui::vec2(COMBO_WIDTH, ui.spacing().interact_size.y);
                        ui.allocate_ui(size, |ui| {
                            egui::ComboBox::from_id_salt("iface")
                                .width(COMBO_WIDTH)
                                .truncate()
                                .selected_text(full.clone())
                                .show_ui(ui, |ui| {
                                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                                    for (i, f) in self.ifaces.iter().enumerate() {
                                        ui.selectable_value(&mut self.iface, i, f.label.clone())
                                            .on_hover_text(f.label.clone());
                                    }
                                })
                                .response
                                .on_hover_text(full);
                        });
                        if refresh_button(ui).clicked() {
                            let current = self.ifaces[self.iface].clone();
                            self.ifaces = interfaces();
                            self.iface = self.ifaces.iter().position(|f| *f == current).unwrap_or(0);
                        }
                    })
                    .response
                });
                let row_w = row.inner.rect.width();
                ui.end_row();

                ui.add_enabled(!running, egui::Label::new("Listen port (in)"));
                ui.add_enabled(!running, egui::TextEdit::singleline(&mut self.in_port).desired_width(80.0))
                    .on_hover_text("Port the phone connects to (enter it in strtt-gui as the server port).");
                ui.end_row();

                ui.add_enabled(!running, egui::Label::new("ST-LINK server port (out)"));
                ui.horizontal(|ui| {
                    let port = ui
                        .add_enabled(!running, egui::TextEdit::singleline(&mut self.out_port).desired_width(80.0))
                        .on_hover_text("Port of the ST-LINK server on this PC (default 7184).");
                    // Start/Stop right-aligned under the refresh button
                    let used = port.rect.width() + ui.spacing().item_spacing.x;
                    ui.add_space((row_w - used - START_STOP_WIDTH).max(0.0));
                    let h = ui.spacing().interact_size.y;
                    let text = if running { "Stop" } else { "Start" };
                    start_stop = ui.add(egui::Button::new(text).min_size(egui::vec2(START_STOP_WIDTH, h))).clicked();
                });
                ui.end_row();
            });
            if start_stop {
                if running {
                    self.stop();
                } else {
                    self.start();
                }
            }
            let running = self.fwd.is_some();
            // label column + spacing + interface row
            let content_w = form.response.rect.width();
            if (content_w - self.row_width).abs() > 0.5 {
                self.row_width = content_w;
                ui.ctx().request_repaint();
            }

            let below = ui.vertical(|ui| {
                ui.set_max_width(self.row_width);
                ui.separator();

                // The counters stay visible when stopped (showing the last run, or zero)
                let s = &self.stats;
                let status = if running { self.running_text.as_str() } else { "Not forwarding" };
                ui.label(egui::RichText::new(status).size(STATUS_SIZE));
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
                if running {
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
            fit_window(ui, self.row_width, below.response.rect.bottom());
        });
    }
}

/// Sizes the (not resizable) window to its content: as wide as the form, down to the bottom of the
/// last text. Sizes are in points, so this also fits with Windows text scaling. An error line makes
/// the window taller.
fn fit_window(ui: &egui::Ui, content_w: f32, bottom: f32) {
    // the panel's margin is the same on all sides
    let margin = ui.min_rect().min.to_vec2();
    let want = egui::vec2(content_w + 2.0 * margin.x, bottom + margin.y);
    let have = ui.ctx().content_rect().size();
    if (want - have).abs().max_elem() > 0.5 {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::InnerSize(want));
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.stop();
        self.save();
    }
}
