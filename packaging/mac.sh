#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
[[ $(uname -s) == Darwin ]] || { echo 'Run make mac on macOS with Xcode command line tools.' >&2; exit 1; }
command -v rsvg-convert >/dev/null || { echo 'Install librsvg with brew install librsvg.' >&2; exit 1; }
make native
out=${CARGO_TARGET_DIR:-target}
stage=$(mktemp -d "$out/keybr-mac.XXXXXX")
trap 'rm -rf "$stage"' EXIT
contents="$stage/Kayber.app/Contents"
icons="$stage/Kayber.iconset"
mkdir -p "$contents/MacOS" "$contents/Resources" "$icons"
install -m755 "$out/release/keybr-rs" "$contents/MacOS/keybr-rs"
for size in 16 32 128 256 512; do
    rsvg-convert -w "$size" packaging/keybr-rs.svg -o "$icons/icon_${size}x${size}.png"
    rsvg-convert -w "$((2 * size))" packaging/keybr-rs.svg -o "$icons/icon_${size}x${size}@2x.png"
done
iconutil -c icns "$icons" -o "$contents/Resources/Kayber.icns"
version=$(awk -F'"' '/^version = / {print $2; exit}' Cargo.toml)
cat > "$contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Kayber</string>
<key>CFBundleIdentifier</key><string>org.keybr-rs.desktop</string>
<key>CFBundleExecutable</key><string>keybr-rs</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleIconFile</key><string>Kayber.icns</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint "$contents/Info.plist"
codesign --force --sign - "$stage/Kayber.app"
codesign --verify --strict "$stage/Kayber.app"
mkdir "$stage/disk"
mv "$stage/Kayber.app" "$stage/disk/"
ln -s /Applications "$stage/disk/Applications"
dmg="$out/Kayber-$(uname -m).dmg"
hdiutil create -ov -format UDZO -volname Kayber -srcfolder "$stage/disk" "$dmg"
hdiutil verify "$dmg"
