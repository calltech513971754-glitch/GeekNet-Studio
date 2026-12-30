#!/bin/sh
# Makes the files of a release, which installed studios download: release.sh FOLDER [by-hand]
# With by-hand: a version without keys, which is only installed by hand and never becomes the latest release.
# The same program gives the same files on every computer, so their check code can be compared.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=$1
[ "${2:-}" = by-hand ] || grep -q '^geeknet ' "$here/system/signers" || { echo "system/signers has no key: studios with this version could not be updated" >&2; exit 1; }
mkdir -p "$out"
version=$(sed -n 's/^VERSION = "\([0-9.]*\)".*/\1/p' "$here/studio/__init__.py")
tar -C "$here" --exclude=__pycache__ --transform 's,^,geeknet-studio/,' --sort=name --owner=0 --group=0 --numeric-owner \
    --mode=u=rwX,go=rX --mtime='2026-01-01 00:00:00Z' --format=gnu \
    -cf - README.md install.sh studio system tests | gzip -9n > "$out/geeknet-studio.tar.gz"
sum=$(sha256sum "$out/geeknet-studio.tar.gz" | cut -d' ' -f1)
printf '{"version": "%s", "sha256": "%s"}\n' "$version" "$sum" > "$out/latest.json"
echo "check code of $version: $(echo "$sum" | cut -c1-20 | sed 's/..../&-/g; s/-$//')" >&2
echo "$version"
