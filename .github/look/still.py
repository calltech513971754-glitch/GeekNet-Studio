"""Why Safari gives its driver no picture for minutes now and then, right after its window got another size and the page was
loaded anew: is it the page that goes round and round, or Safari itself? Only for a while.
python3 still.py GeekNet-Recording-Mac.zip FOLDER MINUTES"""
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
archive, folder, minutes = Path(sys.argv[1]).resolve(), Path(sys.argv[2]), float(sys.argv[3])
SERVICE = "launchctl print gui/$(id -u)/com.apple.iconservices.iconservicesagent 2>&1 | grep -i 'state =\\|runs\\|last\\|reason\\|throttl\\|could not'"


def shell(command, seconds=90):
    try:
        done = subprocess.run(command, shell=True, capture_output=True, text=True, timeout=seconds, check=False)
        return (done.stdout + done.stderr).strip()
    except subprocess.TimeoutExpired:
        return f"no answer within {seconds} seconds"


def look(what, began):
    print(f"==== {what}: nothing for {time.monotonic() - began:.0f} seconds", flush=True)
    print(shell("ps -Ao pid,%cpu,time,etime,state,command | grep -i 'safari\\|WebKit\\|iconserv\\|geeknet-rec' | grep -v grep | cut -c1-190"), flush=True)
    print("---- the service for icons:", shell(SERVICE), flush=True)
    for name in ("pgrep -x Safari", "pgrep -f com.apple.WebKit.WebContent", "pgrep -f com.apple.WebKit.GPU"):
        for number in shell(name).split():
            threads = shell(f"sudo spindump {number} 1 10 -stdout -noBinary -onlytarget 2>/dev/null").split("\n\n")
            for thread in threads:
                if "main-thread" in "\n".join(thread.split("\n")[:3]):
                    print(f"---- {name} {number}\n" + "\n".join(line[:230] for line in thread.split("\n")[:70]), flush=True)


slow = []


def ask(self, method, path, **what):
    """As in tests/pages.py, but with more patience, and with a look at Safari meanwhile."""
    request = urllib.request.Request(self.place + path, json.dumps(what).encode() if method == "POST" else None, {"Content-Type": "application/json"}, method=method)
    began, command = time.monotonic(), f"{method} {path}"
    timers = [threading.Timer(after, look, (command, began)) for after in (15, 150)] if path != "/session" else []
    for timer in timers:
        timer.daemon = True
        timer.start()
    try:
        with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(request, timeout=600) as answer:
            return json.load(answer)["value"]
    except urllib.error.HTTPError as error:
        raise AssertionError(f"{path}: {error.read().decode()[:600]}") from None
    finally:
        for timer in timers:
            timer.cancel()
        if (took := time.monotonic() - began) > 5:
            slow.append((command, round(took)))
            print(f"==== {command} took {took:.0f} seconds", flush=True)


subprocess.run(["ditto", "-x", "-k", archive, folder / "only"], check=True)
os.environ["PROGRAM"] = str(folder / "only/GeekNet Recording.app/Contents/MacOS/geeknet-recording")
import pages  # noqa: E402

pages.Browser.ask = ask
print("the service for icons:", shell(SERVICE), flush=True)
studio, rounds, started = pages.Studio(18601, faster=1), 0, time.monotonic()
try:
    secret = pages.prepare(studio)
    (folder / "safari").mkdir()
    browser = pages.Browser("safari", folder / "safari")
    person = pages.Person(browser, studio, secret)
    person.comes_in()
    while time.monotonic() - started < minutes * 60 and len(slow) < 3:
        for language, width, height in pages.SIZES:
            began = time.monotonic()
            browser.size(width, height)
            browser.run("(language) => { localStorage.setItem('language', language); setTimeout(() => location.reload(), 50); }", language)
            time.sleep(1)
            person.back()
            person.go("projects")
            person.look(f"{language}-{width}-projects")
            rounds += 1
            if (took := time.monotonic() - began) > 6:
                print(f"round {rounds}, {language} {width}: {took:.1f} seconds", flush=True)
        if rounds % 50 == 0:
            print(f"{rounds} rounds in {time.monotonic() - started:.0f} seconds", flush=True)
finally:
    print(f"{rounds} rounds, slow: {slow}", flush=True)
    print("the service for icons:", shell(SERVICE), flush=True)
    studio.end()
os._exit(1 if slow else 0)
