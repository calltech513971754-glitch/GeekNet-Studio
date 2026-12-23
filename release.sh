#!/bin/sh
# Makes the files of a release, which installed studios download: release.sh FOLDER
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=$1
mkdir -p "$out"
version=$(sed -n 's/^VERSION = "\([0-9.]*\)".*/\1/p' "$here/studio/__init__.py")
tar -C "$here" --exclude=__pycache__ --transform 's,^,geeknet-studio/,' --sort=name --owner=0 --group=0 --numeric-owner \
    -czf "$out/geeknet-studio.tar.gz" README.md install.sh studio system tests
sum=$(sha256sum "$out/geeknet-studio.tar.gz" | cut -d' ' -f1)
printf '{"version": "%s", "sha256": "%s"}\n' "$version" "$sum" > "$out/latest.json"
echo "$version"
