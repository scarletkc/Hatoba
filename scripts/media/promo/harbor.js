"use strict";
/*
 * The scenery behind the promo film, drawn on canvases: the harbor that goes from sunrise to dusk while
 * the app is on screen, and the fireworks over the end card. Like everything in promo.js, which holds
 * the helpers used here and calls these, a frame depends on nothing but its time.
 */

const HORIZON = 838;

// The light at each time of day. A stretch without a change repeats its palette.
const DAWN = {
  top: "#8fb4f2",
  mid: "#dccdf0",
  low: "#ffd9c2",
  sea: "#7db2ea",
  deep: "#2a66b6",
  far: "#b9b6df",
  near: "#8b9fd6",
  sun: "#fff1cf",
  glow: "#ffb98a",
  mist: "#fff4ee",
  night: 0,
};
const DAY = {
  top: "#79c0f7",
  mid: "#b5e0fd",
  low: "#eaf8ff",
  sea: "#45b6ee",
  deep: "#1262b4",
  far: "#a5d0ee",
  near: "#6fb0de",
  sun: "#fffbe6",
  glow: "#fff0b8",
  mist: "#ffffff",
  night: 0,
};
const GOLD = {
  top: "#8fb7ee",
  mid: "#ffdcb4",
  low: "#ffbd84",
  sea: "#6fa6de",
  deep: "#2a5da8",
  far: "#e0aea6",
  near: "#a58bb4",
  sun: "#fff3c4",
  glow: "#ffb45e",
  mist: "#fff0dc",
  night: 0,
};
const DUSK = {
  top: "#1c2560",
  mid: "#6d4f9e",
  low: "#ff9d7c",
  sea: "#4b569f",
  deep: "#141d4a",
  far: "#8a5f9f",
  near: "#453f80",
  sun: "#ffe0a6",
  glow: "#ff7d5c",
  mist: "#e9a3b4",
  night: 1,
};
const LIGHT = [
  [8, DAWN],
  [13.7, DAWN],
  [16.6, DAY],
  [27.2, DAY],
  [29.4, GOLD],
  [40.6, GOLD],
  [42.3, DUSK],
  [50, DUSK],
];
// The sun crosses the strip of sky above the window, and rises and sets in the margins beside it.
const SUN = [
  [8, 330, 880],
  [13.7, 300, 690],
  [16.6, 176, 104],
  [27.2, 240, 84],
  [29.4, 1700, 84],
  [40.6, 1764, 112],
  [42.6, 1848, 700],
  [48.6, 1852, 866],
];

const rgb = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
const rgba = (c, a = 1) => `rgba(${c.map(Math.round).join(",")},${a.toFixed(3)})`;

/** The two keyframes around t, and how far between them it is. */
function between(keys, t) {
  const i = clamp(keys.findIndex((k) => k[0] > t) - 1, 0, keys.length - 2);
  const j = t >= keys[keys.length - 1][0] ? keys.length - 2 : i;
  return [keys[j], keys[j + 1], ease.sine(prog(t, keys[j][0], keys[j + 1][0] - keys[j][0]))];
}

function lightAt(t) {
  const [a, b, k] = between(LIGHT, t);
  const out = {};
  for (const name in a[1])
    out[name] =
      name === "night"
        ? lerp(a[1].night, b[1].night, k)
        : rgb(a[1][name]).map((v, i) => lerp(v, rgb(b[1][name])[i], k));
  return out;
}

function makeCanvas(parent, width = W, height = H) {
  const c = document.createElement("canvas");
  c.width = width;
  c.height = height;
  parent?.appendChild(c);
  return c;
}

/** One tile of the icon's seigaiha as white lines on nothing, at the given scale. */
function seigaihaTile(scale) {
  const c = makeCanvas(null, Math.round(112 * scale), Math.round(56 * scale));
  const g = c.getContext("2d");
  g.scale(c.width / 112, c.height / 56);
  g.lineWidth = 5;
  g.strokeStyle = "#fff";
  for (const [x, y] of [
    [56, -28],
    [0, 0],
    [112, 0],
    [56, 28],
    [0, 56],
    [112, 56],
    [56, 84],
  ]) {
    g.globalCompositeOperation = "destination-out";
    g.beginPath();
    g.arc(x, y, 56, 0, 7);
    g.fill();
    g.globalCompositeOperation = "source-over";
    for (const r of [56, 40.3, 24.6, 9]) {
      g.beginPath();
      g.arc(x, y, r, 0, 7);
      g.stroke();
    }
  }
  return c;
}

/** The harbor by daylight. Returns a function that draws it for time t. */
function makeHarbor(parent) {
  const g = makeCanvas(parent).getContext("2d");

  // Hills as sums of bumps: [center, half width, height].
  const FAR = [
    [120, 330, 92],
    [380, 260, 54],
    [1290, 300, 48],
    [1620, 340, 104],
    [1900, 260, 70],
  ];
  const NEAR = [
    [-40, 270, 112],
    [210, 170, 44],
    [1740, 190, 52],
    [1960, 260, 126],
  ];
  const hills = (list, color, haze) => {
    g.beginPath();
    g.moveTo(0, HORIZON + 6);
    for (let x = 0; x <= W; x += 8) {
      let y = 0;
      for (const [c, w, h] of list) y += h * Math.exp(-(((x - c) / w) ** 2) * 2.6);
      y += Math.sin(x * 0.031) * 2 + Math.sin(x * 0.073) * 1.2;
      g.lineTo(x, HORIZON + 4 - Math.max(0, y - 3));
    }
    g.lineTo(W, HORIZON + 6);
    const f = g.createLinearGradient(0, HORIZON - 120, 0, HORIZON);
    f.addColorStop(0, rgba(color));
    f.addColorStop(1, rgba(color.map((v, i) => lerp(v, haze[i], 0.55))));
    g.fillStyle = f;
    g.fill();
  };

  // Bands of mist with round ends, the way Japanese prints and gold screens draw them.
  const BANDS = [
    { x: 250, y: 236, s: 1.0, v: 3, o: 0.55 },
    { x: 1700, y: 300, s: 1.1, v: 2, o: 0.55 },
    { x: 60, y: 560, s: 1.25, v: 3, o: 0.6 },
    { x: 1840, y: 610, s: 1.2, v: 2, o: 0.6 },
  ];
  const PILLS = [
    [-150, 0, 250],
    [-60, -26, 210],
    [-230, 26, 330],
    [-40, 52, 230],
  ];
  const mist = (t, L) => {
    for (const b of BANDS) {
      const span = W + 700;
      const x = ((((b.x + b.v * t + 350) % span) + span) % span) - 350;
      const f = g.createLinearGradient(0, b.y - 40 * b.s, 0, b.y + 82 * b.s);
      f.addColorStop(0, rgba(L.mist, b.o));
      f.addColorStop(1, rgba(L.mist, b.o * 0.15));
      g.fillStyle = f;
      g.beginPath();
      for (const [px, py, w] of PILLS) g.roundRect(x + px * b.s, b.y + py * b.s, w * b.s, 27 * b.s, 13.5 * b.s);
      g.fill();
    }
  };

  const stars = Array.from({ length: 70 }, (_, i) => ({
    x: rnd(i + 2000) * W,
    y: rnd(i + 2100) ** 1.5 * 520,
    r: 0.9 + rnd(i + 2200) * 1.5,
    w: 1 + rnd(i + 2300) * 2.4,
    p: rnd(i + 2400) * 6.28,
  }));

  const WAVES = [
    { y: HORIZON + 2, a: 3, len: 210, v: 9, tile: 0.3, crest: 2.5, k: 0 },
    { y: 884, a: 8, len: 330, v: -17, tile: 0.55, crest: 4.5, k: 0.4 },
    { y: 966, a: 15, len: 448, v: 28, tile: 0.95, crest: 8, k: 1 },
  ].map((w) => ({ ...w, pattern: g.createPattern(seigaihaTile(w.tile), "repeat") }));
  const surface = (w, x, t) => w.y - w.a * Math.cos((2 * Math.PI * (x + w.v * t)) / w.len);

  const wave = (w, t, L) => {
    const line = new Path2D();
    for (let x = -10; x <= W + 10; x += 8) line.lineTo(x, surface(w, x, t));
    const body = new Path2D(line);
    body.lineTo(W + 10, H + 10);
    body.lineTo(-10, H + 10);
    body.closePath();
    const top = L.sea.map((v, i) => lerp(lerp(v, L.low[i], 0.32), v, w.k));
    const f = g.createLinearGradient(0, w.y - w.a, 0, w.y + 150);
    f.addColorStop(0, rgba(top));
    f.addColorStop(1, rgba(L.deep));
    g.fillStyle = f;
    g.fill(body);
    g.save();
    g.clip(body);
    g.translate((w.v * -t) % (112 * w.tile), w.y);
    g.globalAlpha = 0.13;
    g.fillStyle = w.pattern;
    g.fillRect(-200, -40, W + 400, 400);
    g.restore();
    g.strokeStyle = rgba(L.mist, 0.35 + 0.35 * w.k);
    g.lineWidth = w.crest;
    g.stroke(line);
  };

  const glitter = (t, L, sx, sy) => {
    g.fillStyle = rgba(L.sun);
    const low = clamp((sy - 60) / 700);
    for (let i = 0; i < 64; i++) {
      const d = rnd(i + 3000);
      const y = HORIZON + 6 + d * 190;
      const spread = 26 + d * 130;
      const x = sx + (rnd(i + 3100) - 0.5) * 2 * spread + Math.sin(t * 1.3 + i) * 6;
      const tw = Math.max(0, Math.sin(t * (1.6 + rnd(i + 3200) * 2.4) + i * 2.1));
      g.globalAlpha = tw * (0.22 + 0.5 * low);
      g.beginPath();
      g.roundRect(x - 8 - d * 22, y, 16 + d * 44, 2.5 + d * 3, 3);
      g.fill();
    }
    g.globalAlpha = 1;
  };

  const lighthouse = (t, L) => {
    const x = 1846;
    const y = HORIZON - 92;
    if (L.night > 0.01) {
      const sweep = Math.sin(t * 1.15);
      g.save();
      g.globalCompositeOperation = "screen";
      g.translate(x, y - 78);
      for (const side of [-1, 1]) {
        const len = 520 * Math.abs(sweep) * side * Math.sign(sweep || 1);
        const f = g.createLinearGradient(0, 0, len, 0);
        f.addColorStop(0, rgba([255, 240, 190], 0.55 * L.night));
        f.addColorStop(1, rgba([255, 240, 190], 0));
        g.fillStyle = f;
        g.beginPath();
        g.moveTo(0, -3);
        g.lineTo(len, -46);
        g.lineTo(len, 34);
        g.lineTo(0, 3);
        g.fill();
      }
      g.restore();
    }
    const f = g.createLinearGradient(x - 14, 0, x + 14, 0);
    const shade = L.near.map((v) => v * 0.8);
    f.addColorStop(0, rgba([255, 255, 255].map((v, i) => lerp(v, L.low[i], 0.25))));
    f.addColorStop(1, rgba(shade.map((v, i) => lerp(v, 255, 0.35))));
    g.fillStyle = f;
    g.beginPath();
    g.moveTo(x - 9, y - 68);
    g.lineTo(x + 9, y - 68);
    g.lineTo(x + 14, y + 26);
    g.lineTo(x - 14, y + 26);
    g.fill();
    g.fillStyle = rgba(shade);
    g.beginPath();
    g.roundRect(x - 13, y - 71, 26, 5, 2);
    g.roundRect(x - 9, y - 92, 18, 5, 2);
    g.fill();
    g.beginPath();
    g.arc(x, y - 91, 8, Math.PI, 0);
    g.fill();
    g.fillStyle = rgba([255, 236, 170], 0.55 + 0.45 * L.night);
    g.fillRect(x - 6, y - 87, 12, 16);
  };

  const gulls = (t, alpha) => {
    if (alpha <= 0) return;
    g.strokeStyle = `rgba(255,255,255,${alpha.toFixed(3)})`;
    g.lineWidth = 3;
    g.lineCap = "round";
    for (let i = 0; i < 5; i++) {
      const x = ((t * (34 + i * 3) + rnd(i + 40) * 900 + i * 420) % 2200) - 140;
      const y = 60 + rnd(i + 50) * 170 + Math.sin(t * 0.9 + i) * 14;
      const s = 9 + rnd(i + 60) * 7;
      const flap = Math.sin(t * 6 + i * 1.9) * 0.45 + 0.35;
      g.beginPath();
      g.moveTo(x - s * 1.7, y - s * flap);
      g.quadraticCurveTo(x - s * 0.7, y - s * 0.75 * Math.abs(flap) - 3, x, y);
      g.quadraticCurveTo(x + s * 0.7, y - s * 0.75 * Math.abs(flap) - 3, x + s * 1.7, y - s * flap);
      g.stroke();
    }
  };

  function draw(t) {
    const L = lightAt(t);
    const [s0, s1, k] = between(SUN, t);
    const sx = lerp(s0[1], s1[1], k);
    const sy = lerp(s0[2], s1[2], k);

    const sky = g.createLinearGradient(0, 0, 0, HORIZON);
    sky.addColorStop(0, rgba(L.top));
    sky.addColorStop(0.55, rgba(L.mid));
    sky.addColorStop(1, rgba(L.low));
    g.fillStyle = sky;
    g.fillRect(0, 0, W, HORIZON + 10);
    if (L.night > 0) {
      g.fillStyle = "#fff";
      for (const s of stars) {
        g.globalAlpha = L.night * (0.35 + 0.65 * (0.5 + 0.5 * Math.sin(t * s.w + s.p))) * (1 - s.y / 620);
        g.beginPath();
        g.arc(s.x, s.y, s.r, 0, 7);
        g.fill();
      }
      g.globalAlpha = 1;
    }

    const halo = g.createRadialGradient(sx, sy, 0, sx, sy, 620);
    halo.addColorStop(0, rgba(L.glow, 0.85));
    halo.addColorStop(0.25, rgba(L.glow, 0.4));
    halo.addColorStop(1, rgba(L.glow, 0));
    g.fillStyle = halo;
    g.fillRect(0, 0, W, HORIZON + 10);
    g.fillStyle = rgba(L.sun);
    g.beginPath();
    g.arc(sx, sy, 50, 0, 7);
    g.fill();

    mist(t, L);
    // The gulls fly while no caption is up there.
    gulls(t, 0.85 * prog(t, 9, 1.5) * (1 - prog(t, 13.4, 0.6)));
    hills(FAR, L.far, L.low);
    lighthouse(t, L);
    hills(NEAR, L.near, L.low);
    WAVES.forEach((w, i) => {
      wave(w, t, L);
      if (i === 1) glitter(t, L, sx, sy);
    });
  }

  return { draw, surface: (x, t) => surface(WAVES[2], x, t) };
}

/** Fireworks for the end card: a list of [time, x, y, kind, size]. */
function makeFireworks(parent, shows) {
  const g = makeCanvas(parent).getContext("2d");
  const HUES = {
    gold: ["#ffd98a", "#ffb84d", "#fff3cf"],
    sea: ["#6fd3ff", "#22a6e8", "#e3f6ff"],
    rose: ["#ff9dbb", "#ff6f91", "#ffe3ec"],
    mint: ["#8df0b0", "#5ee0c8", "#eafff3"],
  };
  const RISE = 0.75;
  const LIFE = 2.4;
  const shells = shows.map(([t0, x, y, kind, size], n) => {
    const seed = 5000 + n * 400;
    const sparks = Array.from({ length: 170 }, (_, i) => {
      const inner = i % 3 === 0;
      // An even spread over a sphere, seen from the front, so the burst has a full round edge.
      const z = 1 - (2 * i + 1) / 170;
      const a = i * 2.39996 + (rnd(seed + i) - 0.5) * 0.25;
      const v = (inner ? 330 : 660) * size * (0.94 + rnd(seed + i + 2000) * 0.12);
      const flat = Math.sqrt(1 - z * z);
      return { vx: Math.cos(a) * flat * v, vy: Math.sin(a) * flat * v, inner, p: rnd(seed + i + 3000) * 6.28 };
    });
    return { t0, x, y, hue: HUES[kind], size, sparks };
  });
  const at = (s, dt) => {
    const drag = (1 - Math.exp(-2.3 * dt)) / 2.3;
    return [s.vx * drag, s.vy * drag + 34 * dt * dt];
  };

  return function draw(t) {
    g.clearRect(0, 0, W, H);
    g.lineCap = "round";
    g.globalCompositeOperation = "lighter";
    for (const s of shells) {
      const dt = t - s.t0;
      if (dt > -RISE && dt < 0) {
        const p = ease.out(1 + dt / RISE);
        const y = lerp(840, s.y, p);
        const tail = g.createLinearGradient(0, y, 0, y + 90);
        tail.addColorStop(0, "rgba(255,226,160,.9)");
        tail.addColorStop(1, "rgba(255,226,160,0)");
        g.strokeStyle = tail;
        g.lineWidth = 4;
        g.beginPath();
        g.moveTo(s.x, y);
        g.lineTo(s.x + Math.sin(dt * 20) * 2, y + 90 * (1 - p * 0.6));
        g.stroke();
      }
      if (dt < 0 || dt > LIFE) continue;
      const fade = (1 - prog(dt, 0.7, LIFE - 0.7)) ** 1.6;
      const c = rgb(s.hue[0]);
      for (const [gy, r, o] of [
        [s.y, 560 * s.size, 0.4],
        [900, 300 * s.size, 0.22],
      ]) {
        const glow = g.createRadialGradient(s.x, gy, 0, s.x, gy, r);
        glow.addColorStop(0, rgba(c, o * Math.exp(-dt * 2.4)));
        glow.addColorStop(1, rgba(c, 0));
        g.fillStyle = glow;
        g.fillRect(s.x - r, gy - r, 2 * r, 2 * r);
      }
      for (const k of s.sparks) {
        const [x1, y1] = at(k, dt);
        const [x0, y0] = at(k, Math.max(0, dt - 0.1 - dt * 0.07));
        const glint = dt > 1 ? 0.55 + 0.45 * Math.sin(t * 26 + k.p) : 1;
        g.globalAlpha = fade * glint;
        g.strokeStyle = k.inner ? s.hue[2] : dt < 0.5 ? s.hue[0] : s.hue[1];
        g.lineWidth = (k.inner ? 3 : 4) * (1 - 0.4 * prog(dt, 0.4, 1.6));
        g.beginPath();
        g.moveTo(s.x + x0, s.y + y0);
        g.lineTo(s.x + x1, s.y + y1);
        g.stroke();
      }
      g.globalAlpha = 1;
    }
    g.globalCompositeOperation = "source-over";
  };
}
