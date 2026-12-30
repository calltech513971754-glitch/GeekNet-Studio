//! The engine: plays the tracks, records the inputs and mixes, in a process of its own.
//!
//! Two calls come from the sound card's own threads: one brings what the microphones heard, one asks for what
//! the headphones play. They never wait, allocate or touch a disk. Everything else reaches them through rings:
//! a thread that reads the disk ahead of them, and one that writes behind them.
//!
//! A place in the song is a frame. "Elapsed" is how many frames were played since play was pressed; with a loop
//! it goes on while the place in the song goes back. Whatever is recorded is placed by the times the sound card
//! gives, so that a voice lands where the singer heard the music, not where the computer got the sound.

use crate::band::{self, Band, Part, Play, Style};
use crate::card::{self, Faults, Open, Wish};
use crate::dsp::{BLOCK, Cue, Delay, Mixer, QUIET, Stereo, amplitude};
use crate::instruments::{Loaded, Own};
use crate::midi::{self, Tick, Wires};
use crate::model::{MAX_TRACKS, Master, OWN, Strip};
use crate::played::{Paper, Said, Voice};
use crate::plug::{Fit, Fitted};
use crate::rack::{Patch, Racks};
use crate::tape::{Piece, Tape};
use crate::wav::{Writer, repair};
use rtrb::{Consumer, Producer, RingBuffer};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering::*, fence};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const MAX_INPUTS: usize = 64;

// ---------------------------------------------------------------- what the engine is asked for

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Line {
    pub pieces: Vec<Piece>,
    pub inputs: Vec<u16>,
    pub monitor: bool,
    pub strip: Strip,
    pub cue: Option<f32>, // how loud it is in the singer's headphones
    pub plugs: Vec<Fitted>, // after the studio's own treatment, and before the fader
}

impl Line {
    /// Somebody hears an input through it at this moment.
    fn live(&self) -> bool {
        self.monitor && !self.inputs.is_empty()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Song {
    pub tracks: Vec<Line>,
    pub master: Master,
    pub tempo: f64,
    pub beats: u32,
    pub rate: u32,
    pub plugs: Vec<Fitted>, // of the whole mix, before its volume and the limiter
    pub states: PathBuf,    // where the settings of the plug-ins are kept
}

impl Default for Song {
    fn default() -> Self {
        Song { tracks: vec![], master: Master::default(), tempo: 120.0, beats: 4, rate: 48000, plugs: vec![], states: PathBuf::new() }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Reel {
    pub track: usize,
    pub path: String,
    pub inputs: Vec<u16>,
    #[serde(default)]
    pub notes: bool, // what the KORG plays meanwhile is written down beside it. The studio's own keys always are
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Ask {
    /// The sounds, the scale and the band.
    Keys(Keys),
    /// The instrument that the keys play and the drums of the band, when people made them of their own sounds.
    Own { keys: Option<Own>, kit: Option<Own> },
    Touch { touch: Touch },
    /// Which MIDI devices are used.
    Wires(midi::Wish),
    Send { bytes: Vec<u8> },
    Cards,
    /// outputs: at least so many of them are needed.
    Open { input: Option<String>, output: String, outputs: u16, rate: u32, buffer: u32, #[serde(default)] extra: i64 },
    Close,
    Song(Song),
    Strip { track: usize, strip: Strip },
    Master { master: Master, tempo: f64 },
    Click { on: bool, volume: f32 },
    Phones(Phones),
    /// How loud a track is in the singer's headphones. None: as loud as in the mix.
    Cue { track: usize, level: Option<f32> },
    /// A knob of a plug-in. serial: see Fitted.
    Turn { plug: u32, knob: u32, value: f64, serial: u64 },
    /// One is heard or not, also in the middle of a recording.
    Wet { plug: u32, wet: f32 },
    /// One more try with a plug-in that fell too often.
    Again { plug: u32 },
    /// The desk speaks to the singer.
    Talk { on: bool },
    /// from may be before the beginning of the song, for a count-in. With reels it also records.
    Play { from: i64, #[serde(default)] counted: i64, #[serde(default)] around: Option<(i64, i64)>, #[serde(default)] until: Option<i64>, #[serde(default)] reels: Vec<Reel> },
    Stop,
    /// To the beginning, when the music has faded out: another song was opened.
    Rewind,
    /// Plays a sound and listens for it, to find the delay that the card does not tell about.
    Measure { input: u16 },
    /// Pulls the plug of the test card.
    Unplug,
}

/// The singer's headphones, when they have outputs of their own, and the microphone at the desk.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Phones {
    pub output: Option<u16>, // the first of the two, counted from zero. None: the singer hears the mix
    pub volume: f32,
    pub only_click: bool, // the metronome is heard only there
    pub talk: Option<u16>, // the input that speaks to the singer
    pub talk_volume: f32,
}

impl Phones {
    pub fn valid(&self) -> bool {
        self.output.is_none_or(|output| (2..63).contains(&output))
            && self.talk.is_none_or(|input| (input as usize) < MAX_INPUTS)
            && [self.volume, self.talk_volume].iter().all(|volume| (-60.0..=12.0).contains(volume))
    }

    /// How many outputs of the card have to be opened.
    pub fn outputs(&self) -> u16 {
        self.output.map_or(2, |output| output + 2)
    }
}

/// How the keys and the band are set.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Keys {
    pub sound: usize,
    pub own: Option<String>, // the number of an instrument of one's own, which is played instead of the sound
    pub kit: Option<String>, // and of a drum kit, instead of the drums of the band
    pub scale: String,
    pub root: u8,
    pub tuning: [f32; 12], // cents for each of the twelve keys
    pub transpose: i8,
    pub split: Option<u8>, // the keys below it choose the chord
    pub volume: f32,
    pub band_volume: f32,
    pub style: Style,
    pub tempo: f32,
    pub with_song: bool, // the band begins when the song does
    pub part: Part,      // and with this part
}

impl Default for Keys {
    fn default() -> Self {
        let style = band::styles().swap_remove(0);
        Keys { sound: 0, own: None, kit: None, scale: "piano".into(), root: 2, tuning: [0.0; 12], transpose: 0, split: Some(60), volume: 0.0, band_volume: -3.0, tempo: style.tempo, style, with_song: false, part: Part::One }
    }
}

impl Keys {
    pub fn valid(&self) -> bool {
        self.sound < band::SOUNDS.len()
            && [&self.own, &self.kit].iter().all(|id| id.as_ref().is_none_or(|id| id.len() <= 40))
            && self.scale.len() <= 20
            && self.root < 12
            && self.tuning.iter().all(|cents| (-100.0..=100.0).contains(cents))
            && (-24..=24).contains(&self.transpose)
            && self.split.is_none_or(|split| split < 128)
            && [self.volume, self.band_volume].iter().all(|volume| (-60.0..=6.0).contains(volume))
            && (30.0..=300.0).contains(&self.tempo)
            && self.style.valid()
    }

    /// How they sound. own: the number of the instrument that is played instead of the sound.
    pub fn voice(&self, own: Option<String>) -> Voice {
        // The scale belongs to the keys under the hand, and the notes to those that sound.
        let tuning = std::array::from_fn(|key| self.tuning[(key as i32 - self.transpose as i32).rem_euclid(12) as usize]);
        Voice { sound: band::SOUNDS[self.sound].into(), own, tuning, volume: self.volume }
    }

    /// What has to be told to a band that was set like `before`.
    fn plays(&self, before: Option<&Keys>) -> Vec<Tell> {
        let mut plays = vec![];
        let new = |same: fn(&Keys, &Keys) -> bool| before.is_none_or(|before| !same(self, before));
        if new(|a, b| a.sound == b.sound) {
            plays.push(Tell::Play(Play::Sound(self.sound)));
        }
        if new(|a, b| a.tuning == b.tuning) {
            plays.push(Tell::Play(Play::Tuning(self.tuning)));
        }
        if new(|a, b| (a.transpose, a.split) == (b.transpose, b.split)) {
            // A key that is held would not find its end any more.
            plays.extend([Play::Quiet, Play::Transpose(self.transpose), Play::Split(self.split)].map(Tell::Play));
        }
        if new(|a, b| a.style == b.style) {
            plays.push(Tell::Play(Play::Style(Box::new(self.style.clone()))));
        }
        if new(|a, b| a.tempo == b.tempo) {
            plays.push(Tell::Play(Play::Tempo(self.tempo)));
        }
        if new(|a, b| (a.volume, a.band_volume, a.part) == (b.volume, b.band_volume, b.part)) {
            plays.push(Tell::Levels([amplitude(self.volume), amplitude(self.band_volume)], self.part));
        }
        plays
    }
}

/// What a hand does, on the screen or on a keyboard that is plugged in.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "play", rename_all = "snake_case", deny_unknown_fields)]
pub enum Touch {
    On { key: u8, strength: f32 },
    Off { key: u8 },
    /// A key of the instrument that somebody is making, as it is: no scale, no chords. Strength 0 lets it go.
    Try { key: u8, strength: f32 },
    Pedal { down: bool },
    Bend { cents: f32 },
    Quiet,
    Start { part: Part },
    Part { part: Part },
    Stop,
    Wait { on: bool },
    Chord { root: u8, kind: u8 },
}

impl Touch {
    /// What ends it, when it goes on for as long as the hand is there.
    pub fn end(self) -> Option<Touch> {
        match self {
            Touch::On { key, .. } => Some(Touch::Off { key }),
            Touch::Try { key, .. } => Some(Touch::Try { key, strength: 0.0 }),
            Touch::Pedal { .. } => Some(Touch::Pedal { down: false }),
            Touch::Bend { .. } => Some(Touch::Bend { cents: 0.0 }),
            _ => None,
        }
    }

    fn play(self) -> Play {
        match self {
            Touch::On { key, strength } => Play::On(key.min(127), if strength.is_finite() { strength.clamp(0.0, 1.0) } else { 0.7 }),
            Touch::Off { key } => Play::Off(key.min(127)),
            Touch::Try { key, strength } => Play::Try(key.min(127), if strength.is_finite() { strength.clamp(0.0, 1.0) } else { 0.0 }),
            Touch::Pedal { down } => Play::Pedal(down),
            Touch::Bend { cents } => Play::Bend(if cents.is_finite() { cents.clamp(-1200.0, 1200.0) } else { 0.0 }),
            Touch::Quiet => Play::Quiet,
            Touch::Start { part } => Play::Start(part),
            Touch::Part { part } => Play::Part(part),
            Touch::Stop => Play::Stop,
            Touch::Wait { on } => Play::Wait(on),
            Touch::Chord { root, kind } => Play::Chord(root, kind),
        }
    }

    /// What a keyboard says. channel: only this one, 1 to 16.
    fn from_midi(bytes: &[u8], channel: Option<u8>) -> Option<Touch> {
        let (first, one, two) = (*bytes.first()?, *bytes.get(1)?, bytes.get(2).copied().unwrap_or(0));
        if first >= 0xF0 || channel.is_some_and(|channel| first & 0x0F != channel - 1) {
            return None;
        }
        Some(match (first & 0xF0, one, two) {
            (0x90, key, 1..) => Touch::On { key, strength: band::strength(two) },
            (0x80, key, _) | (0x90, key, 0) => Touch::Off { key },
            (0xB0, 64, value) => Touch::Pedal { down: value >= 64 },
            (0xB0, 120 | 123, _) => Touch::Quiet,
            (0xE0, low, high) => Touch::Bend { cents: band::cents(low, high) },
            _ => return None,
        })
    }
}

/// How the time that passed becomes a place in the song.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Route {
    pub start: i64,
    pub around: Option<(i64, i64)>,
}

impl Route {
    pub fn new(start: i64, around: Option<(i64, i64)>) -> Self {
        Route { start, around: around.filter(|(from, to)| to - from >= BLOCK as i64 && start < *to) }
    }

    /// The place in the song, and how many frames follow it without a jump.
    pub fn place(&self, elapsed: i64) -> (i64, i64) {
        let straight = self.start + elapsed;
        match self.around {
            Some((from, to)) if straight >= to => {
                let inside = (straight - to) % (to - from);
                (from + inside, to - from - inside)
            }
            Some((_, to)) => (straight, to - straight),
            None => (straight, i64::MAX),
        }
    }
}

// ---------------------------------------------------------------- what the card's threads and the others share

struct Shared {
    position: AtomicI64,
    there: Pair, // the next frame of the output, and the place in the song that is heard with it
    playing: AtomicBool,
    peaks: [AtomicU32; MAX_TRACKS],
    squares: [AtomicU32; MAX_TRACKS],
    inputs: [AtomicU32; MAX_INPUTS],
    mix: [AtomicU32; 2],
    mix_square: AtomicU32,
    phones: [AtomicU32; 2],
    reduction: AtomicU32,
    load: AtomicU32,
    late: AtomicU32, // blocks that the disk did not bring in time
    fed: AtomicI64,  // by how much the frames of the input are ahead of those that were given to the headphones
    behind: AtomicI64, // and by how much the frames of the output are ahead of what is heard in them
    band: AtomicU32, // whether it plays, its part and its chord
    beat: AtomicU64,
    probe: AtomicU64,
    most: AtomicU32, // the most frames that the card asked for at once
    skipped: AtomicU64, // frames of the output that the card lost
    ended: AtomicI64, // for how long the music had played when it was stopped, or one of the next two
}

impl Shared {
    fn new(position: i64) -> Self {
        Shared {
            position: AtomicI64::new(position),
            there: Pair::default(),
            playing: AtomicBool::new(false),
            peaks: [const { AtomicU32::new(0) }; MAX_TRACKS],
            squares: [const { AtomicU32::new(0) }; MAX_TRACKS],
            inputs: [const { AtomicU32::new(0) }; MAX_INPUTS],
            mix: [const { AtomicU32::new(0) }; 2],
            mix_square: AtomicU32::new(0),
            phones: [const { AtomicU32::new(0) }; 2],
            reduction: AtomicU32::new(0),
            load: AtomicU32::new(0),
            late: AtomicU32::new(0),
            fed: AtomicI64::new(0),
            behind: AtomicI64::new(0),
            band: AtomicU32::new(15 << 4),
            beat: AtomicU64::new(0),
            probe: AtomicU64::new(u64::MAX),
            most: AtomicU32::new(0),
            skipped: AtomicU64::new(0),
            ended: AtomicI64::new(NOT_YET),
        }
    }
}

/// What no MIDI message begins with.
const MARK: u8 = 0;
const NOT_YET: i64 = i64::MIN; // it was not stopped since somebody asked
const SILENT: i64 = i64::MAX; // there was no music to stop

/// Two numbers that belong together. The card's thread tells them without ever waiting, and nobody hears one of them
/// with the other one from before.
#[derive(Default)]
struct Pair {
    turns: AtomicU64, // odd while they are changed
    first: AtomicU64,
    second: AtomicI64,
}

impl Pair {
    /// For one thread only.
    fn tell(&self, first: u64, second: i64) {
        let turn = self.turns.load(Relaxed);
        self.turns.store(turn + 1, Relaxed);
        fence(Release);
        self.first.store(first, Relaxed);
        self.second.store(second, Relaxed);
        self.turns.store(turn + 2, Release);
    }

    fn hear(&self) -> (u64, i64) {
        loop {
            let turn = self.turns.load(Acquire);
            let pair = (self.first.load(Relaxed), self.second.load(Relaxed));
            fence(Acquire);
            if turn % 2 == 0 && self.turns.load(Relaxed) == turn {
                return pair;
            }
            std::thread::yield_now();
        }
    }
}

/// Keeps the highest until it is read. Numbers that are not negative sort like their bits.
fn raise(place: &AtomicU32, value: f32) {
    place.fetch_max(value.max(0.0).to_bits(), Relaxed);
}

fn drop_to_zero(place: &AtomicU32) -> f32 {
    f32::from_bits(place.swap(0, Relaxed))
}

/// The music goes down and up again within so many frames when it has to begin anew.
const DIP: usize = 256;

/// Something to play, made ready outside the sound card's threads.
struct Scene {
    mixer: Mixer,
    cue: Option<Box<Cue>>, // the singer's own mix
    keep: bool, // the tracks are the same: go on with the filters and rooms of the scene before
    tapes: Vec<Consumer<[f32; 2]>>,
    owed: Vec<usize>, // frames that came too late, to be skipped
    monitors: Vec<Option<(u16, u16)>>,
    patches: Vec<Option<Box<Patch>>>, // the way of each track through its plug-ins
    whole: Option<Box<Patch>>,        // and that of the mix
    held: Option<Box<Delay>>,         // the singer's own mix is as late as the other one
    route: Route,
    when: Option<u64>, // the frame of the output at which it begins
    lead: i64,         // so many frames before elapsed is zero, for the tracks that need them for their plug-ins
    stops: bool,       // what is played before it does not go on in it
    began: Arc<AtomicU64>, // the frame of the output at which elapsed is zero
    counted: i64, // clicks are heard before this place, also when the metronome is off
    playing: bool,
    tempo: f64,
    beats: i64,
    band: bool, // it begins and ends together with the song
}

enum Tell {
    Play(Play),
    Mark(u16), // the keys are set anew from here on, and this is the number of it
    Levels([f32; 2], Part),
    Catch(Option<Box<Catch>>),
    Scene(Box<Scene>),
    Stop,
    Strip(usize, Strip),
    Master(Master, f64),
    Click(bool, f32),
    Phones(Phones),
    Cue(usize, Option<f32>),
    Talk(bool),
    Probe(Box<[f32]>),
    Patch(usize, Box<Patch>), // the same plug-ins in another process. The mix comes after the last track
}

enum Trash {
    Style(#[allow(dead_code)] Box<Style>),
    Scene(#[allow(dead_code)] Box<Scene>),
    Probe(#[allow(dead_code)] Box<[f32]>),
    Catch(#[allow(dead_code)] Box<Catch>),
    Patch(#[allow(dead_code)] Box<Patch>),
}

/// Where the recorded samples go.
struct Catch {
    inputs: Vec<u16>,
    ring: Producer<f32>,
    gaps: Producer<(u64, u64)>, // after so many frames, so many are missing
    frames: u64,
    missing: u64, // so many are missing between them: the card lost them, or the disk did not take them
    pending: u64, // and so many since the last one
    slow: Arc<AtomicU64>,  // and so many of all that are missing are the disk's
    first: Arc<AtomicU64>, // the frame of the input that is first in the files
    taken: Arc<AtomicU64>, // and how long the files are, with silence for what is missing
    keys: Option<Producer<(u64, [u8; 3])>>, // what the keys of the studio do, and at which frame of the files
}

impl Catch {
    fn new(inputs: Vec<u16>, ring: Producer<f32>, gaps: Producer<(u64, u64)>) -> Self {
        Catch { inputs, ring, gaps, frames: 0, missing: 0, pending: 0, slow: Default::default(), first: Arc::new(AtomicU64::new(u64::MAX)), taken: Default::default(), keys: None }
    }

    fn long(&self) -> u64 {
        self.frames + self.missing + self.pending
    }

    /// For the notes of the recording: this is heard from the next frame on.
    fn note(&mut self, bytes: [u8; 3]) {
        let place = self.long();
        if let Some(keys) = &mut self.keys {
            let _ = keys.push((place, bytes)); // room for minutes, however slow the disk is
        }
    }

    /// Takes the samples of so many frames, or counts them as missing when there is no room.
    fn push(&mut self, frames: usize, samples: impl Iterator<Item = f32>) {
        let count = frames * self.inputs.len();
        if self.pending > 0 && self.ring.slots() >= count && self.gaps.push((self.frames, self.pending)).is_ok() {
            self.missing += std::mem::take(&mut self.pending);
        }
        if self.pending == 0 && let Ok(chunk) = self.ring.write_chunk_uninit(count) {
            chunk.fill_from_iter(samples);
            self.frames += frames as u64;
        } else {
            self.pending += frames as u64; // the disk is more than half a minute behind
            self.slow.fetch_add(frames as u64, Relaxed);
        }
        self.taken.store(self.long(), Release);
    }
}

type Stamp = (u64, u64); // a frame and its time in nanoseconds

/// Counts the frames of one side of the card, also those that the card itself lost, judged by its clock. So a frame and
/// its number always belong to the same moment.
struct Clock {
    rate: f64,
    gives: bool, // the card gets these frames, and does not bring them
    quiet: bool, // it never says that it lost some, so its clock alone counts: an output of Windows
    index: u64,
    next: u64,
    late: f64,  // frames since the clock jumped
    early: u8,  // for so many calls these frames belong to a time that others were made for already
    jumped: u8, // for so many more calls the jump is watched
    said: u8,   // and for so many the card's word counts that it lost something
}

/// The card's word and the jump of its clock do not always come in the same call, and after a stop the clock is only
/// right when the card has really begun again.
const WATCHED: u8 = 16;

impl Clock {
    fn new(rate: f64, gives: bool) -> Self {
        Self { rate, gives, quiet: cfg!(windows) && gives, index: 0, next: 0, late: 0.0, early: 0, jumped: 0, said: 0 }
    }

    /// How many frames are missing before these. Below zero: nobody ever heard so many of those that the card was given
    /// before, because it ran empty while they were made, and these come in their place. They are counted here.
    fn missed(&mut self, time: u64, frames: usize, gap: bool) -> i64 {
        let late = if self.next > 0 { (time as f64 - self.next as f64) * self.rate / 1e9 } else { 0.0 };
        self.next = time + (frames as f64 * 1e9 / self.rate) as u64;
        self.said = if gap || self.quiet { WATCHED } else { self.said.saturating_sub(1) };
        let least = frames as f64 / 4.0;
        if late.abs() > least && late.abs() < self.rate * 10.0 {
            self.late = if self.jumped > 0 { self.late } else { 0.0 };
            self.jumped = WATCHED;
        }
        if self.jumped == 0 {
            return 0;
        }
        self.late += late;
        self.jumped -= 1;
        // The small rest is counted once, when the card runs evenly again. A clock that only trembles goes back at once.
        let (least, calls) = if self.jumped == WATCHED / 2 { (16.0, 1) } else { (least, 4) };
        self.early = if self.gives && self.late < -least { self.early.saturating_add(1) } else { 0 };
        let missed = if self.said > 0 && (self.late > least || self.early >= calls) { self.late.round() as i64 } else { 0 };
        self.late -= missed as f64;
        self.index = self.index.saturating_add_signed(missed);
        missed
    }
}

struct Listen {
    channels: usize,
    clock: Clock,
    faults: Arc<Faults>,
    shared: Arc<Shared>,
    stamps: Producer<Stamp>,
    monitor: Producer<f32>,
    given: u64, // frames for the headphones
    asked: Consumer<Option<Box<Catch>>>,
    trash: Producer<Trash>,
    catch: Option<Box<Catch>>,
}

impl Listen {
    fn run(&mut self, data: &[f32], time: u64) {
        let frames = data.len() / self.channels;
        let gap = self.faults.new_gap[0].swap(false, Relaxed);
        let missed = self.clock.missed(time, frames, gap);
        let _ = self.stamps.push((self.clock.index, time));
        while let Ok(next) = self.asked.pop() {
            if let Some(old) = std::mem::replace(&mut self.catch, next) {
                throw(&mut self.trash, Trash::Catch(old));
            }
            if let Some(catch) = &self.catch {
                catch.first.store(self.clock.index, Release);
            }
        }
        for (number, place) in self.shared.inputs.iter().enumerate().take(self.channels) {
            raise(place, data.iter().skip(number).step_by(self.channels).fold(0.0, |peak, sample| peak.max(sample.abs())));
        }
        if let Ok(chunk) = self.monitor.write_chunk_uninit(data.len()) {
            chunk.fill_from_iter(data.iter().copied());
            self.given += frames as u64;
        }
        if let Some(catch) = &mut self.catch {
            if catch.frames + catch.pending > 0 {
                catch.pending += missed.max(0) as u64;
            }
            let (inputs, channels) = (std::mem::take(&mut catch.inputs), self.channels);
            let width = inputs.len();
            catch.inputs = inputs;
            let mut places = [0usize; MAX_INPUTS];
            for (place, input) in places.iter_mut().zip(&catch.inputs) {
                *place = *input as usize;
            }
            catch.push(frames, data.chunks_exact(channels).flat_map(|frame| places[..width].iter().map(|place| frame[*place])));
        }
        self.clock.index += frames as u64;
        self.shared.fed.store(self.clock.index as i64 - self.given as i64, Release);
    }
}

/// Waits until it is so, and no longer than so many seconds.
fn patience(most: f64, so: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs_f64(most);
    while !so() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn throw(trash: &mut Producer<Trash>, what: Trash) {
    if let Err(rtrb::PushError::Full(what)) = trash.push(what) {
        std::mem::forget(what);
    }
}

struct Speak {
    channels: usize,
    clock: Clock,
    faults: Arc<Faults>,
    shared: Arc<Shared>,
    stamps: Producer<Stamp>,
    ticks: Producer<Tick>,
    monitor: Consumer<f32>,
    taken: u64, // frames of the monitor
    ins: usize,
    primed: bool,
    heard: Vec<f32>, // the monitored inputs of this block
    told: Consumer<Tell>,
    trash: Producer<Trash>,
    scene: Box<Scene>,
    next: Option<Box<Scene>>,
    elapsed: i64,
    waits: usize, // for so many frames nothing is heard, and the music does not go on
    fade: f32,
    stopping: bool,
    falls: bool, // the music goes down, because it begins anew in a moment
    dip: f32,
    starts: bool, // the band begins as soon as the song does
    before: Option<(Route, i64)>, // of the music that went on in another scene: its way, and when that one began
    click: (bool, f32),
    ringing: Option<(usize, bool)>,
    phones: Phones,
    talking: bool,
    open: f32, // how far the microphone at the desk is open
    probe: Option<(Box<[f32]>, usize)>,
    band: Band,
    synth: [[f32; BLOCK]; 4], // the keys and the band, both sides, before the mixer
    levels: [f32; 2],
    wanted: [f32; 2],
    part: Part,
    catch: Option<Box<Catch>>,
}

impl Speak {
    fn run(&mut self, data: &mut [f32], time: u64) {
        let began = Instant::now();
        let frames = data.len() / self.channels;
        let gap = self.faults.new_gap[1].swap(false, Relaxed);
        // The singer did not stand still. What could not be heard is skipped, and when the card threw something away the
        // music waits until its time has come. So the song stays with the voice.
        let missed = self.clock.missed(time, frames, gap) - self.waits as i64;
        self.waits = missed.min(0).unsigned_abs() as usize;
        let missed = missed.max(0) as usize;
        self.shared.skipped.fetch_add(missed as u64, Relaxed);
        if missed > 0 && self.clock.quiet {
            self.faults.gaps[1].fetch_add(1, Relaxed);
        }
        if missed > 0 && self.scene.playing {
            self.elapsed += missed as i64;
            self.scene.owed.iter_mut().for_each(|owed| *owed += missed);
        }
        if let Some(catch) = &mut self.catch && catch.frames + catch.pending > 0 {
            catch.pending += missed as u64;
        }
        let _ = self.stamps.push((self.clock.index, time));
        while let Ok(told) = self.told.pop() {
            self.obey(told);
        }
        self.hear(frames);
        self.shared.most.fetch_max(frames as u32, Relaxed);
        let mut done = self.waits.min(frames);
        self.waits -= done;
        data[..done * self.channels].fill(0.0);
        if done > 0 {
            self.fade = 0.0; // and rises again
        }
        while done < frames {
            let now = self.clock.index + done as u64;
            let mut count = (frames - done).min(BLOCK);
            if let Some(next) = &self.next {
                let when = next.when.unwrap_or(now);
                if when <= now {
                    self.change(now);
                } else {
                    let left = (when - now) as usize;
                    self.falls = next.stops && left <= DIP;
                    count = count.min(if next.stops && left > DIP { left - DIP } else { left });
                }
            }
            if self.scene.playing {
                // Not over the place where the song begins, or where a loop goes back.
                count = count.min(if self.elapsed < 0 { -self.elapsed } else { self.scene.route.place(self.elapsed).1.max(1) } as usize);
            }
            if self.starts && self.elapsed >= 0 {
                self.starts = false;
                self.band.obey(Play::Start(self.part));
            }
            self.conduct(done, count, time);
            let [mix, cue] = self.block(done, count, now);
            let own = self.own();
            for index in 0..count {
                let frame = &mut data[(done + index) * self.channels..][..self.channels];
                frame.fill(0.0);
                if self.channels == 1 {
                    frame[0] = (mix[0][index] + mix[1][index]) * 0.5;
                } else {
                    (frame[0], frame[1]) = (mix[0][index], mix[1][index]);
                }
                if let Some(own) = own {
                    (frame[own], frame[own + 1]) = (cue[0][index], cue[1][index]);
                }
            }
            done += count;
        }
        for patch in self.scene.patches.iter().chain([&self.scene.whole]).flatten() {
            patch.wake();
        }
        self.clock.index += frames as u64;
        self.shared.there.tell(self.clock.index, self.scene.route.place(self.elapsed.max(0)).0 - self.waits as i64);
        if self.shared.playing.swap(self.scene.playing, AcqRel) && !self.scene.playing {
            let _ = self.ticks.push((0, None));
        }
        let (root, kind) = self.band.chord().map_or((15, 0), |(root, kind)| (root as u32, kind as u32));
        self.shared.band.store(self.band.playing as u32 | (self.band.part as u32) << 1 | root << 4 | kind << 8, Relaxed);
        self.shared.beat.store(self.band.beat().to_bits(), Relaxed);
        let part = began.elapsed().as_secs_f64() / (frames as f64 / self.clock.rate);
        raise(&self.shared.load, part as f32);
    }

    /// Where the singer's own mix goes, when there is one and the card has these outputs.
    fn own(&self) -> Option<usize> {
        self.phones.output.map(usize::from).filter(|output| *output >= 2 && output + 2 <= self.channels && self.scene.cue.is_some())
    }

    fn obey(&mut self, told: Tell) {
        match told {
            Tell::Play(play) => {
                if let Some(old) = self.band.obey(play) {
                    throw(&mut self.trash, Trash::Style(old));
                }
                if let (Some(bytes), Some(catch)) = (self.band.played.take(), &mut self.catch) {
                    catch.note(bytes);
                }
            }
            Tell::Mark(number) => {
                if let Some(catch) = &mut self.catch {
                    let [high, low] = number.to_be_bytes();
                    catch.note([MARK, high, low]);
                }
            }
            Tell::Levels(levels, part) => (self.wanted, self.part) = (levels, part),
            Tell::Catch(catch) => {
                if let Some(old) = std::mem::replace(&mut self.catch, catch) {
                    throw(&mut self.trash, Trash::Catch(old));
                }
                if let Some(catch) = &mut self.catch {
                    catch.first.store(self.clock.index + self.waits as u64, Release);
                    self.band.held().into_iter().flatten().for_each(|bytes| catch.note(bytes));
                }
            }
            Tell::Scene(scene) => {
                if let Some(old) = self.next.replace(scene) {
                    throw(&mut self.trash, Trash::Scene(old));
                }
            }
            Tell::Stop => {
                if let Some(old) = self.next.take() {
                    throw(&mut self.trash, Trash::Scene(old));
                }
                self.stopping = self.scene.playing;
                if !self.stopping {
                    self.shared.ended.store(SILENT, Release);
                }
                (self.falls, self.starts) = (false, false);
            }
            Tell::Strip(track, strip) => {
                for scene in [Some(&mut self.scene), self.next.as_mut()].into_iter().flatten() {
                    if let Some(channel) = scene.mixer.channels.get_mut(track) {
                        channel.set(strip);
                    }
                }
            }
            Tell::Master(master, tempo) => {
                for scene in [Some(&mut self.scene), self.next.as_mut()].into_iter().flatten() {
                    scene.mixer.set_master(master, tempo);
                    if let Some(cue) = &mut scene.cue {
                        cue.set_master(master, tempo);
                    }
                    scene.tempo = tempo;
                }
            }
            Tell::Click(on, volume) => self.click = (on, volume),
            Tell::Phones(phones) => self.phones = phones,
            Tell::Cue(track, level) => {
                for scene in [Some(&mut self.scene), self.next.as_mut()].into_iter().flatten() {
                    if let Some(place) = scene.cue.as_mut().and_then(|cue| cue.levels.get_mut(track)) {
                        *place = level;
                    }
                }
            }
            Tell::Talk(on) => self.talking = on,
            Tell::Patch(place, mut patch) => {
                let scene = self.next.as_mut().unwrap_or(&mut self.scene);
                let old = if place == scene.patches.len() { Some(&mut scene.whole) } else { scene.patches.get_mut(place) };
                if let Some(Some(old)) = old && old.delay() == patch.delay() {
                    patch.take_over(old);
                    std::mem::swap(old, &mut patch);
                }
                throw(&mut self.trash, Trash::Patch(patch));
            }
            Tell::Probe(sound) => {
                if let Some((old, _)) = self.probe.replace((sound, 0)) {
                    throw(&mut self.trash, Trash::Probe(old));
                }
            }
        }
    }

    fn change(&mut self, now: u64) {
        let Some(mut next) = self.next.take() else { return };
        if next.keep && next.mixer.channels.len() == self.scene.mixer.channels.len() {
            std::mem::swap(&mut next.mixer, &mut self.scene.mixer);
            for index in 0..next.mixer.channels.len() {
                let settings = self.scene.mixer.channels[index].settings;
                next.mixer.channels[index].set(settings);
            }
            let (master, tempo) = self.scene.mixer.settings();
            next.mixer.set_master(master, tempo);
            if let (Some(new), Some(old)) = (&mut next.cue, &mut self.scene.cue) && new.levels.len() == old.levels.len() {
                std::mem::swap(new, old);
                std::mem::swap(&mut new.levels, &mut old.levels);
                new.set_master(master, tempo);
            }
        }
        // What is on its way through plug-ins comes out in the new scene too.
        for new in next.patches.iter_mut().chain([&mut next.whole]).flatten() {
            if let Some(old) = self.scene.patches.iter_mut().chain([&mut self.scene.whole]).flatten().find(|old| old.key == new.key) {
                new.take_over(old);
            }
        }
        if let (Some(new), Some(old)) = (&mut next.held, &mut self.scene.held) && new.frames() == old.frames() {
            std::mem::swap(new, old);
        }
        // When it came too late, what should have been heard by now is skipped.
        let late = (now - next.when.unwrap_or(now)) as usize;
        self.before = (self.scene.playing && next.playing && !next.stops).then_some((self.scene.route, self.elapsed - late as i64));
        next.owed.iter_mut().for_each(|owed| *owed = late);
        self.elapsed = late as i64 - next.lead;
        next.began.store((now as i64 - self.elapsed) as u64, Release);
        self.fade = if next.playing { 1.0 } else { 0.0 };
        (self.stopping, self.falls) = (false, false);
        self.starts = next.playing && next.band && !(self.scene.playing && self.scene.band && !self.starts);
        let old = std::mem::replace(&mut self.scene, next);
        throw(&mut self.trash, Trash::Scene(old));
    }

    /// Takes what the microphones heard since the last call. It stays as close behind them as the card allows.
    fn hear(&mut self, frames: usize) {
        let size = frames * self.ins;
        let room = self.heard.len();
        self.heard[..size.min(room)].fill(0.0);
        if size == 0 || size > self.heard.len() {
            return;
        }
        let waiting = self.monitor.slots();
        if waiting < size {
            self.primed = false;
        } else if !self.primed || waiting > size * 4 {
            let extra = (waiting - size) / self.ins * self.ins;
            if let Ok(chunk) = self.monitor.read_chunk(extra) {
                chunk.commit_all();
                self.taken += (extra / self.ins) as u64;
            }
            self.primed = true;
        }
        if self.primed && let Ok(chunk) = self.monitor.read_chunk(size) {
            self.shared.behind.store(self.clock.index as i64 - self.taken as i64 - self.shared.fed.load(Acquire), Release);
            self.taken += frames as u64;
            for (place, sample) in self.heard.iter_mut().zip(chunk) {
                *place = sample;
            }
        }
    }

    /// Counts the ticks of the KORG: twenty-four in a beat, each for the moment when its place in the song is heard.
    fn conduct(&mut self, done: usize, count: usize, time: u64) {
        let (scene, rate) = (&self.scene, self.clock.rate);
        if !scene.playing || self.elapsed < 0 {
            return;
        }
        let (place, pace) = (scene.route.place(self.elapsed).0, scene.tempo * 24.0 / 60.0 / rate);
        let number = |place: i64| (place as f64 * pace - 1e-6).ceil() as i64;
        let delay = scene.mixer.delay() + scene.whole.as_ref().map_or(0, |patch| patch.delay());
        for tick in number(place).max(0)..number(place + count as i64) {
            let frames = (done + delay) as f64 + tick as f64 / pace - place as f64;
            let _ = self.ticks.push((time + (frames.max(0.0) * 1e9 / rate) as u64, Some(tick)));
        }
    }

    /// The keys and the band. What they play is recorded as it is heard here, so it needs no correction.
    fn perform(&mut self, count: usize) {
        let pace = self.scene.tempo / 60.0 / self.clock.rate;
        // Before the beginning it stands there and waits.
        let song = self.scene.playing.then(|| (self.scene.route.place(self.elapsed.max(0)).0 as f64 * pace, if self.elapsed < 0 { 0.0 } else { pace }));
        for side in &mut self.synth {
            side[..count].fill(0.0);
        }
        let [a, b, c, d] = &mut self.synth;
        self.band.run([&mut a[..count], &mut b[..count]], [&mut c[..count], &mut d[..count]], song);
        for (number, side) in self.synth.iter_mut().enumerate() {
            let (level, wanted) = (self.levels[number / 2], self.wanted[number / 2]);
            for (index, sample) in side[..count].iter_mut().enumerate() {
                *sample *= level + (wanted - level) * (index + 1) as f32 / count as f32;
            }
        }
        self.levels = self.wanted;
        if let Some(catch) = &mut self.catch {
            let (synth, width) = (&self.synth, catch.inputs.len().min(4));
            let mut places = [0usize; 4];
            for (place, input) in places.iter_mut().zip(&catch.inputs) {
                *place = (*input - OWN) as usize;
            }
            catch.push(count, (0..count).flat_map(|index| places[..width].iter().map(move |place| synth[*place][index])));
        }
    }

    /// What comes out of the loudspeakers, and what the singer hears whose headphones have outputs of their own.
    fn block(&mut self, done: usize, count: usize, now: u64) -> [Stereo; 2] {
        self.perform(count);
        let own = self.own().is_some();
        let Speak { scene, shared, heard, ins, synth, phones, .. } = self;
        let mut straight = [true; 2]; // whether the keys and the band go past the tracks
        let (mut mix, mut cue) = (QUIET, QUIET);
        scene.mixer.begin(&mut mix);
        if let Some(own) = &mut scene.cue {
            own.begin(&mut cue);
        }
        let target = if self.stopping { 0.0 } else { 1.0 };
        let mut late = false;
        for track in 0..scene.tapes.len() {
            let mut block = QUIET;
            if scene.playing {
                let tape = &mut scene.tapes[track];
                let skip = scene.owed[track].min(tape.slots());
                if skip > 0 && let Ok(chunk) = tape.read_chunk(skip) {
                    chunk.commit_all();
                    scene.owed[track] -= skip;
                }
                let ready = if scene.owed[track] > 0 { 0 } else { tape.slots().min(count) };
                if let Ok(chunk) = tape.read_chunk(ready) {
                    for (index, frame) in chunk.into_iter().enumerate() {
                        let gain = self.fade + (target - self.fade) * (index + 1) as f32 / count as f32;
                        (block[0][index], block[1][index]) = (frame[0] * gain, frame[1] * gain);
                    }
                }
                if ready < count {
                    scene.owed[track] += count - ready;
                    late = true;
                }
            }
            if let Some((left, right)) = scene.monitors[track] && left >= OWN && right >= OWN {
                let (left, right) = ((left - OWN) as usize, (right - OWN) as usize);
                straight[left / 2] = false;
                for index in 0..count {
                    block[0][index] += synth[left][index];
                    block[1][index] += synth[right][index];
                }
            } else if let Some((left, right)) = scene.monitors[track] && *ins > left.max(right) as usize && (done + count) * *ins <= heard.len() {
                for index in 0..count {
                    let frame = &heard[(done + index) * *ins..][..*ins];
                    block[0][index] += frame[left as usize];
                    block[1][index] += frame[right as usize];
                }
            }
            scene.mixer.treat(track, &mut block, count);
            if let Some(patch) = &mut scene.patches[track] {
                // What goes in now is heard later, so it comes from a place that lies ahead.
                let ahead = self.elapsed + patch.delay() as i64;
                patch.run(&mut block, count, (scene.playing && ahead >= 0).then(|| scene.route.place(ahead).0), scene.mixer.channels[track].settings.bypass);
            }
            scene.mixer.add(track, &block, count, &mut mix);
            if let Some(own) = scene.cue.as_mut() {
                own.add(track, &block, count, &scene.mixer.channels[track].settings, &mut cue);
            }
            raise(&shared.peaks[track], scene.mixer.channels[track].peak);
            raise(&shared.squares[track], scene.mixer.channels[track].square);
        }
        for (number, side) in synth.iter().enumerate().filter(|(number, _)| straight[number / 2]) {
            for mix in [&mut mix, &mut cue] {
                for (place, sample) in mix[number % 2][..count].iter_mut().zip(side) {
                    *place += sample;
                }
            }
        }
        scene.mixer.gather(&mut mix, count);
        if let Some(patch) = &mut scene.whole {
            patch.run(&mut mix, count, (scene.playing && self.elapsed >= 0).then(|| scene.route.place(self.elapsed).0), false);
        }
        scene.mixer.finish(&mut mix, count);
        if let Some(own) = &mut scene.cue {
            own.finish(&mut cue, count, phones.volume);
            if let Some(held) = &mut scene.held {
                held.run(&mut cue, count);
            }
            raise(&shared.phones[0], own.peaks[0]);
            raise(&shared.phones[1], own.peaks[1]);
        }
        if self.falls || self.dip < 1.0 {
            for index in 0..count {
                self.dip = (self.dip + if self.falls { -1.0 } else { 1.0 } / DIP as f32).clamp(0.0, 1.0);
                mix.iter_mut().chain(&mut cue).for_each(|side| side[index] *= self.dip);
            }
        }
        raise(&shared.mix[0], scene.mixer.peaks[0]);
        raise(&shared.mix[1], scene.mixer.peaks[1]);
        raise(&shared.mix_square, scene.mixer.square);
        raise(&shared.reduction, scene.mixer.reduction());
        if late {
            shared.late.fetch_add(1, Relaxed);
        }
        let clicks = self.clicks(count);
        for (mix, hears) in [(&mut mix, !(own && self.phones.only_click)), (&mut cue, own)] {
            if hears && let Some(clicks) = &clicks {
                for side in mix.iter_mut() {
                    side[..count].iter_mut().zip(clicks).for_each(|(sample, click)| *sample += click);
                }
            }
        }
        self.speak(&mut mix, &mut cue, own, done, count);
        if let Some((sound, at)) = &mut self.probe {
            if *at == 0 {
                self.shared.probe.store(now, Release);
            }
            for index in 0..count.min(sound.len() - *at) {
                mix[0][index] += sound[*at + index];
                mix[1][index] += sound[*at + index];
            }
            *at = (*at + count).min(sound.len());
            if *at == sound.len() && let Some((old, _)) = self.probe.take() {
                throw(&mut self.trash, Trash::Probe(old));
            }
        }
        if self.scene.playing {
            self.fade = target;
            self.elapsed += count as i64;
            self.shared.position.store(self.scene.route.place(self.elapsed.max(0)).0, Release);
            if self.stopping {
                (self.scene.playing, self.stopping) = (false, false);
                self.shared.ended.store(self.elapsed, Release);
                if self.scene.band {
                    self.band.obey(Play::Stop);
                }
            }
        }
        [mix, cue]
    }

    /// The microphone at the desk, while its button is held. It is only heard: a recording takes the inputs as they
    /// come in. Meanwhile the music is softer, and what the desk hears most of all, so that nothing begins to howl.
    fn speak(&mut self, mix: &mut Stereo, cue: &mut Stereo, own: bool, done: usize, count: usize) {
        let target = if self.talking { 1.0 } else { 0.0 };
        let (start, step) = (self.open, 1.0 / (self.clock.rate as f32 * 0.02));
        if start == 0.0 && target == 0.0 {
            return;
        }
        let open = |index: usize| if target >= start { (start + step * (index + 1) as f32).min(1.0) } else { (start - step * (index + 1) as f32).max(0.0) };
        self.open = open(count - 1);
        let (ins, volume) = (self.ins, amplitude(self.phones.talk_volume));
        let voice = self.phones.talk.map(usize::from).filter(|input| *input < ins && (done + count) * ins <= self.heard.len());
        for index in 0..count {
            let open = open(index);
            let said = voice.map_or(0.0, |input| self.heard[(done + index) * ins + input] * volume * open);
            for side in 0..2 {
                mix[side][index] *= 1.0 - open * if own { 0.9 } else { 0.7 };
                cue[side][index] *= 1.0 - open * 0.7;
                let heard = if own { &mut *cue } else { &mut *mix };
                heard[side][index] = (heard[side][index] + said).clamp(-1.0, 1.0);
            }
        }
    }

    /// The metronome. It goes only to the headphones, never into a recording or an export.
    fn clicks(&mut self, count: usize) -> Option<[f32; BLOCK]> {
        let (scene, rate) = (&self.scene, self.clock.rate);
        let mut clicks = None;
        let (beat, volume) = (rate * 60.0 / scene.tempo, amplitude(self.click.1));
        // The music comes out this much later.
        let delay = scene.mixer.delay() as i64 + scene.whole.as_ref().map_or(0, |patch| patch.delay() as i64);
        for index in 0..count {
            // What is heard now was given before, maybe still in the scene before this one.
            let heard = self.elapsed + index as i64 - delay;
            let place = if heard >= 0 { Some(scene.route.place(heard).0) } else { self.before.filter(|before| before.1 + heard >= 0).map(|(route, began)| route.place(began + heard).0) };
            if scene.playing && let Some(place) = place {
                let number = (place as f64 / beat).ceil();
                if (number * beat).ceil() as i64 == place && (self.click.0 || place < scene.counted) {
                    self.ringing = Some((0, (number as i64).rem_euclid(scene.beats) == 0));
                }
            }
            if let Some((at, first)) = &mut self.ringing {
                let time = *at as f32 / rate as f32;
                clicks.get_or_insert([0.0; BLOCK])[index] = (time * if *first { 1760.0 } else { 1175.0 } * std::f32::consts::TAU).sin() * (-time * 90.0).exp() * volume * 0.5;
                *at += 1;
                if time > 0.08 {
                    self.ringing = None;
                }
            }
        }
        clicks
    }
}

// ---------------------------------------------------------------- the disk

/// One track, and how many frames before the others it is read, because it comes later out of its plug-ins.
struct Early(Tape, Producer<[f32; 2]>, i64);

struct Spool {
    tapes: Vec<Early>,
    route: Route,
    elapsed: i64,
    rises: bool, // the music begins here, and does not go on
}

impl Spool {
    /// Reads ahead as far as there is room, or up to so many frames. Says whether there was anything to do.
    fn fill(&mut self, most: i64) -> bool {
        const PIECE: usize = 4096;
        let start = self.elapsed;
        let (mut left, mut right) = ([0.0; PIECE], [0.0; PIECE]);
        while self.elapsed - start < most && self.tapes.iter().all(|Early(_, ring, _)| ring.slots() >= PIECE) && !self.tapes.is_empty() {
            for Early(tape, ring, early) in &mut self.tapes {
                let mut done = 0;
                while done < PIECE {
                    let at = self.elapsed + *early + done as i64;
                    let (place, straight) = if at < 0 { (i64::MIN, -at) } else { self.route.place(at) };
                    let count = straight.min((PIECE - done) as i64) as usize;
                    let (left, right) = (&mut left[done..done + count], &mut right[done..done + count]);
                    if at < 0 {
                        left.fill(0.0);
                        right.fill(0.0);
                    } else {
                        tape.read(place, left, right);
                    }
                    if self.rises && at < DIP as i64 {
                        for (index, (left, right)) in left.iter_mut().zip(right).enumerate() {
                            let gain = ((at + index as i64 + 1) as f32 / DIP as f32).clamp(0.0, 1.0);
                            (*left, *right) = (*left * gain, *right * gain);
                        }
                    }
                    done += count;
                }
                if let Ok(chunk) = ring.write_chunk_uninit(PIECE) {
                    chunk.fill_from_iter(left.iter().zip(&right).map(|(left, right)| [*left, *right]));
                }
            }
            self.elapsed += PIECE as i64;
        }
        self.elapsed > start
    }
}

fn read_ahead(spools: mpsc::Receiver<Option<Spool>>) {
    let mut spool: Option<Spool> = None;
    loop {
        match spools.recv_timeout(Duration::from_millis(if spool.is_some() { 4 } else { 1000 })) {
            Ok(next) => spool = next,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        if let Some(spool) = &mut spool {
            spool.fill(1 << 16);
        }
    }
}

/// What happened to the files of a recording.
#[derive(Default)]
struct Written {
    frames: u64,
    error: Option<&'static str>,
}

/// The notes of a recording: the files for them, and the two ways on which they come.
struct Notes {
    papers: Vec<Paper>,
    keys: Consumer<(u64, [u8; 3])>, // what the keys of the studio did
    said: mpsc::Receiver<(u64, Said)>, // how they were set, or what a KORG said
    voices: Vec<Voice>,
    settled: Instant,
}

impl Notes {
    /// With the other ends of the two ways.
    fn new(papers: Vec<Paper>) -> (Self, Producer<(u64, [u8; 3])>, mpsc::Sender<(u64, Said)>) {
        let ((pressed, keys), (tells, said)) = (RingBuffer::new(1 << 14), mpsc::channel());
        (Notes { papers, keys, said, voices: vec![], settled: Instant::now() }, pressed, tells)
    }

    fn add(&mut self, frame: u64, said: Said) {
        self.papers.iter_mut().for_each(|paper| paper.add(frame, said.clone()));
    }

    fn hear(&mut self) {
        while let Ok((frame, said)) = self.said.try_recv() {
            let Said::Voice(voice) = said else {
                self.add(frame, said);
                continue;
            };
            // The first one holds from the beginning on, and every other one from its mark on.
            if self.voices.is_empty() {
                self.add(0, Said::Voice(voice.clone()));
            }
            self.voices.push(voice);
        }
    }

    /// Takes what came since the last time.
    fn gather(&mut self) {
        while let Ok((frame, bytes)) = self.keys.pop() {
            self.hear(); // how the keys are set was told before its mark
            if bytes[0] != MARK {
                self.add(frame, Said::Message(bytes.into()));
            } else if let Some(voice) = self.voices.get(u16::from_be_bytes([bytes[1], bytes[2]]) as usize) {
                self.add(frame, Said::Voice(voice.clone()));
            }
        }
        self.hear();
    }

    /// Puts them on the disk now and then. A recording does not stop when that fails: its sound is worth more.
    fn settle(&mut self, now: u64) {
        let rest = if self.papers.iter().any(Paper::long) { 10 } else { 1 };
        if self.settled.elapsed() > Duration::from_secs(rest) {
            self.papers.iter_mut().for_each(|paper| drop(paper.settle(now)));
            self.settled = Instant::now();
        }
    }
}

/// Writes until the sound card's side is gone. A file that fails keeps what it already has.
fn write_behind(mut ring: Consumer<f32>, mut gaps: Consumer<(u64, u64)>, mut writers: Vec<(Writer, PathBuf, Vec<usize>)>, mut notes: Notes, width: usize, trouble: Arc<AtomicBool>) -> Written {
    let (mut result, mut together, mut taken, mut settled, mut turn) = (Written::default(), vec![], 0u64, Instant::now(), 0);
    let count = writers.len().max(1);
    let mut write = |writers: &mut Vec<(Writer, PathBuf, Vec<usize>)>, samples: &[f32], result: &mut Written| {
        for (writer, _, places) in writers.iter_mut() {
            together.clear();
            together.extend(samples.chunks_exact(width).flat_map(|frame| places.iter().map(|place| frame[*place])));
            if let Err(error) = writer.write(&together) {
                result.error = Some(if error.kind() == std::io::ErrorKind::StorageFull || error.raw_os_error() == Some(28) { "disk_full" } else { "disk" });
            } else if writer.full() {
                result.error = Some("too_long");
            }
        }
        result.frames += (samples.len() / width) as u64;
    };
    let mut gap = None;
    while result.error.is_none() {
        let (gone, waiting) = (ring.is_abandoned(), ring.slots() / width);
        gap = gap.or_else(|| gaps.pop().ok());
        if let Some((after, lost)) = gap && after == taken {
            // Silence where samples are missing, so that everything after them stays in its place.
            let silence = vec![0.0; width * 4096];
            for part in (0..lost).step_by(4096) {
                write(&mut writers, &silence[..(lost - part).min(4096) as usize * width], &mut result);
            }
            gap = None;
            continue;
        }
        let until = gap.map_or(u64::MAX, |(after, _)| after - taken);
        let frames = (waiting as u64).min(until).min(1 << 15) as usize;
        if frames == 0 {
            if gone && ring.is_empty() && gaps.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        } else if let Ok(chunk) = ring.read_chunk(frames * width) {
            let (first, second) = chunk.as_slices();
            let samples = if second.is_empty() { std::borrow::Cow::Borrowed(first) } else { [first, second].concat().into() };
            write(&mut writers, &samples, &mut result);
            drop(samples);
            chunk.commit_all();
            taken += frames as u64;
        }
        notes.gather();
        notes.settle(result.frames);
        // Every file is brought up to date once a second, one after the other.
        if settled.elapsed() > Duration::from_secs(1) / count as u32 {
            if writers[turn % count].0.settle().is_err() && result.error.is_none() {
                result.error = Some("disk");
            }
            (settled, turn) = (Instant::now(), turn + 1);
        }
    }
    if result.error.is_some() {
        trouble.store(true, Release);
    }
    notes.gather();
    notes.papers.iter_mut().for_each(|paper| drop(paper.finish(result.frames)));
    let mut frames = u64::MAX;
    for (writer, path, _) in writers {
        let whole = if result.error.is_some() { drop(writer); repair(&path) } else { writer.finish().or_else(|_| repair(&path)) };
        frames = frames.min(whole.unwrap_or(0));
    }
    result.frames = frames.min(result.frames);
    result
}

// ---------------------------------------------------------------- the engine

/// Files that begin together: those of the microphones, or those of the keys and the band.
struct Roll {
    own: bool,         // played by the studio itself, not heard by the card
    reels: Vec<usize>, // which of the ones that were asked for
    first: Arc<AtomicU64>,
    taken: Arc<AtomicU64>,
    slow: Arc<AtomicU64>,
    writer: JoinHandle<Written>,
    trouble: Arc<AtomicBool>,
    shift: i64,
    ahead: i64, // the elapsed time of the first recorded frame
    notes: Option<mpsc::Sender<(u64, Said)>>,
    voices: Vec<Voice>, // how the keys were set since it began
    begun: bool, // it is written down how the KORG was set
}

struct Recording {
    rolls: Vec<Roll>,
    count: usize,
    began: Arc<AtomicU64>,
    told: bool,
    gaps: [u32; 2],
    late: u32,
    asked: Instant,
}

impl Recording {
    /// For each file that was asked for, in the same order.
    fn aheads(&self) -> Vec<i64> {
        (0..self.count).map(|reel| self.rolls.iter().find(|roll| roll.reels.contains(&reel)).map_or(0, |roll| roll.ahead)).collect()
    }
}

struct Device {
    open: Open,
    wish: Wish,
    extra: i64,
    tell: Producer<Tell>,
    ask: Producer<Option<Box<Catch>>>,
    trash: [Consumer<Trash>; 2],
    stamps: [Consumer<Stamp>; 2],
    recent: [VecDeque<Stamp>; 2],
    faults: Arc<Faults>,
    shared: Arc<Shared>,
    alive: (u64, Instant),
    inputs: u16,
}

/// An instrument or a drum kit that somebody made. It is read by a thread of its own, which can take a moment.
#[derive(Default)]
struct OwnSounds {
    asked: Option<Own>,
    number: u64, // of the last time it was asked for
    ready: Option<Arc<Loaded>>,
    loading: bool,
}

struct Ready {
    slot: usize,
    number: u64,
    loaded: Loaded,
    missing: usize, // sounds that could not be read
}

pub struct Engine {
    faster: f64,
    test: bool,
    say: Box<dyn FnMut(Value) + Send>,
    device: Option<Device>,
    wanted: Option<(Wish, i64)>, // a card that was lost and is looked for
    tried: Instant,
    cards: [String; 2], // what was there when the cards were listed, and a moment ago
    looked: Instant,
    ticked: Instant,
    song: Song,
    click: (bool, f32),
    phones: Phones,
    talking: bool,
    spools: mpsc::Sender<Option<Spool>>,
    route: Route,
    counted: i64,
    until: Option<i64>,
    rewind: bool,
    recording: Option<Recording>,
    said: Instant,
    keys: Keys,
    own: [OwnSounds; 2], // of the keys and of the drums
    named: Option<String>, // the number of the instrument that the keys play, when it is an own one
    used: Vec<Arc<Loaded>>, // all that the sound card's thread may still hold
    loads: (mpsc::Sender<Ready>, mpsc::Receiver<Ready>),
    band: bool, // it goes with what is played now
    wires: Option<Wires>,
    korg: BTreeMap<(u8, u8), Vec<u8>>, // what its channels were told last, besides notes
    ticks: Option<Consumer<Tick>>, // of the card that was opened last, until the wires follow them
    racks: Racks,
    placed: Vec<Placed>, // as the card's thread was told last
    refits: bool,        // it is not right any more
}

/// Which process with plug-ins a track has, and by how many frames it comes later out of it.
type Placed = Option<(u64, usize)>;

fn chosen(slot: usize, loaded: Option<Arc<Loaded>>) -> Play {
    if slot == 0 { Play::Own(loaded) } else { Play::Kit(loaded) }
}

impl Engine {
    /// faster: how many times faster than real the test card runs. Zero: there is no test card.
    pub fn new(faster: f64, say: Box<dyn FnMut(Value) + Send>) -> Self {
        let (spools, receiver) = mpsc::channel();
        std::thread::spawn(move || read_ahead(receiver));
        Engine {
            faster: if faster > 0.0 { faster } else { 1.0 },
            test: faster > 0.0,
            say,
            device: None,
            wanted: None,
            tried: Instant::now(),
            cards: Default::default(),
            looked: Instant::now(),
            ticked: Instant::now(),
            song: Song::default(),
            click: (false, -12.0),
            phones: Phones::default(),
            talking: false,
            spools,
            route: Route::new(0, None),
            counted: i64::MIN,
            until: None,
            rewind: false,
            recording: None,
            said: Instant::now(),
            keys: Keys::default(),
            own: Default::default(),
            named: None,
            used: vec![],
            loads: mpsc::channel(),
            band: false,
            wires: None,
            korg: BTreeMap::new(),
            ticks: None,
            racks: Racks::default(),
            placed: vec![None],
            refits: false,
        }
    }

    /// What came in from a MIDI device, and when.
    fn midi(&mut self, from: &str, bytes: &[u8], time: u64) {
        let Some(wires) = &self.wires else { return };
        let (plays, korg, channel) = (wires.plays(from), wires.is_korg(from), wires.channel());
        if plays && let Some(touch) = Touch::from_midi(bytes, channel) {
            self.tell(Tell::Play(touch.play()));
        }
        if korg {
            self.write_down(bytes, time);
        }
        // Notes of the KORG are its own; what it chooses and what it says about itself is shown.
        if korg && !matches!(bytes[0] & 0xF0, 0x80 | 0x90 | 0xA0 | 0xD0 | 0xE0) {
            (self.say)(json!({"is": "korg", "bytes": bytes}));
        }
    }

    /// What the KORG plays while its sound is recorded, at the place where it is heard in the recording.
    fn write_down(&mut self, bytes: &[u8], time: u64) {
        let whole = bytes.len() == if matches!(bytes[0] & 0xF0, 0xC0 | 0xD0) { 2 } else { 3 };
        if !(0x80..0xF0).contains(&bytes[0]) || !whole {
            return;
        }
        self.begin_notes();
        let rate = self.device.as_ref().map_or(0.0, |device| device.wish.rate as f64);
        let began = self.starts().map(|starts| starts[0]);
        let roll = self.recording.as_ref().and_then(|recording| recording.rolls.iter().find(|roll| roll.begun));
        if let (Some(roll), Some(began)) = (roll, began) {
            let frame = ((time as f64 - began) * rate / 1e9).round() as i64 - roll.first.load(Acquire) as i64;
            if let (Ok(frame), Some(notes)) = (u64::try_from(frame), &roll.notes) {
                let _ = notes.send((frame, Said::Message(bytes.into())));
            }
        }
        // Its sounds, its volumes and its pedals hold until it says something else.
        match bytes[0] & 0xF0 {
            0xB0 if bytes[1] < 120 => drop(self.korg.insert((bytes[0], bytes[1]), bytes.into())),
            0xC0..=0xE0 => drop(self.korg.insert((bytes[0], 0), bytes.into())),
            _ => {}
        }
    }

    /// As soon as the recording of a KORG has begun, it is written down how the KORG was set.
    fn begin_notes(&mut self) {
        for roll in self.recording.iter_mut().flat_map(|recording| &mut recording.rolls).filter(|roll| !roll.own && !roll.begun && roll.first.load(Acquire) != u64::MAX) {
            roll.begun = true;
            for bytes in self.korg.values() {
                let _ = roll.notes.as_ref().map(|notes| notes.send((0, Said::Message(bytes.clone()))));
            }
        }
    }

    /// While the keys are recorded, it is written down when they are set anew.
    fn mark(&mut self) {
        let voice = self.keys.voice(self.named.clone());
        let Some(roll) = self.recording.iter_mut().flat_map(|recording| &mut recording.rolls).find(|roll| roll.own) else { return };
        if roll.voices.last() == Some(&voice) || roll.voices.len() > u16::MAX as usize {
            return;
        }
        let _ = roll.notes.as_ref().map(|notes| notes.send((0, Said::Voice(voice.clone()))));
        roll.voices.push(voice);
        let number = (roll.voices.len() - 1) as u16;
        self.tell(Tell::Mark(number));
    }

    pub fn ask(&mut self, ask: Ask) {
        let result = match ask {
            Ask::Keys(keys) => {
                for tell in keys.plays(Some(&self.keys)) {
                    self.tell(tell);
                }
                self.keys = keys;
                self.mark();
                Ok(())
            }
            Ask::Own { keys, kit } => {
                self.load(0, keys);
                self.load(1, kit);
                Ok(())
            }
            Ask::Touch { touch } => {
                self.tell(Tell::Play(touch.play()));
                Ok(())
            }
            Ask::Wires(wish) => {
                if self.wires.as_mut().is_some_and(|wires| wires.wish(wish)) {
                    self.tell(Tell::Play(Play::Quiet));
                }
                Ok(())
            }
            Ask::Send { bytes } => self.wires.as_ref().ok_or("no_korg").and_then(|wires| wires.send(&bytes)),
            Ask::Cards => {
                self.cards = [card::there(), card::there()];
                let cards = card::list(self.test);
                (self.say)(json!({"is": "cards", "cards": cards}));
                Ok(())
            }
            Ask::Open { input, output, outputs, rate, buffer, extra } => {
                self.close(None);
                self.wanted = None;
                self.open_card(Wish { input, output, rate, buffer, most: 64, outputs }, extra)
            }
            Ask::Close => {
                self.close(None);
                self.wanted = None;
                (self.say)(json!({"is": "closed"}));
                Ok(())
            }
            Ask::Song(song) => self.change_song(song),
            Ask::Strip { track, strip } => {
                if let Some(line) = self.song.tracks.get_mut(track) {
                    line.strip = strip;
                    self.tell(Tell::Strip(track, strip));
                }
                Ok(())
            }
            Ask::Master { mut master, tempo } => {
                if self.recording.is_some() {
                    // The limiter delays the music; that must not change under a recording.
                    master.limit = self.song.master.limit;
                }
                (self.song.master, self.song.tempo) = (master, tempo);
                self.racks.tempo(tempo);
                self.tell(Tell::Master(master, tempo));
                Ok(())
            }
            Ask::Click { on, volume } => {
                self.click = (on, volume);
                self.tell(Tell::Click(on, volume));
                Ok(())
            }
            Ask::Phones(phones) => {
                let new = phones.output.is_some() != self.phones.output.is_some();
                self.phones = phones;
                self.tell(Tell::Phones(phones));
                // The singer's own mix is made with the song.
                if new { self.renew(true) } else { Ok(()) }
            }
            Ask::Cue { track, level } => {
                if let Some(line) = self.song.tracks.get_mut(track) {
                    line.cue = level;
                    self.tell(Tell::Cue(track, level));
                }
                Ok(())
            }
            Ask::Turn { plug, knob, value, serial } => {
                self.racks.turn(plug, knob, value, serial);
                Ok(())
            }
            Ask::Wet { plug, wet } => {
                self.song.tracks.iter_mut().flat_map(|line| &mut line.plugs).chain(&mut self.song.plugs).filter(|fitted| fitted.id == plug).for_each(|fitted| fitted.wet = wet);
                self.racks.wet(plug, wet);
                Ok(())
            }
            Ask::Again { plug } => {
                self.racks.again(plug);
                Ok(())
            }
            Ask::Talk { on } => {
                self.talking = on;
                self.tell(Tell::Talk(on));
                Ok(())
            }
            Ask::Play { from, counted, around, until, reels } => self.play(from, counted, around, until, reels),
            Ask::Stop => {
                self.stop(None);
                Ok(())
            }
            Ask::Rewind => {
                self.rewind = true;
                Ok(())
            }
            Ask::Measure { input } => self.measure(input),
            Ask::Unplug => {
                if let Some(device) = &self.device && device.wish.output == card::TEST_CARD {
                    device.faults.lost.store(true, Relaxed);
                }
                Ok(())
            }
        };
        if let Err(error) = result {
            (self.say)(json!({"is": "refused", "error": error}));
        }
    }

    /// Reads an instrument, or goes back to the sounds of the studio. Until it is ready the one before is played.
    fn load(&mut self, slot: usize, asked: Option<Own>) {
        let own = &mut self.own[slot];
        if own.asked == asked {
            return;
        }
        (own.number, own.loading) = (own.number + 1, asked.is_some());
        own.asked = asked.clone();
        let Some(asked) = asked else {
            own.ready = None;
            self.tell(Tell::Play(chosen(slot, None)));
            return self.name(slot, None);
        };
        let (number, known, ready) = (own.number, self.used.clone(), self.loads.0.clone());
        std::thread::spawn(move || {
            let (loaded, missing) = Loaded::new(&asked, &known);
            let _ = ready.send(Ready { slot, number, loaded, missing });
        });
    }

    /// The keys play another instrument from now on.
    fn name(&mut self, slot: usize, own: Option<String>) {
        if slot == 0 {
            self.named = own;
            self.mark();
        }
    }

    fn loaded(&mut self) {
        while let Ok(Ready { slot, number, loaded, missing }) = self.loads.1.try_recv() {
            if number != self.own[slot].number {
                continue; // another one was chosen meanwhile
            }
            let loaded = Arc::new(loaded);
            self.used.push(loaded.clone());
            (self.own[slot].ready, self.own[slot].loading) = (Some(loaded.clone()), false);
            self.tell(Tell::Play(chosen(slot, Some(loaded))));
            self.name(slot, self.keys.own.clone());
            if missing > 0 {
                (self.say)(json!({"is": "sounds_missing", "count": missing}));
            }
        }
        // Whatever nobody else holds any more is thrown away here, and not in the sound card's thread.
        self.used.retain(|loaded| Arc::strong_count(loaded) > 1);
    }

    fn tell(&mut self, told: Tell) {
        if let Some(device) = &mut self.device {
            // The ring holds a thousand; it is only full when the card stopped, and that is seen elsewhere.
            let _ = device.tell.push(told);
        }
    }

    /// Some cards cannot use all of their inputs with every rate and buffer. Then it is opened with two.
    fn open_card(&mut self, wish: Wish, extra: i64) -> Result<(), &'static str> {
        match self.open(wish.clone(), extra) {
            Err("card_settings") if wish.input.is_some() => self.open(Wish { most: 2, ..wish }, extra),
            result => result,
        }
    }

    fn open(&mut self, wish: Wish, extra: i64) -> Result<(), &'static str> {
        let shared = Arc::new(Shared::new(self.route.start.max(0)));
        let faults = Arc::new(Faults::default());
        let (tell, told) = RingBuffer::new(1024);
        let (ask, asked) = RingBuffer::new(16);
        let (in_trash, trash_a) = RingBuffer::new(64);
        let (out_trash, trash_b) = RingBuffer::new(256);
        let (in_stamps, stamps_a) = RingBuffer::new(4096);
        let (out_stamps, stamps_b) = RingBuffer::new(4096);
        let (to_korg, ticks) = RingBuffer::new(4096);
        self.placed = self.chains(wish.rate, wish.buffer as usize, false);
        let (scene, rate) = (Box::new(self.scene(wish.rate, vec![], false)), wish.rate as f64);
        let (calls, click, phones, talking) = ((faults.clone(), shared.clone()), self.click, self.phones, self.talking);
        let (band, mut settings, part) = (Band::new(wish.rate), self.keys.plays(None), self.keys.part);
        settings.extend(self.own.iter().enumerate().map(|(slot, own)| Tell::Play(chosen(slot, own.ready.clone()))));
        let opened = card::open(&wish, faults.clone(), self.faster, move |inputs, outputs| {
            let ins = inputs as usize;
            let (to_monitor, monitor) = RingBuffer::new((ins * 8192 * 4).max(1));
            let mut listen = Listen { channels: ins.max(1), clock: Clock::new(rate, false), faults: calls.0.clone(), shared: calls.1.clone(), stamps: in_stamps, monitor: to_monitor, given: 0, asked, trash: in_trash, catch: None };
            let mut speak = Speak {
                channels: outputs as usize,
                clock: Clock::new(rate, true),
                faults: calls.0,
                shared: calls.1,
                stamps: out_stamps,
                ticks: to_korg,
                monitor,
                taken: 0,
                ins,
                primed: false,
                heard: vec![0.0; ins * 8192],
                told,
                trash: out_trash,
                scene,
                next: None,
                elapsed: 0,
                waits: 0,
                fade: 0.0,
                stopping: false,
                falls: false,
                dip: 1.0,
                starts: false,
                before: None,
                click,
                ringing: None,
                phones,
                talking,
                open: 0.0,
                probe: None,
                band,
                synth: [[0.0; BLOCK]; 4],
                levels: [0.0; 2],
                wanted: [0.0; 2],
                part,
                catch: None,
            };
            settings.into_iter().for_each(|tell| speak.obey(tell));
            (Box::new(move |data, time| listen.run(data, time)), Box::new(move |data, time| speak.run(data, time)))
        })?;
        self.ticks = Some(ticks);
        let (inputs, outputs) = (opened.inputs, opened.outputs);
        (self.say)(json!({"is": "opened", "input": wish.input, "output": wish.output, "rate": wish.rate, "buffer": wish.buffer, "inputs": inputs, "outputs": outputs}));
        self.device = Some(Device { open: opened, wish, extra, tell, ask, trash: [trash_a, trash_b], stamps: [stamps_a, stamps_b], recent: Default::default(), faults, shared, alive: (0, Instant::now()), inputs });
        Ok(())
    }

    fn close(&mut self, error: Option<&'static str>) {
        self.stop(error);
        self.device = None;
    }

    /// Which process with plug-ins each track gets, and how much later it comes out of it. The mix comes after them.
    fn chains(&self, rate: u32, buffer: usize, recording: bool) -> Vec<Placed> {
        // Where somebody hears an input through it, it has only as much time as the card takes. Otherwise more, so that
        // it is ready in time although the computer is busy.
        let behind = |live: bool| if live { buffer } else { (buffer * 2).max(1024) * self.faster.ceil() as usize };
        let mut chains: Vec<Placed> = self.song.tracks.iter().map(|line| self.racks.about(rate, &line.plugs, behind(line.live()))).collect();
        // The plug-ins of the mix would let a singer hear everything later, the own voice too.
        let sings = recording || self.song.tracks.iter().any(Line::live);
        chains.push(if sings { None } else { self.racks.about(rate, &self.song.plugs, behind(false)) });
        chains
    }

    /// How many frames the card asks for at once.
    fn buffer(&self) -> usize {
        self.device.as_ref().map_or(0, |device| device.shared.most.load(Relaxed).max(device.wish.buffer) as usize)
    }

    /// The processes that the song needs. Those that are there already stay.
    fn fit(&mut self) {
        let song = &self.song;
        let fit = |plugs: &Vec<Fitted>| Fit { rate: song.rate, offline: false, tempo: song.tempo, beats: song.beats, states: song.states.clone(), plugs: plugs.clone() };
        let chains = song.tracks.iter().map(|line| fit(&line.plugs)).chain([fit(&song.plugs)]).collect();
        self.racks.want(chains);
    }

    /// Something is new about the plug-ins. The card's thread hears of it as soon as nothing is recorded any more, or at
    /// once when it changes nothing in the time.
    fn refit(&mut self) {
        let Some(rate) = self.device.as_ref().map(|device| device.wish.rate) else {
            self.refits = false;
            return;
        };
        let chains = self.chains(rate, self.buffer(), self.recording.is_some());
        let late = |chains: &[Placed]| chains.iter().map(|chain| chain.map(|chain| chain.1)).collect::<Vec<_>>();
        if late(&chains) == late(&self.placed) {
            for (place, (new, old)) in chains.iter().zip(&self.placed.clone()).enumerate() {
                if new != old && let Some(patch) = self.patch(rate, place, *new) {
                    self.tell(Tell::Patch(place, patch));
                }
            }
            (self.placed, self.refits) = (chains, false);
        } else if self.recording.is_none() {
            self.refits = false;
            let _ = self.renew(true);
        }
    }

    fn patch(&self, rate: u32, place: usize, chain: Placed) -> Option<Box<Patch>> {
        let plugs = self.song.tracks.get(place).map_or(&self.song.plugs, |line| &line.plugs);
        self.racks.patch(rate, plugs, chain?)
    }

    /// The song as the card's thread needs it.
    fn scene(&self, rate: u32, tapes: Vec<Consumer<[f32; 2]>>, playing: bool) -> Scene {
        let strips: Vec<Strip> = self.song.tracks.iter().map(|line| line.strip).collect();
        let tapes = if playing { tapes } else { strips.iter().map(|_| RingBuffer::new(1).1).collect() };
        let levels = || self.song.tracks.iter().map(|line| line.cue).collect();
        let mut patches: Vec<Option<Box<Patch>>> = self.placed.iter().enumerate().map(|(place, chain)| self.patch(rate, place, *chain)).collect();
        let whole = patches.pop().flatten();
        Scene {
            mixer: Mixer::new(rate, &strips, self.song.master, self.song.tempo),
            cue: self.phones.output.map(|_| Box::new(Cue::new(rate, levels(), &strips, self.song.master, self.song.tempo))),
            keep: false,
            owed: vec![0; tapes.len()],
            tapes,
            patches,
            held: whole.as_ref().filter(|_| self.phones.output.is_some()).map(|patch| Box::new(Delay::new(patch.delay()))),
            whole,
            monitors: self.song.tracks.iter().map(|line| if line.monitor { line.inputs.first().map(|first| (*first, *line.inputs.get(1).unwrap_or(first))) } else { None }).collect(),
            route: self.route,
            when: None,
            lead: 0,
            stops: false,
            began: Arc::new(AtomicU64::new(u64::MAX)),
            counted: self.counted,
            playing,
            tempo: self.song.tempo,
            beats: self.song.beats.max(1) as i64,
            band: self.band && playing,
        }
    }

    /// Reads the first part of the tracks and hands the rest to the thread that reads ahead. anew: the music begins, and
    /// does not only go on in another way. Then it waits until the track with the slowest plug-ins is there.
    fn ready(&self, rate: u32, silent: Option<(i64, i64)>, silenced: &[usize], anew: bool) -> Scene {
        let (mut tapes, mut rings) = (vec![], vec![]);
        for (index, line) in self.song.tracks.iter().enumerate() {
            let mut pieces = line.pieces.clone();
            if let Some((from, to)) = silent && silenced.contains(&index) {
                pieces = carve(pieces, from, to);
            }
            let (ring, consumer) = RingBuffer::new(rate as usize * 2);
            tapes.push(Early(Tape::new(&pieces, rate), ring, self.placed[index].map_or(0, |chain| chain.1 as i64)));
            rings.push(consumer);
        }
        let lead = if anew { tapes.iter().map(|early| early.2).max().unwrap_or(0) } else { 0 };
        let mut spool = Spool { tapes, route: self.route, elapsed: -lead, rises: anew };
        spool.fill(rate as i64 / 2 + lead);
        let _ = self.spools.send(Some(spool));
        Scene { lead, stops: anew, ..self.scene(rate, rings, true) }
    }

    fn change_song(&mut self, song: Song) -> Result<(), &'static str> {
        if song.tracks.len() > MAX_TRACKS {
            return Err("too_many");
        }
        if self.recording.is_some() {
            return Err("recording");
        }
        let same = song.tracks.len() == self.song.tracks.len();
        self.song = song;
        self.fit();
        self.renew(same)
    }

    /// The card's thread gets the song as it is now. same: the tracks are the ones it had before.
    fn renew(&mut self, same: bool) -> Result<(), &'static str> {
        if self.recording.is_some() {
            return Err("recording");
        }
        let Some(device) = &self.device else { return Ok(()) };
        let (rate, playing) = (device.wish.rate, device.shared.playing.load(Acquire));
        // What is on its way through plug-ins goes on when the same ones are there. Otherwise the music begins anew here.
        let chains = self.chains(rate, self.buffer(), false);
        let anew = chains.iter().flatten().any(|chain| !self.placed.contains(&Some(*chain))) || chains.last() != self.placed.last();
        self.placed = chains;
        let mut scene = if playing {
            // It is made ready for a moment that is still ahead, so that the music does not stumble.
            let (now, position) = device.shared.there.hear();
            let ahead = rate as i64 / 4 * self.faster.ceil() as i64;
            let route = Route::new(position, self.route.around);
            self.route = Route::new(route.place(ahead).0, self.route.around);
            let mut scene = self.ready(rate, None, &[], anew);
            scene.when = Some(now + ahead as u64);
            scene
        } else {
            self.scene(rate, vec![], false)
        };
        scene.keep = same;
        self.tell(Tell::Scene(Box::new(scene)));
        Ok(())
    }

    /// By how much the frames of the input are ahead of those of the output that were in the air together, by the
    /// card's own clock. Both are counted from the card's first call.
    fn shift(&mut self) -> Option<i64> {
        let starts = self.starts()?;
        let device = self.device.as_ref()?;
        Some(((starts[1] - starts[0]) * device.wish.rate as f64 / 1e9).round() as i64 + device.extra)
    }

    /// When the first frame of the input was at the microphone, and that of the output at the headphones.
    fn starts(&mut self) -> Option<[f64; 2]> {
        let device = self.device.as_mut()?;
        let rate = device.wish.rate as f64;
        let mut starts = [0.0; 2];
        for side in 0..2 {
            while let Ok(stamp) = device.stamps[side].pop() {
                device.recent[side].push_back(stamp);
                if device.recent[side].len() > 64 {
                    device.recent[side].pop_front();
                }
            }
            let base = device.recent[side].back()?.1;
            let mut offsets: Vec<f64> = device.recent[side].iter().map(|(index, time)| *time as f64 - *index as f64 * 1e9 / rate).collect();
            if offsets.len() < 8 || base == 0 {
                return None;
            }
            offsets.sort_by(f64::total_cmp);
            starts[side] = offsets[offsets.len() / 2];
        }
        Some(starts)
    }

    /// How long a voice takes from the microphone through the studio to the headphones, in milliseconds.
    fn latency(&mut self) -> Option<f64> {
        let shift = self.shift()?;
        let device = self.device.as_ref()?;
        let plugs = self.song.tracks.iter().zip(&self.placed).filter(|(line, _)| line.live()).filter_map(|(_, chain)| *chain).map(|chain| chain.1).max().unwrap_or(0);
        Some((shift + device.shared.behind.load(Acquire) + plugs as i64) as f64 * 1000.0 / device.wish.rate as f64)
    }

    fn play(&mut self, from: i64, counted: i64, around: Option<(i64, i64)>, until: Option<i64>, reels: Vec<Reel>) -> Result<(), &'static str> {
        if self.recording.is_some() {
            return Err("recording");
        }
        let device = self.device.as_ref().ok_or("no_card")?;
        let (rate, faster) = (device.wish.rate, self.faster);
        let own = |reel: &Reel| reel.inputs.first().is_some_and(|input| *input >= OWN);
        for reel in &reels {
            let there = if own(reel) { OWN..OWN + 4 } else { 0..device.inputs };
            if reel.inputs.is_empty() || reel.inputs.len() > 2 || reel.inputs.iter().any(|input| !there.contains(input)) {
                return Err("no_input");
            }
        }
        (self.route, self.counted, self.until, self.rewind) = (Route::new(from, around), counted, until, false);
        self.band = self.keys.with_song || reels.iter().any(|reel| reel.inputs.iter().any(|input| *input >= OWN + 2));
        // From one place to another the music goes down and up again, which takes a moment.
        let when = device.shared.playing.load(Acquire).then(|| device.shared.there.hear().0 + 2 * self.buffer() as u64 + DIP as u64);
        let placed = self.chains(rate, self.buffer(), !reels.is_empty());
        if reels.is_empty() {
            (self.placed, self.refits) = (placed, false);
            let scene = Scene { when, ..self.ready(rate, None, &[], true) };
            self.tell(Tell::Scene(Box::new(scene)));
            return Ok(());
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        let shift = loop {
            if reels.iter().all(own) {
                break 0; // nothing goes through the air or the card
            }
            match self.shift() {
                Some(shift) => break shift,
                None if Instant::now() > deadline => return Err("card_silent"),
                None => std::thread::sleep(Duration::from_millis(5)),
            }
        };
        let (mut rolls, mut catches) = (vec![], vec![]);
        for which in [false, true] {
            let chosen: Vec<usize> = (0..reels.len()).filter(|index| own(&reels[*index]) == which).collect();
            if !chosen.is_empty() {
                let (mut roll, catch) = roll(&reels, chosen, which, rate, faster.ceil().min(4.0) as usize, &self.song)?;
                if let (true, Some(notes)) = (which, &roll.notes) {
                    let voice = self.keys.voice(self.named.clone());
                    let _ = notes.send((0, Said::Voice(voice.clone())));
                    roll.voices.push(voice);
                }
                rolls.push(roll);
                catches.push(catch);
            }
        }
        (self.placed, self.refits) = (placed, false);
        // The tracks that are recorded are not heard from the tape meanwhile.
        let recorded: Vec<usize> = reels.iter().map(|reel| reel.track).collect();
        let scene = Scene { when, ..self.ready(rate, Some((counted.max(from), until.unwrap_or(i64::MAX))), &recorded, true) };
        let (began, delay) = (scene.began.clone(), scene.mixer.delay() as i64);
        rolls.iter_mut().filter(|roll| !roll.own).for_each(|roll| roll.shift = shift + delay);
        let device = self.device.as_mut().ok_or("no_card")?;
        for (roll, catch) in rolls.iter().zip(catches) {
            if roll.own {
                let _ = device.tell.push(Tell::Catch(Some(catch)));
            } else {
                let _ = device.ask.push(Some(catch));
            }
        }
        let _ = device.tell.push(Tell::Scene(Box::new(scene)));
        let (gaps, late) = (device.faults.count(), device.shared.late.load(Relaxed));
        self.recording = Some(Recording { rolls, count: reels.len(), began, told: false, gaps, late, asked: Instant::now() });
        Ok(())
    }

    pub fn stop(&mut self, error: Option<&'static str>) {
        if let Some(device) = &self.device {
            device.shared.ended.store(NOT_YET, Release);
        }
        self.tell(Tell::Stop);
        let _ = self.spools.send(None);
        self.until = None;
        let mut ended = NOT_YET;
        if self.recording.is_some() && error.is_none() && let Some(device) = &self.device {
            let shared = device.shared.clone();
            patience(1.0, || shared.ended.load(Acquire) != NOT_YET);
            ended = shared.ended.load(Acquire);
        }
        self.rolling();
        let Some(recording) = self.recording.take() else { return };
        // For how long there was music while it recorded.
        let ended = Some(ended).filter(|ended| recording.told && ![NOT_YET, SILENT].contains(ended));
        let (mut gaps, mut late) = (0, 0);
        if let Some(device) = &mut self.device {
            if let Some(ended) = ended {
                // The last note is still on its way from the headphones to the microphone and back.
                let enough = ended + device.wish.rate as i64 / 20;
                patience(2.0, || recording.rolls.iter().all(|roll| roll.ahead + roll.taken.load(Acquire) as i64 >= enough));
            }
            let _ = device.ask.push(None);
            let _ = device.tell.push(Tell::Catch(None));
            (gaps, late) = (device.faults.since(recording.gaps), device.shared.late.load(Relaxed) - recording.late);
            let deadline = Instant::now() + Duration::from_millis(500);
            let mut open = recording.rolls.len();
            while open > 0 && Instant::now() < deadline {
                for trash in &mut device.trash {
                    while let Ok(trash) = trash.pop() {
                        open -= matches!(trash, Trash::Catch(_)) as usize;
                    }
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            if open > 0 {
                self.device = None; // the card stopped calling; closing it lets go of the recording
            }
        }
        let (aheads, mut frames, mut lost, mut trouble) = (recording.aheads(), vec![0; recording.count], 0, None);
        for roll in recording.rolls {
            let written = roll.writer.join().unwrap_or(Written { error: Some("internal"), ..Written::default() });
            roll.reels.iter().for_each(|reel| frames[*reel] = written.frames);
            lost += roll.slow.load(Relaxed);
            trouble = trouble.or(written.error);
        }
        (self.say)(json!({"is": "recorded", "frames": frames, "ahead": aheads, "placed": recording.told, "ended": ended, "lost": lost, "gaps": gaps, "late": late, "error": trouble.or(error)}));
    }

    /// As soon as all sides run, it is known where in the song the recording begins.
    fn rolling(&mut self) {
        self.begin_notes();
        let Some(recording) = &mut self.recording else { return };
        let began = recording.began.load(Acquire);
        if recording.told || began == u64::MAX || recording.rolls.iter().any(|roll| roll.first.load(Acquire) == u64::MAX) {
            return;
        }
        for roll in &mut recording.rolls {
            roll.ahead = roll.first.load(Acquire) as i64 - began as i64 - roll.shift;
        }
        recording.told = true;
        let aheads = recording.aheads();
        (self.say)(json!({"is": "rolling", "ahead": aheads}));
    }

    fn measure(&mut self, input: u16) -> Result<(), &'static str> {
        if self.recording.is_some() {
            return Err("recording");
        }
        let faster = self.faster;
        let device = self.device.as_ref().ok_or("no_card")?;
        if input >= device.inputs {
            return Err("no_input");
        }
        let rate = device.wish.rate;
        std::thread::sleep(Duration::from_secs_f64(0.2 / faster));
        let shift = self.shift().ok_or("card_silent")?;
        let device = self.device.as_mut().ok_or("no_card")?;
        // A sweep is found in a noisy room much better than a click.
        let length = rate as usize / 8;
        let sound: Vec<f32> = (0..length)
            .map(|index| {
                let part = index as f32 / length as f32;
                let time = index as f32 / rate as f32;
                (std::f32::consts::TAU * (400.0 + 2400.0 * part) * time).sin() * (std::f32::consts::PI * part).sin() * 0.35
            })
            .collect();
        let (ring, mut heard) = RingBuffer::new(rate as usize * 4);
        let catch = Catch::new(vec![input], ring, RingBuffer::new(4).0);
        let first = catch.first.clone();
        device.shared.probe.store(u64::MAX, Release);
        let _ = device.ask.push(Some(Box::new(catch)));
        let _ = device.tell.push(Tell::Probe(sound.clone().into()));
        std::thread::sleep(Duration::from_secs_f64(1.0 / faster + 0.05));
        let _ = device.ask.push(None);
        let mut samples = vec![];
        while let Ok(sample) = heard.pop() {
            samples.push(sample);
        }
        let (first, played) = (first.load(Acquire), device.shared.probe.load(Acquire));
        if first == u64::MAX || played == u64::MAX || samples.len() <= length {
            return Err("card_silent");
        }
        let energy: f32 = sound.iter().map(|sample| sample * sample).sum();
        let at = |start: usize| samples[start..start + length].iter().zip(&sound).map(|(a, b)| a * b).sum::<f32>();
        let best = (0..samples.len().min(rate as usize) - length).max_by(|a, b| at(*a).abs().total_cmp(&at(*b).abs())).ok_or("card_silent")?;
        let there: f32 = samples[best..best + length].iter().map(|sample| sample * sample).sum();
        let alike = at(best).abs() / (energy * there).sqrt().max(1e-9);
        if alike < 0.5 {
            return Err("not_heard");
        }
        let found = first as i64 + best as i64 - played as i64;
        let extra = device.extra + found - shift;
        device.extra = extra;
        let latency = self.latency();
        (self.say)(json!({"is": "measured", "latency": latency, "extra": extra, "alike": alike}));
        Ok(())
    }

    /// Called many times a second: looks after the card and the recording, and tells how things are.
    pub fn tick(&mut self) {
        self.rolling();
        self.shift();
        self.loaded();
        if self.racks.tick(&mut self.say) || self.refits {
            self.refits = true;
            self.refit();
        }
        let mut gone = None;
        let held = self.ticked.elapsed() > Duration::from_millis(500);
        self.ticked = Instant::now();
        if let Some(device) = &mut self.device {
            for trash in &mut device.trash {
                while trash.pop().is_ok() {}
            }
            let alive = device.faults.alive.load(Relaxed);
            // When everything on this computer stood still for a moment, the card gets its time from then on.
            if alive != device.alive.0 || held {
                device.alive = (alive, Instant::now());
            }
            if device.faults.stopped.swap(false, Relaxed) && device.open.go_on().is_err() {
                device.faults.lost.store(true, Relaxed);
            }
            if device.faults.lost.load(Relaxed) || device.alive.1.elapsed() > Duration::from_secs(2) {
                gone = Some((device.wish.clone(), device.extra, device.faults.changed.load(Relaxed)));
            }
        }
        if let Some((wish, extra, changed)) = gone {
            self.close(Some(if changed { "card_changed" } else { "card_gone" }));
            (self.say)(json!({"is": "lost", "changed": changed}));
            (self.wanted, self.tried) = (Some((wish, extra)), Instant::now());
        }
        if self.device.is_none() && self.tried.elapsed() > Duration::from_secs(2) && let Some((wish, extra)) = self.wanted.clone() {
            self.tried = Instant::now();
            if self.open_card(wish, extra).is_ok() {
                self.wanted = None;
                self.ask(Ask::Cards); // it is there again
            }
        }
        if self.recording.is_none() && self.looked.elapsed() > Duration::from_secs(1) {
            // A card that was plugged in is ready when nothing changed for a second.
            (self.looked, self.cards[1]) = (Instant::now(), {
                let there = card::there();
                if there != self.cards[0] && there == self.cards[1] {
                    self.ask(Ask::Cards);
                }
                there
            });
        }
        if let Some(recording) = &self.recording {
            if recording.rolls.iter().any(|roll| roll.trouble.load(Acquire)) {
                self.stop(None);
            } else if !recording.told && recording.asked.elapsed() > Duration::from_secs(3) {
                self.stop(Some("card_silent"));
            }
        }
        if let (Some(until), Some(device)) = (self.until, &self.device) && device.shared.playing.load(Acquire) && device.shared.position.load(Acquire) >= until {
            self.stop(None);
        }
        if let Some(wires) = &mut self.wires {
            if let Some(ticks) = self.ticks.take() {
                wires.follow(ticks);
            }
            if let Some(event) = wires.tick() {
                if event["is"] == "midi" && event["korg"][0] != true {
                    // Its plug came out, and nobody hears any more when its keys are let go.
                    self.korg.clear();
                    (0..16).for_each(|channel| self.write_down(&[0xB0 | channel, 123, 0], card::now()));
                }
                (self.say)(event);
            }
        }
        if self.rewind && let Some(device) = &self.device && !device.shared.playing.load(Acquire) {
            device.shared.position.store(0, Release);
            self.rewind = false;
        }
        if self.said.elapsed() >= Duration::from_millis(40) {
            self.said = Instant::now();
            self.now();
        }
    }

    fn now(&mut self) {
        let latency = self.latency();
        let Some(device) = &self.device else {
            (self.say)(json!({"is": "now", "card": false, "waiting": self.wanted.is_some()}));
            return;
        };
        let shared = &device.shared;
        // As f64, because an f32 would be written with all the digits that it has as one: 0.13480000197887421.
        let round = |value: f32| (f64::from(value) * 10000.0).round() / 10000.0;
        let tracks: Vec<[f64; 2]> = (0..self.song.tracks.len()).map(|index| [round(drop_to_zero(&shared.peaks[index])), round(drop_to_zero(&shared.squares[index]).sqrt())]).collect();
        let inputs: Vec<f64> = shared.inputs[..device.inputs.min(MAX_INPUTS as u16) as usize].iter().map(|place| round(drop_to_zero(place))).collect();
        let band = shared.band.load(Relaxed);
        let chord = if band >> 4 & 15 < 12 { json!([band >> 4 & 15, band >> 8 & 15]) } else { Value::Null };
        let now = json!({
            "loading": self.own.iter().any(|own| own.loading),
            "band": {"playing": band & 1 == 1, "part": PARTS[(band >> 1 & 7) as usize], "chord": chord, "beat": (f64::from_bits(shared.beat.load(Relaxed)) * 100.0).round() / 100.0},
            "is": "now",
            "card": true,
            "playing": shared.playing.load(Acquire),
            "recording": self.recording.is_some(),
            "position": shared.position.load(Acquire),
            "tracks": tracks,
            "inputs": inputs,
            "mix": [round(drop_to_zero(&shared.mix[0])), round(drop_to_zero(&shared.mix[1])), round(drop_to_zero(&shared.mix_square).sqrt())],
            "phones": [round(drop_to_zero(&shared.phones[0])), round(drop_to_zero(&shared.phones[1]))],
            "talking": self.talking,
            "reduction": round(drop_to_zero(&shared.reduction)),
            "load": round(drop_to_zero(&shared.load)),
            "late": shared.late.load(Relaxed),
            "gaps": device.faults.since([0; 2]),
            "skipped": shared.skipped.load(Relaxed),
            "latency": latency,
            "plugs": self.racks.now(),
        });
        (self.say)(now);
    }

    #[cfg(test)]
    fn position(&self) -> i64 {
        self.device.as_ref().map_or(0, |device| device.shared.position.load(Acquire))
    }
}

const PARTS: [Part; 8] = [Part::Intro, Part::One, Part::Two, Part::Three, Part::Four, Part::Fill, Part::Break, Part::Ending];

/// Makes the files of a recording, and starts the thread that writes them. Half a minute of sound may wait in memory for a
/// disk that stands still, and less, but never under ten seconds, when that is more than a quarter of a gigabyte.
/// faster: how much faster than time a test card is.
fn roll(reels: &[Reel], chosen: Vec<usize>, own: bool, rate: u32, faster: usize, song: &Song) -> Result<(Roll, Box<Catch>), &'static str> {
    let mut inputs: Vec<u16> = chosen.iter().flat_map(|index| reels[*index].inputs.clone()).collect();
    inputs.sort();
    inputs.dedup();
    let mut writers = vec![];
    for reel in chosen.iter().map(|index| &reels[*index]) {
        let path = PathBuf::from(&reel.path);
        let writer = Writer::create(&path, reel.inputs.len() as u16, rate).map_err(|error| if error.raw_os_error() == Some(28) { "disk_full" } else { "disk" })?;
        writers.push((writer, path, reel.inputs.iter().filter_map(|input| inputs.binary_search(input).ok()).collect()));
    }
    let (width, second) = (inputs.len(), rate as usize);
    let room = (second * 30).min((1 << 26) / width).max(second * 10) * faster;
    let (ring, consumer) = RingBuffer::new(room * width);
    let (gaps, gaps_out) = RingBuffer::new(1024);
    let trouble = Arc::new(AtomicBool::new(false));
    let mut catch = Box::new(Catch::new(inputs, ring, gaps));
    // The band has no notes of its own: it plays a rhythm, which has them.
    let written = |reel: &&Reel| if own { reel.inputs[0] == OWN } else { reel.notes };
    let papers: Vec<Paper> = chosen.iter().map(|index| &reels[*index]).filter(written).map(|reel| Paper::new(Path::new(&reel.path), rate, song.tempo, song.beats)).collect();
    let wanted = !papers.is_empty();
    let (sheets, pressed, notes) = Notes::new(papers);
    let notes = wanted.then_some(notes);
    catch.keys = (own && wanted).then_some(pressed);
    let told = trouble.clone();
    let writer = std::thread::spawn(move || write_behind(consumer, gaps_out, writers, sheets, width, told));
    Ok((Roll { own, reels: chosen, first: catch.first.clone(), taken: catch.taken.clone(), slow: catch.slow.clone(), writer, trouble, shift: 0, ahead: 0, notes, voices: vec![], begun: false }, catch))
}

/// Leaves a part of a track silent, for playing only.
fn carve(pieces: Vec<Piece>, from: i64, to: i64) -> Vec<Piece> {
    let mut kept = vec![];
    for piece in pieces {
        let end = piece.at + piece.length;
        if end <= from || piece.at >= to {
            kept.push(piece);
            continue;
        }
        if piece.at < from {
            kept.push(Piece { length: from - piece.at, fade_out: 0, ..piece.clone() });
        }
        if end > to {
            kept.push(Piece { at: to, from: piece.from + to - piece.at, length: end - to, fade_in: 0, ..piece });
        }
    }
    kept
}

/// The engine as a process: orders come in as lines, and it answers in lines. When the orders end, so does it.
pub fn main() {
    #[cfg(target_os = "linux")]
    crate::linux::stay_in_memory();
    #[cfg(windows)]
    {
        crate::win::ends_last();
        crate::win::full_speed();
    }
    let faster = std::env::var("GEEKNET_TEST_CARD").ok().and_then(|value| value.parse().ok()).unwrap_or(0.0);
    let (sender, orders) = mpsc::channel();
    let (heard, notes) = mpsc::channel();
    let broken = Arc::new(AtomicBool::new(false));
    let from_midi = sender.clone();
    std::thread::spawn(move || {
        for line in std::io::stdin().lines() {
            let Ok(line) = line else { break };
            if sender.send(Order::Line(line)).is_err() {
                return;
            }
        }
        let _ = sender.send(Order::End);
    });
    std::thread::spawn(move || {
        for (from, bytes, time) in notes {
            if from_midi.send(Order::Midi(from, bytes, time)).is_err() {
                return;
            }
        }
    });
    let failed = broken.clone();
    let mut engine = Engine::new(faster, Box::new(move |event| {
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        if writeln!(out, "{event}").and_then(|_| out.flush()).is_err() {
            failed.store(true, Relaxed);
        }
    }));
    engine.wires = Some(Wires::new(heard));
    let mut ticked = Instant::now();
    loop {
        match orders.recv_timeout(Duration::from_millis(5)) {
            Ok(Order::Line(line)) => match serde_json::from_str(&line) {
                Ok(ask) => engine.ask(ask),
                Err(_) => (engine.say)(json!({"is": "refused", "error": "internal"})),
            },
            Ok(Order::Midi(from, bytes, time)) => engine.midi(&from, &bytes, time),
            Ok(Order::End) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if ticked.elapsed() >= Duration::from_millis(5) {
            ticked = Instant::now();
            engine.tick();
        }
        if broken.load(Relaxed) {
            break;
        }
    }
    engine.close(None);
}

enum Order {
    Line(String),
    Midi(String, Vec<u8>, u64), // from which device, what, and when
    End,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wav::{Reader, to_24};
    use std::sync::Mutex;

    pub struct Bench {
        pub engine: Engine,
        said: Arc<Mutex<Vec<Value>>>,
        folder: PathBuf,
    }

    impl Bench {
        fn new(name: &str, faster: f64, rate: u32, buffer: u32) -> Self {
            let folder = std::env::temp_dir().join(format!("geeknet-engine-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(&folder).unwrap();
            let said = Arc::new(Mutex::new(vec![]));
            let into = said.clone();
            let mut engine = Engine::new(faster, Box::new(move |event| into.lock().unwrap().push(event)));
            engine.ask(Ask::Open { input: Some("test".into()), output: "test".into(), outputs: 4, rate, buffer, extra: 0 });
            Bench { engine, said, folder }
        }

        fn path(&self, name: &str) -> String {
            self.folder.join(name).to_str().unwrap().to_string()
        }

        /// Lets the engine run until it says something, and gives that back.
        fn until(&mut self, what: &str, seconds: f64) -> Value {
            let end = Instant::now() + Duration::from_secs_f64(seconds);
            while Instant::now() < end {
                self.engine.tick();
                let mut said = self.said.lock().unwrap();
                if let Some(at) = said.iter().position(|event| event["is"] == what) {
                    return said.drain(..=at).next_back().unwrap();
                }
                drop(said);
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("never said {what}: {:?}", self.said.lock().unwrap().iter().filter(|event| event["is"] != "now").collect::<Vec<_>>());
        }

        fn run_to(&mut self, place: i64) {
            let end = Instant::now() + Duration::from_secs(200);
            while self.engine.position() < place && Instant::now() < end {
                self.engine.tick();
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(self.engine.position() >= place);
        }

        /// A track with a sound that is different at every place.
        fn music(&self, rate: u32, seconds: u32) -> (Line, impl Fn(i64) -> f32 + use<>) {
            let sound = move |place: i64| if place < 0 { 0.0 } else { ((place * place / 7 % 20011) as f32 / 20011.0 - 0.5) * 0.4 };
            let mut writer = Writer::create(&self.folder.join("music.wav"), 1, rate).unwrap();
            let length = (rate * seconds) as i64;
            writer.write(&(0..length).map(sound).collect::<Vec<_>>()).unwrap();
            writer.finish().unwrap();
            (Line { pieces: vec![Piece { path: self.path("music.wav"), at: 0, from: 0, length, fade_in: 0, fade_out: 0 }], ..Line::default() }, sound)
        }
    }

    impl Bench {
        /// Whether pieces of the music, or what plug-ins make of it, were not ready in time: on a computer that is busy
        /// with something else.
        fn late(&mut self) -> bool {
            self.said.lock().unwrap().clear();
            let now = self.until("now", 1.0);
            now["late"] != 0 || now["plugs"].as_array().unwrap().iter().any(|plug| plug["late"] != 0)
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }

    /// Tests with a real clock are tried again when the computer was too busy, each time after a longer rest and with a
    /// slower card, so that it leaves more time for every block. They get the number of the try and how fast the card is.
    fn patiently(test: impl Fn(usize, f64) -> bool) {
        let rested = |round| std::thread::sleep(Duration::from_millis(400 * round as u64));
        assert!((0..8).any(|round| { rested(round); test(round, 1.0 / (1 + round) as f64) }), "never in time");
    }

    fn whole(path: &str) -> Vec<f32> {
        let mut reader = Reader::open(std::path::Path::new(path)).unwrap();
        let (mut left, mut right) = (vec![0.0; reader.frames as usize], vec![0.0; reader.frames as usize]);
        reader.read(0, &mut left, &mut right).unwrap();
        left
    }

    #[test]
    fn the_time_in_a_loop() {
        let route = Route::new(100, Some((1000, 2000)));
        assert_eq!((route.place(0), route.place(899), route.place(1900), route.place(2901)), ((100, 1900), (999, 1001), (1000, 1000), (1001, 999)));
        assert_eq!(Route::new(3000, Some((1000, 2000))).place(5), (3005, i64::MAX));
    }

    #[test]
    fn two_numbers_that_belong_together_are_never_mixed() {
        let pair = Arc::new(Pair::default());
        let tells = pair.clone();
        let teller = std::thread::spawn(move || (1..3_000_000).for_each(|number| tells.tell(number, number as i64 * -3)));
        let mut last = 0;
        while !teller.is_finished() {
            let (first, second) = pair.hear();
            assert!(second == first as i64 * -3 && first >= last, "{first} {second} {last}");
            last = first;
        }
        teller.join().unwrap();
        assert_eq!(pair.hear(), (2_999_999, -8_999_997));
    }

    /// The microphone of the test card hears its own headphones. So the recording has to hold the music exactly
    /// where the music is in the song, to the sample.
    #[test]
    fn a_recording_lands_where_the_singer_heard_the_music() {
        for (rate, buffer, limit) in [(48000, 128, true), (44100, 333, false), (96000, 1024, true)] {
            let mut bench = Bench::new(&format!("place{rate}"), 2.0, rate, buffer);
            let (line, sound) = bench.music(rate, 4);
            let master = Master { limit, ..Master::default() };
            bench.engine.ask(Ask::Song(Song { tracks: vec![line], master, ..Song::default() }));
            let reels = vec![Reel { track: 7, path: bench.path("take.wav"), inputs: vec![0], notes: false }];
            let from = -(rate as i64) / 2;
            bench.engine.ask(Ask::Play { from, counted: -1_000_000_000, around: None, until: None, reels });
            let ahead = bench.until("rolling", 3.0)["ahead"][0].as_i64().unwrap();
            bench.run_to(rate as i64 * 2);
            bench.engine.ask(Ask::Stop);
            let done = bench.until("recorded", 3.0);
            assert_eq!((&done["error"], &done["lost"]), (&Value::Null, &json!(0)));
            let take = whole(&bench.path("take.wav"));
            assert_eq!(take.len() as u64, done["frames"][0].as_u64().unwrap());
            // Up to where the music stopped it is all there, and the silence after it as well.
            let ended = from + done["ended"].as_i64().unwrap();
            assert!(ended > rate as i64 * 2 && take.len() as i64 >= ended - from - ahead + rate as i64 / 20, "{rate}: {ended} {}", take.len());
            for place in rate as i64 / 10..ended - BLOCK as i64 {
                let recorded = take[(place - from - ahead) as usize];
                assert!((recorded - sound(place)).abs() < 1e-5, "{rate}: {place}: {recorded} {}", sound(place));
            }
            assert!(take[(ended - from - ahead) as usize..].iter().all(|sample| sample.abs() < 1e-5), "{rate}");
        }
    }

    /// The card runs empty while its sound is made, and throws that away. The music that comes after it is heard at its
    /// time all the same, so the voice lies where it was sung.
    #[test]
    fn music_that_the_card_threw_away_does_not_move_what_follows() {
        for buffer in [128, 1024] {
            let mut bench = Bench::new(&format!("thrown{buffer}"), 1.0, 48000, buffer);
            let (line, sound) = bench.music(48000, 5);
            bench.engine.ask(Ask::Song(Song { tracks: vec![line], master: Master { limit: false, ..Master::default() }, ..Song::default() }));
            let reels = vec![Reel { track: 7, path: bench.path("take.wav"), inputs: vec![0], notes: false }];
            bench.engine.ask(Ask::Play { from: 0, counted: -1_000_000_000, around: None, until: None, reels });
            let ahead = bench.until("rolling", 3.0)["ahead"][0].as_i64().unwrap();
            let mut thrown = 0;
            for place in [48000, 72000, 74000] {
                bench.run_to(place);
                bench.engine.device.as_ref().unwrap().faults.throws.store(true, Relaxed);
                thrown = bench.engine.position();    // a busy computer comes here later than at that place
            }
            bench.run_to(3 * 48000);
            bench.engine.ask(Ask::Stop);
            assert_eq!(bench.until("recorded", 3.0)["lost"], 0);
            let take = whole(&bench.path("take.wav"));
            let wrong: Vec<_> = (4800..3 * 48000 - 9600).filter(|place| (take[(place - ahead) as usize] - sound(*place)).abs() > 1e-5).collect();
            // Each time a buffer was lost, a few more were too early until the clock could be believed, and it rose again.
            assert!(wrong.len() > 3 * buffer as usize && wrong.len() < 3 * 7 * buffer as usize + 3 * BLOCK, "{buffer}: {}", wrong.len());
            assert!(wrong[0] >= 48000 && *wrong.last().unwrap() < thrown + 12 * buffer as i64, "{buffer}: {thrown}: {wrong:?}");
        }
    }

    #[test]
    fn a_loop_goes_round_without_a_seam() {
        patiently(|round, pace| {
            let mut bench = Bench::new(&format!("loop{round}"), 2.0 * pace, 48000, 256);
            let (line, sound) = bench.music(48000, 4);
            bench.engine.ask(Ask::Song(Song { tracks: vec![line], ..Song::default() }));
            let reels = vec![Reel { track: 5, path: bench.path("take.wav"), inputs: vec![0], notes: false }];
            bench.engine.ask(Ask::Play { from: 0, counted: 0, around: Some((24000, 48000)), until: None, reels });
            let ahead = bench.until("rolling", 3.0)["ahead"][0].as_i64().unwrap();
            std::thread::sleep(Duration::from_millis(1300).div_f64(pace));
            bench.engine.ask(Ask::Stop);
            let late = bench.until("recorded", 3.0)["late"].clone();
            let (take, route) = (whole(&bench.path("take.wav")), Route::new(0, Some((24000, 48000))));
            assert!(take.len() > 100_000);
            let smooth = 300; // after pressing play the sound rises within one block
            let wrong = (smooth..take.len() as i64 + ahead - 5000).find(|elapsed| (take[(elapsed - ahead) as usize] - sound(route.place(*elapsed).0)).abs() >= 1e-5);
            assert!(wrong.is_none() || late != 0, "{wrong:?}");
            wrong.is_none()
        });
    }

    /// Input 2 of the test card counts, so not one sample can be missing without being seen.
    fn count(path: &str, expected: u64) {
        let mut reader = Reader::open(std::path::Path::new(path)).unwrap();
        assert!(reader.frames >= expected, "{} {expected}", reader.frames);
        let (mut left, mut right, mut at, mut last) = (vec![0.0; 1 << 16], vec![0.0; 1 << 16], 0, None);
        while at < reader.frames {
            let count = (reader.frames - at).min(1 << 16) as usize;
            reader.read(at, &mut left[..count], &mut right[..count]).unwrap();
            for sample in &left[..count] {
                let number = to_24(*sample);
                assert!(last.is_none_or(|last: i32| number == (last + 1) % 8_000_000), "{at}: {last:?} {number}");
                last = Some(number);
            }
            at += count as u64;
        }
    }

    fn record(faster: f64, minutes: u64) {
        let mut bench = Bench::new(&format!("long{minutes}"), faster, 48000, 256);
        let (line, _) = bench.music(48000, 4);
        let tracks = (0..8).map(|_| line.clone()).collect();
        bench.engine.ask(Ask::Song(Song { tracks, ..Song::default() }));
        let reels = (0..8).map(|index| Reel { track: index, path: bench.path(&format!("take{index}.wav")), inputs: vec![if index == 0 { 1 } else { index as u16 }], notes: false }).collect();
        bench.engine.ask(Ask::Play { from: 0, counted: 0, around: None, until: None, reels });
        let frames = minutes * 60 * 48000;
        bench.run_to(frames as i64);
        let load = bench.until("now", 1.0);
        bench.engine.ask(Ask::Stop);
        let done = bench.until("recorded", 5.0);
        assert_eq!((&done["error"], &done["lost"]), (&Value::Null, &json!(0)));
        assert_eq!(load["late"], 0, "{load}");
        count(&bench.path("take0.wav"), frames);
        println!("{minutes} minutes, 8 channels: {} frames each, none missing", done["frames"][0]);
    }

    #[test]
    fn eight_channels_for_two_minutes_and_not_a_sample_missing() {
        record(20.0, 2);
    }

    #[test]
    #[ignore = "takes a minute and a half; run with --ignored"]
    fn eight_channels_for_half_an_hour_and_not_a_sample_missing() {
        record(20.0, 30);
    }

    #[test]
    fn a_card_that_is_unplugged_leaves_a_whole_recording_and_is_found_again() {
        let mut bench = Bench::new("unplug", 4.0, 48000, 256);
        let reels = vec![Reel { track: 0, path: bench.path("take.wav"), inputs: vec![1], notes: false }];
        bench.engine.ask(Ask::Play { from: 0, counted: 0, around: None, until: None, reels });
        bench.run_to(96000);
        bench.engine.ask(Ask::Unplug);
        assert_eq!(bench.until("recorded", 5.0)["error"], "card_gone");
        count(&bench.path("take.wav"), 90000);
        bench.until("lost", 1.0);
        bench.until("opened", 5.0); // by itself
        let reels = vec![Reel { track: 0, path: bench.path("again.wav"), inputs: vec![1], notes: false }];
        bench.engine.ask(Ask::Play { from: 0, counted: 0, around: None, until: Some(48000), reels });
        assert_eq!(bench.until("recorded", 5.0)["error"], Value::Null); // it stops by itself too
        count(&bench.path("again.wav"), 48000);
    }

    #[test]
    fn another_song_begins_at_its_beginning() {
        let mut bench = Bench::new("rewind", 4.0, 48000, 256);
        let play = || Ask::Play { from: 48000, counted: 0, around: None, until: None, reels: vec![] };
        bench.engine.ask(play());
        bench.run_to(60000);
        bench.engine.ask(Ask::Stop);
        bench.engine.ask(Ask::Rewind);
        let end = Instant::now() + Duration::from_secs(2);
        while bench.engine.position() != 0 && Instant::now() < end {
            bench.engine.tick();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(bench.engine.position(), 0);
        bench.engine.ask(Ask::Rewind);
        bench.engine.ask(play());
        bench.run_to(60000);
    }

    #[test]
    fn a_slow_disk_leaves_silence_and_not_a_shift() {
        let (mut ring, consumer) = RingBuffer::new(4096);
        let (mut gaps, gaps_out) = RingBuffer::new(8);
        let path = std::env::temp_dir().join(format!("geeknet-gap-{}.wav", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let writer = Writer::create(&path, 1, 48000).unwrap();
        for sample in 0..1000 {
            ring.push(sample as f32 / 8192.0).unwrap();
        }
        gaps.push((1000, 5000)).unwrap();
        for sample in 6000..6500 {
            ring.push(sample as f32 / 8192.0).unwrap();
        }
        drop((ring, gaps));
        let written = write_behind(consumer, gaps_out, vec![(writer, path.clone(), vec![0])], Notes::new(vec![]).0, 1, Default::default());
        assert_eq!((written.frames, written.error), (6500, None));
        let samples = whole(path.to_str().unwrap());
        assert_eq!((samples[999], samples[1000], samples[5999], samples[6000]), (999.0 / 8192.0, 0.0, 0.0, 6000.0 / 8192.0));
        std::fs::remove_file(path).unwrap();
    }

    /// What the card lost is not the fault of the disk, and a person who is told so would buy another disk for nothing.
    #[test]
    fn what_the_card_lost_is_not_blamed_on_the_disk() {
        let (faults, shared) = (Arc::new(Faults::default()), Arc::new(Shared::new(0)));
        let (ring, mut disk) = RingBuffer::new(480 * 20);
        let (gaps, mut missing) = RingBuffer::new(8);
        let (mut ask, asked) = RingBuffer::new(4);
        let (stamps, monitor, trash) = (RingBuffer::new(64).0, RingBuffer::new(1 << 16).0, RingBuffer::new(4).0);
        let mut listen = Listen { channels: 1, clock: Clock::new(48000.0, false), faults: faults.clone(), shared, stamps, monitor, given: 0, asked, trash, catch: None };
        let catch = Box::new(Catch::new(vec![0], ring, gaps));
        let slow = catch.slow.clone();
        ask.push(Some(catch)).unwrap();
        let mut hear = |call: u64, lost: u64| {
            faults.new_gap[0].store(lost > 0 && call == 10, Relaxed);
            listen.run(&[0.5; 480], 1_000_000_000 + (call * 480 + lost) * 1_000_000_000 / 48000);
        };
        (0..10).for_each(|call| hear(call, 0));
        (10..20).for_each(|call| hear(call, 4800));
        assert_eq!((missing.pop(), slow.load(Relaxed)), (Ok((4800, 4800)), 0));
        // Now it is full, because nobody has written anything of it.
        (20..25).for_each(|call| hear(call, 4800));
        assert_eq!((missing.pop().is_err(), slow.load(Relaxed)), (true, 5 * 480));
        disk.read_chunk(480 * 20).unwrap().commit_all();
        hear(25, 4800);
        assert_eq!((missing.pop(), slow.load(Relaxed)), (Ok((9600, 5 * 480)), 5 * 480));
    }

    /// Its place is counted in the file, where silence stands for what the card lost, and so is the end of the recording.
    #[test]
    fn a_note_after_a_gap_stays_with_its_sound() {
        let ((ring, _disk), (gaps, mut missing), (keys, mut pressed)) = (RingBuffer::new(1 << 10), RingBuffer::new(8), RingBuffer::new(8));
        let mut catch = Catch { keys: Some(keys), ..Catch::new(vec![0], ring, gaps) };
        let sounds = |catch: &mut Catch| catch.push(100, [0.5; 100].into_iter());
        sounds(&mut catch);
        catch.note([0x90, 60, 100]);
        for lost in [5000, 300] {
            catch.pending += lost;
            catch.note([0x80, 60, 64]);
            sounds(&mut catch);
            catch.note([0x90, 60, 100]);
        }
        assert_eq!(std::iter::from_fn(|| missing.pop().ok()).collect::<Vec<_>>(), [(100, 5000), (200, 300)]);
        assert_eq!(std::iter::from_fn(|| pressed.pop().ok()).map(|(place, _)| place).collect::<Vec<_>>(), [100, 5100, 5200, 5500, 5600]);
        assert_eq!(catch.taken.load(Acquire), 5600);
    }

    /// Every tick for the KORG is due when its place in the song is heard: from the beginning, in a loop and after a jump.
    #[test]
    fn the_korg_ticks_when_the_beat_is_heard() {
        let mut bench = Bench::new("ticks", 8.0, 48000, 256);
        let mut ticks = bench.engine.ticks.take().unwrap();
        let (line, _) = bench.music(48000, 1);
        bench.engine.ask(Ask::Song(Song { rate: 48000, tempo: 125.0, tracks: vec![line], ..Song::default() }));
        let mut taken = |bench: &mut Bench, until: i64| {
            bench.run_to(until);
            bench.engine.stop(None);
            let (mut found, end) = (vec![], Instant::now() + Duration::from_secs(5));
            while found.last().is_none_or(|(_, tick): &Tick| tick.is_some()) && Instant::now() < end {
                found.extend(std::iter::from_fn(|| ticks.pop().ok()));
            }
            assert_eq!(found.pop(), Some((0, None)));
            found
        };
        // At 125 beats a minute a tick has 960 frames. A recording knows at which frame of the card it began.
        let path = bench.path("take");
        bench.engine.play(-9600, 0, None, None, vec![Reel { track: 0, inputs: vec![0], path, notes: false }]).unwrap();
        let (began, delay) = (bench.engine.recording.as_ref().unwrap().began.clone(), Mixer::new(48000, &[], Master::default(), 125.0).delay() as u64);
        let first = taken(&mut bench, 96000);
        let stamp = *bench.engine.device.as_ref().unwrap().recent[1].back().unwrap();
        let heard = |place: i64| stamp.1 as f64 + ((began.load(Acquire) as i64 + place + 9600 - stamp.0 as i64) as f64 + delay as f64) * 1e9 / 48000.0;
        assert!(first.len() > 100 && first.iter().enumerate().all(|(number, (time, tick))| *tick == Some(number as i64) && (*time as f64 - heard(number as i64 * 960)).abs() < 2.0), "{first:?}");
        // From the middle of a tick, around in two beats.
        bench.engine.play(24000, i64::MIN, Some((23040, 69120)), None, vec![]).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        let around = taken(&mut bench, 0);
        assert!(around.len() > 100, "{around:?}");
        for (number, (time, tick)) in around.iter().enumerate() {
            assert_eq!(*tick, Some(24 + (number as i64 + 1) % 48));
            assert!((*time as f64 - around[0].0 as f64 - number as f64 * 2e7).abs() < 2.0, "{number}: {around:?}");
        }
    }

    #[test]
    fn frames_that_the_card_lost_are_counted_by_its_clock() {
        // What is missing before each call of 480 frames, and when the card says that it lost something.
        let count = |(gives, quiet), late: &[(usize, i64)], said: &[usize]| {
            let (mut clock, mut place, mut missed) = (Clock { quiet, ..Clock::new(48000.0, gives) }, 48000, vec![]);
            for call in 0..40 {
                place += late.iter().filter(|(when, _)| *when == call).map(|(_, frames)| frames).sum::<i64>();
                missed.push(clock.missed(place as u64 * 1_000_000 / 48, 480, said.contains(&call)));
                clock.index += 480;
                place += 480;
            }
            assert_eq!(clock.index as i64, 40 * 480 + missed.iter().sum::<i64>());
            missed.iter().enumerate().filter(|(_, frames)| **frames != 0).map(|(call, frames)| (call, *frames)).collect::<Vec<_>>()
        };
        let (brings, gives, of_windows) = ((false, false), (true, false), (true, true));
        for card in [brings, gives] {
            assert_eq!(count(card, &[], &[5]), []); // it said so, but nothing is missing
            assert_eq!(count(card, &[(5, 300)], &[]), []); // late, but it did not say that anything is lost
            assert_eq!(count(card, &[(5, 1440)], &[5]), [(5, 1440)]);
            assert_eq!(count(card, &[(5, 1440)], &[3]), [(5, 1440)]);
            assert_eq!(count(card, &[(5, 1440)], &[9]), [(9, 1440)]);
            assert_eq!(count(card, &[(5, 1440), (7, 60)], &[5]), [(5, 1440), (12, 60)]); // it took a while to begin again
            assert_eq!(count(card, &[(5, 1440), (20, 960), (30, 500)], &[5, 20]), [(5, 1440), (20, 960), (30, 500)]);
            assert_eq!(count(card, &[(5, -300), (6, 300)], &[5]), []); // the clock only trembled
        }
        // What was given is lost when the card runs empty before it has it. A microphone does not know such a thing.
        assert_eq!(count(gives, &[(5, -480)], &[5]), [(8, -480)]);
        assert_eq!(count(gives, &[(5, -400), (6, 60)], &[5]), [(8, -340)]);
        assert_eq!(count(gives, &[(5, 700), (6, -300)], &[5]), [(5, 700), (9, -300)]);
        assert_eq!(count(gives, &[(5, -100)], &[5]), []); // too little to know
        assert_eq!(count(gives, &[(5, -480)], &[]), []);
        assert_eq!(count(brings, &[(5, -480)], &[5]), []);
        // Windows never says that its loudspeaker lost something, so there its clock alone counts.
        assert_eq!(count(of_windows, &[], &[]), []);
        assert_eq!(count(of_windows, &[(5, 100)], &[]), []); // too little to know
        assert_eq!(count(of_windows, &[(5, 300)], &[]), [(5, 300)]);
        assert_eq!(count(of_windows, &[(5, 1440), (7, 60)], &[]), [(5, 1440), (12, 60)]);
        assert_eq!(count(of_windows, &[(5, -300), (6, 300)], &[]), []);
        assert_eq!(count(of_windows, &[(5, 700), (6, -300)], &[]), [(5, 700), (9, -300)]);
        assert_eq!(count(of_windows, &[(5, -480)], &[]), [(8, -480)]);
    }

    #[test]
    fn the_delay_of_the_way_through_the_card_is_measured() {
        let mut bench = Bench::new("measure", 1.0, 48000, 256);
        bench.engine.ask(Ask::Measure { input: 0 });
        let measured = bench.until("measured", 1.0);
        assert_eq!(measured["extra"], 0);
        // The way through the card, and one buffer in the studio.
        let latency = measured["latency"].as_f64().unwrap() * 48.0;
        assert!((latency - (card::TEST_OUT + card::TEST_IN + 256) as f64).abs() < 2.0, "{latency}");
        bench.engine.ask(Ask::Measure { input: 3 });
        assert_eq!(bench.until("refused", 1.0)["error"], "not_heard");
    }

    #[test]
    fn a_change_while_playing_does_not_move_the_music() {
        let mut bench = Bench::new("change", 1.0, 48000, 256);
        let (line, sound) = bench.music(48000, 4);
        let song = Song { tracks: vec![line], ..Song::default() };
        bench.engine.ask(Ask::Song(song.clone()));
        bench.engine.ask(Ask::Play { from: 0, counted: 0, around: None, until: None, reels: vec![] });
        let (ring, mut heard) = RingBuffer::new(200_000);
        let catch = Catch::new(vec![0], ring, RingBuffer::new(4).0);
        let _ = bench.engine.device.as_mut().unwrap().ask.push(Some(Box::new(catch)));
        bench.run_to(20000);
        bench.engine.ask(Ask::Song(song));
        bench.run_to(60000);
        let samples: Vec<f32> = std::iter::from_fn(|| heard.pop().ok()).collect();
        let start = (0..20000).find(|start| (0..50).all(|index| (samples[start + index] - sound(1000 + index as i64)).abs() < 1e-5)).unwrap();
        for index in 0..45000 {
            assert!((samples[start + index] - sound(1000 + index as i64)).abs() < 1e-5, "{index}");
        }
    }

    #[test]
    fn an_instrument_of_ones_own_is_read_beside_the_music_and_thrown_away_after_it() {
        use crate::instruments::{Zone, tests::made};
        let mut bench = Bench::new("own", 4.0, 48000, 256);
        let own = |level: f32| made(false, vec![(vec![vec![level; 4800]], 48000, crate::wav::Marks { pitch: None, around: Some((0, 4800)) }, Zone { low: 0, high: 127, pitch: 6900, ..Zone::default() })]);
        let (one, two) = (own(0.2), own(0.8));
        // The second one is chosen before the first one was read. Only the second one is played.
        bench.engine.ask(Ask::Own { keys: Some(one.0.clone()), kit: None });
        bench.engine.ask(Ask::Own { keys: Some(two.0.clone()), kit: None });
        assert!(bench.engine.own[0].loading && !bench.engine.own[1].loading);
        let ready = |bench: &mut Bench| {
            let end = Instant::now() + Duration::from_secs(3);
            while bench.engine.own.iter().any(|own| own.loading) && Instant::now() < end {
                bench.engine.tick();
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(bench.engine.own.iter().all(|own| !own.loading));
        };
        ready(&mut bench);
        let reel = || vec![Reel { track: 0, path: bench.path("keys.wav"), inputs: vec![OWN], notes: false }];
        let reels = reel();
        bench.engine.ask(Ask::Play { from: 0, counted: 0, around: None, until: None, reels });
        bench.engine.ask(Ask::Touch { touch: Touch::On { key: 69, strength: 1.0 } });
        bench.run_to(48000);
        bench.engine.ask(Ask::Stop);
        bench.until("recorded", 3.0);
        let keys = whole(&bench.path("keys.wav"));
        assert!((keys[keys.len() - 100] - 0.8 * 0.45).abs() < 1e-3, "{}", keys[keys.len() - 100]);
        // Another card plays it as well. Then it is not chosen any more, and when its last sound is over it is gone.
        bench.engine.ask(Ask::Open { input: Some("test".into()), output: "test".into(), outputs: 4, rate: 96000, buffer: 256, extra: 0 });
        assert!(bench.engine.own[0].ready.is_some());
        bench.engine.ask(Ask::Touch { touch: Touch::On { key: 69, strength: 1.0 } });
        bench.engine.ask(Ask::Own { keys: None, kit: Some(one.0.clone()) });
        ready(&mut bench);
        assert_eq!(bench.engine.used.len(), 2);
        bench.engine.ask(Ask::Touch { touch: Touch::Quiet });
        let end = Instant::now() + Duration::from_secs(3);
        while bench.engine.used.len() > 1 && Instant::now() < end {
            bench.engine.tick();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(bench.engine.used.len(), 1);
        // Files that are gone are told about, and nothing stops because of them.
        std::fs::remove_dir_all(one.1).unwrap();
        std::fs::remove_dir_all(two.1).unwrap();
        bench.engine.ask(Ask::Own { keys: Some(two.0), kit: None });
        assert_eq!(bench.until("sounds_missing", 3.0)["count"], 1);
    }

    #[test]
    fn a_full_disk_stops_the_recording_and_says_so() {
        if !std::path::Path::new("/dev/full").exists() {
            return;
        }
        // Creating is refused already, because nothing at all fits.
        let mut bench = Bench::new("full", 4.0, 48000, 256);
        let reels = vec![Reel { track: 0, path: "/dev/full".into(), inputs: vec![1], notes: false }];
        bench.engine.ask(Ask::Play { from: 0, counted: 0, around: None, until: None, reels });
        assert_eq!(bench.until("refused", 2.0)["error"], "disk");
    }

    /// A key that is held belongs to the chords or to the music. When that changes under the hand, nobody would end it.
    #[test]
    fn a_held_key_ends_when_the_keys_are_divided_anew() {
        let mut bench = Bench::new("divided", 1.0, 48000, 256);
        let until = |bench: &mut Bench, sounds: bool| {
            let end = Instant::now() + Duration::from_secs(5);
            while (bench.until("now", 1.0)["mix"][0].as_f64().unwrap() > 0.005) != sounds {
                assert!(Instant::now() < end, "sounds: {}", !sounds);
            }
        };
        bench.engine.ask(Ask::Keys(Keys { sound: 11, split: None, ..Keys::default() }));
        bench.engine.ask(Ask::Touch { touch: Touch::On { key: 45, strength: 0.9 } });
        until(&mut bench, true);
        bench.engine.ask(Ask::Keys(Keys { sound: 11, split: Some(60), ..Keys::default() }));
        bench.engine.ask(Ask::Touch { touch: Touch::Off { key: 45 } });
        until(&mut bench, false);
    }

    /// The keys and the band are recorded where they were heard together with the tracks, and the band begins
    /// with the song.
    #[test]
    fn keys_and_band_are_recorded_in_their_place() {
        for limit in [false, true] {
            let mut bench = Bench::new(&format!("band{limit}"), 2.0, 48000, 256);
            let keys = Keys { style: band::styles().into_iter().find(|style| style.id == "maqsum").unwrap(), ..Keys::default() };
            bench.engine.ask(Ask::Keys(keys));
            let tracks = vec![Line { inputs: vec![OWN + 2, OWN + 3], monitor: true, ..Line::default() }, Line::default()];
            bench.engine.ask(Ask::Song(Song { tracks, tempo: 100.0, master: Master { limit, ..Master::default() }, ..Song::default() }));
            let reels = vec![
                Reel { track: 0, path: bench.path("band.wav"), inputs: vec![OWN + 2, OWN + 3], notes: false },
                Reel { track: 1, path: bench.path("heard.wav"), inputs: vec![0], notes: false },
                Reel { track: 2, path: bench.path("keys.wav"), inputs: vec![OWN, OWN + 1], notes: false },
            ];
            bench.engine.ask(Ask::Play { from: -24000, counted: 0, around: None, until: None, reels });
            let rolling = bench.until("rolling", 3.0);
            let ahead: Vec<i64> = serde_json::from_value(rolling["ahead"].clone()).unwrap();
            bench.run_to(20000);
            assert_eq!(bench.until("now", 1.0)["band"]["playing"], true);
            bench.engine.ask(Ask::Touch { touch: Touch::On { key: 69, strength: 0.8 } });
            bench.run_to(96000);
            bench.engine.ask(Ask::Stop);
            let done = bench.until("recorded", 3.0);
            assert_eq!((&done["error"], &done["lost"]), (&Value::Null, &json!(0)));
            std::thread::sleep(Duration::from_millis(100));
            assert_eq!(bench.until("now", 1.0)["band"]["playing"], false);
            // The first dum is at the beginning of the song, to the sample.
            let (band, heard, keys) = (whole(&bench.path("band.wav")), whole(&bench.path("heard.wav")), whole(&bench.path("keys.wav")));
            let begins = |sound: &[f32], ahead: i64| sound.iter().position(|sample| sample.abs() > 1e-3).unwrap() as i64 + ahead - 24000;
            assert!((0..6).contains(&begins(&band, ahead[0])), "{}", begins(&band, ahead[0]));
            // What the microphone of the test card heard of it is at the same place.
            assert!((begins(&heard, ahead[1]) - begins(&band, ahead[0])).abs() < 4, "{} {}", begins(&heard, ahead[1]), begins(&band, ahead[0]));
            assert!((19000..40000).contains(&begins(&keys, ahead[2])), "{}", begins(&keys, ahead[2]));
        }
    }

    /// What a MIDI file beside a recording says. At 100 a step of it is 30 frames of 48000.
    fn notes(path: &str) -> crate::smf::Midi {
        crate::smf::read(&std::fs::read(crate::played::beside(Path::new(path))).unwrap()).unwrap()
    }

    #[test]
    fn what_the_keys_play_is_written_down_where_it_is_heard() {
        let mut bench = Bench::new("notes", 2.0, 48000, 256);
        bench.engine.ask(Ask::Song(Song { tracks: vec![Line::default(); 2], tempo: 100.0, beats: 3, ..Song::default() }));
        // A plucked string, a whole tone higher, and one key a quarter of a tone lower.
        let mut keys = Keys { sound: 1, transpose: 2, tuning: std::array::from_fn(|key| if key == 4 { -50.0 } else { 0.0 }), ..Keys::default() };
        bench.engine.ask(Ask::Keys(keys.clone()));
        bench.engine.ask(Ask::Touch { touch: Touch::Bend { cents: -100.0 } });
        let (sound, band) = (bench.path("keys.wav"), bench.path("band.wav"));
        let reels = vec![
            Reel { track: 0, path: sound.clone(), inputs: vec![OWN, OWN + 1], notes: false },
            Reel { track: 1, path: band.clone(), inputs: vec![OWN + 2, OWN + 3], notes: true },
        ];
        bench.engine.ask(Ask::Play { from: -24000, counted: 0, around: None, until: None, reels });
        bench.until("rolling", 3.0);
        // The card does what it is told when it calls next. So it is known between which frames that is, on a busy computer too.
        let taken = bench.engine.recording.as_ref().unwrap().rolls[0].taken.clone();
        let mut places = vec![];
        for (key, down) in [(60, true), (60, false), (64, true), (64, false), (67, true)] {
            // Until then, what was let go before is quiet.
            let place = bench.engine.position() + 15_000;
            bench.run_to(place);
            let before = taken.load(Acquire);
            bench.engine.ask(Ask::Touch { touch: if down { Touch::On { key, strength: 1.0 } } else { Touch::Off { key } } });
            if (key, down) == (64, true) {
                keys.sound = 10;
                bench.engine.ask(Ask::Keys(keys.clone()));
                bench.engine.ask(Ask::Keys(Keys { band_volume: -9.0, ..keys.clone() })); // nothing that is heard in the keys
            }
            while taken.load(Acquire) < before + 2 * 256 {
                std::thread::sleep(Duration::from_millis(1));
            }
            places.push((before / 30) as u32..=taken.load(Acquire).div_ceil(30) as u32);
        }
        // It is on the disk a moment later, in case the power goes out.
        let there = || std::fs::read(crate::played::beside(Path::new(&sound))).ok().and_then(|data| crate::smf::read(&data).ok()).map_or(0, |midi| midi.notes.len());
        let end = Instant::now() + Duration::from_secs(3);
        while there() < 3 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(there(), 3);
        bench.engine.ask(Ask::Stop);
        assert_eq!(bench.until("recorded", 3.0)["error"], Value::Null);
        let (midi, sound) = (notes(&sound), whole(&sound));
        assert!(!crate::played::beside(Path::new(&band)).exists());
        assert_eq!((midi.division, midi.meter, midi.tempo), (960, Some((3, 4)), Some(100.0)));
        assert_eq!(midi.notes.iter().map(|note| (note.channel, note.key, note.strength)).collect::<Vec<_>>(), [(1, 62, 127), (1, 66, 127), (1, 69, 127)]);
        assert_eq!(midi.rest.iter().filter(|(_, bytes)| bytes[0] != 0xC0).collect::<Vec<_>>(), [&(0, vec![0xE0, 0, 32])]);
        // Every one of them begins in the sound where it does in the file, to one step.
        for note in &midi.notes {
            let place = note.at as usize * 30;
            let strongest = |from: usize| sound[from..from + 60].iter().fold(0f32, |most, sample| most.max(sample.abs()));
            assert!(strongest(place - 90) < 0.02 && strongest(place + 15) > 0.02, "{} {} {}", note.key, strongest(place - 90), strongest(place + 15));
        }
        let found = midi.notes.iter().flat_map(|note| [note.at, note.at + note.length]);
        assert!(found.zip(&places).all(|(at, place)| place.contains(&at)), "{:?} {places:?}", midi.notes);
        assert_eq!((midi.notes[2].at + midi.notes[2].length, midi.end), (midi.end, (sound.len() as f64 / 30.0).round() as u32));
        // How the keys were set, for those that sound and not for those that were pressed.
        let voices: Vec<Voice> = midi.own.iter().map(|(_, own)| serde_json::from_slice(&own[8..]).unwrap()).collect();
        assert_eq!(voices.iter().map(|voice| (voice.sound.as_str(), voice.tuning[6], voice.tuning[4])).collect::<Vec<_>>(), [("kanun", -50.0, 0.0), ("piano", -50.0, 0.0)]);
        assert!(midi.own[0].0 == 0 && places[2].contains(&midi.own[1].0), "{:?} {places:?}", midi.own);
    }

    #[test]
    fn what_a_korg_plays_is_written_down_where_its_sound_is() {
        let mut bench = Bench::new("korg", 1.0, 48000, 256);
        bench.engine.ask(Ask::Song(Song { tracks: vec![Line::default(); 2], tempo: 100.0, ..Song::default() }));
        let says = |bench: &mut Bench, bytes: &[u8]| {
            let time = card::now();
            bench.engine.write_down(bytes, time);
            time
        };
        bench.until("now", 1.0);
        // Before the recording: a sound with its bank, a volume that changes, and a note that is held.
        for bytes in [&[0xB3, 0, 121][..], &[0xB3, 32, 5], &[0xC3, 40], &[0xB3, 7, 50], &[0xB3, 7, 90], &[0x93, 60, 100], &[0xF8], &[0xC3]] {
            says(&mut bench, bytes);
        }
        let paths = [bench.path("korg.wav"), bench.path("voice.wav")];
        let reels = vec![Reel { track: 0, path: paths[0].clone(), inputs: vec![2, 3], notes: true }, Reel { track: 1, path: paths[1].clone(), inputs: vec![0], notes: false }];
        bench.engine.ask(Ask::Play { from: 0, counted: 0, around: None, until: None, reels });
        bench.until("rolling", 3.0);
        let mut times = vec![];
        for (place, bytes) in [(5000, [0x83, 60, 64]), (10_000, [0x93, 62, 80]), (20_000, [0xE3, 0, 80]), (30_000, [0x83, 62, 0]), (40_000, [0x99, 36, 127])] {
            bench.run_to(place);
            times.push(says(&mut bench, &bytes));
        }
        bench.run_to(50_000);
        let first = bench.engine.recording.as_ref().unwrap().rolls[0].first.load(Acquire) as f64;
        let began = bench.engine.starts().unwrap()[0];
        // The cable comes out, and a key was down.
        for channel in 0..16 {
            let time = says(&mut bench, &[0xB0 | channel, 123, 0]);
            times.extend((channel == 9).then_some(time));
        }
        bench.engine.ask(Ask::Stop);
        assert_eq!(bench.until("recorded", 3.0)["error"], Value::Null);
        assert!(!crate::played::beside(Path::new(&paths[1])).exists());
        let midi = notes(&paths[0]);
        assert_eq!(midi.rest.iter().take(4).map(|(at, bytes)| (*at, &bytes[..])).collect::<Vec<_>>(), [(0, &[0xB3, 0, 121][..]), (0, &[0xB3, 7, 90]), (0, &[0xB3, 32, 5]), (0, &[0xC3, 40])]);
        assert_eq!(midi.notes.iter().map(|note| (note.channel, note.key, note.strength)).collect::<Vec<_>>(), [(4, 62, 80), (10, 36, 127)]);
        let place = |time: u64| ((time as f64 - began) * 48e-6 - first) / 30.0;
        let found = [midi.notes[0].at, midi.rest[4].0, midi.notes[0].at + midi.notes[0].length, midi.notes[1].at, midi.notes[1].at + midi.notes[1].length];
        assert_eq!(found.len(), times[1..].len());
        for (found, time) in found.iter().zip(&times[1..]) {
            assert!((*found as f64 - place(*time)).abs() < 5.0, "{found} {}", place(*time));
        }
    }

    #[test]
    fn the_singer_hears_an_own_mix_in_the_same_place() {
        for (limit, name) in [(true, "own-late"), (false, "own")] {
            let mut bench = Bench::new(name, 2.0, 48000, 256);
            let (line, sound) = bench.music(48000, 4);
            // The desk listens to another track alone. The singer goes on hearing the music, 6 decibels softer.
            let music = Line { cue: Some(-6.0), strip: Strip { muted: true, ..Strip::default() }, ..line };
            let alone = Line { cue: Some(-60.0), strip: Strip { solo: true, ..Strip::default() }, ..Line::default() };
            bench.engine.ask(Ask::Phones(Phones { output: Some(2), only_click: true, talk: Some(2), ..Phones::default() }));
            bench.engine.ask(Ask::Song(Song { tracks: vec![music, alone], master: Master { limit, ..Master::default() }, ..Song::default() }));
            let reels = [0, 7].map(|input| Reel { track: 7, path: bench.path(&format!("{input}.wav")), inputs: vec![input], notes: false }).to_vec();
            bench.engine.ask(Ask::Play { from: -48000, counted: 0, around: None, until: None, reels });
            let ahead = bench.until("rolling", 3.0)["ahead"][1].as_i64().unwrap();
            bench.run_to(60000);
            bench.engine.ask(Ask::Talk { on: true });
            bench.run_to(120000);
            bench.said.lock().unwrap().clear();
            assert_eq!(bench.until("now", 1.0)["talking"], true);
            bench.engine.ask(Ask::Talk { on: false });
            bench.run_to(150000);
            bench.engine.ask(Ask::Stop);
            assert_eq!(bench.until("recorded", 3.0)["error"], Value::Null);
            let (desk, singer) = (whole(&bench.path("0.wav")), whole(&bench.path("7.wav")));
            let at = |place: i64| (place + 48000 - ahead) as usize;
            for place in 6000..50000 {
                assert!((singer[at(place)] - sound(place) * amplitude(-6.0)).abs() < 1e-5, "{limit}: {place}: {} {}", singer[at(place)], sound(place));
            }
            // The count-in is heard only by the singer, and nothing else is heard at the desk.
            assert!(singer[at(-47000)..at(-1000)].iter().any(|sample| sample.abs() > 0.05));
            assert!(desk.iter().all(|sample| sample.abs() < 1e-6));
            // While the desk speaks, its microphone is heard over softer music. Here it hears 220 hertz.
            let loud = |sound: &[f32], place: i64| {
                let (sine, cosine) = sound[at(place)..at(place) + 12000].iter().enumerate().fold((0.0, 0.0), |(sine, cosine), (index, sample)| {
                    let turn = index as f32 * 220.0 * std::f32::consts::TAU / 48000.0;
                    (sine + sample * turn.sin(), cosine + sample * turn.cos())
                });
                sine.hypot(cosine) / 6000.0
            };
            assert!((loud(&singer, 90000) - 0.25).abs() < 0.01 && loud(&desk, 90000) < 1e-3, "{} {}", loud(&singer, 90000), loud(&desk, 90000));
            assert!(loud(&singer, 135000) < 0.01);
        }
    }

    #[test]
    fn without_outputs_for_the_singer_the_desk_speaks_through_the_mix() {
        let mut bench = Bench::new("through", 2.0, 48000, 256);
        bench.engine.ask(Ask::Phones(Phones { talk: Some(2), talk_volume: -6.0, ..Phones::default() }));
        bench.engine.ask(Ask::Play { from: 0, counted: 0, around: None, until: None, reels: vec![Reel { track: 7, path: bench.path("0.wav"), inputs: vec![0], notes: false }] });
        bench.until("rolling", 3.0);
        bench.engine.ask(Ask::Talk { on: true });
        bench.run_to(48000);
        bench.engine.ask(Ask::Stop);
        bench.until("recorded", 3.0);
        let peak = whole(&bench.path("0.wav"))[30000..40000].iter().fold(0f32, |peak, sample| peak.max(sample.abs()));
        assert!((peak - 0.25 * amplitude(-6.0)).abs() < 1e-3, "{peak}");
        assert!(Phones { output: Some(4), ..Phones::default() }.valid() && Phones { output: Some(4), ..Phones::default() }.outputs() == 6);
        assert!(!Phones { output: Some(1), ..Phones::default() }.valid() && !Phones { talk: Some(64), ..Phones::default() }.valid() && !Phones { volume: f32::NAN, ..Phones::default() }.valid());
    }

    mod plugs {
        use super::*;
        use crate::rack::tests::{DELAY, FOLLOW, GAIN, Shelf, TROUBLE};

        impl Bench {
            /// Waits until so many processes with plug-ins are there, and the card's thread has them.
            fn fitted(&mut self, count: usize) {
                (0..count).for_each(|_| drop(self.until("plug_ready", 20.0)));
                self.until("now", 1.0);
                assert!(!self.engine.refits);
            }

            /// What it is from now on, as soon as the card has told the time of both its sides.
            fn latency(&mut self) -> f64 {
                self.said.lock().unwrap().clear();
                (0..200).find_map(|_| self.until("now", 1.0)["latency"].as_f64()).unwrap()
            }

            fn listen(&mut self, inputs: Vec<u16>) -> Consumer<f32> {
                let (ring, heard) = RingBuffer::new(1 << 19);
                let catch = Catch::new(inputs, ring, RingBuffer::new(4).0);
                let _ = self.engine.device.as_mut().unwrap().ask.push(Some(Box::new(catch)));
                heard
            }
        }

        const HALF: f64 = -6.020_599_913_279_624;

        /// One track with plug-ins that need a long time, the same one without them, and one between. What the
        /// microphone hears is all of them at the same place, to the sample.
        #[test]
        fn tracks_with_plug_ins_stay_with_the_others() {
            patiently(|round, pace| {
                let mut bench = Bench::new(&format!("plugs{round}"), pace, 48000, 256);
                let (shelf, (line, sound)) = (Shelf::new(&format!("stay{round}")), bench.music(48000, 4));
                let with = |plugs| Line { plugs, ..line.clone() };
                let tracks = vec![with(vec![shelf.set(1, &[(GAIN, HALF), (DELAY, 3000.0)])]), line.clone(), with(vec![shelf.set(2, &[(GAIN, HALF)]), shelf.set(3, &[(GAIN, HALF), (DELAY, 77.0)])])];
                let strip = |line: Line| Line { strip: Strip { volume: -12.0, ..Strip::default() }, ..line };
                let master = Master { limit: true, ..Master::default() };
                // The plug-ins of the mix are not used while something is recorded.
                let song = Song { tracks: tracks.into_iter().map(strip).collect(), master, plugs: vec![shelf.set(4, &[(GAIN, -30.0), (DELAY, 500.0)])], states: shelf.0.clone(), ..Song::default() };
                bench.engine.ask(Ask::Song(song));
                bench.fitted(3);
                let reels = vec![Reel { track: 7, path: bench.path("take.wav"), inputs: vec![0], notes: false }, Reel { track: 8, path: bench.path("count.wav"), inputs: vec![1], notes: false }];
                bench.engine.ask(Ask::Play { from: -24000, counted: -1_000_000_000, around: None, until: None, reels });
                let ahead = bench.until("rolling", 3.0)["ahead"][0].as_i64().unwrap();
                bench.run_to(96000);
                bench.engine.ask(Ask::Stop);
                assert_eq!(bench.until("recorded", 3.0)["error"], Value::Null);
                if bench.late() {
                    return false;
                }
                count(&bench.path("count.wav"), 90000);
                let (take, loud) = (whole(&bench.path("take.wav")), amplitude(-12.0) * (0.5 + 1.0 + 0.25));
                for place in 4800..90000 {
                    let recorded = take[(place + 24000 - ahead) as usize];
                    assert!((recorded - sound(place) * loud).abs() < 1e-4, "{place}: {recorded} {}", sound(place) * loud);
                }
                // The first sound of the song is there too, although the slowest plug-ins had to begin before it.
                assert!((0..256).any(|place| take[(place + 24000 - ahead) as usize].abs() > 0.01));
                true
            });
        }

        /// The plug-ins of the mix make everything later: the metronome waits for the music, and so does the singer's own
        /// mix. Whatever is changed meanwhile, nothing moves, and in a loop the plug-ins know the place in the song.
        #[test]
        fn the_metronome_and_the_singer_wait_for_the_plug_ins_of_the_mix() {
            patiently(|round, pace| {
                let mut bench = Bench::new(&format!("whole{round}"), pace, 48000, 256);
                let shelf = Shelf::new(&format!("whole{round}"));
                let mut writer = Writer::create(&bench.folder.join("beats.wav"), 1, 48000).unwrap();
                writer.write(&(0..240_000).map(|place| if place % 24000 == 0 { 0.5 } else { 0.0 }).collect::<Vec<_>>()).unwrap();
                writer.finish().unwrap();
                let piece = Piece { path: bench.path("beats.wav"), at: 0, from: 0, length: 240_000, fade_in: 0, fade_out: 0 };
                let line = Line { pieces: vec![piece], plugs: vec![shelf.set(1, &[(DELAY, 900.0)])], ..Line::default() };
                let master = Master { limit: true, ..Master::default() };
                let song = Song { tracks: vec![line], master, plugs: vec![shelf.set(2, &[(DELAY, 5000.0)])], states: shelf.0.clone(), ..Song::default() };
                bench.engine.ask(Ask::Phones(Phones { output: Some(2), ..Phones::default() }));
                bench.engine.ask(Ask::Click { on: true, volume: -6.0 });
                bench.engine.ask(Ask::Song(song.clone()));
                bench.fitted(2);
                bench.engine.ask(Ask::Play { from: 12000, counted: 0, around: None, until: None, reels: vec![] });
                let mut heard = bench.listen(vec![0, 7]);
                bench.run_to(60000);
                bench.engine.ask(Ask::Song(Song { beats: 3, ..song }));
                bench.run_to(160_000);
                if bench.late() {
                    return false;
                }
                let samples: Vec<f32> = std::iter::from_fn(|| heard.pop().ok()).collect();
                let (desk, singer): (Vec<f32>, Vec<f32>) = samples.chunks_exact(2).map(|frame| (frame[0], frame[1])).unzip();
                for side in [&desk, &singer] {
                    // In the first frame of a beat there is only the music, and right after it the metronome.
                    let beats: Vec<usize> = (1000..side.len() - 1000).filter(|at| side[*at] > 0.45 && side[at - 1].abs() < 1e-6 && side[at - 900].abs() < 1e-6 && side[at + 1].abs() > 1e-3).collect();
                    assert!(beats.len() >= 5 && beats.windows(2).all(|pair| pair[1] - pair[0] == 24000), "{beats:?}");
                }
                assert!((0..desk.len()).all(|at| (desk[at] - singer[at]).abs() < 1e-5));
                true
            });
        }

        #[test]
        fn plug_ins_know_the_place_in_a_loop() {
            patiently(|round, pace| {
                let mut bench = Bench::new(&format!("places{round}"), pace, 48000, 256);
                let shelf = Shelf::new(&format!("places{round}"));
                let plugs = vec![shelf.set(1, &[(FOLLOW, 1.0), (DELAY, 700.0)])];
                bench.engine.ask(Ask::Song(Song { tracks: vec![Line { plugs, ..Line::default() }], master: Master { limit: false, ..Master::default() }, states: shelf.0.clone(), ..Song::default() }));
                bench.fitted(1);
                let mut heard = bench.listen(vec![0]);
                bench.run_to(0);
                std::thread::sleep(Duration::from_millis(100).div_f64(pace));
                bench.engine.ask(Ask::Play { from: 1000, counted: 0, around: Some((10000, 30000)), until: None, reels: vec![] });
                std::thread::sleep(Duration::from_millis(1500).div_f64(pace));
                if bench.late() {
                    return false;
                }
                let samples: Vec<f32> = std::iter::from_fn(|| heard.pop().ok()).collect();
                let begin = samples.windows(2).position(|pair| pair[0] < -0.4 && pair[1] >= 0.0).unwrap() as i64 + 1;
                let route = Route::new(1000, Some((10000, 30000)));
                // In the block where the loop goes back it may be told a moment later.
                let wrong = (0..samples.len() as i64 - begin).filter(|elapsed| (samples[(begin + elapsed) as usize] - route.place(*elapsed).0 as f32 / 4_800_000.0).abs() > 1e-6).count();
                assert!(samples.len() > 60000 && wrong < 3 * BLOCK, "{} {wrong}", samples.len());
                true
            });
        }

        /// A plug-in is added while the music plays, and later one falls while something is recorded.
        #[test]
        fn a_plug_in_comes_and_another_one_falls_while_the_music_plays() {
            patiently(|round, pace| {
                let mut bench = Bench::new(&format!("comes{round}"), pace, 48000, 256);
                let (shelf, (line, sound)) = (Shelf::new(&format!("comes{round}")), bench.music(48000, 5));
                let master = Master { limit: false, ..Master::default() };
                let plugs = vec![shelf.set(1, &[(GAIN, HALF), (DELAY, 1500.0)])];
                let plain = Song { tracks: vec![line.clone(), line.clone()], master, states: shelf.0.clone(), ..Song::default() };
                let fitted = Song { tracks: vec![Line { plugs, ..line.clone() }, line], ..plain.clone() };
                bench.engine.ask(Ask::Song(plain));
                bench.engine.ask(Ask::Play { from: 0, counted: 0, around: None, until: None, reels: vec![] });
                let mut heard = bench.listen(vec![0]);
                bench.run_to(20000);
                bench.engine.ask(Ask::Song(fitted));
                bench.fitted(1);
                bench.run_to(120_000);
                bench.engine.ask(Ask::Stop);
                let samples: Vec<f32> = std::iter::from_fn(|| heard.pop().ok()).collect();
                let at = |samples: &[f32], place: i64, loud: f32| (0..samples.len() - 50).find(|start| (0..50).all(|index| (samples[start + index] - sound(place + index as i64) * loud).abs() < 1e-5));
                // First both as they are, and at the end one of them half as loud. Between them it waits for a moment.
                let (first, last) = (at(&samples, 5000, 2.0), at(&samples, 110_000, 1.5));
                if last.is_none() && bench.late() {
                    return false;
                }
                let waited = last.unwrap() - first.unwrap() - 105_000;
                assert!((1500..1500 + 1024 + 600).contains(&waited), "{waited}");

                let reels = vec![Reel { track: 7, path: bench.path("take.wav"), inputs: vec![0], notes: false }, Reel { track: 8, path: bench.path("count.wav"), inputs: vec![1], notes: false }];
                bench.engine.ask(Ask::Play { from: 0, counted: 0, around: None, until: None, reels });
                let ahead = bench.until("rolling", 3.0)["ahead"][0].as_i64().unwrap();
                bench.run_to(48000);
                let before = bench.late(); // the process that falls takes this with it
                bench.engine.ask(Ask::Turn { plug: 1, knob: TROUBLE, value: 1.0, serial: 2 });
                assert_eq!(bench.until("plug_fell", 5.0)["plugs"], json!([1]));
                bench.until("plug_ready", 10.0);
                let again = bench.engine.position();
                bench.run_to(again + 40000);
                bench.engine.ask(Ask::Stop);
                let done = bench.until("recorded", 3.0);
                assert_eq!((&done["error"], &done["lost"]), (&Value::Null, &json!(0)));
                count(&bench.path("count.wav"), 90000); // not one sample of the recording is missing
                let take = whole(&bench.path("take.wav"));
                let loud = |place: i64| {
                    let (recorded, sound) = (take[(place - ahead) as usize], sound(place));
                    if (recorded - sound * 1.5).abs() < 1e-5 { 1.5 } else if (recorded - sound * 2.0).abs() < 1e-5 { 2.0 } else { 0.0 }
                };
                // Until it falls it is half as loud, then as it is, then half as loud again. It never leaves its place.
                let wrong = (4800..48000).chain(again + 20000..again + 38000).find(|place| loud(*place) != 1.5);
                let without = (48000..again + 20000).filter(|place| loud(*place) == 2.0).count();
                let other = (48000..again + 20000).filter(|place| loud(*place) == 0.0).count();
                let right = wrong.is_none() && without > 500 && other <= 4 * 128;
                assert!(right || before || bench.late(), "{again} {wrong:?} {without} {other}");
                right
            });
        }

        /// A singer hears the own voice through the plug-ins, with as little delay as the card allows. What is recorded is
        /// the voice as it was sung.
        #[test]
        fn a_voice_is_heard_through_its_plug_ins_and_recorded_without_them() {
            patiently(|round, pace| {
                let mut bench = Bench::new(&format!("voice{round}"), pace, 48000, 512);
                let shelf = Shelf::new(&format!("voice{round}"));
                let line = |plugs| Line { inputs: vec![2], monitor: true, plugs, ..Line::default() };
                let song = |plugs, whole| Song { tracks: vec![line(plugs)], master: Master { limit: false, ..Master::default() }, plugs: whole, states: shelf.0.clone(), ..Song::default() };
                bench.engine.ask(Ask::Song(song(vec![], vec![])));
                let before = bench.latency();
                bench.engine.ask(Ask::Song(song(vec![shelf.set(1, &[(GAIN, HALF), (DELAY, 48.0)])], vec![shelf.set(2, &[(DELAY, 9000.0)])])));
                bench.fitted(2);
                let after = bench.latency();
                assert!((after - before - (512.0 + 48.0) / 48.0).abs() < 0.1, "{before} {after}");
                let reels = vec![Reel { track: 0, path: bench.path("voice.wav"), inputs: vec![2], notes: false }, Reel { track: 1, path: bench.path("heard.wav"), inputs: vec![0], notes: false }];
                bench.engine.ask(Ask::Play { from: 0, counted: 0, around: None, until: None, reels });
                bench.run_to(48000);
                bench.engine.ask(Ask::Stop);
                bench.until("recorded", 3.0);
                let (voice, heard) = (whole(&bench.path("voice.wav")), whole(&bench.path("heard.wav")));
                let way = (after * 48.0).round() as usize;
                let wrong = (20000..40000).find(|index| (heard[*index] - voice[index - way] * 0.5).abs() >= 1e-5);
                assert!(wrong.is_none() || bench.late(), "{wrong:?}");
                wrong.is_none()
            });
        }
    }

    #[test]
    fn a_keyboard_is_understood() {
        assert!(matches!(Touch::from_midi(&[0x90, 60, 127], None), Some(Touch::On { key: 60, strength }) if strength == 1.0));
        assert!(matches!(Touch::from_midi(&[0x91, 60, 0], None), Some(Touch::Off { key: 60 })));
        assert!(Touch::from_midi(&[0x91, 60, 90], Some(1)).is_none());
        assert!(matches!(Touch::from_midi(&[0xB0, 64, 127], Some(1)), Some(Touch::Pedal { down: true })));
        assert!(matches!(Touch::from_midi(&[0xE0, 0, 64], None), Some(Touch::Bend { cents }) if cents == 0.0));
        assert!(Touch::from_midi(&[0xF0, 0x42], None).is_none() && Touch::from_midi(&[0x90], None).is_none() && Touch::from_midi(&[], None).is_none());
    }
}
