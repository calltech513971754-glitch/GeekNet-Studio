"""The program with the sound system of a real Windows or of a real Mac, and with a sound card that is only software. What
it plays is heard again, a cable without a cable, so the tests know to the frame where a recording has to lie.

On Windows the card is there already, and what goes to its loudspeaker is heard because Windows lets a program listen
there. Such a card cannot be pulled out while it plays, so the sound service of Windows is stopped, which takes every card
away from every program. On a Mac the card is cable_mac.c: this program builds it, gives it to macOS for as long as the
tests run, and has to be allowed to use sudo for that.

    python3 -B tests/looped.py PROGRAM [CHECK ...]

half_an_hour is done only when it is named, because it takes that long."""

import contextlib
import ctypes
import json
import os
import plistlib
import subprocess
import sys
import tempfile
import time
import uuid
from pathlib import Path

os.environ["PROGRAM"] = sys.argv[1]
import computer
from client import Refused
from soundcard import choose, for_long, length, near, places, song
from test_whole import PASSWORD, RATE, Studio, codes

MAC = sys.platform == "darwin"
CABLE = "coreaudio:geeknet.test.cable"      # as cable_mac.c calls itself
DRIVER = "/Library/Audio/Plug-Ins/HAL/GeekNetTestCable.driver"


@contextlib.contextmanager
def cable():
    """The card for a Mac. macOS looks for its drivers only when its sound service begins."""
    run = lambda *command: subprocess.run([str(word) for word in command], check=True, timeout=120)
    with tempfile.TemporaryDirectory() as folder:
        made, factory = Path(folder) / Path(DRIVER).name, str(uuid.uuid4()).upper()
        (made / "Contents/MacOS").mkdir(parents=True)
        (made / "Contents/Info.plist").write_bytes(plistlib.dumps({
            "CFBundleIdentifier": "geeknet.test.cable", "CFBundleName": "Test cable", "CFBundleExecutable": "cable", "CFBundlePackageType": "BNDL", "CFBundleVersion": "1", "CFBundleInfoDictionaryVersion": "6.0",
            "CFPlugInFactories": {factory: "make"}, "CFPlugInTypes": {"443ABAB8-E7B3-491A-B985-BEB9187030DB": [factory]}}))
        run("clang", "-O2", "-Wall", "-bundle", "-framework", "CoreAudio", "-framework", "CoreFoundation", "-o", made / "Contents/MacOS/cable", Path(__file__).with_name("cable_mac.c"))
        run("codesign", "--force", "--sign", "-", made)
        try:
            run("sudo", "cp", "-R", made, DRIVER)
            run("sudo", "chown", "-R", "root:wheel", DRIVER)
            run("sudo", "killall", "-9", "coreaudiod")
            yield
        finally:
            run("sudo", "rm", "-rf", DRIVER)
            run("sudo", "killall", "-9", "coreaudiod")


@contextlib.contextmanager
def idle(buffer):
    """A program that does nothing with the cable but count what it loses there, and a function that asks it how often that
    was. The Macs of GitHub are virtual computers. Such a one stands still for a moment now and then, for every program."""
    with tempfile.TemporaryDirectory() as folder:
        tool = Path(folder) / "idle"
        subprocess.run(["clang", "-O2", "-Wall", "-framework", "CoreAudio", "-framework", "CoreFoundation", "-o", tool, Path(__file__).with_name("idle_mac.c")], check=True, timeout=120)
        process = subprocess.Popen([tool, CABLE.split(":")[1], str(buffer)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)

        def times():
            said = process.communicate("", timeout=20)[0]
            print(f"  a program that does nothing: {said.strip()}", flush=True)
            return int(said.split()[2])

        try:
            yield times
        finally:
            process.kill()
            process.wait()


def windows(command):
    done = subprocess.run(["powershell", "-NoProfile", "-Command", command], capture_output=True, text=True, timeout=60)
    assert done.returncode == 0, f"{command}: {done.stdout.strip()} {done.stderr.strip()[:600]}"


def measured(client):
    before = codes(client).count("measured")
    client.do("measure", input=0)
    client.until(lambda _: codes(client).count("measured") > before, 15, "the measurement")
    return [note["more"] for note in client.whole()["notes"] if note["code"] == "measured"][-1]


def records_in_place(client, card, rate):
    """A recording lies where the music was heard, with a long and with a short buffer. What the card says of itself has to
    be enough for that, because few people measure it: the measurement finds nothing to correct."""
    said = []
    for rate, buffer in [(rate, 1024), (rate, 256), *([(44100, 512), (96000, 1024)] if MAC else [])]:
        choose(client, card, card, buffer)
        song(client, f"cable {buffer} {rate}", rate)
        found, before = measured(client), client.whole()["notes"][-1]["number"]
        client.record(0, 4)
        lost = {note["code"]: note["more"] for note in client.whole()["notes"] if note["number"] > before and note["code"] in ("samples_lost", "card_gaps")}
        # On a busy computer a click may lie just where the card has skipped something. The others are in their place.
        there = near(places(client, rate), 48, max(7 - lost.get("card_gaps", 0), 4))
        said.append(f"buffer {buffer} at {rate}: measured {found}, {there}, latency {client.state()['now']['latency']:.1f} ms, {lost or 'nothing lost'}")
        assert abs(found["extra"]) <= (8 if MAC else 48), said      # the card for a Mac says to the frame how late it is
    return "\n  ".join(said)


def stumbles(client, card, rate):
    """The whole engine stands still for a moment. What was sung meanwhile is lost and said, and the rest lies in its place."""
    choose(client, card, card, 1024)
    song(client, "stumble", rate)
    engine, = computer.children(client.studio.process.pid, "engine")
    client.do("record", **{"from": 0})
    client.until(lambda state: state["now"]["position"] > rate * 2, 20, "two seconds")
    computer.hold(engine)
    time.sleep(0.4)
    computer.go_on(engine)
    client.until(lambda state: state["now"]["position"] > rate * 5, 20, "five seconds")
    client.do("stop")
    client.until(lambda state: not state["now"]["recording"] and client.project()["tracks"][1]["takes"], 20, "the take")
    found, said = places(client, rate), codes(client)
    print(f"  {found}, {said[-3:]}, skipped {client.state()['now']['skipped']}", flush=True)
    assert "card_gaps" in said and "samples_lost" not in said, said
    return near(found, 240, 6)


def is_pulled_out(client, card, rate):
    """The card disappears while it records: the recording is kept, it is said, and the card works again when it is back."""
    choose(client, card, card, 1024)
    song(client, "pulled out", rate)
    client.do("record", **{"from": 0})
    place = client.until(lambda state: state["now"]["recording"] and state["now"].get("position", 0) > rate * 2 and state["now"]["position"], 20, "two seconds")
    windows("Stop-Service Audiosrv -Force -ErrorAction Stop")
    client.until(lambda state: not state["whole"]["card"] and "windows_lost" in codes(client), 20, "the loss of the card")
    client.until(lambda state: client.project()["tracks"][1]["takes"], 20, "the take")
    kept, song_at = length(client), place / rate
    assert kept > song_at - 0.2, f"{kept:.2f} seconds were kept of {song_at:.2f}"
    windows("Start-Service Audiosrv -ErrorAction Stop")
    client.until(lambda state: state["whole"]["card"], 30, "the card again")
    client.do("play", **{"from": 0})
    client.until(lambda state: state["now"]["position"] > rate, 20, "music again")
    client.do("stop")
    return f"{kept:.2f} seconds were kept, and the song was at {song_at:.2f}"


class Level:
    """The level of a card, as Windows tells it to every program."""

    def __init__(self, card):
        found = [ctypes.c_void_p() for _ in range(3)]       # all cards, this one, its level
        name = lambda text: (ctypes.c_byte * 16).from_buffer_copy(uuid.UUID(text).bytes_le)
        ctypes.oledll.ole32.CoInitializeEx(None, 0)
        ctypes.oledll.ole32.CoCreateInstance(name("BCDE0395-E52F-467C-8E3D-C4579291692E"), None, 23, name("A95664D2-9614-4F35-A746-DE8DB63617E6"), ctypes.byref(found[0]))
        self.ask(found[0], 5, card.rsplit(":")[-1], ctypes.byref(found[1]))
        self.ask(found[1], 3, name("5CDF2C82-841E-4546-9722-0CF74078229A"), ctypes.c_int(23), None, ctypes.byref(found[2]))
        self.own = found[2]

    @staticmethod
    def ask(what, number, *more):
        """Calls the function that stands at this place in the table of one of Windows' own parts."""
        kinds = [type(one) if isinstance(one, (ctypes.c_int, ctypes.c_float)) else ctypes.c_void_p for one in more]
        table = ctypes.cast(what, ctypes.POINTER(ctypes.POINTER(ctypes.c_void_p))).contents
        ctypes.WINFUNCTYPE(ctypes.HRESULT, ctypes.c_void_p, *kinds)(table[number])(what, *more)

    def says(self):
        volume, off = ctypes.c_float(), ctypes.c_int()
        self.ask(self.own, 9, ctypes.byref(volume))
        self.ask(self.own, 15, ctypes.byref(off))
        return volume.value, not off.value

    def set(self, volume, on):
        self.ask(self.own, 7, ctypes.c_float(volume), None)
        self.ask(self.own, 14, ctypes.c_int(not on), None)


def levels_agree(client, card, rate):
    """The level of the card is the same in the studio as in Windows, whoever changes it."""
    choose(client, card, card, 1024)
    there, said = Level(card), []

    def both(volume, on):
        here, = next(one for one in client.get("levels")["cards"] if one["id"] == card)["levels"]
        said.append(f"{volume:.0%}{'' if on else ' and off'}: {here['decibels']:.1f} dB")
        for found in ((here["volume"], here["on"]), there.says()):
            assert abs(found[0] - volume) < 0.01 and found[1] == on, f"{volume} {on}: {here} here, {there.says()} in Windows"

    for volume, on in ((0.2, True), (0.7, False), (0.9, True)):
        client.do("level", card=card, setting={"name": "Volume", "index": 0, "input": False, "volume": volume, "on": on})
        both(volume, on)
    for volume, on in ((0.45, False), (1.0, True)):
        there.set(volume, on)
        both(volume, on)
    for wrong in ({"name": "Volume", "input": True}, {"name": "Phantom Power", "input": False}):
        try:
            client.do("level", card=card, setting={"index": 0, "volume": 0.5, **wrong})
        except Refused as error:
            assert error.code == "bad_request", error
        else:
            raise AssertionError(f"{wrong} was taken")
    both(1.0, True)
    return ", ".join(said)


def half_an_hour(client, card, rate):
    with idle(1024) if MAC else contextlib.nullcontext() as others:
        return for_long(client, card, 0, rate, others=others)


CHECKS = [records_in_place, stumbles] if MAC else [records_in_place, stumbles, is_pulled_out, levels_agree]


def main():
    studio, wrong = Studio(18595, faster=0, **({} if MAC else {"GEEKNET_TEST_LOOP": "1"})), 0
    client = studio.client
    client.studio = studio
    try:
        client.set_up(studio.code, "admin", PASSWORD)
        client.until(lambda state: [card for card in state["whole"]["cards"] if not MAC or card["id"] == CABLE], 30, "sound cards")
        for card in client.whole()["cards"]:
            print("card:", json.dumps(card))
        print("MIDI:", json.dumps({name: value for name, value in client.whole().items() if "midi" in name}), flush=True)
        card = next(card for card in client.whole()["cards"] if (card["id"] == CABLE if MAC else card["outputs"]))
        rate = RATE if RATE in card["rates"] else card["rates"][0]
        for check in [check for check in [*CHECKS, half_an_hour] if check.__name__ in sys.argv[2:]] or CHECKS:
            # A computer that is much too busy with something else cannot keep up with its card, and the studio says so. Only
            # then is a check tried again, but not the one that takes so long.
            for left in reversed(range(1 if check is half_an_hour else 3)):
                began, notes = time.monotonic(), client.whole()["notes"]
                client.heard = notes[-1]["number"] if notes else 0
                try:
                    print(f"{check.__name__}: {check(client, card['id'], rate)} ({time.monotonic() - began:.0f} seconds)", flush=True)
                    break
                except AssertionError as error:
                    client.do("stop")
                    again = left and "card_gaps" in codes(client)
                    wrong += not again
                    print(f"{'ONCE MORE' if again else 'WRONG'} {check.__name__}: {error}\n  notes: {json.dumps(client.whole()['notes'])[-1500:]}", flush=True)
                    if not again:
                        break
    finally:
        print((studio.folder / "output.txt").read_text(errors="replace")[-3000:])
        studio.end()
    return wrong


if __name__ == "__main__":
    with cable() if MAC else contextlib.nullcontext():
        sys.exit(main())
