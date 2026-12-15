#!/bin/sh
# 릴리스 빌드 후 target/release/gitnamoo.app 번들을 만든다(앱 아이콘 포함).
# 사용: scripts/bundle-macos.sh [--universal] [--install]
#   --universal: Apple Silicon(arm64)과 Intel(x86_64)을 한 앱에 담는다(배포용)
#   --install:   /Applications 에 복사
set -eu
export PATH="$HOME/.cargo/bin:$PATH"
cd "$(dirname "$0")/.."

universal=false
install=false
for arg in "$@"; do
  case "$arg" in
    --universal) universal=true ;;
    --install) install=true ;;
    *) echo "알 수 없는 옵션: $arg" >&2; exit 2 ;;
  esac
done

if $universal; then
  for t in aarch64-apple-darwin x86_64-apple-darwin; do
    cargo build --release -p gitnamoo-app --target "$t"
  done
  mkdir -p target/release
  lipo -create -output target/release/gitnamoo \
    target/aarch64-apple-darwin/release/gitnamoo \
    target/x86_64-apple-darwin/release/gitnamoo
else
  cargo build --release -p gitnamoo-app
fi

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)
app=target/release/gitnamoo.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/gitnamoo "$app/Contents/MacOS/gitnamoo"
cp crates/gitnamoo-app/assets/appicon/AppIcon.icns "$app/Contents/Resources/AppIcon.icns"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>gitnamoo</string>
  <key>CFBundleDisplayName</key><string>gitnamoo</string>
  <key>CFBundleIdentifier</key><string>dev.gitnamoo.app</string>
  <key>CFBundleExecutable</key><string>gitnamoo</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSPrincipalClass</key><string>NSApplication</string>
</dict>
</plist>
PLIST

# 로컬 실행용 ad-hoc 서명
codesign --force --sign - "$app" >/dev/null 2>&1 || true
echo "→ $app"

if $install; then
  rm -rf /Applications/gitnamoo.app
  cp -R "$app" /Applications/
  echo "→ /Applications/gitnamoo.app"
fi
