"""The program with the sound system of a real Windows, and with a sound card that is only software. What goes to its
loudspeaker is heard again, because Windows lets a program listen there: a cable without a cable. It shows whether a
recording lies where it was sung. A card of software cannot be pulled out while it plays, so the sound service of Windows
is stopped, which takes every card away from every program.

    python -B tests/windows.py PROGRAM [CHECK ...]

half_an_hour is done only when it is named, because it takes that long."""

import ctypes
import json
import os
import subprocess
import sys
import time
import uuid

os.environ["PROGRAM"] = sys.argv[1]
import computer
from client import Refused
import soundcard
from soundcard import choose, length, near, places, song
from test_whole import PASSWORD, RATE, Studio, codes


def windows(command):
    done = subprocess.run(["powershell", "-NoProfile", "-Command", command], capture_output=True, text=True, timeout=60)
    assert done.returncode == 0, f"{command}: {done.stdout.strip()} {done.stderr.strip()[:600]}"


def measured(client):
    before = codes(client).count("measured")
    client.do("measure", input=0)
    client.until(lambda _: codes(client).count("measured") > before, 15, "the measurement")
    return [note["more"] for note in client.whole()["notes"] if note["code"] == "measured"][-1]


def records_in_place(client, card, rate):
    """After it was measured once, a recording lies where the music was heard, with a long and with a short buffer."""
    said = []
    for buffer in (1024, 256):
        choose(client, card, card, buffer)
        song(client, f"cable {buffer}", rate)
        found = measured(client)
        client.record(0, 4)
        lost = [code for code in codes(client) if code in ("samples_lost", "card_gaps")]
        said.append(f"buffer {buffer} at {rate}: measured {found}, {near(places(client, rate), 48, 7)}, latency {client.state()['now']['latency']:.1f} ms, {lost or 'nothing lost'}")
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
    choose(client, card, card, 1024)
    song(client, "how late the card is", rate)
    measured(client)
    return soundcard.half_an_hour(client, None, card, card, rate)


def main():
    studio, wrong = Studio(18595, faster=0, GEEKNET_TEST_LOOP="1"), 0
    client = studio.client
    client.studio = studio
    try:
        client.set_up(studio.code, "admin", PASSWORD)
        client.until(lambda state: state["whole"]["cards"], 30, "sound cards")
        for card in client.whole()["cards"]:
            print("card:", json.dumps(card))
        print("MIDI:", json.dumps({name: value for name, value in client.whole().items() if "midi" in name}), flush=True)
        card = next(card for card in client.whole()["cards"] if card["outputs"])
        rate = RATE if RATE in card["rates"] else card["rates"][0]
        for check in (records_in_place, stumbles, is_pulled_out, levels_agree, half_an_hour):
            if check.__name__ not in sys.argv[2:] if sys.argv[2:] else check is half_an_hour:
                continue
            began = time.monotonic()
            try:
                print(f"{check.__name__}: {check(client, card['id'], rate)} ({time.monotonic() - began:.0f} seconds)", flush=True)
            except AssertionError as error:
                wrong += 1
                print(f"WRONG {check.__name__}: {error}\n  notes: {json.dumps(client.whole()['notes'])[-1500:]}", flush=True)
                client.do("stop")
    finally:
        print((studio.folder / "output.txt").read_text(errors="replace")[-3000:])
        studio.end()
    return wrong


if __name__ == "__main__":
    sys.exit(main())
