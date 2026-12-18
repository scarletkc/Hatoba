"use strict";
/*
 * Hatoba's promo film. Every frame is a pure function of time: seek(t) lays out the whole stage for
 * second t, so render.py can step through it frame by frame and a browser can play it live.
 *
 * Scenes are authored in seconds on a 120 BPM grid, a beat every half second. ?bpm= stretches the
 * film to the tempo of another track, and ?lang=zh switches the copy to Chinese.
 */

const Q = new URLSearchParams(location.search);
const LANG = Q.get("lang") === "zh" ? "zh" : "en";
const RATE = (Number(Q.get("bpm")) || 120) / 120;
const RENDER = Q.has("render");
const W = 1920;
const H = 1080;
const END = 62;
const ICON_SRC = "../../../apps/desktop/src-tauri/app-icon.svg";

const COPY = {
  en: {
    sea: "Give your servers a harbor",
    hosts: "Find a host in seconds",
    term: "Manage sessions in the sidebar",
    files: "Drag files into folders",
    error: "Why is nginx returning 502?",
    ai: "An AI assistant beside every terminal",
    check: "Check the logs and listening ports",
    fix: "Review the fix before it runs",
    verify: "Run the same request again",
    result: "The API is back online",
    dash: "Check resource usage over SSH",
    sync: "Sync through your own Cloudflare account or server",
    encrypted: "End-to-end encrypted",
    tagline: "Open-source SSH client with AI and encrypted sync",
    openSource: "Open source · MIT",
    run: "Run",
  },
  zh: {
    sea: "给服务器一个港湾",
    hosts: "输入关键词，找到主机",
    term: "在侧边栏管理会话",
    files: "把文件拖进文件夹",
    error: "nginx 为什么返回 502？",
    ai: "每个终端旁都有 AI 助手",
    check: "先查日志，再看 API 监听的端口",
    fix: "确认修复命令后再运行",
    verify: "再发一次请求，看看结果",
    result: "API 恢复正常了",
    dash: "通过 SSH 查看各台主机的资源占用",
    sync: "通过你自己的 Cloudflare 账户或服务器同步",
    encrypted: "端到端加密",
    tagline: "内置 AI 与加密同步的开源 SSH 客户端",
    openSource: "开源 · MIT 许可",
    run: "运行",
  },
};
const C = COPY[LANG];
document.documentElement.lang = LANG === "zh" ? "zh-CN" : "en";

const clamp = (x, a = 0, b = 1) => Math.min(b, Math.max(a, x));
const lerp = (a, b, k) => a + (b - a) * k;
const prog = (t, t0, d) => clamp((t - t0) / d);
const ease = {
  out: (x) => 1 - (1 - x) ** 3,
  in: (x) => x ** 3,
  inOut: (x) => (x < 0.5 ? 4 * x ** 3 : 1 - (-2 * x + 2) ** 3 / 2),
  sine: (x) => (1 - Math.cos(Math.PI * x)) / 2,
};

// The step response of a damped spring released at dt = 0: starts still, overshoots by an amount
// set by the damping ratio z, and settles at 1. f is the natural frequency in Hz.
function spring(dt, f = 2.2, z = 0.6) {
  if (dt <= 0) return 0;
  const w = 2 * Math.PI * f;
  if (z >= 1) return 1 - Math.exp(-w * dt) * (1 + w * dt);
  const wd = w * Math.sqrt(1 - z * z);
  return 1 - Math.exp(-z * w * dt) * (Math.cos(wd * dt) + ((z * w) / wd) * Math.sin(wd * dt));
}

function bump(t, t0, d) {
  const p = (t - t0) / d;
  return p > 0 && p < 1 ? Math.sin(Math.PI * p) : 0;
}

function rnd(i) {
  const x = Math.sin(i * 127.1 + 311.7) * 43758.5453;
  return x - Math.floor(x);
}

const lerpRect = (a, b, k) => ({
  x: lerp(a.x, b.x, k),
  y: lerp(a.y, b.y, k),
  w: lerp(a.w, b.w, k),
  h: lerp(a.h, b.h, k),
  r: lerp(a.r, b.r, k),
});
const n2 = (n) => n.toFixed(2);

const stage = document.getElementById("stage");

function el(parent, cls, html, tag = "div") {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (html) e.innerHTML = html;
  parent.appendChild(e);
  return e;
}

const NS = "http://www.w3.org/2000/svg";
function sv(parent, tag, attrs = {}) {
  const e = document.createElementNS(NS, tag);
  for (const k in attrs) e.setAttribute(k, attrs[k]);
  parent.appendChild(e);
  return e;
}

function shown(e, on) {
  const d = on ? "" : "none";
  if (e.style.display !== d) e.style.display = d;
  return on;
}

function put(e, x, y, s = 1, o = 1, r = 0) {
  e.style.transform = `translate(${n2(x)}px,${n2(y)}px) rotate(${n2(r)}deg) scale(${s.toFixed(4)})`;
  e.style.opacity = clamp(o).toFixed(3);
}

const frameFns = [];
const onFrame = (fn) => frameFns.push(fn);
const measures = [];
const onMeasure = (fn) => measures.push(fn);

// Sound effects for sfx.py: the name of a sound, when it starts, and optional gain (dB), pan
// (-1 to 1) and pitch (semitones).
const CUES = [];
const cue = (t, name, opt = {}) => CUES.push({ t, name, ...opt });

const layer = (cls = "") => el(stage, `layer ${cls}`);
const L = {
  bg: layer("bg"),
  shadow: layer(),
  sea: layer(),
  app: layer(),
  caps: layer(),
  end: layer(),
  fx: layer(),
  cursor: layer(),
};

const move = (t, start, duration = 0.5) => ease.sine(prog(t, start, duration));
function reveal(node, t, start, end = Infinity) {
  const enter = move(t, start, 0.32);
  const exit = move(t, end - 0.28, 0.28);
  if (shown(node, t >= start && t < end)) put(node, 0, 24 * (1 - enter - exit), 1, enter - exit);
}

function caption(copy, start, end, cls = "") {
  const node = el(L.caps, `headline ${cls}`, copy);
  onFrame((t) => reveal(node, t, start, end));
}

caption(C.sea, -0.25, 2.5, "intro");
caption(C.hosts, 3, 8);
caption(C.term, 8, 12);
caption(`<strong>SFTP</strong>${C.files}`, 12.5, 17, "files");
caption(C.error, 17, 20.5);
caption(C.ai, 20.5, 25);
caption(C.check, 25, 30);
caption(C.fix, 30, 35.5);
caption(C.verify, 35.5, 40);
caption(C.result, 40, 44);
caption(C.dash, 44, 49);
caption(C.sync, 49, 56, "sync");
caption(`<i class="ph-fill ph-lock-simple"></i>${C.encrypted}`, 49.5, 56, "encrypted");

el(L.bg, "bg-waves");

const cursor = (() => {
  const e = el(
    L.cursor,
    "cursor",
    '<svg width="44" height="44" viewBox="0 0 44 44"><path d="M9 5V35.5L16.6 28.4L21.6 39.6L27.4 37L22.4 26.2H32.6Z" fill="#fff" stroke="#0f1d3d" stroke-width="2.6" stroke-linejoin="round"/></svg>',
  );
  const keys = [];
  const clicks = [];
  const spans = [];
  const ripples = [];

  function pos(t) {
    let x = keys[0].x;
    let y = keys[0].y;
    for (const k of keys) {
      if (t < k.t) break;
      const p = k.d ? ease.inOut(prog(t, k.t, k.d)) : 1;
      if (p < 1) {
        const dx = k.x - x;
        const dy = k.y - y;
        const len = Math.hypot(dx, dy) || 1;
        const arc = Math.sin(Math.PI * p) * Math.min(70, len * 0.14);
        return { x: lerp(x, k.x, p) + (dy / len) * arc, y: lerp(y, k.y, p) - (dx / len) * arc };
      }
      x = k.x;
      y = k.y;
    }
    return { x, y };
  }

  onFrame((t) => {
    for (const r of ripples) {
      const p = (t - r.t) / r.duration;
      if (!shown(r.e, p >= 0 && p < 1)) continue;
      const c = pos(r.t);
      put(r.e, c.x, c.y, 0.3 + ease.out(p), (1 - p) * 0.9);
    }
    const span = spans.find(([a, b]) => t >= a && t < b + 0.3);
    if (!shown(e, !!span)) return;
    const a = spring(t - span[0], 2.4, 0.6);
    const b = ease.in(prog(t, span[1], 0.3));
    let press = 0;
    for (const c of clicks) press = Math.max(press, bump(t, c - 0.05, 0.22));
    const p = pos(t);
    e.style.transform = `translate(${n2(p.x - 9)}px,${n2(p.y - 5)}px) scale(${((0.6 + 0.4 * a) * (1 - 0.18 * press) * (1 - 0.3 * b)).toFixed(4)})`;
    e.style.opacity = (clamp(a * 2) * (1 - b)).toFixed(3);
  });

  return {
    pos,
    show: (t0, t1) => spans.push([t0, t1]),
    at: (t, x, y) => keys.push({ t, x, y, d: 0 }),
    to: (t, x, y, d = 0.6) => keys.push({ t, x, y, d }),
    click(t, sound = true, duration = 0.3) {
      clicks.push(t);
      ripples.push({ t, duration, e: el(L.fx, "ripple") });
      if (sound) cue(t, "click", { gain: -4 });
    },
  };
})();

const STAR_PATH = "M0 -16C2 -4 4 -2 16 0C4 2 2 4 0 16C-2 4 -4 2 -16 0C-4 -2 -2 -4 0 -16Z";

function twinkle(t0, x, y, size = 1, color = "#fff") {
  const e = el(
    L.fx,
    "twinkle",
    `<svg width="34" height="34" viewBox="-17 -17 34 34"><path d="${STAR_PATH}" fill="${color}"/></svg>`,
  );
  onFrame((t) => {
    const a = bump(t, t0, 0.8);
    if (!shown(e, a > 0)) return;
    put(e, x, y, a * size * 1.3, a, (t - t0) * 120);
  });
}

const ICON_BOX = { x: 64, y: 64, w: 896, h: 896, r: 208 };
const SEA_START = { x: -292, y: 58, w: 1608, h: 908, r: 0 };
const SEA_ALL = { x: -6000, y: -6000, w: 13000, h: 13000, r: 0 };

{
  const shadow = el(L.shadow, "icon-shadow");
  const svg = sv(L.sea, "svg", { width: W, height: H, viewBox: `0 0 ${W} ${H}` });
  svg.innerHTML = `<defs>
    <linearGradient id="g-sky" x1="0" y1="64" x2="0" y2="698" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="#0d1735"/><stop offset="1" stop-color="#24408a"/></linearGradient>
    <linearGradient id="g-pier" x1="0" y1="272" x2="0" y2="698" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="#ffffff"/><stop offset="1" stop-color="#e3eeff"/></linearGradient>
    <linearGradient id="g-water" x1="0" y1="662" x2="0" y2="960" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="#22a6e8"/><stop offset="1" stop-color="#0d4590"/></linearGradient>
    <linearGradient id="g-depth" x1="0" y1="662" x2="0" y2="960" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="#ffffff" stop-opacity=".42"/><stop offset="1" stop-color="#ffffff" stop-opacity=".04"/></linearGradient>
    <linearGradient id="g-hull" x1="0" y1="-16" x2="0" y2="40" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="#ffffff"/><stop offset="1" stop-color="#d2e2ff"/></linearGradient>
    <radialGradient id="g-glow"><stop offset="0" stop-color="#fff4cf" stop-opacity=".35"/><stop offset="1" stop-color="#fff4cf" stop-opacity="0"/></radialGradient>
    <mask id="m-moon"><circle r="46" fill="#fff"/><circle cx="22" cy="-16" r="40" fill="#000"/></mask>
    <g id="rings" stroke="#ffffff" stroke-width="5"><circle r="56" fill="#000000"/><circle r="40.3" fill="none"/><circle r="24.6" fill="none"/><circle r="9" fill="none"/></g>
    <pattern id="p-seig" x="64" y="662" width="112" height="56" patternUnits="userSpaceOnUse">
      <use href="#rings" x="56" y="-28"/><use href="#rings" x="0" y="0"/><use href="#rings" x="112" y="0"/><use href="#rings" x="56" y="28"/><use href="#rings" x="0" y="56"/><use href="#rings" x="112" y="56"/><use href="#rings" x="56" y="84"/>
    </pattern>
    <mask id="m-waves" maskUnits="userSpaceOnUse" x="-3000" y="560" width="8000" height="4000"><rect x="-3000" y="560" width="8000" height="4000" fill="url(#p-seig)"/></mask>
    <clipPath id="c-frame"><rect id="frame-rect"/></clipPath>
    <clipPath id="c-below"><path id="below-path"/></clipPath>
    <clipPath id="c-above"><path id="above-path"/></clipPath>
  </defs>`;
  const frameRect = svg.querySelector("#frame-rect");
  const belowPath = svg.querySelector("#below-path");
  const abovePath = svg.querySelector("#above-path");
  const pattern = svg.querySelector("#p-seig");

  const cam = sv(svg, "g");
  const framed = sv(cam, "g", { "clip-path": "url(#c-frame)" });
  sv(framed, "rect", { x: -6000, y: -6000, width: 13000, height: 13000, fill: "url(#g-sky)" });

  const moon = sv(framed, "g");
  moon.innerHTML = '<circle r="150" fill="url(#g-glow)"/><circle r="46" fill="#fff4cf" mask="url(#m-moon)"/>';

  const starsG = sv(framed, "g");
  const stars = [];
  for (let i = 0; i < 90; i++) {
    const big = i % 9 === 0;
    const e = big
      ? sv(starsG, "path", { d: STAR_PATH, fill: "#ffffff" })
      : sv(starsG, "circle", { r: (1.5 + rnd(i + 7) * 2.3).toFixed(2), fill: "#ffffff" });
    stars.push({
      e,
      big,
      x: -1000 + rnd(i) * 3000,
      y: -760 + rnd(i + 99) * 1330,
      w: 1.1 + rnd(i + 3) * 2.4,
      p: rnd(i + 5) * 6.28,
    });
  }

  const pierWrap = sv(framed, "g");
  const pier = sv(pierWrap, "g", { fill: "url(#g-pier)" });
  sv(pier, "rect", { x: 288, y: 272, width: 104, height: 688, rx: 52 });
  sv(pier, "rect", { x: 632, y: 272, width: 104, height: 688, rx: 52 });
  const bar = sv(pier, "rect", { x: 340, y: 500, width: 344, height: 88 });

  const water = sv(framed, "path", { fill: "url(#g-water)" });
  const below = sv(framed, "g", { "clip-path": "url(#c-below)" });
  sv(below, "rect", {
    x: -3000,
    y: 560,
    width: 8000,
    height: 4000,
    fill: "#ffffff",
    "fill-opacity": 0.07,
    mask: "url(#m-waves)",
  });
  const surf = sv(below, "path", { fill: "none", stroke: "#b5ecff", "stroke-opacity": 0.7, "stroke-width": 14 });
  const depth = sv(below, "g", { fill: "url(#g-depth)" });
  sv(depth, "rect", { x: 288, y: 640, width: 104, height: 320 });
  sv(depth, "rect", { x: 632, y: 640, width: 104, height: 320 });

  const boatsG = sv(framed, "g", { "clip-path": "url(#c-above)" });
  const splashG = sv(framed, "g");
  const rim = sv(cam, "rect", {
    x: 64.5,
    y: 64.5,
    width: 895,
    height: 895,
    rx: 207.5,
    fill: "none",
    stroke: "#ffffff",
    "stroke-opacity": 0.1,
  });

  const surfY = (x, phi, A) => 680 - A * Math.cos((2 * Math.PI * (x - 64 - phi)) / 448);
  const slope = (x, phi, A) => A * ((2 * Math.PI) / 448) * Math.sin((2 * Math.PI * (x - 64 - phi)) / 448);

  const BOATS = [
    { name: "prod-api-tokyo", tag: "#e0654f", dir: 1, seed: 1, x: 28 },
    { name: "db-osaka-01", tag: "#8c66c9", dir: -1, seed: 2, x: 996 },
  ];
  const boats = BOATS.map((b) => {
    const g = sv(boatsG, "g");
    g.innerHTML = `<ellipse cx="0" cy="12" rx="108" ry="10" fill="#ffffff" fill-opacity=".22"/>
      <line x1="0" y1="-60" x2="0" y2="-124" stroke="#e3eeff" stroke-width="5" stroke-linecap="round"/>
      <g class="flag"><rect y="-147" height="46" rx="23" fill="#ffffff"/><circle cy="-124" r="6.5" fill="${b.tag}"/><text y="-116" font-family="Cascadia Mono, Consolas, monospace" font-size="23" font-weight="600" fill="#0f1d3d">${b.name}</text></g>
      <rect x="-40" y="-64" width="80" height="54" rx="20" fill="#22a6e8"/>
      <rect x="-40" y="-64" width="80" height="54" rx="20" fill="none" stroke="#ffffff" stroke-opacity=".55" stroke-width="4"/>
      <circle class="glow" cx="0" cy="-37" r="17" fill="#5ee08a" fill-opacity=".3"/>
      <circle cx="0" cy="-37" r="9" fill="#5ee08a"/>
      <path d="M-98 -16H98C94 18 68 38 34 40H-34C-68 38 -94 18 -98 -16Z" fill="url(#g-hull)"/>
      <path d="M-100 -16H100" stroke="#ffffff" stroke-width="8" stroke-linecap="round"/>
      <ellipse cx="-47" cy="13" rx="11" ry="6" fill="#ff8fb1" fill-opacity=".6"/>
      <ellipse cx="47" cy="13" rx="11" ry="6" fill="#ff8fb1" fill-opacity=".6"/>
      <g class="eyes"><ellipse cx="-25" cy="4" rx="6.5" ry="8" fill="#0d1735"/><ellipse cx="25" cy="4" rx="6.5" ry="8" fill="#0d1735"/><circle cx="-22.5" cy="0.5" r="2.4" fill="#fff"/><circle cx="27.5" cy="0.5" r="2.4" fill="#fff"/></g>
      <path d="M-8 14Q0 21 8 14" fill="none" stroke="#0d1735" stroke-width="3.6" stroke-linecap="round"/>`;
    return { ...b, g, eyes: g.querySelector(".eyes"), glow: g.querySelector(".glow"), flag: g.querySelector(".flag") };
  });
  onMeasure(() => {
    for (const b of boats) {
      const label = b.flag.querySelector("text");
      const w = label.getComputedTextLength() + 54;
      const x0 = b.dir > 0 ? 8 : -8 - w;
      b.flag.querySelector("rect").setAttribute("x", x0);
      b.flag.querySelector("rect").setAttribute("width", w);
      b.flag.querySelector("circle").setAttribute("cx", x0 + 21);
      label.setAttribute("x", x0 + 36);
    }
  });

  function blink(t, seed) {
    const period = 2.6 + seed * 0.45;
    const m = (t + seed * 0.9) % period;
    return m < 0.16 ? Math.max(0.1, Math.abs(1 - m / 0.08)) : 1;
  }

  const splashes = [];
  function splash(t0, x, size, n = 8) {
    const g = sv(splashG, "g");
    const drops = [];
    for (let i = 0; i < n; i++)
      drops.push(sv(g, "circle", { r: ((3 + rnd(t0 * 10 + i) * 4.5) * size).toFixed(2), fill: "#e8f7ff" }));
    const rings = [0, 1].map(() => sv(g, "ellipse", { fill: "none", stroke: "#ffffff", "stroke-width": 4 }));
    splashes.push({ t0, x, size, g, drops, rings, seed: t0 * 10 });
  }
  splash(1, 340, 0.86);
  splash(1, 684, 0.86);
  cue(0, "waves", { gain: -8, dur: 4 });
  cue(1, "splash", { gain: -8 });
  cue(1.5, "clack", { gain: -10 });
  cue(2.25, "whoosh", { gain: -8, dur: 0.8 });
  cue(3, "chime", { gain: -10, pitch: -7 });

  onFrame((t) => {
    const intro = t < 3.5;
    if (!shown(L.sea, intro || t >= 55.5)) {
      shown(shadow, false);
      return;
    }
    const close = move(t, 2.25, 0.75);
    const e = intro ? close : 0;
    const s = intro ? lerp(1.2, 0.38, e) : 1.08;
    const cy = intro ? 512 : 390;
    const f = intro ? lerpRect(SEA_START, ICON_BOX, e) : SEA_ALL;
    L.sea.style.opacity = intro ? 1 - move(t, 3, 0.3) : move(t, 55.5);
    cam.setAttribute("transform", `translate(960 540) scale(${s}) translate(-512 ${-cy})`);
    frameRect.setAttribute("x", n2(f.x));
    frameRect.setAttribute("y", n2(f.y));
    frameRect.setAttribute("width", n2(f.w));
    frameRect.setAttribute("height", n2(f.h));
    frameRect.setAttribute("rx", n2(Math.max(0, f.r)));
    rim.setAttribute("stroke-opacity", (0.1 * clamp((e - 0.85) / 0.15)).toFixed(3));

    if (shown(shadow, intro && e > 0)) {
      const size = f.w * s;
      shadow.style.cssText = `left:${960 - size / 2}px;top:${540 - (f.h * s) / 2}px;width:${size}px;height:${f.h * s}px;border-radius:${f.r * s}px;opacity:${e * (1 - move(t, 3, 0.3))}`;
    }
    const phi = intro ? 40 * (3 - t) * (1 - e) : -34 * (t - 56);
    const A = intro ? 24 - 6 * e : 21;
    pattern.setAttribute("patternTransform", `translate(${n2(phi % 448)} 0)`);
    let top = "";
    let above = "";
    const back = [];
    for (let x = -1000; x <= 2100; x += 8) {
      const y = surfY(x, phi, A);
      top += `${x === -1000 ? "M" : "L"}${x} ${n2(y)}`;
      back.push(`L${x} ${n2(y + 26)}`);
    }
    const seaD = `${top}L2100 6000L-1000 6000Z`;
    water.setAttribute("d", seaD);
    belowPath.setAttribute("d", seaD);
    surf.setAttribute("d", top);
    above = `M-1000 -6000L2100 -6000${back.reverse().join("")}Z`;
    abovePath.setAttribute("d", above);

    shown(depth, intro);
    if (shown(pierWrap, intro)) {
      const rise = (1 - spring(t - 0.96, 1.65, 0.8)) * 480;
      pier.setAttribute("transform", `translate(0 ${n2(rise)})`);
      depth.setAttribute("transform", `translate(0 ${n2(rise)})`);
      const k = move(t, 1.35, 0.32);
      bar.setAttribute("transform", `translate(512 0) scale(${k} 1) translate(-512 0)`);
    }

    const starFade = 1 - e;
    starsG.setAttribute("opacity", starFade.toFixed(3));
    for (const s of stars) {
      const tw = 0.3 + 0.7 * (0.5 + 0.5 * Math.sin(t * s.w + s.p));
      if (s.big)
        s.e.setAttribute("transform", `translate(${n2(s.x)} ${n2(s.y)}) scale(${(0.35 + 0.45 * tw).toFixed(3)})`);
      else {
        s.e.setAttribute("cx", n2(s.x));
        s.e.setAttribute("cy", n2(s.y));
      }
      s.e.setAttribute("opacity", tw.toFixed(3));
    }
    const moonO = 1 - e;
    if (shown(moon, moonO > 0)) {
      moon.setAttribute("transform", `translate(1150 ${n2(170 + Math.sin(t * 0.8) * 6)}) rotate(-18)`);
      moon.setAttribute("opacity", moonO.toFixed(3));
    }

    for (const b of boats) {
      const x = b.x + b.dir * (intro ? -65 + 68 * move(t, 0, 2.3) : -149 + 82 * move(t, 55.5, 3));
      const y = surfY(x, phi, A) - 4 + Math.sin(t * 2.1 + b.seed) * 4;
      const open = blink(t, b.seed);
      const tilt = Math.atan(slope(x, phi, A)) * 22 + Math.sin(t * 1.6 + b.seed * 2) * 2;
      b.g.setAttribute("opacity", intro ? 1 - move(t, 2.12, 0.38) : 1);
      b.g.setAttribute("transform", `translate(${n2(x)} ${n2(y)}) rotate(${n2(tilt)})`);
      b.eyes.setAttribute("transform", `translate(0 4) scale(1 ${open.toFixed(3)}) translate(0 -4)`);
      b.glow.setAttribute("fill-opacity", (0.18 + 0.2 * (0.5 + 0.5 * Math.sin(t * 3 + b.seed))).toFixed(3));
    }

    for (const s of splashes) {
      const dt = t - s.t0;
      if (!shown(s.g, dt >= 0 && dt < 1.4 && t < 20)) continue;
      const y0 = surfY(s.x, phi, A);
      s.drops.forEach((d, i) => {
        const ang = -Math.PI / 2 + (rnd(s.seed + i * 3) - 0.5) * 1.9;
        const sp = (230 + rnd(s.seed + i * 5) * 280) * s.size;
        const py = y0 - 6 + Math.sin(ang) * sp * dt + 550 * dt * dt;
        d.setAttribute("cx", n2(s.x + Math.cos(ang) * sp * dt));
        d.setAttribute("cy", n2(py));
        d.setAttribute("opacity", (py < y0 + 4 ? clamp(1 - dt / 1.1) : 0).toFixed(3));
      });
      s.rings.forEach((r, k) => {
        const dk = dt - k * 0.18;
        const rx = (30 + 150 * ease.out(clamp(dk / 1.1))) * s.size;
        r.setAttribute("cx", n2(s.x));
        r.setAttribute("cy", n2(y0 + 4));
        r.setAttribute("rx", n2(rx));
        r.setAttribute("ry", n2(rx * 0.17));
        r.setAttribute("stroke-opacity", (dk > 0 ? (1 - clamp(dk / 1.1)) * 0.55 : 0).toFixed(3));
      });
    }
  });
}

// A close-up is cropped from a full window. Rasterize type at the closer scale, then pull back.
const Z = 3;
const HOST = "prod-api-tokyo";
const RUNS = [27.5, 30, 35.5, 38.5];
const SNAP_CSS = `
  html { zoom: ${Z} }
  *, *::before, *::after { transition: none !important; animation: none !important; caret-color: transparent !important }
  ::-webkit-scrollbar { display: none }
  .shell { position: absolute; inset: 14px 0 0 18px; font: 13px/19px "Cascadia Mono", Consolas, monospace;
    color: #d5d8de; white-space: pre; pointer-events: none }
  .shell .user { color: #8bd49c }
  .shell .path { color: #7ab7ff }
  .shell .cursor { background: #d5d8de }
  .shell .bad { color: #ff9089; background: #481f24 }
  .shell .good { color: #8bd49c; background: #153528 }
`;

const one = (root, part) => root.querySelector(`[class*="_${part}_"]`);
const all = (root, part) => [...root.querySelectorAll(`[class*="_${part}_"]`)];
const rect = (e) => {
  const r = e.getBoundingClientRect();
  return { x: r.x / Z, y: r.y / Z, w: r.width / Z, h: r.height / Z };
};
const center = (e, dx = 0.5) => {
  const r = rect(e);
  return { x: r.x + r.w * dx, y: r.y + r.h / 2 };
};

const win = el(L.app, "win");
async function snapshot(name) {
  const url = `out/snapshots/${LANG}/${name}.html`;
  const res = await fetch(url);
  if (!res.ok) throw new Error(`Missing ${url}. Run capture.py with pnpm dev first.`);
  const html = await res.text();
  const f = el(win, "snap", "", "iframe");
  const ai = name.startsWith("ai-") || name === "prompt";
  const w = ai ? 1400 : 1240;
  const h = ["dash", "sync", "deployed"].includes(name) ? 840 : 660;
  f.width = w * Z;
  f.height = h * Z;
  const loaded = new Promise((resolve) => (f.onload = resolve));
  f.srcdoc = html.replace("</head>", () => `<style>${SNAP_CSS}</style></head>`);
  await loaded;
  const doc = f.contentDocument;
  for (const e of doc.querySelectorAll("[data-value]")) e.value = e.dataset.value;
  void doc.body.offsetHeight;
  await doc.fonts.ready;
  for (const e of doc.querySelectorAll("[data-scroll]")) {
    const [x, y] = e.dataset.scroll.split(",").map(Number);
    e.scrollLeft = x;
    e.scrollTop = y;
  }
  const term = one(doc, "term");
  const shell = term && el(term, "shell");
  return { name, f, doc, shell, w, h };
}

// xterm paints into a canvas. Only the terminal text has to be set again after serialization.
const prompt = (path) => `<span class="user">deploy@${HOST}</span>:<span class="path">${path}</span>$ `;
const CURL = "curl -sI http://localhost/v1/hosts";
const COMMANDS = [
  [9, 0.8, "cd /srv/api"],
  [17.5, 1.25, CURL],
  [39, 0.75, CURL],
];
function keys(start, duration, value) {
  [...value].forEach((_, i) => cue(start + (i * duration) / value.length, "key", { gain: -14, pitch: 4 * rnd(i) - 2 }));
}
function typing(t, start, duration, value) {
  return value.slice(0, Math.ceil(prog(t, start, duration) * value.length));
}
for (const cmd of COMMANDS) keys(...cmd);

function terminal(shell, t) {
  const lines = ["Last login: Thu Oct  8 09:41:12 2026 from 10.0.0.4"];
  lines.push(prompt("~") + typing(t, ...COMMANDS[0]));
  if (t >= 10) lines.push(prompt("/srv/api") + typing(t, ...COMMANDS[1]));
  if (t >= 19) {
    lines.push(
      '<span class="bad">HTTP/1.1 502 Bad Gateway</span>',
      "Server: nginx/1.24.0 (Ubuntu)",
      "Content-Type: text/html",
    );
    lines.push(prompt("/srv/api") + typing(t, ...COMMANDS[2]));
  }
  if (t >= 40) {
    lines.push(
      '<span class="good">HTTP/1.1 200 OK</span>',
      "Server: nginx/1.24.0 (Ubuntu)",
      "Content-Type: application/json",
    );
    lines.push(prompt("/srv/api"));
  }
  const html = lines.join("\n") + '<span class="cursor"> </span>';
  if (shell.innerHTML !== html) shell.innerHTML = html;
}

// Camera positions in app pixels. The same transform places the pointer and the click rings.
function view(x, y, w, h, zoom, cx = 960, cy = 601) {
  return { x, y, w, h, zoom, cx, cy };
}
function interpolate(a, b, k) {
  // Interpolate the frame in screen pixels. Interpolating both crop size and zoom independently
  // would let the product of the two overshoot the screen in the middle of a push.
  const z = lerp(a.zoom, b.zoom, k);
  const mix = (key) => lerp(a[key] * a.zoom, b[key] * b.zoom, k) / z;
  return view(mix("x"), mix("y"), mix("w"), mix("h"), z, lerp(a.cx, b.cx, k), lerp(a.cy, b.cy, k));
}
function project(v, point) {
  return { x: v.cx + (point.x - v.x - v.w / 2) * v.zoom, y: v.cy + (point.y - v.y - v.h / 2) * v.zoom };
}

async function loadApp() {
  const snaps = {};
  const names = [
    "hosts",
    "filtered",
    "term",
    "sftp",
    "drag",
    "moved",
    "folder",
    "tooltip",
    "ai-empty",
    "prompt",
    "ai-0",
    "ai-1",
    "ai-2",
    "ai-3",
    "ai-done",
    "dash",
    "sync",
    "deployed",
  ];
  for (const name of names) snaps[name] = await snapshot(name);
  const { hosts, filtered, term, sftp, drag, moved, folder, tooltip, prompt, dash, sync, deployed } = snaps;
  const session = term.doc.querySelector('[role="tab"][aria-selected="true"]');
  const search = one(filtered.doc, "searchWrap").querySelector("input");
  const queryText = search.value;
  const host = all(one(filtered.doc, "rows"), "name").find((e) => e.textContent === HOST);
  const selected = one(filtered.doc, "rowSel");
  const activeClass = [...selected.classList].find((name) => name.startsWith("_rowSel_"));
  const picked = host.closest('[class*="_row_"]');
  const readme = drag.doc.querySelector("[data-dragging]");
  const target = drag.doc.querySelector("[data-drop-target]");
  const ghost = drag.doc.querySelector("[data-stack]");
  const file = center(readme, 0.19);
  const drop = center(target, 0.17);
  const folderPanel = rect(one(sftp.doc, "panel"));
  const tip = tooltip.doc.querySelector('[role="tooltip"]');
  const composer = one(prompt.doc, "composer");
  const input = composer.querySelector("textarea");
  const question = input.value;
  const send = [...composer.querySelectorAll("button")].at(-1);
  const cards = all(dash.doc, "card");
  const meters = cards.flatMap((card) => all(card, "meterFill"));
  const methods = all(sync.doc, "option");
  const checks = all(deployed.doc, "stepRow");
  const done = snaps["ai-done"];

  const table = done.doc.querySelector("table");
  const panel = rect(one(done.doc, "panel"));
  const approvals = RUNS.map((run, i) => {
    const snap = snaps[`ai-${i}`];
    const button = [...snap.doc.querySelectorAll("button")].find((b) => b.textContent.trim() === C.run);
    if (!button) throw new Error(`No ${C.run} button in ${snap.name}`);
    const card = button.closest('[class*="_tool_"]');
    const reply = card.previousElementSibling;
    const y = rect(reply).y - 10;
    const h = rect(card).y + rect(card).h + (i === 0 ? 7 : 12) - y;
    return { snap, button, card, reply, run, camera: view(panel.x, y, panel.w, h, Math.min(3.45, 855 / h)) };
  });
  const full = view(0, 0, term.w, term.h, 1.32);
  const query = view(650, 0, 590, 139, 3);
  const results = view(201, 186, 570, 180, 3.1);
  const connected = view(0, 0, 660, 272, 2.65);
  const files = view(folderPanel.x, file.y - 300, folderPanel.w, 360, 2.65, 1280, 540);
  const destination = { ...files, y: folderPanel.y, h: 334 };
  const shell = view(201, 82, 573, 237, 3.08);
  const tools = view(736, 0, 504, 112, 3.48);
  const wide = view(0, 0, done.w, done.h, 1.26);
  const ask = view(panel.x, rect(composer).y - 16, panel.w, 100, 3.85);
  const answer = view(panel.x, rect(table).y - 39, panel.w, rect(table).h + 47, 3.7);
  const dashboard = view(201, 45, 1039, 598, 1.45);
  const api = rect(cards[1]);
  const db = rect(cards[2]);
  const usage = view(api.x - 6, api.y - 6, db.x + db.w - api.x + 12, api.h + 12, 2.65);
  const method = rect(methods[0]);
  const server = rect(methods[2]);
  const options = view(method.x - 18, method.y - 8, method.w + 36, server.y + server.h - method.y + 16, 2.92, 960, 644);
  const steps = rect(one(deployed.doc, "stepList"));
  const deployedView = view(steps.x - 20, steps.y - 49, steps.w + 40, steps.h + 63, 2.9, 960, 644);

  const c = cursor;
  const aim = (t, v, point, d = 0.5) => {
    const p = project(v, point);
    if (d) c.to(t, p.x, p.y, d);
    else c.at(t, p.x, p.y);
  };
  c.show(4, 5.6);
  c.at(4, 1510, 845);
  aim(4.45, query, center(search, 0.3));
  c.click(5);
  keys(5, 0.75, queryText);
  c.show(6.5, 7.7);
  c.at(6.5, 1250, 725);
  aim(6.65, results, center(host, 0.75), 0.65);
  c.click(7.5);
  c.click(7.67);
  c.show(10.5, 11.65);
  c.at(10.5, 1130, 735);
  aim(10.85, full, center(one(term.doc, "sftp")));
  c.click(11.5);
  c.show(12.6, 16);
  c.at(12.6, 1100, 550);
  aim(12.7, files, file);
  c.click(13.5, false);
  aim(13.5, destination, drop, 1.25);
  c.click(15, false);
  c.click(15.67);
  c.click(15.84);
  c.show(20.25, 21.2);
  c.at(20.25, 938, 815);
  aim(20.35, tools, center(one(tooltip.doc, "aiButton")), 0.55);
  c.click(21.375, true, 0.125);
  keys(23, 1.125, question);
  c.show(24, 24.7);
  c.at(24, 1320, 805);
  aim(24.125, ask, center(send));
  c.click(24.75);
  for (const { button, camera, run } of approvals) {
    const p = project(camera, center(button));
    c.show(run - 0.875, run - 0.25);
    c.at(run - 0.875, p.x - 115, p.y + 95);
    c.to(run - 0.75, p.x, p.y);
    c.click(run - 0.125, true, 0.125);
  }

  // Natural points to cut between views: the filtered results, a click, or a reply.
  const shots = [
    [3, hosts, full],
    [4, hosts, query, 0.8],
    [5, filtered, query],
    [6, filtered, results, 0.5],
    [8, term, connected],
    [10.5, term, full, 0.75],
    [11.5, sftp, full],
    [12, sftp, files, 0.65],
    [13.5, drag, destination, 1.25],
    [15, moved, destination],
    [16, folder, destination],
    [17, term, shell],
    [20, term, tools, 0.75],
    [21, tooltip, tools],
    [21.5, snaps["ai-empty"], wide],
    [22.5, snaps["ai-empty"], ask, 0.5],
    [23, prompt, ask],
    ...approvals.map(({ snap, camera }, i) => [i ? RUNS[i - 1] : 25, snap, camera]),
    [38.5, done, shell],
    [41, done, answer],
    [44, dash, dashboard],
    [45, dash, usage, 0.85],
    [49, sync, options],
    [52.5, deployed, deployedView],
  ];
  const icon = el(win, "win-icon", `<img src="${ICON_SRC}" alt="">`);
  onFrame((t) => {
    if (!shown(L.app, t >= 3 && t < 56)) return;
    const i = shots.findLastIndex(([start]) => t >= start);
    const [start, snap, to, duration] = shots[i];
    const v = duration ? interpolate(shots[i - 1][2], to, move(t, start, duration)) : to;
    const z = v.zoom;
    const frame = { x: v.cx - (v.w * z) / 2, y: v.cy - (v.h * z) / 2, w: v.w * z, h: v.h * z, r: 24 };
    const enter = move(t, 3, 0.6);
    const exit = move(t, 55.5);
    const a = ICON_BOX.w * 0.38;
    const r = lerpRect({ x: 960 - a / 2, y: 540 - a / 2, w: a, h: a, r: ICON_BOX.r * 0.38 }, frame, enter);
    win.style.cssText = `left:${r.x}px;top:${r.y}px;width:${r.w}px;height:${r.h}px;border-radius:${r.r}px;opacity:${1 - exit};transform:translateY(${exit * 90}px)`;
    if (shown(icon, t < 3.35)) icon.style.opacity = 1 - move(t, 3, 0.35);
    for (const other of Object.values(snaps)) shown(other.f, other === snap);
    snap.f.style.transform = `translate(${frame.x - r.x - v.x * z}px,${frame.y - r.y - v.y * z}px) scale(${z / Z})`;
    if (snap.shell) terminal(snap.shell, t);
    if (snap === filtered) {
      search.value = typing(t, 5, 0.75, queryText);
      selected.classList.toggle(activeClass, t < 7.5);
      picked.classList.toggle(activeClass, t >= 7.5);
    }
    if (snap === term) {
      const show = move(t, 8, 0.45);
      session.style.opacity = show;
      session.style.transform = `translateX(${(show - 1) * 30}px)`;
    }
    if (snap === sftp) one(sftp.doc, "panel").style.transform = `translateX(${(1 - move(t, 11.5)) * 100}%)`;
    if (snap === drag) {
      const p = c.pos(t);
      const x = v.x + v.w / 2 + (p.x - v.cx) / z;
      const y = v.y + v.h / 2 + (p.y - v.cy) / z;
      ghost.style.transform = `translate(${x + 14}px, ${y + 14}px)`;
      target.toggleAttribute("data-drop-target", Math.abs(y - drop.y) < 20);
    }
    if (snap === tooltip) tip.style.opacity = move(t, 21, 0.15);
    if (snap === prompt) input.value = typing(t, 23, 1.125, question);
    if (snap === dash) {
      meters.forEach((e, k) => {
        const scale = move(t, 44.5 + (k % 3) * 0.125, 1.25);
        e.parentElement.style.transformOrigin = "left";
        e.parentElement.style.scale = `${scale} 1`;
      });
    }
    if (snap === deployed) {
      checks.forEach((e, k) => (e.style.opacity = 0.24 + 0.76 * move(t, 52.5 + k * 0.25, 0.25)));
    }
    for (const a of approvals) {
      if (a.snap !== snap) continue;
      const open = move(t, start, 0.32);
      a.card.style.opacity = open;
      a.card.style.transform = `translateY(${12 * (1 - open)}px)`;
      a.button.style.transform = `scale(${1 - 0.1 * bump(t, a.run - 0.2, 0.2)})`;
      if (snap === snaps["ai-2"]) {
        const ports = a.reply.querySelectorAll("code");
        ports[0].style.background = `rgba(240,113,120,${0.32 * bump(t, 30.5, 1.5)})`;
        ports[2].style.background = `rgba(139,212,156,${0.32 * bump(t, 31.5, 1.5)})`;
      }
    }
    if (snap === done) {
      for (const row of table.rows) row.style.opacity = move(t, 41 + row.rowIndex * 0.125, 0.25);
    }
  });
}

for (const t of [3, 4, 6, 8, 11.5, 12, 17, 20, 21.5, 22.5, 38.5, 41, 44, 45, 49, 52.5, 55.5])
  cue(t, "swish", { gain: -14 });
cue(8, "pop", { gain: -8, pan: -0.6 });
cue(13.5, "lift", { gain: -6, pan: 0.3 });
cue(15, "drop", { gain: -6, pan: 0.3 });
cue(19, "boop", { gain: -7 });
cue(24.75, "send", { gain: -6 });
RUNS.forEach((t, i) => cue(t + 0.125, "tick", { gain: -7, pitch: [0, 2, 5, 7][i] }));
cue(40, "success", { gain: -6 });
cue(45.5, "tick", { gain: -8 });
cue(49.5, "lock", { gain: -6 });
for (let i = 0; i < 8; i++) cue(52.5 + i * 0.25, "tick", { pitch: [-7, -5, -3, 0, 2, 5, 7, 12][i], gain: -10 });
cue(55.5, "waves", { gain: -8, dur: 6.5 });
cue(56, "chime", { gain: -6, pitch: -7 });

{
  const brand = el(L.end, "brand", `<img src="${ICON_SRC}" alt="">Hatoba`);
  const tag = el(L.end, "tagline", C.tagline);
  const meta = el(L.end, "meta", `<i class="ph-fill ph-github-logo"></i>${C.openSource}<span>hatoba.fog.moe</span>`);
  onFrame((t) => {
    reveal(brand, t, 55.875);
    reveal(tag, t, 56.125);
    reveal(meta, t, 56.375);
  });
  twinkle(56.25, 630, 138);
  twinkle(58, 465, 332, 0.75);
  twinkle(60, 1390, 228, 0.9);
}

function seek(realT) {
  const t = realT * RATE;
  for (const fn of frameFns) fn(t);
}

async function init() {
  await Promise.all(
    [
      '700 100px "Archivo Variable"',
      '20px "Phosphor-Fill"',
      '20px "Cascadia Mono"',
      '20px "Segoe UI Variable Text"',
      '700 20px "Microsoft YaHei UI"',
    ].map((f) => document.fonts.load(f).catch(() => null)),
  );
  await document.fonts.ready;
  await Promise.all(
    [...stage.querySelectorAll("img")].map((img) =>
      img.complete ? null : new Promise((r) => (img.onload = img.onerror = r)),
    ),
  );
  for (const fn of measures) fn();
  await loadApp();
  seek(0);
  window.PROMO = {
    ready: true,
    duration: END / RATE,
    cues: CUES.map((c) => ({ ...c, t: c.t / RATE, ...(c.dur && { dur: c.dur / RATE }) })).sort((a, b) => a.t - b.t),
    seek,
  };
  if (!RENDER) controls();
}

function controls() {
  const bar = document.getElementById("controls");
  const play = document.getElementById("play");
  const scrub = document.getElementById("scrub");
  const clock = document.getElementById("clock");
  const lang = document.getElementById("lang");
  bar.hidden = false;
  const fit = () => {
    const s = Math.min(innerWidth / W, (innerHeight - 52) / H);
    stage.style.transform = `scale(${s})`;
    stage.style.left = `${(innerWidth - W * s) / 2}px`;
    stage.style.top = `${(innerHeight - 52 - H * s) / 2}px`;
  };
  addEventListener("resize", fit);
  fit();
  const dur = window.PROMO.duration;
  scrub.max = dur;
  let t = Number(Q.get("t")) || 0;
  let playing = false;
  let last = 0;
  const show = () => {
    seek(t);
    scrub.value = t;
    clock.textContent = t.toFixed(2);
  };
  const loop = (now) => {
    if (!playing) return;
    t = Math.min(dur, t + (now - last) / 1000);
    last = now;
    if (t >= dur) toggle();
    show();
    requestAnimationFrame(loop);
  };
  const toggle = () => {
    playing = !playing;
    play.textContent = playing ? "Pause" : "Play";
    if (playing) {
      if (t >= dur) t = 0;
      last = performance.now();
      requestAnimationFrame(loop);
    }
  };
  play.onclick = toggle;
  scrub.oninput = () => {
    t = Number(scrub.value);
    show();
  };
  addEventListener("keydown", (e) => {
    if (e.key === " ") toggle();
    else if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
      t = clamp(t + (e.key === "ArrowRight" ? 1 : -1) * (e.shiftKey ? 1 : 1 / 60), 0, dur);
      show();
    } else return;
    e.preventDefault();
  });
  lang.textContent = LANG === "zh" ? "English" : "中文";
  lang.onclick = (e) => {
    e.preventDefault();
    const q = new URLSearchParams(location.search);
    q.set("lang", LANG === "zh" ? "en" : "zh");
    q.set("t", t.toFixed(2));
    location.search = q.toString();
  };
  show();
  if (Q.has("play")) toggle();
}

// render.py waits for PROMO.ready, or stops on PROMO.error.
init().catch((e) => {
  window.PROMO = { error: e.message };
  console.error(e);
});
