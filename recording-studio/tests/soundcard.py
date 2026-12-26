"""The program with the sound system of a real Linux: a small computer in QEMU, with the kernel of Ubuntu and the
sound cards that the kernel can make by itself. One of them is a cable: what is played comes back on its input, which
shows whether a recording lies where it was sung. Another is a card that can be pulled out. Two of its MIDI plugs lead
to this program, which plays the keyboard and the KORG that stand there.

    python3 -B tests/soundcard.py PROGRAM FOLDER [CHECK ...]

half_an_hour is done only when it is named, because it takes that long. It needs apt, gcc, libasound2-dev,
qemu-system-x86_64, busybox-static, cpio, kmod and zstd. FOLDER keeps the kernel for the next time."""

import array
import contextlib
import io
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import threading
import time
import wave
from pathlib import Path
from urllib.parse import quote

sys.path.insert(0, str(Path(__file__).parent))
from client import Client, Refused
from test_midi import Plug, speaks_midi
from test_whole import PASSWORD, RATE, codes, left_side

PORT = 18590
KEYBOARD, KORG = 7000, 7001     # the plugs of the small computer; here they are 11600 higher
MODULES = ["snd-hda-codec-generic", "snd-hda-intel", "snd-aloop", "snd-dummy", "snd-virmidi"]
CABLE, BACK, BUILT_IN = "alsa:hw:CARD=Loopback,DEV=0", "alsa:hw:CARD=Loopback,DEV=1", "alsa:hw:CARD=Intel,DEV=0"
BEGIN = """#!/bin/busybox sh
/bin/busybox --install -s /bin
export PATH=/bin HOME=/data GEEKNET_RECORDING_DATA=/data
mount -t proc proc /proc; mount -t sysfs sys /sys; mount -t devtmpfs dev /dev; mount -t tmpfs -o size=80% tmpfs /data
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
    """The kernel that the disc installs, with all of its modules. Gives back its version."""
    found = re.search(r"Depends: linux-image-(\S+)", run("apt-cache", "depends", "linux-image-generic-hwe-24.04"))[1]
    root = folder / f"kernel-{found}"
    if not root.exists():
        packages = folder / "packages"
        packages.mkdir(parents=True, exist_ok=True)
        run("apt-get", "download", *(f"{kind}-{found}" for kind in ("linux-image", "linux-modules")), cwd=packages)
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
            ["qemu-system-x86_64", *fast, "-m", "8192" if "half_an_hour" in sys.argv else "1024", "-smp", "2", "-nographic", "-no-reboot", "-kernel", disk(folder, program), "-initrd", folder / "disk.gz",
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


class Cable(Plug):
    """A MIDI plug of the small computer's kernel."""

    def __init__(self, computer, port):
        super().__init__()
        device = f"/dev/snd/midiC$(readlink /proc/asound/VirMIDI | tr -dc 0-9)D{port - KEYBOARD}"
        computer.shell(f"nc -l -p {port} < {device} > {device} 2>/dev/null & true")
        computer.until_shell(f"netstat -ltn | grep -c :{port}", "1")
        self.socket = socket.create_connection(("127.0.0.1", port + 11600))
        threading.Thread(target=self.listen, daemon=True).start()

    def listen(self):
        while part := self.socket.recv(4096):
            self.heard += part

    def say(self, *data):
        self.socket.sendall(bytes(data))


class Cables:
    """A keyboard and a KORG at the small computer, whose plugs are put in and pulled out."""

    def __init__(self, computer):
        self.computer, self.driver = computer, "/sys/bus/platform/drivers/snd_virmidi"
        self.device = computer.shell("basename $(readlink -f /sys/class/sound/card$(readlink /proc/asound/VirMIDI | tr -dc 0-9)/device)")
        self.there = True

    def names(self, inputs):
        return inputs[:2] if len(inputs) >= 2 else None

    def put_in(self):
        if not self.there:
            self.computer.shell(f"echo {self.device} > {self.driver}/bind")
            self.there = True
        return [Cable(self.computer, port) for port in (KEYBOARD, KORG)]

    def pull_out(self):
        self.computer.shell("killall nc")    # the kernel waits until nobody uses it
        self.computer.shell(f"echo {self.device} > {self.driver}/unbind")
        self.there = False


def song(client, name, rate=RATE, seconds=20):
    """A song with clicks at every half second, and a track that hears them through the cable."""
    client.do("create", name=name, client="", rate=rate, tempo=120, beats=4)
    samples, clicks = array.array("h", bytes(2 * seconds * rate)), io.BytesIO()
    samples[rate // 2::rate // 2] = array.array("h", [30000]) * (2 * seconds - 1)
    with wave.open(clicks, "wb") as file:
        file.setparams((1, 2, rate, 0, "NONE", None))
        file.writeframes(samples.tobytes())
    client.upload("import", clicks.getvalue(), name="clicks.wav")
    client.do("add_track", name="voice")
    voice = client.project()["tracks"][1]
    client.do("track", track=voice["id"], name="voice", inputs=[0], armed=True, monitor=False)
    client.until(lambda state: (state["whole"]["card"] or {}).get("rate") == rate, 10, "the card at the rate of the song")


def length(client):
    take = client.project()["tracks"][1]["takes"][-1]
    return (take["at"] + take["length"]) / client.project()["rate"]


def stems(client, seconds=60):
    """Makes a file of every track, and gives back their addresses."""
    client.do("export", stems=True, format="wav", peak=None)
    done = client.until(lambda state: state["exports"] and state["exports"][-1]["state"] != "working" and state["exports"][-1], seconds, "the export")
    return [f"/api/exports/{quote(file)}" for file in done["files"]]


def stem(client, name):
    """What is heard of one track."""
    return left_side(client.ask("GET", next(file for file in stems(client) if name in file)))[0]


def places(client, rate=RATE):
    """How far every click of the recording is from where it was played, in frames."""
    samples = stem(client, "voice")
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


def for_long(client, card, late, rate=RATE, minutes=30, others=None):
    """In real time and without a stop, every input of the card on a track of its own, eight at most. Nothing is lost, and
    the last click lies where it was played, or as late as the first one, which may be so many frames.

    A virtual computer may stand still for a moment now and then. Then others tells how often a program that does nothing
    has lost something meanwhile. The studio may do so as often, and every click that is there lies in its place anyway."""
    inputs = min(choose(client, card, card, 1024)["inputs"], 8)
    song(client, "half an hour", rate, 60 * minutes)
    for number in range(1, inputs):
        client.do("add_track", name="more")
        client.do("track", track=client.project()["tracks"][-1]["id"], name=f"input {number + 1}", inputs=[number], armed=True, monitor=False)
    began = time.time()
    client.record(0, 60 * minutes)
    now, tracks = client.state()["now"], client.project()["tracks"][1:]
    said = f"{len(tracks)} tracks at once, {length(client) / 60:.2f} minutes, latency {now['latency']:.1f} ms"
    assert {take["length"] for track in tracks for take in track["takes"]} == {tracks[0]["takes"][0]["length"]} and length(client) > 60 * minutes - 5, said
    lost = [(note["code"], note["more"], round(note["time"] - began)) for note in client.whole()["notes"] if note["code"] in ("samples_lost", "card_gaps", "music_late")]
    skips, most = sum(more for code, more, _ in lost if code == "card_gaps"), 0
    if others:
        most = 2 * others() + 3         # both do so by chance
        said += f", the card skipped {skips} times"
    # What was skipped before it began is not among these.
    assert skips <= most and not [code for code, *_ in lost if code != "card_gaps"], f"{said}, at most {most}; after so many seconds: {lost}"
    for track in tracks[2:]:        # what is played comes back on the first two
        client.do("remove_track", track=track["id"])
    around, end = rate // 100, min(int(length(client)), 60 * minutes) - 1
    for file in stems(client, 900)[1:]:
        away = []
        with wave.open(io.BytesIO(client.ask("GET", file))) as heard:
            for place in range(rate // 2, end * rate, rate // 2):
                heard.setpos(place - around)
                frames, step = heard.readframes(2 * around + late), 3 * heard.getnchannels()
                loud = [abs(int.from_bytes(frames[at:at + 3], "little", signed=True)) for at in range(0, len(frames), step)]
                away.append(loud.index(max(loud)) - around if max(loud) > 0.3 * (1 << 23) else None)
        there = [found for found in away if found is not None]
        first = there[0] if late and there else 0
        wrong = [number for number, found in enumerate(away) if found is None or abs(found - first) > 48]
        gone = len(away) - len(there)   # as many clicks can lie where something was skipped
        assert len(wrong) == gone <= skips, f"{said}; {len(wrong)} of {len(away)} clicks are not in their place, {gone} of them gone, the first after {wrong[0] / 2 + 0.5} seconds: {[away[number] for number in wrong[:20]]}"
        said += f"; {len(there)} of {len(away)} clicks, {min(there)} to {max(there)} frames away"
    return said


def measures(client, _):
    """The sound of the measurement is found, and the clock of the card was right by itself."""
    client.do("measure", input=0)
    found = client.until(lambda state: next((note["more"] for note in state["whole"]["notes"] if note["code"] == "measured"), None), 10, "the measurement")
    assert abs(found["extra"]) <= 24, found
    return found


def stumbles(client, computer):
    """The whole engine stands still for a moment, as on a computer that is much too busy. What was sung meanwhile is
    lost and said, and everything after it still lies in its place, also what is played on the keys and its note."""
    choose(client, BACK, CABLE, 1024)
    song(client, "stumble")
    client.do("add_track", name="keys")
    keys = client.project()["tracks"][2]["id"]
    client.do("track", track=keys, name="keys", inputs=[100, 101], armed=True, monitor=False)
    client.do("keys", keys={**client.whole()["keys"], "sound": 0, "own": None, "split": None, "volume": -14})     # softer than the clicks
    engine = computer.shell("pidof -s geeknet-recording; ps -o pid,args | grep ' engine' | grep -v grep").splitlines()[-1].split()[0]
    client.do("record", **{"from": 0})
    client.until(lambda state: state["now"]["position"] > RATE * 2, 20, "two seconds")
    computer.shell(f"kill -STOP {engine}; usleep 400000; kill -CONT {engine}")
    client.until(lambda state: state["now"]["position"] > RATE * 4, 20, "four seconds")
    line = client.live()
    line.say({"play": "on", "key": 69, "strength": 0.5})
    client.until(lambda state: state["now"]["position"] > RATE * 5, 20, "five seconds")
    line.say({"play": "off", "key": 69})
    line.close()
    client.do("stop")
    client.until(lambda state: not state["now"]["recording"] and client.project()["tracks"][1]["takes"], 20, "the take")
    assert "card_gaps" in codes(client) and "samples_lost" not in codes(client), f"the card is named, and not the disk: {codes(client)}"
    # The large part of the gap is counted at once, and its small rest when the card has run evenly for eight calls,
    # which is a sixth of a second. So a single click may lie in between, up to a quarter of a buffer away.
    found = places(client)
    between = [click for click in found if abs(click) > 48]
    assert len(between) <= 1 and max(map(abs, between), default=0) <= 256, f"everything after the gap in its place: {found}"
    opened = client.post(f"notes?track={keys}&take={client.project()['tracks'][2]['takes'][0]['id']}", {"do": "open"})
    [[at, *_]] = opened["score"]["parts"][0]["notes"]
    begins, note = next(at for at, sample in enumerate(stem(client, "keys")) if abs(sample) > 0.001), (opened["first"] * 3840 + at) * RATE // 1920
    assert abs(begins - note) < RATE // 300, f"the key is heard at {begins}, and its note is at {note}"
    return near([click for click in found if abs(click) <= 48], 48, 7) + (f", and one right after the gap {between[0]}" if between else "") + f"; a key at {begins}, its note at {note}"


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


@contextlib.contextmanager
def far_end(client, computer, form, channels):
    """A program holds the far end of the cable in this form and sends everything back, a little later. The card at our end
    is then one that knows nothing else."""
    choose(client, None, BUILT_IN, 1024)    # the first who opens the cable decides on its form
    computer.shell(f"cable hw:CARD=Loopback,DEV=1 {form} {channels} {RATE} > /tmp/cable.txt 2>&1 & true")
    computer.until_shell("cat /tmp/cable.txt", f"cable: {form}, {channels} channels")
    yield
    choose(client, None, BUILT_IN, 1024)
    computer.shell("killall cable")


def half_an_hour(client, computer):
    """With eight inputs and three bytes for each sample, as with many USB cards."""
    with far_end(client, computer, "S24_3LE", 8):
        return for_long(client, CABLE, 6000)


def knows_odd_cards(client, computer):
    """Cards with three bytes for each sample, as many USB cards have, with 24 bits in four bytes, and with 18 inputs of 16
    bits."""
    said = []
    for form, channels in (("S24_3LE", 2), ("S24_LE", 2), ("S16_LE", 18)):
        with far_end(client, computer, form, channels):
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


def plays_with_devices(client, computer):
    """All of it goes through the MIDI plugs of the kernel."""
    choose(client, BACK, CABLE, 256)
    return speaks_midi(client, Cables(computer))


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

        for check in (records_in_place, measures, stumbles, sets_levels, knows_odd_cards, plays_with_devices, is_pulled_out, half_an_hour):
            for _ in range(sys.argv[3:].count(check.__name__) if sys.argv[3:] else check is not half_an_hour):
                began = time.monotonic()
                print(f"{check.__name__}: {check(client, computer)} ({time.monotonic() - began:.0f} seconds)", flush=True)
    except Refused as error:
        sys.exit(f"refused: {error}\n{computer.said[-3000:]}")
    finally:
        (folder / "said.txt").write_text(computer.said)
        computer.process.kill()


if __name__ == "__main__":
    main()
