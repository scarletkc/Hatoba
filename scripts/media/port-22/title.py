"""Match-cut to the shipping icon and set the final lockup with the site's typeface."""

import subprocess
from functools import lru_cache
from io import BytesIO
from pathlib import Path

import cv2
import numpy as np
from fontTools.ttLib import TTFont
from PIL import Image, ImageDraw, ImageFont

SITE = Path(__file__).resolve().parents[3] / "apps/site"


def smooth(x):
    t = max(0, min(x, 1))
    return t * t * (3 - 2 * t)


@lru_cache(None)
def mark():
    data = subprocess.check_output(
        [
            "node",
            "-e",
            """require('sharp')('../desktop/src-tauri/app-icon.svg')
        .resize(1536,1536).ensureAlpha().raw().toBuffer().then(b=>process.stdout.write(b))""",
        ],
        cwd=SITE,
    )
    return np.frombuffer(data, np.uint8).reshape((1536, 1536, 4))


@lru_cache(None)
def word(text, color, weight):
    out = BytesIO()
    face = TTFont(SITE / "node_modules/@fontsource-variable/archivo/files/archivo-latin-wdth-normal.woff2")
    face.flavor = None
    face.save(out)
    out.seek(0)
    latin = ImageFont.truetype(out, 200)
    latin.set_variation_by_axes([weight, 125 if weight >= 750 else 100])
    chinese = ImageFont.truetype("NotoSansCJK-Regular.ttc", 200, index=2)
    im = Image.new("RGBA", (4000, 310))
    pen = ImageDraw.Draw(im)
    x = 28
    for ch in text:
        font = latin if ord(ch) < 256 else chinese
        pen.text((x, 239), ch, color + (255,), font=font, anchor="ls")
        x += font.getlength(ch) - (8 if weight >= 750 else 0)
    return np.asarray(im.crop(im.getbbox()))


def layer(image, sprite, x, y, width, opacity):
    if opacity <= 0:
        return
    h, w = image.shape[:2]
    size = max(1, round(w * width))
    graphic = cv2.resize(
        sprite, (size, round(size * sprite.shape[0] / sprite.shape[1])), interpolation=cv2.INTER_AREA
    )
    rows, cols = graphic.shape[:2]
    left, top = round(x * w - cols / 2), round(y * h - rows / 2)
    view = image[max(0, top) : min(h, top + rows), max(0, left) : min(w, left + cols)]
    src = graphic[max(-top, 0) : max(-top, 0) + view.shape[0], max(-left, 0) : max(-left, 0) + view.shape[1]]
    alpha = src[:, :, 3:4].astype("f") * (opacity / 255)
    view[:] = view * (1 - alpha) + src[:, :, :3] * alpha


@lru_cache(None)
def backdrop(w, h):
    y, x = np.mgrid[0:h, 0:w].astype("f")
    glow = np.exp(-((x / w - 0.5) ** 2 * 15 + (y / h - 0.18) ** 2 * 2.25))
    return (np.array([2, 4, 9]) + glow[:, :, None] * np.array([7, 15, 31])).astype("uint8")


def finish(image, t):
    h, w = image.shape[:2]
    cut = smooth((t - 24.22) / 0.66)
    image = cv2.addWeighted(image, 1 - cut, backdrop(w, h), cut, 0)
    u = smooth((t - 24.51) / 1.07)
    zoom = 1 - (1 - u) ** 2
    layer(image, mark(), 0.5, 0.5 - 0.235 * zoom, 0.509 - 0.394 * zoom, smooth((t - 23.84) / 0.91))
    alpha = smooth((t - 25.04) / 0.58)
    layer(image, word("Hatoba", (249, 251, 255), 800), 0.5, 0.528 + 0.083 * (1 - alpha), 0.251, alpha)
    tag = smooth((t - 25.24) / 0.54)
    layer(image, word("开源 SSH 客户端", (212, 229, 248), 580), 0.5, 0.698 + 0.054 * (1 - tag), 0.179, tag)
    layer(image, word("hatoba.fog.moe", (131, 197, 246), 540), 0.5, 0.894, 0.141, smooth((t - 25.46) / 0.49))
    return image


def poster_type(image):
    w = image.shape[1]
    dark = np.clip((np.arange(w) / w - 0.035) * 2.25, 0, 1)
    image[:] = image * (0.44 + 0.56 * dark[None, :, None])
    layer(image, mark(), 0.244, 0.292, 0.096, 1)
    layer(image, word("Hatoba", (251, 252, 255), 800), 0.244, 0.521, 0.271, 1)
    layer(image, word("开源 SSH 客户端", (221, 240, 255), 580), 0.244, 0.676, 0.171, 1)
    return image
