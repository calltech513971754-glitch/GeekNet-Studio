#!/bin/sh
# Runs inside the new system, at the end of the installation. It needs no internet.
set -eu
disc=/mnt/geeknet
export DEBIAN_FRONTEND=noninteractive
packages=$(cat "$disc/geeknet-studio/system/packages.txt")
for more in "$disc"/more/*/system/packages.txt; do
    [ ! -f "$more" ] || packages="$packages $(cat "$more")"
done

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
for more in "$disc"/more/*/install.sh; do
    [ ! -f "$more" ] || sh "$more" --image
done
systemctl disable ssh.socket ssh.service

# The installer writes down only what was connected during the installation. A cable that is connected
# later, or moved to another socket, has to work too. What is chosen for one interface comes before this.
cat > /etc/netplan/80-geeknet-studio-wired.yaml <<'END'
network:
  version: 2
  ethernets:
    zz-any-cable:
      match: {name: "e*"}
      dhcp4: true
      optional: true
END
chmod 600 /etc/netplan/80-geeknet-studio-wired.yaml
