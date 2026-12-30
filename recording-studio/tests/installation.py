"""Installs the program on this computer as a service, and does to it what happens to a service. It needs root,
systemd and samba, and changes the computer, so it is for an empty one only: GitHub's.

    sudo python3 -B tests/installation.py PROGRAM NEWER

NEWER is the same program with a higher version."""

import json
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from client import Client
from test_copies import SECRET, Files

HERE = Path(__file__).resolve().parent.parent
DATA = Path("/var/lib/geeknet-recording")
ADDRESS = "https://127.0.0.1:8490"
PASSWORD = "a password for tests"


def run(*command, answers=""):
    done = subprocess.run(command, input=answers, capture_output=True, text=True, check=False)
    print("$", " ".join(map(str, command)), "->", done.returncode, (done.stdout + done.stderr).strip()[-300:], flush=True)
    return done


def package(folder, program):
    folder.mkdir()
    shutil.copy(HERE / "install.sh", folder)
    shutil.copytree(HERE / "system", folder / "system")
    (folder / "geeknet-recording").write_bytes(program)
    (folder / "geeknet-recording").chmod(0o755)
    return folder / "install.sh"


def health(address=ADDRESS):
    try:
        return json.loads(Client(address).send("GET", "/api/health")[2])
    except OSError:
        return {}


def wait(check, what):
    end = time.monotonic() + 30
    while not check():
        assert time.monotonic() < end, what
        time.sleep(0.3)


def another_service():
    """A service like the studio for streaming, whose library was replaced since it started. Ubuntu starts such a one anew
    as soon as something is installed."""
    run("apt-get", "install", "-y", "needrestart")
    source, library = Path("/lib/x86_64-linux-gnu/libz.so.1"), Path("/usr/local/lib/another.so")
    shutil.copy(source, library)
    Path("/etc/systemd/system/another.service").write_text(
        f"[Service]\nExecStart=/usr/bin/python3 -c 'import ctypes, time; ctypes.CDLL(\"{library}\"); time.sleep(9999)'\n")
    run("systemctl", "daemon-reload")
    run("systemctl", "start", "another")
    time.sleep(3)
    library.unlink()
    shutil.copy(source, library)


def its_process():
    return run("systemctl", "show", "another", "-p", "ExecMainPID").stdout


def main():
    programs = [Path(name).resolve() for name in sys.argv[1:]]
    version, newer = (subprocess.run([program, "version"], capture_output=True, text=True, check=True).stdout.strip() for program in programs)
    work = Path(tempfile.mkdtemp())
    first, second = (package(work / name, program.read_bytes()) for name, program in zip(("first", "second"), programs))
    broken = package(work / "broken", b'#!/bin/sh\n[ "$1" = version ] && echo 9.9.9 && exit 0\nexit 1\n')

    # An empty server has no sound library. The installer brings it, before it asks the program anything.
    run("apt-get", "remove", "-y", "libasound2t64")
    assert subprocess.run([programs[0], "version"], capture_output=True, check=False).returncode != 0

    # A sound card for tests, because this computer has none.
    Path("/etc/systemd/system/geeknet-recording.service.d").mkdir(parents=True)
    Path("/etc/systemd/system/geeknet-recording.service.d/test.conf").write_text("[Service]\nEnvironment=GEEKNET_TEST_CARD=1\n")

    another_service()
    process = its_process()
    done = run("sh", first, answers="y\n")
    assert done.returncode == 0 and f"GeekNet Recording Studio {version} runs." in done.stdout
    assert its_process() == process, "another service was started anew"
    code = re.search(r"Setup code:\s+(\S+)", done.stdout)[1]
    wait(lambda: health().get("card"), "a sound card")
    assert DATA.stat().st_mode & 0o777 == 0o700 and DATA.owner() == "geeknet-recording"
    status = run("systemctl", "show", "geeknet-recording", "-p", "User,NoNewPrivileges,ProtectSystem,CapabilityBoundingSet,LimitRTPRIO").stdout
    assert "User=geeknet-recording" in status and "ProtectSystem=strict" in status and "LimitRTPRIO=95" in status
    print(run("systemd-analyze", "security", "geeknet-recording", "--no-pager").stdout.splitlines()[-1])

    person = Client(ADDRESS).set_up(code, "admin", PASSWORD)
    song = person.do("create", name="שיר", client="", rate=48000, tempo=120, beats=4)["id"]
    person.do("add_track", name="קול")
    voice = person.project()["tracks"][0]["id"]
    person.do("track", track=voice, name="קול", inputs=[0], armed=True, monitor=False)
    assert "Setup code" not in Path("/run/geeknet-recording/console.issue").read_text()

    # The effects that are installed with it work as the service too, which may do less than a person's own programs.
    person.until(lambda state: state["looking"] is None and state["whole"]["shelf"]["working"], 60, "plug-ins")
    plugs = person.get("plugs")["plugs"]
    print(len(plugs), "plug-ins")
    assert len(plugs) > 150 and not [plug for plug in plugs if plug["error"]], plugs
    room = next(plug for plug in plugs if plug["name"] == "Dragonfly Hall Reverb")
    room = person.do("add_plug", track=voice, kind=room["kind"], code=room["code"])["id"]
    person.until(lambda state: state["whole"]["plugs"][str(room)]["state"] == "ready", 20, "a plug-in that works")

    # Copies on another computer: the service has fewer rights than a person's own programs, and still reaches one.
    files = Files(18445)
    place = {"kind": "share", "host": "127.0.0.1:18445", "share": "Backup", "folder": "GeekNet/אולפן א", "user": files.user}
    print("copies go to", person.post("copies", {"do": "save", "place": place, "secret": SECRET, "password": PASSWORD, "keep": 2}))
    wait(lambda: person.get("copies")["checked"], "the first copy")
    [copy] = person.post("copies", {"do": "there"})["copies"]
    assert (files.shared / "GeekNet" / "אולפן א" / copy["file"]).stat().st_size == copy["size"]
    back = person.post("copies", {"do": "restore", "file": copy["file"]})
    assert back["name"] == "שיר (2)", back
    person.do("discard", id=back["id"])
    person.post("copies", {"do": "off"})
    files.end()

    # Nothing is changed under a recording.
    person.do("record", **{"from": 0})
    person.until(lambda state: state["now"].get("position", 0) > 48000, 15, "a recording")
    refused = run("sh", second)
    assert refused.returncode == 1 and "recording now" in refused.stderr
    assert "It counts from the next start" in run("geeknet-recording", "port", "8490").stdout
    assert health()["recording"]

    # The service is stopped in the middle of it, as when the computer is shut down: the recording is whole.
    assert run("systemctl", "restart", "geeknet-recording").returncode == 0
    wait(lambda: health().get("card"), "the studio again")
    person.sign_in("admin", PASSWORD)
    person.do("open", id=song)
    assert person.project()["tracks"][0]["takes"][0]["length"] > 48000

    # A newer version, also without the internet when a package is missing, and back.
    run("apt-get", "remove", "-y", "smbclient")
    assert its_process() != process, "Ubuntu left the other service alone, so the installation above has shown nothing"
    run("apt-get", "clean")
    cut = Path("/etc/apt/apt.conf.d/99-cut-off")
    cut.write_text('Acquire::Retries "0";\nAcquire::http::Proxy "http://127.0.0.1:9";\nAcquire::https::Proxy "http://127.0.0.1:9";\n')
    done = run("sh", second)
    cut.unlink()
    assert done.returncode == 0 and "Not every package" in done.stderr and health()["version"] == newer
    assert not shutil.which("smbclient")
    assert run("sh", second, "--back").returncode == 0 and health()["version"] == version
    # Meanwhile Ubuntu installs updates of its own.
    updates = subprocess.Popen([sys.executable, "-c", "import fcntl, time; file = open('/var/lib/dpkg/lock-frontend', 'w'); "
                                "fcntl.lockf(file, fcntl.LOCK_EX); print('held', flush=True); time.sleep(20)"], stdout=subprocess.PIPE)
    updates.stdout.readline()
    assert run("sh", second).returncode == 0 and health()["version"] == newer and shutil.which("smbclient")
    updates.wait()

    # A newer version that does not start leaves the one before.
    failed = run("sh", broken)
    assert failed.returncode == 1 and f"Version {newer} is back." in failed.stderr
    wait(lambda: health().get("version") == newer, "the version before")
    assert DATA.joinpath("projects", song, "project.json").exists()

    # The command without a word says what it can do, instead of starting a second studio for whoever typed it.
    said = subprocess.run(["geeknet-recording"], capture_output=True, text=True, check=True, timeout=30).stdout
    assert "geeknet-recording port NUMBER" in said and " run " not in said, said

    # It falls, and systemd starts it again.
    run("systemctl", "kill", "-s", "KILL", "geeknet-recording")
    wait(lambda: health().get("ok"), "the studio after it fell")

    # Closed to the network, on another port.
    run("geeknet-recording", "port", "8495")
    run("geeknet-recording", "network", "off")
    wait(lambda: health("http://127.0.0.1:8495").get("ok"), "the studio on the other port")
    listening = run("ss", "-Hltn", "sport = :8495").stdout.splitlines()
    assert [line.split()[3] for line in listening] == ["127.0.0.1:8495"]
    print("the installation is as it should be")


if __name__ == "__main__":
    main()
