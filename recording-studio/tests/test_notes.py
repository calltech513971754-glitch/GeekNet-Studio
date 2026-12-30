"""What is played on the keys while they are recorded is kept as notes too. People change them one by one, and the studio
plays them again. Standard library only, like test_whole.py. The notes of a KORG are in test_midi.py."""

import io
import json
import math
import sys
import time
import unittest
import wave
from pathlib import Path
from urllib.parse import quote, urlencode

sys.path.insert(0, str(Path(__file__).parent))
import computer
from client import Client, Refused
from test_sounds import share
from test_whole import FASTER, PASSWORD, RATE, Studio, left_side, patient

TEMPO, STEPS = 96, 960      # so many steps has a beat
BAR = RATE * 60 * 4 // TEMPO
STEP = RATE * 60 / TEMPO / STEPS
QUARTER = [0, 0, 0, 0, -50, 0, 0, 0, 0, 0, 0, 0]        # the E of a bayati on D
MELODY = [(62, 0.9, 1.0), (64, 0.5, 1.0), (69, 0.7, 1.4)]       # key, strength, seconds


def height(key):
    """Of a key that is tuned like QUARTER."""
    return 440 * 2 ** ((key + QUARTER[key % 12] / 100 - 69) / 12)


class Notes(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.studio = Studio(18520)
        cls.client = cls.studio.administrator()

    @classmethod
    def tearDownClass(cls):
        cls.studio.end()

    def song(self, **desk):
        """A new song with a track for the keys, an oud on them, and somebody who plays."""
        self.id = self.client.do("create", name="מנגינה", client="אמל", rate=RATE, tempo=TEMPO, beats=4)["id"]
        self.client.do("add_track", name="עוד")
        self.client.do("track", track=self.track()["id"], name="עוד", inputs=[100, 101], armed=True, monitor=False)
        self.client.do("keys", keys={**self.client.whole()["keys"], "sound": 0, "own": None, "split": None, "transpose": 0, "tuning": QUARTER})
        self.client.do("desk", desk={**self.client.whole()["desk"], "around": None, "looped": False, "count_in": 0, "click": False, **desk})
        self.client.until(lambda state: (state["whole"]["card"] or {}).get("rate") == RATE, 10, "the card")

    def track(self, index=0):
        return self.client.project()["tracks"][index]

    def begin(self, at=BAR):
        self.client.do("record", **{"from": at})
        self.client.until(lambda state: state["now"].get("recording") and state["now"]["position"] > at, 30, "recording")

    def plays(self, *keys, faster=FASTER):
        line = self.client.live()
        for key, strength, long in keys:
            line.say({"play": "on", "key": key, "strength": strength})
            time.sleep(long * 0.8 / faster)
            line.say({"play": "off", "key": key})
            time.sleep(long * 0.2 / faster)
        line.close()

    def stops(self):
        self.client.do("stop")
        self.client.until(lambda state: not state["recording"], 15, "the end of the recording")
        return self.track()["takes"][-1]

    def ask(self, take, what="open", client=None, track=None, clip=None, begin=None, **more):
        where = {"track": track or self.track()["id"], "take": take, "clip": clip, "begin": begin}
        query = urlencode({name: value for name, value in where.items() if value is not None})
        return (client or self.client).ask("POST", f"/api/notes?{query}", json.dumps({"do": what, **more}))

    def mix(self):
        self.client.do("export", stems=False, format="wav", peak=None)
        done = self.client.until(lambda state: state["exports"] and state["exports"][-1]["state"] != "working" and state["exports"][-1], 60, "the export")
        return left_side(self.client.ask("GET", f"/api/exports/{quote(done['files'][0])}"))[0]

    def refused(self, code, ask):
        with self.assertRaises(Refused) as refused:
            ask()
        self.assertEqual(refused.exception.code, code)

    @patient
    def test_they_stand_beside_the_sound_and_are_changed_one_by_one(self):
        self.song()
        self.begin()
        self.plays(*MELODY)
        first = self.stops()
        recording = self.studio.data / "projects" / self.id / "audio" / first["file"]
        recorded, heard = recording.read_bytes(), self.mix()
        opened = self.ask(first["id"])
        score, begin = opened["score"], opened["begin"]
        part = score["parts"][0]
        self.assertTrue(first["notes"])
        self.assertEqual((opened["first"], begin, score["tempo"], score["division"], part["meter"], part["rest"]), (1, BAR, TEMPO, STEPS, [4, 4], []))
        self.assertEqual([(at, voice["sound"], voice.get("own"), voice["tuning"]) for at, voice in opened["voices"]], [(0, "oud", None, QUARTER)])
        self.assertEqual([(channel, key, strength) for _, channel, key, strength, _ in part["notes"]], [(1, key, round(strength ** (1 / 1.3) * 127)) for key, strength, _ in MELODY])

        def place(at):
            return BAR + round(at * STEP)

        def tones(samples):
            """What is heard under every note of the recording: the strongest quarter tone."""
            found = []
            for at, *_ in part["notes"]:
                tone = samples[place(at) + 2400:place(at) + 2400 + RATE // 2]
                found.append(max(range(118, 144), key=lambda quarter: share(tone, RATE, 440 * 2 ** ((quarter / 2 - 69) / 12))) / 2)
            return found

        def loudness(samples):
            return [math.sqrt(sum(sample * sample for sample in samples[at:at + 2400]) / 2400) for at in range(BAR, BAR + 3 * RATE, 2400)]

        sounds = next(at for at, sample in enumerate(heard) if abs(sample) > 0.005)
        self.assertAlmostEqual(sounds, place(part["notes"][0][0]), delta=96)        # two thousandths of a second
        self.assertEqual(tones(heard), [62, 63.5, 69])

        # Played again as they are: another take, which sounds the same.
        again = self.ask(first["id"], "play", begin=begin, score=score, now=False)["take"]
        self.assertEqual([(take["id"], take.get("played"), take.get("notes"), take["at"], take["length"]) for take in self.track()["takes"]],
                         [(first["id"], None, True, first["at"], first["length"]), (again, first["id"], True, first["at"], first["length"])])
        self.assertEqual({clip["take"] for clip in self.track()["clips"]}, {again})
        same = self.mix()
        self.assertEqual(tones(same), [62, 63.5, 69])
        for was, now in zip(loudness(heard), loudness(same)):
            self.assertAlmostEqual(was, now, delta=0.004 + was * 0.12)

        # The second note goes up to the G and is stronger, and the third one is gone.
        at, channel, _, _, long = part["notes"][1]
        changed = {**score, "parts": [{**part, "notes": [part["notes"][0], [at, channel, 67, 120, long]]}]}
        made = self.ask(again, "play", begin=begin, score=changed, now=False)["take"]
        self.assertEqual([(take["id"], take.get("played")) for take in self.track()["takes"]], [(first["id"], None), (made, first["id"])])
        other = self.mix()
        self.assertEqual(tones(other)[:2], [62, 67])
        quiet = place(part["notes"][2][0]) + RATE // 2
        self.assertLess(max(map(abs, other[quiet:quiet + RATE // 4])), 0.3 * max(map(abs, heard[quiet:quiet + RATE // 4])))
        self.assertEqual(self.ask(made)["score"]["parts"][0]["notes"], changed["parts"][0]["notes"])
        self.assertEqual(self.ask(first["id"])["score"], score, "the notes of the recording stay")

        # One step back, and with the sound that the keys have now.
        self.client.do("undo")
        self.assertEqual({clip["take"] for clip in self.track()["clips"]}, {again})
        self.client.do("keys", keys={**self.client.whole()["keys"], "sound": 1, "tuning": [0] * 12})
        now = self.ask(first["id"], "play", begin=begin, score=score, now=True)["take"]
        voice = self.ask(now)["voices"][0][1]
        self.assertEqual((voice["sound"] == "oud", voice["tuning"], tones(self.mix())), (False, [0] * 12, [62, 64, 69]))
        self.assertEqual(recording.read_bytes(), recorded, "the recording stays")

        # Another recording is heard in its place. The notes of the first one are put into the song all the same.
        self.begin()
        self.plays((60, 0.8, 1.0))
        self.client.until(lambda state: state["now"]["position"] > first["at"] + first["length"] + RATE, 30, "as long as the first one")
        self.stops()
        self.assertNotIn(now, {clip["take"] for clip in self.track()["clips"]})
        chosen = self.ask(first["id"], "play", begin=begin, score=score, now=False)["take"]
        clip = self.track()["clips"][0]
        self.assertEqual((clip["take"], clip["at"], clip["length"]), (chosen, first["at"], first["length"]))
        self.assertEqual(tones(self.mix()), [62, 63.5, 69])

        # What is heard on the page before it is in the song: one bar, from the second one of the take on.
        bar = 4 * STEPS
        cut = {**part, "long": bar, "notes": [[at - bar, *more[:3], min(more[3], 2 * bar - at)] for at, *more in part["notes"] if bar <= at < 2 * bar], "rest": []}
        for silent, sounds in ((0, True), (1, False)):
            with wave.open(io.BytesIO(self.ask(first["id"], "hear", begin=begin, score={**score, "parts": [cut]}, first=bar, silent=silent, now=False))) as file:
                self.assertGreaterEqual(file.getnframes(), BAR)
                self.assertEqual(any(file.readframes(file.getnframes())), sounds and bool(cut["notes"]))

        # What nobody hears any more is gone when the song is opened again, and the recording never is.
        self.client.do("shut")
        self.client.do("open", id=self.id)
        left = {path.name for path in recording.parent.iterdir()}
        takes = {take["file"] for take in self.track()["takes"]}
        self.assertEqual(left, takes | {Path(file).with_suffix(".mid").name for file in takes})
        self.assertIn(first["file"], left)

    def test_as_a_file_for_another_program(self):
        self.song()
        self.begin()
        self.plays(*MELODY)
        take = self.stops()
        opened = self.ask(take["id"])
        score = opened["score"]
        data = self.ask(take["id"], "file", begin=opened["begin"], score=score, name="מנגינה · עוד")
        self.assertTrue(data.startswith(b"MThd"))
        self.assertIn(("downloaded", "מנגינה · עוד.mid"), [(row["what"], row["more"]) for row in self.client.get("activity")["activity"]])
        back = self.client.post("rhythm", {"do": "open", "data": list(data)})
        self.assertEqual((back["division"], back["tempo"]), (STEPS, TEMPO))
        self.assertEqual(back["parts"][0]["notes"], score["parts"][0]["notes"])
        # The sound is told with a number of General MIDI. What another program changed is played here again.
        self.assertEqual([data for _, data in back["parts"][0]["rest"]], [[0xC0, 24]])
        louder = [[at, channel, key, 127, long] for at, channel, key, _, long in back["parts"][0]["notes"]]
        made = self.ask(take["id"], "play", begin=opened["begin"], score={**score, "parts": [{**score["parts"][0], "notes": louder}]}, now=False)["take"]
        self.assertEqual({note[3] for note in self.ask(made)["score"]["parts"][0]["notes"]}, {127})

    @patient
    def test_every_round_of_a_loop_has_its_own(self):
        self.song(around=[0, 2 * BAR], looped=True)
        self.begin(0)
        rounds = (60, 65, 67)
        for key in rounds:
            self.plays((key, 0.8, 1.0))
            place = self.client.state()["now"]["position"]
            self.client.until(lambda state, place=place: state["now"]["position"] < place, 30, "the next round")
        self.stops()
        takes = self.track()["takes"]
        self.assertGreaterEqual(len(takes), 3)
        for take, key in zip(takes, rounds):
            opened = self.ask(take["id"])
            self.assertEqual(([note[2] for note in opened["score"]["parts"][0]["notes"]], opened["begin"]), ([key], 0))

    def test_the_song_changes_under_them(self):
        """Somebody edits the notes, and somebody else moves the recording and sets another tempo. What was written stays where
        it was in the recording."""
        self.song()
        self.begin()
        self.plays(*MELODY)
        first = self.stops()
        before = self.ask(first["id"])
        clip = self.track()["clips"][0]
        self.client.do("move_clip", track=self.track()["id"], clip=clip["id"], to=self.track()["id"], at=clip["at"] + BAR + BAR // 4)
        moved = self.ask(first["id"])
        self.assertEqual((moved["first"], moved["begin"]), (2, BAR * 2 + BAR // 4))
        self.assertEqual([note[0] - STEPS for note in moved["score"]["parts"][0]["notes"]], [note[0] for note in before["score"]["parts"][0]["notes"]])
        self.client.do("tempo", tempo=140, beats=3)
        made = self.ask(first["id"], "play", begin=before["begin"], score=before["score"], now=False)["take"]
        self.client.do("tempo", tempo=TEMPO, beats=4)
        self.assertEqual(self.ask(made)["score"]["parts"][0]["notes"], moved["score"]["parts"][0]["notes"])
        # A take that is heard twice has its bars from the clip that somebody chose.
        self.client.do("split", track=self.track()["id"], at=self.track()["clips"][0]["at"] + BAR // 2)
        second = self.track()["clips"][1]
        self.client.do("move_clip", track=self.track()["id"], clip=second["id"], to=self.track()["id"], at=second["at"] + BAR)
        self.assertEqual([self.ask(made, clip=clip["id"])["begin"] for clip in self.track()["clips"]], [BAR * 2 + BAR // 4, BAR * 3 + BAR // 4])

    def test_they_go_along_in_the_file_of_a_project(self):
        self.song()
        self.begin()
        self.plays(*MELODY)
        first = self.stops()
        opened = self.ask(first["id"])
        self.ask(first["id"], "play", begin=opened["begin"], score=opened["score"], now=False)
        before = {take["id"]: self.ask(take["id"]) for take in self.track()["takes"]}
        made = self.client.post("pack", {"do": "make", "project": self.id, "password": PASSWORD, "day": "2026-12-25"})
        data = self.client.send("GET", f"/api/pack/{made['file']}")[2]
        self.client.do("discard", id=self.id)
        back = self.client.post("pack", {"do": "open", "file": self.client.upload("unpack", data)["file"], "password": PASSWORD})
        self.client.do("open", id=back["id"])
        self.assertEqual(len(before), 2)
        self.assertEqual({take["id"]: self.ask(take["id"]) for take in self.track()["takes"]}, before)

    def test_what_cannot_be_is_refused(self):
        self.song()
        self.client.do("add_track", name="קול")
        voice = self.track(1)["id"]
        self.client.do("track", track=voice, name="קול", inputs=[0], armed=True, monitor=False)
        self.begin()
        self.plays((62, 0.8, 0.5))
        self.stops()
        take, sung = (self.track(index)["takes"][0]["id"] for index in (0, 1))
        self.assertNotIn("notes", self.track(1)["takes"][0])
        opened = self.ask(take)
        score, begin = opened["score"], opened["begin"]
        self.refused("no_played", lambda: self.ask(sung, track=voice))
        self.refused("not_found", lambda: self.ask(take + 1000))
        part = score["parts"][0]
        for wrong in ({**score, "parts": []}, {**score, "parts": [part, part]}, {**score, "division": 480}, {**score, "tempo": 0}, {**score, "parts": [{**part, "notes": [[part["long"], 1, 60, 90, 1]]}]}, {**score, "parts": [{**part, "notes": [[0, 17, 60, 90, 1]]}]}):
            self.refused("bad_request", lambda wrong=wrong: self.ask(take, "play", begin=begin, score=wrong, now=False))
        self.refused("bad_request", lambda: self.ask(take, "play", begin=1 << 41, score=score, now=False))
        self.client.post("users", {"do": "add", "name": "musician", "password": PASSWORD, "role": "musician"})
        self.client.post("users", {"do": "add", "name": "preview", "password": PASSWORD, "role": "preview"})
        musician, preview = (Client(self.client.address).sign_in(name, PASSWORD) for name in ("musician", "preview"))
        for what, more in (("open", {}), ("hear", {"score": score, "first": 0, "silent": 0, "now": False}), ("file", {"score": score, "name": "x"}), ("play", {"score": score, "now": False})):
            self.refused("not_allowed", lambda what=what, more=more: self.ask(take, what, client=preview, track=self.track()["id"], **more))
            if what == "play":
                self.refused("not_allowed", lambda more=more: self.ask(take, "play", client=musician, track=self.track()["id"], **more))
            else:
                self.assertTrue(self.ask(take, what, client=musician, track=self.track()["id"], **more))
        self.begin()
        self.refused("recording", lambda: self.ask(take, "play", begin=begin, score=score, now=False))
        self.stops()

    def test_the_engine_falls_while_somebody_plays(self):
        """What was played is written down all the time, and not only at the end."""
        studio = Studio(18525, faster=1)
        self.addCleanup(studio.end)
        shared, self.client = self.client, studio.administrator()
        self.addCleanup(setattr, self, "client", shared)
        self.song()
        self.begin(0)
        self.plays(*MELODY, faster=1)
        time.sleep(1.2)
        computer.fall(studio.engine())
        self.client.until(lambda state: "recovered" in [note["code"] for note in state["whole"]["notes"]], 10, "the recording")
        take = self.track()["takes"][0]
        self.assertTrue(take["notes"])
        self.assertEqual([note[2] for note in self.ask(take["id"])["score"]["parts"][0]["notes"]], [key for key, _, _ in MELODY])


if __name__ == "__main__":
    unittest.main(verbosity=2)
