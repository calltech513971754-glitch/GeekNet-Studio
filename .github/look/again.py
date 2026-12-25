"""Whether a Mac opens and closes its card every time. Only for a while: python3 again.py GeekNet-Recording-Mac.zip FOLDER"""
import os
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2] / "recording-studio"
sys.path[:0] = [str(ROOT), str(ROOT / "tests")]
import application  # noqa: E402


def where(program):
    """What each thread of a program waits for."""
    return subprocess.run(["sudo", "-n", "sample", str(program), "1", "-mayDie", "-file", "/dev/stdout"], capture_output=True, text=True).stdout


def look(programs, why):
    for one in programs:
        print(f"---- {why}: {one}\n" + "\n".join(where(one).splitlines()[:110]), flush=True)
    said = subprocess.run(["log", "show", "--last", "40s", "--style", "compact", "--predicate", 'process == "coreaudiod" OR process == "tccd"'], capture_output=True, text=True).stdout
    print("---- what macOS wrote\n" + "\n".join(line[:260] for line in said.splitlines()[-45:]), flush=True)


class Watched(application.Application):
    def gone(self):
        began, told = time.monotonic(), False
        while self.running() and time.monotonic() - began < 60:
            if not told and time.monotonic() - began > 3:
                told = True
                look(self.running(), "it does not end")
            time.sleep(0.2)
        print(f"    THE END after {time.monotonic() - began:.1f} s", flush=True)
        assert not application.health()


def starts(turns, first_port):
    import test_whole
    for turn in range(turns):
        studio = test_whole.Studio(first_port + turn, faster=1)
        try:
            studio.client.set_up(studio.code, "admin", test_whole.PASSWORD)
            began, told, card = time.monotonic(), False, None
            while not card and time.monotonic() - began < 45:
                card = studio.client.whole()["card"]
                if not told and time.monotonic() - began > 6:
                    told = True
                    look([studio.engine()], "no card")
                time.sleep(0.05)
            opened = time.monotonic() - began
            time.sleep(1)
            children = test_whole.computer.children(studio.process.pid)
            began, told = time.monotonic(), False
            studio.process.terminate()
            while studio.process.poll() is None and time.monotonic() - began < 40:
                if not told and time.monotonic() - began > 3:
                    told = True
                    look(children, "it does not end")
                time.sleep(0.05)
            print(f"{turn}: {card and card['output']} opened after {opened:.1f} s, ended after {time.monotonic() - began:.1f} s", flush=True)
        finally:
            studio.end()


def main():
    archive, folder = Path(sys.argv[1]).resolve(), Path(sys.argv[2])
    only = folder / "only"
    subprocess.run(["ditto", "-x", "-k", archive, only], check=True)
    os.environ["PROGRAM"] = str(only / "GeekNet Recording.app/Contents/MacOS/geeknet-recording")
    print("==== before anything else", flush=True)
    starts(10, 18700)
    application.Application = Watched
    for turn, parts in enumerate(([], ["first", "asked", "languages"], ["languages"], ["languages"])):
        print(f"==== the application, {parts or 'all of it'}", flush=True)
        subprocess.run(["rm", "-rf", str(application.DATA)], check=True)
        sys.argv = ["application.py", str(archive), str(folder / f"turn{turn}"), *parts]
        try:
            application.main()
        except SystemExit as error:
            print("it says", error.code, flush=True)
        print("==== after it", flush=True)
        starts(4, 18720 + 10 * turn)


if __name__ == "__main__":
    main()
