"""A sound card at a Mac that comes while the studio runs, goes while it records, and comes again. It is made of software:
macOS puts the computer's own card into another one, which every program sees. On Linux tests/soundcard.py does this
with the drivers of the kernel."""

import ctypes
import plistlib
import sys
import time
import unittest

from test_whole import RATE, Studio, codes


class Later:
    """The card that is plugged in and pulled out."""

    UID = "geeknet.test.later"
    ID = f"coreaudio:{UID}"

    def __init__(self, inside):
        self.audio, core = (ctypes.CDLL(f"/System/Library/Frameworks/{name}.framework/{name}") for name in ("CoreAudio", "CoreFoundation"))
        core.CFDataCreate.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_long]
        core.CFPropertyListCreateWithData.argtypes = [ctypes.c_void_p, ctypes.c_void_p, ctypes.c_ulong, ctypes.c_void_p, ctypes.c_void_p]
        core.CFDataCreate.restype = core.CFPropertyListCreateWithData.restype = ctypes.c_void_p
        about = plistlib.dumps({"uid": self.UID, "name": "A card that comes later", "private": 0, "subdevices": [{"uid": inside}], "master": inside})
        self.about = ctypes.c_void_p(core.CFPropertyListCreateWithData(None, core.CFDataCreate(None, about, len(about)), 0, None, None))
        self.device = ctypes.c_uint32()

    def put_in(self):
        error = self.audio.AudioHardwareCreateAggregateDevice(self.about, ctypes.byref(self.device))
        assert not error, f"macOS made no card: {error}"

    def pull_out(self):
        if self.device.value:
            self.audio.AudioHardwareDestroyAggregateDevice(self.device)
        self.device.value = 0


@unittest.skipUnless(sys.platform == "darwin", "on Linux tests/soundcard.py does this")
class Cards(unittest.TestCase):
    def test_a_card_that_comes_later_and_goes_while_it_records(self):
        studio = Studio(18522, faster=1)
        self.addCleanup(studio.end)
        client = studio.administrator()
        later = Later(next(card["id"] for card in client.whole()["cards"] if card["first_output"]).removeprefix("coreaudio:"))
        self.addCleanup(later.pull_out)
        there = lambda state: later.ID in [card["id"] for card in state["whole"]["cards"]]
        opened = lambda state: (state["whole"]["card"] or {}).get("output") == later.ID
        later.put_in()
        client.until(there, 10, "the card that was plugged in")
        client.do("card", input=None, output=later.ID, buffer=512)
        client.until(opened, 10, "the card that was chosen")

        # The studio's own keys are recorded, so that macOS asks nobody for the microphone.
        client.do("create", name="a card that goes", client="", rate=RATE, tempo=120, beats=4)
        client.do("add_track", name="keys")
        client.do("track", track=1, name="keys", inputs=[100, 101], armed=True, monitor=False)
        client.until(lambda state: opened(state) and state["whole"]["card"]["rate"] == RATE, 10, "the card at the rate of the song")
        client.do("record", **{"from": 0})
        place = client.until(lambda state: state["now"].get("recording") and state["now"].get("position", 0) > RATE * 2 and state["now"]["position"], 20, "two seconds")
        later.pull_out()
        client.until(lambda state: not state["whole"]["card"] and "card_lost" in codes(client), 20, "the loss of the card")
        client.until(lambda state: client.project()["tracks"][0]["takes"], 20, "the take")
        take = client.project()["tracks"][0]["takes"][-1]
        self.assertGreater(take["at"] + take["length"], place - RATE // 5)
        client.until(lambda state: not there(state), 20, "a list without it")

        later.put_in()
        client.until(lambda state: there(state) and opened(state), 30, "the card again")
        client.do("play", **{"from": 0})
        client.until(lambda state: state["now"]["position"] > RATE, 20, "music again")
        client.do("stop")
        time.sleep(4)
        version = client.state()["version"]
        time.sleep(4)
        self.assertEqual(client.state()["version"], version, "it rests while no card comes or goes")


if __name__ == "__main__":
    unittest.main()
