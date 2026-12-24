//! What the engine and the process with the plug-ins of a track have in common: memory that both see, where the sound
//! goes there and back, and lines of text for everything else.

use crate::plug::Fit;
use serde::{Deserialize, Serialize};
use std::cell::UnsafeCell;
use std::ffi::CString;
use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, Ordering::*};

/// What the process is told. The first one is always Fit.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Say {
    Fit { wire: String, fit: Fit },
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
pub struct Wire {
    board: *mut Board,
    name: CString,
}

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
    /// new: nobody has it yet. Otherwise somebody else made it.
    pub fn open(name: &str, new: bool) -> std::io::Result<Self> {
        let (name, size) = (CString::new(name)?, size_of::<Board>());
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

    /// Both have it now, so nobody has to find it any more.
    pub fn forget_name(&self) {
        unsafe { libc::shm_unlink(self.name.as_ptr()) };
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

impl Drop for Wire {
    fn drop(&mut self) {
        self.forget_name();
        unsafe { libc::munmap(self.board as *mut libc::c_void, size_of::<Board>()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_and_places_come_over_the_wire() {
        let name = format!("/geeknet-{}", crate::disk::random(8));
        let (here, there) = (Wire::open(&name, true).unwrap(), Wire::open(&name, false).unwrap());
        assert!(Wire::open(&name, true).is_err()); // nobody else can have made it before
        here.forget_name();
        assert!(Wire::open(&name, false).is_err()); // and nobody finds it any more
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
        let name = format!("/geeknet-{}", crate::disk::random(8));
        let (here, there) = (Wire::open(&name, true).unwrap(), Wire::open(&name, false).unwrap());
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
