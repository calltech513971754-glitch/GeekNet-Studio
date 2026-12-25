"""Every page in Safari by hand, and what stands on the screen when Safari draws nothing. Only for a while.
python3 again.py GeekNet-Recording-Mac.zip FOLDER nothing|application"""
import base64
import os
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2] / "recording-studio"
sys.path[:0] = [str(ROOT), str(ROOT / "tests")]
archive, folder, after = Path(sys.argv[1]).resolve(), Path(sys.argv[2]), sys.argv[3]
WINDOWS = """ObjC.import('CoreGraphics'); ObjC.import('Cocoa');
const all = ObjC.deepUnwrap(ObjC.castRefToObject($.CGWindowListCopyWindowInfo($.kCGWindowListOptionOnScreenOnly, 0)));
all.map((one) => `${one.kCGWindowOwnerName} | ${one.kCGWindowName ?? ''} | layer ${one.kCGWindowLayer} | ${JSON.stringify(one.kCGWindowBounds)} | alpha ${one.kCGWindowAlpha}`).join('\\n');"""


def ask(*command, given=None):
    done = subprocess.run(command, input=given, capture_output=True, text=True, timeout=60, check=False)
    return (done.stdout + done.stderr).strip()


def on_screen(why):
    print("====", why, flush=True)
    print("in front:", ask("osascript", "-e", 'tell application "System Events" to get name of every process whose frontmost is true'), flush=True)
    print(ask("osascript", "-l", "JavaScript", "-", given=WINDOWS), flush=True)
    print("Safari's window:", ask("osascript", "-e", 'tell application "System Events" to tell process "Safari" to get {role, subrole, name, description} of UI elements of window 1')[:1500], flush=True)
    picture = folder / "screen.png"
    ask("screencapture", "-x", str(picture))
    ask("sips", "-Z", "1100", "-s", "format", "jpeg", "-s", "formatOptions", "55", str(picture), "--out", str(folder / "screen.jpg"))
    print(f"a JPEG in base64, {why}:", base64.b64encode((folder / "screen.jpg").read_bytes()).decode(), flush=True)


subprocess.run(["ditto", "-x", "-k", archive, folder / "only"], check=True)
os.environ["PROGRAM"] = str(folder / "only/GeekNet Recording.app/Contents/MacOS/geeknet-recording")
if after == "application":
    subprocess.run(f'python3 -u -B "{ROOT}/tests/application.py" "{archive}" "{folder}/application" | grep --line-buffered -v "a JPEG in base64"', shell=True, check=False)
    on_screen("after the application")

import by_hand  # noqa: E402
import pages  # noqa: E402

DRAWS = "() => Promise.race([new Promise((go) => requestAnimationFrame(() => requestAnimationFrame(() => go(true)))), new Promise((go) => setTimeout(go, 1500))])"


def drawn(self):
    for turn in range(20):
        if self.run(DRAWS):
            if turn:
                print(f"it draws again after {turn}", flush=True)
            return
        if turn in (0, 4, 19):
            on_screen(f"nothing is drawn, {turn}")
        by_hand.events(f"key code {by_hand.ESCAPE}")
        time.sleep(1)
    for name, does in (("comes to the front", lambda: ask("osascript", "-e", 'tell application "Safari" to activate')),
                       ("a click on its title", lambda: by_hand.events("click at {700, 40}")),
                       ("Return", lambda: by_hand.events(f"key code {by_hand.RETURN}"))):
        print(name, does(), flush=True)
        time.sleep(1)
        by_hand.events(f"key code {by_hand.ESCAPE}")
        time.sleep(1)
        if self.run(DRAWS):
            return print("this helped:", name, flush=True)
    raise AssertionError("Safari draws nothing")


by_hand.Hands.drawn = drawn
sys.exit(pages.main("by-hand", folder / "safari"))
