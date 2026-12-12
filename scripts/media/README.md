# Update the screenshots, films, and social preview

The scripts in this folder capture the screenshots and the promo film's product shots from the browser frontend's mock backend. The website's English pages use the screenshots in `docs/media`, and its Chinese and Japanese pages the ones in `apps/site/src/assets/screenshots`. The promo film is in `docs/media` in English and Chinese, and the README opens with the English one. `?ai=showcase` in `apps/desktop/src/ipc/mock/ai.ts` scripts the AI conversation they show. They need Python 3 and ffmpeg with libx264. Start `pnpm dev`, then from the repository root:

```sh
pip install -r scripts/media/requirements.txt
playwright install chromium
python scripts/media/screenshots.py                  # ai-assistant, ai-approval, dashboard, and sync-deploy PNGs
python scripts/media/screenshots.py --locale zh-CN   # the same in Chinese, and with --locale zh-TW or ja in Traditional Chinese or Japanese
python scripts/media/promo/capture.py                # the app's states that the film shows, in English and Chinese
python scripts/media/promo/render.py --lang en --music track.mp3 --music-offset 0.37   # hatoba-promo-en.mp4, and --lang zh
```

`--out DIR` writes somewhere else for a look before replacing the files. GitHub doesn't play videos from the repository, so the README plays the English film from an attachment: `render.py --small`, with the same music options, writes a copy under the 10 MB that GitHub takes, and dragging it into a comment box on GitHub gives its link. The film is an animation in `scripts/media/promo/index.html`, which plays in a browser when the repository root is served (`python -m http.server`, then `/scripts/media/promo/index.html`), and `scripts/media/promo/sfx.py` synthesizes its sound effects. The music isn't in the repository: the films use gritz16's "Meet Me at the Lobby" (120 BPM), and `--music-offset 0.37` puts its downbeats on the film's beats.

The film for social posts is a separate 44-second animation in `scripts/media/social-film`, with its own score. It isn't in the repository: render it when a post needs it. The app in it is the promo film's capture, so run `capture.py` first. [Lemo-Opuscar](https://github.com/lemomo-ai/lemo-opuscar) renders it, so it needs a clone of that with its dependencies installed (`sh plugin/skills/lemo-opuscar/scripts/setup.sh deps` in the clone, which also names a tool that is missing or too old):

```sh
LEMO_OPUSCAR=~/lemo-opuscar sh scripts/media/social-film/build.sh      # scripts/media/social-film/out/hatoba-social-en.mp4
LEMO_OPUSCAR=~/lemo-opuscar sh scripts/media/social-film/build.sh zh   # hatoba-social-zh.mp4
```

The first run downloads its fonts from npm (Archivo, Inter, Cascadia Mono, and Noto Sans SC, under the SIL Open Font License) and the VCSL sample library that plays the marimba, vibraphone, and glockenspiel (CC0, about 290 MB). Its captions are the website's and the promo film's lines, in `COPY` at the top of `film.js`.

The 28-second film in `scripts/media/import-film` shows how to try Hatoba with one host from Xshell. It needs the Python packages, Chromium, ffmpeg and `pnpm dev` from the first section, plus a Chinese font such as Noto Sans CJK SC for the Chinese cut. Run from the repository root. The MP4s and captures go in `scripts/media/import-film/out` and stay out of Git.

```sh
python -B scripts/media/import-film/render.py                  # Chinese, 1080×1350
python -B scripts/media/import-film/render.py --lang en        # English, 1080×1350
python -B scripts/media/import-film/render.py --reuse --vertical  # Chinese, 1080×1920
python -B scripts/media/import-film/render.py --reuse --vertical --lang en
```

`--reuse` uses the last captures for that language, so you can stop `pnpm dev` between cuts. Omit it after the app changes. Add `--stills 6.5,16.5,22` to check individual frames in place of a full render.

The 26-second Chinese film in `scripts/media/brand-film` follows one SSH connection. It uses the desktop icon and the Chinese screenshots already in the repository. Install the workspace dependencies with `pnpm install`, then use Python 3.10 or newer, ffmpeg with libx264 and AAC, Noto Sans CJK (Regular and Bold TTC files), and OpenGL 3.3. On headless Linux, install Mesa EGL and `fonts-noto-cjk`. Mesa can render on the CPU.

```sh
python -m pip install -r scripts/media/brand-film/requirements.txt
python scripts/media/brand-film/render.py --stills 3.8,11.5,19.5  # PNGs at these times in seconds
python scripts/media/brand-film/render.py                          # out/hatoba-ssh-zh.mp4, 1920×1080 at 60 fps
```

For a revision, `--part N` renders one of the seven sections in order. Run `--assemble` with all seven in `scripts/media/brand-film/out` to regenerate the score and combine them. Keep the renders out of Git. For a smaller upload to X, run this from `scripts/media/brand-film`.

```sh
ffmpeg -v error -i out/hatoba-ssh-zh.mp4 -c:v libx264 -preset faster -crf 16 -g 120 -maxrate 24M -bufsize 36M -threads 2 -c:a copy -movflags +faststart out/hatoba-ssh-zh-x.mp4
```

The repository's social preview, the image that links to the repository show, is `docs/media/social-preview.png`: the website's wordmark, tagline, and sea beside the `ai-assistant` screenshot, laid out in `scripts/media/social-preview/index.html`. After either changes, `python scripts/media/social-preview/render.py` writes it again without `pnpm dev`, and it goes to GitHub by hand, under **Social preview** in the repository's general settings.
