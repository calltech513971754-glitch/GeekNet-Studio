"""Tells the makers' screen of all studios that this one is there, and how it is: its version and
the kinds of faults, never a picture, a name or an address. The other side is cloud/worker.js."""

import json
import logging
import secrets
import threading
import time
import urllib.error
import urllib.request

from . import VERSION

log = logging.getLogger("studio")

CLOUD = "https://geeknet-studio-cloud.calltech513971754.workers.dev"
BEAT_SECONDS = 300
LONGEST_BEAT = 6 * 3600
HOT = 90                # degrees
SLOW = 0.9              # of the wanted pictures a second


class Office:
    def __init__(self, studio):
        self.studio = studio
        self.wake, self.closing = threading.Event(), threading.Event()
        self.approved = None        # whether the makers know this studio; None before the first answer
        self.answered = 0.0

    def start(self):
        threading.Thread(target=self._loop, daemon=True).start()

    def close(self):
        self.closing.set()
        self.wake.set()

    def changed(self):
        self.wake.set()

    def key(self):
        """Proves that later messages come from the same studio."""
        support = self.studio.support
        with support.lock:
            if not support.state.get("office_key"):
                support.state["office_key"] = secrets.token_urlsafe(32)
                support._save()
            return support.state["office_key"]

    def _loop(self):
        told = False                # whether it was told that it will hear no more
        self.closing.wait(30)       # let the cameras connect first
        while not self.closing.is_set():
            self.wake.clear()
            wanted, pause = self.studio.support.state["office"], BEAT_SECONDS
            if wanted or not told:
                try:
                    pause = self.beat(off=not wanted)
                    told = not wanted
                except Exception as error:      # without internet too
                    log.info("the makers' screen: %s", type(error).__name__)
            self.wake.wait(pause)

    def beat(self, off=False):
        """Returns the seconds until the next one."""
        facts = {"off": True} if off else self.facts()
        body = json.dumps({"number": self.studio.support.number, "key": self.key(), "version": VERSION, **facts}).encode()
        request = urllib.request.Request(f"{CLOUD}/studio/beat", body, {"Content-Type": "application/json", "User-Agent": "geeknet-studio"})
        with urllib.request.urlopen(request, timeout=30) as response:
            found = json.loads(response.read(10_000))
        self.approved, self.answered = found.get("approved") is True, time.time()
        return min(max(int(found.get("next") or BEAT_SECONDS), 60), LONGEST_BEAT)

    def facts(self):
        studio, support = self.studio, self.studio.support
        with studio.lock:
            streams = [consumer for channel in studio.channels.values() for consumer in channel.destinations.values()]
            counts = {
                "camera": sum(worker.status() == "offline" for worker in studio.workers.values()),
                "stream": sum(consumer.status() == "retrying" for consumer in streams),
                "disk": studio.disk_is_full(),
                "slow": bool(studio.fps and studio.fps < studio.video["fps"] * SLOW),
                "hot": (studio.system.read()["heat"] or 0) >= HOT,
                "update": bool(support.failed() or support.refused()),
                "error": sum(time.time() - when < 86400 for when in support.state["seen"].values())}
        return {"started": int(studio.started), "on_air": bool(streams), "trial": support.state["trial"],
                "faults": [{"code": code, "count": int(count)} for code, count in counts.items() if count]}
