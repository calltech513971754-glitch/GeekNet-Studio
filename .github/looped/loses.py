"""Only for a while: who loses sound on GitHub's Macs, the studio or the computer itself? A program that does nothing uses the
same card at the same time and counts too, and macOS writes into its log why it left something out."""

import collections
import re
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "recording-studio" / "tests"))
import looped
from looped import CABLE, PASSWORD, RATE, Studio, choose, codes, song

TOOL = Path(tempfile.mkdtemp()) / "idle"


class Idle:
    def __init__(self, frames):
        self.process = subprocess.Popen([TOOL, CABLE.split(":")[1], str(frames)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)

    def end(self):
        return self.process.communicate("", timeout=20)[0].strip()


def shell(command):
    print(f"$ {command}\n{subprocess.run(command, shell=True, capture_output=True, text=True, timeout=120).stdout.strip()[:3500]}", flush=True)


def reasons(since):
    """What macOS wrote about it since then."""
    text = subprocess.run(["sudo", "log", "show", "--start", since, "--style", "compact", "--predicate", '(subsystem == "com.apple.coreaudio" OR process == "coreaudiod") AND eventMessage CONTAINS[c] "overload"'], capture_output=True, text=True, timeout=240).stdout
    lines = [line for line in text.splitlines() if "verload" in line]
    who = collections.Counter((re.search(r"\s(\S+)\[\d+", line) or [None, "?"])[1] for line in lines)
    why = collections.Counter(found[1] for line in lines if (found := re.search(r"cause: ?([\w ]+)", line)))
    print(f"  the log of macOS: {len(lines)} lines, {dict(who)}, {dict(why)}")
    for line in lines[:2] + lines[-1:]:
        print("   ", line[:900])
    sys.stdout.flush()


class Watch(threading.Thread):
    """The most that the studio's own work took of the time that it has, second by second."""

    def __init__(self, client):
        super().__init__(daemon=True)
        self.client, self.loads, self.on = client, [], True

    def run(self):
        while self.on:
            self.loads.append(self.client.state()["now"].get("load", 0))
            time.sleep(1)


def phase(name, client, seconds, frames, record=False):
    since = time.strftime("%Y-%m-%d %H:%M:%S")
    idle, before = Idle(frames), client.state()["now"] if client else None
    watch = Watch(client) if client and not record else None
    if watch:
        watch.start()
    if record:
        client.record(0, seconds)
    else:
        time.sleep(seconds)
    if watch:
        watch.on = False
        watch.join()
    said = f"{name}, {seconds} seconds, buffer {frames}: a program that does nothing: {idle.end()}"
    if client:
        now = client.state()["now"]
        said += f"; the studio: {now['gaps'] - before['gaps']} gaps, {now['skipped'] - before['skipped']} frames lost, late {now['late'] - before['late']}"
        if watch:
            said += f", load at most {max(watch.loads):.3f}, mostly {sorted(watch.loads)[len(watch.loads) // 2]:.3f}"
        if record:
            said += f", notes {codes(client)[-4:]}"
    print(said, flush=True)
    reasons(since)


def main():
    subprocess.run(["clang", "-O2", "-Wall", "-framework", "CoreAudio", "-framework", "CoreFoundation", "-o", TOOL, Path(__file__).with_name("idle_mac.c")], check=True)
    shell("sysctl -n hw.ncpu hw.memsize hw.model machdep.cpu.brand_string; sw_vers; uptime")
    shell("top -l 2 -n 14 -o cpu -stats pid,command,cpu,time | tail -16")
    phase("nobody else", None, 90, 1024)
    studio = Studio(18595, faster=0)
    client = studio.client
    client.studio = studio
    try:
        client.set_up(studio.code, "admin", PASSWORD)
        client.until(lambda state: [card for card in state["whole"]["cards"] if card["id"] == CABLE], 30, "sound cards")
        choose(client, CABLE, CABLE, 1024)
        phase("the studio is open", client, 90, 1024)
        song(client, "what is lost", RATE, 240)
        for number in range(1, 8):
            client.do("add_track", name="more")
            client.do("track", track=client.project()["tracks"][-1]["id"], name=f"input {number + 1}", inputs=[number], armed=True, monitor=False)
        phase("it records 8 tracks", client, 240, 1024, record=True)
        shell("top -l 2 -n 14 -o cpu -stats pid,command,cpu,time | tail -16; uptime")
        choose(client, CABLE, CABLE, 256)
        phase("the studio is open", client, 90, 256)
    finally:
        print((studio.folder / "output.txt").read_text(errors="replace")[-2000:])
        studio.end()


if __name__ == "__main__":
    with looped.cable():
        main()
