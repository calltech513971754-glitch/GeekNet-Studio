"""Alerts on a phone, through the free ntfy app: a camera or a broadcast that went down and came
back, and the studio itself going silent.

The address is a long random word. Whoever knows it can read the alerts, so it is treated like a
password. An alert holds the name of a camera or a destination and a time, never a picture."""

import collections
import json
import logging
import secrets
import threading
import time
import urllib.error
import urllib.request
from pathlib import Path

from .media import redactor
from .support import LETTERS

log = logging.getLogger("studio")

SERVICE = "https://ntfy.sh"
DELAYS = (15, 30, 60, 300)
QUIET_SECONDS = 900         # between two alerts about the same thing that keeps going down
BEAT_SECONDS = 600          # ntfy.sh takes 250 messages a day, and this uses 144 of them
SILENT_SECONDS = 1200       # without a sign of life for this long, ntfy itself sends the alert
KEEP_SECONDS = 6 * 3600     # an alert that could not be sent for this long is old news
BEAT = "alive"

# [title, one line of the text]; {} is a name and {time} a time of day
WORDS = {
    "he": {"camera_down": ["מצלמה נפלה", "{}: אין תמונה מאז {time}"], "camera_back": ["המצלמה חזרה", "{}: עובדת שוב. נפלה ב-{time}"],
           "stream_down": ["השידור נפל", "{}: לא משדר מאז {time}. האולפן מנסה להתחבר שוב."], "stream_back": ["השידור חזר", "{}: משדר שוב. נפל ב-{time}"],
           "schedule_failed": ["לוח השידורים לא בוצע", "מה שנקבע ל-{} לא קרה. בודקים באולפן."],
           "disk_full": ["ההקלטה נעצרה", "הדיסק כמעט מלא."],
           "silent": ["אין קשר עם האולפן", "המחשב, החשמל או האינטרנט נפלו. האולפן שתק 20 דקות."],
           "studio_back": ["האולפן חזר", "לא היה קשר איתו מאז {time}"],
           "test": ["התראת ניסיון", "ההתראות מהאולפן מגיעות לטלפון הזה."]},
    "ar": {"camera_down": ["انقطعت كاميرا", "{}: لا صورة منذ {time}"], "camera_back": ["عادت الكاميرا", "{}: تعمل من جديد. انقطعت في {time}"],
           "stream_down": ["انقطع البث", "{}: لا يبث منذ {time}. الاستوديو يحاول الاتصال من جديد."], "stream_back": ["عاد البث", "{}: يبث من جديد. انقطع في {time}"],
           "schedule_failed": ["لم يُنفّذ جدول البث", "ما حُدد للساعة {} لم يحدث. افحصوا الاستوديو."],
           "disk_full": ["توقف التسجيل", "القرص شبه ممتلئ."],
           "silent": ["لا اتصال بالاستوديو", "انقطع الحاسوب أو الكهرباء أو الإنترنت. الاستوديو صامت منذ 20 دقيقة."],
           "studio_back": ["عاد الاستوديو", "لم يكن هناك اتصال به منذ {time}"],
           "test": ["تنبيه تجريبي", "تنبيهات الاستوديو تصل إلى هذا الهاتف."]},
    "en": {"camera_down": ["A camera is down", "{}: no picture since {time}"], "camera_back": ["The camera is back", "{}: working again. It went down at {time}"],
           "stream_down": ["The broadcast is down", "{}: not streaming since {time}. The studio keeps trying."], "stream_back": ["The broadcast is back", "{}: streaming again. It went down at {time}"],
           "schedule_failed": ["The schedule was not kept", "What was set for {} did not happen. Check the studio."],
           "disk_full": ["Recording stopped", "The disk is nearly full."],
           "silent": ["No contact with the studio", "The computer, the power or the internet went down. The studio has been silent for 20 minutes."],
           "studio_back": ["The studio is back", "There was no contact with it since {time}"],
           "test": ["Test alert", "Alerts from the studio reach this phone."]},
}
LOOKS = {"down": (5, "rotating_light"), "back": (3, "white_check_mark"), "full": (4, "warning"), "failed": (5, "warning"), "silent": (5, "rotating_light"), "test": (4, "bell")}


def new_topic():
    """80 random bits, in groups that can be typed on a phone."""
    return "geeknet-" + "-".join("".join(secrets.choice(LETTERS) for _ in range(4)) for _ in range(4)).lower()


class Alerts:
    def __init__(self, folder, settings):
        """settings(): this part of the saved settings, as it is now."""
        self.settings = settings
        self.beat_file = Path(folder) / "alerts-beat"       # its time is the last sign of life
        self.things = {}            # (kind, id) -> what is known about it
        self.waiting = collections.deque(maxlen=50)
        self.wake, self.closing = threading.Event(), threading.Event()
        self.error = self.sent = None
        self.next_beat = 0.0
        redactor.add(settings()["topic"])

    def start(self):
        threading.Thread(target=self._loop, daemon=True).start()

    def close(self):
        self.closing.set()
        self.wake.set()

    def snapshot(self):
        settings = self.settings()
        return {**{key: settings[key] for key in ("on", "cameras", "streams", "computer", "seconds")},
                "error": self.error, "sent": self.sent, "waiting": len(self.waiting)}

    # ------------------------------------------------------------ what to say

    def add(self, word, names=(), when=None):
        """names: one line each, as (name, time it happened)."""
        settings = self.settings()
        if not settings["on"]:
            return
        title, line = WORDS[settings["language"]][word]
        clock = lambda moment: time.strftime("%H:%M", time.localtime(moment))
        lines = [line.replace("{time}", clock(moment)).replace("{}", name) for name, moment in names or [("", when or time.time())]]
        priority, tag = LOOKS[word.rpartition("_")[2] if word != "studio_back" else "back"]
        self._queue({"topic": settings["topic"], "title": title, "message": "\n".join(lines)[:3500], "priority": priority, "tags": [tag]})

    def _queue(self, message):
        self.waiting.append((time.time(), message))
        self.wake.set()

    def watch(self, things, now=None):
        """things: (kind, id) -> (works, name), for everything that should be working now. Called
        every second. A thing is told about once it has been down, or back, for long enough."""
        settings, now = self.settings(), now or time.time()
        wanted = {"camera": settings["cameras"], "stream": settings["streams"]}
        if not settings["on"]:
            self.things = {}
            return
        self.things = {key: known for key, known in self.things.items() if key in things}
        due = collections.defaultdict(list)
        for key, (works, name) in things.items():
            known = self.things.setdefault(key, {"works": works, "since": now, "told": None, "next": 0})
            if known["works"] != works:
                known.update(works=works, since=now)
            if now - known["since"] < settings["seconds"] or not wanted[key[0]]:
                continue
            if not works and not known["told"] and now >= known["next"]:
                known.update(told=known["since"], next=now + QUIET_SECONDS)
                due[f"{key[0]}_down"].append((name, known["told"]))
            elif works and known["told"]:
                due[f"{key[0]}_back"].append((name, known["told"]))
                known["told"] = None
        for word, names in due.items():
            self.add(word, names)

    def changed(self, before):
        """The settings are different. Nothing may still arrive at an address that was given up."""
        settings = self.settings()
        redactor.add(settings["topic"])
        beating = settings["on"] and settings["computer"]
        if before["topic"] and (before["topic"] != settings["topic"] or not beating):
            self.waiting = collections.deque((item for item in self.waiting if item[1].get("topic") == settings["topic"]), 50)
            self._queue({"cancel": before["topic"]})
        if not beating:
            self.beat_file.unlink(missing_ok=True)
        self.error, self.next_beat = None, 0.0
        self.wake.set()

    # ------------------------------------------------------------ sending

    def _loop(self):
        while not self.closing.is_set():
            pause = 5
            try:
                pause = self._work()
            except Exception as error:      # the thread that warns must not be the one that stops
                log.warning("alerts: %s", type(error).__name__)
                pause = 60
            self.wake.wait(pause)
            self.wake.clear()
            if pause > 5:
                self.closing.wait(1)        # not more often, however much is waiting

    def _work(self):
        """Send what waits, then the sign of life. Returns how long to rest."""
        while self.waiting and not self.closing.is_set():
            when, message = self.waiting[0]
            if time.time() - when < KEEP_SECONDS:
                pause = self._send(message)
                if pause:
                    return pause
                if "cancel" not in message:
                    self.sent = time.time()
            if self.waiting and self.waiting[0][1] is message:
                self.waiting.popleft()
        settings = self.settings()
        if settings["on"] and settings["computer"] and time.monotonic() >= self.next_beat:
            return self._beat(settings)
        return 5

    def _beat(self, settings):
        """A message for later that is always replaced before its time. When nobody replaces it any
        more, ntfy delivers it."""
        title, line = WORDS[settings["language"]]["silent"]
        priority, tag = LOOKS["silent"]
        try:
            last = self.beat_file.stat().st_mtime
        except FileNotFoundError:
            last = None
        pause = self._send({"topic": settings["topic"], "title": title, "message": line, "priority": priority, "tags": [tag],
                            "delay": f"{SILENT_SECONDS // 60}m", "sequence_id": BEAT})
        if pause:
            return pause
        self.beat_file.touch()
        self.next_beat = time.monotonic() + BEAT_SECONDS
        if last is not None and time.time() - last > SILENT_SECONDS:
            self.add("studio_back", when=last)
        return 5

    def _send(self, message):
        """None once it is dealt with, or how long to wait before trying again."""
        if "cancel" in message:
            request = urllib.request.Request(f"{SERVICE}/{message['cancel']}/{BEAT}", method="DELETE")
        else:
            request = urllib.request.Request(SERVICE, json.dumps(message).encode(), {"Content-Type": "application/json"})
        request.add_header("User-Agent", "geeknet-studio")
        try:
            with urllib.request.urlopen(request, timeout=20) as response:
                response.read(10_000)
        except urllib.error.HTTPError as error:
            log.info("the alert service answered %d", error.code)
            if "cancel" in message and error.code < 500 and error.code != 429:
                return None
            self.error = "alerts_limit" if error.code == 429 else "alerts_refused"
            return None if 400 <= error.code < 500 and error.code != 429 else 300
        except OSError:
            self.error = "alerts_offline"
            return 30
        self.error = None
        return None
