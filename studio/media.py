"""ffmpeg processes: camera inputs, the program encoder, and its consumers
(live destinations and the recorder)."""

import collections
import ipaddress
import json
import logging
import os
import queue
import re
import subprocess
import threading
import time
from urllib.parse import quote, unquote, urlsplit

import numpy as np

from . import sound
from .delay import Delay
from .picture import WAVES, cover, even

STALE_SECONDS = 10          # a source with no new frame for this long is offline
START_SECONDS = 30          # time allowed for a source's first frame
STALL_SECONDS = 20          # an encoder that takes no frames for this long is stuck
MAX_BACKOFF_SECONDS = 30
HEALTHY_SECONDS = 60        # running this long resets the backoff
QUEUE_BYTES = 24_000_000    # a consumer that falls this far behind is restarted
CA_FILE = "/etc/ssl/certs/ca-certificates.crt"
KEYFRAME_SECONDS = 2        # YouTube: 2 recommended, 4 at most

log = logging.getLogger("studio")


# ---------------------------------------------------------------- secrets

class Redactor(logging.Filter):
    """Keeps stream keys and camera passwords out of every log line."""

    def __init__(self):
        super().__init__()
        self.secrets = set()

    def add(self, secret):
        # Very short values would blank out ordinary words; URLs are covered below anyway.
        if secret and len(secret) >= 4:
            self.secrets |= {secret, quote(secret, safe=""), unquote(secret)}

    def clean(self, text):
        for secret in sorted(self.secrets, key=len, reverse=True):
            text = text.replace(secret, "***")
        text = re.sub(r"(\w+://[^\s:/@]*):[^\s/]*@", r"\1:***@", text)
        return re.sub(r"(rtmps?://[^\s/]+/[^\s/]+/)[^\s:']+", r"\1***", text)

    def filter(self, record):
        record.msg = self.clean(record.getMessage())
        record.args = ()
        if record.exc_info and record.exc_info[1]:      # the lines below it can hold an address as well
            record.exc_text = self.clean(record.exc_text or logging.Formatter().formatException(record.exc_info))
        return True


redactor = Redactor()


# ---------------------------------------------------------------- helpers

REPLAY_SECONDS = 60         # how much of the past a clip can be made of


def ffmpeg(*arguments):
    return ["ffmpeg", "-hide_banner", "-nostdin", "-loglevel", "warning", *map(str, arguments)]


def tls_arguments(url):
    """ffmpeg accepts any certificate unless told otherwise, which would hand the stream key to
    whoever sits in between. A device reached by its IP address has no certificate to check."""
    parts = urlsplit(url)
    if parts.scheme not in ("rtmps", "rtsps", "https"):
        return []
    try:
        ipaddress.ip_address(parts.hostname)
        return []
    except ValueError:
        return ["-tls_verify", 1, "-ca_file", CA_FILE]


def error_code(text):
    """Turn ffmpeg's words into a code the interface can explain."""
    lowered = text.lower()
    for code, needles in (
            ("certificate", ("peer certificate", "certificate's owner", "certificate verif")),
            ("auth", ("401", "unauthorized", "403", "forbidden")),
            ("path", ("404", "not found")),
            ("refused", ("connection refused",)),
            ("unreachable", ("timed out", "no route", "unreachable", "failed to resolve")),
            ("codec", ("unknown encoder", "decoder not found", "cannot load", "no capable devices"))):
        if any(needle in lowered for needle in needles):
            return code
    return None


def stop_process(process, grace=3):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(grace)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()


class Backoff:
    def __init__(self):
        self.delay = 1

    def next(self, ran_seconds):
        if ran_seconds >= HEALTHY_SECONDS:
            self.delay = 1
        delay = self.delay
        self.delay = min(self.delay * 2, MAX_BACKOFF_SECONDS)
        return delay


class Supervised:
    """A thread that keeps one ffmpeg running until close(). Subclasses implement session()."""

    label = "process"

    def __init__(self):
        self.closing = threading.Event()
        self.process = None
        self.error = None
        self.thread = threading.Thread(target=self._run, daemon=True)

    def start(self):
        self.thread.start()

    def close(self, wait=True):
        self.closing.set()
        if wait and self.thread.is_alive():
            self.thread.join(12)

    def _run(self):
        backoff = Backoff()
        while not self.closing.is_set():
            started = time.monotonic()
            try:
                self.session()
            except (OSError, ValueError) as error:
                log.warning("%s: %s", self.label, error)
            if self.closing.is_set():
                break
            delay = backoff.next(time.monotonic() - started)
            log.warning("%s: stopped, trying again in %ds", self.label, delay)
            self.closing.wait(delay)

    def session(self):
        raise NotImplementedError

    def spawn(self, command, **pipes):
        process = subprocess.Popen(command, stderr=subprocess.PIPE, start_new_session=True, **pipes)
        self.process = process
        self.error_reader = threading.Thread(target=self._read_errors, args=(process,), daemon=True)
        self.error_reader.start()
        return process

    def noticed(self, line):
        """Every line ffmpeg writes passes here."""

    def _read_errors(self, process):
        last, repeats = None, 0
        for raw in process.stderr:
            line = raw.decode(errors="replace").strip()
            if not line:
                continue
            self.error = error_code(line) or self.error
            self.noticed(line)
            shape = re.sub(r"0x[0-9a-f]+|\d+", "#", line)
            if shape == last:       # cameras can repeat one decoder warning for hours
                repeats += 1
                continue
            if repeats:
                log.info("[%s] (repeated %d times)", self.label, repeats)
            last, repeats = shape, 0
            log.info("[%s] %s", self.label, line)


# ---------------------------------------------------------------- sources

TEST_PATTERNS = ("testsrc2", "smptehdbars", "testsrc")


# The default holds back one frame per processor core, which puts the picture behind the sound.
# Only what cameras and web video really use: a hostile device cannot reach ffmpeg's rarer decoders.
DECODING = ("-threads", 4, "-thread_type", "slice", "-codec_whitelist",
            "h264,hevc,mjpeg,mpeg4,vp8,vp9,libdav1d,av1,aac,aac_latm,mp3,mp3float,mp2,mp2float,"
            "opus,libopus,ac3,pcm_alaw,pcm_mulaw,pcm_s16be,pcm_s16le,g722,g726,g726le")


# Files people upload. The formats are listed because a playlist disguised as a video could
# otherwise point ffmpeg at other files of this computer.
FILE_INPUT = ("-threads", 4, "-thread_type", "slice", "-protocol_whitelist", "file", "-format_whitelist",
              "mov,mp4,matroska,webm,mpegts,mpeg,avi,flv,mp3,wav,ogg,flac,aac", "-codec_whitelist",
              DECODING[-1] + ",mpeg1video,mpeg2video,prores,flac,vorbis,eac3,pcm_s24le,pcm_s32le,pcm_f32le,pcm_u8,png")


def examine(path):
    """(length in seconds, whether it is sound alone) of a file, or None if it cannot be played."""
    try:
        found = subprocess.run(["ffprobe", "-v", "error", *map(str, FILE_INPUT[4:]), "-show_entries",
                                "format=duration:stream=codec_type:stream_disposition=attached_pic", "-of", "json", "-i", f"file:{path}"],
                               stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                               timeout=120, check=True).stdout
        data = json.loads(found)
        # The cover picture inside a song is not a video.
        kinds = {stream.get("codec_type") for stream in data["streams"]
                 if not stream.get("disposition", {}).get("attached_pic")}
        if kinds & {"video", "audio"}:
            return round(float(data["format"]["duration"])), "video" not in kinds
    except (OSError, subprocess.SubprocessError, ValueError, KeyError):
        pass
    return None


def input_arguments(source, video):
    """The input, and where its sound is."""
    if source["kind"] == "guest":        # guests.py brings it
        return [], None
    if source["kind"] == "test":
        pattern = TEST_PATTERNS[source["number"] % len(TEST_PATTERNS)]
        return ["-re", "-f", "lavfi", "-i",
                f"{pattern}=size={video['width']}x{video['height']}:rate={video['fps']}",
                "-re", "-f", "lavfi", "-i",
                f"sine=frequency={220 + source['number'] % 8 * 55}:sample_rate=48000"], "1:a:0"
    if source["kind"] == "rtsp":
        return [*DECODING, "-protocol_whitelist", "rtsp,rtsps,rtp,srtp,udp,tcp,tls,crypto",
                "-rtsp_transport", "tcp", "-timeout", STALE_SECONDS * 1_000_000,
                *tls_arguments(source["url"]), "-i", source["url"]], "0:a:0"
    return [*DECODING, "-protocol_whitelist", "http,https,httpproxy,hls,tcp,tls,crypto",
            "-rw_timeout", STALE_SECONDS * 1_000_000,
            *tls_arguments(source["url"]), "-re", "-i", source["url"]], "0:a:0"      # a plain file must not play at full speed


class SourceWorker(Supervised):
    """Keeps one source connected and holds its newest frame and its waiting sound."""

    def __init__(self, source, video):
        super().__init__()
        self.label = f"source {source['name']}"
        self.width, self.height = video["width"], video["height"]
        self.frame = None
        self.frame_time = 0.0
        self.since = None           # when it connected
        self.private = source.get("private")        # what nobody may see of this camera
        self.sound = sound.Buffer()
        self.has_sound = True       # until ffmpeg says there is no such stream
        fit = (f"fps={video['fps']},scale={self.width}:{self.height}"
               ":force_original_aspect_ratio=decrease:force_divisible_by=2"
               ":out_range=tv,"
               f"pad={self.width}:{self.height}:(ow-iw)/2:(oh-ih)/2,setsar=1,format=yuv420p")
        self.input, self.sound_stream = input_arguments(source, video)
        self.video_output = ["-map", "0:v:0", "-an", "-vf", fit, "-f", "rawvideo", "pipe:1"]

    def current(self):
        """The newest frame, or None while the source is offline."""
        frame = self.frame
        if frame is None or time.monotonic() - self.frame_time > STALE_SECONDS:
            return None
        return frame

    def status(self):
        if self.current() is not None:
            return "online"
        return "offline" if self.error else "connecting"

    def close(self, wait=True):
        # Nothing here needs saving, and waiting for ffmpeg would hold up the broadcast.
        self.closing.set()
        if self.process:
            self.process.kill()
        super().close(wait)

    def noticed(self, line):
        missing, forbidden = "matches no streams" in line, "not on whitelist" in line
        if missing or forbidden:
            if self.has_sound:
                self.has_sound = False      # try once more with the picture alone
            else:
                self.error = "no_video" if missing else "codec"

    def session(self):
        had_sound = self.has_sound
        self._receive()
        if had_sound and not self.has_sound and not self.closing.is_set():
            log.info("%s: has no sound", self.label)
            self.error = None
            self._receive()

    def _receive(self):
        started = time.monotonic()
        if self.has_sound:
            # Sound comes through a second pipe of the same ffmpeg, so there is one connection.
            read_end, write_end = os.pipe()
            command = ffmpeg(*self.input, *self.video_output, "-map", self.sound_stream, "-vn",
                             "-af", "aresample=async=1000", "-ar", sound.RATE, "-ac", sound.CHANNELS,
                             "-flush_packets", 1, "-f", "s16le", f"pipe:{write_end}")
            try:
                process = self.spawn(command, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                     pass_fds=(write_end,))
            except OSError:
                os.close(read_end)
                raise
            finally:
                os.close(write_end)
            threading.Thread(target=self._read_sound, args=(read_end,), daemon=True).start()
        else:
            process = self.spawn(ffmpeg(*self.input, *self.video_output),
                                 stdin=subprocess.DEVNULL, stdout=subprocess.PIPE)
        finished = threading.Event()
        threading.Thread(target=self._watch, args=(process, started, finished), daemon=True).start()
        frame_bytes = self.width * self.height * 3 // 2
        try:
            while not self.closing.is_set():
                data = process.stdout.read(frame_bytes)
                if len(data) < frame_bytes:
                    self.error = self.error or "ended"
                    return
                if self.frame is None:
                    log.info("%s: connected", self.label)
                    self.since = time.time()
                # Hidden here, before anything else can use the picture.
                private = self.private
                frame = np.frombuffer(bytearray(data) if private else data, np.uint8).reshape(self.height * 3 // 2, self.width)
                self.frame = cover(frame, private["areas"], private["style"]) if private else frame
                self.frame_time = time.monotonic()
                self.error = None
        finally:
            finished.set()
            self.since = None
            self.frame = None       # show NO SIGNAL now, not a frozen picture
            stop_process(process)
            self.error_reader.join(2)

    def _read_sound(self, read_end):
        self.sound.clear()
        with os.fdopen(read_end, "rb") as pipe:
            while data := pipe.read(sound.RATE // 50 * sound.SAMPLE_BYTES):
                self.sound.write(data[:len(data) // sound.SAMPLE_BYTES * sound.SAMPLE_BYTES])

    def _watch(self, process, started, finished):
        """Stop an ffmpeg that is still running but no longer delivers frames."""
        while not finished.wait(1):
            if self.closing.is_set():       # closed in the instant this ffmpeg was starting
                process.kill()
                return
            now = time.monotonic()
            limit = STALE_SECONDS if self.frame_time > started else START_SECONDS
            if now - max(self.frame_time, started) > limit:
                log.warning("%s: no video arriving, reconnecting", self.label)
                self.error = "unreachable"
                stop_process(process)
                return


class Player(SourceWorker):
    """Plays files one after the other. The channel decides which one is next."""

    def __init__(self, label, video, wanted, finished):
        """wanted() gives (path, whether it is sound alone) to play now, or None; finished(played)
        is told at its end."""
        super().__init__({"name": label, "kind": "test", "number": 0}, video)
        self.wanted, self.finished = wanted, finished
        self.sound_stream = "0:a:0"
        self.sound_alone = False        # then the pictures are the sound's waves on black
        self.picture_output = self.video_output
        top, size = (even(self.height * share) for share in WAVES)
        self.waves = (f"[0:a:0]aformat=channel_layouts=mono,showwaves=s={self.width}x{size}:r={video['fps']}"
                      f":mode=cline:draw=full:colors=white,format=gray,pad={self.width}:{self.height}:0:{top}:black,"
                      "scale=out_range=tv,format=yuv420p[waves]")
        self.changed = threading.Event()
        self.turn = self.playing = 0
        self.held = None
        self.started = None

    def change(self):
        """What wanted() says is different now."""
        self.turn += 1
        self.changed.set()
        if self.process:
            self.process.kill()

    def current(self):
        """Between two files the last picture stays, so viewers see no gap."""
        frame = self.frame
        if frame is not None:
            self.held = frame
        return self.held

    def position(self):
        return round(time.monotonic() - self.started) if self.started else 0

    def spawn(self, command, **pipes):
        process = super().spawn(command, **pipes)
        if self.turn != self.playing:       # it changed while this one was starting
            process.kill()
        return process

    def noticed(self, line):
        if not self.sound_alone:        # there, only the cover picture can be missing
            super().noticed(line)

    def session(self):
        self.started = time.monotonic()
        super().session()

    def _run(self):
        while not self.closing.is_set():
            self.changed.clear()
            self.playing = self.turn
            wanted = self.wanted()
            if wanted is None:
                self.held = self.started = None
                self.changed.wait()
                continue
            path, self.sound_alone = wanted
            self.input, self.video_output = [*FILE_INPUT, "-re", "-i", f"file:{path}"], self.picture_output
            if self.sound_alone:
                self.input += ["-filter_complex", self.waves]
                self.video_output = ["-map", "[waves]", "-f", "rawvideo", "pipe:1"]
            self.has_sound, self.error, self.frame_time = True, None, 0.0
            try:
                self.session()
            except (OSError, ValueError) as error:
                log.warning("%s: %s", self.label, error)
            if self.turn == self.playing and not self.closing.is_set():
                played = self.frame_time > 0
                self.finished(played)
                if not played:      # a broken file must not make the list spin
                    self.closing.wait(1)

    def close(self, wait=True):
        self.closing.set()
        self.changed.set()
        super().close(wait)


# ---------------------------------------------------------------- encoder

def codec_arguments(video):
    rate = f"{video['bitrate']}k"
    common = ["-b:v", rate, "-maxrate", rate, "-bufsize", f"{video['bitrate'] * 2}k",
              "-g", video["fps"] * KEYFRAME_SECONDS, "-bf", 2]
    if video["encoder"] == "h264_nvenc":
        return ["-c:v", "h264_nvenc", "-preset", "p4", "-rc", "cbr", "-profile:v", "high",
                "-pix_fmt", "yuv420p", *common]
    return ["-c:v", "libx264", "-preset", "veryfast", "-profile:v", "high", "-pix_fmt", "yuv420p",
            "-sc_threshold", 0, "-x264-params", "nal-hrd=cbr:open-gop=0", *common]


def encoder_works(name):
    """Whether this computer can really encode with it, not just whether ffmpeg lists it."""
    video = {"encoder": name, "bitrate": 4000, "fps": 30}
    command = ffmpeg("-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=30", "-frames:v", 10,
                     *codec_arguments(video), "-f", "null", "-")
    try:
        return subprocess.run(command, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                              stderr=subprocess.DEVNULL, timeout=20, check=False).returncode == 0
    except (OSError, subprocess.TimeoutExpired):
        return False


class Replay:
    """The newest minute of what a channel sends out, encoded, in memory."""

    def __init__(self):
        self.lock = threading.Lock()
        self.pieces = collections.deque()       # (time, MPEG-TS packets)

    def feed(self, data):
        now = time.monotonic()
        with self.lock:
            self.pieces.append((now, data))
            while now - self.pieces[0][0] > REPLAY_SECONDS + 4:       # it has to begin at a keyframe
                self.pieces.popleft()

    def clear(self):
        with self.lock:
            self.pieces.clear()

    def seconds(self):
        with self.lock:
            return self.pieces[-1][0] - self.pieces[0][0] if self.pieces else 0

    def write(self, path):
        with self.lock:
            pieces = [data for _, data in self.pieces]
        with open(path, "wb") as handle:
            handle.writelines(pieces)


class Encoder(Supervised):
    """Encodes the program once. Runs only while a consumer needs it."""

    label = "encoder"

    def __init__(self, video):
        super().__init__()
        self.consumers = []
        self.late = []              # came while a session was ending, and belong to the next one
        self.ending = False
        self.lock = threading.Lock()
        self.wanted = threading.Event()
        self.frames = collections.deque(maxlen=video["fps"])
        self.frame_ready = threading.Semaphore(0)
        self.encoding = False
        self.dropped = 0
        self.last_write = 0.0
        self.sounds = queue.SimpleQueue()
        self.video = video
        self.delay = Delay(video)
        self.replay = Replay()

    def _command(self, sound_pipe):
        video = self.video
        return ffmpeg(
            "-f", "rawvideo", "-pix_fmt", "yuv420p", "-s", f"{video['width']}x{video['height']}",
            "-r", video["fps"], "-i", "pipe:0",
            "-thread_queue_size", 64, "-f", "s16le", "-ar", sound.RATE, "-ac", sound.CHANNELS,
            "-i", f"pipe:{sound_pipe}",
            "-map", "0:v", "-map", "1:a", *codec_arguments(video),
            "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709",
            "-color_range", "tv", "-c:a", "aac", "-b:a", "128k", "-shortest",
            "-flush_packets", 1, "-muxdelay", 0, "-f", "mpegts", "pipe:1")

    def add(self, consumer):
        with self.lock:
            (self.late if self.ending else self.consumers).append(consumer)
            self.wanted.set()

    def remove(self, consumer):
        with self.lock:
            for group in (self.consumers, self.late):
                if consumer in group:
                    group.remove(consumer)
            if not self.consumers and not self.late:
                self.wanted.clear()

    def offer(self, frame, samples, hides):
        """Called by the engine for every program frame and its sound. Never blocks.
        hides: self.delay.hides from before the frame was found fit to show. Both are taken or both are dropped, so they cannot drift apart."""
        if not self.encoding:
            return
        if len(self.frames) == self.frames.maxlen:
            self.dropped += 1
            return
        if not (turn := self.delay.exchange(frame, samples, hides)):
            self.dropped += 1
            return
        frame, samples = turn
        self.frames.append(frame)
        self.sounds.put(samples)
        self.frame_ready.release()

    def close(self, wait=True):
        self.closing.set()
        self.wanted.set()
        super().close(wait)
        self.delay.close()

    def session(self):
        self.wanted.wait()
        if self.closing.is_set():
            return
        self.frames.clear()
        self.replay.clear()
        self.frame_ready = threading.Semaphore(0)
        sounds = self.sounds = queue.SimpleQueue()
        read_end, write_end = os.pipe()
        try:
            process = self.spawn(self._command(read_end), stdin=subprocess.PIPE,
                                 stdout=subprocess.PIPE, pass_fds=(read_end,))
        except OSError:
            os.close(write_end)
            raise
        finally:
            os.close(read_end)
        threading.Thread(target=self._write_sound, args=(write_end, sounds), daemon=True).start()
        self.last_write = time.monotonic()
        self.encoding = True
        finished = threading.Event()
        reader = threading.Thread(target=self._distribute, args=(process,), daemon=True)
        reader.start()
        threading.Thread(target=self._watch, args=(process, finished), daemon=True).start()
        unneeded = False
        try:
            while self.wanted.is_set() and not self.closing.is_set():
                if not self.frame_ready.acquire(timeout=0.5):
                    continue
                process.stdin.write(self.frames.popleft())
                process.stdin.flush()
                self.last_write = time.monotonic()
            unneeded = True
            log.info("encoder: no longer needed")
        finally:
            self.encoding = False
            with self.lock:
                self.ending = True
                if unneeded:        # whoever is here came after the last one left
                    self.consumers, self.late = [], self.consumers
            if unneeded:
                self.delay.clear()
                self.replay.clear()
            finished.set()
            sounds.put(None)
            try:
                process.stdin.close()
                process.wait(5)
            except (OSError, subprocess.TimeoutExpired):
                pass
            stop_process(process)
            reader.join(5)
            # The next session starts its clock at zero, so consumers must start over too.
            with self.lock:
                for consumer in self.consumers:
                    consumer.restart()
                self.consumers, self.late, self.ending = self.consumers + self.late, [], False

    @staticmethod
    def _write_sound(write_end, sounds):
        """Separate from the picture, because ffmpeg decides which of the two it reads next."""
        with os.fdopen(write_end, "wb", buffering=0) as pipe:
            try:
                while (samples := sounds.get()) is not None:
                    while samples:
                        samples = samples[pipe.write(samples):]
            except OSError:
                pass        # the encoder ended; the picture side reports it

    def _run(self):
        # A planned stop is not a failure, so it must not add to the backoff.
        while not self.closing.is_set():
            self.wanted.wait()
            started = time.monotonic()
            try:
                self.session()
            except (OSError, ValueError, IndexError) as error:
                log.error("encoder: %s", error)
                if time.monotonic() - started < 2:
                    self.closing.wait(3)

    def _watch(self, process, finished):
        while not finished.wait(1):
            if time.monotonic() - self.last_write > STALL_SECONDS:
                log.error("encoder: stuck, restarting it")
                process.kill()
                return

    def _distribute(self, process):
        """Hand whole 188-byte MPEG-TS packets to every consumer."""
        rest = b""
        while True:
            data = process.stdout.read1(65536)
            if not data:
                return
            data = rest + data
            whole = len(data) // 188 * 188
            data, rest = data[:whole], data[whole:]
            with self.lock:
                consumers = list(self.consumers)
            for consumer in consumers:
                consumer.feed(data)
            self.replay.feed(data)


class Consumer(Supervised):
    """An ffmpeg that copies the encoded program somewhere, without encoding again."""

    def __init__(self, label):
        super().__init__()
        self.label = label
        self.condition = threading.Condition()
        self.chunks = collections.deque()
        self.queued = 0
        self.accepting = False
        self.synced = False
        self.tables = {}
        self.must_restart = False
        self.live_since = None
        self.kbps = 0
        self.failures = 0

    def arguments(self):
        raise NotImplementedError

    def status(self):
        if self.live_since:
            return "live"
        return "retrying" if self.failures else "connecting"

    def feed(self, data):
        with self.condition:
            if not self.accepting:
                return
            if not self.synced:
                data = self._from_keyframe(data)
                if not data:
                    return
                self.synced = True
            self.chunks.append(data)
            self.queued += len(data)
            if self.queued > QUEUE_BYTES:
                log.error("%s: cannot keep up, restarting it", self.label)
                self.must_restart = True
            self.condition.notify()

    def _from_keyframe(self, data):
        """Start at a keyframe, preceded by the stream tables (PAT and PMT)."""
        for start in range(0, len(data), 188):
            packet = data[start:start + 188]
            packet_id = (packet[1] & 0x1F) << 8 | packet[2]
            if packet_id in (0x0000, 0x1000):
                self.tables[packet_id] = packet
            elif packet_id == 0x0100 and packet[3] & 0x20 and packet[4] and packet[5] & 0x40:
                if len(self.tables) == 2:
                    return self.tables[0x0000] + self.tables[0x1000] + data[start:]
        return b""

    def restart(self):
        with self.condition:
            self.must_restart = True
            self.condition.notify()

    def close(self, wait=True):
        self.closing.set()
        with self.condition:
            self.condition.notify()
        super().close(wait)

    def session(self):
        with self.condition:
            self.chunks.clear()
            self.queued = 0
            self.tables = {}
            self.synced = self.must_restart = False
            self.accepting = True
        process = self.spawn(ffmpeg("-analyzeduration", 1_000_000, "-f", "mpegts", "-i", "pipe:0",
                                    "-map", "0:v", "-map", "0:a", "-c", "copy",
                                    "-progress", "pipe:1", *self.arguments()),
                             stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        threading.Thread(target=self._read_progress, args=(process,), daemon=True).start()
        finished = threading.Event()
        threading.Thread(target=self._watch, args=(process, finished), daemon=True).start()
        try:
            while not self.closing.is_set() and not self.must_restart:
                with self.condition:
                    if not self.chunks:
                        self.condition.wait(1)
                    if not self.chunks:
                        if process.poll() is not None:
                            return
                        continue
                    data = self.chunks.popleft()
                    self.queued -= len(data)
                process.stdin.write(data)
                process.stdin.flush()
        finally:
            self.accepting = False
            finished.set()
            self.live_since = None
            self.kbps = 0
            if not self.closing.is_set():
                self.failures += 1
            try:
                if not self.must_restart or self.queued <= QUEUE_BYTES:
                    process.stdin.close()       # lets it finish the file or say goodbye
                    process.wait(5)
            except (OSError, subprocess.TimeoutExpired):
                pass
            stop_process(process)
            self.ended()

    def ended(self):
        pass

    def _watch(self, process, finished):
        """A write to a stuck ffmpeg blocks forever, so end it from here."""
        while not finished.wait(1):
            if self.must_restart or self.closing.is_set():
                if not finished.wait(8):
                    process.kill()
                return

    def _read_progress(self, process):
        previous = None
        for raw in process.stdout:
            name, _, value = raw.decode(errors="replace").strip().partition("=")
            if name != "total_size" or not value.isdigit():
                continue
            now, size = time.monotonic(), int(value)
            if size and process.poll() is None and self.accepting:
                if previous and size > previous[1]:
                    if not self.live_since:
                        self.live_since = time.time()
                        self.error = None
                        self.failures = 0
                        log.info("%s: running", self.label)
                    self.kbps = round((size - previous[1]) * 8 / 1000 / max(now - previous[0], 0.1))
                previous = (now, size)


class Destination(Consumer):
    def __init__(self, name, url):
        super().__init__(f"destination {name}")
        self.url = url

    def arguments(self):
        return ["-flvflags", "no_duration_filesize", *tls_arguments(self.url),
                "-f", "flv", self.url]


class Recorder(Consumer):
    """Writes fragmented MP4, which stays playable if the power goes out."""

    def __init__(self, folder, channel="program"):
        super().__init__(f"recording {channel}")
        self.folder = folder
        self.channel = channel
        self.path = None

    def arguments(self):
        name = self.channel + time.strftime("-%Y%m%d-%H%M%S")
        self.path = self.folder / f"{name}.mp4"
        number = 2
        while self.path.exists():
            self.path = self.folder / f"{name}-{number}.mp4"
            number += 1
        return ["-bsf:a", "aac_adtstoasc",
                "-movflags", "+frag_keyframe+empty_moov+default_base_moof", "-f", "mp4", self.path]

    def ended(self):
        if self.path and self.path.exists() and self.path.stat().st_size < 2000:
            self.path.unlink()      # only a header: no picture ever arrived
        self.path = None
