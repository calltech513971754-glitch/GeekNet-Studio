//! The process that runs the plug-ins of one track, and both ends of the way to it.
//!
//! The sound goes there and back through memory that both processes see. The engine never waits for it: it gives a
//! block, and takes what came of one that it gave before. When nothing came, because a plug-in fell, hangs or is too
//! slow, the track is heard without its plug-ins, in the same place of the song.

use crate::disk::{hex, random, write};
use crate::dsp::{BLOCK, Stereo};
use crate::plug::{About, Block, Desk, Kind, Library, MOST, Made, Place, Sides, Sound, Trouble};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::cell::UnsafeCell;
use std::ffi::CString;
use std::fs::File;
use std::io::{BufRead, BufReader, PipeWriter, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, Ordering::*};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};

/// How many plug-ins one track may have.
pub const MOST_PLUGS: usize = 8;
/// No plug-in may delay a track by more than this, in seconds.
const LONGEST: usize = 2;
const MOST_STATE: usize = 32 << 20;

/// One plug-in of a track, as the engine is told.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fitted {
    pub id: u32,
    pub kind: Kind,
    pub path: PathBuf,
    pub code: String,
    pub on: bool,
    pub state: Option<PathBuf>, // the file with its settings
    pub serial: u64,            // grows whenever the settings are to be read from that file again
}

/// All that the process has to know at first.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Fit {
    pub rate: u32,
    pub offline: bool, // for an export, which has time
    pub tempo: f64,
    pub beats: u32,
    pub states: PathBuf, // the folder where the settings are kept
    pub plugs: Vec<Fitted>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Say {
    Fit { wire: String, fit: Fit },
    Turn { plug: u32, knob: u32, value: f64, serial: u64 },
    Load { plug: u32, state: Option<PathBuf>, serial: u64 },
    On { plug: u32, on: bool },
    Song { tempo: f64, beats: u32 },
}

// ---------------------------------------------------------------- the memory between them

/// Frames that are on their way at most.
const RING: usize = 1 << 15;
const MARKS: usize = 1024;

#[repr(C)]
struct Board {
    sent: AtomicU64, // frames that were given, from the beginning
    done: AtomicU64, // and that came back
    works: AtomicU32, // which plug-in works right now, counted from one. 0: none
    spent: AtomicU32, // the largest part of the time that they needed, as the bits of a number
    marked: AtomicU64,
    marks: [[AtomicI64; 2]; MARKS], // from this frame on, the place in the song. The lowest number: it stands still
    given: UnsafeCell<[[f32; RING]; 2]>,
    back: UnsafeCell<[[f32; RING]; 2]>,
}

/// The memory, on one side of it.
pub struct Wire {
    board: *mut Board,
    name: CString,
}

// SAFETY: each half of a ring is written by one side only, and read after the other has said so with a counter.
unsafe impl Send for Wire {}
unsafe impl Sync for Wire {}

impl Wire {
    fn open(name: CString, new: bool) -> std::io::Result<Self> {
        let size = size_of::<Board>();
        // SAFETY: a piece of memory with a name that nobody else knows. It begins as zeros, which are a good Board.
        unsafe {
            let file = libc::shm_open(name.as_ptr(), if new { libc::O_CREAT | libc::O_EXCL | libc::O_RDWR } else { libc::O_RDWR }, 0o600 as libc::c_uint);
            if file < 0 {
                return Err(std::io::Error::last_os_error());
            }
            let file = File::from_raw_fd(file);
            if new {
                file.set_len(size as u64)?;
            } else if file.metadata()?.len() < size as u64 {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            let place = libc::mmap(std::ptr::null_mut(), size, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, file.as_raw_fd(), 0);
            if place == libc::MAP_FAILED {
                return Err(std::io::Error::last_os_error());
            }
            if new {
                std::ptr::write_bytes(place as *mut u8, 0, size); // so that the card's thread never waits for memory
            }
            Ok(Wire { board: place as *mut Board, name })
        }
    }

    fn board(&self) -> &Board {
        unsafe { &*self.board }
    }

    /// Both have it now, so nobody else has to find it.
    fn forget_name(&self) {
        unsafe { libc::shm_unlink(self.name.as_ptr()) };
    }

    /// Copies frames into a ring or out of it, over its end if need be.
    fn copy<const N: usize>(ring: &UnsafeCell<[[f32; RING]; 2]>, at: u64, block: &mut [[f32; N]; 2], frames: usize, into: bool) {
        let start = (at % RING as u64) as usize;
        let first = frames.min(RING - start);
        for (side, block) in block.iter_mut().enumerate() {
            for (from, to, count) in [(start, 0, first), (0, first, frames - first)] {
                // SAFETY: inside both, and the other process does not touch these frames now.
                unsafe {
                    let ring = (*ring.get().cast::<[f32; RING]>().add(side)).as_mut_ptr().add(from);
                    let block = block.as_mut_ptr().add(to);
                    if into { std::ptr::copy_nonoverlapping(block, ring, count) } else { std::ptr::copy_nonoverlapping(ring, block, count) }
                }
            }
        }
    }

    /// Which plug-in works right now, counted from one.
    pub fn works(&self) -> usize {
        self.board().works.load(Relaxed) as usize
    }

    pub fn counts(&self) -> (u64, u64) {
        (self.board().sent.load(Acquire), self.board().done.load(Acquire))
    }

    pub fn spent(&self) -> f32 {
        f32::from_bits(self.board().spent.swap(0, Relaxed))
    }
}

impl Drop for Wire {
    fn drop(&mut self) {
        self.forget_name();
        unsafe { libc::munmap(self.board as *mut libc::c_void, size_of::<Board>()) };
    }
}

// ---------------------------------------------------------------- the engine's end

/// The process, as the one that started it holds it. Without it the process ends.
pub struct Rack {
    child: Child,
    to: ChildStdin,
    from: mpsc::Receiver<Value>,
    pub wire: Arc<Wire>,
    wake: Arc<PipeWriter>,
}

fn program() -> std::io::Result<Command> {
    #[cfg(not(test))]
    {
        let mut command = Command::new(if cfg!(target_os = "linux") { "/proc/self/exe".into() } else { std::env::current_exe()? });
        command.arg("plugs");
        Ok(command)
    }
    #[cfg(test)]
    {
        let mut command = Command::new(std::env::current_exe()?);
        command.args(["--exact", "rack::tests::the_process_with_the_plug_ins", "--ignored", "--nocapture", "--test-threads=1"]);
        Ok(command)
    }
}

impl Rack {
    pub fn new(fit: Fit) -> std::io::Result<Rack> {
        let name = format!("/geeknet-{}", random(8));
        let wire = Arc::new(Wire::open(CString::new(name.clone()).expect("no zeros in it"), true)?);
        let (reader, wake) = std::io::pipe()?;
        // SAFETY: only how this one file waits is changed: not at all, because the card's thread writes to it.
        unsafe { libc::fcntl(wake.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) };
        // Its third file is where it hears that there is sound. What plug-ins complain about goes nowhere.
        let mut child = program()?.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(reader).spawn()?;
        let (Some(to), Some(out)) = (child.stdin.take(), child.stdout.take()) else { return Err(std::io::ErrorKind::BrokenPipe.into()) };
        let (sender, from) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                if let Ok(value) = serde_json::from_str::<Value>(&line)
                    && value.is_object()
                    && sender.send(value).is_err()
                {
                    break;
                }
            }
        });
        let mut rack = Rack { child, to, from, wire, wake: Arc::new(wake) };
        rack.tell(&Say::Fit { wire: name, fit });
        Ok(rack)
    }

    pub fn tell(&mut self, say: &Say) {
        // If it is gone, that is seen elsewhere.
        let _ = writeln!(self.to, "{}", serde_json::to_string(say).unwrap_or_default()).and_then(|_| self.to.flush());
    }

    pub fn heard(&mut self) -> Option<Value> {
        self.from.try_recv().ok()
    }

    /// Whether the process has ended, and it did not say anything more.
    pub fn over(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(Some(_)) | Err(_))
    }

    pub fn wake(&self) -> bool {
        (&*self.wake).write(&[1]).is_ok()
    }

    /// What the card's thread gets. behind: how many frames the process has time for. delay: what the plug-ins need.
    pub fn patch(&self, key: u64, behind: usize, delay: usize) -> Patch {
        let sent = self.wire.counts().0;
        Patch { key, wire: self.wire.clone(), wake: self.wake.clone(), behind, dry: [0, 1].map(|_| vec![0.0; (behind + delay).max(1)]), at: 0, sent, first: sent, last: [0.0; 2], bent: 0, wet: false, late: 0 }
    }
}

impl Drop for Rack {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// After it goes from the sound of the plug-ins to the one without them, the edge is bent straight over so many frames.
const BEND: usize = 128;

/// The way of a track through its plug-ins, in the card's thread. Nothing here waits.
pub struct Patch {
    pub key: u64,
    wire: Arc<Wire>,
    wake: Arc<PipeWriter>,
    behind: usize,
    dry: [Vec<f32>; 2], // the sound as it came, exactly as late as the plug-ins give it back
    at: usize,
    sent: u64,
    first: u64, // where it began. Nothing that was given before is taken
    last: [f32; 2],
    bent: usize,
    wet: bool,
    pub late: u32, // blocks that did not come in time
}

impl Patch {
    /// How much later the track comes out.
    pub fn delay(&self) -> usize {
        self.dry[0].len()
    }

    /// Goes on where another one was that had the same process. Nothing is heard of the change.
    pub fn take_over(&mut self, other: &mut Patch) {
        if self.key == other.key && self.dry[0].len() == other.dry[0].len() {
            std::mem::swap(self, other);
        }
    }

    /// place: where in the song the block lies that is given. None: the song stands still.
    pub fn run(&mut self, block: &mut Stereo, frames: usize, place: Option<i64>) {
        let board = self.wire.board();
        Wire::copy(&board.given, self.sent, block, frames, true);
        let marked = board.marked.load(Relaxed);
        let mark = &board.marks[(marked % MARKS as u64) as usize];
        mark[0].store(self.sent as i64, Relaxed);
        mark[1].store(place.unwrap_or(i64::MIN), Relaxed);
        board.marked.store(marked + 1, Release);
        let wanted = self.sent as i64 - self.behind as i64;
        self.sent += frames as u64;
        board.sent.store(self.sent, Release);

        let length = self.dry[0].len();
        for (side, block) in block.iter_mut().enumerate() {
            let line = &mut self.dry[side];
            for (index, sample) in block[..frames].iter_mut().enumerate() {
                std::mem::swap(&mut line[(self.at + index) % length], sample);
            }
        }
        self.at = (self.at + frames) % length;

        // What came back, if it did and if it is a sound at all.
        let mut wet: Stereo = [[0.0; BLOCK]; 2];
        let there = wanted >= self.first as i64 && board.done.load(Acquire) >= wanted as u64 + frames as u64;
        if there {
            Wire::copy(&board.back, wanted as u64, &mut wet, frames, false);
        }
        let good = there && wet.iter().flat_map(|side| &side[..frames]).all(|sample| sample.abs() < 1000.0);
        if good {
            *block = wet;
        } else if wanted >= self.first as i64 {
            self.late += 1;
        }
        if good != self.wet {
            (self.wet, self.bent) = (good, BEND);
            for side in 0..2 {
                self.last[side] -= block[side][0];
            }
        }
        if self.bent > 0 {
            for index in 0..frames.min(self.bent) {
                let rest = (self.bent - index) as f32 / BEND as f32;
                (block[0][index], block[1][index]) = (block[0][index] + self.last[0] * rest, block[1][index] + self.last[1] * rest);
            }
            self.bent = self.bent.saturating_sub(frames);
        }
        if self.bent == 0 {
            self.last = [block[0][frames - 1], block[1][frames - 1]];
        }
    }

    /// Says that there is something to do. Once for each call of the card.
    pub fn wake(&self) {
        let _ = (&*self.wake).write(&[1]); // when it is full, the other side has enough to wake up for
    }
}

/// The same for an export, which waits for every block.
pub struct Patient {
    rack: Rack,
    sent: u64,
    taken: u64,
    delay: usize, // frames that are still to be thrown away
    place: i64,
}

impl Patient {
    pub fn new(fit: Fit) -> Result<Self, &'static str> {
        let count = fit.plugs.len();
        let rack = Rack::new(Fit { offline: true, ..fit }).map_err(|_| "plug_failed")?;
        let deadline = Instant::now() + Duration::from_secs(20 + 20 * count as u64);
        loop {
            match rack.from.recv_timeout(Duration::from_millis(200)) {
                Ok(said) if said["is"] == "ready" => {
                    if said["plugs"].as_array().is_none_or(|plugs| plugs.iter().any(|plug| !plug["error"].is_null())) {
                        return Err("plug_failed");
                    }
                    rack.wire.forget_name();
                    let delay = said["delay"].as_u64().unwrap_or(0) as usize;
                    return Ok(Patient { rack, sent: 0, taken: 0, delay, place: 0 });
                }
                Ok(_) => {}
                Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => {}
                Err(_) => return Err("plug_failed"),
            }
        }
    }

    pub fn delay(&self) -> usize {
        self.delay
    }

    /// How many frames can be given before some have to be taken.
    pub fn room(&self) -> usize {
        RING / 2 - (self.sent - self.taken) as usize
    }

    pub fn give(&mut self, block: &mut Stereo, frames: usize) {
        let board = self.rack.wire.board();
        Wire::copy(&board.given, self.sent, block, frames, true);
        let marked = board.marked.load(Relaxed);
        let mark = &board.marks[(marked % MARKS as u64) as usize];
        mark[0].store(self.sent as i64, Relaxed);
        mark[1].store(self.place, Relaxed);
        board.marked.store(marked + 1, Release);
        self.place += frames as i64;
        self.sent += frames as u64;
        board.sent.store(self.sent, Release);
        self.rack.wake();
    }

    pub fn take(&mut self, block: &mut Stereo, frames: usize) -> Result<(), &'static str> {
        let (deadline, mut turns) = (Instant::now() + Duration::from_secs(30), 0u32);
        while self.rack.wire.board().done.load(Acquire) < self.taken + frames as u64 {
            turns += 1;
            if turns < 200 {
                std::thread::yield_now();
                continue;
            }
            std::thread::sleep(Duration::from_micros(50));
            if turns % 1000 == 0 && (self.rack.over() || Instant::now() > deadline) {
                return Err("plug_failed");
            }
        }
        Wire::copy(&self.rack.wire.board().back, self.taken, block, frames, false);
        self.taken += frames as u64;
        if block.iter().flat_map(|side| &side[..frames]).all(|sample| sample.abs() < 1000.0) { Ok(()) } else { Err("plug_failed") }
    }
}

// ---------------------------------------------------------------- the process itself

/// One plug-in in the chain, as the thread sees it that works on the sound.
struct Link {
    sound: Option<Box<dyn Sound>>, // None: it could not be made, and the sound goes past it
    turns: Vec<(u32, f64)>,
    on: bool,
    mix: f32,           // from 0, without it, to 1
    dry: [Vec<f32>; 2], // as late as the plug-in is
    at: usize,
}

impl Link {
    fn run(&mut self, block: &mut Block, frames: usize, place: Place) {
        let Some(sound) = &mut self.sound else { return };
        let mut wet = *block;
        let worked = sound.run(&mut wet, frames, place, &self.turns);
        self.turns.clear();
        let length = self.dry[0].len();
        if length > 0 {
            for (line, block) in self.dry.iter_mut().zip(block.iter_mut()) {
                for (index, sample) in block[..frames].iter_mut().enumerate() {
                    std::mem::swap(&mut line[(self.at + index) % length], sample);
                }
            }
            self.at = (self.at + frames) % length;
        }
        let good = worked && wet.iter().flat_map(|side| &side[..frames]).all(|sample| sample.is_finite());
        let (start, target) = (self.mix, if self.on && good { 1.0 } else { 0.0 });
        if !good {
            self.mix = 0.0;
            return;
        }
        for (block, wet) in block.iter_mut().zip(&wet) {
            for index in 0..frames {
                let mix = if target > start { (start + index as f32 / 480.0).min(1.0) } else { (start - index as f32 / 480.0).max(0.0) };
                block[index] += (wet[index] - block[index]) * mix;
            }
        }
        self.mix = if target > start { (start + frames as f32 / 480.0).min(1.0) } else { (start - frames as f32 / 480.0).max(0.0) };
    }

    fn set_delay(&mut self, delay: usize) {
        (self.dry, self.at) = ([0, 1].map(|_| vec![0.0; delay]), 0);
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

/// Works on whatever was given, for as long as somebody gives.
fn work(wire: &Wire, mut wake: File, chain: &Mutex<Chain>, rate: u32) {
    crate::plug::come_first(rate);
    let (board, mut bell, mut mark) = (wire.board(), [0; 64], 0u64);
    let mut done = 0;
    loop {
        match wake.read(&mut bell) {
            Ok(1..) => {}
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            _ => leave(), // the other side is gone
        }
        let sent = board.sent.load(Acquire);
        if sent - done > RING as u64 / 2 {
            done = sent; // it stood still for too long, and what waited is old
        }
        while done < sent {
            let began = Instant::now();
            // Never over a place where the song jumps.
            let marked = board.marked.load(Acquire);
            mark = mark.max(marked.saturating_sub(MARKS as u64 - 8));
            let from = |number: u64| board.marks[(number % MARKS as u64) as usize][0].load(Relaxed) as u64;
            while mark + 1 < marked && from(mark + 1) <= done {
                mark += 1;
            }
            let until = if mark + 1 < marked { from(mark + 1).max(done + 1) } else { sent };
            let frames = (sent.min(until) - done).min(MOST as u64) as usize;
            let place = board.marks[(mark % MARKS as u64) as usize][1].load(Relaxed);
            let mut block: Block = [[0.0; MOST]; 2];
            Wire::copy(&board.given, done, &mut block, frames, false);
            {
                let mut chain = lock(chain);
                let place = Place { at: (place != i64::MIN).then(|| place + (done - from(mark)) as i64), tempo: chain.tempo, beats: chain.beats };
                for (index, link) in chain.links.iter_mut().enumerate() {
                    board.works.store(index as u32 + 1, Relaxed);
                    link.run(&mut block, frames, place);
                }
                board.works.store(0, Relaxed);
            }
            Wire::copy(&board.back, done, &mut block, frames, true);
            done += frames as u64;
            board.done.store(done, Release);
            let part = began.elapsed().as_secs_f32() / (frames as f32 / rate as f32);
            board.spent.fetch_max(part.to_bits(), Relaxed);
        }
    }
}

/// Without tidying up: what a plug-in does at its end could still go wrong.
fn leave() -> ! {
    unsafe { libc::_exit(0) }
}

/// The settings of a plug-in, as the main thread sees them.
struct Front {
    id: u32,
    desk: Option<Box<dyn Desk>>,
    error: Option<Trouble>,
    sides: Sides,
    serial: u64,
    turned: Option<Instant>, // its settings changed, and are not kept yet
    restarted: Instant,
}

fn settings(path: &Path) -> Option<Vec<u8>> {
    std::fs::metadata(path).is_ok_and(|about| about.len() <= MOST_STATE as u64).then(|| std::fs::read(path).ok()).flatten()
}

impl Front {
    fn make(plug: &Fitted, fit: &Fit) -> (Front, Link) {
        let made = Library::open(plug.kind, &plug.path).and_then(|library| library.make(&plug.code, fit.rate, fit.offline));
        let mut front = Front { id: plug.id, desk: None, error: None, sides: Sides::default(), serial: plug.serial, turned: None, restarted: Instant::now() };
        let mut link = Link { sound: None, turns: Vec::with_capacity(256), on: plug.on, mix: if plug.on { 1.0 } else { 0.0 }, dry: [vec![], vec![]], at: 0 };
        match made {
            Ok(Made { desk, sound, sides }) => {
                (front.desk, front.sides, link.sound) = (Some(desk), sides, Some(sound));
                let loaded = plug.state.as_ref().is_none_or(|path| settings(path).is_some_and(|state| front.desk.as_mut().is_some_and(|desk| desk.load(&state))));
                if !loaded {
                    front.error = Some(("plug_settings", String::new()));
                }
                // Many only know their delay after they have worked for a moment.
                let sound = link.sound.as_mut().expect("it was just put there");
                let mut nothing: Block = [[0.0; MOST]; 2];
                sound.run(&mut nothing, MOST, Place { at: None, tempo: fit.tempo, beats: fit.beats }, &[]);
                front.look_after(&mut link);
            }
            Err(error) => front.error = Some(error),
        }
        (front, link)
    }

    fn delay(&self) -> usize {
        self.desk.as_ref().map_or(0, |desk| desk.delay())
    }

    /// Gives the plug-in what it asked for. Says whether its knobs are to be read again.
    fn look_after(&mut self, link: &mut Link) -> bool {
        let (Some(desk), Some(sound)) = (&mut self.desk, &mut link.sound) else { return false };
        let wants = desk.tick();
        if wants.again {
            sound.stop();
            let restarted = desk.restart();
            if restarted.is_err() || !sound.start() {
                (self.error, link.sound) = (Some(("plug_not_started", String::new())), None);
            }
        }
        if link.dry[0].len() != desk.delay() {
            link.set_delay(desk.delay());
        }
        wants.fresh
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
    let Some(wire) = CString::new(wire).ok().and_then(|name| Wire::open(name, false).ok()) else { leave() };
    let mut say = move |line: Value| {
        if writeln!(out, "{line}").and_then(|_| out.flush()).is_err() {
            leave();
        }
    };
    let (mut fronts, mut links) = (vec![], vec![]);
    for (number, plug) in fit.plugs.iter().take(MOST_PLUGS).enumerate() {
        wire.board().works.store(number as u32 + 1, Relaxed); // so that it is known which one fell
        let (front, link) = Front::make(plug, &fit);
        (fronts.push(front), links.push(link));
    }
    wire.board().works.store(0, Relaxed);
    let too_late = |fronts: &[Front]| fronts.iter().map(Front::delay).sum::<usize>() > LONGEST * fit.rate as usize;
    if too_late(&fronts) {
        for (front, link) in fronts.iter_mut().zip(&mut links).filter(|(front, _)| front.delay() > 0) {
            (front.desk, front.error, link.sound) = (None, Some(("plug_too_late", String::new())), None);
            link.set_delay(0);
        }
    }
    let ready = |fronts: &[Front]| {
        let plugs: Vec<Value> = fronts.iter().map(|front| json!({"id": front.id, "delay": front.delay(), "mono": front.sides.outputs == 1 || front.sides.inputs == 1, "error": front.error.as_ref().map(|error| error.0), "why": front.error.as_ref().map(|error| &error.1)})).collect();
        json!({"is": "ready", "delay": fronts.iter().map(Front::delay).sum::<usize>(), "plugs": plugs})
    };
    for front in &mut fronts {
        if let Some(desk) = &mut front.desk {
            say(json!({"is": "knobs", "plug": front.id, "knobs": desk.knobs()}));
            front.turned = Some(Instant::now()); // how it is at the beginning is kept, so that a change can be undone
        }
    }
    say(ready(&fronts));
    let mut delay: usize = fronts.iter().map(Front::delay).sum();
    let chain = Arc::new(Mutex::new(Chain { links, tempo: fit.tempo, beats: fit.beats }));
    let (theirs, rate) = (chain.clone(), fit.rate);
    std::thread::spawn(move || work(&wire, wake, &theirs, rate));

    loop {
        let heard = orders.recv_timeout(Duration::from_millis(if cfg!(target_os = "macos") { 2 } else { 10 }));
        run_loop();
        let find = |fronts: &[Front], id: u32| fronts.iter().position(|front| front.id == id);
        match heard {
            Ok(Say::Turn { plug, knob, value, serial }) => {
                if let Some(at) = find(&fronts, plug)
                    && value.is_finite()
                    && let Front { desk: Some(desk), turned, serial: last, .. } = &mut fronts[at]
                {
                    desk.turned(knob, value);
                    let turns = &mut lock(&chain).links[at].turns;
                    turns.retain(|(other, _)| *other != knob);
                    if turns.len() < 60 {
                        turns.push((knob, value));
                    }
                    (*turned, *last) = (Some(Instant::now()), serial);
                    say(json!({"is": "turned", "plug": plug, "knob": knob, "value": value, "text": desk.text(knob, value)}));
                }
            }
            Ok(Say::Load { plug, state, serial }) => {
                if let Some(at) = find(&fronts, plug)
                    && let Front { desk: Some(desk), turned, serial: last, .. } = &mut fronts[at]
                {
                    (*turned, *last) = (None, serial);
                    lock(&chain).links[at].turns.clear();
                    if state.is_some_and(|path| settings(&path).is_some_and(|state| desk.load(&state))) {
                        say(json!({"is": "knobs", "plug": plug, "knobs": desk.knobs()}));
                    } else {
                        say(json!({"is": "trouble", "plug": plug, "error": "plug_settings"}));
                    }
                }
            }
            Ok(Say::On { plug, on }) => {
                if let Some(at) = find(&fronts, plug) {
                    lock(&chain).links[at].on = on;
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
            let fresh = {
                let mut chain = lock(&chain);
                let link = &mut chain.links[at];
                let settled = front.turned.is_some_and(|turned| turned.elapsed() > Duration::from_millis(100));
                if settled && !link.turns.is_empty() && let Some(sound) = &mut link.sound {
                    // No sound came that would have brought them along.
                    let turns = std::mem::take(&mut link.turns);
                    sound.turn(&turns);
                }
                if front.restarted.elapsed() > Duration::from_millis(100) {
                    front.restarted = Instant::now();
                    front.look_after(link)
                } else {
                    false
                }
            };
            let settled = front.turned.is_some_and(|turned| turned.elapsed() > Duration::from_millis(250));
            let Some(desk) = &mut front.desk else { continue };
            if settled {
                front.turned = None;
                if let Some(state) = desk.save().filter(|state| state.len() <= MOST_STATE) {
                    let name = format!("{}.plug", &hex(&Sha256::digest(&state))[..32]);
                    let path = fit.states.join(&name);
                    if path.exists() || write(&path, &state).is_ok() {
                        say(json!({"is": "state", "plug": front.id, "state": name, "serial": front.serial}));
                    }
                }
            }
            if settled || fresh {
                // One knob may have moved others.
                say(json!({"is": "knobs", "plug": front.id, "knobs": desk.knobs()}));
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
fn run_loop() {
    #[cfg(target_os = "macos")]
    unsafe {
        crate::plug::mac::CFRunLoopRunInMode(crate::plug::mac::kCFRunLoopDefaultMode, 0.004, 0);
    }
}

/// Plug-ins print whatever they like, and that goes nowhere. The studio's own two ways are kept apart from it: where
/// the lines go, and where it hears that there is sound.
fn own_files() -> (File, File) {
    // SAFETY: only this process's own first files are changed, before any other thread runs.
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

/// What an attempt has shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tried {
    pub mono: bool, // it makes one side of two
    pub delay: usize,
    pub knobs: usize,
    pub load: f32,   // the part of one processor that it needs
    pub keeps: bool, // whether its settings can be kept
}

/// Tries every plug-in of a file, and says a line before and after each. The process that asked for it knows by them
/// which one it was when this one falls.
pub fn check(kind: Kind, path: &Path, skip: usize) {
    let (mut out, _) = own_files();
    let mut say = |line: Value| drop(writeln!(out, "{line}").and_then(|_| out.flush()));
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
    let Made { desk, sound, sides } = library.make(&about.code, RATE, false)?;
    let mut front = Front { id: 0, desk: Some(desk), error: None, sides, serial: 0, turned: None, restarted: Instant::now() };
    let mut link = Link { sound: Some(sound), turns: vec![], on: true, mix: 1.0, dry: [vec![], vec![]], at: 0 };
    let place = Place { at: None, tempo: 120.0, beats: 4 };
    let (mut seed, mut time, mut frames) = (1u32, 0usize, 0);
    let began = Instant::now();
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
        if !link.sound.as_mut().is_some_and(|sound| sound.run(&mut block, count, place, &[])) {
            return Err(("plug_failed", String::new()));
        }
        if block.iter().flat_map(|side| &side[..count]).any(|sample| !sample.is_finite() || sample.abs() > 1000.0) {
            return Err(("plug_bad_sound", String::new()));
        }
    }
    let load = began.elapsed().as_secs_f32() / (frames as f32 / RATE as f32);
    front.look_after(&mut link);
    let desk = front.desk.as_mut().expect("it was just put there");
    let (knobs, keeps) = (desk.knobs().len(), desk.save().is_some_and(|state| desk.load(&state)));
    let mut block: Block = [[0.1; MOST]; 2];
    if !link.sound.as_mut().is_some_and(|sound| sound.run(&mut block, MOST, place, &[])) {
        return Err(("plug_failed", String::new()));
    }
    let delay = front.delay();
    if delay > LONGEST * RATE as usize {
        return Err(("plug_too_late", String::new()));
    }
    Ok(Tried { mono: sides.inputs == 1 || sides.outputs == 1, delay, knobs, load, keeps })
}
