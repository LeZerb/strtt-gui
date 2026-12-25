Based on [strtt](https://github.com/phryniszak/strtt) by phryniszak, licensed under the GNU General Public License v3.0.

# strtt GUI

An RTT terminal for STM32 targets via ST-LINK, for Windows, Linux and (network only) Android. It shows SEGGER RTT output as text or hex, sends
text or raw bytes back to the target, and reconnects on its own when the target resets or the probe is unplugged. The
strtt core is built into the program, so no separate `strtt.exe` is needed. On Windows it is a single portable exe.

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
  in `strtt-gui-settings.json`, both next to the exe on Windows and in `~/.config/strtt-gui/` on Linux.
- **The "…" menu.** Toolbar buttons that do not fit the window move into a "…" menu.
- **Ctrl+B** shows or hides the settings panel. The version at its bottom tells you exactly which build you are running.

## Usage (Windows x64)

Put `strtt-gui.exe` and `WebView2Loader.dll` into the same folder and start the exe. No installation needed.
Requires the WebView2 runtime (part of Windows 10/11) and ST's ST-LINK USB driver.

## Usage (Linux x86_64 and aarch64)

Three packages, all with the same program:

- `strtt-gui-linux-<arch>.AppImage`: make it executable (`chmod +x`) and start it. Needs no installation.
- `strtt-gui-linux-<arch>.deb`: `sudo apt install ./strtt-gui-linux-<arch>.deb` (Debian, Ubuntu, Raspberry Pi OS).
  Installs the program, a menu entry and the udev rule for ST-LINK access.
- `strtt-gui-linux-<arch>.tar.gz`: the plain binary. Needs `libwebkit2gtk-4.1-0` and `libusb-1.0-0` installed.

To open an ST-LINK over USB without root, Linux needs the udev rule `49-strtt-stlink.rules` (in the tarball and in
`packaging/linux/`). The .deb installs it. For the AppImage or the tarball, install it once and replug the probe:
```bash
sudo cp 49-strtt-stlink.rules /etc/udev/rules.d/ && sudo udevadm control --reload && sudo udevadm trigger
```
The "ST-LINK server" connection works on Linux too, with ST's ST-LINK server for Linux. The info card shows fewer
details than on Windows (no drive, volume label or firmware files).

## Usage (Android, arm64)

Install `strtt-gui-android-arm64.apk` (allow installing apps from unknown sources). Android does not let the app
open an ST-LINK over USB, so it only connects **through an ST-LINK server on a PC** in the same network. The ST-LINK
is plugged into that PC, and the app reaches it over the network:

1. ST's ST-LINK server only listens on the PC itself (127.0.0.1), so the PC has to offer the probes to the network.
   On Windows the easiest way is `stlink-forward.exe` (in the Windows zip and as its own release file): check the
   network interface (it preselects a connected Ethernet or Wi-Fi adapter; "This PC only (127.0.0.1)" is for trying it on the PC itself), keep the ports (the app connects to the
   listen port 17184, the ST-LINK server has 7184; the listen port follows the server port + 10000 unless it is set
   by hand, and the two must differ), click Start; it
   shows the bytes going up and down while it runs. It answers the app like an ST-LINK server and uses each probe
   through ST's ST-LINK server where that offers it (so an IDE can share the probe), otherwise **directly over USB**,
   so the ST-LINK server does not even have to run. "ST-LINKs available" shows how many probes can be used, e.g. `1/3`;
   hovering it lists each one: via the ST-LINK server, direct (USB), or in use by another program. Stopped, it is
   always `0/…`, since nothing can be used from the network then. "Connections" counts the connections that used a
   probe; those that only asked for the list are counted as list queries. It looks for probes when it
   starts, on Start and Stop, when a client connects, when an ST-LINK is plugged in or unplugged, and on its ⟳ next to
   Start/Stop (the ⟳ next to the network
   interface reads the network adapters again; interface and ports can only be changed while stopped).
   A probe is opened directly only while a client uses it (several clients share it) and is released afterwards; while
   it is used directly, an IDE cannot open it, and the other way around. Only clients like strtt-gui (OpenOCD's
   ST-LINK server client) are supported, not ST's own tools.
   It remembers the interface and ports in `stlink-forward-settings.json` next to the exe, and writes a log to
   `stlink-forward.log` there (connections, each request and how long its answer took, probe searches, USB errors),
   which helps when a connection fails.
   Plain port forwarding (ST-LINK server only) also works, to the same port 17184: on Linux with
   `socat TCP-LISTEN:17184,bind=<PC address>,fork,reuseaddr TCP:127.0.0.1:7184`, or on Windows (as administrator) with
   `netsh interface portproxy add v4tov4 listenaddress=<PC address> listenport=17184 connectaddress=127.0.0.1 connectport=7184`.
2. In the app, enter the PC's address as the server address, in front of the port (17184).

The ST-LINK server protocol has no password: anyone who can reach that port can use the probe. Only forward it in a
trusted network, or use an SSH tunnel instead. On Android a crash in the strtt core closes the app (there is no
separate worker process), and the info card only shows what the server tells: model, serial number and state.

## Using the program

- **ST-LINK**: drop-down of the probes that can be used: those the ST-LINK server (or `stlink-forward`) offers, or
  those on USB. If the server doesn't answer, the desktop shows the ones on USB. Hovering an entry opens an info card to the right with
  everything that can be read without opening the probe: model, serial number, VID:PID, USB revision,
  driver and version, USB location, virtual COM port, drive and volume label, firmware version and build
  (from DETAILS.TXT), board (from MBED.HTM) and USB interfaces. The card stays open until another probe is
  hovered (or ×, Esc, click elsewhere). Hovering the closed field shows the same card for the selected entry, until
  the mouse leaves. “Automatic” uses the first probe found; hovering it highlights the probe it would pick (“Would
  use: …”, asked from the ST-LINK server, or in libusb order for USB), or while connected the one in use (“Using:
  …”). The serial can also be typed in.
- **Nicknames**: set in the info card. Saved in `strtt-gui-nicknames.json` (serial → nickname), in the same folder as
  the settings.
  The list shows nickname, otherwise the volume label, otherwise the model note (e.g. “no mass storage”).
- **Connection**: via the ST-LINK server by default (shared with the IDE; server address, default
  127.0.0.1, and port, default 7184, on Android 17184 for stlink-forward, shown only for this option; a server that
  doesn't answer is given up after 3 s, and Disconnect stops a connection attempt at once), or USB directly, access port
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
- **Ctrl+B** or ☰ shows/hides the settings. All settings are saved in `strtt-gui-settings.json` (Windows: next to the exe,
  Linux: `~/.config/strtt-gui/`) and restored on start. A chosen ST-LINK follows the probe: while it is attached it is selected in the list,
  when it disappears its serial becomes the manual serial number, and it is selected again when it comes back
  (the list is checked every 2.5 s, at the ST-LINK server every 7.5 s and when the list is opened).
- Sending: the small field in front of the text field sends every key at once, without a line ending, and shows the last
  one in teal. Enter sends the selected line ending there; if that is `none`, the selection switches to `\n` until the
  field is left. The arrow keys are sent as terminals do (↑ `1B 5B 41`, ↓ `1B 5B 42`, → `1B 5B 43`, ← `1B 5B 44`),
  Backspace as `08`, Tab as `09` and Esc as `1B`; Shift+Tab leaves the field. Pasting doesn't work in it.
- Text field (Enter sends, selectable line ending; ↑ goes to the start of the line and from there to the previous
  sent text, ↓ to its end and from there to the next one and at last back to the unsent text) and hex field: at the end, a digit fills the byte from the right (`a` shows `0a`, then `3` makes it `a3`)
  and a space or comma starts the next byte. In an existing byte, a digit replaces the one at the cursor and nothing moves;
  a space or comma inserts a `00` there (before the byte if the cursor is at its start, otherwise after it), and the next
  digits replace its two. Backspace and Delete remove whole bytes. At a separator, the
  first press takes out only the separator and the next one the byte; if the cursor moves away instead, the separator
  comes back. Digits filled in by the app are shown in teal. Only hex
  digits, space and comma can be entered; separators are spaces until a comma is entered, then `, ` everywhere (a typed
  space too) until the field is emptied or its whole content replaced.
  Pasted text is cleaned up the same way (`0x01,0xA0` becomes `01, A0`, `01A0FF` becomes `01 A0 FF`).
  **Undo and redo** (Ctrl+Z, and Ctrl+Y or Ctrl+Shift+Z, or the two buttons above Send) work in these two fields without a
  limit, character by character. Both share one history in the order of the changes. Every visible change
  is a step, also sending, going to another sent text and a separator taken out or coming back, but moving the cursor isn't. Undo and
  redo leave the cursor where it is in the content (behind what appears right at it) and restore the place among the sent
  texts. The other input fields have no undo.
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
(`src-tauri/target/x86_64-pc-windows-gnu/release/strtt-gui.exe` + `WebView2Loader.dll`) and the forwarder
`tools/stlink-forward/target/x86_64-pc-windows-gnu/release/stlink-forward.exe` (a single self-contained exe).

Tested with Rust 1.97 and mingw-w64 GCC 13 (win32 threads, the Debian/Ubuntu default).

Linux packages for the machine's own architecture (Debian/Ubuntu, needs Rust; `--bundle` also needs Node.js):
```bash
sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev libusb-1.0-0-dev libxdo-dev libssl-dev librsvg2-dev
./scripts/build-linux.sh            # plain binary: src-tauri/target/release/strtt-gui
./scripts/build-linux.sh --bundle   # also .deb and AppImage in src-tauri/target/release/bundle/
```

Android APK (arm64; needs Rust, Node.js, Java 17, the Android SDK and NDK):
```bash
ANDROID_HOME=~/Android/Sdk NDK_HOME=~/Android/Sdk/ndk/<version> ./scripts/build-android.sh
```
The script builds libusb for Android once, generates the Android project (`src-tauri/gen/android`, not in git),
builds the APK and signs it (see the comment at the top of the script for using your own key):
`src-tauri/target/android/strtt-gui-android-arm64.apk`.

**GitHub**: `.github/workflows/build.yml` runs these builds on every push and pull request: Windows x64 (Ubuntu
runner, mingw-w64), Linux x86_64 and aarch64 (Ubuntu 22.04 runners, so the binaries also run on older
distributions) and Android arm64. Without the optional secrets `ANDROID_KEYSTORE_BASE64`,
`ANDROID_KEYSTORE_PASSWORD` and `ANDROID_KEY_ALIAS`, each run signs the APK with a new key, so an installed app
must be uninstalled before a newer APK can be installed. Under *Actions*, each run offers `strtt-gui-win-x64` (exe + `WebView2Loader.dll` + `stlink-forward.exe` + README + LICENSE)
and the Linux packages as artifacts. Pushing a tag like `v1.0.0` or `1.0.0` also creates a release with
`strtt-gui-win-x64.zip`, `stlink-forward-win-x64.exe`, per Linux architecture the AppImage, the .deb and the tarball, and the Android APK.
The version shown at the bottom of the settings panel is the tag name for tag builds, otherwise
`git describe` (or `dev`), followed by the short commit hash.
The workflow expects this folder (with `src-tauri/`, `ui/`, `scripts/`) to be the repository root.

For development on Linux: `cd src-tauri && cargo run`.
With `STRTT_GUI_DEMO=1` the ST-LINK list shows two example probes and Connect talks to a simulated target
(`STRTT_GUI_DEMO=crash` simulates a crashing core).

## Layout
- `src-tauri/strtt/` – strtt core (upstream commit in `UPSTREAM.txt`); small changes are marked `strtt-gui:`
  (log callback instead of stderr, empty serial allowed, destructor only closes opened probes,
  RTT control block validated before every access so a target reset cannot corrupt memory).
  `strtt_ffi.cpp` is the C interface for Rust.
- `src-tauri/src/worker.rs` – every connection attempt runs in a worker process (on Android in a thread) (the same exe started with
  `--rtt-worker`). If the C/C++ core crashes, only the worker dies and the GUI reconnects.
- `src-tauri/src/core.rs` – Rust wrapper around the core, `lib.rs` – GUI side and connect/reconnect loop (`main.rs` only starts it on the desktop),
  `stlink.rs` – ST-LINK detection (Windows: cfgmgr32 + drive serial numbers, Linux: `/sys/bus/usb/devices`).
- `ui/` – user interface (plain HTML/CSS/JS, no build step).
- `packaging/linux/` – udev rule for ST-LINK access on Linux.
- `icons/strtt-icon.svg` – the program icon, with the variants for strtt GUI, stlink-forward, Android and 16 px as groups
  in one SVG. `scripts/render-icons.py` renders all icon files from it (`src-tauri/icons/`,
  `tools/stlink-forward/icons/`, `packaging/android/res/`).
- `tools/stlink-forward/` – small egui tool that offers the PC's ST-LINKs to the network with the ST-LINK server
  protocol: through the local ST-LINK server or directly over USB (nusb, no libusb). `cargo build --features sim`
  builds it with simulated probes for tests without hardware (see `src/usb.rs`).

## License
GPL-3.0, see [LICENSE](https://github.com/LeZerb/strtt-gui/blob/main/LICENSE). The vendored strtt core is
GPL-3.0 as well (`src-tauri/strtt/LICENSE`).

The lettering of the program icon is based on the font [Teko](https://github.com/googlefonts/teko) (SemiBold) by the
Indian Type Foundry, Copyright 2023 The Teko Project Authors, licensed under the
[SIL Open Font License 1.1](https://github.com/google/fonts/blob/main/ofl/teko/OFL.txt). The letters were lengthened and
converted to paths; the font itself is not included.
