"""The studio's number, fault reports, and updates: everything it exchanges with its makers."""

import base64
import binascii
import json
import logging
import os
import platform
import re
import secrets
import shutil
import threading
import time
import traceback
import urllib.error
import urllib.request
from pathlib import Path

from . import VERSION
from .media import redactor
from .store import Refused, flag, read_json, write_private

log = logging.getLogger("studio")

# The same relay as What's New. It opens an issue in a private repository, and it holds the
# GitHub key, so there is none here.
REPORT_URL = "https://ct-report.calltech513971754.workers.dev/report"
UPDATE_URL = "https://github.com/calltech513971754-glitch/GeekNet-Studio/releases/latest/download/latest.json"
APP, BRAND = "GeekNet Studio", "geeknet"
UPDATE_STATUS = Path("/var/lib/geeknet-studio-update/status.json")     # written by the root updater
SIGNERS = Path(__file__).resolve().parent.parent / "system" / "signers"        # the keys that may sign a new version
MAX_SHOT = 4 * 1024 * 1024
REPORTS_PER_HOUR = 5            # the relay's own limit
AUTOMATIC_PER_DAY = 3
RETRY_SECONDS = 900
CHECK_SECONDS = 6 * 3600
NIGHT = range(3, 5)             # local hours in which an update may start by itself
TRIAL_SECONDS = 20 * 3600       # trial studios install a version one night before the others
LONGEST_WAIT = 3 * 86400        # but new versions every day do not keep the others waiting for ever
REFUSED_SECONDS = 20 * 3600     # a version without a valid signature is asked for again the next night, not all night
KEPT_REPORTS = 50
SETTINGS = ("automatic_reports", "automatic_updates", "interrupt", "trial", "office")
LETTERS = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"        # without I, L, O and U, which are misread


def new_number():
    parts = ("".join(secrets.choice(LETTERS) for _ in range(4)) for _ in range(3))
    return "GS-" + "-".join(parts)


def newer(version, than):
    try:
        return tuple(map(int, version.split("."))) > tuple(map(int, than.split(".")))
    except (ValueError, AttributeError):
        return False


def masked(line, names=(), people=()):
    """A log line without names, addresses or long numbers."""
    line = redactor.clean(line)
    for name in people:         # whole words only: a user may be called "a"
        line = re.sub(rf"(?<!\w){re.escape(name)}(?!\w)", "<user>", line)
    for identifier, name in names:
        line = line.replace(name, identifier)
    line = re.sub(r"[a-z]+://\S+", "<address>", line, flags=re.I)
    line = re.sub(r"[\w.%+-]+@[\w.-]+\.\w{2,}", "<mail>", line)
    line = re.sub(r"\b\d{1,3}(\.\d{1,3}){3}\b", "<ip>", line)
    return re.sub(r"\d[\d -]{5,}\d", "<number>", line)[:300]


class Faults(logging.Handler):
    """Keeps the last warnings for reports, and reports the studio's own errors."""

    def __init__(self, support):
        super().__init__(logging.WARNING)
        self.support, self.lines = support, []

    def emit(self, record):
        try:
            self.lines = [*self.lines[-39:], (record.created, record.levelname, record.getMessage())]
            if record.exc_info and record.exc_info[1] and record.levelno >= logging.ERROR:
                self.support.automatic(record.exc_info[1])
        except Exception:       # a fault in here must not cause another one
            self.handleError(record)


class Support:
    def __init__(self, studio, folder):
        self.studio, self.folder = studio, Path(folder)
        self.path = self.folder / "support.json"
        self.outbox = self.folder / "outbox"
        self.outbox.mkdir(exist_ok=True)
        self.updates = self.folder / "updates"
        self.updates.mkdir(exist_ok=True)
        self.lock = threading.Lock()
        try:
            saved = read_json(self.path, {})
        except ValueError:
            saved = {}
        self.state = {"number": new_number(), "automatic_reports": True, "automatic_updates": True, "interrupt": False, "trial": False, "office": True, "found": None,
                      "reports": [], "times": [], "seen": {}, **(saved if isinstance(saved, dict) else {})}
        self.people = list              # the names of the users, when there is a server
        self.available = None           # a newer version that can be installed
        self.update_error = None
        self.checked = 0.0
        self.installing = 0.0
        self.wake = threading.Event()
        self.closing = threading.Event()
        self.started = time.time()
        self.faults = Faults(self)
        self._save()

    @property
    def number(self):
        return self.state["number"]

    def _save(self):
        write_private(self.path, self.state)

    def start(self):
        log.addHandler(self.faults)
        threading.Thread(target=self._loop, daemon=True).start()

    def close(self):
        log.removeHandler(self.faults)
        self.closing.set()
        self.wake.set()

    def _loop(self):
        self.closing.wait(20)       # let the cameras connect first
        while not self.closing.is_set():
            try:
                self.report_failed_update()
                self.send_waiting()
                if time.time() - self.checked > CHECK_SECONDS:
                    self.check()
                if self.may_install():
                    self.install()
            except Exception as error:
                log.warning("support: %s", type(error).__name__)
            self.wake.wait(60)
            self.wake.clear()

    # ------------------------------------------------------------ reports

    def details(self, user="", role="", language="", browser=""):
        """What the technical details box sends. Shown to the user before sending."""
        studio = self.studio
        with studio.lock:
            named = [(item["id"], item["name"]) for kind in ("sources", "scenes", "channels") for item in studio.state[kind]]
            named += [(item["id"], item["name"]) for channel in studio.state["channels"]
                      for item in [*channel["destinations"], *channel["library"]]]
            facts = {
                "cameras": {source["id"]: f"{source['kind']}, {studio.workers[source['id']].status()}"
                            for source in studio.state["sources"] if source["id"] in studio.workers},
                "channels": len(studio.channels),
                "on_air": sum(bool(channel.destinations) for channel in studio.channels.values()),
                "recording": sum(bool(channel.recorder) for channel in studio.channels.values()),
                "picture": f"{studio.video['height']}p{studio.video['fps']} {studio.video['encoder']}"}
        named.sort(key=lambda pair: -len(pair[1]))
        people = sorted(self.people(), key=len, reverse=True)
        try:
            memory = {line.split(":")[0]: int(line.split()[1]) // 1024 for line in Path("/proc/meminfo").read_text().splitlines()[:3]}
        except (OSError, ValueError, IndexError):
            memory = {}
        return {"app": APP, "version": VERSION, "install": self.number, "user": user, "role": role,
                "system": self._system(), "machine": platform.machine(), "processors": os.cpu_count(),
                "load": round(os.getloadavg()[0], 1), "memoryMB": memory.get("MemTotal"), "freeMB": memory.get("MemAvailable"),
                "diskFreeGB": shutil.disk_usage(self.folder).free // 10 ** 9,
                "uptimeMin": round((time.time() - self.started) / 60), "lang": str(language)[:5], "browser": str(browser)[:200],
                **facts, "log": [f"{time.strftime('%d.%m %H:%M:%S', time.localtime(when))} {level} {masked(line, named, people)}"
                                 for when, level, line in self.faults.lines]}

    @staticmethod
    def _system():
        try:
            return platform.freedesktop_os_release().get("PRETTY_NAME", "Linux")
        except OSError:
            return "Linux"

    def report(self, user, role, request, browser=""):
        """A user's report. Returns the issue number, or None when it waits to be sent."""
        words = request.get("text")
        contact = request.get("contact") or ""
        if not isinstance(words, str) or not isinstance(contact, str) or len(words) > 5000 or len(contact) > 150:
            raise Refused("long_text")
        words = words.strip()
        if len(words) < 3:
            raise Refused("report_empty")
        shot = self._shot(request.get("shot"))
        with self.lock:
            now = time.time()
            self.state["times"] = [when for when in self.state["times"] if now - when < 3600]
            if len(self.state["times"]) >= REPORTS_PER_HOUR:
                raise Refused("report_wait")
            self.state["times"].append(now)
        details = self.details(user, role, request.get("language", ""), browser) if request.get("details") is True else None
        return self._file(user, words, " · ".join(filter(None, (f"{user} ({role})", contact.strip()))), shot, details)

    @staticmethod
    def _shot(value):
        if value is None:
            return None
        try:
            data = base64.b64decode(value, validate=True)
        except (TypeError, ValueError, binascii.Error):
            raise Refused("bad_image") from None
        kind = "image/png" if data.startswith(b"\x89PNG") else "image/jpeg" if data.startswith(b"\xff\xd8") else None
        if not kind or len(data) > MAX_SHOT:
            raise Refused("bad_image")
        return {"mime": kind, "data": value}

    def automatic(self, error):
        """An error of the studio itself: where it was, never what it was about. Each one once per version."""
        if not self.state["automatic_reports"]:
            return
        frames = [f"{Path(frame.filename).name}:{frame.lineno} {frame.name}" for frame in traceback.extract_tb(error.__traceback__)]
        if self._first(f"{VERSION} {type(error).__name__} {frames[-1] if frames else ''}"):
            words = f"[automatic] {type(error).__name__}\n" + "\n".join(frames)
            threading.Thread(target=self._quietly, args=(words,), daemon=True).start()

    def report_failed_update(self):
        """The makers have to know before the other studios install it."""
        failed = self.failed()
        if failed and self.state["automatic_reports"] and self._first(f"{VERSION} update {failed}"):
            self._quietly(f"[automatic] The update from {VERSION} to {failed} did not work, and was undone")
        if self.refused() and self.state["automatic_reports"] and self._first(f"{VERSION} update refused"):
            self._quietly("[automatic] A version without a valid signature was offered, and was not installed")

    def _first(self, mark):
        with self.lock:
            seen, now = self.state["seen"], time.time()
            if mark in seen or sum(now - when < 86400 for when in seen.values()) >= AUTOMATIC_PER_DAY:
                return False
            self.state["seen"] = {**{key: when for key, when in seen.items() if key.startswith(VERSION)}, mark: now}
        return True

    def _quietly(self, words):
        try:
            self._file("", words[:5000], "automatic", None, self.details())
        except Exception as error:
            log.warning("support: %s", type(error).__name__)

    def _file(self, user, words, contact, shot, details):
        identifier = secrets.token_hex(8)
        write_private(self.outbox / f"{identifier}.json", {
            "v": 1, "brand": BRAND, "app": APP, "version": VERSION, "install": self.number,
            "at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()), "text": words, "contact": contact, "shot": shot, "tech": details})
        with self.lock:
            self.state["reports"] = [{"id": identifier, "time": time.time(), "user": user, "text": words[:200], "number": None,
                                      "version": VERSION}, *self.state["reports"]][:KEPT_REPORTS]
            self._save()
        return self._send(identifier)

    def _send(self, identifier):
        path = self.outbox / f"{identifier}.json"
        try:
            body = path.read_bytes()
        except FileNotFoundError:
            return None
        request = urllib.request.Request(REPORT_URL, body, {"Content-Type": "application/json", "User-Agent": "geeknet-studio"})
        try:
            with urllib.request.urlopen(request, timeout=30) as response:
                number = json.loads(response.read(10_000)).get("number", 0)
        except urllib.error.HTTPError as error:
            log.info("the report server answered %d", error.code)
            if error.code in (400, 413):        # it will never be accepted
                path.unlink(missing_ok=True)
                raise Refused("report_refused") from None
            return None
        except (OSError, ValueError, AttributeError):
            return None                         # no connection: it waits in the outbox
        path.unlink(missing_ok=True)
        with self.lock:
            for item in self.state["reports"]:
                if item["id"] == identifier:
                    item["number"] = number
            self._save()
        return number

    def send_waiting(self):
        for path in sorted(self.outbox.glob("*.json"), key=lambda item: item.stat().st_mtime):
            if self.closing.is_set() or time.time() - path.stat().st_mtime < 60:
                return
            try:
                sent = self._send(path.stem)
            except Refused:
                continue
            if sent is None:
                self.closing.wait(RETRY_SECONDS)
                return

    # ------------------------------------------------------------ updates

    @staticmethod
    def _status():
        """What the root updater said about its last try."""
        try:
            status = read_json(UPDATE_STATUS, {})
        except (OSError, ValueError):
            return {}
        return status if isinstance(status, dict) else {}

    def failed(self):
        status = self._status()
        return status.get("version") if status.get("result") == "failed" else None

    def refused(self):
        """When the updater refused a version, because it had no valid signature of GeekNet."""
        when = self._status().get("refused")
        return when if isinstance(when, (int, float)) and time.time() - when < REFUSED_SECONDS else 0

    def check(self):
        """Ask whether there is a newer version. The updater, not the studio, downloads it."""
        self.checked, self.update_error = time.time(), None
        request = urllib.request.Request(UPDATE_URL, headers={"User-Agent": "geeknet-studio"})
        try:
            with urllib.request.urlopen(request, timeout=30) as response:
                version = json.loads(response.read(10_000))["version"]
            if not re.fullmatch(r"\d+\.\d+\.\d+", version):
                raise ValueError("no version")
        except (OSError, ValueError, KeyError, TypeError) as error:
            log.info("no update information: %s", type(error).__name__)
            self.update_error = "update_offline"
            return
        found = version if newer(version, VERSION) and version != self.failed() else None
        if found and found != (self.state["found"] or {}).get("version"):
            self.studio.activity.add("", "update-ready", found)
            with self.lock:
                first = (self.state["found"] or {}).get("first", time.time())
                self.state["found"] = {"version": found, "time": time.time(), "first": first}
        if not found:
            self.state["found"] = None
        with self.lock:
            self._save()
        self.available = found

    def waiting(self):
        """Whether the trial studios still have this version to themselves."""
        found, now = self.state["found"], time.time()
        return bool(found and not self.state["trial"] and now - found["time"] < TRIAL_SECONDS and now - found["first"] < LONGEST_WAIT)

    def on_air(self):
        with self.studio.lock:
            return any(channel.busy() for channel in self.studio.channels.values())

    @staticmethod
    def has_keys():
        """A version without keys can check no signature, so it is only updated by hand."""
        try:
            return re.search(r"^geeknet ", SIGNERS.read_text(encoding="utf-8"), re.M) is not None
        except (OSError, ValueError):
            return False

    def can_install(self):
        """Only a studio that was installed as a service has the updater that does the work."""
        return UPDATE_STATUS.parent.is_dir() and self.has_keys()

    def may_install(self):
        return bool(self.available and self.state["automatic_updates"] and self.can_install() and not self.installing and not self.waiting() and not self.refused()
                    and time.localtime().tm_hour in NIGHT and (self.state["interrupt"] or not self.on_air()))

    def install(self, user="", address="", interrupt=False):
        """Ask the updater to start. It goes back if the new version does not work."""
        if not self.available:
            raise Refused("no_update")
        if not self.can_install():
            raise Refused("update_by_hand")
        if user and self.on_air() and not interrupt:
            raise Refused("update_on_air")
        self.installing = time.time()
        self.studio.activity.add(user, "update-start", self.available, address=address)
        (self.updates / "install").touch()

    def settings(self, request):
        for key in SETTINGS:
            if key in request:
                self.state[key] = flag(request[key])
        with self.lock:
            self._save()
        self.wake.set()
        self.studio.office.changed()

    def snapshot(self, user, admin):
        """Everyone sees the studio's number and their own reports; administrators see all of them."""
        if self.installing and (time.time() - self.installing > 600 or self.refused() > self.installing):
            self.installing = 0.0       # the updater never came, or it refused
        reports = [{key: item[key] for key in ("id", "time", "user", "text", "number", "version")}
                   for item in self.state["reports"] if admin or item["user"] == user]
        result = {"number": self.number, "reports": reports[:20]}
        if admin:
            result.update({key: self.state[key] for key in SETTINGS}, waiting=self.waiting(),
                          available=self.available, checked=self.checked, error=self.update_error, failed=self.failed(), refused=bool(self.available and self.refused()),
                          installing=bool(self.installing), service=self.can_install(), keys=self.has_keys(),
                          office_seen=self.studio.office.answered, approved=self.studio.office.approved)
        return result

