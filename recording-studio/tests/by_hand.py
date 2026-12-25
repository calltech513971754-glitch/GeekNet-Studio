"""Safari without its driver, for GitHub's Macs on which it opens no window for one:
https://github.com/actions/runner-images/issues/15262

A small server stands between Safari and the studio. It passes everything on as it is, and only the page itself gets one
more script, which asks it for work: that takes the place of what a driver runs in the page. macOS presses, types and
takes the pictures. So it takes the screen, and whoever runs it needs the permissions for Accessibility and for the
screen, as tests/application.py does."""

import json
import re
import socket
import socketserver
import subprocess
import threading
import time
from pathlib import Path
from urllib.parse import urlsplit

ASKS = """(async () => {
  const ask = fetch, pause = () => new Promise((go) => setTimeout(go, 40));
  performance.setResourceTimingBufferSize(100000);      // the questions for work would soon leave no room for the page's own
  for (let number = 0;;) {
    try {
      const work = await (await ask(`/by-hand/work?${number}`)).json();
      if (work) {
        let done;
        number = work.number;
        try { done = [await (0, eval)(`(${work.what})`)(...work.given) ?? null]; } catch (error) { done = [null, `${error} ${error?.stack}`]; }
        const body = JSON.stringify({ number, done });
        while (!await ask("/by-hand/done", { method: "POST", body }).catch(() => null)) await pause();
        continue;
      }
    } catch { /* the page goes, or the server */ }
    await pause();
  }
})();"""
# What CoreGraphics calls the events of a mouse, and macOS two keys.
DOWN, UP, MOVED, DRAGGED = 1, 2, 5, 6
RETURN, ESCAPE = 36, 53


def pump(source, target):
    try:
        while part := source.recv(65536):
            target.sendall(part)
    except OSError:
        pass
    for end in (source, target):        # the other direction waits for it
        try:
            end.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass


class Between(socketserver.ThreadingTCPServer):
    allow_reuse_address = daemon_threads = True
    request_queue_size = 128

    def __init__(self, studio):
        super().__init__(("127.0.0.1", 0), Passes)
        self.studio, self.address = studio, f"http://127.0.0.1:{self.server_address[1]}/"
        self.number, self.work, self.done, self.news, self.asked = 0, None, {}, threading.Condition(), time.monotonic()
        threading.Thread(target=self.serve_forever, daemon=True).start()

    def handle_error(self, request, client_address):
        pass        # a page that was left


class Passes(socketserver.BaseRequestHandler):
    def handle(self):
        text = b""
        while b"\r\n\r\n" not in text:
            part = self.request.recv(65536)
            if not part:
                return
            text += part
        head, body = text.split(b"\r\n\r\n", 1)
        first, *lines = head.decode("latin-1").split("\r\n")
        path, given = first.split(" ")[1], {name.lower(): value.strip() for name, value in (line.split(":", 1) for line in lines)}
        if path.startswith("/by-hand/"):
            return self.answers(path, body, int(given.get("content-length", 0)))
        # One question for each connection, so that nothing has to know where an answer ends.
        given["host"], given["connection"] = self.server.studio, "Upgrade" if "upgrade" in given else "close"
        if "origin" in given:
            given["origin"] = f"http://{self.server.studio}"
        if path == "/":
            given = {name: value for name, value in given.items() if name not in ("accept-encoding", "if-none-match")}
        with socket.create_connection(self.server.studio.split(":")) as studio:
            studio.sendall("\r\n".join([first, *(f"{name}: {value}" for name, value in given.items())]).encode("latin-1") + b"\r\n\r\n" + body)
            if path != "/":
                threading.Thread(target=pump, args=(self.request, studio), daemon=True).start()
                return pump(studio, self.request)
            page = b""
            while part := studio.recv(65536):
                page += part
            head, page = page.split(b"\r\n\r\n", 1)
            page = page.replace(b"<head>", b'<head><script src="/by-hand/page.js"></script>', 1)
            head = re.sub(rb"(?i)content-length: \d+", b"content-length: %d" % len(page), head).replace(b"default-src 'self'", b"default-src 'self' 'unsafe-eval'")
            self.request.sendall(head + b"\r\n\r\n" + page)

    def answers(self, path, body, size):
        server, kind, answer = self.server, "application/json", "null"
        while len(body) < size:
            body += self.request.recv(65536)
        with server.news:
            if path.endswith("page.js"):
                kind, answer = "text/javascript", ASKS
            elif path.endswith("done"):
                said = json.loads(body)
                server.done[said["number"]] = said["done"]
                if server.work and server.work["number"] == said["number"]:     # it may say the last one twice
                    server.work = None
                server.news.notify_all()
            else:       # what the page has last says whether this came to it. One that is loaded anew has nothing yet.
                server.asked = time.monotonic()
                if server.work and server.work["number"] > int(path.partition("?")[2]):
                    answer = json.dumps(server.work)
        text = answer.encode()
        self.request.sendall(f"HTTP/1.1 200 OK\r\nContent-Type: {kind}; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: {len(text)}\r\nConnection: close\r\n\r\n".encode() + text)


def script(text, *language):
    done = subprocess.run(["osascript", *language, "-"], input=text, capture_output=True, text=True, timeout=120, check=False)
    if done.returncode:
        raise OSError(done.stderr.strip())
    return done.stdout.strip()


def events(text):
    return script(f'tell application "System Events" to tell process "Safari"\n{text}\nend tell')


def files():
    return {(one.name, one.stat().st_mtime) for one in (Path.home() / "Downloads").glob("*")}


class Hands:
    """What tests/pages.py asks of a browser, for the class there."""

    def __init__(self):
        self.between, self.pressed, self.files, self.allowed = None, False, files(), False

    def open(self, address):
        """Every studio has a server of its own, because a page keeps its settings for the address it came from."""
        before, between = self.between, Between(urlsplit(address).netloc)
        if before:
            self.run("(address) => { setTimeout(() => { location.href = address; }, 50); }", between.address)
        else:
            subprocess.run(["open", "-a", "Safari", between.address], check=True)
            version = subprocess.run(["defaults", "read", "/Applications/Safari.app/Contents/Info", "CFBundleShortVersionString"], capture_output=True, text=True, check=False).stdout
            print("Safari", version.strip(), "without its driver", flush=True)
        self.between = between

    def run(self, what, *given):
        between = self.between
        with between.news:
            between.number += 1
            number = between.number
            between.work = {"number": number, "what": what, "given": given}
            assert between.news.wait_for(lambda: number in between.done, 180), f"no answer from the page, which asked {time.monotonic() - between.asked:.0f} seconds ago: {what[:80]}"
            value, *error = between.done.pop(number)
        assert not error, error[0]
        return value

    def drawn(self):
        """After a password was sent Safari makes its question whether to keep it, and waits for the icons in that. On GitHub's
        Macs the service that has them, iconservicesagent, ends whenever it is started, and is started again later each time.
        Until it answers, Safari as a whole draws no page and takes no letters: mostly for a minute or two."""
        for _ in range(80):
            if self.run("() => Promise.race([new Promise((go) => requestAnimationFrame(() => requestAnimationFrame(() => go(true)))), new Promise((go) => setTimeout(go, 1500))])"):
                return
            events(f"key code {ESCAPE}")
            time.sleep(1)
        raise AssertionError(f"Safari draws nothing, and for it the page is {self.run('() => document.visibilityState')}")

    def allow(self):
        """Safari asks before the first file that a page gives it, and Return is its yes. Then the file is there."""
        for _ in range(0 if self.allowed else 5):
            time.sleep(2)
            if files() - self.files:
                self.allowed = True
                return
            events(f"key code {RETURN}")
        assert self.allowed, "Safari did not take the file"

    def page(self):
        """Where it is on the screen, and how large."""
        return self.run("() => [screenX, screenY + outerHeight - innerHeight, innerWidth, innerHeight]")

    def hand(self, *actions):
        self.drawn()
        left, top, *_ = self.page()
        lines = []
        for action in actions:
            if action["type"] == "pause":
                lines.append(f"delay({action['duration'] / 1000});")
                continue
            if action["type"] == "pointerMove":
                self.place, kind = (left + action["x"], top + action["y"]), DRAGGED if self.pressed else MOVED
            else:
                self.pressed = action["type"] == "pointerDown"
                kind = DOWN if self.pressed else UP
            lines.append(f"$.CGEventPost($.kCGHIDEventTap, $.CGEventCreateMouseEvent($(), {kind}, {{ x: {self.place[0]}, y: {self.place[1]} }}, $.kCGMouseButtonLeft)); delay(0.05);")
        script("ObjC.import('Cocoa');\n" + "\n".join(lines), "-l", "JavaScript")

    def click(self, selector):
        self.there(selector)
        x, y = self.run("""(selector) => {
          const one = document.querySelector(selector);
          one.scrollIntoView({ block: "nearest", behavior: "instant" });
          const box = one.getBoundingClientRect();
          return [box.left + box.width / 2, box.top + box.height / 2];
        }""", selector)
        self.hand({"type": "pointerMove", "x": x, "y": y}, {"type": "pointerDown"}, {"type": "pointerUp"})

    def type(self, selector, text):
        """The letters are on their way when macOS says that it is done, and would land in the next field."""
        self.there(selector)
        before = self.run("(selector) => document.querySelector(selector).value", selector)
        for left in reversed(range(12)):       # until the question of Safari that takes them is there, and goes
            self.drawn()
            self.run("(selector, before) => { const one = document.querySelector(selector); one.value = before; one.focus(); }", selector, before)
            events(f"keystroke {json.dumps(text)}")
            try:
                return self.until(lambda: len(self.run("(selector) => document.querySelector(selector).value", selector)) >= len(before + text), f"{len(text)} letters in {selector}", 4)
            except AssertionError:
                if not left:
                    raise
                events(f"key code {ESCAPE}")

    def keys(self, *keys):
        self.drawn()
        *held, key = keys
        events(f"keystroke {json.dumps(key)} using {{{', '.join(f'{one.lower()} down' for one in held)}}}")

    def size(self, width, height):
        self.until(lambda: events("count windows") != "0", "a window of Safari", 60)     # the page may be there before it
        beside, above = self.run("() => [outerWidth - innerWidth, outerHeight - innerHeight]")
        events(f"set position of window 1 to {{0, 25}}\nset size of window 1 to {{{width + beside}, {height + above}}}")
        time.sleep(0.5)
        got = self.run("() => [innerWidth, innerHeight]")
        if got != [width, height]:
            print(f"asked for {width} by {height}, and Safari gave {got[0]} by {got[1]}", flush=True)

    def shot(self, name):
        self.count += 1
        where = []
        if name != "wrong":     # what was wrong may lie outside of the page
            self.drawn()
            where = ["-R", ",".join(str(round(one)) for one in self.page())]
        subprocess.run(["screencapture", "-x", *where, self.folder / f"{self.count:02}-{name}.png"], check=False)

    def end(self):
        subprocess.run(["killall", "Safari"], check=False)
