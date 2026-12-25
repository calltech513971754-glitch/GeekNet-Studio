#!/bin/bash
# Makes a release that GeekNet signed the latest one. SIGNED is "VERSION SIGNATURE". For publish.yml.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
read -r version signature <<< "$(tr '\n' ' ' <<< "$SIGNED")"
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "the line does not begin with a version" >&2; exit 1; }
work=$(mktemp -d)
mkdir "$work/new" "$work/now"
gh release download "v$version" -D "$work/new" -p geeknet-studio.tar.gz -p latest.json
{
    echo "-----BEGIN SSH SIGNATURE-----"
    tr -cd 'A-Za-z0-9+/=' <<< "$signature" | fold -w 70
    printf '\n-----END SSH SIGNATURE-----\n'
} > "$work/new/latest.json.sig"
gh release download -D "$work/now" -p geeknet-studio.tar.gz      # the latest: what the studios have
/usr/bin/python3 -I -B "$here/system/updater.py" check "$work/new" "$work/now/geeknet-studio.tar.gz"
gh release upload "v$version" "$work/new/latest.json.sig" --clobber
gh release edit "v$version" --prerelease=false --latest
echo "v$version is out"
