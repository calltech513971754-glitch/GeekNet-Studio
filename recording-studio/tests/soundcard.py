"""The program with the sound system of a real Linux: a small computer in QEMU, with the kernel of Ubuntu and the
sound cards that the kernel can make by itself. One of them is a cable: what is played comes back on its input, which
shows whether a recording lies where it was sung. Another is a card that can be pulled out. Two of its MIDI plugs lead
to this program, which plays the keyboard and the KORG that stand there.

    python3 -B tests/soundcard.py PROGRAM FOLDER [CHECK ...]

It needs apt, gcc, libasound2-dev, qemu-system-x86_64, busybox-static, cpio, kmod and zstd. FOLDER keeps the kernel for the next time."""

import json
import os
import re
import shutil
import socket
import subprocess
import sys
import threading
import time
from pathlib import Path
from urllib.parse import quote

sys.path.insert(0, str(Path(__file__).parent))
from client import Client, Refused
from test_sounds import share
from test_whole import PASSWORD, RATE, codes, left_side, sound

PORT = 18590
KEYBOARD, KORG = 7000, 7001     # the plugs of the small computer; here they are 11600 higher
MODULES = ["snd-hda-codec-generic", "snd-hda-intel", "snd-aloop", "snd-dummy", "snd-virmidi"]
CABLE, BACK, BUILT_IN = "alsa:hw:CARD=Loopback,DEV=0", "alsa:hw:CARD=Loopback,DEV=1", "alsa:hw:CARD=Intel,DEV=0"
BEGIN = """#!/bin/busybox sh
/bin/busybox --install -s /bin
export PATH=/bin HOME=/data GEEKNET_RECORDING_DATA=/data
mount -t proc proc /proc; mount -t sysfs sys /sys; mount -t devtmpfs dev /dev; mount -t tmpfs tmpfs /data
ip link set lo up; ip link set eth0 up; ip addr add 10.0.2.15/24 dev eth0
echo /bin/modprobe > /proc/sys/kernel/modprobe
for module in MODULES; do modprobe $module; done
geeknet-recording network on
geeknet-recording run > /dev/console 2>&1 &
while :; do sh; done
"""


def run(*words, **more):
    return subprocess.run([str(word) for word in words], check=True, capture_output=True, text=True, **more).stdout


def kernel(folder):
    """The newest kernel of this Ubuntu, with all of its modules. Gives back its version."""
    found = re.search(r"Depends: linux-image-(\S+)", run("apt-cache", "depends", "linux-image-generic"))[1]
    root = folder / f"kernel-{found}"
    if not root.exists():
        packages = folder / "packages"
        packages.mkdir(parents=True, exist_ok=True)
        run("apt-get", "download", *(f"{kind}-{found}" for kind in ("linux-image", "linux-modules", "linux-modules-extra")), cwd=packages)
        for package in packages.glob("*.deb"):
            run("dpkg-deb", "-x", package, folder / "unpacked")
        shutil.rmtree(packages)
        (folder / "unpacked").rename(root)
        run("depmod", "-b", root, found)
    return root, found


def disk(folder, program):
    """What the small computer has in its memory: busybox, the program with its libraries, and the sound drivers."""
    (source, version), root = kernel(folder), folder / "root"
    shutil.rmtree(root, ignore_errors=True)
    for name in ("bin", "proc", "sys", "dev", "data", "run", "tmp", "lib64"):
        (root / name).mkdir(parents=True)
    shutil.copy2("/usr/bin/busybox", root / "bin/busybox")
    shutil.copy2(program, root / "bin/geeknet-recording")
    run("gcc", "-O2", "-Wall", "-o", root / "bin/cable", Path(__file__).with_name("cable.c"), "-lasound")
    for library in re.findall(r"(/\S+) \(0x", run("ldd", program)):
        (root / library[1:]).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(library, root / library[1:])
    shutil.copytree("/usr/share/alsa", root / "usr/share/alsa", ignore=lambda *_: ["ucm", "ucm2"])
    for module in MODULES:
        for path in re.findall(r"insmod (\S+)", run("modprobe", "-d", source, "-S", version, "--show-depends", module)):
            there = root / Path(path).relative_to(source).with_suffix("")
            if not there.exists():
                there.parent.mkdir(parents=True, exist_ok=True)
                run("zstd", "-q", "-d", path, "-o", there)
    run("depmod", "-b", root, version)
    (root / "init").write_text(BEGIN.replace("MODULES", " ".join(MODULES)))
    (root / "init").chmod(0o755)
    subprocess.run(f"find . | cpio -o -H newc --quiet | gzip -1 > {folder}/disk.gz", shell=True, cwd=root, check=True)
    return next(source.glob("boot/vmlinuz-*"))


class Computer:
    def __init__(self, folder, program):
        fast = ["-enable-kvm", "-cpu", "host"] if os.access("/dev/kvm", os.W_OK) else ["-accel", "tcg,thread=multi", "-cpu", "max"]
        self.process = subprocess.Popen(
            ["qemu-system-x86_64", *fast, "-m", "1024", "-smp", "2", "-nographic", "-no-reboot", "-kernel", disk(folder, program), "-initrd", folder / "disk.gz",
             "-append", "console=ttyS0 quiet panic=-1", "-nic", "user,model=virtio-net-pci" + "".join(f",hostfwd=tcp:127.0.0.1:{here}-:{there}" for here, there in ((PORT, 8490), *((plug + 11600, plug) for plug in (KEYBOARD, KORG)))),
             "-audiodev", "none,id=sound", "-device", "intel-hda", "-device", "hda-duplex,audiodev=sound"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        self.said, self.turns = "", 0
        threading.Thread(target=self.listen, daemon=True).start()

    def listen(self):
        while part := self.process.stdout.read1():
            self.said += part.decode(errors="replace")

    def until(self, what, seconds, since=0):
        end = time.monotonic() + seconds
        while not (found := re.search(what, self.said[since:])):
            if time.monotonic() > end or self.process.poll() is not None:
                raise AssertionError(f"not within {seconds} seconds: {what}\n{self.said[-3000:]}")
            time.sleep(0.05)
        return found

    def shell(self, command, seconds=30):
        """Does something on the small computer, and gives back what it says."""
        self.turns += 1
        since, mark = len(self.said), f"done-{self.turns}"
        self.process.stdin.write(f"{command}; echo {mark[:4]}''{mark[4:]}\n".encode())
        self.process.stdin.flush()
        self.until(rf"(?m)^{mark}", seconds, since)
        return re.sub(r"\r|\x1b\[[\d;?]*[a-zA-Z]", "", self.said[since:]).rsplit(mark, 1)[0].split(f"''{mark[4:]}", 1)[-1].strip()

    def until_shell(self, command, what, seconds=20):
        end = time.monotonic() + seconds
        while (said := self.shell(command)) != what:
            assert time.monotonic() < end, f"not within {seconds} seconds: {command}: {said}"
            time.sleep(0.1)

    def threads(self):
        """The names of the program's threads, with their priority and how they are scheduled: 1 is before everything."""
        said = self.shell("for task in /proc/[0-9]*/task/[0-9]*; do cut -d' ' -f2,40,41 $task/stat; done")
        return [tuple(line.rsplit(" ", 2)) for line in said.splitlines() if "cpal" in line]


class Plug:
    """What stands at the other end of a MIDI cable: it hears every byte that the studio sends, and can say something."""

    def __init__(self, computer, port):
        device = f"/dev/snd/midiC$(readlink /proc/asound/VirMIDI | tr -dc 0-9)D{port - KEYBOARD}"
        computer.shell(f"nc -l -p {port} < {device} > {device} 2>/dev/null & true")
        computer.until_shell(f"netstat -ltn | grep -c :{port}", "1")
        self.socket = socket.create_connection(("127.0.0.1", port + 11600))
        self.heard = bytearray()
        threading.Thread(target=self.listen, daemon=True).start()

    def listen(self):
        while part := self.socket.recv(4096):
            self.heard += part

    def say(self, *data):
        self.socket.sendall(bytes(data))

    def until(self, check, what, seconds=10):
        end = time.monotonic() + seconds
        while not (found := check(messages(self.heard))):
            assert time.monotonic() < end, f"not within {seconds} seconds: {what}; heard: {self.heard.hex(' ')}"
            time.sleep(0.02)
        return found


def messages(data):
    """The bytes of a MIDI cable as messages. A status that is the same as the one before may be left out."""
    found, status, waits = [], None, []
    for byte in data:
        if byte >= 0xF8:
            found.append((byte,))
        elif byte == 0xF7 and waits[:1] == [0xF0]:
            found.append((*waits, byte))
            waits = []
        elif byte & 0x80:
            status, waits = byte, [byte]
            if byte in (0xF0,):
                continue
        else:
            waits = waits or [status]
            waits.append(byte)
        if waits and waits[0] != 0xF0 and len(waits) == {0xC0: 2, 0xD0: 2}.get(waits[0] & 0xF0, 3):
            found.append(tuple(waits))
            waits = []
    return found


def song(client, name, rate=RATE):
    """A song with clicks at every half second, and a track that hears them through the cable."""
    client.do("create", name=name, client="", rate=rate, tempo=120, beats=4)
    client.upload("import", sound(20, at=range(rate // 2, 20 * rate, rate // 2), rate=rate), name="clicks.wav")
    client.do("add_track", name="voice")
    voice = client.project()["tracks"][1]
    client.do("track", track=voice["id"], name="voice", inputs=[0], armed=True, monitor=False)
    client.until(lambda state: (state["whole"]["card"] or {}).get("rate") == rate, 10, "the card at the rate of the song")


def length(client):
    take = client.project()["tracks"][1]["takes"][-1]
    return (take["at"] + take["length"]) / client.project()["rate"]


def places(client, rate=RATE):
    """How far every click of the recording is from where it was played, in frames."""
    client.do("export", stems=True, format="wav", peak=None)
    done = client.until(lambda state: state["exports"] and state["exports"][-1]["state"] != "working" and state["exports"][-1], 60, "the export")
    samples, _ = left_side(client.ask("GET", f"/api/exports/{quote(next(name for name in done['files'] if 'voice' in name))}"))
    found = [at for at in range(1, len(samples) - 1) if abs(samples[at]) > 0.3 and abs(samples[at]) >= abs(samples[at - 1]) and abs(samples[at]) > abs(samples[at + 1])]
    return [(at + rate // 4) % (rate // 2) - rate // 4 for at in found]


def choose(client, input, output, buffer):
    refused = codes(client).count("refused")
    client.do("card", input=input, output=output, buffer=buffer)
    card = client.until(lambda state: (state["whole"]["card"] or {}).get("output") == output and state["whole"]["card"]["buffer"] == buffer and state["whole"]["card"], 20, "the card")
    assert client.whole()["cards"] and codes(client).count("refused") == refused, codes(client)
    return card


def near(found, frames, count):
    assert len(found) >= count and max(map(abs, found)) <= frames, f"every click where it was played: {found}"
    return f"{len(found)} clicks, at most {max(map(abs, found))} frames away"


def records_in_place(client, computer):
    """With a long and a short buffer and at both usual rates, a recording lies where the music was heard."""
    said = []
    for buffer, rate in ((1024, 48000), (256, 44100)):
        choose(client, BACK, CABLE, buffer)
        song(client, f"cable {buffer}", rate)
        client.record(0, 4)
        assert 4 <= length(client) < 5, length(client)
        assert "samples_lost" not in codes(client) and "card_gaps" not in codes(client), codes(client)
        said.append(f"buffer {buffer} at {rate}: {near(places(client, rate), 24, 8)}, latency {client.state()['now']['latency']:.1f} ms")
    threads = computer.threads()
    assert len(threads) == 2 and all(thread[1:] == ("70", "1") for thread in threads), f"the sound comes before other work: {threads}"
    return said


def measures(client, _):
    """The sound of the measurement is found, and the clock of the card was right by itself."""
    client.do("measure", input=0)
    found = client.until(lambda state: next((note["more"] for note in state["whole"]["notes"] if note["code"] == "measured"), None), 10, "the measurement")
    assert abs(found["extra"]) <= 24, found
    return found


def stumbles(client, computer):
    """The whole engine stands still for a moment, as on a computer that is much too busy. What was sung meanwhile is
    lost and said, and everything after it still lies in its place."""
    choose(client, BACK, CABLE, 1024)
    song(client, "stumble")
    engine = computer.shell("pidof -s geeknet-recording; ps -o pid,args | grep ' engine' | grep -v grep").splitlines()[-1].split()[0]
    client.do("record", **{"from": 0})
    client.until(lambda state: state["now"]["position"] > RATE * 2, 20, "two seconds")
    computer.shell(f"kill -STOP {engine}; usleep 400000; kill -CONT {engine}")
    client.until(lambda state: state["now"]["position"] > RATE * 5, 20, "five seconds")
    client.do("stop")
    client.until(lambda state: not state["now"]["recording"] and client.project()["tracks"][1]["takes"], 20, "the take")
    assert "card_gaps" in codes(client), codes(client)
    # The large part of the gap is counted at once, and its small rest when the card has run evenly for eight calls,
    # which is a sixth of a second. So a single click may lie in between, up to a quarter of a buffer away.
    found = places(client)
    between = [click for click in found if abs(click) > 48]
    assert len(between) <= 1 and max(map(abs, between), default=0) <= 256, f"everything after the gap in its place: {found}"
    return near([click for click in found if abs(click) <= 48], 48, 7) + (f", and one right after the gap {between[0]}" if between else "")


def sets_levels(client, _):
    """The card's own volumes are read, set and kept."""
    place = "alsa:hw:CARD=Dummy,DEV=0"
    choose(client, place, place, 256)
    read = lambda: next(card["levels"] for card in client.ask("GET", "/api/levels")["cards"] if card["id"] == place)
    before = read()
    one = next(level for level in before if level["input"] and level["volume"] is not None)
    for setting in ({"volume": 0.25}, {"on": not one["on"]}):
        client.do("level", card=place, setting={"name": one["name"], "index": one["index"], "input": True, **setting})
    after = next(level for level in read() if (level["name"], level["index"], level["input"]) == (one["name"], one["index"], True))
    assert abs(after["volume"] - 0.25) < 0.02 and after["on"] != one["on"], (one, after)
    return f"{len(before)} controls; {one['name']}: {one['volume']} {one['on']}, then {after['volume']} {after['on']}"


def knows_odd_cards(client, computer):
    """Cards with three bytes for each sample, as many USB cards have, with 24 bits in four bytes, and with 18 inputs of 16
    bits. A program holds the far end of the cable in that form and sends everything back, a little later."""
    said = []
    for form, channels in (("S24_3LE", 2), ("S24_LE", 2), ("S16_LE", 18)):
        choose(client, None, BUILT_IN, 1024)    # the first who opens the cable decides on its form
        computer.shell(f"cable hw:CARD=Loopback,DEV=1 {form} {channels} {RATE} > /tmp/cable.txt 2>&1 & true")
        computer.until_shell("cat /tmp/cable.txt", f"cable: {form}, {channels} channels")
        card = choose(client, CABLE, CABLE, 512)
        assert (card["inputs"], card["outputs"]) == (channels, channels), card
        song(client, form)
        client.do("record", **{"from": 0})
        client.until(lambda state: state["now"]["recording"] and state["now"].get("position", 0) > RATE * 4, 40, "four seconds")
        assert f"format: {form}" in computer.shell("cat /proc/asound/Loopback/pcm0c/sub0/hw_params"), form
        client.do("stop")
        client.until(lambda state: not state["now"]["recording"] and client.project()["tracks"][1]["takes"], 20, "the take")
        found = places(client)
        assert 6 <= len(found) <= 9 and 0 < min(found) and max(found) < 6000, f"a click for every half second, and nothing else: {form} {found}"
        choose(client, None, BUILT_IN, 1024)
        computer.shell("killall cable")
        said.append(f"{form} with {channels}: {len(found)} clicks")
    return ", ".join(said)


def is_pulled_out(client, computer):
    """The card disappears while it records: the recording is kept, it is said, and the card works again when it is back."""
    choose(client, "alsa:hw:CARD=Dummy,DEV=0", "alsa:hw:CARD=Dummy,DEV=0", 256)
    choose(client, BUILT_IN, BUILT_IN, 1024)
    song(client, "pulled out")
    client.do("record", **{"from": 0})
    place = client.until(lambda state: state["now"]["recording"] and state["now"].get("position", 0) > RATE * 2 and state["now"], 20, "two seconds")
    address = computer.shell("basename $(readlink -f /sys/class/sound/card0/device)")
    assert re.fullmatch(r"[\da-f:.]+", address), address
    computer.shell(f"echo 1 > /sys/bus/pci/devices/{address}/remove")
    client.until(lambda state: not state["whole"]["card"] and "card_lost" in codes(client), 20, "the loss of the card")
    client.until(lambda state: client.project()["tracks"][1]["takes"], 20, "the take")
    # The card of the virtual computer throws away up to a buffer whenever it runs empty, which happens often. The music
    # waits for it, so the song is never ahead of the recording.
    kept, gaps, song_at = length(client), place["gaps"], place["position"] / RATE
    assert kept > song_at - 0.15, f"{kept:.2f} seconds were kept of {song_at:.2f}, with {gaps} gaps"
    client.until(lambda state: BUILT_IN not in [card["id"] for card in state["whole"]["cards"]], 20, "a list without it")
    computer.shell("echo 1 > /sys/bus/pci/rescan")
    client.until(lambda state: state["whole"]["card"] and BUILT_IN in [card["id"] for card in state["whole"]["cards"]], 30, "the card again")
    client.do("play", **{"from": 0})
    client.until(lambda state: state["now"]["position"] > RATE, 20, "music again")
    client.do("stop")
    return f"{kept:.2f} seconds were kept, and the song was at {song_at:.2f}, after {gaps} gaps"


def speaks_midi(client, computer):
    """A keyboard plays the studio's sounds and is recorded. A KORG is asked what it is, gets a sound and the clock of the
    song. Both are pulled out under a hand that plays, and are there again. All of it goes through the MIDI plugs of the
    kernel."""
    choose(client, BACK, CABLE, 256)
    keyboard, korg = Plug(computer, KEYBOARD), Plug(computer, KORG)
    names = client.until(lambda state: len(state["whole"]["midi"]["inputs"]) >= 2 and state["whole"]["midi"]["inputs"], 20, "the MIDI plugs")
    here, there = names[:2]
    wires = {"keyboard": here, "channel": None, "korg_in": there, "korg_out": there, "clock": False}
    client.do("wires", wires=wires)
    connected = lambda state: state["whole"]["midi"]["korg"] == [True, True] and state["whole"]["midi"]["keyboard"]
    client.until(connected, 20, "both are connected")

    def asks(korg):
        korg.heard.clear()
        client.do("korg", ask={"what": "who"})
        korg.until(lambda heard: (0xF0, 0x7E, 0x7F, 0x06, 0x01, 0xF7) in heard, "the question what it is")
        answer = [0xF0, 0x7E, 0x00, 0x06, 0x02, 0x42, 0x5E, 0x00, 0x04, 0x00, 0x00, 0x02, 0x01, 0x03, 0xF7]
        korg.say(*answer)
        client.until(lambda state: state["whole"]["korg"] and state["whole"]["korg"][-1]["bytes"] == answer, 10, "its answer")
    asks(korg)
    korg.heard.clear()
    client.do("korg", ask={"what": "choose", "channel": 4, "high": 121, "low": 5, "program": 24})
    korg.until(lambda heard: heard == [(0xB3, 0, 121), (0xB3, 32, 5), (0xC3, 24)], "a sound")

    # The keyboard plays an A, and a track records it.
    client.do("create", name="keyboard", client="", rate=RATE, tempo=120, beats=4)
    client.do("keys", keys={**client.whole()["keys"], "sound": 11, "own": None, "split": None})
    client.do("add_track", name="keys")
    client.do("track", track=1, name="keys", inputs=[100, 101], armed=True, monitor=False)
    client.until(lambda state: (state["whole"]["card"] or {}).get("rate") == RATE, 10, "the card")
    client.do("record", **{"from": 0})
    client.until(lambda state: state["now"]["recording"] and state["now"]["position"] > RATE // 2, 20, "recording")
    keyboard.say(0x90, 69, 100)
    time.sleep(1)
    keyboard.say(0x80, 69, 0)
    time.sleep(0.5)
    client.do("stop")
    client.until(lambda state: not state["now"]["recording"] and client.project()["tracks"][0]["takes"], 20, "the take")
    client.do("export", stems=False, format="wav", peak=None)
    done = client.until(lambda state: state["exports"] and state["exports"][-1]["state"] == "done" and state["exports"][-1], 60, "the export")
    samples, _ = left_side(client.ask("GET", f"/api/exports/{quote(done['files'][0])}"))
    first = next(at for at, sample in enumerate(samples) if abs(sample) > 0.02)
    tone = samples[first + 4800:first + 4800 + RATE // 2]
    key = max(range(57, 81), key=lambda key: share(tone, RATE, 440 * 2 ** ((key - 69) / 12)))
    assert key == 69, f"the A is key 69, and not {key}"

    # Twenty-four ticks in a beat, from the start of the song and from the middle of it.
    client.do("wires", wires={**wires, "clock": True})
    counted = []
    for start, begins in ((0, [(0xFA,)]), (RATE * 3, [(0xF2, 24, 0), (0xFB,)])):
        korg.heard.clear()
        client.do("play", **{"from": start})
        client.until(lambda state: state["now"]["position"] > start + 4 * RATE, 30, "four seconds")
        client.do("stop")
        heard = korg.until(lambda heard: heard[-1:] == [(0xFC,)] and heard, "the end")
        heard = heard[1:] if heard[0] == (0xFC,) else heard
        ticks = heard.count((0xF8,))
        assert [one for one in heard if one != (0xF8,)] == [*begins, (0xFC,)] and heard[:len(begins)] == begins, heard[:4]
        counted.append(ticks)
        assert 4 * 48 - 2 <= ticks <= 4 * 48 + 48, f"{ticks} ticks in a little more than four seconds"

    # When it is connected while the song plays, it goes on from there.
    korg.heard.clear()
    client.do("play", **{"from": 0})
    korg.until(lambda heard: heard.count((0xF8,)) > 48, "a beat or two")
    client.do("wires", wires={**wires, "clock": True, "korg_out": None})
    korg.until(lambda heard: heard[-1:] == [(0xFC,)], "that it goes on alone")
    korg.heard.clear()
    client.do("wires", wires={**wires, "clock": True})
    korg.until(lambda heard: [message[0] for message in heard[:3]] == [0xF2, 0xFB, 0xF8] and heard[0][1] >= 8, "the place in the song")
    client.do("stop")

    # They are pulled out and are back again, without anybody choosing them anew. The key that was held then ends.
    device = computer.shell("basename $(readlink -f /sys/class/sound/card$(readlink /proc/asound/VirMIDI | tr -dc 0-9)/device)")
    keyboard.say(0x90, 57, 100)
    client.until(lambda state: state["now"]["mix"][0] > 0.01, 10, "the key that is held")
    computer.shell("killall nc")    # the kernel waits until nobody uses it
    computer.shell(f"echo {device} > /sys/bus/platform/drivers/snd_virmidi/unbind")
    client.until(lambda state: state["whole"]["midi"]["korg"] == [False, False] and not state["whole"]["midi"]["inputs"], 20, "the loss of the KORG")
    client.until(lambda state: state["now"]["mix"][0] < 0.001, 10, "the end of the key")
    try:
        client.do("korg", ask={"what": "who"})
        client.until(lambda state: "no_korg" in str(state["whole"]["notes"]), 5, "that there is no KORG")
    except Refused as error:
        assert error.code == "no_korg", error
    computer.shell(f"echo {device} > /sys/bus/platform/drivers/snd_virmidi/bind")
    client.until(connected, 20, "the KORG again")
    asks(Plug(computer, KORG))
    client.do("wires", wires={"keyboard": None, "channel": None, "korg_in": None, "korg_out": None, "clock": False})
    return f"{here} and {there}, {counted} ticks in four seconds"


def main():
    program, folder = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
    computer, began = Computer(folder, program), time.monotonic()
    try:
        code = computer.until(r"Setup code: (\S+)", 240)[1]
        print(f"started in {time.monotonic() - began:.0f} seconds")
        client = Client(f"https://127.0.0.1:{PORT}")
        client.set_up(code, "admin", PASSWORD)
        client.until(lambda state: len(state["whole"]["cards"]) > 3, 30, "sound cards")
        cards = {card["id"]: card for card in client.whole()["cards"]}
        for card in cards.values():
            print("card:", json.dumps(card))
        assert {CABLE, BACK, BUILT_IN} <= set(cards), "every card of the computer is there"
        assert not any(word in card for card in cards for word in ("plug", "null", "default", "dmix", "surround")), "only cards that exist"
        assert (cards[BUILT_IN]["inputs"], cards[BUILT_IN]["outputs"]) == (2, 2), "as many channels as the card has"

        for check in (records_in_place, measures, stumbles, sets_levels, knows_odd_cards, speaks_midi, is_pulled_out):
            for _ in range(sys.argv[3:].count(check.__name__) if sys.argv[3:] else 1):
                began = time.monotonic()
                print(f"{check.__name__}: {check(client, computer)} ({time.monotonic() - began:.0f} seconds)", flush=True)
    except Refused as error:
        sys.exit(f"refused: {error}\n{computer.said[-3000:]}")
    finally:
        (folder / "said.txt").write_text(computer.said)
        computer.process.kill()


if __name__ == "__main__":
    main()
