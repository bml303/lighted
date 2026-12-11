#!/bin/sh
# Make the Mac's app icon from lighted's SVG icon:
#   scripts/macos-icon.sh
# writes assets/macos/lighted.icns. Needs rsvg-convert (Homebrew: librsvg)
# and the system's iconutil. The icon is kept in the repository, so a
# release does not need this; run it when the SVG changes.
#
# A Mac's icons sit on a grid: the rounded square takes about 80% of the
# canvas (824 of 1024 points), with room around it for its shadow. The
# SVG's square takes 112 of 128, so it is scaled down into that grid,
# with a soft shadow below.
set -eu

cd "$(dirname "$0")/.."
svg=assets/desktop/io.github.bml303.lighted.svg
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# The SVG's drawing, scaled about its centre (112 → 103 of 128), over a
# shadow of its square.
inner=$(sed -e '1,/<svg/d' -e '/<\/svg>/d' "$svg")
cat > "$work/icon.svg" <<SVG
<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128" viewBox="0 0 128 128">
  <defs>
    <filter id="shadow" x="-20%" y="-20%" width="140%" height="140%">
      <feGaussianBlur stdDeviation="2.2"/>
    </filter>
  </defs>
  <g transform="translate(64 64) scale(0.9196) translate(-64 -64)">
    <rect x="8" y="10.5" width="112" height="112" rx="24" fill="#000" fill-opacity="0.35" filter="url(#shadow)"/>
    $inner
  </g>
</svg>
SVG

set=$work/lighted.iconset
mkdir "$set"
for size in 16 32 128 256 512; do
    rsvg-convert -w $size -h $size "$work/icon.svg" -o "$set/icon_${size}x${size}.png"
    double=$((size * 2))
    rsvg-convert -w $double -h $double "$work/icon.svg" -o "$set/icon_${size}x${size}@2x.png"
done
iconutil -c icns "$set" -o assets/macos/lighted.icns
echo assets/macos/lighted.icns
