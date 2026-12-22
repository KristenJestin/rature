#!/usr/bin/env bash
# Composes the favicon, the marks and the icon of the social previews from icon.svg and
# icon-symbolic.svg of assets/brand, renders its PNGs, and copies the icon and its symbolic form to
# the launcher's icons in packaging/linux. The SVGs hold no text, only outlines, so no font is
# needed. Needs rsvg-convert (librsvg). All of it is committed: run this again after changing an SVG.
# usage: tools/brand.sh (from anywhere).
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd -P)
brand=$root/assets/brand
png=$brand/png

if ! command -v rsvg-convert >/dev/null; then
  echo "brand: rsvg-convert not found: install librsvg (its rsvg-convert tool)" >&2
  exit 1
fi

# The logo is drawn in icon.svg and icon-symbolic.svg alone: the others only place, size and colour it.
# The favicon: the icon's drawing larger on its tile, its edges on whole pixels at 16 pixels.
ink='<g fill="#161412">'
if ! grep -qF "$ink" "$brand/icon.svg" || ! grep -qF currentColor "$brand/icon-symbolic.svg"; then
  echo "brand: icon.svg or icon-symbolic.svg no longer reads as expected: update tools/brand.sh" >&2
  exit 1
fi
sed "s|$ink|${ink%>} transform=\"translate(-15.36 -24.64) scale(1.12)\">|" \
  "$brand/icon.svg" >"$brand/favicon.svg"
# The marks: the symbolic icon in the ink of a dark ground, then of a light one.
mark() {
  sed -e 's|width="16" height="16"|width="256" height="256"|' -e "s|currentColor|$1|" \
    "$brand/icon-symbolic.svg" >"$brand/$2.svg"
}
mark '#EDE6D8' mark
mark '#1B1A18' mark-on-light
# The social previews: the icon between its two comments, the rest of the file kept.
for name in social-preview social-preview-fr; do
  svg=$brand/$name.svg
  if ! grep -qxF '<!-- icon.svg -->' "$svg" || ! grep -qxF '<!-- /icon.svg -->' "$svg"; then
    echo "brand: $name.svg has lost the comments around its icon" >&2
    exit 1
  fi
  composed=$(awk '
    NR == FNR { if (!/<\/?svg|<title>/) icon = icon $0 "\n"; next }
    $0 == "<!-- /icon.svg -->" { inside = 0 }
    !inside { print }
    $0 == "<!-- icon.svg -->" { printf "%s", icon; inside = 1 }
  ' "$brand/icon.svg" "$svg")
  printf '%s\n' "$composed" >"$svg"
done

mkdir -p "$png"
for size in 128 256 512 1024; do
  rsvg-convert -w "$size" -h "$size" "$brand/icon.svg" -o "$png/icon-$size.png"
done
for size in 16 32 64; do
  rsvg-convert -w "$size" -h "$size" "$brand/favicon.svg" -o "$png/favicon-$size.png"
done
rsvg-convert -w 512 -h 512 "$brand/mark.svg" -o "$png/mark-512.png"
rsvg-convert -w 512 -h 512 "$brand/mark-on-light.svg" -o "$png/mark-on-light-512.png"
for name in social-preview social-preview-fr; do
  rsvg-convert -w 1280 -h 640 "$brand/$name.svg" -o "$png/$name.png"
done
icons=$root/packaging/linux/icons/hicolor
mkdir -p "$icons/scalable/apps" "$icons/symbolic/apps"
cp "$brand/icon.svg" "$icons/scalable/apps/rature.svg"
cp "$brand/icon-symbolic.svg" "$icons/symbolic/apps/rature-symbolic.svg"
