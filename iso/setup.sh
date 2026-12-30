#!/bin/sh
# Runs inside the new system, at the end of the installation. It needs no internet.
set -eu
disc=/mnt/geeknet
export DEBIAN_FRONTEND=noninteractive
packages="openssh-server $(cat "$disc/geeknet-studio/system/packages.txt")"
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
# With internet, the installer may already have put newer packages here that do not fit those on the disc. The disc only
# adds: what would take away a package of Ubuntu's stops here, and the log says which.
# shellcheck disable=SC2086
if ! { offline update && offline install -y --no-install-recommends --no-remove $packages; }; then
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

# Ubuntu installs security updates by itself, soon after the computer was switched on, and then starts every service anew
# that uses a library from them. A stream is not broken off for that. The studio uses them from its next start.
mkdir -p /etc/needrestart/conf.d
echo '$nrconf{override_rc}{qr(^geeknet-studio)} = 0;' > /etc/needrestart/conf.d/geeknet-studio.conf

# At its first start Ubuntu writes the keys of SSH and more over the first screen of the studio, while it asks for its
# address. All of that is in the log too.
cat > /etc/cloud/cloud.cfg.d/80-geeknet-studio.cfg <<'END'
output: {all: ">> /var/log/cloud-init-output.log"}
ssh: {emit_keys_to_console: false}
no_ssh_fingerprints: true
END

# The service that asks for the address, once, keeps the login off the screen while it asks. systemd leaves the login out at
# every later start too, and with it the addresses and the setup codes above it. This one brings them back.
cat > /etc/systemd/system/geeknet-screen.service <<'END'
[Unit]
Description=The screen of this computer shows where the studios open
ConditionPathExists=/var/lib/geeknet-studio-update/network-chosen
After=geeknet-studio.service geeknet-recording.service

[Service]
Type=oneshot
ExecStartPre=-/usr/bin/timeout 30 /bin/sh -c 'until ip -4 -br address show up scope global | grep -q .; do sleep 1; done; for text in /etc/issue.d/geeknet-*.issue; do until [ -s "$$text" ]; do sleep 1; done; done'
ExecStart=/usr/bin/systemctl --no-block start getty@tty1.service

[Install]
WantedBy=multi-user.target
END
systemctl enable geeknet-screen.service

# A studio on a laptop works on with its lid closed, and no key of a keyboard sends it to sleep.
mkdir -p /etc/systemd/logind.conf.d
cat > /etc/systemd/logind.conf.d/80-geeknet-studio.conf <<'END'
[Login]
HandleLidSwitch=ignore
HandleSuspendKey=ignore
HandleHibernateKey=ignore
END
