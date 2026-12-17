# strtt GUI

RTT-Terminal für STM32 über ST-LINK mit Auto-Reconnect. Der strtt-Kern
([phryniszak/strtt](https://github.com/phryniszak/strtt): ST-LINK-Treiber aus OpenOCD + RTT-Logik)
und libusb sind direkt in die Exe eingebaut, eine separate `strtt.exe` ist nicht nötig.

## Benutzung (Windows x64)

`strtt-gui.exe` und `WebView2Loader.dll` in denselben Ordner legen und starten. Eine Installation ist nicht nötig.
Voraussetzung ist die WebView2-Runtime (bei Windows 10/11 vorhanden) und der ST-LINK-USB-Treiber von ST.

- **ST-LINK**: Auswahlliste aller angeschlossenen Probes. Beim Überfahren eines Eintrags erscheint rechts
  daneben eine Infokarte mit allem, was sich ohne Öffnen der Probe ermitteln lässt: Modell, Seriennummer,
  VID:PID, USB-Revision, Treiber und Version, USB-Anschluss, virtueller COM-Port, Laufwerk mit Name,
  Firmware-Version und Build (aus DETAILS.TXT), Board (aus MBED.HTM) und die USB-Schnittstellen.
  Die Karte bleibt offen, bis ein anderer ST-LINK überfahren wird (oder ×, Esc, Klick daneben).
  „Automatisch“ nimmt die erste gefundene Probe, die Seriennummer lässt sich auch manuell eingeben.
- **Verbindung**: optional über den ST-LINK-Server (gemeinsame Nutzung mit der IDE, Port 7184), Access Port
  (z. B. 1 für STM32H7/H5), Abfrageintervall.
- **RTT-Suche**: RAM-Startadresse und Suchbereich in KB.
- **Kanäle**: welcher Up-Kanal angezeigt wird (oder alle) und auf welchen Down-Kanal gesendet wird.
- **Auto-Reconnect**: Wartezeit zwischen den Versuchen, optionaler Watchdog (neu verbinden, wenn N s keine Daten kamen).
  Gleiche Fehlermeldungen werden nur einmal angezeigt, der Versuchszähler steht oben in der Statusleiste.
- **Diagnose**: Umfang der Meldungen des ST-LINK-Treibers, Zykluszeit und Datenmengen in der Statusleiste.
- **Strg+B** oder ☰ blendet die Einstellungen aus und ein. Alle Einstellungen werden gespeichert.
- Senden: Textfeld (Enter, ↑/↓ Verlauf, wählbares Zeilenende) und Hex-Feld (`01 A0 FF`, `01A0FF`, `0x01,0xA0`).
  Alle Bytes 0x00–0xFF sind möglich.

## Bauen

Windows-Exe unter Linux (Debian/Ubuntu, benötigt `mingw-w64`, `curl`, `make`, Rust):
```
sudo apt install mingw-w64
./scripts/build-windows.sh
```
Das Skript baut libusb einmalig statisch für mingw und danach die Exe.

Linux (für Entwicklung): `sudo apt install libwebkit2gtk-4.1-dev libusb-1.0-0-dev`, dann `cd src-tauri && cargo run`.
Mit `STRTT_GUI_DEMO=1` zeigt die ST-LINK-Liste zwei Beispiel-Probes.

## Aufbau
- `src-tauri/strtt/` – strtt-Kern (Upstream-Commit in `UPSTREAM.txt`), kleine Anpassungen sind mit `strtt-gui:` markiert:
  Log-Callback statt stderr, leere Seriennummer erlaubt, Destruktor schließt nur geöffnete Probes.
  `strtt_ffi.cpp` ist die C-Schnittstelle für Rust.
- `src-tauri/src/core.rs` – Rust-Hülle um den Kern, `main.rs` – Verbindungs-/Reconnect-Schleife,
  `stlink.rs` – ST-LINK-Erkennung (Windows: cfgmgr32 + Laufwerks-Seriennummern).
- `ui/` – Oberfläche (HTML/CSS/JS ohne Build-Schritt).

## Lizenz
Der strtt-Kern steht unter der GPL-3.0 (siehe [LICENSE](https://github.com/LeZerb/strtt-gui/blob/main/LICENSE)), damit gilt sie auch für die gebaute Exe.
