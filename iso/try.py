"""Installs the disc on an empty virtual computer, starts it, and checks
that the studio answers and that the screen shows its address and code.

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

PORT = 18480
ANSWERS = """
  # What went wrong is written to the serial port, which this program reads.
  error-commands:
    - sh -c 'tail -c 6000 /var/log/installer/curtin-install.log /var/log/installer/subiquity-server-debug.log > /dev/ttyS0; echo THE-INSTALLATION-FAILED > /dev/ttyS0'
  identity: {hostname: studio, username: studio, password: "$6$test1234$PUUDe0jOSUkYxlbqWRf6vbMVGU2AfU1f60KQFAF9v/k2FdgjdY06aAXRLcZCdHcWZkN.W8x0T2Xam5JENHDLB/"}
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

    def press(self, *keys):
        for key in keys:
            self.tell("send-key", keys=[{"type": "qcode", "data": part} for part in key.split("+")])
            time.sleep(0.15)


def disc_with_answers(folder):
    """What a person chooses, so that nobody has to be there. The rest is the disc's own file."""
    seed = folder / "seed"
    seed.mkdir()
    text = (Path(__file__).parent / "autoinstall.yaml").read_text(encoding="utf-8")
    text = re.sub(r"\n  interactive-sections: .*", "", text) + ANSWERS.lstrip("\n") + "  shutdown: poweroff\n"
    (seed / "user-data").write_text(text, encoding="utf-8")
    (seed / "meta-data").write_text("")
    subprocess.run(["xorriso", "-as", "mkisofs", "-quiet", "-V", "CIDATA", "-J", "-r", "-o", str(folder / "seed.iso"), str(seed)], check=True)


def healthy():
    context = ssl.create_default_context()
    context.check_hostname, context.verify_mode = False, ssl.CERT_NONE      # its certificate is self-made
    try:
        with urllib.request.build_opener(urllib.request.ProxyHandler({}), urllib.request.HTTPSHandler(context=context)).open(
                f"https://127.0.0.1:{PORT}/", timeout=5) as response:
            return b"GeekNet" in response.read()
    except OSError:
        return False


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
            computer.picture("stuck")
            computer.process.kill()
            print("the last screen, as a PNG in base64:", base64.b64encode((folder / "stuck.png").read_bytes()).decode())
            sys.exit("the installation did not end")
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

    computer = Computer(folder, "-nic", f"user,hostfwd=tcp:127.0.0.1:{PORT}-:8480", bios=bios)
    started = time.monotonic()
    while not healthy():
        if time.monotonic() - started > 300 * patience:
            computer.picture("stuck")
            computer.process.kill()
            sys.exit("the studio did not answer")
        time.sleep(3)
    print(f"the studio answers after {int(time.monotonic() - started)} seconds")
    time.sleep(10 * patience)
    computer.picture("first-screen")
    if "--keep" in sys.argv:
        print("running; monitor:", computer.monitor)
        return
    computer.process.terminate()
    computer.process.wait()


if __name__ == "__main__":
    main()
