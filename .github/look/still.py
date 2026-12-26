"""Whether tests/pages.py tells a Safari that stands still from a page that goes round and round. Only for a while.
python3 still.py GeekNet-Recording-Mac.zip FOLDER stops|round"""
import os
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2] / "recording-studio"
sys.path[:0] = [str(ROOT), str(ROOT / "tests")]
archive, folder, how = Path(sys.argv[1]).resolve(), Path(sys.argv[2]), sys.argv[3]
subprocess.run(["ditto", "-x", "-k", archive, folder / "only"], check=True)
os.environ["PROGRAM"] = str(folder / "only/GeekNet Recording.app/Contents/MacOS/geeknet-recording")
import pages  # noqa: E402

shot, busy, done = pages.Browser.shot, pages.busy, []


def shoots(self, name):
    if self.count == 30 and not done:
        done.append(name)
        print(f"now at {name}: {how}", flush=True)
        if how == "stops":
            subprocess.run(["pkill", "-STOP", "-x", "Safari"], check=True)
        else:
            self.run("() => { setTimeout(() => { for (;;); }, 50); }")
            time.sleep(0.5)
    shot(self, name)


def tells():
    print(subprocess.run("ps -Ao %cpu,stat,comm | grep -i 'WebContent\\|MacOS/Safari$'", shell=True, capture_output=True, text=True, check=False).stdout, flush=True)
    print("busy:", said := busy(), flush=True)
    return said


pages.Browser.shot, pages.busy = shoots, tells
began = time.monotonic()
try:
    print("it gives", given := pages.main("safari", folder / "safari"), flush=True)
except TimeoutError as error:
    print("a fault:", given := repr(error), flush=True)
print(f"{time.monotonic() - began:.0f} seconds", flush=True)
os._exit(0 if given == (0 if how == "stops" else "TimeoutError('timed out')") else 1)
