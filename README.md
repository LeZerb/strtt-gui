Based on [strtt](https://github.com/phryniszak/strtt) by phryniszak, licensed under the GNU General Public License v3.0.

# strtt GUI

A Windows RTT terminal for STM32 targets via ST-LINK. It shows SEGGER RTT output as text or hex, sends text or raw bytes
back to the target, and reconnects on its own when the target resets or the probe is unplugged. The strtt core and
libusb are built into a single portable exe, so no separate `strtt.exe` and no installation are needed.

## Things that are easy to miss

- **Right-click a byte to align records.** With the line break set to *Fixed length*, right-clicking any received
  byte (hex or character) makes it the first byte of a line, so fixed-size records line up in columns.
- **Rest the pointer for 2 seconds.** Every control shows a one-sentence tooltip, and any character in the output
  (timestamp, hex, text or a non-printable box) is shown twice as large just above it. The magnifier is skipped when
  the font is already large. The delay is `HOVER_DELAY_MS` in `ui/app.js`.
- **Rulers stay on top.** The hex view has an index line with the column offsets (hover shows hex and decimal). In text
  view with fixed-length lines, an editor-style ruler (`0....5....10...15`) replaces it.
- **Hex rows use power-of-two widths.** A row holds the largest power of two bytes (1, 2, 4, 8, 16, 32, …) that fits the
  window, so offsets stay easy to read when you resize.
- **Line breaks are flexible.** Break after LF, CR, NUL, a custom hex byte, a fixed number of bytes, or never.
- **The ST-LINK selection follows the probe.** When a chosen probe is unplugged, its serial is kept as the manual serial
  and it is selected again when it comes back. Connections retry automatically, with an optional no-data watchdog.
- **Probes get names.** Hover a probe in the list for an info card where you can set a nickname. The list shows the
  nickname, otherwise the drive's volume label. Nicknames are saved in `strtt-gui-nicknames.json` and all other settings
  in `strtt-gui-settings.json`, both next to the exe.
- **The "…" menus.** Toolbar buttons that do not fit the window move into a "…" menu, and the "…" above the port field
  sets the ST-LINK server address (default `127.0.0.1`).
- **Ctrl+B** shows or hides the settings panel. The version at its bottom tells you exactly which build you are running.

## Usage (Windows x64)

Put `strtt-gui.exe` and `WebView2Loader.dll` into the same folder and start the exe. No installation needed.
Requires the WebView2 runtime (part of Windows 10/11) and ST's ST-LINK USB driver.

- **ST-LINK**: drop-down of all connected probes. Hovering an entry opens an info card to the right with
  everything that can be read without opening the probe: model, serial number, VID:PID, USB revision,
  driver and version, USB location, virtual COM port, drive and volume label, firmware version and build
  (from DETAILS.TXT), board (from MBED.HTM) and USB interfaces. The card stays open until another probe is
  hovered (or ×, Esc, click elsewhere). “Automatic” uses the first probe found; hovering it highlights the probe
  it would pick (asked from the ST-LINK server, or in libusb order for USB). The serial can also be typed in.
- **Nicknames**: set in the info card. Saved in `strtt-gui-nicknames.json` next to the exe (serial → nickname).
  The list shows nickname, otherwise the volume label, otherwise the model note (e.g. “no mass storage”).
- **Connection**: via the ST-LINK server by default (shared with the IDE, port 7184; the “…” above the port sets
  the server address, default 127.0.0.1), or USB directly, access port
  (e.g. 1 for STM32H7/H5), poll interval.
- **RTT search**: RAM start address and search range in KB.
- **Channels**: which up channel is shown (or all) and which down channel data is sent to.
- **Line break** (in the toolbar above the output; received data, text and hex view): after LF, CR, NUL, a custom hex byte, after a fixed
  number of bytes, or never. For fixed-length lines, “Bytes in first line” aligns the records; right-clicking
  a received byte (hex or character) makes it the first byte of a line. Alignment counts from the start of each connection.
- **Auto-reconnect**: delay between attempts, optional watchdog (reconnect if no data for N s).
  A repeating error is reported only once; the attempt counter is shown in the top bar.
- **Diagnostics**: amount of ST-LINK driver messages (default: all), cycle time and byte counters.
- **Output toolbar** (left to right): line break, hex view, wrap lines │ timestamps, sent data, messages │
  font size, autoscroll │ copy, clear. It stays one row; what does not fit moves, from the left, into the “…” menu.
- **Output**: hex rows hold the largest power of two bytes (1, 2, 4, 8, 16, 32, …) that fits the window width;
  a line break ends a row earlier. An index line with the column offsets stays at the top (hover: hex and decimal).
  In text view with “Fixed length” line breaks, an editor-style ruler (`0....5....10...15`) stays at the top instead. In text view long
  lines wrap (continuation lines start under the data, after the timestamp); “Wrap lines” off keeps them on
  one line with horizontal scrolling. Adjustable font size. Pointing at any character (timestamp, hex or text, also the boxes for
  non-printable bytes) for 2 seconds shows it twice as large just above it.
- Every control has a one-sentence tooltip that appears after hovering it (or its label) for 2 seconds
  (`HOVER_DELAY_MS` in `ui/app.js`, also used by the character magnifier).
- **Ctrl+B** or ☰ shows/hides the settings. All settings are saved in `strtt-gui-settings.json` next to the exe
  and restored on start. A chosen ST-LINK follows the probe: while it is attached it is selected in the list,
  when it disappears its serial becomes the manual serial number, and it is selected again when it comes back
  (the list is checked every 2.5 s).
- Sending: text field (Enter, ↑/↓ history, selectable line ending) and hex field (`01 A0 FF`, `01A0FF`, `0x01,0xA0`).
  Sent data is shown like received data (same layout, blue). Non-printable bytes appear as a one-character box with
  their two hex digits inside (hover for the value).
  All bytes 0x00–0xFF can be sent.

## Building

Windows exe on Linux (Debian/Ubuntu, needs `mingw-w64`, `curl`, `make`, Rust):
```bash
sudo apt install mingw-w64
./scripts/build-windows.sh
```
The script builds a static libusb for mingw once, then the exe
(`src-tauri/target/x86_64-pc-windows-gnu/release/strtt-gui.exe` + `WebView2Loader.dll`).

Tested with Rust 1.97 and mingw-w64 GCC 13 (win32 threads, the Debian/Ubuntu default).

**GitHub**: `.github/workflows/build-windows.yml` runs the same build on every push and pull request
(Ubuntu runner, mingw-w64) and uploads `strtt-gui-win-x64` (exe + `WebView2Loader.dll` + README + LICENSE) as an
artifact under *Actions*. Pushing a tag like `v1.0.0` or `1.0.0` also creates a release with `strtt-gui-win-x64.zip`.
The version shown at the bottom of the settings panel is the tag name for tag builds, otherwise
`git describe` (or `dev`), followed by the short commit hash.
The workflow expects this folder (with `src-tauri/`, `ui/`, `scripts/`) to be the repository root.

Linux (for development): `sudo apt install libwebkit2gtk-4.1-dev libusb-1.0-0-dev`, then `cd src-tauri && cargo run`.
With `STRTT_GUI_DEMO=1` the ST-LINK list shows two example probes and Connect talks to a simulated target
(`STRTT_GUI_DEMO=crash` simulates a crashing core).

## Layout
- `src-tauri/strtt/` – strtt core (upstream commit in `UPSTREAM.txt`); small changes are marked `strtt-gui:`
  (log callback instead of stderr, empty serial allowed, destructor only closes opened probes,
  RTT control block validated before every access so a target reset cannot corrupt memory).
  `strtt_ffi.cpp` is the C interface for Rust.
- `src-tauri/src/worker.rs` – every connection attempt runs in a worker process (the same exe started with
  `--rtt-worker`). If the C/C++ core crashes, only the worker dies and the GUI reconnects.
- `src-tauri/src/core.rs` – Rust wrapper around the core, `main.rs` – GUI side and connect/reconnect loop,
  `stlink.rs` – ST-LINK detection (Windows: cfgmgr32 + drive serial numbers).
- `ui/` – user interface (plain HTML/CSS/JS, no build step).

## License
GPL-3.0, see [LICENSE](https://github.com/LeZerb/strtt-gui/blob/main/LICENSE). The vendored strtt core is
GPL-3.0 as well (`src-tauri/strtt/LICENSE`).
