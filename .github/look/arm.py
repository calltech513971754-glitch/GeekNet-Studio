"""Only for a while: what the studio does when the service of macOS behind all MIDI begins late, ends or falls."""
import ctypes
import json
import subprocess
import sys
import time

sys.path.insert(0, "recording-studio/tests")
from test_whole import Studio

started = time.monotonic()
NAMES = {"A keyboard", "A KORG"}


def say(*words):
    print(f"{time.monotonic() - started:7.1f}", *words, flush=True)


def ask(*command, seconds=60):
    try:
        done = subprocess.run(command, capture_output=True, text=True, timeout=seconds, check=False)
        return (done.stdout + done.stderr).strip()
    except subprocess.TimeoutExpired:
        return "no answer"


def server():
    return ask("pgrep", "MIDIServer").replace("\n", "+") or "none"


def fall():
    ask("sudo", "killall", "-9", "MIDIServer")


class Other:
    """Another program, a new one every time, so that it knows nothing of a service that fell."""

    def __enter__(self):
        for number in range(1, 11):
            self.process = subprocess.Popen([sys.executable, "-B", ".github/look/plugs.py"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            if self.process.stdout.readline().strip() == "in":
                return self
            say("   the other program:", self.process.stderr.read().strip().split("\n")[-1], "at try", number)
            time.sleep(1)
        raise AssertionError("no other program can work with MIDI")

    def __exit__(self, *_):
        self.process.stdin.close()
        self.process.wait()


def sees(client, seconds):
    begin = time.monotonic()
    while time.monotonic() - begin < seconds:
        if set(client.whole()["midi"]["inputs"]) >= NAMES:
            return f"seen after {time.monotonic() - begin:.1f} seconds"
        time.sleep(0.05)
    return f"NOT SEEN in {seconds} seconds"


def runs():
    studio = Studio(18521, faster=1)
    client = studio.administrator()
    client.until(lambda state: state["whole"]["midi"], 60, "that it looked what is there")
    return studio, client


def idle():
    with Other():
        say("with a program:", server())
    begin, last = time.monotonic(), None
    while time.monotonic() - begin < 45:
        if (now := server()) != last:
            say(f"{time.monotonic() - begin:.1f} seconds after the last program: {now}")
            last = now
        time.sleep(0.2)


def alone():
    """One program whose service falls: whether it can ask again, without and with a thread that listens."""
    midi, core = (ctypes.CDLL(f"/System/Library/Frameworks/{name}.framework/{name}") for name in ("CoreMIDI", "CoreFoundation"))
    core.CFStringCreateWithCString.restype = ctypes.c_void_p
    core.CFRunLoopRunInMode.argtypes = [ctypes.c_void_p, ctypes.c_double, ctypes.c_ubyte]
    mode = ctypes.c_void_p.in_dll(core, "kCFRunLoopDefaultMode")

    def new():
        client = ctypes.c_uint32()
        error = midi.MIDIClientCreate(ctypes.c_void_p(core.CFStringCreateWithCString(None, b"alone", 0x08000100)), None, None, ctypes.byref(client))
        return error, midi.MIDIGetNumberOfSources()
    say("alone, first:", new(), "server", server())
    fall()
    said = []
    for _ in range(6):
        said.append(new())
        time.sleep(1)
    say("alone, after the fall, without listening:", said, "server", server())
    said = []
    for _ in range(6):
        said.append((core.CFRunLoopRunInMode(mode, 0.5, 0), new()))
    say("alone, after the fall, listening:", said, "server", server())
    with Other():
        time.sleep(1)
        say("alone, with another program:", core.CFRunLoopRunInMode(mode, 0.5, 0), new())


def main():
    say(ask("sysctl", "-n", "machdep.cpu.brand_string"), ask("sw_vers", "-productVersion"))
    if sys.argv[1] == "alone":
        idle()
        alone()
        return
    for number in range(2):
        fall()
        studio, client = runs()
        with Other():
            say(f"begins with the studio, {number}: {sees(client, 25)}; server {server()}")
        studio.end()
    for wait in (0, 0.5, 1, 1.5, 2, 3, 5, 8, 12):
        with Other():
            before = server()
        time.sleep(wait)
        between = server()
        studio, client = runs()
        after = server()
        with Other():
            say(f"{wait} seconds after the last program: {sees(client, 25)}; server {before}, {between}, {after}, {server()}")
        studio.end()
    studio, client = runs()
    with Other():
        say("before it falls:", sees(client, 25))
        client.do("wires", wires={"keyboard": "A keyboard", "channel": None, "korg_in": "A KORG", "korg_out": "A KORG", "clock": False})
        client.until(lambda state: state["whole"]["midi"]["korg"] == [True, True], 20, "both are connected")
        fall()
        time.sleep(4)
        say("it fell with both connected:", json.dumps(client.whole()["midi"]))
    for number in range(2):
        with Other():
            say(f"after it fell, {number}: {sees(client, 40)}; server {server()}; {json.dumps(client.whole()['midi'])}")
            time.sleep(4)
            say("and 4 seconds later:", json.dumps(client.whole()["midi"]))
    say("the engine still works:", client.state()["now"].get("card"), "notes:", client.whole()["notes"])
    studio.end()


if __name__ == "__main__":
    main()
