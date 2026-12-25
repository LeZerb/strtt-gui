"use strict";

const T = window.__TAURI__;
const invoke = T.core.invoke;
const listen = T.event.listen;

const $ = (id) => document.getElementById(id);
const term = $("term");
const STORE_KEY = "strtt-gui-settings-v3";
// One delay for everything that appears when the pointer rests on something
// (tooltips, the character magnifier)
const HOVER_DELAY_MS = 2000;
// Magnifier font size: twice the output font size, kept between MAG_MIN_PX and MAG_MAX_PX,
// but never smaller than the output font itself
const MAG_MIN_PX = 20;
const MAG_MAX_PX = 50;
const FONT_MIN_PX = 4, FONT_MAX_PX = 80; // output font size range
// Keep a position:fixed popup completely inside the window (shrinks it and lets it scroll if needed)
const EDGE = 8;
function clampFixed(el) {
  el.style.maxWidth = `${window.innerWidth - 2 * EDGE}px`;
  el.style.maxHeight = `${window.innerHeight - 2 * EDGE}px`;
  const r = el.getBoundingClientRect();
  const left = Math.max(EDGE, Math.min(r.left, window.innerWidth - r.width - EDGE));
  const top = Math.max(EDGE, Math.min(r.top, window.innerHeight - r.height - EDGE));
  el.style.left = `${left}px`;
  el.style.top = `${top}px`;
}
// Drop-down style popups (position:absolute below their anchor): open upwards when there is
// more room above, and never taller than the room available
function fitDropdown(el, anchor) {
  el.style.top = ""; el.style.bottom = "";
  const a = anchor.getBoundingClientRect();
  const below = window.innerHeight - a.bottom - EDGE - 4, above = a.top - EDGE - 4;
  el.style.maxHeight = "";
  const want = el.scrollHeight;
  if (want > below && above > below) {
    el.style.top = "auto"; el.style.bottom = "calc(100% + 3px)";
    el.style.maxHeight = `${Math.max(60, above)}px`;
  } else {
    el.style.maxHeight = `${Math.max(60, below)}px`;
  }
  el.style.overflowY = "auto";
}
const MAX_ENTRIES = 20000;   // stored entries (for switching between text and hex)
const MAX_DOM_LINES = 8000;  // visible lines in the output

// ---------------------------------------------------------------------------
// Saving and loading settings
// ---------------------------------------------------------------------------
const fields = [...document.querySelectorAll("[data-key]")];

// Settings live in strtt-gui-settings.json (Windows: next to the exe, Linux: ~/.config/strtt-gui;
// older versions used localStorage)
async function loadSettings() {
  let s = null;
  try { s = await invoke("get_settings"); } catch (_) {}
  if (!s || typeof s !== "object") {
    s = {};
    try { s = JSON.parse(localStorage.getItem(STORE_KEY) || "{}"); } catch (_) {}
  }
  // settings version 2: shared connection (ST-LINK server) is the new default, applied once
  if ((s.ver || 1) < 2) { s.tcp = true; s.ver = 2; }
  let android = false;
  try { android = (await invoke("platform")) === "android"; } catch (_) {}
  // On Android the app always goes through stlink-forward on the PC, which listens on 17184 (the
  // ST-LINK server on the PC itself keeps 7184). Settings version 3: a saved 7184 moves to 17184
  // once, so a port set by hand later stays.
  if (android) {
    defaultPort = 17184;
    $("tcpPort").value = String(defaultPort);
    if ((s.ver || 1) < 3 && (s.tcpPort === undefined || String(s.tcpPort) === "7184")) s.tcpPort = String(defaultPort);
  }
  s.ver = 3;
  for (const el of fields) {
    const v = s[el.dataset.key];
    if (v === undefined || (v === "" && el.tagName === "SELECT")) continue;
    if (el.type === "checkbox") el.checked = !!v; else el.value = v;
  }
  if (s.collapsed) document.body.classList.add("collapsed");
  // Android has no USB access to the ST-LINK: only the ST-LINK server connection is possible
  if (android) {
    const tcp = $("tcp");
    tcp.checked = true;
    tcp.disabled = true;
    tcp.closest("label").dataset.tip =
      "On Android only the ST-LINK server connection is available. Set the server address to the PC running stlink-forward.";
    $("tcpPort").dataset.tip = "Port of stlink-forward on the PC (default 17184).";
  }
  return s;
}
let settingsReady = false; // don't overwrite the file before it was read
let defaultPort = 7184; // ST-LINK server port (17184 on Android: stlink-forward, see loadSettings)
let saveTimer = null;
let saveErrShown = false;
function saveSettings() {
  if (!settingsReady) return;
  const s = { ver: 3, collapsed: document.body.classList.contains("collapsed"), probe: ddValue };
  for (const el of fields) s[el.dataset.key] = el.type === "checkbox" ? el.checked : el.value;
  if (eolBefore !== null) s.eol = eolBefore; // only switched for the moment
  clearTimeout(saveTimer);
  saveTimer = setTimeout(async () => {
    try { await invoke("set_settings", { settings: s }); saveErrShown = false; }
    catch (err) { if (!saveErrShown) sysLog("error", "Saving the settings failed: " + err); saveErrShown = true; }
  }, 300);
}

// ---------------------------------------------------------------------------
// Input validation
// ---------------------------------------------------------------------------
const NUM = /^(0x[0-9a-f]+|\d+)$/i;
function parseNum(str) {
  str = str.trim();
  return /^0x/i.test(str) ? parseInt(str.slice(2), 16) : parseInt(str, 10);
}
function validate() {
  const ok = (id, re) => { const el = $(id); const bad = !re.test(el.value.trim()); el.classList.toggle("invalid", bad); return !bad; };
  return [ok("ramstart", NUM), ok("ramsize", NUM), ok("ap", /^\d+$/), ok("interval", /^\d+$/), ok("tcpPort", /^\d+$/), ok("lbByte", /^(0x)?[0-9a-f]{1,2}$/i), ok("lbLen", /^[1-9]\d*$/), ok("lbFirst", /^\d+$/)].every(Boolean);
}
function applyFontSize() {
  const v = Math.min(FONT_MAX_PX, Math.max(FONT_MIN_PX, parseInt($("fontSize").value, 10) || 13));
  if (term.style.getPropertyValue("--term-fs") === v + "px") return;
  term.style.setProperty("--term-fs", v + "px");
  if (typeof refit === "function") refit();
}
// Line wrapping (text view only; hex rows are sized to fit and never wrap)
function applyWrap() {
  const hex = $("optHex").checked;
  $("wrapLbl").hidden = hex;
  term.classList.toggle("nowrap", hex || !$("optWrap").checked);
}
function updateForm() {
  validate();
  applyFontSize();
  applyWrap();
  $("tcpPortRow").hidden = !$("tcp").checked;
  $("stats").hidden = !$("cycle").checked;
  $("lbByteRow").hidden = $("lbMode").value !== "custom";
  $("lbFixedRow").hidden = $("lbMode").value !== "fixed";
  // "First" ranges from 0 to length-1
  const lbLen = Math.max(1, parseInt($("lbLen").value, 10) || 16);
  $("lbFirst").max = String(lbLen - 1);
  if (typeof toolbar !== "undefined") toolbar.layout();
}

// ---------------------------------------------------------------------------
// Terminal
// ---------------------------------------------------------------------------
let entries = [];
let pending = [];
let rafQueued = false;
let r = null; // render state

function resetRenderState() {
  r = { open: null, lines: 0, hexN: hexPerRow() };
}

// Hex rows: the largest power of two (1, 2, 4, 8, 16, 32, …) that fits into the output width
const TS_LEN = 15; // "[HH:MM:SS.mmm] "
let chW = 0, chWFor = "";
function charWidth() {
  const fs = getComputedStyle(term).fontSize;
  if (chW && chWFor === fs) return chW;
  const m = Object.assign(document.createElement("span"), { textContent: "0".repeat(100) });
  m.style.cssText = "position:absolute;visibility:hidden;white-space:pre";
  term.appendChild(m);
  chW = m.getBoundingClientRect().width / 100 || 8;
  chWFor = fs;
  m.remove();
  return chW;
}
function hexPerRow() {
  const cs = getComputedStyle(term);
  const avail = term.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight);
  if (avail <= 0) return 16;
  const chars = Math.floor(avail / charWidth()) - 1; // keep one character spare
  const meta = ($("optTs").checked ? TS_LEN : 0) + 2 + ($("upCh").value === "all" ? 5 : 0);
  // a row is meta + n*3-1 (hex) + 3 (separator) + n (ASCII) = meta + 4n + 2
  const fit = Math.floor((chars - meta - 2) / 4);
  // allowed row widths: powers of two (1, 2, 4, 8, 16, 32, …), the largest that fits
  let n = 1;
  while (n * 2 <= fit) n *= 2;
  return n;
}
// Continuation lines start under the data, not under the timestamp
function setHang(div, len) {
  div.style.setProperty("--h", len + "ch");
}
resetRenderState();

const pad = (n, w = 2) => String(n).padStart(w, "0");
function fmtTs(t) {
  const d = new Date(t);
  return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}.${pad(d.getMilliseconds(), 3)}`;
}
const hex2 = (b) => b.toString(16).toUpperCase().padStart(2, "0");
const toHex = (bytes) => Array.from(bytes, hex2).join(" ");

function newLine(ts, cls) {
  const div = document.createElement("div");
  div.className = "line" + (cls ? " " + cls : "");
  setHang(div, $("optTs").checked ? TS_LEN : 0);
  if ($("optTs").checked) {
    const span = document.createElement("span");
    span.className = "ts";
    span.textContent = `[${fmtTs(ts)}] `;
    div.appendChild(span);
  }
  const txt = document.createTextNode("");
  div.appendChild(txt);
  term.appendChild(div);
  r.lines++;
  return txt;
}
// Non-printable bytes are shown as a box with their two hex digits stacked inside ("tofu"),
// exactly one character wide so monospaced columns stay aligned.
const printable = (b, keepTab) => (b >= 0x20 && b < 0x7f) || (keepTab && b === 0x09);
function tofu(b) {
  const t = document.createElement("span");
  t.className = "tofu";
  const h = hex2(b);
  t.innerHTML = `<i>${h[0]}</i><i>${h[1]}</i>`;
  return t;
}
// Append bytes as ASCII text (runs of printable characters as text, the rest as tofu boxes)
function appendAscii(parent, bytes, keepTab, hide = []) {
  let run = "";
  const flushRun = () => { if (run) { parent.appendChild(document.createTextNode(run)); run = ""; } };
  for (const b of bytes) {
    if (hide.includes(b)) continue;
    if (printable(b, keepTab)) run += String.fromCharCode(b);
    else { flushRun(); parent.appendChild(tofu(b)); }
  }
  flushRun();
}
function hexRow(ts, cls, prefix, part) {
  const txt = newLine(ts, cls);
  const div = txt.parentNode;
  if (prefix) div.insertBefore(document.createTextNode(prefix), txt);
  setHang(div, ($("optTs").checked ? TS_LEN : 0) + prefix.length);
  const h = document.createElement("span");
  h.className = "hex";
  h.textContent = toHex(part).padEnd(r.hexN * 3 - 1, " ");
  const sep = document.createElement("span");
  sep.className = "sep";
  sep.textContent = " │ ";
  const a = document.createElement("span");
  a.className = "asc";
  appendAscii(a, part, false);
  div.insertBefore(h, txt);
  div.insertBefore(sep, txt);
  div.insertBefore(a, txt);
}
function closeOpen() {
  r.open = null;
}

// Line break settings for received data
function lineBreak() {
  const mode = $("lbMode").value;
  if (mode === "lf") return { mode: "byte", byte: 0x0a, hide: [0x0a, 0x0d] };
  if (mode === "cr") return { mode: "byte", byte: 0x0d, hide: [0x0d, 0x0a] };
  if (mode === "nul") return { mode: "byte", byte: 0x00, hide: [0x00] };
  if (mode === "custom") {
    const v = parseInt($("lbByte").value.replace(/^0x/i, ""), 16);
    const byte = Number.isFinite(v) ? v & 0xff : 0x0a;
    return { mode: "byte", byte, hide: [byte] };
  }
  if (mode === "fixed") {
    const len = Math.max(1, parseInt($("lbLen").value, 10) || 16);
    const first = (Math.max(0, parseInt($("lbFirst").value, 10) || 0) % len) || len;
    return { mode: "fixed", len, first, hide: [] };
  }
  return { mode: "none", hide: [] };
}

// One received byte as its own element (fixed-length mode), so a right click can align to it.
// b: a byte value (shown as ASCII/tofu) or a string (shown as is, used for hex digits)
function byteSpan(b, pos, keepTab) {
  const sp = document.createElement("span");
  sp.className = "b";
  sp.dataset.pos = pos;
  if (typeof b === "string") sp.textContent = b;
  else appendAscii(sp, [b], keepTab);
  return sp;
}

// Right click on a received byte (fixed-length line break only): make that byte start a line
term.addEventListener("contextmenu", (ev) => {
  const sp = ev.target.closest(".b[data-pos]");
  if (!sp || $("lbMode").value !== "fixed") return;
  ev.preventDefault();
  const len = Math.max(1, parseInt($("lbLen").value, 10) || 16);
  const pos = parseInt(sp.dataset.pos, 10);
  $("lbFirst").value = String(pos % len); // 0..len-1, 0 = full first line
  saveSettings();
  rerender();
});

// (Re)draw the line that is still being received
function renderOpen(hex, lb) {
  const o = r.open;
  if (!o.el) {
    o.el = document.createElement("div");
    o.el.className = "line";
    term.appendChild(o.el);
    r.lines++;
  }
  const div = o.el;
  div.textContent = "";
  setHang(div, ($("optTs").checked ? TS_LEN : 0) + (hex ? 2 : 0) + o.prefix.length);
  if ($("optTs").checked) {
    const span = document.createElement("span");
    span.className = "ts";
    span.textContent = `[${fmtTs(o.ts)}] `;
    div.appendChild(span);
  }
  if (hex) {
    div.appendChild(document.createTextNode("  " + o.prefix));
    const h = document.createElement("span");
    h.className = "hex";
    const sep = document.createElement("span");
    sep.className = "sep";
    sep.textContent = " │ ";
    const a = document.createElement("span");
    a.className = "asc";
    if (lb.mode === "fixed") {
      // one span per byte, so a right click can align the lines to it
      o.bytes.forEach((b, i) => {
        if (i) h.appendChild(document.createTextNode(" "));
        h.appendChild(byteSpan(hex2(b), o.start + i));
        a.appendChild(byteSpan(b, o.start + i, false));
      });
      const padLen = r.hexN * 3 - 1 - (o.bytes.length * 3 - 1);
      if (padLen > 0) h.appendChild(document.createTextNode(" ".repeat(padLen)));
    } else {
      h.textContent = toHex(o.bytes).padEnd(r.hexN * 3 - 1, " ");
      appendAscii(a, o.bytes, false);
    }
    div.append(h, sep, a);
  } else if (lb.mode === "fixed") {
    div.appendChild(document.createTextNode(o.prefix));
    o.bytes.forEach((b, i) => div.appendChild(byteSpan(b, o.start + i, true)));
  } else {
    if (o.prefix) div.appendChild(document.createTextNode(o.prefix));
    appendAscii(div, o.bytes, true, lb.hide);
  }
}

function renderEntry(e) {
  const hex = $("optHex").checked;
  if (e.kind === "conn") { closeOpen(); return; }
  if (e.kind === "rx") {
    const sel = $("upCh").value;
    if (sel !== "all" && String(e.ch) !== sel) return;
    if (r.open && r.open.ch !== e.ch) closeOpen();
    const lb = lineBreak();
    let dirty = false;
    for (let i = 0; i < e.bytes.length; i++) {
      const b = e.bytes[i];
      const pos = e.pos + i;
      // break before this byte?
      const brk = r.open && ((lb.mode === "fixed" && pos >= lb.first && (pos - lb.first) % lb.len === 0)
        || (hex && r.open.bytes.length >= r.hexN)); // hex rows always wrap at the width (even count); line breaks end them earlier
      if (brk) { if (dirty) renderOpen(hex, lb); dirty = false; closeOpen(); }
      if (!r.open) { r.open = { ch: e.ch, ts: e.ts, start: pos, bytes: [], el: null, prefix: sel === "all" ? `ch${e.ch}│ ` : "" }; }
      r.open.bytes.push(b);
      dirty = true;
      // break after this byte?
      if (lb.mode === "byte" && b === lb.byte) { renderOpen(hex, lb); dirty = false; closeOpen(); }
    }
    if (dirty) renderOpen(hex, lb);
    return;
  }
  if (e.kind === "tx") {
    if (!$("optTx").checked) return;
    closeOpen();
    // Same layout as received data, only the colour differs; non-printable bytes are shown as □
    if (hex) {
      for (let i = 0; i < e.bytes.length; i += r.hexN) hexRow(e.ts, "tx", "  ", e.bytes.subarray(i, i + r.hexN));
    } else {
      const hide = lineBreak().hide; // line break bytes are hidden like in received text
      appendAscii(newLine(e.ts, "tx").parentNode, e.bytes, true, hide);
    }
    return;
  }
  if (e.kind === "log") {
    if (!$("optLog").checked) return; // "Messages" off: only target data and sent data remain
    closeOpen();
    const cls = e.level === "strtt" ? "log" : e.level;
    newLine(e.ts, cls).data = (e.level === "strtt" ? "ST-LINK: " : "— ") + e.text;
  }
}

// Hex view: index line that stays at the top, with the offset of every column in the row
function hexHeader() {
  const div = document.createElement("div");
  div.className = "line hexhead";
  const meta = ($("optTs").checked ? TS_LEN : 0) + 2 + ($("upCh").value === "all" ? 5 : 0);
  div.appendChild(document.createTextNode(" ".repeat(meta)));
  const h = Object.assign(document.createElement("span"), { className: "hex" });
  const a = Object.assign(document.createElement("span"), { className: "asc" });
  for (let i = 0; i < r.hexN; i++) {
    if (i) h.appendChild(document.createTextNode(" "));
    h.appendChild(Object.assign(document.createElement("span"), { className: "off", textContent: hex2(i & 0xff) })).dataset.off = i;
    a.appendChild(Object.assign(document.createElement("span"), { className: "off", textContent: (i & 0xf).toString(16).toUpperCase() })).dataset.off = i;
  }
  div.append(h, Object.assign(document.createElement("span"), { className: "sep", textContent: " │ " }), a);
  return div;
}
// Text view with fixed-length lines: editor-style ruler "0....5....10...15", pinned at the top
function textRuler() {
  const lb = lineBreak();
  const div = document.createElement("div");
  div.className = "line hexhead ruler";
  const meta = ($("optTs").checked ? TS_LEN : 0) + ($("upCh").value === "all" ? 5 : 0);
  setHang(div, meta);
  div.appendChild(document.createTextNode(" ".repeat(meta)));
  const cols = new Array(lb.len).fill(".");
  for (let i = 0; i < lb.len; i += 5) {
    const num = String(i);
    if (i + num.length > lb.len) break; // number would not fit at the end
    for (let k = 0; k < num.length; k++) cols[i + k] = num[k];
  }
  cols.forEach((ch, i) => {
    const sp = Object.assign(document.createElement("span"), { className: "off" + (ch === "." ? " rdot" : ""), textContent: ch });
    sp.dataset.off = i;
    div.appendChild(sp);
  });
  return div;
}
function trimDom() {
  if (r.lines > MAX_DOM_LINES) {
    const remove = r.lines - MAX_DOM_LINES + 500;
    for (let i = 0; i < remove; i++) {
      const first = term.firstElementChild?.classList.contains("hexhead") ? term.children[1] : term.firstChild;
      if (!first) break;
      term.removeChild(first);
    }
    r.lines -= remove;
  }
}
function flush() {
  rafQueued = false;
  const atBottom = term.scrollHeight - term.scrollTop - term.clientHeight < 30;
  for (const e of pending) renderEntry(e);
  pending = [];
  trimDom();
  if ($("optScroll").checked || atBottom) term.scrollTop = term.scrollHeight;
}
let rxPos = {}; // received byte count per channel since the connection was established
function push(e) {
  if (e.kind === "conn") rxPos = {};
  if (e.kind === "rx") { e.pos = rxPos[e.ch] || 0; rxPos[e.ch] = e.pos + e.bytes.length; }
  entries.push(e);
  if (entries.length > MAX_ENTRIES) entries.splice(0, entries.length - MAX_ENTRIES);
  pending.push(e);
  if (!rafQueued) { rafQueued = true; requestAnimationFrame(flush); }
}
function rerender() {
  applyWrap();
  term.textContent = "";
  resetRenderState();
  if ($("optHex").checked) term.appendChild(hexHeader());
  else if ($("lbMode").value === "fixed") term.appendChild(textRuler());
  pending = [];
  for (const e of entries) renderEntry(e);
  trimDom();
  if ($("optScroll").checked) term.scrollTop = term.scrollHeight;
}
const sysLog = (level, text) => push({ kind: "log", ts: Date.now(), level, text });

// ---------------------------------------------------------------------------
// Connection
// ---------------------------------------------------------------------------
let connState = "disconnected";
function setStatus(state, text) {
  if (state === "connected" && connState !== "connected") push({ kind: "conn", ts: Date.now() });
  if (state === "disconnected" && connState !== "disconnected") sysLog("info", "Disconnected.");
  connState = state;
  $("statusDot").className = "dot " + state;
  $("statusText").textContent = text;
  const active = state !== "disconnected";
  const b = $("btnConnect");
  b.classList.toggle("active", active);
  b.classList.toggle("pri", !active);
  b.disabled = false;
  b.dataset.tip = active
    ? "Close the connection and stop all connection attempts, also the automatic reconnects."
    : "Connect to the selected ST-LINK and, with auto-reconnect on, keep retrying until it works or you click Disconnect.";
  const canSend = state === "connected";
  for (const id of ["btnSendText", "btnSendHex"]) $(id).disabled = !canSend;
  $("keyWrap").classList.toggle("off", !canSend); // (not disabled: it keeps the cursor during a reconnect)
}

function selectedSerial() {
  if (ddValue === "manual") return $("manualSerial").value.trim();
  if (ddValue === "auto") return "";
  return ddValue;
}

function buildCfg() {
  return {
    serial: selectedSerial(),
    tcp: $("tcp").checked,
    tcpPort: parseInt($("tcpPort").value, 10) || defaultPort,
    tcpHost: $("tcpHost").value.trim() || "127.0.0.1",
    ap: parseInt($("ap").value, 10) || 0,
    ramStart: parseNum($("ramstart").value) >>> 0,
    ramKb: parseNum($("ramsize").value) >>> 0,
    intervalMs: parseInt($("interval").value, 10) || 0,
    logLevel: parseInt($("verbosity").value, 10),
    downChannel: parseInt($("downCh").value, 10) || 0,
    autoReconnect: $("autoReconnect").checked,
    retryMs: Math.max(100, parseInt($("retryMs").value, 10) || 1000),
    watchdogS: Math.max(0, parseInt($("watchdogS").value, 10) || 0),
  };
}

// Settings changed while connected or retrying: hand them to the running session,
// they are used from the next connection attempt on.
let cfgTimer = null;
function pushCfgSoon() {
  if (connState === "disconnected") return;
  clearTimeout(cfgTimer);
  cfgTimer = setTimeout(async () => {
    if (connState === "disconnected" || !validate()) return;
    try {
      await invoke("update_config", { cfg: buildCfg() });
      sysLog("info", "Settings changed, they apply from the next connection attempt.");
    } catch (err) { sysLog("error", String(err)); }
  }, 600);
}

async function connect() {
  updateForm();
  if (!validate()) { sysLog("error", "Please fix the fields marked in red."); return; }
  const cfg = buildCfg();
  const who = cfg.serial ? `ST-LINK ${cfg.serial}` : "first ST-LINK found";
  sysLog("info", `Connecting to ${who}${cfg.tcp ? ` via the ST-LINK server at ${cfg.tcpHost}:${cfg.tcpPort}` : ""} …`);
  setStatus("connecting", "Connecting …");
  try { await invoke("connect", { cfg }); }
  catch (err) { sysLog("error", String(err)); setStatus("disconnected", "Disconnected"); }
}
async function disconnect() {
  $("btnConnect").disabled = true; // until the attempt or the retry wait has ended
  $("statusText").textContent = "Disconnecting …";
  try { await invoke("disconnect"); } catch (err) { sysLog("error", String(err)); }
  // the session has ended (the backend's own "disconnected" status may still be on its way)
  if (connState !== "disconnected") setStatus("disconnected", "Disconnected");
  $("btnConnect").disabled = false;
}

async function sendBytes(bytes) {
  if (!bytes.length) return false;
  push({ kind: "tx", ts: Date.now(), bytes });
  try {
    await invoke("send", { data: Array.from(bytes) });
    return true;
  } catch (err) {
    sysLog("error", "Send failed: " + err);
    return false;
  }
}

// ---------------------------------------------------------------------------
// Sending: text and hex
// ---------------------------------------------------------------------------
const EOL = { crlf: "\r\n", lf: "\n", cr: "\r", none: "" };
let eolBefore = null; // the line ending to go back to when the single-key field is left, null: not switched
const history = []; // sent texts, oldest first
let histPos = null; // the one in the field, null: the unsent text
let histLines = new Map(); // position -> text as it was left with the arrow keys, until something is sent (never changed in place: undo keeps it)

async function sendText() {
  const el = $("txText");
  const text = el.value;
  const data = new TextEncoder().encode(text + EOL[$("eol").value]);
  if (!data.length) return;
  if (await sendBytes(data)) {
    if (text && history[history.length - 1] !== text) history.push(text);
    histPos = null;
    histLines = new Map();
    el.value = "";
    edits.record(el);
  }
}

function parseHex(str) {
  const s = str.replace(/0x/gi, " ").trim();
  if (!s) return { bytes: new Uint8Array(0) };
  const tokens = s.split(/[\s,;:\-]+/).filter(Boolean);
  const out = [];
  for (const t of tokens) {
    if (!/^[0-9a-f]+$/i.test(t)) return { error: `Invalid: "${t}"` };
    if (t.length <= 2) { out.push(parseInt(t, 16)); continue; }
    if (t.length % 2) return { error: `Odd length: "${t}"` };
    for (let i = 0; i < t.length; i += 2) out.push(parseInt(t.substr(i, 2), 16));
  }
  return { bytes: new Uint8Array(out) };
}
function updateHexInfo() {
  const res = parseHex($("txHex").value);
  const info = $("hexInfo");
  $("txHex").classList.toggle("invalid", !!res.error);
  info.classList.toggle("bad", !!res.error);
  info.textContent = res.error ? res.error : res.bytes.length ? `${res.bytes.length} byte${res.bytes.length === 1 ? "" : "s"}` : "";
  return res;
}
async function sendHex() {
  const res = updateHexInfo();
  if (res.error || !res.bytes.length) return;
  await sendBytes(res.bytes); // the input stays so the same sequence can be sent again
}

// ---------------------------------------------------------------------------
// Events and UI wiring
// ---------------------------------------------------------------------------
listen("rtt-data", (ev) => push({ kind: "rx", ts: Date.now(), ch: ev.payload.ch, bytes: new Uint8Array(ev.payload.bytes) }));
const fmtBytes = (n) => n < 1024 ? `${n} B` : n < 1048576 ? `${(n / 1024).toFixed(1)} kB` : `${(n / 1048576).toFixed(2)} MB`;
listen("rtt-stats", (ev) => {
  const { cycleMs, rxBytes, txBytes } = ev.payload;
  $("stats").textContent = `Cycle ${cycleMs.toFixed(2)} ms · RX ${fmtBytes(rxBytes)} · TX ${fmtBytes(txBytes)}`;
});
listen("rtt-log", (ev) => push({ kind: "log", ts: Date.now(), level: ev.payload.level, text: ev.payload.text }));
listen("rtt-status", (ev) => {
  const { state, attempt, message, serial } = ev.payload;
  connSerial = state === "connected" ? serial || "" : "";
  let text = message;
  if (state === "connecting") text = `Connecting … (attempt ${attempt})`;
  if (state === "waiting") text = `Disconnected, attempt ${attempt} in ${$("retryMs").value} ms`;
  setStatus(state, text);
});

function toggleSidebar() {
  document.body.classList.toggle("collapsed");
  saveSettings();
}

$("toggleSidebar").addEventListener("click", toggleSidebar);
$("showOutput").addEventListener("click", toggleSidebar); // phone in portrait (see style.css)
document.addEventListener("keydown", (e) => {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "b") { e.preventDefault(); toggleSidebar(); }
});
$("btnConnect").addEventListener("click", () => (connState === "disconnected" ? connect() : disconnect()));
$("btnSendText").addEventListener("click", sendText);
$("btnSendHex").addEventListener("click", sendHex);
$("btnClear").addEventListener("click", () => { entries = []; rerender(); });
$("btnCopy").addEventListener("click", async () => {
  try { await navigator.clipboard.writeText([...term.children].filter((d) => !d.classList.contains("hexhead")).map((d) => d.innerText).join("\n")); sysLog("info", "Output copied to the clipboard."); }
  catch (err) { sysLog("error", "Copy failed: " + err); }
});
// Sets the selection in a send field and scrolls to it (the browser only does that while typing)
const measure = document.createElement("canvas").getContext("2d");
function selectIn(el, start, end) {
  el.setSelectionRange(start, end);
  const css = getComputedStyle(el), room = el.clientWidth - parseFloat(css.paddingLeft) - parseFloat(css.paddingRight);
  measure.font = css.font;
  const x = measure.measureText(el.value.slice(0, end)).width;
  if (x < el.scrollLeft) el.scrollLeft = x;
  else if (x > el.scrollLeft + room) el.scrollLeft = end === el.value.length ? el.scrollWidth : x - room + 2; // (2: the cursor)
}
// ↑ moves the cursor to the start of the line, and from there to the previous sent text; ↓ to the end
// of the line, and from there to the next one, and at last back to the unsent text
function browseHistory(up) {
  const el = $("txText");
  const edge = () => (up ? 0 : el.value.length);
  if ([el.selectionStart, el.selectionEnd].some((p) => p !== edge())) {
    selectIn(el, edge(), edge());
    return;
  }
  const unsent = history.length, from = histPos ?? unsent, to = from + (up ? -1 : 1);
  if (to < 0 || to > unsent) return;
  histLines = new Map(histLines).set(histPos, el.value);
  histPos = to === unsent ? null : to;
  el.value = histLines.get(histPos) ?? history[to] ?? "";
  selectIn(el, edge(), edge());
  edits.record(el);
}
$("txText").addEventListener("keydown", (e) => {
  if (e.key === "Enter") { e.preventDefault(); if (connState === "connected") sendText(); }
  else if ((e.key === "ArrowUp" || e.key === "ArrowDown") && !e.isComposing && !e.shiftKey && !e.ctrlKey && !e.altKey && !e.metaKey) {
    e.preventDefault();
    browseHistory(e.key === "ArrowUp");
  }
});
// Single-key field: every key goes out at once and stays visible, in teal, until the next one. Only
// one character at a time gets in, so nothing can be pasted, also not by an on-screen keyboard that
// types the clipboard's content. Enter sends the selected line ending; if that is "none", the
// selection switches to \n until the field is left. The keys in KEYS go out as a terminal sends them.
{
  const KEYS = { // key -> [what is sent, what the field shows]
    ArrowUp: ["\x1b[A", "↑"], ArrowDown: ["\x1b[B", "↓"], ArrowRight: ["\x1b[C", "→"], ArrowLeft: ["\x1b[D", "←"],
    Backspace: ["\b", "⌫"], Tab: ["\t", "⇥"], Escape: ["\x1b", "Esc"],
  };
  const el = $("txKey");
  const composesWords = /Android/i.test(navigator.userAgent);
  const one = new Intl.Segmenter(undefined, { granularity: "grapheme" });
  let queue = Promise.resolve(); // keeps the keys in order
  let seen = ""; // the part of the field's text that was handled already
  function sendKey(text, look) {
    if (connState !== "connected") return;
    const bytes = new TextEncoder().encode(text);
    queue = queue.then(() => sendBytes(bytes));
    el.placeholder = "";
    $("txKeyShade").textContent = look;
  }
  function empty() { el.value = seen = ""; }
  // What was added at the end of the field's (invisible) text
  function take() {
    const text = el.value, added = text.startsWith(seen) ? text.slice(seen.length) : "";
    const removed = seen.startsWith(text) ? seen.slice(text.length) : ""; // Backspace while composing
    seen = text;
    if (composesWords && [...one.segment(removed)].length === 1) sendKey(...KEYS.Backspace);
    if ([...one.segment(added)].length === 1) sendKey(added, added === " " ? "␣" : added);
  }
  el.addEventListener("beforeinput", (e) => {
    if (/^insert/.test(e.inputType) && !/^insert(Text|CompositionText)$/.test(e.inputType)) e.preventDefault(); // paste, drop, ...
  });
  // On-screen keyboards on Android may compose a whole word: its letters are sent as they come, and
  // the text stays in the field until the word ends, as emptying it would confuse the keyboard.
  // Elsewhere composing makes a single character (´ + e = é), which is sent when it is done.
  el.addEventListener("input", (e) => {
    if (e.isComposing) { if (composesWords) take(); return; }
    take();
    empty();
  });
  el.addEventListener("compositionend", () => { take(); empty(); });
  el.addEventListener("keydown", (e) => {
    if (e.isComposing && !composesWords) return;
    const key = Object.hasOwn(KEYS, e.key) && KEYS[e.key];
    if (key) {
      // Shift+Tab always leaves the field, Tab only while it can't be sent
      if (e.ctrlKey || e.altKey || e.metaKey || (e.key === "Tab" && (e.shiftKey || connState !== "connected"))) return;
      e.preventDefault();
      sendKey(...key);
      return;
    }
    if (e.key !== "Enter") return;
    e.preventDefault();
    if (connState !== "connected") return;
    const eol = $("eol");
    if (eol.value === "none") { eolBefore = eol.value; eol.value = "lf"; }
    sendKey(EOL[eol.value], "↵");
  });
  el.addEventListener("blur", () => {
    empty();
    if (eolBefore !== null) { $("eol").value = eolBefore; eolBefore = null; }
  });
  $("eol").addEventListener("input", () => { eolBefore = null; }); // chosen by hand: stays
}
// ---------------------------------------------------------------------------
// Undo and redo for the two send fields, without a limit
// ---------------------------------------------------------------------------
// One rule: every change to what a send field shows is a step, moving the cursor is not. Both fields
// share one list, in the order of the changes. Each field describes itself with add(): `look` stands
// for what it shows (for the hex field that includes which digits are teal), the rest of its state is
// restored along with it. The cursor is not restored: undo and redo leave it where it is.
//
// The browser's own undo doesn't work here: it forgets everything when a field's text is set by the
// app, as the hex field does with every change. It is off in the other input fields too, as it could
// change the send fields from there, so those have no undo.
const edits = (() => {
  // send field -> {get() -> {look, ...}, set(state, sel), settle(): finish a change still going on,
  //                token: regular expression for the units its text consists of}
  const fields = new Map();
  const now = new Map(); // send field -> its state
  const steps = []; // {el, from, to, rest: length of the text behind the cursor right after the change}
  let done = 0; // so many of them are in effect, the rest can be redone

  const state = (el) => ({ ...fields.get(el).get(), text: el.value });
  function add(el, field) {
    fields.set(el, field);
    now.set(el, state(el));
  }
  // To be called after every change of a field. moved: it only came with moving the cursor; after an
  // undo that is no step, so that looking around doesn't cost the redo steps.
  function record(el, { moved = false } = {}) {
    const from = now.get(el), to = state(el);
    if (from.look !== to.look && !(moved && done < steps.length)) {
      steps.splice(done++, Infinity, { el, from, to, rest: el.value.length - el.selectionEnd });
    }
    now.set(el, to);
    update();
  }
  // Where a cursor at p in the text of state `from` belongs in the one of state `to`: at the same
  // place in the content. It only moves along with what appears or disappears before it, and gets
  // behind what appears right at it. rest: see steps; it tells which of several equal characters
  // in a row has come or gone.
  function carry(p, from, to, token, rest = 0) {
    if (from.histPos !== to.histPos) { // another sent text: nothing to stay at but the column, or the end
      return p === from.text.length ? to.text.length : Math.min(p, to.text.length);
    }
    const split = (text) => text.match(token) ?? [];
    const a = split(from.text), b = split(to.text), min = Math.min(a.length, b.length);
    const same = (x, y) => x === y || (x === ", " && y === " ") || (x === " " && y === ", ");
    let head = 0, tail = 0; // so many units are the same at the start and at the end
    while (head < min && same(a[head], b[head])) head++;
    while (tail < min && same(a.at(-1 - tail), b.at(-1 - tail))) tail++;
    if (head + tail > min) {
      tail = Math.min(tail, Math.max(min - head, split(to.text.slice(to.text.length - rest)).length));
      head = min - tail;
    }
    let i = 0; // the cursor is in front of unit i, or p characters inside it
    while (i < a.length && p >= a[i].length) p -= a[i++].length;
    const j = i >= a.length - tail ? i + b.length - a.length : i <= head ? i : Math.min(i, b.length - tail);
    return b.slice(0, j).join("").length + Math.min(p, b[j]?.length ?? 0);
  }
  // Undo (-1) or redo (1)
  function go(dir) {
    for (const field of fields.values()) field.settle?.();
    let step, near, target;
    do {
      const next = steps[dir < 0 ? done - 1 : done];
      if (!next) break;
      step = next;
      done += dir;
      [near, target] = dir < 0 ? [step.to, step.from] : [step.from, step.to];
    } while (target.look === now.get(step.el).look); // (it looks like that already, after a `moved` change)
    if (!step) return;
    const { el, rest } = step, field = fields.get(el);
    const sel = [el.selectionStart, el.selectionEnd].map((p) => {
      p = carry(p, now.get(el), near, field.token); // (they differ after a `moved` change)
      return carry(p, near, target, field.token, rest);
    });
    field.set(target, sel);
    selectIn(el, ...sel);
    now.set(el, target);
    update();
  }
  function update() {
    $("btnUndo").disabled = done === 0;
    $("btnRedo").disabled = done === steps.length;
  }

  // From the context menu
  document.addEventListener("beforeinput", (e) => {
    if (!/^history/.test(e.inputType)) return;
    e.preventDefault();
    if (fields.has(e.target)) go(e.inputType === "historyUndo" ? -1 : 1);
  });
  document.addEventListener("keydown", (e) => {
    if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
    const key = e.key.toLowerCase();
    if (key !== "z" && (key !== "y" || e.shiftKey)) return;
    e.preventDefault();
    if (fields.has(e.target) || !(e.target instanceof HTMLInputElement)) go(key === "z" && !e.shiftKey ? -1 : 1);
  });
  // The buttons leave the cursor (and the on-screen keyboard) in the field
  $("undoBtns").addEventListener("mousedown", (e) => e.preventDefault());
  $("btnUndo").addEventListener("click", () => go(-1));
  $("btnRedo").addEventListener("click", () => go(1));
  update();
  return { add, record };
})();
edits.add($("txText"), {
  token: /./gsu,
  get: () => ({ look: $("txText").value, histPos, histLines }),
  set(state) { $("txText").value = state.look; ({ histPos, histLines } = state); },
});
$("txText").addEventListener("input", (e) => edits.record(e.target));

// Hex send field, always shown as whole bytes with one separator between them. Only 0-9, a-f, A-F,
// space and comma get in.
// - At the end, a byte fills from the right: "a" shows 0a, a further "3" makes it a3, and a space or
//   comma ends it.
// - In an existing byte, a digit replaces the one at the cursor and nothing moves. A space or comma
//   inserts a 00 there (before the byte if the cursor is at its start, otherwise after it).
// - Backspace and Delete remove a whole byte with its separator, if the cursor is in the byte or directly
//   behind (Backspace) or in front of it (Delete). At a separator between two bytes, the first press
//   takes out the separator and the next one the byte. If something else happens instead (the cursor
//   moves away, the field is left or sent), the separator comes back: see `gap`.
// Digits the app filled in are drawn in teal by the layer behind the field. Separators are spaces
// until a comma is entered, then ", " everywhere until the input starts anew (field emptied, or its
// whole content replaced).
//
// The field works from the text changes ("input" events), not from key presses, so on-screen
// keyboards that send whole words, pasting and autocomplete work too: apply() finds out what was
// typed or deleted where, does that to `bytes` and writes the field anew.
(() => {
  const el = $("txHex");
  const shade = $("txHexShade");
  const HEX = /[0-9a-f]/i;
  let bytes = []; // {d: "0a", fill: [first digit filled in by the app, second one]}
  let sep = " ";
  let trail = false; // a separator after the last byte: the next digit starts a new byte
  let shown = "";
  // Set by the last change and only valid while the cursor (`at`) has not moved since:
  let entry = null; // byte whose first digit was just typed, the next one completes it
  let comma = false; // a comma just inserted a 00: a space typed after it out of habit is ignored
  let at = 0;
  // The separator in front of byte gap.i is taken out, until the cursor moves. Only the shown text is
  // without it; gap.o tells where the cursor was: 0 behind the separator, 2 before it. The cursor is
  // in its place, but after an undo or redo it can be anywhere.
  let gap = null;
  let stay = [0, 0]; // the selection since the last change

  // Cursor position <-> byte index and offset in it (0-2). Inside ", " counts as the next byte's
  // start; index bytes.length is the end behind a trailing separator.
  const width = () => 2 + sep.length;
  const pos = (i, o) => i * width() + o;
  function locate(p) {
    const i = Math.floor(p / width()), o = p % width();
    return o > 2 ? { i: i + 1, o: 0 } : { i, o };
  }
  const gapAt = () => pos(gap.i - 1, 2); // the gap's place in the shown text
  const write = () => bytes.map((b, i) => (i && gap?.i !== i ? sep : "") + b.d).join("") + (trail ? sep : "");
  // Bytes with a digit in [a, b) of the shown text, as [first, last + 1)
  function touched(a, b) {
    const hit = bytes.map((_, i) => i).filter((i) => pos(i, 0) < b && pos(i, 2) > a);
    return hit.length ? [hit[0], hit.at(-1) + 1] : null;
  }
  const typedByte = (c) => ({ d: "0" + c, fill: [true, false] });
  const parse = (s) => (s.match(/[0-9a-f]{1,2}/gi) || []).map((t) => (t.length === 2 ? { d: t, fill: [false, false] } : typedByte(t)));

  // The following change `bytes` and return the new cursor as {i, o}
  function remove(from, to, forward) {
    if (to >= bytes.length) trail = false;
    bytes.splice(from, to - from);
    if (forward && from < bytes.length) return { i: from, o: 0 };
    return from ? { i: from - 1, o: 2 } : { i: 0, o: 0 };
  }
  function typeDigit(c, { i, o }) {
    comma = false;
    const last = bytes.length - 1, b = bytes[i];
    if (b && o === 2 && (entry === i || (i === last && b.fill[0] && !b.fill[1]))) {
      bytes[i] = { d: b.d[1] + c, fill: [false, false] };
      entry = null;
      return { i, o: 2 };
    }
    entry = null;
    if (i > last || (i === last && o === 2)) {
      trail = false;
      bytes.push(typedByte(c));
      entry = last + 1;
      return { i: last + 1, o: 2 };
    }
    if (o === 2) { i++; o = 0; } // on into the next byte
    const d = [...bytes[i].d], fill = [...bytes[i].fill];
    d[o] = c;
    fill[o] = false;
    bytes[i] = { d: d.join(""), fill };
    return { i, o: o + 1 };
  }
  function typeSeparator(c, { i, o }) {
    const last = bytes.length - 1, habit = comma && c === " ";
    entry = null;
    comma = false;
    if (c === ",") sep = ", ";
    if (last < 0 || habit) return { i, o };
    if (i > last || (i === last && o === 2)) { trail = true; return { i: last + 1, o: 0 }; }
    if (o) i++;
    bytes.splice(i, 0, { d: "00", fill: [true, true] });
    comma = c === ",";
    return { i, o: 0 };
  }
  // Pasted bytes are inserted as they are
  function insert(text, { i, o }) {
    const add = parse(text), idx = Math.min(o ? i + 1 : i, bytes.length);
    if (text.includes(",")) sep = ", ";
    if (idx === bytes.length) trail = /[ ,]$/.test(text);
    bytes.splice(idx, 0, ...add);
    return trail && idx + add.length === bytes.length ? { i: bytes.length, o: 0 } : { i: idx + add.length - 1, o: 2 };
  }

  function show(cur) {
    if (!bytes.length) { trail = false; sep = " "; cur = { i: 0, o: 0 }; } // emptied: starts anew
    shown = el.value = write();
    at = Math.min(pos(cur.i, cur.o), shown.length);
    stay = [at, at];
    if (document.activeElement === el) el.setSelectionRange(at, at);
    // Layer behind the (transparent) text of the field: the same text, with the filled-in digits in teal
    // (in one span: the layer is a flex box, which would drop a space on its own)
    const text = document.createElement("span");
    bytes.forEach((b, i) => {
      if (i && gap?.i !== i) text.append(sep);
      for (const k of [0, 1]) {
        text.append(b.fill[k] ? Object.assign(document.createElement("span"), { className: "fill", textContent: b.d[k] }) : b.d[k]);
      }
    });
    if (trail) text.append(sep);
    shade.replaceChildren(text);
    updateHexInfo();
    follow();
    requestAnimationFrame(follow); // the field scrolls to the cursor after this
  }
  function follow() { shade.scrollLeft = el.scrollLeft; }
  for (const ev of ["scroll", "select", "keyup", "pointerup", "focus", "blur"]) el.addEventListener(ev, follow);
  document.addEventListener("selectionchange", () => { if (document.activeElement === el) follow(); });

  // Takes out the separator in front of byte i / puts it back, with the cursor staying where it is
  function openGap(i, o) {
    gap = { i, o };
    show({ i: i - 1, o: 2 });
    edits.record(el);
  }
  function closeGap() {
    if (!gap) return;
    const { i, o } = gap, place = gapAt(), [a, b] = [el.selectionStart, el.selectionEnd];
    gap = null;
    show({ i, o: 0 });
    if (a === b && a === place) selectIn(el, ...(o ? [a, a] : [at, at]));
    else selectIn(el, a >= place ? a + sep.length : a, b > place ? b + sep.length : b);
    at = -1; // (nothing goes on from here)
    edits.record(el, { moved: true });
  }
  // The cursor has moved
  const checkGap = () => { if (gap && !composing && (el.selectionStart !== stay[0] || el.selectionEnd !== stay[1])) closeGap(); };
  document.addEventListener("selectionchange", checkGap);
  el.addEventListener("keydown", (e) => { if (e.key === "Enter") closeGap(); else checkGap(); });
  el.addEventListener("blur", closeGap);

  // On-screen keyboards often compose a whole word (the text is not final until it ends): leave the
  // field alone meanwhile and apply the word as one change when it is done
  let composing = false;
  let before = null; // the selection when the change began: [start, end]
  const note = () => { before = [el.selectionStart, el.selectionEnd]; };
  el.addEventListener("beforeinput", () => { if (!composing) note(); });
  el.addEventListener("compositionstart", () => { composing = true; note(); });
  el.addEventListener("compositionend", () => { composing = false; apply("", true); });
  el.addEventListener("input", (e) => { if (!composing && !e.isComposing) apply(e.inputType || "", false); });
  // What changed in the shown text: [a, b) was replaced by `ins`. The text alone doesn't always tell
  // where ("0" typed into "00"), so the selection from before the change decides if it fits.
  function findChange(now, composed) {
    const grown = now.length - shown.length;
    const fits = (a, b) => {
      const end = b + grown;
      return a >= 0 && b <= shown.length && end >= a && now.slice(0, a) === shown.slice(0, a) && now.slice(end) === shown.slice(b)
        ? { a, b, ins: now.slice(a, end) } : null;
    };
    if (before) {
      const [a, b] = before;
      let c = null;
      if (a !== b) c = composed && (a > 0 || b < shown.length) ? null : fits(a, b); // (a composed word may be selected as a whole)
      else if (grown > 0) c = fits(a, a);
      else if (grown < 0) c = fits(a + grown, a) || fits(a, a - grown);
      if (c) return c;
    }
    let a = 0, s = 0;
    while (a < shown.length && a < now.length && shown[a] === now[a]) a++;
    while (s < shown.length - a && s < now.length - a && shown.at(-1 - s) === now.at(-1 - s)) s++;
    return { a, b: shown.length - s, ins: now.slice(a, now.length - s) };
  }
  function apply(type, composed) {
    let { a, b, ins } = findChange(el.value, composed);
    const selected = before && before[0] !== before[1];
    let caret = before && !selected ? before[0] : null;
    before = null;
    if (a === b && !ins) return;
    if (gap && (selected || (caret === null ? a !== gapAt() && b !== gapAt() : caret !== gapAt()))) {
      // A change somewhere else than at the gap: the separator is back first
      const place = gapAt();
      [a, b, caret] = [a, b, caret].map((p) => (p !== null && p > place ? p + sep.length : p));
      gap = null;
      shown = write();
    }
    const pasted = /^insertFrom/.test(type);
    let text = (pasted ? ins.replace(/0x/gi, "") : ins).replace(/[^0-9a-f ,]/gi, "");
    const hit = a < b ? touched(a, b) : null;
    if (a !== at) { entry = null; comma = false; }
    let cur = locate(a);

    if (gap) {
      const { i } = gap;
      gap = null;
      if (!ins) cur = /Forward$/.test(type) || caret === a ? remove(i, i + 1, true) : remove(i - 1, i, false);
      else {
        cur = { i, o: 0 };
        // A separator typed here is the one that was taken out
        const typed = pasted ? "" : text.match(/^[ ,]*/)[0];
        if (typed.includes(",")) { sep = ", "; comma = true; }
        text = text.slice(typed.length);
        if (pasted && HEX.test(text)) cur = insert(text, cur);
        else if (!pasted) for (const c of text) cur = HEX.test(c) ? typeDigit(c, cur) : typeSeparator(c, cur);
      }
    } else if (!ins) {
      entry = null;
      comma = false;
      const forward = !composed && (selected || /Forward$/.test(type) || caret === a);
      if (hit) cur = remove(...hit, forward);
      else if (!selected) {
        // Only (part of) a separator: one between two bytes is taken out for now, one at the end for good
        const next = locate(b).i;
        if (next < bytes.length) { openGap(next, forward ? 2 : 0); return; }
        trail = false;
        cur = { i: bytes.length - 1, o: 2 };
      }
    } else if (!text || (pasted && !HEX.test(text))) {
      show(locate(b)); // nothing usable was entered
      edits.record(el, { moved: true }); // (but a separator may have come back)
      return;
    } else {
      const all = shown !== "" && a === 0 && b === shown.length;
      if (all) { sep = " "; bytes = []; trail = false; cur = { i: 0, o: 0 }; }
      else if (hit && (hit[1] - hit[0] > 1 || b - a > 1 || pasted || !HEX.test(text[0]))) {
        // Selected bytes are replaced: the first digit typed starts a new byte in their place
        const end = hit[1] >= bytes.length;
        cur = remove(...hit, true);
        if (end) { trail = bytes.length > 0; cur = { i: bytes.length, o: 0 }; }
        else if (HEX.test(text[0]) && !pasted) {
          bytes.splice(hit[0], 0, typedByte(text[0]));
          text = text.slice(1);
          entry = hit[0];
          cur = { i: hit[0], o: 2 };
        }
      }
      if (pasted || (text.length > 2 && !composed && HEX.test(text))) cur = insert(text, cur);
      else for (const c of text) cur = HEX.test(c) ? typeDigit(c, cur) : typeSeparator(c, cur);
    }
    show(cur);
    edits.record(el);
  }
  edits.add(el, {
    token: /, |./gs,
    get: () => ({ look: shown + "|" + bytes.map((b) => b.fill.map(Number)).join(), bytes: [...bytes], sep, trail, gap }),
    set(state, sel) {
      bytes = [...state.bytes];
      ({ sep, trail, gap } = state);
      entry = null;
      comma = false;
      show({ i: bytes.length, o: 0 });
      stay = sel;
    },
    settle() {
      if (!composing) return;
      composing = false;
      apply("", true);
    },
  });
})();
$("txHex").addEventListener("keydown", (e) => {
  if (e.key === "Enter") { e.preventDefault(); if (connState === "connected") sendHex(); }
});

for (const el of fields) {
  el.addEventListener("input", () => { saveSettings(); updateForm(); });
  el.addEventListener("change", () => { saveSettings(); updateForm(); });
  if (!el.id.startsWith("opt") && !el.id.startsWith("lb") && el.id !== "upCh" && el.id !== "eol") el.addEventListener("input", pushCfgSoon);
}
for (const id of ["optTs", "optHex", "optTx", "optLog", "upCh", "lbMode", "lbByte", "lbLen", "lbFirst"]) $(id).addEventListener("change", rerender);
$("optWrap").addEventListener("change", applyWrap);
// "First" ranges from 0 to length-1; checked when an entry is finished, not on every keystroke
function clampFirst() {
  const len = Math.max(1, parseInt($("lbLen").value, 10) || 16);
  const v = parseInt($("lbFirst").value, 10);
  if (Number.isFinite(v) && (v < 0 || v >= len)) {
    $("lbFirst").value = String(((v % len) + len) % len);
    saveSettings();
    rerender();
  }
}
// Invalid entries are corrected when the entry is finished (Enter or leaving the field), never
// while typing: numbers are clipped to their min/max, unreadable values go back to the last valid one.
const lastValid = new Map();
const TEXT_RULES = {
  ramstart: (v) => { const n = parseNum(v); return NUM.test(v.trim()) && n >= 0 && n <= 0xffffffff ? "0x" + n.toString(16).toUpperCase().padStart(8, "0") : null; },
  ramsize: (v) => { const n = parseNum(v); return NUM.test(v.trim()) ? String(Math.min(4096, Math.max(1, n))) : null; },
  tcpHost: (v) => { const t = v.trim(); return t === "" ? "127.0.0.1" : /^[A-Za-z0-9.-]{1,63}$/.test(t) ? t : null; },
  lbByte: (v) => { const t = v.trim().replace(/^0x/i, ""); return /^[0-9a-f]{1,2}$/i.test(t) ? "0x" + t.toUpperCase().padStart(2, "0") : null; },
};
function fixEntry(el) {
  let v = null;
  if (el.type === "number") {
    const n = parseInt(el.value, 10);
    if (Number.isFinite(n)) {
      const min = el.min !== "" ? +el.min : -Infinity, max = el.max !== "" ? +el.max : Infinity;
      v = String(Math.min(max, Math.max(min, n)));
    }
  } else if (TEXT_RULES[el.id]) v = TEXT_RULES[el.id](el.value);
  else return;
  if (v === null) v = lastValid.get(el) ?? el.defaultValue;
  if (v !== el.value) { el.value = v; el.dispatchEvent(new Event("input")); }
  lastValid.set(el, el.value);
}
for (const el of document.querySelectorAll('input[type="number"], #ramstart, #ramsize, #lbByte, #tcpHost')) {
  lastValid.set(el, el.value);
  el.addEventListener("focus", () => lastValid.set(el, el.value));
  el.addEventListener("keydown", (e) => { if (e.key === "Enter") fixEntry(el); });
}
// capture phase: runs before the other change handlers, so they see the corrected value
document.addEventListener("change", (e) => { if (e.target.matches?.('input[type="number"], #ramstart, #ramsize, #lbByte, #tcpHost')) fixEntry(e.target); }, true);
$("lbLen").addEventListener("change", clampFirst);
$("lbFirst").addEventListener("change", clampFirst);
// hex rows follow the output width (and font size)
let fitTimer = null;
function refit() {
  clearTimeout(fitTimer);
  fitTimer = setTimeout(() => { if ($("optHex").checked && hexPerRow() !== r.hexN) rerender(); }, 120);
}
new ResizeObserver(refit).observe(term);

// ---------------------------------------------------------------------------
// ST-LINK selection with info card
// ---------------------------------------------------------------------------
let probes = [];
let ddValue = "auto";
let prevDd = null;
let cardFor = null;
let nicks = {};
const nick = (sn) => (sn && nicks[sn]) || "";

const short = (sn) => (sn.length > 14 ? sn.slice(0, 6) + "…" + sn.slice(-6) : sn);
// Title parts: model without its "(…)" note, then nickname > volume label > that note
function probeParts(p) {
  const m = /^(.*?)\s*\(([^)]*)\)\s*$/.exec(p.model);
  const base = m ? m[1] : p.model;
  const vol = (p.details.find(([k]) => k === "Volume label") || [])[1] || "";
  const n = nick(p.serial);
  return { base, tag: n || vol || (m ? m[2] : ""), isNick: !!n };
}
function probeTitle(p) {
  const { base, tag } = probeParts(p);
  return base + (tag ? ` · ${tag}` : "") + (p.hint ? ` · ${p.hint}` : "");
}
function probeLabel(p) {
  const { base, tag } = probeParts(p);
  return base + (tag ? ` · ${tag}` : "") + ` · ${p.serial ? short(p.serial) : "no serial"}`;
}
function fillTitle(el, p) {
  const { base, tag, isNick } = probeParts(p);
  el.textContent = base;
  if (tag) {
    el.append(" · ");
    el.appendChild(Object.assign(document.createElement("span"), { className: isNick ? "nick" : "", textContent: tag }));
  }
  if (p.hint) el.append(` · ${p.hint}`);
}
function ddLabel() {
  if (ddValue === "auto") return "Automatic (first found)";
  if (ddValue === "manual") return "Manual serial number";
  const p = probes.find((x) => x.serial === ddValue);
  if (p) return probeLabel(p) + (p.hint ? ` · ${p.hint}` : "");
  return nick(ddValue) ? `${nick(ddValue)} (not connected)` : `${short(ddValue)} (not connected)`;
}
function setDd(value) {
  ddValue = value;
  $("ddLabel").textContent = ddLabel();
  $("manualSerial").hidden = value !== "manual";
  if (value !== prevDd) pushCfgSoon();
  prevDd = value;
  saveSettings();
}

function renderDdList() {
  const list = $("ddList");
  list.textContent = "";
  const add = (value, title, sub, cls = "") => {
    const it = document.createElement("div");
    it.className = "dd-item " + cls + (value === ddValue ? " sel" : "");
    const p = probes.find((x) => x.serial === value && value);
    const t = Object.assign(document.createElement("span"), { className: "title" });
    if (p) fillTitle(t, p); else t.textContent = title;
    it.appendChild(t);
    if (autoState && value === "auto") sub = autoState.text;
    if (autoState && autoState.serial && value === autoState.serial) it.classList.add("autopick");
    it.dataset.tip = value === "auto" ? "Use the first ST-LINK found when connecting, where pointing at this entry highlights which one that is."
      : value === "manual" ? "Type the serial number yourself, e.g. for a probe that is not plugged in yet."
      : "Use this ST-LINK. Its details are shown in the card on the right.";
    if (sub) { const s = document.createElement("span"); s.className = "sub"; s.textContent = sub; it.appendChild(s); }
    it.dataset.serial = value;
    it.addEventListener("click", () => { setDd(value); closeDd(); if (value === "manual") $("manualSerial").focus(); });
    if (value === "auto") {
      it.addEventListener("mouseenter", showAutoPick);
      it.addEventListener("mouseleave", clearAutoPick);
    } else {
      it.addEventListener("mouseenter", () => { if (p) showCard(p, it); });
    }
    list.appendChild(it);
  };
  add("auto", "Automatic (first found)", "", "muted");
  if (probes.length) list.appendChild(Object.assign(document.createElement("div"), { className: "dd-sep" }));
  for (const p of probes) {
    if (!p.serial) continue;
    add(p.serial, probeTitle(p), p.serial);
  }
  const noSerial = probes.filter((p) => !p.serial).length;
  if (noSerial) {
    const it = document.createElement("div");
    it.className = "dd-item muted";
    it.textContent = `${noSerial} ST-LINK without a valid serial number (only usable with “Automatic”)`;
    const p = probes.find((x) => !x.serial);
    it.addEventListener("mouseenter", () => showCard(p, it));
    list.appendChild(it);
  }
  if (!probes.length) {
    const it = document.createElement("div");
    it.className = "dd-item muted";
    it.textContent = "No ST-LINK found";
    list.appendChild(it);
  }
  if (ddValue !== "auto" && ddValue !== "manual" && !probes.some((p) => p.serial === ddValue)) {
    add(ddValue, nick(ddValue) ? `${nick(ddValue)} (not connected)` : `${short(ddValue)} (not connected)`, ddValue, "muted");
  }
  list.appendChild(Object.assign(document.createElement("div"), { className: "dd-sep" }));
  add("manual", "Enter serial number manually …", "", "muted");
}

// ---------------------------------------------------------------------------
// Nicknames (stored in strtt-gui-nicknames.json, same folder as the settings)
// ---------------------------------------------------------------------------
// "Automatic": which probe is it? While connected the one in use, otherwise ask the core which one
// it would pick. autoState = {serial, text} is kept while "Automatic" is hovered, so that a new
// check (the list is rebuilt when it is refreshed) shows the last result until it has a new one.
let autoSeq = 0;
let autoState = null;
let connSerial = ""; // serial number of the ST-LINK in use while connected
const AUTO_CHECKING = "Checking for ST-LINK";
const probeBySerial = (sn) => (sn && probes.find((x) => x.serial.toUpperCase() === sn.toUpperCase())) || null;

// Sets autoState; returns false if a newer check or the end of hovering made this one obsolete
async function checkAuto() {
  const seq = ++autoSeq;
  const using = ddValue === "auto" && connState === "connected";
  let r;
  if (using && connSerial) r = { serial: connSerial };
  else {
    if (!autoState) { autoState = { serial: "", text: AUTO_CHECKING }; paintAuto(); }
    try { r = await invoke("auto_pick", { tcp: $("tcp").checked, tcpHost: $("tcpHost").value.trim() || "127.0.0.1", tcpPort: +$("tcpPort").value || defaultPort }); }
    catch (err) { r = { serial: "", note: String(err) }; }
    if (seq !== autoSeq) return false;
  }
  if (!r || !r.serial) { autoState = { serial: "", text: (r && r.note) || "No ST-LINK found" }; return true; }
  const p = probeBySerial(r.serial);
  const name = nick(p ? p.serial : r.serial) || short(r.serial);
  autoState = { serial: p ? p.serial : "", text: using ? `Using: ${name}` : `Would use: ${name}${r.used ? " (in use)" : ""}` };
  return true;
}
// Show autoState in the open list: the text below "Automatic", and the probe highlighted
function paintAuto() {
  const items = [...document.querySelectorAll("#ddList .dd-item")];
  const it = items.find((x) => x.dataset.serial === "auto");
  if (!it || !autoState) return null;
  const sub = it.querySelector(".sub") || it.appendChild(Object.assign(document.createElement("span"), { className: "sub" }));
  sub.textContent = autoState.text;
  const target = autoState.serial ? items.find((x) => x.dataset.serial === autoState.serial) : null;
  for (const x of items) x.classList.toggle("autopick", x === target);
  return target;
}
async function showAutoPick() {
  if (!(await checkAuto()) || $("ddList").hidden) return;
  const target = paintAuto();
  if (target) showCard(probeBySerial(autoState.serial), target);
}
function clearAutoPick() {
  autoSeq++;
  autoState = null;
  for (const x of document.querySelectorAll("#ddList .autopick")) x.classList.remove("autopick");
}
const nickTimers = {};
function saveNickSoon(sn, value) {
  const v = value.trim();
  if (v) nicks[sn] = v; else delete nicks[sn];
  $("ddLabel").textContent = ddLabel();
  // update the list entry in place (re-rendering would move the card's anchor)
  for (const it of document.querySelectorAll("#ddList .dd-item")) {
    if (it.dataset.serial !== sn) continue;
    const p = probes.find((x) => x.serial === sn);
    const t = it.querySelector(".title");
    if (p && t) fillTitle(t, p);
  }
  clearTimeout(nickTimers[sn]);
  nickTimers[sn] = setTimeout(async () => {
    delete nickTimers[sn];
    try { await invoke("set_nickname", { serial: sn, nickname: v }); }
    catch (err) { sysLog("error", "Saving the nickname failed: " + err); }
  }, 500);
}
$("manualSerial").addEventListener("blur", syncSelection);
async function loadNicks() {
  try { nicks = (await invoke("get_nicknames")) || {}; }
  catch (err) { sysLog("error", "Loading nicknames failed: " + err); nicks = {}; }
}

// A chosen serial follows the probe: attached -> selected in the list,
// gone -> kept as manual serial number, and back again when it reappears.
function syncSelection() {
  const has = (sn) => probes.find((p) => p.serial && p.serial.toUpperCase() === sn.toUpperCase());
  if (ddValue === "manual") {
    const sn = $("manualSerial").value.trim();
    const hit = sn && document.activeElement?.id !== "manualSerial" && has(sn);
    if (hit) setDd(hit.serial);
  } else if (ddValue !== "auto" && !has(ddValue)) {
    $("manualSerial").value = ddValue;
    setDd("manual");
  }
}

let probeBusy = false;
let probeErr = "";
let serverListAt = 0;
let probeSource = ""; // where the list came from: "usb" or the server's address
// The ST-LINKs that a connection can use: via the ST-LINK server (stlink-forward on Android) its
// list, otherwise the ones on USB. The server is asked less often than USB is looked at, unless
// `now` (the list is opened, or the server setting changed).
async function refreshProbes(now = false) {
  if (probeBusy) return;
  const tcp = $("tcp").checked;
  const tcpHost = $("tcpHost").value.trim() || "127.0.0.1", tcpPort = parseInt($("tcpPort").value, 10) || defaultPort;
  const source = tcp ? `${tcpHost}:${tcpPort}` : "usb";
  if (tcp && !now && source === probeSource && Date.now() - serverListAt < 7500) return;
  probeBusy = true;
  if (source !== probeSource) { probes = []; probeErr = ""; probeSource = source; } // not another server's
  try {
    probes = await invoke("list_stlinks", { tcp, tcpHost, tcpPort });
    probeErr = "";
    syncSelection();
  } catch (err) {
    // keep the last list and selection; report a failure only once
    if (String(err) !== probeErr) sysLog("error", "ST-LINK search failed: " + err);
    probeErr = String(err);
  } finally { probeBusy = false; if (tcp) serverListAt = Date.now(); }
  $("ddLabel").textContent = ddLabel();
  if (!$("ddList").hidden) renderDdList();
  if (cardFor) {
    // (without a serial number, the USB location in the last detail tells them apart)
    const p = probes.find((x) => x.serial === cardFor.serial && (x.serial || x.details.at(-1)?.[1] === cardFor.details.at(-1)?.[1]));
    // don't rebuild the card while the nickname is being typed
    if (p) { if (document.activeElement?.id !== "nickname") fillCard(p); } else hideCard();
  }
}

function openDd() {
  leaveField(true);
  renderDdList();
  $("ddList").hidden = false;
  fitDropdown($("ddList"), $("ddBtn"));
  refreshProbes(true);

}
function closeDd() {
  $("ddList").hidden = true;
  hideCard(); // the info card only lives while the list is open
}

function fillCard(p) {
  cardFor = p;
  const f = $("flyout");
  f.textContent = "";
  const x = Object.assign(document.createElement("button"), { className: "fx", textContent: "×", title: "Close" });
  x.addEventListener("click", hideCard);
  const h = Object.assign(document.createElement("h5"), { textContent: p.model });
  const sub = Object.assign(document.createElement("div"), { className: "hint", textContent: p.hint || "" });
  const t = document.createElement("table");
  for (const [k, v] of p.details) {
    const tr = t.insertRow();
    tr.insertCell().textContent = k;
    tr.insertCell().textContent = v;
  }
  f.append(x, h, sub);
  if (p.serial) {
    const nr = Object.assign(document.createElement("div"), { className: "nickrow" });
    const lab = Object.assign(document.createElement("label"), { htmlFor: "nickname", textContent: "Nickname" });
    const inp = Object.assign(document.createElement("input"), {
      id: "nickname", value: nick(p.serial), maxLength: 40, spellcheck: false, placeholder: "Name for this ST-LINK",
    });
    inp.dataset.tip = "Your own name for this ST-LINK, shown in the list and saved in strtt-gui-nicknames.json next to the program.";
    inp.addEventListener("input", () => saveNickSoon(p.serial, inp.value));
    inp.addEventListener("keydown", (e) => { if (e.key === "Enter") inp.blur(); });
    nr.append(lab, inp);
    f.appendChild(nr);
  }
  f.appendChild(t);
  if (p.serial) {
    const row = Object.assign(document.createElement("div"), { className: "row use" });
    const use = Object.assign(document.createElement("button"), { className: "btn small", textContent: "Use this ST-LINK" });
    use.dataset.tip = "Select this ST-LINK for the connection.";
    use.addEventListener("click", () => { setDd(p.serial); closeDd(); hideCard(); });
    const copy = Object.assign(document.createElement("button"), { className: "btn small", textContent: "Copy info" });
    copy.dataset.tip = "Copy all information about this ST-LINK to the clipboard without selecting it.";
    copy.addEventListener("click", async () => {
      // copy only: the current selection stays as it is
      closeDd();
      hideCard();
      try {
        await navigator.clipboard.writeText(p.details.map(([k, v]) => `${k}: ${v}`).join("\n"));
        sysLog("info", `Info for ST-LINK ${p.serial} copied to the clipboard.`);
      } catch (err) { sysLog("error", "Copy failed: " + err); }
    });
    row.append(use, copy);
    f.appendChild(row);
  }
}
function showCard(p, anchor) {
  fillCard(p);
  const f = $("flyout");
  f.hidden = false;
  const sb = $("sidebar").getBoundingClientRect();
  const a = anchor.getBoundingClientRect();
  f.style.left = `${sb.right + 8}px`;
  f.style.top = `${a.top - 8}px`;
  clampFixed(f); // small window: move it left/up as needed, it scrolls if it is still too large
}

// Pointing at the closed ST-LINK field shows the card of the selected entry, as pointing at that
// entry in the open list does. It goes when the pointer leaves the field and the card.
let fieldTimer = null, fieldCard = false, fieldSeq = 0;
function enterField() {
  clearTimeout(fieldTimer);
  if (!$("ddList").hidden || (fieldCard && !$("flyout").hidden)) return;
  fieldTimer = setTimeout(async () => {
    const seq = ++fieldSeq;
    if (ddValue === "auto" && !(await checkAuto())) return;
    if (seq !== fieldSeq || !$("ddList").hidden) return;
    const p = probeBySerial(ddValue === "auto" ? autoState.serial : selectedSerial());
    if (!p) return;
    const b = $("ddBtn");
    showCard(p, b);
    fieldCard = true;
    // no room beside the settings: below the field, so that the field stays usable
    const f = $("flyout"), a = b.getBoundingClientRect(), r = f.getBoundingClientRect();
    if (r.left < a.right && r.top < a.bottom + 4) {
      f.style.top = `${a.bottom + 4}px`;
      f.style.maxHeight = `${Math.max(120, window.innerHeight - a.bottom - 4 - EDGE)}px`;
    }
  }, 150);
}
function leaveField(now = false) {
  clearTimeout(fieldTimer);
  fieldSeq++;
  const hide = () => {
    if (fieldCard && document.activeElement?.id === "nickname" && !now) return; // being typed
    if (fieldCard) hideCard();
    if ($("ddList").hidden) clearAutoPick();
  };
  if (now) hide(); else fieldTimer = setTimeout(hide, 400); // time to move on to the card
}
for (const id of ["ddBtn", "flyout"]) {
  // (mouse only: a tap opens the list)
  $(id).addEventListener("pointerenter", (e) => {
    if (e.pointerType !== "mouse") return;
    if (id === "ddBtn") enterField(); else if (fieldCard) clearTimeout(fieldTimer);
  });
  $(id).addEventListener("pointerleave", (e) => { if (e.pointerType === "mouse" && $("ddList").hidden) leaveField(); });
}

function hideCard() {
  fieldCard = false;
  $("flyout").hidden = true;
  cardFor = null;
}

$("ddBtn").addEventListener("click", () => ($("ddList").hidden ? openDd() : closeDd()));
$("btnRefresh").addEventListener("click", refreshProbes);
document.addEventListener("mousedown", (e) => {
  if (!$("dd").contains(e.target) && !$("flyout").contains(e.target) && !$("ddList").hidden) closeDd();
  hideTip();
  if (!$("flyout").hidden && !$("flyout").contains(e.target) && !$("dd").contains(e.target)) hideCard();
});
document.addEventListener("keydown", (e) => { if (e.key === "Escape") { closeDd(); hideCard(); } });
window.addEventListener("resize", () => {
  hideCard();
  hideTip();
  if (!$("ddList").hidden) fitDropdown($("ddList"), $("ddBtn"));
});

// ---------------------------------------------------------------------------
// Tooltips: appear after 2 s hovering a control or its label
// ---------------------------------------------------------------------------
let tipTimer = null, tipEl = null, tipX = 0, tipY = 0;

function tipFor(target) {
  const el = target.closest("[data-tip], label");
  if (!el) return null;
  if (el.dataset.tip) return { el, text: el.dataset.tip };
  // label without its own tip: use the tip of the control it belongs to
  const ctl = (el.htmlFor && document.getElementById(el.htmlFor)) || el.querySelector("[data-tip]");
  return ctl && ctl.dataset.tip ? { el, text: ctl.dataset.tip } : null;
}
function hideTip() {
  clearTimeout(tipTimer);
  tipTimer = null;
  tipEl = null;
  $("tooltip").hidden = true;
}
function placeTip() {
  const t = $("tooltip");
  t.style.maxWidth = `${Math.min(320, window.innerWidth - 2 * EDGE)}px`;
  t.style.left = "0px"; t.style.top = "0px"; // measure at its natural size first
  const w = t.offsetWidth, h = t.offsetHeight;
  let y = tipY + 18;
  if (y + h > window.innerHeight - EDGE) y = tipY - h - 10; // no room below: above the pointer
  t.style.left = `${Math.min(tipX + 12, window.innerWidth - w - EDGE)}px`;
  t.style.top = `${y}px`;
  clampFixed(t);
}
// Driven by every pointer movement (not only mouseover), so the tip also starts when the
// pointer comes to rest on an element without crossing a boundary first.
function trackTip(e) {
  tipX = e.clientX; tipY = e.clientY;
  const hit = e.target instanceof Element ? tipFor(e.target) : null;
  if (!hit) { if (tipEl) hideTip(); return; }
  if (hit.el === tipEl) { if (!$("tooltip").hidden) placeTip(); return; }
  hideTip();
  tipEl = hit.el;
  tipTimer = setTimeout(() => {
    if (!tipEl || !tipEl.isConnected) return;
    const t = $("tooltip");
    t.textContent = hit.text;
    t.hidden = false;
    placeTip();
  }, HOVER_DELAY_MS);
}
document.addEventListener("pointermove", trackTip, true);
document.addEventListener("mouseover", trackTip, true);
document.documentElement.addEventListener("mouseleave", hideTip);
window.addEventListener("blur", hideTip);
document.addEventListener("keydown", hideTip, true);
document.addEventListener("wheel", () => { if (tipEl) hideTip(); }, { passive: true });

invoke("app_version").then(([v, c]) => { $("appVer").textContent = `${v} · ${c}`; }).catch(() => {});

(async function init() {
  const s = await loadSettings();
  setDd(s.probe || "auto");
  setStatus("disconnected", "Disconnected");
  updateForm();
  rerender();
  await loadNicks();
  await refreshProbes(true); // also preselects the last ST-LINK or keeps it as manual serial
  // another ST-LINK server, or USB instead: a new list
  for (const id of ["tcp", "tcpHost", "tcpPort"]) $(id).addEventListener("change", () => refreshProbes(true));
  settingsReady = true;
  saveSettings();
  setInterval(refreshProbes, 2500); // follow probes being plugged in and out
})();

// ---------------------------------------------------------------------------
// Magnifier: hovering one character of the output for 2 s shows it twice as large above it
// ---------------------------------------------------------------------------
(() => {
  const term = $("term");
  const mag = Object.assign(document.createElement("div"), { className: "magnifier", hidden: true });
  document.body.appendChild(mag);
  let timer = null;
  let cur = null; // {key, rect, node}

  // the character (or tofu box) under the pointer, with its on-screen box
  function charAt(x, y) {
    const el = document.elementFromPoint(x, y);
    if (!el || !term.contains(el)) return null;
    if (el.closest(".hexhead")) {
      const off = el.closest(".off[data-off]");
      if (!off) return null;
      const n = +off.dataset.off;
      return { key: off, rect: off.getBoundingClientRect(), text: `0x${n.toString(16).toUpperCase().padStart(2, "0")} = ${n}`, color: getComputedStyle(off).color };
    }
    const box = el.closest(".tofu");
    if (box) return { key: box, rect: box.getBoundingClientRect(), node: box, color: getComputedStyle(box).color };
    const r = document.caretRangeFromPoint ? document.caretRangeFromPoint(x, y) : null;
    const n = r && r.startContainer;
    if (!n || n.nodeType !== Node.TEXT_NODE || !term.contains(n)) return null;
    for (const off of [r.startOffset, r.startOffset - 1]) {
      if (off < 0 || off >= n.data.length) continue;
      const ch = n.data[off];
      if (/\s/.test(ch)) continue;
      const cr = document.createRange();
      cr.setStart(n, off); cr.setEnd(n, off + 1);
      const rect = cr.getBoundingClientRect();
      if (x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom) {
        return { key: n.data + "@" + off, textNode: n, off, rect, ch, color: getComputedStyle(n.parentElement).color };
      }
    }
    return null;
  }
  function hide() { mag.hidden = true; }
  function show(c) {
    const base = parseFloat(getComputedStyle(term).fontSize);
    const fs = Math.max(base, Math.min(MAG_MAX_PX, Math.max(MAG_MIN_PX, base * 2)));
    // same size and same content as on screen (large fonts): nothing to gain, don't show it.
    // The index line and ruler still show, because they add the hex + decimal value.
    if (fs <= base && c.text === undefined) return;
    mag.textContent = "";
    mag.style.fontSize = fs + "px";
    mag.style.color = c.color;
    if (c.node) mag.appendChild(c.node.cloneNode(true)); else mag.textContent = c.text ?? c.ch;
    mag.hidden = false;
    const w = mag.offsetWidth, h = mag.offsetHeight;
    let left = c.rect.left + c.rect.width / 2 - w / 2;
    let top = c.rect.top - h - 6; // above the character
    if (top < 2) top = c.rect.bottom + 6; // no room above: below instead
    mag.style.left = left + "px";
    mag.style.top = top + "px";
    clampFixed(mag);
  }
  let mx = -1, my = -1;
  function track() {
    if (mx < 0) return;
    const c = charAt(mx, my);
    const same = c && cur && c.key === cur.key && (!c.textNode || c.textNode === cur.textNode);
    if (same) return;
    cur = c;
    hide();
    clearTimeout(timer);
    if (c) timer = setTimeout(() => show(c), HOVER_DELAY_MS);
  }
  term.addEventListener("mousemove", (e) => { mx = e.clientX; my = e.clientY; track(); });
  // content scrolled under a resting pointer (autoscroll): follow whatever is under it now
  term.addEventListener("scroll", track);
  const reset = () => { mx = -1; cur = null; clearTimeout(timer); hide(); };
  term.addEventListener("mouseleave", reset);
  term.addEventListener("mousedown", () => { cur = null; clearTimeout(timer); hide(); });
})();

// ---------------------------------------------------------------------------
// Output toolbar: one row; items that do not fit move, from the left, into the "…" menu
// ---------------------------------------------------------------------------
var toolbar = (() => {
  const tools = $("tools"), inner = $("toolsInner"), btn = $("btnMore"), menu = $("moreMenu");
  const groups = [...inner.querySelectorAll(".tgroup:not(.fixed)")];
  const units = groups.flatMap((g) => [...g.querySelectorAll(":scope > .titem")].map((el) => ({ el, g })));
  const visible = (el) => getComputedStyle(el).display !== "none";

  function restore() {
    menu.textContent = "";
    for (const u of units) u.g.appendChild(u.el); // original order is preserved
    for (const g of groups) g.classList.remove("gone", "first");
  }
  function markFirst() {
    for (const g of groups) g.classList.remove("first");
    const firstShown = groups.find((g) => !g.classList.contains("gone") && g.children.length);
    if (firstShown && btn.hidden) firstShown.classList.add("first");
  }
  let lastSig = "";
  function layout() {
    // nothing that affects the width changed (e.g. typing digits): leave the DOM alone
    const sig = [tools.clientWidth, ...units.map((u) => visible(u.el) ? u.el.offsetWidth : -1)].join(",");
    if (sig === lastSig) return;
    const active = document.activeElement;
    const open = !menu.hidden;
    restore();
    btn.hidden = true;
    markFirst();
    if (inner.offsetWidth <= tools.clientWidth) { menu.hidden = true; finish(active); return; }
    btn.hidden = false;
    const moved = [];
    for (const u of units) {
      if (inner.offsetWidth <= tools.clientWidth) break;
      moved.push(u);
      u.el.remove();
      if (!u.g.querySelector(":scope > .titem")) u.g.classList.add("gone");
    }
    // menu: moved items in their groups, in toolbar order
    let cur = null, mg = null;
    for (const u of moved) {
      if (u.g !== cur) { cur = u.g; mg = Object.assign(document.createElement("div"), { className: "mgroup" }); menu.appendChild(mg); }
      mg.appendChild(u.el);
    }
    for (const m of [...menu.children]) if (![...m.children].some(visible)) m.remove();
    markFirst();
    menu.hidden = !open;
    if (open) place();
    finish(active);
  }
  function finish(active) {
    // moving an element in the DOM takes the focus away: give it back
    if (active && active !== document.body && active.isConnected && document.activeElement !== active) active.focus({ preventScroll: true });
    lastSig = [tools.clientWidth, ...units.map((u) => visible(u.el) ? u.el.offsetWidth : -1)].join(",");
  }
  function place() {
    const hb = btn.getBoundingClientRect(), pb = menu.offsetParent.getBoundingClientRect();
    menu.style.maxWidth = `${window.innerWidth - 2 * EDGE}px`;
    // keep the right edge inside the window
    const maxLeft = window.innerWidth - EDGE - menu.offsetWidth - pb.left;
    menu.style.left = Math.max(EDGE - pb.left, Math.min(hb.left - pb.left, maxLeft)) + "px";
    fitDropdown(menu, btn.closest(".head"));
  }
  btn.addEventListener("click", (e) => { e.stopPropagation(); menu.hidden = !menu.hidden; if (!menu.hidden) place(); });
  document.addEventListener("mousedown", (e) => {
    if (!menu.hidden && !menu.contains(e.target) && e.target !== btn) menu.hidden = true;
  });
  document.addEventListener("keydown", (e) => { if (e.key === "Escape") menu.hidden = true; });
  let t = null;
  const soon = () => { clearTimeout(t); t = setTimeout(layout, 30); };
  new ResizeObserver(soon).observe(tools);
  return { layout: soon };
})();
