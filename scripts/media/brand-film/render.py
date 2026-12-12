"""Render any time range, then concatenate the picture and lay back the stereo score."""

import argparse
import subprocess
import time

import cv2

from cut import draw
from studio import BASE, Studio

OUT = BASE / "out"
FPS = 60
DURATION = 26


def render(first, last, width, stills):
    s = Studio(width)
    if stills:
        for t in map(float, stills.split(",")):
            draw(s, t)
            im = cv2.cvtColor(s.finish(), cv2.COLOR_RGBA2BGR)
            cv2.imwrite(str(OUT / f"{t:06.3f}.png"), im)
        return
    a, b = round(first * FPS), round(last * FPS)
    clip = OUT / f"{a:04d}-{b:04d}.mp4"
    cmd = [
        "ffmpeg",
        "-v",
        "error",
        "-y",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "-s",
        f"{s.w}x{s.h}",
        "-r",
        str(FPS),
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
        "-color_range",
        "tv",
        "-c:v",
        "libx264",
        "-crf",
        "14",
        "-preset",
        "veryfast",
        "-threads",
        "2",
        str(clip),
    ]
    start = time.monotonic()
    with subprocess.Popen(cmd, stdin=subprocess.PIPE) as encoder:
        for i in range(a, b):
            draw(s, i / FPS)
            encoder.stdin.write(s.finish().tobytes())
            if (i - a) % 60 == 0:
                print(i, "/", b, round(time.monotonic() - start, 2), flush=True)
    if encoder.returncode:
        raise subprocess.CalledProcessError(encoder.returncode, cmd)
    print(clip, time.monotonic() - start, flush=True)


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("--size", type=int, default=1920)
    ap.add_argument("--stills")
    ap.add_argument("--start", type=float, default=0)
    ap.add_argument("--end", type=float, default=DURATION)
    args = ap.parse_args()
    OUT.mkdir(exist_ok=True)
    render(args.start, args.end, args.size, args.stills)
