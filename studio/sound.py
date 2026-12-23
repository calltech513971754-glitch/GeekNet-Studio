"""Mixing sound. Samples are 48 kHz stereo; float32 in the range -1 to 1 while mixing."""

import threading

import numpy as np

RATE = 48000
CHANNELS = 2
SAMPLE_BYTES = 2 * CHANNELS     # 16-bit
START_SAMPLES = RATE // 10      # collected before playing, to ride out network jitter
MAX_SAMPLES = RATE // 2         # more waiting than this and the sound lags the picture
CEILING = 0.89                  # -1 dB, the loudest the program may get
FLOOR_DB = -60


def silence(samples):
    return np.zeros((samples, CHANNELS), np.float32)


def amplitude(decibels):
    return 0.0 if decibels <= FLOOR_DB else 10 ** (decibels / 20)


def decibels(peak):
    return round(max(FLOOR_DB, 20 * np.log10(max(float(peak), 1e-6))), 1)


class Buffer:
    """Sound waiting to be mixed. One thread writes, another one reads."""

    def __init__(self):
        self.lock = threading.Lock()
        self.clear()

    def clear(self):
        with self.lock:
            self.waiting = silence(0)
            self.playing = False

    def write(self, data):
        samples = np.frombuffer(data, np.int16).reshape(-1, CHANNELS).astype(np.float32) / 32768
        with self.lock:
            self.waiting = np.concatenate((self.waiting, samples))
            if len(self.waiting) > MAX_SAMPLES:
                self.waiting = self.waiting[-START_SAMPLES:]

    def read(self, samples):
        """Exactly this many samples; silence whenever there is not enough."""
        with self.lock:
            if not self.playing and len(self.waiting) >= START_SAMPLES + samples:
                self.playing = True
            if not self.playing:
                return None
            taken, self.waiting = self.waiting[:samples], self.waiting[samples:]
            if len(taken) == samples:
                return taken
            self.playing = False
        return np.concatenate((taken, silence(samples - len(taken))))


class Mixer:
    def __init__(self):
        self.gains = {}         # source -> gain at the end of the previous block
        self.master = 0.0
        self.limit = 1.0
        self.peaks = {}         # source or "program" -> loudest since take_levels()

    def mix(self, samples, inputs, master):
        """inputs: source -> (its samples or None, volume, how much of it is on air, 0 to 1).
        Gains glide across the block, so changing them never clicks."""
        total = silence(samples)
        for name, (block, volume, share) in inputs.items():
            target = volume * share
            before = self.gains.get(name, 0.0)
            self.gains[name] = target
            if block is None:
                continue
            self._note(name, np.abs(block).max() * volume)
            if before or target:
                total += block * self._glide(before, target, samples)
        self.gains = {name: gain for name, gain in self.gains.items() if name in inputs}
        total *= self._glide(self.master, master, samples)
        self.master = master

        peak = np.abs(total).max()
        wanted = min(1.0, CEILING / peak) if peak else 1.0
        # Turn down at once, come back up slowly (about a second).
        limit = min(wanted, self.limit + samples / RATE)
        total *= self._glide(min(self.limit, limit), limit, samples)
        self.limit = limit
        np.clip(total, -CEILING, CEILING, out=total)
        self._note("program", np.abs(total).max())
        return (total * 32767).astype(np.int16).tobytes()

    @staticmethod
    def _glide(start, end, samples):
        if start == end:
            return np.float32(end)
        return np.linspace(start, end, samples, dtype=np.float32)[:, None]

    def _note(self, name, peak):
        self.peaks[name] = max(self.peaks.get(name, 0.0), float(peak))

    def take_levels(self):
        peaks, self.peaks = self.peaks, {}
        return {name: decibels(peak) for name, peak in peaks.items()}
