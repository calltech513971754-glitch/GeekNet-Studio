"""The activity log: who did what, and when. One JSON line per action, never a secret."""

import json
import logging
import os
import threading
import time
from pathlib import Path

log = logging.getLogger("studio")

MAX_BYTES = 10_000_000      # then the file becomes the older one, and the one before it is dropped
MERGE_SECONDS = 2           # a slider sends many values; only the first and last are written
GROUPS = {
    "people": ("sign-in", "sign-in-failed", "sign-out", "password", "user-", "denied"),
    "broadcast": ("destination", "record", "clip", "schedule"),
    "cameras": ("source", "scene", "discover", "guest"),
    "channels": ("channel",),
    "files": ("file", "player"),
    "production": ("preview", "cut", "auto", "hide", "show", "audio", "master", "transition",
                   "rotation", "overlays", "logo", "background", "green", "slide", "captions", "delay", "listen"),
    "system": ("video", "backup", "restore", "studio-", "too_slow", "disk_full", "settings_damaged", "update", "fault", "alerts"),
}
CONSOLE = "(console)"       # the command line; no user can have this name. The studio itself is "".


class Activity:
    def __init__(self, folder):
        self.path = Path(folder) / "activity.jsonl"
        self.older = self.path.with_suffix(".1.jsonl")
        self.lock = threading.Lock()
        self.pending = {}

    def add(self, user, action, target="", changes=(), address="", merge=False, channel=""):
        """changes: [field, before, after]; both values are None when they must not be shown."""
        entry = {"time": time.time(), "user": user, "action": action, "target": target,
                 "changes": [list(change) for change in changes], "address": address, "channel": channel}
        with self.lock:
            key = (user, action, target, address, channel)
            if not merge:
                self._write(list(self.pending.values()) + [entry])
                self.pending.clear()
                return
            earlier = self.pending.pop(key, None)
            if earlier:
                first = {field: before for field, before, _ in earlier["changes"]}
                last = {field: after for field, _, after in earlier["changes"]}
                for field, before, after in entry["changes"]:
                    first.setdefault(field, before)
                    last[field] = after
                entry["changes"] = [[field, first[field], last[field]] for field in first]
            self.pending[key] = entry

    def settle(self, everything=False):
        """Write the merged actions that have not changed for a moment."""
        limit = time.time() - (0 if everything else MERGE_SECONDS)
        with self.lock:
            ready = {key: entry for key, entry in self.pending.items() if entry["time"] <= limit}
            for key in ready:
                del self.pending[key]
            self._write(list(ready.values()))

    def _write(self, entries):
        # A slider that ended where it began changed nothing.
        entries = [entry for entry in entries
                   if not entry["changes"] or any(before != after or after is None
                                                  for _, before, after in entry["changes"])]
        if not entries:
            return
        try:
            if self.path.exists() and self.path.stat().st_size > MAX_BYTES:
                os.replace(self.path, self.older)
            data = "".join(json.dumps(entry, ensure_ascii=False) + "\n" for entry in entries)
            descriptor = os.open(self.path, os.O_WRONLY | os.O_APPEND | os.O_CREAT, 0o600)
            with os.fdopen(descriptor, "ab") as handle:
                handle.write(data.encode())
        except OSError as error:        # a full disk must not stop the broadcast
            log.error("the activity log could not be written: %s", error)

    def read(self, before=None, limit=100, user=None, group=None, words=""):
        """The newest entries that match, newest first, and whether there are older ones."""
        self.settle(everything=True)
        found = []
        for path in (self.older, self.path):
            try:
                lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
            except FileNotFoundError:
                continue
            for line in lines:
                try:
                    entry = json.loads(line)
                    if self._matches(entry, before, user, group, words.lower()):
                        found.append(entry)
                except (ValueError, KeyError, TypeError, AttributeError):
                    continue        # half a line, after a power cut
        found.sort(key=lambda entry: entry["time"], reverse=True)
        return found[:limit], len(found) > limit

    @staticmethod
    def _matches(entry, before, user, group, words):
        return ((before is None or entry["time"] < before)
                and (user is None or entry["user"] == user)
                and (group is None or entry["action"].startswith(GROUPS[group]))
                and (not words or words in json.dumps(
                    [entry["user"], entry["target"], entry["changes"], entry["address"], entry.get("channel", "")],
                    ensure_ascii=False).lower()))
