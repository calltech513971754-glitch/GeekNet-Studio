"""Installs the disc on an empty virtual computer, starts it, and checks
that the studio answers, also after a fixed address and another port are chosen on the first screen.

    try.py DISC.iso FOLDER [--bios] [--dvd] [--internet]

--dvd: from a DVD, and not from a USB stick as most people do.
--internet: with a cable that leads to the internet. The installer then takes newer packages from there. Without it there is
no network at all, and the disc has to hold everything.
It uses KVM when there is one. Pictures of the screen are kept in FOLDER."""

import base64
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
from collections import Counter
from pathlib import Path

HERE = 19000 if "--bios" in sys.argv else 18000      # so that both kinds of computers can be tried at the same time
PORT, OTHER_PORT = HERE + 480, HERE + 481      # here, for 8480 and 9000 in the virtual computer
SSH_PORT = HERE + 422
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


def over_ssh(folder, command, password=PASSWORD):
    """As a person at another computer. ssh asks a program for the password when it has no terminal."""
    helper = folder / "password"
    helper.write_text(f"#!/bin/sh\necho '{password}'\n")
    helper.chmod(0o700)
    # A computer that has just closed its door does not answer any more, and ssh would wait a quarter of an hour for it.
    return subprocess.run(["timeout", "120", "ssh", "-p", str(SSH_PORT), "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null", "-o", "ConnectTimeout=10",
                           "-o", "PubkeyAuthentication=no", "studio@127.0.0.1", command], stdin=subprocess.DEVNULL, capture_output=True, text=True, check=False,
                          env={**os.environ, "SSH_ASKPASS": str(helper), "SSH_ASKPASS_REQUIRE": "force"})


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

    ports = {PORT: 8480, OTHER_PORT: 9000, SSH_PORT: 22}
    computer = Computer(folder, "-nic", "user" + "".join(f",hostfwd=tcp:127.0.0.1:{port}-:{inside}" for port, inside in ports.items()), bios=bios)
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
