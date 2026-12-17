/*
 * Hatoba's social film: one nginx 502, fixed by the assistant beside the terminal with every command
 * approved first, then the same vault on every device through the user's own Cloudflare account.
 *
 * The app on screen is the app: the DOM snapshots that the promo film's capture.py saves from the
 * mock frontend, loaded into iframes and moved by their own elements. The film draws only what is
 * not the app: the stage, the pointer, the captions, the sync diagram and the end card.
 *
 * Every frame is a pure function of time, so Lemo-Opuscar's render tools can step through the page
 * in any order (window.render, window.DUR, window.EV and window.TEXTS are their contract). Times are
 * seconds on a 120 BPM grid, a beat every half second, and mix.py reads the same times from
 * window.EV. ?lang=zh switches the copy to Chinese.
 */
import { clamp, lerp, seg, ss, eo, ei, eio, hash, TAU } from "/core/lib.js";

const Q = new URLSearchParams(location.search);
const LANG = Q.get("lang") === "zh" ? "zh" : "en";
const W = 1920;
const H = 1080;
// The render tools can ask for a larger frame than the 1920×1080 the film is laid out in.
const K = innerWidth / W;
const DUR = 44;

// The captions are the website's and the promo film's, so the film says nothing the product
// doesn't. `run` is the label of the app's approve button, which the film looks up by its text.
const COPY = {
  en: {
    prompt: "nginx keeps returning 502. Find out why and fix it.",
    ai: "An AI assistant beside every terminal.",
    approval: "Each command waits for your approval.",
    sync: "Sync through your own Cloudflare account.",
    e2e: "End-to-end encrypted: your account only ever holds ciphertext.",
    run: "Run",
    cloud: "Your Cloudflare account",
    chat: "Fix nginx 502",
    tagline: "Open-source SSH client with AI and encrypted sync",
    meta: "WINDOWS · LINUX · MACOS · OPEN SOURCE · MIT",
  },
  zh: {
    prompt: "nginx 一直返回 502，找出原因并修好它。",
    ai: "每个终端旁，都有 AI 助手。",
    approval: "每条命令都要等你批准。",
    sync: "通过你自己的 Cloudflare 账户同步。",
    e2e: "端到端加密：你的账户里只有密文。",
    run: "运行",
    cloud: "你的 Cloudflare 账户",
    chat: "修复 nginx 502",
    tagline: "内置 AI 与加密同步的开源 SSH 客户端",
    meta: "WINDOWS · LINUX · MACOS · 开源 · MIT 许可",
  },
};
const C = COPY[LANG];
const URL_TEXT = "hatoba.fog.moe";
document.documentElement.lang = LANG === "zh" ? "zh-CN" : "en";

const T = {
  lock: [0.5, 1.0, 1.5],
  pull: [2.0, 3.6],
  panel: 4.0,
  type: [4.5, 6.0],
  send: 6.5,
  sweep: [7.0, 8.3],
  closer: [8.4, 8.9],
  runs: [9.5, 10.5, 19.0, 20.5],
  found: 11.0,
  card: 14.0,
  pointer: [16.5, 17.8],
  hush: 18.5,
  back: [20.6, 21.05],
  aiType: [21.05, 21.45],
  ok: [21.5, 21.75, 22.0],
  dive: [22.25, 22.7],
  whip: [24.0, 24.5],
  node: 24.5,
  chips: [26.0, 27.0, 28.0],
  track: [26.0, 27.3],
  vault: [30.0, 31.0],
  rows: [31.5, 32.5, 33.5],
  end: 36.0,
  icon: 36.25,
  word: 36.75,
  tagline: 37.5,
  meta: 38.5,
  url: 39.0,
};
// The third approval is the one the film stops for.
const CLICK = T.runs[2];
// The app starts a command this long after its approval.
const LAG = 0.12;
const FLIGHT = 1;
const TOASTS = [
  [4.3, 8.8, C.ai],
  [14.5, 18.5, C.approval],
  [25.35, 29.9, C.sync],
  [30.2, 35.9, C.e2e],
];

// One accent, the sea of the app icon. Red is the 502's and leaves with it.
const PAL = {
  bg0: "#07080c",
  bg1: "#131722",
  cool: "#24408a",
  panel: "#151922",
  raised: "#1e2330",
  raised2: "#2a3040",
  line: "rgba(255,255,255,.1)",
  text: "#e8eaf0",
  soft: "#c3c8d4",
  dim: "#8a90a0",
  mute: "#5c6272",
  accent: "#22a6e8",
  red: "#ff5b52",
  host: "#c9d3e6",
  key: "#e3c08a",
  chat: "#9fb0ff",
};

const UI = '"Inter Variable", "Noto Sans SC", sans-serif';
const MONO = '"Cascadia Mono", "Noto Sans SC", monospace';
const DISPLAY = '"Archivo Variable", sans-serif';
const font = (px, weight = 500, family = UI) => `${weight} ${px}px ${family}`;

function rgba(hex, a) {
  const n = parseInt(hex.slice(1), 16);
  return `rgba(${(n >> 16) & 255},${(n >> 8) & 255},${n & 255},${a})`;
}

const [BACK, FRONT] = ["back", "front"].map((id) => {
  const canvas = document.getElementById(id);
  canvas.width = W * K;
  canvas.height = H * K;
  return canvas.getContext("2d");
});
let g = BACK;
const worldEl = document.getElementById("world");
const winEl = document.getElementById("win");

// ───────────────────────── layout, in world pixels ─────────────────────────

// capture.py saves the assistant's states from a 1400×660 window. Each snapshot is laid out at that
// size and zoomed by Z, so in the establishing shot its text sits on whole pixels as the app's does.
const Z = 1.3;
// A close-up lays the app out again on the film's pixels instead of magnifying that layout: at CLOSE
// one pixel of the snapshot is one pixel of the frame, so edges stay whole and a scroll or a folding
// card moves a pixel at a time. Magnified, each step would be CLOSE pixels and the motion would tick.
const CLOSE = 2.1;
const WIN = { x: 50, y: 36, w: 1400 * Z, h: 660 * Z, r: 16 };
const MID = WIN.y + WIN.h / 2;
const GAP = 170;
const NODE = { x: WIN.x + WIN.w + GAP, y: MID - 360, w: 1110, h: 720 };
const PEER = { x: NODE.x + NODE.w + GAP, y: WIN.y, w: WIN.w, h: WIN.h };
const CHIP = { w: 860, h: 150 };
Object.assign(winEl.style, {
  left: `${WIN.x}px`,
  top: `${WIN.y}px`,
  width: `${WIN.w}px`,
  height: `${WIN.h}px`,
  borderRadius: `${WIN.r}px`,
});

const POSE = {};

// ───────────────────────── camera ─────────────────────────

// Zoom moves in log space, and the pose that is zoomed in further keeps its centre on a straight
// screen path, so a dive lands on its subject instead of sweeping past it.
function between(a, b, u) {
  const z = Math.exp(lerp(Math.log(a.z), Math.log(b.z), u));
  if (a.z >= b.z) {
    const k = (b.z * u) / z;
    return { x: a.x - (a.x - b.x) * k, y: a.y - (a.y - b.y) * k, z };
  }
  const k = (a.z * (1 - u)) / z;
  return { x: b.x - (b.x - a.x) * k, y: b.y - (b.y - a.y) * k, z };
}

// The camera cuts between locked-off poses with short moves and never drifts: text that slides a
// fraction of a pixel per frame lands on a different pixel grid every frame and shimmers.
const MOVES = [
  [T.pull, "bad", "main", eio],
  [T.closer, "main", "panel", eio],
  [T.back, "panel", "shell", eio],
  [T.dive, "shell", "ok", eio],
  [T.whip, "ok", "send", eo],
  [T.track, "send", "receive", eio],
  [T.vault, "receive", "vault", eio],
];
function cameraAt(t) {
  let pose = POSE.bad;
  for (const [[t0, t1], from, to, ease] of MOVES) {
    if (t < t0) break;
    pose = t < t1 ? between(POSE[from], POSE[to], ease(seg(t, t0, t1))) : POSE[to];
  }
  return pose;
}

// While the camera moves, the picture is turned by an angle too small to see. Text under a transform
// that only scales and shifts is drawn on whole pixel rows, so in a slow zoom every line would step
// on its own, a pixel at a time. Turned, the lines move as one. A locked pose is never turned.
const TURN = (0.04 * Math.PI) / 180;
const moving = (t) => MOVES.some(([[t0, t1]]) => t > t0 && t < t1);

let CAM = { x: 960, y: 540, z: 1 };
let turn = 0;
let inWorld = false;
// World to screen, as the six numbers that a canvas and a CSS matrix() both take.
function lens() {
  const cos = Math.cos(turn) * K * CAM.z;
  const sin = Math.sin(turn) * K * CAM.z;
  return [cos, sin, -sin, cos, (K * W) / 2 - cos * CAM.x + sin * CAM.y, (K * H) / 2 - sin * CAM.x - cos * CAM.y];
}
function world() {
  g.setTransform(...lens());
  inWorld = true;
}
function screen() {
  g.setTransform(K, 0, 0, K, 0, 0);
  inWorld = false;
}
const toScreen = (p) => ({ x: (p.x - CAM.x) * CAM.z + W / 2, y: (p.y - CAM.y) * CAM.z + H / 2 });

// ───────────────────────── drawing helpers ─────────────────────────

// What readcheck.mjs times: every caption the viewer has to read, with its box on screen.
let texts = [];
function note(id, text, x, y, w, h, pass = false) {
  const a = inWorld ? toScreen({ x, y }) : { x, y };
  const k = inWorld ? CAM.z : 1;
  const entry = { id, text, x0: a.x * K, y0: a.y * K, x1: (a.x + w * k) * K, y1: (a.y + h * k) * K };
  if (pass) entry.pass = true;
  texts.push(entry);
}

function rr(x, y, w, h, r) {
  g.beginPath();
  g.roundRect(x, y, w, h, Math.max(0, Math.min(r, w / 2, h / 2)));
}

function glow(x, y, r, color, a) {
  if (a <= 0 || r <= 0) return;
  const gr = g.createRadialGradient(x, y, 0, x, y, r);
  gr.addColorStop(0, rgba(color, a));
  gr.addColorStop(0.45, rgba(color, a * 0.35));
  gr.addColorStop(1, rgba(color, 0));
  g.fillStyle = gr;
  g.fillRect(x - r, y - r, r * 2, r * 2);
}

// Canvas shadows ignore the transform, so their sizes follow the camera by hand.
function shadow(strength) {
  const k = K * (inWorld ? CAM.z : 1);
  g.shadowColor = `rgba(0,0,0,${0.55 * strength})`;
  g.shadowBlur = 60 * k;
  g.shadowOffsetY = 24 * k;
}

function surface(x, y, w, h, { r = 14, fill = PAL.raised, stroke = PAL.line, lw = 1, lift = 0, alpha = 1 } = {}) {
  g.save();
  g.globalAlpha *= alpha;
  if (lift > 0) shadow(lift);
  g.fillStyle = fill;
  rr(x, y, w, h, r);
  g.fill();
  g.shadowColor = "transparent";
  if (stroke) {
    g.lineWidth = lw;
    g.strokeStyle = stroke;
    rr(x + lw / 2, y + lw / 2, w - lw, h - lw, r);
    g.stroke();
  }
  g.restore();
}

function label(
  s,
  x,
  y,
  { f = font(24), color = PAL.text, align = "left", alpha = 1, spacing = 0, stretch = "normal" } = {},
) {
  g.save();
  g.globalAlpha *= alpha;
  g.font = f;
  g.fontStretch = stretch;
  g.letterSpacing = `${spacing}px`;
  g.fillStyle = color;
  g.textAlign = align;
  g.textBaseline = "alphabetic";
  g.fillText(s, x, y);
  const w = g.measureText(s).width;
  g.restore();
  return w;
}
function widthOf(s, f, spacing = 0) {
  g.save();
  g.font = f;
  g.letterSpacing = `${spacing}px`;
  const w = g.measureText(s).width;
  g.restore();
  return w;
}

// Glyphs on a 24-unit grid for the diagram, which is the film's own drawing and not the app's.
const GLYPHS = {
  check: "M5 12.5l4.5 4.5L19 7.5",
  server: "M4 5h16v6H4zM4 13h16v6H4zM7.5 8h.01M7.5 16h.01",
  key: "M8 20a4 4 0 1 1 0-8 4 4 0 0 1 0 8zM11 13.2L20 4M16.5 7.5l2.5 2.5",
  lock: "M6 11h12v9H6zM8.5 11V8a3.5 3.5 0 0 1 7 0v3",
  cloud: "M7 18a4 4 0 0 1-.6-7.96A5.5 5.5 0 0 1 17 8.5a4.75 4.75 0 0 1 .5 9.5z",
};
const FILLED = {
  sparkle: "M12 2Q13 11 22 12Q13 13 12 22Q11 13 2 12Q11 11 12 2Z",
  pointer: "M3 2v17l4.6-4 3 6.6 2.4-1.1-3-6.5h5.4z",
};
const paths = {};
function glyph(name, x, y, size, color, { alpha = 1, weight = 1.8 } = {}) {
  const filled = name in FILLED;
  paths[name] ??= new Path2D(filled ? FILLED[name] : GLYPHS[name]);
  g.save();
  g.globalAlpha *= alpha;
  g.translate(x, y);
  g.scale(size / 24, size / 24);
  if (filled) {
    g.fillStyle = color;
    g.fill(paths[name]);
  } else {
    g.strokeStyle = color;
    g.lineWidth = weight;
    g.lineCap = "round";
    g.lineJoin = "round";
    g.stroke(paths[name]);
  }
  g.restore();
}

// Nothing overshoots. An arrival starts a frame or two before its beat, so the beat's own frame
// already shows it.
const rise = (t, t0, d = 0.22) => eo(seg(t, t0 - 0.04, t0 - 0.04 + d));
const bump = (t, t0, d) => {
  const u = (t - t0) / d;
  return u > 0 && u < 1 ? Math.sin(Math.PI * u) : 0;
};

const NOISE = "0123456789abcdefABCDEF+/=#%$&@<>?*XZ";
const noiseChar = (seed) => NOISE[Math.floor(hash(seed) * NOISE.length)];
function noiseText(n, seed) {
  let s = "";
  for (let i = 0; i < n; i++) s += noiseChar(seed + i * 7.31);
  return s;
}

// ───────────────────────── stage ─────────────────────────

function stage() {
  screen();
  g.fillStyle = PAL.bg0;
  g.fillRect(0, 0, W, H);
  const lift = g.createRadialGradient(W / 2, H * 0.34, 0, W / 2, H * 0.34, W * 0.75);
  lift.addColorStop(0, rgba(PAL.bg1, 0.95));
  lift.addColorStop(1, rgba(PAL.bg1, 0));
  g.fillStyle = lift;
  g.fillRect(0, 0, W, H);
  glow(W * 0.78, H * 0.12, 900, PAL.cool, 0.16);

  // The hairline grid lies on the world plane, so the camera moves it and nothing else does.
  const step = 48 * CAM.z;
  const fade = clamp((step - 6) / 12) * (1 - clamp((step - 300) / 300));
  if (fade <= 0) return;
  const ox = W / 2 - CAM.x * CAM.z;
  const oy = H / 2 - CAM.y * CAM.z;
  g.lineWidth = 1;
  for (const major of [false, true]) {
    g.strokeStyle = `rgba(255,255,255,${(major ? 0.06 : 0.032) * fade})`;
    g.beginPath();
    for (let i = Math.floor(-ox / step); i <= Math.ceil((W - ox) / step); i++) {
      if ((i % 4 === 0) !== major) continue;
      const x = Math.round(ox + i * step) + 0.5;
      g.moveTo(x, 0);
      g.lineTo(x, H);
    }
    for (let j = Math.floor(-oy / step); j <= Math.ceil((H - oy) / step); j++) {
      if ((j % 4 === 0) !== major) continue;
      const y = Math.round(oy + j * step) + 0.5;
      g.moveTo(0, y);
      g.lineTo(W, y);
    }
    g.stroke();
  }
}

function vignette() {
  screen();
  const gr = g.createRadialGradient(W / 2, H / 2, H * 0.35, W / 2, H / 2, H * 1.05);
  gr.addColorStop(0, "rgba(0,0,0,0)");
  gr.addColorStop(1, "rgba(0,0,0,.52)");
  g.fillStyle = gr;
  g.fillRect(0, 0, W, H);
}

const retreat = (t) => ei(seg(t, T.end, T.end + 0.25));

// The window's shadow and edge are drawn under the iframes: a CSS shadow would be rasterised at
// forty times its size while the camera is inside the 502.
function windowBase(t) {
  if (CAM.z > 6) return;
  world();
  g.save();
  g.translate(-retreat(t) * 1400, 0);
  shadow(1);
  g.fillStyle = "#1e1e20";
  rr(WIN.x, WIN.y, WIN.w, WIN.h, WIN.r);
  g.fill();
  g.shadowColor = "transparent";
  g.strokeStyle = "rgba(255,255,255,.14)";
  g.lineWidth = 2;
  rr(WIN.x - 1, WIN.y - 1, WIN.w + 2, WIN.h + 2, WIN.r + 1);
  g.stroke();
  g.restore();
}

// ───────────────────────── the app, from its snapshots ─────────────────────────

// A stage is one snapshot of the conversation, shown from the moment the app would reach it.
const STAGES = [
  ["ai-0", T.send],
  ["ai-1", T.runs[0] + LAG],
  ["ai-2", T.runs[1] + LAG],
  ["ai-3", T.runs[2] + LAG],
  ["ai-done", T.ok[0]],
];
// When each block of the conversation first shows, in the order the last snapshot lists them, and
// how long each answer takes to stream.
const APPEAR = [
  T.send,
  T.sweep[0],
  T.sweep[0] + 0.3,
  8.5,
  8.62,
  T.runs[1] + 0.3,
  T.found,
  T.card,
  CLICK + 0.3,
  CLICK + 0.5,
  T.ok[2] + 0.3,
  T.ok[2] + 2.0,
];
const STREAM = { 2: 0.8, 6: 2.1, 8: 0.25, 10: 1.6 };

// The terminal is xterm's canvas in the app, empty in a snapshot, so the film types its own lines
// over it in the app's font, size and colours (session/theme.ts and schemes.ts), as the promo does.
const PROMPT = (path) => `<span class="pu">deploy@prod-api-tokyo</span>:<span class="pp">${path}</span>$ `;
const PROMPT_COLS = "deploy@prod-api-tokyo:/srv/api$ ".length;
const STATUS_COL = "HTTP/1.1 ".length;
const CURL = "curl -sI http://localhost/v1/hosts";
const LINE_H = 19;
const TERM_LINES = [
  { html: "Last login: Thu Oct  8 09:41:12 2026 from 10.0.0.4" },
  { html: `${PROMPT("~")}cd /srv/api &amp;&amp; git log --oneline -3` },
  {
    html: '<span class="y">a3f91c2</span> (<span class="b">HEAD -&gt; main</span>, <span class="r">origin/main</span>) fix: retry D1 writes on 429',
  },
  { html: '<span class="y">7be0d14</span> chore: bump tokio to 1.41' },
  { html: '<span class="y">e02c5aa</span> feat: add /healthz latency histogram' },
  { html: PROMPT("/srv/api") + CURL },
  { status: "502", tail: " Bad Gateway", locks: T.lock, tone: "bad" },
  { html: "Server: nginx/1.24.0 (Ubuntu)", at: T.lock[2] + 0.1 },
  { html: "Content-Type: text/html", at: T.lock[2] + 0.16 },
  { html: PROMPT("/srv/api"), at: T.lock[2] + 0.24, type: CURL, typing: T.aiType },
  { status: "200", tail: " OK", at: T.ok[0], tone: "ok" },
  { html: "Server: nginx/1.24.0 (Ubuntu)", at: T.ok[1] },
  { html: "Content-Type: application/json", at: T.ok[2] },
  { html: PROMPT("/srv/api"), at: T.ok[2] + 0.1 },
];
const BAD_LINE = 6;
const OK_LINE = 10;
const HALO = { bad: PAL.red, ok: PAL.accent };

// Inter stands in for the system face the app would pick up, and Noto Sans SC for its Chinese: a
// Linux render machine has neither Segoe UI nor any CJK font, and the film should not depend on
// which machine renders it.
const SNAP_CSS = `:root{--font-sans:${UI};--font-mono:${MONO}}
*,*::before,*::after{transition:none!important;animation:none!important;caret-color:transparent!important}
::-webkit-scrollbar{display:none}
.ft{position:absolute;left:18px;top:14px;right:0;bottom:0;z-index:5;pointer-events:none;font:13px/${LINE_H}px ${MONO};color:#d5d8de;white-space:pre}
.ft .l{position:absolute;left:0;height:${LINE_H}px}
.ft .k{position:absolute;left:0;top:0;height:${LINE_H}px;background:#d5d8de}
.ft .halo{position:absolute;border-radius:50%}
.ft .sweep{position:absolute;left:-18px;right:0;top:0;height:${LINE_H * 4}px;background:linear-gradient(to bottom,${rgba(PAL.accent, 0)},${rgba(PAL.accent, 0.16)} 86%,${rgba(PAL.accent, 0.55)} 97%,${rgba(PAL.accent, 0)})}
.ft .pu,.ft .g{color:#8bd49c}.ft .pp,.ft .b{color:#7ab7ff}.ft .y{color:#e5c07b}.ft .r{color:#f07178}`;
const ICON_FONTS = "/packages/ui/node_modules/@phosphor-icons/web/src/";
const CJK = "\\u3000-\\u303f\\u4e00-\\u9fff\\uff00-\\uffef";
const UNIT = new RegExp(`[${CJK}]|[^\\s${CJK}]+|\\s+`, "g");

const S = {};
const HD = {};
let charW = 7.6;

// A CSS-module class by its local name: `_row_nubwf_57` is part "row".
const one = (root, part) => root.querySelector(`[class*="_${part}_"]`);
const all = (root, part) => [...root.querySelectorAll(`[class*="_${part}_"]`)];
const byText = (root, sel, txt) => [...root.querySelectorAll(sel)].find((e) => e.textContent.trim() === txt);

function setText(e, s) {
  if (e.textContent !== s) e.textContent = s;
}
function setVisible(e, on) {
  const v = on ? "" : "hidden";
  if (e.style.visibility !== v) e.style.visibility = v;
  return on;
}

// A snapshot's own pixels per world pixel: 1, or CLOSE for a close-up.
function grid(snap, fine) {
  if (snap.fine === fine) return;
  snap.fine = fine;
  Object.assign(snap.f.style, {
    width: `${WIN.w * fine}px`,
    height: `${Math.ceil(WIN.h * fine)}px`,
    transform: fine === 1 ? "" : `scale(${1 / fine})`,
  });
  snap.doc.documentElement.style.zoom = Z * fine;
}
const fineOf = (e) => e.ownerDocument.documentElement.getBoundingClientRect().width / WIN.w;

// An element's box in world pixels, and its height in its document's CSS pixels, which is what
// style.height and scrollTop count in. getBoundingClientRect answers in the frame's own pixels.
function rect(e) {
  const r = e.getBoundingClientRect();
  const k = 1 / fineOf(e);
  return { x: WIN.x + r.x * k, y: WIN.y + r.y * k, w: r.width * k, h: r.height * k };
}
const cssHeight = (e) => e.getBoundingClientRect().height / (Z * fineOf(e));
const centre = (r, dx = 0.5, dy = 0.5) => ({ x: r.x + r.w * dx, y: r.y + r.h * dy });

function termOverlay(doc) {
  const term = one(doc, "term");
  if (getComputedStyle(term).position === "static") term.style.position = "relative";
  const box = doc.createElement("div");
  box.className = "ft";
  term.appendChild(box);
  const add = (cls, parent = box) => {
    const e = doc.createElement("div");
    e.className = cls;
    parent.appendChild(e);
    return e;
  };
  // The light under the text comes first, so every line paints over it.
  const sweep = add("sweep");
  const halos = TERM_LINES.map((l) => (l.status ? add("halo") : null));
  const lines = TERM_LINES.map((l, i) => {
    const e = add("l");
    e.style.top = `${i * LINE_H}px`;
    e.innerHTML = l.status
      ? `HTTP/1.1 ${[...l.status].map(() => '<span class="d"></span>').join("")}<span class="tail">${l.tail}</span>`
      : `${l.html}<span class="t"></span>`;
    return { e, typed: e.querySelector(".t"), digits: [...e.querySelectorAll(".d")], tail: e.querySelector(".tail") };
  });
  return { box, lines, halos, sweep, caret: add("k") };
}

function haloAt(tone, t) {
  if (tone === "bad") {
    const n = T.lock.filter((x) => t >= x).length;
    if (!n) return 0;
    const flash = Math.exp(-(t - T.lock[n - 1]) * 7);
    return ((n / 3) * 0.75 + 0.25 * flash) * (1 - ss(seg(t, T.pull[1] - 0.4, T.panel + 0.5)));
  }
  return eo(seg(t, T.ok[0], T.ok[0] + 0.2)) * (1 - seg(t, T.whip[0] + 0.15, T.whip[1] + 0.3));
}

function drawTerm(o, t) {
  let caretLine = -1;
  let caretCol = PROMPT_COLS;
  TERM_LINES.forEach((l, i) => {
    const line = o.lines[i];
    if (l.status) o.halos[i].style.opacity = haloAt(l.tone, t).toFixed(3);
    if (!setVisible(line.e, t >= (l.at ?? 0))) return;
    if (l.status) {
      [...l.status].forEach((ch, k) => {
        const locked = !l.locks || t >= l.locks[k];
        // Until a digit locks it runs through the others, like a counter that has not settled.
        setText(line.digits[k], locked ? ch : String(Math.floor(hash(Math.floor(t * 20) * 7.13 + k * 31.7) * 10)));
        line.digits[k].style.opacity = locked ? "" : "0.45";
      });
      setVisible(line.tail, !l.locks || t >= l.locks[2]);
    }
    if (l.type != null) {
      const n = Math.round(seg(t, ...l.typing) * l.type.length);
      setText(line.typed, l.type.slice(0, n));
      caretLine = i;
      caretCol = PROMPT_COLS + n;
    } else if (i === TERM_LINES.length - 1) {
      caretLine = i;
      caretCol = PROMPT_COLS;
    }
  });
  if (setVisible(o.caret, caretLine >= 0)) {
    o.caret.style.width = `${charW.toFixed(3)}px`;
    o.caret.style.transform = `translate(${(caretCol * charW).toFixed(2)}px,${caretLine * LINE_H}px)`;
  }
  // The assistant reads the screen: one pass of light down the lines it was sent.
  const u = seg(t, ...T.sweep);
  if (setVisible(o.sweep, u > 0 && u < 1)) {
    o.sweep.style.transform = `translateY(${lerp(-4 * LINE_H, 10 * LINE_H, u).toFixed(2)}px)`;
    o.sweep.style.opacity = Math.sin(Math.PI * u) ** 0.5;
  }
}

async function loadSnap(name, faces) {
  const path = `assets/snapshots/${LANG}/${name}.html`;
  const res = await fetch(path);
  if (!res.ok) throw new Error(`no ${path}: build.sh copies the snapshots that the promo film's capture.py saves`);
  const html = (await res.text()).replaceAll(ICON_FONTS, "assets/phosphor/");
  const f = document.createElement("iframe");
  f.className = "snap";
  winEl.appendChild(f);
  const loaded = new Promise((r) => (f.onload = r));
  f.srcdoc = html.replace("</head>", () => `<style>${faces}${SNAP_CSS}</style></head>`);
  await loaded;
  const doc = f.contentDocument;
  const snap = { name, f, doc };
  grid(snap, name === "ai-empty" ? 1 : CLOSE);
  void doc.body.offsetHeight;
  // promo.js has the same lines, but it loads as a classic script and this film as a module, so they share no file.
  // jscpd:ignore-start
  for (const e of doc.querySelectorAll("[data-value]")) e.value = e.getAttribute("data-value");
  for (const e of doc.querySelectorAll("[data-scroll]")) {
    const [x, y] = e.getAttribute("data-scroll").split(",").map(Number);
    e.scrollLeft = x;
    e.scrollTop = y;
  }
  const term = termOverlay(doc);
  // jscpd:ignore-end
  // A face that only a later block uses would otherwise load on that block's first frame.
  const sample = `Aa0 ${doc.body.textContent.replace(/\s+/g, "").slice(0, 4000)}`;
  const weights = LANG === "zh" ? [400, 500, 600, 700] : [400, 500, 600];
  await Promise.all([
    ...weights.map((w) => doc.fonts.load(font(13, w), sample)),
    ...[400, 600].map((w) => doc.fonts.load(font(13, w, MONO), sample)),
  ]);
  await doc.fonts.ready;
  return Object.assign(snap, { term });
}

const scrollAt = (snap, t) => snap.moves.reduce((y, m) => y + m.d * eo(seg(t, m.t, m.t + 0.4)), snap.scroll0);

function blocksOf(snap) {
  const out = [];
  for (const item of snap.list.children) {
    const a = one(item, "assistant");
    if (a) out.push(...a.children);
    else out.push(item);
  }
  return out;
}

// An answer streams a word at a time: each text node becomes one span per word, and code spans and
// tables show with their first word rather than as empty boxes ahead of it.
function split(md, doc) {
  // promo.js has the same lines, but it loads as a classic script and this film as a module, so they share no file.
  // jscpd:ignore-start
  const walker = doc.createTreeWalker(md, NodeFilter.SHOW_TEXT);
  const nodes = [];
  while (walker.nextNode()) nodes.push(walker.currentNode);
  md.words = [];
  for (const node of nodes) {
    const frag = doc.createDocumentFragment();
    for (const w of node.textContent.match(UNIT) ?? []) {
      const span = doc.createElement("span");
      span.textContent = w;
      frag.appendChild(span);
      md.words.push(span);
    }
    node.replaceWith(frag);
  }
  md.boxes = [...md.querySelectorAll("code, pre, table, tr, th, td")].map((e) => {
    const k = md.words.findIndex((w) => e.compareDocumentPosition(w) & Node.DOCUMENT_POSITION_FOLLOWING);
    return { e, k: k < 0 ? md.words.length : k };
  });
  // jscpd:ignore-end
}

function setup() {
  const empty = S["ai-empty"];
  const probe = empty.doc.createElement("span");
  probe.textContent = "M".repeat(40);
  empty.term.box.appendChild(probe);
  charW = probe.getBoundingClientRect().width / Z / 40;
  probe.remove();

  // The host's figures tick between captures. One that changes on a click would read as a glitch.
  const stats = one(S["ai-0"].doc, "stats").innerHTML;
  for (const snap of Object.values(S)) {
    one(snap.doc, "stats").innerHTML = stats;
    snap.panel = all(snap.doc, "panel").find((e) => one(e, "composer"));
    snap.list = one(snap.panel, "list");
    snap.term.halos.forEach((halo, i) => {
      if (!halo) return;
      const w = 12 * charW;
      const h = 3.4 * LINE_H;
      const c = rgba(HALO[TERM_LINES[i].tone], 1).slice(5, -3);
      Object.assign(halo.style, {
        left: `${((STATUS_COL + 1.5) * charW - w / 2).toFixed(2)}px`,
        top: `${((i + 0.5) * LINE_H - h / 2).toFixed(2)}px`,
        width: `${w.toFixed(2)}px`,
        height: `${h.toFixed(2)}px`,
        background: `radial-gradient(closest-side,rgba(${c},.42),rgba(${c},.2) 45%,rgba(${c},0))`,
      });
    });
  }

  Object.assign(empty.panel.style, { flex: "none", overflow: "hidden", minWidth: "0", maxWidth: "none" });
  HD.panelW = empty.panel.offsetWidth;
  HD.textarea = one(empty.panel, "composer").querySelector("textarea");
  HD.send = [...one(empty.panel, "composer").querySelectorAll("button")].pop();
  HD.aiButton = one(empty.doc, "aiButton");
  HD.aiOn = [...HD.aiButton.classList].find((c) => /^_aiButtonOn_/.test(c));

  let seen = 0;
  let from = 0;
  let prev = null;
  STAGES.forEach(([name, t0]) => {
    const snap = S[name];
    const blocks = blocksOf(snap);
    Object.assign(snap, { blocks, first: seen, t0, folds: [] });
    for (const b of blocks.slice(seen)) if (/_md_/.test(b.className)) split(b, snap.doc);
    // A card that has run is a row in the next snapshot, and a queued row is a card: each changes
    // height in place rather than jumping.
    if (prev)
      for (let i = 1; i < seen; i++) {
        const before = cssHeight(prev.blocks[i]);
        const after = cssHeight(blocks[i]);
        if (Math.abs(before - after) > 0.5) snap.folds.push({ e: blocks[i], from: before, to: after });
      }
    for (const fold of snap.folds)
      Object.assign(fold.e.style, { boxSizing: "border-box", overflow: "hidden", flexShrink: "0" });

    const list = snap.list;
    list.scrollTop = 0;
    const box = list.getBoundingClientRect();
    const k = Z * fineOf(list);
    const pad = parseFloat(getComputedStyle(list).paddingBottom);
    const max = list.scrollHeight - list.clientHeight;
    // The user's message can change height between snapshots, long after it has scrolled away.
    const grown = prev ? cssHeight(blocks[0]) - cssHeight(prev.blocks[0]) : 0;
    let y = clamp(from + grown, 0, max);
    // promo.js has the same lines, but it loads as a classic script and this film as a module, so they share no file.
    // jscpd:ignore-start
    snap.scroll0 = y;
    snap.moves = [];
    blocks.slice(seen).forEach((b, j) => {
      const r = b.getBoundingClientRect();
      const want = clamp(
        Math.min((r.bottom - box.top) / k + pad - list.clientHeight, (r.top - box.top) / k - 14),
        0,
        max,
      );
      if (want > y + 0.5) snap.moves.push({ t: APPEAR[seen + j], d: want - y });
      y = Math.max(y, want);
    });
    // jscpd:ignore-end
    from = y;
    seen = blocks.length;
    prev = snap;
  });
  if (seen !== APPEAR.length)
    throw new Error(`the captured conversation has ${seen} blocks and APPEAR times ${APPEAR.length}: retime it`);

  // Each Run button is measured where it sits when it is clicked, with its list scrolled as it is then.
  const settle = (snap, t) => {
    for (const fold of snap.folds) fold.e.style.height = `${fold.to.toFixed(3)}px`;
    snap.list.scrollTop = scrollAt(snap, t);
  };
  HD.runs = T.runs.map((t, k) => {
    const snap = S[STAGES[k][0]];
    const e = byText(snap.panel, "button", C.run);
    if (!e) throw new Error(`no "${C.run}" button in the ${snap.name} snapshot`);
    settle(snap, t);
    return { e, at: centre(rect(e)) };
  });
  settle(S["ai-2"], T.hush);
  HD.card = S["ai-2"].blocks[S["ai-3"].first - 1];
  const done = S["ai-done"];
  drawTerm(empty.term, DUR);
  drawTerm(done.term, DUR);
  const digits = (snap, i) => centre(rect(snap.term.lines[i].digits[1]));
  // A pose at CLOSE sits where the snapshot's pixels land on the frame's.
  const whole = (v, origin) => origin - Math.round((origin - v) * CLOSE) / CLOSE;
  const close = (x, y) => ({ x: whole(x, WIN.x), y: whole(y, WIN.y), z: CLOSE });

  // 3 digits fill three fifths of the frame: the spaces around them reach past both edges.
  const inside = (0.595 * W) / (3 * charW * Z);
  POSE.bad = { ...digits(empty, BAD_LINE), z: inside };
  POSE.ok = { ...digits(done, OK_LINE), z: inside };
  POSE.main = { x: W / 2, y: H / 2, z: 1 };
  // One pose holds every approval: the conversation column, cut just above the composer's buttons
  // so that the card the film stops for clears the caption.
  const list = rect(S["ai-2"].list);
  const buttons = rect([...one(S["ai-2"].panel, "composer").querySelectorAll("button")].pop());
  POSE.panel = close(list.x + list.w / 2, buttons.y - 2 - H / CLOSE / 2);
  const term = rect(done.term.box);
  POSE.shell = close(WIN.x + 10 + W / CLOSE / 2, term.y + 7 * LINE_H * Z);
  // Three windows in a row are a thin strip at any zoom that holds them all, so the camera shows two
  // at a time and tracks from the sending pair to the receiving pair.
  POSE.send = { x: (WIN.x + NODE.x + NODE.w) / 2, y: MID + 120, z: 0.58 };
  POSE.receive = { x: (NODE.x + PEER.x + PEER.w) / 2, y: MID + 120, z: 0.58 };
  // The closing frame of the scene holds both halves of the claim: ciphertext in the account,
  // readable items on the device.
  POSE.vault = { x: NODE.x + NODE.w / 2 + 674, y: MID + 95, z: 0.74 };

  const ai = centre(rect(HD.aiButton));
  empty.panel.style.width = `${HD.panelW}px`;
  const input = centre(rect(HD.textarea), 0.88);
  const send = centre(rect(HD.send));
  const r = HD.runs.map((x) => x.at);
  const P = pointer;
  P.show(3.3, T.send + 0.4);
  P.at(3.3, ai.x - 420, ai.y + 330);
  P.to(3.4, ai.x, ai.y + 4, 0.5);
  P.click(T.panel);
  P.to(T.panel + 0.06, input.x, input.y, 0.36);
  P.click(T.type[0] - 0.05);
  P.to(T.type[1] + 0.05, send.x, send.y + 3, 0.38);
  P.click(T.send);
  P.show(T.closer[1], T.runs[1] + 0.5);
  P.at(T.closer[1], r[0].x - 150, r[0].y + 170);
  P.to(T.closer[1] + 0.05, r[0].x + 10, r[0].y + 4, 0.42);
  P.click(T.runs[0]);
  P.to(T.runs[0] + 0.3, r[1].x + 10, r[1].y + 4, 0.42);
  P.click(T.runs[1]);
  P.show(T.pointer[0], T.runs[3] + 0.3);
  P.at(T.pointer[0], r[2].x - 190, r[2].y + 210);
  P.to(T.pointer[0], r[2].x + 10, r[2].y + 4, T.pointer[1] - T.pointer[0]);
  P.click(CLICK, true);
  P.to(CLICK + 0.75, r[3].x + 10, r[3].y + 4, 0.45);
  P.click(T.runs[3]);
}

function slide(panel, w, full) {
  for (const c of panel.children) {
    c.style.width = `${full}px`;
    c.style.transform = `translateX(${(w - full).toFixed(2)}px)`;
  }
}

function stream(b, t, t1, rate) {
  const end = t1 + 0.3 + b.words.length / rate;
  const phase = t < t1 ? 0 : t >= end ? 2 : 1;
  if (phase !== 1 && b.phase === phase) return;
  b.phase = phase;
  const shows = (k) => seg(t, t1 + 0.1 + k / rate, t1 + 0.18 + k / rate).toFixed(2);
  b.words.forEach((w, k) => (w.style.opacity = shows(k)));
  b.boxes.forEach((x) => (x.e.style.opacity = shows(x.k)));
}

function app(t) {
  let s = -1;
  STAGES.forEach(([, t0], i) => {
    if (t >= t0) s = i;
  });
  const snap = S[s < 0 ? "ai-empty" : STAGES[s][0]];
  for (const other of Object.values(S)) setVisible(other.f, other === snap);
  // The stage on screen when the camera moves in changes grid in the middle of the move.
  if (s === 0) grid(snap, t < (T.closer[0] + T.closer[1]) / 2 ? 1 : CLOSE);
  drawTerm(snap.term, t);

  if (s < 0) {
    const w = HD.panelW * eo(seg(t, T.panel, T.panel + 0.4));
    snap.panel.style.width = `${w.toFixed(2)}px`;
    slide(snap.panel, w, HD.panelW);
    HD.aiButton.classList.toggle(HD.aiOn, t >= T.panel);
    const chars = [...C.prompt];
    const value = chars.slice(0, Math.round(seg(t, ...T.type) * chars.length)).join("");
    if (HD.textarea.value !== value) HD.textarea.value = value;
    HD.send.disabled = !value;
    HD.send.style.transform = `scale(${(1 - 0.12 * bump(t, T.send - 0.06, 0.16)).toFixed(4)})`;
    return;
  }

  for (const fold of snap.folds)
    fold.e.style.height = `${lerp(fold.from, fold.to, eo(seg(t, snap.t0, snap.t0 + 0.3))).toFixed(3)}px`;
  snap.list.scrollTop = scrollAt(snap, t);
  snap.blocks.forEach((b, i) => {
    if (i < snap.first) return;
    const t1 = APPEAR[i];
    const a = eo(seg(t, t1, t1 + 0.25));
    b.style.opacity = a.toFixed(3);
    // The message leaves the composer for the top of the list. Everything after it settles in place.
    const dy = i === 0 ? (1 - eo(seg(t, t1, t1 + 0.45))) * 220 : (1 - a) * 12;
    b.style.transform = dy > 0.005 ? `translateY(${dy.toFixed(2)}px)` : "";
    if (b.words) stream(b, t, t1, b.words.length / (STREAM[i] ?? 1));
  });
  const run = HD.runs[s];
  if (run) {
    run.e.style.transform = `scale(${(1 - 0.1 * bump(t, T.runs[s] - 0.04, 0.2)).toFixed(4)})`;
    run.e.parentElement.style.opacity = (1 - 0.6 * seg(t, T.runs[s] + 0.03, T.runs[s] + LAG)).toFixed(3);
  }
}

// ───────────────────────── pointer ─────────────────────────

const pointer = (() => {
  const moves = [];
  const spans = [];
  const clicks = [];
  const where = (t) => {
    let p = moves[0];
    for (const m of moves) {
      if (t < m.t) break;
      const u = m.d ? eio(seg(t, m.t, m.t + m.d)) : 1;
      p = { x: lerp(p.x, m.x, u), y: lerp(p.y, m.y, u) };
    }
    return p;
  };
  return {
    show: (t0, t1) => spans.push([t0, t1]),
    at: (t, x, y) => moves.push({ t, x, y, d: 0 }),
    to: (t, x, y, d) => moves.push({ t, x, y, d }),
    click: (t, heavy = false) => clicks.push({ t, heavy, ...where(t) }),
    draw(t) {
      world();
      for (const c of clicks) {
        const u = seg(t, c.t, c.t + (c.heavy ? 0.45 : 0.3));
        if (u <= 0 || u >= 1) continue;
        g.strokeStyle = rgba(c.heavy ? PAL.accent : "#ffffff", (c.heavy ? 0.8 : 0.5) * (1 - u));
        g.lineWidth = c.heavy ? 2 : 1.4;
        g.beginPath();
        g.arc(c.x, c.y, c.heavy ? 14 + eo(u) * 110 : 6 + eo(u) * 20, 0, TAU);
        g.stroke();
      }
      const span = spans.find(([t0, t1]) => t >= t0 && t < t1);
      if (!span) return;
      const p = where(t);
      // The hand draws back for half a second before it commits to the one that matters.
      const windup = t < CLICK ? 4 * ss(seg(t, T.hush - 0.1, CLICK - 0.06)) : 0;
      const pressed = clicks.some((c) => t >= c.t && t < c.t + 0.09);
      g.save();
      g.globalAlpha = Math.min(seg(t, span[0], span[0] + 0.15), 1 - seg(t, span[1] - 0.15, span[1]));
      g.translate(p.x + windup, p.y + windup);
      g.scale(pressed ? 1.3 : 1.5, pressed ? 1.3 : 1.5);
      const k = K * CAM.z;
      g.shadowColor = "rgba(0,0,0,.6)";
      g.shadowBlur = 8 * k;
      g.shadowOffsetY = 2 * k;
      paths.pointer ??= new Path2D(FILLED.pointer);
      g.translate(-3, -2);
      g.fillStyle = "#f3f5fa";
      g.fill(paths.pointer);
      g.shadowColor = "transparent";
      g.strokeStyle = "#0b0d12";
      g.lineWidth = 1.3;
      g.lineJoin = "round";
      g.stroke(paths.pointer);
      g.restore();
    },
  };
})();

// Everything but the card waits in the dark while the decision is the viewer's.
function veil(t) {
  // The card folds away LAG after the click, and the light on it has to be gone by then.
  const hold = ss(seg(t, T.card + 0.2, T.card + 0.8)) * (1 - seg(t, CLICK, CLICK + LAG));
  if (hold <= 0) return;
  const r = rect(HD.card);
  const a = toScreen(r);
  screen();
  g.fillStyle = `rgba(4,5,8,${(0.5 * hold).toFixed(3)})`;
  g.beginPath();
  g.rect(0, 0, W, H);
  g.roundRect(a.x - 4, a.y - 4, r.w * CAM.z + 8, r.h * CAM.z + 8, 10 * CAM.z);
  g.fill("evenodd");
}

// ───────────────────────── the plan: two devices and the account between them ─────────────────────────

const ROW = { y0: NODE.y + 304, pitch: 70 };
const ITEMS = [
  { label: "prod-api-tokyo", icon: "server", color: PAL.host },
  { label: "id_ed25519", icon: "key", color: PAL.key },
  { label: C.chat, icon: "sparkle", color: PAL.chat },
];
const slotY = (i) => MID - 190 + i * 190;
const chipPath = (i) => {
  const from = { x: WIN.x + WIN.w / 2, y: slotY(i) };
  const to = { x: PEER.x + 540, y: slotY(i) };
  const mid = { x: NODE.x + NODE.w / 2, y: ROW.y0 + i * ROW.pitch };
  const bend = { x: 2 * mid.x - (from.x + to.x) / 2, y: 2 * mid.y - (from.y + to.y) / 2 };
  return (u) => ({
    x: (1 - u) ** 2 * from.x + 2 * u * (1 - u) * bend.x + u * u * to.x,
    y: (1 - u) ** 2 * from.y + 2 * u * (1 - u) * bend.y + u * u * to.y,
  });
};

function links(t) {
  const gone = retreat(t);
  if (gone >= 1) return;
  g.save();
  g.strokeStyle = `rgba(255,255,255,${0.16 * (1 - gone)})`;
  g.lineWidth = 2 / CAM.z;
  g.setLineDash([10 / CAM.z, 10 / CAM.z]);
  const a = eo(seg(t, T.node - 0.1, T.node + 0.3));
  const b = eo(seg(t, T.node + 0.2, T.node + 0.6));
  g.beginPath();
  if (a > 0) {
    g.moveTo(WIN.x + WIN.w, MID);
    g.lineTo(lerp(WIN.x + WIN.w, NODE.x, a), MID);
  }
  if (b > 0) {
    g.moveTo(NODE.x + NODE.w, MID);
    g.lineTo(lerp(NODE.x + NODE.w, PEER.x, b), MID);
  }
  g.stroke();
  g.restore();
}

function account(t) {
  const a = rise(t, T.node, 0.3);
  if (a <= 0) return;
  // It leaves as a screen switches off: flat, then gone.
  const off = seg(t, T.end, T.end + 0.22);
  const squashY = off > 0 ? Math.max(0.012, 1 - ei(off)) : 1;
  const squashX = 1 - seg(t, T.end + 0.2, T.end + 0.3);
  if (squashX <= 0) return;
  const cx = NODE.x + NODE.w / 2;
  const cy = NODE.y + NODE.h / 2;
  g.save();
  g.translate(cx, cy);
  g.scale(lerp(0.92, 1, a) * squashX, lerp(0.92, 1, a) * squashY);
  g.translate(-cx, -cy);
  g.globalAlpha = clamp(a * 1.6);
  surface(NODE.x, NODE.y, NODE.w, NODE.h, {
    r: 44,
    fill: off > 0.5 ? PAL.raised2 : PAL.panel,
    stroke: "rgba(255,255,255,.14)",
    lift: 1,
  });

  glyph("cloud", NODE.x + 64, NODE.y + 58, 84, PAL.soft, { weight: 1.5 });
  label(C.cloud, NODE.x + 172, NODE.y + 124, { f: font(66, 600), color: PAL.text });
  note("cloud", C.cloud, NODE.x + 172, NODE.y + 64, widthOf(C.cloud, font(66, 600)), 80);
  g.save();
  g.shadowColor = rgba(PAL.accent, 0.7);
  g.shadowBlur = 22 * K * CAM.z;
  glyph("lock", NODE.x + NODE.w - 142, NODE.y + 56, 84, PAL.accent, { weight: 1.9 });
  g.restore();
  label("WORKER  ·  D1", NODE.x + 70, NODE.y + 208, { f: font(30, 400, MONO), color: PAL.mute, spacing: 5 });
  g.fillStyle = PAL.line;
  g.fillRect(NODE.x + 64, NODE.y + 236, NODE.w - 128, 2);

  const stamps = [...T.chips.map((c) => c + FLIGHT / 2), ...T.rows];
  stamps.forEach((t0, i) => {
    if (t < t0) return;
    const d = t - t0;
    const y = ROW.y0 + i * ROW.pitch;
    // Ciphertext settles but never resolves into anything readable.
    const s = d < 0.3 ? noiseText(30, Math.floor(t * 24) * 3.3 + i * 57) : noiseText(30, i * 57 + 5);
    const flash = Math.exp(-d * 5);
    g.fillStyle = rgba(PAL.text, 0.05 * flash);
    rr(NODE.x + 52, y - 46, NODE.w - 104, 64, 14);
    g.fill();
    glyph("lock", NODE.x + 72, y - 34, 40, flash > 0.2 ? PAL.soft : PAL.mute, { weight: 1.9 });
    label(s, NODE.x + 132, y, { f: font(46, 400, MONO), color: flash > 0.2 ? PAL.soft : PAL.dim });
  });
  g.restore();
}

// The other device is an outline, not a second copy of the app: what it would show is not the
// film's to make up.
function peer(t) {
  const a = rise(t, T.node + 0.3, 0.3);
  if (a <= 0) return;
  const line = "rgba(255,255,255,.22)";
  g.save();
  g.translate(retreat(t) * 1400, (1 - a) * 24);
  g.globalAlpha = a;
  surface(PEER.x, PEER.y, PEER.w, PEER.h, { r: 40, fill: "rgba(16,19,26,.78)", stroke: line, lw: 3 });
  g.strokeStyle = "rgba(255,255,255,.07)";
  g.lineWidth = 2;
  rr(PEER.x + 30, PEER.y + 30, PEER.w - 60, PEER.h - 60, 16);
  g.stroke();
  const by = PEER.y + PEER.h + 14;
  surface(PEER.x - 70, by, PEER.w + 140, 36, { r: 18, fill: "rgba(16,19,26,.78)", stroke: line, lw: 3 });
  g.fillStyle = line;
  rr(PEER.x + PEER.w / 2 - 110, by + 3, 220, 9, 5);
  g.fill();
  g.restore();
}

function chips(t) {
  const out = retreat(t);
  ITEMS.forEach((item, i) => {
    const t0 = T.chips[i];
    const born = rise(t, 25.4 + i * 0.12, 0.26);
    if (born <= 0) return;
    const u = eio(seg(t, t0, t0 + FLIGHT));
    const path = chipPath(i);
    const p = path(u);
    const flying = t > t0 && t < t0 + FLIGHT;
    const landed = t >= t0 + FLIGHT;
    // Encrypted before it leaves the device, readable again only on the other one.
    const sealed = landed ? 1 - seg(t, t0 + FLIGHT, t0 + FLIGHT + 0.25) : seg(t, t0 - 0.25, t0);

    if (flying) {
      g.save();
      g.globalCompositeOperation = "lighter";
      g.lineCap = "round";
      for (let k = 9; k >= 1; k--) {
        const a = path(eio(seg(t - k * 0.03, t0, t0 + FLIGHT)));
        const b = path(eio(seg(t - (k - 1) * 0.03, t0, t0 + FLIGHT)));
        g.strokeStyle = rgba(item.color, 0.16 * (1 - k / 10));
        g.lineWidth = CHIP.h * 0.5 * (1 - k / 12);
        g.beginPath();
        g.moveTo(a.x, a.y);
        g.lineTo(b.x, b.y);
        g.stroke();
      }
      g.restore();
    }

    // It shrinks a little for the flight, over the first and last tenth of it.
    const scale = lerp(0.7, 1, born) * (1 - 0.1 * Math.min(1, seg(t, t0, t0 + 0.1), 1 - seg(t, t0 + 0.9, t0 + 1)));
    const dx = landed ? out * 1400 : u < 0.01 ? -out * 1400 : 0;
    g.save();
    g.translate(p.x + dx, p.y);
    g.scale(scale, scale);
    g.globalAlpha = clamp(born * 1.6);
    const x = -CHIP.w / 2;
    const y = -CHIP.h / 2;
    const landing = landed ? Math.exp(-(t - t0 - FLIGHT) * 6) : 0;
    surface(x, y, CHIP.w, CHIP.h, {
      r: 44,
      fill: PAL.raised,
      stroke: `rgba(255,255,255,${0.14 + 0.5 * landing})`,
      lift: 0.7,
    });
    if (flying) {
      g.strokeStyle = rgba(item.color, 0.5);
      g.lineWidth = 3;
      g.setLineDash([18, 14]);
      rr(x + 2, y + 2, CHIP.w - 4, CHIP.h - 4, 42);
      g.stroke();
      g.setLineDash([]);
    }
    glyph(sealed >= 1 ? "lock" : item.icon, x + 44, y + 40, 70, sealed >= 1 ? PAL.dim : item.color, { weight: 1.7 });

    const f = font(68, 600);
    const chars = [...item.label];
    const cut = Math.round(chars.length * sealed);
    const frame = Math.floor(t * 8);
    let tx = x + 144;
    chars.forEach((ch, n) => {
      const hidden = n < cut;
      const c = hidden ? noiseChar(frame * 5.1 + n * 17.3 + i * 91) : ch;
      const cw = widthOf(ch, f);
      label(c, tx + (hidden ? (cw - widthOf(c, font(60, 400, MONO))) / 2 : 0), 24, {
        f: hidden ? font(60, 400, MONO) : f,
        color: hidden ? PAL.dim : PAL.text,
      });
      tx += cw;
    });
    if (landed && sealed <= 0)
      glyph("check", x + CHIP.w - 116, y + 40, 70, PAL.accent, {
        alpha: rise(t, t0 + FLIGHT + 0.25, 0.2),
        weight: 2.4,
      });
    g.restore();
    note(
      `item-${i}`,
      sealed > 0 ? "…" : item.label,
      p.x + dx - CHIP.w / 2,
      p.y - CHIP.h / 2,
      CHIP.w,
      CHIP.h,
      !landed || sealed > 0,
    );
  });
}

// ───────────────────────── captions and the end card ─────────────────────────

function toast(t) {
  screen();
  for (const [t0, t1, text] of TOASTS) {
    if (t < t0 || t >= t1) continue;
    const a = eo(Math.min(seg(t, t0, t0 + 0.16), 1 - seg(t, t1 - 0.14, t1)));
    const f = font(52, 600);
    const tw = widthOf(text, f);
    const h = 96;
    const w = tw + 132;
    const x = W / 2 - w / 2;
    const y = H - 36 - h + (1 - a) * 12;
    g.save();
    g.globalAlpha = a;
    if (CAM.z > 1.2) {
      // Inside the window the caption lies over the app, so what is under it goes dark first.
      const scrim = g.createLinearGradient(0, H - 220, 0, H - 110);
      scrim.addColorStop(0, "rgba(4,5,8,0)");
      scrim.addColorStop(1, "rgba(4,5,8,.94)");
      g.fillStyle = scrim;
      g.fillRect(0, H - 220, W, 220);
    }
    g.shadowColor = "rgba(0,0,0,.5)";
    g.shadowBlur = 40 * K;
    g.shadowOffsetY = 10 * K;
    g.fillStyle = "rgba(12,14,19,.9)";
    rr(x, y, w, h, h / 2);
    g.fill();
    g.shadowColor = "transparent";
    g.strokeStyle = "rgba(255,255,255,.12)";
    g.lineWidth = 1;
    rr(x + 0.5, y + 0.5, w - 1, h - 1, h / 2);
    g.stroke();
    g.fillStyle = PAL.accent;
    g.shadowColor = rgba(PAL.accent, 0.8);
    g.shadowBlur = 12 * K;
    g.beginPath();
    g.arc(x + 48, y + h / 2, 8, 0, TAU);
    g.fill();
    g.shadowColor = "transparent";
    label(text, x + 82, y + h / 2 + 18, { f, color: PAL.text });
    g.restore();
    note(`toast-${t0}`, text, x, H - 36 - h, w, h);
  }
}

let ICON = null;
function endCard(t) {
  if (t < T.icon - 0.06) return;
  screen();
  const a = rise(t, T.icon, 0.34);
  const size = 196 * a;
  // The icon opens where the account switched off, then takes the centre.
  const lift = eo(seg(t, T.icon - 0.06, T.icon + 0.3));
  const from = {
    x: W / 2 + (NODE.x + NODE.w / 2 - POSE.vault.x) * POSE.vault.z,
    y: H / 2 + (NODE.y + NODE.h / 2 - POSE.vault.y) * POSE.vault.z,
  };
  const cx = lerp(from.x, W / 2, lift);
  const cy = lerp(from.y, 296, lift);
  glow(cx, cy, 520, PAL.cool, 0.3 * a);
  g.save();
  g.shadowColor = "rgba(0,0,0,.55)";
  g.shadowBlur = 50 * K;
  g.shadowOffsetY = 18 * K;
  // The icon's artwork is inset 64 of 1024 inside its file.
  const full = size * (1024 / 896);
  g.drawImage(ICON, cx - full / 2, cy - full / 2, full, full);
  g.restore();
  const sweep = seg(t, T.word + 0.25, T.word + 1.5);
  if (sweep > 0 && sweep < 1) {
    g.save();
    rr(cx - size / 2, cy - size / 2, size, size, size * (208 / 896));
    g.clip();
    const sx = cx - size + sweep * size * 2;
    const band = g.createLinearGradient(sx - 70, cy - size / 2, sx + 70, cy + size / 2);
    band.addColorStop(0, "rgba(255,255,255,0)");
    band.addColorStop(0.5, "rgba(255,255,255,.2)");
    band.addColorStop(1, "rgba(255,255,255,0)");
    g.globalCompositeOperation = "lighter";
    g.fillStyle = band;
    g.fillRect(cx - size / 2, cy - size / 2, size, size);
    g.restore();
  }

  const word = eo(seg(t, T.word - 0.04, T.word + 0.26));
  if (word > 0) {
    const f = font(156, 800, DISPLAY);
    const spacing = -156 * 0.035;
    g.save();
    g.fontStretch = "expanded";
    const ww = widthOf("Hatoba", f, spacing);
    g.restore();
    g.save();
    g.beginPath();
    g.rect(W / 2 - 420 * word, 420, 840 * word, 190);
    g.clip();
    label("Hatoba", W / 2 + spacing / 2, 566, { f, color: "#ffffff", align: "center", spacing, stretch: "expanded" });
    g.restore();
    note("wordmark", "Hatoba", W / 2 - ww / 2, 440, ww, 150);
  }

  const tag = eo(seg(t, T.tagline, T.tagline + 0.16));
  if (tag > 0) {
    const f = font(40, 500);
    label(C.tagline, W / 2, 650 + (1 - tag) * 12, { f, color: PAL.soft, align: "center", alpha: tag });
    const tw = widthOf(C.tagline, f);
    note("tagline", C.tagline, W / 2 - tw / 2, 612, tw, 50);
  }

  const meta = eo(seg(t, T.meta, T.meta + 0.16));
  if (meta > 0) {
    const f = font(24, 400, MONO);
    label(C.meta, W / 2 + 2, 728 + (1 - meta) * 12, { f, color: PAL.dim, align: "center", alpha: meta, spacing: 4 });
    const mw = widthOf(C.meta, f, 4);
    note("meta", C.meta, W / 2 - mw / 2, 704, mw, 32, true);
  }

  // The address is typed, by the same caret that opened the film in a terminal.
  const open = rise(t, T.url, 0.22);
  if (open > 0) {
    const f = font(38, 600, MONO);
    const tw = widthOf(URL_TEXT, f);
    const w = tw + 104;
    const h = 84;
    const y = 790;
    g.save();
    g.translate(W / 2, y + h / 2);
    g.scale(lerp(0.9, 1, open), lerp(0.9, 1, open));
    g.globalAlpha = clamp(open * 1.6);
    surface(-w / 2, -h / 2, w, h, { r: h / 2, fill: PAL.raised, stroke: rgba(PAL.accent, 0.42), lift: 0.5 });
    const n = Math.ceil(seg(t, T.url + 0.1, T.url + 0.8) * URL_TEXT.length);
    g.shadowColor = rgba(PAL.accent, 0.55);
    g.shadowBlur = 16 * K;
    const typedW = label(URL_TEXT.slice(0, n), -tw / 2 - 8, 13, { f, color: PAL.accent });
    if (n < URL_TEXT.length || t % 1 < 0.5) {
      g.fillStyle = PAL.accent;
      g.fillRect(-tw / 2 - 8 + typedW + 4, -21, 4, 42);
    }
    g.restore();
    if (n === URL_TEXT.length) note("url", URL_TEXT, W / 2 - w / 2, y, w, h);
  }
}

// ───────────────────────── the frame ─────────────────────────

let placed = "";
function render(t) {
  texts = [];
  CAM = cameraAt(t);
  turn = moving(t) ? TURN : 0;
  const worldOn = t < T.end + 0.32;
  const plan = worldOn && t >= T.whip[0];

  g = BACK;
  stage();
  if (worldOn) windowBase(t);
  if (plan) {
    world();
    links(t);
    account(t);
    peer(t);
  }

  const place = worldOn ? `matrix(${lens().map((v) => v.toFixed(6))})` : "none";
  if (place !== placed) {
    worldEl.style.transform = worldOn ? place : "";
    worldEl.style.visibility = worldOn ? "" : "hidden";
    placed = place;
  }
  winEl.style.transform = retreat(t) > 0 ? `translateX(${(-retreat(t) * 1400).toFixed(2)}px)` : "";
  if (worldOn) app(t);

  g = FRONT;
  g.setTransform(1, 0, 0, 1, 0, 0);
  g.clearRect(0, 0, W * K, H * K);
  if (worldOn) {
    veil(t);
    pointer.draw(t);
    if (plan) {
      world();
      chips(t);
    }
  }
  vignette();
  endCard(t);
  toast(t);
}

// What mix.py scores and sounds: each cue at the time its frame shows it.
function events() {
  const ev = [];
  const add = (t, type, extra = {}) => ev.push({ t: +t.toFixed(4), type, ...extra });
  const keys = (text, [t0, t1], extra) => {
    const n = [...text].filter((c) => c.trim()).length;
    for (let i = 0; i < n; i++) add(lerp(t0, t1, i / n), "key", extra);
  };
  T.lock.forEach((t, i) => add(t, "lock_bad", { i }));
  add(T.pull[0], "pull");
  add(T.panel, "panel");
  keys(C.prompt, T.type);
  add(T.send, "send");
  add(T.sweep[0], "sweep", { d: T.sweep[1] - T.sweep[0] });
  add(T.closer[0], "whip", { d: T.closer[1] - T.closer[0], soft: 1 });
  add(APPEAR[3], "row");
  T.runs.forEach((t, k) => {
    add(t, k === 2 ? "click" : "tap");
    if (k < 3) add(t + LAG, "tick");
  });
  add(T.found, "found");
  add(T.card, "card");
  add(T.pointer[1], "hover");
  add(T.hush, "hush", { d: CLICK - T.hush });
  add(APPEAR[9], "row");
  add(T.back[0], "whip", { d: T.back[1] - T.back[0] });
  keys(CURL, T.aiType, { soft: 1 });
  T.ok.forEach((t, i) => add(t, "lock_ok", { i }));
  add(T.dive[0], "dive", { d: T.dive[1] - T.dive[0] });
  add(T.whip[0], "whip", { d: T.whip[1] - T.whip[0], wide: 1 });
  add(T.node, "land");
  add(T.track[0], "track", { d: T.track[1] - T.track[0] });
  T.chips.forEach((t, i) => {
    add(t, "leave", { i });
    add(t + FLIGHT / 2, "stamp", { i });
    add(t + FLIGHT, "arrive", { i });
  });
  add(T.vault[0], "push", { d: T.vault[1] - T.vault[0] });
  T.rows.forEach((t, i) => add(t, "stamp", { i: i + 3 }));
  add(T.end - 0.4, "hush", { d: 0.4, room: 1 });
  add(T.end, "off");
  add(T.icon, "icon");
  add(T.word, "word");
  add(T.tagline, "line");
  add(T.meta, "line");
  keys(URL_TEXT, [T.url + 0.1, T.url + 0.8], { soft: 1 });
  add(T.url + 1, "last");
  return ev.sort((a, b) => a.t - b.t);
}

const sample = `Hatoba0123456789${Object.values(C).join("")}`;
await Promise.all(
  [font(40, 400), font(40, 500), font(40, 600), font(40, 400, MONO), font(40, 600, MONO), font(40, 800, DISPLAY)].map(
    (f) => document.fonts.load(f, sample),
  ),
);
ICON = new Image();
ICON.src = "assets/app-icon.svg";
await ICON.decode();
const faces = await (await fetch("fonts.css")).text();
for (const name of ["ai-empty", ...STAGES.map((s) => s[0])]) S[name] = await loadSnap(name, faces);
setup();

window.DUR = DUR;
window.EV = events();
window.render = render;
window.TEXTS = (t) => {
  render(t);
  return texts;
};
window.READY = true;
