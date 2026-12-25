#!/bin/bash
# On a computer that may be thrown away, with systemd: installs the studio, offers it versions that
# GeekNet did not sign, updates it to a signed version that works, then to one that does not, and
# checks that the working one is back. The keys are made here, for this test only. Run as root.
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
    sign geeknet
}
sign() {            # KEY: sign what is offered
    rm -f $releases/latest.json.sig
    ssh-keygen -q -Y sign -f "$keys/$1" -n geeknet-studio-update $releases/latest.json
}
refused() {         # WHAT: ask, and see that nothing was installed
    rm -f $status
    ask
    until_says "cat $status" '"refused"'
    until_says healthy "\"version\": \"$first\""
    [ "$(ls /opt/geeknet-studio/versions)" = "$first" ] || { echo "installed: $1" >&2; exit 1; }
    [ "$(systemctl show -p MainPID geeknet-studio.service)" = "$running" ] || { echo "the studio was stopped: $1" >&2; exit 1; }
    echo "refused: $1"
}

work=$(mktemp -d)
cp -r "$here/." "$work"
sed -i "s,^RELEASE = .*,RELEASE = \"file://$releases/\"," "$work/system/updater.py"
keys=$(mktemp -d)
for name in geeknet stranger; do ssh-keygen -q -t ed25519 -N "" -C "test only" -f "$keys/$name"; done
echo "geeknet namespaces=\"geeknet-studio-update\" $(cat "$keys/geeknet.pub")" >> "$work/system/signers"
sh "$work/install.sh" --image
# Nobody can answer the questions of the first start here.
systemctl disable geeknet-studio-first.service
systemctl start geeknet-studio.service geeknet-studio-update.path
until_says healthy '"ok": true'
grep "Setup code" /run/geeknet-studio/console.issue

ask() { runuser -u geeknet-studio -- touch /var/lib/geeknet-studio/updates/install; }
first=$(readlink /opt/geeknet-studio/current | cut -d/ -f2)
running=$(systemctl show -p MainPID geeknet-studio.service)

offer 98.0.0
sign stranger
refused "a whole version that a stranger signed"
sign geeknet
sed -i 's/98.0.0/98.0.1/' $releases/latest.json
refused "one that was changed after it was signed"
rm $releases/latest.json.sig
echo x > $releases/latest.json.sig
refused "one without a real signature"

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
