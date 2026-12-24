//! The mixer. The same code runs while playing and while exporting, so what is exported is what was heard.
//! Nothing here allocates or waits once it was made, because the sound card does not wait either.

use crate::model::{BANDS, Master, Strip};

pub const BLOCK: usize = 256; // the longest piece that is worked on at once
pub type Stereo = [[f32; BLOCK]; 2];
pub const QUIET: Stereo = [[0.0; BLOCK]; 2];

pub fn amplitude(decibels: f32) -> f32 {
    if decibels <= -60.0 { 0.0 } else { 10f32.powf(decibels / 20.0) }
}

fn decibels(amplitude: f32) -> f32 {
    20.0 * amplitude.max(1e-6).log10()
}

/// How much of the way is made in one sample, for something that takes so many seconds.
fn pace(seconds: f32, rate: f32) -> f32 {
    1.0 - (-1.0 / (seconds * rate)).exp()
}

/// The sum of the products, eight at a time, which the processor does at once.
pub fn product(first: &[f32], second: &[f32]) -> f32 {
    let mut sums = [0.0; 8];
    let (a, b) = (first.chunks_exact(8), second.chunks_exact(8));
    let rest: f32 = a.remainder().iter().zip(b.remainder()).map(|(x, y)| x * y).sum();
    for (a, b) in a.zip(b) {
        for lane in 0..8 {
            sums[lane] += a[lane] * b[lane];
        }
    }
    sums.iter().sum::<f32>() + rest
}

const PHASES: usize = 512;

/// Finds what lies between two samples, by those around the place: so many before it and as many after it.
pub struct Between {
    pub side: usize,
    table: Vec<f32>,
}

impl Between {
    /// edge: how much of the sound is kept. 1 is everything up to half of the sample rate.
    pub fn new(side: usize, edge: f64) -> Self {
        let mut table = Vec::with_capacity((PHASES + 1) * side * 2);
        for phase in 0..=PHASES {
            for tap in 0..side * 2 {
                let x = tap as f64 - (side as f64 - 1.0) - phase as f64 / PHASES as f64;
                let sinc = if x.abs() < 1e-9 { edge } else { (std::f64::consts::PI * x * edge).sin() / (std::f64::consts::PI * x) };
                let part = (x / side as f64).clamp(-1.0, 1.0);
                let window = 0.42 + 0.5 * (std::f64::consts::PI * part).cos() + 0.08 * (std::f64::consts::TAU * part).cos();
                table.push((sinc * window) as f32);
            }
        }
        Between { side, table }
    }

    /// What every sample around has to be multiplied with. part: how far the place is from the last sample before it.
    pub fn weights(&self, part: f64, weights: &mut [f32]) {
        let (length, place) = (self.side * 2, part * PHASES as f64);
        let (phase, blend) = ((place as usize).min(PHASES - 1), place.fract() as f32);
        let (one, two) = (&self.table[phase * length..][..length], &self.table[(phase + 1) * length..][..length]);
        for ((weight, a), b) in weights.iter_mut().zip(one).zip(two) {
            *weight = a + (b - a) * blend;
        }
    }
}

// ---------------------------------------------------------------- filters

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    LowShelf,
    Peak,
    HighShelf,
    HighPass,
}

/// One filter of the Audio EQ Cookbook, in double precision: at 96 kHz the low ones need it.
#[derive(Clone, Copy)]
struct Filter {
    factors: [f64; 5],
    memory: [[f64; 2]; 2],
    flat: bool,
}

impl Filter {
    const FLAT: Filter = Filter { factors: [1.0, 0.0, 0.0, 0.0, 0.0], memory: [[0.0; 2]; 2], flat: true };

    fn set(&mut self, shape: Shape, hertz: f32, width: f64, gain: f32, rate: f32) {
        self.flat = shape != Shape::HighPass && gain.abs() < 0.01;
        if self.flat {
            self.factors = Filter::FLAT.factors;
            return;
        }
        let turn = std::f64::consts::TAU * (hertz.min(rate * 0.45) as f64) / rate as f64;
        let (sine, cosine) = turn.sin_cos();
        let (a, alpha) = (10f64.powf(gain as f64 / 40.0), sine / (2.0 * width));
        let edge = 2.0 * a.sqrt() * alpha;
        let (b0, b1, b2, a0, a1, a2) = match shape {
            Shape::Peak => (1.0 + alpha * a, -2.0 * cosine, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * cosine, 1.0 - alpha / a),
            Shape::HighPass => ((1.0 + cosine) / 2.0, -1.0 - cosine, (1.0 + cosine) / 2.0, 1.0 + alpha, -2.0 * cosine, 1.0 - alpha),
            Shape::LowShelf => (
                a * ((a + 1.0) - (a - 1.0) * cosine + edge),
                2.0 * a * ((a - 1.0) - (a + 1.0) * cosine),
                a * ((a + 1.0) - (a - 1.0) * cosine - edge),
                (a + 1.0) + (a - 1.0) * cosine + edge,
                -2.0 * ((a - 1.0) + (a + 1.0) * cosine),
                (a + 1.0) + (a - 1.0) * cosine - edge,
            ),
            Shape::HighShelf => (
                a * ((a + 1.0) + (a - 1.0) * cosine + edge),
                -2.0 * a * ((a - 1.0) + (a + 1.0) * cosine),
                a * ((a + 1.0) + (a - 1.0) * cosine - edge),
                (a + 1.0) - (a - 1.0) * cosine + edge,
                2.0 * ((a - 1.0) - (a + 1.0) * cosine),
                (a + 1.0) - (a - 1.0) * cosine - edge,
            ),
        };
        self.factors = [b0 / a0, b1 / a0, b2 / a0, a1 / a0, a2 / a0];
    }

    fn run(&mut self, side: usize, samples: &mut [f32]) {
        if self.flat {
            self.memory[side] = [0.0; 2];
            return;
        }
        let ([b0, b1, b2, a1, a2], [mut first, mut second]) = (self.factors, self.memory[side]);
        for sample in samples {
            let x = *sample as f64;
            let y = b0 * x + first;
            first = b1 * x - a1 * y + second;
            second = b2 * x - a2 * y;
            *sample = y as f32;
        }
        // Numbers too small to hear would make the processor slow.
        self.memory[side] = [first, second].map(|value| if value.abs() < 1e-20 { 0.0 } else { value });
    }
}

struct Equalizer([Filter; 5]);

impl Equalizer {
    fn set(&mut self, tones: &[f32; 5], rate: f32) {
        for (index, filter) in self.0.iter_mut().enumerate() {
            let shape = [Shape::LowShelf, Shape::Peak, Shape::Peak, Shape::Peak, Shape::HighShelf][index];
            filter.set(shape, BANDS[index], if shape == Shape::Peak { 0.9 } else { std::f64::consts::FRAC_1_SQRT_2 }, tones[index], rate);
        }
    }

    fn run(&mut self, block: &mut Stereo, frames: usize) {
        for filter in &mut self.0 {
            for side in 0..2 {
                filter.run(side, &mut block[side][..frames]);
            }
        }
    }
}

/// Turns down what is louder than the threshold, and brings the whole back up by about half of that.
struct Compressor {
    level: f32,
    reduction: f32,
}

impl Compressor {
    fn run(&mut self, block: &mut Stereo, frames: usize, amount: f32, rate: f32) {
        self.reduction = 0.0;
        if amount <= 0.0 {
            self.level = 0.0;
            return;
        }
        let (threshold, ratio, attack, release) = (-8.0 - 26.0 * amount, 1.5 + 3.5 * amount, pace(0.006, rate), pace(0.14, rate));
        let back = -threshold * (1.0 - 1.0 / ratio) * 0.45;
        for index in 0..frames {
            let over = decibels(block[0][index].abs().max(block[1][index].abs())) - threshold;
            // A soft bend of 6 decibels around the threshold.
            let wanted = if over <= -3.0 { 0.0 } else if over < 3.0 { (over + 3.0) * (over + 3.0) / 12.0 } else { over } * (1.0 - 1.0 / ratio);
            self.level += (wanted - self.level) * if wanted > self.level { attack } else { release };
            let gain = 10f32.powf((back - self.level) / 20.0);
            block[0][index] *= gain;
            block[1][index] *= gain;
        }
        self.reduction = self.level;
    }
}

/// Closes between phrases, so that breathing and headphones are not heard.
struct Gate {
    level: f32,
    open: f32,
    hold: f32,
}

impl Gate {
    fn run(&mut self, block: &mut Stereo, frames: usize, threshold: f32, rate: f32) {
        if threshold <= -79.5 {
            self.open = 1.0;
            return;
        }
        let (loud, fall, opening, closing) = (10f32.powf(threshold / 20.0), pace(0.02, rate), pace(0.002, rate), pace(0.09, rate));
        for index in 0..frames {
            let now = block[0][index].abs().max(block[1][index].abs());
            self.level = if now > self.level { now } else { self.level + (now - self.level) * fall };
            // It opens at the threshold and closes 4 decibels below it, so it does not flutter.
            if self.level > loud {
                self.hold = 0.12 * rate;
            } else if self.level < loud * 0.63 {
                self.hold = (self.hold - 1.0).max(0.0);
            }
            let wanted = if self.hold > 0.0 { 1.0 } else { 0.0 };
            self.open += (wanted - self.open) * if wanted > self.open { opening } else { closing };
            block[0][index] *= self.open;
            block[1][index] *= self.open;
        }
    }
}

/// Turns down only the sharp part of an S: what is above about 5.5 kHz.
struct Esser {
    low: [[f32; 2]; 2],
    level: f32,
    whole: f32,
    down: f32,
}

impl Esser {
    fn run(&mut self, block: &mut Stereo, frames: usize, amount: f32, rate: f32) {
        if amount <= 0.0 {
            *self = Esser { low: [[0.0; 2]; 2], level: 0.0, whole: 0.0, down: 0.0 };
            return;
        }
        let (edge, follow, release) = (pace(1.0 / (std::f32::consts::TAU * 5500.0), rate), pace(0.002, rate), pace(0.04, rate));
        for index in 0..frames {
            let mut sharp = [0.0; 2];
            for side in 0..2 {
                let low = &mut self.low[side];
                low[0] += (block[side][index] - low[0]) * edge;
                low[1] += (low[0] - low[1]) * edge;
                sharp[side] = block[side][index] - low[1];
            }
            self.level += (sharp[0].abs().max(sharp[1].abs()) - self.level) * follow;
            self.whole += (block[0][index].abs().max(block[1][index].abs()) - self.whole) * follow;
            // An S is mostly sharp; a vowel is not, however loud it is.
            let share = self.level / (self.whole + 1e-5);
            let wanted = ((share - 0.45) * 2.5).clamp(0.0, 1.0) * amount * 0.85;
            self.down += (wanted - self.down) * if wanted > self.down { follow } else { release };
            for side in 0..2 {
                block[side][index] -= sharp[side] * self.down;
            }
        }
    }
}

// ---------------------------------------------------------------- one track

/// A gain that glides across a block, so that a fader never clicks.
#[derive(Clone, Copy)]
struct Glide(f32);

impl Glide {
    fn run(&mut self, target: f32, frames: usize) -> impl Fn(usize) -> f32 + use<> {
        let (start, slope) = (self.0, (target - self.0) / frames as f32);
        self.0 = target;
        move |index| start + slope * (index + 1) as f32
    }
}

/// How loud a track is in one mix, where it stands there, and how much of it goes to the reverb and the delay.
struct Fader {
    sides: [Glide; 2],
    room: Glide,
    echo: Glide,
}

impl Fader {
    fn new(volume: f32, pan: f32) -> Self {
        Fader { sides: Fader::sides(volume, pan).map(Glide), room: Glide(0.0), echo: Glide(0.0) }
    }

    /// In the middle both sides are as loud as the recording.
    fn sides(volume: f32, pan: f32) -> [f32; 2] {
        let turn = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
        [turn.cos(), turn.sin()].map(|side| volume * (side * std::f32::consts::SQRT_2).min(1.0))
    }

    /// Adds the track to the mix. Gives back its peak and its mean square there.
    fn run(&mut self, block: &Stereo, frames: usize, volume: f32, settings: &Strip, mix: &mut Stereo, space: &mut Space) -> (f32, f32) {
        let targets = Fader::sides(volume, settings.pan);
        let (wet_room, wet_echo) = if settings.bypass { (0.0, 0.0) } else { (settings.room, settings.echo) };
        let (to_room, to_echo) = (self.room.run(wet_room, frames), self.echo.run(wet_echo, frames));
        let (mut peak, mut square) = (0f32, 0f32);
        for side in 0..2 {
            let gain = self.sides[side].run(targets[side], frames);
            for index in 0..frames {
                let sample = block[side][index] * gain(index);
                peak = peak.max(sample.abs());
                square += sample * sample;
                mix[side][index] += sample;
                space.room[side][index] += sample * to_room(index);
                space.repeat[side][index] += sample * to_echo(index);
            }
        }
        (peak, square / (2 * frames) as f32)
    }
}

pub struct Channel {
    pub settings: Strip,
    rate: f32,
    gate: Gate,
    cut: Filter,
    equalizer: Equalizer,
    esser: Esser,
    compressor: Compressor,
    fader: Fader,
    pub peak: f32,
    pub square: f32,
}

impl Channel {
    pub fn new(settings: Strip, rate: f32) -> Self {
        let mut channel = Channel {
            settings,
            rate,
            gate: Gate { level: 0.0, open: 1.0, hold: 0.0 },
            cut: Filter::FLAT,
            equalizer: Equalizer([Filter::FLAT; 5]),
            esser: Esser { low: [[0.0; 2]; 2], level: 0.0, whole: 0.0, down: 0.0 },
            compressor: Compressor { level: 0.0, reduction: 0.0 },
            fader: Fader::new(amplitude(settings.volume), settings.pan),
            peak: 0.0,
            square: 0.0,
        };
        channel.set(settings);
        channel
    }

    pub fn set(&mut self, settings: Strip) {
        self.settings = settings;
        if settings.cut {
            self.cut.set(Shape::HighPass, 90.0, std::f64::consts::FRAC_1_SQRT_2, 0.0, self.rate);
        } else {
            self.cut = Filter::FLAT;
        }
        self.equalizer.set(&settings.tones, self.rate);
    }

    /// Treats the sound, which stays in the block. The fader comes later, because plug-ins may lie between them.
    fn treat(&mut self, block: &mut Stereo, frames: usize) {
        let settings = self.settings;
        if !settings.bypass {
            self.gate.run(block, frames, settings.gate, self.rate);
            for side in 0..2 {
                self.cut.run(side, &mut block[side][..frames]);
            }
            self.equalizer.run(block, frames);
            self.esser.run(block, frames, settings.ess, self.rate);
            self.compressor.run(block, frames, settings.press, self.rate);
        }
    }

    fn add(&mut self, block: &Stereo, frames: usize, silent: bool, mix: &mut Stereo, space: &mut Space) {
        let settings = self.settings;
        let volume = if silent { 0.0 } else { amplitude(settings.volume) };
        (self.peak, self.square) = self.fader.run(block, frames, volume, &settings, mix, space);
    }
}

// ---------------------------------------------------------------- what the tracks share

/// Eight delay lines that feed each other through a rotation that loses nothing but what is taken on purpose.
struct Reverb {
    lines: [Vec<f32>; 8],
    at: [usize; 8],
    dull: [f32; 8],
    keep: [f32; 8],
    early: Vec<f32>,
    place: usize,
    rate: f32,
}

impl Reverb {
    fn new(rate: f32) -> Self {
        // Lengths without a common divisor, so that their repeats do not fall together.
        let lines = [1423, 1621, 1847, 2053, 2269, 2503, 2749, 3001].map(|length| vec![0.0; (length as f32 * rate / 48000.0) as usize]);
        Reverb { lines, at: [0; 8], dull: [0.0; 8], keep: [0.0; 8], early: vec![0.0; (rate * 0.018) as usize], place: 0, rate }
    }

    fn set(&mut self, seconds: f32) {
        for (keep, line) in self.keep.iter_mut().zip(&self.lines) {
            *keep = 10f32.powf(-3.0 * line.len() as f32 / (seconds * self.rate));
        }
    }

    fn run(&mut self, send: &Stereo, mix: &mut Stereo, frames: usize) {
        let edge = pace(1.0 / (std::f32::consts::TAU * 5200.0), self.rate);
        for index in 0..frames {
            // Two sides in one line before the room begins to answer: the middle now, the difference straight in.
            let middle = (send[0][index] + send[1][index]) * 0.5;
            let apart = (send[0][index] - send[1][index]) * 0.5;
            let late = std::mem::replace(&mut self.early[self.place], middle);
            self.place = (self.place + 1) % self.early.len();
            let mut out = [0f32; 8];
            for line in 0..8 {
                self.dull[line] += (self.lines[line][self.at[line]] * self.keep[line] - self.dull[line]) * edge;
                out[line] = self.dull[line];
            }
            mix[0][index] += (out[0] - out[2] + out[4] - out[6]) * 0.42;
            mix[1][index] += (out[1] - out[3] + out[5] - out[7]) * 0.42;
            let sum = out.iter().sum::<f32>() * 0.25;
            for line in 0..8 {
                let into = if line % 2 == 0 { late + apart } else { late - apart };
                self.lines[line][self.at[line]] = into * 0.5 + out[line] - sum + 1e-20;
                self.at[line] = (self.at[line] + 1) % self.lines[line].len();
            }
        }
    }
}

/// Repeats that change sides, and lose some brightness every time.
struct Echo {
    line: [Vec<f32>; 2],
    at: usize,
    length: usize,
    dull: [f32; 2],
    back: f32,
    rate: f32,
}

impl Echo {
    fn new(rate: f32) -> Self {
        Echo { line: [0, 1].map(|_| vec![0.0; (rate * 4.0) as usize + 1]), at: 0, length: 1, dull: [0.0; 2], back: 0.0, rate }
    }

    fn run(&mut self, send: &Stereo, mix: &mut Stereo, frames: usize) {
        let (edge, whole) = (pace(1.0 / (std::f32::consts::TAU * 3800.0), self.rate), self.line[0].len());
        for index in 0..frames {
            let from = (self.at + whole - self.length) % whole;
            let out = [self.line[0][from], self.line[1][from]];
            for side in 0..2 {
                self.dull[side] += (out[side] - self.dull[side]) * edge;
                mix[side][index] += out[side] * 0.8;
            }
            for side in 0..2 {
                self.line[side][self.at] = send[side][index] + self.dull[1 - side] * self.back + 1e-20;
            }
            self.at = (self.at + 1) % whole;
        }
    }
}

/// The reverb and the delay of a mix, and what its tracks send there.
struct Space {
    reverb: Reverb,
    echo: Echo,
    room: Stereo,
    repeat: Stereo,
}

impl Space {
    fn new(rate: f32) -> Self {
        Space { reverb: Reverb::new(rate), echo: Echo::new(rate), room: QUIET, repeat: QUIET }
    }

    fn set(&mut self, master: &Master, tempo: f64) {
        self.reverb.set(master.room_seconds);
        self.echo.back = master.echo_back;
        self.echo.length = ((60.0 / tempo) as f32 * master.echo_beats * self.echo.rate).clamp(1.0, self.echo.rate * 4.0) as usize;
    }

    fn begin(&mut self) {
        (self.room, self.repeat) = (QUIET, QUIET);
    }

    fn run(&mut self, mix: &mut Stereo, frames: usize) {
        self.reverb.run(&self.room, mix, frames);
        self.echo.run(&self.repeat, mix, frames);
    }
}

/// Looks two milliseconds ahead, so that nothing gets past the ceiling and nothing is cut off.
struct Limiter {
    line: [Vec<f32>; 2],
    gains: Vec<f32>,
    at: usize,
    now: f32,
    hold: f32,
    reduction: f32,
}

impl Limiter {
    fn new(rate: f32) -> Self {
        let length = (rate * 0.002) as usize;
        Limiter { line: [0, 1].map(|_| vec![0.0; length]), gains: vec![1.0; length], at: 0, now: 1.0, hold: 1.0, reduction: 0.0 }
    }

    fn run(&mut self, block: &mut Stereo, frames: usize, ceiling: f32, rate: f32) {
        let (length, release) = (self.gains.len(), pace(0.08, rate));
        let mut lowest = 1f32;
        for index in 0..frames {
            let loud = block[0][index].abs().max(block[1][index].abs());
            self.gains[self.at] = if loud > ceiling { ceiling / loud } else { 1.0 };
            let wanted = self.gains.iter().copied().fold(1.0, f32::min);
            self.hold = if wanted < self.hold { wanted } else { self.hold + (wanted - self.hold) * release };
            // It gets there in a straight line before the loud sample comes out.
            let step = 1.0 / length as f32;
            self.now = if self.hold < self.now { (self.now - step).max(self.hold) } else { self.hold };
            self.at = (self.at + 1) % length;
            for side in 0..2 {
                let out = std::mem::replace(&mut self.line[side][(self.at + length - 1) % length], block[side][index]);
                block[side][index] = (out * self.now).clamp(-ceiling, ceiling);
            }
            lowest = lowest.min(self.now);
        }
        self.reduction = -decibels(lowest);
    }
}

/// Holds a sound back by so many frames.
pub struct Delay {
    line: [Vec<f32>; 2],
    at: usize,
}

impl Delay {
    pub fn new(frames: usize) -> Self {
        Delay { line: [0, 1].map(|_| vec![0.0; frames]), at: 0 }
    }

    pub fn frames(&self) -> usize {
        self.line[0].len()
    }

    pub fn run<const N: usize>(&mut self, block: &mut [[f32; N]; 2], frames: usize) {
        let length = self.frames();
        if length == 0 {
            return;
        }
        for (line, block) in self.line.iter_mut().zip(block.iter_mut()) {
            for (index, sample) in block[..frames].iter_mut().enumerate() {
                std::mem::swap(&mut line[(self.at + index) % length], sample);
            }
        }
        self.at = (self.at + frames) % length;
    }
}

// ---------------------------------------------------------------- the whole mix

pub struct Mixer {
    pub channels: Vec<Channel>,
    pub rate: f32,
    master: Master,
    tempo: f64,
    equalizer: Equalizer,
    compressor: Compressor,
    space: Space,
    limiter: Limiter,
    volume: Glide,
    pub peaks: [f32; 2],
    pub square: f32,
}

impl Mixer {
    pub fn new(rate: u32, strips: &[Strip], master: Master, tempo: f64) -> Self {
        let rate = rate as f32;
        let mut mixer = Mixer {
            channels: strips.iter().map(|strip| Channel::new(*strip, rate)).collect(),
            rate,
            master,
            tempo,
            equalizer: Equalizer([Filter::FLAT; 5]),
            compressor: Compressor { level: 0.0, reduction: 0.0 },
            space: Space::new(rate),
            limiter: Limiter::new(rate),
            volume: Glide(amplitude(master.volume)),
            peaks: [0.0; 2],
            square: 0.0,
        };
        mixer.set_master(master, tempo);
        mixer
    }

    pub fn set_master(&mut self, master: Master, tempo: f64) {
        (self.master, self.tempo) = (master, tempo);
        self.equalizer.set(&master.tones, self.rate);
        self.space.set(&master, tempo);
    }

    pub fn settings(&self) -> (Master, f64) {
        (self.master, self.tempo)
    }

    /// How many samples the mix comes out late.
    pub fn delay(&self) -> usize {
        if self.master.limit { self.limiter.gains.len() } else { 0 }
    }

    /// Clears the mix. Then every track is treated and added, and gather and finish make the result.
    pub fn begin(&mut self, mix: &mut Stereo) {
        *mix = QUIET;
        self.space.begin();
    }

    pub fn treat(&mut self, track: usize, block: &mut Stereo, frames: usize) {
        self.channels[track].treat(block, frames);
    }

    /// block: the track after its treatment.
    pub fn add(&mut self, track: usize, block: &Stereo, frames: usize, mix: &mut Stereo) {
        let soloed = self.channels.iter().any(|channel| channel.settings.solo);
        let channel = &mut self.channels[track];
        let silent = channel.settings.muted || soloed && !channel.settings.solo;
        channel.add(block, frames, silent, mix, &mut self.space);
    }

    /// When every track is there: the room, and the treatment of the whole mix.
    pub fn gather(&mut self, mix: &mut Stereo, frames: usize) {
        self.space.run(mix, frames);
        self.equalizer.run(mix, frames);
        self.compressor.run(mix, frames, self.master.press, self.rate);
    }

    /// Its volume, and the limiter as the very last.
    pub fn finish(&mut self, mix: &mut Stereo, frames: usize) {
        let gain = self.volume.run(amplitude(self.master.volume), frames);
        for side in mix.iter_mut() {
            for (index, sample) in side[..frames].iter_mut().enumerate() {
                *sample *= gain(index);
            }
        }
        if self.master.limit {
            self.limiter.run(mix, frames, 10f32.powf(self.master.ceiling / 20.0), self.rate);
        }
        let mut square = 0.0;
        for side in 0..2 {
            self.peaks[side] = mix[side][..frames].iter().fold(0.0, |peak, sample| peak.max(sample.abs()));
            square += mix[side][..frames].iter().map(|sample| sample * sample).sum::<f32>();
        }
        self.square = square / (2 * frames) as f32;
    }

    pub fn reduction(&self) -> f32 {
        self.limiter.reduction.max(self.compressor.reduction)
    }
}

/// What a singer hears whose headphones have outputs of their own: the same tracks with the same treatment, each as
/// loud as the singer likes. Mute and solo at the desk do not reach it, so the desk can listen to one track alone
/// while the singer goes on singing.
pub struct Cue {
    pub levels: Vec<Option<f32>>, // decibels. None: as loud as in the mix
    faders: Vec<Fader>,
    space: Space,
    limiter: Limiter,
    volume: Glide,
    master: Master,
    rate: f32,
    pub peaks: [f32; 2],
}

impl Cue {
    pub fn new(rate: u32, levels: Vec<Option<f32>>, strips: &[Strip], master: Master, tempo: f64) -> Self {
        let rate = rate as f32;
        let faders = levels.iter().zip(strips).map(|(level, strip)| Fader::new(amplitude(level.unwrap_or(strip.volume)), strip.pan)).collect();
        let mut cue = Cue { levels, faders, space: Space::new(rate), limiter: Limiter::new(rate), volume: Glide(0.0), master, rate, peaks: [0.0; 2] };
        cue.set_master(master, tempo);
        cue
    }

    pub fn set_master(&mut self, master: Master, tempo: f64) {
        self.master = master;
        self.space.set(&master, tempo);
    }

    pub fn begin(&mut self, mix: &mut Stereo) {
        *mix = QUIET;
        self.space.begin();
    }

    /// block: the track as its channel in the mixer left it.
    pub fn add(&mut self, track: usize, block: &Stereo, frames: usize, settings: &Strip, mix: &mut Stereo) {
        if let (Some(level), Some(fader)) = (self.levels.get(track), self.faders.get_mut(track)) {
            fader.run(block, frames, amplitude(level.unwrap_or(settings.volume)), settings, mix, &mut self.space);
        }
    }

    /// It comes out as late as the mix does: a singer who hears this one is recorded in the same place.
    pub fn finish(&mut self, mix: &mut Stereo, frames: usize, volume: f32) {
        self.space.run(mix, frames);
        let gain = self.volume.run(amplitude(volume), frames);
        for (side, peak) in mix.iter_mut().zip(&mut self.peaks) {
            side[..frames].iter_mut().enumerate().for_each(|(index, sample)| *sample *= gain(index));
            *peak = side[..frames].iter().fold(0.0, |peak, sample| peak.max(sample.abs()));
        }
        if self.master.limit {
            self.limiter.run(mix, frames, 10f32.powf(self.master.ceiling / 20.0), self.rate);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48000;

    /// Runs a sound through a mixer with one track, and gives back both sides.
    fn through(strip: Strip, master: Master, seconds: f32, sound: impl Fn(usize) -> f32) -> [Vec<f32>; 2] {
        let mut mixer = Mixer::new(RATE, &[strip], master, 120.0);
        let (mut result, mut at) = ([vec![], vec![]], 0);
        while at < (seconds * RATE as f32) as usize {
            let (mut block, mut mix) = (QUIET, QUIET);
            for index in 0..BLOCK {
                block[0][index] = sound(at + index);
                block[1][index] = sound(at + index);
            }
            mixer.begin(&mut mix);
            mixer.treat(0, &mut block, BLOCK);
            mixer.add(0, &block, BLOCK, &mut mix);
            mixer.gather(&mut mix, BLOCK);
            mixer.finish(&mut mix, BLOCK);
            for side in 0..2 {
                result[side].extend_from_slice(&mix[side]);
            }
            at += BLOCK;
        }
        result
    }

    fn sine(hertz: f32, level: f32) -> impl Fn(usize) -> f32 {
        move |index| (index as f64 * hertz as f64 * std::f64::consts::TAU / RATE as f64).sin() as f32 * level
    }

    fn loudness(samples: &[f32]) -> f32 {
        let last = &samples[samples.len() / 2..];
        10.0 * (2.0 * last.iter().map(|sample| sample * sample).sum::<f32>() / last.len() as f32).log10()
    }

    fn plain() -> Master {
        Master { limit: false, ..Master::default() }
    }

    #[test]
    fn an_untouched_track_is_not_changed_at_all() {
        let sound = sine(440.0, 0.5);
        let result = through(Strip::default(), plain(), 0.5, &sound);
        for side in &result {
            for (index, sample) in side.iter().enumerate() {
                assert!((sample - sound(index)).abs() < 1e-6, "{index}");
            }
        }
    }

    #[test]
    fn every_band_does_what_it_says() {
        for (band, hertz) in [(0, 40.0), (1, 300.0), (2, 1000.0), (3, 3500.0), (4, 16000.0)] {
            for gain in [-9.0, 9.0] {
                let mut strip = Strip::default();
                strip.tones[band] = gain;
                let change = loudness(&through(strip, plain(), 1.0, sine(hertz, 0.1))[0]) + 20.0;
                assert!((change - gain).abs() < 1.0, "band {band} at {hertz}: {change}");
            }
        }
        let cut = Strip { cut: true, ..Strip::default() };
        assert!(loudness(&through(cut, plain(), 1.0, sine(40.0, 0.1))[0]) < -32.0);
        assert!((loudness(&through(cut, plain(), 1.0, sine(800.0, 0.1))[0]) + 20.0).abs() < 0.3);
    }

    #[test]
    fn volume_pan_mute_and_solo() {
        let left = through(Strip { pan: -1.0, volume: -6.0, ..Strip::default() }, plain(), 0.5, sine(440.0, 0.5));
        assert!((loudness(&left[0]) + 12.04).abs() < 0.1 && loudness(&left[1]) < -80.0);
        assert!(through(Strip { muted: true, ..Strip::default() }, plain(), 0.5, sine(440.0, 0.5))[0].iter().skip(BLOCK).all(|sample| sample.abs() < 1e-9));
        let mut mixer = Mixer::new(RATE, &[Strip::default(), Strip { solo: true, ..Strip::default() }], plain(), 120.0);
        for _ in 0..3 {
            let mut mix = QUIET;
            mixer.begin(&mut mix);
            mixer.add(0, &[[0.5; BLOCK]; 2], BLOCK, &mut mix);
            mixer.add(1, &[[0.1; BLOCK]; 2], BLOCK, &mut mix);
            mixer.gather(&mut mix, BLOCK);
            mixer.finish(&mut mix, BLOCK);
            if mixer.channels[0].peak == 0.0 {
                assert!((mix[0][BLOCK - 1] - 0.1).abs() < 1e-6);
            }
        }
        assert_eq!(mixer.channels[0].peak, 0.0);
    }

    #[test]
    fn the_singer_hears_every_track_as_loud_as_it_was_set() {
        let strips = [Strip { muted: true, volume: -6.0, ..Strip::default() }, Strip { solo: true, ..Strip::default() }, Strip { pan: 1.0, ..Strip::default() }];
        let (mut mixer, mut cue) = (Mixer::new(RATE, &strips, plain(), 120.0), Cue::new(RATE, vec![None, Some(-20.0), Some(-60.0)], &strips, plain(), 120.0));
        let mut heard = QUIET;
        for _ in 0..20 {
            let mut mix = QUIET;
            mixer.begin(&mut mix);
            cue.begin(&mut heard);
            for (track, strip) in strips.iter().enumerate() {
                let mut block = [[0.5; BLOCK]; 2];
                mixer.treat(track, &mut block, BLOCK);
                mixer.add(track, &block, BLOCK, &mut mix);
                cue.add(track, &block, BLOCK, strip, &mut heard);
            }
            mixer.finish(&mut mix, BLOCK);
            cue.finish(&mut heard, BLOCK, -6.0);
            assert!((mix[0][BLOCK - 1] - 0.5).abs() < 0.5); // the desk hears only the second one
        }
        // The first as in the mix although it is muted there, the second as it was set, the third not at all.
        let expected = 0.5 * (amplitude(-6.0) + amplitude(-20.0)) * amplitude(-6.0);
        assert!((heard[0][BLOCK - 1] - expected).abs() < 1e-4, "{} {expected}", heard[0][BLOCK - 1]);
        assert!((cue.peaks[0] - expected).abs() < 1e-3);
    }

    #[test]
    fn nothing_gets_past_the_limiter() {
        let sound = |index: usize| if index % 9000 < 4000 { sine(300.0, 3.0)(index) } else if index % 1777 == 0 { 4.0 } else { sine(1000.0, 0.2)(index) };
        let result = through(Strip::default(), Master::default(), 1.0, sound);
        let peak = result[0].iter().fold(0f32, |peak, sample| peak.max(sample.abs()));
        assert!(peak <= amplitude(-1.0) + 1e-4 && peak > 0.8, "{peak}");
        // What is quiet comes out as it was, only two milliseconds later.
        let quiet = through(Strip::default(), Master::default(), 0.3, sine(500.0, 0.3));
        for index in 96..quiet[0].len() {
            assert!((quiet[0][index] - sine(500.0, 0.3)(index - 96)).abs() < 1e-5, "{index}");
        }
    }

    #[test]
    fn the_compressor_brings_loud_and_quiet_closer() {
        let strip = Strip { press: 0.6, ..Strip::default() };
        let loud = loudness(&through(strip, plain(), 1.0, sine(440.0, 0.9))[0]);
        let quiet = loudness(&through(strip, plain(), 1.0, sine(440.0, 0.05))[0]);
        assert!((loud - quiet) < 16.0 && loud > quiet, "{loud} {quiet}"); // they were 25 decibels apart
    }

    #[test]
    fn the_gate_closes_on_noise_and_opens_on_a_voice() {
        let strip = Strip { gate: -40.0, ..Strip::default() };
        assert!(loudness(&through(strip, plain(), 1.0, sine(440.0, 0.003))[0]) < -70.0);
        assert!((loudness(&through(strip, plain(), 1.0, sine(440.0, 0.3))[0]) + 10.46).abs() < 0.2);
    }

    #[test]
    fn the_de_esser_takes_the_s_and_leaves_the_vowel() {
        let strip = Strip { ess: 1.0, ..Strip::default() };
        assert!(loudness(&through(strip, plain(), 1.0, sine(9000.0, 0.3))[0]) < -14.5);
        assert!((loudness(&through(strip, plain(), 1.0, sine(300.0, 0.3))[0]) + 10.46).abs() < 0.3);
    }

    #[test]
    fn the_reverb_rings_as_long_as_it_should_and_ends() {
        let strip = Strip { room: 1.0, ..Strip::default() };
        let result = through(strip, Master { room_seconds: 1.0, ..plain() }, 3.0, |index| if index < 2400 { sine(500.0, 0.5)(index) } else { 0.0 });
        let level = |from: f32| {
            let start = (from * RATE as f32) as usize;
            10.0 * (result[0][start..start + 4800].iter().map(|sample| sample * sample).sum::<f32>() / 4800.0).log10()
        };
        let fall = level(0.3) - level(0.8);
        assert!((20.0..42.0).contains(&fall), "{fall} decibels in half a second");
        assert!(level(2.8) < -90.0);
    }

    #[test]
    fn the_echo_comes_on_the_beat() {
        let strip = Strip { echo: 1.0, ..Strip::default() };
        let result = through(strip, Master { echo_beats: 0.5, ..plain() }, 1.0, |index| if index == 5000 { 0.5 } else { 0.0 });
        let loudest = (6000..20000).max_by(|a, b| result[0][*a].abs().total_cmp(&result[0][*b].abs())).unwrap();
        assert_eq!(loudest, 5000 + RATE as usize / 4); // half a beat at 120
    }
}
