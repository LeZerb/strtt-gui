//! stlink-forward: makes the ST-LINKs on this PC reachable from the network.
//!
//! ST's ST-LINK server only accepts connections from the PC itself (127.0.0.1). This tool listens
//! on a network interface and answers like an ST-LINK server, for example so that strtt-gui on an
//! Android phone can use an ST-LINK plugged into this PC. Each probe is used through the local
//! ST-LINK server where that offers it (so an IDE can share it), otherwise directly over USB.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod forward;
mod hub;
mod log;
mod settings;
mod usb;

use eframe::egui;
use forward::{Forwarder, Stats};
use hub::{Hub, Route};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

fn main() -> eframe::Result {
    log::init();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("ST-LINK server forwarder")
            // Not resizable: the window sizes itself to its content (see fit_window), this is only
            // the size of the first frame
            .with_inner_size([530.0, 320.0])
            .with_resizable(false)
            // window and taskbar (the icon of the exe itself comes from build.rs)
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../icons/icon.png")).expect("icon.png is valid"),
            ),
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

/// A listen address choice, shown as "description (IP)"
#[derive(Clone, PartialEq)]
struct Iface {
    ip: IpAddr,
    /// adapter name ("" for all interfaces and this PC only)
    name: String,
    /// Some("Ethernet" / "Wi-Fi") for a connected physical adapter, None for virtual ones (VPN, Hyper-V,
    /// WSL, VirtualBox, ...) and "all interfaces"
    kind: Option<&'static str>,
    /// what it is, e.g. "All interfaces", "WLAN, Wi-Fi"
    desc: String,
}

impl Iface {
    /// The complete text (tooltip)
    fn label(&self) -> String {
        format!("{} ({})", self.desc, self.ip)
    }

    /// The text for `width`: a description that is too long ends in "…", the IP always stays whole
    fn label_fitting(&self, ui: &egui::Ui, width: f32) -> String {
        let font = egui::TextStyle::Button.resolve(ui.style());
        let fits = |t: &str| {
            ui.painter().layout_no_wrap(t.to_owned(), font.clone(), egui::Color32::WHITE).size().x <= width
        };
        let full = self.label();
        if fits(&full) {
            return full;
        }
        let mut desc: Vec<char> = self.desc.chars().collect();
        loop {
            desc.pop();
            let cut: String = desc.iter().collect();
            let text = format!("{}\u{2026} ({})", cut.trim_end_matches([' ', ',']), self.ip);
            if desc.is_empty() || fits(&text) {
                return text;
            }
        }
    }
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

/// "All interfaces" and "This PC only" first, then connected physical adapters (Ethernet before
/// Wi-Fi), then the others
fn interfaces() -> Vec<Iface> {
    let fixed = |ip: Ipv4Addr, what: &str| Iface {
        ip: IpAddr::V4(ip),
        name: String::new(),
        kind: None,
        desc: what.to_owned(),
    };
    let mut out = vec![
        fixed(Ipv4Addr::UNSPECIFIED, "All interfaces"),
        // not reachable from the network, to try things on the PC itself
        fixed(Ipv4Addr::LOCALHOST, "This PC only"),
    ];
    let mut list: Vec<_> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| i.ip().is_ipv4() && !i.is_loopback() && i.is_oper_up())
        .map(|i| {
            let kind = physical_kind(&i);
            // (an adapter is often called "Ethernet" itself: not "Ethernet, Ethernet")
            let desc = match kind.unwrap_or("virtual") {
                k if i.name.to_lowercase().contains(&k.to_lowercase()) => i.name.clone(),
                k => format!("{}, {k}", i.name),
            };
            Iface { ip: i.ip(), name: i.name, kind, desc }
        })
        .collect();
    // For tests: STLINK_FORWARD_SIM_IFACES="name=ip;name=ip" adds virtual adapters
    #[cfg(feature = "sim")]
    for (name, ip) in std::env::var("STLINK_FORWARD_SIM_IFACES").unwrap_or_default().split(';').filter_map(|e| e.split_once('=')) {
        list.push(Iface { ip: ip.parse().unwrap(), name: name.into(), kind: None, desc: format!("{name}, virtual") });
    }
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
/// adapter; "all interfaces" only if there is nothing else, and never "this PC only"
fn default_iface(ifaces: &[Iface]) -> usize {
    ifaces
        .iter()
        .position(|f| f.kind.is_some())
        .or_else(|| ifaces.iter().position(|f| !f.ip.is_unspecified() && !f.ip.is_loopback()))
        .unwrap_or(0)
}

struct App {
    ifaces: Vec<Iface>,
    iface: usize,
    in_port: String,
    out_port: String,
    /// Stop still closing connections
    stopping: Option<std::thread::JoinHandle<()>>,
    /// the listen port was set by the user; otherwise it follows the server port (+10000)
    in_port_set: bool,
    fwd: Option<Forwarder>,
    running_text: String,
    /// listening on all interfaces with the ST-LINK server's port (see the note in the window)
    port_note: bool,
    /// Counters of the current or last run (shown also when stopped)
    stats: std::sync::Arc<Stats>,
    error: Option<String>,
    /// ST-LINKs: scans and directly used probes
    hub: Arc<Hub>,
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
const COMBO_WIDTH: f32 = 310.0;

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
        let out_port = saved.as_ref().map(|s| s.out_port).filter(|&p| p != 0).unwrap_or(settings::DEFAULT_PORT);
        // (older versions had 7184 for both: a listen port equal to the server port becomes the default)
        let in_port = saved
            .as_ref()
            .map(|s| s.in_port)
            .filter(|&p| p != 0 && p != out_port)
            .unwrap_or_else(|| settings::default_listen(out_port));
        App {
            iface,
            in_port: in_port.to_string(),
            out_port: out_port.to_string(),
            in_port_set: in_port != settings::default_listen(out_port),
            stopping: None,
            ifaces,
            fwd: None,
            running_text: String::new(),
            port_note: false,
            stats: Default::default(),
            error: None,
            hub: {
                let hub = Arc::new(Hub::default());
                hub.rescan(None); // stopped: only the probes that can be used directly count
                hub.watch(); // and again whenever an ST-LINK is plugged in or unplugged
                hub
            },
            row_width: 450.0,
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
        if in_port == out_port {
            self.error = Some(format!(
                "The listen port and the ST-LINK server port must differ (the forwarder would answer itself). \
                 Suggested listen port: {}.",
                settings::default_listen(out_port)
            ));
            return;
        }
        self.save();
        match Forwarder::start(listen, target, self.hub.clone()) {
            Ok(f) => {
                self.hub.rescan(Some(target));
                // U+2192 (arrow) comes from the Hack font (see fonts())
                self.running_text = format!("Forwarding {listen} \u{2192} {target}");
                self.port_note = in_port == settings::DEFAULT_PORT && (ip.is_unspecified() || ip.is_loopback());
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

    /// Stop in the background: the window never waits for connections to end
    fn stop(&mut self) {
        if let Some(mut f) = self.fwd.take() {
            let hub = self.hub.clone();
            self.stopping = Some(std::thread::spawn(move || {
                f.stop();
                hub.rescan(None);
            }));
        }
    }

    fn is_stopping(&mut self) -> bool {
        if self.stopping.as_ref().is_some_and(|h| h.is_finished()) {
            self.stopping = None;
        }
        self.stopping.is_some()
    }

    /// The ST-LINK server's address while started (None when stopped)
    fn server(&self) -> Option<SocketAddr> {
        let port = self.out_port.trim().parse::<u16>().ok()?;
        self.fwd.as_ref().map(|_| SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port))
    }

    /// "available/all" and one line per probe for the tooltip
    fn stlinks(&self) -> (String, String) {
        let last = self.hub.last.lock().unwrap().clone();
        let Some(list) = last else { return ("\u{2026}".into(), "Looking for ST-LINKs \u{2026}".into()) };
        // stopped, nothing can be used from the network (and nothing was checked)
        if self.fwd.is_none() {
            let mut tip: String = list.iter().map(|e| format!("{}  {}\n", e.serial, e.model())).collect();
            if list.is_empty() {
                tip = "No ST-LINK found.\n".into();
            }
            tip += "\n0 because it is stopped: press Start to make them available.";
            return (format!("0/{}", list.len()), tip);
        }
        let avail = list.iter().filter(|e| e.available()).count();
        let mut tip = String::new();
        for e in &list {
            let how = match e.route {
                Route::Server(_) => "via the ST-LINK server".to_string(),
                Route::Direct if e.users > 0 => format!("direct (USB), used by {} connection(s)", e.users),
                Route::Direct => "direct (USB)".to_string(),
                Route::InUse => "in use by another program".to_string(),
            };
            tip += &format!("{}  {}: {how}\n", e.serial, e.model());
        }
        if list.is_empty() {
            tip = "No ST-LINK found.\n".into();
        }
        (format!("{avail}/{}", list.len()), tip.trim_end().to_string())
    }
}

/// Narrow square refresh button. The circular arrow U+27F3 comes from emoji-icon-font (see fonts()).
fn refresh_button(ui: &mut egui::Ui, tip: &str) -> egui::Response {
    let h = ui.spacing().interact_size.y;
    ui.add(egui::Button::new("\u{27F3}").min_size(egui::vec2(h, h))).on_hover_text(tip)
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
            let stopping = self.is_stopping();
            ui.vertical(|ui| {
                // Texts wrap to the width of the form below (measured in the last frame)
                ui.set_max_width(self.row_width);
                ui.heading("ST-LINK server forwarder");
                ui.label(
                    "Makes the ST-LINKs on this PC reachable from the network, e.g. for strtt-gui on Android: \
                     through the ST-LINK server where it offers them, otherwise directly over USB.",
                );
            });
            ui.add_space(8.0);

            let mut start_stop = false;
            let mut rescan = false;
            let form = egui::Grid::new("form").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                ui.add_enabled(!running, egui::Label::new("Listen on interface"));
                let row = ui.add_enabled_ui(!running, |ui| {
                    ui.horizontal(|ui| {
                        let full = self.ifaces[self.iface].label();
                        // Long descriptions are shortened (see label_fitting) instead of widening the
                        // window: the combo box gets a fixed width, its text what padding and arrow leave
                        let sp = ui.spacing();
                        let text_w = COMBO_WIDTH - 2.0 * sp.button_padding.x - sp.icon_width - sp.icon_spacing - 1.0;
                        let shown = self.ifaces[self.iface].label_fitting(ui, text_w);
                        let size = egui::vec2(COMBO_WIDTH, ui.spacing().interact_size.y);
                        ui.allocate_ui(size, |ui| {
                            egui::ComboBox::from_id_salt("iface")
                                .width(COMBO_WIDTH)
                                .truncate()
                                .selected_text(shown)
                                .show_ui(ui, |ui| {
                                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                                    let w = ui.available_width() - 2.0 * ui.spacing().button_padding.x - 1.0;
                                    for (i, f) in self.ifaces.iter().enumerate() {
                                        ui.selectable_value(&mut self.iface, i, f.label_fitting(ui, w))
                                            .on_hover_text(f.label());
                                    }
                                })
                                .response
                                .on_hover_text(full);
                        });
                        if refresh_button(ui, "Refresh list of network adapters").clicked() {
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
                if ui
                    .add_enabled(!running, egui::TextEdit::singleline(&mut self.in_port).desired_width(80.0))
                    .on_hover_text(
                        "Port the phone connects to (enter it in strtt-gui as the server port). \
                         By default 10000 above the ST-LINK server port.",
                    )
                    .changed()
                {
                    self.in_port_set = true;
                }
                ui.end_row();

                ui.add_enabled(!running, egui::Label::new("ST-LINK server port (out)"));
                ui.horizontal(|ui| {
                    let port = ui
                        .add_enabled(!running, egui::TextEdit::singleline(&mut self.out_port).desired_width(80.0))
                        .on_hover_text("Port of the ST-LINK server on this PC (default 7184).");
                    // the listen port follows, unless it was set by hand
                    if port.changed() && !self.in_port_set {
                        if let Ok(p) = self.out_port.trim().parse::<u16>() {
                            self.in_port = settings::default_listen(p).to_string();
                        }
                    }
                    // Start/Stop and the ST-LINK refresh button right-aligned, that one under the
                    // adapters' refresh button
                    let h = ui.spacing().interact_size.y;
                    let gap = ui.spacing().item_spacing.x;
                    let used = port.rect.width() + gap;
                    ui.add_space((row_w - used - START_STOP_WIDTH - gap - h).max(0.0));
                    let text = if running { "Stop" } else { "Start" };
                    start_stop = ui
                        .add_enabled(!stopping, egui::Button::new(text).min_size(egui::vec2(START_STOP_WIDTH, h)))
                        .clicked();
                    if refresh_button(ui, "Look for ST-LINKs again").clicked() {
                        rescan = true;
                    }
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
            if rescan {
                self.hub.rescan(self.server());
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
                let status = if running {
                    self.running_text.as_str()
                } else if self.stopping.is_some() {
                    "Stopping \u{2026}"
                } else {
                    "Not forwarding"
                };
                ui.label(egui::RichText::new(status).size(STATUS_SIZE));
                let (count, tip) = self.stlinks();
                egui::Grid::new("stats").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                    // hovering the label or the count lists every ST-LINK and how it is used
                    let hover = |t: egui::RichText| egui::Label::new(t).selectable(false).sense(egui::Sense::hover());
                    ui.add(hover("ST-LINKs available".into())).on_hover_text(&tip);
                    ui.add(hover(egui::RichText::new(count).monospace())).on_hover_text(&tip);
                    ui.end_row();
                    ui.label("Up (to the ST-LINKs)");
                    ui.monospace(bytes(s.up.load(Ordering::Relaxed)));
                    ui.end_row();
                    ui.label("Down (from the ST-LINKs)");
                    ui.monospace(bytes(s.down.load(Ordering::Relaxed)));
                    ui.end_row();
                    ui.label("Connections");
                    let queries = s.queries.load(Ordering::Relaxed);
                    ui.monospace(format!(
                        "{} open, {} in total{}",
                        s.active.load(Ordering::Relaxed),
                        s.total.load(Ordering::Relaxed),
                        if queries > 0 { format!(", {queries} list queries") } else { String::new() }
                    ))
                    .on_hover_text(
                        "In total: connections that used an ST-LINK.\nList queries: connections that only asked \
                         which ST-LINKs there are (strtt-gui does that e.g. for \"Automatic\").",
                    );
                    ui.end_row();
                });
                if let Some(e) = s.last_error.lock().unwrap().clone() {
                    ui.colored_label(egui::Color32::from_rgb(220, 80, 60), format!("Last problem: {e}"));
                }
                if running || self.stopping.is_some() || self.hub.is_scanning() {
                    ui.ctx().request_repaint_after(Duration::from_millis(250));
                }
                if running && self.port_note {
                    ui.colored_label(
                        egui::Color32::from_rgb(200, 150, 40),
                        "The listen port 7184 is the ST-LINK server's own port on this PC, so the ST-LINK server \
                         may not be able to start while this runs. To use the ST-LINK server, stop, pick another \
                         listen port (e.g. 17184) and start again.",
                    );
                }
                if let Some(e) = &self.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 80, 60), e);
                }

                ui.add_space(8.0);
                ui.small(
                    "There is no password: anyone who can reach this port can use the probes. \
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
