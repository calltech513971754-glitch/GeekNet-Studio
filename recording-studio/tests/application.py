"""Opens the application on a Mac as a person does, and works with its window, its menu and the questions of macOS. It
takes the screen, the browser and the folder "GeekNet Recording" at home, so it is for a Mac that nobody uses: GitHub's.

    python3 -B tests/application.py GeekNet-Recording-Mac.zip FOLDER [PART ...]

FOLDER gets the pictures. PART is for only some of what follows, such as "first asked". System Events reads the windows
and presses the buttons, so whoever runs this needs the permission for Accessibility, and Full Disk Access for the list
of who may use the microphones. Nothing here is in a hurry, because those computers can be very slow."""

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
ANSWERS = Path.home() / "Library/Application Support/com.apple.TCC/TCC.db"      # to the questions of macOS
HERE = "http://localhost:8490"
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


def health():
    try:
        return json.loads(Client(HERE).send("GET", "/api/health")[2])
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

    def end(self):
        if self.running():
            quit_it()
        self.gone()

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


def answer(yes):
    """Writes down what somebody would have answered to macOS about the microphones. Its question seldom comes onto the
    screen of GitHub's Macs, where the service that draws the pictures of applications hangs. The part of macOS that keeps
    these answers, tccd, does not expect that. When it was busy at that moment, it could not open its list any more and
    said no to everything, also to System Events. So it gets the time to finish, and a new start when that was not enough."""
    columns = "service, client, client_type, auth_value, auth_reason, auth_version, flags"
    time.sleep(3)
    done = run("sqlite3", ANSWERS, f"insert or replace into access ({columns}) values ('kTCCServiceMicrophone', '{NAME}', 0, {2 if yes else 0}, 2, 1, 0)")
    assert done.returncode == 0, done.stderr
    presses = lambda: script('tell application "System Events" to count processes')
    try:
        until(presses, "a Mac that lets this test press", 20)
    except AssertionError:
        print(run("sudo", "-n", "killall", "-9", "tccd"))
        until(presses, "a Mac that lets this test press again", 60)


def blocked():
    return [text for text in texts() if "blocks the microphones" in text]


def notes(application):
    return [note["code"] for note in application.client.whole()["notes"] if note["code"].startswith("microphones")]


def microphones(application):
    """After a no the studio says why it hears nothing, and after a yes it opens the card."""
    client = application.client
    client.until(lambda state: state["now"].get("card"), 60, "an open card")
    assert not blocked() and not notes(application), notes(application)
    print(*(line for line in run("pmset", "-g", "assertions").stdout.splitlines() if "PreventUserIdleSystemSleep" in line), sep="\n")
    quit_it()
    application.gone()
    answer(False)
    application.open()
    application.enter()
    until(blocked, "that they are blocked")
    assert notes(application) == ["microphones_blocked"], notes(application)
    assert [button.title for button in buttons()][0] == "Open settings", buttons()
    application.picture("blocked", window=True)
    quit_it()
    application.gone()
    answer(True)
    application.open()
    application.enter()
    client.until(lambda state: state["now"].get("card"), 60, "an open card again")
    assert not blocked() and not notes(application), notes(application)


def for_others():
    """What the window says about where they find this Mac."""
    return [text for text in texts() if re.fullmatch(r"https://[0-9.]+:8490", text)]


def listens(line, seconds=2):
    """Whether the studio still speaks there, after all that it had said before."""
    end = time.monotonic() + seconds
    try:
        while time.monotonic() < end:
            if line.hear() is None:
                return False
    except OSError:
        return False
    return True


def network(application):
    """Switched on and off in the window, while somebody works in the browser of this Mac and on a tablet."""
    client = application.client
    line = client.live()
    assert until(switch, "the window").value == "0"
    press(switch())
    far = until(for_others, "an address for others")[0]
    until(lambda: answers(far), "an answer there")
    assert HERE in texts() and switch().value == "1", texts()
    assert client.state() and listens(line)     # the page that was open goes on
    tablet = Client(far)
    tablet.cookie = f"__Host-{client.cookie}"
    away = tablet.live()
    assert listens(away)
    status, headers, _ = Client(far.replace("https", "http")).send("GET", "/")
    assert (status, headers["Location"]) == (307, f"{far}/"), (status, headers)
    application.picture("network", window=True)
    press(switch())
    until(lambda: not for_others() and switch().value == "0", "a window without the address for others")
    until(client.state, "an answer here")
    assert listens(line) and not listens(away) and not answers(far)


def window(application):
    """Closed, and opened again with another double click. Ended from the menu."""
    before = application.running()
    press(next(part for part in look() if part.subrole == "AXCloseButton"))
    until(lambda: not look(), "a closed window")
    assert health()
    application.open()
    until(lambda: HERE in texts(), "the window again")
    assert application.running() == before
    application.end()


def awake():
    """What the application itself says to macOS against going to sleep. An open card does too, in the name of macOS."""
    return next((line.strip() for line in run("pmset", "-g", "assertions").stdout.splitlines() if "The studio is at work" in line and "Idle" in line), None)


def recording(application):
    """It asks before it ends a recording, and keeps what was recorded."""
    application.end()
    application.open(GEEKNET_TEST_CARD="1")
    client = application.enter()
    client.do("create", name="A song", client="", rate=RATE, tempo=120, beats=4)
    client.do("add_track", name="Voice")
    client.do("track", track=client.project()["tracks"][0]["id"], name="Voice", inputs=[0], armed=True, monitor=False)
    card = next(card["id"] for card in client.whole()["cards"] if card["id"] == "test")
    client.do("card", input=card, output=card, buffer=512)
    client.until(lambda state: (state["whole"]["card"] or {}).get("output") == card, 60, "the test card")
    assert not awake(), awake()
    client.do("record", **{"from": 0})
    client.until(lambda state: state["now"].get("recording") and state["now"]["position"] > RATE, 60, "a recording")
    print(until(awake, "a Mac that stays awake", 10))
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


def asked(application):
    """As long as nobody answers macOS the card stays closed, and the studio says what it waits for. After the yes it is
    opened, so this comes before a part that chooses another card, which is not there later."""
    application.end()
    run("tccutil", "reset", "Microphone", NAME)
    application.open()
    application.enter()
    until(lambda: notes(application) == ["microphones_asked"], "that macOS asks")
    # "Don't Allow" is the last, and macOS 15 has one without a name before them.
    question = lambda: sorted(buttons(QUESTIONS), key=lambda button: (not button.title, button.title.startswith("Don")))
    try:
        until(question, "the question", 60)
    except AssertionError:
        print("    the question itself does not come onto this screen")
        quit_it()
        application.gone()
        # It goes on waiting for an answer, and macOS lets no program open a card before that, also the other tests'.
        print(run("sudo", "-n", "killall", "-9", "tccd"))
    else:
        application.picture("microphones")
        press(question()[0])
        until(lambda: not notes(application), "a studio that knows of the yes")
        began = time.monotonic()
        application.client.until(lambda state: state["now"].get("card"), 60, "an open card")
        print(f"    an open card: {time.monotonic() - began:.1f} s")
        quit_it()
    application.gone()
    answer(True)
    application.open()
    application.enter()
    application.client.until(lambda state: state["now"].get("card"), 60, "an open card after a yes")
    quit_it()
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
        until(for_others, "an address for others")
        application.picture(f"{language}-network", window=True)
        quit_it()
        application.gone()
    run("defaults", "delete", NAME, "AppleLanguages")


def main():
    archive, folder, only = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve(), sys.argv[3:]
    assert not DATA.exists(), f"{DATA} belongs to somebody"
    folder.mkdir(parents=True)
    application, failed = Application(archive, folder), []
    answer(True)
    for part in (first, microphones, network, window, asked, recording, twice, languages):
        if only and part.__name__ not in only:
            continue
        print(part.__name__, flush=True)
        try:
            part(application)
        except Exception:       # the next ones may still have something to tell
            failed.append(part.__name__)
            traceback.print_exc()
            application.picture(f"{part.__name__}-failed")
            for whose in (APPLICATION, QUESTIONS):
                try:
                    print(*look(whose), sep="\n", flush=True)
                except (OSError, subprocess.TimeoutExpired) as error:
                    print(error, flush=True)
            if part is first:
                break
            [run("kill", one) for one in application.running()]
            time.sleep(5)
            answer(True)
            if part in (microphones, network):
                application.open()
                application.enter()
    for one in application.running():
        run("kill", one)
    sys.exit(f"failed: {', '.join(failed)}" if failed else 0)


if __name__ == "__main__":
    main()
