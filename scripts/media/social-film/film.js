/*
 * Hatoba's social film: one nginx 502, fixed by the assistant beside the terminal after one
 * approval, then the same vault on every device through the user's own Cloudflare account.
 *
 * Every frame is a pure function of time, so Lemo-Opuscar's render tools can step through the page
 * in any order (window.render, window.DUR, window.EV and window.TEXTS are their contract). Times are
 * seconds on a 120 BPM grid, a beat every half second, and mix.py reads the same times from
 * window.EV. ?lang=zh switches the copy to Chinese.
 */
import { clamp, lerp, seg, ss, eo, ei, eio, back, hash, TAU } from "/core/lib.js";

const Q = new URLSearchParams(location.search);
const LANG = Q.get("lang") === "zh" ? "zh" : "en";
const W = 1920;
const H = 1080;
const DUR = 44;

// The headlines are the website's and the promo film's, and the labels are the app's own
// (apps/desktop/src/i18n/locales/ai.ts), so the film says nothing the product doesn't.
const COPY = {
  en: {
    prompt: "nginx keeps returning 502. Find out why and fix it.",
    ai: "An AI assistant beside every terminal.",
    approval: "Each command waits for your approval.",
    sync: "Sync through your own Cloudflare account.",
    e2e: "End-to-end encrypted: your account only ever holds ciphertext.",
    screen: "Terminal screen · 10 lines",
    reasoning: "Reasoning",
    runCommand: "Run command",
    typeInTerminal: "Type in terminal",
    exit0: "Exit 0",
    done: "Done",
    found: "Found it: nginx forwards to `127.0.0.1:8081`, but `api` listens on `127.0.0.1:8080`.",
    needsApproval: "Needs approval",
    timeout: "Timeout 30 s",
    reject: "Reject",
    ask: "Ask About This",
    edit: "Edit",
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
    screen: "终端屏幕 · 10 行",
    reasoning: "思考过程",
    runCommand: "运行命令",
    typeInTerminal: "向终端输入",
    exit0: "退出码 0",
    done: "完成",
    found: "找到了：nginx 把请求转发到 `127.0.0.1:8081`，但 `api` 监听的是 `127.0.0.1:8080`。",
    needsApproval: "等待批准",
    timeout: "超时 30 秒",
    reject: "拒绝",
    ask: "先问一下",
    edit: "编辑",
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
  reasoning: 7.0,
  toolA: [8.5, 9.0],
  toolB: [9.5, 10.0],
  found: 10.5,
  card: 14.0,
  pointer: [16.5, 17.8],
  hush: 18.5,
  click: 19.0,
  ran: 19.5,
  back: [19.3, 19.8],
  aiType: [20.0, 20.75],
  ok: 21.0,
  dive: [21.75, 22.3],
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
const FLIGHT = 1;
const TOASTS = [
  [7.0, 11.6, C.ai],
  [14.4, 18.5, C.approval],
  [25.35, 29.9, C.sync],
  [30.2, 35.9, C.e2e],
];

// One accent, the sea of the app icon. Red exists only until the click.
const PAL = {
  bg0: "#07080c",
  bg1: "#131722",
  cool: "#24408a",
  term: "#10131a",
  bar: "#171b24",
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

const UI = LANG === "zh" ? '"Inter Variable", "Noto Sans SC", sans-serif' : '"Inter Variable", sans-serif';
const MONO = '"Cascadia Mono", "Noto Sans SC", monospace';
const DISPLAY = '"Archivo Variable", sans-serif';
const font = (px, weight = 500, family = UI) => `${weight} ${px}px ${family}`;

function rgba(hex, a) {
  const n = parseInt(hex.slice(1), 16);
  return `rgba(${(n >> 16) & 255},${(n >> 8) & 255},${n & 255},${a})`;
}

const canvas = document.getElementById("stage");
const g = canvas.getContext("2d");

// ───────────────────────── layout, in world pixels ─────────────────────────

const WIN = { x: 120, y: 60, w: 1680, h: 840 };
const BAR = 56;
const PANEL_W = 640;
const TERM = { x: WIN.x + 28, y: WIN.y + BAR + 20, px: 25, lh: 38, base: 27 };
const NODE = { x: 2516 - 555, y: 120, w: 1110, h: 720 };
const PEER = { x: 4072 - 840, y: 60, w: 1680, h: 840 };
const CHIP = { w: 860, h: 150 };
const HOST = "deploy@prod-api-tokyo";
const CURL = "curl -sI http://localhost/v1/hosts";
const SED = [
  "sudo sed -i 's/127.0.0.1:8081/127.0.0.1:8080/'",
  "/etc/nginx/conf.d/api.conf && sudo nginx -t &&",
  "sudo systemctl reload nginx",
];
const BAD_LINE = 6;
const OK_LINE = 10;
const STATUS_COL = 9;

const promptSegs = (path) => [
  [HOST, "dim"],
  [":", "mute"],
  [path, "mute"],
  ["$ ", "mute"],
];
const TERM_LINES = [
  { segs: [["Last login: Thu Oct  8 09:41:12 2026 from 10.0.0.4", "mute"]] },
  { segs: [...promptSegs("~"), ["cd /srv/api && git log --oneline -3", "soft"]] },
  { segs: [["a3f91c2 (HEAD -> main, origin/main) fix: retry D1 writes on 429", "dim"]] },
  { segs: [["7be0d14 chore: bump tokio to 1.41", "dim"]] },
  { segs: [["e02c5aa feat: add /healthz latency histogram", "dim"]] },
  { segs: [...promptSegs("/srv/api"), [CURL, "soft"]] },
  { status: "502", tail: " Bad Gateway" },
  { segs: [["Server: nginx/1.24.0 (Ubuntu)", "dim"]] },
  { segs: [["Content-Type: text/html", "dim"]] },
  { segs: promptSegs("/srv/api"), typed: CURL },
  { status: "200", tail: " OK", at: T.ok - 0.15 },
  { segs: [["Server: nginx/1.24.0 (Ubuntu)", "dim"]], at: T.ok + 0.08 },
  { segs: [["Content-Type: application/json", "dim"]], at: T.ok + 0.16 },
  { segs: promptSegs("/srv/api"), at: T.ok + 0.3 },
];
const PROMPT_COLS = (HOST + ":/srv/api$ ").length;

let CW = 0;
const POSE = {};

function measure() {
  g.font = font(TERM.px, 400, MONO);
  CW = g.measureText("0").width;
  const digits = (line) => ({
    x: TERM.x + (STATUS_COL + 1.5) * CW,
    y: TERM.y + line * TERM.lh + TERM.base - TERM.px * 0.36,
  });
  // 26× leaves only the three digits in frame: the spaces around them reach past both edges.
  POSE.bad = { ...digits(BAD_LINE), z: 26 };
  POSE.ok = { ...digits(OK_LINE), z: 26 };
  POSE.wide = { x: 960, y: 540, z: 1 };
  POSE.work = { x: 978, y: 540, z: 1.035 };
  POSE.card = { x: WIN.x + WIN.w - PANEL_W / 2, y: 580, z: 1.5 };
  POSE.shell = { x: 660, y: 500, z: 1.5 };
  // Three windows in a row are a thin strip at any zoom that holds them all, so the camera shows two
  // at a time and tracks from the sending pair to the receiving pair.
  POSE.send = { x: (WIN.x + NODE.x + NODE.w) / 2, y: 597, z: 0.6 };
  POSE.receive = { x: (NODE.x + PEER.x + PEER.w) / 2, y: 597, z: 0.6 };
  // The closing frame of the scene holds both halves of the claim: ciphertext in the account,
  // readable items on the device.
  POSE.vault = { x: 3190, y: 560, z: 0.74 };
}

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
const pushed = (pose, k) => ({ ...pose, z: pose.z * k });

function cameraAt(t) {
  const P = POSE;
  if (t < T.pull[0]) return pushed(P.bad, 1 + 0.04 * (t / T.pull[0]));
  if (t < T.pull[1]) return between(pushed(P.bad, 1.04), P.wide, eio(seg(t, ...T.pull)));
  if (t < T.card) return between(P.wide, P.work, seg(t, T.pull[1], T.card));
  if (t < T.back[0]) {
    const settle = 0.97 + 0.03 * seg(t, T.card + 2.6, T.click);
    return between(P.work, pushed(P.card, settle), eo(seg(t, T.card + 0.1, T.card + 2.6)));
  }
  if (t < T.back[1]) return between(P.card, P.shell, eo(seg(t, ...T.back)));
  if (t < T.dive[0]) return pushed(P.shell, 1 + 0.03 * seg(t, T.back[1], T.dive[0]));
  if (t < T.dive[1]) return between(pushed(P.shell, 1.03), P.ok, eio(seg(t, ...T.dive)));
  if (t < T.whip[0]) return pushed(P.ok, 1 + 0.04 * seg(t, T.dive[1], T.whip[0]));
  if (t < T.whip[1]) return between(pushed(P.ok, 1.04), P.send, eo(seg(t, ...T.whip)));
  if (t < T.track[0]) return pushed(P.send, 1 + 0.03 * seg(t, T.whip[1], T.track[0]));
  if (t < T.track[1]) return between(pushed(P.send, 1.03), pushed(P.receive, 1.03), eio(seg(t, ...T.track)));
  if (t < T.vault[0]) return pushed(P.receive, 1.03 + 0.03 * seg(t, T.track[1], T.vault[0]));
  if (t < T.vault[1]) return between(pushed(P.receive, 1.06), P.vault, eio(seg(t, ...T.vault)));
  return pushed(P.vault, 1 + 0.04 * seg(t, T.vault[1], T.end));
}

let CAM = { x: 960, y: 540, z: 1 };
let inWorld = false;
function world() {
  g.setTransform(CAM.z, 0, 0, CAM.z, W / 2 - CAM.x * CAM.z, H / 2 - CAM.y * CAM.z);
  inWorld = true;
}
function screen() {
  g.setTransform(1, 0, 0, 1, 0, 0);
  inWorld = false;
}

// ───────────────────────── drawing helpers ─────────────────────────

// What readcheck.mjs times: every text the viewer has to read, with its box on screen.
let texts = [];
function note(id, text, x, y, w, h, pass = false) {
  const k = inWorld ? CAM.z : 1;
  const ox = inWorld ? W / 2 - CAM.x * k : 0;
  const oy = inWorld ? H / 2 - CAM.y * k : 0;
  const entry = { id, text, x0: x * k + ox, y0: y * k + oy, x1: (x + w) * k + ox, y1: (y + h) * k + oy };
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

function surface(x, y, w, h, { r = 14, fill = PAL.raised, stroke = PAL.line, shadow = 0, alpha = 1 } = {}) {
  g.save();
  g.globalAlpha *= alpha;
  if (shadow > 0) {
    g.shadowColor = `rgba(0,0,0,${0.55 * shadow})`;
    g.shadowBlur = 60;
    g.shadowOffsetY = 24;
  }
  g.fillStyle = fill;
  rr(x, y, w, h, r);
  g.fill();
  g.shadowColor = "transparent";
  if (stroke) {
    g.lineWidth = 1;
    g.strokeStyle = stroke;
    rr(x + 0.5, y + 0.5, w - 1, h - 1, r);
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

// Stroked glyphs on a 24-unit grid, drawn in code so the film needs no icon font.
const GLYPHS = {
  prompt: "M5 7l5 5-5 5M12.5 17h6.5",
  check: "M5 12.5l4.5 4.5L19 7.5",
  home: "M4 11l8-7 8 7M6.5 9.5V19h11V9.5",
  server: "M4 5h16v6H4zM4 13h16v6H4zM7.5 8h.01M7.5 16h.01",
  key: "M8 20a4 4 0 1 1 0-8 4 4 0 0 1 0 8zM11 13.2L20 4M16.5 7.5l2.5 2.5",
  lock: "M6 11h12v9H6zM8.5 11V8a3.5 3.5 0 0 1 7 0v3",
  pencil: "M4 20l1.2-4.2L16 5l3 3L8.2 18.8z",
  chat: "M4 5h16v11h-9l-4 4v-4H4z",
  up: "M12 19V5M6 11l6-6 6 6",
  cloud: "M7 18a4 4 0 0 1-.6-7.96A5.5 5.5 0 0 1 17 8.5a4.75 4.75 0 0 1 .5 9.5z",
  screen: "M3 5h18v13H3zM7 10l2.5 2L7 14M12 14h4",
  brain:
    "M12 5v14M12 5a3 3 0 0 0-5.5 1.5A3 3 0 0 0 5 12a3 3 0 0 0 1.5 5.5A3 3 0 0 0 12 19M12 5a3 3 0 0 1 5.5 1.5A3 3 0 0 1 19 12a3 3 0 0 1-1.5 5.5A3 3 0 0 1 12 19",
  chevron: "M9 6l6 6-6 6",
};
const FILLED = {
  sparkle: "M12 2Q13 11 22 12Q13 13 12 22Q11 13 2 12Q11 11 12 2Z",
  play: "M8 5l11 7-11 7z",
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

// A pop starts a frame and a half before its beat, so the beat's own frame is already mostly open.
function pop(t, t0, d = 0.2) {
  const u = seg(t, t0 - 0.06, t0 - 0.06 + d);
  return u > 0 ? back(u, 1.3) : 0;
}
const shown = (t, t0, d = 0.14) => seg(t, t0 - 0.04, t0 - 0.04 + d);

const NOISE = "0123456789abcdefABCDEF+/=#%$&@<>?*XZ";
const noiseChar = (seed) => NOISE[Math.floor(hash(seed) * NOISE.length)];
function noiseText(n, seed) {
  let s = "";
  for (let i = 0; i < n; i++) s += noiseChar(seed + i * 7.31);
  return s;
}

// Latin words break at spaces and Chinese breaks between any two characters, but never before a
// closing mark. A `code` span stays whole.
const CJK = /[　-〿一-鿿＀-￯]/;
const NO_START = /[，。：；、！？）】]/;
function atomsOf(text) {
  const atoms = [];
  text.split("`").forEach((part, i) => {
    if (i % 2) atoms.push({ s: part, code: true });
    else for (const m of part.matchAll(/[　-〿一-鿿＀-￯]|[^\s　-〿一-鿿＀-￯]+\s*|\s+/g)) atoms.push({ s: m[0] });
  });
  return atoms;
}
function wrap(text, maxW, f, codeFont) {
  const lines = [[]];
  let x = 0;
  for (const atom of atomsOf(text)) {
    const w = atom.code ? widthOf(atom.s, codeFont) + 12 : widthOf(atom.s, f);
    const visible = atom.code ? w : widthOf(atom.s.trimEnd(), f);
    if (x > 0 && x + visible > maxW && !NO_START.test(atom.s[0])) {
      lines.push([]);
      x = 0;
    }
    if (x === 0 && !atom.code && !atom.s.trim()) continue;
    lines[lines.length - 1].push({ ...atom, x, w });
    x += w;
  }
  return lines;
}
const linesWidth = (lines) => Math.max(...lines.map((l) => (l.length ? l[l.length - 1].x + l[l.length - 1].w : 0)));
const plain = (text) => text.replaceAll("`", "");

// ───────────────────────── stage ─────────────────────────

function stage(t) {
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

// ───────────────────────── the app window ─────────────────────────

const panelOpen = (t) => back(seg(t, T.panel - 0.04, T.panel + 0.3), 1.15);

function windowFrame(box, t, { tab = "prod-api-tokyo", sparkle = 0 } = {}) {
  surface(box.x, box.y, box.w, box.h, { r: 18, fill: PAL.term, shadow: CAM.z < 3 ? 1 : 0 });
  g.save();
  rr(box.x, box.y, box.w, box.h, 18);
  g.clip();
  g.fillStyle = PAL.bar;
  g.fillRect(box.x, box.y, box.w, BAR);
  g.fillStyle = PAL.line;
  g.fillRect(box.x, box.y + BAR - 1, box.w, 1);
  g.restore();

  const chrome = box === WIN ? seg(t, 2.6, 3.2) : 1;
  const y = box.y + BAR / 2;
  glyph("home", box.x + 24, y - 12, 24, tab ? PAL.dim : PAL.text, { alpha: chrome });
  if (tab) {
    const w = widthOf(tab, font(21, 500)) + 62;
    surface(box.x + 68, y - 19, w, 38, { r: 10, fill: PAL.raised2, alpha: chrome });
    g.fillStyle = rgba(PAL.soft, 0.9 * chrome);
    g.beginPath();
    g.arc(box.x + 88, y, 4.5, 0, TAU);
    g.fill();
    label(tab, box.x + 104, y + 7.5, { f: font(21, 500), color: PAL.text, alpha: chrome });
  }
  const sx = box.x + box.w - 50;
  if (sparkle > 0) surface(sx - 9, y - 19, 38, 38, { r: 10, fill: PAL.raised2, alpha: sparkle });
  glyph("sparkle", sx, y - 10, 20, sparkle > 0 ? PAL.accent : PAL.dim, { alpha: chrome });
}

function statusDigits(text, x, baseline, t, locks, color) {
  const f = font(TERM.px, 600, MONO);
  const frame = Math.floor(t * 24);
  [...text].forEach((ch, i) => {
    const cx = x + i * CW;
    if (t < locks[i]) {
      // Three stacked copies smear the changing glyph, as a rolling counter does.
      const c = noiseChar(frame * 13.7 + i * 91.3);
      [0.85, 0.3, 0.14].forEach((a, k) => label(c, cx, baseline - k * TERM.px * 0.09, { f, color, alpha: a }));
      return;
    }
    const d = t - locks[i];
    const drop = d < 0.3 ? -TERM.px * 0.12 * Math.exp(-d * 14) * Math.cos(d * 40) : 0;
    label(ch, cx, baseline + drop, { f, color });
  });
}

function terminal(t, right) {
  const f = font(TERM.px, 400, MONO);
  const colors = { soft: PAL.soft, dim: PAL.dim, mute: PAL.mute };
  // The sweep is the assistant reading the screen: each line brightens as the band crosses it.
  const sweepY = lerp(TERM.y - 60, TERM.y + 10 * TERM.lh + 60, seg(t, ...T.sweep));
  const sweeping = t > T.sweep[0] && t < T.sweep[1];
  const solved = seg(t, T.click, T.click + 0.3);

  g.save();
  g.beginPath();
  g.rect(WIN.x, WIN.y + BAR, right - WIN.x, WIN.h - BAR);
  g.clip();

  if (sweeping) {
    const band = g.createLinearGradient(0, sweepY - 70, 0, sweepY + 26);
    band.addColorStop(0, rgba(PAL.accent, 0));
    band.addColorStop(0.8, rgba(PAL.accent, 0.13));
    band.addColorStop(1, rgba(PAL.accent, 0));
    g.fillStyle = band;
    g.fillRect(WIN.x, sweepY - 70, right - WIN.x, 96);
  }

  TERM_LINES.forEach((line, i) => {
    const top = TERM.y + i * TERM.lh;
    const baseline = top + TERM.base;
    if (line.at !== undefined && t < line.at) return;
    // The opening holds only the digits; the rest of the screen lights outward from them.
    const lit =
      i === BAD_LINE
        ? seg(t, 2.0, 2.4)
        : line.at !== undefined
          ? 1
          : seg(t, 2.05 + Math.abs(i - BAD_LINE) * 0.07, 2.5 + Math.abs(i - BAD_LINE) * 0.07);
    const boost = sweeping ? Math.exp(-(((top + TERM.lh / 2 - sweepY) / 46) ** 2)) : 0;

    if (line.status) {
      const bad = line.status === "502";
      const x = TERM.x + STATUS_COL * CW;
      const cx = x + 1.5 * CW;
      const cy = baseline - TERM.px * 0.36;
      const color = bad ? PAL.red : PAL.accent;
      const quiet = bad ? solved : 0;
      // A tremble of three screen pixels while the problem waits, gone once the camera leaves.
      const tremble = bad ? (3 / CAM.z) * seg(t, 1.5, 2.0) * (1 - seg(t, 2.0, 2.7)) : 0;
      const dx = tremble * (hash(Math.floor(t * 24) * 3.1) - 0.5) * 2;
      const dy = tremble * (hash(Math.floor(t * 24) * 7.7) - 0.5) * 2;
      const beatPulse = bad ? 0 : 0.5 + 0.5 * Math.cos((t % 0.5) * TAU * 2);
      glow(cx, cy, 3.2 * CW, color, (bad ? 0.2 : 0.2 + 0.06 * beatPulse) * (1 - quiet) * clamp(CAM.z / 4, 0.35, 1));
      label("HTTP/1.1", TERM.x, baseline, { f, color: PAL.dim, alpha: lit });
      g.save();
      g.translate(dx, dy);
      if (quiet < 1) {
        g.globalAlpha = 1 - quiet;
        statusDigits(line.status, x, baseline, t, bad ? T.lock : [0, 0.125, 0.25].map((d) => T.ok + d), color);
        label(line.tail, x + 3 * CW, baseline, {
          f: font(TERM.px, 600, MONO),
          color,
          alpha: bad ? lit : shown(t, T.ok + 0.25),
        });
      }
      if (quiet > 0)
        label(line.status + line.tail, x, baseline, { f: font(TERM.px, 600, MONO), color: PAL.mute, alpha: quiet });
      g.restore();
      note(`status-${line.status}`, line.status, x, top, 3 * CW, TERM.lh, CAM.z < 6);
      return;
    }

    let col = 0;
    for (const [s, role] of line.segs) {
      label(s, TERM.x + col * CW, baseline, {
        f,
        color: boost > 0.05 ? PAL.text : colors[role],
        alpha: lit * (boost > 0.05 ? 0.7 + 0.3 * boost : 1),
      });
      col += s.length;
    }
    let caretCol = col;
    if (line.typed) {
      const n = Math.floor(seg(t, ...T.aiType) * line.typed.length);
      label(line.typed.slice(0, n), TERM.x + col * CW, baseline, { f, color: PAL.soft });
      caretCol += n;
    }
    const last = TERM_LINES.findLast((l) => l.typed !== undefined || l.at === undefined || t >= l.at);
    const typing = t > T.aiType[0] && t < T.ok;
    if (line === last && (typing || t % 1 < 0.5) && line.segs.length > 1) {
      g.fillStyle = rgba(PAL.soft, 0.85 * lit);
      g.fillRect(TERM.x + caretCol * CW, top + 5, CW, TERM.lh - 9);
    }
  });
  g.restore();
}

function toolRow(x, y, w, a, { name, command, state, done }) {
  if (a <= 0) return;
  g.save();
  g.globalAlpha *= clamp(a * 1.4);
  g.translate(0, (1 - a) * 14);
  surface(x, y, w, 54, { r: 12, fill: PAL.raised });
  glyph("prompt", x + 14, y + 15, 24, PAL.dim);
  const nameW = label(name, x + 48, y + 35, { f: font(21, 600), color: PAL.text });
  const badge = done;
  const badgeW = widthOf(badge, font(19, 500)) + 34;
  const room = Math.floor((w - 48 - nameW - 12 - badgeW - 24) / widthOf("0", font(19, 400, MONO)));
  label(command.length > room ? `${command.slice(0, room - 1)}…` : command, x + 48 + nameW + 12, y + 34, {
    f: font(19, 400, MONO),
    color: PAL.mute,
  });
  const bx = x + w - badgeW - 14;
  if (state >= 1) {
    const k = pop(state, 1, 0.2);
    glyph("check", bx, y + 16, 22, PAL.accent, { alpha: clamp(k), weight: 2.2 });
    label(badge, bx + 28, y + 34, { f: font(19, 500), color: PAL.accent, alpha: clamp(k) });
  } else {
    // A running call turns a ring, as the app's spinner does.
    const turn = state * TAU * 2.2;
    g.strokeStyle = PAL.dim;
    g.lineWidth = 2.4;
    g.lineCap = "round";
    g.beginPath();
    g.arc(x + w - 32, y + 27, 9, turn, turn + TAU * 0.7);
    g.stroke();
  }
  g.restore();
}

function approvalCard(box, t) {
  const a = pop(t, T.card, 0.26);
  if (a <= 0) return;
  const { x, y, w } = box;
  const press = t >= T.click && t < T.click + 2 / 24;
  g.save();
  // The card grows downward out of the conversation, the way the app appends it.
  g.translate(x, y);
  g.scale(1, clamp(a, 0, 1.03));
  g.translate(-x, -y);
  g.globalAlpha *= clamp(a * 1.5);
  surface(x, y, w, box.h, { r: 16, fill: PAL.raised, stroke: "rgba(255,255,255,.2)", shadow: 0.8 });

  glyph("prompt", x + 16, y + 20, 26, PAL.soft);
  label(C.runCommand, x + 52, y + 43, { f: font(23, 600), color: PAL.text });
  const badgeW = widthOf(C.needsApproval, font(19, 500)) + 26;
  surface(x + w - 18 - badgeW, y + 20, badgeW, 30, { r: 8, fill: PAL.raised2 });
  label(C.needsApproval, x + w - 18 - badgeW + 13, y + 42, { f: font(19, 500), color: PAL.soft });
  note("approval-title", `${C.runCommand} ${C.needsApproval}`, x + 16, y + 18, w - 32, 34);

  glyph("server", x + 18, y + 66, 22, PAL.dim);
  const hostW = label("prod-api-tokyo", x + 50, y + 84, { f: font(21, 600), color: PAL.text });
  label("deploy@43.206.118.27:22", x + 62 + hostW, y + 84, { f: font(19, 400, MONO), color: PAL.mute });

  surface(x + 18, y + 106, w - 36, 108, { r: 10, fill: PAL.term });
  SED.forEach((line, i) => label(line, x + 34, y + 140 + i * 28, { f: font(19, 400, MONO), color: PAL.text }));
  note("approval-command", SED.join(" "), x + 18, y + 106, w - 36, 108, true);
  label(C.timeout, x + 18, y + 246, { f: font(19, 400), color: PAL.mute });

  const by = y + 266;
  const rejectW = label(C.reject, x + 18, by + 33, { f: font(22, 500), color: PAL.red });
  glyph("chat", x + 40 + rejectW, by + 14, 22, PAL.dim);
  label(C.ask, x + 68 + rejectW, by + 33, { f: font(22, 500), color: PAL.dim });

  const runW = widthOf(C.run, font(22, 600)) + 66;
  const editW = widthOf(C.edit, font(22, 500)) + 62;
  const runX = x + w - 18 - runW;
  const editX = runX - 10 - editW;
  surface(editX, by, editW, 50, { r: 10, fill: PAL.raised2 });
  glyph("pencil", editX + 16, by + 14, 22, PAL.soft);
  label(C.edit, editX + 46, by + 33, { f: font(22, 500), color: PAL.text });

  // The one accent in the frame: what waits for the viewer's own hand.
  const hover = seg(t, T.pointer[1] - 0.15, T.pointer[1]);
  const k = press ? 0.94 : 1;
  g.save();
  g.translate(runX + runW / 2, by + 25);
  g.scale(k, k);
  g.shadowColor = rgba(PAL.accent, 0.5 + 0.3 * hover);
  g.shadowBlur = 18 + 16 * hover;
  g.fillStyle = PAL.accent;
  rr(-runW / 2, -25, runW, 50, 10);
  g.fill();
  g.shadowColor = "transparent";
  g.fillStyle = `rgba(255,255,255,${0.1 + 0.12 * hover})`;
  rr(-runW / 2, -25, runW, 25, 10);
  g.fill();
  glyph("play", -runW / 2 + 14, -11, 22, "#04121c");
  label(C.run, -runW / 2 + 42, 8, { f: font(22, 600), color: "#04121c" });
  g.restore();
  note("approval-run", C.run, runX, by, runW, 50);
  g.restore();

  box.run = { x: runX + runW / 2, y: by + 25 };
}

// The conversation is a stack whose items open on their beats; it scrolls as the app does, to
// keep the newest item in view.
function conversation(t, px, clipTop, clipBottom) {
  const x = px + 24;
  const w = PANEL_W - 48;
  const textFont = font(25, LANG === "zh" ? 500 : 450);
  const codeFont = font(22, 400, MONO);
  const promptLines = wrap(C.prompt, 440, textFont, codeFont);
  const foundLines = wrap(C.found, w, textFont, codeFont);
  const collapse = eo(seg(t, T.click + 0.04, T.click + 0.3));
  const items = [
    { id: "screen", h: 44, gap: 10, a: pop(t, T.send, 0.2) },
    { id: "prompt", h: promptLines.length * 34 + 28, gap: 18, a: pop(t, T.send, 0.24) },
    { id: "reasoning", h: 34, gap: 10, a: shown(t, T.reasoning) },
    { id: "toolA", h: 54, gap: 8, a: pop(t, T.toolA[0]) },
    { id: "toolB", h: 54, gap: 16, a: pop(t, T.toolB[0]) },
    { id: "found", h: foundLines.length * 36, gap: 16, a: shown(t, T.found) },
    { id: "card", h: lerp(334, 54, collapse), gap: 8, a: pop(t, T.card, 0.26) },
    { id: "typed", h: 54, gap: 8, a: pop(t, T.aiType[0]) },
  ];
  const open = (a) => clamp(a);
  const total = items.reduce((sum, it) => sum + (it.h + it.gap) * open(it.a), 0);
  let y = clipTop - Math.max(0, total - (clipBottom - clipTop));
  const at = {};
  for (const it of items) {
    at[it.id] = y;
    y += (it.h + it.gap) * open(it.a);
  }

  g.save();
  g.beginPath();
  g.rect(px, clipTop - 6, PANEL_W, clipBottom - clipTop + 12);
  g.clip();

  // Attached context: the screen the assistant was given.
  let it = items[0];
  if (it.a > 0) {
    const cw = widthOf(C.screen, font(20, 500)) + 60;
    g.save();
    g.globalAlpha = clamp(it.a);
    surface(x + w - cw, at.screen, cw, 40, { r: 10, fill: PAL.raised });
    glyph("screen", x + w - cw + 12, at.screen + 9, 22, PAL.accent);
    label(C.screen, x + w - cw + 44, at.screen + 27, { f: font(20, 500), color: PAL.soft });
    g.restore();
    note("screen", C.screen, x + w - cw, at.screen, cw, 40, true);
  }

  it = items[1];
  if (it.a > 0) {
    const bw = linesWidth(promptLines) + 44;
    g.save();
    g.globalAlpha = clamp(it.a * 1.4);
    g.translate(0, (1 - clamp(it.a)) * 24);
    surface(x + w - bw, at.prompt, bw, it.h, { r: 16, fill: "#1b2a40", stroke: "rgba(255,255,255,.06)" });
    promptLines.forEach((line, i) =>
      line.forEach((atom) =>
        label(atom.s, x + w - bw + 22 + atom.x, at.prompt + 40 + i * 34, { f: textFont, color: PAL.text }),
      ),
    );
    g.restore();
    note("prompt", C.prompt, x + w - bw, at.prompt, bw, it.h);
  }

  it = items[2];
  if (it.a > 0) {
    glyph("brain", x, at.reasoning + 5, 24, PAL.mute, { alpha: it.a, weight: 1.5 });
    const rw = label(C.reasoning, x + 34, at.reasoning + 25, { f: font(21, 450), color: PAL.dim, alpha: it.a });
    glyph("chevron", x + 40 + rw, at.reasoning + 8, 20, PAL.mute, { alpha: it.a });
  }

  const running = (t0, t1) => (t >= t1 ? 1 + (t - t1) : seg(t, t0, t1) * 0.99);
  toolRow(x, at.toolA, w, clamp(items[3].a, 0, 1.02), {
    name: C.runCommand,
    command: "sudo tail -n 3 /var/log/nginx/error.log",
    state: running(...T.toolA),
    done: C.exit0,
  });
  toolRow(x, at.toolB, w, clamp(items[4].a, 0, 1.02), {
    name: C.runCommand,
    command: "sudo ss -ltnp | grep api",
    state: running(...T.toolB),
    done: C.exit0,
  });

  it = items[5];
  if (it.a > 0) {
    // The answer streams in, as it does from a model.
    const all = foundLines.flat();
    const count = Math.ceil(all.length * seg(t, T.found, T.found + 0.9));
    // 8081 is the problem, so it is red until the click and never again.
    const solved = seg(t, T.click, T.click + 0.3);
    let n = 0;
    foundLines.forEach((line, i) => {
      for (const atom of line) {
        if (n++ >= count) return;
        const by = at.found + 27 + i * 36;
        if (atom.code) {
          surface(x + atom.x, by - 24, atom.w - 2, 31, { r: 7, fill: PAL.raised2, stroke: null });
          const wrong = atom.s.endsWith("8081");
          label(atom.s, x + atom.x + 5, by - 1, { f: codeFont, color: PAL.soft });
          if (wrong && solved < 1)
            label(atom.s, x + atom.x + 5, by - 1, { f: codeFont, color: PAL.red, alpha: 1 - solved });
        } else label(atom.s, x + atom.x, by, { f: textFont, color: PAL.text });
      }
    });
    note("found", plain(C.found), x, at.found, w, it.h);
  }

  it = items[6];
  const card = { x, y: at.card, w, h: 334 };
  if (it.a > 0 && collapse > 0) {
    toolRow(x, at.card, w, 1, { name: C.runCommand, command: SED[0], state: running(T.click, T.ran), done: C.exit0 });
  }
  toolRow(x, at.typed, w, clamp(items[7].a, 0, 1.02), {
    name: C.typeInTerminal,
    command: CURL,
    state: running(T.aiType[0], T.ok),
    done: C.done,
  });
  g.restore();
  return collapse > 0 ? null : card;
}

function composer(t, px) {
  const x = px + 16;
  const w = PANEL_W - 32;
  const y = WIN.y + WIN.h - 16 - 104;
  surface(x, y, w, 104, { r: 16, fill: PAL.raised });
  const f = font(24, LANG === "zh" ? 500 : 450);
  const lines = wrap(C.prompt, w - 96, f, f);
  const atoms = lines.flat();
  const chars = atoms.reduce((n, a) => n + a.s.length, 0);
  const typed = t < T.send ? Math.floor(seg(t, ...T.type) * chars) : 0;
  let left = typed;
  let caret = { x: x + 22, y: y + 22 };
  lines.forEach((line, i) => {
    for (const atom of line) {
      if (left <= 0) return;
      const s = atom.s.slice(0, left);
      left -= atom.s.length;
      label(s, x + 22 + atom.x, y + 42 + i * 34, { f, color: PAL.text });
      caret = { x: x + 22 + atom.x + widthOf(s, f), y: y + 22 + i * 34 };
    }
  });
  if (t >= T.type[0] && t < T.send) note("prompt", C.prompt, x + 22, y + 16, w - 96, lines.length * 34 + 8);
  const idle = t < T.type[0] || t >= T.type[1];
  if (t < T.click && (!idle || t % 1 < 0.5)) {
    g.fillStyle = PAL.accent;
    g.fillRect(caret.x + 1, caret.y - 2, 2.5, 30);
  }
  const armed = typed > 0 ? 1 : 0;
  const sent = t >= T.send && t < T.send + 2 / 24 ? 0.9 : 1;
  g.save();
  g.translate(x + w - 38, y + 66);
  g.scale(sent, sent);
  g.fillStyle = armed ? PAL.text : PAL.raised2;
  g.beginPath();
  g.arc(0, 0, 20, 0, TAU);
  g.fill();
  glyph("up", -11, -11, 22, armed ? PAL.term : PAL.mute, { weight: 2.2 });
  g.restore();
}

function appWindow(t) {
  const open = t < T.panel - 0.04 ? 0 : clamp(panelOpen(t), 0, 1.02);
  const px = WIN.x + WIN.w - PANEL_W * open;
  windowFrame(WIN, t, { sparkle: clamp(open) });
  terminal(t, Math.min(px, WIN.x + WIN.w));

  let card = null;
  if (open > 0) {
    g.save();
    rr(WIN.x, WIN.y, WIN.w, WIN.h, 18);
    g.clip();
    g.fillStyle = PAL.panel;
    g.fillRect(px, WIN.y + BAR, PANEL_W + 40, WIN.h - BAR);
    g.fillStyle = PAL.line;
    g.fillRect(px, WIN.y + BAR, 1, WIN.h - BAR);
    const hy = WIN.y + BAR;
    glyph("sparkle", px + 24, hy + 17, 22, PAL.accent);
    const title = t >= T.send ? C.chat : "";
    const tw = title
      ? label(title, px + 58, hy + 36, { f: font(22, 600), color: PAL.text, alpha: shown(t, T.send) })
      : 0;
    label("prod-api-tokyo", px + 58 + (tw ? tw + 14 : 0), hy + 36, { f: font(20, 450), color: PAL.mute });
    g.fillStyle = PAL.line;
    g.fillRect(px, hy + 55, PANEL_W, 1);
    card = conversation(t, px, hy + 56 + 12, WIN.y + WIN.h - 16 - 104 - 12);
    composer(t, px);
    g.restore();
  }
  return card;
}

function pointer(t, card) {
  if (!card?.run || t < T.pointer[0] || t > T.click + 0.3) return;
  const u = eio(seg(t, ...T.pointer));
  const from = { x: card.run.x - 330, y: card.run.y + 330 };
  const to = { x: card.run.x + 34, y: card.run.y + 12 };
  const bend = { x: lerp(from.x, to.x, 0.75), y: from.y - 60 };
  // The hand draws back for half a second before it commits.
  const windup = 7 * ss(seg(t, T.hush - 0.1, T.click - 0.06)) * (t < T.click ? 1 : 0);
  const x = (1 - u) ** 2 * from.x + 2 * u * (1 - u) * bend.x + u * u * to.x + windup;
  const y = (1 - u) ** 2 * from.y + 2 * u * (1 - u) * bend.y + u * u * to.y + windup;
  const k = t >= T.click && t < T.click + 2 / 24 ? 1.5 : 1.75;
  g.save();
  g.translate(x, y);
  g.scale(k, k);
  g.shadowColor = "rgba(0,0,0,.6)";
  g.shadowBlur = 8;
  g.shadowOffsetY = 2;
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
}

function pressRing(t, card) {
  const u = seg(t, T.click, T.click + 0.4);
  if (!card?.run || u <= 0 || u >= 1) return;
  g.strokeStyle = rgba(PAL.accent, 0.8 * (1 - u));
  g.lineWidth = 3;
  g.beginPath();
  g.arc(card.run.x, card.run.y, 30 + eo(u) * 220, 0, TAU);
  g.stroke();
}

// ───────────────────────── the plan: two devices and the account between them ─────────────────────────

const ROW = { y0: NODE.y + 262, pitch: 72 };
const ITEMS = [
  { label: "prod-api-tokyo", icon: "server", color: PAL.host },
  { label: "id_ed25519", icon: "key", color: PAL.key },
  { label: C.chat, icon: "sparkle", color: PAL.chat },
];
const slotY = (i) => 290 + i * 190;
const chipPath = (i) => {
  const from = { x: WIN.x + WIN.w / 2, y: slotY(i) };
  const to = { x: PEER.x + 490, y: slotY(i) };
  const mid = { x: NODE.x + NODE.w / 2, y: ROW.y0 + i * ROW.pitch };
  const bend = { x: 2 * mid.x - (from.x + to.x) / 2, y: 2 * mid.y - (from.y + to.y) / 2 };
  return (u) => ({
    x: (1 - u) ** 2 * from.x + 2 * u * (1 - u) * bend.x + u * u * to.x,
    y: (1 - u) ** 2 * from.y + 2 * u * (1 - u) * bend.y + u * u * to.y,
  });
};

function retreat(t) {
  return ei(seg(t, T.end, T.end + 0.25));
}

function links(t) {
  const y = 480;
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
    g.moveTo(WIN.x + WIN.w, y);
    g.lineTo(lerp(WIN.x + WIN.w, NODE.x, a), y);
  }
  if (b > 0) {
    g.moveTo(NODE.x + NODE.w, y);
    g.lineTo(lerp(NODE.x + NODE.w, PEER.x, b), y);
  }
  g.stroke();
  g.restore();
}

function account(t) {
  const a = pop(t, T.node, 0.26);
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
  g.scale(lerp(0.9, 1, clamp(a, 0, 1.04)) * squashX, lerp(0.9, 1, clamp(a, 0, 1.04)) * squashY);
  g.translate(-cx, -cy);
  g.globalAlpha = clamp(a * 1.6);
  surface(NODE.x, NODE.y, NODE.w, NODE.h, {
    r: 44,
    fill: off > 0.5 ? PAL.raised2 : PAL.panel,
    stroke: "rgba(255,255,255,.14)",
    shadow: 1,
  });

  glyph("cloud", NODE.x + 64, NODE.y + 58, 84, PAL.soft, { weight: 1.5 });
  label(C.cloud, NODE.x + 172, NODE.y + 124, { f: font(66, 600), color: PAL.text });
  note("cloud", C.cloud, NODE.x + 172, NODE.y + 64, widthOf(C.cloud, font(66, 600)), 80);
  g.save();
  g.shadowColor = rgba(PAL.accent, 0.7);
  g.shadowBlur = 22;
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

function peerWindow(t) {
  const a = pop(t, T.node + 0.3, 0.24);
  if (a <= 0) return;
  const out = retreat(t) * 1400;
  g.save();
  g.translate(out, 0);
  const cx = PEER.x + PEER.w / 2;
  const cy = PEER.y + PEER.h / 2;
  g.translate(cx, cy);
  g.scale(lerp(0.94, 1, clamp(a, 0, 1.04)), lerp(0.94, 1, clamp(a, 0, 1.04)));
  g.translate(-cx, -cy);
  g.globalAlpha = clamp(a * 1.6);
  windowFrame(PEER, t, { tab: "" });
  g.restore();
}

function chips(t) {
  const out = retreat(t);
  ITEMS.forEach((item, i) => {
    const t0 = T.chips[i];
    const born = pop(t, 25.4 + i * 0.12, 0.24);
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

    const scale = lerp(0.6, 1, clamp(born, 0, 1.05)) * (flying ? 0.9 : 1);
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
      shadow: 0.7,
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

    const f = font(68, LANG === "zh" ? 700 : 600);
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
        alpha: clamp(pop(t, t0 + FLIGHT + 0.25, 0.2)),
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
    const y = H - 44 - h + (1 - a) * 12;
    g.save();
    g.globalAlpha = a;
    g.shadowColor = "rgba(0,0,0,.5)";
    g.shadowBlur = 40;
    g.shadowOffsetY = 10;
    g.fillStyle = "rgba(12,14,19,.82)";
    rr(x, y, w, h, h / 2);
    g.fill();
    g.shadowColor = "transparent";
    g.strokeStyle = "rgba(255,255,255,.1)";
    g.lineWidth = 1;
    rr(x + 0.5, y + 0.5, w - 1, h - 1, h / 2);
    g.stroke();
    g.fillStyle = PAL.accent;
    g.shadowColor = rgba(PAL.accent, 0.8);
    g.shadowBlur = 12;
    g.beginPath();
    g.arc(x + 48, y + h / 2, 8, 0, TAU);
    g.fill();
    g.shadowColor = "transparent";
    label(text, x + 82, y + h / 2 + 18, { f, color: PAL.text });
    g.restore();
    note(`toast-${t0}`, text, x, H - 44 - h, w, h);
  }
}

let ICON = null;
function endCard(t) {
  if (t < T.icon - 0.06) return;
  screen();
  const a = pop(t, T.icon, 0.34);
  const size = 196 * clamp(a, 0, 1.08);
  // The icon opens where the account switched off, then takes the centre.
  const rise = eo(seg(t, T.icon - 0.06, T.icon + 0.3));
  const from = {
    x: W / 2 + (NODE.x + NODE.w / 2 - POSE.vault.x) * POSE.vault.z * 1.04,
    y: H / 2 + (NODE.y + NODE.h / 2 - POSE.vault.y) * POSE.vault.z * 1.04,
  };
  const cx = lerp(from.x, W / 2, rise);
  const cy = lerp(from.y, 296, rise);
  glow(cx, cy, 520, PAL.cool, 0.3 * clamp(a));
  g.save();
  g.shadowColor = "rgba(0,0,0,.55)";
  g.shadowBlur = 50;
  g.shadowOffsetY = 18;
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
  const open = pop(t, T.url, 0.22);
  if (open > 0) {
    const f = font(38, 600, MONO);
    const tw = widthOf(URL_TEXT, f);
    const w = tw + 104;
    const h = 84;
    const y = 790;
    g.save();
    g.translate(W / 2, y + h / 2);
    g.scale(clamp(open, 0, 1.04), clamp(open, 0, 1.04));
    g.globalAlpha = clamp(open * 1.6);
    surface(-w / 2, -h / 2, w, h, { r: h / 2, fill: PAL.raised, stroke: rgba(PAL.accent, 0.42), shadow: 0.5 });
    const n = Math.floor(seg(t, T.url + 0.1, T.url + 0.8) * URL_TEXT.length);
    g.shadowColor = rgba(PAL.accent, 0.55);
    g.shadowBlur = 16;
    const typedW = label(URL_TEXT.slice(0, n), -tw / 2 - 8, 13, { f, color: PAL.accent });
    if (n < URL_TEXT.length || t % 1 < 0.5) {
      g.fillStyle = PAL.accent;
      g.fillRect(-tw / 2 - 8 + typedW + 4, -21, 4, 42);
    }
    g.restore();
    note("url", URL_TEXT, W / 2 - w / 2, y, w, h);
  }
}

// ───────────────────────── the frame ─────────────────────────

function render(t) {
  texts = [];
  CAM = cameraAt(t);
  stage(t);
  const worldOn = t < T.end + 0.32;
  if (worldOn) {
    world();
    if (t >= T.whip[0]) {
      links(t);
      account(t);
      peerWindow(t);
    }
    g.save();
    g.translate(-retreat(t) * 1400, 0);
    const card = appWindow(t);
    g.restore();

    if (card) {
      // Everything but the card waits in the dark while the decision is the viewer's.
      const hold = ss(seg(t, T.card + 0.1, T.card + 0.7));
      screen();
      g.fillStyle = `rgba(5,6,9,${0.42 * hold})`;
      g.fillRect(0, 0, W, H);
      world();
      approvalCard(card, t);
      pressRing(t, card);
      pointer(t, card);
    }
    if (t >= T.whip[0]) chips(t);
  }
  vignette();
  endCard(t);
  toast(t);
}

// What mix.py scores and sounds: each cue at the time its frame shows it.
function events() {
  const ev = [];
  const add = (t, type, extra = {}) => ev.push({ t: +t.toFixed(4), type, ...extra });
  T.lock.forEach((t, i) => add(t, "lock_bad", { i }));
  add(T.pull[0], "pull");
  add(T.panel, "panel");
  const keys = [...C.prompt].filter((c) => c.trim()).length;
  for (let i = 0; i < keys; i++) add(lerp(T.type[0], T.type[1], i / keys), "key");
  add(T.send, "send");
  add(T.sweep[0], "sweep", { d: T.sweep[1] - T.sweep[0] });
  for (const [t0, t1] of [T.toolA, T.toolB]) {
    add(t0, "row");
    add(t1, "tick");
  }
  add(T.found, "found");
  add(T.card, "card");
  add(T.pointer[1], "hover");
  add(T.hush, "hush", { d: T.click - T.hush });
  add(T.click, "click");
  add(T.ran, "tick");
  add(T.back[0], "whip", { d: T.back[1] - T.back[0] });
  const typed = [...CURL].filter((c) => c.trim()).length;
  for (let i = 0; i < typed; i++) add(lerp(T.aiType[0], T.aiType[1], i / typed), "key", { soft: 1 });
  [0, 0.125, 0.25].forEach((d, i) => add(T.ok + d, "lock_ok", { i }));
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
  for (let i = 0; i < URL_TEXT.length; i++) add(T.url + 0.1 + (0.7 * i) / URL_TEXT.length, "key", { soft: 1 });
  add(T.url + 1, "last");
  return ev.sort((a, b) => a.t - b.t);
}

const sample = "Hatoba0123456789" + Object.values(C).join("");
await Promise.all(
  [
    font(40, 400),
    font(40, 500),
    font(40, 600),
    font(40, 700),
    font(40, 400, MONO),
    font(40, 600, MONO),
    font(40, 800, DISPLAY),
  ].map((f) => document.fonts.load(f, sample)),
);
ICON = new Image();
ICON.src = "assets/app-icon.svg";
await ICON.decode();
measure();

window.DUR = DUR;
window.EV = events();
window.render = render;
window.TEXTS = (t) => {
  render(t);
  return texts;
};
window.READY = true;
