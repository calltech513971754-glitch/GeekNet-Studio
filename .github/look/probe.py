"""Only for a while: a program that is ready to ask for MIDI, and asks when it is told to, and then again after so many seconds."""
import ctypes
import json
import sys
import time

midi, core = (ctypes.CDLL(f"/System/Library/Frameworks/{name}.framework/{name}") for name in ("CoreMIDI", "CoreFoundation"))
core.CFStringCreateWithCString.restype = ctypes.c_void_p
name = ctypes.c_void_p(core.CFStringCreateWithCString(None, b"probe", 0x08000100))


def new():
    client, begin = ctypes.c_uint32(), time.monotonic()
    error = midi.MIDIClientCreate(name, None, None, ctypes.byref(client))
    return error, round((time.monotonic() - begin) * 1000)


print("ready", flush=True)
sys.stdin.readline()
said = [new()]
print(json.dumps(said), flush=True)
for wait in map(float, sys.argv[1:]):
    time.sleep(wait)
    said.append(new())
print(json.dumps(said), flush=True)
sys.stdin.read()
