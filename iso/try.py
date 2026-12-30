"""Installs the disc on an empty virtual computer, starts it, and checks
that the studio answers, also after a fixed address and another port are chosen on the first screen.

    try.py DISC.iso FOLDER [--bios] [--dvd] [--internet] [--recording]

--dvd: from a DVD, and not from a USB stick as most people do.
--internet: with a cable that leads to the internet. The installer then takes newer packages from there. Without it there is
no network at all, and the disc has to hold everything.
--recording: the recording studio is on the disc too. It then records from the computer's sound card, and the
power goes out in the middle of a recording, right after somebody brought in a sound and a backup of a KORG.

It uses KVM when there is one. Pictures of the screen are kept in FOLDER."""

import base64
import io
import json
import os
import re
import shutil
import socket
import ssl
import subprocess
import sys
import time
import urllib.request
import wave
from collections import Counter
from pathlib import Path

HERE = 19000 if "--bios" in sys.argv else 18000      # so that both kinds of computers can be tried at the same time
PORT, OTHER_PORT = HERE + 480, HERE + 481      # here, for 8480 and 9000 in the virtual computer
SSH_PORT, RECORDING_PORT = HERE + 422, HERE + 490
PASSWORD = "only-for-this-test"
ANSWERS = """
  # What went wrong is written to the serial port, which this program reads.
  error-commands:
    - sh -c '(tail -c 3000 /var/log/installer/curtin-install.log; journalctl --no-pager -o cat -n 80) > /dev/ttyS0; echo THE-INSTALLATION-FAILED > /dev/ttyS0'
  identity: {hostname: studio, username: studio, password: "PASSWORD-HASH"}
"""


class Computer:
    def __init__(self, folder, *arguments, bios):
        self.folder = folder
        self.monitor = folder / "monitor"
        self.monitor.unlink(missing_ok=True)
        fast = os.access("/dev/kvm", os.W_OK)
        # A new computer comes with Secure Boot on, and with the keys of Microsoft in it.
        firmware = [] if bios else ["-global", "driver=cfi.pflash01,property=secure,value=on",
            "-drive", "if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.ms.fd", "-drive", f"if=pflash,format=raw,file={folder}/vars.fd"]
        self.process = subprocess.Popen([
            "qemu-system-x86_64", "-machine", "q35" if bios else "q35,smm=on", "-accel", "kvm" if fast else "tcg,thread=multi", "-cpu", "host" if fast else "max",
            "-smp", "4", "-m", "4096", "-display", "none", "-vga", "std", *firmware,
            "-qmp", f"unix:{self.monitor},server,nowait", "-serial", f"file:{folder}/serial.txt",
            "-drive", f"file={folder}/disk.qcow2,if=virtio,cache=unsafe", *arguments])
        while not self.monitor.exists():
            time.sleep(0.1)
        self.connection = socket.socket(socket.AF_UNIX)
        self.connection.connect(str(self.monitor))
        self.lines = self.connection.makefile("r")
        self.lines.readline()
        self.tell("qmp_capabilities")

    def tell(self, command, **arguments):
        self.connection.sendall(json.dumps({"execute": command, "arguments": arguments}).encode() + b"\n")
        while "event" in (answer := json.loads(self.lines.readline())):
            pass
        return answer

    def picture(self, name):
        self.tell("screendump", filename=str(self.folder / f"{name}.png"), format="png")

    def bar(self, *ranges):
        """Whether a line of the screen is mostly of one colour: red, green and blue, each from here to there."""
        file = self.folder / "screen.ppm"
        self.tell("screendump", filename=str(file))
        _, size, _, points = file.read_bytes().split(b"\n", 3)
        wide = 3 * int(size.split()[0])
        return any(all(least <= value <= most for value, (least, most) in zip(Counter(line[at:at + 3] for at in range(0, wide, 3)).most_common(1)[0][0], ranges))
                   for line in (points[at:at + wide] for at in range(0, len(points), wide)))

    def show(self, name):
        self.picture(name)
        print(f"{name}, a PNG in base64:", base64.b64encode((self.folder / f"{name}.png").read_bytes()).decode(), flush=True)

    def give_up(self, reason):
        self.show("stuck")
        self.process.kill()
        sys.exit(reason)

    def wait_for(self, port, seconds):
        started = time.monotonic()
        while not healthy(port):
            if time.monotonic() - started > seconds:
                self.give_up(f"the studio did not answer on {port}")
            time.sleep(3)
        print(f"the studio answers on {port} after {int(time.monotonic() - started)} seconds", flush=True)

    def press(self, *keys):
        for key in keys:
            self.tell("send-key", keys=[{"type": "qcode", "data": part} for part in key.split("+")])
            time.sleep(0.15)


def disc_with_answers(folder):
    """What a person chooses, so that nobody has to be there. The rest is the disc's own file."""
    seed = folder / "seed"
    seed.mkdir()
    secret = subprocess.run(["openssl", "passwd", "-6", PASSWORD], capture_output=True, text=True, check=True).stdout.strip()
    text = (Path(__file__).parent / "autoinstall.yaml").read_text(encoding="utf-8")
    text = re.sub(r"\n  interactive-sections: .*", "", text) + ANSWERS.lstrip("\n").replace("PASSWORD-HASH", secret) + "  shutdown: poweroff\n"
    text = text.replace("sizing-policy: all", "sizing-policy: scaled")      # as on the installer's own page
    (seed / "user-data").write_text(text, encoding="utf-8")
    (seed / "meta-data").write_text("")
    subprocess.run(["xorriso", "-as", "mkisofs", "-quiet", "-V", "CIDATA", "-J", "-r", "-o", str(folder / "seed.iso"), str(seed)], check=True)


def healthy(port):
    context = ssl.create_default_context()
    context.check_hostname, context.verify_mode = False, ssl.CERT_NONE      # its certificate is self-made
    try:
        with urllib.request.build_opener(urllib.request.ProxyHandler({}), urllib.request.HTTPSHandler(context=context)).open(
                f"https://127.0.0.1:{port}/", timeout=5) as response:
            return b"GeekNet" in response.read()
    except OSError:
        return False


def over_ssh(folder, command, password=PASSWORD, seconds=120):
    """As a person at another computer. ssh asks a program for the password when it has no terminal."""
    helper = folder / "password"
    helper.write_text(f"#!/bin/sh\necho '{password}'\n")
    helper.chmod(0o700)
    # A computer that has just closed its door does not answer any more, and ssh would wait a quarter of an hour for it.
    return subprocess.run(["timeout", str(seconds), "ssh", "-p", str(SSH_PORT), "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null", "-o", "ConnectTimeout=10",
                           "-o", "PubkeyAuthentication=no", "studio@127.0.0.1", command], stdin=subprocess.DEVNULL, capture_output=True, text=True, check=False,
                          env={**os.environ, "SSH_ASKPASS": str(helper), "SSH_ASKPASS_REQUIRE": "force"})


# A lid for a computer that has none, made with the kernel's uinput. It is closed after a moment and stays closed.
LID = """
import fcntl, os, struct, time
lid = os.open("/dev/uinput", os.O_WRONLY)
fcntl.ioctl(lid, 0x40045564, 5)     # it has switches,
fcntl.ioctl(lid, 0x4004556D, 0)     # and one of them is a lid
fcntl.ioctl(lid, 0x405C5503, struct.pack("4H80sI", 3, 1, 1, 1, b"A lid", 0))
fcntl.ioctl(lid, 0x5501)
time.sleep(5)
os.write(lid, struct.pack("2q2Hi", 0, 0, 5, 0, 1) + struct.pack("2q2Hi", 0, 0, 0, 0, 0))
time.sleep(3600)
"""


def recording_studio(folder, computer, patience):
    """The other studio on the disc, as a person at a browser uses it."""
    sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "recording-studio" / "tests"))
    from client import Client, Refused

    computer.wait_for(RECORDING_PORT, 60 * patience)
    code = re.search(r"Setup code:\s+(\S+)", over_ssh(folder, "cat /run/geeknet-recording/console.issue").stdout)
    if not code:
        computer.give_up("the recording studio shows no setup code")
    # Without the internet nobody sets the clock, and a computer that had Windows before is hours off.
    as_root = f"echo '{PASSWORD}' | sudo -S -p '' "
    # It stays so after the power cut: a clock that goes back confuses what keeps those out who guess the password of SSH.
    print("the studio's clock:", over_ssh(folder, as_root + "sh -c 'timedatectl set-ntp false; for i in 1 2 3 4 5; do "
          "timedatectl set-time \"$(date -d \"+2 hours\" \"+%F %T\")\" && break; sleep 1; done; date; cat /sys/class/rtc/rtc0/time'").stdout.split("\n"), flush=True)
    person = Client(f"https://127.0.0.1:{RECORDING_PORT}")
    try:
        person.set_up(code[1], "admin", PASSWORD)
        if person.get("copies")["offers"] != ["share"]:
            computer.give_up("what copies the projects to another computer is not on the disc")
        card = person.until(lambda state: state["whole"]["card"], 60 * patience, "a sound card")
        print("sound cards:", json.dumps(person.whole()["cards"], ensure_ascii=False), "\nopened:", card, flush=True)
        for level in person.get("levels")["cards"][0]["levels"]:
            print("level:", level["name"], "in" if level["input"] else "out", level["volume"], level["on"], flush=True)
        # The sound card of a virtual computer is not made for the shortest buffers.
        person.do("card", input=card["input"], output=card["output"], buffer=1024)
        person.until(lambda state: (state["whole"]["card"] or {}).get("buffer") == 1024, 30, "a longer buffer")
        # Only root sees what others run.
        first = over_ssh(folder, as_root + "ps -eLo rtprio,comm | grep cpal").stdout.split()
        if first[::2] != ["70", "70"]:
            computer.give_up(f"the sound does not come before other work: {first}")
        song = person.do("create", name="שיר ניסיון", client="", rate=48000, tempo=120, beats=4)["id"]
        person.do("add_track", name="קול")
        voice = person.project()["tracks"][0]["id"]
        person.do("track", track=voice, name="קול", inputs=[0], armed=True, monitor=False)
        # The effects from the disc: all of them work, and one is on the track while it records.
        person.until(lambda state: state["looking"] is None and state["whole"]["shelf"]["working"], 60 * patience, "plug-ins")
        plugs = person.get("plugs")["plugs"]
        print("plug-ins:", len(plugs), "not working:", [(plug["name"], plug["error"]) for plug in plugs if plug["error"]], flush=True)
        if len(plugs) < 150 or any(plug["error"] for plug in plugs):
            computer.give_up("the plug-ins of the disc do not all work")
        room = next(plug for plug in plugs if plug["name"] == "Dragonfly Hall Reverb")
        room = person.do("add_plug", track=voice, kind=room["kind"], code=room["code"])["id"]
        person.until(lambda state: state["whole"]["plugs"][str(room)]["state"] == "ready", 30 * patience, "a plug-in that works")
        # The sound card of a virtual computer stands still when the computer that it runs on is busy, and the studio
        # says so. One recording without such a gap is enough to know that the way through the system is right.
        # It is a laptop, and somebody closes it while it records.
        over_ssh(folder, f"echo {base64.b64encode(LID.encode()).decode()} | base64 -d > lid.py; " + as_root + "sh -c 'nohup python3 lid.py > lid.txt 2>&1 &'")
        for attempt in range(1, 4):
            known = len(person.whole()["notes"])
            person.record(0, 30)
            takes, notes = person.project()["tracks"][0]["takes"], [note["code"] for note in person.whole()["notes"]][known:]
            seconds = (takes[-1]["at"] + takes[-1]["length"]) / 48000
            print(f"recording {attempt}: {seconds} seconds, latency", person.state()["now"].get("latency"), "ms, notes:", notes, flush=True)
            if len(takes) != attempt or "samples_lost" in notes:
                computer.give_up("the recording is not whole")
            if not notes and 30 <= seconds < 32:
                break
        else:
            computer.give_up("no recording is whole")
        if "Lid closed" not in over_ssh(folder, as_root + "journalctl -b -q -o cat -u systemd-logind").stdout:
            computer.give_up("nobody noticed the lid: " + over_ssh(folder, "cat lid.txt").stdout)
        person.do("record", **{"from": 0})
        # The place of the recording before is still there for a moment.
        person.until(lambda state: state["recording"] and state["now"].get("position", 0) < 5 * 48000, 30, "the beginning")
        person.until(lambda state: state["now"].get("position", 0) > 10 * 48000, 60, "the second recording")
        # Ubuntu installs updates by itself, and starts services anew that use a library from them. The studios go on with the old one.
        update = over_ssh(folder, as_root + "sh -c 'apt-get update; apt-get install -y -o DPkg::Lock::Timeout=300 --reinstall libasound2t64 libssl3t64'", seconds=1800)
        for service, library in (("geeknet-recording", "libasound"), ("geeknet-studio", "libssl")):
            if not over_ssh(folder, as_root + f"grep '{library}.*(deleted)' /proc/$(systemctl show --value -p MainPID {service})/maps").stdout:
                computer.give_up(f"an update started {service} anew: {update.stdout[-3000:]} {update.stderr[-1000:]}")
        if not person.state()["recording"]:
            computer.give_up("an update ended the recording")
        # The system keeps new files in memory for half a minute. What somebody brought in is on the disk before the studio says so.
        content, loop = os.urandom(3 << 20), io.BytesIO()
        with wave.open(loop, "wb") as file:
            file.setparams((2, 2, 48000, 0, "NONE", None))
            file.writeframes(content)
        backup = person.post("korg", {"do": "begin"})["id"]
        person.upload("korg-file", content, id=backup, path="PCM/USER01.PCM")
        person.post("korg", {"do": "finish", "id": backup, "name": "גיבוי", "model": "pa4x"})
        kept = person.upload("library-file", loop.getvalue(), name="לופ.wav")["id"]
        computer.tell("system_reset")
        computer.wait_for(RECORDING_PORT, 300 * patience)
        computer.wait_for(OTHER_PORT, 60 * patience)
        print("the studio's clock:", over_ssh(folder, "date").stdout.strip(), flush=True)
        person.sign_in("admin", PASSWORD)
        if not person.get("projects")["projects"][0]["unfinished"]:
            computer.give_up("the studio forgot the recording that the power cut ended")
        person.do("open", id=song)
        takes, notes = person.project()["tracks"][0]["takes"], [note["code"] for note in person.whole()["notes"]]
        print("after the power cut:", [take["length"] / 48000 for take in takes], "seconds, notes:", notes, flush=True)
        if len(takes) != attempt + 1 or takes[-1]["length"] < 8 * 48000 or "recovered" not in notes:
            computer.give_up("the recording that the power cut ended is not whole")
        if person.get(f"library/{kept}") != loop.getvalue() or person.post("korg", {"do": "verify", "id": backup})["changed"]:
            computer.give_up("a sound or a backup that came right before the power cut is not whole")
    except (AssertionError, OSError, Refused) as error:
        print(over_ssh(folder, "cat /proc/asound/cards; ls -l /dev/snd; systemctl --no-pager status geeknet-recording").stdout)
        computer.give_up(f"the recording studio: {error}")


MENU, INSTALLER = [(145, 185)] * 3, [(200, 255), (60, 110), (0, 70)]        # the chosen line of one, and the top of the pages of the other


def first_page(computer, patience):
    """The disc as a person starts it, without answers, until the installer asks its first question."""
    for bar, what in ((MENU, "boot-menu"), (INSTALLER, "first-page")):
        started = time.monotonic()
        while not computer.bar(*bar):
            if time.monotonic() - started > 300 * patience:
                computer.give_up(f"the {what} does not come onto the screen")
            time.sleep(3)
        time.sleep(3 * patience)
        computer.show(what)
        computer.press("ret")
    computer.process.kill()
    computer.process.wait()


def main():
    disc, folder, bios = Path(sys.argv[1]).resolve(), Path(sys.argv[2]), "--bios" in sys.argv
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    folder = folder.resolve()
    subprocess.run(["qemu-img", "create", "-q", "-f", "qcow2", str(folder / "disk.qcow2"), "40G"], check=True)
    shutil.copyfile("/usr/share/OVMF/OVMF_VARS_4M.ms.fd", folder / "vars.fd")
    disc_with_answers(folder)
    patience = 1 if os.access("/dev/kvm", os.W_OK) else 8

    drive = "ide-cd" if "--dvd" in sys.argv else "usb-storage,removable=on"
    disc = ["-device", "qemu-xhci", "-drive", f"if=none,id=disc,format=raw,snapshot=on,file={disc}", "-device", f"{drive},drive=disc,bootindex=0"]
    first_page(Computer(folder, *disc, "-nic", "none", bios=bios), patience)
    computer = Computer(folder, *disc, "-drive", f"file={folder}/seed.iso,media=cdrom,index=3", "-nic", "user" if "--internet" in sys.argv else "none", bios=bios)
    started = time.monotonic()
    while computer.process.poll() is None:
        passed = time.monotonic() - started
        if passed > 900 * patience:
            computer.give_up("the installation did not end")
        time.sleep(20)
        if "THE-INSTALLATION-FAILED" in (serial := (folder / "serial.txt").read_text(errors="replace")):
            computer.process.kill()
            sys.exit(serial[-14000:])
        if computer.process.poll() is None:
            try:
                computer.picture(f"install-{int(passed) // 60:03}")
                # The boot menu waits for Enter, and the installer asks whether to go on: yes.
                computer.press(*(["ret"] if passed < 60 * patience else ["y", "e", "s", "ret"]))
            except (OSError, ValueError):
                break           # it has just switched itself off
    computer.process.wait()
    print(f"installed in {int(time.monotonic() - started) // 60} minutes")

    ports = {PORT: 8480, OTHER_PORT: 9000, SSH_PORT: 22, RECORDING_PORT: 8490}
    sound = ["-audiodev", "none,id=sound", "-device", "intel-hda", "-device", "hda-duplex,audiodev=sound"] if "--recording" in sys.argv else []
    computer = Computer(folder, "-nic", "user" + "".join(f",hostfwd=tcp:127.0.0.1:{port}-:{inside}" for port, inside in ports.items()), *sound, bios=bios)
    computer.wait_for(PORT, 300 * patience)
    time.sleep(20 * patience)
    computer.show("first-screen")
    # The first screen: a fixed address, the one it has now, with everything as suggested, and port 9000.
    for keys in (["2"], [], [], [], ["9", "0", "0", "0"]):
        computer.press(*keys, "ret")
        time.sleep(4 * patience)
    computer.wait_for(OTHER_PORT, 90 * patience)
    time.sleep(5 * patience)
    computer.show("last-screen")
    if over_ssh(folder, "true").returncode == 0:
        computer.give_up("SSH is open before anybody asked for it")
    computer.press("y", "ret")
    started = time.monotonic()
    while "(Claude Code)" not in (answer := over_ssh(folder, "geeknet-repair --version")).stdout:
        if time.monotonic() - started > 600 * patience:
            print(answer.stdout, answer.stderr)
            computer.give_up("Claude Code was not installed")
        time.sleep(10)
    print("over SSH:", answer.stdout.strip().splitlines()[-1], flush=True)
    checks = over_ssh(folder, "journalctl -u geeknet-studio -n 1 -q -o cat | grep -q . && echo log; ls /var/lib/geeknet-studio 2>/dev/null && echo secrets; "
                              "git -C geeknet-studio rev-parse HEAD > /dev/null && echo ok; "
                              "cat /proc/[0-9]*/cmdline 2>/dev/null | tr '\\0' ' ' | grep -q 'studio ru[n]' && echo processes; "
                              "loginctl show-user studio > /dev/null && echo login; systemctl is-active geeknet-studio systemd-logind fail2ban").stdout.split()
    if checks != ["log", "ok", "login", *["active"] * 3]:
        computer.give_up(f"what the person can reach is not right: {checks}")
    size = over_ssh(folder, "df --output=size -BG / | tail -1").stdout.strip()
    if int(size.rstrip("G") or 0) < 30:
        computer.give_up(f"the recordings have only {size} of the disk")
    print(over_ssh(folder, "grep -E '^(Commandline|Upgrade|Downgrade|Error)' /var/log/apt/history.log | cut -c1-250").stdout, flush=True)
    if not bios and "enabled" not in over_ssh(folder, "mokutil --sb-state").stdout:
        computer.give_up("the computer did not start with Secure Boot")
    if "nomodeset" in over_ssh(folder, "cat /proc/cmdline").stdout:
        computer.give_up("the graphics card stays without its driver")
    computer.show("repair-screen")
    screen = over_ssh(folder, f"echo '{PASSWORD}' | sudo -S -p '' cat /dev/vcs1").stdout
    if "Setup code" not in screen or "cloud-init" in screen or "SSH HOST KEY" in screen:
        print(screen)
        computer.give_up("something else stands on the first screen")
    if "--recording" in sys.argv:
        computer.press("ret")
        time.sleep(5 * patience)
        computer.show("login-screen")
        recording_studio(folder, computer, patience)
        time.sleep(10 * patience)
        computer.show("after-the-power-cut")
        screen = over_ssh(folder, f"echo '{PASSWORD}' | sudo -S -p '' cat /dev/vcs1").stdout
        if not all(text in screen for text in ("GeekNet Studio", ":9000", "GeekNet Recording Studio", ":8490", "login:")):
            print(screen)
            computer.give_up("after a restart the screen does not show where the studios open")
    else:
        # Every later start: nothing is asked any more, and the screen shows the address, the setup code and the login.
        computer.press("ret")
        before = over_ssh(folder, "cat /proc/sys/kernel/random/boot_id").stdout.strip()
        over_ssh(folder, f"echo '{PASSWORD}' | sudo -S -p '' systemctl reboot")
        started = time.monotonic()
        while not (now := over_ssh(folder, "cat /proc/sys/kernel/random/boot_id").stdout.strip()) or now == before:
            if time.monotonic() - started > 300 * patience:
                computer.give_up("the computer did not start again")
            time.sleep(5)
        computer.wait_for(OTHER_PORT, 300 * patience)
        time.sleep(20 * patience)
        computer.show("second-start")
        screen = over_ssh(folder, f"echo '{PASSWORD}' | sudo -S -p '' cat /dev/vcs1").stdout
        if not all(text in screen for text in ("GeekNet Studio", ":9000", "Setup code", "login:")):
            print(screen)
            computer.give_up("after a restart the screen does not show where the studio opens")
    # Whoever guesses the password is kept out, so this is the last thing that is tried.
    for _ in range(4):
        over_ssh(folder, "true", "a-wrong-password")
    time.sleep(10 * patience)
    if over_ssh(folder, "true").returncode == 0:
        computer.give_up("SSH is still open after 12 wrong passwords")
    print("SSH is closed to an address that guesses passwords", flush=True)
    if "--keep" in sys.argv:
        print("running; monitor:", computer.monitor)
        return
    computer.process.terminate()
    computer.process.wait()


if __name__ == "__main__":
    main()
