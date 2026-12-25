"""The pages of the studio in Safari on a simulated iPad, steered through WebDriver, with a finger.
PROGRAM=file python3 pad.py DEVICE FOLDER"""

import os
import sys
import threading
import time
import traceback
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parents[2] / "recording-studio/tests"))
import pages
from test_whole import Studio

DEVICE, FOLDER = sys.argv[1], Path(sys.argv[2])
NAME = os.environ.get("BROWSER", "safari")
if NAME == "safari":
    pages.DRIVERS["safari"] = (["safaridriver", "--port", "{}"], 18595, {"platformName": "iOS", "safari:useSimulator": True, "safari:deviceUDID": DEVICE})
else:
    pages.DRIVERS["chrome"] = (["chromedriver", "--port={}"], 18595, {"goog:chromeOptions": {"args": ["--headless=new", "--no-sandbox"], "mobileEmulation": {"deviceMetrics": {"width": 820, "height": 1096, "pixelRatio": 2, "touch": True}}}})


def say(*words):
    print("PAD", *words, flush=True)


class Pad:
    def __init__(self, browser, studio, person):
        self.browser, self.studio, self.person = browser, studio, person

    def finger(self, *actions):
        self.browser.ask("POST", "/actions", actions=[{"type": "pointer", "id": "finger", "parameters": {"pointerType": "touch"}, "actions": list(actions)}])

    def place(self, selector, across=0.5, down=0.5):
        return self.browser.run("(selector, across, down) => { const box = document.querySelector(selector).getBoundingClientRect(); return [Math.round(box.left + box.width * across), Math.round(box.top + box.height * down)]; }", selector, across, down)

    def drag(self, start, end, holds=0):
        steps = [{"type": "pointerMove", "duration": 40, "x": round(start[0] + (end[0] - start[0]) * step / 8), "y": round(start[1] + (end[1] - start[1]) * step / 8)} for step in range(1, 9)]
        self.finger({"type": "pointerMove", "duration": 0, "x": start[0], "y": start[1]}, {"type": "pointerDown", "button": 0}, {"type": "pause", "duration": 60 + holds}, *steps, {"type": "pointerUp", "button": 0})
        time.sleep(0.6)

    def strips(self):
        return [[track["name"], {key: value for key, value in track["strip"].items() if key in ("volume", "gain", "level", "pan", "side", "muted")}] for track in self.studio.client.project()["tracks"]]

    def comes_in(self):
        self.person.comes_in()
        say("the window", self.browser.run("() => [innerWidth, innerHeight, devicePixelRatio, visualViewport.scale, matchMedia('(pointer: coarse)').matches, navigator.maxTouchPoints, document.documentElement.dir]"))

    def every_page(self):
        for page in ("projects", "song", "keys", "library", "korg", "settings", "guide"):
            self.person.go(page)
            self.person.look(f"pad-{page}")
            for tab in range(1, self.browser.run("(tabs) => document.querySelectorAll(tabs).length", pages.TABS)):
                self.browser.run("(tabs, tab) => { document.querySelectorAll(tabs)[tab].click(); }", pages.TABS, tab)
                self.person.look(f"pad-{page}-{tab}")

    def questions(self):
        self.person.dialogs("pad")

    def writes(self):
        """Safari enlarges the whole page for a field with small words."""
        self.person.go("projects")
        self.person.press("project_new")
        self.browser.click("dialog[open] input[name=name]")
        self.browser.type("dialog[open] input[name=name]", "שיר מהטאבלט")
        time.sleep(1)
        say("while writing: scale, top", self.browser.run("() => [visualViewport.scale, visualViewport.offsetTop, innerHeight, visualViewport.height, document.activeElement.name, document.activeElement.value]"))
        self.browser.shot("writes")
        self.browser.run("() => document.querySelectorAll('dialog').forEach((box) => box.close())")

    def plays(self):
        self.person.go("keys")
        self.browser.run("() => { window.went = []; const board = document.querySelector('.keyboard'); new MutationObserver(() => { const now = [...board.querySelectorAll('.down')].map((one) => one.dataset.key).join('+'); if (window.went.at(-1) !== now) window.went.push(now); }).observe(board, { subtree: true, attributes: true, attributeFilter: ['class'] }); }")
        start, end, loud = self.place('.keyboard [data-key="60"]', 0.5, 0.9), self.place('.keyboard [data-key="67"]', 0.5, 0.9), []
        listens = threading.Thread(target=lambda: [loud.append(self.studio.client.state()["now"]["mix"][0]) or time.sleep(0.05) for _ in range(40)])
        listens.start()
        self.finger({"type": "pointerMove", "duration": 0, "x": start[0], "y": start[1]}, {"type": "pointerDown", "button": 0}, {"type": "pause", "duration": 1200}, {"type": "pointerUp", "button": 0})
        listens.join()
        say("a key under a finger", self.browser.run("() => window.went.splice(0)"), "as loud as", round(max(loud), 3))
        self.drag(start, end)
        say("a finger that slides over the keys", self.browser.run("() => window.went"))
        say("keys that stay down", self.browser.run("() => document.querySelectorAll('.keyboard .down').length"))
        self.browser.shot("keys-played")

    def mixes(self):
        self.person.go("song")
        self.browser.run("() => { [...document.querySelectorAll('.desk .tabs button')].find((one) => one.textContent.trim() === t('tab_mixer')).click(); }")
        time.sleep(0.4)
        say("before", self.strips())
        value, least, most = self.browser.run("() => { const one = document.querySelector('.mixer .fader input'); return [one.value, one.min, one.max].map(Number); }")
        start = self.place(".mixer .fader input", 0.5, 1 - (value - least) / (most - least))
        self.drag(start, (start[0], start[1] + 40))
        say("a fader 40 lower", self.browser.run("() => document.querySelector('.mixer .fader input').value"), self.strips())
        start = self.place(".mixer .channel:nth-child(2) > input[type=range], .mixer .channel:nth-child(2) input[type=range]")
        self.drag(start, (start[0] + 20, start[1]))
        say("a side", self.strips())
        self.browser.shot("mixes")
        self.browser.run("() => { [...document.querySelectorAll('.desk .tabs button')].find((one) => one.textContent.trim() === t('tab_strip')).click(); }")
        time.sleep(0.4)
        before = self.browser.run("() => scrollY")
        self.drag(self.place(".desk", 0.5, 0.9), self.place(".desk", 0.5, 0.3))
        say("the panel moved under the finger", self.browser.run("() => [document.querySelector('.desk').scrollTop, scrollY]"), before)
        self.browser.shot("strip")

    def chooses(self):
        """A finger over the song marks a part of it."""
        self.person.go("song")
        self.drag(self.place(".song .ruler", 0.1), self.place(".song .ruler", 0.5))
        say("a part of the song", self.studio.client.whole()["desk"]["around"])
        self.browser.shot("around")

    def listens(self):
        self.person.listens()


def main():
    FOLDER.mkdir(parents=True, exist_ok=True)
    studio, browser = Studio(18605, faster=1), None
    try:
        secret = pages.prepare(studio)
        browser = pages.Browser(NAME, FOLDER)
        person = pages.Person(browser, studio, secret)
        pad = Pad(browser, studio, person)
        for step in [pad.comes_in, pad.plays, pad.mixes, pad.chooses, pad.listens, pad.writes, pad.every_page, pad.questions][:int(os.environ.get("STEPS", 9))]:
            began = time.monotonic()
            try:
                step()
            except Exception:       # the next ones may still have something to tell
                say("FAILED", step.__name__, traceback.format_exc()[-1500:])
                try:
                    browser.shot(f"failed-{step.__name__}")
                except (AssertionError, OSError) as error:
                    say("no picture", error)
                if step == pad.comes_in:
                    break
            say(f"{step.__name__}: {time.monotonic() - began:.0f} seconds")
        say(f"{browser.count} pictures, {len(person.wrong)} faults")
    except Exception:
        say("FAILED", traceback.format_exc()[-1500:])
        print((FOLDER / "driver.txt").read_text()[-3000:] if (FOLDER / "driver.txt").exists() else "")
    finally:
        if browser:
            browser.end()
        studio.end()


main()
