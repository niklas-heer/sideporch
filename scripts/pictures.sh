#!/bin/sh
# Remakes the README's header (light and dark) and the picture link previews
# show, from scripts/pictures.html, the website's stylesheet and the newest
# close-up of a channel. mise run screenshots does this too, at its end.
#
# Needs node, cwebp (brew install webp) or ImageMagick's magick, and a
# Chromium: CHROME, or the headless shell Playwright installs.
set -eu
cd "$(dirname "$0")/.."
command -v node >/dev/null || { echo "pictures: needs node" >&2; exit 1; }
if command -v cwebp >/dev/null; then
  webp() { cwebp -quiet -q 88 "$1" -o "$2"; }
elif command -v magick >/dev/null; then
  webp() { magick "$1" -quality 88 "$2"; }
else
  echo "pictures: needs cwebp (brew install webp) or magick" >&2
  exit 1
fi

out=$(mktemp -d)
modules=$(mktemp -d)
trap 'rm -rf "$out" "$modules" scripts/node_modules' EXIT HUP INT TERM
# playwright-core, for this run only. Node resolves the import from the
# script's directory, so link it there.
(cd "$modules" && npm init -y >/dev/null && npm install --silent --no-audit --no-fund playwright-core)
ln -sfn "$modules/node_modules" scripts/node_modules
node scripts/pictures.mjs "$out"

webp "$out/header.png" website/static/header.webp
webp "$out/header-dark.png" website/static/header-dark.webp
cp "$out/og.png" website/static/og.png
echo "Wrote website/static/header.webp, header-dark.webp and og.png"
