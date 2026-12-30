"""The whole program, as people use it and as strangers try it: it runs as it will in a studio, with a sound card
that exists only for tests. Standard library only.

    python3 -B -m unittest discover -s tests

PROGRAM=file names the program; otherwise it is the one that cargo built. Nothing here contacts another computer."""

import array
import atexit
import functools
import io
import json
import math
import os
import re
import shutil
import socket
import ssl
import subprocess
import sys
import tempfile
import time
import unittest
import wave
import zipfile
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).parent))
import computer
from client import Client, Live, Refused, one_time_code

HERE = Path(__file__).resolve().parent.parent
BUILT = [HERE / "target" / kind / f"geeknet-recording{'.exe' if computer.WINDOWS else ''}" for kind in ("release", "debug")]
PROGRAM = os.environ.get("PROGRAM") or str(max((path for path in BUILT if path.exists()), key=lambda path: path.stat().st_mtime, default=BUILT[0]))
PASSWORD = "a password for tests"
RATE = 48000
FASTER = 4      # the test card's clock


class Studio:
    """One computer with the program on it."""

    def __init__(self, port, network=False, faster=FASTER, **more):
        self.folder = Path(tempfile.mkdtemp(prefix="geeknet-whole-"))
        self.port, self.network = port, network
        self.plugs = self.folder / "plugs"      # the only plug-ins that it knows, whatever is installed on this computer
        self.plugs.mkdir()
        self.settings = {**os.environ, "GEEKNET_RECORDING_DATA": str(self.data), "GEEKNET_TEST_CARD": str(faster), "GEEKNET_PLUG_FOLDERS": str(self.plugs), **more}
        self.run("port", str(port))
        self.run("network", "on" if network else "off")
        self.start()

    @property
    def data(self):
        return self.folder / "data"

    def run(self, *words, answers="", check=True):
        return subprocess.run([PROGRAM, *words], env=self.settings, input=answers, capture_output=True, text=True, check=check)

    def start(self):
        self.output = open(self.folder / "output.txt", "ab+")       # noqa: SIM115, it lives as long as the program
        begin = self.output.seek(0, os.SEEK_END)
        self.process = subprocess.Popen([PROGRAM, "run"], env=self.settings, stdout=self.output, stderr=subprocess.STDOUT, **computer.ALONE)
        atexit.register(lambda process=self.process: process.poll() is None and process.kill())     # when somebody stops the tests
        self.client = Client(f"{'https' if self.network else 'http'}://127.0.0.1:{self.port}")
        end = time.monotonic() + 20
        while True:
            try:
                needed = self.client.get("setup")["needed"]
                break
            except OSError:
                if time.monotonic() > end or self.process.poll() is not None:
                    raise AssertionError("the program did not start: " + (self.folder / "output.txt").read_text()) from None
                time.sleep(0.05)
        self.code = re.search(r"Setup code: (\S+)", (self.folder / "output.txt").read_bytes()[begin:].decode())[1] if needed else None

    def administrator(self):
        """Signs the first one in, and takes the card for tests."""
        self.client.set_up(self.code, "admin", PASSWORD)
        return self.card_for_tests()

    def card_for_tests(self):
        """The computer may have a card of its own as well."""
        try:
            self.client.until(lambda state: state["whole"]["card"], 10, "a sound card")
        except AssertionError as error:
            raise AssertionError(f"{error}\n{computer.where(self.engine())}") from None
        if self.client.whole()["card"]["output"] != "test":
            self.client.do("card", input="test", output="test", buffer=256)
            self.client.until(lambda state: (state["whole"]["card"] or {}).get("output") == "test", 10, "the card for tests")
        return self.client

    def person(self, role):
        self.client.post("users", {"do": "add", "name": role, "password": PASSWORD, "role": role})
        return Client(self.client.address).sign_in(role, PASSWORD)

    def pull_the_plug(self):
        """Everything that runs is gone at once, the engine too."""
        computer.pull_the_plug(self.process)

    def engine(self):
        """The number of its process."""
        return next(iter(computer.children(self.process.pid, "engine")), None)

    def stop(self):
        return computer.stop(self.process)

    def end(self):
        if self.process.poll() is None:
            self.pull_the_plug()
        self.output.close()
        shutil.rmtree(self.folder)


def sound(seconds, at=(), rate=RATE, channels=1, tone=0.0):
    """A WAV file with a click at some places, over a tone."""
    samples = array.array("h", [0]) * (int(seconds * rate) * channels)
    for index in range(0, len(samples), channels):
        value = int(32000 * tone * math.sin(index / channels * 440 * 2 * math.pi / rate))
        for channel in range(channels):
            samples[index + channel] = value
    for place in at:
        for channel in range(channels):
            samples[place * channels + channel] = 30000
    data = io.BytesIO()
    with wave.open(data, "wb") as file:
        file.setparams((channels, 2, rate, 0, "NONE", None))
        file.writeframes(samples.tobytes())
    return data.getvalue()


def left_side(data):
    """The left side of a WAV file with 24 bits, from -1 to 1, and its rate."""
    with wave.open(io.BytesIO(data)) as file:
        assert file.getsampwidth() == 3
        step, frames = 3 * file.getnchannels(), file.readframes(file.getnframes())
        return [int.from_bytes(frames[at:at + 3], "little", signed=True) / 8388608 for at in range(0, len(frames), step)], file.getframerate()


def style_file(parts, tempo=96, division=384):
    """A MIDI file as a KORG writes a style, but made up here. Every part: its name, so many bars, and its notes as
    (where it begins, channel, key, strength, how long)."""
    def number(value):
        data = [value & 127]
        while value := value >> 7:
            data.insert(0, value & 127 | 128)
        return bytes(data)
    events, start = [(0, b"\xff\x51\x03" + round(6e7 / tempo).to_bytes(3, "big"))], 0
    for name, bars, notes in parts:
        events += [(start, b"\xff\x06" + number(len(name)) + name.encode()), (start, b"\xff\x58\x04\x04\x02\x18\x08")]
        for channel in sorted({note[1] - 1 for note in notes}):
            events += [(start, bytes(data)) for data in ((0xB0 | channel, 0, 121), (0xB0 | channel, 32, 3), (0xC0 | channel, 24), (0xB0 | channel, 11, 100))]
        for at, channel, key, strength, long in notes:
            events += [(start + at, bytes((0x90 | channel - 1, key, strength))), (start + at + long, bytes((0x80 | channel - 1, key, 64)))]
        start += bars * 4 * division
    track, now = b"", 0
    for at, data in sorted(events + [(start, b"\xff\x2f\x00")], key=lambda event: event[0]):
        track, now = track + number(at - now) + data, at
    return b"MThd" + bytes((0, 0, 0, 6, 0, 0, 0, 1)) + division.to_bytes(2, "big") + b"MTrk" + len(track).to_bytes(4, "big") + track


def codes(client):
    """What the studio said, since a test began that is patient."""
    return [note["code"] for note in client.whole()["notes"] if note["number"] > getattr(client, "heard", 0)]


def patient(test):
    """The test card is four times as fast as a real one. A computer that is busy with something else cannot always keep
    up with it, and the studio says so. Only then is such a test tried again."""

    @functools.wraps(test)
    def tries(self):
        for last in (False, False, True):
            notes = self.client.whole()["notes"]
            self.client.heard = notes[-1]["number"] if notes else 0
            try:
                return test(self)
            except AssertionError as error:
                said = codes(self.client)
                if last or not {"music_late", "samples_lost", "card_gaps"}.intersection(said):
                    raise
                print(f"\n{test.__name__} once more, the computer was too busy: {said}, {str(error).splitlines()[0]}")

    return tries


class Song(unittest.TestCase):
    """What a singer and a sound engineer do."""

    @classmethod
    def setUpClass(cls):
        cls.studio = Studio(18510)
        cls.client = cls.studio.administrator()

    @classmethod
    def tearDownClass(cls):
        cls.studio.end()

    def song(self, name="שיר לבדיקה", armed=1, **more):
        """A new song with tracks that are ready to record."""
        self.id = self.client.do("create", **{"name": name, "client": "אמל", "rate": RATE, "tempo": 120, "beats": 4, **more})["id"]
        for number in range(armed):
            self.client.do("add_track", name=f"קול {number + 1}")
            self.arm(number, [number])
        self.client.until(lambda state: (state["whole"]["card"] or {}).get("rate") == more.get("rate", RATE), 10, "the card at the rate of the song")

    def arm(self, index, inputs, armed=True):
        track = self.track(index)
        self.client.do("track", track=track["id"], name=track["name"], inputs=inputs, armed=armed, monitor=False)

    def track(self, index=0):
        return self.client.project()["tracks"][index]

    def export(self, **more):
        self.client.do("export", **{"stems": False, "format": "wav", "peak": None, **more})
        done = self.client.until(lambda state: state["exports"] and state["exports"][-1]["state"] != "working" and state["exports"][-1], 60, "the export")
        self.assertEqual((done["state"], done["error"]), ("done", None))
        return done["files"]

    def file(self, name):
        from urllib.parse import quote
        return self.client.ask("GET", f"/api/exports/{quote(name)}")

    @patient
    def test_a_voice_lands_where_the_singer_heard_the_music(self):
        self.song(armed=0)
        self.client.upload("import", sound(3, at=(24000, 72000)), name="פלייבק.wav")
        self.client.do("add_track", name="קול")
        self.arm(1, [0])        # it hears what comes out of the headphones
        self.client.record(0, 3.2 / FASTER)
        names = self.export(stems=True)
        self.assertEqual(len(names), 2)
        for name in names:
            samples, rate = left_side(self.file(name))
            self.assertEqual(rate, RATE)
            for place in (24000, 72000):
                part = [abs(sample) for sample in samples[place - 400:place + 400]]
                self.assertLessEqual(abs(part.index(max(part)) - 400), 1, name)
        self.assertEqual(codes(self.client), [])

    def phones(self, **more):
        """The singer's headphones on the outputs 3 and 4, which the input 8 of the test card hears."""
        self.client.do("phones", phones={"output": 2, "volume": 0, "only_click": True, "talk": 3, "talk_volume": 0, **more})
        self.client.until(lambda state: (state["whole"]["card"] or {}).get("outputs") == 4, 10, "the outputs of the headphones")
        self.addCleanup(self.client.do, "phones", phones={"output": None, "volume": 0, "only_click": False, "talk": None, "talk_volume": 0})
        for number, inputs in enumerate(([0], [7])):
            self.client.do("add_track", name=("בחדר", "באוזניות")[number])
            self.arm(-1, inputs)
        self.client.do("desk", desk={**self.client.whole()["desk"], "count_in": 0, "click": False})

    def heard(self):
        """What was heard in the control room, and in the headphones."""
        files = self.export(stems=True)
        return [left_side(self.file(next(name for name in files if where in name)))[0] for where in ("בחדר", "באוזניות")]

    @patient
    def test_the_singer_has_a_mix_of_their_own(self):
        self.song(armed=0)
        self.client.upload("import", sound(3, at=(24000, 72000)), name="פלייבק.wav")
        music = self.track()
        self.phones()
        self.client.do("strip", track=music["id"], strip={**music["strip"], "muted": True})
        self.client.do("cue", track=music["id"], level=-6)
        self.client.record(0, 3.2 / FASTER)
        room, ears = self.heard()
        self.assertLess(max(map(abs, room)), 0.001)      # it is muted at the desk
        for place in (24000, 72000):                     # and the singer sings to it, in its place
            part = [abs(sample) for sample in ears[place - 400:place + 400]]
            self.assertLessEqual(abs(part.index(max(part)) - 400), 1)
            self.assertAlmostEqual(max(part), 30000 / 32768 * 10 ** (-6 / 20), delta=0.02)

    def test_the_desk_speaks_to_the_singer(self):
        self.song(armed=0)
        self.phones()
        live, talking = self.client.live(), lambda state: state["now"].get("talking")
        self.client.do("record", **{"from": 0})
        self.client.until(lambda state: state["now"].get("recording"), 10, "recording")
        for _ in range(5):
            live.say({"talk": True})
            time.sleep(0.2)
        live.say({"talk": False})
        self.client.until(lambda state: not talking(state), 2, "the end of the talking")
        self.client.do("stop")
        self.client.until(lambda state: not state["recording"], 10, "the end")
        room, ears = self.heard()
        self.assertLess(max(map(abs, room)), 0.001)
        self.assertAlmostEqual(max(map(abs, ears)), 0.25, delta=0.01)        # the input 4 is a tone
        live.say({"talk": True})        # a tablet that lost its network says no more
        self.client.until(talking, 2, "talking")
        self.client.until(lambda state: not talking(state), 4, "the end without a word")
        live.say({"talk": True})
        self.client.until(talking, 2, "talking")
        live.close()
        self.client.until(lambda state: not talking(state), 1.5, "the end with the page")

    def test_a_note_is_moved_and_the_recording_stays(self):
        self.song(armed=0)
        self.client.do("add_track", name="קול")
        self.arm(0, [4])        # a tone of 440 Hz, which is the A of 6900
        self.client.record(0, 1.5 / FASTER)
        track = self.track()
        first, audio = track["takes"][0], self.studio.data / "projects" / self.id / "audio"
        recorded = (audio / first["file"]).read_bytes()
        heard = self.client.get("voice", track=track["id"], take=first["id"])
        self.assertEqual((heard["of"], heard["plan"], len(heard["notes"])), (first["id"], None, 1))
        note = heard["notes"][0]
        self.assertAlmostEqual(note[2], 6900, delta=2)
        self.assertAlmostEqual(heard["curve"][50], 6900, delta=2)

        how = {"scale": "bayati", "root": 2, "tuning": 442, "near": 70, "own": True, "grid": 2, "time": 40}

        def move(shift, take):
            plan = [[*note[:5], shift, 0, 0, 1]] if shift else []
            made = self.client.post("voice", {"track": track["id"], "plans": [[take, plan]], "how": how})["takes"][0]
            samples, _ = left_side(self.file(self.export()[0]))
            part = samples[RATE // 4:RATE * 5 // 4]
            rounds = sum(before < 0 <= after for before, after in zip(part, part[1:]))
            self.assertAlmostEqual(rounds, 440 * 2 ** (shift / 1200), delta=1)
            return made, [(other["id"], other.get("tuned")) for other in self.track()["takes"]], {clip["take"] for clip in self.track()["clips"]}

        quarter, takes, used = move(50, first["id"])        # a quarter tone up
        self.assertEqual((takes, used), ([(first["id"], None), (quarter, {"of": first["id"]})], {quarter}))
        again = self.client.get("voice", track=track["id"], take=quarter)
        self.assertEqual((again["of"], again["curve"], again["plan"][0][5], again["how"]), (first["id"], heard["curve"], 50, how))
        lower, takes, used = move(-200, quarter)            # from the recording, and not from what was made of it
        self.assertEqual((takes, used), ([(first["id"], None), (lower, {"of": first["id"]})], {lower}))
        self.client.do("undo")
        self.assertEqual({clip["take"] for clip in self.track()["clips"]}, {quarter})
        back, takes, used = move(0, quarter)
        self.assertEqual((back, takes, used), (first["id"], [(first["id"], None)], {first["id"]}))
        self.assertEqual((audio / first["file"]).read_bytes(), recorded)
        # What is not used any more is gone when the song is opened again, and the recording never is.
        self.client.do("shut")
        self.client.do("open", id=self.id)
        self.assertEqual([file.name for file in audio.iterdir()], [first["file"]])
        for plan, more in (([[0, 5, 6900, 0, False, 5000, 0, 0, 1]], {}), ([[5, 5, 6900, 0, False, 0, 0, 0, 1]], {}), ([[0, 10 ** 6, 6900, 0, False, 1, 0, 0, 1]], {}), ([[0, 5, 6900, 0, False, 1, 0, 0, 9]], {}), ("x", {}), ([], {"near": 101}), ([], {"tuning": 20}), ([], {"scale": "../x"})):
            with self.assertRaises(Refused):
                self.client.post("voice", {"track": track["id"], "plans": [[first["id"], plan]], "how": {**how, **more}})
        # Two takes, each for a part of the song: they are corrected together, and one step back brings both back.
        self.client.record(0, (first["length"] / RATE + 1) / FASTER)        # longer than the first one, so that nothing of it is left at the end
        second = self.track()["takes"][1]
        self.client.do("choose", track=track["id"], take=first["id"], start=0, end=RATE // 2)
        both = [clip["take"] for clip in self.track()["clips"]]
        self.assertEqual(both, [first["id"], second["id"]])
        with self.assertRaises(Refused):       # when one of them does not work, none is changed and no file is left
            self.client.post("voice", {"track": track["id"], "plans": [[first["id"], [[*note[:5], 50, 0, 0, 1]]], [999, []]], "how": how})
        self.assertEqual({file.name for file in audio.iterdir()}, {first["file"], second["file"]})
        made = self.client.post("voice", {"track": track["id"], "plans": [[take, [[*note[:5], 50, 0, 0, 1]]] for take in both], "how": how})["takes"]
        self.assertEqual(([clip["take"] for clip in self.track()["clips"]], len(set(made + both))), (made, 4))
        self.client.do("undo")
        self.assertEqual([clip["take"] for clip in self.track()["clips"]], both)

    def test_a_loop_gives_a_take_for_every_round_and_a_part_can_be_chosen(self):
        self.song()
        self.client.do("desk", desk={**self.client.whole()["desk"], "around": [0, RATE], "looped": True, "count_in": 0})
        self.client.record(0, 3.5 / FASTER)
        track = self.track()
        self.assertGreaterEqual(len(track["takes"]), 3)
        heard = {clip["take"] for clip in track["clips"]}
        self.assertEqual(len(heard), 1)
        other = next(take["id"] for take in track["takes"] if take["id"] not in heard and take["length"] >= RATE)
        self.client.do("choose", track=track["id"], take=other, start=12000, end=36000)
        clips = self.track()["clips"]
        self.assertEqual([(clip["at"], clip["length"], clip["take"] == other) for clip in clips[:2]], [(0, 12000, False), (12000, 24000, True)])

    def test_only_the_marked_part_is_sung_again(self):
        self.song()
        self.client.record(0, 3 / FASTER)
        first = self.track()["clips"][0]
        self.client.do("desk", desk={**self.client.whole()["desk"], "around": [RATE, 2 * RATE], "punch": True, "looped": False, "count_in": 1})
        self.client.do("record", **{"from": 0})
        self.client.until(lambda state: not state["recording"] and len(state["whole"]["current"]["project"]["tracks"][0]["takes"]) == 2, 10, "the end of the part")
        clips = self.track()["clips"]
        self.assertEqual([(clip["at"], clip["take"] == first["take"]) for clip in clips], [(0, True), (RATE, False), (2 * RATE, True)])
        self.assertEqual(clips[1]["length"], RATE)

    def clicks(self):
        """A song with a click in every half second, and a track for the voice."""
        self.song(armed=0)
        self.client.upload("import", sound(12, at=range(RATE // 2, 12 * RATE, RATE // 2)), name="clicks.wav")
        self.client.do("add_track", name="קול")
        self.arm(1, [0])

    def sing(self, start, until, how, meanwhile=lambda: None):
        """Records from one place on, and ends it after another one."""
        takes = len(self.track(1)["takes"])
        self.client.do("record", **{"from": start})
        self.client.until(lambda state: state["now"].get("recording"), 20, "recording")
        time.sleep(0.2)
        if how:
            self.client.until(lambda state: state["now"]["position"] > until, 20, "the place")
            meanwhile()
            self.client.do(how)
        self.client.until(lambda state: not state["recording"] and len(self.track(1)["takes"]) > takes, 20, "the take")
        return self.track(1)["clips"]

    def every_click(self, end, seam):
        """Every click up to there is in the voice where it was played."""
        samples, _ = left_side(self.file(next(name for name in self.export(stems=True) if "קול" in name)))
        for place in range(RATE // 2, end - 400, RATE // 2):
            if abs(place - seam) < 400:
                continue  # where two recordings meet, each has a fade of three milliseconds, also in a click
            part = [abs(sample) for sample in samples[place - 400:place + 400]]
            self.assertLessEqual(abs(part.index(max(part)) - 400), 1, place)
            self.assertGreater(max(part), 0.3, place)

    @patient
    def test_a_pause_on_a_computer_that_stood_still(self):
        """The card for tests hurries to make good for it, and is far ahead when it hears of the pause. The recording
        goes on where the music stopped, and not where the file ends."""
        self.clicks()
        self.client.do("desk", desk={**self.client.whole()["desk"], "looped": False, "punch": False, "count_in": 0})

        def stand_still():
            programs = computer.everything(self.studio.process)
            for program in programs:
                computer.hold(program)
            time.sleep(0.6)
            for program in programs:
                computer.go_on(program)

        clip, = self.sing(0, RATE, "pause", stand_still)
        at = self.client.whole()["current"]["paused"]
        first, second = self.sing(at, at + RATE, "stop")
        self.assertEqual((first, second["at"]), (clip, at))
        self.every_click(at + second["length"], at)

    @patient
    def test_a_recording_is_paused_and_goes_on(self):
        self.clicks()
        paused = lambda: self.client.whole()["current"]["paused"]
        desk = lambda **more: self.client.do("desk", desk={**self.client.whole()["desk"], "looped": False, "punch": False, "count_in": 0, **more})
        sing = self.sing
        desk()
        self.client.do("pause")                     # nothing is recorded, so nothing is paused
        self.assertIsNone(paused())
        clip, = sing(0, RATE, "pause")
        at = paused()
        self.assertEqual(at, clip["at"] + clip["length"])
        # What was heard after the music is kept for a longer clip.
        self.assertGreaterEqual(self.track(1)["takes"][0]["length"], clip["from"] + clip["length"] + RATE // 20)
        # Meanwhile it can be heard, which does not end the pause.
        self.client.do("play", **{"from": 0})
        self.client.until(lambda state: state["now"]["playing"], 5, "music")
        self.client.do("stop")
        self.client.until(lambda state: not state["now"]["playing"], 5, "silence")
        self.assertEqual(paused(), at)
        # After a count it goes on where it was, and every click is where it was played.
        desk(count_in=1)
        first, second = sing(at, at + RATE, "stop")
        self.assertIsNone(paused())
        self.assertEqual((first, second["at"]), (clip, at))
        self.every_click(at + second["length"], at)
        # In a part that is sung again, it goes on in the middle of the part and ends with it.
        desk(around=[RATE, 9 * RATE], punch=True)
        sing(0, 2 * RATE, "pause")
        middle = paused()
        clips = [clip for clip in sing(middle, None, None) if clip["at"] < 9 * RATE]
        self.assertEqual([clip["at"] for clip in clips], [0, RATE, middle])
        self.assertEqual(clips[-1]["at"] + clips[-1]["length"], 9 * RATE)
        self.assertIsNone(paused())
        # Stop ends a pause. So does another recording, and going back to before this one.
        desk()
        for ends in (lambda: self.client.do("stop"), lambda: sing(0, RATE, "stop"), lambda: self.client.do("undo")):
            sing(0, RATE, "pause")
            self.assertIsNotNone(paused())
            ends()
            self.assertIsNone(paused())
        self.assertEqual(codes(self.client), [])

    @patient
    def test_a_recording_that_ends_in_the_count_changes_nothing(self):
        self.song()
        self.client.record(0, 3 / FASTER)
        self.client.do("tempo", tempo=60, beats=4)
        self.client.do("desk", desk={**self.client.whole()["desk"], "count_in": 2})
        whole = self.client.whole()["current"]

        def count(how):
            """Records from the first second on, and ends it long before the two bars are over."""
            self.client.do("record", **{"from": RATE})
            self.client.until(lambda state: state["now"].get("recording") and state["now"]["position"] < 0, 20, "the count")
            self.assertEqual(self.client.state()["begins"], RATE)
            time.sleep(0.3)  # more than a short recording has
            self.client.do(how)
            self.client.until(lambda state: not state["recording"], 20, "the end")
            self.assertIsNone(self.client.state()["begins"])
            return self.client.whole()["current"]

        self.assertEqual(count("stop"), whole)
        # A pause stays where it would have begun, however often it is asked for.
        for _ in range(2):
            self.assertEqual(count("pause"), {**whole, "paused": RATE})
        self.client.do("desk", desk={**self.client.whole()["desk"], "count_in": 0})
        self.client.record(RATE, 2 / FASTER)
        track = self.track()
        self.assertEqual([(clip["at"], clip["take"]) for clip in track["clips"]][:2], [(0, track["takes"][0]["id"]), (RATE, track["takes"][1]["id"])])
        self.assertEqual(codes(self.client), [])

    def test_editing_changes_no_recording_and_every_step_can_be_undone(self):
        self.song(armed=2)
        self.client.record(0, 3 / FASTER)
        audio = self.studio.data / "projects" / self.id / "audio"
        before, sums = self.client.project(), {path.name: path.read_bytes() for path in audio.iterdir()}
        first, second = self.track(0), self.track(1)
        clip = first["clips"][0]
        self.client.do("split", track=first["id"], at=RATE)
        self.client.do("move_clip", track=first["id"], clip=clip["id"], to=second["id"], at=2 * RATE)
        moved = next(clip for clip in self.track(1)["clips"] if clip["at"] == 2 * RATE)
        self.client.do("trim", track=second["id"], clip=moved["id"], at=2 * RATE + 4800, length=RATE - 9600)
        self.client.do("fade", track=second["id"], clip=moved["id"], fade_in=4800, fade_out=2400)
        self.client.do("strip", track=second["id"], strip={**second["strip"], "volume": -6, "tones": [3, 0, -2, 0, 4], "press": 0.4, "room": 0.2})
        self.client.do("tempo", tempo=96, beats=3)
        self.client.do("remove_track", track=first["id"])
        self.assertEqual(len(self.client.project()["tracks"]), 1)
        after = self.client.project()
        for _ in range(7):
            self.client.do("undo")
        now = self.client.project()
        self.assertEqual({**now, "next": 0}, {**before, "next": 0})
        for _ in range(7):
            self.client.do("redo")
        self.assertEqual({**self.client.project(), "next": 0}, {**after, "next": 0})
        self.assertEqual({path.name: path.read_bytes() for path in audio.iterdir()}, sums)

    def test_versions_bring_an_earlier_state_back(self):
        self.song()
        self.client.record(0, 1.5 / FASTER)
        self.client.do("keep", name="לפני המיקס")
        kept = self.client.project()
        self.client.do("remove_clip", track=self.track()["id"], clip=self.track()["clips"][0]["id"])
        version = next(song for song in self.client.get("projects")["projects"] if song["id"] == self.id)["versions"][0]
        self.assertEqual(version["name"], "לפני המיקס")
        self.client.do("restore", version=version["file"])
        self.assertEqual({**self.client.project(), "next": 0}, {**kept, "next": 0})

    def test_an_export_in_every_format(self):
        self.song(armed=0, name="שיר: מיקס / 1")
        self.client.upload("import", sound(2, rate=44100, channels=2, tone=0.25), name="רקע.wav")
        self.client.do("details", name="שיר: מיקס / 1", client="אמל", album="ערב ראשון", notes="", stage="mixing")
        samples, _ = left_side(self.file(self.export(peak=-3.0)[0]))
        self.assertAlmostEqual(len(samples) / RATE, 2, delta=6)     # the rings of the effects may follow
        self.assertAlmostEqual(20 * math.log10(max(map(abs, samples))), -3, delta=0.1)
        for kind, first in (("flac", b"fLaC"), ("mp3", None)):
            name = self.export(format=kind)[0]
            data = self.file(name)
            self.assertTrue(data.startswith(first) if first else data[:3] == b"ID3" or data[0] == 0xFF, kind)
            self.assertRegex(name, rf"^שיר מיקס 1 - {time.strftime('%Y-%m-%d')} \d\d\.\d\d\.\d\d\.{kind}$")
            status, headers, part = self.client.send("GET", "/api/exports/" + __import__("urllib.parse").parse.quote(name), headers={"Range": "bytes=10-19"})
            self.assertEqual((status, part, headers["Content-Range"]), (206, data[10:20], f"bytes 10-19/{len(data)}"))
            if kind == "mp3":
                self.assertTrue(all(name + bytes([0, 0, 0, len(words.encode()) + 1, 0, 0, 3]) + words.encode() in data[:200] for name, words in ((b"TIT2", "שיר: מיקס / 1"), (b"TALB", "ערב ראשון"))), data[:200])
            if shutil.which("ffprobe"):
                path = self.studio.folder / f"check.{kind}"
                path.write_bytes(data)
                found = json.loads(subprocess.run(["ffprobe", "-v", "error", "-of", "json", "-show_streams", path], capture_output=True, check=True).stdout)["streams"][0]
                self.assertEqual((found["codec_name"], found["sample_rate"], found["channels"]), (kind, str(RATE), 2))

    def test_a_song_at_96_khz(self):
        self.song(rate=96000)
        self.client.record(0, 1 / FASTER)
        samples, rate = left_side(self.file(self.export()[0]))
        self.assertEqual(rate, 96000)
        self.assertGreater(len(samples), 90000)

    def test_the_keys_and_the_band_are_recorded(self):
        self.song()
        self.arm(0, [100, 101])
        live = self.client.live()
        self.client.do("desk", desk={**self.client.whole()["desk"], "count_in": 0})
        self.client.do("record", **{"from": 0})
        self.client.until(lambda state: state["now"].get("recording"), 10, "recording")
        live.say({"play": "on", "key": 69, "strength": 0.8})
        loudest = max(live.hear()["now"]["mix"][0] for _ in range(12))
        live.say({"play": "off", "key": 69})
        live.say({"play": "start", "part": "one"})
        self.client.until(lambda state: state["now"]["band"]["playing"], 5, "the band")
        live.say({"play": "stop"})
        self.client.do("stop")
        self.client.until(lambda state: not state["recording"], 10, "the end")
        live.close()
        self.assertGreater(loudest, 0.02)
        samples, _ = left_side(self.file(self.export()[0]))
        self.assertGreater(max(map(abs, samples)), 0.02)

    def test_a_computer_without_a_microphone(self):
        """Such as a Mac mini. The keys can be recorded, and for a voice it says what is missing."""
        self.song()
        inputs = lambda number: self.client.until(lambda state: (state["whole"]["card"] or {}).get("inputs") == number, 10, f"a card with {number} inputs")
        self.addCleanup(inputs, 8)
        self.addCleanup(self.client.do, "card", input="test", output="test", buffer=256)
        self.client.do("card", input=None, output="test", buffer=256)
        inputs(0)
        with self.assertRaises(Refused) as refused:
            self.client.do("record", **{"from": 0})
        self.assertEqual(refused.exception.code, "no_microphone")
        self.arm(0, [100, 101])
        self.client.record(0, 1)
        self.assertEqual(len(self.track()["takes"]), 1)

    def test_a_file_that_is_no_sound_is_refused(self):
        self.song(armed=0)
        for data, name in ((b"this is no sound" * 1000, "x.wav"), (b"", "x.mp3"), (sound(1)[:30], "x.wav")):
            with self.assertRaises(Refused) as refused:
                self.client.upload("import", data, name=name)
            self.assertEqual(refused.exception.status, 400)
        self.assertEqual(self.client.project()["tracks"], [])
        self.assertEqual(list((self.studio.data / "projects" / self.id / "audio").iterdir()) + list((self.studio.data / "incoming").iterdir()), [])

    def test_what_cannot_be_is_refused(self):
        self.song()
        track = self.track()
        for what, more, code in (
            ("record", {"from": 0, "more": 1}, "bad_request"),
            ("split", {"track": track["id"], "at": 5}, "no_clip"),
            ("strip", {"track": track["id"], "strip": {**track["strip"], "volume": 999}}, "bad_request"),
            ("cue", {"track": track["id"], "level": 13}, "bad_request"),
            ("cue", {"track": 99, "level": 0}, "not_found"),
            ("phones", {"phones": {"output": 1}}, "bad_request"),
            ("phones", {"phones": {"output": 2, "talk": 64}}, "bad_request"),
            ("phones_volume", {"volume": 99}, "bad_request"),
            ("tempo", {"tempo": 0, "beats": 4}, "bad_request"),
            ("tempo", {"tempo": 1e400, "beats": 4}, "bad_request"),
            ("create", {"name": " ", "client": "", "rate": RATE, "tempo": 120, "beats": 4}, "bad_text"),
            ("create", {"name": "x", "client": "", "rate": 12345, "tempo": 120, "beats": 4}, "bad_request"),
            ("open", {"id": "../../etc"}, "not_found"),
            ("discard", {"id": ".."}, "not_found"),
            ("restore", {"version": "../project.json"}, "not_found"),
            ("remove_export", {"file": "../project.json"}, "not_found"),
            ("undo", {}, None),
        ):
            try:
                self.client.do(what, **more)
                self.assertIsNone(code, what)
            except Refused as refused:
                self.assertEqual(refused.code, code, (what, more))


class Trouble(unittest.TestCase):
    """What goes wrong in a studio."""

    def setUp(self):
        self.studio = Studio(18511, faster=1)
        self.client = self.studio.administrator()
        self.song = self.client.do("create", name="שיר", client="", rate=RATE, tempo=120, beats=4)["id"]
        self.client.do("add_track", name="קול")
        self.voice = self.client.project()["tracks"][0]["id"]
        self.client.do("track", track=self.voice, name="קול", inputs=[1], armed=True, monitor=False)     # the input that counts

    def tearDown(self):
        self.studio.end()

    def begin(self, seconds):
        self.client.do("record", **{"from": 0})
        self.client.until(lambda state: state["now"].get("recording") and state["now"]["position"] >= seconds * RATE, 20, "recording")

    def whole(self, take):
        """The recording has every sample: the second input of the test card counts them. What was heard in the last moment before
        everything ended may still be on its way to the disk."""
        path = self.studio.data / "projects" / self.song / "audio" / take["file"]
        samples, _ = left_side(path.read_bytes())
        values = [round(sample * 8388608) for sample in samples]
        steps = {after - before for before, after in zip(values, values[1:]) if after > before}
        self.assertEqual(len(steps), 1, "samples are missing")
        return len(values) / RATE

    def test_the_power_goes_out(self):
        self.client.do("details", name="שיר", client="אמל", notes="לפני הפסקת החשמל", stage="recording")
        phones = {"output": 2, "volume": -3, "only_click": True, "talk": 5, "talk_volume": 2}
        self.client.do("phones", phones=phones)
        self.client.until(lambda state: (state["whole"]["card"] or {}).get("outputs") == 4, 10, "the outputs of the headphones")
        desk = {"around": None, "looped": False, "punch": False, "click": True, "click_volume": -20, "count_in": 0}
        self.client.do("desk", desk={**desk, "around": [0, 10 * RATE]})
        self.begin(3)
        self.studio.pull_the_plug()
        self.studio.start()
        self.assertIsNone(self.studio.code)
        client = self.studio.client
        client.secret = self.client.secret
        client.sign_in("admin", PASSWORD)
        self.assertTrue(client.get("projects")["projects"][0]["unfinished"])
        self.assertEqual((client.whole()["phones"], client.whole()["desk"]), (phones, desk))      # the marked part is gone with the song
        client.do("open", id=self.song)
        project = client.project()
        self.assertEqual((project["notes"], codes(client)), ("לפני הפסקת החשמל", ["recovered"]))
        take = project["tracks"][0]["takes"][0]
        self.assertGreater(self.whole(take), 2.5)
        self.assertEqual(project["tracks"][0]["clips"][0]["at"], 0)

    def test_the_engine_falls(self):
        self.begin(3)
        computer.fall(self.studio.engine())
        self.client.until(lambda state: "recovered" in [note["code"] for note in state["whole"]["notes"]], 10, "the recording")
        self.assertEqual(codes(self.client), ["engine_fell", "recovered"])
        self.assertGreater(self.whole(self.client.project()["tracks"][0]["takes"][0]), 2.5)
        self.client.until(lambda state: state["whole"]["card"], 10, "the card again")
        self.client.record(0, 1)
        self.assertEqual(len(self.client.project()["tracks"][0]["takes"]), 2)

    def test_an_engine_that_stands_still_holds_nobody_up(self):
        """On a Mac it waits like this until somebody has answered whether the studio may hear the microphones."""
        computer.hold(self.studio.engine())
        time.sleep(1.5)
        began = time.monotonic()
        self.assertEqual(self.studio.stop(), 0)
        self.assertLess(time.monotonic() - began, 5)

    def test_a_card_that_never_answers_holds_nobody_up(self):
        """The engine stands still in its driver. Another card can be chosen, and the studio itself does not wait for ever either."""
        still = self.studio.folder / "still"
        self.studio.stop()
        self.studio.settings["GEEKNET_TEST_STILL"] = str(still)
        self.studio.start()
        self.studio.client.secret = self.client.secret
        self.client = self.studio.client.sign_in("admin", PASSWORD)

        def works(buffer):
            self.client.until(lambda state: (state["whole"]["card"] or {}).get("buffer") == buffer and state["now"].get("card"), 10, f"the card with {buffer} frames")

        works(256)
        still.touch()
        self.client.do("card", input="test", output="test", buffer=512)
        time.sleep(3.5)
        still.unlink()                                                  # the next card is a good one
        self.client.do("card", input="test", output="test", buffer=128)
        works(128)
        self.assertEqual(codes(self.client), [])                        # nobody hears that it fell
        still.touch()
        self.client.do("card", input="test", output="test", buffer=512)
        first = self.studio.engine()
        self.client.until(lambda state: "card_still" in codes(self.client), 25, "word that the card does not answer")
        self.client.until(lambda state: self.studio.engine() not in (first, None), 10, "another engine, which tries it once more")
        second = self.studio.engine()
        self.client.until(lambda state: self.studio.engine() not in (second, None), 45, "an engine that leaves this card alone")
        third = self.studio.engine()
        time.sleep(3)
        self.assertEqual((self.studio.engine(), codes(self.client), self.client.whole()["card"]), (third, ["card_still"], None))
        still.unlink()
        self.client.do("cards")                                         # somebody asks for it
        works(512)

    def test_a_recording_ends_although_the_engine_stands_still(self):
        self.begin(1)
        engine = self.studio.engine()
        computer.hold(engine)
        time.sleep(2.5)
        computer.go_on(engine)                                          # the whole computer was held up, and goes on
        self.client.until(lambda state: state["now"].get("position", 0) > 4 * RATE, 10, "the music after it")
        self.assertEqual((self.client.state()["recording"], codes(self.client)), (True, []))
        computer.hold(engine)
        time.sleep(10.5)
        self.client.do("stop")
        self.client.until(lambda state: not state["recording"], 10, "the end")
        self.assertGreater(self.whole(self.client.project()["tracks"][0]["takes"][0]), 3.5)

    def test_the_program_is_stopped_while_it_records(self):
        self.begin(2)
        self.assertEqual(self.studio.stop(), 0)
        project = json.loads((self.studio.data / "projects" / self.song / "project.json").read_text())
        self.assertGreater(self.whole(project["tracks"][0]["takes"][0]), 2)
        self.assertFalse((self.studio.data / "projects" / self.song / "recording.json").exists())

    def test_nothing_changes_under_a_recording(self):
        self.begin(0.5)
        for what, more in (("record", {"from": 0}), ("play", {"from": 0}), ("undo", {}), ("tempo", {"tempo": 90, "beats": 4}), ("shut", {}), ("discard", {"id": self.song}),
                           ("create", {"name": "x", "client": "", "rate": RATE, "tempo": 120, "beats": 4}), ("remove_track", {"track": self.voice}), ("export", {"stems": False, "format": "wav", "peak": None})):
            with self.assertRaises(Refused, msg=what) as refused:
                self.client.do(what, **more)
            self.assertEqual(refused.exception.code, "recording", what)
        self.client.do("stop")
        self.client.until(lambda state: not state["recording"], 10, "the end")

    def test_a_second_program_on_the_same_folder(self):
        again = self.studio.run("run", check=False)
        self.assertEqual((again.returncode, again.stderr.strip()), (1, "The studio is running already."))

    def test_damaged_files_are_said_and_never_written_over(self):
        self.client.do("shut")
        path = self.studio.data / "projects" / self.song / "project.json"
        whole = path.read_bytes()
        path.write_bytes(whole[:-40])
        with self.assertRaises(Refused) as refused:
            self.client.do("open", id=self.song)
        self.assertEqual(refused.exception.code, "damaged")
        self.assertEqual(self.client.get("projects")["projects"][0]["damaged"], "damaged")
        self.assertEqual(path.read_bytes(), whole[:-40])


@unittest.skipUnless(sys.platform == "darwin", "only macOS has a volume of its own for every card")
class Volumes(unittest.TestCase):
    """The volumes of a card are the same in the studio as in macOS, whoever changes them."""

    def test_they_agree(self):
        studio = Studio(18519)
        self.addCleanup(studio.end)
        client = studio.administrator()
        # Its microphone and its loudspeaker are one card or two.
        cards = {side: next(card["id"] for card in client.whole()["cards"] if card[f"first_{side}"]) for side in ("input", "output")}
        client.do("card", **cards, buffer=512)
        client.until(lambda state: (state["whole"]["card"] or {}).get("output") == cards["output"], 10, "the computer's own card")

        def says(words):
            return subprocess.run(["osascript", "-e", words], capture_output=True, text=True, check=True).stdout.strip()

        def volumes(side):
            here = [level["volume"] for card in client.get("levels")["cards"] if card["id"] == cards[side] for level in card["levels"] if (level["name"], level["input"]) == ("Volume", side == "input")]
            there = says(f"{side} volume of (get volume settings)")
            return here, [int(there) / 100] if there != "missing value" else []

        def both(side, volume):
            """It takes macOS a moment until all its programs know."""
            for _ in range(50):
                here, there = volumes(side)
                if len(here) == len(there) == 1 and max(abs(here[0] - volume), abs(there[0] - volume)) < 0.03:
                    return
                time.sleep(0.1)
            self.fail(f"{side} {volume}: {here} here, {there} in macOS")

        for side in cards:
            if volumes(side) == ([], []):
                print(f"\nthe {side} of this Mac has no volume, in macOS neither")
                continue
            for volume in (0.2, 0.7):
                client.do("level", card=cards[side], setting={"name": "Volume", "index": 0, "input": side == "input", "volume": volume})
                both(side, volume)
            says(f"set volume {side} volume 45")
            both(side, 0.45)


class Strangers(unittest.TestCase):
    """Who may do what, and what somebody without a user, or a page of another site, can do: nothing."""

    @classmethod
    def setUpClass(cls):
        cls.studio = Studio(18512, network=True)
        cls.first = cls.studio.client
        cls.before = {}
        for path in ("state", "projects", "users", "exports", "activity", "me", "korg"):
            cls.before[path] = cls.first.send("GET", f"/api/{path}")[0]
        cls.wrong = cls.first.send("POST", "/api/setup", json.dumps({"code": "AAAA-AAAA", "name": "thief", "password": PASSWORD}), {"Content-Type": "application/json"})
        cls.client = cls.studio.administrator()
        cls.people = {role: cls.studio.person(role) for role in ("preview", "musician", "engineer")}
        cls.people["admin"] = cls.client
        cls.song = cls.client.do("create", name="שיר", client="", rate=RATE, tempo=120, beats=4)["id"]
        cls.client.do("add_track", name="קול")

    @classmethod
    def tearDownClass(cls):
        cls.studio.end()

    def test_before_the_first_administrator(self):
        self.assertEqual(set(self.before.values()), {401})
        self.assertEqual((self.wrong[0], json.loads(self.wrong[2])["error"]), (400, "bad_setup_code"))
        with self.assertRaises(Refused):
            Client(self.client.address).post("setup", {"code": self.studio.code, "name": "second", "password": PASSWORD})      # it worked once

    def test_nobody_comes_in_without_signing_in(self):
        nobody = Client(self.client.address)
        paths = [("GET", path) for path in ("state", "projects", "users", "exports", "exports/x.wav", "activity", "copies", "me", "korg", "korg/0123456789ab", "korg/0123456789ab/zip", "wave?track=1&take=1", "voice?track=1&take=1", "library", "library/0123456789ab", "instruments", "instruments/0123456789ab", "instruments/0123456789ab/file?as=kmp&name=x", "sample/0123456789ab", "hear", "live")]
        paths += [("POST", path) for path in ("do", "say?page=x", "voice", "users", "copies", "pack", "password", "korg", "rhythm", "library", "sample/0123456789ab", "library-file?name=x.wav", "import?name=x.wav", "korg-file?id=x&path=y", "korg-zip?name=x&model=")]
        for method, path in paths:
            headers = {"Content-Type": "application/json"} if method == "POST" else {}
            if path == "live":
                headers = {"Connection": "Upgrade", "Upgrade": "websocket", "Sec-WebSocket-Version": "13", "Sec-WebSocket-Key": "AAAAAAAAAAAAAAAAAAAAAA==", "Origin": self.client.address}
            self.assertEqual(nobody.send(method, f"/api/{path}", b'{"do":"stop"}' if method == "POST" else None, headers)[0], 401, path)
        nobody.cookie = "__Host-recording-session=" + "0" * 64
        self.assertEqual(nobody.send("GET", "/api/state")[0], 401)

    def test_this_computer_needs_no_encryption(self):
        """Its own browser would only warn of the certificate. A session that began with encryption stays with it."""
        self.client.post("users", {"do": "add", "name": "near", "password": PASSWORD, "role": "engineer"})
        near = Client(f"http://127.0.0.1:{self.studio.port}").sign_in("near", PASSWORD)
        self.assertEqual(near.get("me")["name"], "near")
        live = near.live()
        self.assertTrue(live.hear())
        live.close()
        for one, other, name in ((near, self.client, "recording-session"), (self.client, near, "__Host-recording-session")):
            self.assertEqual(one.cookie.split("=")[0], name)
            thief = Client(other.address)
            thief.cookie = one.cookie
            line = thief.live()
            line.close()
            self.assertEqual((thief.send("GET", "/api/me")[0], line.status), (401, 401), name)
        self.assertEqual(near.send("POST", "/api/do", b'{"do":"stop"}', {"Content-Type": "application/json", "Origin": self.client.address})[0], 403)
        cookie = near.send("POST", "/api/logout", b"{}", {"Content-Type": "application/json"})[1]["Set-Cookie"]
        self.assertTrue(cookie.startswith("recording-session=;") and "Secure" not in cookie, cookie)
        self.assertEqual((near.send("GET", "/api/me")[0], self.client.send("GET", "/api/me")[0]), (401, 200))

    def test_another_computer_needs_encryption(self):
        """Without it, all that it hears is where to go."""
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as way:
            way.connect(("192.0.2.1", 9))       # sends nothing, and tells how the network knows this computer
            place = f"{way.getsockname()[0]}:{self.studio.port}"
        far = Client(f"http://{place}")
        far.cookie = self.client.cookie.replace("__Host-", "")
        for method, path, body in (("GET", "/", None), ("GET", "/api/me", None), ("GET", "/api/exports/x.wav?a=1&b=2", None), ("POST", "/api/do", b'{"do":"stop"}'), ("POST", "/api/login", b"{}")):
            status, headers, data = far.send(method, path, body, {"Content-Type": "application/json"})
            self.assertEqual((status, headers["Location"], headers["Set-Cookie"], data), (307, f"https://{place}{path}", None, b""), path)
        self.assertEqual(far.send("GET", "/", None, {"Host": "evil.example"})[0], 421)
        safe = Client(f"https://{place}")
        safe.cookie = self.client.cookie
        lines = far.live(), safe.live()
        self.assertEqual([line.status for line in lines], [307, 101])
        self.assertEqual(safe.get("me")["name"], "admin")
        for line in lines:
            line.close()

    def test_what_every_role_may_do(self):
        track, style = self.client.project()["tracks"][0], self.client.get("korg")["styles"][0]
        score = self.client.post("rhythm", {"do": "notes", "style": style})
        may = {     # the least that is needed
            "preview": [("GET", "state", None), ("GET", "projects", None), ("GET", "exports", None), ("GET", "korg", None)],
            "musician": [("GET", "library", None), ("GET", "instruments", None), ("POST", "do", {"do": "stop"}), ("POST", "do", {"do": "pause"}), ("POST", "do", {"do": "play", "from": 0}), ("POST", "do", {"do": "desk", "desk": self.client.whole()["desk"]}), ("POST", "do", {"do": "keys", "keys": self.client.whole()["keys"]}),
                         ("POST", "do", {"do": "cue", "track": track["id"], "level": None}), ("POST", "do", {"do": "phones_volume", "volume": 0}), ("POST", "korg", {"do": "name", "name": "x"}),
                         ("POST", "rhythm", {"do": "notes", "style": style}), ("POST", "rhythm", {"do": "hear", "score": score, "silent": 0}), ("POST", "rhythm", {"do": "korg", "score": score, "name": "x", "apart": False})],
            "engineer": [("POST", "do", {"do": "strip", "track": track["id"], "strip": track["strip"]}), ("POST", "do", {"do": "add_track", "name": "חדש"}), ("POST", "do", {"do": "undo"}), ("POST", "do", {"do": "keep", "name": "x"}), ("POST", "korg", {"do": "begin"}),
                         ("POST", "do", {"do": "phones", "phones": self.client.whole()["phones"]})],
            "admin": [("GET", "users", None), ("GET", "activity", None), ("POST", "do", {"do": "card", "input": "test", "output": "test", "buffer": 256})],
        }
        order = list(may)
        for least, requests in may.items():
            for role, person in self.people.items():
                for method, path, body in requests:
                    status, _, data = person.send(method, f"/api/{path}", json.dumps(body) if body else None, {"Content-Type": "application/json"})
                    allowed = order.index(role) >= order.index(least)
                    self.assertEqual(status, 200 if allowed else 403, (role, path, body, data[:100]))
        for role, status in (("musician", 403), ("engineer", 200)):
            self.assertEqual(self.people[role].send("POST", "/api/rhythm", json.dumps({"do": "keep", "score": score, "name": "x", "from": None}), {"Content-Type": "application/json"})[0], status, role)
        for body in ({"do": "discard", "id": self.song}, {"do": "card", "input": None, "output": "test", "buffer": 256}):
            self.assertEqual(self.people["engineer"].send("POST", "/api/do", json.dumps(body), {"Content-Type": "application/json"})[0], 403)
        for path in (f"voice?track={track['id']}&take=1", "sample/0123456789ab", "instruments/0123456789ab", "instruments/0123456789ab/file?as=kmp&name=x"):
            self.assertEqual(self.people["musician"].send("GET", f"/api/{path}")[0], 403, path)
        for path, body in (("voice", {"track": track["id"], "plans": [], "how": {}}), ("pack", {"do": "make", "project": self.song, "password": PASSWORD}), ("pack", {"do": "open", "file": "x", "password": PASSWORD}), ("library", {"do": "remove", "id": "x"}), ("library", {"do": "clip", "track": 1, "clip": 1}),
                           ("library", {"do": "pitch", "id": "x"}), ("library", {"do": "instrument", "instrument": {"name": "x"}}), ("library", {"do": "remove_instrument", "id": "x"}), ("sample/0123456789ab", {"do": "pitch", "shape": {}})):
            self.assertEqual(self.people["musician"].send("POST", f"/api/{path}", json.dumps(body), {"Content-Type": "application/json"})[0], 403, body)
        for path in ("unpack", "library-file?name=x.wav"):
            self.assertEqual(self.people["musician"].send("POST", f"/api/{path}", b"x", {"Content-Type": "application/octet-stream"})[0], 403, path)
        for body in ({"do": "add", "name": "friend", "password": PASSWORD, "role": "admin"}, {"do": "role", "name": "engineer", "role": "admin"}, {"do": "reset", "name": "admin", "password": PASSWORD}):
            self.assertEqual(self.people["engineer"].send("POST", "/api/users", json.dumps(body), {"Content-Type": "application/json"})[0], 403)

    def lines(self, person):
        """The two that a page can have: a socket, and what a browser gets that refuses it."""
        for line, status in ((person.live(), 101), (person.other(), 200)):
            self.assertEqual(line.status, status)
            self.assertIn("now", line.hear())
            yield line
            line.close()

    def test_keys_of_a_preview_user_are_silent(self):
        for line in self.lines(self.people["preview"]):
            for _ in range(3):
                line.say({"play": "start", "part": "one"})
            time.sleep(0.5)
            self.assertFalse(self.client.state()["now"]["band"]["playing"])

    def test_only_an_engineer_speaks_to_the_singer(self):
        for role, person in self.people.items():
            for line in self.lines(person):
                line.say({"talk": True})
                time.sleep(0.3)
                self.assertEqual(self.client.state()["now"]["talking"], role in ("engineer", "admin"), role)
                line.close()
                self.client.until(lambda state: not state["now"]["talking"], 2, "the end with the page")

    def test_a_page_that_goes_lets_go_of_its_keys(self):
        self.client.do("keys", keys={**self.client.whole()["keys"], "sound": 9})        # an organ
        for line in self.lines(self.client):
            line.say({"play": "on", "key": 72, "strength": 1})
            line.say({"play": "on", "key": 76, "strength": 1})
            line.say({"play": "off", "key": 76})
            line.say({"play": "pedal", "down": True})
            time.sleep(1)
            self.client.until(lambda state: state["now"]["mix"][0] > 0.02, 5, "a sound that stays")
            line.close()
            self.client.until(lambda state: state["now"]["mix"][0] < 0.001, 5, "silence")

    def test_a_key_that_nobody_speaks_of_any_more_is_let_go(self):
        """A tablet that lost its network does not say goodbye."""
        self.client.do("keys", keys={**self.client.whole()["keys"], "sound": 9})
        for line in self.lines(self.client):
            line.say({"play": "on", "key": 72, "strength": 1})
            for _ in range(5):
                time.sleep(1)
                line.say({"holds": True})
                # A meter is empty when the card did not call since it was read. A key that was let go stays silent.
                self.client.until(lambda state: state["now"]["mix"][0] > 0.02, 1, "the key that is still down")
            self.client.until(lambda state: state["now"]["mix"][0] < 0.001, 5, "silence")

    def test_a_line_that_nobody_empties_keeps_nothing_open(self):
        """A tablet that lost its network takes nothing any more either. In a big song the line to it is soon full, and then
        the studio still has to let go of what was held there: a key, and the microphone at the desk."""
        def narrow(address, timeout=None, source=None):
            line = socket.socket()
            line.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 2048)
            if not computer.WINDOWS:            # it does not know this one
                line.setsockopt(socket.IPPROTO_TCP, socket.TCP_MAXSEG, 256)
            line.settimeout(timeout)
            line.connect(address)
            return line

        self.client.post("users", {"do": "add", "name": "tablet", "password": PASSWORD, "role": "engineer"})
        tablet = Client(f"http://127.0.0.1:{self.studio.port}").sign_in("tablet", PASSWORD)
        self.client.do("create", name="גדול", client="", rate=RATE, tempo=120, beats=4)
        for number in range(40):
            self.client.do("add_track", name=f"קול {number + 1}")
        self.client.do("keys", keys={**self.client.whole()["keys"], "sound": 9})
        self.client.do("play", **{"from": 0})       # so that there is something new to send all the time
        try:
            with mock.patch("socket.create_connection", narrow):
                line = tablet.live()
            line.say({"play": "on", "key": 72, "strength": 1})
            line.say({"talk": True})
            self.client.until(lambda state: state["now"]["talking"] and state["now"]["mix"][0] > 0.02, 3, "a sound")
            for _ in range(8):
                time.sleep(0.5)
                line.say({"holds": True})       # this is heard as long as the line has room
                line.say({"talk": True})
            self.client.until(lambda state: not state["now"]["talking"] and state["now"]["mix"][0] < 0.001, 5, "silence")
            line.close()
        finally:
            self.client.do("stop")
            self.client.do("open", id=self.song)

    def test_a_line_belongs_to_one_session(self):
        line = self.client.other()
        for role in ("engineer", "musician"):
            self.assertEqual(self.people[role].send("POST", f"/api/say?page={line.page}", b'[{"play":"stop"}]', {"Content-Type": "application/json"})[0], 404)
        for body, status in ((b'[{"play":"stop"},{"talk":false}]', 200), (b"[]", 200), (b'[{"play":"nothing"}]', 400), (b'{"play":"stop"}', 400)):
            self.assertEqual(self.client.send("POST", f"/api/say?page={line.page}", body, {"Content-Type": "application/json"})[0], status, body)
        line.close()
        time.sleep(0.5)
        self.assertEqual(self.client.send("POST", f"/api/say?page={line.page}", b"[]", {"Content-Type": "application/json"})[0], 404)

    def test_a_line_ends_with_the_session(self):
        self.client.post("users", {"do": "add", "name": "guest", "password": PASSWORD, "role": "musician"})
        guest = Client(self.client.address).sign_in("guest", PASSWORD)
        lines = [guest.live(), guest.other()]
        guest.post("logout")
        for line in lines:
            end = time.monotonic() + 5
            while line.hear() is not None:
                self.assertLess(time.monotonic(), end)
            line.close()

    def test_a_page_of_another_site(self):
        text = json.dumps({"do": "stop"})
        host = f"127.0.0.1:{self.studio.port}"
        kind = {"Content-Type": "application/json"}
        for headers, status in (
            ({**kind, "Origin": "https://evil.example"}, 403),
            ({**kind, "Origin": "null"}, 403),
            ({**kind, "Origin": f"http://{host}"}, 403),
            ({"Content-Type": "text/plain"}, 415),
            ({"Content-Type": "application/x-www-form-urlencoded"}, 415),
            ({"Content-Type": "multipart/form-data; boundary=x"}, 415),
            ({**kind, "Host": "evil.example"}, 421),
            ({**kind, "Host": f"evil.example:{self.studio.port}"}, 421),
            ({**kind, "Origin": f"https://{host}"}, 200),
        ):
            self.assertEqual(self.client.send("POST", "/api/do", text, headers)[0], status, headers)
        self.assertEqual(Live(self.client, origin="https://evil.example").status, 403)

    def test_the_headers_and_the_cookie(self):
        _, headers, _ = self.client.send("GET", "/")
        self.assertIn("default-src 'self'", headers["Content-Security-Policy"])
        self.assertIn("frame-ancestors 'none'", headers["Content-Security-Policy"])
        self.assertEqual((headers["X-Content-Type-Options"], headers["X-Frame-Options"], headers["Cache-Control"]), ("nosniff", "DENY", "no-store"))
        found = self.client.post("login", {"name": "admin", "password": PASSWORD})
        for later in (0, 30):
            status, headers, _ = Client(self.client.address).send("POST", "/api/code", json.dumps({"ticket": found["ticket"], "code": one_time_code(self.client.secret, later)}), {"Content-Type": "application/json"})
            if status == 200:
                break
        if status == 200:       # otherwise both codes of this minute were used by other tests
            for word in ("__Host-recording-session=", "HttpOnly", "SameSite=Strict", "Secure", "Path=/"):
                self.assertIn(word, headers["Set-Cookie"])

    def test_the_certificate_is_one_that_apple_lets_pass(self):
        """Its devices want to read there what it is for, and not more than 825 days."""
        context = ssl.create_default_context(cafile=self.studio.data / "tls.crt")
        context.verify_flags &= ~ssl.VERIFY_X509_STRICT
        with socket.create_connection(("127.0.0.1", self.studio.port)) as line, context.wrap_socket(line, server_hostname="localhost") as safe:
            about, whole = safe.getpeercert(), safe.getpeercert(True)
        begins, ends = (ssl.cert_time_to_seconds(about[name]) for name in ("notBefore", "notAfter"))
        self.assertTrue(begins < time.time() < ends and ends - begins <= 825 * 86400, about)
        self.assertIn(bytes.fromhex("2b06010505070301"), whole)      # for a server

    def test_a_path_leads_nowhere_else(self):
        for path in ("/api/exports/..%2fproject.json", "/api/exports/%2e%2e%2f%2e%2e%2f%2e%2e%2fusers.json", "/api/exports/%2fetc%2fpasswd", "/../users.json", "/%2e%2e/users.json", "/users.json",
                     "/api/pack/..%2f..%2fusers.json", "/api/library/..%2flist.json", "/api/korg/..%2f..%2fusers", "/api/korg/............", "/api/wave?track=1&take=../x"):
            status, _, data = self.client.send("GET", path)
            self.assertIn(status, (400, 404), path)
            self.assertNotIn(b"hash", data)

    def test_too_much_at_once(self):
        self.assertEqual(self.client.send("POST", "/api/do", b" " * (300 << 10), {"Content-Type": "application/json"})[0], 413)
        for data in (b"", b"[]", b"{", b'{"do":"nothing"}', b"\xff\xfe", b"[" * 200000):
            self.assertEqual(self.client.send("POST", "/api/do", data, {"Content-Type": "application/json"})[0], 400)
        self.assertTrue(self.client.get("me"))

    def test_the_files_of_the_studio_are_only_its_own(self):
        for path in [self.studio.data, *self.studio.data.rglob("*")]:
            if path.name in ("audio", "exports", "versions", "running") or "audio" in path.parts:
                continue        # inside a folder that nobody else may open
            if not computer.WINDOWS:    # there a folder belongs to who has the home that it is in
                self.assertEqual(path.stat().st_mode & 0o077, 0, path)
        text = (self.studio.data / "users.json").read_text() + (self.studio.data / "activity.jsonl").read_text() + (self.studio.folder / "output.txt").read_text(errors="replace")
        self.assertNotIn(PASSWORD, text)

    def test_health_is_known_only_here(self):
        self.assertEqual(json.loads(Client(self.client.address).send("GET", "/api/health")[2])["ok"], True)


class Doors(unittest.TestCase):
    """Signing in, one after the other because every wrong guess counts."""

    def test_a_certificate_that_is_too_old_is_replaced(self):
        studio = Studio(18516, network=True)
        try:
            place, made = studio.data / "tls.crt", studio.data / "tls.json"
            certificates = [place.read_text()]
            for change in (lambda: None, lambda: made.write_text(json.dumps({"from": int(time.time()) - 750 * 86400})), made.unlink):
                studio.stop()
                change()
                studio.start()
                certificates.append(place.read_text())
            self.assertEqual([certificates.index(one) for one in certificates], [0, 0, 2, 3])
        finally:
            studio.end()

    def test_a_studio_whose_clock_is_wrong(self):
        """Without the internet nobody sets the clock of the studio's computer, and one that had Windows before is hours off."""
        for hours in (2, -3):       # how far the right time is ahead of it
            studio, begins = Studio(18513), time.time() // 30 * 30 + 15
            try:
                client = Client(studio.client.address)

                def phone(hours, step=0):
                    return one_time_code(client.secret, begins + hours * 3600 + step * 30 - time.time())

                def signs_in(code, says=None):
                    """says: how many hours the clock of the browser is ahead of the studio's."""
                    found = client.post("login", {"name": "admin", "password": PASSWORD})
                    client.secret = found.get("secret", client.secret)
                    return client.post("code", {"ticket": found["ticket"], "code": code or phone(hours), **({} if says is None else {"time": int(time.time() + says * 3600)})})["recovery"]

                def is_refused(code, says=None):
                    with self.assertRaises(Refused) as refused:
                        signs_in(code, says)
                    self.assertEqual(refused.exception.code, "bad_code")

                client.post("setup", {"code": studio.code, "name": "admin", "password": PASSWORD})
                is_refused(None)        # nobody said what time it is
                recovery = signs_in(None, hours)
                self.assertEqual(len(recovery), 8)
                self.assertEqual(signs_in(phone(hours, 1)), [])     # from now on the studio knows the difference
                studio.stop()
                studio.start()
                is_refused(phone(hours, 1))     # a code works once
                is_refused(phone(hours + 5), hours + 5)     # and nobody chooses the time to make another one fit
                signs_in(recovery[0], hours + 1)        # somebody set the clock, so only a recovery code helps, and tells the difference
                self.assertEqual(signs_in(phone(hours + 1)), [])
                if hours < 0:
                    self.assertEqual(signs_in(phone(0)), [])        # the internet is there and the clock is right
            finally:
                studio.end()

    def test_guessing_passwords_users_and_sessions(self):
        studio = Studio(18513)
        try:
            client = studio.administrator()
            for name, password, code in (("a", PASSWORD, "bad_user"), ("x y", PASSWORD, "bad_user"), ("../x", PASSWORD, "bad_user"), ("good", "short", "short_password"), ("ADMIN", PASSWORD, "user_exists")):
                with self.assertRaises(Refused) as refused:
                    client.post("users", {"do": "add", "name": name, "password": password, "role": "preview"})
                self.assertEqual(refused.exception.code, code)
            for change in ({"do": "remove", "name": "admin"}, {"do": "role", "name": "admin", "role": "engineer"}):
                with self.assertRaises(Refused) as refused:
                    client.post("users", change)
                self.assertEqual(refused.exception.code, "last_admin")

            singer = studio.person("musician")
            self.assertEqual(len(singer.recovery), 8)
            client.post("users", {"do": "role", "name": "musician", "role": "preview"})
            with self.assertRaises(Refused):
                singer.do("stop")       # counts at once, not at the next sign-in
            client.post("users", {"do": "reset", "name": "musician", "password": PASSWORD + " 2"})
            self.assertEqual(singer.send("GET", "/api/me")[0], 401)
            client.post("users", {"do": "remove", "name": "musician"})

            other = Client(client.address)
            found = other.post("login", {"name": "admin", "password": PASSWORD})
            other.cookie = None
            other.post("code", {"ticket": found["ticket"], "code": client.recovery[0]})      # the phone was lost
            found = other.post("login", {"name": "admin", "password": PASSWORD})
            with self.assertRaises(Refused):
                other.post("code", {"ticket": found["ticket"], "code": client.recovery[0]})
            client.post("password", {"current": PASSWORD, "new": PASSWORD + " 3"})
            self.assertEqual((client.send("GET", "/api/me")[0], other.send("GET", "/api/me")[0]), (200, 401))

            old = client.cookie
            client.post("logout")
            client.cookie = old
            self.assertEqual(client.send("GET", "/api/me")[0], 401)

            errors = []
            for _ in range(8):
                with self.assertRaises(Refused) as refused:
                    other.post("login", {"name": "admin", "password": "a wrong password"})
                errors.append(refused.exception.code)
            self.assertEqual((errors[0], errors[-1]), ("bad_login", "wait"))
            with self.assertRaises(Refused) as refused:
                other.post("login", {"name": "admin", "password": PASSWORD + " 3"})
            self.assertEqual(refused.exception.status, 429)

            # Whoever stands at the computer gives a new password.
            studio.run("user", "admin", answers=f"{PASSWORD} 4\n{PASSWORD} 4\n")
            self.assertEqual(studio.run("user", "admin", answers="short\nshort\n", check=False).returncode, 1)
            self.assertEqual(studio.run("remove-user", "admin", check=False).returncode, 1)
        finally:
            studio.end()


class Korg(unittest.TestCase):
    """Sets that only look like KORG's: their inside is never read."""

    @classmethod
    def setUpClass(cls):
        cls.studio = Studio(18514)
        cls.client = cls.studio.administrator()

    @classmethod
    def tearDownClass(cls):
        cls.studio.end()

    def bring(self, name, files, model="pa4x"):
        id = self.client.post("korg", {"do": "begin"})["id"]
        for path, data in files.items():
            self.client.upload("korg-file", data, id=id, path=path)
        return self.client.post("korg", {"do": "finish", "id": id, "name": name, "model": model})["id"]

    def test_a_backup_and_a_new_set(self):
        one = {"STYLE/USER01.STY": b"dabke" * 100, "STYLE/BANK01.STY": b"factory" * 50, "SOUND/USER01.PCG": b"oud" * 80, "PERFORM/BANK01.PRF": b"set" * 10, "SONGBOOK/SONGDB.SBD": b"songs"}
        two = {"STYLE/USER01.STY": b"khaliji" * 60, "STYLE/USER02.STY": b"maqsum" * 60, "PCM/OUD.PCM": b"samples" * 900}
        first, second = self.bring("הגיבוי שלי", one), self.bring("של אמל", two, "pa1000")
        self.assertEqual([file["path"] for file in self.client.get(f"korg/{first}")["files"]], sorted(one))
        self.assertEqual(self.client.post("korg", {"do": "verify", "id": first})["changed"], [])
        found = self.client.post("korg", {"do": "compare", "one": first, "two": second})
        self.assertEqual(([file["path"] for file in found["different"]], found["second"]), (["STYLE/USER01.STY"], ["PCM/OUD.PCM", "STYLE/USER02.STY"]))

        plan = {"name": "למופע", "model": "pa4x", "base": first, "pieces": [{"set": second, "path": "STYLE/USER01.STY", "to": "STYLE/USER01.STY"}, {"set": second, "path": "STYLE/USER02.STY", "to": "STYLE/USER03.STY"}]}
        preview = self.client.post("korg", {"do": "preview", "plan": plan})
        self.assertEqual(([file["path"] for file in preview["replaced"]], [file["path"] for file in preview["added"]], preview["left_out"]), (["STYLE/USER01.STY"], ["STYLE/USER03.STY"], ["STYLE/BANK01.STY"]))
        with self.assertRaises(Refused) as refused:
            self.client.post("korg", {"do": "make", "plan": plan})
        self.assertEqual(refused.exception.code, "would_replace")       # only after an explicit yes
        made = self.client.post("korg", {"do": "make", "plan": {**plan, "replace": True}})["id"]

        packed = zipfile.ZipFile(io.BytesIO(self.client.ask("GET", f"/api/korg/{made}/zip")))
        inside = {name.split("/", 1)[1]: packed.read(name) for name in packed.namelist()}
        self.assertEqual({name.split("/")[0] for name in packed.namelist()}, {"למופע.SET"})
        self.assertEqual(inside, {**{path: data for path, data in one.items() if path != "STYLE/BANK01.STY"}, "STYLE/USER01.STY": two["STYLE/USER01.STY"], "STYLE/USER03.STY": two["STYLE/USER02.STY"]})
        self.assertEqual(self.client.post("korg", {"do": "verify", "id": first})["changed"], [])        # the original stays

        path = self.studio.data / "korg" / "sets" / first / "files" / "SOUND" / "USER01.PCG"
        path.write_bytes(b"something else")
        self.assertEqual(self.client.post("korg", {"do": "verify", "id": first})["changed"], ["SOUND/USER01.PCG"])

    def test_a_zip_with_sets_and_zips_that_are_traps(self):
        def packed(files, kind=zipfile.ZIP_DEFLATED):
            data = io.BytesIO()
            with zipfile.ZipFile(data, "w", kind) as archive:
                for name, content in files:
                    archive.writestr(name, content)
            return data.getvalue()
        ids = self.client.upload("korg-zip", packed([("גיבוי/A.SET/STYLE/USER01.STY", b"1"), ("גיבוי/B.set/PAD/USER01.PAD", b"2"), ("__MACOSX/x", b"3"), ("readme.txt", b"4")]), name="הכל.zip", model="pa800")["ids"]
        self.assertEqual(sorted(self.client.get(f"korg/{id}")["name"] for id in ids), ["A", "B"])
        link = zipfile.ZipInfo("A.SET/STYLE/USER01.STY")
        link.create_system, link.external_attr = 3, 0o120777 << 16
        for data in (packed([("A.SET/../../../evil.txt", b"x")]), packed([("/etc/cron.d/evil", b"x")]), packed([("A.SET/C:/evil", b"x")]), packed([(link, "/etc/passwd")]), packed([("A.SET/STYLE/USER01.STY", b"\0" * (80 << 20))]),
                     b"no zip at all", packed([])):
            with self.assertRaises(Refused) as refused:
                self.client.upload("korg-zip", data, name="x.zip", model="")
            self.assertIn(refused.exception.code, ("bad_path", "bad_zip", "not_zip", "empty_set"))
        self.assertEqual(list((self.studio.data / "korg" / "incoming").iterdir()) + list((self.studio.data / "incoming").iterdir()), [])
        self.assertEqual(list(self.studio.folder.rglob("evil*")), [])

    def test_a_path_inside_a_set(self):
        id = self.client.post("korg", {"do": "begin"})["id"]
        for path in ("../x", "/x", "a//b", "a/../b", "a\\b", "c:x", "a/\0b", "x" * 500, ""):
            with self.assertRaises(Refused) as refused:
                self.client.upload("korg-file", b"x", id=id, path=path)
            self.assertIn(refused.exception.code, ("bad_path", "bad_request"))
        for other in ("../../../x", "0123456789ab", ""):
            with self.assertRaises(Refused) as refused:
                self.client.upload("korg-file", b"x", id=other, path="STYLE/USER01.STY")
            self.assertEqual(refused.exception.code, "not_found")
        self.client.post("korg", {"do": "drop", "id": id})

    def test_a_rhythm_goes_to_a_midi_file_and_comes_back(self):
        for style in self.client.get("korg")["styles"]:
            data = self.client.post("rhythm", {"do": "write", "style": style})
            self.assertTrue(data.startswith(b"MThd"))
            back = self.client.post("rhythm", {"do": "read", "name": "חזרה", "data": list(data)})
            self.assertEqual(back["beats"], style["beats"], style["id"])
            # And for a KORG that takes one part at a time.
            with zipfile.ZipFile(io.BytesIO(self.client.post("rhythm", {"do": "write", "style": style, "parts": "../קצב 9/8"}))) as parts:
                self.assertLessEqual({f"ktsb 9-8/{name}.mid" for name in ("i1cv1", "v1cv1", "v2cv1", "v3cv1", "v4cv1", "e1cv1")}, set(parts.namelist()))
                part = parts.read("ktsb 9-8/v1cv1.mid")
            self.assertTrue(part.startswith(b"MThd") and len(part) < len(data) and part.count(b"cv1") == 1)
        self.assertEqual(self.client.post("korg", {"do": "name", "name": "Karsilama 9/8"}), {"name": "Karsilama 9-8"})
        with self.assertRaises(Refused):
            self.client.post("rhythm", {"do": "read", "name": "x", "data": [1, 2, 3]})

    def test_a_rhythm_of_a_korg_is_changed_note_by_note(self):
        def ask(what, **more):
            return self.client.post("rhythm", {"do": what, **more})

        drums, bass = [[step * 192, 10, 36 if step % 4 == 0 else 42, 100, 90] for step in range(8)], [[0, 9, 36, 90, 700], [768, 9, 43, 90, 768]]
        came = style_file([("v1cv1", 1, drums + bass), ("v1cv2", 1, drums), ("e1cv1", 2, drums)])
        item = self.client.upload("library-file", came, name="Mizrahi.mid")
        self.client.post("library", {"do": "edit", "id": item["id"], "about": {**item["about"], "category": "oriental", "maqam": "hijaz", "model": "pa4x"}})
        score = ask("open", data=list(came))
        self.assertEqual((score["division"], score["tempo"], [(part["name"], part["meter"], part["long"]) for part in score["parts"]]), (384, 96, [("v1cv1", [4, 4], 1536), ("v1cv2", [4, 4], 1536), ("e1cv1", [4, 4], 3072)]))
        self.assertEqual(sorted(score["parts"][0]["notes"]), sorted(drums + bass))

        # The first variation becomes the third one and gets another note, and the ending slows down.
        first, _, ending = score["parts"]
        first["notes"].append([96, 11, 54, 80, 96])
        first["name"], ending["tempi"] = "v3cv1", [[1536, 48]]
        kept = ask("keep", score=score, name="Mizrahi שלי", **{"from": item["id"]})
        self.assertEqual(kept["about"], {**item["about"], "name": "Mizrahi שלי", "tempo": 96, "category": "oriental", "maqam": "hijaz", "model": "pa4x"})
        def notes(score):
            return [{**part, "notes": sorted(part["notes"])} for part in score["parts"]]
        self.assertEqual(notes(ask("open", data=list(self.client.get(f"library/{kept['id']}")))), notes(score))
        self.assertEqual(self.client.get(f"library/{item['id']}"), came, "the file that it came from stays")

        # A KORG gets the parts in the order of a style, and every note is over before its part.
        back = ask("open", data=list(ask("korg", score=score, name="Mizrahi", apart=False)))
        self.assertEqual([(part["name"], part["tempi"]) for part in back["parts"]], [("v1cv2", []), ("v3cv1", []), ("e1cv1", [[1536, 48]])])
        self.assertTrue(all(at + long < part["long"] for part in back["parts"] for at, _, _, _, long in part["notes"]))
        with zipfile.ZipFile(io.BytesIO(ask("korg", score=score, name="../Mizrahi", apart=True))) as parts:
            self.assertEqual(sorted(parts.namelist()), ["Mizrahi/e1cv1.mid", "Mizrahi/v1cv2.mid", "Mizrahi/v3cv1.mid"])
        rows = [(row["what"], row["more"]) for row in self.client.get("activity")["activity"]]
        self.assertTrue({("library_added", "Mizrahi שלי"), ("downloaded", "Mizrahi.mid"), ("downloaded", "../Mizrahi.zip")} <= set(rows), rows[:8])

        # The ending is heard twice: four quarter notes with 96 and four with 48 each time.
        alone = {**score, "parts": [ending]}
        with wave.open(io.BytesIO(ask("hear", score=alone, silent=0))) as heard:
            self.assertEqual((heard.getframerate(), heard.getnframes()), (48000, 2 * round((4 * 60 / 96 + 4 * 60 / 48) * 48000)))
            self.assertTrue(any(heard.readframes(48000)))
        with wave.open(io.BytesIO(ask("hear", score=alone, silent=1 << 9))) as heard:
            self.assertFalse(any(heard.readframes(heard.getnframes())), "a silent track is heard")

        part = {"name": "v1cv1", "meter": [4, 4], "long": 1536, "notes": drums, "rest": [], "tempi": []}
        def one(**more):
            return {**score, "parts": [{**part, **more}]}
        for code, what, more in (("not_midi", "open", {"data": [1, 2, 3]}), ("no_notes", "open", {"data": list(style_file([("v1cv1", 1, [])]))}), ("part_long", "hear", {"score": one(long=384 * 400), "silent": 0}), ("no_place", "korg", {"score": one(name="best of"), "name": "x", "apart": False}),
                                 ("bad_request", "hear", {"score": {**score, "parts": []}, "silent": 0}), ("bad_request", "keep", {"score": one(notes=[[1536, 10, 36, 100, 1]]), "name": "x", "from": None}), ("bad_request", "keep", {"score": one(rest=[[0, [0xF0, 1, 2]]]), "name": "x", "from": None}),
                                 ("bad_request", "korg", {"score": one(tempi=[[0, 0]]), "name": "x", "apart": True}), ("bad_text", "keep", {"score": one(), "name": "", "from": None}), ("bad_request", "keep", {"score": one(more=1), "name": "x", "from": None})):
            with self.assertRaises(Refused) as refused:
                ask(what, **more)
            self.assertEqual(refused.exception.code, code, (what, str(more)[:200]))


class Keeping(unittest.TestCase):
    """What is kept for later: a whole project in one file, and the sounds of the library."""

    @classmethod
    def setUpClass(cls):
        cls.studio = Studio(18515)
        cls.client = cls.studio.administrator()

    @classmethod
    def tearDownClass(cls):
        cls.studio.end()

    def refused(self, code, ask):
        with self.assertRaises(Refused) as refused:
            ask()
        self.assertEqual(refused.exception.code, code)

    def mix(self):
        """The whole song, as samples."""
        self.client.do("export", stems=False, format="wav", peak=None)
        done = self.client.until(lambda state: state["exports"] and state["exports"][-1]["state"] != "working" and state["exports"][-1], 60, "the export")
        from urllib.parse import quote
        return left_side(self.client.ask("GET", f"/api/exports/{quote(done['files'][0])}"))

    def test_a_project_goes_to_a_file_and_comes_back(self):
        id = self.client.do("create", name="שיר לגיבוי", client="אמל", album="ערב ראשון", rate=RATE, tempo=100, beats=4)["id"]
        self.client.upload("import", sound(3, [RATE], tone=0.3), name="מוזיקה.wav")
        self.client.do("add_track", name="קול")
        voice = self.client.project()["tracks"][1]["id"]
        self.client.do("track", track=voice, name="קול", inputs=[0], armed=True, monitor=False)
        self.client.until(lambda state: state["whole"]["card"], 10, "the card")
        self.client.record(0, 0.5)
        self.client.do("keep", name="לפני המיקס")
        self.client.do("strip", track=voice, strip={**self.client.project()["tracks"][1]["strip"], "press": 0.5, "room": 0.3})
        before, heard = self.client.project(), self.mix()

        make = lambda password: self.client.post("pack", {"do": "make", "project": id, "password": password, "day": "2026-12-24"})   # noqa: E731
        self.refused("short_pack_password", lambda: make("too short"))
        made = make(PASSWORD)
        self.assertEqual(made["name"], "שיר לגיבוי 2026-12-24.zip")
        status, headers, data = self.client.send("GET", f"/api/pack/{made['file']}")
        self.assertEqual((status, len(data), headers.get_content_type()), (200, made["size"], "application/zip"))
        self.assertFalse(any(word.encode() in data for word in ("שיר לגיבוי", "לפני המיקס", "tracks", "אמל", "ערב ראשון")), "something can be read without the password")
        if program := shutil.which("7z"):       # any program that knows such files opens it
            file = self.studio.folder / "song.zip"
            file.write_bytes(data)
            self.assertEqual([subprocess.run([program, "t", f"-p{password}", file], capture_output=True, check=False).returncode == 0 for password in (PASSWORD, "another password")], [True, False])

        self.assertGreater(self.client.state()["now"]["position"], 0)
        self.client.do("discard", id=id)
        self.assertEqual(self.client.get("projects")["projects"], [])
        ticket = self.client.upload("unpack", data)["file"]
        self.refused("bad_pack_password", lambda: self.client.post("pack", {"do": "open", "file": ticket, "password": "another password"}))
        back = self.client.post("pack", {"do": "open", "file": ticket, "password": PASSWORD})
        self.assertEqual(back["name"], "שיר לגיבוי")
        self.refused("not_found", lambda: self.client.post("pack", {"do": "open", "file": ticket, "password": PASSWORD}))
        self.client.do("open", id=back["id"])
        time.sleep(0.3)
        self.assertEqual(self.client.state()["now"]["position"], 0)         # not where the other song was left
        self.assertEqual(self.client.project(), before)
        self.assertTrue(self.mix() == heard, "the mix is not the same, sample by sample")
        found = self.client.get("projects")["projects"]
        self.assertEqual([version["name"] for version in found[0]["versions"]], ["לפני המיקס"])
        self.assertEqual(found[0]["album"], "ערב ראשון")
        self.assertTrue(self.client.get("exports")["exports"])

        # Once more beside it, under a name of its own.
        ticket = self.client.upload("unpack", data)["file"]
        self.assertEqual(self.client.post("pack", {"do": "open", "file": ticket, "password": PASSWORD})["name"], "שיר לגיבוי (2)")
        middle = len(data) // 2
        for wrong, code in ((data[:middle] + bytes([data[middle] ^ 1]) + data[middle + 1:], "damaged"), (data[:middle], "not_pack"), (b"something else", "not_pack")):
            ticket = self.client.upload("unpack", wrong)["file"]
            self.refused(code, lambda ticket=ticket: self.client.post("pack", {"do": "open", "file": ticket, "password": PASSWORD}))
        self.assertEqual(len(self.client.get("projects")["projects"]), 2)
        self.assertEqual([path.name for path in (self.studio.data / "incoming").iterdir()], [made["file"]])

        self.client.do("record", **{"from": 0})
        self.refused("recording", lambda: self.client.post("pack", {"do": "make", "project": back["id"], "password": PASSWORD}))
        self.client.do("stop")
        self.client.until(lambda state: not state["recording"], 15, "the end of the recording")

    def test_work_that_nobody_waits_for_ends(self):
        id = self.client.do("create", name="שיר ארוך מאוד", client="", rate=RATE, tempo=100, beats=4)["id"]
        incoming = self.studio.data / "incoming"
        there = {path.name for path in incoming.iterdir()}
        computer.zeros(self.studio.data / "projects" / id / "audio" / "long.wav", 4 << 30)
        connection = self.client.connect()
        connection.request("POST", "/api/pack", json.dumps({"do": "make", "project": id, "password": PASSWORD}), {"Cookie": self.client.cookie, "Content-Type": "application/json"})
        self.assertGreater(self.client.until(lambda state: state["packing"], 10, "the beginning"), 0)
        self.refused("packing", lambda: self.client.post("pack", {"do": "make", "project": id, "password": PASSWORD}))
        connection.close()
        self.client.until(lambda state: state["packing"] is None, 5, "the end of the work")
        self.assertEqual({path.name for path in incoming.iterdir()} - there, set())
        self.client.do("discard", id=id)

    def test_the_library(self):
        self.client.do("create", name="שיר עם לופ", client="", rate=RATE, tempo=100, beats=4)
        loop = self.client.upload("library-file", sound(4, tone=0.2), name="דבקה_112bpm.WAV")
        self.assertEqual((loop["about"]["name"], loop["about"]["kind"], loop["about"]["tempo"], loop["seconds"]), ("דבקה 112bpm", "loop", 112, 4))
        rhythm = self.client.post("rhythm", {"do": "write", "style": self.client.get("korg")["styles"][0]})
        midi = self.client.upload("library-file", rhythm, name="maqsum.mid")
        style = self.client.upload("library-file", b"whatever is inside", name="USER01.STY")
        self.assertEqual([item["about"]["kind"] for item in (midi, style)], ["midi", "style"])
        for data, name, code in ((sound(4, tone=0.2), "again.wav", "already_there"), (b"MZ", "x.exe", "bad_ending"), (b"no sound", "x.wav", "bad_sound"), (b"no midi", "x.mid", "not_midi"), (b"", "x.sty", "bad_sound")):
            self.refused(code, lambda data=data, name=name: self.client.upload("library-file", data, name=name))

        about = {**loop["about"], "category": "dabke", "maqam": "bayati", "model": "pa4x", "license": "own", "source": "האולפן"}
        self.client.post("library", {"do": "edit", "id": loop["id"], "about": about})
        for wrong in ({"category": "x"}, {"maqam": "x"}, {"model": "../x"}, {"tempo": 0}, {"name": ""}):
            with self.assertRaises(Refused):
                self.client.post("library", {"do": "edit", "id": loop["id"], "about": {**about, **wrong}})
        self.studio.stop()
        self.studio.output.close()
        self.studio.start()
        client = self.client.sign_in("admin", PASSWORD)
        self.assertEqual([item["about"] for item in client.get("library")["items"]], [about, midi["about"], style["about"]])

        status, headers, data = client.send("GET", f"/api/library/{loop['id']}", headers={"Range": "bytes=0-3"})
        self.assertEqual((status, headers["Content-Type"], data), (206, "audio/wav", b"RIFF"))
        client.do("open", id=client.get("projects")["projects"][0]["id"])
        client.post("library", {"do": "use", "id": loop["id"], "at": RATE})
        track = client.project()["tracks"][-1]
        self.assertEqual((track["name"], track["clips"][0]["at"], track["clips"][0]["length"]), ("דבקה 112bpm", RATE, 4 * RATE))
        self.refused("bad_sound", lambda: client.post("library", {"do": "use", "id": midi["id"], "at": 0}))
        numbers = lambda: [item["number"] for item in client.get("library")["items"]]
        self.assertEqual(numbers(), [1, 2, 3])
        client.post("library", {"do": "remove", "id": loop["id"]})
        self.assertEqual(numbers(), [2, 3])
        self.assertEqual(client.send("GET", f"/api/library/{loop['id']}")[0], 404)
        self.assertEqual(len(list((self.studio.data / "library" / "removed").iterdir())), 1)        # moved aside, not deleted


class Computer(unittest.TestCase):
    """What this computer has itself. tests/soundcard.py does it properly, with cards that hear themselves."""

    def test_its_own_sound_card(self):
        studio = Studio(18516)
        self.addCleanup(studio.end)
        client = studio.administrator()
        cards = [card for card in client.whole()["cards"] if card["id"] != "test"]
        output, input = (next((card for card in cards if card[side]), None) for side in ("outputs", "inputs"))
        if not output or not input:
            self.skipTest(f"no sound card with both sides: {[card['name'] for card in cards]}")
        rate = next(rate for rate in (48000, 44100, 96000) if rate in output["rates"] and rate in input["rates"])
        client.do("create", name="x", client="", rate=rate, tempo=120, beats=4)
        client.do("add_track", name="x")
        client.do("track", track=client.project()["tracks"][0]["id"], name="x", inputs=[0], armed=True, monitor=False)
        client.do("card", input=input["id"], output=output["id"], buffer=max(256, input["least"], output["least"]))
        card = client.until(lambda state: (state["whole"]["card"] or {}).get("output") == output["id"] and state["whole"]["card"], 20, "its own card")
        client.record(0, 3)
        take = client.project()["tracks"][0]["takes"][0]
        print(f"\n{output['name']}, {input['name']}: {card}, {take['length'] / rate:.2f} seconds, {codes(client)}")
        self.assertGreater(take["length"], 2.5 * rate)
        self.assertLess(take["length"], 10 * rate)


if __name__ == "__main__":
    unittest.main()
