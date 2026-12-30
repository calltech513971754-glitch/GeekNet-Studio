"""Only for a while: what a program gets that asks for MIDI while the service of macOS for it is just ending, and what the
studio's engine does then."""
import json
import os
import random
import statistics
import subprocess
import sys
import threading
import time

started = time.monotonic()
NAMES = {"A keyboard", "A KORG"}


def say(*words):
    print(f"{time.monotonic() - started:7.1f}", *words, flush=True)


def servers():
    return [int(number) for number in subprocess.run(["pgrep", "MIDIServer"], capture_output=True, text=True, check=False).stdout.split()]


def lives(number):
    try:
        os.kill(number, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        pass
    return True


class Probe:
    def __init__(self, *waits):
        self.process = subprocess.Popen([sys.executable, "-B", ".github/look/probe.py", *map(str, waits)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        assert self.process.stdout.readline() == "ready\n"

    def go(self):
        self.process.stdin.write("go\n")
        self.process.stdin.flush()
        return json.loads(self.process.stdout.readline())

    def rest(self):
        return json.loads(self.process.stdout.readline())

    def end(self):
        self.process.stdin.close()
        self.process.wait()
        self.process.stdout.close()


def last():
    """The last program with MIDI ends. Gives the service that it had, and when it ended."""
    for _ in range(20):
        holder = Probe()
        [[error, _]] = holder.go()
        if not error:
            break
        holder.end()
        time.sleep(0.5)
    server = max(servers())
    time.sleep(random.uniform(0.3, 2))
    return holder, server


def fall():
    """Whether a program gets its MIDI back when the service fell and another program has the next one."""
    for number in range(2):
        probe = Probe(0.2, 1, 3)
        first = probe.go()
        subprocess.run(["sudo", "-n", "killall", "-9", "MIDIServer"], check=True)
        other = Probe()
        say("the service fell:", first, "another program:", other.go(), "this one again:", probe.rest())
        other.end()
        probe.end()


def ending(server, begin, seconds=15):
    while time.monotonic() - begin < seconds:
        if not lives(server):
            return time.monotonic() - begin
        time.sleep(0.001)
    return None


def when():
    found = []
    for _ in range(12):
        holder, server = last()
        holder.end()
        found.append(ending(server, time.monotonic()))
    say("the service ends so many seconds after its last program:", [one and round(one, 3) for one in found])
    return statistics.median(one for one in found if one)


def race(at):
    """One program asks so many seconds after the last one ended."""
    holder, server = last()
    probe = Probe(0.2, 0.8, 2)
    holder.end()
    begin, ended = time.monotonic(), []
    watch = threading.Thread(target=lambda: ended.append(ending(server, begin, at + 4)))
    watch.start()
    time.sleep(max(0, begin + at - time.monotonic()))
    probe.go()
    said = probe.rest()
    watch.join()
    probe.end()
    bad = any(error for error, _ in said)
    say(f"asked after {at:.3f}: {said}; that service ended after {ended[0] and round(ended[0], 3)}{'  <<<' if bad else ''}")
    return bad, ended[0]


class Engine:
    def __init__(self, program):
        self.begin, self.said = time.monotonic(), []
        self.process = subprocess.Popen([program, "engine"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        threading.Thread(target=self.hear, daemon=True).start()

    def hear(self):
        for line in self.process.stdout:
            if '"midi' in line:
                self.said.append((time.monotonic() - self.begin, json.loads(line)))

    def end(self):
        self.process.stdin.close()
        self.process.wait()


def engines(program, name, at, times):
    holder, _ = last()
    slow = []
    for _ in range(5):
        engine = Engine(program)
        while not engine.said:
            time.sleep(0.001)
        slow.append(engine.said[0][0])
        engine.end()
    holder.end()
    late = statistics.median(slow)
    say(f"{name}: the engine asks about {late * 1000:.0f} ms after its start")
    found = {}
    for number in range(times):
        holder, server = last()
        holder.end()
        begin = time.monotonic()
        aim = at[number % len(at)]
        time.sleep(max(0, begin + aim - late - time.monotonic()))
        engine = Engine(program)
        time.sleep(1.5)
        for _ in range(10):
            other = subprocess.Popen([sys.executable, "-B", ".github/look/plugs.py"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
            if other.stdout.readline():
                break
            other.communicate()
            time.sleep(0.3)
        end = time.monotonic() + 9
        result = "NOT SEEN"
        while time.monotonic() < end and result == "NOT SEEN":
            for _, one in engine.said[:]:
                if set(one.get("inputs", [])) >= NAMES:
                    result = "seen"
                elif one["is"] == "midi_over":
                    result = "it says that its MIDI is over"
            time.sleep(0.02)
        found[result] = found.get(result, 0) + 1
        say(f"{name}: engine asked after about {aim:.3f}: {result} {time.monotonic() - end + 9:.1f} s; service gone: {not lives(server)}; {[(round(when, 1), one['is'], one.get('inputs')) for when, one in engine.said]}")
        other.communicate()
        engine.end()
    say(name, found)


def main():
    say(subprocess.run(["sw_vers", "-productVersion"], capture_output=True, text=True, check=True).stdout.strip(), subprocess.run(["sysctl", "-n", "machdep.cpu.brand_string"], capture_output=True, text=True, check=True).stdout.strip())
    fall()
    middle = when()
    bad = []
    for step in range(44):
        at = middle - 0.32 + step * 0.01
        if race(at)[0]:
            bad.append(at)
    say("bad moments:", [round(at, 3) for at in bad])
    aims = bad or [middle - 0.05, middle - 0.02, middle, middle + 0.02]
    for name in ("before", "after"):
        engines(os.path.join(os.environ["RUNNER_TEMP"], name), name, aims, 20)


if __name__ == "__main__":
    main()
