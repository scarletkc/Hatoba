"""Render the Microsoft Store logos: the 1:1 box art from the app icon and the 2:3 poster art from poster.html.

usage: python packaging/microsoft-store/render.py [--out DIR]

Needs Playwright's Chromium (pip install -r scripts/media/requirements.txt, then playwright install
chromium) and `pnpm install`, since the poster loads the website's font from its node_modules.
Writes box-art.png (2160×2160) and poster-art.png (1440×2160) next to this script.
"""
import argparse
import functools
import http.server
import mimetypes
import threading
from pathlib import Path

from playwright.sync_api import sync_playwright

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
FOLDER = HERE.relative_to(ROOT).as_posix()

# (file, page, width, height, transparent)
IMAGES = (
    # The icon as Windows shows it, its rounded corners transparent, at the larger size the Store takes.
    ("box-art.png", "apps/desktop/src-tauri/app-icon.svg", 2160, 2160, True),
    ("poster-art.png", f"{FOLDER}/poster.html", 1440, 2160, False),
)

for ext, kind in ((".svg", "image/svg+xml"), (".woff2", "font/woff2")):
    mimetypes.add_type(kind, ext)


class Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", type=Path, default=HERE)
    args = ap.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)

    # Served over HTTP rather than opened from disk, where the sea's masks fail the CORS check.
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Quiet, directory=str(ROOT)))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        with sync_playwright() as p:
            browser = p.chromium.launch(args=["--force-device-scale-factor=1", "--hide-scrollbars", "--font-render-hinting=none"])
            for name, page_path, width, height, transparent in IMAGES:
                page = browser.new_page(viewport={"width": width, "height": height}, device_scale_factor=1)
                page.goto(f"http://127.0.0.1:{server.server_port}/{page_path}", wait_until="load")
                page.evaluate("document.fonts.ready")
                out = args.out / name
                page.screenshot(path=str(out), omit_background=transparent)
                page.close()
                print(out)
            browser.close()
    finally:
        server.shutdown()


if __name__ == "__main__":
    main()
