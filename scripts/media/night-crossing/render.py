"""Render Night Crossing from the repository root with Python 3 and FFmpeg."""

import math
import random
import subprocess
import tempfile
from pathlib import Path

import skia

from score import score

W, H, FPS, SECONDS = 1920, 816, 24, 25
ROOT = Path(__file__).resolve().parents[3]
ICON = skia.Image.open(str(ROOT / "apps/desktop/src-tauri/icons/icon.png"))
MONO = skia.Font(
    skia.FontMgr.RefDefault().matchFamilyStyle("DejaVu Sans Mono", skia.FontStyle()), 60
)
TITLE = skia.Font(
    skia.FontMgr.RefDefault().matchFamilyStyle("DejaVu Sans", skia.FontStyle.Bold()), 92
)
GOLD = 0xFFCB72
INK = 0x040D21
WHITE = 0xFFF6DB


def ease(x):
    x = min(1, max(0, x))
    return x * x * (3 - 2 * x)


def color(rgb, a=1):
    return rgb | (int(min(1, max(0, a)) * 255) << 24)


def paint(rgb, a=1):
    return skia.Paint(Color=color(rgb, a), AntiAlias=True)


def rect(x, y, w, h, col, a=1):
    c.drawRect(skia.Rect.MakeXYWH(x, y, w, h), paint(col, a))


def poly(points, col, a=1):
    p = skia.Path()
    p.addPoly(points, True)
    c.drawPath(p, paint(col, a))


def line(x, y, u, v, width, col, a=1):
    p = paint(col, a)
    p.setStrokeWidth(width)
    p.setStrokeCap(skia.Paint.kRound_Cap)
    c.drawLine(x, y, u, v, p)


def disk(x, y, r, col, a=1):
    c.drawCircle(x, y, r, paint(col, a))


def glow(x, y, r, col, a, canvas=None):
    p = skia.Paint(
        Shader=skia.GradientShader.MakeRadial(
            (x, y),
            r,
            [color(col, a), color(col, 0.32 * a), color(col, 0)],
            [0, 0.38, 1],
        )
    )
    (canvas if canvas is not None else c).drawCircle(x, y, r, p)


def gradient(y, h, cols, stops):
    shader = skia.GradientShader.MakeLinear(
        [(0, y), (0, y + h)], [color(k) for k in cols], stops
    )
    c.drawRect(skia.Rect.MakeXYWH(0, y, W, h), skia.Paint(Shader=shader))


def sky(t, h, drift, moon):
    gradient(
        0,
        h,
        [0x020920, 0x0C2860, 0x3069AC, 0xB586A8, 0xFFB87D],
        [0, 0.42, 0.77, 0.93, 1],
    )
    rng = random.Random(329)
    for i in range(810):
        x = (rng.random() * 2200 + drift * 0.35) % 2200 - 100
        y = rng.random() * h * 0.78
        r = rng.random() ** 4 * 1.5 + 0.35
        a = (0.68 + 0.28 * math.sin(t * 2 + i)) * ease(1.35 - y / h * 1.6)
        disk(x, y, r, 0xE6FAFF, a)
        if r > 1.72:
            glow(x, y, 11, 0x96E6FF, a * 0.5)
            line(x, y - 5, x, y + 5, 0.85, WHITE, a)
    x = moon + drift * 0.4
    y = h * 0.39
    glow(x, y, 230, 0xB6E8FF, 0.22)
    glow(x, y, 88, WHITE, 0.28)
    disk(x, y, 43, WHITE)
    for i in range(36):
        px = (rng.random() * 2400 + drift + t * 4) % 2400 - 300
        py = h * (0.53 + 0.45 * rng.random())
        w = rng.uniform(50, 420)
        poly(
            [
                (px, py),
                (px + w * 0.62, py - w * 0.022),
                (px + w, py),
                (px + w * 0.35, py + 3),
            ],
            0xFFB5AC,
            0.12,
        )
    for j, col in enumerate([0x725E89, 0x3A4878, 0x192F58]):
        points = [(-2, h + 2)]
        for k in range(-30, 180):
            px = k * 16
            py = h - min(1, h / 410) * (98 - j * 30) * (
                1
                + 0.51 * math.sin(k * 0.103 + j * 9)
                + 0.3 * math.sin(k * 0.27 + j * 4)
                + rng.uniform(0, 0.19)
            )
            points.append((px + drift * (0.6 + j * 0.18), py))
        poly(points + [(W + 2, h + 2)], col)


def tower(x, y, s, t, beam):
    c.save()
    c.translate(x, y)
    c.scale(s, s)
    rng = random.Random(95)
    # The cliff hides the foot of the tower as the camera pulls back.
    ridge = [
        (-460, 400),
        (-406, 361),
        (-330, 348),
        (-282, 307),
        (-221, 310),
        (-155, 281),
        (-118, 238),
        (-41, 215),
        (116, 215),
        (186, 244),
        (339, 193),
        (596, 170),
        (1100, 160),
        (1100, 400),
    ]
    poly(ridge, 0x081834)
    for i in range(1, len(ridge) - 1):
        u, v = ridge[i]
        poly([(u, v), ridge[i + 1], (u + 25, v + 26), (u - 48, v + 68)], 0x233963, 0.68)
    for i in range(87):
        u = rng.uniform(125, 780)
        v = 256 - 0.18 * (u - 125)
        size = rng.uniform(35, 126)
        for j in range(4):
            w = size * (0.08 + j * 0.024)
            b = v - size * (0.63 - 0.21 * j)
            poly([(u, b - size * 0.42), (u - w, b), (u + w, b)], 0x091936)
    poly([(-30, 32), (30, 32), (49, 219), (-49, 219)], 0x85B5DC)
    poly([(-30, 32), (-14, 32), (-23, 218), (-49, 218)], 0xFFDFAF)
    poly([(2, 32), (30, 32), (49, 219), (4, 219)], 0x203764)
    for j in [74, 150]:
        w = 30 + 0.1 * (j - 32)
        poly([(-w, j), (w, j), (w + 3, j + 28), (-w - 3, j + 28)], 0x982F44)
        poly(
            [(-w, j), (-w * 0.46, j), (-w * 0.46 - 1, j + 28), (-w - 3, j + 28)],
            0xFF714E,
        )
        poly([(2, j), (w, j), (w + 3, j + 28), (3, j + 28)], 0x271E40)
    for j in [51, 120, 195]:
        rect(-11, j, 8, 13, GOLD)
        glow(-7, j + 6, 23, GOLD, 0.4)
    rect(-30, -17, 60, 36, 0xD87531)
    rect(-44, 18, 88, 6, INK)
    poly([(-40, 24), (40, 24), (31, 36), (-31, 36)], INK)
    for u in range(-42, 43, 14):
        line(u, 4, u, 18, 1.4, INK)
    line(-43, 4, 43, 4, 1.4, INK)
    poly([(-38, -17), (0, -39), (38, -17)], INK)
    line(0, -34, 0, -56, 2, INK)
    disk(0, -56, 2.4, GOLD)
    for u in [-30, -15, 15, 30]:
        rect(u - 2, -17, 4, 35, INK)
    # Feather the edge of the light as it sweeps across the water.
    c.save()
    c.rotate(beam)
    for i in range(14):
        w = 105 + i * 14
        poly([(0, -8), (-3900, -w), (-3900, w), (0, 8)], 0xFFDC94, 0.027)
    c.restore()
    glow(0, 0, 136, 0xFF941E, 0.49)
    glow(0, 0, 54, GOLD, 0.93)
    rect(-11, -16, 22, 32, WHITE)
    c.restore()


def village(t, h):
    rng = random.Random(12)
    lights = []
    for i in range(60):
        x = 1940 - i * 34
        y = h - 4 - abs(math.cos(i * 0.13)) * 24 - rng.random() * 13
        w = rng.uniform(13, 25)
        poly([(x - w, y), (x, y - 16), (x + w, y), (x + w, h), (x - w, h)], 0x0B1D3D)
        for j in range(3):
            a = ease((t - 15.1 - (i - 14) * 0.064 - rng.uniform(0, 0.7)) * 3)
            u = x + (j - 1) * 8
            if rng.random() < 0.76:
                rect(u, y + 3, 4, 7, GOLD, a)
                glow(u + 2, y + 6, 19, 0xFF942F, 0.68 * a)
                lights.append((u, a))
    return lights


def ocean(t, h, moon, lights, speed):
    gradient(h, H - h, [0x30679B, 0x123768, 0x061A40, 0x020B20], [0, 0.25, 0.67, 1])
    rng = random.Random(622)
    for i in range(2400):
        d = (rng.random() + 0.003 * t) % 1
        y = h + (H - h) * d**1.6
        x = (
            rng.random() * 2400 + math.sin(i + t * 1.7) * 17 * d - speed * d * 200
        ) % 2400 - 200
        w = (0.15 + rng.random()) * (11 + 100 * d * d)
        a = 0.08 + 0.25 * math.sin(i + t * 2) ** 2
        col = 0x589FE4 if i % 3 else INK
        if abs(x - moon) < (32 + d * 240) * rng.random():
            col = 0xFFEBB7
            a *= 2.7
        line(x - w * 0.5, y, x + w * 0.5, y, 0.65 + d * d * 4, col, a)
    for x, a in lights:
        for j in range(11):
            d = rng.random() ** 2
            u = x + math.sin(t * 3 + x + j * 17) * d * 40
            y = h + d * 174
            line(
                u,
                y,
                u + 3 + d * 18,
                y,
                1 + d * 2,
                GOLD,
                a * (1 - d) * (0.56 + 0.43 * math.cos(j + x + t * 3)),
            )


def boat(x, y, s, t):
    c.save()
    c.translate(x, y + 5 * s * math.sin(t * 2.6))
    c.scale(s, s)
    rng = random.Random(112)
    for i in range(105):
        d = rng.random()
        u = (rng.random() - 0.5) * (148 + d * 90) + math.sin(t * 4 + i) * 14
        v = d * 112
        line(
            u,
            v,
            u + 12,
            v,
            1.4,
            GOLD if abs(u) < 24 else 0x8EDCFF,
            (1 - d) * (0.4 + 0.25 * math.sin(t * 4 + i)),
        )
    for i in range(66):
        d = (rng.random() + t * 0.44) % 1
        u = -48 - d * 470
        v = d * (rng.random() - 0.5) * 39 + math.sin(d * 19 + t * 3) * 3
        line(u, v, u + 23 * d, v, 1.3, 0x9BEFFF, (1 - d) * 0.64)
    c.rotate(3.7 * math.sin(2.6 * t + 0.3))
    poly([(-112, -49), (0, -20), (111, -50), (60, 0), (-59, 0)], 0x5080AD)
    poly([(-60, -11), (-2, -86), (54, -12)], WHITE)
    poly([(-2, -86), (54, -12), (4, -17)], 0xE69D60)
    poly([(-112, -49), (61, 0), (-59, 0)], 0x95CEEB)
    poly([(111, -50), (60, 0), (-59, 0)], 0xFFEAC8)
    line(-59, 0, 111, -50, 1, WHITE)
    glow(0, -40, 78, GOLD, 0.48)
    for i in range(18):
        d = (rng.random() + t * 0.34) % 1
        u = -d * 155 + math.sin(i * 3 + t) * 13
        v = -36 - 100 * d * rng.random()
        disk(u, v, 1.5, GOLD, math.sin(d * math.pi))
    c.restore()


COMMAND = "ssh harbor"
KEYS = [0.58, 0.69, 0.84, 1.04, 1.22, 1.38, 1.49, 1.62, 1.79, 1.94]


def prompt(canvas, t, reply=False):
    msg = "harbor:~ $ " if reply else "$ " + COMMAND[: sum(t >= k for k in KEYS)]
    x = 960 - MONO.measureText("harbor:~ $ " if reply else "$ " + COMMAND) / 2
    y = 156 if reply else 408
    canvas.drawString(msg, x, y + 20, MONO, paint(WHITE))
    if t < 0.32 or 0.58 < t < 2.5 or int(t * 2.6) % 2 == 0:
        x += MONO.measureText(msg)
        canvas.drawRect(skia.Rect.MakeXYWH(x, y - 27, 35, 54), paint(GOLD))
        glow(x + 18, y, 94, GOLD, 0.17, canvas=canvas)


def frame(t):
    global c
    surface = skia.Surface(W, H)
    c = surface.getCanvas()
    c.clear(color(INK))
    if t < 2.5:
        prompt(c, t)
    elif t < 8:
        q = t - 2.5
        z = 1.4 + 2.9 * math.exp(-q * 1.08) - q * 0.065
        x = 1194 + 153 * ease(q / 5.5)
        y = 408 - 194 * ease(q / 4)
        h = y + 400 * z
        sky(t, h, -q * 16, 506)
        tower(x, y, z, t, 3 + 15 * math.sin(q * 1.04))
        if h < H:
            ocean(t, h, 506 - q * 6, [], 0)
        rect(0, 0, W, H, INK, 1 - ease(q / 0.48))
        if q < 0.48:
            rect(x - 17, y - 27, 35, 54, GOLD, 1 - ease(q / 0.48))
    elif t < 13:
        q = t - 8
        h = 235 + q * 12
        sky(t, h, -q * 58, 1094)
        ocean(t, h, 1094 - q * 23, [], q * 1.4)
        boat(790 + q * 74, 605 - q * 9, 3.25 - q * 0.23, t)
        rect(0, 0, W, H, GOLD, 0.36 * ease(1 - q / 0.65))
    elif t < 21:
        q = t - 13
        h = 536 - q * 3
        sky(t, h, -q * 4, 385)
        z = 0.72 - q * 0.014
        x = 1500 - q * 9
        tower(x, h - z * 400, z, t, -10 + 6 * math.sin(q * 1.4))
        lights = village(t, h)
        ocean(t, h, 385 - q * 1.6, lights, 0)
        boat(530 + q * 82, 679 - q * 14, 1.12 - q * 0.084, t)
        if t >= 18:
            c.saveLayerAlpha(None, int(255 * ease((t - 18) * 3)))
            prompt(c, t, True)
            c.restore()
        rect(0, 0, W, H, INK, ease((t - 20) / 1))
    else:
        q = t - 21
        x = (W - 156 - 26 - TITLE.measureText("Hatoba")) / 2
        c.drawImageRect(
            ICON,
            skia.Rect.MakeXYWH(x, 330, 156, 156),
            skia.SamplingOptions(skia.FilterMode.kLinear),
        )
        c.drawString("Hatoba", x + 182, 441, TITLE, paint(0xF1F6FF))
        rect(0, 0, W, H, INK, 1 - ease(q / 0.68) * ease((4 - q) / 0.72))
    return surface.makeImageSnapshot()


if __name__ == "__main__":
    output = Path(__file__).resolve().parent / "out" / "hatoba-night-crossing.mp4"
    output.parent.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        wav = Path(tmp) / "score.wav"
        score(wav, SECONDS, KEYS)
        with subprocess.Popen(
            [
                "ffmpeg",
                "-v",
                "error",
                "-y",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "bgra",
                "-s",
                f"{W}x{H}",
                "-r",
                str(FPS),
                "-i",
                "-",
                "-i",
                wav,
                "-vf",
                "format=yuv420p",
                "-c:v",
                "libx264",
                "-preset",
                "fast",
                "-crf",
                "16",
                "-c:a",
                "aac",
                "-b:a",
                "192k",
                "-movflags",
                "+faststart",
                output,
            ],
            stdin=subprocess.PIPE,
        ) as proc:
            for n in range(SECONDS * FPS):
                proc.stdin.write(frame(n / FPS).tobytes())
            proc.stdin.close()
            if proc.wait():
                raise SystemExit(proc.returncode)
