#!/bin/sh
# Renders the social film: LEMO_OPUSCAR=<checkout> sh scripts/media/social-film/build.sh [en|zh]
# Writes out/hatoba-social-<lang>.mp4, or to $OUT when it is set.
set -e
FILM=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$FILM/../../.." && pwd)
LIB=${LEMO_OPUSCAR:?set LEMO_OPUSCAR to a Lemo-Opuscar checkout}
LOCALE=${1:-en}
OUT=${OUT:-$FILM/out}
case "$LOCALE" in
  en) set -- ;;
  zh) set -- --q lang=zh ;;
  *) echo "usage: build.sh [en|zh]" >&2; exit 1 ;;
esac
SNAPSHOTS=$REPO/scripts/media/promo/out/snapshots/$LOCALE
ICONS=$REPO/packages/ui/node_modules/@phosphor-icons/web/src
if [ ! -f "$SNAPSHOTS/ai-done.html" ]; then
  echo "no snapshots in $SNAPSHOTS: run scripts/media/promo/capture.py first" >&2
  exit 1
fi
if [ ! -f "$ICONS/regular/Phosphor.woff2" ]; then
  echo "no icon font in $ICONS: run pnpm install first" >&2
  exit 1
fi

# The page can only load what is inside its own folder, so everything it shows is copied in: the
# fonts, the app icon, the app's icon font, and the snapshots of the app.
if [ ! -d "$FILM/assets/node_modules" ]; then
  mkdir -p "$FILM/assets"
  npm install --prefix "$FILM/assets" --no-save --no-audit --no-fund \
    @fontsource-variable/archivo@5.3.1 @fontsource-variable/inter@5.3.1 \
    @fontsource/cascadia-mono@5.3.1 @fontsource/noto-sans-sc@5.3.2
fi
cp "$REPO/apps/desktop/src-tauri/app-icon.svg" "$FILM/assets/app-icon.svg"
mkdir -p "$FILM/assets/phosphor/regular" "$FILM/assets/phosphor/fill" "$FILM/assets/snapshots/$LOCALE"
cp "$ICONS/regular/Phosphor.woff2" "$FILM/assets/phosphor/regular/"
cp "$ICONS/fill/Phosphor-Fill.woff2" "$FILM/assets/phosphor/fill/"
cp "$SNAPSHOTS"/ai-*.html "$FILM/assets/snapshots/$LOCALE/"

mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
cd "$LIB"
node core/render/events.mjs "$FILM" --out "$OUT/events-$LOCALE.json" "$@"
.venv/bin/python "$FILM/mix.py" "$OUT/events-$LOCALE.json" "$OUT/mix-$LOCALE.wav"
node core/render/video.mjs "$FILM" --fps 60 --out "$OUT/picture-$LOCALE.mp4" "$@"
# Limited-range BT.709 is what players and upload pipelines assume for HD video, and the renderer's
# default is full range. The last argument turns off film grain, which smears flat UI surfaces.
LEMO_COLOR=bt709 sh core/render/mux.sh "$OUT/picture-$LOCALE.mp4" "$OUT/mix-$LOCALE.wav" "$OUT/hatoba-social-$LOCALE.mp4" 60 0
