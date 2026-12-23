//! Settings of the last run, as JSON: `stlink-forward-settings.json` next to the exe on Windows
//! (portable, like strtt-gui), `~/.config/strtt-gui/stlink-forward-settings.json` elsewhere.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The ST-LINK server's port
pub const DEFAULT_PORT: u16 = 7184;

/// Default listen port for a given ST-LINK server port: 10000 above it (17184 for 7184, which is
/// strtt-gui's default on Android), or 10000 below it for ports above 55535. Never the same port:
/// on all interfaces that would reach the forwarder itself.
pub fn default_listen(server: u16) -> u16 {
    if server <= 55535 { server + 10000 } else { server - 10000 }
}
const FILE: &str = "stlink-forward-settings.json";

#[derive(Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// Listen address, e.g. "192.168.1.20" or "0.0.0.0"
    pub interface: String,
    /// Adapter name of that address (e.g. "Ethernet"), used when the address has changed
    #[serde(default)]
    pub interface_name: String,
    pub in_port: u16,
    pub out_port: u16,
}

fn dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        Some(std::env::current_exe().ok()?.parent()?.to_path_buf())
    }
    #[cfg(not(windows))]
    {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("strtt-gui"))
    }
}

pub fn load() -> Option<Settings> {
    let text = std::fs::read_to_string(dir()?.join(FILE)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Write via a temporary file, so a crash never leaves half a file
pub fn save(s: &Settings) -> Result<(), String> {
    let dir = dir().ok_or("no folder for the settings")?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    let text = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    let (path, tmp) = (dir.join(FILE), dir.join(format!("{FILE}.tmp")));
    std::fs::write(&tmp, text)
        .and_then(|_| std::fs::rename(&tmp, &path))
        .map_err(|e| format!("Could not save {}: {e}", path.display()))
}
