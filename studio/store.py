"""Settings on disk, their validation, and user accounts."""

import base64
import collections
import copy
import hashlib
import hmac
import json
import logging
import os
import re
import secrets
import shutil
import struct
import tempfile
import threading
import time
from pathlib import Path
from urllib.parse import quote, unquote, urlsplit, urlunsplit

from .media import redactor

log = logging.getLogger("studio")

PLATFORMS = {
    "youtube": "rtmps://a.rtmps.youtube.com:443/live2",
    "facebook": "rtmps://live-api-s.facebook.com:443/rtmp",
    "custom": None,
}
SIZES = {720: 1280, 1080: 1920}
# YouTube's recommended H.264 bitrates, kbit/s, up to 30fps and above.
# https://support.google.com/youtube/answer/2853702
BITRATES = {720: (8000, 8000), 1080: (14000, 17000)}

PLAYER = "player"              # in Preview or Program: the channel's own files
FIRST_CHANNEL = "program"       # also how its recordings are named, as before there were channels
DEFAULTS = {
    "next_number": 1,
    "sources": [], "scenes": [], "channels": [],
    "video": {"height": 720, "fps": 30, "bitrate": 0, "encoder": "libx264"},
    "recordings": {"clean": False, "days": 0},      # delete old ones when the disk fills, and after so many days (0: never)
    "alerts": {"on": False, "topic": "", "cameras": True, "streams": True, "computer": True, "seconds": 30, "language": "he"},
}
CHANNEL_DEFAULTS = {
    "destinations": [], "audio": {},
    "recording": False,                     # whether it goes on after a restart
    "program": None, "preview": None, "hidden": False,
    "transition": {"kind": "mix", "duration": 0.8},
    "master": {"volume": 0, "muted": False, "low": 0, "mid": 0, "high": 0, "cut": False},
    "rotation": {"on": False, "seconds": 15},
    "overlays": {"clock": True, "names": False,        # a camera's name can tell strangers where it is
                 "lower": {"on": False, "title": "", "subtitle": ""},
                 "ticker": {"on": False, "text": "", "speed": 2}},
    "logo": {"on": False, "version": 0},    # the client's; version 0 means there is none
    "background": {"version": 0},           # behind files that are sound alone
    # The cameras with a green screen, and what is behind the people: "image", a source or a file.
    "green": {"sources": [], "color": "green", "strength": 50, "behind": "image", "version": 0},
    "slide": {"on": True, "text": "מיד חוזרים"},    # in place of cameras that are lost
    "captions": {"on": False, "language": "he"},        # what is said on air, see captions.py
    "schedule": [],                         # what happens by itself, see schedule.py
    "delay": {"seconds": 0},                # how much later than here the viewers see it
    "library": [],                          # video and sound files, in the order they play
    "player": {"on": False, "loop": True, "file": None},
}


def new_channel(identifier, name):
    return {"id": identifier, "name": name, **copy.deepcopy(CHANNEL_DEFAULTS)}


# A camera's microphone is never on air until someone turns it on.
EQUALIZER = {"low": 0, "mid": 0, "high": 0, "cut": False}
DEFAULT_AUDIO = {"mode": "off", "volume": 0, **EQUALIZER}


class Refused(Exception):
    """A request that cannot be carried out. The code is translated by the interface."""

    def __init__(self, code):
        super().__init__(code)
        self.code = code


# ---------------------------------------------------------------- validation

def text(value, limit, code, required=True):
    if not isinstance(value, str):
        raise Refused(code)
    value = " ".join(value.split())
    if len(value) > limit or (required and not value) or not value.isprintable():
        raise Refused(code)
    return value


def equalizer(request):
    return {**{band: number(request.get(band), -12, 12, "bad_request") for band in ("low", "mid", "high")}, "cut": flag(request.get("cut"))}


def flag(value):
    if not isinstance(value, bool):
        raise Refused("bad_request")
    return value


def number(value, low, high, code):
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not low <= value <= high:
        raise Refused(code)
    return value


def choice(value, options, code="bad_request"):
    if isinstance(value, (dict, list)) or value not in options:
        raise Refused(code)
    return value


def checked_url(value, schemes, code):
    if not isinstance(value, str) or len(value) > 1000 or re.search(r"[\s\x00-\x1f\\]", value):
        raise Refused(code)
    try:
        parts = urlsplit(value)
        valid = parts.scheme in schemes and parts.hostname and parts.port != 0
    except ValueError:
        valid = False
    if not valid:
        raise Refused(code)
    return parts


def source_url(request, previous=None):
    """The camera address with its login inside. Passwords are only ever written, never read."""
    kind = choice(request.get("kind"), ("rtsp", "http"))
    schemes = ("rtsp", "rtsps") if kind == "rtsp" else ("http", "https")
    parts = checked_url(request.get("url"), schemes, "bad_camera_url")
    host = parts.netloc.rpartition("@")[2]
    user = request.get("user") or unquote(parts.username or "")
    password = request.get("password") or unquote(parts.password or "")
    if not isinstance(user, str) or not isinstance(password, str) or len(user + password) > 300:
        raise Refused("bad_request")
    if user and not password and previous:
        old = urlsplit(previous)
        # Never send a saved password to a different device.
        if (old.username, old.hostname) == (quote(user, safe=""), parts.hostname):
            password = unquote(old.password or "")
    if user:
        host = f"{quote(user, safe='')}:{quote(password, safe='')}@{host}"
    redactor.add(password)
    return urlunsplit(parts._replace(netloc=host))


MAX_AREAS = 12


def private_areas(request):
    """The parts of a camera's picture that nobody may see, as shares of it; None without any."""
    areas = request.get("areas")
    if not isinstance(areas, list) or len(areas) > MAX_AREAS:
        raise Refused("too_many" if isinstance(areas, list) else "bad_request")
    result = []
    for area in areas:
        if not isinstance(area, list) or len(area) != 4:
            raise Refused("bad_request")
        x, y, width, height = (round(number(value, 0, 1, "bad_request"), 4) for value in area)
        if width < 0.005 or height < 0.005 or x + width > 1.001 or y + height > 1.001:
            raise Refused("bad_request")
        result.append([x, y, width, height])
    return {"areas": result, "style": choice(request.get("style"), ("blur", "cover"))} if result else None


def public_source(source):
    result = {key: source[key] for key in ("id", "name", "kind")}
    result["private"] = source.get("private")
    if source["kind"] not in ("test", "guest"):
        parts = urlsplit(source["url"])
        result["url"] = urlunsplit(parts._replace(netloc=parts.netloc.rpartition("@")[2]))
        result["user"] = unquote(parts.username or "")
        result["has_password"] = bool(parts.password)
    return result


def stream_key(value):
    if not isinstance(value, str) or not re.fullmatch(r"[\w\-.~%?=&+:;,/]{4,500}", value, re.ASCII):
        raise Refused("bad_key")
    redactor.add(value)
    return value


def video_settings(state):
    """The complete encoder settings derived from what the user chose."""
    video = dict(state["video"])
    video["width"] = SIZES[video["height"]]
    video["bitrate"] = video["bitrate"] or BITRATES[video["height"]][video["fps"] > 30]
    return video


# ---------------------------------------------------------------- files

def write_private(path, data):
    write_private_bytes(path, json.dumps(data, ensure_ascii=False, indent=1).encode())


def write_private_bytes(path, data):
    descriptor, temporary = tempfile.mkstemp(dir=path.parent)       # created with mode 600
    try:
        with os.fdopen(descriptor, "wb") as handle:
            handle.write(data)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(temporary, path)
    except BaseException:       # on a full disk, half a file only takes more room
        os.unlink(temporary)
        raise


def read_json(path, default):
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        return default


class Store:
    def __init__(self, folder):
        self.folder = Path(folder)
        self.recordings = self.folder / "recordings"
        self.recordings.mkdir(parents=True, exist_ok=True)
        self.images = self.folder / "images"            # logos and backgrounds
        self.images_aside = self.folder / "images-aside"
        if self.images_aside.exists() and not self.images.exists():     # the power went in the middle of an exchange
            self.images_aside.rename(self.images)
        self.images.mkdir(exist_ok=True)
        for left in self.folder.glob("images-*"):
            shutil.rmtree(left, ignore_errors=True)
        self.library = self.folder / "library"
        self.library.mkdir(exist_ok=True)
        for unfinished in self.library.glob("upload-*"):
            unfinished.unlink()
        self.path = self.folder / "state.json"
        self.damaged = False
        try:
            self._load()
        except (ValueError, TypeError, KeyError, AttributeError) as error:
            # Start empty rather than not at all, and keep the file for whoever repairs it.
            self.damaged = True
            kept = self.path.with_name(f"state.damaged-{int(time.time())}.json")
            self.path.rename(kept)
            log.error("the settings file is damaged (%s); it was kept as %s", error, kept.name)
            self.state = copy.deepcopy(DEFAULTS)
            self.state["channels"].append(new_channel(FIRST_CHANNEL, "ראשי"))

    def write_images(self, images):
        """name -> PNG, into a folder of their own, which exchange_images() puts to use."""
        folder = Path(tempfile.mkdtemp(prefix="images-", dir=self.folder))
        try:
            for name, image in images.items():
                write_private_bytes(folder / name, image)
        except BaseException:
            shutil.rmtree(folder, ignore_errors=True)
            raise
        return folder

    def exchange_images(self, folder):
        """The images in use and those in the folder change places. It needs no room on the disk."""
        self.images.rename(self.images_aside)
        folder.rename(self.images)
        self.images_aside.rename(folder)

    def _load(self):
        self.state = copy.deepcopy(DEFAULTS)
        saved = read_json(self.path, {})
        for key, value in DEFAULTS.items():
            if value is not None and not isinstance(saved.get(key, value), type(value)):
                raise ValueError(f"wrong type: {key}")
        self.state.update(saved)
        for key, value in DEFAULTS.items():
            if isinstance(value, dict):         # parts that a newer version added
                self.state[key] = {**copy.deepcopy(value), **self.state[key]}
        if not self.state["channels"]:
            self._move_to_first_channel()
        for channel in self.state["channels"]:
            for key, value in CHANNEL_DEFAULTS.items():
                if value is not None and not isinstance(channel.setdefault(key, copy.deepcopy(value)), type(value)):
                    raise ValueError(f"wrong type: {key}")
                if isinstance(value, dict):         # parts that a newer version added
                    channel[key] = {**copy.deepcopy(value), **channel[key]}
        for source in self.state["sources"]:
            if source["kind"] != "test":
                redactor.add(urlsplit(source["url"]).password)
        for channel in self.state["channels"]:
            for destination in channel["destinations"]:
                redactor.add(destination["key"])

    def _move_to_first_channel(self):
        """Settings from before there were channels had one program for the whole studio."""
        channel = new_channel(FIRST_CHANNEL, "ראשי")
        for key in CHANNEL_DEFAULTS:
            if key in self.state:
                channel[key] = self.state.pop(key)
        for source in self.state["sources"]:
            if "audio" in source:
                channel["audio"][source["id"]] = source.pop("audio")
        self.state["channels"].append(channel)

    def save(self):
        write_private(self.path, self.state)

    def new_id(self, prefix):
        value = self.state["next_number"]
        self.state["next_number"] += 1
        return f"{prefix}{value}", value


ROLES = ("viewer", "operator", "admin")     # each one may do everything the one before it may
MAX_USERS = 50
KEEP = object()
User = collections.namedtuple("User", "name role channels")     # channels: ids, or None for all of them


def allowed(role, needed):
    return role in ROLES and ROLES.index(role) >= ROLES.index(needed)


class Users:
    """Accounts with a password and a mandatory authenticator-app code (TOTP, RFC 6238)."""

    RECOVERY_CODES = 8

    def __init__(self, folder):
        self.path = Path(folder) / "users.json"
        self.lock = threading.Lock()

    @staticmethod
    def _hash(password, salt):
        return hashlib.scrypt(password.encode(), salt=bytes.fromhex(salt), n=2 ** 15, r=8, p=1,
                              maxmem=64 * 1024 * 1024).hex()

    def exists(self, name):
        return name in read_json(self.path, {})

    @staticmethod
    def _role(entry):
        """Users from before there were roles could do everything, and still can."""
        return entry.get("role", "admin")

    @classmethod
    def _channels(cls, entry):
        """Administrators have every channel, and so do users from before there were channels."""
        return None if cls._role(entry) == "admin" else entry.get("channels")

    def _save(self, users):
        """The studio is never left without someone who can manage it."""
        if not any(self._role(entry) == "admin" for entry in users.values()):
            raise Refused("last_admin")
        write_private(self.path, users)

    def set(self, name, password=None, reset_code=False, role=None, new=False, channels=KEEP):
        """Create a user or change one. Whatever is left out stays as it was."""
        if not isinstance(name, str) or not re.fullmatch(r"[A-Za-z0-9._-]{2,32}", name):
            raise Refused("bad_user")
        if password is not None and not (isinstance(password, str) and 10 <= len(password) <= 200):
            raise Refused("short_password")
        if role is not None:
            choice(role, ROLES)
        with self.lock:
            users = read_json(self.path, {})
            if new and name.lower() in (other.lower() for other in users):
                raise Refused("user_exists")
            if name not in users and len(users) >= MAX_USERS:
                raise Refused("too_many")
            entry = users.get(name, {})
            if password is None:
                if not entry:
                    raise Refused("not_found")
                if reset_code:      # or whoever knows the old password could set up the second step
                    raise Refused("reset_needs_password")
            else:
                salt = secrets.token_hex(16)
                entry = {**entry, "salt": salt, "hash": self._hash(password, salt)}
            if reset_code:
                entry = {key: entry[key] for key in ("salt", "hash", "role", "channels") if key in entry}
            users[name] = {**entry, "role": role or self._role(entry)}
            if channels is not KEEP:
                users[name]["channels"] = channels
            self._save(users)

    def remove(self, name):
        with self.lock:
            users = read_json(self.path, {})
            if not isinstance(name, str) or name not in users:
                return False
            del users[name]
            self._save(users)
        return True

    def list(self):
        return [{"name": name, "role": self._role(entry), "channels": self._channels(entry),
                 "enrolled": bool(entry.get("totp"))}
                for name, entry in sorted(read_json(self.path, {}).items())]

    def access(self, name):
        """(version, role, channels). The version changes whenever the password does; None once the
        user is gone."""
        entry = read_json(self.path, {}).get(name)
        return (entry["hash"], self._role(entry), self._channels(entry)) if entry else (None, None, [])

    def verify(self, name, password):
        """Takes the same time whether or not the user exists."""
        entry = read_json(self.path, {}).get(name)
        salt, expected = (entry["salt"], entry["hash"]) if entry else ("00" * 16, "")
        with self.lock:     # one at a time, so guesses cannot use up the memory
            actual = self._hash(password, salt)
        return hmac.compare_digest(actual, expected)

    def enrolled(self, name):
        return bool(read_json(self.path, {}).get(name, {}).get("totp"))

    def enroll(self, name, secret, code):
        """Turn the second step on, once the app shows a correct code. Returns recovery codes."""
        step = matching_step(secret, code)
        if step is None:
            raise Refused("bad_code")
        codes = [f"{secrets.token_hex(3)}-{secrets.token_hex(3)}" for _ in range(self.RECOVERY_CODES)]
        with self.lock:
            users = read_json(self.path, {})
            if users[name].get("totp"):
                raise Refused("bad_code")
            users[name].update(totp=secret, last_step=step,
                               recovery=[hashlib.sha256(code.encode()).hexdigest() for code in codes])
            write_private(self.path, users)
        return codes

    def verify_code(self, name, code):
        """Each code works once, whether from the app or from the recovery list."""
        if not isinstance(code, str):
            return False
        code = code.strip().lower()
        with self.lock:
            users = read_json(self.path, {})
            entry = users.get(name, {})
            step = matching_step(entry["totp"], code) if entry.get("totp") else None
            if step is not None and step > entry["last_step"]:
                entry["last_step"] = step
            else:
                digest = hashlib.sha256(code.encode()).hexdigest()
                if digest not in entry.get("recovery", []):
                    return False
                entry["recovery"].remove(digest)
            write_private(self.path, users)
        return True


def totp(secret, step):
    digest = hmac.new(base64.b32decode(secret), struct.pack(">Q", step), "sha1").digest()
    offset = digest[-1] & 15
    return f"{(struct.unpack('>I', digest[offset:offset + 4])[0] & 0x7FFFFFFF) % 1_000_000:06d}"


def matching_step(secret, code):
    """The 30-second step a code belongs to, allowing for a clock that is slightly off."""
    if not isinstance(code, str):
        return None
    now = int(time.time()) // 30
    for step in (now - 1, now, now + 1):
        if hmac.compare_digest(totp(secret, step).encode(), code.strip().encode()):
            return step
    return None
