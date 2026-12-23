"""What is said on air, as text in the picture. The words are recognized on this computer, by
recognizer.py in a process of its own, so no sound is sent anywhere. What it needs, a library and a
model of the language, is downloaded once, when captions are turned on for the first time: always the
same files, which are checked before they are used."""

import collections
import hashlib
import json
import os
import platform
import shutil
import struct
import subprocess
import sys
import threading
import time
import urllib.request
import zipfile
from pathlib import Path

import numpy as np

from . import sound
from .store import Refused, log

LANGUAGES = ("he", "ar", "en")
RATE = 16000            # samples a second that the models want
PIECE = 4800            # samples of the program's sound that are handled together: a tenth of a second
LATE_SECONDS = 6        # when more than this waits, the computer is too slow, and it is left out
LINE_LETTERS, SHOWN_SECONDS = 42, 3

# Each file: its address, SHA-256 and size.
LIBRARY = {
    "x86_64": ("https://files.pythonhosted.org/packages/eb/49/72fc824414b42d3f0729f9b6ed7f43c1c506b085b0f927f6217ebcbe6c02/"
               "sherpa_onnx_core-2.0.4-py3-none-manylinux2014_x86_64.whl", "085a997fd0d12f1b0dcc98c72dfeed8127be31d88399fb28122c524cb4585698", 11797675),
    "aarch64": ("https://files.pythonhosted.org/packages/5a/70/2f2e7e829a55e445dd63ab1833e4fdb7853f22eb35d165dff7175356ffec/"
                "sherpa_onnx_core-2.0.4-py3-none-manylinux2014_aarch64.whl", "a3660eb06de68740740877fc9362ef871f2ea37f9bc4b9daf1b6309f5ede54a0", 14456127),
}
LIBRARY_FILES = ("sherpa_onnx/lib/libonnxruntime.so", "sherpa_onnx/lib/libsherpa-onnx-c-api.so")
HEBREW = "https://huggingface.co/ivrit-ai/zipformer2-66m-streaming-he/resolve/ee769a2a13b887f91572eec349458bfb0fe79e7a/sherpa-onnx/"
MANY = "https://huggingface.co/csukuangfj2/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-1120ms-int8-2026-06-11/resolve/cba1c96ca5ef0e8393b50584ae153a79145dc492/"
MODELS = {
    # By Yakov Kolani and ivrit.ai, CC BY 4.0.
    "hebrew": {"encoder.onnx": (HEBREW + "encoder.int8.onnx", "6c6febcb74a09435315a1d872a6539f6e7fc2c333533f14c74edc0e85c49ffcd", 70478964),
               "decoder.onnx": (HEBREW + "decoder.int8.onnx", "feb03e7c8aa761593a9284a6fa1e91259be3702de75f630062256c1a59c5a906", 1049105),
               "joiner.onnx": (HEBREW + "joiner.int8.onnx", "1d2c6d8e6dabc5eb52de52e95718e9bdfbffbfe7ead3808fb5ffd74e83bd9cae", 771805),
               "tokens.txt": (HEBREW + "tokens.txt", "e4ebb5e72a6aeef47437a55fa2308ebbedb7c51c557de7a89bf965c23ea9af4a", 17086)},
    # By NVIDIA, OpenMDW 1.1.
    "many": {"encoder.onnx": (MANY + "encoder.int8.onnx", "2fff2166acaa535bd969fb223c1f0783d71029f143cb298bc54c2afe85abf772", 657601521),
             "decoder.onnx": (MANY + "decoder.int8.onnx", "19f9c98fc6d0a2c33a65a43b36fdb2e914c26c0aa9764be3aebc502a1e982fb0", 14978075),
             "joiner.onnx": (MANY + "joiner.int8.onnx", "4101c7c679a0bc30483794b27a059e34e79232aa2068d78d51231a22c8b0d7ce", 9504438),
             "tokens.txt": (MANY + "tokens.txt", "729cc103155bafa785f9cd45746cd41cabe97eab7182fc04d594129587958f8a", 131440)},
}
MODEL_OF = {"he": "hebrew", "ar": "many", "en": "many"}


def supported(language):
    return platform.machine() in LIBRARY and (os.cpu_count() or 1) >= (2 if MODEL_OF[language] == "hebrew" else 4)


def _taps():
    """Keeps what a voice needs, below 7 kHz, so two of every three samples can go."""
    middle = np.arange(-24, 25)
    taps = np.sinc(2 * 7000 / sound.RATE * middle) * np.hamming(len(middle))
    return (taps / taps.sum()).astype(np.float32)


class Voice:
    """The program's sound as the models want it."""

    TAPS = _taps()

    def __init__(self):
        self.rest = np.zeros((0, 2), np.int16)
        self.tail = np.zeros(len(self.TAPS) - 1, np.float32)

    def feed(self, samples):
        """samples: 16-bit stereo. Returns pieces of 1600 samples."""
        self.rest = np.concatenate((self.rest, np.frombuffer(samples, np.int16).reshape(-1, 2)))
        found = []
        while len(self.rest) >= PIECE:
            piece, self.rest = self.rest[:PIECE], self.rest[PIECE:]
            whole = np.concatenate((self.tail, piece.astype(np.float32).mean(axis=1) / 32768))
            self.tail = whole[-len(self.tail):]
            found.append(np.convolve(whole, self.TAPS, "valid")[::sound.RATE // RATE])
        return found


def last_lines(text):
    """The end of a sentence that grows, as at most two lines. Words stay in the line where they were."""
    lines = [""]
    for word in text.split():
        if lines[-1] and len(lines[-1]) + 1 + len(word) > LINE_LETTERS:
            lines.append("")
        lines[-1] = f"{lines[-1]} {word}".strip()
    return tuple(line for line in lines[-2:] if line)


class Captions:
    """One for the whole studio, because it takes much of the computer: one channel at a time."""

    def __init__(self, folder, tell):
        """tell: called with an event's code when something goes wrong or is ready."""
        self.folder, self.tell = Path(folder) / "captions", tell
        self.lock = threading.Lock()
        self.owner = None               # the channel that has captions now
        self.language = "he"
        self.voice = Voice()
        self.waiting = collections.deque()      # pieces of sound; a number: forget what was said until here
        self.mark = 0                   # the newest of these numbers
        self.hushed = False             # nothing is heard while the producer hides the program
        self.wake = threading.Event()
        self.shown = ((), 0.0)          # the lines, and until when
        self.process = None
        self.thread = None
        self.loading = None             # bytes that were downloaded until now
        self.problem = None
        self.slow = 0.0                 # when it was too slow
        self.closing = threading.Event()

    # ------------------------------------------------------------ what has to be downloaded

    def _files(self, language):
        """path -> address, checksum and size."""
        address = LIBRARY[platform.machine()]
        return {self.folder / address[0].rpartition("/")[2]: address,
                **{self.folder / f"{MODEL_OF[language]}-{entry[1][:8]}-{name}": entry for name, entry in MODELS[MODEL_OF[language]].items()}}

    def _missing(self, language):
        return {path: entry for path, entry in self._files(language).items() if not path.exists()}

    def status(self, language):
        if not supported(language):
            return {"supported": False, "ready": False, "bytes": 0, "problem": None, "percent": None}
        missing = sum(size for _, _, size in self._missing(language).values())
        whole = sum(size for _, _, size in self._files(language).values())
        return {"supported": True, "ready": not missing, "bytes": missing, "problem": self.problem,
                "percent": None if self.loading is None else min(99, (whole - missing + self.loading) * 100 // whole)}

    def _wanted(self, language):
        return not self.closing.is_set() and self.owner and self.language == language

    def _download(self, language, path, address, checksum, size):
        """Goes on from where the connection was lost."""
        part = path.with_name(path.name + ".part")
        for _ in range(30):
            done = part.stat().st_size if part.exists() else 0
            if done < size:
                try:
                    request = urllib.request.Request(address, headers={"User-Agent": "geeknet-studio", "Range": f"bytes={done}-"})
                    with urllib.request.urlopen(request, timeout=30) as response, open(part, "ab" if response.status == 206 else "wb") as handle:
                        while self._wanted(language) and handle.tell() <= size and (data := response.read(1 << 18)):
                            handle.write(data)
                            self.loading = handle.tell()
                except OSError as error:
                    log.info("captions: %s", type(error).__name__)
                    self.closing.wait(5)
            if not self._wanted(language):
                return False
            if part.exists() and part.stat().st_size >= size:
                with open(part, "rb") as handle:
                    right = hashlib.file_digest(handle, "sha256").hexdigest() == checksum
                if right:
                    part.replace(path)
                    return True
                part.unlink()
        raise OSError("the download did not succeed")

    def _prepare(self, language):
        """Returns the folders of the library and of the model, or None when it was turned off."""
        self.folder.mkdir(mode=0o700, exist_ok=True)
        try:
            missing = self._missing(language)
            for path, entry in missing.items():
                self.loading = 0
                if not self._download(language, path, *entry):
                    return None
        finally:
            self.loading = None
        library, *model = self._files(language)
        # Made anew each time, so a file that was damaged here later does no harm for long.
        work = self.folder / "work"
        shutil.rmtree(work, ignore_errors=True)
        work.mkdir()
        with zipfile.ZipFile(library) as package:
            for name in LIBRARY_FILES:
                (work / name.rpartition("/")[2]).write_bytes(package.read(name))
        for path in model:
            os.link(path, work / path.name.split("-", 2)[2])
        if missing:
            self.tell("captions_ready")
        return work

    # ------------------------------------------------------------ on and off

    def start(self, channel, language):
        """channel: anything that says whose captions these are."""
        if not supported(language):
            raise Refused("captions_unsupported")
        if self.owner not in (None, channel):
            raise Refused("captions_one")
        missing = sum(size for _, _, size in self._missing(language).values())
        if missing and shutil.disk_usage(self.folder.parent).free < missing + 2_000_000_000:
            raise Refused("disk_full")
        self._forget()
        self.language, self.owner, self.problem = language, channel, None
        with self.lock:
            if not self.thread:
                self.thread = threading.Thread(target=self._work, daemon=True)
                self.thread.start()

    def stop(self, channel):
        if self.owner == channel:
            self.owner = None
            self._forget()

    def close(self):
        self.closing.set()
        self.owner = None
        self.wake.set()
        if self.thread:
            self.thread.join(10)

    def _forget(self):
        self.mark += 1
        self.voice, self.shown = Voice(), ((), 0.0)
        self.waiting.clear()
        self.waiting.append(self.mark)
        self.wake.set()

    # ------------------------------------------------------------ the work

    def hear(self, channel, samples, hidden):
        """Called for every picture, so it has to be quick."""
        if channel != self.owner:
            return
        if hidden and not self.hushed:
            self._forget()
        self.hushed = hidden
        if hidden:
            return
        self.waiting.extend(self.voice.feed(samples))
        if len(self.waiting) > LATE_SECONDS * 10:
            self._forget()
            if self.process and self.problem is None:
                self.problem, self.slow = "captions_slow", time.monotonic()
        self.wake.set()

    def lines(self, channel, now):
        lines, until = self.shown
        return lines if channel == self.owner and now < until else ()

    def _read(self, process, mark):
        """What the recognizer writes, in a thread of its own."""
        for line in process.stdout:
            answer = json.loads(line)
            mark = answer.get("mark", mark)
            if answer.get("text") and mark == self.mark and self.process is process:
                self.shown = (last_lines(answer["text"]), time.monotonic() + SHOWN_SECONDS)
                if self.problem == "captions_slow" and time.monotonic() - self.slow > 60:
                    self.problem = None

    def _open(self, language):
        work = self._prepare(language)
        if not work:
            return
        threads = "2" if MODEL_OF[language] == "hebrew" else str(max(2, min(4, (os.cpu_count() or 4) // 2)))
        # Below everything else here, because a broadcast without captions is better than one that jumps.
        process = subprocess.Popen(["nice", "-n", "10", sys.executable, "-B", str(Path(__file__).with_name("recognizer.py")), str(work), str(work), language, threads],
                                   stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env={"PATH": os.environ.get("PATH", "/usr/bin:/bin")})
        if process.stdout.readline().strip() != b"ready":
            process.kill()
            process.wait()
            raise OSError("the recognizer did not start")
        self.waiting.clear()
        self.process = process
        threading.Thread(target=self._read, args=(process, self.mark), daemon=True).start()

    def _end(self):
        process, self.process = self.process, None
        if process:
            process.kill()
            process.wait()
            try:
                process.stdin.close()
            except OSError:
                pass

    def _work(self):
        now = None          # whose captions are being made, and in which language
        try:
            while self.owner and not self.closing.is_set():
                wanted = self.owner, self.language
                try:
                    if now != wanted:
                        self._end()
                        now = None
                        self._open(wanted[1])
                        if not self.process:
                            continue
                        now = wanted
                    if not self.waiting:
                        self.wake.wait(1)
                        self.wake.clear()
                        if self.process.poll() is not None:
                            raise OSError("the recognizer ended")
                        continue
                    piece = self.waiting.popleft()
                    self.process.stdin.write(struct.pack("<i", -piece) if isinstance(piece, int) else struct.pack("<i", len(piece)) + piece.astype("<f4").tobytes())
                    self.process.stdin.flush()
                except (OSError, ValueError, KeyError, zipfile.BadZipFile) as error:
                    log.error("captions: %s", error)
                    self.problem = "captions_failed"
                    self.tell("captions_failed")
                    self._end()
                    now = None
                    for _ in range(60):
                        if self.closing.wait(1) or (self.owner, self.language) != wanted:
                            break
        finally:
            self._end()
            shutil.rmtree(self.folder / "work", ignore_errors=True)
            with self.lock:
                self.thread = None
            if self.owner and not self.closing.is_set():        # turned on again at the last moment
                self.start(self.owner, self.language)
