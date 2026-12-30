#!/bin/sh
# Installs GeekNet Studio as a system service. Later versions arrive by themselves.
# With --image it asks nothing: the first administrator is then created in the browser.
set -eu

if [ "$(id -u)" -ne 0 ]; then
    echo "מריצים כך: sudo sh install.sh" >&2
    exit 1
fi
if ! command -v apt-get >/dev/null; then
    echo "המתקין מתאים לאובונטו ולדביאן." >&2
    exit 1
fi
here=$(cd "$(dirname "$0")" && pwd)
data=/var/lib/geeknet-studio
image=no
[ "${1:-}" = --image ] && image=yes

if [ $image = no ]; then apt-get update; fi
# shellcheck disable=SC2046
apt-get install -y --no-install-recommends $(cat "$here/system/packages.txt")

if ! id geeknet-studio >/dev/null 2>&1; then
    useradd --system --user-group --no-create-home --shell /usr/sbin/nologin geeknet-studio
fi
for group in video render; do
    if getent group "$group" >/dev/null; then usermod -aG "$group" geeknet-studio; fi
done
install -d -m 700 -o geeknet-studio -g geeknet-studio "$data"
/usr/bin/python3 -I -B "$here/system/updater.py" place "$here"

# FFmpeg gets camera addresses and stream keys on its command line, where every account on the
# computer could read them. From the next start on, an account sees only its own processes. The two
# system services that have to see the others are in a group of their own.
if ! grep -q '^proc[[:space:]]' /etc/fstab; then
    getent group geeknet-proc >/dev/null || groupadd --system geeknet-proc
    for service in systemd-logind polkit; do
        mkdir -p "/etc/systemd/system/$service.service.d"
        printf '[Service]\nSupplementaryGroups=geeknet-proc\n' > "/etc/systemd/system/$service.service.d/geeknet-studio.conf"
    done
    echo "proc /proc proc defaults,hidepid=2,gid=$(getent group geeknet-proc | cut -d: -f3) 0 0" >> /etc/fstab
fi

if [ $image = yes ]; then
    geeknet-studio network on
    systemctl enable geeknet-studio.service geeknet-studio-update.path geeknet-studio-first.service
    exit 0
fi
if [ ! -f "$data/users.json" ]; then
    geeknet-studio user
fi
if [ ! -f "$data/server.json" ]; then
    printf 'לפתוח את האולפן גם ממחשבים אחרים ברשת המקומית? (y/n) [n]: '
    read -r answer
    case "$answer" in
        [yY]*) geeknet-studio network on ;;
        *) geeknet-studio network off ;;
    esac
fi

if [ -d /run/systemd/system ]; then
    systemctl enable geeknet-studio.service geeknet-studio-update.path
    systemctl restart geeknet-studio.service geeknet-studio-update.path
fi

# Ubuntu publishes FFmpeg security fixes through Ubuntu Pro (free for personal use).
if command -v pro >/dev/null && ! dpkg-query -W -f '${Version}' ffmpeg | grep -q esm; then
    echo
    echo "חשוב: ל-FFmpeg במחשב הזה חסרים עדכוני אבטחה. מפעילים Ubuntu Pro (sudo pro attach) ואז: sudo apt upgrade"
fi

echo
port=$(sed -n 's/.*"port": \([0-9]*\).*/\1/p' "$data/server.json")
port=${port:-8480}
if grep -q '"network": true' "$data/server.json"; then
    echo "האולפן פועל. פותחים בדפדפן: https://$(hostname -I | cut -d' ' -f1):$port"
else
    echo "האולפן פועל. פותחים בדפדפן במחשב הזה: http://localhost:$port"
fi
