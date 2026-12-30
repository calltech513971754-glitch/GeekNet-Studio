"""A sound card at a Mac that comes while the studio runs, goes while it records, and comes again, and one that another
program sets to another rate. The first is made of software: macOS puts the computer's own card into another one, which
every program sees. On Linux tests/soundcard.py does this with the drivers of the kernel."""

import ctypes
import plistlib
import sys
import time
import unittest

from test_whole import PASSWORD, RATE, Studio, codes


def system(*names):
    return [ctypes.CDLL(f"/System/Library/Frameworks/{name}.framework/{name}") for name in names]


def number(four):
    """Core Audio's names for what a card can tell are numbers of four letters."""
    return int.from_bytes(four, "big")


class Another:
    """Another program on this Mac, which works with a card at the rate that it likes."""

    def __init__(self, uid):
        self.audio, core = system("CoreAudio", "CoreFoundation")
        core.CFStringCreateWithCString.restype = ctypes.c_void_p
        uid, self.device, size = ctypes.c_void_p(core.CFStringCreateWithCString(None, uid.encode(), 0x08000100)), ctypes.c_uint32(), ctypes.c_uint32(4)
        self.does("Get", 1, b"uidd", ctypes.sizeof(uid), ctypes.byref(uid), ctypes.byref(size), ctypes.byref(self.device))
        assert self.device.value, "the card is there"

    def does(self, what, card, name, *more):
        where = (ctypes.c_uint32 * 3)(number(name), number(b"glob"), 0)
        error = getattr(self.audio, f"AudioObject{what}PropertyData")(card, where, *more)
        assert not error, f"{what} {name}: {error}"

    def rate(self, wanted=None):
        rate, size = ctypes.c_double(wanted or 0), ctypes.c_uint32(8)
        if wanted:
            self.does("Set", self.device, b"nsrt", 0, None, size, ctypes.byref(rate))
        else:
            self.does("Get", self.device, b"nsrt", 0, None, ctypes.byref(size), ctypes.byref(rate))
        return rate.value


class Later:
    """The card that is plugged in and pulled out."""

    UID = "geeknet.test.later"
    ID = f"coreaudio:{UID}"

    def __init__(self, inside):
        self.audio, core = system("CoreAudio", "CoreFoundation")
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
        client.until(lambda state: state["now"].get("position", 0) > RATE, 20, "music again")
        client.do("stop")
        time.sleep(4)
        version = client.state()["version"]
        time.sleep(4)
        self.assertEqual(client.state()["version"], version, "it rests while no card comes or goes")

    def test_a_loudspeaker_that_goes_with_its_screen_is_not_missed(self):
        """A screen takes its loudspeaker along when it sleeps. When nobody has chosen a card and nothing plays, the studio
        goes on with the next one and says nothing."""
        studio = Studio(18524, faster=1)
        self.addCleanup(studio.end)
        client = studio.client
        client.set_up(studio.code, "admin", PASSWORD)
        client.until(lambda state: state["whole"]["cards"], 20, "the list of cards")
        inside = next(card["id"] for card in client.whole()["cards"] if card["first_output"])
        screen = Later(inside.removeprefix("coreaudio:"))
        self.addCleanup(screen.pull_out)
        opened = lambda card: lambda state: (state["whole"]["card"] or {}).get("output") == card
        client.until(opened(inside), 10, "the computer's own card")
        somebody = Another(inside.removeprefix("coreaudio:"))
        screen.put_in()
        somebody.does("Set", 1, b"dOut", 0, None, ctypes.c_uint32(4), ctypes.byref(screen.device))
        client.until(opened(screen.ID), 20, "the one that the computer uses now")
        time.sleep(3)
        screen.pull_out()
        client.until(opened(inside), 20, "the computer's own card again")
        time.sleep(3)
        self.assertEqual([code for code in codes(client) if "card" in code or code == "refused"], [])

    def test_another_program_changes_the_rate_of_the_card(self):
        studio = Studio(18523, faster=1)
        self.addCleanup(studio.end)
        client = studio.administrator()
        # The computer's own one, if it knows both rates. In a virtual Mac with Apple silicon it does not.
        able = [card for card in client.whole()["cards"] if card["id"] != "test" and card["outputs"] and {44100, RATE} <= set(card["rates"])]
        card = max(able, key=lambda card: card["first_output"])["id"]
        another = Another(card.removeprefix("coreaudio:"))
        at = lambda rate: lambda state: (state["whole"]["card"] or {}).get("output") == card and state["whole"]["card"]["rate"] == rate

        # The rate of the song is the studio's own to set, and nobody is told that a card was lost.
        another.rate(44100)
        client.do("card", input=None, output=card, buffer=512)
        for number, rate in enumerate([48000, 44100] * 3):
            client.do("create", name=f"song {number}", client="", rate=rate, tempo=120, beats=4)
            client.until(at(rate), 10, f"the card at {rate}")
            time.sleep(1.5)
            self.assertEqual(another.rate(), rate)
        self.assertEqual([code for code in codes(client) if code.startswith("card")], [])

        client.do("create", name="another program", client="", rate=RATE, tempo=120, beats=4)
        client.do("add_track", name="keys")
        client.do("track", track=1, name="keys", inputs=[100, 101], armed=True, monitor=False)
        client.until(at(RATE), 10, "the card at the rate of the song")
        client.do("record", **{"from": 0})
        place = client.until(lambda state: state["now"].get("recording") and state["now"].get("position", 0) > RATE * 2 and state["now"]["position"], 20, "two seconds")
        another.rate(44100)
        client.until(lambda state: "card_changed" in codes(client), 10, "that the rate is another one")
        self.assertNotIn("card_lost", codes(client))
        client.until(lambda state: client.project()["tracks"][0]["takes"], 20, "the take")
        take = client.project()["tracks"][0]["takes"][-1]
        self.assertGreater(take["at"] + take["length"], place - RATE // 5)
        client.until(at(RATE), 10, "the card at the rate of the song again")
        self.assertEqual(another.rate(), RATE)
        client.do("play", **{"from": 0})
        place = client.until(lambda state: state["now"].get("position", 0) > RATE and state["now"]["position"], 20, "music again")

        # Another rate for a moment only: the music goes on, or the studio says what stopped it.
        known = codes(client).count("card_changed")
        another.rate(44100)
        another.rate(RATE)
        client.until(lambda state: codes(client).count("card_changed") > known or state["now"].get("position", 0) > place + 2 * RATE, 20, "that it goes on")
        client.until(at(RATE), 10, "the card at the rate of the song")
        self.assertNotIn("card_lost", codes(client))
        client.do("stop")


if __name__ == "__main__":
    unittest.main()
