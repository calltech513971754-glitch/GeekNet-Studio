//! The keys on the screen and the band that plays with them: sounds, scales with quarter tones, rhythms and
//! accompaniment. Every sound is computed here. Nothing is a recording of an instrument, and nothing comes from
//! another maker's keyboard. People can play instruments and drum kits of their own as well: see instruments.rs.
//!
//! It runs in the sound card's own thread, so nothing here allocates or waits after `Band::new`.

use crate::instruments::{Loaded, Sampler};
use serde::{Deserialize, Serialize};
use std::f32::consts::TAU;
use std::sync::Arc;

// ---------------------------------------------------------------- the same noise every time

#[derive(Clone, Copy)]
struct Dice(u32);

impl Dice {
    /// From -1 to 1.
    fn roll(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as i32 as f32 / i32::MAX as f32
    }
}

// ---------------------------------------------------------------- the sounds

/// Plucked strings: a short burst of noise goes around a delay line as long as one wave, and loses its
/// brightness on the way (Karplus and Strong). Each course has a few strings, not quite in tune with each other.
struct Pluck {
    ring: f32,
    dull: f32,
    bright: f32,
    place: f32, // where along the string it is plucked
    strings: &'static [(f32, f32)], // cents, level
    body: &'static [(f32, f32, f32)], // hertz, sharpness, decibels
    pick: f32,
    release: f32,
}

/// Sounds that last as long as the key is held.
struct Held {
    waves: &'static [(Wave, f32, f32)], // cents, level
    breath: f32,
    attack: f32,
    release: f32,
    shake: (f32, f32, f32), // times a second, cents, seconds until it begins
    tone: (f32, f32),       // hertz, sharpness
    body: &'static [(f32, f32, f32)],
}

#[derive(Clone, Copy, PartialEq)]
enum Wave {
    Saw,
    Square,
    Table(usize),
}

/// How strong each harmonic is, from the first.
const TABLES: [&[f32]; 4] = [
    &[1.0, 0.45, 0.2, 0.07, 0.03],                                          // ney
    &[1.0, 0.05, 0.6, 0.06, 0.38, 0.08, 0.2, 0.07, 0.11, 0.05, 0.06],        // clarinet
    &[1.0, 0.75, 0.62, 0.5, 0.42, 0.3, 0.26, 0.2, 0.16, 0.12, 0.09, 0.07],   // reed
    &[1.0, 0.8, 0.55, 0.35, 0.0, 0.2, 0.0, 0.25],                           // organ
];
const TABLE: usize = 1024;

enum Kind {
    Pluck(Pluck),
    Held(Held),
    Piano,
}

pub const SOUNDS: [&str; 14] = ["oud", "kanun", "saz", "bouzouki", "violin", "ney", "clarinet", "accordion", "lead", "organ", "piano", "strings", "guitar", "bass"];
const STRINGS: usize = 11;
const BASS: usize = 13;

static KINDS: [Kind; 14] = [
    Kind::Pluck(Pluck { ring: 1.5, dull: 0.5, bright: 0.32, place: 0.2, strings: &[(-2.5, 1.0), (2.5, 1.0)], body: &[(110.0, 3.0, 5.0), (240.0, 2.0, 4.0), (420.0, 2.0, 3.0)], pick: 0.12, release: 0.07 }),
    Kind::Pluck(Pluck { ring: 3.6, dull: 0.16, bright: 0.85, place: 0.09, strings: &[(-2.0, 1.0), (0.0, 1.0), (2.6, 1.0)], body: &[(320.0, 2.0, 3.0), (900.0, 1.5, 3.0)], pick: 0.2, release: 0.18 }),
    Kind::Pluck(Pluck { ring: 2.4, dull: 0.22, bright: 0.75, place: 0.12, strings: &[(-4.0, 1.0), (3.0, 1.0), (1.0, 1.0)], body: &[(280.0, 2.0, 4.0), (1400.0, 1.2, 4.0)], pick: 0.3, release: 0.07 }),
    Kind::Pluck(Pluck { ring: 2.3, dull: 0.2, bright: 0.8, place: 0.14, strings: &[(-3.0, 1.0), (3.0, 1.0), (1202.6, 0.4)], body: &[(200.0, 2.0, 3.0), (2200.0, 1.0, 4.0)], pick: 0.3, release: 0.07 }),
    Kind::Held(Held { waves: &[(Wave::Saw, 0.0, 0.34)], breath: 0.0, attack: 0.07, release: 0.14, shake: (5.8, 17.0, 0.22), tone: (5200.0, 0.5), body: &[(290.0, 2.0, 5.0), (700.0, 1.5, 4.0), (2600.0, 1.2, 6.0)] }),
    Kind::Held(Held { waves: &[(Wave::Table(0), 0.0, 0.9)], breath: 0.2, attack: 0.07, release: 0.16, shake: (5.2, 14.0, 0.35), tone: (3200.0, 0.5), body: &[] }),
    Kind::Held(Held { waves: &[(Wave::Table(1), 0.0, 0.6)], breath: 0.02, attack: 0.035, release: 0.09, shake: (5.4, 11.0, 0.4), tone: (4200.0, 0.5), body: &[] }),
    Kind::Held(Held { waves: &[(Wave::Table(2), -7.0, 0.26), (Wave::Table(2), 7.0, 0.26)], breath: 0.0, attack: 0.03, release: 0.07, shake: (0.0, 0.0, 0.0), tone: (5200.0, 0.5), body: &[] }),
    Kind::Held(Held { waves: &[(Wave::Saw, -5.0, 0.2), (Wave::Square, 5.0, 0.15)], breath: 0.0, attack: 0.012, release: 0.09, shake: (5.8, 19.0, 0.28), tone: (3000.0, 2.5), body: &[] }),
    Kind::Held(Held { waves: &[(Wave::Table(3), 0.0, 0.45)], breath: 0.0, attack: 0.008, release: 0.05, shake: (6.4, 7.0, 0.0), tone: (8000.0, 0.5), body: &[] }),
    Kind::Piano,
    Kind::Held(Held { waves: &[(Wave::Saw, -9.0, 0.15), (Wave::Saw, 8.0, 0.15), (Wave::Saw, -3.0, 0.12), (Wave::Saw, 13.0, 0.1)], breath: 0.0, attack: 0.16, release: 0.4, shake: (5.0, 6.0, 0.3), tone: (3600.0, 0.5), body: &[(400.0, 1.0, 3.0)] }),
    Kind::Pluck(Pluck { ring: 2.6, dull: 0.42, bright: 0.42, place: 0.22, strings: &[(0.0, 1.0)], body: &[(105.0, 3.0, 4.0), (215.0, 2.0, 3.0)], pick: 0.08, release: 0.07 }),
    Kind::Pluck(Pluck { ring: 1.7, dull: 0.5, bright: 0.25, place: 0.25, strings: &[(0.0, 1.0)], body: &[(90.0, 1.0, 3.0)], pick: 0.05, release: 0.07 }),
];

#[derive(Clone, Copy, Default)]
struct Filter {
    b: [f32; 3],
    a: [f32; 2],
    memory: [f32; 2],
}

impl Filter {
    fn peak(hertz: f32, sharpness: f32, decibels: f32, rate: f32) -> Self {
        let turn = TAU * hertz.min(rate * 0.45) / rate;
        let (sine, cosine, gain) = (turn.sin(), turn.cos(), 10f32.powf(decibels / 40.0));
        let (alpha, base) = (sine / (2.0 * sharpness), 1.0 + sine / (2.0 * sharpness) / gain);
        Filter { b: [(1.0 + alpha * gain) / base, -2.0 * cosine / base, (1.0 - alpha * gain) / base], a: [-2.0 * cosine / base, (1.0 - alpha / gain) / base], memory: [0.0; 2] }
    }

    fn low(hertz: f32, sharpness: f32, rate: f32) -> Self {
        let turn = TAU * hertz.min(rate * 0.45) / rate;
        let (cosine, alpha) = (turn.cos(), turn.sin() / (2.0 * sharpness));
        let base = 1.0 + alpha;
        Filter { b: [(1.0 - cosine) / 2.0 / base, (1.0 - cosine) / base, (1.0 - cosine) / 2.0 / base], a: [-2.0 * cosine / base, (1.0 - alpha) / base], memory: [0.0; 2] }
    }

    fn band(hertz: f32, sharpness: f32, rate: f32) -> Self {
        let turn = TAU * hertz.min(rate * 0.4) / rate;
        let (cosine, alpha) = (turn.cos(), turn.sin() / (2.0 * sharpness));
        let base = 1.0 + alpha;
        Filter { b: [alpha / base, 0.0, -alpha / base], a: [-2.0 * cosine / base, (1.0 - alpha) / base], memory: [0.0; 2] }
    }

    #[inline]
    fn run(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.memory[0];
        self.memory[0] = self.b[1] * x - self.a[0] * y + self.memory[1];
        self.memory[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

struct Line {
    samples: Vec<f32>,
    length: usize,
    at: usize,
    last: f32,
    pass: f32,
    into: f32,
    out: f32,
    loss: f32,
    dull: f32,
    gain: f32,
}

const PARTIALS: usize = 24;
const STEP: usize = 16; // vibrato and bending are worked out this often

struct Voice {
    on: bool,
    band: bool, // of the accompaniment, not of the keys
    sound: usize,
    key: u8,
    cents: f32,
    held: bool,
    kept: bool, // released, but the pedal is down
    order: u64,
    age: u32,
    ends: u32, // when it is let go by itself; 0 for never
    strength: f32,
    level: f32,
    fall: f32, // how much is left after each sample, once it was let go
    lines: [Line; 3],
    count: usize, // of strings or waves
    x: [f32; PARTIALS],
    y: [f32; PARTIALS],
    turn: [[f32; 2]; PARTIALS],
    phase: [f32; 4],
    pace: [f32; 4],
    shake: f32,
    filters: [Filter; 5],
    filtered: usize,
    breath: Filter,
    dice: Dice,
    pick: f32,
}

pub fn hertz(key: f32) -> f32 {
    440.0 * 2f32.powf((key - 69.0) / 12.0)
}

/// What the voices share, and what does not change after the start.
struct Tools {
    rate: f32,
    tables: Vec<[f32; TABLE + 1]>, // for every kind of wave: all harmonics, half of them, and a quarter
    gains: [f32; SOUNDS.len()],
    scratch: Vec<f32>,
}

impl Voice {
    fn new(rate: f32) -> Self {
        let longest = (rate / 24.0) as usize;
        let line = || Line { samples: vec![0.0; longest], length: 1, at: 0, last: 0.0, pass: 0.0, into: 0.0, out: 0.0, loss: 0.0, dull: 0.0, gain: 0.0 };
        Voice {
            on: false,
            band: false,
            sound: 0,
            key: 0,
            cents: 0.0,
            held: false,
            kept: false,
            order: 0,
            age: 0,
            ends: 0,
            strength: 0.0,
            level: 0.0,
            fall: 0.0,
            lines: [line(), line(), line()],
            count: 0,
            x: [0.0; PARTIALS],
            y: [0.0; PARTIALS],
            turn: [[0.0; 2]; PARTIALS],
            phase: [0.0; 4],
            pace: [0.0; 4],
            shake: 0.0,
            filters: [Filter::default(); 5],
            filtered: 0,
            breath: Filter::default(),
            dice: Dice(1),
            pick: 0.0,
        }
    }

    fn start(&mut self, tools: &mut Tools, sound: usize, key: u8, cents: f32, strength: f32) {
        let rate = tools.rate;
        let pitch = hertz(key as f32 + cents / 100.0).clamp(26.0, rate * 0.4);
        (self.on, self.sound, self.key, self.cents, self.held, self.kept, self.age, self.ends) = (true, sound, key, cents, true, false, 0, 0);
        (self.strength, self.level, self.shake, self.filtered) = (strength, 1.0, 0.0, 0);
        self.dice = Dice(977 + key as u32 * 131 + sound as u32 * 7919);
        match &KINDS[sound] {
            Kind::Pluck(recipe) => {
                self.count = recipe.strings.len();
                self.pick = recipe.pick;
                self.fall = (-1.0 / (recipe.release * rate)).exp();
                for (line, (cents, level)) in self.lines.iter_mut().zip(recipe.strings) {
                    line.pluck(recipe, pitch * 2f32.powf(cents / 1200.0), *level, rate, &mut self.dice, &mut tools.scratch);
                }
                for (hertz, sharpness, decibels) in recipe.body {
                    self.filters[self.filtered] = Filter::peak(*hertz, *sharpness, *decibels, rate);
                    self.filtered += 1;
                }
            }
            Kind::Piano => {
                self.pick = 0.25;
                self.fall = (-1.0 / (0.09 * rate)).exp();
                self.count = 0;
                for number in 1..=PARTIALS / 2 {
                    let n = number as f32;
                    let partial = pitch * n * (1.0 + 0.0004 * n * n).sqrt();
                    if partial > rate * 0.42 {
                        break;
                    }
                    let fade = (-1.0 / (rate * 1.5 * (220.0 / pitch).powf(0.4) / n.powf(0.75))).exp();
                    for cents in [-0.8, 0.8] {
                        let turn = TAU * partial * 2f32.powf(cents / 1200.0) / rate;
                        self.turn[self.count] = [turn.cos() * fade, turn.sin() * fade];
                        (self.x[self.count], self.y[self.count]) = (0.0, 1.0 / n.powf(1.35));
                        self.count += 1;
                    }
                }
            }
            Kind::Held(recipe) => {
                self.count = recipe.waves.len();
                self.fall = (-3.0 / (recipe.release * rate)).exp();
                self.level = 0.0;
                for (index, (_, cents, _)) in recipe.waves.iter().enumerate() {
                    self.pace[index] = pitch * 2f32.powf(cents / 1200.0) / rate;
                    self.phase[index] = (self.dice.roll() + 1.0) * 0.5;
                }
                for (hertz, sharpness, decibels) in recipe.body {
                    self.filters[self.filtered] = Filter::peak(*hertz, *sharpness, *decibels, rate);
                    self.filtered += 1;
                }
                self.filters[self.filtered] = Filter::low(recipe.tone.0 + pitch * 2.0, recipe.tone.1, rate);
                self.filtered += 1;
                self.breath = Filter::band((pitch * 2.0).min(9000.0), 1.6, rate);
            }
        }
    }

    fn let_go(&mut self) {
        (self.held, self.kept) = (false, false);
    }

    /// Adds its sound to both sides.
    fn run(&mut self, tools: &Tools, bend: f32, out: &mut [f32]) {
        let gain = tools.gains[self.sound] * self.strength;
        let rate = tools.rate;
        let mut done = 0;
        while done < out.len() && self.on {
            let count = STEP.min(out.len() - done);
            let part = &mut out[done..done + count];
            let mut raw = [0f32; STEP];
            match &KINDS[self.sound] {
                Kind::Pluck(_) => {
                    for line in &mut self.lines[..self.count] {
                        line.run(&mut raw[..count]);
                    }
                    self.tap(&mut raw[..count], 0.002 * rate, 0.012 * rate);
                }
                Kind::Piano => {
                    for sample in &mut raw[..count] {
                        let mut sum = 0.0;
                        for index in 0..self.count {
                            let ([cosine, sine], x, y) = (self.turn[index], self.x[index], self.y[index]);
                            self.x[index] = x * cosine + y * sine;
                            self.y[index] = y * cosine - x * sine;
                            sum += self.x[index];
                        }
                        *sample = sum;
                    }
                    self.tap(&mut raw[..count], 0.004 * rate, 0.02 * rate);
                }
                Kind::Held(recipe) => {
                    let (speed, cents, wait) = recipe.shake;
                    let seconds = self.age as f32 / rate;
                    self.shake = (self.shake + speed * count as f32 / rate) % 1.0;
                    let depth = ((seconds - wait) / 0.4).clamp(0.0, 1.0) * cents;
                    let pitch = 2f32.powf((bend + depth * (self.shake * TAU).sin()) / 1200.0);
                    for (index, (wave, _, level)) in recipe.waves.iter().enumerate() {
                        let pace = (self.pace[index] * pitch).min(0.45);
                        self.phase[index] = tools.wave(*wave, self.phase[index], pace, *level, &mut raw[..count]);
                    }
                    if recipe.breath > 0.0 {
                        for sample in &mut raw[..count] {
                            *sample += self.breath.run(self.dice.roll()) * recipe.breath;
                        }
                    }
                }
            }
            for filter in &mut self.filters[..self.filtered] {
                for sample in &mut raw[..count] {
                    *sample = filter.run(*sample);
                }
            }
            let rise = if let Kind::Held(recipe) = &KINDS[self.sound] { 1.0 / (recipe.attack * rate) } else { 1.0 };
            for (sample, raw) in part.iter_mut().zip(raw) {
                if self.held || self.kept {
                    self.level = (self.level + rise).min(1.0);
                } else {
                    self.level *= self.fall;
                }
                *sample += raw * self.level * gain;
            }
            self.age = self.age.saturating_add(count as u32);
            if self.ends > 0 && self.age >= self.ends {
                self.let_go();
            }
            // What was plucked or struck is over by itself. The others sound for as long as somebody holds them: a singer
            // may improvise over one tone for minutes.
            let over = !matches!(KINDS[self.sound], Kind::Held(_)) && self.age as f32 > rate * 30.0;
            if !self.held && !self.kept && self.level < 2e-4 || over {
                self.on = false;
            }
            done += count;
        }
    }

    /// The finger, the plectrum or the hammer.
    fn tap(&mut self, raw: &mut [f32], fade: f32, length: f32) {
        if (self.age as f32) < length {
            for (index, sample) in raw.iter_mut().enumerate() {
                *sample += self.dice.roll() * self.pick * (-((self.age as usize + index) as f32) / fade).exp();
            }
        }
    }
}

impl Line {
    fn pluck(&mut self, recipe: &Pluck, pitch: f32, level: f32, rate: f32, dice: &mut Dice, scratch: &mut [f32]) {
        // The delay is one wave: whole samples, a fraction by an all-pass, and what the damping itself adds.
        let period = rate / pitch;
        let whole = ((period - recipe.dull - 0.1).floor() as usize).clamp(2, self.samples.len());
        let fraction = period - recipe.dull - whole as f32;
        let (mut smooth, mut sum) = (0.0, 0.0);
        let noise = &mut scratch[..whole];
        for sample in noise.iter_mut() {
            smooth += (dice.roll() - smooth) * recipe.bright;
            *sample = smooth;
            sum += smooth;
        }
        let (middle, offset) = (sum / whole as f32, ((period * recipe.place).round() as usize).clamp(1, whole));
        let mut loudest = 1e-6f32;
        for index in 0..whole {
            let sample = noise[index] - middle - 0.8 * (noise[(index + whole - offset) % whole] - middle);
            self.samples[index] = sample;
            loudest = loudest.max(sample.abs());
        }
        let ring = (recipe.ring * (220.0 / pitch).powf(0.35).min(1.4)).max(0.5);
        (self.length, self.at, self.last, self.into, self.out) = (whole, 0, 0.0, 0.0, 0.0);
        (self.pass, self.dull, self.gain) = ((1.0 - fraction) / (1.0 + fraction), recipe.dull, level / loudest);
        self.loss = 10f32.powf(-3.0 / (pitch * ring));
    }

    fn run(&mut self, out: &mut [f32]) {
        for sample in out {
            let value = self.samples[self.at];
            *sample += value * self.gain;
            let damped = self.loss * ((1.0 - self.dull) * value + self.dull * self.last);
            self.last = value;
            self.out = self.pass * damped + self.into - self.pass * self.out;
            self.into = damped;
            self.samples[self.at] = self.out + 1e-20;
            self.at = if self.at + 1 == self.length { 0 } else { self.at + 1 };
        }
    }
}

impl Tools {
    fn new(rate: f32) -> Self {
        let mut tables = vec![];
        for harmonics in TABLES {
            for share in [1, 2, 4] {
                let mut table = [0.0; TABLE + 1];
                for (index, sample) in table.iter_mut().enumerate() {
                    let turn = TAU * index as f32 / TABLE as f32;
                    *sample = harmonics.iter().take(harmonics.len().div_ceil(share)).enumerate().map(|(number, level)| (turn * (number + 1) as f32).sin() * level).sum();
                }
                tables.push(table);
            }
        }
        let mut tools = Tools { rate, tables, gains: [1.0; SOUNDS.len()], scratch: vec![0.0; (rate / 24.0) as usize] };
        // Every sound is brought to the same loudness: what a second of it, in the middle of its range, comes to.
        for sound in 0..SOUNDS.len() {
            let mut loudest = 1e-6f32;
            for key in if sound == BASS { [33, 40] } else { [57, 69] } {
                let (mut voice, mut out) = (Voice::new(rate), vec![0.0; (rate * 0.5) as usize]);
                voice.start(&mut tools, sound, key, 0.0, 1.0);
                voice.run(&tools, 0.0, &mut out);
                loudest = out.iter().fold(loudest, |peak, sample| peak.max(sample.abs()));
            }
            tools.gains[sound] = if matches!(KINDS[sound], Kind::Held(_)) { 0.32 } else { 0.45 } / loudest;
        }
        tools
    }

    /// Adds a wave without the harmonics that the sample rate has no room for. Gives back where it got to.
    fn wave(&self, wave: Wave, mut phase: f32, pace: f32, level: f32, out: &mut [f32]) -> f32 {
        // The jump of a saw or a square is rounded off over the two samples around it.
        let round = |phase: f32| {
            if phase < pace {
                let t = phase / pace;
                t + t - t * t - 1.0
            } else if phase > 1.0 - pace {
                let t = (phase - 1.0) / pace;
                t * t + t + t + 1.0
            } else {
                0.0
            }
        };
        match wave {
            Wave::Saw => {
                for sample in out {
                    *sample += (2.0 * phase - 1.0 - round(phase)) * level;
                    phase = (phase + pace) % 1.0;
                }
            }
            Wave::Square => {
                for sample in out {
                    let half = (phase + 0.5) % 1.0;
                    *sample += (if phase < 0.5 { 1.0 } else { -1.0 } + round(phase) - round(half)) * level;
                    phase = (phase + pace) % 1.0;
                }
            }
            Wave::Table(which) => {
                let room = (0.45 / pace) as usize;
                let share = if room >= TABLES[which].len() { 0 } else if room >= TABLES[which].len().div_ceil(2) { 1 } else { 2 };
                let table = &self.tables[which * 3 + share];
                for sample in out {
                    let place = phase * TABLE as f32;
                    let (at, part) = (place as usize % TABLE, place.fract());
                    *sample += (table[at] + (table[at + 1] - table[at]) * part) * level;
                    phase = (phase + pace) % 1.0;
                }
            }
        }
        phase
    }
}

// ---------------------------------------------------------------- drums

struct Drum {
    level: f32,
    pan: f32,
    seconds: f32,
    tones: &'static [(f32, f32, f32, f32)], // hertz at the start, at the end, level, seconds until it is a third as loud
    noise: Option<(f32, f32, f32, f32)>,    // lowest and highest hertz, level, seconds
    again: &'static [f32],
}

pub const DRUMS: [&str; 8] = ["dum", "tek", "ka", "slap", "riq", "shaker", "kick", "clap"];
/// In the same order.
static DRUM_KINDS: [Drum; DRUMS.len()] = [
    Drum { level: 0.85, pan: 0.0, seconds: 0.6, tones: &[(150.0, 88.0, 1.0, 0.16), (300.0, 205.0, 0.25, 0.05)], noise: Some((300.0, 2500.0, 0.14, 0.008)), again: &[0.0] },
    Drum { level: 0.55, pan: 0.1, seconds: 0.25, tones: &[(960.0, 930.0, 0.4, 0.028), (1880.0, 1850.0, 0.42, 0.02), (3060.0, 3020.0, 0.25, 0.014)], noise: Some((2200.0, 9000.0, 0.6, 0.016)), again: &[0.0] },
    Drum { level: 0.38, pan: -0.1, seconds: 0.2, tones: &[(830.0, 810.0, 0.4, 0.022), (1650.0, 1630.0, 0.3, 0.016)], noise: Some((1800.0, 7000.0, 0.55, 0.012)), again: &[0.0] },
    Drum { level: 0.6, pan: 0.0, seconds: 0.2, tones: &[(420.0, 390.0, 0.5, 0.02), (1300.0, 1250.0, 0.3, 0.012)], noise: Some((900.0, 6000.0, 0.8, 0.022)), again: &[0.0] },
    Drum { level: 0.3, pan: 0.35, seconds: 0.35, tones: &[(6100.0, 6100.0, 0.18, 0.05), (7450.0, 7450.0, 0.16, 0.06), (9200.0, 9200.0, 0.13, 0.045)], noise: Some((6000.0, 15000.0, 0.55, 0.045)), again: &[0.0] },
    Drum { level: 0.2, pan: 0.35, seconds: 0.14, tones: &[(7450.0, 7450.0, 0.12, 0.02)], noise: Some((7000.0, 15000.0, 0.6, 0.02)), again: &[0.0] },
    Drum { level: 0.8, pan: 0.0, seconds: 0.4, tones: &[(165.0, 48.0, 1.0, 0.13)], noise: Some((800.0, 4000.0, 0.12, 0.004)), again: &[0.0] },
    Drum { level: 0.42, pan: -0.2, seconds: 0.35, tones: &[], noise: Some((900.0, 4200.0, 1.0, 0.06)), again: &[0.0, 0.011, 0.023] },
];

fn drum(recipe: &Drum, seed: u32, rate: f32) -> Vec<f32> {
    let mut result = vec![0f32; (recipe.seconds * rate) as usize];
    for (from, to, level, fade) in recipe.tones {
        let mut phase = 0.0;
        for (index, sample) in result.iter_mut().enumerate() {
            let time = index as f32 / rate;
            phase += TAU * (to + (from - to) * (-time / 0.03).exp()) / rate;
            *sample += phase.sin() * level * (-time / fade).exp();
        }
    }
    if let Some((lowest, highest, level, fade)) = recipe.noise {
        let (low, high) = (1.0 - (-TAU * lowest / rate).exp(), 1.0 - (-TAU * highest.min(rate * 0.45) / rate).exp());
        let (mut slow, mut slower, mut fast, mut dice) = (0.0, 0.0, 0.0, Dice(seed));
        for (index, sample) in result.iter_mut().enumerate() {
            fast += (dice.roll() - fast) * high;
            slow += (fast - slow) * low;
            slower += (fast - slow - slower) * low;
            let time = index as f32 / rate;
            let loud = recipe.again.iter().filter(|start| time >= **start).next_back().map_or(0.0, |start| (-(time - start) / fade).exp());
            *sample += (fast - slow - slower) * level * loud;
        }
    }
    let (loudest, fade) = (result.iter().fold(1e-6f32, |peak, sample| peak.max(sample.abs())), (rate * 0.03) as usize);
    let length = result.len();
    for (index, sample) in result.iter_mut().enumerate() {
        *sample *= recipe.level * 0.6 / loudest * ((length - index) as f32 / fade as f32).min(1.0);
    }
    result
}

// ---------------------------------------------------------------- chords

pub const CHORDS: [(&str, &[u8]); 7] = [
    ("major", &[0, 4, 7]),
    ("minor", &[0, 3, 7]),
    ("seven", &[0, 4, 7, 10]),
    ("minor7", &[0, 3, 7, 10]),
    ("sus", &[0, 5, 7]),
    ("dim", &[0, 3, 6]),
    ("augmented", &[0, 4, 8]),
];

/// The chord of the keys that are held: its root and which one of CHORDS. One key alone is a major chord.
pub fn chord_of(keys: u128) -> Option<(u8, u8)> {
    if keys == 0 {
        return None;
    }
    let lowest = (keys.trailing_zeros() % 12) as u8;
    let held = (0..12u8).filter(|step| (0..11).any(|octave| (*step as u32 + octave * 12) < 128 && keys >> (*step as u32 + octave * 12) & 1 == 1)).fold(0u16, |held, step| held | 1 << step);
    // The lowest key is tried first as the root, so that a chord that fits two names gets the expected one.
    for turn in 0..12 {
        let root = (lowest + turn) % 12;
        if held >> root & 1 == 0 {
            continue;
        }
        let shape = (0..12).filter(|step| held >> ((root + step) % 12) & 1 == 1).fold(0u16, |shape, step| shape | 1 << step);
        let short = |steps: &[u8]| steps.iter().fold(0u16, |shape, step| shape | 1 << step);
        if let Some(found) = CHORDS.iter().position(|(_, steps)| short(steps) == shape) {
            return Some((root, found as u8));
        }
        match shape {
            1 | 0b1_0001 | 0b1000_0001 => return Some((root, 0)), // the root alone, with its third, or with its fifth
            0b1001 => return Some((root, 1)),
            0b100_0000_0001 | 0b100_0001_0001 => return Some((root, 2)),
            _ => {}
        }
    }
    None
}

// ---------------------------------------------------------------- rhythms

pub const LONGEST: usize = 32;

/// One bar, one letter for every step. Drums: D dum, T tek, k soft tek, S slap. Others: x strong, o soft.
/// Bass: 1 root, 5 fifth, 8 octave. Chords: X long, x short. Each row has a calm and a busy version.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Style {
    pub id: String,
    #[serde(default)]
    pub name: String, // for the ones that people make; the built-in ones have words of their own
    pub beats: u8,
    pub steps: u8, // in one beat
    pub tempo: f32,
    pub comp: usize, // which sound plays the chords
    #[serde(default)]
    pub pad: bool, // long strings under the busy versions
    #[serde(default)]
    pub broken: bool, // the chords are played note by note
    pub drum: [String; 2],
    pub fill: String,
    pub riq: [String; 2],
    pub kick: [String; 2],
    pub clap: [String; 2],
    pub bass: [String; 2],
    pub chord: [String; 2],
}

impl Style {
    pub fn valid(&self) -> bool {
        let count = self.beats as usize * self.steps as usize;
        let fits = |row: &String, letters: &str| row.is_empty() || row.len() == count && row.chars().all(|letter| letter == '.' || letters.contains(letter));
        (1..=16).contains(&self.beats)
            && (1..=8).contains(&self.steps)
            && (4..=LONGEST).contains(&count)
            && (30.0..=300.0).contains(&self.tempo)
            && self.comp < SOUNDS.len()
            && self.id.len() <= 40
            && self.name.chars().count() <= 60
            && fits(&self.fill, "DTkS")
            && self.drum.iter().all(|row| fits(row, "DTkS"))
            && self.riq.iter().chain(&self.kick).chain(&self.clap).all(|row| fits(row, "xo"))
            && self.bass.iter().all(|row| fits(row, "158"))
            && self.chord.iter().all(|row| fits(row, "Xx"))
    }
}

/// id, beats, steps, tempo, sound, pad, broken, then the rows. The dum and tek of the traditional rhythms are
/// common knowledge; everything around them was written for this studio.
type Written = (&'static str, u8, u8, f32, usize, bool, bool, [&'static str; 2], &'static str, [&'static str; 2], [&'static str; 2], [&'static str; 2], [&'static str; 2], [&'static str; 2]);

const WRITTEN: [Written; 14] = [
    ("mizrahi", 4, 4, 104.0, 12, true, false, ["D.T...T.D...T...", "D.TkkkT.D.kkT.kk"], "D.TkT.TkSkSkTTTT", ["..o...o...o...o.", "o.xoo.xoo.xoo.xo"], ["x.......x.......", "x...x...x...x..."], ["", "....x.......x..."], ["1.....5.1...5...", "1..1..5.1.1.5.8."], ["..x...x...x...x.", "..x.x.x...x.x.x."]),
    ("dabke", 4, 4, 122.0, 7, true, false, ["D..D..T.D...T...", "D.kDk.TkD.kkTkkk"], "D.DkT.TkSkSkTTTT", ["x...o...x...o...", "xoo.xoo.xoo.xoo."], ["x.......x.......", "x..x....x...x..."], ["....o.......o...", "....x.......x..."], ["1..1..5.1...5...", "1..1..5.1.1.5.8."], ["....x.......x...", "..x.x.x...x.x.x."]),
    ("maqsum", 4, 4, 96.0, 7, false, false, ["D.T...T.D...T...", "D.TkkkT.DkkkTkkk"], "D.T.TkTkD.TkTTTT", ["x...o...x...o...", "xoo.xoo.xoo.xoo."], ["", "x.......x......."], ["", ""], ["1...5...1...5...", "1.1.5...1.5.8.5."], ["..x...x...x...x.", "..x...x...x.x.x."]),
    ("baladi", 4, 4, 88.0, 7, false, false, ["D.D...T.D...T...", "D.DkkkT.DkkkTkkk"], "D.D.TkTkD.TkSkTT", ["x...o...x...o...", "xoo.xoo.xoo.xoo."], ["", "x.x.....x......."], ["", ""], ["1.1...5.1...5...", "1.1...5.1.5.8.5."], ["....x.......x...", "....x.x.....x.x."]),
    ("saidi", 4, 4, 108.0, 7, false, false, ["D.T...D.D...T...", "D.Tkk.D.D.kkT.kk"], "D.TkT.D.D.TkTTTT", ["x...o...x...o...", "xoo.xoo.xoo.xoo."], ["", "x.....x.x......."], ["", ""], ["1.....1.1...5...", "1.5...1.1...5.8."], ["..x.........x...", "..x.x.......x.x."]),
    ("malfuf", 2, 4, 116.0, 12, false, false, ["D..T..T.", "DkkTkkTk"], "DkTTkTTT", ["x..o..o.", "xooxooxo"], ["", "x......."], ["", ""], ["1.....5.", "1..1..5."], ["...x..x.", "...x..x."]),
    ("hafla", 2, 4, 136.0, 7, true, false, ["D..T..T.", "DkkTkkTk"], "DTTTSTST", ["o.x.o.x.", "xooxooxo"], ["x...x...", "x...x..."], ["....x...", "..x...x."], ["1...5...", "1.8.5.8."], ["..x...x.", "..x...x."]),
    ("ayoub", 2, 4, 110.0, 11, false, false, ["D..kD.T.", "DkkkDkTk"], "D.TkDTTT", ["x...x...", "x.oox.oo"], ["", "x...x..."], ["", ""], ["1...1.5.", "1..11.5."], ["X.......", "X...x..."]),
    ("khaligi", 2, 4, 100.0, 11, false, false, ["D..D..T.", "DkkDkkTk"], "DkTDkTTT", ["x..x..o.", "x.oxo.oo"], ["", ""], ["......o.", "o..o..x."], ["1..1..5.", "1..1..58"], ["......x.", "X.....x."]),
    ("masmudi", 8, 4, 96.0, 11, false, false, ["D...D.......T...D.......T...T...", "D.kkD.kk..kkT.kkD.kk..kkT.kkT.kk"], "D...D...TkTkT...D...TkTkSkSkTTTT", ["x...x...o...x...x...o...x...x...", "x.oox.oox.oox.oox.oox.oox.oox.oo"], ["", ""], ["", ""], ["1...1.......5...1.......5...5...", "1...1...5...8...1...1...5...5.8."], ["X...............X...............", "X.......x...x...X.......x...x..."]),
    ("karsilama", 9, 2, 200.0, 7, false, false, ["D...T...D...T.T.T.", "D.kkT.kkD.kkTkTkTk"], "D.TkT.TkD.TkSkSkTT", ["x...o...x...o.o.o.", "x.oox.oox.oox.x.x."], ["", ""], ["", ""], ["1...5...1...5.....", "1...5...1...5.5.8."], ["....x.......x.....", "..x...x...x.x.x.x."]),
    ("samai", 10, 2, 150.0, 11, false, false, ["D.....T...D.D.T.....", "D.kk..T.kkD.D.T.kkkk"], "D.kkTkT.kkD.D.T.TkTT", ["x..o..x..ox.x.x..o..", "x.oo.ox.oox.x.x.oo.o"], ["", ""], ["", ""], ["1.....5...1.1.5.....", "1.....5...1.1.5...8."], ["X.........x.x.x.....", "X.....x...x.x.x....."]),
    ("ballad", 4, 4, 72.0, 12, true, true, ["D.....T...D.T...", "D..k..T.k.D.T.kk"], "D..kT.TkS.TkTTTT", ["....o.......o...", "o.o.x.o.o.o.x.o."], ["", ""], ["", ""], ["1.........1.5...", "1.....5...1.5.8."], ["x.x.x.x.x.x.x.x.", "x.x.x.x.x.x.x.x."]),
    ("pop", 4, 4, 112.0, 12, true, false, ["", "....k.......k..."], "D.TkT.TkSkSkTTTT", ["x.o.x.o.x.o.x.o.", "xoxoxoxoxoxoxoxo"], ["x.......x.x.....", "x.....x.x.x....."], ["....x.......x...", "....x.......x..."], ["1.....1.1...5...", "1..1..1.5..5..8."], ["x...x...x...x...", "x..x..x.x..x..x."]),
];

pub fn styles() -> Vec<Style> {
    let two = |rows: [&str; 2]| rows.map(String::from);
    WRITTEN
        .iter()
        .map(|(id, beats, steps, tempo, comp, pad, broken, drum, fill, riq, kick, clap, bass, chord)| Style {
            id: id.to_string(),
            name: String::new(),
            beats: *beats,
            steps: *steps,
            tempo: *tempo,
            comp: *comp,
            pad: *pad,
            broken: *broken,
            drum: two(*drum),
            fill: fill.to_string(),
            riq: two(*riq),
            kick: two(*kick),
            clap: two(*clap),
            bass: two(*bass),
            chord: two(*chord),
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    Intro,
    One,
    Two,
    Three,
    Four,
    Fill,
    Break,
    Ending,
}

/// Which rows a part plays: drum, riq, kick, clap, bass, chord, and whether there are strings under it.
/// None: silent. For the drum, 2 is the fill.
pub struct Layers {
    pub drum: Option<usize>,
    pub riq: Option<usize>,
    pub kick: Option<usize>,
    pub clap: Option<usize>,
    pub bass: Option<usize>,
    pub chord: Option<usize>,
    pub pad: bool,
}

pub fn layers(part: Part, pad: bool) -> Layers {
    let (calm, busy) = (Some(0), Some(1));
    match part {
        Part::One => Layers { drum: calm, riq: calm, kick: None, clap: None, bass: calm, chord: calm, pad: false },
        Part::Two => Layers { drum: busy, riq: calm, kick: calm, clap: calm, bass: calm, chord: calm, pad: false },
        Part::Three => Layers { drum: busy, riq: busy, kick: busy, clap: None, bass: busy, chord: busy, pad },
        Part::Four => Layers { drum: busy, riq: busy, kick: busy, clap: busy, bass: busy, chord: busy, pad: true },
        Part::Intro => Layers { drum: Some(2), riq: calm, kick: None, clap: None, bass: None, chord: None, pad: false },
        Part::Fill => Layers { drum: Some(2), riq: busy, kick: calm, clap: None, bass: calm, chord: calm, pad: false },
        Part::Break => Layers { drum: calm, riq: None, kick: None, clap: None, bass: None, chord: None, pad: false },
        Part::Ending => Layers { drum: calm, riq: calm, kick: busy, clap: None, bass: calm, chord: calm, pad: true },
    }
}

// ---------------------------------------------------------------- playing

/// What the player does. Everything that has a size comes made ready.
pub enum Play {
    On(u8, f32),
    Off(u8),
    Try(u8, f32), // the same on an instrument of one's own, as it is: without the scale, and without chords
    Pedal(bool),
    Bend(f32), // cents
    Quiet,
    Sound(usize),
    Tuning([f32; 12]), // cents for each of the twelve keys
    Transpose(i8),
    Split(Option<u8>), // keys below it choose the chord, and sound as long as no band plays
    Style(Box<Style>),
    Tempo(f32),
    Start(Part),
    Part(Part),
    Stop,
    Wait(bool), // start with the first chord
    Chord(u8, u8),
    /// What the keys play instead of a sound of the studio, and the drums of the band. Whoever sends one keeps another
    /// one until it is not used any more, so that nothing is thrown away here.
    Own(Option<Arc<Loaded>>),
    Kit(Option<Arc<Loaded>>),
}

/// How loud a key is that was pressed as hard as MIDI says, from 1 to 127, and back.
pub fn strength(velocity: u8) -> f32 {
    (velocity as f32 / 127.0).powf(1.3)
}

fn velocity(strength: f32) -> u8 {
    (strength.clamp(0.0, 1.0).powf(1.0 / 1.3) * 127.0).round().max(1.0) as u8
}

/// In cents, how far a wheel is turned: all the way is two half tones. And back.
pub fn cents(low: u8, high: u8) -> f32 {
    ((high as i32 * 128 + low as i32) - 8192) as f32 / 8192.0 * 200.0
}

fn bent(cents: f32) -> [u8; 3] {
    let value = ((cents / 200.0 * 8192.0).round() as i32 + 8192).clamp(0, 0x3FFF);
    [0xE0, (value & 0x7F) as u8, (value >> 7) as u8]
}

const VOICES: usize = 48;
const HITS: usize = 24;

pub struct Band {
    tools: Tools,
    voices: Vec<Voice>,
    order: u64,
    drums: Vec<Vec<f32>>,
    hits: [Option<(usize, usize, f32)>; HITS], // which drum, how far, how loud
    sampler: Sampler,
    // the keys
    sound: usize,
    own: Option<Arc<Loaded>>,
    tuning: [f32; 12],
    transpose: i8,
    split: Option<u8>,
    pedal: bool,
    bend: f32,
    down: u128, // the keys that choose the chord
    /// What the last order made the keys do, as a MIDI message: the key that sounds, after it was moved up or down.
    pub played: Option<[u8; 3]>,
    // the band
    kit: Option<Arc<Loaded>>,
    style: Box<Style>,
    tempo: f32,
    pub playing: bool,
    pub part: Part,
    then: Part,
    waiting: bool,
    beat: f64, // since it started, when it does not follow the song
    chord: Option<(u8, u8)>,
    changed: bool, // the chord, since the last step
    begun: bool,   // nothing was played yet of the part that was started
    ended: bool,   // the last bar has begun
    dice: Dice,
}

/// The place in the song, in beats, and how much of a beat each frame is.
pub type Timing = (f64, f64);

/// A place just before a step counts as the step, because fractions are never exact.
const EDGE: f64 = 1.234567e-6;

impl Band {
    pub fn new(rate: u32) -> Self {
        let rate = rate as f32;
        Band {
            tools: Tools::new(rate),
            voices: (0..VOICES).map(|_| Voice::new(rate)).collect(),
            order: 0,
            drums: DRUM_KINDS.iter().enumerate().map(|(index, recipe)| drum(recipe, 7919 * (index as u32 + 3), rate)).collect(),
            hits: [None; HITS],
            sampler: Sampler::new(rate),
            sound: 0,
            own: None,
            tuning: [0.0; 12],
            transpose: 0,
            split: None,
            pedal: false,
            bend: 0.0,
            down: 0,
            played: None,
            kit: None,
            style: Box::new(styles().swap_remove(0)),
            tempo: 104.0,
            playing: false,
            part: Part::One,
            then: Part::One,
            waiting: false,
            beat: 0.0,
            chord: None,
            changed: false,
            begun: false,
            ended: false,
            dice: Dice(11),
        }
    }

    pub fn beat(&self) -> f64 {
        self.beat
    }

    pub fn chord(&self) -> Option<(u8, u8)> {
        self.chord
    }

    /// Gives back what is not needed any more, for somebody else to throw away.
    pub fn obey(&mut self, play: Play) -> Option<Box<Style>> {
        match play {
            Play::On(key, strength) => self.played = self.press(key, strength).map(|key| [0x90, key, velocity(strength)]),
            Play::Off(key) => self.played = Some([0x80, self.release(key), 64]),
            Play::Try(key, strength) => match &self.own {
                Some(own) if strength > 0.0 => self.sampler.press(own, key, 0.0, strength),
                _ => self.sampler.release(key, false),
            },
            Play::Pedal(down) => {
                (self.pedal, self.played) = (down, Some([0xB0, 64, if down { 127 } else { 0 }]));
                if !down {
                    self.voices.iter_mut().filter(|voice| voice.kept).for_each(Voice::let_go);
                    self.sampler.pedal_up();
                }
            }
            Play::Bend(cents) => (self.bend, self.played) = (cents, Some(bent(cents))),
            Play::Quiet => {
                self.voices.iter_mut().for_each(Voice::let_go);
                self.sampler.quiet();
                (self.down, self.pedal, self.bend) = (0, false, 0.0);
                self.played = Some([0xB0, 123, 0]);
            }
            Play::Sound(sound) => self.sound = sound.min(SOUNDS.len() - 1),
            Play::Tuning(tuning) => self.tuning = tuning,
            Play::Transpose(steps) => self.transpose = steps,
            Play::Split(split) => (self.split, self.down) = (split, 0),
            Play::Tempo(tempo) => self.tempo = tempo,
            Play::Style(style) => {
                self.beat %= style.beats as f64;
                return Some(std::mem::replace(&mut self.style, style));
            }
            Play::Start(part) => self.start(part),
            Play::Part(part) => self.choose(part),
            Play::Stop => {
                (self.playing, self.waiting) = (false, false);
                self.hush();
            }
            Play::Wait(on) => self.waiting = on && !self.playing,
            Play::Chord(root, kind) => self.choose_chord((root % 12, kind.min(CHORDS.len() as u8 - 1))),
            Play::Own(own) => self.own = own,
            Play::Kit(kit) => self.kit = kit,
        }
        None
    }

    /// The pedal and the wheel, as MIDI messages, when they are not at rest.
    pub fn held(&self) -> [Option<[u8; 3]>; 2] {
        [self.pedal.then_some([0xB0, 64, 127]), (self.bend != 0.0).then(|| bent(self.bend))]
    }

    /// Gives back the key that sounds. One that only chose a chord does not.
    fn press(&mut self, key: u8, strength: f32) -> Option<u8> {
        let strength = strength.clamp(0.05, 1.0);
        // All the keys are drums, so none is left for chords.
        if let Some(kit) = self.own.as_ref().filter(|own| own.drums) {
            self.sampler.press(kit, key, 0.0, strength);
            return Some(key);
        }
        if self.split.is_some_and(|split| key < split) {
            self.down |= 1 << (key & 127);
            let silent = !self.playing && !self.waiting;
            if let Some((root, kind)) = chord_of(self.down) {
                self.choose_chord(((root as i16 + self.transpose as i16).rem_euclid(12) as u8, kind)); // both hands are moved alike
            }
            if !silent {
                return None; // the band plays the chord. Without it, the keys sound like all others
            }
        }
        let cents = self.tuning[(key % 12) as usize];
        let key = (key as i16 + self.transpose as i16).clamp(0, 127) as u8;
        if let Some(own) = &self.own {
            self.sampler.press(own, key, cents, strength);
            return Some(key);
        }
        let sound = self.sound;
        self.voice(false, sound, key, cents, strength);
        Some(key)
    }

    fn release(&mut self, key: u8) -> u8 {
        if self.split.is_some_and(|split| key < split) {
            // The band goes on with the last chord after the hand is lifted. A key that was pressed before it began ends here.
            self.down &= !(1 << (key & 127));
        }
        let drums = self.own.as_ref().is_some_and(|own| own.drums);
        let key = if drums { key } else { (key as i16 + self.transpose as i16).clamp(0, 127) as u8 };
        for voice in self.voices.iter_mut().filter(|voice| voice.on && !voice.band && voice.held && voice.key == key) {
            if self.pedal { (voice.held, voice.kept) = (false, true) } else { voice.let_go() }
        }
        self.sampler.release(key, self.pedal);
        key
    }

    fn choose_chord(&mut self, chord: (u8, u8)) {
        self.changed |= self.chord != Some(chord);
        self.chord = Some(chord);
        if self.waiting {
            self.start(Part::One);
        }
    }

    fn start(&mut self, part: Part) {
        (self.playing, self.waiting, self.beat, self.part) = (true, false, 0.0, part);
        self.then = if matches!(part, Part::Intro | Part::Fill | Part::Break) { self.then } else { part };
        (self.changed, self.begun, self.ended) = (true, true, false);
    }

    /// A variation begins with the next bar; a fill and a break at once, until the bar ends.
    fn choose(&mut self, part: Part) {
        match part {
            Part::Fill | Part::Break if self.playing => self.part = part,
            _ if self.playing => self.then = part,
            _ => (self.part, self.then) = (part, part),
        }
    }

    fn hush(&mut self) {
        self.voices.iter_mut().filter(|voice| voice.band).for_each(Voice::let_go);
    }

    fn voice(&mut self, band: bool, sound: usize, key: u8, cents: f32, strength: f32) -> &mut Voice {
        // The same key again takes over from the one before; with no free voice, the one that is least missed goes.
        let worth = |voice: &Voice| if !voice.on { (0, 0) } else if !voice.held && !voice.kept { (1, voice.order) } else { (2, voice.order) };
        let chosen = (0..VOICES).min_by_key(|index| worth(&self.voices[*index])).unwrap_or(0);
        for voice in self.voices.iter_mut().filter(|voice| voice.on && voice.band == band && voice.key == key && voice.sound == sound) {
            voice.let_go();
        }
        self.order += 1;
        let voice = &mut self.voices[chosen];
        voice.start(&mut self.tools, sound, key, cents, strength);
        (voice.band, voice.order) = (band, self.order);
        voice
    }

    /// One stroke of a drum, for a rhythm that is written in notes.
    pub fn hit(&mut self, drum: usize, strength: f32) {
        if self.kit.as_ref().is_some_and(|kit| self.sampler.strike(kit, drum, strength)) {
            return;
        }
        let place = (0..HITS).max_by_key(|index| self.hits[*index].map_or(usize::MAX, |(_, at, _)| at)).unwrap_or(0);
        self.hits[place] = Some((drum, 0, strength));
    }

    /// Adds the keys to one pair of sides and the band to the other. song: when the band follows a song that plays.
    pub fn run(&mut self, keys: [&mut [f32]; 2], music: [&mut [f32]; 2], song: Option<Timing>) {
        let ([left, right], [low, high]) = (keys, music);
        let frames = left.len();
        let (place, pace) = song.unwrap_or((self.beat, self.tempo as f64 / 60.0 / self.tools.rate as f64));
        let mut done = 0;
        while done < frames {
            let mut count = frames - done;
            if self.playing {
                // A step is played in the first frame that is not before it, and the sound goes on up to the next one.
                let (size, now) = (pace * self.style.steps as f64, (place + done as f64 * pace) * self.style.steps as f64 + EDGE);
                let step = now.floor();
                if now - size < step {
                    self.step(step as i64, (1.0 / size) as f32);
                }
                count = count.min(((step + 1.0 - now) / size).ceil().max(1.0) as usize);
            }
            let (mut one, mut two) = ([0f32; crate::dsp::BLOCK], [0f32; crate::dsp::BLOCK]);
            let (one, two) = (&mut one[..count], &mut two[..count]);
            for voice in self.voices.iter_mut().filter(|voice| voice.on) {
                if voice.band { voice.run(&self.tools, 0.0, two) } else { voice.run(&self.tools, self.bend, one) }
            }
            for index in 0..count {
                left[done + index] += one[index];
                right[done + index] += one[index];
                low[done + index] += two[index];
                high[done + index] += two[index];
            }
            self.sampler.run(false, self.bend, &mut left[done..done + count], &mut right[done..done + count]);
            self.sampler.run(true, 0.0, &mut low[done..done + count], &mut high[done..done + count]);
            for hit in &mut self.hits {
                if let Some((drum, at, strength)) = hit {
                    let (sound, pan) = (&self.drums[*drum], DRUM_KINDS[*drum].pan);
                    let (first, second) = (*strength * (1.0 - pan.max(0.0)), *strength * (1.0 + pan.min(0.0)));
                    let part = &sound[*at..(*at + count).min(sound.len())];
                    for (index, sample) in part.iter().enumerate() {
                        low[done + index] += sample * first;
                        high[done + index] += sample * second;
                    }
                    *at += count;
                    if *at >= sound.len() {
                        *hit = None;
                    }
                }
            }
            done += count;
        }
        if self.playing {
            self.beat = place + frames as f64 * pace;
        }
    }

    /// One step of the rhythm. long: how many frames it lasts.
    fn step(&mut self, step: i64, long: f32) {
        let count = self.style.beats as usize * self.style.steps as usize;
        if step < 0 {
            return; // the count before a song
        }
        let at = (step % count as i64) as usize;
        if at == 0 {
            match self.part {
                Part::Ending if self.ended => {
                    self.obey(Play::Stop);
                    return;
                }
                Part::Intro | Part::Fill | Part::Break if self.begun => {}
                _ => self.part = self.then,
            }
            self.ended = self.part == Part::Ending;
        }
        self.begun = false;
        let fresh = std::mem::take(&mut self.changed) || at == 0;
        if self.part == Part::Ending && self.ended && at > 0 {
            return; // one last stroke, and it rings out
        }
        let (layers, style) = (layers(self.part, self.style.pad), &self.style);
        let letter = |row: &str| row.as_bytes().get(at).copied().unwrap_or(b'.');
        // How many frames until the next letter of the same row.
        let until = |row: &str| (1 + row.bytes().skip(at + 1).take_while(|letter| *letter == b'.').count()) as f32 * long;
        let sway = 0.94 + 0.06 * self.dice.roll(); // no two strokes are the same
        let drum = layers.drum.map_or(b'.', |which| letter(if which == 2 { &style.fill } else { &style.drum[which] }));
        let riq = layers.riq.map_or(b'.', |which| letter(&style.riq[which]));
        let kick = layers.kick.map_or(b'.', |which| letter(&style.kick[which]));
        let clap = layers.clap.map_or(b'.', |which| letter(&style.clap[which]));
        let bass = layers.bass.map_or((b'.', 0.0), |which| (letter(&style.bass[which]), until(&style.bass[which])));
        let chord = layers.chord.map_or((b'.', 0.0), |which| (letter(&style.chord[which]), until(&style.chord[which])));
        let (comp, broken, rest) = (style.comp, style.broken, (count - at) as f32 * long);
        let hits = [
            match drum {
                b'D' => Some((0, 1.0)),
                b'T' => Some((1, 1.0)),
                b'k' => Some((2, 0.6)),
                b'S' => Some((3, 1.0)),
                _ => None,
            },
            match riq {
                b'x' => Some((4, 1.0)),
                b'o' => Some((5, 1.0)),
                _ => None,
            },
            match kick {
                b'x' => Some((6, 1.0)),
                b'o' => Some((6, 0.6)),
                _ => None,
            },
            match clap {
                b'x' => Some((7, 1.0)),
                b'o' => Some((7, 0.6)),
                _ => None,
            },
        ];
        for (drum, strength) in hits.into_iter().flatten() {
            self.hit(drum, strength * sway);
        }
        let Some((root, kind)) = self.chord else { return };
        let steps = CHORDS[kind as usize].1;
        let second = self.tools.rate;
        if let Some(note) = match bass.0 {
            b'1' => Some(0),
            b'5' => Some(steps[2]), // the fifth of the chord, also when it is not a clean one
            b'8' => Some(12),
            _ => None,
        } {
            let key = 33 + (root + 3) % 12 + note; // from the low A up
            self.voice(true, BASS, key, 0.0, 0.8 * sway).ends = (bass.1 - 0.02 * second).max(0.05 * second) as u32;
        }
        // Between F and E, so that the notes move little from chord to chord.
        let mut tones = [0u8; 4];
        for (tone, step) in tones.iter_mut().zip(steps) {
            *tone = 53 + (root + step + 7) % 12;
        }
        let tones = &mut tones[..steps.len()];
        tones.sort_unstable();
        if chord.0 != b'.' {
            let ends = if chord.0 == b'X' { chord.1 - 0.03 * second } else { chord.1.min(0.22 * second) }.max(0.05 * second) as u32;
            if broken {
                let key = tones[[0, 1, 2, 1][at / 2 % 4] % tones.len()];
                self.voice(true, comp, key, 0.0, 0.45 * sway).ends = (long * 4.0) as u32;
            } else {
                for key in tones.iter() {
                    self.voice(true, comp, *key, 0.0, if comp == STRINGS { 0.3 } else { 0.26 } * sway).ends = ends;
                }
            }
        }
        if layers.pad && fresh {
            // Long strings under the chord, new at every bar and with every new chord.
            self.voices.iter_mut().filter(|voice| voice.on && voice.band && voice.sound == STRINGS && voice.key >= 65).for_each(Voice::let_go);
            for key in tones.iter() {
                self.voice(true, STRINGS, key + 12, 0.0, 0.13).ends = rest as u32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::BLOCK;

    fn play(band: &mut Band, frames: usize, block: usize, song: Option<Timing>) -> [Vec<f32>; 2] {
        let mut result = [vec![0.0; frames], vec![0.0; frames]];
        for start in (0..frames).step_by(block) {
            let count = block.min(frames - start);
            let mut sides = [[0f32; BLOCK]; 4];
            let [a, b, c, d] = &mut sides;
            band.run([&mut a[..count], &mut b[..count]], [&mut c[..count], &mut d[..count]], song.map(|(place, pace)| (place + start as f64 * pace, pace)));
            result[0][start..start + count].copy_from_slice(&a[..count]);
            result[1][start..start + count].copy_from_slice(&c[..count]);
        }
        result
    }

    /// The pitch, by the time after which the wave is most like itself.
    fn pitch(sound: &[f32], rate: f32, about: f32) -> f32 {
        let length = sound.len() / 2;
        let alike = |lag: usize| {
            let (mut both, mut one, mut two) = (0f64, 0f64, 0f64);
            for index in 0..length {
                let (a, b) = (sound[index] as f64, sound[index + lag] as f64);
                (both, one, two) = (both + a * b, one + a * a, two + b * b);
            }
            both / (one * two).sqrt().max(1e-12)
        };
        // Many waves later the same difference is many times longer, so it is found more exactly.
        let waves = (length as f32 * 0.95 / (rate / about)).floor().min(12.0);
        let middle = waves * rate / about;
        let best = ((middle * 0.98) as usize..(middle * 1.02) as usize).max_by(|a, b| alike(*a).total_cmp(&alike(*b))).unwrap();
        let (a, b, c) = (alike(best - 1), alike(best), alike(best + 1));
        rate * waves / (best as f32 + ((a - c) / (2.0 * (a - 2.0 * b + c))) as f32)
    }

    #[test]
    fn every_sound_is_in_tune_also_a_quarter_tone_lower() {
        for rate in [44100, 48000, 96000] {
            for sound in 0..SOUNDS.len() {
                for (key, cents) in [(if sound == BASS { 40 } else { 57 }, 0.0), (if sound == BASS { 45 } else { 76 }, -50.0)] {
                    let mut band = Band::new(rate);
                    let mut tuning = [0.0; 12];
                    tuning[key as usize % 12] = cents;
                    band.obey(Play::Sound(sound));
                    band.obey(Play::Tuning(tuning));
                    band.obey(Play::On(key, 0.8));
                    let sounds = play(&mut band, rate as usize, 256, None);
                    let wanted = hertz(key as f32 + cents / 100.0);
                    // The vibrato has not begun yet in this part.
                    let found = pitch(&sounds[0][rate as usize / 20..rate as usize / 5], rate as f32, wanted);
                    let off = 1200.0 * (found / wanted).log2();
                    assert!(off.abs() < 8.0, "{} {key} at {rate}: {off} cents", SOUNDS[sound]);
                    let peak = sounds[0].iter().fold(0f32, |peak, sample| peak.max(sample.abs()));
                    assert!((0.08..0.9).contains(&peak), "{} {key} at {rate}: {peak}", SOUNDS[sound]);
                }
            }
        }
    }

    #[test]
    fn strokes_are_exactly_in_their_place_whatever_the_blocks() {
        for style in styles() {
            assert!(style.valid(), "{}", style.id);
        }
        let run = |block: usize| {
            let mut band = Band::new(48000);
            band.obey(Play::Style(Box::new(styles().into_iter().find(|style| style.id == "maqsum").unwrap())));
            band.obey(Play::Start(Part::One));
            // 100 beats a minute: a step of a quarter of a beat is 7200 frames.
            play(&mut band, 48000 * 6, block, Some((0.0, 100.0 / 60.0 / 48000.0)))
        };
        let (one, other) = (run(256), run(97));
        assert!(one[1].iter().zip(&other[1]).all(|(a, b)| (a - b).abs() < 1e-6));
        // D.T...T.D...T...: silence is over exactly at the first dum.
        assert!(one[1][0].abs() < 0.2 && one[1][..40].iter().any(|sample| sample.abs() > 0.01));
        let quiet = |at: usize| one[1][at - 200..at].iter().fold(0f32, |peak, sample| peak.max(sample.abs()));
        let loud = |at: usize| one[1][at..at + 200].iter().fold(0f32, |peak, sample| peak.max(sample.abs()));
        for step in [6, 12, 16 + 6, 16 + 12] {
            assert!(loud(step * 7200) > quiet(step * 7200) * 1.5, "{step}: {} {}", quiet(step * 7200), loud(step * 7200));
        }
    }

    #[test]
    fn keys_and_drums_of_ones_own_are_played_instead() {
        use crate::instruments::{Loaded, Zone, tests::made};
        use crate::wav::Marks;
        let load = |(own, folder): (crate::instruments::Own, std::path::PathBuf)| {
            let loaded = Arc::new(Loaded::new(&own, &[]).0);
            std::fs::remove_dir_all(folder).unwrap();
            loaded
        };
        let tone = |level: f32| vec![vec![level; 4800]];
        let piano = load(made(false, vec![(tone(0.5), 48000, Marks { pitch: None, around: Some((0, 4800)) }, Zone { low: 0, high: 127, pitch: 6900, ..Zone::default() })]));
        let kit = load(made(true, vec![(tone(0.5), 48000, Marks::default(), Zone { low: 40, high: 40, stroke: Some(0), ..Zone::default() })]));
        let peak = |sound: &[f32]| sound.iter().fold(0f32, |peak, sample| peak.max(sample.abs()));
        let mut band = Band::new(48000);
        band.obey(Play::Split(Some(60)));
        band.obey(Play::Own(Some(piano.clone())));
        for key in [45, 69] {
            band.obey(Play::On(key, 1.0)); // one for the chord as well. The band is silent, so both are heard
        }
        assert!((play(&mut band, 9600, 256, None)[0][9000] - 0.45).abs() < 1e-4);
        band.obey(Play::Off(45));
        play(&mut band, 48000, 256, None);
        let one = play(&mut band, 9600, 256, None);
        assert!(one[0][100..].iter().all(|sample| (sample - 0.225).abs() < 1e-4) && peak(&one[1]) == 0.0);
        assert_eq!(band.chord(), Some((9, 0)));
        band.obey(Play::Pedal(true));
        band.obey(Play::Off(69));
        assert!((peak(&play(&mut band, 9600, 256, None)[0]) - 0.225).abs() < 1e-4);
        // While it is made it is played as it is, also where the chords are.
        band.obey(Play::Tuning([-50.0; 12]));
        band.obey(Play::Try(40, 0.5));
        assert!((play(&mut band, 9600, 256, None)[0][9000] - 0.225 * 1.5).abs() < 1e-4);
        band.obey(Play::Try(40, 0.0));
        play(&mut band, 48000, 256, None);
        assert!((peak(&play(&mut band, 9600, 256, None)[0]) - 0.225).abs() < 1e-4 && band.chord() == Some((9, 0)));
        // Another sound is chosen while this one rings: it ends as it would have, and the next one is the other.
        band.obey(Play::Own(None));
        band.obey(Play::Pedal(false));
        assert!(play(&mut band, 48000, 256, None)[0][40000..].iter().all(|sample| *sample == 0.0));
        assert_eq!(Arc::strong_count(&piano), 1);
        // On a drum kit no key is left for chords.
        band.obey(Play::Own(Some(kit.clone())));
        band.obey(Play::On(40, 1.0));
        band.obey(Play::Off(40));
        let drum = play(&mut band, 9600, 256, None);
        assert!(drum[0][..4800].iter().all(|sample| (sample - 0.225).abs() < 1e-4) && peak(&drum[0][4800..]) == 0.0);
        assert_eq!(band.chord(), Some((9, 0)));
        // The band plays its dums with the kit, exactly in their place. The rest is computed as before.
        let run = |kit: Option<Arc<Loaded>>, block: usize| {
            let mut band = Band::new(48000);
            let only = |row: &str| [row.to_string(), row.to_string()];
            let none = || only("");
            band.obey(Play::Style(Box::new(Style { drum: only("D...T...D......."), riq: none(), kick: none(), clap: none(), ..styles().swap_remove(0) })));
            band.obey(Play::Kit(kit));
            band.obey(Play::Start(Part::One));
            play(&mut band, 16 * 6000, block, Some((0.0, 120.0 / 60.0 / 48000.0)))[1].clone()
        };
        let (own, other, before) = (run(Some(kit.clone()), 256), run(Some(kit.clone()), 97), run(None, 256));
        assert!(own.iter().zip(&other).all(|(one, two)| (one - two).abs() < 1e-6));
        for at in [0, 8 * 6000] {
            assert!(own[at..at + 4800].iter().all(|sample| (0.19..=0.225).contains(sample)) && own[at + 4800] == 0.0);
        }
        // The computed dum rings a little into the tek after it.
        assert!(own[29_000..36_000].iter().zip(&before[29_000..]).all(|(one, two)| (one - two).abs() < 1e-6) && peak(&own[24_000..24_200]) > 0.1);
    }

    #[test]
    fn the_left_hand_sounds_until_the_band_plays() {
        let loud = |sound: &[Vec<f32>; 2]| sound[0].iter().fold(0f32, |peak, sample| peak.max(sample.abs())) > 0.01;
        let mut band = Band::new(48000);
        band.obey(Play::Split(Some(60)));
        band.obey(Play::Sound(11));
        for key in [45, 48, 52] {
            band.obey(Play::On(key, 0.8));
        }
        assert!(loud(&play(&mut band, 4800, 256, None)) && band.chord() == Some((9, 1)) && !band.playing);
        // The band begins while the hand is still on the keys. They ring until it is lifted, and choose silently after that.
        band.obey(Play::Start(Part::One));
        assert!(loud(&play(&mut band, 4800, 256, None)));
        for key in [45, 48, 52] {
            band.obey(Play::Off(key));
        }
        play(&mut band, 96000, 256, None);
        assert!(!loud(&play(&mut band, 4800, 256, None)));
        // Two steps higher: what is a C on the keys is a D for both hands.
        band.obey(Play::Transpose(2));
        for key in [48, 52, 55] {
            band.obey(Play::On(key, 0.8));
        }
        assert!(!loud(&play(&mut band, 4800, 256, None)) && band.chord() == Some((2, 0)));
        for key in [48, 52, 55] {
            band.obey(Play::Off(key));
        }
        // It waits for a chord: the first one starts it, and is not heard twice.
        band.obey(Play::Stop);
        band.obey(Play::Wait(true));
        band.obey(Play::On(43, 0.8));
        assert!(band.playing && !loud(&play(&mut band, 4800, 256, None)) && band.chord() == Some((9, 0)));
    }

    #[test]
    fn the_parts_of_a_song_follow_each_other() {
        let mut band = Band::new(48000);
        band.obey(Play::Style(Box::new(styles().into_iter().find(|style| style.id == "maqsum").unwrap())));
        band.obey(Play::Tempo(120.0));
        band.obey(Play::Wait(true));
        band.obey(Play::Split(Some(60)));
        assert!(!band.playing);
        for key in [45, 48, 52] {
            band.obey(Play::On(key, 0.8)); // A minor starts it
        }
        assert!(band.playing);
        assert_eq!(band.chord(), Some((9, 1)));
        play(&mut band, 256, 256, None);
        band.obey(Play::Part(Part::Three));
        play(&mut band, 48000, 256, None);
        assert_eq!(band.part, Part::One);
        play(&mut band, 48000 + 512, 256, None);
        assert_eq!(band.part, Part::Three); // with the next bar
        band.obey(Play::Part(Part::Fill));
        play(&mut band, 24000, 256, None);
        assert_eq!(band.part, Part::Fill);
        play(&mut band, 96000, 256, None);
        assert_eq!(band.part, Part::Three);
        band.obey(Play::Part(Part::Ending));
        play(&mut band, 96000, 256, None);
        assert!(band.playing && band.part == Part::Ending);
        play(&mut band, 96000, 256, None);
        assert!(!band.playing);
        let after = play(&mut band, 96000, 256, None);
        assert!(after[1][90000..].iter().all(|sample| sample.abs() < 1e-3));
    }

    #[test]
    fn chords_are_found() {
        let of = |keys: &[u8]| chord_of(keys.iter().fold(0, |held, key| held | 1u128 << key));
        assert_eq!(of(&[]), None);
        assert_eq!(of(&[50]), Some((2, 0)));
        assert_eq!(of(&[50, 53, 57]), Some((2, 1)));
        assert_eq!(of(&[52, 55, 60]), Some((0, 0))); // turned over
        assert_eq!(of(&[43, 47, 50, 53]), Some((7, 2)));
        assert_eq!(of(&[45, 48]), Some((9, 1)));
        assert_eq!(of(&[45, 46, 47]), None);
    }

    #[test]
    fn keys_ring_while_the_pedal_is_down_and_nothing_is_left_ringing() {
        let mut band = Band::new(48000);
        band.obey(Play::Sound(9));
        band.obey(Play::Pedal(true));
        for key in 40..100 {
            band.obey(Play::On(key, 0.7)); // more than there are voices
            band.obey(Play::Off(key));
        }
        let loud = play(&mut band, 24000, 256, None);
        assert!(loud[0][23000..].iter().any(|sample| sample.abs() > 0.05) && loud[0].iter().all(|sample| sample.is_finite()));
        band.obey(Play::Pedal(false));
        let quiet = play(&mut band, 48000, 256, None);
        assert!(quiet[0][40000..].iter().all(|sample| *sample == 0.0));
    }

    #[test]
    fn a_tone_that_is_held_goes_on_and_one_that_was_plucked_ends_by_itself() {
        let loud = |sound: [Vec<f32>; 2]| sound[0].iter().fold(0f32, |most, sample| most.max(sample.abs()));
        for (sound, kind) in KINDS.iter().enumerate() {
            let mut band = Band::new(44100);
            band.obey(Play::Sound(sound));
            band.obey(Play::On(57, 0.7));
            play(&mut band, 44100 * 2, 256, None);
            let before = loud(play(&mut band, 44100, 256, None));
            play(&mut band, 44100 * 40, 256, None);
            let after = loud(play(&mut band, 44100, 256, None));
            if matches!(kind, Kind::Held(_)) {
                assert!(after > before * 0.7, "{}: {before} and then {after}", SOUNDS[sound]);
                band.obey(Play::Off(57));
                play(&mut band, 44100 * 5, 256, None);
            }
            assert!(!band.voices.iter().any(|voice| voice.on), "{} is over", SOUNDS[sound]);
        }
    }

    #[test]
    fn the_band_and_all_voices_take_a_small_part_of_the_time() {
        let mut band = Band::new(48000);
        band.obey(Play::Start(Part::Four));
        band.obey(Play::Chord(2, 1));
        for (index, key) in (48..80).enumerate() {
            band.obey(Play::Sound(index % SOUNDS.len()));
            band.obey(Play::On(key, 0.7));
        }
        let began = std::time::Instant::now();
        play(&mut band, 48000 * 4, 128, None);
        let part = began.elapsed().as_secs_f64() / 4.0;
        println!("{:.1}% of one processor", part * 100.0);
        assert!(part < 0.4, "{part}");
    }
}
