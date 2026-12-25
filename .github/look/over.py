"""The disc on a computer that is not empty. Only for a while.
python3 over.py NEW.iso FOLDER earlier|two|two-before|windows OLD.iso [--bios]

earlier: an earlier disc has installed it. two: the same, but the new one goes onto a second disk. windows: its partitions."""
import importlib
import shutil
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "iso"))
trial = importlib.import_module("try")
new, folder, how, old = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve(), sys.argv[3], Path(sys.argv[4]).resolve()
bios = [one for one in sys.argv if one == "--bios"]
before = folder / "before"
run, copy, computer, studio, answers = subprocess.run, shutil.copyfile, trial.Computer, trial.recording_studio, trial.disc_with_answers
BEFORE, AFTER = '- lvextend -r -l +100%FREE /dev/ubuntu-vg/ubuntu-lv || true', '- lvextend -r -l +100%FREE "$(findmnt -n -o SOURCE /target)" || true'


def windows():
    """What Windows leaves on a disk."""
    disk = before / "disk.raw"
    before.mkdir(parents=True)
    run(["truncate", "-s", "40G", disk], check=True)
    parts = ("label: dos\nstart=2048, size=100MiB, type=7, bootable\nsize=38GiB, type=7\ntype=27\n" if bios else
             'label: gpt\nsize=100MiB, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="EFI system partition"\n'
             'size=16MiB, type=E3C9E316-0B5C-4DB8-817D-F92DF00215AE, name="Microsoft reserved partition"\n'
             'size=38GiB, type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7, name="Basic data partition"\ntype=DE94BBA4-06D1-4D40-A16A-BFD50179D6AC\n')
    run(["sfdisk", "-q", disk], input=parts, text=True, check=True)
    loop = run(["sudo", "losetup", "-Pf", "--show", disk], capture_output=True, text=True, check=True).stdout.strip()
    if not bios:
        run(["sudo", "mkfs.vfat", "-F", "32", f"{loop}p1"], check=True, stdout=subprocess.DEVNULL)
    for part in ("1", "2", "3") if bios else ("3", "4"):
        run(["sudo", "mkntfs", "-Q", "-F", "-L", f"Windows {part}", f"{loop}p{part}"], check=True, stdout=subprocess.DEVNULL)
    print(run(["sudo", "lsblk", "-o", "NAME,SIZE,FSTYPE,LABEL,PARTTYPENAME", loop], capture_output=True, text=True, check=False).stdout, flush=True)
    run(["sudo", "losetup", "-d", loop], check=True)
    run(["qemu-img", "convert", "-O", "qcow2", disk, before / "disk.qcow2"], check=True)
    disk.unlink()
    copy("/usr/share/OVMF/OVMF_VARS_4M.ms.fd", before / "vars.fd")


def earlier():
    sys.argv = ["try.py", str(old), str(before), *bios]
    try:
        trial.main()
    except SystemExit as reason:        # what is wrong with it is known
        print("the earlier disc:", str(reason)[-300:], flush=True)
    if not (before / "last-screen.png").exists():
        sys.exit("the earlier disc did not come so far")


def runs(command, *given, **more):
    if command[:2] == ["qemu-img", "create"]:
        command = ["qemu-img", "create", "-q", "-f", "qcow2", "-b", str(before / "disk.qcow2"), "-F", "qcow2", command[-2]]
        if how.startswith("two"):
            run(["qemu-img", "create", "-q", "-f", "qcow2", str(Path(command[-1]).with_name("second.qcow2")), "300G"], check=True)
    return run(command, *given, **more)


def copies(source, target):
    return copy(before / "vars.fd" if "VARS" in str(source) else source, target)


class Computer(computer):
    def __init__(self, where, *arguments, **more):
        second = where / "second.qcow2"
        super().__init__(where, *arguments, *(["-drive", f"file={second},if=virtio,cache=unsafe"] if second.exists() else []), **more)


def asked(where):
    """A person leaves the installer at its defaults, and then it takes only a part of a large disk."""
    text = Path.read_text

    def reads(self, *given, **more):
        found = text(self, *given, **more)
        if self.name == "autoinstall.yaml":
            assert BEFORE in found or AFTER in found
            found = found.replace("sizing-policy: all", "sizing-policy: scaled")
            found = found.replace(AFTER, BEFORE) if how == "two-before" else found.replace(BEFORE, AFTER)
        return found
    Path.read_text = reads
    try:
        answers(where)
    finally:
        Path.read_text = text


def looks(where, machine, patience):
    print("==== its disks", flush=True)
    print(trial.over_ssh(where, f"lsblk -o NAME,SIZE,FSTYPE,MOUNTPOINTS; df -h / /boot /boot/efi; echo '{trial.PASSWORD}' | sudo -S -p '' sh -c 'vgs; lvs; ls /mnt; efibootmgr | cut -c1-200'; "
                                 "echo ---- the installer; echo '" + trial.PASSWORD + "' | sudo -S -p '' sh -c 'grep -h -A3 -i lvextend /var/log/installer/subiquity-server-debug.log | cut -c1-300 | head -20'").stdout, flush=True)
    studio(where, machine, patience)


windows() if how == "windows" else earlier()
subprocess.run, shutil.copyfile, trial.Computer, trial.recording_studio, trial.disc_with_answers = runs, copies, Computer, looks, asked
sys.argv = ["try.py", str(new), str(folder / "after"), "--recording", *bios]
try:
    trial.main()
except SystemExit as reason:
    if "after a restart the screen" not in str(reason):      # the disc of this trial still has that fault
        raise
    print("as known of this disc:", reason, flush=True)
