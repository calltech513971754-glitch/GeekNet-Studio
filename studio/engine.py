"""The studio: the shared cameras and scenes, the loops that run every channel, and the commands."""

import base64
import binascii
import copy
import io
import json
import logging
import os
import re
import secrets
import shutil
import subprocess
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from urllib.parse import urlsplit

from PIL import Image

from . import channel as channels
from . import alerts, backup, captions, clips, delay, discover, guests, media, picture, schedule, sound, store
from .activity import Activity
from .channel import Channel
from .office import Office
from .store import PLAYER, Refused, choice, flag, number, text
from .support import Support
from .system import System

log = logging.getLogger("studio")

MONITOR_FPS = 12
MONITOR_SIZE = (640, 360)
THUMB_FPS = 4
THUMB_SIZE = (320, 180)
MIN_FREE_BYTES = 2_000_000_000
CLEAN_BYTES = 15_000_000_000     # old recordings are deleted until so much is free, if that was asked for
KEEP_SECONDS = 24 * 3600        # a recording newer than this is never deleted by itself
MAX_LOGO_SIDE = 2000
MAX_FILES = 200         # in one channel's library
RECORDING_NAME = re.compile(r"(program|p\d+)-\d{8}-\d{6}(-\d+)?(-clip\d*)?\.mp4")
SCHEDULE = "(schedule)"         # who did it, in the reports; no user can have this name


class Studio:
    def __init__(self, folder):
        self.store = store.Store(folder)
        self.activity = Activity(folder)
        self.state = self.store.state
        self.lock = threading.RLock()       # guards the state, the workers and the channels
        self.closing = threading.Event()
        self.workers = {}
        self.events = []
        if self.store.damaged:
            self.event("settings_damaged")
        self.channels = {state["id"]: Channel(self, state) for state in self.state["channels"]}
        self.drawing = ThreadPoolExecutor(channels.LIMIT, "draw")
        self.images = {}                    # name -> (version, jpeg)
        self.version = 0
        self.drawn = 0.0                    # when the program loop last finished a round
        self.changed = threading.Condition()
        self.nvenc = None
        self.support = Support(self, folder)
        self.office = Office(self)
        self.alerts = alerts.Alerts(folder, lambda: self.state["alerts"])
        self.captions = captions.Captions(folder, lambda code: self.event(code, channel=self.channels.get(self.captions.owner)))
        self.system = System()
        self.started = time.time()
        self.finding = threading.Lock()
        self.coming, self.coming_lock = 0, threading.Lock()     # bytes of uploads that are still on their way
        self.clip = {"making": False, "name": None, "channel": None}
        self.minute = int(time.time() // 60) - 1        # the last one whose schedule was carried out
        self.minute_file = self.store.folder / "schedule-minute"        # the same, for the next start
        self.asked = set()                  # guests who wait, and were announced
        self.known = {}                     # the state of each source and destination when last looked at
        self.outages = {}                   # source -> when it was lost, in the last day
        self.pace = (time.monotonic(), 0)   # when the measuring began, and rounds of the program loop since
        self.fps = None
        self.threads = [threading.Thread(target=target, daemon=True)
                        for target in (self._program_loop, self._monitor_loop, self._care_loop)]

    # ------------------------------------------------------------ life

    def start(self):
        self.activity.add("", "studio-start")
        self._start_media()
        self._keep_missed_schedule(int(time.time() // 60))      # before anything goes live again
        for thread in self.threads:
            thread.start()
        with self.lock:
            for channel in self.channels.values():
                channel.resume()
        self.support.start()
        self.office.start()
        self.alerts.start()

    def healthy(self):
        return time.monotonic() - self.drawn < 5

    def _start_media(self):
        self.video = store.video_settings(self.state)
        for channel in self.channels.values():
            channel.start()
        for source in self.state["sources"]:
            self._start_worker(source)

    def _stop_media(self):
        workers, self.workers = list(self.workers.values()), {}
        for worker in workers:
            worker.close(wait=False)

    def close(self):
        self.closing.set()
        self.support.close()
        self.office.close()
        self.alerts.close()
        self.captions.close()
        with self.lock:
            for channel in self.channels.values():
                channel.close()
            working = [*self.threads, *(worker.thread for worker in self.workers.values())]
            self._stop_media()
        for thread in working:      # Python must not end while one of them is inside OpenCV
            if thread.is_alive():
                thread.join(3)
        self.activity.add("", "studio-stop")

    def _start_worker(self, source):
        worker = guests.Guest(source, self.video, self.support.number, self.office.key()) if source["kind"] == "guest" else media.SourceWorker(source, self.video)
        self.workers[source["id"]] = worker
        worker.start()

    def event(self, code, name="", channel=None):
        """channel: whose event it is; None for the whole studio."""
        self.events = [{"time": time.time(), "code": code, "name": name,
                        "channel": channel and channel.id}] + self.events[:199]
        if code not in ("hidden", "shown"):     # those are reported as what a person did
            self.activity.add("", code, name, channel=self.said(channel))

    def said(self, channel):
        """The name of a channel in the reports. With only one there is nothing to tell apart."""
        return channel.state["name"] if channel and len(self.state["channels"]) > 1 else ""

    # ------------------------------------------------------------ drawing

    def find(self, kind, wanted):
        for item in self.state[kind]:
            if item["id"] == wanted:
                return item
        return None

    def _source_picture(self, identifier, width, height, with_name, treat=None, lift=0):
        source = self.find("sources", identifier)
        worker = self.workers.get(identifier)
        if not source or not worker:
            return picture.blank(width, height)
        frame = worker.current()
        if frame is None:
            return picture.no_signal(source["name"], width, height)
        frame = picture.resized(frame, width, height)
        if treat:
            frame = treat(identifier, frame)
        if with_name:
            size = max(10, height // 26)
            sprite = picture.label(source["name"], size, width // 2)
            if not frame.flags.writeable:
                frame = frame.copy()
            sprite.draw(frame, size, height - sprite.height - size - lift)
        return frame

    def draw_scene(self, identifier, width, height, names=False, treat=None, lift=0):
        """treat: changes the picture of a camera. lift: the height of whatever covers the bottom, which the names must stay above."""
        scene = self.find("scenes", identifier)
        if not scene:
            return self._source_picture(identifier, width, height, names, treat, lift)
        members = [member for member in scene["sources"] if self.find("sources", member)]
        if not members:
            return picture.blank(width, height)
        if scene["kind"] == "pip":
            main = self._source_picture(members[0], width, height, names, treat, lift)
            if len(members) == 1:
                return main
            return picture.picture_in_picture(
                main, self._source_picture(members[1], width, height, False, treat), width, height)
        cells = picture.grid_cells(len(members), width, height)
        return picture.grid([self._source_picture(member, cell[2], cell[3], names, treat, max(0, cell[1] + cell[3] + lift - height))
                             for member, cell in zip(members, cells)], width, height)

    def _program_loop(self):
        next_tick = time.monotonic()
        while not self.closing.is_set():
            now = time.monotonic()
            if now < next_tick:
                time.sleep(next_tick - now)
                continue
            if now - next_tick > 1:     # the computer was asleep or overloaded
                next_tick = now
            next_tick += 1 / self.video["fps"]
            try:
                with self.lock:
                    active = list(self.channels.values())
                    samples = sound.RATE // self.video["fps"]
                    # Each camera is read once here, and every channel gets the same piece.
                    blocks = {identifier: worker.sound.read(samples)
                              for identifier, worker in self.workers.items()}
                    for channel in active:
                        channel.advance(now)
                    mixed = [channel.mix(now, blocks, samples) for channel in active]
                    back = [channel.for_guests(samples) for channel in active]
                    frames = [active[0].draw(now)] if len(active) == 1 else \
                        list(self.drawing.map(lambda channel: channel.draw(now), active))
                for channel, frame, samples, following in zip(active, frames, mixed, back):
                    channel.offer(frame, samples)
                    for guest, heard, on_air in following:
                        guest.give(channel.frame, heard, on_air)
                self.drawn = time.monotonic()
                since, rounds = self.pace
                self.pace = (since, rounds + 1)
                if self.drawn - since >= 5:
                    self.fps, self.pace = round((rounds + 1) / (self.drawn - since), 1), (self.drawn, 0)
            except Exception:       # one bad frame must not end the broadcast
                log.exception("drawing the program failed")
                time.sleep(0.2)

    # ------------------------------------------------------------ monitors

    def _publish(self, name, frame, size):
        self.images[name] = (self.version, picture.jpeg(frame, *size))

    def _monitor_loop(self):
        count = 0
        while not self.closing.wait(1 / MONITOR_FPS):
            if not self.watched():
                continue
            count += 1
            self.version += 1
            try:
                with self.lock:
                    watched = [channel for channel in self.channels.values() if channel.viewers]
                    previews = [channel.scene(channel.state["preview"], *MONITOR_SIZE) for channel in watched]
                    tiles = {}
                    if count % (MONITOR_FPS // THUMB_FPS) == 0:
                        for item in self.state["sources"] + self.state["scenes"]:
                            tiles[item["id"]] = self.draw_scene(item["id"], *THUMB_SIZE)
                        for channel in watched:
                            tiles[f"{channel.id}/{PLAYER}"] = channel.scene(PLAYER, *THUMB_SIZE)
                for channel, preview in zip(watched, previews):
                    channel.levels = channel.mixer.take_levels()
                    self._publish(f"{channel.id}/preview", preview, MONITOR_SIZE)
                    if channel.frame is not None:
                        self._publish(f"{channel.id}/program", channel.frame, MONITOR_SIZE)
                for name, frame in tiles.items():
                    self._publish(name, frame, THUMB_SIZE)
                if tiles:
                    self.images = {name: image for name, image in self.images.items()
                                   if name in tiles or name.partition("/")[0] in self.channels}
            except Exception:
                log.exception("drawing the monitors failed")
            with self.changed:
                self.changed.notify_all()

    def watched(self):
        return any(channel.viewers for channel in list(self.channels.values()))

    def watch(self, before, after):
        """A viewer moved from one channel to another; either may be None."""
        with self.lock:
            for channel, change in ((before, -1), (after, 1)):
                if channel:
                    channel.viewers += change

    # ------------------------------------------------------------ upkeep

    def _care_loop(self):
        """Watches the disk and reports changes of state as events."""
        self.nvenc = media.encoder_works("h264_nvenc")
        cleaned = 0.0
        while not self.closing.wait(1):
            if time.monotonic() - cleaned > 60:
                cleaned = time.monotonic()
                try:
                    self._clean_recordings(time.time())
                except OSError as error:
                    log.error("old recordings cannot be deleted: %s", error)
            try:
                self.activity.settle()
                self._keep_schedule(int(time.time() // 60))
                self._look_around()
            except Exception:       # the thread that warns must not be the one that stops
                log.exception("watching the studio failed")

    def _look_around(self):
        """Tells about what changed since the last time."""
        with self.lock:
            status = {("source", key): (worker.status(), None) for key, worker in self.workers.items()}
            names = {item["id"]: item["name"] for item in self.state["sources"]}
            for channel in self.channels.values():
                names |= {item["id"]: item["name"] for item in channel.state["destinations"]}
                status |= {("destination", key): (item.status(), channel)
                           for key, item in channel.destinations.items()}
            for (kind, key), (value, channel) in status.items():
                if value != self.known.get((kind, key)) and value not in ("connecting", "waiting"):
                    self.event(f"{kind}_{value}", names.get(key, ""), channel)
                    if (kind, value) == ("source", "offline") and self.known.get((kind, key)) == "online":
                        recent = [moment for moment in self.outages.get(key, []) if moment > time.time() - 86400]
                        self.outages[key] = [*recent, time.time()][-500:]
            self.known = {key: value for key, (value, _) in status.items()}
            self.alerts.watch({
                ("camera" if kind == "source" else "stream", key): (
                    value in ("online", "live"), names.get(key, "") + (f" ({self.said(channel)})" if self.said(channel) else ""))
                for (kind, key), (value, channel) in status.items()})
            asking = {(key, guest): name for key, worker in self.workers.items() if isinstance(worker, guests.Guest)
                      for guest, name in list(worker.waiting.items())}
            for key in asking.keys() - self.asked:
                self.event("guest_waiting", f"{asking[key]} ({names.get(key[0], '')})")
            self.asked = set(asking)
            full = self.disk_is_full()
            for channel in self.channels.values():
                if channel.recorder and full:
                    channel.stop_recording()
                    self.recording_stopped(channel)
                if channel.too_slow():
                    self.event("too_slow", channel=channel)
                    log.warning("the computer is too slow for these video settings")

    def recording_stopped(self, channel):
        """The disk is full. Told about, and not tried again at the next start."""
        channel.state["recording"] = False
        self.event("disk_full", channel=channel)
        self.alerts.add("disk_full")
        try:
            self.store.save()
        except OSError as error:
            log.error("the settings could not be saved: %s", error)

    def _keep_schedule(self, now):
        if now < self.minute - schedule.LATE_MINUTES:       # the clock was ahead, and was corrected; a small step back just waits
            self.minute = now - 1
        before, self.minute = self.minute, max(self.minute, now)
        with self.lock:
            due = [(channel, item) for channel in self.channels.values() for item in schedule.due(channel.state["schedule"], before, now)]
        for channel, item in due:
            if not self._carry_out(channel, item):
                self._schedule_failed([(channel, item)])
            self._happened(item)
        if self.minute != before:
            self._write_minute()

    def _keep_missed_schedule(self, now):
        """At a start: what was due while the studio was off. An end still happens, or a broadcast would
        come back after the time that was set for its end. A start does not, because nobody expects a
        camera to go on air at another time. It is told about instead."""
        before, failed = self._last_minute(now), []
        for channel, item in [(channel, item) for channel in self.channels.values() for item in schedule.missed(channel.state["schedule"], before, now)]:
            if item["action"] not in schedule.ENDS or not self._carry_out(channel, item):
                failed.append((channel, item))
            self._happened(item)
        self._schedule_failed(failed)
        self.minute = max(before, now - 1)
        self._write_minute()

    def _last_minute(self, now):
        """The minute until which an earlier run kept the schedule. When that is not known, nothing was missed."""
        try:
            kept = int(self.minute_file.read_text(encoding="ascii"))
            # Newer settings are from a version that did not write the minute, and that kept the schedule too.
            changed = int(self.store.path.stat().st_mtime // 60) - 1
        except (OSError, ValueError):
            return now - 1
        if kept > now + schedule.LATE_MINUTES:      # the clock was wrong then, or is now
            return now - 1
        return max(kept, min(changed, now - 1))

    def _write_minute(self):
        try:
            store.write_private_bytes(self.minute_file, str(self.minute).encode())
        except OSError as error:
            log.warning("the minute of the schedule could not be written: %s", error)

    def _carry_out(self, channel, item):
        """Whether all of it was done."""
        done = True
        for name, request in self._scheduled(channel, item):
            try:
                self.command(name, {**request, "channel": channel.id}, user=SCHEDULE)
            except Exception as error:      # the others of this minute still have their turn
                done = False
                if isinstance(error, Refused):
                    log.warning("the schedule could not be kept: %s", error.code)
                else:
                    log.exception("the schedule could not be kept")
                if item["action"] not in schedule.ENDS:     # but every destination has to end
                    break
        return done

    def _schedule_failed(self, items):
        for channel, item in items:
            self.event("schedule_failed", item["time"], channel)
        if items:
            self.alerts.add("schedule_failed", [(item["time"] + (f" ({self.said(channel)})" if self.said(channel) else ""), time.time()) for channel, item in items])

    def _happened(self, item):
        """What is set for one day happens once."""
        if item["date"]:
            try:
                with self.lock:
                    item["on"] = False
                    self.store.save()
            except OSError as error:        # the others of this minute still have their turn
                log.error("the schedule could not be saved: %s", error)

    def _scheduled(self, channel, item):
        """The commands that a person would have used."""
        action, target = item["action"], item["target"]
        if action == "live":
            return [("destination-start", {"id": target})]
        if action == "live-stop":
            return [("destination-stop", {"id": found["id"]}) for found in channel.state["destinations"] if found["on"] and target in ("", found["id"])]
        if action.startswith("record"):
            return [("record", {"on": action == "record"})]
        start = [("player", {"on": True, "file": target or None})] if action == "play" else []
        wanted = PLAYER if action == "play" else target
        if channel.state["program"] == wanted:
            return start
        chosen = channel.state["preview"]       # what the producer has ready stays ready
        return [*start, ("preview", {"id": wanted}), ("cut" if channel.transition else "auto", {}),
                *([("preview", {"id": chosen})] if chosen not in (None, wanted) else [])]

    def _clean_recordings(self, now):
        """Deletes the oldest recordings, if an administrator asked for that."""
        wanted = self.state["recordings"]
        if not wanted["clean"] and not wanted["days"]:
            return
        with self.lock:
            active = [channel.recorder.path for channel in self.channels.values() if channel.recorder]
            finished = sorted((path.stat().st_mtime, path) for path in self.store.recordings.iterdir()
                              if RECORDING_NAME.fullmatch(path.name) and "-clip" not in path.name and path.is_file() and not path.is_symlink() and path not in active)
            for ended, path in finished:
                too_old = wanted["days"] and now - ended > wanted["days"] * 86400
                too_full = wanted["clean"] and self._free_bytes() < CLEAN_BYTES
                if now - ended < KEEP_SECONDS or not (too_old or too_full):
                    break
                path.unlink()
                self.event("recording_cleaned", path.name, self.channels.get(path.name.partition("-")[0]))

    def disk_is_full(self):
        return self._free_bytes() < MIN_FREE_BYTES

    def _free_bytes(self):
        return shutil.disk_usage(self.store.recordings).free

    # ------------------------------------------------------------ what the interface sees

    def channel_for(self, allowed=None, wanted=None):
        """The wanted channel, or else the first one that this user may open; None without any."""
        open_to = [channel for channel in list(self.channels.values())
                   if allowed is None or channel.id in allowed]
        return next((channel for channel in open_to if channel.id == wanted), open_to[0] if open_to else None)

    def snapshot(self, role="admin", allowed=None, wanted=None):
        """What one user sees on one channel. Only administrators see the addresses of cameras
        and servers, and nobody sees anything of a channel that is not theirs."""
        with self.lock:
            channel = self.channel_for(allowed, wanted)
            state = self.state
            sources = []
            for source in state["sources"] if channel else []:
                worker = self.workers[source["id"]]
                sources.append({**store.public_source(source), "audio": channel.audio(source["id"]),
                                "status": worker.status(), "error": worker.error, "has_sound": worker.has_sound,
                                **({"guest": {**worker.snapshot(), "link": guests.link(source)}} if isinstance(worker, guests.Guest) and store.allowed(role, "operator") else {})})
            mine = channel.snapshot() if channel else {
                **store.CHANNEL_DEFAULTS, "channel": None, "recording": {"on": False, "since": None}}
            mine.pop("audio", None)
            visible = [item for item in self.channels.values() if allowed is None or item.id in allowed]
            found = copy.deepcopy({
                **mine, "channels": [item.summary() for item in visible],
                "scenes": state["scenes"] if channel else [], "sources": sources,
                "video": {**state["video"], "effective_bitrate": self.video["bitrate"],
                          "locked": any(item.busy() for item in self.channels.values())},
                "nvenc": bool(self.nvenc),
                "recordings": state["recordings"],
                "clip": self.clip if channel and self.clip["channel"] == channel.id else None,
                "captioning": {language: self.captions.status(language) for language in captions.LANGUAGES} if channel else None,
                "replay": round(channel.encoder.replay.seconds()) if channel and channel.encoder else 0,
                "free_gb": round(self._free_bytes() / 1e9),
                "events": [event for event in self.events if channel and event["channel"] in (None, channel.id)][:50],
                "alerts": self.alerts.snapshot() if role == "admin" else None,
                "time": time.time()})
        if role != "admin":
            for source in found["sources"]:
                source.update(url="", user="", private=None)
            for destination in found["destinations"]:
                destination["server"] = ""
        return found

    def condition(self):
        """For the page about the computer and the cameras. Administrators only."""
        with self.lock:
            disk, since = shutil.disk_usage(self.store.recordings), time.time() - 86400
            live = sum(len(channel.destinations) for channel in self.channels.values())
            return {**self.system.read(),
                    "disk": {"free": disk.free, "total": disk.total, "recordings": sum(path.stat().st_size for path in self.store.recordings.iterdir() if path.is_file())},
                    "hour": self.video["bitrate"] * 1000 // 8 * 3600,       # what one recorded hour takes
                    "studio_up": time.time() - self.started,
                    "fps": self.fps, "wanted_fps": self.video["fps"],
                    "needed": live * (self.video["bitrate"] + 128), "live": live,
                    "destinations": [{"name": item["name"], "channel": self.said(channel), "kbps": channel.destinations[item["id"]].kbps, "status": channel.destinations[item["id"]].status()}
                                     for channel in self.channels.values() for item in channel.state["destinations"] if item["id"] in channel.destinations],
                    "cameras": [{"id": item["id"], "name": item["name"], "status": self.workers[item["id"]].status(), "error": self.workers[item["id"]].error,
                                 "since": self.workers[item["id"]].since, "outages": len(recent := [moment for moment in self.outages.get(item["id"], []) if moment > since]),
                                 "last": recent[-1] if recent else None} for item in self.state["sources"]]}

    # ------------------------------------------------------------ backup

    def make_backup(self, password, user="", address=""):
        with self.lock:
            state = copy.deepcopy(self.state)
        result = backup.pack(self.store, state, password)
        self.activity.add(user, "backup", "", (), address)
        return result

    def restore(self, data, password, user="", address=""):
        """Every setting is replaced, except users. Files that are already here stay."""
        state, images = backup.unpack(data, password)
        images = {name: clean_image(base64.b64encode(image)) for name, image in images.items()}
        coming = self.store.write_images(images)        # before anything stops
        try:
            with self.lock:
                self._replace_settings(state, images, coming)
                self.activity.add(user, "restore", "", (), address)
        finally:
            shutil.rmtree(coming, ignore_errors=True)
        with self.changed:
            self.changed.notify_all()

    def _replace_settings(self, state, images, folder):
        if any(channel.busy() for channel in self.channels.values()):
            raise Refused("stop_first")
        self._require_memory(store.video_settings(state), [channel["delay"]["seconds"] for channel in state["channels"]])
        here = {item["id"]: (item, channel["id"]) for channel in self.state["channels"] for item in channel["library"]}
        for channel in state["channels"]:
            channel["library"] = [item for item in channel["library"] if item["id"] in here and here[item["id"]][0]["bytes"] == item["bytes"]]
            for item in channel["library"]:
                del here[item["id"]]
        for item, owner in here.values():
            next((channel for channel in state["channels"] if channel["id"] == owner), state["channels"][0])["library"].append(item)
        for channel in state["channels"]:
            if channel["player"]["file"] not in [item["id"] for item in channel["library"]]:
                channel["player"].update(on=False, file=None)
            for kind in ("logo", "background", "green"):
                if f"{kind}-{channel['id']}.png" not in images:
                    channel[kind]["version"] = 0
                    channel[kind].update({"on": False} if kind == "logo" else {})
        state["next_number"] = max(state["next_number"], self.state["next_number"], *(int(number) for number in re.findall(r'"id": "[a-z](\d+)"', json.dumps(state))), 0) + 1
        if state["video"]["encoder"] == "h264_nvenc" and not self.nvenc:
            state["video"]["encoder"] = "libx264"
        before = copy.deepcopy(self.state)
        self.captions.stop(self.captions.owner)
        self._stop_media()
        for channel in self.channels.values():
            channel.stop_media()
        try:
            self.state.clear()
            self.state.update(state)
            self.store.exchange_images(folder)
            try:
                self.store.save()
            except BaseException:
                self.store.exchange_images(folder)
                raise
        except BaseException:       # such as a full disk: the studio goes on with what it had
            self.state.clear()
            self.state.update(before)
            raise
        finally:
            self.channels = {channel["id"]: Channel(self, channel) for channel in self.state["channels"]}
            self.images, self.outages = {}, {}
            self._start_media()
        self.alerts.changed(before["alerts"])

    def find_cameras(self):
        if not self.finding.acquire(blocking=False):
            raise Refused("busy")
        try:
            known = {urlsplit(source["url"]).hostname for source in self.state["sources"] if source["kind"] not in ("test", "guest")}
            return discover.find(known)
        except (OSError, ValueError, subprocess.SubprocessError) as error:
            log.error("looking for cameras failed: %s", error)
            raise Refused("discover_failed") from None
        finally:
            self.finding.release()

    def camera_picture(self, identifier):
        worker = self.workers.get(identifier)
        frame = worker and worker.current()
        return None if frame is None else picture.jpeg(frame, 1280, 720, 85)

    def list_recordings(self, channel, everything=False):
        """This channel's recordings; with everything, also those whose channel was deleted."""
        active = [item.recorder.path for item in self.channels.values() if item.recorder]
        result = []
        for path in sorted(self.store.recordings.iterdir(), reverse=True):
            owner = path.name.partition("-")[0]
            if not (channel and owner == channel.id) and not (everything and owner not in self.channels):
                continue
            if RECORDING_NAME.fullmatch(path.name) and path.is_file() and not path.is_symlink():
                info = path.stat()
                result.append({"name": path.name, "bytes": info.st_size, "time": info.st_mtime,
                               "active": path in active, "deleted_channel": owner not in self.channels})
        return result

    def recording_path(self, name, allowed=None):
        """Only a file the studio itself recorded, never a path from the request, and only from
        the channels this user may open."""
        if isinstance(name, str) and RECORDING_NAME.fullmatch(name) \
                and (allowed is None or name.partition("-")[0] in allowed):
            path = self.store.recordings / name
            if path.is_file() and not path.is_symlink():
                return path
        raise Refused("not_found")

    # ------------------------------------------------------------ commands

    def command(self, name, request, role="admin", user="", address="", allowed=None):
        """Commands about a channel work on request["channel"], or on the user's first one."""
        handler = self.COMMANDS.get(name)
        if not handler:
            raise Refused("not_found")
        if not store.allowed(role, "operator" if name in self.OPERATOR_COMMANDS else "admin"):
            raise Refused("not_allowed")
        if name in self.IMAGE_COMMANDS and request.get("image") is not None:
            # Up to a second or two of work, so before the lock, or every picture on air waits for it.
            request = {**request, "image": clean_image(request["image"])}
        with self.lock:
            channel = None
            if name not in self.SHARED_COMMANDS:
                wanted = request.get("channel")
                if allowed is not None and wanted is not None and wanted not in allowed:
                    raise Refused("not_allowed")
                channel = self.channel_for(allowed, wanted)
                if not channel or wanted not in (None, channel.id):
                    raise Refused("no_channel")
                if name == "guest" and allowed is not None:
                    self._require_own_guest(request, allowed)
            nothing = ("", {})
            before = self._view(channel, name, request) if request.get("id") or not name.endswith("-save") else nothing
            result = handler(self, request) if channel is None else handler(self, channel, request)
            self.store.save()
            self._report(channel, name, request, before, self._view(channel, name, request), user, address)
        with self.changed:
            self.changed.notify_all()
        return result or {}

    # What the activity log says about each command.

    IMAGE_COMMANDS = ("logo", "background", "green-image")
    UNSEEN_FIELDS = ("password", "key", "logo", "background", "alert_address")       # reported only as replaced
    MERGED_COMMANDS = ("audio", "master", "transition", "rotation", "overlays", "green", "slide")
    SWITCHES = {"hide": ("show", "hide"), "record": ("record-stop", "record-start")}

    def _view(self, channel, name, request):
        """(name of the thing a command is about, its values that the command can change)."""
        kind, state = name.partition("-")[0], channel.state if channel else self.state
        names = {PLAYER: "(files)"} | {item["id"]: item["name"] for item in self.state["sources"] + self.state["scenes"]}
        if kind in ("source", "scene", "destination", "channel"):
            items = state[f"{kind}s"]
            wanted = request.get("id") or (items[-1]["id"] if items else None)
            item = next((item for item in items if item["id"] == wanted), None)
            if not item:
                return "", {}
            keys = ("name",) if kind == "channel" else ("name", "kind", "platform", "server", "key", "on")
            values = {key: item[key] for key in keys if key in item}
            if kind == "source":
                shown = store.public_source(item)
                values |= {"url": shown.get("url"), "user": shown.get("user"),
                           "password": urlsplit(item.get("url", "")).password}
                if item.get("private"):
                    values |= {"private_style": item["private"]["style"], "private_areas": "; ".join(
                        "{:.0%} {:.0%} {:.0%}×{:.0%}".format(*area) for area in item["private"]["areas"])}
            if name == "source-move":
                values["place"] = items.index(item) + 1
            if kind == "scene":
                values["sources"] = ", ".join(names.get(member, "") for member in item["sources"])
            return item["name"], values
        if name == "guest":
            source = self.find("sources", request.get("id"))
            worker = source and self.workers.get(source["id"])
            if not isinstance(worker, guests.Guest):
                return "", {}
            found = worker.snapshot()
            who = next((item["name"] for item in found["waiting"] if item["id"] == request.get("guest")), found["name"])
            return f"{who} ({source['name']})" if who and request.get("action") != "new-link" else source["name"], {}
        if kind == "file":
            item = channel.file(request.get("id"))
            return (item["name"], {"listed": item["listed"]}) if item else ("", {})
        if name == "player":
            item = channel.file(state[name]["file"])
            return "", {"playing": state[name]["on"], "loop": state[name]["loop"], "file": item and item["name"]}
        if name == "audio" and request.get("id") == PLAYER:
            return names[PLAYER], dict(channel.audio(PLAYER))
        if name == "audio":
            source = self.find("sources", request.get("id"))
            return (source["name"], dict(channel.audio(source["id"]))) if source else ("", {})
        if name in ("preview", "cut", "auto"):
            place = "preview" if name == "preview" else "program"
            return names.get(state[place], ""), {"on": state[place]}
        if name == "overlays":
            return "", {**{key: state[name][key] for key in ("clock", "names")},
                        **{f"lower_{key}": value for key, value in state[name]["lower"].items()},
                        **{f"ticker_{key}": value for key, value in state[name]["ticker"].items()}}
        if name == "logo":
            return "", {"logo": state[name]["version"], "logo_on": state[name]["on"]}
        if name == "background":
            return "", {name: state[name]["version"]}
        if name in ("green", "green-image"):
            green = state["green"]
            behind = channel.file(green["behind"]) or {"name": names.get(green["behind"], "(image)")}
            return "", {"green": ", ".join(names.get(source, "") for source in green["sources"]), "color": green["color"],
                        "strength": green["strength"], "behind": behind["name"], "background": green["version"]}
        if kind == "schedule":
            wanted = request.get("id") or max((item["id"] for item in state["schedule"]), key=lambda identifier: int(identifier[1:]), default=None)
            item = next((item for item in state["schedule"] if item["id"] == wanted), None)
            if not item:
                return "", {}
            names |= {found["id"]: found["name"] for found in state["destinations"] + state["library"]}
            return item["time"], {"schedule_action": item["action"], "schedule_target": names.get(item["target"], ""), "schedule_on": item["on"],
                                  "schedule_days": item["date"] or " ".join(str(day + 1) for day in item["days"]), "schedule_time": item["time"]}
        if name == "clip":
            return self.clip["name"] or "", {"clip": self.clip["name"]}
        if name == "slide":
            return "", {f"slide_{key}": value for key, value in state["slide"].items()}
        if name == "captions":
            return "", {f"captions_{key}": value for key, value in state["captions"].items()}
        if name == "delay":
            return "", {"delay": state["delay"]["seconds"]}
        if name == "recordings":
            return "", {"recordings_clean": state[name]["clean"], "recordings_days": state[name]["days"]}
        if name == "hide":
            return "", {"on": state["hidden"]}
        if name == "record":
            return "", {"on": state["recording"]}
        if name.startswith("alerts"):
            found = state["alerts"]
            return "", {"alerts_on": found["on"], "alert_address": found["topic"], "alert_seconds": found["seconds"],
                        **{f"alert_{key}": found[key] for key in ("cameras", "streams", "computer")}}
        if name == "recording-remove":
            return str(request.get("name")), {}
        return "", dict(state[name])

    def _report(self, channel, name, request, before, after, user, address):
        (old_target, old), (target, new) = before, after
        changes = [[key, *((None, None) if key in self.UNSEEN_FIELDS else (old.get(key), new.get(key)))]
                   for key in {**old, **new} if (old.get(key) or None) != (new.get(key) or None)]
        action = name
        if name == "guest":
            action = f"guest-{request['action']}"
        elif name.endswith("-remove"):
            changes = []
        elif not changes:
            return
        elif name.endswith("-save"):
            action = name.replace("save", "changed" if request.get("id") else "added")
        elif "on" in new:
            changes = []
            if name in self.SWITCHES:
                action = self.SWITCHES[name][new["on"]]
        self.activity.add(user, action, old_target or target, changes, address,
                          name in self.MERGED_COMMANDS, self.said(channel))

    def _require(self, kind, identifier):
        item = self.find(kind, identifier)
        if not item:
            raise Refused("not_found")
        return item

    def _require_scene(self, identifier):
        if not self.find("sources", identifier) and not self.find("scenes", identifier):
            raise Refused("not_found")
        return identifier

    @staticmethod
    def _destination(channel, request):
        item = next((item for item in channel.state["destinations"] if item["id"] == request.get("id")), None)
        if not item:
            raise Refused("not_found")
        return item

    def _preview(self, channel, request):
        wanted = request.get("id")
        channel.state["preview"] = PLAYER if wanted == PLAYER and channel.has_files() else self._require_scene(wanted)

    @staticmethod
    def _take(channel, request, cut):
        target = channel.state["preview"]
        if not target:
            raise Refused("nothing_in_preview")
        # A producer is asked first; the schedule and the rotation do not ask.
        if request.get("check") is True and target != channel.state["program"] and channel.lost(target):
            raise Refused("preview_lost")
        if channel.transition:
            if not cut:
                raise Refused("busy")
            channel.transition = None
        before = channel.state["program"]
        if target == before:
            return
        channel.switch(target, cut)
        channel.state["preview"] = before or target

    def _hide(self, channel, request):
        """Black picture and no sound right now, while the broadcast and the recording go on."""
        channel.hide(flag(request.get("on")))
        self.event("hidden" if channel.state["hidden"] else "shown", channel=channel)

    def _save_schedule(self, channel, request):
        found = schedule.entry(request)
        items = channel.state["schedule"]
        if request.get("id"):
            self._scheduled_item(channel, request).update(found)
        elif len(items) >= schedule.LIMIT:
            raise Refused("too_many")
        else:
            items.append({"id": self.store.new_id("t")[0], **found})
        items.sort(key=lambda item: (item["date"] or "9", item["time"]))

    @staticmethod
    def _scheduled_item(channel, request):
        found = next((item for item in channel.state["schedule"] if item["id"] == request.get("id")), None)
        if not found:
            raise Refused("not_found")
        return found

    def _make_clip(self, channel, request):
        """Of a finished recording from "start", or without a name of what was just on air."""
        shape, name = choice(request.get("shape"), clips.SHAPES), request.get("name")
        if self.clip["making"]:
            raise Refused("clip_busy")
        if self._free_bytes() < MIN_FREE_BYTES:
            raise Refused("disk_full")
        folder = self.store.recordings
        if name is None:
            start, seconds = None, choice(request.get("seconds"), clips.LAST_SECONDS)
            if channel.encoder.replay.seconds() < 5:
                raise Refused("clip_nothing")
            source = self.store.library / f"upload-{secrets.token_hex(8)}"
            stem = channel.id + time.strftime("-%Y%m%d-%H%M%S")
        else:
            start, seconds = number(request.get("start"), 0, 1_000_000, "bad_request"), number(request.get("seconds"), 1, clips.MAX_SECONDS, "clip_long")
            source = self.recording_path(name, [channel.id])
            if any(item.recorder and source == item.recorder.path for item in self.channels.values()):
                raise Refused("stop_first")
            stem = source.stem.partition("-clip")[0]
        used = {path.stem for path in folder.iterdir()}
        count = next(count for count in range(1, 10000) if f"{stem}-clip{count}" not in used)
        target = folder / f"{stem}-clip{count}.mp4"
        self.clip = {"making": True, "name": target.name, "channel": channel.id}
        threading.Thread(target=self._clip, args=(channel, source, start, seconds, shape, target), daemon=True).start()

    def _clip(self, channel, source, start, seconds, shape, target):
        unfinished = self.store.library / f"upload-{secrets.token_hex(8)}"
        try:
            if start is None:
                channel.encoder.replay.write(source)
            clips.make(source, start, seconds, shape, self.video["height"], unfinished)
            if not media.examine(unfinished):
                raise ValueError("it is empty")
            os.replace(unfinished, target)
            self.event("clip_ready", target.name, channel)
        except (OSError, ValueError, Refused, subprocess.SubprocessError) as error:
            log.error("the clip could not be made: %s", error)
            self.event("clip_failed", channel=channel)
        finally:
            unfinished.unlink(missing_ok=True)
            if start is None:
                source.unlink(missing_ok=True)
            self.clip = {**self.clip, "making": False}

    def _set_slide(self, channel, request):
        """What viewers see when the camera on Program is lost."""
        channel.state["slide"] = {"on": flag(request.get("on")), "text": text(request.get("text"), 80, "long_text", False)}

    def _set_captions(self, channel, request):
        wanted = {"on": flag(request.get("on")), "language": choice(request.get("language"), captions.LANGUAGES)}
        if not wanted["on"]:
            self.captions.stop(channel.id)
        elif wanted != channel.state["captions"]:
            self.captions.start(channel.id, wanted["language"])
        channel.state["captions"] = wanted

    def _set_delay(self, channel, request):
        seconds = choice(request.get("seconds"), delay.CHOICES)
        self._require_memory(self.video, [seconds, *(other.state["delay"]["seconds"] for other in self.channels.values() if other is not channel)])
        channel.state["delay"] = {"seconds": seconds}
        channel.encoder.delay.seconds = seconds

    @staticmethod
    def _require_memory(video, delays):
        """What waits because of a delay may take half of the computer's memory."""
        if sum(delay.memory(video, seconds) for seconds in delays) > os.sysconf("SC_PHYS_PAGES") * os.sysconf("SC_PAGE_SIZE") / 2:
            raise Refused("delay_memory")

    def _set_transition(self, channel, request):
        channel.state["transition"] = {
            "kind": choice(request.get("kind"), ("mix", "wipe")),
            "duration": number(request.get("duration"), 0.2, 5, "bad_duration")}

    def _set_audio(self, channel, request):
        # Only what changed is sent, so two quick changes cannot undo each other.
        source = PLAYER if request.get("id") == PLAYER else self._require("sources", request.get("id"))["id"]
        request = {**channel.audio(source), **request}
        channel.state["audio"][source] = {
            "mode": choice(request.get("mode"), ("off", "on", "follow")),
            "volume": number(request.get("volume"), sound.FLOOR_DB, 12, "bad_request"),
            **store.equalizer(request)}

    def _set_master(self, channel, request):
        request = {**channel.state["master"], **request}
        channel.state["master"] = {
            "volume": number(request.get("volume"), sound.FLOOR_DB, 12, "bad_request"),
            "muted": flag(request.get("muted")), **store.equalizer(request)}

    def _set_rotation(self, channel, request):
        channel.state["rotation"] = {
            "on": flag(request.get("on")),
            "seconds": number(request.get("seconds"), 3, 3600, "bad_rotation")}
        channel.last_switch = time.monotonic()

    def _set_overlays(self, channel, request):
        request = {**channel.state["overlays"], **request}
        lower, ticker = request.get("lower"), request.get("ticker")
        if not isinstance(lower, dict) or not isinstance(ticker, dict):
            raise Refused("bad_request")
        channel.state["overlays"] = {
            "clock": flag(request.get("clock")), "names": flag(request.get("names")),
            "lower": {"on": flag(lower.get("on")),
                      "title": text(lower.get("title"), 80, "long_text", False),
                      "subtitle": text(lower.get("subtitle"), 120, "long_text", False)},
            "ticker": {"on": flag(ticker.get("on")), "text": text(ticker.get("text"), 1000, "long_text", False),
                       "speed": choice(ticker.get("speed"), (1, 2, 3))}}

    def _set_logo(self, channel, request):
        """The client's logo: a new image, on or off. image null deletes it."""
        logo = dict(channel.state["logo"])
        if "image" in request:
            path = channel.image_path("logo")
            if request["image"] is None:
                path.unlink(missing_ok=True)
                logo = {"on": False, "version": 0}
            else:
                store.write_private_bytes(path, request["image"])
                logo = {"on": True, "version": self.store.new_id("")[1]}
        elif logo["version"]:
            logo["on"] = flag(request.get("on"))
        else:
            raise Refused("not_found")
        channel.state["logo"] = logo
        channel.load_images()

    def _set_background(self, channel, request):
        """The picture behind sound files, or by itself. image null goes back to the plain one."""
        path = channel.image_path("background")
        if request.get("image") is None:
            if channel.state["program"] == PLAYER and not channel.state["library"]:
                raise Refused("on_program")
            path.unlink(missing_ok=True)
            channel.state["background"] = {"version": 0}
            if channel.state["preview"] == PLAYER and not channel.has_files():
                channel.state["preview"] = None
        else:
            store.write_private_bytes(path, request["image"])
            channel.state["background"] = {"version": self.store.new_id("")[1]}
        channel.load_images()

    def _set_player(self, channel, request):
        """loop, or on: true with an optional file to start from, or false."""
        if "loop" in request:
            channel.state["player"]["loop"] = flag(request["loop"])
        if "on" not in request:
            return
        if not flag(request["on"]):
            channel.stop_playing()
            return
        wanted = request.get("file")
        if wanted is not None and not channel.file(wanted):
            raise Refused("not_found")
        if wanted is None and not any(item["listed"] for item in channel.state["library"]):
            raise Refused("nothing_to_play")
        channel.play(wanted)

    @staticmethod
    def _file(channel, request):
        item = channel.file(request.get("id"))
        if not item:
            raise Refused("not_found")
        return item

    def _set_file(self, channel, request):
        """listed: whether the list plays it. up: one place earlier."""
        item, library = self._file(channel, request), channel.state["library"]
        if "listed" in request:
            item["listed"] = flag(request["listed"])
        if request.get("up") is True and library[0] is not item:
            place = library.index(item)
            library[place - 1:place + 1] = [item, library[place - 1]]

    def _remove_file(self, channel, request):
        item, player = self._file(channel, request), channel.state["player"]
        if channel.state["green"]["behind"] == item["id"]:
            raise Refused("file_behind")
        if player["file"] == item["id"]:
            if player["on"]:
                raise Refused("file_playing")
            player["file"] = None
        channel.state["library"].remove(item)
        if channel.state["preview"] == PLAYER and not channel.has_files():
            channel.state["preview"] = None
        (self.store.library / item["id"]).unlink(missing_ok=True)

    def expect(self, size):
        """Whether an upload of so many bytes fits, together with those that are still on their way."""
        with self.coming_lock:
            if self._free_bytes() - self.coming - size < MIN_FREE_BYTES:
                return False
            self.coming += size
            return True

    def arrived(self, size):
        """So many of the expected bytes are on the disk, or will not come."""
        with self.coming_lock:
            self.coming -= size

    def add_file(self, channel, path, name, user="", address=""):
        """Take a finished upload, or a second name of a recording, into the channel's library.
        Reading a long file takes a while, so that happens before the lock."""
        name = text(name, 120, "bad_name")
        found = media.examine(path)
        if not found:
            raise Refused("bad_video")
        with self.lock:
            if self.channels.get(channel.id) is not channel:
                raise Refused("no_channel")
            if len(channel.state["library"]) >= MAX_FILES:
                raise Refused("too_many")
            identifier = self.store.new_id("f")[0]
            path.rename(self.store.library / identifier)
            channel.state["library"].append({"id": identifier, "name": name, "seconds": found[0], "audio": found[1], "listed": True,
                                             "bytes": (self.store.library / identifier).stat().st_size})
            self.store.save()
            self.activity.add(user, "file-added", name, (), address, channel=self.said(channel))
        with self.changed:
            self.changed.notify_all()

    def add_recording(self, channel, name, user="", address="", allowed=None):
        path = self.recording_path(name, allowed)
        if any(item.recorder and path == item.recorder.path for item in list(self.channels.values())):
            raise Refused("stop_first")
        # The same data under a second name: no copying, and either one can be deleted alone.
        second = self.store.library / f"upload-{secrets.token_hex(8)}"
        os.link(path, second)
        try:
            self.add_file(channel, second, name, user, address)
        finally:
            second.unlink(missing_ok=True)

    def _set_green(self, channel, request):
        """Which cameras have a green screen, and what is seen instead of it. Only what changes."""
        green = {**channel.state["green"], **{key: request[key] for key in ("sources", "color", "strength", "behind") if key in request}}
        known = [source["id"] for source in self.state["sources"]]
        if not isinstance(green["sources"], list) or any(source not in known for source in green["sources"]):
            raise Refused("bad_request")
        green["sources"] = [source for source in known if source in green["sources"]]
        choice(green["color"], picture.KEY_COLORS)
        green["strength"] = round(number(green["strength"], 0, 100, "bad_request"))
        file = channel.file(green["behind"])
        if (not file or file["audio"]) and green["behind"] not in ["image", *known]:
            raise Refused("not_found")
        before = channel.state["green"]
        channel.state["green"] = green
        if (before["behind"], bool(before["sources"])) != (green["behind"], bool(green["sources"])):
            channel.behind.change()

    def _set_green_image(self, channel, request):
        if request.get("image") is None:
            raise Refused("bad_image")
        store.write_private_bytes(channel.image_path("green"), request["image"])
        channel.state["green"].update(version=self.store.new_id("")[1], behind="image")
        channel.behind.change()
        channel.load_images()

    def _save_channel(self, request):
        name = text(request.get("name"), 80, "bad_name")
        if any(item["name"] == name and item["id"] != request.get("id") for item in self.state["channels"]):
            raise Refused("channel_exists")
        if request.get("id"):
            self._require("channels", request["id"])["name"] = name
            return
        if len(self.state["channels"]) >= channels.LIMIT:
            raise Refused("too_many")
        state = store.new_channel(self.store.new_id("p")[0], name)
        # Ready to switch: the first two cameras, as in a new studio.
        for place, source in zip(("program", "preview"), self.state["sources"]):
            state[place] = source["id"]
        self.state["channels"].append(state)
        channel = self.channels[state["id"]] = Channel(self, state)
        channel.start()

    def _remove_channel(self, request):
        state = self._require("channels", request.get("id"))
        channel = self.channels[state["id"]]
        if channel.busy():
            raise Refused("stop_first")
        if len(self.state["channels"]) == 1:
            raise Refused("last_channel")
        self.state["channels"].remove(state)
        del self.channels[state["id"]]
        self.captions.stop(channel.id)
        for kind in ("logo", "background", "green"):
            channel.image_path(kind).unlink(missing_ok=True)
        for item in state["library"]:
            (self.store.library / item["id"]).unlink(missing_ok=True)
        channel.stop_media(wait=False)

    def _save_source(self, request):
        name = text(request.get("name"), 80, "bad_name")
        kind = choice(request.get("kind"), ("rtsp", "http", "test", "guest"))
        existing = self._require("sources", request["id"]) if request.get("id") else None
        if not existing and len(self.state["sources"]) >= 36:
            raise Refused("too_many")
        fields = {"name": name, "kind": kind}
        if kind == "guest":
            fields.update(url=guests.NOWHERE, room=existing["room"] if existing and "room" in existing else guests.new_room())
        elif kind != "test":
            fields["url"] = store.source_url(request, existing.get("url") if existing else None)
        if existing:
            same_place = (kind, fields.get("url")) == (existing["kind"], existing.get("url"))
            for key in ("name", "kind", "url", "room"):
                existing.pop(key, None)
            existing.update(fields)
            if same_place:      # a new name must not interrupt the picture
                self.workers[existing["id"]].label = f"source {name}"
            else:
                self.workers.pop(existing["id"]).close(wait=False)
                self._start_worker(existing)
            return
        identifier, value = self.store.new_id("s")
        source = {"id": identifier, "number": value, **fields}
        self.state["sources"].append(source)
        self._start_worker(source)
        for channel in self.state["channels"]:
            if not channel["program"]:
                channel["program"] = identifier
            elif not channel["preview"]:
                channel["preview"] = identifier

    def _move_source(self, request):
        """The order of the list, which is also what the keys 1 to 9 choose."""
        source, sources, place = self._require("sources", request.get("id")), self.state["sources"], request.get("place")
        if type(place) is not int or not 1 <= place <= len(sources):
            raise Refused("bad_request")
        sources.remove(source)
        sources.insert(place - 1, source)

    def _require_own_guest(self, request, allowed):
        """Whoever is in belongs to the channel that let them in. Admitting somebody else, ending the
        call and a new link would all put them out."""
        source = self.find("sources", request.get("id"))
        worker = source and self.workers[source["id"]]
        guest = worker.guest if isinstance(worker, guests.Guest) else None
        if guest and guest["channel"] not in allowed and request.get("action") != "refuse":
            raise Refused("not_allowed")

    def _guest(self, channel, request):
        """A producer lets in or refuses whoever opened the link, ends the call, or replaces the link."""
        source = self._require("sources", request.get("id"))
        worker = self.workers[source["id"]]
        if not isinstance(worker, guests.Guest):
            raise Refused("not_found")
        action = choice(request.get("action"), ("admit", "refuse", "end", "new-link"))
        if action == "admit":
            return {"name": worker.admit(request.get("guest"), channel.id)}
        if action == "refuse":
            return {"name": worker.refuse(request.get("guest"))}
        if action == "end":
            return {"name": worker.hang_up()}
        source["room"] = guests.new_room()
        self.workers.pop(source["id"]).close(wait=False)
        self._start_worker(source)
        return {}

    def _set_private(self, request):
        """The areas that are hidden in every use of this camera. All of them, each time."""
        source = self._require("sources", request.get("id"))
        found = store.private_areas(request)
        source.pop("private", None)
        if found:
            source["private"] = found
        self.workers[source["id"]].private = found

    def _set_alerts(self, request):
        before = self.state["alerts"]
        found = {**before, **{key: flag(request[key]) for key in ("on", "cameras", "streams", "computer") if key in request}}
        if "seconds" in request:
            found["seconds"] = choice(request["seconds"], alerts.DELAYS)
        if "language" in request:
            found["language"] = choice(request["language"], alerts.WORDS)
        if request.get("new_address") is True or not found["topic"]:
            found["topic"] = alerts.new_topic()
        self.state["alerts"] = found
        self.alerts.changed(before)

    def _alerts_phone(self, request):
        """How a phone joins. Told only when asked, because the address works like a password."""
        found = self.state["alerts"]
        if not found["on"]:
            raise Refused("alerts_off")
        host = urlsplit(alerts.SERVICE).netloc
        return {"address": found["topic"], "qr": picture.qr_code(f"ntfy://{host}/{found['topic']}?display=GeekNet%20Studio")}

    def _alerts_test(self, request):
        if not self.state["alerts"]["on"]:
            raise Refused("alerts_off")
        self.alerts.add("test")

    def _remove_scene_or_source(self, kind, request):
        item = self._require(kind, request.get("id"))
        if any(channel.shows(item["id"]) for channel in self.channels.values()):
            raise Refused("on_program")
        for channel in self.channels.values():
            channel.forget(item["id"])
        self.state[kind].remove(item)
        if kind == "sources":
            for scene in self.state["scenes"]:
                scene["sources"] = [member for member in scene["sources"] if member != item["id"]]
            self.workers.pop(item["id"]).close(wait=False)

    def _save_scene(self, request):
        name = text(request.get("name"), 80, "bad_name")
        kind = choice(request.get("kind"), ("grid", "pip"))
        members = request.get("sources")
        if not isinstance(members, list) or len(set(map(str, members))) != len(members):
            raise Refused("bad_request")
        for member in members:
            self._require("sources", member)
        if kind == "pip" and len(members) != 2:
            raise Refused("pip_needs_two")
        if kind == "grid" and not 2 <= len(members) <= 16:
            raise Refused("grid_needs_two")
        fields = {"name": name, "kind": kind, "sources": members}
        if request.get("id"):
            self._require("scenes", request["id"]).update(fields)
        elif len(self.state["scenes"]) >= 24:
            raise Refused("too_many")
        else:
            self.state["scenes"].append({"id": self.store.new_id("c")[0], **fields})

    def _save_destination(self, channel, request):
        name = text(request.get("name"), 80, "bad_name")
        platform = choice(request.get("platform"), store.PLATFORMS)
        existing = self._destination(channel, request) if request.get("id") else None
        if existing and existing["on"]:
            raise Refused("stop_first")
        if not existing and len(channel.state["destinations"]) >= 10:
            raise Refused("too_many")
        server = ""
        if platform == "custom":
            parts = store.checked_url(request.get("server"), ("rtmp", "rtmps"), "bad_server")
            if parts.username:
                raise Refused("bad_server")
            server = request["server"]
        same_place = existing and (existing["platform"], existing["server"]) == (platform, server)
        if not request.get("key") and same_place:
            key = existing["key"]
        else:
            key = store.stream_key(request.get("key"))
        # Two channels on one key would push each other off the air.
        for other in self.state["channels"]:
            for item in other["destinations"]:
                if item is not existing and (item["platform"], item["server"], item["key"]) == (platform, server, key):
                    raise Refused("key_in_use")
        fields = {"name": name, "platform": platform, "server": server, "key": key}
        if existing:
            existing.update(fields)
        else:
            channel.state["destinations"].append(
                {"id": self.store.new_id("d")[0], "on": False, **fields})

    def _remove_destination(self, channel, request):
        destination = self._destination(channel, request)
        if destination["on"]:
            raise Refused("stop_first")
        channel.state["destinations"].remove(destination)

    def _go_live(self, channel, request):
        destination = self._destination(channel, request)
        if not channel.state["program"]:
            raise Refused("nothing_on_program")
        if not destination["on"]:
            destination["on"] = True
            channel.start_destination(destination)

    def _end_live(self, channel, request):
        destination = self._destination(channel, request)
        destination["on"] = False
        channel.stop_destination(destination["id"])
        self.event("destination_off", destination["name"], channel)

    def _record(self, channel, request):
        if flag(request.get("on")) == bool(channel.recorder):
            channel.state["recording"] = request["on"]      # at a start, a missed end comes before the recording is resumed
            return
        if channel.recorder:
            channel.stop_recording()
            return
        if self._free_bytes() < MIN_FREE_BYTES:
            raise Refused("disk_full")
        channel.start_recording(self.store.recordings)

    def _remove_recording(self, request):
        path = self.recording_path(request.get("name"))
        if any(channel.recorder and path == channel.recorder.path for channel in self.channels.values()):
            raise Refused("stop_first")
        path.unlink()

    def _set_recordings(self, request):
        self.state["recordings"] = {"clean": flag(request.get("clean")), "days": choice(request.get("days"), (0, 7, 14, 30, 90))}

    def _set_video(self, request):
        if any(channel.busy() for channel in self.channels.values()):
            raise Refused("stop_first")
        video = {"height": choice(request.get("height"), store.SIZES),
                 "fps": choice(request.get("fps"), (25, 30, 50, 60)),
                 "bitrate": 0,
                 "encoder": choice(request.get("encoder"), ("libx264", "h264_nvenc"))}
        if request.get("bitrate"):
            video["bitrate"] = int(number(request["bitrate"], 1000, 50000, "bad_bitrate"))
        if video["encoder"] == "h264_nvenc" and not self.nvenc:
            raise Refused("no_nvenc")
        if video == self.state["video"]:
            return
        self._require_memory(store.video_settings({"video": video}), [channel.state["delay"]["seconds"] for channel in self.channels.values()])
        self.state["video"] = video
        self._stop_media()
        for channel in self.channels.values():
            channel.stop_media()
        self._start_media()

    SHARED_COMMANDS = {
        "source-save": _save_source,
        "source-move": _move_source,
        "source-remove": lambda self, request: self._remove_scene_or_source("sources", request),
        "scene-save": _save_scene,
        "scene-remove": lambda self, request: self._remove_scene_or_source("scenes", request),
        "channel-save": _save_channel,
        "channel-remove": _remove_channel,
        "recording-remove": _remove_recording,
        "recordings": _set_recordings,
        "video": _set_video,
        "source-private": _set_private,
        "alerts": _set_alerts,
        "alerts-phone": _alerts_phone,
        "alerts-test": _alerts_test,
    }
    CHANNEL_COMMANDS = {
        "preview": _preview,
        "guest": _guest,
        "cut": lambda self, channel, request: self._take(channel, request, True),
        "auto": lambda self, channel, request: self._take(channel, request, False),
        "hide": _hide,
        "audio": _set_audio,
        "master": _set_master,
        "transition": _set_transition,
        "slide": _set_slide,
        "captions": _set_captions,
        "schedule-save": _save_schedule,
        "schedule-remove": lambda self, channel, request: channel.state["schedule"].remove(self._scheduled_item(channel, request)),
        "clip": _make_clip,
        "delay": _set_delay,
        "rotation": _set_rotation,
        "overlays": _set_overlays,
        "logo": _set_logo,
        "background": _set_background,
        "green": _set_green,
        "green-image": _set_green_image,
        "player": _set_player,
        "file-set": _set_file,
        "file-remove": _remove_file,
        "destination-save": _save_destination,
        "destination-remove": _remove_destination,
        "destination-start": _go_live,
        "destination-stop": _end_live,
        "record": _record,
    }
    COMMANDS = {**SHARED_COMMANDS, **CHANNEL_COMMANDS}
    # Producing on a channel. Everything else in the table is for administrators.
    OPERATOR_COMMANDS = frozenset(CHANNEL_COMMANDS) - {"destination-save", "destination-remove"}


def clean_image(encoded):
    """An uploaded image, decoded within limits and written again, so only its pixels are kept."""
    try:
        with Image.open(io.BytesIO(base64.b64decode(encoded, validate=True)), formats=["PNG", "JPEG"]) as image:
            if max(image.size) > MAX_LOGO_SIDE:
                raise Refused("bad_image")
            output = io.BytesIO()
            Image.frombytes("RGBA", image.size, image.convert("RGBA").tobytes()).save(output, "PNG", compress_level=1)
    except (OSError, ValueError, TypeError, SyntaxError, Image.DecompressionBombError, binascii.Error):
        raise Refused("bad_image") from None
    return output.getvalue()
