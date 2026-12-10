#!/bin/sh
# Renders the social film: LEMO_OPUSCAR=<checkout> sh scripts/media/social-film/build.sh [en|zh]
# Writes out/hatoba-social-<lang>.mp4, or to $OUT when it is set.
set -e
FILM=$(cd "$(dirname "$0")" && pwd)
LIB=${LEMO_OPUSCAR:?set LEMO_OPUSCAR to a Lemo-Opuscar checkout}
LOCALE=${1:-en}
OUT=${OUT:-$FILM/out}
case "$LOCALE" in
  en) set -- ;;
  zh) set -- --q lang=zh ;;
  *) echo "usage: build.sh [en|zh]" >&2; exit 1 ;;
esac

# The page can only load what is inside its own folder, so the fonts and the app icon are copied in.
if [ ! -d "$FILM/assets/node_modules" ]; then
  mkdir -p "$FILM/assets"
  npm install --prefix "$FILM/assets" --no-save --no-audit --no-fund \
    @fontsource-variable/archivo@5.3.1 @fontsource-variable/inter@5.3.1 \
    @fontsource/cascadia-mono@5.3.1 @fontsource/noto-sans-sc@5.3.2
fi
cp "$FILM/../../../apps/desktop/src-tauri/app-icon.svg" "$FILM/assets/app-icon.svg"

mkdir -p "$OUT"
cd "$LIB"
node core/render/events.mjs "$FILM" --out "$OUT/events-$LOCALE.json" "$@"
.venv/bin/python "$FILM/mix.py" "$OUT/events-$LOCALE.json" "$OUT/mix-$LOCALE.wav"
node core/render/video.mjs "$FILM" --fps 24 --out "$OUT/picture-$LOCALE.mp4" "$@"
# Limited-range BT.709 is what players and upload pipelines assume for HD video, and the renderer's
# default is full range. The last argument turns off film grain, which smears flat UI surfaces.
LEMO_COLOR=bt709 sh core/render/mux.sh "$OUT/picture-$LOCALE.mp4" "$OUT/mix-$LOCALE.wav" "$OUT/hatoba-social-$LOCALE.mp4" 24 0
