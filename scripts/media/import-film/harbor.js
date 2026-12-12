// Coordinates are relative to the 4:5 frame. The tall cut reveals more sky and water.
export const canvas = document.querySelector("canvas");
export const ctx = canvas.getContext("2d", { alpha: false });
const { sin, cos, PI } = Math;
export const mix = (a, b, p) => a + (b - a) * p;
export const ramp = (t, a, b) => Math.min(1, Math.max(0, (t - a) / (b - a)));
export const ease = (t, a, b) => (1 - cos(PI * ramp(t, a, b))) / 2;
export const white = "#f6faff";
export const gold = "#ffda83";
const ink = "#081838";

export function rect(x, y, w, h, r, color) {
  ctx.beginPath();
  ctx.roundRect(x, y, w, h, r);
  ctx.fillStyle = color;
  ctx.fill();
}

function dot(x, y, r, color) {
  ctx.beginPath();
  ctx.arc(x, y, r, 0, 2 * PI);
  ctx.fillStyle = color;
  ctx.fill();
}

function shape(d, color) {
  ctx.fillStyle = color;
  ctx.fill(new Path2D(d));
}

function line(x, y, x2, y2, w, color) {
  ctx.beginPath();
  ctx.moveTo(x, y);
  ctx.lineTo(x2, y2);
  ctx.lineWidth = w;
  ctx.strokeStyle = color;
  ctx.stroke();
}

function gradient(y, end, ...colors) {
  const fill = ctx.createLinearGradient(0, y, 0, end);
  colors.forEach((c, i) => fill.addColorStop(i / (colors.length - 1), c));
  return fill;
}

export function glow(x, y, r, color) {
  const light = ctx.createRadialGradient(x, y, 0, x, y, r);
  light.addColorStop(0, color);
  light.addColorStop(1, color.slice(0, 7) + "00");
  ctx.fillStyle = light;
  ctx.fillRect(x - r, y - r, r * 2, r * 2);
}

export function label(text, x, y, size, color, maxWidth = 966, weight = 800, family = "Archivo") {
  ctx.font = weight + " " + size + "px " + family + ', "Noto Sans CJK SC", "Microsoft YaHei", sans-serif';
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  ctx.fillStyle = color;
  ctx.fillText(text, x, y, maxWidth);
}

// Keep the star field and distant town in the same place even when seeking backwards.
function random(i) {
  const n = sin(i * 456.7) * 12345.89;
  return n - Math.floor(n);
}

export function star(x, y, r, color) {
  ctx.save();
  ctx.translate(x, y);
  ctx.scale(r, r);
  shape("M0 -1 Q.08 -.08 .73 0 Q.08 .08 0 1 Q-.08 .08 -.73 0 Q-.08 -.08 0 -1", color);
  ctx.restore();
}

function lighthouse(t) {
  ctx.save();
  ctx.translate(965, 872);
  const slope = 0.08 * cos(t * 1.25);
  const beam = ctx.createLinearGradient(0, 0, -530, 0);
  beam.addColorStop(0, "#fff3bcad");
  beam.addColorStop(1, "#fff3bc00");
  ctx.save();
  ctx.translate(0, -172);
  ctx.rotate(slope);
  shape("M0 0 L-580 -88 L-580 84 Z", beam);
  ctx.restore();
  shape("M-30 0 L-15 -149 H15 L30 0Z", "#ffefc8");
  shape("M-26 -40 L-22 -80 H22 L26 -40Z M-18 -121 L-15 -149 H15 L18 -121Z", "#ff684d");
  shape("M4 -149 H15 L30 0 H7Z", "#58356673");
  rect(-22, -158, 44, 10, 2, ink);
  rect(-14, -188, 28, 30, 2, ink);
  rect(-10, -184, 20, 22, 1, "#fffcca");
  shape("M-22 -188 L-2 -202 H2 L22 -188Z", ink);
  line(0, -201, 0, -215, 3, ink);
  for (const y of [-27, -104]) rect(-6, y, 7, 14, 3, ink);
  glow(0, -173, 54 + 10 * sin(2 * t), "#ffe177ce");
  shape("M-220 40 L-131 12 L-90 11 L-70 -4 L-25 -10 L8 -7 L51 -15 L123 -2 V56 H-220Z", ink);
  ctx.restore();
}

function sky(t) {
  ctx.fillStyle = gradient(-285, 914, "#030b20", "#0c1b43", "#123375", "#2855ab", "#738ac9", "#ffb69b");
  ctx.fillRect(0, -285, 1080, 1200);
  for (let i = 1; i < 165; i++) {
    const x = 1080 * random(i),
      y = 1040 * random(i + 173) - 285;
    const pulse = sin(t * (1 + random(i)) + i);
    ctx.globalAlpha = 0.55 + 0.36 * pulse;
    if (i % 10 === 0) star(x, y, 7 + 4 * pulse, white);
    else dot(x, y, 0.7 + random(i + 6) * 1.7, white);
  }
  ctx.globalAlpha = 1;
  const sunX = 765 - t * 2;
  glow(sunX, 742, 342, "#ffab94bd");
  dot(sunX, 742, 149, "#ffdfaa19");
  dot(sunX, 742, 123, gradient(619, 865, "#fff9df", "#ffdc93", "#ff8f74"));
  for (let i = 0; i < 20; i++) {
    const x = ((random(i) * 1600 + t * (4 + i * 0.6)) % 1600) - 430;
    const y = 555 + random(i + 20) * 284;
    const width = 100 + random(i + 70) * 340;
    rect(x, y, width, 3 + random(i) * 9, 8, "#ffdfdb4c");
    rect(x + 0.34 * width, y - 8, 0.44 * width, 12, 8, "#ffdfdb23");
  }
  shape(
    "M0 727 L60 760 L128 778 L223 806 L328 757 L399 802 L484 823 L555 796 L637 841 L793 859 L950 820 L1080 760 V914 H0Z",
    "#635d9b",
  );
  shape("M0 795 L121 810 L215 850 L340 825 L490 862 L630 845 L708 862 L905 802 L940 812 L1080 756 V914 H0Z", "#384b86");
  for (let i = 0; i < 68; i++) {
    const w = 22 + random(i) * 22;
    const y = 856 - 45 * random(78 + i) + 36 * sin(i * 0.051);
    const x = 16.4 * i;
    rect(x, y, w, 914 - y, 0, i % 3 ? "#203771" : "#314580");
    if (i % 4 === 0) line(x + 8, y, x + 8, y - 22, 2, "#273768");
    for (let j = 1; j < 6; j++)
      if (random(i + j) > 0.35) rect(x + 6, y + j * 8, 5, 3, 0, j % 2 ? "#faca96" : "#93dfff");
  }
  lighthouse(t);
  for (let i = 0; i < 4; i++) {
    const x = ((t * 44 + i * 80) % 1380) - 76,
      y = 542 + sin(t + i) * 18 + 42 * cos(i * 2);
    const h = -10 + sin(t * 5 + i) * 9;
    line(x - 17, y + h, x, y, 3, white);
    line(x, y, x + 17, y + h, 3, white);
  }
}

function sea(t) {
  ctx.fillStyle = gradient(910, 1640, "#518ace", "#19509e", "#102e68", "#061c40", "#05132e");
  ctx.fillRect(0, 910, 1080, 730);
  for (let i = 0; i < 390; i++) {
    const p = random(i);
    const x = random(i + 391) * 1190 - 63 + 12 * sin(i + t * 1.9);
    const y = 910 + p * p * 740;
    const warm = Math.abs(x - 765 + 2 * t) < (56 + p * 152) * random(i + 810);
    const w = (18 + 105 * p) * random(i + 732);
    rect(x - w / 2, y, w, 2 + p * 5, 5, warm ? "#ffd296aa" : i % 3 === 0 ? "#abf4ff4a" : "#06194a40");
  }
}

function container(x, y, name, highlight) {
  ctx.save();
  ctx.translate(x, y);
  rect(-3, -3, 202, 104, 7, ink);
  rect(0, 0, 196, 98, 4, highlight ? gradient(0, 98, "#ffe597", "#ffa03c") : gradient(0, 98, "#5cb6ef", "#3160b2"));
  for (let i = 0; i < 12; i++) rect(8 + 16 * i, 7, 6, 84, 2, "#101d4838");
  rect(0, 0, 196, 5, 2, "#ffffff82");
  rect(0, 92, 196, 6, 2, "#0b1b484f");
  rect(9, 22, 178, 54, 5, highlight ? "#ffecb1" : "#092454");
  label(name, 98, 51, name.length > 9 ? 22 : 30, highlight ? ink : white, 162, 700, "monospace");
  for (const u of [4, 184]) for (const v of [4, 86]) rect(u, v, 8, 8, 1, ink);
  ctx.restore();
}

function ship(t, x, y, size, lift) {
  ctx.save();
  ctx.translate(x, y + 7 * sin(t * 3));
  ctx.scale(size, size);
  ctx.rotate(0.013 * sin(t * 2.7));
  for (let i = 0; i < 35; i++) {
    const p = (i / 35 + t * 0.85) % 1;
    dot(113 - p * 380, -14 + random(i) * 25 - 21 * sin(p * PI), 13 * (1 - p) + 2, "#b6f7ffba");
  }
  for (let i = 0; i < 6; i++) {
    const p = (i / 6 + t * 0.45) % 1;
    dot(118 - p * 199, -274 - p * 90 + 6 * sin(13 * p), 10 + 30 * p, "rgba(238,249,255," + 0.65 * (1 - p) + ")");
  }
  rect(96, -269, 45, 108, 6, ink);
  rect(96, -257, 45, 28, 1, "#f9764d");
  rect(71, -208, 157, 131, 8, "#d5eafa");
  rect(190, -208, 38, 126, 6, "#719bce");
  rect(60, -221, 180, 19, 5, ink);
  for (let i = 0; i < 4; i++) {
    rect(83 + 34 * i, -189, 26, 33, 5, ink);
    rect(87 + 34 * i, -186, 19, 24, 2, gold);
  }
  rect(160, -329, 7, 117, 2, ink);
  line(140, -292, 186, -292, 5, ink);
  shape("M161 -326 L95 -327 L108 -311 L95 -296 L161 -299Z", "#ff6e50");
  dot(163, -331, 6, "#ffe98f");
  glow(163, -331, 21, "#ffbe53c9");
  for (let i = 0; i < 3; i++) container(247 + 203 * i, -215, ["staging", "web-02", "mysql-master"][i], false);
  container(247, -320, "bastion-tokyo", false);
  const pickY = -320 - lift * 116;
  if (lift > 0) {
    glow(548, pickY + 44, 185, "#fff0a45c");
    for (let j = 0; j < 5; j++)
      star(432 + j * 56, pickY - 17 - 18 * sin(j * 2 + t * 6), lift * (10 + 7 * sin(t * 5 + j)), gold);
  }
  container(450, pickY, "web-01", true);
  for (let i = 0; i < 5; i++) line(856 + 17 * i, -158, 856 + 17 * i, -112, 4, ink);
  line(855, -159, 934, -159, 5, ink);
  shape("M20 -122 H834 L870 -145 H956 L900 -19 Q884 14 836 17 H150 Q55 13 20 -122Z", ink);
  shape("M27 -106 H844 L879 -130 H932 L920 -105 H883 L852 -87 H34Z", "#2b7ec4");
  shape("M64 -39 H910 L889 0 H104Z", "#f66b44");
  for (let i = 0; i < 6; i++) dot(125 + 42 * i, -64, 9, gold);
  label("Hatoba", 764, -63, 39, white);
  ctx.restore();
}

function swell(t, y, height, period, speed, fill) {
  ctx.beginPath();
  for (let x = -6; x <= 1086; x += 6) {
    ctx.lineTo(x, y + height * (sin(x / period + t * speed) + 0.27 * sin(x / 25 - t)));
  }
  ctx.lineTo(1086, 1640);
  ctx.lineTo(-6, 1640);
  ctx.closePath();
  ctx.fillStyle = fill;
  ctx.fill();
  ctx.strokeStyle = "#8be6ff8c";
  ctx.lineWidth = 4;
  ctx.stroke();
}

export function harbor(t, demo) {
  ctx.lineCap = "round";
  sky(t);
  sea(t);
  const cut = ease(t, 4.36, 5.12);
  if (t < 6) ship(t, 5 + 15 * t + cut * 1030, 1068 - 100 * cut, 1 - 0.65 * cut, ease(t, 2.5, 3.34));
  swell(t, 1072, 14, 59, 2.3, gradient(1050, 1350, "#2487c8", "#0d438f", "#092349"));
  if (t > 21) ship(t, -467 + (t - 21) * 130, 1170, 0.54, 0);
  swell(t, 1175, 18, 75, -2.1, gradient(1150, 1410, "#105eb2", "#07275a", "#061834"));
  swell(t, 1290, 22, 83, 1.6, gradient(1260, 1640, "#0b3775", "#061537"));
  for (let i = 0; i < 75; i++) {
    const x = 1140 * random(i + 73) - 50 + 12 * cos(t * 3 + i);
    const y = 1087 + 550 * random(i + 970) + 13 * sin(t * 1.6 + i);
    line(x, y, x + random(i + 35) * 72, y, 2 + random(i) * 5, "#8be6ff42");
  }
  if (t > 23.5) {
    ctx.globalAlpha = ease(t, 23.5, 24.2);
    ctx.fillStyle = gradient(285, 950, "#04133300", "#04133361", "#04133399", "#04133300");
    ctx.fillRect(0, 285, 1080, 665);
    ctx.globalAlpha = 1;
  }
  if (demo) {
    ctx.fillStyle = "rgba(3,15,48," + 0.58 * demo + ")";
    ctx.fillRect(0, -285, 1080, 1920);
  }
}
