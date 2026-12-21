"""Put the shots, the words and the score together into the finished film."""

import argparse
import subprocess
from pathlib import Path

import cv2
import numpy as np
import skia
from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer
from PIL import Image

from film import BASE, FIRST_STEP, FPS, FREEZE, OUT, SIZES, STEP, TAKES, Pier, ease
from score import END, HOPS

W, H = SIZES["wide"]
ROOT = BASE.parents[2]
INK, ORANGE, FOAM = 0xFF12203F, 0xFFF4700C, 0xFFFFFAF0
WORDS = {
    "zh": {
        "keep": [("盯住", INK), ("橙色那颗球", ORANGE)],
        "blink": [("别眨眼。", INK)],
        "see": [("还看得到它吗？", FOAM)],
        "stop": "浪停下的地方",
        "end": "1,000,000 颗球，每一颗都经过物理模拟",
    },
    "en": {
        "keep": [("Keep your eye on ", INK), ("the orange ball", ORANGE)],
        "blink": [("Don’t blink.", INK)],
        "see": [("Still see it?", FOAM)],
        "stop": "where the waves stop",
        "end": "1,000,000 balls. Every one of them simulated.",
    },
}


# --- type -------------------------------------------------------------------------------------


def archivo():
    """The website's font. A worktree finds the one in the checkout around it."""
    name = "node_modules/.pnpm/@fontsource-variable+archivo*/node_modules/@fontsource-variable/archivo/files"
    for folder in [ROOT, *ROOT.parents]:
        for found in folder.glob(f"{name}/archivo-latin-standard-normal.woff2"):
            return found
    raise SystemExit("Run pnpm install at the repository root for the Archivo font.")


def face(name, source, characters, **axes):
    """One weight of a variable font, with only the characters in use."""
    path = OUT / "fonts" / f"{name}.ttf"
    path.parent.mkdir(parents=True, exist_ok=True)
    font = TTFont(source)
    picker = subset.Subsetter(subset.Options(layout_features=["kern"]))
    picker.populate(text=characters)
    picker.subset(font)
    font = instancer.instantiateVariableFont(font, axes)
    font.flavor = None
    font.save(path)
    return skia.Typeface.MakeFromData(skia.Data.MakeWithCopy(path.read_bytes()))


class Type:
    def __init__(self, lang, fonts):
        words = WORDS[lang]
        said = "".join(part for key in ("keep", "blink", "see") for part, _ in words[key])
        ascii_ = "".join(map(chr, range(32, 127))) + "’"
        latin = archivo()
        self.wide = face("wide", latin, ascii_, wght=800, wdth=118)
        if lang == "zh":
            sans = fonts / "NotoSansSC-VF.ttf"
            self.say = face("say-zh", sans, said + ascii_, wght=800)
            self.small = face("small-zh", sans, words["end"] + words["stop"] + ascii_, wght=500)
        else:
            self.say = face("say-en", latin, ascii_, wght=750, wdth=106)
            self.small = face("small-en", latin, ascii_, wght=500, wdth=104)
        self.brush = face("brush", fonts / "NotoSerifJP-VF.ttf", "波止場" + ascii_, wght=900)


def font(typeface, size):
    f = skia.Font(typeface, size)
    f.setSubpixel(True)
    f.setEdging(skia.Font.Edging.kAntiAlias)
    f.setHinting(skia.FontHinting.kNone)
    return f


def paint(color, alpha=1.0, **more):
    p = skia.Paint(Color=color, AntiAlias=True, **more)
    p.setAlphaf(p.getAlphaf() * float(np.clip(alpha, 0, 1)))
    return p


def line(canvas, parts, f, y, alpha=1.0, x=None, shade=False):
    """One line of text in parts of different colours, centred unless it is given a left edge."""
    total = sum(f.measureText(part) for part, _ in parts)
    left = (W - total) / 2 if x is None else x
    if shade:
        blur = skia.MaskFilter.MakeBlur(skia.kNormal_BlurStyle, f.getSize() * 0.22)
        at = left
        for part, _ in parts:
            canvas.drawString(part, at, y + f.getSize() * 0.03, f, paint(0xFF041027, alpha * 0.75, MaskFilter=blur))
            at += f.measureText(part)
    for part, color in parts:
        canvas.drawString(part, left, y, f, paint(color, alpha))
        left += f.measureText(part)


def figures(canvas, value, f, y, alpha):
    """A number whose digits keep their places while it runs."""
    text = f"{value:,}"
    digit, comma = f.measureText("0") * 1.02, f.measureText(",") * 1.05
    at = (W - sum(comma if c == "," else digit for c in text)) / 2
    for c in text:
        room = comma if c == "," else digit
        canvas.drawString(c, at + (room - f.measureText(c)) / 2, y, f, paint(INK, alpha))
        at += room


# --- what goes over the shots -----------------------------------------------------------------


def window(t, begin, end, rise=0.18, fall=0.18):
    """Fades in after `begin` and is gone at `end`."""
    return float(np.clip((t - begin) / rise, 0, 1) * np.clip((end - t) / fall, 0, 1))


def tally(t):
    """How many balls have landed."""
    if t < FIRST_STEP:
        return 1
    step = min(int((t - FIRST_STEP) / STEP), 6)
    if step == 6:
        return 10**6
    since = (t - FIRST_STEP - STEP * step) / (STEP / 10)
    # Each drop runs up quickly, then waits for the next.
    drops = min(int(since), 8) + min((since - min(int(since), 8)) / 0.7, 1)
    return int(round(10**step * (1 + drops)))


class Film:
    def __init__(self, lang, fonts):
        self.words, self.type = WORDS[lang], Type(lang, fonts)
        icon = Image.open(ROOT / "apps/desktop/src-tauri/icons/icon.icns").convert("RGBA").resize((1024, 1024))
        self.icon = skia.Image.fromarray(np.array(icon), skia.ColorType.kRGBA_8888_ColorType)
        rng = np.random.default_rng(4)
        noise = rng.normal(128, 1.5, (4, H + 64, W + 64)).round().astype("u1")
        self.grain = [cv2.merge([n, n, n, n]) for n in noise]
        y, x = np.mgrid[0:H, 0:W].astype("f")
        far = np.hypot((x / W - 0.5) * 1.1, y / H - 0.5)
        self.dark = cv2.merge([1 - 0.1 * np.clip(far - 0.3, 0, 1) ** 1.5 * 2] * 4).astype("f")

    def draw(self, frame, t):
        """Finish a frame of BGRA pixels in place."""
        n = round(t * FPS)
        if t < Pier.end - 0.6:
            keep = 1 - ease((t - 55.0) / 1.4)
            if keep > 0:
                cv2.multiply(frame, 1 - (1 - self.dark) * keep, frame, dtype=cv2.CV_8U)
        surface = skia.Surface(frame, colorType=skia.ColorType.kBGRA_8888_ColorType)
        canvas = surface.getCanvas()
        self.say(canvas, t)
        if FREEZE < t < 46:
            self.cartouche(canvas, t)
        if t > 54.9:
            self.close(canvas, t)
        surface.flushAndSubmit()
        # A little grain, so that the skies don't show bands.
        dx, dy = np.random.default_rng(n).integers(0, 64, 2)
        grain = self.grain[n % 4][dy : dy + H, dx : dx + W]
        cv2.addWeighted(frame, 1, grain, 1, -128, frame)

    def say(self, canvas, t):
        words, low = self.words, H * 0.925
        big = font(self.type.say, H * 0.068)
        if t < 2.2:
            # There from the very first frame, for whoever stops scrolling at it.
            line(canvas, words["keep"], big, low, window(t, -1, 2.15))
        if 2.05 < t < 12.4:
            value = tally(t)
            size = np.interp(np.log10(value), [0, 6], [0.085, 0.138]) * H
            size *= 1 + 0.16 * np.exp(-max(t - 9.6, 0) / 0.12) * (t >= 9.6)
            figures(canvas, value, font(self.type.wide, size), low + size * 0.13, window(t, 2.1, 12.3, 0.15, 0.4))
        if 13.4 < t < 15:
            line(canvas, words["blink"], big, low, window(t, 13.5, 14.98, 0.18, 0.05))
        if 22.9 < t < 25.5:
            line(canvas, words["see"], font(self.type.say, H * 0.08), low, window(t, 23.0, 25.4, 0.2, 0.3), shade=True)

    def cartouche(self, canvas, t):
        """A title in the corner, where Hokusai put his."""
        alpha = window(t, 39.9, 43.2, 0.5, 0.6)
        if not alpha:
            return
        size = H * 0.078
        wide, tall = size * 1.42, size * 3.62
        x, y = W * 0.052, H * 0.075
        canvas.save()
        # Drawn from the top down, like a brush.
        shown = ease((t - 39.9) / 0.8) * (tall + 40)
        canvas.clipRect(skia.Rect.MakeXYWH(0, 0, W, y + shown - 10))
        box = skia.Rect.MakeXYWH(x, y, wide, tall)
        colors = [0xFFF0C9A0, 0xFFF6E9CF, 0xFFF3DDBB]
        wash = skia.GradientShader.MakeLinear([(x, y), (x, y + tall)], colors)
        canvas.drawRect(box, paint(0xFFFFFFFF, alpha, Shader=wash))
        stroke = dict(Style=skia.Paint.kStroke_Style)
        canvas.drawRect(box, paint(INK, alpha, StrokeWidth=H * 0.0034, **stroke))
        gap = H * 0.0072
        canvas.drawRect(box.makeInset(gap, gap), paint(INK, alpha, StrokeWidth=H * 0.0012, **stroke))
        brush = font(self.type.brush, size)
        for k, c in enumerate("波止場"):
            at = x + (wide - brush.measureText(c)) / 2
            canvas.drawString(c, at, y + size * (1.06 + 1.09 * k), brush, paint(INK, alpha))
        canvas.restore()
        later = alpha * ease((t - 40.5) / 0.6)
        beside = x + wide + H * 0.026
        line(canvas, [("hatoba", INK)], font(self.type.wide, H * 0.042), y + H * 0.034, later, beside)
        line(canvas, [(self.words["stop"], INK)], font(self.type.small, H * 0.031), y + H * 0.08, later, beside)

    def close(self, canvas, t):
        """The paper closes in on the icon, and the icon takes over from the balls."""
        plane = lambda x, z: Pier.corners(min(t, 58.2), False, [(x, 0, z)])[0] * [W, H]  # noqa: E731
        left, top = plane(-80, 160)
        right, low = plane(80, 0)
        middle = np.array([(left + right) / 2, (top + low) / 2])
        outline = skia.Path()
        rounded = skia.RRect.MakeRectXY(skia.Rect.MakeLTRB(-80, 0, 80, 160), 208 / 5.6, 208 / 5.6)
        flat = skia.Path().addRRect(rounded)
        measure = skia.PathMeasure(flat, True)
        points = [measure.getPosTan(s)[0] for s in np.linspace(0, measure.getLength(), 240, endpoint=False)]
        points = Pier.corners(min(t, 58.2), False, [(p.x(), 0, p.y()) for p in points]) * [W, H]
        reach = 1 + 3.2 * (1 - ease((t - 55.0) / 1.5))
        points = middle + (points - middle) * reach
        outline.addPoly([skia.Point(*map(float, p)) for p in points], True)
        real = float(ease((t - 57.45) / 0.85))
        side = (right - left) * 1024 / 896
        place = skia.Rect.MakeXYWH(middle[0] - side / 2, middle[1] - side / 2, side, side)
        smooth = skia.SamplingOptions(skia.CubicResampler.Mitchell())
        if real:
            canvas.save()
            canvas.clipPath(outline, True)
            canvas.drawImageRect(self.icon, place, smooth, paint(0xFFFFFFFF, real))
            canvas.restore()
        outside = skia.Path(outline)
        outside.setFillType(skia.PathFillType.kInverseWinding)
        paper = skia.GradientShader.MakeLinear([(0, 0), (0, H)], [0xFFE3D8C2, 0xFFEFE6D3])
        canvas.drawPath(outside, paint(0xFFFFFFFF, 1, Shader=paper))
        # The orange ball stays where it landed, and grows enough to be found.
        spot = Pier.corners(min(t, 58.2), False, [(0, 30, 82.1), (0, 30, 83.1)]) * [W, H]
        size = np.linalg.norm(spot[1] - spot[0]) * (1 + 3.4 * ease((t - 57.2) / 1.2))
        if t > 57.2:
            here = spot[0] - [0, size / 2 + self.hop(t)]
            ball = skia.GradientShader.MakeRadial(
                skia.Point(*map(float, here - size * 0.16)), float(size * 0.75), [0xFFFF9A45, 0xFFF4700C, 0xFFD95A04]
            )
            canvas.drawCircle(*map(float, here), size / 2, paint(0xFFFFFFFF, ease((t - 57.2) / 0.5), Shader=ball))
        name = window(t, 58.4, 99, 0.45)
        line(canvas, [("Hatoba", INK)], font(self.type.wide, H * 0.105), H * 0.79, name)
        small = font(self.type.small, H * 0.0275)
        line(canvas, [(self.words["end"], INK)], small, H * 0.862, 0.78 * window(t, 59.2, 99, 0.5))

    @staticmethod
    def hop(t):
        """Two last hops, to say that it is still there."""
        for (begin, end), high in zip(zip(HOPS, HOPS[1:]), (46, 13)):
            if begin <= t < end:
                u = (t - begin) / (end - begin)
                return high * H / 1440 * 4 * u * (1 - u)
        return 0


# --- frames in and out ------------------------------------------------------------------------


def shots(first=0.0):
    """Every frame of the film, take after take, then the last one until the end."""
    size = W * H * 4
    frame = None
    for name, take in TAKES.items():
        if take.end <= first:
            continue
        begin = max(first, take.start)
        command = ["ffmpeg", "-v", "error", "-ss", f"{begin - take.start:.4f}", "-i", str(OUT / f"{name}-wide.mkv")]
        pipe = subprocess.Popen([*command, "-f", "rawvideo", "-pix_fmt", "bgra", "-"], stdout=subprocess.PIPE)
        try:
            for n in range(round(begin * FPS), round(take.end * FPS)):
                raw = pipe.stdout.read(size)
                if len(raw) < size:
                    raise SystemExit(f"{name}-wide.mkv is short: render it again.")
                frame = np.frombuffer(raw, "u1").reshape(H, W, 4)
                yield n / FPS, frame.copy()
        finally:
            pipe.kill()
    for n in range(round(max(Pier.end, first) * FPS), round(END * FPS)):
        yield n / FPS, frame.copy() if frame is not None else np.full((H, W, 4), 255, "u1")


def encode(path, height, crf, audio):
    command = ["ffmpeg", "-y", "-v", "error", "-f", "rawvideo", "-pix_fmt", "bgra", "-s", f"{W}x{H}"]
    command += ["-r", str(FPS), "-i", "-", "-i", str(audio)]
    scale = "scale=-2:%d:flags=lanczos:out_color_matrix=bt709:out_range=tv,format=yuv420p" % height
    command += ["-vf", scale, "-c:v", "libx264", "-preset", "slow", "-crf", str(crf), "-profile:v", "high"]
    command += ["-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv"]
    command += ["-c:a", "aac", "-b:a", "320k", "-movflags", "+faststart", "-shortest", str(path)]
    return subprocess.Popen(command, stdin=subprocess.PIPE)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lang", nargs="+", default=["zh", "en"], choices=WORDS)
    parser.add_argument("--stills", nargs="+", type=float, help="save only the frames at these times")
    parser.add_argument("--fonts", type=Path, default="C:/Windows/Fonts", help="where Noto's variable fonts are")
    args = parser.parse_args()
    films = {lang: Film(lang, args.fonts) for lang in args.lang}
    if args.stills:
        for t in args.stills:
            when, frame = next(shots(t))
            for lang, film in films.items():
                done = frame.copy()
                film.draw(done, when)
                cv2.imwrite(str(OUT / f"still-{t:g}-{lang}.png"), done[:, :, :3])
        return
    pipes = {}
    for lang in films:
        pipes[lang] = [
            encode(OUT / f"hatoba-a-million-{lang}.mp4", 1440, 15, OUT / "score.wav"),
            encode(OUT / f"hatoba-a-million-{lang}-1080p.mp4", 1080, 18, OUT / "score.wav"),
        ]
    for t, frame in shots():
        for lang, film in films.items():
            done = frame.copy()
            film.draw(done, t)
            for pipe in pipes[lang]:
                pipe.stdin.write(done.tobytes())
        if round(t * FPS) % 300 == 0:
            print(f"{t:.0f} s", flush=True)
    for pipe in (p for group in pipes.values() for p in group):
        pipe.stdin.close()
        if pipe.wait():
            raise SystemExit("ffmpeg failed")


if __name__ == "__main__":
    main()
