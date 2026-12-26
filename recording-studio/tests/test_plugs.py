"""Plug-ins of other makers, from the installed file to the finished song. The one that is used here belongs to the
tests: it changes its delay, falls and hangs whenever it is told to. `cargo test` builds it from examples/testplug.rs."""

import json
import os
import shutil
import signal
import subprocess
import sys
import time
import unittest
from pathlib import Path

from client import Refused
from test_whole import FASTER, HERE, RATE, Studio, codes, left_side, sound

GAIN, DELAY, TROUBLE = 0, 1, 2
CODE = "geeknet.test.gain"


def test_plug():
    """The file that cargo built last, or the one that TEST_PLUG names."""
    name = {"darwin": "libtestplug.dylib", "win32": "testplug.dll"}.get(sys.platform, "libtestplug.so")
    found = [Path(os.environ["TEST_PLUG"])] if "TEST_PLUG" in os.environ else list((HERE / "target").glob(f"**/examples/{name}"))
    if not found:
        raise AssertionError("cargo build --example testplug has to run first")
    return max(found, key=lambda path: path.stat().st_mtime)


def install(folder, name="test"):
    """Puts it where plug-ins are, as an installer would."""
    if sys.platform == "darwin":
        inside = folder / f"{name}.clap" / "Contents"
        (inside / "MacOS").mkdir(parents=True)
        (inside / "Info.plist").write_text('<plist version="1.0"><dict><key>CFBundleExecutable</key><string>test</string><key>CFBundleIdentifier</key><string>geeknet.test</string><key>CFBundlePackageType</key><string>BNDL</string></dict></plist>')
        shutil.copy(test_plug(), inside / "MacOS" / "test")
    else:
        shutil.copy(test_plug(), folder / f"{name}.clap")


def remove(path):
    """As an uninstaller does it. For a moment Windows itself still looks at a program that fell, and at whatever is new, and
    nobody can remove it then."""
    end = time.monotonic() + 10
    while True:
        try:
            return shutil.rmtree(path) if path.is_dir() else path.unlink()
        except PermissionError:
            if time.monotonic() > end:
                raise
            time.sleep(0.2)


class Songs(unittest.TestCase):
    """What every test with plug-ins needs: a song, a plug-in in it with its knobs, and how loud it goes out."""

    @classmethod
    def tearDownClass(cls):
        cls.studio.end()

    def song(self, tracks=1):
        self.id = self.client.do("create", name="שיר עם תוספים", client="", rate=RATE, tempo=120, beats=4)["id"]
        for number in range(tracks):
            self.client.upload("import", sound(2, tone=0.2), name=f"ערוץ {number + 1}.wav")
        self.client.until(lambda state: (state["whole"]["card"] or {}).get("rate") == RATE, 10, "the card")

    def track(self, index=0):
        return self.client.project()["tracks"][index]

    def add(self, track=0, code=CODE, waits=True, kind="clap"):
        plug = self.client.do("add_plug", track=None if track is None else self.track(track)["id"], kind=kind, code=code)["id"]
        if waits:
            self.ready(plug)
        return plug

    def about(self, plug):
        return self.client.whole()["plugs"][str(plug)]

    def ready(self, plug):
        return self.client.until(lambda state: (now := state["whole"]["plugs"].get(str(plug))) and now["state"] == "ready" and now, 20, "the plug-in")

    def knobs(self, plug):
        return {knob["id"]: knob for knob in self.client.get(f"plugs/{plug}")["knobs"]}

    def turn(self, plug, knob, value):
        """Turns it, and waits until the project knows."""
        before = self.settings(plug)
        self.client.do("turn", plug=plug, knob=knob, value=value)
        return self.client.until(lambda _: (now := self.settings(plug)) != before and now, 10, "the settings")

    def settings(self, plug):
        project = self.client.project()
        chains = [track.get("plugs", []) for track in project["tracks"]] + [project.get("plugs", [])]
        return next(one.get("state") for chain in chains for one in chain if one["id"] == plug)

    def loud(self, rings=0, **more):
        """How loud the song goes out, and that it is as long as it was, except for a filter that rings after its end."""
        self.client.do("export", **{"stems": False, "format": "wav", "peak": None, **more})
        done = self.client.until(lambda state: state["exports"] and state["exports"][-1]["state"] != "working" and state["exports"][-1], 60, "the export")
        if done["error"]:
            return done
        from urllib.parse import quote
        samples = left_side(self.client.ask("GET", f"/api/exports/{quote(done['files'][0])}"))[0]
        self.assertTrue(2 * RATE <= len(samples) <= 2 * RATE + rings, len(samples))
        return max(samples[RATE // 2:RATE])

    def start_again(self):
        """After a moment without power."""
        time.sleep(1)
        self.studio.pull_the_plug()
        self.studio.start()
        self.studio.client = self.client.sign_in("admin", "a password for tests")
        self.client.do("open", id=self.id)


class Plugs(Songs):
    @classmethod
    def setUpClass(cls):
        cls.studio = Studio(18570)
        cls.client = cls.studio.administrator()
        install(cls.studio.plugs)
        (cls.studio.plugs / "text.clap").write_text("this is not a program")
        cls.client.do("look_for_plugs")
        cls.client.until(lambda state: state["whole"]["shelf"]["working"] == 3, 30, "the plug-ins")

    def test_what_is_installed_is_found(self):
        found = self.client.get("plugs")
        plugs = {plug["code"]: plug for plug in found["plugs"]}
        self.assertEqual(sorted(plugs), ["geeknet.test.falls", CODE, "geeknet.test.late", "geeknet.test.mono"])
        gain = plugs[CODE]
        self.assertEqual((gain["kind"], gain["maker"], gain["mono"], gain["delay"], gain["keeps"], gain["error"]), ("clap", "GeekNet tests", False, 0, True, None))
        self.assertTrue(plugs["geeknet.test.mono"]["mono"])
        # One that takes its process with it is known for it, and the ones after it were tried all the same.
        self.assertEqual((plugs["geeknet.test.falls"]["error"], [(os.path.basename(file["file"]), file["error"]) for file in found["files"]]), ("plug_falls", [("text.clap", "plug_not_loaded")]))
        # A file that was not there before is found when somebody asks, and is there after a new start.
        install(self.studio.plugs, "second")
        self.client.do("look_for_plugs")
        self.client.until(lambda state: state["looking"] is None and len(json.loads((self.studio.data / "plugs.json").read_text())["modules"]) == 3, 30, "the second file")
        self.assertEqual(len(self.client.get("plugs")["plugs"]), 5)      # the same ones once, and the bad one of each file
        remove(self.studio.plugs / "second.clap")
        self.client.do("look_for_plugs")
        self.client.until(lambda state: state["looking"] is None and len(self.client.get("plugs")["plugs"]) == 4, 30, "that it is gone")

    def test_its_settings_belong_to_the_song(self):
        self.song()
        whole = self.loud()
        plug = self.add()
        first = self.client.until(lambda _: self.settings(plug), 5, "how it is when it is new")
        self.assertEqual([self.knobs(plug)[knob]["name"] for knob in (GAIN, DELAY, TROUBLE)], ["Gain", "Delay", "Trouble"])
        self.assertAlmostEqual(self.loud(), whole, 4)
        quiet = self.turn(plug, GAIN, -12)
        self.assertEqual((self.knobs(plug)[GAIN]["value"], self.knobs(plug)[GAIN]["text"]), (-12, "-12.0 dB"))
        self.assertAlmostEqual(self.loud(), whole * 0.2512, 3)
        self.turn(plug, DELAY, 5000)     # it is made up for
        self.assertAlmostEqual(self.loud(), whole * 0.2512, 3)
        # One step back, and another one, and forward again.
        self.client.do("undo")
        self.assertEqual(self.settings(plug), quiet)
        self.client.do("undo")
        self.assertEqual(self.settings(plug), first)
        self.client.until(lambda _: self.knobs(plug)[GAIN]["value"] == 0, 5, "the knob as it was")
        self.client.do("redo")
        self.client.until(lambda _: self.knobs(plug)[GAIN]["value"] == -12, 5, "the knob after the step forward")
        # Off, it is not in the song. The project keeps all of it, also without power.
        self.client.do("plug_on", plug=plug, on=False)
        self.assertAlmostEqual(self.loud(), whole, 4)
        self.client.do("plug_on", plug=plug, on=True)
        # Only a quarter of it, in one step however far it was dragged, and never more than all.
        for wet in (0.8, 0.5, 0.25):
            self.client.do("plug_wet", plug=plug, wet=wet)
        self.assertAlmostEqual(self.loud(), whole * (0.75 + 0.2512 * 0.25), 3)
        for wet in (-0.1, 1.1):
            with self.assertRaises(Refused):
                self.client.do("plug_wet", plug=plug, wet=wet)
        self.client.do("undo")
        self.assertAlmostEqual(self.loud(), whole * 0.2512, 3)
        self.start_again()
        self.ready(plug)
        self.assertEqual((self.settings(plug), self.knobs(plug)[GAIN]["value"]), (quiet, -12))
        # What nothing uses any more is gone from the project's folder, and the rest is there.
        kept = {path.name for path in (self.studio.data / "projects" / self.id / "plugs").iterdir()}
        self.assertEqual(kept, {quiet})

    def test_a_knob_that_is_dragged_is_one_step(self):
        self.song()
        plug = self.add()
        first = self.client.until(lambda _: self.settings(plug), 5, "how it is when it is new")
        line = self.client.live()
        for value in range(1, 11):
            self.client.do("turn", plug=plug, knob=GAIN, value=-value)
        heard = next(said["turned"] for said in iter(line.hear, None) if said["turned"])      # the other pages follow
        line.close()
        self.assertEqual([(one["plug"], one["knob"], one["text"]) for one in heard], [(plug, GAIN, f"{heard[0]['value']:.1f} dB")])
        # Whatever is done next waits until the plug-in has said how it is now.
        self.client.do("undo")
        self.assertEqual(self.settings(plug), first)
        self.client.until(lambda _: self.knobs(plug)[GAIN]["value"] == 0, 5, "the knob as it was")
        self.client.do("redo")
        self.client.until(lambda _: self.knobs(plug)[GAIN]["value"] == -10, 5, "where it was left")

    def test_one_that_falls_does_not_stop_a_recording(self):
        self.song()
        plug = self.add()
        self.turn(plug, GAIN, -6)
        self.client.do("add_track", name="קול")
        voice = self.track(1)
        self.client.do("track", track=voice["id"], name=voice["name"], inputs=[1], armed=True, monitor=False)     # it counts
        self.client.do("desk", desk={**self.client.whole()["desk"], "count_in": 0, "click": False})
        before = len(codes(self.client))
        self.client.do("record", **{"from": 0})
        self.client.until(lambda state: state["now"].get("recording") and state["now"]["position"] > 0.2 * RATE, 20, "the recording")
        self.client.do("turn", plug=plug, knob=TROUBLE, value=1)
        self.client.until(lambda state: "plug_fell" in codes(self.client)[before:], 20, "the word about it")
        self.assertTrue(self.client.state()["recording"])
        self.ready(plug)
        time.sleep(0.5)
        self.client.do("stop")
        self.client.until(lambda state: not state["recording"], 15, "the end")
        take, = self.track(1)["takes"]
        self.assertGreater(take["length"], 0.6 * RATE)
        self.assertEqual(codes(self.client)[before:], ["plug_fell"])      # and nothing is missing in the recording
        self.assertEqual(self.knobs(plug)[GAIN]["value"], -6)             # it is back as it was before
        self.assertEqual(self.knobs(plug)[TROUBLE]["value"], 0)

    def test_an_order_and_several_tracks(self):
        self.song(tracks=2)
        whole = self.loud()
        one, two = self.add(0), self.add(1)
        third = self.add(0, "geeknet.test.mono")
        mix = self.add(None)
        self.turn(one, DELAY, 7000)
        self.turn(two, GAIN, -60)
        self.turn(mix, GAIN, -6)
        self.assertAlmostEqual(self.loud(), whole / 2 * 0.5012, 3)
        self.client.do("move_plug", plug=third, to=0)
        self.assertEqual([plug["id"] for plug in self.track(0)["plugs"]], [third, one])
        self.ready(one)
        self.client.do("remove_plug", plug=third)
        self.assertEqual([plug["id"] for plug in self.track(0)["plugs"]], [one])
        self.client.do("undo")
        self.ready(third)
        self.client.do("remove_track", track=self.track(1)["id"])
        self.client.until(lambda state: str(two) not in state["whole"]["plugs"], 5, "that the plug-in of the track is gone")
        for _ in range(6):
            self.add(0, waits=False)
        with self.assertRaises(Refused) as refused:
            self.add(0, waits=False)
        self.assertEqual(refused.exception.code, "too_many_plugs")

    def test_settings_under_a_name(self):
        self.song(tracks=2)
        one, two = self.add(0), self.add(1)
        self.turn(one, GAIN, -9)
        self.client.do("keep_plug_preset", plug=one, name="לחישה")
        preset, = self.client.whole()["plug_presets"]
        self.assertEqual((preset["name"], preset["code"]), ("לחישה", CODE))
        self.client.do("shut")
        self.song()       # another project knows it as well
        plug = self.add()
        self.client.do("use_plug_preset", plug=plug, preset=preset["id"])
        self.client.until(lambda _: self.knobs(plug)[GAIN]["value"] == -9, 5, "the settings of the preset")
        other = self.add(0, "geeknet.test.mono")
        with self.assertRaises(Refused):
            self.client.do("use_plug_preset", plug=other, preset=preset["id"])
        self.client.do("remove_plug_preset", preset=preset["id"])
        self.assertEqual((self.client.whole()["plug_presets"], list((self.studio.data / "plugs").iterdir())), ([], []))
        self.assertEqual(self.knobs(plug)[GAIN]["value"], -9)

    def test_a_song_comes_to_a_computer_without_it(self):
        self.song()
        plug = self.add()
        self.turn(plug, GAIN, -3)
        made = self.client.post("pack", {"do": "make", "project": self.id, "password": "a long password", "day": "2026-12-24"})
        data = self.client.ask("GET", f"/api/pack/{made['file']}")
        other = Studio(18571)
        self.addCleanup(other.end)
        client = other.administrator()
        ticket = client.upload("unpack", data)["file"]
        opened = client.post("pack", {"do": "open", "file": ticket, "password": "a long password"})
        client.do("open", id=opened["id"])
        about = client.until(lambda state: (now := state["whole"]["plugs"][str(plug)])["state"] == "failed" and now, 20, "the word that it is not there")
        self.assertEqual(about["error"], "plug_no_file")
        client.do("export", stems=False, format="wav", peak=None)
        done = client.until(lambda state: state["exports"] and state["exports"][-1]["state"] != "working" and state["exports"][-1], 30, "the end of the export")
        self.assertEqual((done["state"], done["error"], done["plug"], done["files"]), ("failed", "plug_failed", plug, []))
        # It is installed, and the song has it, with its settings.
        install(other.plugs)
        client.do("look_for_plugs")
        client.until(lambda state: state["whole"]["plugs"][str(plug)]["state"] == "ready", 30, "the plug-in")
        self.assertEqual({knob["id"]: knob["value"] for knob in client.get(f"plugs/{plug}")["knobs"]}[GAIN], -3)

    def test_a_song_with_an_audio_unit(self):
        """From a Mac. It opens anywhere, says what is missing, and forgets nothing."""
        self.song()
        plug = self.add()
        self.client.do("shut")
        file = self.studio.data / "projects" / self.id / "project.json"
        project = json.loads(file.read_text())
        project["tracks"][0]["plugs"][0].update(kind="au", code="aufx dely appl", name="AUDelay", maker="Apple")
        file.write_text(json.dumps(project))
        self.client.do("open", id=self.id)
        self.client.until(lambda state: state["whole"]["plugs"][str(plug)]["error"] == ("plug_no_file" if sys.platform == "darwin" else "plug_only_mac"), 20, "the word that it is not there")
        self.client.do("add_track", name="עוד")         # so that it is written again
        kept = json.loads(file.read_text())["tracks"][0]["plugs"][0]
        self.assertEqual((kept["kind"], kept["code"], kept["name"]), ("au", "aufx dely appl", "AUDelay"))

    def test_who_may_do_what(self):
        self.song()
        plug = self.add()
        musician = self.studio.person("musician")
        self.assertEqual(len(musician.get(f"plugs/{plug}")["knobs"]), 6)
        for ask in (lambda: musician.get("plugs"), lambda: musician.do("turn", plug=plug, knob=GAIN, value=-3), lambda: musician.do("remove_plug", plug=plug), lambda: musician.do("look_for_plugs")):
            with self.assertRaises(Refused) as refused:
                ask()
            self.assertEqual(refused.exception.status, 403)
        track = self.track()["id"]
        for wrong in ({"kind": "clap", "code": "geeknet.test.falls"}, {"kind": "clap", "code": "../../x"}, {"kind": "vst3", "code": CODE}, {"kind": "exe", "code": CODE}, {"kind": "clap", "code": CODE, "path": "/tmp/x.clap"}):
            with self.assertRaises(Refused):
                self.client.do("add_plug", track=track, **wrong)
        for wrong in ({"knob": GAIN, "value": 13}, {"knob": GAIN, "value": 1e300}, {"knob": 99, "value": 0}, {"knob": -1, "value": 0}, {"knob": GAIN, "value": None}):
            with self.assertRaises(Refused):
                self.client.do("turn", plug=plug, **wrong)
        with self.assertRaises(Refused):
            self.client.do("turn", plug=999, knob=GAIN, value=0)
        self.assertEqual(self.knobs(plug)[GAIN]["value"], 0)


@unittest.skipUnless(sys.platform == "darwin", "Audio Units belong to a Mac")
class AudioUnits(Songs):
    """The Mac's own kind, with those that come with macOS."""

    PORT, MORE = 18572, {}

    @classmethod
    def setUpClass(cls):
        cls.studio = Studio(cls.PORT, GEEKNET_PLUG_FOLDERS="/Components", **cls.MORE)      # it stands for all that macOS knows of
        cls.client = cls.studio.administrator()
        cls.client.until(lambda state: state["looking"] is None and state["whole"]["shelf"]["working"], 300, "the Audio Units")

    def test_those_of_apple_are_found_and_work(self):
        found = self.client.get("plugs")
        plugs = {plug["code"]: plug for plug in found["plugs"]}
        for plug in plugs.values():
            print(*(plug[name] for name in ("code", "name", "maker", "version", "does", "mono", "delay", "keeps", "error", "why")), sep=" | ")
        low = plugs["aufx lpas appl"]
        self.assertEqual([low[name] for name in ("kind", "name", "maker", "does", "mono", "delay", "keeps", "error")], ["au", "AULowpass", "Apple", ["equalizer"], False, 0, True, None])
        self.assertEqual([plug["name"] for plug in plugs.values() if plug["error"]], [])
        self.assertNotIn("aufx nsnd appl", plugs)       # it would offer the sound to the whole network
        self.assertEqual({folder["kind"] for folder in found["folders"]}, {"au"})

    def low_pass(self):
        """In a new song, with its knob, and how loud the song is without it."""
        self.song()
        whole = self.loud()
        plug = self.add(code="aufx lpas appl", kind="au")
        return whole, plug, next(knob for knob in self.knobs(plug).values() if knob["text"].endswith(" Hz"))

    def test_a_low_pass_takes_the_tone_away(self):
        whole, plug, knob = self.low_pass()
        first = self.client.until(lambda _: self.settings(plug), 10, "how it is when it is new")
        self.assertEqual((knob["least"], knob["most"]), (0, 1))
        self.turn(plug, knob["id"], 1)          # everything goes through
        self.assertAlmostEqual(self.loud(), whole, 2)
        low = self.turn(plug, knob["id"], 0)    # and nothing that anybody could hear
        self.assertLess(self.loud(rings=RATE // 10), whole / 100)
        self.client.do("undo")
        self.client.do("undo")
        self.assertEqual(self.settings(plug), first)
        self.client.until(lambda _: self.knobs(plug)[knob["id"]]["text"] == knob["text"], 10, "the knob as it was")
        self.client.do("redo")
        self.client.do("redo")
        self.start_again()
        self.ready(plug)
        self.assertEqual((self.settings(plug), self.knobs(plug)[knob["id"]]["value"]), (low, 0))
        self.assertLess(self.loud(rings=RATE // 10), whole / 100)


class AudioUnitsApart(AudioUnits):
    """The same as macOS runs those of version 3: in programs of their own, that can fall without the studio's."""

    PORT, MORE = 18573, {"GEEKNET_PLUGS_APART": "1"}

    def programs(self):
        return {int(number) for number in subprocess.run(["pgrep", "-f", "AUHostingService"], capture_output=True, text=True).stdout.split()}

    def test_one_that_falls_is_started_again(self):
        before = self.programs()
        whole, plug, knob = self.low_pass()
        self.turn(plug, knob["id"], 0)
        programs, said = self.programs() - before, len(codes(self.client))
        self.assertTrue(programs, "macOS started no program for it")
        for program in programs:
            os.kill(program, signal.SIGKILL)
        self.client.until(lambda state: "plug_fell" in codes(self.client)[said:], 20, "the word about it")
        self.ready(plug)
        self.assertEqual(self.knobs(plug)[knob["id"]]["value"], 0)
        self.assertLess(self.loud(rings=RATE // 10), whole / 100)


if __name__ == "__main__":
    unittest.main()
