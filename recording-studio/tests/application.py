"""Opens the application on a Mac as a person does, and works with its window, its menu and the questions of macOS. It
takes the screen, the browser and the folder "GeekNet Recording" at home, so it is for a Mac that nobody uses: GitHub's.

    python3 -B tests/application.py GeekNet-Recording-Mac.zip FOLDER

FOLDER gets the pictures. System Events reads the windows and presses the buttons, so whoever runs this needs the
permission for Accessibility. Nothing here is in a hurry, because those computers can be very slow."""

import base64
import http.client
import json
import re
import shutil
import subprocess
import sys
import time
import traceback
from collections import namedtuple
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from client import Client, Refused

NAME = "studio.geeknet.recording"
DATA = Path.home() / "GeekNet Recording"
HERE, SAFE = "http://localhost:8490", "https://localhost:8490"
CODE = r"[A-Z0-9]{4}-[A-Z0-9]{4}"
PASSWORD = "a password for tests"
RATE = 48_000

APPLICATION = f'process whose bundle identifier is "{NAME}"'
QUESTIONS = 'process whose name is "UserNotificationCenter"'    # those of macOS itself
SAFARI = 'process whose name is "Safari"'
LOOK = """
on said(theThing)
    if theThing is missing value then return ""
    return theThing as text
end said
tell application "System Events" to tell (first %s)
    set allFound to ""
    repeat with windowNumber from 1 to count of windows
        set allFound to allFound & windowNumber & tab & 0 & tab & "AXWindow" & tab & tab & my said(title of window windowNumber) & tab & tab & linefeed
        set allParts to entire contents of window windowNumber
        repeat with partNumber from 1 to count of allParts
            set thePart to item partNumber of allParts
            set {theRole, theSubrole, theTitle, theValue, isEnabled} to {"", "", "", "", ""}
            try
                set theRole to my said(role of thePart)
            end try
            try
                set theSubrole to my said(subrole of thePart)
            end try
            try
                set theTitle to my said(title of thePart)
            end try
            try
                set theValue to my said(value of thePart)
            end try
            try
                set isEnabled to my said(enabled of thePart)
            end try
            set allFound to allFound & windowNumber & tab & partNumber & tab & theRole & tab & theSubrole & tab & theTitle & tab & theValue & tab & isEnabled & linefeed
        end repeat
    end repeat
    return allFound
end tell
"""
PRESS = """
tell application "System Events" to tell (first %s)
    set allParts to entire contents of window %d
    click item %d of allParts
end tell
"""
WINDOWS = 'tell application "System Events" to get name of every process whose (count of windows) > 0'

Part = namedtuple("Part", "whose window number role subrole title value enabled")


def run(*command, most=120, **more):
    return subprocess.run([str(word) for word in command], capture_output=True, text=True, timeout=most, check=False, **more)


def script(text):
    done = run("osascript", "-", input=text)
    if done.returncode:
        raise OSError(done.stderr.strip())
    return done.stdout.rstrip("\n")


def look(whose=APPLICATION):
    """All that is in the windows of a program, also in a question that it asks."""
    lines = [line.split("\t") for line in script(LOOK % whose).split("\n")]
    return [Part(whose, int(line[0]), int(line[1]), *line[2:]) for line in lines if len(line) == 7]


def texts():
    return [part.value for part in look() if part.role == "AXStaticText"]


def buttons(whose=APPLICATION):
    """Those that a program has made itself, and not the ones in the frame of a window."""
    return [part for part in look(whose) if part.role == "AXButton" and not part.subrole]


def switch():
    return next(part for part in look() if part.role == "AXCheckBox")


def press(part):
    script(PRESS % (part.whose, part.window, part.number))


def quit_it():
    """From its menu. What it asks before that holds up whoever presses, so nobody waits for them here."""
    text = f'tell application "System Events" to tell (first {APPLICATION}) to click last menu item of menu 1 of menu bar item 2 of menu bar 1'
    subprocess.Popen(["osascript", "-e", text], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def health(address=HERE):
    try:
        return json.loads(Client(address).send("GET", "/api/health")[2])
    except (OSError, http.client.HTTPException):
        return {}


def answers(address):
    """Also to others: health() is only for this computer itself."""
    try:
        return Client(address).send("GET", "/")[0] == 200
    except (OSError, http.client.HTTPException):
        return False


def until(check, what, seconds=120):
    began = time.monotonic()
    while True:
        try:
            found, problem = check(), ""
        except (OSError, IndexError, StopIteration, subprocess.TimeoutExpired) as error:
            found, problem = None, repr(error)
        if found:
            print(f"    {what}: {time.monotonic() - began:.1f} s", flush=True)
            return found
        assert time.monotonic() - began < seconds, f"not within {seconds} seconds: {what} {problem}"
        time.sleep(0.3)


class Application:
    def __init__(self, archive, folder):
        self.folder, self.count, self.client = folder, 0, None
        run("ditto", "-x", "-k", archive, folder)
        self.app = folder / "GeekNet Recording.app"
        self.program = self.app / "Contents/MacOS/geeknet-recording"

    def open(self, **settings):
        done = run("open", *(word for name, value in settings.items() for word in ("--env", f"{name}={value}")), self.app)
        assert done.returncode == 0, done.stderr

    def enter(self):
        """Signs in again. A code of the second step works only once, so there may be a wait for the next one."""
        self.client.address, self.client.where = HERE, Client(HERE).where
        until(health, "the studio")
        while True:
            try:
                return self.client.sign_in("dana", PASSWORD)
            except Refused as error:
                assert error.code == "bad_code", error
                time.sleep(31)

    def running(self):
        """The process ids of all that runs from it."""
        return run("pgrep", "-f", self.program).stdout.split()

    def gone(self):
        until(lambda: not self.running(), "the end of all its processes")
        assert not health()

    def picture(self, name, window=False, front=True):
        """Of the screen, or only of the window, as large as it is. The browser comes before it, so it is called again."""
        self.count += 1
        file, only = self.folder / f"{self.count:02}-{name}.jpg", []
        if window:
            if front:
                self.open()
                time.sleep(2)
            left, top, wide, high = map(int, script(f'tell application "System Events" to tell (first {APPLICATION}) to get {{position, size}} of window 1').split(", "))
            only = ["-R", f"{left - 20},{top - 20},{wide + 40},{high + 40}"]
        run("screencapture", "-x", *only, "-t", "jpg", file)
        run("sips", *([] if window else ["-Z", "1100"]), "-s", "format", "jpeg", "-s", "formatOptions", "60", file, "--out", file)
        if file.exists():
            print(f"{file.name}, a JPEG in base64:", base64.b64encode(file.read_bytes()).decode(), flush=True)


def first(application):
    """Opened for the first time: the code is in the window, and the browser gets it."""
    application.open()
    code = until(lambda: [text for text in texts() if re.fullmatch(CODE, text)], "the setup code in the window", 400)[0]
    assert HERE in texts() and health(), texts()
    assert [button.enabled for button in buttons()] == ["true"], buttons()
    application.picture("window", window=True)
    until(lambda: any("GeekNet" in part.title for part in look(SAFARI)) or [part for part in look(SAFARI) if part.value == code], "the page in the browser", 200)
    application.picture("browser")
    print(*(part for part in look(SAFARI) if part.role in ("AXTextField", "AXWebArea")), sep="\n")
    application.client = Client(HERE).set_up(code, "dana", PASSWORD)
    until(lambda: code not in texts(), "a window without the code")


def microphones(application):
    """macOS asks about them. After a no the studio says why it hears nothing, and after a yes it opens the card again."""
    ask = lambda: sorted(buttons(QUESTIONS), key=lambda button: not button.title.startswith("Don"))      # "Don't Allow" is the first
    blocked = lambda: [text for text in texts() if "blocks the microphones" in text]
    until(ask, "the question of macOS")
    application.picture("microphone")
    print(*look(QUESTIONS), sep="\n")
    press(ask()[0])
    until(lambda: blocked() or not ask(), "an answer")
    time.sleep(3)
    assert blocked(), texts()
    application.picture("blocked", window=True)
    assert "microphones_blocked" in [note["code"] for note in application.client.whole()["notes"]]
    quit_it()
    application.gone()
    run("tccutil", "reset", "Microphone", NAME)
    application.open()
    until(ask, "the question of macOS again")
    press(ask()[-1])
    until(lambda: not ask() and HERE in texts(), "a window after a yes")
    time.sleep(3)
    assert not blocked(), texts()
    application.enter()
    application.client.until(lambda state: state["now"].get("card"), 60, "an open card")
    assert "microphones_blocked" not in [note["code"] for note in application.client.whole()["notes"]]


def network(application):
    """Switched on and off in the window, while somebody works."""
    client = application.client
    assert until(switch, "the window").value == "0"
    press(switch())
    until(lambda: health(SAFE), "an answer with encryption")
    far = until(lambda: [text for text in texts() if re.fullmatch(r"https://[0-9.]+:8490", text)], "an address for others")[0]
    assert SAFE in texts() and switch().value == "1" and not health(), texts()
    assert answers(far), far
    client.address, client.where = SAFE, Client(SAFE).where
    assert client.state()       # still signed in
    application.picture("network", window=True)
    press(switch())
    until(health, "an answer without encryption")
    until(lambda: HERE in texts() and far not in texts() and switch().value == "0", "a window without the address for others")
    assert not answers(far)
    client.address, client.where = HERE, Client(HERE).where
    assert client.state()


def window(application):
    """Closed, and opened again with another double click. Ended from the menu."""
    before = application.running()
    press(next(part for part in look() if part.subrole == "AXCloseButton"))
    until(lambda: not look(), "a closed window")
    assert health()
    application.open()
    until(lambda: HERE in texts(), "the window again")
    assert application.running() == before
    quit_it()
    application.gone()


def recording(application):
    """It asks before it ends a recording, and keeps what was recorded."""
    application.open(GEEKNET_TEST_CARD="1")
    client = application.enter()
    client.do("create", name="A song", client="", rate=RATE, tempo=120, beats=4)
    client.do("add_track", name="Voice")
    client.do("track", track=client.project()["tracks"][0]["id"], name="Voice", inputs=[0], armed=True, monitor=False)
    card = next(card["id"] for card in client.whole()["cards"] if card["id"] == "test")
    client.do("card", input=card, output=card, buffer=512)
    client.until(lambda state: state["now"].get("card"), 60, "the test card")
    client.do("record", **{"from": 0})
    client.until(lambda state: state["now"].get("recording") and state["now"]["position"] > RATE, 60, "a recording")
    question = lambda: [button for button in buttons() if button.title.startswith("Stop")]
    quit_it()
    until(question, "a question")
    application.picture("question", window=True, front=False)
    press(next(button for button in buttons() if button.title.startswith("Go on")))
    until(lambda: len(buttons()) == 1, "the question answered")
    assert client.state()["now"].get("recording")
    quit_it()
    press(until(question, "the question again")[0])
    application.gone()
    application.open(GEEKNET_TEST_CARD="1")
    client = application.enter()
    client.do("open", id=client.get("projects")["projects"][0]["id"])
    take = client.project()["tracks"][0]["takes"][0]
    assert take["length"] > RATE, take
    print(f"    the recording has {take['length'] / RATE:.1f} seconds")


def twice(application):
    """A studio that runs already is left alone."""
    if not application.running():
        application.open()
    until(health, "a studio")
    done = run(application.program, "run")
    assert done.returncode == 1 and "running already" in done.stdout + done.stderr, done
    quit_it()
    application.gone()
    other = subprocess.Popen([application.program, "run"], stdout=subprocess.DEVNULL)
    until(health, "a studio in a terminal")
    application.open()
    until(lambda: [text for text in texts() if "already" in text], "that it runs already")
    application.picture("already", window=True, front=False)
    press(next(button for button in buttons() if button.title == "OK"))
    until(lambda: not run("pgrep", "-f", f"{application.program}$").stdout, "the end of the second one")
    assert health()
    other.terminate()
    assert other.wait(60) == 0
    application.gone()


def languages(application):
    """The window speaks the language of the Mac."""
    for language, words in (("he", "קוד ההגדרה"), ("ar", "رمز الإعداد")):
        shutil.rmtree(DATA, ignore_errors=True)
        run("defaults", "write", NAME, "AppleLanguages", "-array", language)
        application.open()
        until(lambda: any(words in text for text in texts()), f"the setup code in {language}")
        application.picture(f"{language}-code", window=True)
        press(switch())
        until(lambda: health(SAFE) and [text for text in texts() if text.startswith("https://") and text != SAFE], "an answer with encryption")
        application.picture(f"{language}-network", window=True)
        quit_it()
        application.gone()
    run("defaults", "delete", NAME, "AppleLanguages")


def main():
    archive, folder = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
    assert not DATA.exists(), f"{DATA} belongs to somebody"
    folder.mkdir(parents=True)
    application, failed = Application(archive, folder), []
    for part in (first, microphones, network, window, recording, twice, languages):
        print(part.__name__, flush=True)
        try:
            part(application)
        except Exception:       # the next ones may still have something to tell
            failed.append(part.__name__)
            traceback.print_exc()
            application.picture(f"{part.__name__}-failed")
            for see in (look, lambda: look(QUESTIONS), lambda: [script(WINDOWS)]):
                try:
                    print(*see(), sep="\n", flush=True)
                except (OSError, subprocess.TimeoutExpired) as error:
                    print(error, flush=True)
            if part is first:
                break
            [run("kill", one) for one in application.running()]
            time.sleep(5)
            if part in (microphones, network):
                application.open()
                application.enter()
    for one in application.running():
        run("kill", one)
    sys.exit(f"failed: {', '.join(failed)}" if failed else 0)


if __name__ == "__main__":
    main()
