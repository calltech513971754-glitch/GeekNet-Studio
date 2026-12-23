"""Holding the program back for some seconds, so that hiding it takes effect before anybody saw it."""

import collections
import threading
from concurrent.futures import ThreadPoolExecutor
from itertools import islice

import cv2

from . import picture

CHOICES = (0, 10, 20, 30)
AHEAD = 6       # how many pictures are opened before their turn
BEHIND = 20     # with so many still to pack, the computer is too slow and new ones are dropped


def memory(video, seconds):
    """About how many bytes the waiting pictures take: a busy one is a quarter of a byte for each dot."""
    return video["width"] * video["height"] * video["fps"] * seconds // 4


def _pack(frame):
    # The three planes lie one below the other, so together they are one grey picture.
    return cv2.imencode(".jpg", frame, [cv2.IMWRITE_JPEG_QUALITY, 90])[1]


def _unpack(packed):
    return cv2.imdecode(packed.result(), cv2.IMREAD_GRAYSCALE)


class _Moment:
    def __init__(self, packed, samples):
        self.packed, self.samples, self.opened = packed, samples, None


class Delay:
    def __init__(self, video):
        self.video = video
        self.seconds = 0
        self.standby = self.black = picture.blank(video["width"], video["height"])      # standby: until enough waits
        self.waiting = collections.deque()
        self.lock = threading.Lock()
        self.pool = None
        self.hides = 0

    def exchange(self, frame, samples, hides):
        """Takes the newest picture and sound, and returns those whose turn has come. Never waits:
        None when this computer cannot keep up. Then picture and sound are dropped together.
        hides: self.hides when the picture was made. A hiding since then covers it too."""
        with self.lock:
            if hides != self.hides:
                frame, samples = self.black, bytes(len(samples))
            length = self.seconds * self.video["fps"]
            if not length:
                self.waiting.clear()
                return frame, samples
            self.pool = self.pool or ThreadPoolExecutor(3, "delay")
            if len(self.waiting) >= BEHIND and (packed := self.waiting[-BEHIND].packed) and not packed.done():
                return None
            self.waiting.append(_Moment(self.pool.submit(_pack, frame), samples))
            moment = None
            while len(self.waiting) > length:       # more than one when the delay was made shorter
                moment = self.waiting.popleft()
            if len(self.waiting) > length - AHEAD:
                for following in islice(self.waiting, AHEAD):
                    if following.packed and not following.opened:
                        following.opened = self.pool.submit(_unpack, following.packed)
        if not moment:
            return self.standby, bytes(len(samples))
        if not moment.packed:
            return self.black, bytes(len(samples))
        if not moment.opened:       # the delay was made shorter, so its turn came by surprise
            return self.black, moment.samples
        return (moment.opened.result(), moment.samples) if moment.opened.done() else None

    def hide(self):
        """Nothing that still waits is ever seen or heard."""
        with self.lock:
            self.hides += 1
            for moment in self.waiting:
                moment.packed = moment.opened = None

    def clear(self):
        with self.lock:
            self.waiting.clear()

    def close(self):
        self.clear()
        if self.pool:
            self.pool.shutdown(wait=False)
