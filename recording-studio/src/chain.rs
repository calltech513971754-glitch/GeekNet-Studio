//! The process that runs the plug-ins of one track, one after the other, and the one that tries what is installed.
//!
//! Everything that a plug-in could do wrong happens here. When it falls, this process is gone, and the engine goes on.

use crate::disk::{hex, write};
use crate::dsp::Delay;
use crate::foreign::{Block, Desk, Library, MOST, Made, Place, Sound, Trouble};
use crate::plug::{About, Fit, Fitted, Kind, MOST_PLUGS, Tried};
use crate::wire::{RING, Say, Wire};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{FromRawFd, IntoRawFd};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};

/// No track may come out later than this because of its plug-ins, in seconds.
const LONGEST: usize = 2;
const MOST_STATE: usize = 32 << 20;
/// Switching one on or off, or from none of it to all, takes so many frames, so that nothing clicks.
const FADE: f32 = 480.0;

/// A plug-in as the thread sees it that works on the sound.
struct Link {
    sound: Option<Box<dyn Sound>>, // None: it could not be made, and the sound goes past it
    turns: Vec<(u32, f64)>,
    bad: bool, // what it gave back was no sound
    wet: f32,   // how much of it is to be heard: from 0, the sound as it came, to 1
    mix: f32,   // and how much is, on the way there
    dry: Delay, // the sound as it came, as late as the plug-in is
}

impl Link {
    fn run(&mut self, block: &mut Block, frames: usize, place: Place) {
        let Some(sound) = &mut self.sound else { return };
        let mut wet = *block;
        let worked = sound.run(&mut wet, frames, place, &self.turns);
        self.turns.clear();
        self.dry.run(block, frames);
        if !worked || wet.iter().any(|side| side[..frames].iter().any(|sample| !sample.is_finite())) {
            (self.mix, self.bad) = (0.0, true);
            return;
        }
        let (start, way) = (self.mix, self.wet - self.mix);
        let mix = |index: usize| start + way.clamp(-(index as f32) / FADE, index as f32 / FADE);
        for (block, wet) in block.iter_mut().zip(&wet) {
            for index in 0..frames {
                block[index] = if mix(index) == 1.0 { wet[index] } else { block[index] + (wet[index] - block[index]) * mix(index) };
            }
        }
        self.mix = mix(frames);
    }
}

struct Chain {
    links: Vec<Link>,
    tempo: f64,
    beats: u32,
}

fn lock(chain: &Mutex<Chain>) -> MutexGuard<'_, Chain> {
    chain.lock().unwrap_or_else(|broken| broken.into_inner())
}

/// Without tidying up: what a plug-in does at its end could still go wrong.
fn leave() -> ! {
    unsafe { libc::_exit(0) }
}

/// Works on whatever is given, for as long as somebody gives.
fn work(wire: &Wire, mut wake: File, chain: &Mutex<Chain>, rate: u32, offline: bool) {
    crate::foreign::come_first(rate);
    let (mut bell, mut mark, mut done) = ([0; 64], 0, 0);
    loop {
        match wake.read(&mut bell) {
            Ok(1..) => {}
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            _ => leave(), // the other side is gone
        }
        let sent = wire.sent();
        if sent - done > RING as u64 * 3 / 4 {
            done = sent; // it stood still for too long, and what waited is old
        }
        while done < sent {
            let (began, mut block) = (Instant::now(), [[0.0; MOST]; 2]);
            let (frames, at) = wire.get(done, sent, &mut block, &mut mark);
            {
                let mut chain = lock(chain);
                let place = Place { at, tempo: chain.tempo, beats: chain.beats };
                for (index, link) in chain.links.iter_mut().enumerate() {
                    wire.set_works(index + 1);
                    link.run(&mut block, frames, place);
                    if offline && link.bad {
                        // Who listens hears the sound without it. An export has to know, and ends with this. The one that is
                        // at fault stays written on the wire, because nobody works here any more.
                        wire.put(done, &mut [[f32::NAN; MOST]; 2], frames);
                        leave();
                    }
                }
                wire.set_works(0);
            }
            wire.put(done, &mut block, frames);
            done += frames as u64;
            wire.spend(began.elapsed().as_secs_f32() / (frames as f32 / rate as f32));
        }
    }
}

/// A plug-in as the main thread sees it.
struct Front {
    id: u32,
    desk: Option<Box<dyn Desk>>,
    error: Option<Trouble>,
    mono: bool,
    serial: u64,
    turned: Option<Instant>, // its settings are not kept yet since then
    bad: bool,               // it was said that it gives back no sound
    looked: Instant,
}

fn read_state(path: &Path) -> Option<Vec<u8>> {
    std::fs::metadata(path).is_ok_and(|about| about.len() <= MOST_STATE as u64).then(|| std::fs::read(path).ok()).flatten()
}

impl Front {
    fn new(plug: &Fitted, fit: &Fit) -> (Front, Link) {
        let mut front = Front { id: plug.id, desk: None, error: None, mono: false, serial: plug.serial, turned: None, bad: false, looked: Instant::now() };
        let mut link = Link { sound: None, turns: Vec::with_capacity(64), bad: false, wet: plug.wet, mix: plug.wet, dry: Delay::new(0) };
        let made = if plug.out { Err(("plug_out", String::new())) } else { Library::open(plug.kind, &plug.path).and_then(|library| library.make(&plug.code, fit.rate, fit.offline)) };
        let Made { mut desk, sound, sides } = match made {
            Ok(made) => made,
            Err(error) => {
                front.error = Some(error);
                return (front, link);
            }
        };
        match &plug.state {
            Some(path) if !read_state(path).is_some_and(|state| desk.load(&state)) => front.error = Some(("plug_settings", String::new())),
            Some(_) => {}
            // How it is at the beginning is kept too, so that the first change can be undone.
            None => front.turned = Some(Instant::now()),
        }
        front.mono = sides.inputs == 1 || sides.outputs == 1;
        (front.desk, link.sound) = (Some(desk), Some(sound));
        (front, link)
    }

    fn delay(&self) -> usize {
        self.desk.as_ref().map_or(0, |desk| desk.delay())
    }

    /// Gives the plug-in what it asked for. Says whether its knobs are to be read again.
    fn look_after(&mut self, link: &mut Link) -> bool {
        self.looked = Instant::now();
        let (Some(desk), Some(sound)) = (&mut self.desk, &mut link.sound) else { return false };
        let wants = desk.tick();
        if wants.gone {
            leave(); // as if it had fallen in this process: the studio starts it again
        }
        if wants.again {
            sound.stop();
            if desk.restart().is_err() || !sound.start() {
                (self.error, link.sound) = (Some(("plug_not_started", String::new())), None);
            }
        }
        if link.dry.frames() != desk.delay() {
            link.dry = Delay::new(desk.delay());
        }
        wants.fresh
    }

    fn leave_out(&mut self, link: &mut Link, why: &'static str) {
        (self.desk, self.error, self.turned, link.sound) = (None, Some((why, String::new())), None, None);
        link.dry = Delay::new(0);
    }
}

/// Many know how late they are only after they have worked for a moment, and say so later still. So they all work on
/// silence, until none of them has changed its delay for a while. That counts in time and in pieces of sound, because one
/// that is slow at first, or a computer that is busy, does not come far in the time. An export cannot correct itself
/// later: it waits longer.
fn settle(fronts: &mut [Front], links: &mut [Link], fit: &Fit, works: impl Fn(usize)) {
    let (quiet, few, most) = if fit.offline { (150, 15, 2000) } else { (60, 6, 500) };
    let (began, mut since, mut pieces, mut calm) = (Instant::now(), Instant::now(), 0, 0);
    while (since.elapsed() < Duration::from_millis(quiet) || calm < few) && (began.elapsed() < Duration::from_millis(most) || pieces < 4 * few) {
        (pieces, calm) = (pieces + 1, calm + 1);
        run_loop();
        for (number, (front, link)) in fronts.iter_mut().zip(links.iter_mut()).enumerate() {
            works(number + 1); // so that it is known which one fell
            let before = front.delay();
            if let Some(sound) = &mut link.sound {
                sound.run(&mut [[0.0; MOST]; 2], MOST, Place { at: None, tempo: fit.tempo, beats: fit.beats }, &[]);
            }
            front.look_after(link);
            if front.delay() != before {
                (since, calm) = (Instant::now(), 0);
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// What the program does that is called with "plugs". It ends when nobody speaks to it any more.
pub fn main() {
    let (mut out, wake) = own_files();
    let (sender, orders) = mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lines() {
            let Some(say) = line.ok().and_then(|line| serde_json::from_str::<Say>(&line).ok()) else { break };
            if sender.send(say).is_err() {
                break;
            }
        }
        leave();
    });
    let Ok(Say::Fit { wire, fit }) = orders.recv() else { leave() };
    let Ok(wire) = Wire::open(&wire, false) else { leave() };
    let mut say = move |line: Value| {
        if writeln!(out, "{line}").and_then(|_| out.flush()).is_err() {
            leave();
        }
    };
    let (mut fronts, mut links) = (vec![], vec![]);
    for (number, plug) in fit.plugs.iter().take(MOST_PLUGS).enumerate() {
        wire.set_works(number + 1);
        let (front, link) = Front::new(plug, &fit);
        fronts.push(front);
        links.push(link);
    }
    settle(&mut fronts, &mut links, &fit, |number| wire.set_works(number));
    let mut before = 0;
    for (number, (front, link)) in fronts.iter_mut().zip(&mut links).enumerate() {
        wire.set_works(number + 1);
        if before + front.delay() > LONGEST * fit.rate as usize {
            front.leave_out(link, "plug_too_late");
        }
        before += front.delay();
        if let Some(desk) = &mut front.desk {
            say(json!({"is": "plug_knobs", "plug": front.id, "knobs": desk.knobs()}));
        }
    }
    wire.set_works(0);
    let mut delay: usize = fronts.iter().map(Front::delay).sum();
    let plugs: Vec<Value> = fronts.iter().map(|front| json!({"id": front.id, "delay": front.delay(), "mono": front.mono, "error": front.error.as_ref().map(|error| error.0), "why": front.error.as_ref().map(|error| &error.1)})).collect();
    say(json!({"is": "ready", "delay": delay, "plugs": plugs}));
    let (wire, chain) = (Arc::new(wire), Arc::new(Mutex::new(Chain { links, tempo: fit.tempo, beats: fit.beats })));
    let theirs = (wire.clone(), chain.clone());
    std::thread::spawn(move || work(&theirs.0, wake, &theirs.1, fit.rate, fit.offline));

    loop {
        let heard = orders.recv_timeout(Duration::from_millis(if cfg!(target_os = "macos") { 2 } else { 10 }));
        run_loop();
        let find = |id: u32| fronts.iter().position(|front| front.id == id);
        match heard {
            Ok(Say::Turn { plug, knob, value, serial }) => {
                if let Some(at) = find(plug)
                    && value.is_finite()
                    && let Front { desk: Some(desk), turned, serial: last, .. } = &mut fronts[at]
                {
                    let exact = desk.turned(knob, value);
                    let turns = &mut lock(&chain).links[at].turns;
                    turns.retain(|(other, _)| *other != knob);
                    if turns.len() < 60 {
                        turns.push((knob, exact));
                    }
                    (*turned, *last) = (Some(Instant::now()), serial);
                    say(json!({"is": "plug_turned", "plug": plug, "knob": knob, "value": value, "text": desk.text(knob, exact)}));
                }
            }
            Ok(Say::Load { plug, state, serial }) => {
                if let Some(at) = find(plug)
                    && let Front { desk: Some(desk), turned, serial: last, .. } = &mut fronts[at]
                {
                    (*turned, *last) = (None, serial);
                    lock(&chain).links[at].turns.clear();
                    let loaded = state.is_some_and(|path| read_state(&path).is_some_and(|state| desk.load(&state)));
                    say(if loaded { json!({"is": "plug_knobs", "plug": plug, "knobs": desk.knobs()}) } else { json!({"is": "plug_trouble", "plug": plug, "error": "plug_settings"}) });
                }
            }
            Ok(Say::Wet { plug, wet }) => {
                if let Some(at) = find(plug) {
                    lock(&chain).links[at].wet = wet;
                }
            }
            Ok(Say::Song { tempo, beats }) => {
                let mut chain = lock(&chain);
                (chain.tempo, chain.beats) = (tempo, beats);
            }
            Ok(Say::Fit { .. }) | Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => leave(),
        }
        for (at, front) in fronts.iter_mut().enumerate() {
            let since = front.turned.map(|turned| turned.elapsed());
            let mut fresh = false;
            if since.is_some_and(|since| since > Duration::from_millis(100)) || front.looked.elapsed() > Duration::from_millis(100) {
                let mut chain = lock(&chain);
                wire.set_works(at + 1); // the sound waits meanwhile
                let link = &mut chain.links[at];
                if since.is_some() && !link.turns.is_empty() && let Some(sound) = &mut link.sound {
                    // No sound came that would have brought them along.
                    sound.turn(&std::mem::take(&mut link.turns));
                }
                fresh = front.look_after(link);
                let bad = std::mem::take(&mut link.bad);
                wire.set_works(0);
                drop(chain);
                if bad != front.bad {
                    front.bad = bad;
                    say(json!({"is": "plug_trouble", "plug": front.id, "error": if bad { Some("plug_bad_sound") } else { None }}));
                }
            }
            let settled = since.is_some_and(|since| since > Duration::from_millis(250));
            let Some(desk) = &mut front.desk else { continue };
            if settled {
                front.turned = None;
                if let Some(state) = desk.save().filter(|state| state.len() <= MOST_STATE) {
                    let name = format!("{}.plug", &hex(&Sha256::digest(&state))[..32]);
                    let path = fit.states.join(&name);
                    if path.exists() || write(&path, &state).is_ok() {
                        say(json!({"is": "plug_state", "plug": front.id, "state": name, "serial": front.serial}));
                    }
                }
            }
            if settled || fresh {
                // One knob may have moved others.
                say(json!({"is": "plug_knobs", "plug": front.id, "knobs": desk.knobs()}));
            }
        }
        let now: usize = fronts.iter().map(Front::delay).sum();
        if now != delay {
            delay = now;
            say(json!({"is": "delay", "delay": delay}));
        }
    }
}

/// On a Mac, many plug-ins do a part of their work in the main thread's loop.
pub fn run_loop() {
    #[cfg(target_os = "macos")]
    unsafe {
        crate::foreign::mac::CFRunLoopRunInMode(crate::foreign::mac::kCFRunLoopDefaultMode, 0.004, 0);
    }
}

/// Plug-ins print whatever they like, and that goes nowhere. The studio's own two ways are kept apart from it: where
/// the lines go, and where it hears that there is sound.
fn own_files() -> (File, File) {
    // SAFETY: only this process's own first files are changed, before any plug-in is here.
    unsafe {
        let (lines, wake) = (libc::dup(1), libc::dup(2));
        if let Ok(nothing) = File::options().write(true).open("/dev/null") {
            let nothing = nothing.into_raw_fd();
            (libc::dup2(nothing, 1), libc::dup2(nothing, 2));
        }
        (File::from_raw_fd(lines), File::from_raw_fd(wake))
    }
}

// ---------------------------------------------------------------- trying what there is

/// Tries every plug-in of a file, and says a line before and after each. Whoever asked for it knows by them which one
/// it was when this process falls.
pub fn check(kind: Kind, path: &Path, skip: usize) {
    let (mut out, _) = own_files();
    let mut say = |line: Value| {
        if writeln!(out, "{line}").and_then(|_| out.flush()).is_err() {
            leave(); // nobody wants to know any more
        }
    };
    let library = match Library::open(kind, path) {
        Ok(library) => library,
        Err((error, why)) => return say(json!({"is": "refused", "error": error, "why": why})),
    };
    for (number, about) in library.list().into_iter().enumerate().skip(skip) {
        say(json!({"is": "trying", "number": number, "about": about}));
        let (tried, error, why) = match attempt(&library, &about) {
            Ok(tried) => (Some(tried), None, String::new()),
            Err((error, why)) => (None, Some(error), why),
        };
        say(json!({"is": "tried", "number": number, "found": tried, "error": error, "why": why}));
    }
    say(json!({"is": "through"}));
    leave();
}

/// A second of something like a voice, and its settings out and in again.
fn attempt(library: &Library, about: &About) -> Result<Tried, Trouble> {
    const RATE: u32 = 48000;
    let Made { mut desk, mut sound, sides } = library.make(&about.code, RATE, false)?;
    let (mut seed, mut time, mut frames, began) = (1u32, 0usize, 0, Instant::now());
    let run = |sound: &mut Box<dyn Sound>, block: &mut Block, count: usize| {
        if !sound.run(block, count, Place { at: None, tempo: 120.0, beats: 4 }, &[]) {
            return Err(("plug_failed", String::new()));
        }
        let good = block.iter().flat_map(|side| &side[..count]).all(|sample| sample.is_finite() && sample.abs() < 1000.0);
        if good { Ok(()) } else { Err(("plug_bad_sound", String::new())) }
    };
    for number in 0..94 {
        let mut block: Block = [[0.0; MOST]; 2];
        for index in 0..MOST {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let open = if number / 12 % 2 == 0 { 0.25 } else { 0.0 };
            let tone = (time as f32 * 220.0 / RATE as f32 * std::f32::consts::TAU).sin();
            (block[0][index], block[1][index]) = ((tone * 0.8 + (seed >> 16) as f32 / 65536.0 * 0.2) * open, tone * open);
            time += 1;
        }
        // Not only whole blocks: a loop in the song cuts them anywhere.
        let count = if number % 5 == 4 { 77 } else { MOST };
        frames += count;
        run(&mut sound, &mut block, count)?;
    }
    let load = began.elapsed().as_secs_f32() / (frames as f32 / RATE as f32);
    if desk.tick().again {
        sound.stop();
        desk.restart()?;
        if !sound.start() {
            return Err(("plug_not_started", String::new()));
        }
    }
    let (knobs, keeps) = (desk.knobs().len(), desk.save().is_some_and(|state| desk.load(&state)));
    run(&mut sound, &mut [[0.1; MOST]; 2], MOST)?;
    let delay = desk.delay();
    if delay > LONGEST * RATE as usize {
        return Err(("plug_too_late", String::new()));
    }
    Ok(Tried { mono: sides.inputs == 1 || sides.outputs == 1, delay, knobs, load, keeps })
}
