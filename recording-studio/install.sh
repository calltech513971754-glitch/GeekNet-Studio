#!/bin/sh
# Installs GeekNet Recording Studio as a system service, or a newer version of it, on Ubuntu and Debian.
#
#     sudo sh install.sh             asks whether other computers of the network may open it
#     sudo sh install.sh --image     asks nothing: for the installation disc
#     sudo sh install.sh --back      goes back to the version before
#
# The program lies beside this file. It never updates itself. A newer version that does not start goes back to the
# one before by itself, and nothing is changed while a recording runs.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
home=/opt/geeknet-recording
data=/var/lib/geeknet-recording

if [ "$(id -u)" -ne 0 ]; then
    echo "sudo sh install.sh" >&2
    exit 1
fi

port() {
    found=$(sed -n 's/.*"port": *\([0-9][0-9]*\).*/\1/p' "$data/server.json" 2>/dev/null || true)
    echo "${found:-8490}"
}

health() {
    curl -sk --max-time 3 "https://127.0.0.1:$(port)/api/health" 2>/dev/null || curl -s --max-time 3 "http://127.0.0.1:$(port)/api/health" 2>/dev/null || true
}

switch() {
    # The files first and then the name that leads to them. A power cut would leave an empty program behind the new name.
    sync
    ln -sfn "releases/$1" "$home/next"
    mv -T "$home/next" "$home/current"
    sync
}

running=no
[ -d /run/systemd/system ] && running=yes
if [ $running = yes ] && health | grep -q '"recording":true'; then
    echo "The studio is recording now. Stop the recording first." >&2
    exit 1
fi

before=$(basename "$(readlink "$home/current" 2>/dev/null || true)")
if [ "${1:-}" = --back ]; then
    version=$(cat "$home/before" 2>/dev/null || true)
    [ -n "$version" ] && [ -x "$home/releases/$version/geeknet-recording" ] || { echo "There is no version before this one." >&2; exit 1; }
    before=
else
    if [ "${1:-}" != --image ]; then
        command -v apt-get >/dev/null || { echo "This is for Ubuntu and Debian." >&2; exit 1; }
        apt-get update || true
        # Only what is missing, after the updates that Ubuntu may be installing just now. After newer packages it would start
        # every service anew that uses a library from them, and with it a studio that is streaming on this computer.
        # A studio without the internet is updated all the same, when the program finds what it cannot do without.
        # shellcheck disable=SC2046
        NEEDRESTART_SUSPEND=1 apt-get install -y --no-install-recommends --no-upgrade -o DPkg::Lock::Timeout=600 \
            curl $(cat "$here/system/packages.txt") ||
            echo "Not every package could be installed. Run this again when the computer has internet." >&2
    fi
    # It needs the sound library from there even to say this.
    version=$("$here/geeknet-recording" version)
    if ! id geeknet-recording >/dev/null 2>&1; then
        useradd --system --user-group --no-create-home --shell /usr/sbin/nologin geeknet-recording
    fi
    getent group audio >/dev/null && usermod -aG audio geeknet-recording
    install -d -m 700 -o geeknet-recording -g geeknet-recording "$data"
    install -d -m 755 "$home" "$home/releases" "$home/releases/$version"
    install -m 755 "$here/geeknet-recording" "$home/releases/$version/geeknet-recording.new"
    mv "$home/releases/$version/geeknet-recording.new" "$home/releases/$version/geeknet-recording"
    install -m 644 "$here/system/geeknet-recording.service" /etc/systemd/system/geeknet-recording.service
    install -m 755 "$here/system/geeknet-recording" /usr/local/bin/geeknet-recording
    install -d -m 755 /etc/issue.d
    ln -sfn /run/geeknet-recording/console.issue /etc/issue.d/geeknet-recording.issue
    # Ubuntu installs security updates by itself, soon after the computer was switched on, and then starts every service
    # anew that uses a library from them. This one goes on, because it may record, and uses them from its next start.
    install -d -m 755 /etc/needrestart/conf.d
    echo '$nrconf{override_rc}{qr(^geeknet-recording)} = 0;' > /etc/needrestart/conf.d/geeknet-recording.conf
fi
switch "$version"

network() {
    runuser -u geeknet-recording -- env STATE_DIRECTORY=$data "$home/current/geeknet-recording" network "$1" >/dev/null
}

if [ "${1:-}" = --image ]; then
    network on
    systemctl enable geeknet-recording.service
    exit 0
fi
if [ ! -f "$data/server.json" ]; then
    printf 'Let other computers of this network open the studio? (y/n) [n]: '
    read -r answer
    case "$answer" in
        [yY]*) network on ;;
        *) network off ;;
    esac
fi
[ $running = yes ] || exit 0

systemctl daemon-reload
systemctl enable --quiet geeknet-recording.service
systemctl restart geeknet-recording.service
tries=0
until health | grep -q "\"version\":\"$version\""; do
    tries=$((tries + 1))
    if [ $tries -gt 20 ]; then
        echo "Version $version does not answer." >&2
        if [ -n "$before" ] && [ "$before" != "$version" ]; then
            switch "$before"
            systemctl restart geeknet-recording.service
            echo "Version $before is back." >&2
        fi
        exit 1
    fi
    sleep 1
done
[ -z "$before" ] || [ "$before" = "$version" ] || echo "$before" > "$home/before"
sync

if [ -f /run/geeknet-recording/console.issue ]; then
    sed "s/\\\\4/$(hostname -I | cut -d' ' -f1)/" /run/geeknet-recording/console.issue
fi
echo "GeekNet Recording Studio $version runs."
