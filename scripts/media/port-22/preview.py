import ctypes as ct
import subprocess
import sys
import time
from pathlib import Path

import cv2
import numpy as np
from PIL import Image, ImageDraw, ImageFont
from scipy.fft import irfft2

from title import finish

BASE = Path(__file__).resolve().parent
OUT = BASE / "out"
OUT.mkdir(exist_ok=True)


def compile_film():
    target = OUT / "port.so"
    if not target.exists() or any(
        p.stat().st_mtime > target.stat().st_mtime for p in [*BASE.glob("*.h"), BASE / "film.cpp"]
    ):
        subprocess.run(
            [
                "g++",
                "-shared",
                "-fPIC",
                "-march=native",
                "-O3",
                "-ffast-math",
                "-std=c++17",
                "-fopenmp",
                str(BASE / "film.cpp"),
                "-o",
                str(target),
            ],
            check=True,
        )
    lib = ct.CDLL(str(target))
    lib.frame.restype = None
    load_sky(lib)
    return lib


def load_sky(lib):
    lib.sky_table.restype = None
    path = OUT / "clouds.bin"
    gen = (
        not path.exists()
        or path.stat().st_size != 1024 * 3072 * 8
        or any((BASE / header).stat().st_mtime > path.stat().st_mtime for header in ("atmosphere.h", "sea.h"))
    )
    sky = np.empty((1024, 3072, 2), np.float32) if gen else np.fromfile(path, np.float32)
    if gen:
        lib.sky_table(ptr(sky), ct.c_bool(True))
        sky.tofile(path)
    sky = cv2.GaussianBlur(sky.reshape(1024, 3072, 2), (5, 5), 1.12)
    lib.sky_table(ptr(sky), ct.c_bool(False))


cv2.setNumThreads(2)


class Sea:
    """Deep water dispersion with a shared spectrum for displacement, slope and crests."""

    def __init__(self):
        rng = np.random.default_rng(825)
        x, z = np.meshgrid(np.fft.rfftfreq(512), np.fft.fftfreq(512))
        x = x * 8 * np.pi * 2
        z = z * 8 * np.pi * 2
        k = np.maximum(np.hypot(x, z), 0.001)
        amplitude = np.exp(-0.35 / (k * k)) * (abs(0.65 * x + 0.76 * z) / k + 0.14) / k**2
        data = (rng.normal(size=k.shape) + 1j * rng.normal(size=k.shape)) * amplitude
        self.start = (data * 0.123 / irfft2(data).std()).astype(np.complex64)
        self.speed = (np.sqrt(9.81 * k) * np.sign(0.65 * x + 0.76 * z)).astype("f")
        self.filters = np.array([np.ones_like(k), 1j * x, 1j * z, k], np.complex64)

    def waves(self, t):
        phase = self.start * np.exp(1j * self.speed * t)
        return np.ascontiguousarray(irfft2(self.filters * phase).transpose(1, 2, 0))


def ptr(x):
    return ct.c_void_p(x.ctypes.data)


def label():
    im = Image.new("L", (2400, 384))
    f = ImageFont.truetype("DejaVuSansMono-Bold.ttf", 332)
    for i, c in enumerate("ssh tokyo"):
        ImageDraw.Draw(im).text((120 + 240 * i, 178), c, 255, font=f, anchor="mm")
    number = Image.new("L", (1024, 1024))
    font = ImageFont.truetype("DejaVuSans-Bold.ttf", 996)
    ImageDraw.Draw(number).text((512, 484), "2", 255, font=font, anchor="mm")
    code = Image.new("L", (1024, 64))
    mono = ImageFont.truetype("DejaVuSansMono-Bold.ttf", 51)
    for i, c in enumerate("01$@>+/-=x#:%&[]"):
        ImageDraw.Draw(code).text((32 + 64 * i, 29), c, 255, font=mono, anchor="mm")
    return np.concatenate([np.asarray(img, np.float32).ravel() for img in (im, number, code)]) / 255


def grade(image):
    h, w = image.shape[:2]
    light = cv2.resize(image, (w // 4, h // 4), interpolation=cv2.INTER_AREA)
    highlight = np.maximum(0, light - 0.48)
    for radius, intensity, ratio in [(3, 0.21, 1), (15, 0.28, 1), (32, 0.17, 6)]:
        size = radius * w / 1440
        soft = cv2.GaussianBlur(highlight, (0, 0), size, sigmaY=size / ratio)
        image += cv2.resize(soft, (w, h)) * intensity
    image *= 1.14
    v = image * (2.51 * image + 0.03) / (image * (2.43 * image + 0.59) + 0.14)
    return np.clip(np.sqrt(np.maximum(0, v)) * 255, 0, 255).astype(np.uint8)


def still(lib, sea, glyphs, t, w, poster=False):
    h = 2 * round(w * 816 / 3840)
    if t >= 24.9:
        return finish(np.zeros((h, w, 3), np.uint8), t)
    image = np.empty((h, w, 3), np.float32)
    waves = sea.waves(t)
    lib.frame(ct.c_float(t), w, h, ptr(waves), ptr(glyphs), ptr(image), ct.c_bool(poster))
    result = grade(image)
    return finish(result, t) if t >= 23.84 else result


def save_image(path, image, params=()):
    if not cv2.imwrite(str(path), image[:, :, ::-1], params):
        raise OSError(f"Could not write {path}")


if __name__ == "__main__":
    start = time.time()
    lib = compile_film()
    sea = Sea()
    cmd = label()
    print("Ready", time.time() - start)
    for t in map(float, sys.argv[2:]):
        start = time.time()
        im = still(lib, sea, cmd, t, int(sys.argv[1]))
        save_image(OUT / f"{t:.3f}.jpg", im, [cv2.IMWRITE_JPEG_QUALITY, 96])
        print(t, time.time() - start)
