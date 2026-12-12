"""Render each shot independently so lighting changes only require one new take."""

import argparse
import subprocess
import time

from preview import OUT, Sea, compile_film, label, save_image, still
from score import compose
from title import poster_type

FPS = 24
W = 1920
H = 816
CUTS = (0, 3.5, 8, 11.5, 14, 19.5, 21.5, 25, 28)


def shot_path(index):
    return OUT / f"shot-{index}.mp4"


def shoot(index):
    lib = compile_film()
    sea = Sea()
    text = label()
    start, end = CUTS[index - 1 : index + 1]
    before = time.time()
    dest = shot_path(index)
    cmd = [
        "ffmpeg",
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgb24",
        "-s",
        f"{W}x{H}",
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
        "-c:v",
        "libx264",
        "-crf",
        "14",
        "-threads",
        "2",
        "-preset",
        "veryfast",
        str(dest.with_suffix(".partial.mp4")),
    ]
    with subprocess.Popen(cmd, stdin=subprocess.PIPE) as writer:
        for frame in range(round(start * FPS), round(end * FPS)):
            image = still(lib, sea, text, frame / FPS, W)
            writer.stdin.write(image.tobytes())
            if frame % 12 == 0:
                print(frame / FPS, end, round(time.time() - before, 2), flush=True)
    if writer.returncode:
        raise subprocess.CalledProcessError(writer.returncode, cmd)
    dest.with_suffix(".partial.mp4").replace(dest)
    print(dest, round(time.time() - before, 2))


def cover():
    poster = still(compile_film(), Sea(), label(), 16.49, W, poster=True)
    save_image(OUT / "Hatoba-Port-22-Cover.png", poster_type(poster))


def assemble():
    films = [shot_path(i) for i in range(1, len(CUTS))]
    for film in films:
        if not film.exists():
            raise FileNotFoundError(film)
    listing = OUT / "sequence.txt"
    listing.write_text("".join(f"file '{part.name}'\n" for part in films))
    audio = OUT / "sound.wav"
    compose(audio)
    master = OUT / "Hatoba-Port-22-Master.mp4"
    social = OUT / "Hatoba-Port-22-X.mp4"
    subprocess.run(
        [
            "ffmpeg",
            "-y",
            "-v",
            "error",
            "-f",
            "concat",
            "-i",
            str(listing),
            "-i",
            str(audio),
            "-c:v",
            "copy",
            "-af",
            "volume=-1.3dB",
            "-ar",
            "48000",
            "-c:a",
            "aac",
            "-b:a",
            "256k",
            "-metadata",
            "title=Hatoba · 22 号港",
            "-movflags",
            "+faststart",
            str(master),
        ],
        check=True,
    )
    print(f"{master} ({W}×{H} at {FPS} fps)", flush=True)
    subprocess.run(
        [
            "ffmpeg",
            "-y",
            "-v",
            "error",
            "-stats",
            "-i",
            str(master),
            "-c:v",
            "libx264",
            "-preset",
            "medium",
            "-crf",
            "16",
            "-maxrate",
            "23M",
            "-bufsize",
            "34M",
            "-g",
            "48",
            "-threads",
            "2",
            "-c:a",
            "copy",
            "-movflags",
            "+faststart",
            str(social),
        ],
        check=True,
    )
    print(social, flush=True)
    cover()


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    group = ap.add_mutually_exclusive_group()
    group.add_argument(
        "--shots", nargs="+", type=int, choices=range(1, len(CUTS)), help="render selected shots only"
    )
    group.add_argument(
        "--assemble",
        action="store_true",
        help="use the existing shots and regenerate the music and both exports",
    )
    args = ap.parse_args()
    if not args.assemble:
        for index in args.shots or range(1, len(CUTS)):
            shoot(index)
    if not args.shots:
        assemble()


if __name__ == "__main__":
    main()
