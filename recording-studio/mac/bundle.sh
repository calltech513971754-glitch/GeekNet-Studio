#!/bin/sh
# Puts the program into an application for the Mac, and that into a ZIP.
#
#     sh mac/bundle.sh OUTPUT.zip
#
# It is signed only with itself, because there is no paid Apple account. So macOS asks once: System Settings, Privacy &
# Security, Open Anyway.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
output=$1
work=$(mktemp -d)
app="$work/GeekNet Recording.app"
version=$("$here/target/release/geeknet-recording" version)
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$work/icon.iconset"
cp "$here/target/release/geeknet-recording" "$app/Contents/MacOS/"
sed "s/VERSION/$version/" "$here/mac/Info.plist" > "$app/Contents/Info.plist"
cp -R "$here"/mac/*.lproj "$app/Contents/Resources/"
for size in 16 32 128 256 512; do
    sips -z $size $size "$here/mac/icon.png" --out "$work/icon.iconset/icon_${size}x${size}.png" >/dev/null
    sips -z $((size * 2)) $((size * 2)) "$here/mac/icon.png" --out "$work/icon.iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$work/icon.iconset" -o "$app/Contents/Resources/icon.icns"
codesign --force --sign - --identifier studio.geeknet.recording "$app"
# Of both halves: by itself it looks only at the one for this Mac, and Apple silicon starts nothing with a wrong signature.
codesign --verify --strict --all-architectures "$app"
ditto -c -k --keepParent "$app" "$output"
rm -rf "$work"
