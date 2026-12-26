"""Installs the studio on Windows as a person does, and works with its window and with the questions that it asks. It takes
the screen, the browser and the folder "GeekNet Recording" at home, so it is for a computer that nobody uses: GitHub's.

    python -B tests/desktop.py GeekNet-Recording-Windows.exe FOLDER [PART ...]

FOLDER gets the pictures. PART is for only some of what follows, such as "installed first". Every button is pressed with the
mouse, and what stands in a window is read from it."""

import base64
import ctypes
import http.client
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import time
import traceback
import winreg
import zlib
from collections import namedtuple
from ctypes import wintypes
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from client import Client, Refused
from test_plugs import CODE as PLUG, test_plug

NAME = "GeekNet Recording"
DATA = Path(os.environ["USERPROFILE"]) / NAME
PLACE = Path(os.environ["LOCALAPPDATA"]) / "Programs" / NAME
START_MENU = Path(os.environ["APPDATA"]) / f"Microsoft/Windows/Start Menu/Programs/{NAME}.lnk"
DESKTOP = Path(os.environ["USERPROFILE"]) / f"Desktop/{NAME}.lnk"
PLUG_FILE = Path(os.environ["LOCALAPPDATA"]) / "Programs/Common/CLAP/GeekNet test.clap"
REMOVAL = rf"Software\Microsoft\Windows\CurrentVersion\Uninstall\{NAME}"
OWN = rf"Software\{NAME}"
MICROPHONES = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone"
HERE = "http://localhost:8490"
CODE = r"[A-Z0-9]{4}-[A-Z0-9]{4}"
PASSWORD = "a password for tests"
RATE = 48_000
LANGUAGES = {"English": 1033, "עברית": 1037, "العربية": 1025}
PLAIN = {"English": "English", "עברית": "Hebrew", "العربية": "Arabic"}     # for the names of the pictures

user, kernel, gdi = (ctypes.WinDLL(name, use_last_error=True) for name in ("user32", "kernel32", "gdi32"))
user.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))      # or Windows would not tell the real places
EACH = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
for function, gives in ((user.FindWindowW, wintypes.HWND), (user.GetAncestor, wintypes.HWND), (user.GetForegroundWindow, wintypes.HWND), (user.GetDC, wintypes.HDC),
                        (gdi.CreateCompatibleDC, wintypes.HDC), (gdi.CreateCompatibleBitmap, wintypes.HBITMAP), (gdi.SelectObject, wintypes.HGDIOBJ), (kernel.OpenProcess, wintypes.HANDLE)):
    function.restype = gives
user.SendMessageTimeoutW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, ctypes.c_void_p, wintypes.UINT, wintypes.UINT, ctypes.c_void_p]
gdi.SelectObject.argtypes = [wintypes.HDC, wintypes.HGDIOBJ]
gdi.BitBlt.argtypes = [wintypes.HDC, *[ctypes.c_int] * 4, wintypes.HDC, *[ctypes.c_int] * 2, wintypes.DWORD]
gdi.GetDIBits.argtypes = [wintypes.HDC, wintypes.HBITMAP, wintypes.UINT, wintypes.UINT, ctypes.c_void_p, ctypes.c_void_p, wintypes.UINT]
for function in (gdi.DeleteDC, gdi.DeleteObject, kernel.CloseHandle, kernel.TerminateProcess):
    function.argtypes = [wintypes.HANDLE] if function is not kernel.TerminateProcess else [wintypes.HANDLE, wintypes.UINT]
gdi.CreateCompatibleDC.argtypes, gdi.CreateCompatibleBitmap.argtypes = [wintypes.HDC], [wintypes.HDC, ctypes.c_int, ctypes.c_int]
user.ReleaseDC.argtypes = [wintypes.HWND, wintypes.HDC]
kernel.QueryFullProcessImageNameW.argtypes = [wintypes.HANDLE, wintypes.DWORD, wintypes.LPWSTR, ctypes.POINTER(wintypes.DWORD)]

Part = namedtuple("Part", "handle kind text number shown on place")
WM_CLOSE, WM_GETTEXT, WM_QUERYENDSESSION, WM_ENDSESSION, CB_GETCOUNT, CB_GETLBTEXT, CB_SETCURSEL, BM_GETCHECK = 0x10, 0x0D, 0x11, 0x16, 0x146, 0x148, 0x14E, 0xF0


# ---------------------------------------------------------------- windows

def tell(handle, message, more=0, most=None, seconds=5):
    """What a window answers."""
    answer = ctypes.c_ssize_t()
    if not user.SendMessageTimeoutW(handle, message, more, most, 2, seconds * 1000, ctypes.byref(answer)):
        raise OSError(f"a window does not answer: {message:#x}")
    return answer.value


def text(handle):
    place = ctypes.create_unicode_buffer(4000)
    tell(handle, WM_GETTEXT, len(place), place)
    return place.value


def place(handle):
    found = wintypes.RECT()
    user.GetWindowRect(handle, ctypes.byref(found))
    return found.left, found.top, found.right, found.bottom


def part(handle):
    kind = ctypes.create_unicode_buffer(200)
    user.GetClassNameW(handle, kind, len(kind))
    return Part(handle, kind.value, text(handle), user.GetDlgCtrlID(handle), bool(user.IsWindowVisible(handle)), bool(user.IsWindowEnabled(handle)), place(handle))


def windows(inside=None):
    """Those on the screen, or all parts of one of them."""
    found = []
    each = EACH(lambda handle, _: found.append(handle) or True)
    if inside:
        user.EnumChildWindows(inside, each, 0)
    else:
        user.EnumWindows(each, 0)
    parts = []
    for handle in found:
        try:
            parts.append(part(handle))
        except OSError:
            pass        # it has gone, or its program is busy
    return [one for one in parts if one.shown]


def whose(handle):
    """The number of the program that a window belongs to."""
    number = wintypes.DWORD()
    user.GetWindowThreadProcessId(wintypes.HWND(handle), ctypes.byref(number))
    return number.value


def window():
    """That of the studio, also when it is hidden."""
    return user.FindWindowW("GeekNetRecording", None)


def look():
    return windows(window()) if window() and user.IsWindowVisible(window()) else []


def texts():
    return [one.text for one in look() if one.kind in ("Static", "Edit") and one.text]


def switch():
    return next(one for one in look() if one.kind == "Button" and "network" in one.text)


def dialog(kind="#32770"):
    """A question of the studio, or a page of the installer."""
    return next(one for one in windows() if one.kind == kind and NAME in one.text)


def button(inside, words):
    return next(one for one in windows(inside) if one.kind == "Button" and one.text.replace("&", "") == words and one.on)


def raise_it(handle):
    """Before everything else, but only for this moment."""
    for where in (-1, -2):
        user.SetWindowPos(wintypes.HWND(handle), ctypes.c_void_p(where), 0, 0, 0, 0, 0x13)
    time.sleep(0.3)


def scene(program):
    """All that is seen of a program."""
    return [(one.handle, one.text, one.on, tell(one.handle, BM_GETCHECK) if one.kind == "Button" else 0) for big in windows() if whose(big.handle) == program for one in (big, *windows(big.handle))]


def press(one, at=None):
    """With the mouse, in the middle or somewhere else. Whoever presses and sees that nothing happens presses again."""
    top = user.GetAncestor(wintypes.HWND(one.handle), 2)
    before = scene(whose(top))
    for times in range(1, 4):
        raise_it(top)
        left, top_edge, right, bottom = place(one.handle)
        x, y = at(left, top_edge, right, bottom) if at else ((left + right) // 2, (top_edge + bottom) // 2)
        # Each of the three says where the mouse is, or Wine presses at the place where it was before.
        for what in (0x8001, 0x8003, 0x8005):
            user.mouse_event(what, x * 65536 // user.GetSystemMetrics(0) + 1, y * 65536 // user.GetSystemMetrics(1) + 1, 0, 0)
            time.sleep(0.1)
        end = time.monotonic() + 3
        while time.monotonic() < end:
            time.sleep(0.1)
            try:
                if scene(whose(top)) != before:
                    return
            except OSError:
                return      # it is busy with what was pressed
        print(f"    nothing happened after {times} presses of {one.text!r}", flush=True)


# ---------------------------------------------------------------- the computer

def run(*command, most=120, **more):
    return subprocess.run([str(word) for word in command], capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=most, check=False, **more)


def written(place, name, root=winreg.HKEY_CURRENT_USER):
    try:
        with winreg.OpenKey(root, place) as key:
            return winreg.QueryValueEx(key, name)[0]
    except OSError:
        return None


def write(place, name, value):
    with winreg.CreateKey(winreg.HKEY_CURRENT_USER, place) as key:
        winreg.SetValueEx(key, name, 0, winreg.REG_SZ, value)


def running():
    """The numbers of all programs that run from where it is installed."""
    numbers, size, found = (wintypes.DWORD * 4096)(), wintypes.DWORD(), []
    ctypes.WinDLL("psapi").EnumProcesses(numbers, ctypes.sizeof(numbers), ctypes.byref(size))
    for number in numbers[:size.value // 4]:
        if handle := kernel.OpenProcess(0x1000, False, number):
            name, length = ctypes.create_unicode_buffer(1000), wintypes.DWORD(1000)
            if kernel.QueryFullProcessImageNameW(handle, 0, name, ctypes.byref(length)) and Path(name.value).parent == PLACE:
                found.append(number)
            kernel.CloseHandle(handle)
    return found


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


def until(check, what, seconds=60):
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
        time.sleep(0.2)


class Computer:
    def __init__(self, installer, folder):
        self.installer, self.folder, self.count = installer, folder, 0
        self.client = Client(HERE)

    def picture(self, name, handle=None):
        """Of a window, or of the whole screen. Nothing is drawn smaller, so it shows how sharp it is."""
        self.count += 1
        if handle:
            raise_it(handle)
            time.sleep(0.3)     # until it has drawn itself
        left, top, right, bottom = place(handle) if handle else (0, 0, user.GetSystemMetrics(0), user.GetSystemMetrics(1))
        wide, high = right - left, bottom - top
        screen = user.GetDC(None)
        memory, bitmap = gdi.CreateCompatibleDC(screen), gdi.CreateCompatibleBitmap(screen, wide, high)
        before = gdi.SelectObject(memory, bitmap)
        gdi.BitBlt(memory, 0, 0, wide, high, screen, left, top, 0x40CC0020)
        gdi.SelectObject(memory, before)
        dots = ctypes.create_string_buffer(wide * high * 4)
        gdi.GetDIBits(memory, bitmap, 0, high, dots, struct.pack("<IiiHHIIiiII", 40, wide, -high, 1, 32, 0, 0, 0, 0, 0, 0), 0)
        gdi.DeleteObject(bitmap)
        gdi.DeleteDC(memory)
        user.ReleaseDC(None, screen)
        rows, dots = bytearray(), dots.raw
        for row in range(high):
            blue_first, red_first = dots[row * wide * 4:(row + 1) * wide * 4], bytearray(wide * 3)
            for colour in range(3):
                red_first[colour::3] = blue_first[2 - colour::4]
            rows += b"\0" + red_first
        chunk = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
        for language in LANGUAGES:
            name = name.replace(language, PLAIN[language])
        file = self.folder / f"{self.count:02}-{name}.png"
        file.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", wide, high, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(bytes(rows), 9)) + chunk(b"IEND", b""))
        print(f"{file.name}, a PNG in base64:", base64.b64encode(file.read_bytes()).decode(), flush=True)

    def open(self, **settings):
        """With a double click in the Start menu, or with settings for a test."""
        if settings:
            subprocess.Popen([PLACE / f"{NAME}.exe"], env={**os.environ, **settings})
        else:
            os.startfile(START_MENU)

    def enter(self):
        """Signs in again. With the codes for a lost phone, because each of the others is good for half a minute."""
        until(health, "the studio")
        if self.client.recovery:
            ticket = self.client.post("login", {"name": "dana", "password": PASSWORD})["ticket"]
            self.client.post("code", {"ticket": ticket, "code": self.client.recovery.pop()})
            return self.client
        while True:
            try:
                return self.client.sign_in("dana", PASSWORD)
            except Refused as error:
                assert error.code == "bad_code", error
                time.sleep(31)

    def begin(self, **settings):
        """Whatever was before: the studio runs with these settings, and somebody is signed in."""
        self.end()
        self.open(**settings)
        self.enter()
        self.ready()
        return self.client

    def ready(self):
        until(health, "the studio")
        return until(lambda: next(one for one in look() if one.text == "Open the studio" and one.on), "its window")

    def gone(self):
        until(lambda: not running(), "the end of all its programs")
        assert not health()

    def end(self):
        if window() and running():
            press(next(one for one in look() or self.show() if one.text == "Stop the studio"))
        self.gone()

    def show(self):
        self.open()
        return until(look, "the window")

    # ------------------------------------------------------------ the installer

    def through(self, language, program=None):
        """The pages of the installer or of the removal, from the first one to the last. Gives back the last."""
        subprocess.Popen([program or self.installer])
        if not program:
            box = until(lambda: next(one for one in windows(dialog().handle) if one.kind == "ComboBox"), "the question about the language")
            names = []
            for number in range(tell(box.handle, CB_GETCOUNT)):
                name = ctypes.create_unicode_buffer(200)
                tell(box.handle, CB_GETLBTEXT, number, name)
                names.append(name.value)
            assert sorted(names) == sorted(LANGUAGES), names
            tell(box.handle, CB_SETCURSEL, names.index(language))
            self.picture(f"{language}-language", dialog().handle)
            press(next(one for one in windows(dialog().handle) if one.kind == "Button" and one.number == 1))
        big = until(lambda: next(one for one in windows(dialog().handle) if one.kind == "Static" and len(one.text) > 60) and dialog(), "the first page")
        self.tell_all(big)
        self.picture(f"{language}-{'removal' if program else 'installer'}", big.handle)
        press(next(one for one in windows(big.handle) if one.kind == "Button" and one.number == 1))
        return big

    @staticmethod
    def tell_all(page):
        print(*(f"      {one.kind}: {one.text!r}" for one in windows(page.handle) if one.text), sep="\n", flush=True)

    def last_page(self, language, boxes, what):
        """Waits for it, and gives back the boxes on it and its button."""
        def found():
            parts = [one for one in windows(dialog().handle) if one.kind == "Button"]
            ticks = [one for one in parts if one.number not in (1, 2, 3)]
            return len(ticks) == boxes and [*ticks, next(one for one in parts if one.number == 1 and one.on)]
        parts = until(found, what, 180)
        self.tell_all(dialog())
        self.picture(f"{language}-{what.replace(' ', '-')}", dialog().handle)
        return parts


# ---------------------------------------------------------------- what is tried

def installed(computer):
    """For the first time, in English, and opened from its last page."""
    assert not PLACE.exists()
    computer.through("English")
    now, icon, finish = computer.last_page("English", 2, "the end of the installation")
    assert [tell(one.handle, BM_GETCHECK) for one in (now, icon)] == [1, 1], (now, icon)
    press(finish)
    computer.ready()
    assert sorted(one.name for one in PLACE.iterdir()) == [f"{NAME}.exe", "geeknet-recording.exe", "uninstall.exe"], list(PLACE.iterdir())
    assert START_MENU.exists() and DESKTOP.exists()
    version = run(PLACE / "geeknet-recording.exe", "version").stdout.strip()
    print("   ", {name: written(REMOVAL, name) for name in ("DisplayName", "DisplayVersion", "Publisher", "EstimatedSize", "UninstallString")}, version)
    assert written(REMOVAL, "DisplayVersion") in version and written(OWN, "Language") == "1033"


def first(computer):
    """The code is in the window, and the browser gets it."""
    code = until(lambda: [one for one in texts() if re.fullmatch(CODE, one)], "the setup code in the window")[0]
    assert HERE in texts(), texts()
    computer.picture("window", window())
    browser = until(lambda: next(one for one in windows() if one.kind == "Chrome_WidgetWin_1" and "GeekNet" in one.text), "the page in the browser", 120)
    print("   ", browser.text)
    computer.picture("browser")
    computer.client.set_up(code, "dana", PASSWORD)
    until(lambda: texts() and code not in texts(), "a window without the code")


def notes(computer):
    return [note["code"] for note in computer.client.whole()["notes"] if note["code"].startswith("windows")]


def blocked():
    return [one for one in texts() if "blocks the microphones" in one]


def test_card(client):
    client.until(lambda state: "test" in [card["id"] for card in state["whole"]["cards"]], 30, "the test card in the list")
    client.do("card", input="test", output="test", buffer=512)
    client.until(lambda state: (state["whole"]["card"] or {}).get("output") == "test", 60, "the test card")


def microphones(computer):
    """Blocked in the settings of Windows and let in again, while the studio runs, and blocked when it starts."""
    client = computer.begin(GEEKNET_TEST_CARD="1")
    test_card(client)
    assert not blocked() and not notes(computer), notes(computer)
    microphone = lambda: (client.whole()["card"] or {"input": "no card"})["input"]
    hears = lambda: microphone() == "test"
    until(hears, "a card with its microphone")
    write(MICROPHONES, "Value", "Deny")
    until(blocked, "that they are blocked")
    until(lambda: microphone() is None and notes(computer) == ["windows_blocks"], "a card without its microphone")
    assert [one.text for one in look() if one.kind == "Button"][0] == "Open settings", look()
    computer.picture("blocked", window())
    computer.begin(GEEKNET_TEST_CARD="1")
    until(blocked, "that they are still blocked")
    until(lambda: microphone() is None and notes(computer) == ["windows_blocks"], "a card without its microphone")
    write(MICROPHONES, "Value", "Allow")
    until(lambda: look() and not blocked(), "a window that does not say it any more")
    until(lambda: hears() and not notes(computer), "a card with its microphone again")


def for_others():
    """What the window says about where they find this computer."""
    return [one for one in texts() if re.fullmatch(r"https://[0-9.]+:8490", one)]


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


def network(computer):
    """Switched on and off in the window, while somebody works in the browser of this computer and on a tablet."""
    client = computer.client if health() else computer.begin()
    line = client.live()
    assert tell(switch().handle, BM_GETCHECK) == 0
    press(switch())
    far = until(for_others, "an address for others")[0]
    until(lambda: answers(far), "an answer there")
    assert HERE in texts() and tell(switch().handle, BM_GETCHECK) == 1, texts()
    assert client.state() and listens(line)     # the page that was open goes on
    tablet = Client(far)
    tablet.cookie = f"__Host-{client.cookie}"
    away = tablet.live()
    assert listens(away)
    computer.picture("network", window())
    computer.picture("network-screen")
    print("   ", *(f"{one.kind}: {one.text}" for one in windows() if one.text), sep="\n    ")
    press(switch())
    until(lambda: look() and not for_others() and tell(switch().handle, BM_GETCHECK) == 0, "a window without the address for others")
    until(client.state, "an answer here")
    assert listens(line) and not listens(away) and not answers(far)


def closed(computer):
    """The window is closed and the studio goes on. It is opened again from the Start menu, and by the icon beside the clock."""
    computer.ready() if health() else computer.begin()
    before = sorted(running())
    press(Part(window(), "", "", 0, True, True, None), lambda left, top, right, bottom: (right - 24, top + 16))       # the X
    until(lambda: window() and not user.IsWindowVisible(window()), "a closed window")
    assert health()
    computer.open()
    until(lambda: HERE in texts(), "the window again")
    until(lambda: sorted(running()) == before, "one studio")
    press(Part(window(), "", "", 0, True, True, None), lambda left, top, right, bottom: (right - 24, top + 16))
    until(lambda: not user.IsWindowVisible(window()), "a closed window")
    user.PostMessageW(wintypes.HWND(window()), 0x8002, 0, 0x400 | 1 << 16)      # as Windows tells of a press on the icon
    until(lambda: HERE in texts(), "the window from the icon")
    computer.end()


def records(computer):
    """A song with a voice, and a recording that runs. Gives back how many there were before."""
    client = computer.client
    if not client.whole()["current"]:
        client.do("create", name="A song", client="", rate=RATE, tempo=120, beats=4)
        client.do("add_track", name="Voice")
        client.do("track", track=client.project()["tracks"][0]["id"], name="Voice", inputs=[0], armed=True, monitor=False)
    test_card(client)
    takes = len(client.project()["tracks"][0]["takes"])
    client.do("record", **{"from": 0})
    client.until(lambda state: state["now"].get("recording") and state["now"]["position"] > RATE, 60, "a recording")
    return takes


def kept(computer, takes):
    """After the studio was opened again: one take more, and it is not empty."""
    client = computer.client
    if not client.whole()["current"]:
        client.do("open", id=client.get("projects")["projects"][0]["id"])
    found = client.project()["tracks"][0]["takes"]
    assert len(found) == takes + 1 and all(take["length"] > RATE for take in found), found
    print(f"    the last of {len(found)} recordings has {found[-1]['length'] / RATE:.1f} seconds")


def awake():
    """What Windows says about who keeps the computer awake. It tells administrators only."""
    said = run("powercfg", "/requests")
    return said.returncode or NAME in said.stdout.split("AWAYMODE:")[0]


def question():
    return next(one for one in windows() if one.kind == "#32770" and one.text == NAME)


def recording(computer):
    """It asks before it ends a recording, and keeps what was recorded."""
    client = computer.begin(GEEKNET_TEST_CARD="1")
    takes = records(computer)
    until(awake, "a computer that stays awake", 10)
    press(next(one for one in look() if one.text == "Stop the studio"))
    asks = until(question, "a question")
    computer.tell_all(asks)
    computer.picture("question", asks.handle)
    press(button(asks.handle, "Go on recording"))
    until(lambda: not user.IsWindow(wintypes.HWND(asks.handle)), "the question answered")
    assert client.state()["now"].get("recording")
    press(next(one for one in look() if one.text == "Stop the studio"))
    press(button(until(question, "the question again").handle, "Stop the studio"))
    computer.gone()
    computer.begin(GEEKNET_TEST_CARD="1")
    kept(computer, takes)


def signs_out(computer):
    """Whoever signs out of Windows, or turns it off, while something is recorded: Windows asks them, and then the
    recording is put away before everything ends. Windows itself says the same to the window as this test."""
    computer.begin(GEEKNET_TEST_CARD="1")
    handle = window()
    assert tell(handle, WM_QUERYENDSESSION, 0, 0x80000000) == 1
    takes = records(computer)
    until(lambda: tell(handle, WM_QUERYENDSESSION, 0, 0x80000000) == 0, "a window that asks Windows to wait", 5)
    tell(handle, WM_ENDSESSION, 1, 0x80000000, 20)
    assert not health()
    computer.gone()
    computer.begin(GEEKNET_TEST_CARD="1")
    kept(computer, takes)


def twice(computer):
    """A studio that runs already is left alone."""
    computer.ready() if health() else computer.begin()
    done = run(PLACE / "geeknet-recording.exe", "run")
    assert done.returncode == 1 and "running already" in done.stdout + done.stderr, done
    computer.end()
    other = subprocess.Popen([PLACE / "geeknet-recording.exe", "run"], stdout=subprocess.DEVNULL, creationflags=subprocess.CREATE_NO_WINDOW)
    until(health, "a studio in a terminal")
    computer.open()
    says = until(question, "that it runs already")
    computer.picture("already", says.handle)
    press(button(says.handle, "Close"))
    until(lambda: running() and window() is None, "the end of the second one")
    assert health()
    done = run(PLACE / "geeknet-recording.exe", "quit")     # it has no window that could ask whoever records
    assert done.returncode == 1 and "in a terminal" in done.stderr and health(), done
    other.kill()
    other.wait(20)
    computer.gone()


def plugs(computer):
    """One that lies where the installers of other makers put them for one person is found, and works in a song. The song
    stays open, and the next part stops the studio with it."""
    PLUG_FILE.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy(test_plug(), PLUG_FILE)
    client = computer.begin(GEEKNET_TEST_CARD="1")
    client.until(lambda state: state["looking"] is None and state["whole"]["shelf"] and state["whole"]["shelf"]["working"] == 3, 60, "the plug-ins of the file")
    print("   ", [(folder["kind"], folder["path"]) for folder in client.get("plugs")["folders"]])
    client.do("create", name="With a plug-in", client="", rate=RATE, tempo=120, beats=4)
    client.do("add_track", name="Voice")
    plug = client.do("add_plug", track=client.project()["tracks"][0]["id"], kind="clap", code=PLUG)["id"]
    client.until(lambda state: state["whole"]["plugs"].get(str(plug), {}).get("state") == "ready", 30, "the plug-in in the song")


def updated(computer):
    """The same installer again, in Hebrew, while something is recorded and while nothing is."""
    computer.begin(GEEKNET_TEST_CARD="1")
    takes = records(computer)
    DESKTOP.unlink(missing_ok=True)
    computer.through("עברית")
    asks = until(lambda: next(one for one in windows() if one.kind == "#32770" and one.text == NAME and any(part.text == "Go on recording" for part in windows(one.handle))), "the question of the studio")
    press(button(asks.handle, "Go on recording"))
    says = until(lambda: next(one for one in windows() if one.kind == "#32770" and any("האולפן ממשיך לפעול" in part.text for part in windows(one.handle))), "what the installer says about it")
    computer.tell_all(says)
    computer.picture("עברית-goes-on", says.handle)
    assert computer.client.state()["now"].get("recording")
    computer.client.do("stop")
    computer.client.until(lambda state: not state["recording"], 15, "the end of the recording")
    press(next(one for one in windows(says.handle) if one.kind == "Button" and one.number == 4))     # again
    now, icon, finish = computer.last_page("עברית", 2, "the end of the installation")
    assert [tell(one.handle, BM_GETCHECK) for one in (now, icon)] == [1, 0], (now, icon)       # the icon was taken away
    press(finish)
    computer.enter()
    until(lambda: any("האולפן פועל" in one for one in texts()), "a window in Hebrew")
    computer.picture("עברית-window", window())
    kept(computer, takes)
    assert not DESKTOP.exists()


def languages(computer):
    """The window speaks the language of the installer."""
    for name, code, others, stop in (("עברית", "קוד ההגדרה", "ברשת", "עצירת האולפן"), ("العربية", "رمز الإعداد", "الشبكة", "إيقاف الاستوديو")):
        run(PLACE / "geeknet-recording.exe", "quit")
        computer.gone()
        shutil.rmtree(DATA)
        write(OWN, "Language", str(LANGUAGES[name]))
        computer.open()
        until(lambda: any(code in one for one in texts()), f"the setup code in {name}")
        computer.picture(f"{name}-code", window())
        press(next(one for one in look() if one.kind == "Button" and others in one.text))
        until(for_others, "an address for others")
        computer.picture(f"{name}-network", window())
        press(next(one for one in look() if one.text == stop))
        computer.gone()


def removed(computer):
    """In Arabic, with the studio running. The recordings stay."""
    computer.open()
    until(health, "the studio")
    time.sleep(2)       # until it has opened the browser, which stays open and must not hold the folder of the program
    computer.through("العربية", PLACE / "uninstall.exe")
    finish, = computer.last_page("العربية", 0, "the end of the removal")
    press(finish)
    until(lambda: not PLACE.exists(), "a computer without it")
    computer.gone()
    assert not START_MENU.exists() and not DESKTOP.exists() and written(REMOVAL, "DisplayName") is None and written(OWN, "Language") is None
    assert DATA.exists() and any(DATA.iterdir()), DATA


PARTS = (installed, first, microphones, network, closed, recording, signs_out, twice, plugs, updated, languages, removed)


def main():
    installer, folder, only = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve(), sys.argv[3:]
    assert not DATA.exists(), f"{DATA} belongs to somebody"
    folder.mkdir(parents=True, exist_ok=True)
    computer, failed = Computer(installer, folder), []
    for part in PARTS:
        if only and part.__name__ not in only:
            continue
        print(part.__name__, flush=True)
        try:
            part(computer)
        except Exception:       # the next ones may still have something to tell
            failed.append(part.__name__)
            traceback.print_exc()
            sys.stderr.flush()
            computer.picture(f"{part.__name__}-failed")
            for one in windows():
                if NAME in one.text:
                    print(one)
                    computer.tell_all(one)
            if part is installed or part is first:
                break
            for number in {*running(), *(whose(one.handle) for one in windows() if one.kind == "#32770" and NAME in one.text)}:
                handle = kernel.OpenProcess(1, False, number)
                kernel.TerminateProcess(handle, 1)
                kernel.CloseHandle(handle)
            time.sleep(2)
            write(MICROPHONES, "Value", "Allow")
    PLUG_FILE.unlink(missing_ok=True)
    sys.exit(f"failed: {', '.join(failed)}" if failed else 0)


if __name__ == "__main__":
    main()
