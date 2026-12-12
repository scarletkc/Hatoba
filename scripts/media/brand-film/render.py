"""Render the Hatoba SSH film or rebuild it from seven sections and an original stereo score."""

import argparse
import subprocess
import time
from itertools import pairwise

import cv2

from cut import draw
from score import compose
from studio import BASE, Studio

OUT = BASE / "out"
FPS = 60
DURATION = 26

CUTS = [round(t * FPS) for t in (0, 7, 10.5, 12, 15.5, 18.5, 22.5, DURATION)]
PARTS = list(pairwise(CUTS))


def clip(a, b):
    return OUT / f"{a:04d}-{b:04d}.mp4"


def render(s, a, b):
    target = clip(a, b)
    temp = target.with_suffix(".partial.mp4")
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
        str(temp),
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
    temp.replace(target)
    print(target, time.monotonic() - start, flush=True)


def assemble():
    parts = [clip(a, b) for a, b in PARTS]
    for part in parts:
        if not part.is_file():
            raise FileNotFoundError(part)
    playlist = OUT / "parts.txt"
    playlist.write_text("".join(f"file '{part.name}'\n" for part in parts))
    track = OUT / "score.wav"
    compose(track, DURATION)
    film = OUT / "hatoba-ssh-zh.mp4"
    subprocess.run(
        [
            "ffmpeg",
            "-v",
            "error",
            "-y",
            "-f",
            "concat",
            "-i",
            str(playlist),
            "-i",
            str(track),
            "-c:v",
            "copy",
            "-af",
            "volume=-1.5dB",
            "-ar",
            "48000",
            "-c:a",
            "aac",
            "-b:a",
            "256k",
            "-movflags",
            "+faststart",
            "-metadata",
            "title=Hatoba | 开源 SSH 客户端",
            str(film),
        ],
        check=True,
    )
    print(film)


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    mode = ap.add_mutually_exclusive_group()
    mode.add_argument("--part", type=int, choices=range(1, len(PARTS) + 1), help="render just one section")
    mode.add_argument("--stills", help="comma-separated times in seconds")
    mode.add_argument("--assemble", action="store_true", help="reuse the rendered sections and rebuild the score")
    args = ap.parse_args()
    OUT.mkdir(exist_ok=True)
    if args.assemble:
        assemble()
        return
    s = Studio(1920)
    if args.stills:
        for t in map(float, args.stills.split(",")):
            draw(s, t)
            im = cv2.cvtColor(s.finish(), cv2.COLOR_RGBA2BGR)
            cv2.imwrite(str(OUT / f"{t:06.3f}.png"), im)
    elif args.part:
        render(s, *PARTS[args.part - 1])
    else:
        for a, b in PARTS:
            render(s, a, b)
        assemble()


if __name__ == "__main__":
    main()
