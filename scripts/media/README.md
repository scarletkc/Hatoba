# Update the screenshots, films, and social preview

The screenshots and the promo film use the browser frontend's mock backend. The website's English pages use the screenshots in `docs/media`, and its Chinese and Japanese pages the ones in `apps/site/src/assets/screenshots`. The promo film is in `docs/media` in English and Chinese, and the README opens with the English one.

Install Python 3, ffmpeg with libx264, and ffprobe. Run `pnpm install` at the repository root for the app, icons and website fonts. Start `pnpm dev`, then run these commands from the repository root in another terminal.

```sh
pip install -r scripts/media/requirements.txt
playwright install chromium
python scripts/media/screenshots.py                  # ai-assistant, ai-approval, dashboard, and sync-deploy PNGs
python scripts/media/screenshots.py --locale zh-CN   # the same in Chinese, and with --locale zh-TW or ja in Traditional Chinese or Japanese
```

### README film

The 62-second film follows a Tokyo host from search to the sidebar session list. It shows a file moved over SFTP, four approvals as the AI assistant fixes an nginx 502, the request returning 200, and resource usage on two hosts. The sync scene shows the choice of a Cloudflare account or a self-hosted server, then a Worker deployment.

If port 1420 is busy, start `pnpm --filter @hatoba/desktop exec vite --host 127.0.0.1 --port 14877` and add `--url http://127.0.0.1:14877` to the capture command. Capture both languages before rendering either one. Check the stills at the README's width of about 800 pixels.

```sh
python scripts/media/promo/capture.py
python scripts/media/promo/render.py --lang en --stills 1.5,3.8,7,9,14.8,19.5,22,24.5,26,29,33,37,40.5,42,47,51,55,59
python scripts/media/promo/render.py --lang zh --stills 1.5,3.8,7,9,14.8,19.5,22,24.5,26,29,33,37,40.5,42,47,51,55,59
```

For a browser preview, run `python -m http.server --bind 127.0.0.1` at the repository root and open `http://127.0.0.1:8000/scripts/media/promo/index.html`. Add `?lang=zh` for Chinese. The preview is silent.

Use gritz16's “Meet Me at the Lobby” for both cuts. Keep the MP3 outside the repository and replace `track.mp3` with its path. Despite the 120 BPM in the filename, the recording has a 94 BPM pulse. The commands below skip the first 60 ms and match it to the film's 120 BPM without changing pitch. Use `--out DIR` to preview a render before replacing the 1080p60 files in `docs/media`.

```sh
python scripts/media/promo/render.py --lang en --music track.mp3 --music-bpm 94 --music-offset -0.06
python scripts/media/promo/render.py --lang zh --music track.mp3 --music-bpm 94 --music-offset -0.06
python scripts/media/promo/render.py --small --from-master docs/media/hatoba-promo-en.mp4
```

GitHub plays the README video from an attachment. Drag `scripts/media/promo/out/hatoba-promo-en-small.mp4` (under 10 MB) into a GitHub comment box and replace the attachment URL in the README with the link GitHub gives you.

### Social film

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

### Port 22

This 28-second Chinese film takes an SSH connection out to sea. Render it on Linux with Python 3, g++ with C++17 and OpenMP, ffmpeg with libx264 and AAC, DejaVu Sans and Sans Mono, and the Noto Sans CJK Regular TTC. On Debian, the font packages are `fonts-dejavu-core` and `fonts-noto-cjk`. Run `pnpm install` at the repository root for the website font and SVG rasterizer. The render runs on the CPU and needs no desktop session, GPU or running app.

```sh
python3 -m pip install -r scripts/media/port-22/requirements.txt
python3 scripts/media/port-22/preview.py 960 2.7 6 16.5 24.3   # frame width in pixels, then times in seconds
python3 scripts/media/port-22/render.py                        # all shots, music, both MP4s and the cover
```

The first render caches the sky. Add `--shots 4 5 6` to the render command to replace just the whale shots. Once all shots are in `scripts/media/port-22/out/`, use `--assemble` to regenerate the music, exports and cover. Use `Hatoba-Port-22-X.mp4` for X and keep `Hatoba-Port-22-Master.mp4` for editing. The cover is `Hatoba-Port-22-Cover.png`. All outputs stay out of Git.

### Night Crossing

In this 25-second film, a terminal cursor becomes a lighthouse as a paper boat heads for shore. The film has no narration and uses the same cut in every language.

To render the picture and original score together, install DejaVu Sans, DejaVu Sans Mono and FFmpeg with libx264. Run these commands from the repository root with Python 3.

```sh
python -m pip install numpy scipy skia-python
python scripts/media/night-crossing/render.py
```

The film goes to `scripts/media/night-crossing/out/hatoba-night-crossing.mp4` and stays out of Git.

#### 3D cut

The 3D cut follows the paper boat from the waterline to the harbor. It shares the original score and adds sound cues for the lighthouse beam and pier lights.

In addition to the fonts and FFmpeg above, use Linux with g++, OpenMP and the Embree 4 development package (`libembree-dev` on Debian 13). Rendering runs on the CPU. The first run shares a sky cache with Port 22.

```sh
python3 -m pip install skia-python -r scripts/media/port-22/requirements.txt
python3 scripts/media/night-crossing/render_3d.py --stills 6.5 11 19
python3 scripts/media/night-crossing/render_3d.py
```

The stills and both MP4s go to `scripts/media/night-crossing/out/` and stay out of Git. Use `hatoba-night-crossing-3d.mp4` for the full-size film and `hatoba-night-crossing-3d-small.mp4` for sharing. After a full render, use `--assemble` to update the soundtrack and exports without rendering the scene again.

### Social preview

The repository's social preview, the image that links to the repository show, is `docs/media/social-preview.png`: the website's wordmark, tagline, and sea beside the `ai-assistant` screenshot, laid out in `scripts/media/social-preview/index.html`. After either changes, `python scripts/media/social-preview/render.py` writes it again without `pnpm dev`, and it goes to GitHub by hand, under **Social preview** in the repository's general settings.
