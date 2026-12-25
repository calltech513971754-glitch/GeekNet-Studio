"""Sounds of the library that people shape, and the instruments and drum kits that they make of them. Standard library
only, like test_whole.py."""

import array
import io
import json
import math
import struct
import sys
import time
import unittest
import wave
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from client import Refused
from test_whole import PASSWORD, RATE, Studio, left_side


def tone(hertz, seconds, rate=44100, before=0.0, level=0.5, fade=0.0, channels=1):
    """A note with a few harmonics as a WAV file with 16 bits, after some silence. fade: how fast it dies away."""
    samples = array.array("h", [0]) * (int(before * rate) * channels)
    for index in range(int(seconds * rate)):
        time = index / rate
        value = level * math.exp(-fade * time) * sum(math.sin(2 * math.pi * hertz * number * time) / number ** 2 for number in range(1, 5))
        samples.extend([round(value * 22000)] * channels)
    data = io.BytesIO()
    with wave.open(data, "wb") as file:
        file.setparams((channels, 2, rate, 0, "NONE", None))
        file.writeframes(samples.tobytes())
    return data.getvalue()


def marks(data):
    """What a file says about its pitch, in cents, and about its round, read as any sampler does."""
    at = 12
    while at + 8 <= len(data):
        name, size = data[at:at + 4], int.from_bytes(data[at + 4:at + 8], "little")
        if name == b"smpl":
            words = struct.unpack(f"<{size // 4}I", data[at + 8:at + 8 + size])
            return words[3] * 100 + round(words[4] / 2 ** 32 * 100), (words[11], words[12] + 1) if words[7] else None
        at += 8 + size + size % 2
    return None


def chunks(data, order):
    """The parts of a file by their names. order: which end of a number comes first."""
    at, found = 0, {}
    while at < len(data):
        size = int.from_bytes(data[at + 4:at + 8], order)
        found[data[at:at + 4].decode()] = data[at + 8:at + 8 + size]
        at += 8 + size
    return found


def pitch(samples, rate):
    """In cents, by the time between the first and the last way up through zero."""
    ways = [index + samples[index] / (samples[index] - samples[index + 1]) for index in range(len(samples) - 1) if samples[index] < 0 <= samples[index + 1]]
    return 6900 + 1200 * math.log2((len(ways) - 1) * rate / (ways[-1] - ways[0]) / 440)


def share(samples, rate, hertz):
    """How strong one pitch is in a sound."""
    turn = 2 * math.pi * hertz / rate
    return 2 * math.hypot(*(sum(sample * way(turn * index) for index, sample in enumerate(samples)) for way in (math.sin, math.cos))) / len(samples)


class Samples(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.studio = Studio(18517)
        cls.client = cls.studio.administrator()

    @classmethod
    def tearDownClass(cls):
        cls.studio.end()

    def refused(self, code, ask):
        with self.assertRaises(Refused) as refused:
            ask()
        self.assertEqual(refused.exception.code, code)

    def item(self, id):
        return next(item for item in self.client.get("library")["items"] if item["id"] == id)

    def test_a_sound_is_shaped_and_the_original_stays(self):
        came = tone(220, 2, before=0.5, channels=2)
        item = self.client.upload("library-file", came, name="כינור לה.wav")
        about = {**item["about"], "category": "oriental", "license": "own", "source": "האולפן"}
        self.client.post("library", {"do": "edit", "id": item["id"], "about": about})
        path = f"sample/{item['id']}"
        shape = {"start": 0, "end": 110250}
        whole, rate = left_side(self.client.get(path))
        self.assertEqual((len(whole), rate, marks(self.client.get(path))), (110250, 44100, None))
        found = self.client.post(path, {"do": "pitch", "shape": shape})["pitch"]
        self.assertAlmostEqual(found, 5700, delta=1)
        # Cut where it begins, a round that is not heard, louder, and a fifth higher.
        found_round = self.client.post(path, {"do": "round", "shape": {"start": 22050, "end": 110250}})
        (first, last), alike = found_round["around"], found_round["alike"]
        self.assertGreater(alike, 0.99)
        shape = {"start": 22050, "end": 110250, "around": [first, last], "cross": 20, "gain": 4, "cents": 702, "pitch": found}
        made = self.client.post(path, {"do": "hear", "shape": shape})
        samples, rate = left_side(made)
        said, (first, last) = marks(made)
        self.assertEqual((said, last, rate), (found + 702, len(samples), 44100))
        self.assertAlmostEqual(pitch(samples[1000:], rate), 6402, delta=2)
        self.assertAlmostEqual(max(samples[1000:]) / max(whole), 10 ** (4 / 20), delta=0.01)
        turns = samples + samples[first:] * 2
        step = max(abs(turns[index + 1] - turns[index]) for index in range(1000, first))
        self.assertLess(max(abs(turns[index + 1] - turns[index]) for index in range(last - 5, len(turns) - 1)), step * 1.02)
        self.assertAlmostEqual(pitch(turns[1000:], rate), 6402, delta=2)

        kept = self.client.post(path, {"do": "keep", "shape": shape, "name": "כינור מי"})
        self.assertEqual((kept["about"], kept["file"], kept["marks"]), ({**about, "name": "כינור מי", "kind": "sample"}, "כינור מי.wav", {"pitch": found + 702, "around": [first, last]}))
        self.assertEqual(self.client.get(f"library/{kept['id']}"), made)
        self.assertEqual(self.client.get(f"library/{item['id']}"), came)
        self.refused("already_there", lambda: self.client.post(path, {"do": "keep", "shape": shape, "name": "כינור מי"}))
        # It opens with its round and its pitch.
        self.assertEqual(marks(self.client.get(f"sample/{kept['id']}")), (found + 702, (first, last)))

    def test_what_cannot_be_shaped(self):
        item = self.client.upload("library-file", tone(440, 0.5, rate=96000), name="96.wav")
        path = f"sample/{item['id']}"
        self.assertEqual([len(part) if index == 0 else part for index, part in enumerate(left_side(self.client.get(path)))], [24000, 48000])
        whole = {"start": 0, "end": 24000}
        for wrong in ({"end": 24001}, {"start": -1}, {"start": 24000}, {"around": [0, 24001]}, {"around": [500, 400]}, {"start": 100, "around": [0, 2000]}, {"cents": 2401}, {"gain": 100}, {"cross": -1}, {"pitch": 20000}, {"other": 1}):
            self.refused("bad_request", lambda wrong=wrong: self.client.post(path, {"do": "hear", "shape": {**whole, **wrong}}))
        for name in ("", " ", "x" * 101, "a\0b"):
            self.refused("bad_text", lambda name=name: self.client.post(path, {"do": "keep", "shape": whole, "name": name}))
        self.assertEqual(self.client.post(path, {"do": "keep", "shape": whole, "name": "../../x:y"})["file"], ".. .. x y.wav")
        noise = self.client.upload("library-file", self.noise(), name="shaker.wav")
        self.assertIsNone(self.client.post(f"sample/{noise['id']}", {"do": "pitch", "shape": {"start": 0, "end": 8000}})["pitch"])
        short = self.client.upload("library-file", tone(440, 0.002), name="short.wav")
        self.refused("no_round", lambda: self.client.post(f"sample/{short['id']}", {"do": "round", "shape": {"start": 0, "end": 80}}))
        long = self.client.upload("library-file", tone(0, 121, rate=8000), name="long.wav")
        self.refused("sample_long", lambda: self.client.get(f"sample/{long['id']}"))
        midi = self.client.upload("library-file", b"MThd" + bytes(20), name="x.mid")
        self.refused("bad_sound", lambda: self.client.get(f"sample/{midi['id']}"))
        self.refused("not_found", lambda: self.client.get("sample/..%2f..%2fusers.json"))

    @staticmethod
    def noise():
        value, samples = 1, array.array("h")
        for _ in range(8000):
            value = (value * 1664525 + 1013904223) % 2 ** 32
            samples.append((value >> 17) - 16384)
        data = io.BytesIO()
        with wave.open(data, "wb") as file:
            file.setparams((1, 2, 16000, 0, "NONE", None))
            file.writeframes(samples.tobytes())
        return data.getvalue()

    def test_a_piece_of_a_song_becomes_a_sound(self):
        client = self.client
        client.do("create", name="עם עוד", client="", rate=RATE, tempo=120, beats=4)
        client.upload("import", tone(330, 2, rate=RATE), name="עוד.wav")
        track = client.project()["tracks"][0]
        client.do("split", track=track["id"], at=30000)
        clip = client.project()["tracks"][0]["clips"][1]
        item = client.post("library", {"do": "clip", "track": track["id"], "clip": clip["id"]})
        self.assertEqual((item["about"]["name"], round(item["seconds"] * RATE)), ("עוד", 2 * RATE - 30000))
        whole, piece = (left_side(client.get(f"library/{item['id']}"))[0], left_side(tone24(330, 2))[0][30000:])
        # It is what was heard, with the short fades that every cut has.
        self.assertLess(max(abs(one - two) for one, two in zip(whole[200:-200], piece[200:-200])), 1e-4)
        self.assertLess(abs(whole[0]), 0.01)
        # The next piece of the same track has a name of its own.
        first = client.project()["tracks"][0]["clips"][0]
        self.assertEqual(client.post("library", {"do": "clip", "track": track["id"], "clip": first["id"]})["about"]["name"], "עוד 2")
        self.refused("not_found", lambda: client.post("library", {"do": "clip", "track": track["id"], "clip": 9999}))
        self.refused("already_there", lambda: client.post("library", {"do": "clip", "track": track["id"], "clip": clip["id"]}))
        self.assertEqual(list((self.studio.data / "incoming").iterdir()), [])


class Instruments(unittest.TestCase):
    """What people make of the sounds: an instrument for the keys, and a drum kit for the band."""

    FASTER = 4

    def setUp(self):
        self.studio = Studio(18518, faster=self.FASTER)
        self.client = self.studio.administrator()
        self.codes = self.client.recovery

    def tearDown(self):
        self.studio.end()

    def begin_again(self):
        """The computer is turned on, and the same person signs in. A code of the phone would work only once."""
        self.studio.start()
        self.client = self.studio.client
        ticket = self.client.post("login", {"name": "admin", "password": PASSWORD})["ticket"]
        self.client.post("code", {"ticket": ticket, "code": self.codes.pop()})

    def add(self, name, hertz, seconds=3.0, **more):
        return self.client.upload("library-file", tone(hertz, seconds, **more), name=f"{name}.wav")["id"]

    def keep(self, name, zones, **more):
        zones = [{"low": 0, "high": 127, "pitch": 6000, "volume": 0, "pan": 0, "stroke": None, "name": "", **zone} for zone in zones]
        return self.client.post("library", {"do": "instrument", "instrument": {"id": "", "name": name, "drums": False, "attack": 0, "release": 100, "zones": zones, **more}})

    def choose(self, **more):
        self.client.do("keys", keys={**self.client.whole()["keys"], **more})
        time.sleep(0.2)     # the engine says how it is several times a second
        self.client.until(lambda state: state["now"]["card"] and not state["now"]["loading"], 10, "the sounds")

    def recorded(self, inputs, play):
        """What the keys or the band give to a new song while play(live) goes on."""
        client = self.client
        song = client.do("create", name="שיר", client="", rate=RATE, tempo=120, beats=4)["id"]
        client.do("desk", desk={**client.whole()["desk"], "count_in": 0})
        client.do("add_track", name="קלידים")
        client.do("track", track=1, name="קלידים", inputs=inputs, armed=True, monitor=False)
        client.until(lambda state: state["now"]["card"] and (state["whole"]["card"] or {}).get("rate") == RATE and not state["now"]["loading"], 10, "the card")
        client.do("record", **{"from": 0})
        client.until(lambda state: state["now"].get("recording") and state["now"]["position"] > 0, 10, "recording")
        live = client.live()
        play(live)
        client.do("stop")
        client.until(lambda state: not state["recording"], 10, "the end")
        live.close()
        take = client.project()["tracks"][0]["takes"][-1]
        samples, rate = left_side((self.studio.data / "projects" / song / "audio" / take["file"]).read_bytes())
        first = next((index for index, sample in enumerate(samples) if abs(sample) > 0.01), None)
        return ([] if first is None else samples[first:]), rate

    def held(self, key, seconds=0.25):
        def play(live):
            live.say({"play": "on", "key": key, "strength": 1})
            time.sleep(seconds)
            live.say({"play": "off", "key": key})
            time.sleep(0.1)
        return play

    def test_the_keys_play_an_instrument_of_ones_own(self):
        low, high = self.add("עוד A3", 220), self.add("עוד A4", 440)
        # The studio hears how high they are.
        self.assertEqual([self.client.post("library", {"do": "pitch", "id": id})["pitch"] for id in (low, high)], [5700, 6900])
        kept = self.keep("  העוד של סבא ", [{"sound": low, "high": 62, "pitch": 5700}, {"sound": high, "low": 63, "pitch": 6900, "volume": -6}])
        self.assertEqual((kept["name"], len(kept["id"]), self.client.get("instruments")), ("העוד של סבא", 12, {"instruments": [kept]}))
        tuning = [0.0] * 12
        tuning[4] = -50.0       # mi is a quarter tone lower, as in rast
        self.choose(own=kept["id"], tuning=tuning, split=None)
        self.assertEqual(self.client.whole()["notes"], [])
        for key, cents in ((60, 6000), (64, 6350)):
            samples, rate = self.recorded([100, 101], self.held(key))
            self.assertAlmostEqual(pitch(samples[2000:26000], rate), cents, delta=2)
        # It is another sound now, while the same one goes on being chosen.
        changed = self.keep(kept["name"], [{"sound": high, "pitch": 6900}], id=kept["id"])
        self.assertEqual((changed["id"], self.client.get("instruments")["instruments"]), (kept["id"], [changed]))
        self.choose()
        # A sound that an instrument plays is not taken away from it.
        self.refused("sound_used", lambda: self.client.post("library", {"do": "remove", "id": high}))
        self.client.post("library", {"do": "remove", "id": low})

        # It is still there after the computer was turned off, and the keys play it at once.
        self.studio.stop()
        self.begin_again()
        self.assertEqual((self.client.get("instruments")["instruments"], self.client.whole()["keys"]["own"]), ([changed], kept["id"]))
        samples, rate = self.recorded([100, 101], self.held(48))
        self.assertAlmostEqual(pitch(samples[2000:26000], rate), 4800, delta=2)
        # Without it the keys play a sound of the studio again.
        self.client.post("library", {"do": "remove_instrument", "id": kept["id"]})
        self.assertEqual((self.client.get("instruments")["instruments"], self.client.whole()["keys"]["own"]), ([], None))
        samples, rate = self.recorded([100, 101], self.held(48))
        self.assertGreater(max(samples), 0.05)
        self.assertEqual([row["what"] for row in self.client.get("activity")["activity"] if row["what"].startswith("instrument")], ["instrument_removed", "instrument_added"])

    def test_the_band_plays_a_kit(self):
        # A deep bell for the dum and a high one for the tek. Everything else stays as it is.
        dum, tek = self.add("דום", 500, 0.4, fade=8), self.add("טק", 1730, 0.4, fade=8)
        kit = self.keep("ערכה", [{"sound": dum, "low": 36, "high": 36, "stroke": 0}, {"sound": tek, "low": 38, "high": 38, "stroke": 1}], drums=True)

        def band(live):
            live.say({"play": "start", "part": "one"})
            time.sleep(4 / self.FASTER)
            live.say({"play": "stop"})
            time.sleep(0.1)
        found = {}
        for chosen in (None, kit["id"]):
            self.choose(kit=chosen)
            samples, rate = self.recorded([102, 103], band)
            found[chosen] = [share(samples[:rate * 3], rate, hertz) for hertz in (500, 1730)]
        for bell in range(2):
            self.assertGreater(found[kit["id"]][bell], 5 * found[None][bell], found)
        # A pad on the keys plays its sound as high as it is, whatever the maqam says.
        self.choose(own=kit["id"], tuning=[-50.0] * 12, transpose=5)
        samples, rate = self.recorded([100, 101], self.held(38, 0.02))
        self.assertAlmostEqual(pitch(samples[200:8000], rate), 6900 + 1200 * math.log2(1730 / 440), delta=3)
        samples, _ = self.recorded([100, 101], self.held(40, 0.02))
        self.assertEqual(samples, [])       # no sound has this key

    def test_what_is_no_instrument(self):
        sound, midi = self.add("עוד", 220), self.client.upload("library-file", b"MThd" + bytes(20), name="x.mid")["id"]
        for zone in ({"low": 5, "high": 4}, {"high": 128}, {"pitch": -1}, {"pitch": 12701}, {"volume": 25}, {"pan": 2}, {"stroke": 8}, {"name": "x" * 101}, {"name": "a\0b"}, {"low": -1}):
            self.refused("bad_request", lambda zone=zone: self.keep("עוד", [{"sound": sound, **zone}]))
        for zones, code in (([{"sound": midi}], "bad_sound"), ([{"sound": sound}] * 129, "bad_request")):
            self.refused(code, lambda zones=zones: self.keep("עוד", zones))
        for more in ({"release": 0}, {"attack": -1}, {"drums": "yes"}):
            self.refused("bad_request", lambda more=more: self.keep("עוד", [], **more))
        for name in ("", " ", "x" * 61, "a\nb"):
            self.refused("bad_text", lambda name=name: self.keep(name, []))
        self.refused("not_found", lambda: self.keep("עוד", [], id="0123456789ab"))
        self.refused("not_found", lambda: self.client.post("library", {"do": "remove_instrument", "id": "0123456789ab"}))
        self.assertEqual(self.client.get("instruments"), {"instruments": []})
        # A sound that is not in the library is only silent. What is asked for is never the name of a file.
        odd = self.keep("עוד", [{"sound": "../../users"}])
        self.choose(own=odd["id"], split=None)
        self.assertEqual([(note["code"], note["more"]) for note in self.client.whole()["notes"]], [("sounds_missing", 1)])
        self.assertEqual(self.recorded([100, 101], self.held(60))[0], [])

    def test_files_that_are_gone(self):
        here, gone = self.add("עוד A3", 220), self.add("עוד A4", 440)
        kept = self.keep("עוד", [{"sound": here, "high": 62, "pitch": 5700}, {"sound": gone, "low": 63, "pitch": 6900}])
        self.choose(own=kept["id"], split=None)
        self.studio.stop()
        (self.studio.data / "library" / "files" / f"{gone}.wav").unlink()      # by hand, as people do
        self.begin_again()
        note = self.client.until(lambda state: next((note for note in state["whole"]["notes"] if note["code"] == "sounds_missing"), None), 10, "what is missing")
        self.assertEqual(note["more"], 1)
        # What is there goes on being played.
        samples, rate = self.recorded([100, 101], self.held(57))
        self.assertAlmostEqual(pitch(samples[2000:26000], rate), 5700, delta=2)
        self.studio.stop()
        (self.studio.data / "library" / "instruments.json").write_text('[{"id": "12')
        self.begin_again()
        self.assertEqual((self.client.get("instruments"), len(self.client.get("library")["items"])), ({"instruments": []}, 2))
        self.assertEqual(len(list((self.studio.data / "library").glob("instruments.*.damaged"))), 1)

    refused = Samples.refused

    def test_a_korg_gets_the_sounds_as_files(self):
        """Read here by the descriptions of KORG and Creative, as another program would read them."""
        client = self.client
        low, high, drum = self.add("עוד A3", 220, 1.0), self.add("עוד A4", 440, 1.0, channels=2), self.add("דום", 90, 0.5, fade=6)
        oud = self.keep("העוד של סבא", [{"sound": low, "name": "עוד A3", "low": 45, "high": 62, "pitch": 5710}, {"sound": high, "name": "עוד A4", "low": 63, "high": 80, "pitch": 6900, "volume": -6}])
        kit = self.keep("Darbuka", [{"sound": drum, "name": "דום", "low": 36, "high": 36, "stroke": 0}], drums=True)
        file = lambda what, **more: client.get(f"instruments/{what['id']}/file", **{"name": "Oud Saba", "model": "pa4x", **more})
        unzip = lambda data: (lambda zip: {name: zip.read(name) for name in zip.namelist()})(zipfile.ZipFile(io.BytesIO(data)))
        self.assertEqual(client.get(f"instruments/{oud['id']}"), {"sounds": 2, "missing": 0, "stereo": 1, "frames": [44100, 44100]})
        self.assertEqual(client.post("korg", {"do": "name", "name": oud["name"]}), {"name": "haod shl sba"})

        # The whole instrument, as it goes into a KORG with one import.
        files = unzip(file(oud, **{"as": "kmp"}))
        self.assertEqual(sorted(files), ["OUD_SABA.KMP", "OUD_SABA/OUD00000.KSF", "OUD_SABA/OUD00001.KSF", "OUD_SABA/OUD00002.KSF"])
        about = chunks(files["OUD_SABA.KMP"], "big")
        rows = [struct.unpack(">BBbbBb12s", about["RLP1"][at:at + 18]) for at in range(0, len(about["RLP1"]), 18)]
        self.assertEqual((about["MSP1"], rows), (b"Oud Saba        \x03\x01", [(44, 44, 0, 0, 64, 0, b"OUD00000.KSF"), (57, 62, -10, 0, 64, 0, b"OUD00001.KSF"), (69, 80, 0, 0, 64, 0, b"OUD00002.KSF")]))
        loud = []
        for number, cents in ((1, 5700), (2, 6900)):
            sound = chunks(files[f"OUD_SABA/OUD0000{number}.KSF"], "big")["SMD1"]
            rate, _, sides, bits, frames = struct.unpack(">IHBBI", sound[:12])
            samples = array.array("h", sound[12:])
            samples.byteswap()
            self.assertEqual((rate, sides, bits, frames, len(samples)), (44100, 1, 16, 44100, 44100))
            self.assertAlmostEqual(pitch(samples[2000:30000], rate), cents, delta=1)
            loud.append(max(samples))
        self.assertAlmostEqual(loud[1] / loud[0], 0.501, delta=0.01)
        # In stereo there are two of them, and a Pa5X knows them by other ends than the ones before it.
        self.assertEqual([sorted(name for name in unzip(file(oud, stereo="true", model=model, **{"as": "kmp"})) if name.endswith(".KMP")) for model in ("pa4x", "pa5x")], [["OUD_SA-L.KMP", "OUD_SA-R.KMP"], ["OUD_SA_L.KMP", "OUD_SA_R.KMP"]])

        font = file(oud, **{"as": "sf2"})
        self.assertEqual((font[:4], int.from_bytes(font[4:8], "little"), font[8:12]), (b"RIFF", len(font) - 8, b"sfbk"))
        self.assertIn(b"Oud Saba\0", font)

        files = unzip(file(kit, name="Darbuka", **{"as": "wav"}))
        self.assertEqual(sorted(files), ["Darbuka/036 C2 dom.wav", "Darbuka/KEYS.txt"])
        with wave.open(io.BytesIO(files["Darbuka/036 C2 dom.wav"])) as sound:
            self.assertEqual((sound.getnchannels(), sound.getsampwidth(), sound.getframerate(), sound.getnframes()), (1, 2, 44100, 22050))
        self.assertEqual(marks(files["Darbuka/036 C2 dom.wav"]), (3600, None))
        self.assertIn("36 C2", files["Darbuka/KEYS.txt"].decode())

        # One sound, as it was shaped. A Pa80 takes 288,000 frames of it, and its end is quiet there.
        long = self.add("נאי", 440, 7.0)
        one = lambda model: client.post(f"sample/{long}", {"do": "korg", "shape": {"start": 0, "end": 308700, "pitch": 6900}, "name": "Nay", "model": model})
        for model, frames in (("pa4x", 308700), ("pa80", 288000)):
            with wave.open(io.BytesIO(one(model))) as sound:
                self.assertEqual((sound.getsampwidth(), sound.getframerate(), sound.getnframes()), (2, 44100, frames), model)
        self.assertEqual(marks(one("pa80")), (6900, None))

        def refused(code, ask):
            with self.assertRaises(Refused) as found:
                ask()
            self.assertEqual(found.exception.code, code)
        for name in ("", "עוד", " x", "../x", "a/b", "12345678901234567"):
            refused("bad_korg_name", lambda name=name: file(oud, name=name, **{"as": "kmp"}))
        refused("bad_request", lambda: file(oud, model="dx7", **{"as": "kmp"}))
        refused("not_found", lambda: file({"id": "0123456789ab"}, **{"as": "kmp"}))
        empty = self.keep("ריק", [{"sound": "0123456789ab"}])
        self.assertEqual(client.get(f"instruments/{empty['id']}")["missing"], 1)
        refused("no_sounds", lambda: file(empty, **{"as": "sf2"}))
        # Nothing of all this stays on the disk, and everybody can see who took what.
        self.assertEqual(list((self.studio.data / "incoming").iterdir()), [])
        self.assertEqual([row["more"] for row in client.get("activity")["activity"] if row["what"] == "downloaded"][-1], "Oud Saba.zip")


def tone24(hertz, seconds):
    """The same as tone() at the rate of the songs, as the studio writes it."""
    with wave.open(io.BytesIO(tone(hertz, seconds, rate=RATE))) as file:
        samples = array.array("h", file.readframes(file.getnframes()))
    data = io.BytesIO()
    with wave.open(data, "wb") as file:
        file.setparams((1, 3, RATE, 0, "NONE", None))
        file.writeframes(b"".join((sample * 256).to_bytes(3, "little", signed=True) for sample in samples))
    return data.getvalue()


if __name__ == "__main__":
    unittest.main()
