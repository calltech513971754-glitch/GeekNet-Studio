"""Whether a card opens on a Mac after a question of macOS that nobody could answer. Only for a while.
python3 again.py GeekNet-Recording-Mac.zip FOLDER"""
import os
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2] / "recording-studio"
sys.path[:0] = [str(ROOT), str(ROOT / "tests")]
import application  # noqa: E402


def starts(turns, first_port):
    import test_whole       # it looks for PROGRAM at once
    for turn in range(turns):
        studio = test_whole.Studio(first_port + turn, faster=1)
        try:
            studio.client.set_up(studio.code, "admin", test_whole.PASSWORD)
            began, card = time.monotonic(), None
            while not card and time.monotonic() - began < 20:
                card = studio.client.whole()["card"]
                time.sleep(0.05)
            opened = time.monotonic() - began
            studio.process.terminate()
            studio.process.wait(40)
            print(f"{turn}: {card and card['output']} opened after {opened:.1f} s, ended after {time.monotonic() - began - opened:.1f} s", flush=True)
            if not card:
                said = subprocess.run(["log", "show", "--last", "60s", "--style", "compact", "--predicate", 'process == "tccd" AND eventMessage CONTAINS "icrophone"'], capture_output=True, text=True).stdout
                print("\n".join(line[:700] for line in said.splitlines()[-30:]), flush=True)
        finally:
            studio.end()


def main():
    archive, folder = Path(sys.argv[1]).resolve(), Path(sys.argv[2])
    only = folder / "only"
    subprocess.run(["ditto", "-x", "-k", archive, only], check=True)
    os.environ["PROGRAM"] = str(only / "GeekNet Recording.app/Contents/MacOS/geeknet-recording")
    print("==== before anything else", flush=True)
    starts(2, 18700)
    print("==== the application", flush=True)
    sys.argv = ["application.py", str(archive), str(folder / "application"), "first", "asked", "languages"]
    try:
        application.main()
    except SystemExit as error:
        print("it says", error.code, flush=True)
    print("==== after it", flush=True)
    starts(4, 18720)


if __name__ == "__main__":
    main()
