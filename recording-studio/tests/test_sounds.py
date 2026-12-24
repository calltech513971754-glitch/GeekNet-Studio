"""Sounds of the library that people shape: samples with a round. Standard library only, like test_whole.py."""

import array
import io
import json
import math
import struct
import sys
import unittest
import wave
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from client import Refused
from test_whole import RATE, Studio, left_side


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


def pitch(samples, rate):
    """In cents, by the time between the first and the last way up through zero."""
    ways = [index + samples[index] / (samples[index] - samples[index + 1]) for index in range(len(samples) - 1) if samples[index] < 0 <= samples[index + 1]]
    return 6900 + 1200 * math.log2((len(ways) - 1) * rate / (ways[-1] - ways[0]) / 440)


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
