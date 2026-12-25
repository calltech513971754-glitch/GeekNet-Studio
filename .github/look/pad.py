"""The pages of the studio in Safari on a simulated iPad, steered through WebDriver, with a finger.
PROGRAM=file python3 pad.py DEVICE FOLDER"""

import os
import sys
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

    def comes_in(self):
        """Through the page itself. The driver of the simulated iPad loses letters, its clicks are as long as the iPad is
        slow, and what it does with a finger leaves it without words: https://bugs.webkit.org/show_bug.cgi?id=322937"""
        browser, fill = self.browser, "(fields) => { for (const [name, value] of Object.entries(fields)) document.querySelector(`form [name=${name}]`).value = value; document.querySelector('form button.main').click(); }"
        browser.ask("POST", "/url", url=self.studio.client.address)
        browser.there("form [name=password]")
        browser.run(pages.WATCH)
        self.person.look("sign-in")
        browser.run(fill, {"name": "dana", "password": pages.PASSWORD})
        for later in (0, 30):
            browser.there("form [name=code]")
            browser.run(fill, {"code": pages.one_time_code(self.person.secret, later)})
            time.sleep(4)
            if browser.run("() => !!document.querySelector('.studio')"):
                break
        self.person.back()
        say("the window", browser.run("() => [innerWidth, innerHeight, devicePixelRatio, visualViewport.scale, matchMedia('(pointer: coarse)').matches, navigator.maxTouchPoints, document.documentElement.dir, 'wakeLock' in navigator]"))

    def every_page(self):
        for page in ("projects", "song", "keys", "library", "korg", "settings", "guide"):
            self.person.go(page)
            self.person.look(f"pad-{page}")
            for tab in range(1, self.browser.run("(tabs) => document.querySelectorAll(tabs).length", pages.TABS)):
                self.browser.run("(tabs, tab) => { document.querySelectorAll(tabs)[tab].click(); }", pages.TABS, tab)
                self.person.look(f"pad-{page}-{tab}")

    def questions(self):
        self.person.dialogs("pad")


def main():
    FOLDER.mkdir(parents=True, exist_ok=True)
    studio, browser = Studio(18605, faster=1), None
    try:
        secret = pages.prepare(studio)
        browser = pages.Browser(NAME, FOLDER)
        person = pages.Person(browser, studio, secret)
        pad = Pad(browser, studio, person)
        for step in [pad.comes_in, pad.every_page, pad.questions][:int(os.environ.get("STEPS", 9))]:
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
