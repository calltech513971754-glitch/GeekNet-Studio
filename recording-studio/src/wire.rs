//! What the engine and the process with the plug-ins of a track have in common: memory that both see, where the sound
//! goes there and back, a bell that says when there is some, and lines of text for everything else. Plug-ins print
//! whatever they like, and that goes nowhere: it never comes between these lines.

use crate::plug::Fit;
use serde::{Deserialize, Serialize};
use std::cell::UnsafeCell;
use std::fs::File;
use std::path::PathBuf;
use std::process::{Child, ChildStdin};
use std::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, Ordering::*};
pub use system::{Bell, Ear, listen, own_line, own, start};

/// What the process is told, after it has got its ends. The first one is always Fit.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Say {
    Fit { fit: Fit },
    Turn { plug: u32, knob: u32, value: f64, serial: u64 },
    Load { plug: u32, state: Option<PathBuf>, serial: u64 },
    Wet { plug: u32, wet: f32 },
    Song { tempo: f64, beats: u32 },
}

/// So many frames can be on their way.
pub const RING: usize = 1 << 15;
const MARKS: usize = 256;
/// Instead of a place in the song, when it stands still.
const NOWHERE: i64 = i64::MIN;

#[repr(C)]
struct Board {
    sent: AtomicU64, // frames that were given, from the beginning
    done: AtomicU64, // and that came back
    works: AtomicU32, // which plug-in works right now, counted from one. 0: none
    spent: AtomicU32, // the largest part of the time that they needed, as the bits of a number
    marked: AtomicU64,
    marks: [[AtomicI64; 2]; MARKS], // from this frame on the song is at this place, and goes on from there
    given: UnsafeCell<[[f32; RING]; 2]>,
    back: UnsafeCell<[[f32; RING]; 2]>,
}

/// The memory, as one of the two has it.
pub struct Wire(system::Memory);

// SAFETY: a frame is written by one side only, and read by the other after a counter has said that it is there.
unsafe impl Send for Wire {}
unsafe impl Sync for Wire {}

/// Copies frames into a ring or out of it, over its end if need be.
fn copy<const N: usize>(ring: &UnsafeCell<[[f32; RING]; 2]>, at: u64, block: &mut [[f32; N]; 2], frames: usize, into: bool) {
    assert!(frames <= N && frames <= RING);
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

impl Wire {
    fn new() -> std::io::Result<Self> {
        let memory = system::Memory::new(size_of::<Board>())?;
        // SAFETY: it is as large as that, and zeros are a good Board. With this the memory is really there, so that the
        // card's thread never waits for it.
        unsafe { std::ptr::write_bytes(memory.place.cast::<u8>(), 0, size_of::<Board>()) };
        Ok(Wire(memory))
    }

    fn board(&self) -> &Board {
        // SAFETY: it is as large as that, and begins as zeros.
        unsafe { &*self.0.place.cast() }
    }

    /// Both have it now, so nobody has to find it any more.
    pub fn forget_name(&self) {
        #[cfg(unix)]
        self.0.forget_name();
    }

    pub fn sent(&self) -> u64 {
        self.board().sent.load(Acquire)
    }

    pub fn done(&self) -> u64 {
        self.board().done.load(Acquire)
    }

    /// Gives frames, which are the ones after so many. mark: where in the song they are, when they do not simply follow
    /// the ones before.
    pub fn give<const N: usize>(&self, sent: u64, block: &mut [[f32; N]; 2], frames: usize, mark: Option<Option<i64>>) {
        let board = self.board();
        copy(&board.given, sent, block, frames, true);
        if let Some(place) = mark {
            let marked = board.marked.load(Relaxed);
            let slot = &board.marks[(marked % MARKS as u64) as usize];
            slot[0].store(sent as i64, Relaxed);
            slot[1].store(place.unwrap_or(NOWHERE), Relaxed);
            board.marked.store(marked + 1, Release);
        }
        board.sent.store(sent + frames as u64, Release);
    }

    /// Takes frames that came back. The caller knows that they did.
    pub fn take<const N: usize>(&self, from: u64, block: &mut [[f32; N]; 2], frames: usize) {
        copy(&self.board().back, from, block, frames, false);
    }

    /// The same for the other process: what was given, at most so much and never over a jump in the song. mark is the
    /// last one that was used. Gives back the number of frames and their place.
    pub fn get<const N: usize>(&self, done: u64, sent: u64, block: &mut [[f32; N]; 2], mark: &mut u64) -> (usize, Option<i64>) {
        let board = self.board();
        let marked = board.marked.load(Acquire);
        *mark = (*mark).max(marked.saturating_sub(MARKS as u64 - 8));
        let read = |number: u64, side: usize| board.marks[(number % MARKS as u64) as usize][side].load(Relaxed);
        while *mark + 1 < marked && read(*mark + 1, 0) as u64 <= done {
            *mark += 1;
        }
        let until = if *mark + 1 < marked { (read(*mark + 1, 0) as u64).max(done + 1) } else { sent };
        let frames = (sent.min(until) - done).min(N as u64) as usize;
        copy(&board.given, done, block, frames, false);
        let place = read(*mark, 1);
        (frames, (place != NOWHERE).then(|| place + (done as i64 - read(*mark, 0))))
    }

    pub fn put<const N: usize>(&self, done: u64, block: &mut [[f32; N]; 2], frames: usize) {
        copy(&self.board().back, done, block, frames, true);
        self.board().done.store(done + frames as u64, Release);
    }

    /// Which plug-in works right now, counted from one.
    pub fn works(&self) -> usize {
        self.board().works.load(Relaxed) as usize
    }

    pub fn set_works(&self, number: usize) {
        self.board().works.store(number as u32, Relaxed);
    }

    /// The largest part of the time that was needed since the last question.
    pub fn spent(&self) -> f32 {
        f32::from_bits(self.board().spent.swap(0, Relaxed))
    }

    pub fn spend(&self, part: f32) {
        self.board().spent.fetch_max(part.max(0.0).to_bits(), Relaxed);
    }
}

// ---------------------------------------------------------------- what the system has for it

/// A process with plug-ins, as the one who started it has it.
pub struct Started {
    pub child: Child,
    pub orders: ChildStdin,
    pub lines: system::Lines,
    pub wire: Wire,
    pub bell: Bell,
}

/// The same as the process itself has it.
pub struct Own {
    pub lines: File,
    pub ear: Ear,
    pub wire: Wire,
}

/// The memory has a name, which the process hears first. It rings through a pipe, whose other end is where programs
/// write their complaints.
#[cfg(unix)]
mod system {
    use super::{Board, Own, Started, Wire};
    use std::ffi::{CString, c_void};
    use std::fs::File;
    use std::io::{Error, ErrorKind, PipeWriter, Read, Result, Write};
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::process::{Child, ChildStdout, Command, Stdio};

    pub type Lines = ChildStdout;

    pub struct Memory {
        pub place: *mut c_void,
        size: usize,
        name: CString,
    }

    impl Memory {
        pub fn new(size: usize) -> Result<Self> {
            Memory::map(&format!("/geeknet-{}", crate::disk::random(8)), size, true)
        }

        fn map(name: &str, size: usize, new: bool) -> Result<Self> {
            let name = CString::new(name)?;
            // SAFETY: a piece of memory with a name that nobody else knows.
            unsafe {
                let file = libc::shm_open(name.as_ptr(), if new { libc::O_CREAT | libc::O_EXCL | libc::O_RDWR } else { libc::O_RDWR }, 0o600 as libc::c_uint);
                if file < 0 {
                    return Err(Error::last_os_error());
                }
                let file = File::from_raw_fd(file);
                if new {
                    file.set_len(size as u64)?;
                } else if file.metadata()?.len() < size as u64 {
                    return Err(ErrorKind::InvalidData.into());
                }
                let place = libc::mmap(std::ptr::null_mut(), size, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, file.as_raw_fd(), 0);
                if place == libc::MAP_FAILED { Err(Error::last_os_error()) } else { Ok(Memory { place, size, name }) }
            }
        }

        pub fn forget_name(&self) {
            unsafe { libc::shm_unlink(self.name.as_ptr()) };
        }
    }

    impl Drop for Memory {
        fn drop(&mut self) {
            self.forget_name();
            unsafe { libc::munmap(self.place, self.size) };
        }
    }

    pub struct Bell(PipeWriter);

    impl Bell {
        /// Never waits, because the card's thread rings it.
        pub fn ring(&self) {
            let _ = (&self.0).write(&[1]); // when it is full, the other side has enough to wake up for
        }
    }

    pub struct Ear(File);

    impl Ear {
        /// Waits until it rings. False: whoever rang it is gone.
        pub fn hears(&mut self) -> bool {
            loop {
                match self.0.read(&mut [0; 64]) {
                    Err(error) if error.kind() == ErrorKind::Interrupted => {}
                    heard => return heard.is_ok_and(|count| count > 0),
                }
            }
        }
    }

    pub fn start(command: &mut Command) -> Result<Started> {
        let (wire, (ear, bell)) = (Wire::new()?, std::io::pipe()?);
        // SAFETY: only this end changes, and only in that it never waits.
        unsafe { libc::fcntl(bell.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) };
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(ear).spawn()?;
        let (mut orders, lines) = child.stdin.take().zip(child.stdout.take()).ok_or(ErrorKind::BrokenPipe)?;
        writeln!(orders, "{}", wire.0.name.to_string_lossy())?;
        Ok(Started { child, orders, lines, wire, bell: Bell(bell) })
    }

    pub fn own() -> Option<Own> {
        let ([lines, ear], mut name) = (first_files(), String::new());
        std::io::stdin().read_line(&mut name).ok()?;
        let wire = Wire(Memory::map(name.trim_end(), size_of::<Board>(), false).ok()?);
        Some(Own { lines, ear: Ear(ear), wire })
    }

    /// The same for one that has no sound to work on, and only says something.
    pub fn listen(command: &mut Command) -> Result<(Child, Lines)> {
        let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        let lines = child.stdout.take().ok_or(ErrorKind::BrokenPipe)?;
        Ok((child, lines))
    }

    pub fn own_line() -> Option<File> {
        let [lines, _] = first_files();
        Some(lines)
    }

    /// The two files into which everybody writes, for this process alone. Whatever a plug-in, or a program that it starts,
    /// writes there from now on goes nowhere.
    fn first_files() -> [File; 2] {
        // SAFETY: only this process's own files are changed, before any plug-in is here.
        [1, 2].map(|file| unsafe {
            let own = libc::fcntl(file, libc::F_DUPFD_CLOEXEC, 3);
            if let Ok(nothing) = File::options().write(true).open("/dev/null") {
                libc::dup2(nothing.as_raw_fd(), file);
            }
            File::from_raw_fd(own)
        })
    }

    #[cfg(test)]
    impl Memory {
        pub fn twin(&self) -> Result<Self> {
            Memory::map(&self.name.to_string_lossy(), self.size, false)
        }
    }

    #[test]
    fn nobody_finds_it_without_its_name() {
        let here = Memory::new(100).unwrap();
        assert!(Memory::map(&here.name.to_string_lossy(), 100, true).is_err()); // nobody else can have made it before
        assert!(here.twin().is_ok());
        here.forget_name();
        assert!(here.twin().is_err());
    }
}

/// On Windows none of it has a name. The process gets its ends directly from the one who started it, and hears their
/// numbers first. It has nowhere to print from the beginning: some libraries of Windows look only then where that is.
#[cfg(windows)]
mod system {
    use super::{Board, Own, Started, Wire};
    use std::ffi::c_void;
    use std::fs::File;
    use std::io::{Error, ErrorKind, PipeReader, Result, Write};
    use std::os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};
    use std::process::{Child, ChildStdin, Command, Stdio};
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::System::Memory::*;
    use windows_sys::Win32::System::Threading::*;

    pub type Lines = PipeReader;

    /// What Windows made, or why it did not.
    fn made(handle: HANDLE) -> Result<OwnedHandle> {
        // SAFETY: nobody else has it.
        if handle.is_null() { Err(Error::last_os_error()) } else { Ok(unsafe { OwnedHandle::from_raw_handle(handle) }) }
    }

    pub struct Memory {
        pub place: *mut c_void,
        whole: OwnedHandle,
    }

    impl Memory {
        pub fn new(size: usize) -> Result<Self> {
            Memory::map(made(unsafe { CreateFileMappingW(INVALID_HANDLE_VALUE, null(), PAGE_READWRITE, 0, size as u32, null()) })?, size)
        }

        fn map(whole: OwnedHandle, size: usize) -> Result<Self> {
            // SAFETY: when it is smaller than that, it gives nothing.
            let place = unsafe { MapViewOfFile(whole.as_raw_handle(), FILE_MAP_WRITE, 0, 0, size) }.Value;
            if place.is_null() { Err(Error::last_os_error()) } else { Ok(Memory { place, whole }) }
        }
    }

    impl Drop for Memory {
        fn drop(&mut self) {
            unsafe { UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.place }) };
        }
    }

    /// An event, which is over as soon as somebody has heard it.
    pub struct Bell(OwnedHandle);

    impl Bell {
        /// Never waits, because the card's thread rings it.
        pub fn ring(&self) {
            unsafe { SetEvent(self.0.as_raw_handle()) };
        }
    }

    pub struct Ear(OwnedHandle);

    impl Ear {
        /// Waits until it rings. When whoever rang it is gone, only the end of the orders tells.
        pub fn hears(&mut self) -> bool {
            unsafe { WaitForSingleObject(self.0.as_raw_handle(), INFINITE) == WAIT_OBJECT_0 }
        }
    }

    /// Starts a process that has these ends, and one more for its lines, which comes first.
    fn with(command: &mut Command, ends: &[BorrowedHandle]) -> Result<(Child, ChildStdin, Lines)> {
        let (lines, own) = std::io::pipe()?;
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        let (mut orders, mut numbers) = (child.stdin.take().ok_or(ErrorKind::BrokenPipe)?, vec![]);
        for end in [&[own.as_handle()], ends].concat() {
            let mut number = null_mut();
            // SAFETY: the process gets one that is its own.
            if unsafe { DuplicateHandle(GetCurrentProcess(), end.as_raw_handle(), child.as_raw_handle(), &mut number, 0, 0, DUPLICATE_SAME_ACCESS) } == 0 {
                return Err(Error::last_os_error()); // it ends, because it gets no orders
            }
            numbers.push((number as usize).to_string());
        }
        writeln!(orders, "{}", numbers.join(" "))?;
        Ok((child, orders, lines))
    }

    /// The ends that this process got.
    fn own_ends() -> Option<impl Iterator<Item = OwnedHandle>> {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).ok()?;
        let numbers = line.split_whitespace().map(|number| number.parse().ok()).collect::<Option<Vec<usize>>>()?;
        // SAFETY: whoever started this process made them for it.
        Some(numbers.into_iter().map(|number| unsafe { OwnedHandle::from_raw_handle(number as HANDLE) }))
    }

    pub fn start(command: &mut Command) -> Result<Started> {
        let (wire, bell) = (Wire::new()?, made(unsafe { CreateEventW(null(), 0, 0, null()) })?);
        let (child, orders, lines) = with(command, &[bell.as_handle(), wire.0.whole.as_handle()])?;
        Ok(Started { child, orders, lines, wire, bell: Bell(bell) })
    }

    pub fn own() -> Option<Own> {
        let mut ends = own_ends()?;
        let (lines, ear) = (ends.next()?.into(), Ear(ends.next()?));
        Some(Own { lines, ear, wire: Wire(Memory::map(ends.next()?, size_of::<Board>()).ok()?) })
    }

    /// The same for one that has no sound to work on, and only says something.
    pub fn listen(command: &mut Command) -> Result<(Child, Lines)> {
        with(command, &[]).map(|(child, _, lines)| (child, lines))
    }

    pub fn own_line() -> Option<File> {
        own_ends()?.next().map(File::from)
    }

    #[cfg(test)]
    impl Memory {
        pub fn twin(&self) -> Result<Self> {
            Memory::map(self.whole.try_clone()?, size_of::<Board>())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_and_places_come_over_the_wire() {
        let here = Wire::new().unwrap();
        let there = Wire(here.0.twin().unwrap());
        let (mut sent, mut done, mut mark, mut taken) = (0u64, 0u64, 0u64, 0u64);
        let sound = |at: u64| at as f32 / 16777216.0;
        // Pieces of any length, far more than the ring holds, with a new place in the song for each of them.
        for round in 0..3000u64 {
            let frames = 1 + (round * 37 % 256) as usize;
            let mut block = [[0f32; 256]; 2];
            for index in 0..frames {
                (block[0][index], block[1][index]) = (sound(sent + index as u64), -sound(sent + index as u64));
            }
            here.give(sent, &mut block, frames, Some(Some(sent as i64 * 2)));
            sent += frames as u64;
            while done < there.sent() {
                let mut block = [[0f32; 100]; 2];
                let (frames, place) = there.get(done, there.sent(), &mut block, &mut mark);
                assert!(place.is_some_and(|place| (done as i64 * 2 - 256..=done as i64 * 2).contains(&place)), "{done} {place:?}");
                assert!((1..=100).contains(&frames) && block[0][0] == sound(done) && block[1][frames - 1] == -sound(done + frames as u64 - 1));
                block.iter_mut().flatten().for_each(|sample| *sample *= 2.0);
                there.put(done, &mut block, frames);
                done += frames as u64;
            }
            while taken < here.done() {
                let frames = (here.done() - taken).min(256) as usize;
                here.take(taken, &mut block, frames);
                assert!((0..frames).all(|index| block[0][index] == 2.0 * sound(taken + index as u64)));
                taken += frames as u64;
            }
        }
        assert_eq!((sent, taken), (done, done));
        there.spend(0.25);
        there.spend(0.125);
        there.set_works(3);
        assert_eq!((here.spent(), here.spent(), here.works()), (0.25, 0.0, 3));
    }

    #[test]
    fn a_jump_in_the_song_is_told_to_the_frame() {
        let here = Wire::new().unwrap();
        let there = Wire(here.0.twin().unwrap());
        let mut block = [[0f32; 256]; 2];
        here.give(0, &mut block, 100, Some(None)); // it stands still
        here.give(100, &mut block, 100, Some(Some(48000)));
        here.give(200, &mut block, 100, None); // and goes on
        here.give(300, &mut block, 50, Some(Some(-7)));
        let (mut done, mut mark, mut seen) = (0, 0, vec![]);
        while done < there.sent() {
            let mut block = [[0f32; 512]; 2];
            let (frames, place) = there.get(done, there.sent(), &mut block, &mut mark);
            seen.push((done, frames, place));
            done += frames as u64;
        }
        assert_eq!(seen, [(0, 100, None), (100, 200, Some(48000)), (300, 50, Some(-7))]);
    }
}
