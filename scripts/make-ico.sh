#!/usr/bin/env bash
# Build the Windows icon (AppIcon.ico) from logo.svg: PNG images at 16–256px
# packed into one .ico. Needs rsvg-convert (brew install librsvg) and python3.
set -euo pipefail
cd "$(dirname "$0")/../crates/gitnamoo-app/assets/appicon"
tmp=$(mktemp -d)
for s in 16 24 32 48 64 128 256; do
  rsvg-convert -w "$s" -h "$s" logo.svg -o "$tmp/$s.png"
done
python3 - "$tmp" AppIcon.ico <<'PY'
import struct, sys, os
src, out = sys.argv[1], sys.argv[2]
sizes = [16, 24, 32, 48, 64, 128, 256]
pngs = [open(os.path.join(src, f"{s}.png"), "rb").read() for s in sizes]
header = struct.pack("<HHH", 0, 1, len(sizes))
offset = 6 + 16 * len(sizes)
entries, data = b"", b""
for s, png in zip(sizes, pngs):
    entries += struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(png), offset + len(data))
    data += png
open(out, "wb").write(header + entries + data)
PY
rm -rf "$tmp"
echo "AppIcon.ico 를 만들었습니다."
