"""Installs a version of the studio, and goes back to the one before if the new one does not work.

    updater.py place FOLDER     install the version in FOLDER, for install.sh
    updater.py update           install the newest version from the makers' GitHub releases
    updater.py check FOLDER PACKAGE     only say whether studios that have the version in PACKAGE
                                        would install the release in FOLDER, for publish.sh

It runs as root, so it takes nothing from the studio, which talks to cameras and browsers and could
be hijacked. The studio can only ask for an update. What is installed comes straight from one fixed
address, is always newer than what is here, and is signed with a key of GeekNet: the file "signers"
beside this one says which keys. Without a valid signature nothing is installed. Standard library
only, and ssh-keygen, which checks the signature."""

import hashlib
import json
import os
import re
import shutil
import ssl
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

HOME = Path("/opt/geeknet-studio")              # versions/<version>, and current -> one of them
DATA = Path("/var/lib/geeknet-studio")          # belongs to the studio, which may be hijacked
STATUS = Path("/var/lib/geeknet-studio-update/status.json")
UNITS = Path("/etc/systemd/system")
COMMAND = Path("/usr/local/bin/geeknet-studio")
NETWORK_COMMAND = Path("/usr/local/bin/geeknet-network")
REPAIR_COMMAND = Path("/usr/local/bin/geeknet-repair")
ISSUE = Path("/etc/issue.d/geeknet-studio.issue")
USER, OWNER = "geeknet-studio", "root:root"         # who runs the studio, and who owns its program
SERVICE, WATCHER = "geeknet-studio.service", "geeknet-studio-update.path"
RELEASE = "https://github.com/calltech513971754-glitch/GeekNet-Studio/releases/latest/download/"
PACKAGE, LATEST = "geeknet-studio.tar.gz", "latest.json"
SIGNERS = Path(__file__).resolve().parent / "signers"       # belongs to root, like this program
SIGNATURE = LATEST + ".sig"
SIGNER, PURPOSE = "geeknet", "geeknet-studio-update"        # a signature that was made for something else does not count
MAX_PACKAGE, MAX_UNPACKED = 100_000_000, 400_000_000
PORT = 8480
START_SECONDS, STEADY_SECONDS = 90, 20
MIN_FREE = 200_000_000          # for the copy of the settings, and for a new version that starts


class Failed(Exception):
    pass


class NotSigned(Failed):
    pass


def run(*command):
    return subprocess.run(command, check=True)


def systemctl(*arguments):
    if Path("/run/systemd/system").is_dir():        # not inside the ISO's installer
        run("systemctl", *arguments)


def version_of(folder):
    found = re.search(r'^VERSION = "(\d+\.\d+\.\d+)"', (folder / "studio" / "__init__.py").read_text(encoding="utf-8"), re.M)
    if not found:
        raise Failed("the package has no version")
    return found[1]


def number(version):
    return tuple(map(int, version.split(".")))


def installed():
    try:
        return version_of(HOME / "current")
    except OSError:
        return None


# ---------------------------------------------------------------- the package

def fetch(name, limit):
    with urllib.request.urlopen(RELEASE + name, timeout=60) as response:
        data = response.read(limit + 1)
    if len(data) > limit:
        raise Failed(f"{name} is too large")
    return data


def forget_request():
    """Or systemd would start this again and again. Done as the studio's user, whose folder it is."""
    as_studio("rm", "-f", str(DATA / "updates" / "install"))


def as_studio(*command):
    return subprocess.run(["runuser", "-u", USER, "--", *command], check=True, stdout=subprocess.PIPE).stdout


def signed(data, signature):
    """Whether one of GeekNet's keys signed exactly this."""
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / SIGNATURE
        path.write_bytes(signature)
        return subprocess.run(["/usr/bin/ssh-keygen", "-Y", "verify", "-f", str(SIGNERS), "-I", SIGNER, "-n", PURPOSE, "-s", str(path)],
                              input=data, capture_output=True, check=False).returncode == 0


def fetch_latest():
    """What the newest version is, as GeekNet signed it. Nothing in it is read before that is checked."""
    data = fetch(LATEST, 10_000)
    try:
        signature = fetch(SIGNATURE, 10_000)
    except urllib.error.HTTPError as error:
        if error.code != 404:
            raise
        raise NotSigned("the version is not signed") from None
    if not signed(data, signature):
        raise NotSigned("the version is not signed by GeekNet")
    return json.loads(data)


def unpack(package, folder):
    with tarfile.open(package) as archive:
        if sum(member.size for member in archive.getmembers()) > MAX_UNPACKED:
            raise Failed("the package is too large")
        archive.extractall(folder, filter="data")
    return folder / "geeknet-studio"


def download(folder, before):
    """The newest version, unpacked."""
    latest = fetch_latest()
    if number(latest["version"]) <= number(before):     # an old version may have a known hole
        raise Failed(f"{latest['version']} is not newer than {before}")
    data = fetch(PACKAGE, MAX_PACKAGE)
    if hashlib.sha256(data).hexdigest() != latest["sha256"]:
        raise Failed("the package is damaged")
    (folder / PACKAGE).write_bytes(data)
    source = unpack(folder / PACKAGE, folder)
    if version_of(source) != latest["version"]:
        raise Failed("the package is another version")
    return source


# ---------------------------------------------------------------- installing

def install_packages(source):
    wanted = (source / "system" / "packages.txt").read_text(encoding="utf-8").split()
    missing = [name for name in wanted if subprocess.run(
        ["dpkg-query", "-W", "-f", "${Status}", name], capture_output=True, text=True, check=False).stdout != "install ok installed"]
    if missing:
        os.environ["DEBIAN_FRONTEND"] = "noninteractive"
        run("apt-get", "update")
        run("apt-get", "install", "-y", "--no-install-recommends", *missing)


def store(source):
    """Copy a version to its own folder. The one in use is not touched."""
    version = version_of(source)
    versions = HOME / "versions"
    versions.mkdir(parents=True, exist_ok=True)
    target, coming = versions / version, versions / f".{version}"
    shutil.rmtree(coming, ignore_errors=True)
    coming.mkdir()
    for name in ("studio", "system"):
        shutil.copytree(source / name, coming / name, ignore=shutil.ignore_patterns("__pycache__"))
    run("chown", "-R", OWNER, str(coming))
    run("chmod", "-R", "u=rwX,go=rX", str(coming))
    shutil.rmtree(target, ignore_errors=True)
    coming.rename(target)
    return version


def switch(version):
    """Make a version the current one. A link is replaced in one step, so a power cut leaves either
    the old version or the new one."""
    link = HOME / ".current"
    link.unlink(missing_ok=True)
    link.symlink_to(Path("versions") / version)
    link.replace(HOME / "current")
    os.sync()
    for unit in (HOME / "current" / "system").glob("geeknet-studio*.*"):
        shutil.copyfile(unit, UNITS / unit.name)
    COMMAND.write_text('#!/bin/sh\ncd /opt/geeknet-studio/current && exec /usr/bin/python3 -B -m studio "$@"\n', encoding="utf-8")
    for command, program in ((NETWORK_COMMAND, "network"), (REPAIR_COMMAND, "repair")):
        command.write_text(f'#!/bin/sh\nexec /usr/bin/python3 -I -B /opt/geeknet-studio/current/system/{program}.py "$@"\n', encoding="utf-8")
    for command in (COMMAND, NETWORK_COMMAND, REPAIR_COMMAND):
        command.chmod(0o755)
    ISSUE.parent.mkdir(exist_ok=True)
    if not ISSUE.is_symlink():
        ISSUE.symlink_to("/run/geeknet-studio/console.issue")
    systemctl("daemon-reload")


def tidy(*keep):
    for folder in (HOME / "versions").iterdir():
        if folder.name not in keep:
            shutil.rmtree(folder, ignore_errors=True)


def note(**status):
    STATUS.parent.mkdir(mode=0o755, exist_ok=True)
    coming = STATUS.with_suffix(".new")
    coming.write_text(json.dumps({**status, "time": time.time()}), encoding="utf-8")
    coming.chmod(0o644)
    coming.replace(STATUS)


def note_refusal():
    """Beside what is known about the last version that was tried."""
    try:
        known = json.loads(STATUS.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        known = {}
    note(**{**known, "refused": time.time()})


def port():
    try:
        return int(json.loads(as_studio("cat", str(DATA / "server.json")))["port"])
    except (OSError, ValueError, KeyError, TypeError, subprocess.CalledProcessError):
        return PORT


def health():
    """The version that answers, or None. Its certificate is self-made, and this never leaves the computer."""
    context = ssl.create_default_context()
    context.check_hostname, context.verify_mode = False, ssl.CERT_NONE
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), urllib.request.HTTPSHandler(context=context))
    for scheme in ("https", "http"):
        try:
            with opener.open(f"{scheme}://127.0.0.1:{port()}/api/health", timeout=5) as response:
                answer = json.loads(response.read(1000))
                return answer["version"] if answer["ok"] else None
        except (OSError, ValueError, KeyError, TypeError):
            continue
    return None


def works(version):
    """Whether the new version comes up, and is still up a while later."""
    end = time.monotonic() + START_SECONDS
    while health() != version:
        if time.monotonic() > end:
            return False
        time.sleep(1)
    time.sleep(STEADY_SECONDS)
    return health() == version


def require_room():
    """On a full disk nothing is touched. The studio asks again another night."""
    for place in (DATA, HOME, UNITS):
        if shutil.disk_usage(place).free < MIN_FREE:
            raise Failed(f"less than {MIN_FREE // 1_000_000} MB is free at {place}, so nothing was changed")


def keep_settings():
    """The new version may write settings that the old one cannot read. The copy gets its name only
    when all of it is on the disk, so a folder with that name is always complete."""
    as_studio("sh", "-c", """set -e
        cd "$1"
        rm -rf before-update before-update.new
        mkdir before-update.new
        for name in *.json; do
            [ -e "$name" ] || continue
            cp -p "$name" before-update.new/
            sync "before-update.new/$name"
        done
        mv before-update.new before-update
        sync .""", "sh", str(DATA))


def return_settings():
    """Each file is replaced in one step, by a second name of the copy: that needs no room, so it also
    works when the new version has filled the disk."""
    as_studio("sh", "-c", """set -e
        cd "$1"
        for kept in before-update/*.json; do
            [ -e "$kept" ] || continue
            name=${kept#before-update/}
            ln -f "$kept" ".$name.back"
            mv -fT ".$name.back" "$name"
        done
        sync .""", "sh", str(DATA))


def update():
    before = installed()
    forget_request()
    require_room()
    with tempfile.TemporaryDirectory(dir=HOME) as folder:
        try:
            source = download(Path(folder), before)
        except NotSigned:
            note_refusal()
            raise
        version = version_of(source)
        install_packages(source)
        store(source)
    require_room()
    kept = good = False
    try:
        systemctl("stop", SERVICE)
        keep_settings()
        kept = True         # before this nothing was changed, so there is nothing to take back
        switch(version)
        systemctl("start", SERVICE)
        good = works(version)
    except Exception as error:      # whatever it is, the studio has to come back
        print(f"the update stopped: {error}", file=sys.stderr)
    if good:
        note(version=version, result="installed", before=before)
        tidy(version, before)
        print(f"updated from {before} to {version}")
        return
    for wanted, step, *arguments in ((True, systemctl, "stop", SERVICE), (kept, return_settings), (kept, switch, before)):
        try:
            if wanted:
                step(*arguments)
        except Exception as error:      # one that fails must not keep the others from happening
            print(f"going back: {error}", file=sys.stderr)
    systemctl("start", SERVICE)
    note(version=version, result="failed", before=before)
    tidy(before)
    raise Failed(f"{version} did not work, so {before} is back")


def place(source):
    version = store(source)
    switch(version)
    shutil.rmtree(HOME / "studio", ignore_errors=True)      # where versions before 0.6.0 were
    STATUS.parent.mkdir(mode=0o755, exist_ok=True)
    tidy(version)


def check(release, package):
    """The same steps as update(), up to where something would change. Versions before 0.15.2 had no
    file of keys, so there the one beside this program counts."""
    global SIGNERS, fetch
    with tempfile.TemporaryDirectory() as old, tempfile.TemporaryDirectory() as new:
        known = unpack(package, Path(old))
        if (known / "system" / "signers").exists():
            SIGNERS = known / "system" / "signers"

        def fetch(name, limit):
            return (release / name).read_bytes()
        source = download(Path(new), version_of(known))
        if not re.search(r"^geeknet ", (source / "system" / "signers").read_text(encoding="utf-8"), re.M):
            raise Failed("the new version has no keys, so it could not be updated")
        print(f"studios with {version_of(known)} would install {version_of(source)}")


def main():
    os.umask(0o022)
    try:
        if sys.argv[1:2] == ["place"] and len(sys.argv) == 3:
            place(Path(sys.argv[2]))
        elif sys.argv[1:] == ["update"]:
            update()
        elif sys.argv[1:2] == ["check"] and len(sys.argv) == 4:
            check(Path(sys.argv[2]), Path(sys.argv[3]))
        else:
            sys.exit(__doc__)
    except (Failed, OSError, ValueError, KeyError, TypeError, subprocess.CalledProcessError, tarfile.TarError) as error:
        sys.exit(f"update: {error}")


if __name__ == "__main__":
    main()
