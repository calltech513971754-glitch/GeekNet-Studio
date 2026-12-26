"""Every page in a real browser, as a person sees it: what is cut or lies on something else, words that are missing, and
faults of the pages; and a hand that plays the keys and listens to files. The browser is steered through WebDriver, which
comes with it: with Safari on a Mac, and with Chrome and Firefox on GitHub's computers. Firefox plays nothing without a
sound card, or a pulseaudio that acts as if there was one.

    python3 -B tests/pages.py safari|by-hand|chrome|firefox|webkit [FOLDER]

FOLDER gets the pictures. PROGRAM=file names the program. Safari has to allow it once: sudo safaridriver --enable.
"by-hand" is Safari without its driver, for a Mac that nobody uses at that moment: tests/by_hand.py says how. "webkit" is
the engine of Safari on Linux, WebKitGTK, whose bars for scrolling take room, as they do on a Mac with a mouse. It needs a
screen, such as the one of xvfb-run."""

import base64
import json
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from by_hand import Hands
from client import Client, one_time_code
from test_whole import PASSWORD, RATE, Studio, sound, style_file

# The program that steers it, its port, and what it is told. Two of them can work at the same time.
DRIVERS = {
    "safari": (["safaridriver", "--port", "{}"], 18591, {}),
    "by-hand": ([], 18595, {}),
    "chrome": (["chromedriver", "--port={}"], 18592, {"goog:chromeOptions": {"args": ["--headless=new", "--no-sandbox"]}}),
    "firefox": (["geckodriver", "--port", "{}"], 18593, {"moz:firefoxOptions": {"args": ["-headless"]}}),
    "webkit": (["WebKitWebDriver", "--port={}"], 18594, {"browserName": "MiniBrowser", "webkitgtk:browserOptions": {"binary": "/usr/lib/x86_64-linux-gnu/webkit2gtk-4.1/MiniBrowser", "args": ["--automation"]}}),
}
# A computer, two tablets, and a phone upright and lying. A language for each, or it takes for ever.
SIZES = (("he", 1440, 900), ("ar", 1024, 768), ("en", 800, 1000), ("he", 390, 844), ("en", 844, 390))
# A rhythm of two parts, as a KORG writes it. The first one has two chord variations.
DRUMS = [(step * 192, 10, 36 if step % 4 == 0 else 38 if step % 4 == 2 else 42, 110 if step % 4 == 0 else 80, 90) for step in range(8)]
STYLE = style_file([("v1cv1", 1, [*DRUMS, (0, 9, 36, 100, 700), (768, 9, 43, 90, 700), (0, 12, 60, 80, 300), (0, 12, 64, 80, 300), (768, 12, 67, 80, 300)]), ("v1cv2", 1, DRUMS), ("e1cv1", 2, [*DRUMS, (0, 9, 36, 100, 1500)])])
TABS = "main .sections button, main .desk .tabs button, main .page-tabs button"

# What a person would call broken. Whatever may be moved sideways on purpose is left out.
FAULTS = """() => {
  const found = [], places = [document.querySelector(".studio") ?? document.querySelector("main"), ...document.querySelectorAll("dialog[open]")];
  const all = (what) => places.flatMap((place) => [...place.querySelectorAll(what)]), side = document.scrollingElement.scrollWidth - innerWidth;
  const name = (one) => (one.textContent.trim() || one.ariaLabel || one.title || one.className || one.tagName).slice(0, 30);
  if (side > 0) found.push(`the page moves sideways by ${side}`);
  const seen = document.scrollingElement, lowest = Math.max(...all("h1, h2, h3, p, li, td, label, input, select, button, img, svg, canvas").map((one) => one.getBoundingClientRect().bottom + scrollY));
  // The row that plays lies on the end of its page, so only the pages before it can tell.
  if (!document.querySelector(".transport") && seen.scrollHeight > seen.clientHeight + 1 && lowest <= seen.clientHeight) found.push(`the page moves down by ${seen.scrollHeight - seen.clientHeight}, and nothing is there`);
  for (const word of places.flatMap((place) => place.innerText.split(/\\s+/))) if (/^(undefined|null|NaN|\\[object)|^[a-z]+_[a-z_]+$|\\{\\w*\\}/.test(word)) found.push(`a word is missing: ${word}`);
  for (const one of all("button, a, label, h1, h2, h3, th, legend")) {
    const style = getComputedStyle(one);
    if (one.clientWidth && one.scrollWidth > one.clientWidth + 1 && style.overflowX === "visible" && style.display !== "inline" && !one.closest(".map, .ruler, .timeline, table, .tabs"))
      found.push(`too long: ${name(one)}, ${one.scrollWidth} in ${one.clientWidth}`);
  }
  // Between Hebrew and Arabic words a number may land behind its unit.
  const range = document.createRange(), box = (node, at) => { range.setStart(node, at); range.setEnd(node, at + 1); return range.getBoundingClientRect(); };
  for (const place of places) {
    const texts = document.createTreeWalker(place, NodeFilter.SHOW_TEXT);
    while (texts.nextNode()) for (const match of texts.currentNode.data.matchAll(/[−-]?\\d[\\d.,]*\\s?(kHz|Hz|dB|ms|GB|MB|KB|BPM|bit)\\b/g)) {
      const [number, unit] = [match.index, match.index + match[0].length - match[1].length].map((at) => box(texts.currentNode, at));
      if (number.width && unit.width && Math.abs(number.top - unit.top) < 4 && number.left > unit.left) found.push(`turned round: ${match[0]}`);
    }
    // The sign stands after its name, and a Hebrew prefix on the line of its English word.
    for (texts.currentNode = place; texts.nextNode();) for (const match of texts.currentNode.data.matchAll(/[A-Za-z]®|[א-ת]-\u2060?[A-Za-z]/g)) {
      const [first, last] = [match.index, match.index + match[0].length - 1].map((at) => box(texts.currentNode, at));
      if (first.width && last.width && (match[0].endsWith("®") ? last.left < first.left : Math.abs(first.top - last.top) > 4)) found.push(`torn apart: ${texts.currentNode.data.slice(match.index, match.index + 12)}`);
    }
  }
  // A number stands behind its word, wherever the names around them begin, and the ending of a file behind its name.
  for (const place of places) {
    const texts = document.createTreeWalker(place, NodeFilter.SHOW_TEXT);
    while (texts.nextNode()) for (const match of texts.currentNode.data.matchAll(/([A-Za-z]{2,}|[א-ת\\u0600-\\u06ff]{2,}) [\\u2068\\u200e\\u200f\\u202a]*\\d|[^\\s.]\\.(wav|flac|mp3|mid|zip)\\b/g)) {
      const [first, last] = [match.index, match.index + match[0].length - 1].map((at) => box(texts.currentNode, at));
      if (first.width && last.width && Math.abs(first.top - last.top) < 4 && (last.left < first.left) !== /^[א-ת\\u0600-\\u06ff]{2}/.test(match[0])) found.push(`turned round: ${match[0]}`);
    }
  }
  for (const one of all("select option")) if (getComputedStyle(one.closest("select")).direction === "rtl" && /^[−-]?\\d.*[a-z]/i.test(one.textContent)) found.push(`turned round: ${one.textContent}`);
  for (const row of all(".toolbar, .actions, .transport, .head, .columns")) {
    const parts = [...row.children].map((one) => [one, one.getBoundingClientRect()]).filter(([, box]) => box.width && box.height);
    parts.forEach(([one, a], index) => { for (const [other, b] of parts.slice(index + 1)) if (Math.min(a.right, b.right) - Math.max(a.left, b.left) > 2 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 2) found.push(`on each other: ${name(one)} and ${name(other)}`); });
  }
  // A second is at the same place in the ruler, in every track, in the notes under them and under the line that moves.
  const ruler = document.querySelector(".ruler canvas")?.getBoundingClientRect(), lanes = document.querySelector(".lanes"), line = document.querySelector(".lanes .playhead:not([hidden])");
  for (const lane of document.querySelectorAll(`.lane canvas${innerWidth > 760 ? ", .tune .notes canvas" : ""}`)) {
    const box = lane.getBoundingClientRect(), off = [box.left - ruler.left, box.right - ruler.right].map(Math.round);
    if (off.some(Boolean)) found.push(`${lane.closest(".lane") ? "a track" : "the notes"} beside the ruler: ${off}`);
  }
  if (lanes?.scrollWidth > lanes?.clientWidth) found.push(`the tracks move sideways by ${lanes.scrollWidth - lanes.clientWidth}`);
  if (line && document.querySelector(".clock").textContent.startsWith("00:00.000") && document.querySelector(".song .scroll input").value === "0" && Math.abs(line.getBoundingClientRect().left - ruler.left) > 1) found.push(`the line beside its place: ${line.getBoundingClientRect().left - ruler.left}`);
  return [...new Set(found)].slice(0, 10);
}"""
# The own volumes of a card, as a Mac and as Linux have them. The test card has none.
LEVELS = {"cards": [{"id": "test", "name": "USB Audio CODEC", "levels": [
    {"name": name, "index": 0, "input": input, "volume": volume, "decibels": None, "on": on, "choice": 1 if choices else None, "choices": choices}
    for name, input, volume, on, choices in (("Volume", True, 0.62, True, []), ("1", True, 0.4, None, []), ("Phantom Power 1", True, None, False, []), ("Mic Boost", True, 0.33, None, []), ("Input Source", True, None, None, ["Microphone", "Line in"]),
                                             ("Volume", False, 0.8, True, []), ("Direct Monitor", False, 0.5, True, []), ("Headphone 2", False, 0.71, False, []))]}]}
WATCH = """(levels) => {
  if (window.faults) return;
  window.faults = [];
  performance.setResourceTimingBufferSize(10000);       // it stops counting what was asked for at 250
  const ask = fetch;
  window.fetch = async (where, ...more) => {
    if (where === "/api/levels") return new Response(JSON.stringify(levels));
    const answer = await ask(where, ...more);
    if (!window.midi || !where.startsWith("/api/state")) return answer;
    const state = await answer.json();
    if (state.whole) state.whole.midi = window.midi;
    return new Response(JSON.stringify(state));
  };
  addEventListener("error", (event) => window.faults.push(`${event.message}, ${event.filename}:${event.lineno}`));
  addEventListener("unhandledrejection", (event) => window.faults.push(String(event.reason?.stack ?? event.reason)));
  const play = HTMLMediaElement.prototype.play;
  HTMLMediaElement.prototype.play = function () { window.heard = this; return play.call(this); };
  const request = navigator.wakeLock?.request.bind(navigator.wakeLock);
  if (request) navigator.wakeLock.request = async (kind) => window.light = await request(kind);
}"""


class Stood(Exception):
    """Safari gives its driver no answer, and the page only waits for work. That was so twice in some thousand pictures on
    GitHub's Macs, for half a minute and for more than four, both times in the first minute after Safari began."""


def busy():
    """Whether a page of Safari keeps its process at work, as one does that goes round and round."""
    said = subprocess.run(["ps", "-Ao", "%cpu,comm"], capture_output=True, text=True, check=True).stdout
    return any(float(line.split()[0]) > 50 for line in said.splitlines() if line.endswith("WebKit.WebContent"))


class Browser:
    def __init__(self, name, folder):
        command, port, options = DRIVERS[name]
        self.name, self.folder, self.count, self.place = name, folder, 0, f"http://127.0.0.1:{port}"
        self.output = open(folder / "driver.txt", "wb")     # noqa: SIM115, it lives as long as the driver
        self.driver = subprocess.Popen([word.format(port) for word in command], stdout=self.output, stderr=subprocess.STDOUT)
        self.until(lambda: self.ask("GET", "/status")["ready"], "the driver")
        # Safari may take longer to open than its driver waits for it.
        made = self.until(lambda: self.ask("POST", "/session", capabilities={"alwaysMatch": {"browserName": name, **options}}), "a window of the browser", 150)
        self.place += f"/session/{made['sessionId']}"
        print(made["capabilities"]["browserName"], made["capabilities"]["browserVersion"], flush=True)
        self.ask("POST", "/timeouts", script=60_000, pageLoad=60_000)

    def ask(self, method, path, **what):
        request = urllib.request.Request(self.place + path, json.dumps(what).encode() if method == "POST" else None, {"Content-Type": "application/json"}, method=method)
        try:
            with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(request, timeout=120) as answer:
                return json.load(answer)["value"]
        except urllib.error.HTTPError as error:
            raise AssertionError(f"{path}: {error.read().decode()[:600]}") from None
        except TimeoutError:
            if self.name != "safari" or "/session/" not in self.place or busy():
                raise
            raise Stood(f"no answer to {method} {path}") from None

    def open(self, address):
        self.ask("POST", "/url", url=address)

    def run(self, what, *given):
        """A function in the page, also one that waits for something, and what it gives back. Firefox runs it beside the
        page: it sees what is drawn and the page's functions, but not what the page has declared with const and let."""
        text = f"const given = [...arguments], done = given.pop(); (async () => ({what})(...given))().then((value) => done([value ?? null]), (error) => done([null, `${{error}} ${{error?.stack}}`]));"
        value, *error = self.ask("POST", "/execute/async", script=text, args=given)
        assert not error, error[0]
        return value

    @staticmethod
    def until(check, what, seconds=30):
        end = time.monotonic() + seconds
        while True:
            try:
                if found := check():
                    return found
                problem = ""
            except (AssertionError, OSError) as error:
                problem = f": {error}"
            if time.monotonic() > end:
                raise AssertionError(f"not within {seconds} seconds: {what}{problem}")
            time.sleep(0.2)

    def there(self, selector):
        return self.until(lambda: self.run("(selector) => !!document.querySelector(selector)", selector), selector)

    def find(self, selector):
        self.there(selector)
        return next(iter(self.ask("POST", "/element", using="css selector", value=selector).values()))

    def click(self, selector):
        self.ask("POST", f"/element/{self.find(selector)}/click")

    def type(self, selector, text):
        self.ask("POST", f"/element/{self.find(selector)}/value", text=text)

    def hand(self, *actions):
        self.ask("POST", "/actions", actions=[{"type": "pointer", "id": "hand", "parameters": {"pointerType": "mouse"}, "actions": list(actions)}])

    def keys(self, *keys):
        """One after the other, and all of them are held until the last one."""
        values = [{"Control": "\ue009", "Shift": "\ue008"}.get(key, key) for key in keys]
        self.ask("POST", "/actions", actions=[{"type": "key", "id": "keys", "actions": [{"type": "keyDown", "value": value} for value in values] + [{"type": "keyUp", "value": value} for value in reversed(values)]}])

    def size(self, width, height):
        """The page itself gets this size, whatever the browser has around it."""
        self.ask("POST", "/window/rect", x=0, y=25, width=width, height=height)
        beside, above = self.run("() => [outerWidth - innerWidth, outerHeight - innerHeight]")
        self.ask("POST", "/window/rect", x=0, y=25, width=width + beside, height=height + above)

    def shot(self, name):
        self.count += 1
        (self.folder / f"{self.count:02}-{name}.png").write_bytes(base64.b64decode(self.ask("GET", "/screenshot")))

    def allow(self):
        """A browser that is steered asks nobody before it takes a file."""

    def end(self):
        try:
            self.ask("DELETE", "")
        except (AssertionError, OSError, Stood) as error:
            print("the browser did not close:", error)
            if self.name == "safari":
                subprocess.run(["pkill", "-9", "-x", "Safari"], check=False)
        self.driver.terminate()
        self.output.close()


class ByHand(Hands, Browser):
    def __init__(self, name, folder):
        super().__init__()
        self.name, self.folder, self.count = name, folder, 0


class Person:
    """Goes through the pages and writes down what is wrong."""

    def __init__(self, browser, studio, secret, wrong):
        self.browser, self.studio, self.secret, self.wrong = browser, studio, secret, wrong

    def look(self, name):
        time.sleep(0.4)
        for fault in self.browser.run(FAULTS) + self.browser.run("() => (window.faults ?? []).splice(0)"):
            self.wrong.append(f"{name}: {fault}")
            print("WRONG", self.wrong[-1], flush=True)
        self.browser.shot(name)

    def go(self, page):
        self.browser.run("(page, tabs) => { show(page); document.querySelector(tabs)?.click(); }", page, TABS)
        time.sleep(0.4)

    def press(self, key, value=""):
        """The button that says this, as soon as it may be pressed."""
        self.browser.until(lambda: self.browser.run("""(key, value) => {
          const all = [...document.querySelectorAll("button:not(:disabled)")], words = t(key, value);
          const one = all.find((one) => [one.textContent.trim(), one.title].includes(words)) ?? all.find((one) => one.textContent.startsWith(`${words} `));
          one?.click();
          return !!one;
        }""", key, value), f"the button {key}")

    def comes_in(self):
        browser = self.browser
        browser.open(self.studio.client.address)
        browser.there("form [name=password]")
        browser.run(WATCH, LEVELS)
        browser.size(*SIZES[0][1:])
        self.look("sign-in")
        browser.type("[name=name]", "dana")
        browser.type("[name=password]", PASSWORD)
        browser.click("form button.main")
        for later in (0, 30):       # a code works once, and the studio takes the next one half a minute early
            browser.there("form [name=code]")
            browser.run("() => { document.querySelector('form [name=code]').value = ''; }")
            browser.type("[name=code]", one_time_code(self.secret, later))
            browser.click("form button.main")
            time.sleep(2)
            if browser.run("() => !!document.querySelector('.studio')"):
                break
        self.back()

    def back(self):
        try:
            self.browser.until(lambda: self.browser.run("() => !!document.querySelector('.studio .transport .record:not(:disabled)') && !document.querySelector('.notice.bad')"), "the studio")
        except AssertionError as error:
            says = self.browser.run("() => [...document.querySelectorAll('.notice, .error')].map((one) => one.textContent)")
            raise AssertionError(f"{error}; it says {says}") from None
        self.browser.run(WATCH, LEVELS)

    def every_page(self, language, width, height):
        browser = self.browser
        browser.size(width, height)
        browser.run("(language) => { localStorage.setItem('language', language); setTimeout(() => location.reload(), 50); }", language)
        time.sleep(1)
        self.back()
        for page in ("projects", "song", "keys", "library", "korg", "settings", "guide"):
            self.go(page)
            self.look(f"{language}-{width}-{page}")
            if page == "settings":
                browser.run("() => [...document.querySelectorAll('main h3')].find((one) => one.textContent === t('own_levels')).scrollIntoView()")
                self.look(f"{language}-{width}-levels")
            if page == "library":
                self.press("score_open", "ערב חאפלה")
                browser.there(".score .notes canvas")
                self.look(f"{language}-{width}-score")
                self.go(page)
            if page == "song":
                self.opens_what_was_played()
                self.look(f"{language}-{width}-played")
                self.go(page)
            for tab in range(1, browser.run("(tabs) => document.querySelectorAll(tabs).length", TABS)):
                browser.run("(tabs, tab) => { document.querySelectorAll(tabs)[tab].click(); }", TABS, tab)
                self.look(f"{language}-{width}-{page}-{tab}")

    def dialogs(self, language, width):
        browser = self.browser
        for page, button in (("projects", "project_new"), ("song", "project_details"), ("song", "track_add"), ("song", "tempo_change"), ("song", "export"), ("library", "library_edit")):
            self.go(page)
            self.press(button)
            browser.there("dialog[open]")
            self.look(f"{language}-{width}-dialog-{button}")
            browser.run("() => document.querySelectorAll('dialog').forEach((box) => box.close())")

    def answers_on_a_tablet(self):
        """The keyboard of a tablet covers the lower half of the page. All of a question can be reached above it."""
        browser = self.browser
        browser.size(1180, 735)
        self.go("projects")
        self.press("project_new")
        browser.there("dialog[open] input")
        hidden = browser.run("""() => {
          const box = document.querySelector("dialog[open]"), before = box.getBoundingClientRect(), left = { height: 300, offsetTop: 40, scale: 1 }, hidden = [];
          for (const one of [...box.querySelectorAll("input, select, button"), box]) {
            one.focus();
            stayInSight(left);
            const place = one.getBoundingClientRect();
            if (place.top < 40 || place.bottom > 340) hidden.push(`${one.name || one.textContent || one.title}: ${place.top} to ${place.bottom}`);
          }
          stayInSight({ height: innerHeight, offsetTop: 0, scale: 1 });
          if (box.getBoundingClientRect().top !== before.top) hidden.push("it does not go back");
          return hidden;
        }""")
        browser.run("() => document.querySelector('dialog').close()")
        assert not hidden, f"under the keyboard of a tablet: {hidden}"

    def shows_whole_faders(self):
        """On a tablet and on a phone, upright and lying, a fader can be seen whole between the tabs and the row that plays."""
        browser = self.browser
        for size in ((390, 844), (844, 390), (1180, 735)):
            browser.size(*size)
            self.go("song")
            self.press("tab_mixer")
            tall, over, under, size = browser.run("""() => {
              const place = (what) => document.querySelector(what).getBoundingClientRect();
              document.querySelector(".mixer").scrollIntoView({ block: "end" });
              const fader = place(".mixer .fader input");
              return [fader.height, fader.top - place(".desk .tabs").bottom, place(".transport").top - fader.bottom, `${innerWidth} by ${innerHeight}`];
            }""")
            assert tall > 80 and over >= 0 and under >= 0, f"a fader of {tall} at {size}, {over} under the tabs and {under} above the row that plays"
            # It stands also inside: a touch near its lower end makes it quiet.
            x, y = browser.run("() => { const box = document.querySelector('.mixer .fader input').getBoundingClientRect(); return [box.left + box.width / 2, box.bottom - 14].map(Math.round); }")
            browser.hand({"type": "pointerMove", "duration": 0, "x": x, "y": y}, {"type": "pointerDown", "button": 0}, {"type": "pointerUp", "button": 0})
            browser.until(lambda: float(browser.run("() => document.querySelector('.mixer .fader input').value")) < -30, f"a fader that goes down at {size}", 5)
            browser.run("() => document.querySelector('.mixer .fader input').dispatchEvent(new MouseEvent('dblclick'))")

    def plays_the_keys(self):
        browser = self.browser
        self.go("keys")
        x, y = browser.run("() => { const box = document.querySelector('.keyboard [data-key=\"60\"]').getBoundingClientRect(); return [Math.round(box.left + box.width / 2), Math.round(box.bottom - 12)]; }")
        browser.hand({"type": "pointerMove", "duration": 0, "x": x, "y": y}, {"type": "pointerDown", "button": 0}, {"type": "pause", "duration": 150})
        self.studio.client.until(lambda state: state["now"]["mix"][0] > 0.01, 5, "a sound from the keys")
        assert browser.run("() => document.querySelectorAll('.keyboard .down').length") == 1, "the key is not drawn as pressed"
        browser.shot("key")
        browser.hand({"type": "pointerUp", "button": 0})
        assert browser.run("() => document.querySelectorAll('.keyboard .down').length") == 0, "the key stays down"

    def listens(self):
        """Browsers let a page be heard only after a hand has pressed something."""
        browser = self.browser
        self.go("library")
        sound = "table.library tbody tr:has(.icon-play)"
        browser.click(f"{sound} button")
        browser.until(lambda: browser.run("() => { if (window.heard?.error) throw window.heard.error.message; return window.heard?.currentTime > 0.3 && !window.heard.paused; }"), "a file of the library that is heard", 15)
        browser.shot("listens")
        name = browser.run("(row) => document.querySelector(`${row} .name bdi`).textContent", "table.library tbody tr:has(.icon-stop)")
        self.press("library_stop", name)
        assert browser.run("() => window.heard.paused"), "it is still heard"
        self.press("sample_open", name)
        browser.until(lambda: browser.run("() => !!document.querySelector('.on-sample .page-head .main:not(:disabled)')"), "the wave of a sound")
        self.look("sample")
        self.go("song")
        self.press("export")
        browser.there("dialog audio")
        browser.run("() => { const head = document.querySelector('dialog h3'); head.id = 'press'; head.onclick = () => document.querySelector('dialog audio').play(); }")
        browser.click("#press")
        browser.until(lambda: browser.run("() => document.querySelector('dialog audio').currentTime > 0.3"), "an export that is heard", 15)
        browser.run("() => document.querySelector('dialog').close()")

    def finds_the_korg(self):
        """A Pa has two names on its cable, and one button chooses both. None is there: only the page is told its names."""
        browser, client = self.browser, self.studio.client
        before = client.whole()["wires"]
        self.go("korg")
        browser.run("() => { window.midi = { inputs: ['USB keys', 'Pa4X KEYBOARD'], outputs: ['Pa4X SOUND'], korg: [false, false], keyboard: false }; }")
        client.do("wires", wires={**before, "clock": True})
        browser.there("main .lamp.good")
        self.look("korg-found")
        self.press("korg_use", "Pa4X")
        client.until(lambda state: state["whole"]["wires"] == {**before, "clock": True, "korg_in": "Pa4X KEYBOARD", "korg_out": "Pa4X SOUND"}, 10, "both names of the KORG")
        browser.until(lambda: browser.run("() => !document.querySelector('main .lamp.good')"), "that nothing more is offered")
        browser.run("() => { delete window.midi; }")
        client.do("wires", wires=before)

    def brings_a_rhythm(self):
        """The steps and the file follow the model that was chosen."""
        browser = self.browser
        self.go("korg")
        self.press("korg_styles")
        browser.there("main .part ol")
        for model, steps in (("pa500", "parts"), ("pa5x", "pa5x"), ("pa80", "program"), ("havian30", "whole"), ("pa1000", "whole")):
            browser.run("(model) => { const box = document.querySelector('main .part select'); box.value = model; box.dispatchEvent(new Event('change')); }", model)
            browser.until(lambda: browser.run("(steps) => [...document.querySelector('main .part ol').children].map((line) => line.textContent).join('\\n') === t(`rhythm_steps_${steps}`)", steps), f"the steps for the {model}", 5)
            asked = browser.run("() => performance.getEntriesByType('resource').filter(({ name }) => name.endsWith('/api/rhythm')).length")
            self.press("rhythm_korg")
            browser.allow()
            browser.until(lambda: browser.run("() => performance.getEntriesByType('resource').filter(({ name }) => name.endsWith('/api/rhythm')).length") > asked, f"a rhythm for the {model}", 10)
            time.sleep(0.2)
            said = browser.run("() => document.getElementById('toast').textContent")
            assert not said, f"{model}: {said}"
            self.look(f"rhythm-{model}")

    def edits_a_rhythm(self):
        """A rhythm that came from a KORG: a hand adds a note, it is heard, it gets another part, and it goes back or into the library."""
        browser, client = self.browser, self.studio.client
        browser.size(1280, 1000)
        self.go("korg")
        self.press("korg_styles")
        browser.there("main .card input[type=file]")
        browser.run("""(data) => {
          const box = new DataTransfer(), file = document.querySelector("main .card input[type=file]");
          box.items.add(new File([Uint8Array.from(atob(data), (letter) => letter.charCodeAt(0))], "Hafla Pop.MID", { type: "audio/midi" }));
          file.files = box.files;
          file.dispatchEvent(new Event("change"));
        }""", base64.b64encode(STYLE).decode())
        browser.there(".on-score .notes canvas")
        time.sleep(0.4)
        said = lambda what: browser.run("(what) => [...document.querySelectorAll(what)].map((one) => one.textContent)", what)
        drums = lambda: int(said(".score-track .name .numbers")[0])
        assert drums() == 8 and len(said(".score-parts button[aria-pressed]")) == 4, said(".score-parts button")
        # The place in the picture where the bass drum has nothing: a little after the second beat.
        x, y = browser.run("""() => {
          const { left, top, scale, tall, down, rows } = scoreArea(), box = document.querySelector(".score .notes canvas").getBoundingClientRect(), row = [...rows].indexOf(36);
          return [Math.round(box.left + left + 500 * scale), Math.round(box.top + top + (row + 0.5) * tall - down)];
        }""")
        click = [{"type": "pointerMove", "duration": 0, "x": x, "y": y}, {"type": "pointerDown", "button": 0}, {"type": "pointerUp", "button": 0}]
        browser.hand(*click)
        browser.until(lambda: drums() == 9, "a note of the pen", 5)
        self.look("score-pen")
        browser.keys("Control", "z")
        browser.until(lambda: drums() == 8, "the note taken back", 5)
        browser.keys("Control", "Shift", "z")
        browser.until(lambda: drums() == 9, "the note once more", 5)
        browser.keys("Control", "a")
        browser.until(lambda: said(".score .said b") == [browser.run("() => t('score_count', 9)")], "all the notes chosen", 5)
        # The studio takes three seconds to answer. Safari would not let the sound begin so long after the press.
        browser.run("() => { const { fetch } = window; window.fetch = async (...all) => { window.fetch = fetch; await new Promise((done) => setTimeout(done, 3000)); return fetch(...all); }; }")
        self.press("score_listen")
        place = lambda: browser.run("() => document.querySelector('.score .playhead:not([hidden])')?.style.left")
        first = browser.until(place, "a part that is heard", 15)
        browser.until(lambda: place() not in (first, None), "a line that goes along", 5)
        self.look("score-heard")
        self.press("sample_stop")
        self.press("score_part_new")
        browser.there("dialog[open] select")
        self.look("score-part-new")
        self.press("score_part_add")
        browser.until(lambda: len(said(".score-parts .sounds:first-child button[aria-pressed]")) == 3, "another part", 5)
        self.press("korg_file_open")
        browser.there("dialog[open] ol")
        browser.run("() => { const box = document.querySelector('dialog[open] select'); box.value = 'pa4x'; box.dispatchEvent(new Event('change')); }")
        browser.until(lambda: "\n".join(said("dialog[open] ol li")) == browser.run("() => t('rhythm_steps_whole_back')"), "the steps back into the rhythm that it came from", 5)
        self.press("rhythm_korg")
        self.look("score-for-korg")
        browser.run("() => document.querySelector('dialog').close()")
        self.go("library")
        self.press("score_back")
        browser.there(".on-score .notes canvas")
        self.press("score_save")
        kept = browser.until(lambda: next((item for item in client.get("library")["items"] if item["about"]["name"] == "Hafla Pop"), None), "the rhythm in the library", 10)
        parts = client.post("rhythm", {"do": "open", "data": list(client.get(f"library/{kept['id']}"))})["parts"]
        assert [(part["name"], sum(note[1] == 10 for note in part["notes"])) for part in parts] == [("v1cv1", 9), ("v1cv2", 8), ("e1cv1", 8), ("v2cv1", 9)], parts
        browser.size(390, 844)
        self.look("score-phone")

    def opens_what_was_played(self):
        """The notes of the first recording that the keys have."""
        browser, track = self.browser, self.studio.client.project()["tracks"][1]
        self.go("song")
        browser.run("(track, clip, tabs) => { choose(track, clip); document.querySelectorAll(tabs)[1].click(); }", track["id"], track["clips"][0]["id"], TABS)
        self.press("score_edit")
        browser.there(".on-score .score.taken .notes canvas")

    def edits_what_was_played(self):
        """A key that was recorded gets another one beside it, both are heard, and they go into the song. A file of another program
        comes in their place."""
        browser, client = self.browser, self.studio.client
        browser.size(1280, 1000)
        self.opens_what_was_played()
        takes = lambda: client.project()["tracks"][1]["takes"]
        first = takes()[0]["id"]
        opened = client.post(f"notes?track={client.project()['tracks'][1]['id']}&take={first}", {"do": "open"})
        [[at, _, key, _, long]] = opened["score"]["parts"][0]["notes"]
        assert key == 74, opened
        chosen = lambda: browser.run("() => [...document.querySelectorAll('.score .said b')].map((one) => one.textContent)")
        def count():
            browser.keys("Control", "a")
            return chosen()
        # A place on the grid some keys higher, while the first one sounds.
        x, y = browser.run("""(tick, key) => {
          const { left, top, scale, tall, down, from, rows } = scoreArea(), box = document.querySelector(".score .notes canvas").getBoundingClientRect(), row = [...rows].indexOf(key);
          return [Math.round(box.left + left + (tick - from) * scale), Math.round(box.top + top + (row + 0.5) * tall - down)];
        }""", (at // 240 + 1) * 240 + 60, 77)
        browser.hand({"type": "pointerMove", "duration": 0, "x": x, "y": y}, {"type": "pointerDown", "button": 0}, {"type": "pointerUp", "button": 0})
        browser.until(lambda: count() == [browser.run("() => t('score_count', 2)")], "a note of the pen beside the one that was played", 5)
        self.press("notes_listen")
        place = lambda: browser.run("() => document.querySelector('.score .playhead:not([hidden])')?.style.left")
        heard = browser.until(place, "bars that are heard", 15)
        browser.until(lambda: place() not in (heard, None), "a line that goes along", 5)
        self.look("played-heard")
        self.press("sample_stop")
        self.press("notes_put")
        made = browser.until(lambda: next((take["id"] for take in takes() if take.get("played") == first), None), "another take", 20)
        browser.until(lambda: browser.run("() => t('take_played', 1)").replace("\u2068", "").replace("\u2069", "") in browser.run("() => document.querySelector('main h1').textContent").replace("\u2068", "").replace("\u2069", ""), "the name of the other take", 10)
        notes = client.post(f"notes?track={client.project()['tracks'][1]['id']}&take={made}", {"do": "open"})["score"]["parts"][0]["notes"]
        assert sorted(note[2] for note in notes) == [74, 77] and {clip["take"] for clip in client.project()["tracks"][1]["clips"]} == {made}, notes
        # The song plays, and the line goes through the notes too.
        client.do("play", **{"from": 0})
        heard = browser.until(place, "the place of the song", 15)
        browser.until(lambda: place() not in (heard, None), "a line that goes with the song", 5)
        self.look("played-in-song")
        client.do("stop")
        # A file of another program: its fifteen notes of the first bar and what follows, as far as the recording is long.
        browser.run("""(data) => {
          const box = new DataTransfer(), file = document.querySelector(".score .strip input[type=file]");
          box.items.add(new File([Uint8Array.from(atob(data), (letter) => letter.charCodeAt(0))], "back.mid", { type: "audio/midi" }));
          file.files = box.files;
          file.dispatchEvent(new Event("change"));
        }""", base64.b64encode(STYLE).decode())
        browser.until(lambda: len(browser.run("() => [...document.querySelectorAll('.score-track .name')].map((one) => one.textContent)")) >= 3, "the channels of the file", 10)
        self.look("played-file")
        browser.run("() => document.querySelector('.score .notes canvas').focus()")
        browser.keys("Control", "z")
        browser.until(lambda: count() == [browser.run("() => t('score_count', 2)")], "the notes of before", 5)
        browser.until(lambda: browser.run("() => areSeen()"), "the picture where they are", 5)
        browser.size(390, 844)
        self.look("played-phone")
        self.press("score_back_song")
        browser.there(".song .lanes")
        client.do("undo")
        assert {clip["take"] for clip in client.project()["tracks"][1]["clips"]} == {first}

    def stays_on(self):
        """The screen of a tablet does not go out in the middle of a song, also where somebody else began it."""
        browser, client = self.browser, self.studio.client
        self.go("song")
        if not browser.run("() => 'wakeLock' in navigator"):
            return print(f"{browser.name} does not let a page keep the screen on, or not without encryption")
        browser.click("main h1")
        time.sleep(7 if browser.name in ("safari", "by-hand") else 0)  # it forgets a touch after a few seconds
        client.do("play", **{"from": 0})
        browser.until(lambda: browser.run("() => window.light?.released === false"), "a screen that stays on", 10)
        client.do("stop")
        browser.until(lambda: browser.run("() => window.light.released"), "a screen that may go out again", 10)


    def begins(self):
        """The first minutes in a new studio, only by what its pages say: the code from the computer's own screen, the phone,
        the codes for the day that the phone is lost, a first song with a voice, and the band under it."""
        browser, new = self.browser, Studio(self.studio.port + 10, faster=1)
        client = new.client

        def record(track):
            """Records a second on this track, with the button for it, after the bar that is counted."""
            self.press("to_start")
            browser.click(".transport .record")
            client.until(lambda state: state["now"].get("recording") and state["now"]["position"] < 0, 10, "the count")
            client.until(lambda state: state["now"]["position"] > RATE, 20, "a second that is recorded")
            self.press("stop")
            client.until(lambda state: not state["recording"] and len(state["whole"]["current"]["project"]["tracks"][track]["clips"]) == 1, 10, "a clip")

        try:
            browser.open(client.address)
            browser.there("form [name=code]")
            browser.run(WATCH, LEVELS)
            self.look("new-studio")
            for name, words in (("code", new.code), ("name", "Yossi"), ("password", PASSWORD)):
                browser.type(f"[name={name}]", words)
            browser.click("form button.main")
            browser.there("form img")
            self.look("new-phone")
            client.secret = browser.run("() => document.querySelector('form bdi').textContent.replaceAll(' ', '')")
            browser.type("[name=code]", one_time_code(client.secret))
            browser.click("form button.main")
            browser.there(".codes li")
            browser.click(".codes + .actions button")       # a real press, or Safari does not let the page copy
            browser.until(lambda: browser.run("() => document.getElementById('toast').textContent === t('recovery_copied')"), "the codes in the clipboard", 5)
            self.look("new-codes")
            browser.click("form button.main")
            browser.there(".studio")
            client.sign_in("Yossi", PASSWORD)
            new.card_for_tests()
            self.press("project_new")
            browser.type("dialog [name=name]", "Bint el Shalabiya")
            browser.click("dialog button.main")
            browser.there(".song")
            self.look("new-song")
            self.press("track_add")
            browser.click("dialog button.main")
            client.until(lambda state: (state["whole"]["current"]["project"]["tracks"] or [{"armed": False}])[0]["armed"], 5, "a track for the voice")
            record(0)
            self.go("keys")
            keys = client.whole()["keys"]
            assert client.project()["tempo"] != keys["tempo"], "the song has the speed of the rhythm already, so this shows nothing"
            self.press("song_as_rhythm")
            client.until(lambda state: [state["whole"]["current"]["project"][name] for name in ("tempo", "beats")] == [keys["tempo"], keys["style"]["beats"]], 5, "the speed of the rhythm")
            self.press("band_track")
            client.until(lambda state: len(state["whole"]["current"]["project"]["tracks"]) == 2 and state["whole"]["current"]["project"]["tracks"][1]["armed"], 5, "a track for the band")
            self.look("new-band")
            record(1)
            assert not client.state()["now"]["band"]["playing"], "the band goes on after the song"
            self.go("song")
            self.look("new-song-with-a-band")
        finally:
            new.end()


def prepare(studio):
    """A song with three voices, two sounds, and an export."""
    admin = studio.administrator()
    admin.post("users", {"do": "add", "name": "dana", "password": PASSWORD, "role": "admin"})
    secret = Client(admin.address).sign_in("dana", PASSWORD).secret
    admin.upload("library-file", sound(4, tone=0.3), name="עוד, לה 3.wav")
    admin.upload("library-file", sound(3, tone=0.2), name="Kanun A4 with a name that is rather long.wav")
    time.sleep(1)       # the newest stands first, and the question about it shows whether its ending stands behind its name
    admin.upload("library-file", STYLE, name="ערב חאפלה.mid")
    admin.do("create", name="מה שנשאר מהקיץ האחרון, גרסה עם תזמורת", client="רנא", album="شمس وقمر", rate=RATE, tempo=74, beats=3)
    admin.upload("import", sound(2, tone=0.1), name="פלייבק של רנא.wav")
    admin.do("create", name="ליל אהבה", client="להקת הגליל", album="ערב ראשון בגליל", rate=RATE, tempo=90, beats=4)
    admin.do("desk", desk={**admin.whole()["desk"], "count_in": 0, "click": False})
    for name, inputs in (("סמיר, קול ראשי", [0]), ("עוד", [100, 101]), ("להקה עם שם ארוך במיוחד", [102, 103])):
        admin.do("add_track", name=name)
        admin.do("track", track=admin.project()["tracks"][-1]["id"], name=name, inputs=inputs, armed=True, monitor=False)
    line = admin.live()
    line.say({"play": "start", "part": "one"})
    line.say({"play": "on", "key": 50, "strength": 0.8})
    admin.do("record", **{"from": 0})
    admin.until(lambda state: state["now"].get("recording") and state["now"]["position"] > 0, 30, "recording")
    line.say({"play": "on", "key": 74, "strength": 0.8})
    time.sleep(1.2)
    line.say({"play": "off", "key": 74})
    time.sleep(1.8)
    admin.do("stop")
    admin.until(lambda state: not state["recording"], 15, "the end of the recording")
    line.say({"play": "stop"})
    line.close()
    for track in admin.project()["tracks"]:
        admin.do("track", track=track["id"], name=track["name"], inputs=track["inputs"], armed=False, monitor=False)
    admin.do("export", stems=False, format="wav", peak=-1)
    admin.until(lambda state: state["exports"] and state["exports"][-1]["state"] == "done", 60, "the export")
    return secret


def goes_through(name, folder, wrong):
    folder.mkdir(parents=True, exist_ok=True)
    studio = Studio(DRIVERS[name][1] + 10, faster=1)
    browser = None
    try:
        secret = prepare(studio)
        browser = (ByHand if name == "by-hand" else Browser)(name, folder)
        person = Person(browser, studio, secret, wrong)
        steps = [("comes in", person.comes_in)]
        for size in SIZES:
            steps.append((f"every page, {size[0]}, {size[1]} wide", lambda size=size: person.every_page(*size)))
            steps.append((f"questions, {size[0]}, {size[1]} wide", lambda size=size: person.dialogs(*size[:2])))
        steps += [("shows whole faders", person.shows_whole_faders), ("answers on a tablet", person.answers_on_a_tablet), ("plays the keys", person.plays_the_keys), ("listens", person.listens), ("finds the KORG", person.finds_the_korg), ("brings a rhythm", person.brings_a_rhythm), ("edits a rhythm", person.edits_a_rhythm), ("edits what was played", person.edits_what_was_played), ("stays on", person.stays_on), ("begins", person.begins)]
        for what, step in steps:
            began = time.monotonic()
            try:
                step()
            except AssertionError as error:
                person.wrong.append(f"{what}: {error}")
                print("WRONG", person.wrong[-1], flush=True)
                browser.shot("wrong")
                if step == person.comes_in:
                    break
            print(f"{what}: {time.monotonic() - began:.0f} seconds", flush=True)
        print(f"{browser.count} pictures,", f"{len(person.wrong)} faults" if person.wrong else "nothing wrong")
        return 1 if person.wrong else 0
    finally:
        if browser:
            browser.end()
        studio.end()


def main(name, folder):
    wrong = []
    try:
        return goes_through(name, folder, wrong)
    except Stood as error:
        print(f"Safari stood still, {error}. Everything once more, with a new one", flush=True)
        return goes_through(name, folder, wrong)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1], Path(sys.argv[2] if len(sys.argv) > 2 else tempfile.mkdtemp(prefix="geeknet-pages-"))))
