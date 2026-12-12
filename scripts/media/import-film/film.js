import { canvas, ctx, mix, ease, ramp, rect, label, glow, harbor, white, gold, star } from "./harbor.js";

const params = new URLSearchParams(location.search);
const zh = params.get("lang") !== "en";
document.documentElement.lang = zh ? "zh-CN" : "en";
const folder = zh ? "out/zh/" : "out/en/";
if (params.has("vertical")) canvas.height = 1920;
const duration = 28;
const clicks = { start: 6.75, source: 9.75, clear: 14, host: 16, submit: 20.25 };
const previewAt = clicks.source + 0.25;
const importedAt = clicks.submit + 0.4;
const shotsAt = [
  [0, "home"],
  [clicks.start + 0.05, "menu"],
  [previewAt, "all"],
  [clicks.clear + 0.04, "none"],
  [clicks.host + 0.04, "one"],
  [importedAt, "result"],
];
const cyan = "#8feaff";
const captions = zh
  ? [
      [0, "换 SSH 客户端", "主机要一台台重填？"],
      [2.5, "试试 Hatoba", "先导入一台就好"],
      [4.9, "打开主机页", "点击「导入」"],
      [7, "选你在用的客户端", "比如 Xshell"],
      [10, "先预览会话", "也可以选 Xshell 导出的 .xts 文件"],
      [13, "只想试一台？", "先点「全不选」"],
      [14.68, "勾选要试的主机", "web-01"],
      [17, "Xshell 里的会话不变", "已保存的密码不会导入"],
      [19, "确认后", "点击「导入 1 台」"],
      [20.7, "web-01 已导入", "地址和分组都在"],
    ]
  : [
      [0, "Switching SSH clients?", "Retype every host?"],
      [2.5, "Try Hatoba.", "Start with one host."],
      [4.9, "Open Hosts.", "Click Import."],
      [7, "Pick your SSH client.", "Let’s try Xshell."],
      [10, "Preview your sessions.", "You can also open an Xshell .xts export."],
      [13, "Just trying it out?", "Click Select None."],
      [14.68, "Pick a host to try.", "web-01"],
      [17, "Your Xshell sessions stay intact.", "Saved passwords aren’t imported."],
      [19, "Ready?", "Click Import 1 host."],
      [20.7, "web-01 is in Hatoba.", "Same address and group."],
    ];

async function image(src) {
  const img = new Image();
  img.src = src;
  await img.decode();
  return img;
}
const shots = {};
const boxes = await (await fetch(folder + "boxes.json")).json();
const icon = await image("../../../apps/desktop/src-tauri/app-icon.svg");
await Promise.all(
  shotsAt.map(async ([, key]) => {
    shots[key] = await image(folder + key + ".png");
  }),
);
await document.fonts.load("800 86px Archivo");
const midX = (b) => b.x + b.width / 2;
const midY = (b) => b.y + b.height / 2;

function brand(y, size) {
  ctx.save();
  ctx.translate(540, y);
  ctx.scale(size, size);
  ctx.drawImage(icon, -182, -47, 94, 94);
  ctx.letterSpacing = "-2px";
  ctx.scale(1.18, 1);
  label("Hatoba", 44, 3, 61, white);
  ctx.restore();
}

function title(t, demo) {
  ctx.save();
  ctx.globalAlpha = 1 - ease(t, 23.45, 23.85);
  brand(mix(109, 86, demo), mix(1, 0.77, demo));
  const i = captions.findLastIndex((c) => t >= c[0]);
  const [at, first, second] = captions[i];
  const until = captions[i + 1]?.[0] ?? 23.85;
  const out = ease(t, until - 0.19, until);
  for (const [n, text] of [first, second].entries()) {
    const p = i === 0 ? 1 : 1 - (1 - ramp(t, at + 0.04 * n, at + 0.34 + 0.04 * n)) ** 3;
    const y = mix(265 + 132 * n, 206 + 93 * n, demo) + 54 * (1 - p) - 32 * out;
    ctx.globalAlpha = p * (1 - out);
    const sub = [4, 7, 9].includes(i);
    const size = i < 2 ? (n ? 104 : 88) : sub ? (n ? 48 : 78) : n ? 85 : 60;
    ctx.letterSpacing = zh ? "0px" : "-1.6px";
    const bounce = i === 0 ? 1 + 0.035 * Math.sin(Math.PI * ease(t, 0.1, 1.05)) : 1;
    label(text, 540, y, size * bounce, n ? (i < 2 ? gold : cyan) : white, 932, n && sub ? 700 : 800);
  }
  ctx.restore();
}

function pointer(d) {
  if (d >= 0) {
    const p = ramp(d, 0, 0.42);
    ctx.save();
    ctx.globalAlpha *= 1 - p;
    ctx.strokeStyle = gold;
    ctx.lineWidth = 6;
    ctx.beginPath();
    ctx.arc(0, 0, 12 + 69 * Math.sqrt(p), 0, Math.PI * 2);
    ctx.stroke();
    ctx.restore();
  }
  const k = 0.75 + 0.25 * ramp(Math.abs(d), 0, 0.12);
  ctx.scale(k, k);
  ctx.lineJoin = "round";
  ctx.lineWidth = 5;
  ctx.strokeStyle = "#0e172f";
  ctx.fillStyle = white;
  const arrow = new Path2D("M0 0 L9 59 L23 43 L37 67 L50 60 L36 37 L57 34 Z");
  ctx.shadowColor = "#0009";
  ctx.shadowBlur = 12;
  ctx.shadowOffsetY = 6;
  ctx.stroke(arrow);
  ctx.shadowColor = "transparent";
  ctx.fill(arrow);
}

function target(t, key) {
  const b = boxes[key];
  const click = clicks[key];
  const p = ease(t, click - 0.84, click - 0.15);
  const alpha = ease(t, click - 0.9, click - 0.57) * (1 - ease(t, click + 0.05, click + 0.37));
  if (!alpha) return;
  ctx.save();
  ctx.globalAlpha *= alpha;
  ctx.translate(midX(b) + 107 * (1 - p), midY(b) + 68 * (1 - p));
  const scale = 1 / ctx.getTransform().a;
  ctx.scale(scale, scale);
  pointer(t - click);
  ctx.restore();
}

function focus(box, alpha, pad = 4) {
  if (!alpha) return;
  ctx.save();
  ctx.globalAlpha *= alpha;
  const { x, y, width, height } = box;
  rect(x - pad, y - pad, width + pad * 2, height + pad * 2, 7, "#ffcc4412");
  ctx.strokeStyle = gold;
  ctx.lineWidth = 3.8 / ctx.getTransform().a;
  ctx.stroke();
  ctx.restore();
}

function camera(t) {
  const { dialog, menu, start, empty, host, clear, result, address } = boxes;
  if (t < previewAt) {
    const p = ease(t, 6.8, 7.46);
    return [mix(midX(empty), midX(menu), p), mix(midY(empty) + 14, midY(start) + 97, p), mix(3.2, 3.04, p)];
  }
  if (t >= importedAt) {
    const p = ease(t, importedAt, 22.42);
    return [(result.x + address.x + address.width) / 2 - 7, 160 + 2 * p, 2.26 + 0.08 * p];
  }
  const overview = [midX(dialog), midY(dialog), 1.69];
  const left = [dialog.x + 148, midY(clear) - 78, 2.94];
  const row = [host.x + 110, midY(host) + 7, 2.76];
  const right = [dialog.x + dialog.width - 139, midY(clear) - 76, 3.12];
  let view = overview;
  for (const [a, b, next] of [
    [11.14, 11.94, left],
    [14.35, 15.17, row],
    [16.78, 17.55, left],
    [18.69, 19.45, right],
  ]) {
    view = view.map((v, i) => mix(v, next[i], ease(t, a, b)));
  }
  return view;
}

function product(t, demo) {
  if (!demo) return;
  const [, key] = shotsAt.findLast(([time]) => t >= time);
  const shot = shots[key];
  const { dpr } = boxes;
  const [x, y, zoom] = camera(t);
  const pop =
    ease(t, 9.83, previewAt) * (1 - ease(t, previewAt, 10.32)) +
    ease(t, 20.48, importedAt) * (1 - ease(t, importedAt, 21));
  const result = key === "result";
  const w = 930;
  const h = result ? 532 : 744;
  ctx.save();
  ctx.globalAlpha = demo * (1 - pop * 0.6);
  ctx.translate(canvas.height === 1920 ? 508 : 540, (result ? 678 : 758) + (1 - demo) * 215);
  const k = (0.86 + 0.14 * demo - 0.07 * pop) * (canvas.height === 1920 ? 0.95 : 1);
  ctx.scale(k, k);
  ctx.shadowColor = "#02091da3";
  ctx.shadowBlur = 54;
  ctx.shadowOffsetY = 25;
  rect(-w / 2, -h / 2, w, h, 36, "#1f1f23");
  ctx.shadowColor = "transparent";
  ctx.save();
  ctx.clip();
  ctx.scale(zoom, zoom);
  ctx.translate(-x, -y);
  ctx.drawImage(shot, 0, 0, shot.width / dpr, shot.height / dpr);
  const hold = (a, b) => ease(t, a, a + 0.22) * (1 - ease(t, b - 0.18, b));
  focus(boxes.start, hold(5.42, 6.87));
  focus(boxes.source, hold(8.48, 9.96));
  focus(boxes.file, hold(11.97, 12.99));
  focus(boxes.clear, hold(13.1, 14.06));
  focus({ ...boxes.host, x: boxes.host.x - 24, width: boxes.host.width + 26 }, hold(15.26, 16.85), 6);
  focus({ ...boxes.password, width: zh ? 116 : 212 }, hold(17.35, 18.84));
  focus(boxes.submit, hold(19.33, 20.52));
  if (t >= previewAt && !result && zoom > 1.7) {
    const side = x < 500 ? 1 : -1;
    const edge = x + (side * w) / (2 * zoom);
    const shade = ctx.createLinearGradient(edge, y, edge - 52 * side, y);
    shade.addColorStop(0, "#27272a");
    shade.addColorStop(1, "#27272a00");
    ctx.save();
    ctx.globalAlpha *= ramp(zoom, 1.7, 2.5);
    ctx.fillStyle = shade;
    ctx.fillRect(edge - 52 * side, y - h / 2, 52 * side, h);
    ctx.restore();
  }
  if (result) {
    focus({ ...boxes.folder, x: boxes.folder.x - 24, width: boxes.folder.width + 46 }, hold(21.52, 23.65), 7);
    focus(
      { ...boxes.result, x: boxes.result.x - 22, width: boxes.address.x + boxes.address.width - boxes.result.x + 25 },
      hold(21.15, 23.65),
      8,
    );
  }
  for (const name of Object.keys(clicks)) target(t, name);
  ctx.restore();
  ctx.strokeStyle = "#ffffff55";
  ctx.lineWidth = 2;
  ctx.beginPath();
  ctx.roundRect(-w / 2, -h / 2, w, h, 36);
  ctx.stroke();
  if (result) {
    const p = ease(t, 20.77, 21.18);
    const b = boxes.notice;
    const s = 3.4;
    ctx.globalAlpha *= p;
    rect((-b.width * s) / 2, 322 + 41 * (1 - p), b.width * s, b.height * s, 30, "#252529");
    ctx.clip();
    ctx.drawImage(
      shot,
      b.x * dpr,
      b.y * dpr,
      b.width * dpr,
      b.height * dpr,
      (-b.width * s) / 2,
      322 + 41 * (1 - p),
      b.width * s,
      b.height * s,
    );
  }
  ctx.restore();
}

function end(t) {
  const p = ease(t, 23.75, 24.4);
  if (!p) return;
  ctx.save();
  ctx.globalAlpha = p;
  ctx.translate(540, 202 + 115 * (1 - p));
  glow(0, 0, 252, "#37aaff64");
  const k = 1 + 0.09 * Math.sin(p * Math.PI);
  ctx.drawImage(icon, -124 * k, -124 * k, 248 * k, 248 * k);
  ctx.scale(1.19, 1);
  ctx.letterSpacing = "-6px";
  label("Hatoba", 0, 199, 151, white);
  ctx.restore();
  ctx.save();
  ctx.globalAlpha = ease(t, 24.12, 24.54);
  label(zh ? "先导入一台主机试试" : "Try importing one host.", 540, 540, 57, white);
  const enter = ease(t, 24.4, 24.82);
  ctx.globalAlpha = enter;
  const y = 672 + (1 - enter) * 49;
  ctx.shadowColor = "#0005";
  ctx.shadowBlur = 30;
  ctx.shadowOffsetY = 10;
  rect(256, y - 54, 568, 108, 54, gold);
  ctx.shadowColor = "transparent";
  label("hatoba.fog.moe", 540, y, 59, "#0b2045");
  label("Windows   ·   macOS   ·   Linux", 540, 790, 39, white, 900, 700);
  ctx.restore();
  for (let i = 0; i < 6; i++) {
    const a = i * 1.05;
    star(540 + Math.cos(a) * 175, 202 + Math.sin(a) * 145, (10 + 8 * Math.sin(i + t * 4)) * p, gold);
  }
}

function draw(t) {
  ctx.save();
  ctx.translate(0, (canvas.height - 1350) / 2);
  const demo = ease(t, 4.47, 5.1) * (1 - ease(t, 23.4, 24));
  harbor(t, demo);
  title(t, demo);
  product(t, demo);
  end(t);
  ctx.restore();
}

window.film = { canvas, draw, duration, clicks };
if (!params.has("render")) {
  const start = performance.now();
  function play(now) {
    draw(((now - start) / 1000) % duration);
    requestAnimationFrame(play);
  }
  requestAnimationFrame(play);
}
