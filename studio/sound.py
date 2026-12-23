"""Mixing sound. Samples are 48 kHz stereo; float32 in the range -1 to 1 while mixing."""

import threading
from functools import lru_cache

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


# The equalizer: bass and treble from here down and up, voices around the middle, and what "cut" removes
# (wind, traffic, air conditioning).
LOW_HZ, MID_HZ, HIGH_HZ, CUT_HZ = 150, 1500, 5000, 110
FLAT = (0, 0, 0, False)
FILTER_SAMPLES = 2047
TRANSFORM = 4096            # room for the filter and the longest block, 1/25 second


def settings(saved):
    return saved["low"], saved["mid"], saved["high"], saved["cut"]


@lru_cache(maxsize=256)
def _response(low, mid, high, cut):
    """What to multiply a transform of the sound by. The filter answers at once, without delaying the sound."""
    size = TRANSFORM * 4
    hertz = np.fft.rfftfreq(size, 1 / RATE)
    octaves = np.log2(np.maximum(hertz, 1))
    shelf = lambda edge, side: 1 / (1 + 2.0 ** (side * 2 * (octaves - np.log2(edge))))
    gain = low * shelf(LOW_HZ, 1) + high * shelf(HIGH_HZ, -1) + mid * np.exp(-((octaves - np.log2(MID_HZ)) / 1.3) ** 2)
    if cut:
        gain = gain - 10 * np.log10(1 + (CUT_HZ / np.maximum(hertz, 10)) ** 8)
    # The shortest filter with these gains, by folding its cepstrum.
    cepstrum = np.fft.irfft(np.maximum(gain, -80) / 20 * np.log(10))
    cepstrum[1:size // 2] *= 2
    cepstrum[size // 2 + 1:] = 0
    filter_ = np.fft.irfft(np.exp(np.fft.rfft(cepstrum)))[:FILTER_SAMPLES]
    filter_[-512:] *= np.hanning(1024)[512:]
    return np.fft.rfft(filter_, TRANSFORM).astype(np.complex64)[:, None]


class Equalizer:
    def __init__(self):
        self.before = silence(FILTER_SAMPLES - 1)
        self.settings = FLAT

    def run(self, block, settings):
        """settings: decibels of bass, middle and treble, and whether to cut the lowest sounds."""
        previous, self.settings = self.settings, settings
        whole = np.concatenate((self.before, block))
        self.before = whole[-len(self.before):]
        if settings == previous == FLAT:
            return block
        transform = np.fft.rfft(whole, TRANSFORM, axis=0)
        filtered = lambda chosen: np.fft.irfft(transform * _response(*chosen), axis=0)[len(self.before):len(whole)].astype(np.float32)
        result = filtered(settings)
        if settings != previous:
            result += (filtered(previous) - result) * np.linspace(1, 0, len(block), dtype=np.float32)[:, None]
        return result


class Mixer:
    def __init__(self):
        self.equalizers = {}    # source or "program" -> its equalizer
        self.gains = {}         # source -> gain at the end of the previous block
        self.master = 0.0
        self.limit = 1.0
        self.peaks = {}         # source or "program" -> loudest since take_levels()

    def _equalized(self, name, block, settings):
        if settings == FLAT and name not in self.equalizers:
            return block
        return self.equalizers.setdefault(name, Equalizer()).run(block, settings)

    def mix(self, samples, inputs, master, equalizer=FLAT):
        """inputs: source -> (its samples or None, volume, how much of it is on air, 0 to 1, its equalizer).
        Gains glide across the block, so changing them never clicks."""
        total = silence(samples)
        for name, (block, volume, share, settings) in inputs.items():
            target = volume * share
            before = self.gains.get(name, 0.0)
            self.gains[name] = target
            if block is None:
                continue
            block = self._equalized(name, block, settings)
            self._note(name, np.abs(block).max() * volume)
            if before or target:
                total += block * self._glide(before, target, samples)
        self.gains = {name: gain for name, gain in self.gains.items() if name in inputs}
        self.equalizers = {name: item for name, item in self.equalizers.items() if name in inputs or name == "program"}
        total = self._equalized("program", total, equalizer)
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
