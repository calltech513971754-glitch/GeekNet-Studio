"""Opens the application on a Mac as a person does, and works with its window and its menu. It takes the screen, the
browser and the folder "GeekNet Recording" at home, so it is for a Mac that nobody uses: GitHub's.

    python3 -B tests/application.py GeekNet-Recording-Mac.zip FOLDER

FOLDER gets the pictures. System Events reads the window and presses its buttons, so whoever runs this needs the
permission for Accessibility."""

import base64
import http.client
import json
import re
import shutil
import subprocess
import sys
import time
from collections import namedtuple
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from client import Client

NAME = "studio.geeknet.recording"
DATA = Path.home() / "GeekNet Recording"
HERE, SAFE = "http://localhost:8490", "https://localhost:8490"
PASSWORD = "a password for tests"
RATE = 48_000

TELL = f'tell application "System Events" to tell (first process whose bundle identifier is "{NAME}")'
LOOK = f"""
on said(theThing)
    if theThing is missing value then return ""
    return theThing as text
end said
{TELL}
    set allFound to ""
    repeat with windowNumber from 1 to count of windows
        set allParts to entire contents of window windowNumber
        repeat with partNumber from 1 to count of allParts
            set thePart to item partNumber of allParts
            set {{theRole, theSubrole, theTitle, theValue, isEnabled}} to {{"", "", "", "", ""}}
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
PRESS = f"""
{TELL}
    set allParts to entire contents of window %d
    click item %d of allParts
end tell
"""

Part = namedtuple("Part", "window number role subrole title value enabled")


def run(*command, most=60, **more):
    return subprocess.run([str(word) for word in command], capture_output=True, text=True, timeout=most, check=False, **more)


def script(text, most=60):
    done = run("osascript", "-", input=text, most=most)
    if done.returncode:
        raise OSError(done.stderr.strip())
    return done.stdout.rstrip("\n")


def look():
    """All that is in the windows of the application, also in a question that it asks."""
    return [Part(int(line[0]), int(line[1]), *line[2:]) for line in (line.split("\t") for line in script(LOOK).split("\n")) if len(line) == 7]


def texts():
    return [part.value for part in look() if part.role == "AXStaticText"]


def buttons():
    """Those that it has made itself, and not the ones in the frame of the window."""
    return [part for part in look() if part.role == "AXButton" and not part.subrole]


def press(part):
    script(PRESS % (part.window, part.number))


def quit_it():
    """From its menu. What it asks before that holds up whoever presses, so nobody waits for them here."""
    text = f"{TELL} to click last menu item of menu 1 of menu bar item 2 of menu bar 1"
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


def until(check, what, seconds=30):
    end = time.monotonic() + seconds
    while True:
        try:
            found, problem = check(), ""
        except (OSError, IndexError) as error:
            found, problem = None, error
        if found:
            return found
        assert time.monotonic() < end, f"not within {seconds} seconds: {what} {problem}"
        time.sleep(0.3)


class Application:
    def __init__(self, archive, folder):
        self.folder, self.count = folder, 0
        run("ditto", "-x", "-k", archive, folder)
        self.app = folder / "GeekNet Recording.app"
        self.program = self.app / "Contents/MacOS/geeknet-recording"

    def open(self, **settings):
        done = run("open", *(word for name, value in settings.items() for word in ("--env", f"{name}={value}")), self.app)
        assert done.returncode == 0, done.stderr

    def running(self):
        """The process ids of all that runs from it."""
        return run("pgrep", "-f", self.program).stdout.split()

    def gone(self):
        until(lambda: not self.running(), "the end of all its processes", 20)
        assert not health()

    def picture(self, name):
        self.count += 1
        file = self.folder / f"{self.count:02}-{name}.jpg"
        run("screencapture", "-x", "-t", "jpg", file)
        run("sips", "-Z", "1100", "-s", "formatOptions", "55", file)
        if file.exists():
            print(f"{file.name}, a JPEG in base64:", base64.b64encode(file.read_bytes()).decode(), flush=True)


def first(application):
    """Opened for the first time: the code is in the window, and the browser gets it."""
    application.open()
    code = until(lambda: [text for text in texts() if re.fullmatch(r"[A-Z0-9]{4}-[A-Z0-9]{4}", text)], "the setup code in the window", 60)[0]
    assert HERE in texts() and health(), texts()
    assert [button.enabled for button in buttons()] == ["true"], buttons()
    time.sleep(12)      # for the browser
    application.picture("first")
    client = Client(HERE).set_up(code, "dana", PASSWORD)
    until(lambda: code not in texts(), "a window without the code", 5)
    assert not client.whole()["current"]
    return client


def network(application, client):
    """Switched on and off in the window, while somebody works."""
    switch = lambda: next(part for part in look() if part.role == "AXCheckBox")
    assert switch().value == "0"
    press(switch())
    until(lambda: health(SAFE), "an answer with encryption", 15)
    far = until(lambda: [text for text in texts() if re.fullmatch(r"https://[0-9.]+:8490", text)], "an address for others", 10)[0]
    assert SAFE in texts() and switch().value == "1" and not health(), texts()
    assert answers(far), far
    client.address = SAFE
    client.where = Client(SAFE).where
    assert client.state()       # still signed in
    time.sleep(3)
    application.picture("network")
    press(switch())
    until(health, "an answer without encryption", 15)
    until(lambda: HERE in texts() and far not in texts() and switch().value == "0", "a window without the address for others", 10)
    assert not answers(far)
    client.address, client.where = HERE, Client(HERE).where
    assert client.state()


def window(application):
    """Closed, and opened again with another double click."""
    before = application.running()
    press(next(part for part in look() if part.subrole == "AXCloseButton"))
    until(lambda: not look(), "a closed window", 10)
    assert health()
    application.open()
    until(lambda: HERE in texts(), "the window again", 10)
    assert application.running() == before


def ending(application):
    """It asks before it ends a recording, and keeps what was recorded."""
    quit_it()
    application.gone()
    application.open(GEEKNET_TEST_CARD="1")
    until(health, "the studio again")
    client = Client(HERE)
    client.sign_in("dana", PASSWORD)
    client.do("create", name="A song", client="", rate=RATE, tempo=120, beats=4)
    client.do("add_track", name="Voice")
    client.do("track", track=client.project()["tracks"][0]["id"], name="Voice", inputs=[0], armed=True, monitor=False)
    client.do("record", **{"from": 0})
    client.until(lambda state: state["now"].get("recording") and state["now"]["position"] > RATE, 30, "a recording")
    quit_it()
    until(lambda: [button.title for button in buttons() if button.title.startswith("Stop")], "a question", 20)
    application.picture("question")
    press(next(button for button in buttons() if button.title.startswith("Go on")))
    until(lambda: len(buttons()) == 1, "the question answered", 10)
    assert client.state()["now"].get("recording")
    quit_it()
    press(until(lambda: [button for button in buttons() if button.title.startswith("Stop")], "the question again", 20)[0])
    application.gone()
    application.open()
    until(health, "the studio with the recording")
    client = Client(HERE)
    client.sign_in("dana", PASSWORD)
    client.do("open", id=client.get("projects")["projects"][0]["id"])
    take = client.project()["tracks"][0]["takes"][0]
    assert take["length"] > RATE, take
    print(f"the recording has {take['length'] / RATE:.1f} seconds")


def twice(application):
    """A studio that runs already is left alone."""
    done = run(application.program, "run")
    assert done.returncode == 1 and "running already" in done.stdout + done.stderr, done
    quit_it()
    application.gone()
    other = subprocess.Popen([application.program, "run"], stdout=subprocess.DEVNULL)
    until(health, "a studio in a terminal")
    application.open()
    said = until(lambda: [text for text in texts() if "already" in text], "that it runs already")
    application.picture("already")
    press(next(button for button in buttons() if button.title == "OK"))
    until(lambda: not run("pgrep", "-f", f"{application.program}$").stdout, "the end of the second one", 10)
    assert health(), said
    other.terminate()
    assert other.wait(20) == 0
    application.gone()


def languages(application):
    """The window speaks the language of the Mac."""
    for language, words in (("he", "קוד ההגדרה"), ("ar", "رمز الإعداد")):
        shutil.rmtree(DATA)
        run("defaults", "write", NAME, "AppleLanguages", "-array", language)
        application.open()
        until(lambda: any(words in text for text in texts()), f"the setup code in {language}")
        press(next(part for part in look() if part.role == "AXCheckBox"))
        until(lambda: health(SAFE) and [text for text in texts() if text.startswith("https://") and text != SAFE], "an answer with encryption", 15)
        time.sleep(3)
        application.picture(language)
        quit_it()
        application.gone()
    run("defaults", "delete", NAME, "AppleLanguages")


def main():
    archive, folder = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
    assert not DATA.exists(), f"{DATA} belongs to somebody"
    folder.mkdir(parents=True)
    application = Application(archive, folder)
    try:
        client = first(application)
        print("opened, and set up with the code from the window")
        network(application, client)
        print("opened to the network and closed again")
        window(application)
        print("the window closed and opened")
        ending(application)
        print("ended from its menu, also during a recording")
        twice(application)
        print("a second one leaves the first alone")
        languages(application)
        print("Hebrew and Arabic")
    except BaseException:
        application.picture("failed")
        try:
            print(*look(), sep="\n", flush=True)
        except OSError as error:
            print(error, flush=True)
        raise
    finally:
        for one in application.running():
            run("kill", one)


if __name__ == "__main__":
    main()
