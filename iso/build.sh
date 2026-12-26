#!/bin/bash
# Builds the installation disc: Ubuntu Server, without a desktop, with the studio inside.
#
#     sudo iso/build.sh OUTPUT.iso [WORK_FOLDER]
#
# It needs xorriso, squashfs-tools and dpkg-dev, 15 GB of disk, and runs on Ubuntu 24.04. An Ubuntu
# disc that is already in the work folder as base.iso is used after its checksum is checked.
#
# STUDIO=folder    takes the studio from there, and not from beside this folder
# TRIAL=yes        a studio without keys, for the owner to try: it says so itself, and it is never released
# MORE=folder      puts more programs on the disc: every folder in it has its install.sh and system/packages.txt
set -euo pipefail

RELEASE=24.04.5
CHECKSUM=97f3d7ffb032c3eb3b23d2c8be9cc76e60c2c1f2c0146ba5ba9fe01cafae0fd8
URL=https://releases.ubuntu.com/24.04/ubuntu-$RELEASE-live-server-amd64.iso
LIMIT=2147483648        # GitHub takes files smaller than 2 GiB

output=$(realpath "$1")
here=$(cd "$(dirname "$0")" && pwd)
studio=$(realpath "${STUDIO:-$here/..}")
more=${MORE:+$(realpath "$MORE")}
work=${2:-$(mktemp -d)}
mkdir -p "$work"
work=$(realpath "$work")
live=ubuntu-server-minimal.ubuntu-server.installer.squashfs
trial=${TRIAL:-no}
if ! grep -q '^geeknet ' "$studio/system/signers" && [ "$trial" != yes ]; then
    echo "system/signers has no key: studios from this disc could not be updated" >&2
    exit 1
fi
[ "$trial" != yes ] || [[ $output == *TRIAL* ]] || { echo "a trial has TRIAL in the name of its file" >&2; exit 1; }
cd "$work"

[ -f base.iso ] || curl -fL --retry 3 -o base.iso "$URL"
echo "$CHECKSUM  base.iso" | sha256sum -c

rm -rf disc live system apt
xorriso -osirrox on -indev base.iso -extract / disc 2>/dev/null
chmod -R u+w disc

# ---------------------------------------------------------------- the studio and its packages

# apt works out what is missing on top of the packages that the installer puts on every computer.
# The status file of the last layer lists them all.
unsquashfs -q -n -d system disc/casper/ubuntu-server-minimal.ubuntu-server.squashfs var/lib/dpkg/status >/dev/null
mkdir -p apt/state/lists/partial apt/cache/archives/partial
for part in noble noble-updates noble-security; do
    echo "deb [arch=amd64 signed-by=/usr/share/keyrings/ubuntu-archive-keyring.gpg] http://archive.ubuntu.com/ubuntu $part main universe"
done > apt/sources.list
options=(-o Dir::State="$work/apt/state" -o Dir::State::status="$work/system/var/lib/dpkg/status" -o Dir::Cache="$work/apt/cache"
    -o Dir::Etc::sourcelist="$work/apt/sources.list" -o Dir::Etc::sourceparts=/dev/null
    -o APT::Architecture=amd64 -o APT::Sandbox::User=root)
apt-get "${options[@]}" -qq update
# The installer itself puts on the server of SSH, from Ubuntu's disc. A server goes with one version of the client only, so
# this disc brings both, or a newer client would push the server off a computer that has no internet.
# shellcheck disable=SC2046
apt-get "${options[@]}" -qq install -y --download-only --no-install-recommends openssh-server $(cat "$studio/system/packages.txt" ${more:+"$more"/*/system/packages.txt})

mkdir -p disc/geeknet/debs disc/geeknet/geeknet-studio
cp -r "$studio/install.sh" "$studio/studio" "$studio/system" disc/geeknet/geeknet-studio/
[ -z "$more" ] || cp -r "$more" disc/geeknet/more
find disc/geeknet -name __pycache__ -prune -exec rm -r {} +
[ "$trial" != yes ] || touch disc/geeknet/geeknet-studio/system/trial
cp "$here/setup.sh" disc/geeknet/
mv apt/cache/archives/*.deb disc/geeknet/debs/
# Not named Packages, or Ubuntu's installer finds it and adds the folder to its own sources.
(cd disc/geeknet/debs && dpkg-scanpackages --multiversion . > ../debs.index 2>/dev/null)

# ---------------------------------------------------------------- smaller than Ubuntu's own disc

# Ubuntu's disc has two kernels. The newer one knows more computers from after 2024, such as their network cards, and only
# one of the two fits. The older one, NVIDIA's drivers for servers and the build tools are not used. Ubuntu's package
# list still names them. The check below makes sure that nothing which is installed is missing.
rm -rf disc/casper/vmlinuz disc/casper/initrd disc/casper/*.generic.* disc/pool/restricted disc/pool/main/l/linux-signed \
    disc/pool/main/l/linux-meta disc/pool/main/l/llvm-toolchain-20 \
    disc/pool/main/m/mesa disc/pool/main/g/gcc-1* \
    disc/pool/main/x/xfonts-base disc/pool/main/x/xorg-server disc/pool/main/o/openvswitch
rm -f disc/pool/main/l/linux/*-6.8.0-*

echo "deb [trusted=yes] file:$work/disc noble main restricted" > apt/sources.list
apt-get "${options[@]}" -qq update
for wanted in "linux-generic-hwe-24.04 grub-pc" "linux-generic-hwe-24.04 grub-efi-amd64 grub-efi-amd64-signed shim-signed efibootmgr lvm2"; do
    # shellcheck disable=SC2086
    apt-get "${options[@]}" -qq install -y --download-only $wanted
done

# What is packed inside the installer: compilers, which it has no use for, and the firmware, which Ubuntu's disc holds
# once more, as packages.
kernel=${live%.squashfs}.generic-hwe.squashfs
unsquashfs -q -n -d live "disc/casper/$kernel" >/dev/null
rm -rf live/usr/src live/usr/lib/llvm-* live/usr/lib/linux-*tools-* live/usr/lib/x86_64-linux-gnu/lib{LLVM,clang}*
rm "disc/casper/$kernel"
mksquashfs live "disc/casper/$kernel" -comp xz -noappend -no-progress -quiet
rm -rf live
unsquashfs -q -n -d live "disc/casper/$live" >/dev/null
rm -rf live/usr/lib/firmware/*
install -m 644 "$here/firmware.service" live/etc/systemd/system/geeknet-firmware.service
mkdir -p live/etc/systemd/system/sysinit.target.wants
ln -s ../geeknet-firmware.service live/etc/systemd/system/sysinit.target.wants/
rm "disc/casper/$live"
mksquashfs live "disc/casper/$live" -comp xz -noappend -no-progress -quiet
rm -rf live

# ---------------------------------------------------------------- the disc

cp "$here/autoinstall.yaml" disc/autoinstall.yaml
cp "$here/grub.cfg" disc/boot/grub/grub.cfg
[ -z "$more" ] || sed -i 's/Install GeekNet Studio/Install GeekNet Studio and Recording Studio/' disc/boot/grub/grub.cfg    # an old computer shows 75 letters
[ "$trial" != yes ] || sed -i 's/Install GeekNet Studio/TRIAL: &/' disc/boot/grub/grub.cfg
rm -f disc/boot/grub/loopback.cfg "disc/casper/$live.gpg"
(cd disc && find . -type f ! -name md5sum.txt ! -path './boot.catalog' ! -path './boot/grub/i386-pc/eltorito.img' -print0 | sort -z | xargs -0 md5sum > md5sum.txt)

# The same boot records as Ubuntu's disc: old computers, UEFI with Secure Boot, and a USB stick.
start=$(xorriso -indev base.iso -report_el_torito as_mkisofs 2>/dev/null | sed -n "s/.*--interval:local_fs:\([0-9]*\)d-\([0-9]*\)d::.*/\1 \2/p" | head -1)
first=${start% *} last=${start#* }
[ -n "$first" ]
dd if=base.iso of=efi.img bs=512 skip="$first" count=$((last - first + 1)) status=none
dd if=base.iso of=mbr.img bs=1 count=432 status=none
rm -f "$output"
xorriso -as mkisofs -r -V 'GeekNet Studio' -o "$output" --grub2-mbr mbr.img --protective-msdos-label -partition_cyl_align off \
    -partition_offset 16 --mbr-force-bootable -append_partition 2 28732ac11ff8d211ba4b00a0c93ec93b efi.img -appended_part_as_gpt \
    -iso_mbr_part_type a2a0d0ebe5b9334487c068b6b72699c7 -c /boot.catalog -b /boot/grub/i386-pc/eltorito.img \
    -no-emul-boot -boot-load-size 4 -boot-info-table --grub2-boot-info -eltorito-alt-boot \
    -e '--interval:appended_partition_2:::' -no-emul-boot disc 2>/dev/null
rm -rf disc
size=$(stat -c %s "$output")
echo "$output: $((size / 1000000)) MB"
[ "$size" -lt $LIMIT ] || { echo "too large for a GitHub release" >&2; exit 1; }
