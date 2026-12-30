"""Only for a while: what a Mac with Apple silicon says of its volumes, and how soon the studio sees a MIDI plug there."""
import json
import subprocess
import sys
import time

sys.path.insert(0, "recording-studio/tests")
from test_midi import CoreMidi
from test_whole import Studio

started = time.monotonic()


def say(*words):
    print(f"{time.monotonic() - started:7.1f}", *words, flush=True)


def ask(*command, seconds=90, lines=60):
    try:
        done = subprocess.run(command, capture_output=True, text=True, timeout=seconds)
        text = (done.stdout + done.stderr).strip().split("\n")
    except subprocess.TimeoutExpired:
        text = ["no answer"]
    return "\n".join(text[:lines])


OTHER = """
import ctypes
midi, core = (ctypes.CDLL(f"/System/Library/Frameworks/{name}.framework/{name}") for name in ("CoreMIDI", "CoreFoundation"))
core.CFStringCreateWithCString.restype = ctypes.c_void_p
core.CFStringGetCString.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_long, ctypes.c_uint32]
client = ctypes.c_uint32()
print("a new program: error", midi.MIDIClientCreate(ctypes.c_void_p(core.CFStringCreateWithCString(None, b"another", 0x08000100)), None, None, ctypes.byref(client)), end=", ")
for count, get in ((midi.MIDIGetNumberOfSources, midi.MIDIGetSource), (midi.MIDIGetNumberOfDestinations, midi.MIDIGetDestination)):
    names = []
    for at in range(count()):
        name, text = ctypes.c_void_p(), ctypes.create_string_buffer(200)
        midi.MIDIObjectGetStringProperty(get(at), ctypes.c_void_p.in_dll(midi, "kMIDIPropertyDisplayName"), ctypes.byref(name))
        core.CFStringGetCString(name, text, 200, 0x08000100)
        names.append(text.value.decode())
    print(names, end=" ")
"""


def volumes():
    studio = Studio(18519)
    client = studio.administrator()
    cards = client.whole()["cards"]
    first = {side: next(card["id"] for card in cards if card[f"first_{side}"]) for side in ("input", "output")}
    client.do("card", **first, buffer=512)
    client.until(lambda state: (state["whole"]["card"] or {}).get("output") == first["output"], 10, "the computer's own card")
    say("levels:", json.dumps(client.get("levels")))
    say("macOS:", ask("osascript", "-e", "get volume settings"))
    for words in ("set volume output volume 45", "set volume input volume 45", "set volume output muted true"):
        say(words, ask("osascript", "-e", words), ask("osascript", "-e", "get volume settings"))
    time.sleep(1)
    say("levels:", json.dumps(client.get("levels")))
    ask("osascript", "-e", "set volume output muted false")
    studio.end()


def fall():
    """The service of macOS behind all MIDI ends, as after a fault of its own."""
    say("MIDIServer ends:", ask("sudo", "killall", "-9", "MIDIServer"), "now:", ask("pgrep", "-lf", "MIDIServer"))


def plugs(number, cold):
    """How soon the studio sees what is plugged in, also when the service of macOS begins only with the studio."""
    if cold:
        fall()
    studio = Studio(18521, faster=1)
    client, plugs = studio.administrator(), CoreMidi()
    client.until(lambda state: state["whole"]["midi"], 20, "that it looked what is there")
    before = client.whole()["midi"]
    say(f"{number}: before:", json.dumps(before), "MIDIServer:", ask("pgrep", "-lf", "MIDIServer"))
    plugs.put_in()
    begin, seen, told = time.monotonic(), None, 0
    while time.monotonic() - begin < 60:
        state = client.state()
        if plugs.names(state["whole"]["midi"]["inputs"]):
            seen = time.monotonic() - begin
            break
        if time.monotonic() - begin > 10 * (told + 1):
            told += 1
            say("not yet:", json.dumps(state["whole"]["midi"]), json.dumps(state["now"])[:300])
            say(ask(sys.executable, "-c", OTHER, seconds=20))
            say("MIDIServer:", ask("pgrep", "-lf", "MIDIServer"))
            if told == 1:
                engine = studio.engine()
                say("engine", engine, ask("ps", "-o", "pid,stat,time,command", "-p", str(engine)))
                say(ask("sudo", "sample", str(engine), "2", "-mayDie", seconds=60, lines=150))
                say(ask("log", "show", "--last", "1m", "--style", "compact", "--predicate", 'process == "MIDIServer" OR subsystem BEGINSWITH "com.apple.coremidi"', seconds=60, lines=80))
        time.sleep(0.05)
    say(f"{number}: seen after", f"{seen:.2f} seconds" if seen is not None else "NOT AT ALL")
    plugs.pull_out()
    begin = time.monotonic()
    while plugs.names(client.whole()["midi"]["inputs"]) and time.monotonic() - begin < 60:
        time.sleep(0.05)
    say(f"{number}: gone after {time.monotonic() - begin:.2f} seconds")
    studio.end()
    return seen


if __name__ == "__main__":
    say(ask("sysctl", "-n", "machdep.cpu.brand_string", "hw.ncpu", "hw.memsize"), ask("sw_vers", "-productVersion"))
    volumes()
    seen = [plugs(number, number % 2 == 0) for number in range(1, int(sys.argv[1]) + 1)]
    say("seen after:", [round(one, 1) if one is not None else None for one in seen])

    # The service ends while the studio runs. Whether it finds what is plugged in after that.
    studio = Studio(18521, faster=1)
    client = studio.administrator()
    client.until(lambda state: state["whole"]["midi"], 20, "that it looked what is there")
    time.sleep(3)
    fall()
    time.sleep(3)
    there = CoreMidi()
    there.put_in()
    begin = time.monotonic()
    while not there.names(client.whole()["midi"]["inputs"]) and time.monotonic() - begin < 45:
        time.sleep(0.1)
    say(f"after the service fell: {json.dumps(client.whole()['midi'])} after {time.monotonic() - begin:.1f} seconds;", ask(sys.executable, "-c", OTHER, seconds=20))
    studio.end()
