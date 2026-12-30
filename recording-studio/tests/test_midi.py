"""A keyboard and a KORG at the studio, from the cable to the sound and back. They are made of software, but everything
between them and the studio goes through the MIDI of the computer: through Core MIDI on a Mac, here, and through the
kernel on Linux, in tests/soundcard.py."""

import ctypes
import os
import platform
import struct
import subprocess
import sys
import time
import unittest
from pathlib import Path
from urllib.parse import quote

from client import Refused
from test_sounds import share
from test_whole import RATE, Studio, codes, left_side


class Plug:
    """What stands at the other end of a MIDI cable: it hears every byte that the studio sends, and can say something."""

    def __init__(self):
        self.heard = bytearray()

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


def speaks_midi(client, plugs):
    """A keyboard plays the studio's sounds and is recorded. A KORG is asked what it is, gets a sound and the clock of the
    song, and what it plays is kept as notes. Both are pulled out under a hand that plays, and are there again."""
    keyboard, korg = plugs.put_in()
    here, there = client.until(lambda state: plugs.names(state["whole"]["midi"]["inputs"]), 20, "the MIDI plugs")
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

    def records(name, inputs, plays):
        """Somebody plays into a new song. Gives the take, and what was played in it as notes."""
        client.do("create", name=name, client="", rate=RATE, tempo=120, beats=4)
        client.do("add_track", name=name)
        client.do("track", track=1, name=name, inputs=inputs, armed=True, monitor=False, notes=True)
        client.until(lambda state: (state["whole"]["card"] or {}).get("rate") == RATE, 10, "the card")
        client.do("record", **{"from": 0})
        client.until(lambda state: state["now"]["recording"] and state["now"]["position"] > RATE // 2, 20, "recording")
        plays()
        time.sleep(0.5)
        client.do("stop")
        client.until(lambda state: not state["now"]["recording"] and client.project()["tracks"][0]["takes"], 20, "the take")
        take = client.project()["tracks"][0]["takes"][0]
        return take, client.post(f"notes?track=1&take={take['id']}", {"do": "open"})

    def strongest():
        """The key that is heard in the song from its first sound on."""
        client.do("export", stems=False, format="wav", peak=None)
        done = client.until(lambda state: state["exports"] and state["exports"][-1]["state"] == "done" and state["exports"][-1], 60, "the export")
        samples, _ = left_side(client.ask("GET", f"/api/exports/{quote(done['files'][0])}"))
        first = next(at for at, sample in enumerate(samples) if abs(sample) > 0.02)
        tone = samples[first + 4800:first + 4800 + RATE // 2]
        return max(range(57, 81), key=lambda key: share(tone, RATE, 440 * 2 ** ((key - 69) / 12)))

    # The keyboard plays an A, and a track records it.
    def presses():
        keyboard.say(0x90, 69, 100)
        time.sleep(1)
        keyboard.say(0x80, 69, 0)
    client.do("keys", keys={**client.whole()["keys"], "sound": 11, "own": None, "split": None})
    _, opened = records("keyboard", [100, 101], presses)
    [[_, *what, long]] = opened["score"]["parts"][0]["notes"]
    assert what == [1, 69, 100] and 1700 < long < 2500, f"two beats of an A, and not {what} for {long} steps"
    assert (key := strongest()) == 69, f"the A is key 69, and not {key}"

    # The KORG plays with two of its channels while its sound is recorded. The notes that it sends are kept beside the sound,
    # and the studio plays them with sounds of its own.
    pressed = []

    def performs():
        korg.say(0xB0, 0, 121, 0xB0, 32, 3, 0xC0, 73)
        time.sleep(0.2)
        pressed.append(client.state()["now"]["position"])
        korg.say(0x90, 74, 100)
        korg.say(0x99, 36, 90)
        time.sleep(0.2)
        pressed.append(client.state()["now"]["position"])
        time.sleep(0.8)
        korg.say(0x99, 36, 0, 0x90, 74, 0)
    take, opened = records("korg", [0], performs)
    score, begin = opened["score"], opened["begin"]
    part = score["parts"][0]
    assert take["notes"] and not opened["voices"], "a KORG has its own sounds"
    assert sorted(note[1:4] for note in part["notes"]) == [[1, 74, 100], [10, 36, 90]] and all(1700 < note[4] < 2500 for note in part["notes"]), part["notes"]
    assert [data for _, data in part["rest"]] == [[0xB0, 0, 121], [0xB0, 32, 3], [0xC0, 73]], part["rest"]
    # 960 steps in a beat, four beats in a bar and two in a second. The bars begin before the song, with the count.
    places = [(opened["first"] * 3840 + note[0]) * RATE // 1920 for note in part["notes"]]
    assert all(pressed[0] - RATE // 10 < place < pressed[1] for place in places), f"the song was at {pressed}, and the notes are at {places}"
    alone = {**score, "parts": [{**part, "notes": [note for note in part["notes"] if note[1] == 1]}]}
    made = client.post(f"notes?track=1&take={take['id']}&begin={begin}", {"do": "play", "score": alone, "now": False})["take"]
    assert [(one["id"], one.get("played")) for one in client.project()["tracks"][0]["takes"]] == [(take["id"], None), (made, take["id"])]
    assert (key := strongest()) == 74, f"the D is key 74, and not {key}"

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

    # When it is connected while the song plays, it goes on from there. If no tick was due while it was away, it hears first,
    # a second time, that it stops.
    def goes_on(heard):
        while heard[:1] == [(0xFC,)]:
            heard = heard[1:]
        return [message[0] for message in heard[:3]] == [0xF2, 0xFB, 0xF8] and heard[0][1] >= 8

    korg.heard.clear()
    client.do("play", **{"from": 0})
    korg.until(lambda heard: heard.count((0xF8,)) > 48, "a beat or two")
    client.do("wires", wires={**wires, "clock": True, "korg_out": None})
    korg.until(lambda heard: heard[-1:] == [(0xFC,)], "that it goes on alone")
    korg.heard.clear()
    client.do("wires", wires={**wires, "clock": True})
    korg.until(goes_on, "the place in the song")

    # A loose cable: the plugs are back before anybody looked. It takes the studio two seconds.
    for _ in range(3):
        plugs.pull_out()
        keyboard, korg = plugs.put_in()
        korg.until(goes_on, "the place in the song after a loose cable")
    client.do("stop")
    client.until(connected, 20, "both are still connected")
    asks(korg)

    # They are pulled out and are back again, without anybody choosing them anew. The key that was held then ends.
    keyboard.say(0x90, 57, 100)
    client.until(lambda state: state["now"]["mix"][0] > 0.01, 10, "the key that is held")
    plugs.pull_out()
    client.until(lambda state: state["whole"]["midi"]["korg"] == [False, False] and not plugs.names(state["whole"]["midi"]["inputs"]), 20, "the loss of the KORG")
    client.until(lambda state: state["now"]["mix"][0] < 0.001, 10, "the end of the key")
    try:
        client.do("korg", ask={"what": "who"})
        client.until(lambda state: "no_korg" in str(state["whole"]["notes"]), 5, "that there is no KORG")
    except Refused as error:
        assert error.code == "no_korg", error
    _, korg = plugs.put_in()
    client.until(connected, 20, "the KORG again")
    asks(korg)
    client.do("wires", wires={"keyboard": None, "channel": None, "korg_in": None, "korg_out": None, "clock": False})
    return f"{here} and {there}, {counted} ticks in four seconds"


# ---------------------------------------------------------------- Core MIDI

HEARS = ctypes.CFUNCTYPE(None, ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p)


class Virtual(Plug):
    """A device that every program on this Mac sees, as if its plug were in. When it is back it has its number of before, as a
    real one."""

    def __init__(self, plugs, name, number):
        super().__init__()
        self.plugs, self.ticks, self.ears = plugs, [], HEARS(self.listen)      # Core MIDI calls it for as long as it is there
        self.source, self.target = ctypes.c_uint32(), ctypes.c_uint32()
        plugs.does("MIDISourceCreate", plugs.client, plugs.text(name), ctypes.byref(self.source))
        plugs.does("MIDIDestinationCreate", plugs.client, plugs.text(name), self.ears, None, ctypes.byref(self.target))
        for side, one in enumerate((self.source, self.target)):
            plugs.does("MIDIObjectSetIntegerProperty", one, plugs.number, 8490 * number + side)

    def listen(self, packets, *_):
        place, now = packets + 4, time.monotonic()
        for _ in range(ctypes.c_uint32.from_address(packets).value):
            data = ctypes.string_at(place + 10, ctypes.c_uint16.from_address(place + 8).value)
            self.heard += data
            self.ticks += [now] * data.count(0xF8)
            place += 10 + len(data)
            if platform.machine() == "arm64":
                place = (place + 3) & ~3

    def say(self, *data):
        self.plugs.does("MIDIReceived", self.source, struct.pack("=IQH", 1, 0, len(data)) + bytes(data))

    def end(self):
        for one in (self.source, self.target):
            self.plugs.does("MIDIEndpointDispose", one)


class CoreMidi:
    """A keyboard and a KORG at a Mac, whose plugs are put in and pulled out."""

    NAMES = ["A keyboard", "A KORG"]

    def __init__(self):
        self.midi, core = (ctypes.CDLL(f"/System/Library/Frameworks/{name}.framework/{name}") for name in ("CoreMIDI", "CoreFoundation"))
        core.CFStringCreateWithCString.restype = ctypes.c_void_p
        self.text = lambda words: ctypes.c_void_p(core.CFStringCreateWithCString(None, words.encode(), 0x08000100))
        self.client, self.there, self.number = ctypes.c_uint32(), [], ctypes.c_void_p.in_dll(self.midi, "kMIDIPropertyUniqueID")
        self.does("MIDIClientCreate", self.text("the tests"), None, None, ctypes.byref(self.client))

    def does(self, what, *more):
        error = getattr(self.midi, what)(*more)
        assert not error, f"{what}: {error}"

    def names(self, inputs):
        return self.NAMES if set(self.NAMES) <= set(inputs) else None

    def put_in(self):
        self.there = [Virtual(self, name, number) for number, name in enumerate(self.NAMES, 1)]
        return self.there

    def pull_out(self):
        while self.there:
            self.there.pop().end()


class Another:
    """A program beside this one that has the same keyboard and KORG. It knows nothing of what was there before it."""

    DOES = """if True:
        import sys
        from test_midi import CoreMidi
        keyboard, _ = CoreMidi().put_in()
        print("in", flush=True)
        for line in sys.stdin:
            keyboard.say(*map(int, line.split()))
    """

    def __init__(self):
        for _ in range(10):
            self.process = subprocess.Popen([sys.executable, "-B", "-c", self.DOES], cwd=Path(__file__).parent, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
            if self.process.stdout.readline():
                return
            self.end()      # it asked the service that was just ending
            time.sleep(1)
        raise AssertionError("no program gets to the MIDI of this Mac")

    def say(self, *data):
        print(*data, file=self.process.stdin, flush=True)

    def end(self):
        self.process.communicate()


@unittest.skipUnless(sys.platform == "darwin", "on Linux tests/soundcard.py does this")
class Midi(unittest.TestCase):
    def test_a_keyboard_and_a_korg_that_are_plugged_in_later(self):
        studio = Studio(18521, faster=1)
        self.addCleanup(studio.end)
        client, plugs = studio.administrator(), CoreMidi()
        self.addCleanup(plugs.pull_out)
        client.until(lambda state: state["whole"]["midi"], 20, "that it looked what is there")
        print(speaks_midi(client, plugs))

        # The clock is as even as the music. A Mac of GitHub stands still now and then, for up to a second. Then it is measured again.
        _, korg = plugs.there
        client.do("wires", wires={"keyboard": None, "channel": None, "korg_in": None, "korg_out": plugs.NAMES[1], "clock": True})
        client.until(lambda state: state["whole"]["midi"]["korg"] == [False, True], 20, "the KORG")
        for _ in range(3):
            korg.heard.clear()
            korg.ticks.clear()
            client.do("play", **{"from": 0})
            korg.until(lambda heard: heard.count((0xF8,)) > 48 * 5, "five seconds of the clock", 20)
            client.do("stop")
            korg.until(lambda heard: heard[-1:] == [(0xFC,)], "the end")
            gaps = [(later - tick) * 1000 for tick, later in zip(korg.ticks, korg.ticks[1:])]
            even = sum(abs(gap - 1000 / 48) < 3 for gap in gaps) / len(gaps)
            print(f"from tick to tick {min(gaps):.1f} to {max(gaps):.1f} ms, {even:.0%} of them within 3 ms of what they should be")
            if even > 0.9:
                break
        self.assertGreater(even, 0.9, [round(gap, 1) for gap in gaps])

    def test_the_service_of_macos_falls(self):
        """It has all plugs, and no program that asked it before ever gets to the next one. So the studio starts its engine
        anew, but not in the middle of a recording. This is the last test here, because it takes the MIDI from this program too."""
        if not os.environ.get("CI"):
            self.skipTest("it would take the MIDI from every program that runs on this Mac")
        studio, (keyboard, korg) = Studio(18521, faster=1), CoreMidi.NAMES
        self.addCleanup(studio.end)
        client, plugs = studio.administrator(), Another()
        client.until(lambda state: {keyboard, korg} <= set((state["whole"]["midi"] or {}).get("inputs", [])), 30, "the MIDI plugs")
        client.do("wires", wires={"keyboard": keyboard, "channel": None, "korg_in": korg, "korg_out": korg, "clock": False})
        connected = lambda state: state["whole"]["midi"]["korg"] == [True, True] and state["whole"]["midi"]["keyboard"]
        client.until(connected, 20, "both are connected")
        client.do("create", name="A song", client="", rate=RATE, tempo=120, beats=4)
        client.do("add_track", name="A voice")
        client.do("track", track=1, name="A voice", inputs=[0], armed=True, monitor=False, notes=True)
        client.until(lambda state: (state["whole"]["card"] or {}).get("rate") == RATE, 10, "the card")
        client.do("record", **{"from": 0})
        client.until(lambda state: state["now"]["recording"] and state["now"]["position"] > RATE // 2, 20, "recording")
        engine = studio.engine()
        subprocess.run(["sudo", "-n", "killall", "-9", "MIDIServer"], check=True)
        plugs.end()
        plugs = Another()
        self.addCleanup(plugs.end)
        client.until(lambda state: state["whole"]["midi"]["korg"] == [False, False], 10, "the loss of the KORG")
        time.sleep(10)
        self.assertEqual((studio.engine(), client.state()["now"]["recording"]), (engine, True))
        client.do("stop")
        client.until(lambda state: client.project()["tracks"][0]["takes"], 20, "the take")
        self.assertGreater(client.project()["tracks"][0]["takes"][0]["length"], 10 * RATE)
        client.until(lambda state: studio.engine() not in (engine, None) and connected(state), 40, "another engine, which has them again")
        client.until(lambda state: state["now"].get("card"), 10, "the card")
        plugs.say(0x90, 69, 100)
        client.until(lambda state: state["now"]["mix"][0] > 0.01, 10, "the sound of a key")
        plugs.say(0x80, 69, 0)
        self.assertNotIn("engine_fell", codes(client))


if __name__ == "__main__":
    unittest.main()
