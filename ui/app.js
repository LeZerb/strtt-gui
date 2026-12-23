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
const history = []; let histPos = 0;

async function sendText() {
  const el = $("txText");
  const text = el.value;
  const data = new TextEncoder().encode(text + EOL[$("eol").value]);
  if (!data.length) return;
  if (await sendBytes(data)) {
    if (text && history[history.length - 1] !== text) history.push(text);
    histPos = history.length;
    el.value = "";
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
$("txText").addEventListener("keydown", (e) => {
  if (e.key === "Enter") { e.preventDefault(); if (connState === "connected") sendText(); }
  else if (e.key === "ArrowUp" && history.length) { e.preventDefault(); histPos = Math.max(0, histPos - 1); e.target.value = history[histPos]; }
  else if (e.key === "ArrowDown" && history.length) {
    e.preventDefault(); histPos = Math.min(history.length, histPos + 1); e.target.value = history[histPos] ?? "";
  }
});
// Hex send field. A byte fills from the right: "a" shows 0a, a further "3" makes it a3; a space or
// comma ends the byte. Only 0-9, a-f, A-F, space and comma get in, one separator at a time, and a
// comma is followed by a space. Separators are spaces until a comma is entered, then ", " everywhere
// until the input starts anew. Deleting a whole byte also deletes the separator in front of it. The field works from the text changes ("input" events), not from
// key presses, so on-screen keyboards that send whole words, pasting and autocomplete work too.
//
// `raw` is the field's text with a one-digit byte written as that one digit; the field shows it with
// a leading 0 that the app filled in (drawn in teal by the layer behind the field). A digit typed
// right after a one-digit byte completes it ("0a" + "3" = "a3").
const hexInput = (() => {
  const el = $("txHex");
  let raw = "", shown = "";
  const HEX = /[0-9a-f]/i;
  const tokens = (r) => [...r.matchAll(/[0-9a-f]+/gi)].map((m) => ({ at: m.index, len: m[0].length }));
  const show = (r) => r.replace(/(^|[^0-9a-f])([0-9a-f])(?![0-9a-f])/gi, "$10$2");
  // positions: raw -> shown (one extra 0 in front of each one-digit byte that starts before `i`)
  const toShown = (r, i) => i + tokens(r).filter((t) => t.len === 1 && t.at < i).length;
  // shown -> raw (the added 0 maps to the start of its byte)
  const toRaw = (r, d) => {
    let pos = 0;
    for (const t of tokens(r)) {
      if (t.len !== 1) continue;
      if (d <= t.at + pos) break;
      if (d === t.at + pos + 1) return t.at; // just after the added 0
      pos++;
    }
    return Math.min(d - pos, r.length);
  };
  // The field's separator style, ", " or " ": the separator typed last decides for the whole field
  // (see apply)
  let sep = " ";
  // Clean up raw text and move the cursor along: bytes of at most two digits (a longer run is split
  // into pairs from the left), every separator in the field's style
  function normalize(r, cur) {
    let out = "", c = -1;
    for (const m of r.matchAll(/[0-9a-f]+|[^0-9a-f]+/gi)) {
      const t = m[0], a = m.index, b = a + t.length;
      if (cur === a && c < 0) c = out.length;
      if (HEX.test(t[0])) {
        for (let k = 0; k < t.length; k += 2) {
          if (k) out += sep;
          if (cur > a + k && cur <= Math.min(a + k + 2, b) && c < 0) c = out.length + (cur - a - k);
          out += t.slice(k, k + 2);
        }
      } else {
        if (!out) { if (cur > a && cur <= b && c < 0) c = 0; continue; } // no separator in front
        out += sep;
        if (cur > a && cur <= b && c < 0) c = out.length;
      }
    }
    return { raw: out, cur: c < 0 ? out.length : c };
  }
  // Layer behind the (transparent) text of the field: the same text, with the filled-in 0s in teal
  const shade = $("txHexShade");
  function paint() {
    shade.replaceChildren();
    let last = 0;
    for (const m of raw.matchAll(/(^|[^0-9a-f])([0-9a-f])(?![0-9a-f])/gi)) {
      const at = toShown(raw, m.index + m[1].length);
      shade.append(shown.slice(last, at));
      const z = document.createElement("span");
      z.className = "fill";
      z.textContent = "0";
      shade.append(z);
      last = at + 1;
    }
    shade.append(shown.slice(last));
    shade.scrollLeft = el.scrollLeft;
  }
  const follow = () => { shade.scrollLeft = el.scrollLeft; };
  for (const ev of ["scroll", "select", "keyup", "pointerup", "focus", "blur"]) el.addEventListener(ev, follow);
  document.addEventListener("selectionchange", () => { if (document.activeElement === el) follow(); });
  function set(r, cur) {
    raw = r;
    shown = el.value = show(r);
    const d = toShown(r, cur);
    if (document.activeElement === el) el.setSelectionRange(d, d);
    paint();
    requestAnimationFrame(follow); // the field scrolls to the cursor after this
  }
  // On-screen keyboards often compose a whole word (the text is not final until it ends): leave the
  // field alone meanwhile and apply the word as one change when it is done
  let composing = false;
  // the whole content selected when the change began (select all, then type or paste)
  let replacingAll = false;
  el.addEventListener("beforeinput", () => {
    if (!composing) replacingAll = el.value !== "" && el.selectionStart === 0 && el.selectionEnd === el.value.length;
  });
  el.addEventListener("compositionstart", () => {
    composing = true;
    replacingAll = el.value !== "" && el.selectionStart === 0 && el.selectionEnd === el.value.length;
  });
  el.addEventListener("compositionend", (e) => { composing = false; apply(e); });
  el.addEventListener("input", (e) => { if (!composing && !e.isComposing) apply(e); });
  function apply(e) {
    const now = el.value;
    if (now === shown) return;
    const all = replacingAll;
    replacingAll = false;
    // what changed, in the shown text: [p, oldEnd) was replaced by `ins`
    let p = 0;
    while (p < shown.length && p < now.length && shown[p] === now[p]) p++;
    let s = 0;
    while (s < shown.length - p && s < now.length - p && shown[shown.length - 1 - s] === now[now.length - 1 - s]) s++;
    const rp = toRaw(raw, p), re = toRaw(raw, shown.length - s);
    const ins = now.slice(p, now.length - s).replace(/0x/gi, "").replace(/[^0-9a-f ,]/gi, "");
    let r = raw.slice(0, rp) + ins + raw.slice(re), cur = rp + ins.length;
    // Deleting a filled-in 0 (Delete in front of it, Backspace after it) deletes its one-digit byte
    let gone = raw.slice(rp, re);
    if (!ins && rp === re && now.length < shown.length && HEX.test(raw[rp] || "")) {
      gone = raw[rp];
      r = raw.slice(0, rp) + raw.slice(rp + 1);
      cur = rp;
    }
    // Deleting (part of) a separator between two bytes: bytes always stay separated, so the
    // separator stays and the cursor moves over it
    // Spaces by default; once a comma is typed or pasted, every separator is ", " and stays so (a
    // typed space gives ", " too) until the input starts anew: the whole content replaced at once
    // (then the new text decides) or the field emptied
    if (all && now !== "") sep = now.includes(",") ? ", " : " ";
    else if (ins.includes(",")) sep = ", ";
    if (!ins && gone && /^[ ,]+$/.test(gone)) {
      const left = raw.slice(0, rp).replace(/[ ,]+$/, ""), right = raw.slice(re).replace(/^[ ,]+/, "");
      if (left && !right) { r = left; cur = left.length; } // a separator at the end just goes
      else if (left && right) {
        r = left + " " + right;
        cur = e.inputType === "deleteContentForward" ? left.length + 1 : left.length;
      }
    }
    // Deleting a whole byte at the end takes the separator in front of it along ("a3 0b" -> "a3",
    // "a3, 0b" -> "a3"): only a separator just typed stays, so the next byte can be started. (In the
    // middle, the two separators left around the gap become one in normalize.)
    if (!ins && /[0-9a-f]/i.test(gone) && tokens(r).length < tokens(raw).length && /^[ ,]*$/.test(r.slice(cur))) {
      r = r.replace(/[ ,]+$/, "");
      cur = Math.min(cur, r.length);
    }
    if (!/[0-9a-f]/i.test(r)) sep = " "; // emptied: starts anew
    const n = normalize(r, cur);
    set(n.raw, n.cur);
    updateHexInfo();
  }
  return { reset: () => { raw = shown = el.value; sep = raw.includes(",") ? ", " : " "; paint(); } };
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
