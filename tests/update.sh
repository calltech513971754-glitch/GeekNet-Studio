#!/bin/bash
# On a computer that may be thrown away, with systemd: installs the studio, updates it to a version
# that works, then to one that does not, and checks that the working one is back. Run as root.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
releases=/srv/releases
status=/var/lib/geeknet-studio-update/status.json

healthy() { curl -skf --max-time 5 https://127.0.0.1:8480/api/health || true; }
until_says() {      # COMMAND WORDS: wait for the words in what the command prints
    for _ in $(seq 200); do
        if $1 | grep -qF "$2"; then echo "ok: $2"; return; fi
        sleep 1
    done
    echo "never: $2" >&2
    $1 || true
    journalctl --no-pager -u geeknet-studio -u geeknet-studio-update | tail -60
    exit 1
}
offer() {           # VERSION: put a version where the updater looks
    sed -i "s/^VERSION = \"[0-9.]*\"/VERSION = \"$1\"/" "$work/studio/__init__.py"
    sh "$work/release.sh" $releases
}

work=$(mktemp -d)
cp -r "$here/." "$work"
sed -i "s,^RELEASE = .*,RELEASE = \"file://$releases/\"," "$work/system/updater.py"
sh "$work/install.sh" --image
# Nobody can answer the questions of the first start here.
systemctl disable geeknet-studio-first.service
systemctl start geeknet-studio.service geeknet-studio-update.path
until_says healthy '"ok": true'
grep "Setup code" /run/geeknet-studio/console.issue

ask() { runuser -u geeknet-studio -- touch /var/lib/geeknet-studio/updates/install; }
offer 99.0.0
ask
until_says "cat $status" '"result": "installed"'
until_says healthy 99.0.0

echo 'raise SystemExit("this version does not work")' > "$work/studio/server.py"
offer 99.0.1
ask
until_says "cat $status" '"result": "failed"'
until_says healthy 99.0.0
systemctl is-active geeknet-studio.service geeknet-studio-update.path
