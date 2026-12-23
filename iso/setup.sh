#!/bin/sh
# Runs inside the new system, at the end of the installation. It needs no internet.
set -eu
disc=/mnt/geeknet
export DEBIAN_FRONTEND=noninteractive
packages=$(cat "$disc/geeknet-studio/system/packages.txt")

# The packages lie next to this file, on the same disc, so the disc itself is what is trusted.
list=$(mktemp -d)
mkdir "$list/debs"
ln -s "$disc"/debs/*.deb "$list/debs/"
cp "$disc/debs.index" "$list/debs/Packages"
echo "deb [trusted=yes] file:$list/debs ./" > "$list/sources.list"
offline() {
    apt-get -o Dir::Etc::sourcelist="$list/sources.list" -o Dir::Etc::sourceparts=/dev/null \
        -o Dir::State::lists="$list/lists" -o APT::Sandbox::User=root "$@"
}
mkdir -p "$list/lists/partial"
# With internet, the installer may already have put newer packages here that do not fit those on the disc.
# shellcheck disable=SC2086
if ! { offline update && offline install -y --no-install-recommends $packages; }; then
    apt-get update
    # shellcheck disable=SC2086
    apt-get install -y --no-install-recommends $packages
fi
rm -rf "$list"

sh "$disc/geeknet-studio/install.sh" --image
