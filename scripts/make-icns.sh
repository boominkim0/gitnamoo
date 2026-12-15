#!/bin/sh
# 앱 아이콘 SVG → AppIcon.icns. 아이콘 SVG를 바꾼 뒤에만 다시 돌리면 된다(결과물은 저장소에 커밋).
# 필요: rsvg-convert (brew install librsvg), iconutil(macOS 기본)
set -eu
cd "$(dirname "$0")/.."
src=crates/gitnamoo-app/assets/appicon
tmp=$(mktemp -d)
set=$tmp/AppIcon.iconset
mkdir -p "$set"

render() { # <svg> <px> <파일명>
  rsvg-convert -w "$2" -h "$2" "$1" -o "$set/$3"
}

# 256px 이하는 작은 크기용 단순화판, 512px 이상은 상세판
for s in 16 32 128 256; do
  render "$src/icon-small.svg" "$s" "icon_${s}x${s}.png"
done
for s in 16 32 128; do
  render "$src/icon-small.svg" $((s * 2)) "icon_${s}x${s}@2x.png"
done
render "$src/icon.svg" 512 "icon_256x256@2x.png"
render "$src/icon.svg" 512 "icon_512x512.png"
render "$src/icon.svg" 1024 "icon_512x512@2x.png"

iconutil -c icns "$set" -o "$src/AppIcon.icns"
rm -rf "$tmp"
echo "→ $src/AppIcon.icns"
