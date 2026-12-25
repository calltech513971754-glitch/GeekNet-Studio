"""Whether a Mac loses what a program sent last before it closed its MIDI connection. Only for a while.
python3 last.py GeekNet-Recording-Mac.zip FOLDER"""
import ctypes
import os
import struct
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2] / "recording-studio"
sys.path[:0] = [str(ROOT), str(ROOT / "tests")]

if sys.argv[1] == "send":
    pause, count = float(sys.argv[2]), int(sys.argv[3])
    midi, core = (ctypes.CDLL(f"/System/Library/Frameworks/{name}.framework/{name}") for name in ("CoreMIDI", "CoreFoundation"))
    core.CFStringCreateWithCString.restype = ctypes.c_void_p
    name = ctypes.c_void_p(core.CFStringCreateWithCString(None, b"sends", 0x08000100))
    client, number, found = ctypes.c_uint32(), ctypes.c_void_p.in_dll(midi, "kMIDIPropertyUniqueID"), None
    assert not midi.MIDIClientCreate(name, None, None, ctypes.byref(client))
    for at in range(midi.MIDIGetNumberOfDestinations()):
        one, value = midi.MIDIGetDestination(ctypes.c_ulong(at)), ctypes.c_int32()
        if not midi.MIDIObjectGetIntegerProperty(ctypes.c_uint32(one), number, ctypes.byref(value)) and value.value == 8490 * 2 + 1:
            found = one
    assert found, "no KORG"
    for at in range(count):
        port = ctypes.c_uint32()
        assert not midi.MIDIOutputPortCreate(client, name, ctypes.byref(port))
        data = bytes([0xF2, at & 0x7F, at >> 7])
        assert not midi.MIDISend(port, ctypes.c_uint32(found), struct.pack("=IQH", 1, 0, 3) + data)
        if pause:
            time.sleep(pause)
        midi.MIDIPortDispose(port)
        time.sleep(0.02)
    time.sleep(1)
    sys.exit()

archive, folder = Path(sys.argv[1]).resolve(), Path(sys.argv[2])
subprocess.run(["ditto", "-x", "-k", archive, folder / "only"], check=True)
os.environ["PROGRAM"] = str(folder / "only/GeekNet Recording.app/Contents/MacOS/geeknet-recording")
from test_midi import CoreMidi, messages  # noqa: E402
from test_whole import RATE, Studio  # noqa: E402

plugs = CoreMidi()
_, korg = plugs.put_in()


def closes():
    for pause in (0, 0.001, 0.005, 0.02, 0.05):
        korg.heard.clear()
        subprocess.run([sys.executable, __file__, "send", str(pause), "400"], check=True)
        time.sleep(1)
        came = {one[1] + 128 * one[2] for one in messages(korg.heard) if one[0] == 0xF2}
        print(f"closed after {pause * 1000:.0f} ms: {400 - len(came)} of 400 lost", flush=True)


def leaves(client, rounds):
    lost = 0
    wires = {"keyboard": None, "channel": None, "korg_in": None, "clock": True}
    for _ in range(rounds):
        client.do("wires", wires={**wires, "korg_out": plugs.NAMES[1]})
        client.until(lambda state: state["whole"]["midi"]["korg"] == [False, True], 30, "the KORG")
        korg.heard.clear()
        client.do("play", **{"from": 0})
        korg.until(lambda heard: heard.count((0xF8,)) > 10, "some ticks", 30)
        client.do("wires", wires={**wires, "korg_out": None})
        client.until(lambda state: state["whole"]["midi"]["korg"] == [False, False], 30, "that it is alone")
        time.sleep(0.4)
        lost += korg.heard[-1:] != b"\xfc"
        client.do("stop")
    print(f"the studio let the KORG go: {lost} of {rounds} did not hear that they stop", flush=True)


studio = Studio(18521, faster=1)
client = studio.administrator()
client.until(lambda state: state["whole"]["midi"], 30, "that it looked what is there")
client.do("create", name="a song", client="", rate=RATE, tempo=120, beats=4)
client.do("add_track", name="a voice")
closes()
leaves(client, 80)
print("---- the same on a busy Mac", flush=True)
busy = [subprocess.Popen(["yes"], stdout=subprocess.DEVNULL) for _ in range(2 * os.cpu_count())]
closes()
leaves(client, 80)
for one in busy:
    one.kill()
studio.end()
