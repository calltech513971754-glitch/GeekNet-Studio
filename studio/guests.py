"""A guest who joins from a browser by a link. To the rest of the studio it is a camera."""

import collections
import json
import logging
import os
import queue
import secrets
import struct
import subprocess
import sys
import threading
import time
from pathlib import Path

import numpy as np

from . import media, office, picture, sound
from .store import Refused

log = logging.getLogger("studio")

BACK_SIZE = (640, 360)          # of Program, as the guest sees it
BACK_FPS = 15
NOWHERE = "http://127.0.0.1:9/"     # an address for versions of the studio that do not know guests


def new_room():
    return secrets.token_urlsafe(24)


def link(source):
    return f"{office.CLOUD}/g/{source['room']}"


class Guest(media.SourceWorker):
    def __init__(self, source, video, number, key):
        """number, key: of this studio, for the room."""
        super().__init__(source, video)
        self.settings = {"cloud": office.CLOUD, "room": source["room"], "number": number, "key": key,
                         "width": video["width"], "height": video["height"]}
        self.every = max(1, round(video["fps"] / BACK_FPS))
        self.rounds = 0
        self.has_sound = True
        self.commands = threading.Lock()
        self.forget()

    def forget(self):
        self.room = False           # whether the link works now
        self.waiting = collections.OrderedDict()        # who asks to come in: id -> name
        self.guest = None           # {"id", "name", "channel", "since"} of whoever was let in
        self.back = queue.Queue(20)
        self.on_air = False
        self.frame = None

    def status(self):
        if self.current() is not None:
            return "online"
        return "connecting" if self.guest else "waiting"

    def snapshot(self):
        guest = self.guest
        return {"room": self.room, "waiting": [{"id": key, "name": name} for key, name in list(self.waiting.items())],
                "name": guest and guest["name"], "since": guest and guest["since"]}

    # ------------------------------------------------------------ what the producer does

    def say(self, **words):
        with self.commands:
            try:
                self.process.stdin.write(json.dumps(words).encode() + b"\n")
                self.process.stdin.flush()
            except (OSError, ValueError, AttributeError):
                raise Refused("guest_offline") from None

    def admit(self, identifier, channel):
        name = self.waiting.get(identifier)
        if name is None:
            raise Refused("guest_gone")
        self.say(admit=identifier)
        self.waiting.pop(identifier, None)
        self.error = None
        self.guest = {"id": identifier, "name": name, "channel": channel, "since": None}
        self.on_air = None          # to be told again
        return name

    def refuse(self, identifier):
        name = self.waiting.pop(identifier, None)
        if name is None:
            raise Refused("guest_gone")
        self.say(refuse=identifier)
        return name

    def hang_up(self):
        if not self.guest:
            raise Refused("guest_gone")
        self.say(hang_up=True)
        return self.guest["name"]

    # ------------------------------------------------------------ what the guest sees and hears

    def follows(self, channel):
        guest = self.guest
        return bool(guest and guest["channel"] == channel)

    def give(self, frame, samples, on_air):
        """Program with its sound, without the guest's own voice. Never blocks."""
        self.rounds += 1
        try:
            if on_air != self.on_air:
                self.on_air = on_air
                self.say(on_air=on_air)
            self.back.put_nowait((b"A", samples))
            if frame is not None and self.rounds % self.every == 0:
                self.back.put_nowait((b"V", picture.resized(frame, *BACK_SIZE)))
        except (queue.Full, Refused):
            pass

    def _write_back(self, descriptor, items):
        with os.fdopen(descriptor, "wb", buffering=0) as pipe:
            try:
                while (item := items.get()) is not None:
                    kind, data = item
                    data = data if isinstance(data, bytes) else np.ascontiguousarray(data).tobytes()
                    data = struct.pack("<cI", kind, len(data)) + data
                    while data:
                        data = data[pipe.write(data):]
            except OSError:
                pass        # the process ended

    # ------------------------------------------------------------ the process

    def session(self):
        self.forget()
        outside, inside = [], []        # the ends of the pipes that the process gets, and ours
        for name in ("pictures", "sound", "back"):
            read_end, write_end = os.pipe()
            outside.append(read_end if name == "back" else write_end)
            inside.append(write_end if name == "back" else read_end)
        pictures, voice, back = inside
        try:
            process = self.spawn([sys.executable, "-B", str(Path(__file__).with_name("caller.py")), *map(str, outside)],
                                 stdin=subprocess.PIPE, stdout=subprocess.PIPE, pass_fds=outside, preexec_fn=lambda: os.nice(5))
        except OSError:
            for descriptor in inside:
                os.close(descriptor)
            raise
        finally:
            for descriptor in outside:
                os.close(descriptor)
        items = self.back
        readers = [threading.Thread(target=target, args=arguments, daemon=True) for target, arguments in (
            (self._read_pictures, (pictures,)), (self._read_sound, (voice,)), (self._write_back, (back, items)))]
        for reader in readers:
            reader.start()
        try:
            self.say(**self.settings)
            for line in process.stdout:
                self._heard(json.loads(line))
        except Refused:
            pass
        finally:
            self.room, self.guest = False, None
            self.waiting.clear()
            with self.commands:
                try:
                    process.stdin.close()
                except OSError:
                    pass
            while True:             # makes room for the end
                try:
                    items.put_nowait(None)
                    break
                except queue.Full:
                    items.get()
            media.stop_process(process)
            for reader in readers:
                reader.join(2)
            self.frame = None

    def _heard(self, words):
        if "room" in words:
            self.room = words["room"]
            self.waiting.clear()        # those who still wait are announced again
        if "knock" in words:
            self.waiting[words["knock"]] = "".join(letter for letter in words["name"] if letter.isprintable())
        if "leave" in words:
            self.waiting.pop(words["leave"], None)
        if "guest" in words and self.guest:
            self.guest["since"] = time.time()
        if "left" in words and self.guest and words["left"] == self.guest["id"]:
            self.guest = self.frame = self.since = None
        self.error = words.get("error") or (None if words.get("room") else self.error)

    def _read_pictures(self, descriptor):
        size = self.width * self.height * 3 // 2
        with os.fdopen(descriptor, "rb") as pipe:
            while len(data := pipe.read(size)) == size:
                if self.guest is None:
                    continue
                private = self.private
                frame = np.frombuffer(bytearray(data) if private else data, np.uint8).reshape(self.height * 3 // 2, self.width)
                self.frame = picture.cover(frame, private["areas"], private["style"]) if private else frame
                self.frame_time = time.monotonic()
                self.since = self.since or time.time()
                self.error = None

    def _read_sound(self, descriptor):
        self.sound.clear()
        with os.fdopen(descriptor, "rb") as pipe:
            while data := pipe.read(sound.RATE // 50 * sound.SAMPLE_BYTES):
                if self.guest:
                    self.sound.write(data[:len(data) // sound.SAMPLE_BYTES * sound.SAMPLE_BYTES])
