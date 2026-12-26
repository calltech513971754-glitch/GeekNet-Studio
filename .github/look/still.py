"""Safari gives its driver no picture for half a minute or longer now and then, in the first minute after it began, while it
and the page wait for work. What lies in front of it then, and does it go on when it comes to the front? Only for a while.
python3 still.py GeekNet-Recording-Mac.zip FOLDER LIVES"""
import base64
import json
import os
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2] / "recording-studio"
sys.path[:0] = [str(ROOT), str(ROOT / "tests")]
archive, folder, lives = Path(sys.argv[1]).resolve(), Path(sys.argv[2]), int(sys.argv[3])
WINDOWS = """ObjC.import('CoreGraphics');
const all = ObjC.deepUnwrap(ObjC.castRefToObject($.CGWindowListCopyWindowInfo($.kCGWindowListOptionOnScreenOnly, 0)));
all.map((one) => [one.kCGWindowOwnerName, one.kCGWindowOwnerPID, one.kCGWindowName, 'layer', one.kCGWindowLayer, Object.values(one.kCGWindowBounds ?? {}).join(' ')].join(' | ')).join('\\n')"""


def shell(command, seconds=60, text=None):
    try:
        done = subprocess.run(command, shell=True, input=text, capture_output=True, text=True, timeout=seconds, check=False)
        return (done.stdout + done.stderr).strip()
    except subprocess.TimeoutExpired:
        return f"no answer within {seconds} seconds"


def windows():
    return shell("osascript -l JavaScript -", text=WINDOWS) + "\nin front: " + shell("lsappinfo info -only name $(lsappinfo front)")


pictures = 0


def look(what, began):
    global pictures
    pictures += 1
    file = folder / f"screen-{pictures}.jpg"
    after = lambda: f"{time.monotonic() - began:.1f} seconds"
    print(f"==== {what}: nothing for {after()}", flush=True)
    print(windows(), flush=True)
    shell(f"screencapture -x -t jpg '{file}'; sips -Z 1000 -s format jpeg -s formatOptions 50 '{file}' --out '{file}'")
    print(f"---- the screen after {after()}", flush=True)
    if pictures <= 3:
        print("screen, a JPEG in base64:", base64.b64encode(file.read_bytes()).decode() if file.exists() else "none", flush=True)
    print(f"---- to the front, after {after()}: {shell('open -a Safari')}", flush=True)
    time.sleep(3)
    print(windows().split("\n")[-1], flush=True)


slow = []


def ask(self, method, path, **what):
    """As in tests/pages.py, but with more patience, and with a look at the screen meanwhile."""
    request = urllib.request.Request(self.place + path, json.dumps(what).encode() if method == "POST" else None, {"Content-Type": "application/json"}, method=method)
    began, command = time.monotonic(), f"{method} {path}"
    timer = threading.Timer(8, look, (command, began))
    timer.daemon = True
    if path != "/session":
        timer.start()
    try:
        with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(request, timeout=600) as answer:
            return json.load(answer)["value"]
    except urllib.error.HTTPError as error:
        raise AssertionError(f"{path}: {error.read().decode()[:600]}") from None
    finally:
        timer.cancel()
        if (took := time.monotonic() - began) > 4 and path != "/session":
            slow.append((command, round(took, 1)))
            print(f"==== {command} took {took:.1f} seconds", flush=True)


subprocess.run(["ditto", "-x", "-k", archive, folder / "only"], check=True)
os.environ["PROGRAM"] = str(folder / "only/GeekNet Recording.app/Contents/MacOS/geeknet-recording")
import pages  # noqa: E402

pages.Browser.ask = ask
studio = pages.Studio(18601, faster=1)
try:
    secret = pages.prepare(studio)
    (folder / "safari").mkdir()
    for life in range(lives):
        browser, rounds, began = pages.Browser("safari", folder / "safari"), 0, time.monotonic()
        person, before = pages.Person(browser, studio, secret), len(slow)
        person.comes_in()
        while time.monotonic() - began < 80:
            for language, width, height in pages.SIZES:
                browser.size(width, height)
                browser.run("(language) => { localStorage.setItem('language', language); setTimeout(() => location.reload(), 50); }", language)
                time.sleep(1)
                person.back()
                person.go("projects")
                person.look(f"{language}-{width}-projects")
                rounds += 1
                if len(slow) > before:
                    before = len(slow)
                    print(f"life {life}, round {rounds}, {language} {width}, {time.monotonic() - began:.0f} seconds after it began", flush=True)
        browser.end()
        print(f"life {life}: {rounds} rounds, slow so far: {slow}", flush=True)
        if not life:
            print(windows(), flush=True)
        shell("pkill -x Safari; sleep 2")
finally:
    studio.end()
os._exit(0)
