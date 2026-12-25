"""Installs the disc on an empty virtual computer, starts it, and checks
that the studio answers, also after a fixed address and another port are chosen on the first screen.

    try.py DISC.iso FOLDER [--bios]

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
from pathlib import Path

PORT, OTHER_PORT = 18480, 18481      # here, for 8480 and 9000 in the virtual computer
SSH_PORT = 18422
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
        firmware = [] if bios else [
            "-drive", "if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd", "-drive", f"if=pflash,format=raw,file={folder}/vars.fd"]
        self.process = subprocess.Popen([
            "qemu-system-x86_64", "-machine", "q35", "-accel", "kvm" if fast else "tcg,thread=multi", "-cpu", "host" if fast else "max",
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
    return subprocess.run(["ssh", "-p", str(SSH_PORT), "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null", "-o", "ConnectTimeout=10",
                           "-o", "PubkeyAuthentication=no", "studio@127.0.0.1", command], stdin=subprocess.DEVNULL, capture_output=True, text=True, check=False,
                          env={**os.environ, "SSH_ASKPASS": str(helper), "SSH_ASKPASS_REQUIRE": "force"})


def main():
    disc, folder, bios = Path(sys.argv[1]).resolve(), Path(sys.argv[2]), "--bios" in sys.argv
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    folder = folder.resolve()
    subprocess.run(["qemu-img", "create", "-q", "-f", "qcow2", str(folder / "disk.qcow2"), "40G"], check=True)
    shutil.copyfile("/usr/share/OVMF/OVMF_VARS_4M.fd", folder / "vars.fd")
    disc_with_answers(folder)
    patience = 1 if os.access("/dev/kvm", os.W_OK) else 8

    # Without a network, so the disc has to hold everything.
    computer = Computer(folder, "-cdrom", str(disc), "-drive", f"file={folder}/seed.iso,media=cdrom,index=3", "-nic", "none", "-boot", "d", bios=bios)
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

    computer = Computer(folder, "-nic", f"user,hostfwd=tcp:127.0.0.1:{PORT}-:8480,hostfwd=tcp:127.0.0.1:{OTHER_PORT}-:9000,hostfwd=tcp:127.0.0.1:{SSH_PORT}-:22", bios=bios)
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
    computer.show("repair-screen")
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
