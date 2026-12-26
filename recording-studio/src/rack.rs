//! Plug-ins as the engine and the export have them: a process for each track that has some, and one for the whole mix.
//!
//! The card's thread never waits for them. It gives a block, and takes what came of one that it gave before. When
//! nothing came, because a plug-in fell, hangs or is too slow, the track is heard without its plug-ins, in the same
//! place of the song, and the process is started again meanwhile.

use crate::dsp::{BLOCK, Delay, QUIET, Stereo};
use crate::plug::{Fit, Fitted, Kind};
use crate::wire::{Bell, RING, Say, Started, Wire, start};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// A process with plug-ins, as the one that started it holds it.
struct Rack {
    child: Option<Child>,
    to: mpsc::Sender<Say>,
    from: mpsc::Receiver<Value>,
    wire: Arc<Wire>,
    bell: Arc<Bell>,
    late: Arc<AtomicU32>,
}

fn program() -> std::io::Result<Command> {
    let mut command = Command::new(if cfg!(target_os = "linux") { "/proc/self/exe".into() } else { std::env::current_exe()? });
    if cfg!(test) {
        // The tests run in a program of their own, which has this one in it.
        command.args(["--exact", "rack::tests::the_process_with_the_plug_ins", "--ignored", "--nocapture", "--test-threads=1"]).env("GEEKNET_TEST_PLUGS", "1");
    } else {
        command.arg("plugs");
    }
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, crate::win::NO_WINDOW);
    Ok(command)
}

impl Rack {
    fn new(fit: Fit) -> std::io::Result<Rack> {
        let Started { child, orders: mut into, lines, wire, bell } = start(&mut program()?)?;
        let (to, orders) = mpsc::channel::<Say>();
        // A process that hangs does not read any more, and nobody else should wait for it.
        std::thread::spawn(move || {
            for say in orders {
                if writeln!(into, "{}", serde_json::to_string(&say).unwrap_or_default()).is_err() {
                    break;
                }
            }
        });
        let (sender, from) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(lines).lines().map_while(Result::ok) {
                let start = if cfg!(test) { line.find('{').unwrap_or(0) } else { 0 };
                if let Ok(said @ Value::Object(_)) = serde_json::from_str(&line[start..])
                    && sender.send(said).is_err()
                {
                    break;
                }
            }
        });
        let _ = to.send(Say::Fit { fit });
        Ok(Rack { child: Some(child), to, from, wire: Arc::new(wire), bell: Arc::new(bell), late: Arc::default() })
    }

    fn over(&mut self) -> bool {
        self.child.as_mut().is_none_or(|child| matches!(child.try_wait(), Ok(Some(_)) | Err(_)))
    }
}

impl Drop for Rack {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            std::thread::spawn(move || child.wait());
        }
    }
}

// ---------------------------------------------------------------- in the card's thread

/// Between the sound with the plug-ins and the one without them, the edge is bent straight over so many frames.
const BEND: usize = 128;

/// The way of a track through its plug-ins. Nothing here waits.
pub struct Patch {
    pub key: u64, // of the process
    wire: Arc<Wire>,
    bell: Arc<Bell>,
    late: Arc<AtomicU32>,
    behind: usize,
    dry: Delay, // the sound as it came, as late as it comes back
    sent: u64,
    first: u64,        // from here on everything that comes back was made of what it was given
    next: Option<i64>, // where in the song the next block is, when nothing jumps
    marked: bool,
    last: [f32; 2],
    bent: usize,
    wet: bool,
}

impl Patch {
    /// How much later the track comes out.
    pub fn delay(&self) -> usize {
        self.dry.frames()
    }

    /// Goes on where another one was. Nothing is heard of it when both are equally late.
    pub fn take_over(&mut self, other: &mut Patch) {
        if self.key == other.key {
            if self.delay() == other.delay() && self.behind == other.behind {
                return std::mem::swap(self, other);
            }
            (self.sent, self.first) = (other.sent, other.sent + (self.delay() - self.behind) as u64);
        }
        if self.delay() == other.delay() {
            std::mem::swap(&mut self.dry, &mut other.dry);
            (self.last, self.bent, self.wet) = (other.last, other.bent, other.wet);
        }
    }

    /// place: where in the song this block is. None: it stands still. past: the plug-ins are not to be heard.
    pub fn run(&mut self, block: &mut Stereo, frames: usize, place: Option<i64>, past: bool) {
        let jumps = !self.marked || place != self.next;
        self.wire.give(self.sent, block, frames, jumps.then_some(place));
        (self.next, self.marked) = (place.map(|place| place + frames as i64), true);
        let wanted = self.sent as i64 - self.behind as i64;
        self.sent += frames as u64;

        self.dry.run(block, frames);
        let (due, mut wet) = (wanted >= self.first as i64, QUIET);
        let there = due && self.wire.done() >= wanted as u64 + frames as u64;
        if there {
            self.wire.take(wanted as u64, &mut wet, frames);
        } else if due {
            self.late.fetch_add(1, Relaxed);
        }
        // A sound that is no sound any more is not given to anybody's ears.
        let good = there && !past && wet.iter().all(|side| side[..frames].iter().all(|sample| sample.abs() < 1000.0));
        if good {
            *block = wet;
        }
        if good != self.wet {
            (self.wet, self.bent) = (good, BEND);
            for side in 0..2 {
                self.last[side] -= block[side][0];
            }
        }
        for index in 0..frames.min(self.bent) {
            let rest = (self.bent - index) as f32 / BEND as f32;
            for side in 0..2 {
                block[side][index] += self.last[side] * rest;
            }
        }
        self.bent = self.bent.saturating_sub(frames);
        if self.bent == 0 {
            self.last = [block[0][frames - 1], block[1][frames - 1]];
        }
    }

    /// Says that there is something to do, once for each call of the card.
    pub fn wake(&self) {
        self.bell.ring();
    }
}

// ---------------------------------------------------------------- in the engine

/// What a process was made for. With anything else it is another one.
type Sort = (u32, PathBuf, Vec<(u32, Kind, PathBuf, String, bool)>);

fn sort(fit: &Fit) -> Sort {
    (fit.rate, fit.states.clone(), fit.plugs.iter().map(|plug| (plug.id, plug.kind, plug.path.clone(), plug.code.clone(), plug.out)).collect())
}

struct Held {
    key: u64,
    fit: Fit, // as it was told last
    rack: Rack,
    began: Instant,
    ready: Option<usize>, // the delay of its plug-ins
    dead: bool,
    unused: Option<Instant>,
    went: (u64, Instant), // when it last came further
}

impl Held {
    fn shares(&self, fit: &Fit) -> bool {
        (self.fit.rate, &self.fit.states) == (fit.rate, &fit.states) && self.fit.plugs.iter().any(|plug| fit.plugs.iter().any(|other| other.id == plug.id))
    }
}

/// All processes with plug-ins that the engine has.
#[derive(Default)]
pub struct Racks {
    held: Vec<Held>,
    keys: u64,
    wanted: Vec<Fit>,
    falls: Vec<(u32, Instant)>, // which plug-in, and when
    failed: Vec<u32>,           // no process could be made for them
    out: Vec<u32>,              // those that fell too often
}

/// A plug-in that falls so often within a minute is left out.
const FALLS: usize = 3;

impl Racks {
    /// What the song needs. What is there already stays, and is only told what is new.
    pub fn want(&mut self, mut chains: Vec<Fit>) {
        chains.retain(|fit| !fit.plugs.is_empty());
        if chains.first().map(|fit| &fit.states) != self.wanted.first().map(|fit| &fit.states) {
            // Another project, where the same numbers belong to others.
            (self.out, self.falls) = (vec![], vec![]);
        }
        for plug in chains.iter_mut().flat_map(|fit| &mut fit.plugs) {
            // As long as nobody changed its settings from outside, what it said itself is newer than what the song has.
            if let Some(known) = self.wanted.iter().flat_map(|fit| &fit.plugs).find(|known| (known.id, known.serial) == (plug.id, plug.serial)) {
                plug.state = known.state.clone();
            }
        }
        self.out.retain(|id| chains.iter().flat_map(|fit| &fit.plugs).any(|plug| plug.id == *id));
        self.wanted = chains;
        self.fill();
    }

    /// One more try with a plug-in that fell too often.
    pub fn again(&mut self, plug: u32) {
        self.out.retain(|id| *id != plug);
        self.fill();
    }

    fn fill(&mut self) {
        for plug in self.wanted.iter_mut().flat_map(|fit| &mut fit.plugs) {
            plug.out = self.out.contains(&plug.id);
        }
        for held in &mut self.held {
            let wanted = !held.dead && self.wanted.iter().any(|fit| sort(fit) == sort(&held.fit));
            held.unused = if wanted { None } else { held.unused.or(Some(Instant::now())) };
        }
        for fit in &self.wanted {
            if let Some(held) = self.held.iter_mut().find(|held| held.unused.is_none() && sort(&held.fit) == sort(fit)) {
                for (before, now) in held.fit.plugs.iter().zip(&fit.plugs) {
                    if before.wet != now.wet {
                        let _ = held.rack.to.send(Say::Wet { plug: now.id, wet: now.wet });
                    }
                    if before.serial != now.serial {
                        let _ = held.rack.to.send(Say::Load { plug: now.id, state: now.state.clone(), serial: now.serial });
                    }
                }
                if (held.fit.tempo, held.fit.beats) != (fit.tempo, fit.beats) {
                    let _ = held.rack.to.send(Say::Song { tempo: fit.tempo, beats: fit.beats });
                }
                held.fit = fit.clone();
            } else if !fit.plugs.iter().all(|plug| plug.out) {
                match Rack::new(fit.clone()) {
                    Ok(rack) => {
                        self.keys += 1;
                        let now = Instant::now();
                        self.held.push(Held { key: self.keys, fit: fit.clone(), rack, began: now, ready: None, dead: false, unused: None, went: (0, now) });
                    }
                    Err(error) => {
                        eprintln!("A process for plug-ins cannot be started: {error}");
                        self.failed.extend(fit.plugs.iter().map(|plug| plug.id));
                    }
                }
            }
        }
    }

    /// The song got faster or slower.
    pub fn tempo(&mut self, tempo: f64) {
        self.wanted.iter_mut().for_each(|fit| fit.tempo = tempo);
        self.fill();
    }

    /// More or less of one is heard, also in the middle of a recording: it stays as late as it was.
    pub fn wet(&mut self, plug: u32, wet: f32) {
        self.wanted.iter_mut().flat_map(|fit| &mut fit.plugs).filter(|fitted| fitted.id == plug).for_each(|fitted| fitted.wet = wet);
        self.fill();
    }

    pub fn turn(&mut self, plug: u32, knob: u32, value: f64, serial: u64) {
        for fitted in self.wanted.iter_mut().flat_map(|fit| &mut fit.plugs).filter(|fitted| fitted.id == plug) {
            fitted.serial = serial;
        }
        for held in self.held.iter_mut().filter(|held| held.unused.is_none()) {
            if let Some(fitted) = held.fit.plugs.iter_mut().find(|fitted| fitted.id == plug) {
                fitted.serial = serial;
                let _ = held.rack.to.send(Say::Turn { plug, knob, value, serial });
            }
        }
    }

    /// Hears what the processes say, and starts those again that fell. Says whether something changed that the card's
    /// thread has to know.
    pub fn tick(&mut self, say: &mut dyn FnMut(Value)) -> bool {
        let (mut changed, mut fell) = (false, vec![]);
        if !self.failed.is_empty() {
            let failed = std::mem::take(&mut self.failed);
            self.out.extend(&failed);
            say(json!({"is": "plug_fell", "plugs": failed, "hung": false, "out": true}));
            self.fill();
        }
        for held in &mut self.held {
            while let Ok(mut said) = held.rack.from.try_recv() {
                match said["is"].as_str() {
                    Some("ready") => {
                        held.rack.wire.forget_name();
                        (held.ready, held.went.1, changed) = (said["delay"].as_u64().map(|delay| delay as usize), Instant::now(), true);
                        said["is"] = "plug_ready".into();
                        said["took"] = (held.began.elapsed().as_millis() as u64).into();
                    }
                    Some("delay") => {
                        (held.ready, changed) = (said["delay"].as_u64().map(|delay| delay as usize), true);
                        continue;
                    }
                    Some("plug_state") => {
                        // The last settings are given to it again when it has to be started again.
                        let (id, state) = (said["plug"].as_u64(), said["state"].as_str().map(|name| held.fit.states.join(name)));
                        for fitted in held.fit.plugs.iter_mut().chain(self.wanted.iter_mut().flat_map(|fit| &mut fit.plugs)) {
                            if Some(fitted.id as u64) == id && Some(fitted.serial) == said["serial"].as_u64() {
                                fitted.state = state.clone();
                            }
                        }
                    }
                    _ => {}
                }
                if held.unused.is_none() {
                    say(said);
                }
            }
            if held.dead || held.unused.is_some() {
                continue;
            }
            // It hangs when it does not come further although there is something to do.
            let (sent, done) = (held.rack.wire.sent(), held.rack.wire.done());
            if done != held.went.0 || held.ready.is_some() && sent == done {
                held.went = (done, Instant::now());
            }
            let patience = Duration::from_secs(if held.ready.is_some() { 2 } else { 10 + 20 * held.fit.plugs.len() as u64 });
            let hangs = held.went.1.elapsed() > patience;
            if hangs || held.rack.over() {
                // What it said last is heard in the next round, if there is anything left.
                (held.dead, held.unused) = (true, Some(Instant::now()));
                fell.push((held.rack.wire.works().checked_sub(1).and_then(|at| held.fit.plugs.get(at)).map(|plug| plug.id), held.fit.plugs.iter().map(|plug| plug.id).collect::<Vec<_>>(), hangs));
                if let Some(child) = &mut held.rack.child {
                    let _ = child.kill();
                }
            }
        }
        for (which, all, hangs) in fell {
            // Nobody knows which one it was when it fell between two pieces of sound. Then all of them count.
            let now = Instant::now();
            self.falls.retain(|(_, when)| now.duration_since(*when) < Duration::from_secs(60));
            let blamed = which.map_or(all, |which| vec![which]);
            self.falls.extend(blamed.iter().map(|id| (*id, now)));
            let out = blamed.iter().any(|id| self.falls.iter().filter(|(other, _)| other == id).count() >= FALLS);
            if out {
                self.out.extend(&blamed);
                self.falls.retain(|(id, _)| !blamed.contains(id));
            }
            say(json!({"is": "plug_fell", "plugs": blamed, "hung": hangs, "out": out}));
            self.fill();
        }
        // One that is not needed any more is kept until the one after it is ready, and for a moment longer.
        let waiting: Vec<bool> = self.held.iter().map(|held| self.held.iter().any(|other| other.unused.is_none() && other.ready.is_none() && other.shares(&held.fit))).collect();
        let mut waiting = waiting.into_iter();
        self.held.retain(|held| waiting.next() == Some(true) || held.unused.is_none_or(|since| since.elapsed() < Duration::from_secs(1)));
        changed
    }

    /// The process for these plug-ins, or the one before it while the new one is not ready yet, and its delay.
    fn find(&self, rate: u32, plugs: &[Fitted]) -> Option<(&Held, usize)> {
        let fit = self.wanted.iter().find(|fit| fit.rate == rate && fit.plugs.iter().map(|plug| plug.id).eq(plugs.iter().map(|plug| plug.id)))?;
        let ready = |held: &&Held| held.ready.is_some();
        let right = self.held.iter().filter(ready).find(|held| held.unused.is_none() && sort(&held.fit) == sort(fit));
        let held = right.or_else(|| self.held.iter().rev().filter(ready).find(|held| held.shares(fit)))?;
        Some((held, held.ready?))
    }

    /// For which process a chain would be made now, and how late it would be. behind: how many frames it has time for.
    pub fn about(&self, rate: u32, plugs: &[Fitted], behind: usize) -> Option<(u64, usize)> {
        self.find(rate, plugs).map(|(held, delay)| (held.key, behind + delay))
    }

    /// The way through it, for a chain as it was told before.
    pub fn patch(&self, rate: u32, plugs: &[Fitted], (key, whole): (u64, usize)) -> Option<Box<Patch>> {
        let (held, delay) = self.find(rate, plugs).filter(|(held, delay)| held.key == key && *delay < whole)?;
        let behind = whole - delay;
        let (rack, sent) = (&held.rack, held.rack.wire.sent());
        Some(Box::new(Patch { key: held.key, wire: rack.wire.clone(), bell: rack.bell.clone(), late: rack.late.clone(), behind, dry: Delay::new(behind + delay), sent, first: sent + delay as u64, next: None, marked: false, last: [0.0; 2], bent: 0, wet: false }))
    }

    /// How they are, for the pages.
    pub fn now(&self) -> Vec<Value> {
        let held = self.held.iter().filter(|held| held.unused.is_none() && held.ready.is_some());
        held.map(|held| json!({"plug": held.fit.plugs[0].id, "load": (f64::from(held.rack.wire.spent()) * 1000.0).round() / 1000.0, "late": held.rack.late.load(Relaxed)})).collect()
    }
}

// ---------------------------------------------------------------- in an export

/// The same for an export, which waits for everything.
pub struct Patient {
    rack: Rack,
    plugs: Vec<u32>,
    until: Instant, // by then it has to be ready
    sent: u64,
    taken: u64,
}

/// What went wrong, and in which plug-in, as far as that is known. A song never goes out without something that
/// belongs to it, so nothing goes out then.
pub type Fault = (&'static str, Option<u32>);

const FAILED: &str = "plug_failed";
/// So many frames are on their way at once.
const AHEAD: u64 = RING as u64 / 2;

impl Patient {
    /// Only starts it, so that several can begin at the same time.
    pub fn new(fit: Fit) -> Result<Self, Fault> {
        let plugs: Vec<u32> = fit.plugs.iter().map(|plug| plug.id).collect();
        let until = Instant::now() + Duration::from_secs(20 + 20 * plugs.len() as u64);
        let rack = Rack::new(Fit { offline: true, ..fit }).map_err(|_| (FAILED, None))?;
        Ok(Patient { rack, plugs, until, sent: 0, taken: 0 })
    }

    fn fault(&self) -> Fault {
        (FAILED, self.rack.wire.works().checked_sub(1).and_then(|at| self.plugs.get(at)).copied())
    }

    /// Waits until its plug-ins are there.
    pub fn begin(&mut self) -> Result<(), Fault> {
        loop {
            match self.rack.from.recv_timeout(Duration::from_millis(200)) {
                Ok(said) if said["is"] == "ready" => {
                    self.rack.wire.forget_name();
                    self.taken = said["delay"].as_u64().unwrap_or(0);
                    let bad = said["plugs"].as_array().into_iter().flatten().find(|plug| !plug["error"].is_null());
                    return bad.map_or(Ok(()), |plug| Err((FAILED, plug["id"].as_u64().map(|id| id as u32))));
                }
                Ok(_) => {}
                Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < self.until => {}
                Err(_) => return Err(self.fault()),
            }
        }
    }

    /// The next block of what comes out, in its place: how late the plug-ins are is taken away. feed makes the next
    /// block for them. They get many of them ahead, so that several processes work at the same time.
    pub fn run(&mut self, block: &mut Stereo, mut feed: impl FnMut(&mut Stereo) -> Result<(), Fault>) -> Result<(), Fault> {
        let (size, mut turns) = (BLOCK as u64, 0u32);
        let (mut done, mut since) = (self.rack.wire.done(), Instant::now());
        loop {
            while self.sent + size <= self.taken.min(self.rack.wire.done()) + AHEAD {
                let mut next = QUIET;
                feed(&mut next)?;
                self.rack.wire.give(self.sent, &mut next, BLOCK, (self.sent == 0).then_some(Some(0)));
                self.sent += size;
                self.rack.bell.ring();
            }
            let now = self.rack.wire.done();
            if now >= self.taken + size {
                break;
            }
            if now != done {
                (done, since) = (now, Instant::now());
            }
            turns += 1;
            if turns < 100 {
                std::thread::yield_now();
                continue;
            }
            std::thread::sleep(Duration::from_micros(100));
            if turns.is_multiple_of(500) && (self.rack.over() || since.elapsed() > Duration::from_secs(30)) {
                return Err(self.fault());
            }
        }
        self.rack.wire.take(self.taken, block, BLOCK);
        self.taken += size;
        if block.iter().flatten().all(|sample| sample.abs() < 1000.0) { Ok(()) } else { Err(self.fault()) }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::path::Path;

    /// Not a test: the process that the others start. Without the word from them it does nothing.
    #[test]
    #[ignore = "the other tests start it"]
    fn the_process_with_the_plug_ins() {
        if std::env::var_os("GEEKNET_TEST_PLUGS").is_some() {
            crate::chain::main();
        }
    }

    /// A folder with the plug-ins for the tests, as one would install them, which are in examples/testplug.rs.
    pub struct Shelf(pub PathBuf);

    impl Shelf {
        pub fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("geeknet-plugs-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            let program = if cfg!(target_os = "macos") { folder.join("test.clap/Contents/MacOS/test") } else { folder.join("test.clap") };
            std::fs::create_dir_all(program.parent().unwrap()).unwrap();
            // Where cargo puts the tests changes with its versions, but the examples always lie in a folder above them.
            let (tests, name) = (std::env::current_exe().unwrap(), format!("{}testplug{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX));
            let built = tests.ancestors().map(|folder| folder.join("examples").join(&name)).find(|file| file.exists());
            std::fs::copy(built.expect("cargo build --example testplug"), &program).unwrap();
            if cfg!(target_os = "macos") {
                let about = r#"<plist version="1.0"><dict><key>CFBundleExecutable</key><string>test</string><key>CFBundleIdentifier</key><string>geeknet.test</string><key>CFBundlePackageType</key><string>BNDL</string></dict></plist>"#;
                std::fs::write(folder.join("test.clap/Contents/Info.plist"), about).unwrap();
            }
            Shelf(folder)
        }

        pub fn path(&self) -> PathBuf {
            self.0.join("test.clap")
        }

        pub fn plug(&self, id: u32, code: &str) -> Fitted {
            Fitted { id, kind: Kind::Clap, path: self.path(), code: format!("geeknet.test.{code}"), wet: 1.0, state: None, serial: 1, out: false }
        }

        /// The same with settings that were kept before.
        #[allow(dead_code)]
        pub fn set(&self, id: u32, knobs: &[(u32, f64)]) -> Fitted {
            let mut values = [0f64; 6];
            knobs.iter().for_each(|(knob, value)| values[*knob as usize] = *value);
            let state = self.0.join(format!("set{id}.plug"));
            std::fs::write(&state, values.iter().flat_map(|value| value.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
            Fitted { state: Some(state), ..self.plug(id, "gain") }
        }

        pub fn fit(&self, plugs: Vec<Fitted>) -> Fit {
            Fit { rate: 48000, offline: false, tempo: 120.0, beats: 4, states: self.0.clone(), plugs }
        }
    }

    impl Drop for Shelf {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub const GAIN: u32 = 0;
    pub const DELAY: u32 = 1;
    pub const TROUBLE: u32 = 2;
    pub const FOLLOW: u32 = 3;
    pub const SHAPE: u32 = 5;

    /// A card's thread that waits for the plug-ins, so that a test does not depend on how busy the computer is.
    struct Card {
        shelf: Shelf,
        racks: Racks,
        said: Vec<Value>,
        patch: Option<Box<Patch>>,
        frame: u64,
        given: Vec<f32>,
        came: Vec<f32>,
    }

    const TIME: usize = 512;

    impl Card {
        fn new(name: &str, codes: &[&str]) -> Self {
            let shelf = Shelf::new(name);
            let mut card = Card { racks: Racks::default(), said: vec![], patch: None, frame: 0, given: vec![], came: vec![], shelf };
            card.racks.want(vec![card.shelf.fit(codes.iter().enumerate().map(|(index, code)| card.shelf.plug(index as u32 + 1, code)).collect())]);
            card
        }

        fn tick(&mut self) -> bool {
            self.racks.tick(&mut |said| self.said.push(said))
        }

        /// Waits until it is said, and gives it back.
        fn until(&mut self, what: &str) -> Value {
            let end = Instant::now() + Duration::from_secs(20);
            while Instant::now() < end {
                self.tick();
                if let Some(at) = self.said.iter().position(|said| said["is"] == what) {
                    return self.said.drain(..=at).next_back().unwrap();
                }
                std::thread::sleep(Duration::from_millis(3));
            }
            panic!("never said {what}: {:?}", self.said);
        }

        /// Turns a knob, and waits until the plug-in has it.
        fn turn(&mut self, plug: u32, knob: u32, value: f64, serial: u64) {
            self.racks.turn(plug, knob, value, serial);
            loop {
                let said = self.until("plug_turned");
                if (&said["plug"], &said["knob"], &said["value"]) == (&json!(plug), &json!(knob), &json!(value)) {
                    return;
                }
            }
        }

        /// Takes the process as it is now.
        fn fetch(&mut self) -> usize {
            let plugs = self.racks.wanted[0].plugs.clone();
            let placed = self.racks.about(48000, &plugs, TIME).unwrap();
            let mut patch = self.racks.patch(48000, &plugs, placed).unwrap();
            if let Some(old) = &mut self.patch {
                patch.take_over(old);
            }
            self.patch = Some(patch);
            placed.1
        }

        /// Runs so many blocks. waits: the card is patient. Without it the plug-ins never answer in time.
        fn run(&mut self, blocks: usize, waits: bool, past: bool) {
            for _ in 0..blocks {
                let patch = self.patch.as_mut().unwrap();
                let mut block = QUIET;
                for index in 0..BLOCK {
                    let time = (self.frame + index as u64) as f32;
                    (block[0][index], block[1][index]) = ((time * 0.031).sin() * 0.25, (time * 0.031).cos() * 0.25);
                }
                self.given.extend(&block[0]);
                patch.run(&mut block, BLOCK, Some(self.frame as i64 + 96000), past);
                self.came.extend(&block[0]);
                self.frame += BLOCK as u64;
                patch.wake();
                let end = Instant::now() + Duration::from_secs(5);
                while waits && patch.wire.done() < patch.wire.sent() && Instant::now() < end {
                    std::thread::sleep(Duration::from_micros(100));
                }
            }
        }

        /// The last block that came is this much of what was given so many frames before.
        fn expect(&self, delay: usize, amplitude: f32) {
            for index in self.came.len() - BLOCK..self.came.len() {
                assert!(self.off(index, delay, amplitude) < 1e-5, "{index}: {} {}", self.came[index], self.given[index - delay] * amplitude);
            }
        }

        fn off(&self, index: usize, delay: usize, amplitude: f32) -> f32 {
            (self.came[index] - self.given[index - delay] * amplitude).abs()
        }

        /// Runs until this can be heard. What was changed goes to the process by a way of its own, which takes a moment on
        /// a busy computer.
        fn until_heard(&mut self, so: impl Fn(&Self) -> bool) {
            let end = Instant::now() + Duration::from_secs(10);
            loop {
                self.run(20, true, false);
                if so(self) || Instant::now() > end {
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        /// The same as expect, as soon as it is so.
        fn until_expected(&mut self, delay: usize, amplitude: f32) {
            self.until_heard(|card| (card.came.len() - BLOCK..card.came.len()).all(|index| card.off(index, delay, amplitude) < 1e-5));
            self.expect(delay, amplitude);
        }

        /// Nothing jumps in what came: it would click.
        fn smooth(&self) {
            for (index, pair) in self.came.windows(2).enumerate().skip(TIME * 2) {
                assert!((pair[1] - pair[0]).abs() < 0.02, "{index}: {pair:?}");
            }
        }
    }

    #[test]
    fn a_track_goes_through_its_plug_ins() {
        let mut card = Card::new("through", &["gain", "mono"]);
        let knobs = card.until("plug_knobs");
        let names: Vec<_> = knobs["knobs"].as_array().unwrap().iter().map(|knob| (knob["name"].as_str().unwrap(), knob["group"].as_str().unwrap(), knob["text"].as_str().unwrap(), knob["steps"].as_u64().unwrap())).collect();
        assert_eq!(names, [("Gain", "Sound", "0.0 dB", 0), ("Delay", "Sound", "0 samples", 9600), ("Trouble", "Tests/More", "None", 5), ("Follow", "Tests/More", "Off", 1), ("Twice", "Tests/More", "0.0 dB", 0), ("Shape", "Tests/More", "Shape 0", 22)]);
        assert_eq!(knobs["knobs"][2]["choices"], json!(["None", "Falls", "Hangs", "Nonsense", "Falls later", "Slow at first"]));
        assert_eq!((&knobs["knobs"][5]["choices"][13], knobs["knobs"][5]["choices"].as_array().unwrap().len()), (&json!("Shape 13"), 23));
        let ready = card.until("plug_ready");
        assert_eq!((&ready["delay"], &ready["plugs"][0]["mono"], &ready["plugs"][1]["mono"], &ready["plugs"][1]["error"]), (&json!(0), &json!(false), &json!(true), &Value::Null), "{ready}");
        assert_eq!(card.fetch(), TIME);
        // The second one has one side: it gets the middle of both. Without it both sides are as they were.
        let middle = |card: &Card, index: usize| ((index as f32 * 0.031).sin() + (index as f32 * 0.031).cos()) * 0.125 - card.came[index + TIME];
        card.run(20, true, false);
        assert!((3000..4000).all(|index| middle(&card, index).abs() < 1e-5));
        let mut plugs = card.racks.wanted[0].plugs.clone();
        plugs[1].wet = 0.0;
        card.racks.want(vec![card.shelf.fit(plugs)]);
        card.until_expected(TIME, 1.0);
        // A quarter of it: the two sides come nearer to each other, and nothing clicks on the way there.
        card.racks.wet(2, 0.25);
        let quarter = |card: &Card, index: usize| ((index as f32 * 0.031).sin() * 0.875 + (index as f32 * 0.031).cos() * 0.125) * 0.25 - card.came[index + TIME];
        let far = |card: &Card| (card.came.len() - TIME - 500..card.came.len() - TIME).map(|index| quarter(card, index).abs()).fold(0.0, f32::max);
        card.until_heard(|card| far(card) < 1e-5);
        assert!(far(&card) < 1e-5, "{}", far(&card));
        card.racks.wet(2, 0.0);
        card.until_expected(TIME, 1.0);
        card.smooth();
        // How they are at the beginning is kept, and a knob that is turned as well.
        let first = card.until("plug_state");
        assert_eq!((&first["plug"], &first["serial"], card.shelf.0.join(first["state"].as_str().unwrap()).exists()), (&json!(1), &json!(1), true));
        card.racks.turn(1, GAIN, -6.0, 2);
        assert_eq!(card.until("plug_turned"), json!({"is": "plug_turned", "plug": 1, "knob": 0, "value": -6.0, "text": "-6.0 dB"}));
        card.run(20, true, false);
        card.expect(TIME, 0.501_187);
        let mut second = card.until("plug_state");
        while second["plug"] != 1 {
            second = card.until("plug_state");
        }
        assert_eq!(second["serial"], 2);
        let knobs = card.until("plug_knobs");
        assert_eq!((&knobs["knobs"][0]["value"], &knobs["knobs"][4]["text"]), (&json!(-6.0), &json!("-12.0 dB"))); // one moved the other
        // Back to how it was at first, as after an undo.
        let mut plugs = card.racks.wanted[0].plugs.clone();
        assert_eq!(plugs[0].state, Some(card.shelf.0.join(second["state"].as_str().unwrap())));
        (plugs[0].state, plugs[0].serial) = (Some(card.shelf.0.join(first["state"].as_str().unwrap())), 3);
        card.racks.want(vec![card.shelf.fit(plugs)]);
        assert_eq!(card.until("plug_knobs")["knobs"][0]["text"], "0.0 dB");
        card.run(20, true, false);
        card.expect(TIME, 1.0);
        // Heard past the plug-ins, at the same place.
        card.turn(1, GAIN, -20.0, 4);
        card.run(10, true, true);
        card.expect(TIME, 1.0);
        card.run(10, true, false);
        card.expect(TIME, 0.1);
        assert_eq!(card.racks.held[0].rack.late.load(Relaxed), 0);
        let now = card.racks.now();
        assert!(now.len() == 1 && now[0]["plug"] == 1 && now[0]["load"].as_f64().unwrap() > 0.0 && now[0]["late"] == 0, "{now:?}");
    }

    /// The place of the 14th of 23 shapes between 0 and 1 is a little too low in the numbers of the plug-in, which rounds down.
    #[test]
    fn a_choice_between_two_numbers_is_the_one_that_was_meant() {
        let mut card = Card::new("choice", &["gain"]);
        card.until("plug_ready");
        assert_eq!(card.fetch(), TIME);
        for step in [13, 22, 0] {
            card.racks.turn(1, SHAPE, step as f64 / 22.0, 2);
            assert_eq!(card.until("plug_turned")["text"], format!("Shape {step}"));
            card.run(10, true, false);
            let knobs = card.until("plug_knobs");
            assert_eq!(knobs["knobs"][5]["text"], format!("Shape {step}"));
            assert!((knobs["knobs"][5]["value"].as_f64().unwrap() - step as f64 / 22.0).abs() < 1e-6);
        }
    }

    #[test]
    fn a_plug_in_that_changes_its_delay_is_waited_for() {
        let mut card = Card::new("delay", &["gain"]);
        card.until("plug_ready");
        assert_eq!(card.fetch(), TIME);
        card.run(10, true, false);
        card.expect(TIME, 1.0);
        card.racks.turn(1, DELAY, 1000.0, 2);
        let end = Instant::now() + Duration::from_secs(5);
        while !card.tick() && Instant::now() < end {
            card.run(1, true, false);
        }
        assert_eq!(card.fetch(), TIME + 1000);
        card.run(20, true, false);
        card.expect(TIME + 1000, 1.0);
        // It knows where in the song each piece of sound is that it gets.
        card.turn(1, FOLLOW, 1.0, 3);
        card.run(20, true, false);
        for index in card.came.len() - BLOCK..card.came.len() {
            let place = (96000 + index - TIME - 1000) as f32 / 4_800_000.0;
            assert!((card.came[index] - place).abs() < 1e-6, "{index}: {} {place}", card.came[index]);
        }
        // Another process with the same settings, as when the project is opened again.
        card.until("plug_state");
        let state = card.racks.wanted[0].plugs[0].state.clone();
        assert!(state.is_some());
        let mut again = Racks::default();
        again.want(vec![card.shelf.fit(vec![Fitted { state, ..card.shelf.plug(9, "gain") }])]);
        let (end, mut said) = (Instant::now() + Duration::from_secs(5), vec![]);
        while !again.tick(&mut |line| said.push(line)) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(3));
        }
        assert_eq!((&said[0]["knobs"][1]["value"], &said[0]["knobs"][3]["value"], &said[1]["delay"]), (&json!(1000.0), &json!(1.0), &json!(1000)));
    }

    #[test]
    fn a_new_delay_is_found_when_the_plug_in_tells_nobody() {
        let mut card = Card::new("found", &["late"]);
        card.until("plug_ready");
        assert_eq!(card.fetch(), TIME);
        card.racks.turn(1, DELAY, 1000.0, 2);
        let end = Instant::now() + Duration::from_secs(5);
        while !card.tick() && Instant::now() < end {
            card.run(1, true, false);
        }
        assert_eq!(card.fetch(), TIME + 1000);
        card.run(20, true, false);
        card.expect(TIME + 1000, 1.0);
    }

    #[test]
    fn one_that_falls_or_hangs_is_started_again_and_the_music_goes_on() {
        let mut card = Card::new("falls", &["mono", "gain"]);
        card.until("plug_ready");
        card.fetch();
        card.turn(2, GAIN, -6.0, 2);
        card.run(10, true, false);
        while card.until("plug_state")["serial"] != 2 {}
        assert!(card.racks.wanted[0].plugs[1].state.is_some());
        for (trouble, hung) in [(1.0, false), (2.0, true)] {
            let key = card.racks.held.last().unwrap().key;
            card.turn(2, TROUBLE, trouble, 3);
            // From here on nothing comes back. What is heard is the track without its plug-ins, where it was.
            card.run(1, false, false);
            let end = Instant::now() + Duration::from_secs(10);
            while !card.said.iter().any(|said| said["is"] == "plug_fell") && Instant::now() < end {
                card.run(4, false, false);
                card.tick();
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(card.until("plug_fell"), json!({"is": "plug_fell", "plugs": [2], "hung": hung, "out": false}));
            card.expect(TIME, 1.0);
            // The process that comes after it has the last settings that were kept, and takes its place.
            card.until("plug_ready");
            assert_eq!(card.fetch(), TIME);
            assert_ne!(card.patch.as_ref().unwrap().key, key);
            card.run(20, true, false);
            let amplitude = card.came[card.came.len() - 1] / ((card.given[card.given.len() - 1 - TIME] + ((card.frame as f32 - 1.0 - TIME as f32) * 0.031).cos() * 0.25) / 2.0);
            assert!((amplitude - 0.501_187).abs() < 1e-3, "{amplitude}");
            card.smooth();
        }
    }

    #[test]
    fn nonsense_is_not_given_to_anybodys_ears() {
        let mut card = Card::new("nonsense", &["gain"]);
        card.until("plug_ready");
        card.fetch();
        card.turn(1, TROUBLE, 3.0, 2);
        card.run(20, true, false);
        card.expect(TIME, 1.0);
        assert_eq!(card.until("plug_trouble"), json!({"is": "plug_trouble", "plug": 1, "error": "plug_bad_sound"}));
        // Nobody asks it for sound now, so nothing bad comes either.
        assert_eq!(card.until("plug_trouble")["error"], Value::Null);
        card.turn(1, TROUBLE, 0.0, 3);
        card.turn(1, GAIN, -6.0, 4);
        card.run(20, true, false);
        card.expect(TIME, 0.501_187);
        card.smooth();
        card.run(20, true, false);
        std::thread::sleep(Duration::from_millis(250));
        card.tick();
        assert!(card.said.iter().all(|said| said["is"] != "plug_trouble"), "{:?}", card.said);
    }

    #[test]
    fn one_that_falls_again_and_again_is_left_out() {
        let mut card = Card::new("again", &["gain", "falls"]);
        for number in 1..=FALLS {
            assert_eq!(card.until("plug_fell"), json!({"is": "plug_fell", "plugs": [2], "hung": false, "out": number == FALLS}));
        }
        let ready = card.until("plug_ready");
        assert_eq!((&ready["plugs"][0]["error"], &ready["plugs"][1]["error"]), (&Value::Null, &json!("plug_out")));
        card.fetch();
        card.run(10, true, false);
        card.expect(TIME, 1.0);
        // Somebody wants to try it once more.
        card.racks.again(2);
        card.until("plug_fell");
        // What is not there, and what is no plug-in, is no reason to fall for the others.
        let mut plugs = vec![card.shelf.plug(1, "gain"), card.shelf.plug(2, "nothing"), card.shelf.plug(3, "gain"), card.shelf.plug(4, "gain")];
        plugs[2].path = card.shelf.0.join("gone.clap");
        plugs[3].path = card.shelf.0.join("text.clap");
        std::fs::write(&plugs[3].path, "this is not a program").unwrap();
        card.racks.want(vec![card.shelf.fit(plugs)]);
        let ready = card.until("plug_ready");
        let errors: Vec<_> = ready["plugs"].as_array().unwrap().iter().map(|plug| plug["error"].as_str().unwrap_or("")).collect();
        assert_eq!(errors, ["", "plug_not_there", "plug_no_file", "plug_not_loaded"]);
    }

    #[test]
    fn nothing_is_left_behind() {
        let mut card = Card::new("behind", &["gain"]);
        card.until("plug_ready");
        let child = card.racks.held[0].rack.child.as_ref().unwrap().id();
        let alive = || Path::new(&format!("/proc/{child}")).exists();
        assert!(alive() || !cfg!(target_os = "linux"));
        card.racks.want(vec![]);
        let end = Instant::now() + Duration::from_secs(5);
        while (alive() || !card.racks.held.is_empty()) && Instant::now() < end {
            card.tick();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!alive() && card.racks.held.is_empty());
    }

    #[test]
    fn an_export_waits_for_every_piece() {
        let shelf = Shelf::new("export");
        // "late" has its delay only after it has worked for a moment, and takes its time until then when it is slow at first.
        for (delay, code, trouble) in [(0, "gain", 0.0), (1000, "gain", 0.0), (9600, "gain", 0.0), (1000, "late", 0.0), (1000, "late", 5.0)] {
            let second = Fitted { code: format!("geeknet.test.{code}"), ..shelf.set(2, &[(DELAY, delay as f64), (TROUBLE, trouble)]) };
            let mut patient = Patient::new(shelf.fit(vec![shelf.set(1, &[(DELAY, delay as f64)]), second, shelf.plug(3, "gain")])).unwrap();
            patient.begin().unwrap();
            let sound = |at: usize| (at as f32 * 0.01).sin();
            let (mut given, mut came) = (0, 0);
            for _ in 0..2000 {
                let mut block = QUIET;
                let feed = |block: &mut Stereo| {
                    block[0].iter_mut().enumerate().for_each(|(index, sample)| *sample = sound(given + index));
                    given += BLOCK;
                    Ok(())
                };
                patient.run(&mut block, feed).unwrap();
                assert!((0..BLOCK).all(|index| block[0][index] == sound(came + index)), "{delay} {came}");
                came += BLOCK;
            }
        }
    }

    #[test]
    fn an_export_ends_when_a_plug_in_does_not_work() {
        let shelf = Shelf::new("ends");
        let begin = |plugs: Vec<Fitted>| Patient::new(shelf.fit(plugs)).unwrap().begin().err();
        assert_eq!(begin(vec![shelf.plug(1, "gain"), shelf.plug(2, "nothing")]), Some((FAILED, Some(2))));
        assert_eq!(begin(vec![shelf.plug(1, "gain"), shelf.plug(2, "falls")]), Some((FAILED, Some(2))));
        // One gives back nonsense, and one works for half a second and falls then.
        for (trouble, least) in [(3.0, 0), (4.0, 10)] {
            let mut patient = Patient::new(shelf.fit(vec![shelf.plug(1, "gain"), shelf.set(2, &[(TROUBLE, trouble)])])).unwrap();
            patient.begin().unwrap();
            let mut run = || {
                patient.run(&mut { QUIET }, |block| {
                    block[0].fill(0.1);
                    Ok(())
                })
            };
            let ended = (0..200).find_map(|round| run().err().map(|fault| (round, fault)));
            assert!(ended.is_some_and(|(round, fault)| round >= least && fault == (FAILED, Some(2))), "{ended:?}");
            // However late somebody asks, it is known which one it was.
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(patient.fault(), (FAILED, Some(2)));
        }
    }
}
