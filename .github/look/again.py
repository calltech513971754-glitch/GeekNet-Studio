"""Where Safari stands still after a password was sent, and for how long. Only for a while.
python3 again.py GeekNet-Recording-Mac.zip FOLDER out|nothing"""
import os
import subprocess
import sys
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2] / "recording-studio"
sys.path[:0] = [str(ROOT), str(ROOT / "tests")]
archive, folder, how = Path(sys.argv[1]).resolve(), Path(sys.argv[2]), sys.argv[3]
QUESTION = "() => Promise.race([new Promise((go) => requestAnimationFrame(() => requestAnimationFrame(() => go(true)))), new Promise((go) => setTimeout(go, 1500))])"


def ask(command, seconds=90):
    try:
        done = subprocess.run(command, shell=True, capture_output=True, text=True, timeout=seconds, check=False)
        return (done.stdout + done.stderr).strip()
    except subprocess.TimeoutExpired:
        return f"no answer within {seconds} seconds"


def look(after):
    print(f"==== {after:.0f} seconds without a picture", flush=True)
    number = ask("pgrep -x Safari").split("\n")[0]
    threads = ask(f"sudo spindump {number} 1 10 -stdout -noBinary -onlytarget 2>/dev/null").split("\n\n")
    for thread in threads:
        if "IconServices" in thread:
            print("\n".join(line[:210] for line in thread.split("\n") if "main-thread" not in thread or "IconServices" in line), flush=True)
    print("---- its service:", ask(STATE), flush=True)
    for name in ("iconservicesagent", "iconservicesd", "lsd"):
        print("----", name, ask(f"ps -axo pid,etime,time,command | grep '[/ ]{name}' | cut -c1-150"), flush=True)


STATE = "launchctl print gui/$(id -u)/com.apple.iconservices.iconservicesagent 2>&1 | grep -i 'state\\|exit\\|runs\\|pid\\|throttle\\|spawn\\|minimum\\|could not' | head -20"


def icon():
    began = time.monotonic()
    ask("""osascript -l JavaScript -e "ObjC.import('Cocoa'); $.NSWorkspace.sharedWorkspace.iconForFile('/Applications/Safari.app').TIFFRepresentation.length" """, 400)
    print(f"an icon came after {time.monotonic() - began:.0f} seconds", flush=True)


def ready():
    """What is tried so that Safari does not have to wait."""
    service = "gui/$(id -u)/com.apple.iconservices.iconservicesagent"
    print(ask("csrutil status; uptime"), flush=True)
    print("before:", ask(f"launchctl print {service} 2>&1 | grep -i 'state =\\|runs\\|last\\|reason\\|throttl'"), flush=True)
    print(ask("ls -t ~/Library/Logs/DiagnosticReports /Library/Logs/DiagnosticReports 2>/dev/null | grep -i icon | head -5"), flush=True)
    if how == "out":
        print(ask(f"launchctl bootout {service}; echo bootout said $?; sleep 1"), flush=True)
    print("after:", ask(f"launchctl print {service} 2>&1 | grep -i 'state =\\|runs\\|last\\|reason\\|throttl\\|could not'"), flush=True)
    threading.Thread(target=icon, daemon=True).start()


ready()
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
