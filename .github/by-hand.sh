set -euxo pipefail
here=$PWD; w=/srv/try; mkdir -p $w  # not in /tmp: the updater has a /tmp of its own
healthy() { for _ in $(seq 90); do curl -sk --max-time 5 https://127.0.0.1:8480/api/health | grep -F "$1" && return; sleep 1; done; journalctl --no-pager -u geeknet-studio-update -u geeknet-studio | tail -40; exit 1; }
sh release.sh "$w/one" by-hand
(cd "$w/one" && tar -xzf geeknet-studio.tar.gz && sh geeknet-studio/install.sh --image)
systemctl disable geeknet-studio-first.service
systemctl start geeknet-studio.service geeknet-studio-update.path
healthy '"version": "0.15.2"'
runuser -u geeknet-studio -- sh -c 'cd /opt/geeknet-studio/current && /usr/bin/python3 -B -c "
from studio import store, support
store.Users(\"/var/lib/geeknet-studio\").set(\"tester\", \"a-long-password\", role=\"admin\")
print(\"keys\", support.Support.has_keys())"' | grep -F "keys False"
sha256sum /var/lib/geeknet-studio/users.json
# what an update would do now, if somebody asked for it
runuser -u geeknet-studio -- touch /var/lib/geeknet-studio/updates/install; sleep 8
healthy '"version": "0.15.2"'
# the next version, with keys, by hand
cp -r "$here" "$w/next"; cd "$w/next"
ssh-keygen -q -t ed25519 -N "" -C test -f "$w/key"
echo "geeknet namespaces=\"geeknet-studio-update\" $(cat "$w/key.pub")" >> system/signers
sed -i 's/^VERSION = .*/VERSION = "0.15.3"/' studio/__init__.py
sed -i "s,^RELEASE = .*,RELEASE = \"file://$w/three/\"," system/updater.py
sh release.sh "$w/two"
before=$(sha256sum < /var/lib/geeknet-studio/users.json)
(cd "$w/two" && tar -xzf geeknet-studio.tar.gz && sh geeknet-studio/install.sh < /dev/null)
healthy '"version": "0.15.3"'
[ "$before" = "$(sha256sum < /var/lib/geeknet-studio/users.json)" ]
# and from there by itself
sed -i 's/^VERSION = .*/VERSION = "0.15.4"/' studio/__init__.py
sh release.sh "$w/three"; ssh-keygen -q -Y sign -f "$w/key" -n geeknet-studio-update "$w/three/latest.json"; chmod -R a+rX "$w/three"
runuser -u geeknet-studio -- touch /var/lib/geeknet-studio/updates/install
healthy '"version": "0.15.4"'
echo "ALL GOOD"
