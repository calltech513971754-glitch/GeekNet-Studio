"""Where Safari stands still after a password was sent, and for how long. Only for a while.
python3 again.py GeekNet-Recording-Mac.zip FOLDER icon|setting"""
import os
import subprocess
import sys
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
    for name in ("iconservicesagent", "iconservicesd", "lsd"):
        print("----", name, ask(f"ps -axo pid,etime,time,command | grep '[/ ]{name}' | cut -c1-150"), flush=True)


def ready():
    """What is tried so that Safari does not have to wait."""
    began = time.monotonic()
    if how == "icon":
        print(ask("""osascript -l JavaScript -e "ObjC.import('Cocoa'); const icon = $.NSWorkspace.sharedWorkspace.iconForFile('/Applications/Safari.app'); icon.setSize({width: 64, height: 64}); icon.TIFFRepresentation.length" """, 300), flush=True)
    elif how == "setting":
        place = "$HOME/Library/Containers/com.apple.Safari/Data/Library/Preferences/com.apple.Safari"
        print(ask("open -a Safari; sleep 8; killall Safari; sleep 2"), flush=True)
        print(ask(f'ls -la "{place}.plist"; defaults write "{place}" AutoFillPasswords -bool false; defaults read "{place}" | head -40'), flush=True)
    print(f"made ready ({how}) in {time.monotonic() - began:.0f} seconds", flush=True)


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
