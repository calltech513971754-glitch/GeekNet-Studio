"""Where Safari stands still after a password was sent, and for how long. Only for a while.
python3 again.py GeekNet-Recording-Mac.zip FOLDER escape|quiet"""
import os
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2] / "recording-studio"
sys.path[:0] = [str(ROOT), str(ROOT / "tests")]
archive, folder, how = Path(sys.argv[1]).resolve(), Path(sys.argv[2]), sys.argv[3]
QUESTION = "() => Promise.race([new Promise((go) => requestAnimationFrame(() => requestAnimationFrame(() => go(true)))), new Promise((go) => setTimeout(go, 1500))])"
PROCESSES = 'process == "Safari" OR process == "secd" OR process == "securityd" OR process == "SecurityAgent" OR process == "authd" OR process BEGINSWITH "com.apple.Safari" OR process BEGINSWITH "Passwords" OR process == "AuthenticationServicesAgent"'


def ask(command, seconds=90):
    try:
        done = subprocess.run(command, shell=True, capture_output=True, text=True, timeout=seconds, check=False)
        return (done.stdout + done.stderr).strip()
    except subprocess.TimeoutExpired:
        return f"no answer within {seconds} seconds"


def look(after):
    print(f"==== {after:.0f} seconds without a picture", flush=True)
    number = ask("pgrep -x Safari").split("\n")[0]
    print(ask(f"sudo spindump {number} 1 10 -stdout -noBinary -onlytarget 2>/dev/null | sed -n '/^Process: *Safari /,$p' | cut -c1-200 | head -110"), flush=True)
    print("---- a sample", flush=True)
    print(ask(f"sudo sample {number} 1 -mayDie 2>/dev/null | sed -n '/Call graph/,/Total number/p' | cut -c1-200 | head -70"), flush=True)
    print("---- the log", flush=True)
    print(ask(f"log show --last 40s --style compact --info --predicate '{PROCESSES}' | cut -c1-230 | grep -i 'passw\\|autofill\\|credential\\|keychain\\|timed\\|timeout\\|error\\|fail\\|xpc\\|sync' | tail -60"), flush=True)


subprocess.run(["ditto", "-x", "-k", archive, folder / "only"], check=True)
os.environ["PROGRAM"] = str(folder / "only/GeekNet Recording.app/Contents/MacOS/geeknet-recording")
import by_hand  # noqa: E402
import pages  # noqa: E402

times = []


def drawn(self):
    began, looks = time.monotonic(), [0, 60, 180]
    while time.monotonic() - began < 420:
        if self.run(QUESTION):
            passed = time.monotonic() - began
            times.append(passed)
            if passed > 3:
                print(f"Safari drew after {passed:.1f} seconds", flush=True)
            return
        if looks and time.monotonic() - began >= looks[0]:
            looks.pop(0)
            look(time.monotonic() - began)
        if how == "escape":
            by_hand.events("key code 53")
    print("Safari never drew again", flush=True)
    os._exit(1)


comes = pages.Person.comes_in


def comes_in(self):
    comes(self)
    print("came in; times without a picture:", [round(one, 1) for one in times], flush=True)
    os._exit(0)


pages.Person.comes_in = comes_in
by_hand.Hands.drawn = drawn
sys.exit(pages.main("by-hand", folder / "safari"))
