#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
[[ $(uname -sm) == 'Linux x86_64' ]] || { echo 'AppImage packaging requires x86_64 Linux.' >&2; exit 1; }
out=${CARGO_TARGET_DIR:-target}
mkdir -p "$out/tools"
# Check both upstream artifacts before executing or embedding them.
fetch() {
    local path="$out/tools/$1" url=$2 sha=$3
    if ! echo "$sha  $path" | sha256sum --check --status 2>/dev/null; then
        curl -fLsS --retry 2 "$url" -o "$path.tmp"
        echo "$sha  $path.tmp" | sha256sum --check
        mv "$path.tmp" "$path"
    fi
}
fetch appimagetool https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage e8c1169c4af66c3184d7ee110713d4be04befe671fa358e2c1591ee840553b03
fetch runtime-x86_64 https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-x86_64 617aa77314d57c8b8e4fae9c3f0b35af7b30d5529cb69e98f64f92510ed98a46
chmod +x "$out/tools/appimagetool"
make native
app=$(mktemp -d "$out/Kayber.AppDir.XXXXXX")
trap 'rm -rf "$app"' EXIT
chmod 755 "$app"
install -Dm755 "$out/release/keybr-rs" "$app/usr/bin/keybr-rs"
ln -s usr/bin/keybr-rs "$app/AppRun"
sed 's|^Exec=.*|Exec=keybr-rs|' packaging/keybr-rs.desktop > "$app/keybr-rs.desktop"
rsvg-convert -w 256 -h 256 packaging/keybr-rs.svg -o "$app/keybr-rs.png"
ARCH=x86_64 "$out/tools/appimagetool" --appimage-extract-and-run \
    --runtime-file "$out/tools/runtime-x86_64" "$app" "$out/Kayber-x86_64.AppImage"
