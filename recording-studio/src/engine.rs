//! The engine: plays the tracks, records the inputs and mixes, in a process of its own.
//!
//! Two calls come from the sound card's own threads: one brings what the microphones heard, one asks for what
//! the headphones play. They never wait, allocate or touch a disk. Everything else reaches them through rings:
//! a thread that reads the disk ahead of them, and one that writes behind them.
//!
//! A place in the song is a frame. "Elapsed" is how many frames were played since play was pressed; with a loop
//! it goes on while the place in the song goes back. Whatever is recorded is placed by the times the sound card
//! gives, so that a voice lands where the singer heard the music, not where the computer got the sound.

use crate::card::{self, Faults, Open, Wish};
use crate::dsp::{BLOCK, Mixer, QUIET, amplitude};
use crate::model::{MAX_TRACKS, Master, Strip};
use crate::tape::{Piece, Tape};
use crate::wav::{Writer, repair};
use rtrb::{Consumer, Producer, RingBuffer};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering::*};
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
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Song {
    pub tracks: Vec<Line>,
    pub master: Master,
    pub tempo: f64,
    pub beats: u32,
}

impl Default for Song {
    fn default() -> Self {
        Song { tracks: vec![], master: Master::default(), tempo: 120.0, beats: 4 }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Reel {
    pub track: usize,
    pub path: String,
    pub inputs: Vec<u16>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Ask {
    Cards,
    Open { input: Option<String>, output: String, rate: u32, buffer: u32, #[serde(default)] extra: i64 },
    Close,
    Song(Song),
    Strip { track: usize, strip: Strip },
    Master { master: Master, tempo: f64 },
    Click { on: bool, volume: f32 },
    /// from may be before the beginning of the song, for a count-in. With reels it also records.
    Play { from: i64, #[serde(default)] counted: i64, #[serde(default)] around: Option<(i64, i64)>, #[serde(default)] until: Option<i64>, #[serde(default)] reels: Vec<Reel> },
    Stop,
    /// Plays a sound and listens for it, to find the delay that the card does not tell about.
    Measure { input: u16 },
    /// Pulls the plug of the test card.
    Unplug,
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
    out_index: AtomicU64,
    playing: AtomicBool,
    peaks: [AtomicU32; MAX_TRACKS],
    squares: [AtomicU32; MAX_TRACKS],
    inputs: [AtomicU32; MAX_INPUTS],
    mix: [AtomicU32; 2],
    mix_square: AtomicU32,
    reduction: AtomicU32,
    load: AtomicU32,
    late: AtomicU32, // blocks that the disk did not bring in time
    probe: AtomicU64,
}

/// Keeps the highest until it is read. Numbers that are not negative sort like their bits.
fn raise(place: &AtomicU32, value: f32) {
    place.fetch_max(value.max(0.0).to_bits(), Relaxed);
}

fn drop_to_zero(place: &AtomicU32) -> f32 {
    f32::from_bits(place.swap(0, Relaxed))
}

/// Something to play, made ready outside the sound card's threads.
struct Scene {
    mixer: Mixer,
    keep: bool, // the tracks are the same: go on with the filters and rooms of the scene before
    tapes: Vec<Consumer<[f32; 2]>>,
    owed: Vec<usize>, // frames that came too late, to be skipped
    monitors: Vec<Option<(u16, u16)>>,
    route: Route,
    when: Option<u64>, // the frame of the output at which elapsed is zero
    began: Arc<AtomicU64>,
    counted: i64, // clicks are heard before this place, also when the metronome is off
    playing: bool,
    tempo: f64,
    beats: i64,
}

enum Tell {
    Scene(Box<Scene>),
    Stop,
    Strip(usize, Strip),
    Master(Master, f64),
    Click(bool, f32),
    Probe(Box<[f32]>),
}

enum Trash {
    Scene(#[allow(dead_code)] Box<Scene>),
    Probe(#[allow(dead_code)] Box<[f32]>),
    Catch(#[allow(dead_code)] Box<Catch>),
}

/// Where the recorded samples go.
struct Catch {
    inputs: Vec<u16>,
    ring: Producer<f32>,
    gaps: Producer<(u64, u64)>, // after so many frames, so many are missing
    frames: u64,
    pending: u64,
    first: Arc<AtomicU64>, // the frame of the input that is first in the files
}

type Stamp = (u64, u64); // a frame and its time in nanoseconds

/// Frames that the card itself lost, judged by its clock.
struct Clock {
    rate: f64,
    index: u64,
    next: u64,
}

impl Clock {
    fn missed(&mut self, time: u64, frames: usize, gap: bool) -> u64 {
        let late = (time as f64 - self.next as f64) * self.rate / 1e9;
        let missed = if gap && self.next > 0 && late > frames as f64 / 4.0 && late < self.rate * 10.0 { late.round() as u64 } else { 0 };
        self.next = time + (frames as f64 * 1e9 / self.rate) as u64;
        self.index += missed;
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
        }
        if let Some(catch) = &mut self.catch {
            if catch.frames > 0 || catch.pending > 0 {
                catch.pending += missed;
            }
            let count = frames * catch.inputs.len();
            if catch.pending > 0 && catch.ring.slots() >= count && catch.gaps.push((catch.frames, catch.pending)).is_ok() {
                catch.pending = 0;
            }
            if catch.pending == 0 && let Ok(chunk) = catch.ring.write_chunk_uninit(count) {
                chunk.fill_from_iter(data.chunks_exact(self.channels).flat_map(|frame| catch.inputs.iter().map(|input| frame[*input as usize])));
                catch.frames += frames as u64;
            } else {
                catch.pending += frames as u64; // the disk is more than ten seconds behind
            }
        }
        self.clock.index += frames as u64;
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
    monitor: Consumer<f32>,
    ins: usize,
    primed: bool,
    heard: Vec<f32>, // the monitored inputs of this block
    told: Consumer<Tell>,
    trash: Producer<Trash>,
    scene: Box<Scene>,
    next: Option<Box<Scene>>,
    elapsed: i64,
    fade: f32,
    stopping: bool,
    click: (bool, f32),
    ringing: Option<(usize, bool)>,
    probe: Option<(Box<[f32]>, usize)>,
}

impl Speak {
    fn run(&mut self, data: &mut [f32], time: u64) {
        let began = Instant::now();
        let frames = data.len() / self.channels;
        let gap = self.faults.new_gap[1].swap(false, Relaxed);
        self.clock.missed(time, frames, gap);
        let _ = self.stamps.push((self.clock.index, time));
        while let Ok(told) = self.told.pop() {
            self.obey(told);
        }
        self.hear(frames);
        let mut done = 0;
        while done < frames {
            let now = self.clock.index + done as u64;
            let mut count = (frames - done).min(BLOCK);
            if let Some(next) = &self.next {
                let when = next.when.unwrap_or(now);
                if when <= now {
                    self.change(now);
                } else {
                    count = count.min((when - now) as usize);
                }
            }
            let mix = self.block(done, count, now);
            for index in 0..count {
                let frame = &mut data[(done + index) * self.channels..][..self.channels];
                frame.fill(0.0);
                if self.channels == 1 {
                    frame[0] = (mix[0][index] + mix[1][index]) * 0.5;
                } else {
                    (frame[0], frame[1]) = (mix[0][index], mix[1][index]);
                }
            }
            done += count;
        }
        self.clock.index += frames as u64;
        self.shared.out_index.store(self.clock.index, Release);
        self.shared.playing.store(self.scene.playing, Release);
        let part = began.elapsed().as_secs_f64() / (frames as f64 / self.clock.rate);
        raise(&self.shared.load, part as f32);
    }

    fn obey(&mut self, told: Tell) {
        match told {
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
                    scene.tempo = tempo;
                }
            }
            Tell::Click(on, volume) => self.click = (on, volume),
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
        }
        // When it came too late, what should have been heard by now is skipped.
        let late = (now - next.when.unwrap_or(now)) as usize;
        next.owed.iter_mut().for_each(|owed| *owed = late);
        next.began.store(now - late as u64, Release);
        self.elapsed = late as i64;
        self.fade = if self.scene.playing && next.playing { 1.0 } else { 0.0 };
        self.stopping = false;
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
            }
            self.primed = true;
        }
        if self.primed && let Ok(chunk) = self.monitor.read_chunk(size) {
            for (place, sample) in self.heard.iter_mut().zip(chunk) {
                *place = sample;
            }
        }
    }

    fn block(&mut self, done: usize, count: usize, now: u64) -> crate::dsp::Stereo {
        let Speak { scene, shared, heard, ins, .. } = self;
        let mut mix = QUIET;
        scene.mixer.begin(&mut mix);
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
            if let Some((left, right)) = scene.monitors[track] && *ins > left.max(right) as usize && (done + count) * *ins <= heard.len() {
                for index in 0..count {
                    let frame = &heard[(done + index) * *ins..][..*ins];
                    block[0][index] += frame[left as usize];
                    block[1][index] += frame[right as usize];
                }
            }
            scene.mixer.add(track, &mut block, count, &mut mix);
            raise(&shared.peaks[track], scene.mixer.channels[track].peak);
            raise(&shared.squares[track], scene.mixer.channels[track].square);
        }
        scene.mixer.finish(&mut mix, count);
        raise(&shared.mix[0], scene.mixer.peaks[0]);
        raise(&shared.mix[1], scene.mixer.peaks[1]);
        raise(&shared.mix_square, scene.mixer.square);
        raise(&shared.reduction, scene.mixer.reduction());
        if late {
            shared.late.fetch_add(1, Relaxed);
        }
        self.clicks(&mut mix, count);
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
            self.shared.position.store(self.scene.route.place(self.elapsed).0, Release);
            if self.stopping {
                (self.scene.playing, self.stopping) = (false, false);
            }
        }
        mix
    }

    /// The metronome. It goes only to the headphones, never into a recording or an export.
    fn clicks(&mut self, mix: &mut crate::dsp::Stereo, count: usize) {
        let (scene, rate) = (&self.scene, self.clock.rate);
        let (beat, volume) = (rate * 60.0 / scene.tempo, amplitude(self.click.1));
        let delay = scene.mixer.delay() as i64; // the music comes out this much later
        for index in 0..count {
            if scene.playing && self.elapsed + index as i64 >= delay {
                let place = scene.route.place(self.elapsed + index as i64 - delay).0;
                let number = (place as f64 / beat).ceil();
                if (number * beat).ceil() as i64 == place && (self.click.0 || place < scene.counted) {
                    self.ringing = Some((0, (number as i64).rem_euclid(scene.beats) == 0));
                }
            }
            if let Some((at, first)) = &mut self.ringing {
                let time = *at as f32 / rate as f32;
                let sound = (time * if *first { 1760.0 } else { 1175.0 } * std::f32::consts::TAU).sin() * (-time * 90.0).exp() * volume * 0.5;
                mix[0][index] += sound;
                mix[1][index] += sound;
                *at += 1;
                if time > 0.08 {
                    self.ringing = None;
                }
            }
        }
    }
}

// ---------------------------------------------------------------- the disk

struct Spool {
    tapes: Vec<(Tape, Producer<[f32; 2]>)>,
    route: Route,
    elapsed: i64,
}

impl Spool {
    /// Reads ahead as far as there is room, or up to so many frames. Says whether there was anything to do.
    fn fill(&mut self, most: i64) -> bool {
        let start = self.elapsed;
        let (mut left, mut right) = ([0.0; 4096], [0.0; 4096]);
        while self.elapsed - start < most && self.tapes.iter().all(|(_, ring)| ring.slots() >= 4096) && !self.tapes.is_empty() {
            let (place, straight) = self.route.place(self.elapsed);
            let count = straight.min(4096) as usize;
            for (tape, ring) in &mut self.tapes {
                tape.read(place, &mut left[..count], &mut right[..count]);
                if let Ok(chunk) = ring.write_chunk_uninit(count) {
                    chunk.fill_from_iter(left[..count].iter().zip(&right[..count]).map(|(left, right)| [*left, *right]));
                }
            }
            self.elapsed += count as i64;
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
    lost: u64,
    error: Option<&'static str>,
}

/// Writes until the sound card's side is gone. A file that fails keeps what it already has.
fn write_behind(mut ring: Consumer<f32>, mut gaps: Consumer<(u64, u64)>, mut writers: Vec<(Writer, PathBuf, Vec<usize>)>, width: usize, trouble: Arc<AtomicBool>) -> Written {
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
            result.lost += lost;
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
    let mut frames = u64::MAX;
    for (writer, path, _) in writers {
        let whole = if result.error.is_some() { drop(writer); repair(&path) } else { writer.finish().or_else(|_| repair(&path)) };
        frames = frames.min(whole.unwrap_or(0));
    }
    result.frames = frames.min(result.frames);
    result
}

// ---------------------------------------------------------------- the engine

struct Recording {
    first: Arc<AtomicU64>,
    began: Arc<AtomicU64>,
    writer: JoinHandle<Written>,
    trouble: Arc<AtomicBool>,
    shift: i64,
    ahead: i64, // the elapsed time of the first recorded frame
    told: bool,
    gaps: u32,
    asked: Instant,
}

struct Device {
    _open: Open,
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

pub struct Engine {
    faster: f64,
    test: bool,
    say: Box<dyn FnMut(Value) + Send>,
    device: Option<Device>,
    wanted: Option<(Wish, i64)>, // a card that was lost and is looked for
    tried: Instant,
    song: Song,
    click: (bool, f32),
    spools: mpsc::Sender<Option<Spool>>,
    route: Route,
    counted: i64,
    until: Option<i64>,
    recording: Option<Recording>,
    said: Instant,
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
            song: Song::default(),
            click: (false, -12.0),
            spools,
            route: Route::new(0, None),
            counted: i64::MIN,
            until: None,
            recording: None,
            said: Instant::now(),
        }
    }

    pub fn ask(&mut self, ask: Ask) {
        let result = match ask {
            Ask::Cards => {
                let cards = card::list(self.test);
                (self.say)(json!({"is": "cards", "cards": cards}));
                Ok(())
            }
            Ask::Open { input, output, rate, buffer, extra } => {
                self.close(None);
                self.wanted = None;
                self.open(Wish { input, output, rate, buffer }, extra)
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
                self.tell(Tell::Master(master, tempo));
                Ok(())
            }
            Ask::Click { on, volume } => {
                self.click = (on, volume);
                self.tell(Tell::Click(on, volume));
                Ok(())
            }
            Ask::Play { from, counted, around, until, reels } => self.play(from, counted, around, until, reels),
            Ask::Stop => {
                self.stop(None);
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

    fn tell(&mut self, told: Tell) {
        if let Some(device) = &mut self.device {
            // The ring holds a thousand; it is only full when the card stopped, and that is seen elsewhere.
            let _ = device.tell.push(told);
        }
    }

    fn open(&mut self, wish: Wish, extra: i64) -> Result<(), &'static str> {
        let shared = Arc::new(Shared {
            position: AtomicI64::new(self.route.start.max(0)),
            out_index: AtomicU64::new(0),
            playing: AtomicBool::new(false),
            peaks: [const { AtomicU32::new(0) }; MAX_TRACKS],
            squares: [const { AtomicU32::new(0) }; MAX_TRACKS],
            inputs: [const { AtomicU32::new(0) }; MAX_INPUTS],
            mix: [const { AtomicU32::new(0) }; 2],
            mix_square: AtomicU32::new(0),
            reduction: AtomicU32::new(0),
            load: AtomicU32::new(0),
            late: AtomicU32::new(0),
            probe: AtomicU64::new(u64::MAX),
        });
        let faults = Arc::new(Faults::default());
        let (tell, told) = RingBuffer::new(1024);
        let (ask, asked) = RingBuffer::new(16);
        let (in_trash, trash_a) = RingBuffer::new(64);
        let (out_trash, trash_b) = RingBuffer::new(256);
        let (in_stamps, stamps_a) = RingBuffer::new(4096);
        let (out_stamps, stamps_b) = RingBuffer::new(4096);
        let (scene, rate) = (Box::new(self.scene(wish.rate, vec![], false)), wish.rate as f64);
        let (calls, click) = ((faults.clone(), shared.clone()), self.click);
        let opened = card::open(&wish, faults.clone(), self.faster, move |inputs, outputs| {
            let ins = inputs as usize;
            let (to_monitor, monitor) = RingBuffer::new((ins * 8192 * 4).max(1));
            let clock = || Clock { rate, index: 0, next: 0 };
            let mut listen = Listen { channels: ins.max(1), clock: clock(), faults: calls.0.clone(), shared: calls.1.clone(), stamps: in_stamps, monitor: to_monitor, asked, trash: in_trash, catch: None };
            let mut speak = Speak {
                channels: outputs as usize,
                clock: clock(),
                faults: calls.0,
                shared: calls.1,
                stamps: out_stamps,
                monitor,
                ins,
                primed: false,
                heard: vec![0.0; ins * 8192],
                told,
                trash: out_trash,
                scene,
                next: None,
                elapsed: 0,
                fade: 0.0,
                stopping: false,
                click,
                ringing: None,
                probe: None,
            };
            (Box::new(move |data, time| listen.run(data, time)), Box::new(move |data, time| speak.run(data, time)))
        })?;
        let (inputs, outputs) = (opened.inputs, opened.outputs);
        (self.say)(json!({"is": "opened", "input": wish.input, "output": wish.output, "rate": wish.rate, "buffer": wish.buffer, "inputs": inputs, "outputs": outputs}));
        self.device = Some(Device { _open: opened, wish, extra, tell, ask, trash: [trash_a, trash_b], stamps: [stamps_a, stamps_b], recent: Default::default(), faults, shared, alive: (0, Instant::now()), inputs });
        Ok(())
    }

    fn close(&mut self, error: Option<&'static str>) {
        self.stop(error);
        self.device = None;
    }

    /// The song as the card's thread needs it.
    fn scene(&self, rate: u32, tapes: Vec<Consumer<[f32; 2]>>, playing: bool) -> Scene {
        let strips: Vec<Strip> = self.song.tracks.iter().map(|line| line.strip).collect();
        let tapes = if playing { tapes } else { strips.iter().map(|_| RingBuffer::new(1).1).collect() };
        Scene {
            mixer: Mixer::new(rate, &strips, self.song.master, self.song.tempo),
            keep: false,
            owed: vec![0; tapes.len()],
            tapes,
            monitors: self.song.tracks.iter().map(|line| if line.monitor { line.inputs.first().map(|first| (*first, *line.inputs.get(1).unwrap_or(first))) } else { None }).collect(),
            route: self.route,
            when: None,
            began: Arc::new(AtomicU64::new(u64::MAX)),
            counted: self.counted,
            playing,
            tempo: self.song.tempo,
            beats: self.song.beats.max(1) as i64,
        }
    }

    /// Reads the first part of the tracks and hands the rest to the thread that reads ahead.
    fn ready(&self, rate: u32, silent: Option<(i64, i64)>, silenced: &[usize]) -> Scene {
        let (mut tapes, mut rings) = (vec![], vec![]);
        for (index, line) in self.song.tracks.iter().enumerate() {
            let mut pieces = line.pieces.clone();
            if let Some((from, to)) = silent && silenced.contains(&index) {
                pieces = carve(pieces, from, to);
            }
            let (ring, consumer) = RingBuffer::new(rate as usize * 2);
            tapes.push((Tape::new(&pieces, rate), ring));
            rings.push(consumer);
        }
        let mut spool = Spool { tapes, route: self.route, elapsed: 0 };
        spool.fill(rate as i64 / 2);
        let _ = self.spools.send(Some(spool));
        self.scene(rate, rings, true)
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
        let Some(device) = &self.device else { return Ok(()) };
        let (rate, playing) = (device.wish.rate, device.shared.playing.load(Acquire));
        let mut scene = if playing {
            // It is made ready for a moment that is still ahead, so that the music does not stumble.
            let (now, position) = (device.shared.out_index.load(Acquire), device.shared.position.load(Acquire));
            let ahead = rate as i64 / 4 * self.faster.ceil() as i64;
            let route = Route::new(position, self.route.around);
            self.route = Route::new(route.place(ahead).0, self.route.around);
            let mut scene = self.ready(rate, None, &[]);
            scene.when = Some(now + ahead as u64);
            scene
        } else {
            self.scene(rate, vec![], false)
        };
        scene.keep = same;
        self.tell(Tell::Scene(Box::new(scene)));
        Ok(())
    }

    /// How many frames after it is played a sound comes back through the microphone, by the card's own clock.
    fn shift(&mut self) -> Option<i64> {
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
        Some(((starts[1] - starts[0]) * rate / 1e9).round() as i64 + device.extra)
    }

    fn play(&mut self, from: i64, counted: i64, around: Option<(i64, i64)>, until: Option<i64>, reels: Vec<Reel>) -> Result<(), &'static str> {
        if self.recording.is_some() {
            return Err("recording");
        }
        let device = self.device.as_ref().ok_or("no_card")?;
        let (rate, faster) = (device.wish.rate, self.faster);
        if !reels.is_empty() && (device.inputs == 0 || reels.iter().any(|reel| reel.inputs.is_empty() || reel.inputs.len() > 2 || reel.inputs.iter().any(|input| *input >= device.inputs))) {
            return Err("no_input");
        }
        (self.route, self.counted, self.until) = (Route::new(from, around), counted, until);
        if reels.is_empty() {
            let scene = self.ready(rate, None, &[]);
            self.tell(Tell::Scene(Box::new(scene)));
            return Ok(());
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        let shift = loop {
            match self.shift() {
                Some(shift) => break shift,
                None if Instant::now() > deadline => return Err("card_silent"),
                None => std::thread::sleep(Duration::from_millis(5)),
            }
        };
        let mut inputs: Vec<u16> = reels.iter().flat_map(|reel| reel.inputs.clone()).collect();
        inputs.sort();
        inputs.dedup();
        let mut writers = vec![];
        for reel in &reels {
            let path = PathBuf::from(&reel.path);
            let writer = Writer::create(&path, reel.inputs.len() as u16, rate).map_err(|error| if error.raw_os_error() == Some(28) { "disk_full" } else { "disk" })?;
            writers.push((writer, path, reel.inputs.iter().filter_map(|input| inputs.binary_search(input).ok()).collect()));
        }
        let width = inputs.len();
        let (ring, consumer) = RingBuffer::new(rate as usize * width * 10 * faster.ceil().min(4.0) as usize);
        let (gaps, gaps_out) = RingBuffer::new(1024);
        let (first, trouble) = (Arc::new(AtomicU64::new(u64::MAX)), Arc::new(AtomicBool::new(false)));
        let catch = Box::new(Catch { inputs, ring, gaps, frames: 0, pending: 0, first: first.clone() });
        let told = trouble.clone();
        let writer = std::thread::spawn(move || write_behind(consumer, gaps_out, writers, width, told));
        // The tracks that are recorded are not heard from the tape meanwhile.
        let recorded: Vec<usize> = reels.iter().map(|reel| reel.track).collect();
        let scene = self.ready(rate, Some((counted.max(from), until.unwrap_or(i64::MAX))), &recorded);
        let (began, delay) = (scene.began.clone(), scene.mixer.delay() as i64);
        let device = self.device.as_mut().ok_or("no_card")?;
        let _ = device.ask.push(Some(catch));
        let _ = device.tell.push(Tell::Scene(Box::new(scene)));
        let gaps = device.faults.gaps.load(Relaxed);
        self.recording = Some(Recording { first, began, writer, trouble, shift: shift + delay, ahead: 0, told: false, gaps, asked: Instant::now() });
        Ok(())
    }

    pub fn stop(&mut self, error: Option<&'static str>) {
        self.tell(Tell::Stop);
        let _ = self.spools.send(None);
        self.until = None;
        self.rolling();
        let Some(recording) = self.recording.take() else { return };
        let mut gaps = 0;
        if let Some(device) = &mut self.device {
            if error.is_none() {
                // The last note is still on its way from the headphones to the microphone and back.
                let way = recording.shift.max(0) as f64 / device.wish.rate as f64;
                std::thread::sleep(Duration::from_secs_f64((way.min(1.0) + 0.05) / self.faster));
            }
            let _ = device.ask.push(None);
            gaps = device.faults.gaps.load(Relaxed) - recording.gaps;
            let deadline = Instant::now() + Duration::from_millis(500);
            let mut open = true;
            while open && Instant::now() < deadline {
                while let Ok(trash) = device.trash[0].pop() {
                    open &= !matches!(trash, Trash::Catch(_));
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            if open {
                self.device = None; // the card stopped calling; closing it lets go of the recording
            }
        }
        let written = recording.writer.join().unwrap_or(Written { error: Some("internal"), ..Written::default() });
        (self.say)(json!({"is": "recorded", "frames": written.frames, "ahead": recording.ahead, "placed": recording.told, "lost": written.lost, "gaps": gaps, "error": written.error.or(error)}));
    }

    /// As soon as both sides run, it is known where in the song the recording begins.
    fn rolling(&mut self) {
        let Some(recording) = &mut self.recording else { return };
        let (first, began) = (recording.first.load(Acquire), recording.began.load(Acquire));
        if !recording.told && first != u64::MAX && began != u64::MAX {
            (recording.told, recording.ahead) = (true, first as i64 - began as i64 - recording.shift);
            let ahead = recording.ahead;
            (self.say)(json!({"is": "rolling", "ahead": ahead}));
        }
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
        let first = Arc::new(AtomicU64::new(u64::MAX));
        let catch = Catch { inputs: vec![input], ring, gaps: RingBuffer::new(4).0, frames: 0, pending: 0, first: first.clone() };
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
        (self.say)(json!({"is": "measured", "frames": found, "extra": extra, "alike": alike}));
        Ok(())
    }

    /// Called many times a second: looks after the card and the recording, and tells how things are.
    pub fn tick(&mut self) {
        self.rolling();
        self.shift();
        let mut gone = None;
        if let Some(device) = &mut self.device {
            for trash in &mut device.trash {
                while trash.pop().is_ok() {}
            }
            let alive = device.faults.alive.load(Relaxed);
            if alive != device.alive.0 {
                device.alive = (alive, Instant::now());
            }
            if device.faults.lost.load(Relaxed) || device.alive.1.elapsed() > Duration::from_secs(2) {
                gone = Some((device.wish.clone(), device.extra));
            }
        }
        if let Some(wanted) = gone {
            self.close(Some("card_gone"));
            (self.say)(json!({"is": "lost"}));
            (self.wanted, self.tried) = (Some(wanted), Instant::now());
        }
        if self.device.is_none() && self.tried.elapsed() > Duration::from_secs(2) && let Some((wish, extra)) = self.wanted.clone() {
            self.tried = Instant::now();
            if self.open(wish, extra).is_ok() {
                self.wanted = None;
            }
        }
        if let Some(recording) = &self.recording {
            if recording.trouble.load(Acquire) {
                self.stop(None);
            } else if !recording.told && recording.asked.elapsed() > Duration::from_secs(3) {
                self.stop(Some("card_silent"));
            }
        }
        if let (Some(until), Some(device)) = (self.until, &self.device) && device.shared.playing.load(Acquire) && device.shared.position.load(Acquire) >= until {
            self.stop(None);
        }
        if self.said.elapsed() >= Duration::from_millis(80) {
            self.said = Instant::now();
            self.now();
        }
    }

    fn now(&mut self) {
        let shift = self.shift();
        let Some(device) = &self.device else {
            (self.say)(json!({"is": "now", "card": false, "waiting": self.wanted.is_some()}));
            return;
        };
        let shared = &device.shared;
        let round = |value: f32| (value * 10000.0).round() / 10000.0;
        let tracks: Vec<[f32; 2]> = (0..self.song.tracks.len()).map(|index| [round(drop_to_zero(&shared.peaks[index])), round(drop_to_zero(&shared.squares[index]).sqrt())]).collect();
        let inputs: Vec<f32> = shared.inputs[..device.inputs.min(MAX_INPUTS as u16) as usize].iter().map(|place| round(drop_to_zero(place))).collect();
        let now = json!({
            "is": "now",
            "card": true,
            "playing": shared.playing.load(Acquire),
            "recording": self.recording.is_some(),
            "position": shared.position.load(Acquire),
            "tracks": tracks,
            "inputs": inputs,
            "mix": [round(drop_to_zero(&shared.mix[0])), round(drop_to_zero(&shared.mix[1])), round(drop_to_zero(&shared.mix_square).sqrt())],
            "reduction": round(drop_to_zero(&shared.reduction)),
            "load": round(drop_to_zero(&shared.load)),
            "late": shared.late.load(Relaxed),
            "gaps": device.faults.gaps.load(Relaxed),
            "latency": shift.map(|frames| frames as f64 * 1000.0 / device.wish.rate as f64),
        });
        (self.say)(now);
    }

    #[cfg(test)]
    fn position(&self) -> i64 {
        self.device.as_ref().map_or(0, |device| device.shared.position.load(Acquire))
    }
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
    let faster = std::env::var("GEEKNET_TEST_CARD").ok().and_then(|value| value.parse().ok()).unwrap_or(0.0);
    let (sender, orders) = mpsc::channel();
    let broken = Arc::new(AtomicBool::new(false));
    std::thread::spawn(move || {
        for line in std::io::stdin().lines() {
            let Ok(line) = line else { return };
            if sender.send(line).is_err() {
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
    loop {
        match orders.recv_timeout(Duration::from_millis(15)) {
            Ok(line) => match serde_json::from_str(&line) {
                Ok(ask) => engine.ask(ask),
                Err(_) => (engine.say)(json!({"is": "refused", "error": "internal"})),
            },
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        engine.tick();
        if broken.load(Relaxed) {
            break;
        }
    }
    engine.close(None);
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
            engine.ask(Ask::Open { input: Some("test".into()), output: "test".into(), rate, buffer, extra: 0 });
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

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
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

    /// The microphone of the test card hears its own headphones. So the recording has to hold the music exactly
    /// where the music is in the song, to the sample.
    #[test]
    fn a_recording_lands_where_the_singer_heard_the_music() {
        for (rate, buffer, limit) in [(48000, 128, true), (44100, 333, false), (96000, 1024, true)] {
            let mut bench = Bench::new(&format!("place{rate}"), 2.0, rate, buffer);
            let (line, sound) = bench.music(rate, 4);
            let master = Master { limit, ..Master::default() };
            bench.engine.ask(Ask::Song(Song { tracks: vec![line], master, ..Song::default() }));
            let reels = vec![Reel { track: 7, path: bench.path("take.wav"), inputs: vec![0] }];
            let from = -(rate as i64) / 2;
            bench.engine.ask(Ask::Play { from, counted: -1_000_000_000, around: None, until: None, reels });
            let ahead = bench.until("rolling", 3.0)["ahead"].as_i64().unwrap();
            bench.run_to(rate as i64 * 2);
            bench.engine.ask(Ask::Stop);
            let done = bench.until("recorded", 3.0);
            assert_eq!((&done["error"], &done["lost"]), (&Value::Null, &json!(0)));
            let take = whole(&bench.path("take.wav"));
            assert_eq!(take.len() as u64, done["frames"].as_u64().unwrap());
            for place in rate as i64 / 10..rate as i64 * 19 / 10 {
                let recorded = take[(place - from - ahead) as usize];
                assert!((recorded - sound(place)).abs() < 1e-5, "{rate}: {place}: {recorded} {}", sound(place));
            }
        }
    }

    #[test]
    fn a_loop_goes_round_without_a_seam() {
        let mut bench = Bench::new("loop", 2.0, 48000, 256);
        let (line, sound) = bench.music(48000, 4);
        bench.engine.ask(Ask::Song(Song { tracks: vec![line], ..Song::default() }));
        let reels = vec![Reel { track: 5, path: bench.path("take.wav"), inputs: vec![0] }];
        bench.engine.ask(Ask::Play { from: 0, counted: 0, around: Some((24000, 48000)), until: None, reels });
        let ahead = bench.until("rolling", 3.0)["ahead"].as_i64().unwrap();
        std::thread::sleep(Duration::from_millis(1300));
        bench.engine.ask(Ask::Stop);
        bench.until("recorded", 3.0);
        let (take, route) = (whole(&bench.path("take.wav")), Route::new(0, Some((24000, 48000))));
        assert!(take.len() > 100_000);
        let smooth = 300; // after pressing play the sound rises within one block
        for elapsed in smooth..take.len() as i64 + ahead - 5000 {
            let place = route.place(elapsed).0;
            assert!((take[(elapsed - ahead) as usize] - sound(place)).abs() < 1e-5, "{elapsed}");
        }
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
        let reels = (0..8).map(|index| Reel { track: index, path: bench.path(&format!("take{index}.wav")), inputs: vec![if index == 0 { 1 } else { index as u16 }] }).collect();
        bench.engine.ask(Ask::Play { from: 0, counted: 0, around: None, until: None, reels });
        let frames = minutes * 60 * 48000;
        bench.run_to(frames as i64);
        let load = bench.until("now", 1.0);
        bench.engine.ask(Ask::Stop);
        let done = bench.until("recorded", 5.0);
        assert_eq!((&done["error"], &done["lost"]), (&Value::Null, &json!(0)));
        assert_eq!(load["late"], 0, "{load}");
        count(&bench.path("take0.wav"), frames);
        println!("{minutes} minutes, 8 channels: {} frames each, none missing", done["frames"]);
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
        let reels = vec![Reel { track: 0, path: bench.path("take.wav"), inputs: vec![1] }];
        bench.engine.ask(Ask::Play { from: 0, counted: 0, around: None, until: None, reels });
        bench.run_to(96000);
        bench.engine.ask(Ask::Unplug);
        assert_eq!(bench.until("recorded", 5.0)["error"], "card_gone");
        count(&bench.path("take.wav"), 90000);
        bench.until("lost", 1.0);
        bench.until("opened", 5.0); // by itself
        let reels = vec![Reel { track: 0, path: bench.path("again.wav"), inputs: vec![1] }];
        bench.engine.ask(Ask::Play { from: 0, counted: 0, around: None, until: Some(48000), reels });
        assert_eq!(bench.until("recorded", 5.0)["error"], Value::Null); // it stops by itself too
        count(&bench.path("again.wav"), 48000);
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
        let written = write_behind(consumer, gaps_out, vec![(writer, path.clone(), vec![0])], 1, Default::default());
        assert_eq!((written.frames, written.lost, written.error), (6500, 5000, None));
        let samples = whole(path.to_str().unwrap());
        assert_eq!((samples[999], samples[1000], samples[5999], samples[6000]), (999.0 / 8192.0, 0.0, 0.0, 6000.0 / 8192.0));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn frames_that_the_card_lost_are_counted_by_its_clock() {
        let mut clock = Clock { rate: 48000.0, index: 0, next: 0 };
        let time = |frame: u64| 1_000_000_000 + frame * 1_000_000 / 48;
        assert_eq!(clock.missed(time(0), 480, false), 0);
        assert_eq!(clock.missed(time(480), 480, true), 0); // it said so, but nothing is missing
        assert_eq!(clock.missed(time(960 + 1440), 480, true), 1440);
        assert_eq!(clock.missed(time(2880 + 300), 480, false), 0); // late, but it did not say that anything is lost
    }

    #[test]
    fn the_delay_of_the_way_through_the_card_is_measured() {
        let mut bench = Bench::new("measure", 1.0, 48000, 256);
        bench.engine.ask(Ask::Measure { input: 0 });
        let measured = bench.until("measured", 1.0);
        assert_eq!((&measured["frames"], &measured["extra"]), (&json!(card::TEST_OUT + card::TEST_IN), &json!(0)));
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
        let catch = Catch { inputs: vec![0], ring, gaps: RingBuffer::new(4).0, frames: 0, pending: 0, first: Default::default() };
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
    fn a_full_disk_stops_the_recording_and_says_so() {
        if !std::path::Path::new("/dev/full").exists() {
            return;
        }
        // Creating is refused already, because nothing at all fits.
        let mut bench = Bench::new("full", 4.0, 48000, 256);
        let reels = vec![Reel { track: 0, path: "/dev/full".into(), inputs: vec![1] }];
        bench.engine.ask(Ask::Play { from: 0, counted: 0, around: None, until: None, reels });
        assert_eq!(bench.until("refused", 2.0)["error"], "disk");
    }
}
