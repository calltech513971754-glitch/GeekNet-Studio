"""All the settings of a studio in one file, for a new computer or after a mistake.

It holds camera passwords and stream keys, so it exists only encrypted, with a password that is
not kept anywhere. Users, recordings and files are not in it."""

import base64
import hashlib
import hmac
import json
import os
import re
import secrets
import subprocess
import tempfile
from pathlib import Path

from . import VERSION, alerts, captions, delay, guests, schedule, store
from .store import Refused, choice, number

MARK = b"GeekNet Studio backup 1\n"
MAX_BYTES = 60_000_000
IMAGE_NAME = re.compile(r"(logo|background|green)-(program|p\d+)\.png")


def _keys(password, salt):
    if not isinstance(password, str) or not 10 <= len(password) <= 200:
        raise Refused("backup_password")
    found = hashlib.scrypt(password.encode(), salt=salt, n=2 ** 15, r=8, p=1, dklen=64, maxmem=64 * 1024 * 1024)
    return found[:32], found[32:]


def _cipher(data, key, *direction):
    """AES by the openssl command, which every studio has. The key goes through a pipe, never on the command line."""
    read_end, write_end = os.pipe()
    try:
        os.write(write_end, key.hex().encode() + b"\n")
        os.close(write_end)
        return subprocess.run(["openssl", "enc", *direction, "-aes-256-cbc", "-pbkdf2", "-salt", "-pass", f"fd:{read_end}"],
                              input=data, capture_output=True, pass_fds=(read_end,), check=True, timeout=60).stdout
    finally:
        os.close(read_end)


def pack(studio_store, state, password):
    salt = secrets.token_bytes(16)
    encryption, seal = _keys(password, salt)
    images = {path.name: base64.b64encode(path.read_bytes()).decode()
              for path in studio_store.images.iterdir() if IMAGE_NAME.fullmatch(path.name)}
    data = salt + _cipher(json.dumps({"version": VERSION, "state": state, "images": images}).encode(), encryption, "-e")
    return MARK + hmac.digest(seal, MARK + data, "sha256") + data


def unpack(data, password):
    """(settings, images) out of a file. The settings are checked; the images are not yet."""
    if not data.startswith(MARK) or len(data) < len(MARK) + 64:
        raise Refused("not_a_backup")
    sealed, data = data[len(MARK):len(MARK) + 32], data[len(MARK) + 32:]
    encryption, seal = _keys(password, data[:16])
    if not hmac.compare_digest(sealed, hmac.digest(seal, MARK + data, "sha256")):
        raise Refused("backup_wrong_password")
    try:
        found = json.loads(_cipher(data[16:], encryption, "-d"))
        images = {name: base64.b64decode(image, validate=True) for name, image in found["images"].items() if IMAGE_NAME.fullmatch(name)}
        with tempfile.TemporaryDirectory() as folder:       # read it exactly as at a start, with what newer versions added
            Path(folder, "state.json").write_text(json.dumps(found["state"]), encoding="utf-8")
            fresh = store.Store(folder)
            if fresh.damaged:
                raise Refused("not_a_backup")
            try:
                _check(fresh.state)
            except Refused as error:
                raise ValueError from error
            return fresh.state, images
    except (ValueError, TypeError, KeyError, AttributeError, subprocess.SubprocessError):
        raise Refused("not_a_backup") from None


def _same_kind(value, example):
    if isinstance(example, dict):
        return isinstance(value, dict) and all(key in value and _same_kind(value[key], item) for key, item in example.items())
    if example is None:
        return value is None or isinstance(value, str)
    if isinstance(example, bool) or isinstance(value, bool):
        return isinstance(value, type(example))
    return isinstance(value, (int, float) if isinstance(example, (int, float)) else type(example))


def _check(state):
    """What the studio later uses in addresses, file names and commands is what it would have accepted by hand."""
    def require(right):
        if not right:
            raise ValueError
    def ids(items, letter):
        found = [item["id"] for item in items]
        require(len(set(found)) == len(found) and all(re.fullmatch(letter + r"\d+", identifier) for identifier in found))
        return set(found)

    for key in set(state) - set(store.DEFAULTS):
        del state[key]
    require(_same_kind(state, store.DEFAULTS))
    choice(state["video"]["height"], store.SIZES)
    choice(state["video"]["fps"], (25, 30, 50, 60))
    choice(state["video"]["encoder"], ("libx264", "h264_nvenc"))
    number(state["video"]["bitrate"], 0, 50000, "bad_request")
    require(re.fullmatch(r"[a-z0-9-]{0,60}", state["alerts"]["topic"]))
    choice(state["alerts"]["language"], alerts.WORDS)
    choice(state["alerts"]["seconds"], alerts.DELAYS)
    sources = ids(state["sources"], "s")
    for source in state["sources"]:
        store.text(source["name"], 80, "bad_name")
        if source["kind"] == "guest":       # one link belongs to one studio
            source.update(url=guests.NOWHERE, room=guests.new_room())
        elif source["kind"] != "test":
            source["url"] = store.source_url({"kind": source["kind"], "url": source["url"]})
        if source.get("private"):
            source["private"] = store.private_areas(source["private"])
    scenes = ids(state["scenes"], "c")
    for scene in state["scenes"]:
        store.text(scene["name"], 80, "bad_name")
        choice(scene["kind"], ("grid", "pip"))
        require(isinstance(scene["sources"], list) and scene["sources"] and set(scene["sources"]) <= sources)
    names = [channel["id"] for channel in state["channels"]]
    require(1 <= len(names) <= 8 and len(set(names)) == len(names) and all(re.fullmatch(r"program|p\d+", name) for name in names))
    for channel in state["channels"]:
        for key in set(channel) - set(store.CHANNEL_DEFAULTS) - {"id", "name"}:
            del channel[key]
        store.text(channel["name"], 80, "bad_name")
        require(_same_kind(channel, store.CHANNEL_DEFAULTS))
        choice(channel["delay"]["seconds"], delay.CHOICES)
        channel["captions"] = {"on": False, "language": choice(channel["captions"]["language"], captions.LANGUAGES)}
        channel["recording"] = False
        choice(channel["transition"]["kind"], ("mix", "wipe"))
        number(channel["transition"]["duration"], 0.2, 5, "bad_request")
        number(channel["rotation"]["seconds"], 3, 3600, "bad_request")
        choice(channel["overlays"]["ticker"]["speed"], (1, 2, 3))
        choice(channel["green"]["color"], ("green", "blue"))
        number(channel["green"]["strength"], 0, 100, "bad_request")
        require(set(channel["green"]["sources"]) <= sources)
        store.equalizer(channel["master"])
        for audio in channel["audio"].values():
            choice(audio["mode"], ("off", "on", "follow"))
            number(audio["volume"], -60, 12, "bad_request")
            store.equalizer({**store.EQUALIZER, **audio})
        files = ids(channel["library"], "f")
        for item in channel["library"]:
            require(isinstance(item["bytes"], int) and isinstance(item["name"], str) and isinstance(item["listed"], bool) and isinstance(item["audio"], bool))
        if channel["green"]["behind"] not in {"image"} | sources | files:
            channel["green"]["behind"] = "image"
        ids(channel["schedule"], "t")
        channel["schedule"] = [{"id": item["id"], **schedule.entry(item)} for item in channel["schedule"]]
        for place in ("program", "preview"):
            if channel[place] not in sources | scenes:
                channel[place] = None
        ids(channel["destinations"], "d")
        for destination in channel["destinations"]:
            store.text(destination["name"], 80, "bad_name")
            store.stream_key(destination["key"])
            if choice(destination["platform"], store.PLATFORMS) == "custom":
                store.checked_url(destination["server"], ("rtmp", "rtmps"), "bad_request")
            destination["on"] = False       # nothing goes on air by itself
