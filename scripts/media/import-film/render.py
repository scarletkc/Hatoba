"""Run with pnpm dev and the dependencies in scripts/media/requirements.txt."""
import argparse
import base64
from pathlib import Path
import subprocess
import sys
import tempfile

from playwright.sync_api import sync_playwright

from capture import capture

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from promo.render import serve

FPS = 30


def frame(page, time):
    data = page.evaluate("t => { film.draw(t); return film.canvas.toDataURL().split(',')[1] }", time)
    return base64.b64decode(data)


def encode(page, output):
    from score import soundtrack

    info = page.evaluate("({duration: film.duration, clicks: film.clicks})")
    frames = round(info["duration"] * FPS)
    with tempfile.TemporaryDirectory() as tmp:
        audio = Path(tmp) / "score.wav"
        soundtrack(info, audio)
        with subprocess.Popen([
            "ffmpeg", "-v", "error", "-y", "-f", "image2pipe", "-framerate", str(FPS),
            "-i", "-", "-i", str(audio), "-vf", "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p",
            "-c:v", "libx264", "-preset", "fast", "-crf", "16", "-color_range", "tv",
            "-colorspace", "bt709", "-color_trc", "bt709", "-color_primaries", "bt709",
            "-af", "loudnorm=I=-14:TP=-1.5:LRA=9", "-ar", "48000", "-c:a", "aac", "-b:a", "192k",
            "-movflags", "+faststart", str(output),
        ], stdin=subprocess.PIPE) as encoder:
            for i in range(frames):
                encoder.stdin.write(frame(page, i / FPS))
                if i % 120 == 0:
                    print(f"{i}/{frames}", flush=True)
        if encoder.returncode:
            raise SystemExit("ffmpeg failed")
    print(output)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--url", default="http://localhost:1420")
    parser.add_argument("--lang", choices=["zh", "en"], default="zh")
    parser.add_argument("--vertical", action="store_true", help="9:16 instead of 4:5")
    parser.add_argument("--reuse", action="store_true", help="use the last captures without pnpm dev")
    parser.add_argument("--stills", help="comma-separated times in seconds instead of a full render")
    parser.add_argument("--chromium", help="path to a local Chromium instead of Playwright's")
    args = parser.parse_args()
    out = HERE / "out"
    stem = "hatoba-import-" + args.lang + ("-vertical" if args.vertical else "")
    server = serve()
    with sync_playwright() as p:
        browser = p.chromium.launch(executable_path=args.chromium, args=["--font-render-hinting=none"])
        if not args.reuse:
            capture(browser, args.url, args.lang, out / args.lang)
        page = browser.new_page()
        page.on("pageerror", lambda e: print(e, flush=True))
        query = f"render&lang={args.lang}" + ("&vertical" if args.vertical else "")
        page.goto(f"http://127.0.0.1:{server.server_port}/scripts/media/import-film/index.html?{query}")
        page.wait_for_function("window.film")
        if args.stills:
            for t in map(float, args.stills.split(",")):
                (out / f"{stem}-{t:05.2f}.png").write_bytes(frame(page, t))
        else:
            encode(page, out / f"{stem}.mp4")
        browser.close()
    server.shutdown()


if __name__ == "__main__":
    main()
