"""Render the 3D cut of Night Crossing."""

import argparse
import ctypes as ct
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import cv2
import numpy as np

import render as film
from mix_3d import soundtrack

BASE = Path(__file__).resolve().parent
OUT = BASE / "out"
PORT = BASE.parent / "port-22"
sys.path.append(str(PORT))
from preview import Sea, grade, load_sky, ptr, save_image


def compile_scene():
    OUT.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        target = Path(tmp) / "crossing.so"
        subprocess.run(
            [
                "g++",
                "-fPIC",
                "-shared",
                "-O3",
                "-march=native",
                "-ffast-math",
                "-fopenmp",
                "-std=c++17",
                str(BASE / "crossing.cpp"),
                "-l:libembree4.so.4",
                "-o",
                str(target),
            ],
            check=True,
        )
        scene = ct.CDLL(str(target))
    scene.render.restype = None
    load_sky(scene)
    return scene


def still(scene, sea, t, w):
    h = 2 * round(w * 816 / 3840)
    if t < 2.5 or t >= 21:
        return cv2.resize(film.frame(t).toarray()[:, :, 2::-1], (w, h))
    waves = sea.waves(t * 0.82) * 0.53
    pixels = np.empty((h, w, 3), np.float32)
    blur = np.empty((h, w), np.float32)
    scene.render(ct.c_float(t), w, h, ptr(waves), ptr(pixels), ptr(blur))
    if t < 13:
        soft = cv2.GaussianBlur(pixels, (0, 0), w * 0.0024)
        cv2.blendLinear(pixels, soft, 1 - blur, blur, pixels)
    result = grade(pixels)
    if t >= 18:
        plate = film.skia.Surface(film.W, film.H)
        canvas = plate.getCanvas()
        canvas.translate(-66, 0)
        canvas.clear(film.skia.ColorTRANSPARENT)
        film.prompt(canvas, t, True)
        rgba = plate.makeImageSnapshot().toarray(
            colorType=film.skia.ColorType.kRGBA_8888_ColorType
        )
        overlay = cv2.resize(rgba, (w, h))
        alpha = overlay[:, :, 3:4].astype(np.float32) * (
            film.ease((t - 18) * 3.2) / 255
        )
        result = (result * (1 - alpha) + overlay[:, :, :3] * alpha).astype(np.uint8)
    fade = film.ease((t - 2.5) / 0.42) * film.ease(21 - t)
    if fade < 1:
        result = cv2.addWeighted(
            result, fade, np.full_like(result, (4, 13, 33)), 1 - fade, 0
        )
    return result


def movie(scene, sea, target):
    cmd = [
        "ffmpeg",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgb24",
        "-s",
        f"{film.W}x{film.H}",
        "-r",
        str(film.FPS),
        "-i",
        "-",
        "-vf",
        "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p",
        "-colorspace",
        "bt709",
        "-color_primaries",
        "bt709",
        "-color_trc",
        "bt709",
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-threads",
        "2",
        "-crf",
        "15",
        str(target),
    ]
    start = time.monotonic()
    with subprocess.Popen(cmd, stdin=subprocess.PIPE) as proc:
        for n in range(film.SECONDS * film.FPS):
            image = still(scene, sea, n / film.FPS, film.W)
            proc.stdin.write(image.tobytes())
            if n % 24 == 0:
                print(n // 24, round(time.monotonic() - start, 1), flush=True)
    if proc.returncode:
        raise subprocess.CalledProcessError(proc.returncode, cmd)


def assemble(video):
    audio = OUT / "night-crossing-3d.wav"
    soundtrack(audio, film.SECONDS, film.KEYS)
    final = OUT / "hatoba-night-crossing-3d.mp4"
    subprocess.run(
        [
            "ffmpeg",
            "-loglevel",
            "error",
            "-y",
            "-i",
            video,
            "-i",
            audio,
            "-c:v",
            "copy",
            "-c:a",
            "aac",
            "-b:a",
            "256k",
            "-metadata",
            "title=Hatoba · Night Crossing 3D",
            "-movflags",
            "+faststart",
            final,
        ],
        check=True,
    )
    print(final)
    compact = OUT / "hatoba-night-crossing-3d-small.mp4"
    subprocess.run(
        [
            "ffmpeg",
            "-loglevel",
            "error",
            "-y",
            "-i",
            final,
            "-vf",
            "scale=1280:-2:flags=lanczos",
            "-c:v",
            "libx264",
            "-b:v",
            "2650k",
            "-maxrate",
            "2800k",
            "-bufsize",
            "3600k",
            "-c:a",
            "aac",
            "-b:a",
            "160k",
            "-movflags",
            "+faststart",
            compact,
        ],
        check=True,
    )
    print(compact)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--stills", nargs="+", type=float)
    mode.add_argument("--assemble", action="store_true")
    args = parser.parse_args()
    video = OUT / "night-crossing-3d-silent.mp4"
    if not args.assemble:
        scene = compile_scene()
        sea = Sea()
        if args.stills:
            for t in args.stills:
                save_image(OUT / f"view-{t:g}.png", still(scene, sea, t, 960))
            sys.exit()
        partial = video.with_suffix(".partial.mp4")
        movie(scene, sea, partial)
        partial.replace(video)
    assemble(video)
