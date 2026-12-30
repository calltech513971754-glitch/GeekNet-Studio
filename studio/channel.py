"""One channel: its own Preview and Program, sound, destinations and recording.

All channels share the cameras and the combined scenes, so each camera is opened once.
Everything here runs under the studio's lock, except where it says otherwise."""

import logging
import queue
import time
from functools import lru_cache
from pathlib import Path

from PIL import Image

from . import guests, media, picture, sound, store
from .store import PLAYER

log = logging.getLogger("studio")

LIMIT = 8
HOUSE_LOGO = Path(__file__).parent / "web" / "logo-light.png"


@lru_cache(maxsize=4)
def house_logo(height):
    """GeekNet's own, on every channel. Its letters are dark, so it stands on a white plate."""
    with Image.open(HOUSE_LOGO) as image:
        return picture.logo(image.convert("RGBA"), height * 0.4, height * 0.065, plate=True)


class Channel:
    def __init__(self, studio, state):
        self.studio = studio
        self.id = state["id"]
        self.state = state                  # this channel's part of the saved settings
        self.transition = None              # (from, to, start, duration, kind)
        self.last_switch = time.monotonic()
        self.frame = None                   # the newest Program picture, or None while nobody needs it
        self.mixer = sound.Mixer()
        self.levels = {}
        self.mixed = None                   # what the last piece of Program's sound was made of
        self.returns = {}                   # guest -> the mixer of what they hear
        self.listeners = []
        self.viewers = 0
        self.encoder = None
        self.destinations = {}
        self.recorder = None
        self.dropped, self.warned = 0, 0.0
        self.logo = None                    # the client's, as an overlay
        self.backdrop = self.behind_image = None
        self.behind = None                  # plays the video behind the people
        self.player = None
        self.ticks = 0                      # pictures since the running text was turned on

    # ------------------------------------------------------------ life

    def start(self):
        self.encoder = media.Encoder(self.studio.video)
        self.encoder.start()
        self.dropped = 0
        self.load_images()
        self.player = media.Player(f"files {self.id}", self.studio.video, self._file_to_play, self._file_finished)
        self.player.start()
        self.behind = media.Player(f"behind {self.id}", self.studio.video, self._file_behind, lambda played: None)
        self.behind.start()

    def image_path(self, kind):
        """kind: "logo", "background" or "green"."""
        return self.studio.store.images / f"{kind}-{self.id}.png"

    def _image(self, kind):
        try:
            with Image.open(self.image_path(kind), formats=["PNG"]) as image:
                return image.convert("RGBA")
        except (OSError, ValueError) as error:
            log.error("the %s of channel %s cannot be read: %s", kind, self.id, error)
            return None

    def load_images(self):
        width, height = self.studio.video["width"], self.studio.video["height"]
        logo = self._image("logo") if self.state["logo"]["on"] else None
        self.logo = logo and picture.logo(logo, height * 0.4, height * 0.1)
        self.backdrop, self.behind_image = (picture.backdrop(
            self._image(kind) if self.state[kind]["version"] else None, width, height) for kind in ("background", "green"))
        self.encoder.delay.standby = self._logos(self.backdrop.copy())
        self.encoder.delay.seconds = self.state["delay"]["seconds"]

    def resume(self):
        """What was live before a restart goes live again, and what was recorded is recorded again."""
        for destination in self.state["destinations"]:
            if destination["on"]:
                self.start_destination(destination)
        if self.state["recording"]:
            if self.studio.disk_is_full():
                self.studio.recording_stopped(self)
            else:
                self.start_recording(self.studio.store.recordings)
        if self.state["captions"]["on"]:
            try:
                self.studio.captions.start(self.id, self.state["captions"]["language"])
            except store.Refused as error:
                log.error("the captions cannot start: %s", error.code)
                self.state["captions"]["on"] = False

    def close(self):
        consumers = list(self.destinations.values()) + ([self.recorder] if self.recorder else [])
        for consumer in consumers:
            consumer.close(wait=False)
        for consumer in consumers:
            consumer.close()
        self.stop_media()

    def stop_media(self, wait=True):
        self.player.close(wait=False)
        self.behind.close(wait=False)
        self.encoder.close(wait)

    def busy(self):
        return bool(self.recorder or self.destinations)

    # ------------------------------------------------------------ drawing

    def _logos(self, frame):
        height = picture.size_of(frame)[1]
        margin = height // 24
        house = house_logo(height)
        house.draw(frame, margin, margin)
        if self.logo:       # beside it, both centred on the same line
            self.logo.draw(frame, margin * 1.6 + house.width, margin + (house.height - self.logo.height) / 2)
        return frame

    def _overlays(self, frame):
        overlays = self.state["overlays"]
        lower = overlays["lower"]
        show_lower = lower["on"] and (lower["title"] or lower["subtitle"])
        if not frame.flags.writeable:
            frame = frame.copy()
        width, height = picture.size_of(frame)
        margin = height // 24
        self._logos(frame)
        if overlays["clock"]:
            size = max(10, height // 28)
            sprite = picture.label(time.strftime("%d/%m/%Y %H:%M:%S"), size, width)
            sprite.draw(frame, width - sprite.width - margin, margin)
        ticker = overlays["ticker"]
        bottom = height - margin - (picture.ticker_height(height) if ticker["on"] and ticker["text"] else 0)
        if show_lower:
            bottom = height - margin * 3
            sprite = picture.lower_third(lower["title"], lower["subtitle"], height, width * 0.7)
            rtl = picture.starts_rtl(lower["title"] or lower["subtitle"])
            sprite.draw(frame, width - sprite.width - margin * 2 if rtl else margin * 2,
                        bottom - sprite.height)
            bottom -= sprite.height + margin // 2
        lines = self.studio.captions.lines(self.id, time.monotonic())
        if lines:
            sprite = picture.captions(lines, height, width * 0.9)
            sprite.draw(frame, (width - sprite.width) / 2, bottom - sprite.height)
        if ticker["on"] and ticker["text"]:
            self.ticks += 1
            # The same speed at every size and frame rate, in whole steps so it never shakes.
            step = max(1, round(ticker["speed"] * height / 720 * 30 / self.studio.video["fps"])) * 2
            picture.draw_ticker(frame, ticker["text"], self.ticks * step)
        else:
            self.ticks = 0
        return frame

    def scene(self, identifier, width, height):
        if identifier == PLAYER:
            frame, item = self.player.current(), self.file(self.state["player"]["file"])
            if frame is None:
                frame = self.backdrop
            elif item and item["audio"]:
                frame = picture.with_waves(self.backdrop, frame)
            return picture.resized(frame, width, height)
        ticker = self.state["overlays"]["ticker"]
        return self.studio.draw_scene(identifier, width, height, self.state["overlays"]["names"], self._treat,
                                      picture.ticker_height(height) if ticker["on"] and ticker["text"] else 0)

    def _treat(self, source, frame):
        """A camera's picture as this channel shows it: with something else behind the people."""
        green = self.state["green"]
        if source not in green["sources"] or source == green["behind"]:
            return frame
        behind = self.behind_image
        if self.file(green["behind"]):
            behind = self.behind.current()
        elif green["behind"] in self.studio.workers:
            behind = self.studio.workers[green["behind"]].current()
        width, height = picture.size_of(frame)
        # Black until the video starts, and if the other camera is lost: never the bare screen.
        behind = picture.blank(width, height) if behind is None else picture.resized(behind, width, height)
        return picture.replace_screen(frame, behind, green["color"], green["strength"])

    def _file_behind(self):
        with self.studio.lock:
            green = self.state["green"]
            item = self.file(green["behind"]) if green["sources"] else None
            return (self.studio.store.library / item["id"], False) if item else None

    def draw(self, now):
        """The Program picture. Nothing is drawn while nobody watches, streams or records."""
        if not self.viewers and not self.encoder.wanted.is_set() and not self.guests():
            return None
        width, height = self.studio.video["width"], self.studio.video["height"]
        if self.state["hidden"]:
            return picture.blank(width, height)
        if not self.transition:
            return self._overlays(self._program(self.state["program"], width, height))
        before, after, start, duration, kind = self.transition
        amount = max((now - start) / duration, 0)
        effect = picture.wipe if kind == "wipe" else picture.mix
        return self._overlays(effect(self._program(before, width, height),
                                     self._program(after, width, height), amount))

    def _program(self, identifier, width, height):
        """Viewers get the slide, and only the producer's Preview and list say that there is no signal."""
        if self.state["slide"]["on"] and self.lost(identifier):
            return picture.slide(self.backdrop, self.state["slide"]["text"])
        return self.scene(identifier, width, height)

    def lost(self, identifier):
        """Whether every camera of it is gone."""
        workers = [self.studio.workers[member] for member in self._members(identifier) if member in self.studio.workers]
        return bool(workers) and all(worker.current() is None for worker in workers)

    def _members(self, identifier):
        scene = self.studio.find("scenes", identifier)
        return scene["sources"] if scene else [identifier]

    def hide(self, on):
        """Also what was already shown here and still waits because of the delay."""
        self.state["hidden"] = on
        if on:
            self.encoder.delay.hide()

    def offer(self, frame, samples):
        """Runs without the studio's lock, so a slow reader cannot hold up the switching."""
        hides = self.encoder.delay.hides
        if frame is not None and self.state["hidden"]:      # hidden since it was drawn
            frame, samples = self.encoder.delay.black, bytes(len(samples))
        self.frame = frame
        if frame is not None:
            self.studio.captions.hear(self.id, samples, self.state["hidden"])
        if frame is not None:
            self.encoder.offer(frame, samples, hides)
        for listener in list(self.listeners):
            try:
                listener.put_nowait(samples)
            except queue.Full:
                pass

    # ------------------------------------------------------------ sound

    def audio(self, source):
        # A file is played on purpose, so unlike a camera it is heard while it is shown.
        return {**store.DEFAULT_AUDIO, **self.state["audio"].get(source, {"mode": "follow"} if source == PLAYER else {})}

    def _on_air(self, now):
        """How much of each source is on Program, 0 to 1, following the transition."""
        members = self._members
        if not self.transition:
            return {member: 1.0 for member in members(self.state["program"])}
        before, after, start, duration, _ = self.transition
        amount = min(max((now - start) / duration, 0.0), 1.0)
        shares = {member: 1 - amount for member in members(before)}
        for member in members(after):
            shares[member] = 1.0 if member in shares else amount
        return shares

    def mix(self, now, blocks, samples):
        """blocks: source -> its next piece of sound, which every channel mixes in its own way."""
        shares = self._on_air(now)
        inputs = {}
        blocks = {**blocks, PLAYER: self.player.sound.read(samples)}
        for source, block in blocks.items():
            audio = self.audio(source)
            share = {"off": 0.0, "on": 1.0}.get(audio["mode"], shares.get(source, 0.0))
            inputs[source] = (block, sound.amplitude(audio["volume"]), share, sound.settings(audio))
        master = self.state["master"]
        silent = self.state["hidden"] or master["muted"]
        self.mixed = inputs, 0.0 if silent else sound.amplitude(master["volume"]), sound.settings(master)
        return self.mixer.mix(samples, *self.mixed)

    def guests(self):
        """The remote guests who see and hear this channel's Program."""
        return [(identifier, worker) for identifier, worker in self.studio.workers.items() if isinstance(worker, guests.Guest) and worker.follows(self.id)]

    def for_guests(self, samples):
        """What each of them hears: everything except their own voice, which would come back as an echo."""
        inputs, master, equalizer = self.mixed
        present = dict(self.guests())
        self.returns = {identifier: self.returns.get(identifier) or sound.Mixer() for identifier in present}
        return [(present[identifier], mixer.mix(samples, {name: item for name, item in inputs.items() if name != identifier}, master, equalizer),
                 self.shows(identifier) and not self.state["hidden"]) for identifier, mixer in self.returns.items()]

    # ------------------------------------------------------------ switching

    def advance(self, now):
        """Ends a finished transition and runs the automatic rotation."""
        if self.transition and now - self.transition[2] >= self.transition[3]:
            self.transition = None
        rotation = self.state["rotation"]
        if self.state["program"] == PLAYER and self.state["player"]["on"]:
            self.last_switch = now          # the file plays to its end first
        if not rotation["on"] or self.transition or now - self.last_switch < rotation["seconds"]:
            return
        self.last_switch = now
        order = [source["id"] for source in self.studio.state["sources"]]
        current = self.state["program"]
        candidates = [identifier for identifier in order if identifier != current
                      and self.studio.workers[identifier].current() is not None]
        if candidates:
            position = order.index(current) if current in order else -1
            self.switch(min(candidates, key=lambda item: (order.index(item) - position) % len(order)))

    def switch(self, target, cut=False):
        transition = self.state["transition"]
        self.last_switch = time.monotonic()
        if not cut:
            self.transition = (self.state["program"], target, self.last_switch,
                               transition["duration"], transition["kind"])
        self.state["program"] = target
        if target == PLAYER and not self.state["player"]["on"]:
            self.play()

    def shows(self, source_or_scene):
        """Whether it is on Program, by itself or as part of a combined scene."""
        program = self.state["program"]
        scene = self.studio.find("scenes", program)
        return source_or_scene == program or bool(scene and source_or_scene in scene["sources"])

    def forget(self, source_or_scene):
        self.transition = None
        self.state["audio"].pop(source_or_scene, None)
        green = self.state["green"]
        green["sources"] = [source for source in green["sources"] if source != source_or_scene]
        if green["behind"] == source_or_scene:
            green["behind"] = "image"
        self.behind.change()
        if self.state["preview"] == source_or_scene:
            self.state["preview"] = None

    # ------------------------------------------------------------ files

    def file(self, identifier):
        return next((item for item in self.state["library"] if item["id"] == identifier), None)

    def has_files(self):
        """Whether there is anything to show for them: a file, or a background by itself."""
        return bool(self.state["library"] or self.state["background"]["version"])

    def play(self, identifier=None):
        """Start this file, or else where the list stopped, or its first one."""
        player, listed = self.state["player"], [item["id"] for item in self.state["library"] if item["listed"]]
        if identifier is None:
            identifier = player["file"] if self.file(player["file"]) else listed[0] if listed else None
        player.update(on=identifier is not None, file=identifier)
        self.player.change()

    def stop_playing(self):
        """Program goes back to what is on Preview rather than to a black picture."""
        self.state["player"]["on"] = False
        self.player.change()
        if self.state["program"] == PLAYER and self.state["preview"] not in (None, PLAYER):
            self.transition = None
            following, self.state["preview"] = self.state["preview"], PLAYER
            self.switch(following)

    def _file_to_play(self):
        with self.studio.lock:
            player = self.state["player"]
            item = self.file(player["file"])
            return (self.studio.store.library / item["id"], item["audio"]) if player["on"] and item else None

    def _file_finished(self, played):
        with self.studio.lock:
            player, order = self.state["player"], self.state["library"]
            if not player["on"] or self.player.closing.is_set():
                return
            current = self.file(player["file"])
            if current and not played:
                self.studio.event("file_failed", current["name"], self)
            position = order.index(current) if current else -1
            following = [item for item in order[position + 1:] if item["listed"]]
            if not following and player["loop"]:
                following = [item for item in order if item["listed"]]
            if following:
                player["file"] = following[0]["id"]
            else:
                player["file"] = None
                self.stop_playing()
                self.studio.event("player_ended", channel=self)
            self.studio.store.save()

    # ------------------------------------------------------------ outputs

    def start_destination(self, destination):
        server = store.PLATFORMS[destination["platform"]] or destination["server"]
        consumer = media.Destination(destination["name"], f"{server.rstrip('/')}/{destination['key']}")
        self.destinations[destination["id"]] = consumer
        self.encoder.add(consumer)
        consumer.start()

    def stop_destination(self, identifier):
        consumer = self.destinations.pop(identifier, None)
        if consumer:
            self.encoder.remove(consumer)
            consumer.close(wait=False)

    def start_recording(self, folder):
        self.state["recording"] = True
        self.recorder = media.Recorder(folder, self.id)
        self.encoder.add(self.recorder)
        self.recorder.start()

    def stop_recording(self):
        self.state["recording"] = False
        recorder, self.recorder = self.recorder, None
        self.encoder.remove(recorder)
        recorder.close(wait=False)

    def too_slow(self):
        """True at most once a minute, when more than a second of pictures was lost."""
        dropped, self.dropped = self.encoder.dropped - self.dropped, self.encoder.dropped
        if dropped <= self.studio.video["fps"] or time.monotonic() - self.warned < 60:
            return False
        self.warned = time.monotonic()
        return True

    # ------------------------------------------------------------ what the interface sees

    def summary(self):
        """One line in the list of channels."""
        live = [item for item in self.state["destinations"] if item["on"]]
        return {"id": self.id, "name": self.state["name"], "live": bool(live), "recording": bool(self.recorder)}

    def snapshot(self):
        destinations = []
        for destination in self.state["destinations"]:
            consumer = self.destinations.get(destination["id"])
            destinations.append({
                **{key: destination[key] for key in ("id", "name", "platform", "server", "on")},
                "status": consumer.status() if consumer else "off",
                "error": consumer.error if consumer else None,
                "since": consumer.live_since if consumer else None,
                "kbps": consumer.kbps if consumer else 0})
        return {**{key: self.state[key] for key in ("program", "preview", "transition", "rotation",
                                                    "overlays", "hidden", "master", "logo", "background", "green", "library", "slide", "delay", "schedule", "captions")},
                "player": {**self.state["player"], "audio": self.audio(PLAYER),
                           "position": self.player.position() if self.state["player"]["on"] else 0},
                "channel": self.id, "destinations": destinations,
                "recording": {"on": bool(self.recorder),
                              "since": self.recorder.live_since if self.recorder else None}}
