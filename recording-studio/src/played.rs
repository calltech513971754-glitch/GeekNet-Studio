//! What was played while it was recorded, as notes: on the keys of the studio, or on a KORG whose sound came in through the
//! card. They lie beside the recording as a MIDI file, which other programs open too, and every note stands where it is
//! heard in the recording.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::band::SOUNDS;
use crate::disk;
use crate::score::{Piece, Score};
use crate::smf::{self, Note, Track};

/// The steps of a quarter note. One of them is about half a thousandth of a second.
const DIVISION: u16 = 960;
/// So much is written down of a recording, and not more. The last quarter of it is only for notes.
const MOST: usize = 200_000;
/// How what only this program reads begins in such a file.
const MARK: &[u8] = b"\x7DGeekNet";

/// How the keys of the studio were set.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Voice {
    pub sound: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own: Option<String>, // the number of an instrument of one's own, which was heard instead of the sound
    pub tuning: [f32; 12], // cents for each of the twelve keys that sound, after they were moved up or down
    pub volume: f32,       // decibels
}

impl Voice {
    fn valid(&self) -> bool {
        self.own.as_ref().is_none_or(|own| own.len() <= 40) && self.tuning.iter().all(|cents| (-100.0..=100.0).contains(cents)) && (-60.0..=6.0).contains(&self.volume)
    }

    /// The place of its sound in the list. One that a newer version has is heard as the first one.
    pub fn place(&self) -> usize {
        SOUNDS.iter().position(|sound| *sound == self.sound).unwrap_or(0)
    }
}

#[derive(Clone)]
pub enum Said {
    Message(Vec<u8>), // as MIDI has it
    Voice(Voice),     // the keys are set like this from here on
}

/// Where the notes of a recording are.
pub fn beside(recording: &Path) -> PathBuf {
    recording.with_extension("mid")
}

// ---------------------------------------------------------------- writing

/// The notes of one recording, on their way to the disk.
pub struct Paper {
    path: PathBuf,
    rate: u32,
    quarter: u32, // how long a quarter note is, in millionths of a second
    beats: u8,
    said: Vec<(u64, Said)>,
    held: Vec<(u8, u8)>, // status and key of the notes that have no end yet
    pedals: u16,         // the channels whose pedal is down
    notes: bool,         // somebody played something
    written: usize,      // so much of it is on the disk
}

impl Paper {
    /// recording: the file with the sound.
    pub fn new(recording: &Path, rate: u32, tempo: f64, beats: u32) -> Self {
        Paper { path: beside(recording), rate, quarter: (60e6 / tempo.clamp(10.0, 500.0)).round() as u32, beats: beats.clamp(1, 16) as u8, said: vec![], held: vec![], pedals: 0, notes: false, written: 0 }
    }

    /// frame: of the recording. What comes later is never written down before what was there.
    pub fn add(&mut self, frame: u64, said: Said) {
        let frame = frame.max(self.said.last().map_or(0, |(last, _)| *last));
        let Said::Message(bytes) = &said else { return self.said.push((frame, said)) };
        let (status, one, two) = (bytes[0], bytes.get(1).copied().unwrap_or(0), bytes.get(2).copied().unwrap_or(0));
        let (channel, room) = (status & 0x0F, MOST.saturating_sub(self.said.len()));
        match status & 0xF0 {
            0x90 if two > 0 => {
                if room == 0 {
                    return;
                }
                if !self.held.contains(&(status, one)) {
                    self.held.push((status, one));
                }
                self.notes = true;
            }
            0x80 | 0x90 => {
                // A key that was pressed before the recording began ends in it, but it did not begin in it.
                let Some(place) = self.held.iter().position(|held| *held == (0x90 | channel, one)) else { return };
                self.held.swap_remove(place);
            }
            // Everything ends at once. Another program may not know that, so it is written for every key.
            0xB0 if one == 120 || one >= 123 => {
                let (ends, held) = std::mem::take(&mut self.held).into_iter().partition(|(status, _)| status & 0x0F == channel);
                self.held = held;
                self.said.extend(Vec::from_iter(ends).into_iter().map(|(_, key): (u8, u8)| (frame, Said::Message(vec![0x80 | channel, key, 64]))));
                if self.pedals >> channel & 1 == 1 {
                    self.pedals &= !(1 << channel);
                    self.said.push((frame, Said::Message(vec![0xB0 | channel, 64, 0])));
                }
                return;
            }
            0xB0 if one == 64 => self.pedals = self.pedals & !(1 << channel) | ((two >= 64) as u16) << channel,
            0xF0 => return,
            _ if room < MOST / 4 => return,
            _ => {}
        }
        self.said.push((frame, said));
    }

    /// Brings the file up to date while the recording goes on. now: how long it is.
    pub fn settle(&mut self, now: u64) -> std::io::Result<()> {
        if self.said.len() > self.written { self.finish(now) } else { Ok(()) }
    }

    /// Without a single note there is no file.
    pub fn finish(&mut self, now: u64) -> std::io::Result<()> {
        if self.notes {
            disk::write(&self.path, &self.file(now))?;
            self.written = self.said.len();
        }
        Ok(())
    }

    /// Whether it is so long that it should not be written as often as others.
    pub fn long(&self) -> bool {
        self.said.len() > 10_000
    }

    fn file(&self, now: u64) -> Vec<u8> {
        let step = |frame: u64| (frame as f64 * 1e6 / self.rate as f64 / self.quarter as f64 * DIVISION as f64).round() as u32;
        let mut track = Track::default();
        track.meta(0, 0, 0x51, &self.quarter.to_be_bytes()[1..]);
        track.meta(0, 1, 0x58, &[self.beats, 2, 24, 8]);
        let mut open: BTreeMap<(u8, u8), (u32, u8)> = BTreeMap::new();
        for (frame, said) in &self.said {
            let at = step(*frame);
            let bytes = match said {
                Said::Message(bytes) => bytes,
                Said::Voice(voice) => {
                    track.meta(at, 2, 0x7F, &[MARK, &serde_json::to_vec(voice).unwrap_or_default()].concat());
                    // For other programs, the sound of General MIDI that is nearest.
                    track.add(at, 2, &[0xC0, smf::program(voice.place())]);
                    continue;
                }
            };
            let begins = bytes[0] & 0xF0 == 0x90 && bytes[2] > 0;
            if !begins && !matches!(bytes[0] & 0xF0, 0x80 | 0x90) {
                track.add(at, 2, bytes);
                continue;
            }
            let key = (bytes[0] & 0x0F, bytes[1]);
            let before = if begins { open.insert(key, (at, bytes[2])) } else { open.remove(&key) };
            // Of two that begin at one place the later one stays.
            if let Some((from, strength)) = before && !(begins && from == at) {
                track.note(Note { at: from, channel: key.0 + 1, key: key.1, strength, length: at - from });
            }
        }
        let end = step(now);
        for ((channel, key), (from, strength)) in open {
            track.note(Note { at: from, channel: channel + 1, key, strength, length: end.saturating_sub(from) });
        }
        track.file(end, DIVISION)
    }
}

// ---------------------------------------------------------------- reading

/// What was played in a recording. All places are frames of its file.
#[derive(Debug, Default)]
pub struct Played {
    notes: Vec<(i64, u8, u8, u8, i64)>, // where it begins, channel, key, strength, where it ends
    rest: Vec<(i64, Vec<u8>)>,
    voices: Vec<(i64, Voice)>,
}

pub fn read(data: &[u8], rate: u32) -> Result<Played, &'static str> {
    let midi = smf::read(data)?;
    let quarter = (60e6 / midi.tempo.unwrap_or(120.0) as f64).round();
    let frame = |at: u32| (at as f64 / midi.division as f64 * quarter / 1e6 * rate as f64).round() as i64;
    let voice = |(at, own): &(u32, Vec<u8>)| serde_json::from_slice(own.strip_prefix(MARK)?).ok().filter(Voice::valid).map(|voice| (frame(*at), voice));
    let voices: Vec<_> = midi.own.iter().filter_map(voice).collect();
    // The programs beside them are only for others.
    let known = |at: u32, bytes: &[u8]| bytes[0] == 0xC0 && voices.iter().any(|(place, _)| *place == frame(at));
    Ok(Played {
        notes: midi.notes.iter().map(|note| (frame(note.at), note.channel, note.key, note.strength, frame(note.at.saturating_add(note.length)))).collect(),
        rest: midi.rest.iter().filter(|(at, bytes)| !known(*at, bytes)).map(|(at, bytes)| (frame(*at), bytes.clone())).collect(),
        voices,
    })
}

/// A take on the bars of its song, from the one in which it begins to the one in which it ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bars {
    pub first: i64, // the song begins with bar 0
    pub count: i64,
    pub begin: i64, // the frame of the song with which the take begins
    from: i64,      // and that of its file
    length: i64,
    beats: u32,
    step: f64, // in frames
}

impl Bars {
    pub fn new(begin: i64, from: i64, length: i64, rate: u32, tempo: f64, beats: u32) -> Self {
        let step = rate as f64 * 60.0 / tempo / DIVISION as f64;
        let bar = step * (DIVISION as u32 * beats) as f64;
        // What begins less than a step before a bar line begins with it.
        let first = ((begin as f64 + step) / bar).floor() as i64;
        let last = (((begin + length) as f64 - step) / bar).ceil() as i64;
        Bars { first, count: (last - first).max(1), begin, from, length, beats, step }
    }

    fn long(&self) -> i64 {
        self.count * self.beats as i64 * DIVISION as i64
    }

    fn start(&self) -> i64 {
        self.first * self.beats as i64 * DIVISION as i64
    }

    /// The step at which a frame of the file is heard.
    fn step(&self, frame: i64) -> u32 {
        (((self.begin + frame - self.from) as f64 / self.step).round() as i64 - self.start()).clamp(0, self.long()) as u32
    }

    /// And the frame of the take that is heard at a step. What was before its beginning is at its beginning.
    pub fn frame(&self, step: u32) -> usize {
        (((self.start() + step as i64) as f64 * self.step).round() as i64 - self.begin).clamp(0, self.length) as usize
    }
}

impl Played {
    /// The notes of a take, for the page that changes them.
    pub fn score(&self, bars: &Bars, rate: u32, tempo: f64) -> Score {
        let (from, end) = (bars.from, bars.from + bars.length);
        let long = bars.long().clamp(1, u32::MAX as i64) as u32;
        let mut notes = vec![];
        for (at, channel, key, strength, stops) in &self.notes {
            // One that began just before the loop did, and is still held in it, belongs to it too.
            let begins = *at >= from || stops - from >= rate as i64 / 10;
            if begins && *at < end {
                let (start, stop) = (bars.step((*at).max(from)).min(long - 1), bars.step((*stops).min(end)));
                notes.push((start, *channel, *key, *strength, stop.saturating_sub(start).max(1)));
            }
        }
        notes.sort_by_key(|(at, channel, key, ..)| (*at, *channel, *key));
        // What the channels were told before counts from the beginning on.
        let mut before: BTreeMap<(u8, u8), &Vec<u8>> = BTreeMap::new();
        for (_, bytes) in self.rest.iter().take_while(|(at, _)| *at <= from) {
            before.insert((bytes[0], if bytes[0] & 0xF0 == 0xB0 { bytes[1] } else { 0 }), bytes);
        }
        let then = self.rest.iter().filter(|(at, _)| *at > from && *at < end).map(|(at, bytes)| (bars.step(*at).min(long - 1), bytes.clone()));
        let rest = before.into_values().map(|bytes| (0, bytes.clone())).chain(then).collect();
        Score { division: DIVISION, tempo: tempo as f32, parts: vec![Piece { name: String::new(), meter: (bars.beats as u8, 4), long, notes, rest, tempi: vec![] }] }
    }

    /// How the keys were set in a take, and from which step on.
    pub fn voices(&self, bars: &Bars) -> Vec<(u32, Voice)> {
        let place = self.voices.iter().rposition(|(at, _)| *at <= bars.from).unwrap_or(0);
        let end = bars.from + bars.length;
        self.voices.iter().skip(place).filter(|(at, _)| *at < end).enumerate().map(|(index, (at, voice))| (if index == 0 { 0 } else { bars.step(*at) }, voice.clone())).collect()
    }
}

/// Writes the notes of a page beside the sound that was made of them.
pub fn keep(recording: &Path, part: &Piece, bars: &Bars, voices: &[(u32, Voice)], rate: u32, tempo: f64) -> std::io::Result<()> {
    let mut said: Vec<(usize, u8, Said)> = vec![];
    said.extend(voices.iter().map(|(at, voice)| (bars.frame(*at), 0, Said::Voice(voice.clone()))));
    said.extend(part.rest.iter().map(|(at, bytes)| (bars.frame(*at), 2, Said::Message(bytes.clone()))));
    for (at, channel, key, hard, long) in &part.notes {
        let (start, stop) = (bars.frame(*at), bars.frame(at.saturating_add(*long).min(part.long)));
        if start < stop {
            said.push((start, 3, Said::Message(vec![0x8F + channel, *key, *hard])));
            said.push((stop, 1, Said::Message(vec![0x7F + channel, *key, 64])));
        }
    }
    said.sort_by_key(|(at, order, _)| (*at, *order));
    let mut paper = Paper::new(recording, rate, tempo, bars.beats);
    said.into_iter().for_each(|(at, _, said)| paper.add(at as u64, said));
    paper.finish(bars.length as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(bytes: &[u8]) -> Said {
        Said::Message(bytes.to_vec())
    }

    fn voice(sound: &str) -> Voice {
        Voice { sound: sound.into(), own: None, tuning: std::array::from_fn(|key| key as f32 * -4.5), volume: -3.0 }
    }

    /// At 125 a step is 24 frames of 48000.
    fn paper(name: &str) -> Paper {
        let folder = std::env::temp_dir().join(format!("played-{}", disk::random(6)));
        std::fs::create_dir_all(&folder).unwrap();
        Paper::new(&folder.join(name), 48_000, 125.0, 4)
    }

    fn back(paper: &Paper) -> Played {
        let played = read(&std::fs::read(&paper.path).unwrap(), 48_000).unwrap();
        std::fs::remove_dir_all(paper.path.parent().unwrap()).unwrap();
        played
    }

    #[test]
    fn what_was_played_is_found_again_at_its_frames() {
        let mut paper = paper("take.wav");
        paper.add(0, Said::Voice(voice("oud")));
        paper.add(240, message(&[0x80, 50, 64])); // held since before the recording
        paper.settle(4800).unwrap();
        assert!(!paper.path.exists(), "nobody played a note yet");
        paper.add(4800, message(&[0x90, 60, 100]));
        paper.add(4800, message(&[0xB0, 64, 127]));
        paper.add(7200, message(&[0x93, 60, 90])); // a KORG has sixteen channels
        paper.settle(9600).unwrap();
        paper.add(9600, message(&[0x90, 60, 0]));
        paper.add(9600, Said::Voice(voice("a sound of tomorrow")));
        paper.add(9624, message(&[0x90, 60, 80]));
        paper.add(9630, message(&[0x90, 60, 81])); // too soon to be another one
        paper.add(9000, message(&[0xE0, 0, 65])); // never before what was there
        paper.add(9700, message(&[0xF8]));
        paper.add(12_000, message(&[0xB0, 123, 0]));
        paper.add(13_000, message(&[0x80, 60, 64])); // it has ended already
        paper.settle(48_000).unwrap();
        let played = back(&paper);
        assert_eq!(played.notes, [(4800, 1, 60, 100, 9600), (7200, 4, 60, 90, 48_000), (9624, 1, 60, 81, 12_000)]);
        assert_eq!(played.rest, [(4800, vec![0xB0, 64, 127]), (9624, vec![0xE0, 0, 65]), (12_000, vec![0xB0, 64, 0])]);
        assert_eq!(played.voices.iter().map(|(at, voice)| (*at, voice.place())).collect::<Vec<_>>(), [(0, 0), (9600, 0)]);
        assert_eq!((&played.voices[0].1, played.voices[1].1.sound.as_str()), (&voice("oud"), "a sound of tomorrow"));
    }

    #[test]
    fn a_take_stands_on_the_bars_of_its_song() {
        let mut paper = paper("take.wav");
        // A bar has 92160 frames. The recording begins one bar and a beat before the song, and is looped over the second bar.
        paper.add(0, Said::Voice(voice("oud")));
        paper.add(100, message(&[0xB0, 7, 90]));
        paper.add(200, message(&[0xB0, 7, 80]));
        paper.add(23_040, message(&[0x90, 40, 100])); // in the count
        paper.add(46_080, message(&[0x80, 40, 64]));
        paper.add(50_000, Said::Voice(voice("ney")));
        paper.add(206_000, message(&[0x90, 62, 90])); // a moment before the second round
        paper.add(207_000, message(&[0x90, 64, 90])); // the same, but it goes on
        paper.add(207_700, message(&[0x80, 62, 64]));
        paper.add(230_400, message(&[0x80, 64, 64]));
        paper.add(253_440, Said::Voice(voice("saz")));
        paper.add(253_440, message(&[0x90, 65, 90]));
        paper.settle(299_520).unwrap();
        let played = back(&paper);
        let first = Bars::new(-115_200, 0, 207_360, 48_000, 125.0, 4);
        assert_eq!((first.first, first.count), (-2, 3));
        let score = first_part(&played, &first);
        assert_eq!(score.notes, [(3840, 1, 40, 100, 960), (11_463, 1, 62, 90, 57), (11_505, 1, 64, 90, 15)]);
        assert_eq!(score.rest, [(2884, vec![0xB0, 7, 90]), (2888, vec![0xB0, 7, 80])]);
        assert_eq!(played.voices(&first).iter().map(|(at, voice)| (*at, voice.sound.as_str())).collect::<Vec<_>>(), [(0, "oud"), (4963, "ney")]);
        // The second round: what was told before counts from its beginning on.
        let second = Bars::new(92_160, 207_360, 92_160, 48_000, 125.0, 4);
        assert_eq!((second.first, second.count), (1, 1));
        let score = first_part(&played, &second);
        assert_eq!((score.long, score.meter), (3840, (4, 4)));
        assert_eq!(score.notes, [(0, 1, 64, 90, 960), (1920, 1, 65, 90, 1920)]);
        assert_eq!(score.rest, [(0, vec![0xB0, 7, 80])]);
        assert_eq!(played.voices(&second).iter().map(|(at, voice)| (*at, voice.sound.as_str())).collect::<Vec<_>>(), [(0, "ney"), (1920, "saz")]);
        assert_eq!([0, 960, 3840, 9999].map(|step| second.frame(step)), [0, 23_040, 92_160, 92_160]);
        assert_eq!([0, 2880, 3840].map(|step| first.frame(step)), [0, 0, 23_040]);
    }

    fn first_part(played: &Played, bars: &Bars) -> Piece {
        let mut score = played.score(bars, 48_000, 125.0);
        assert!(score.valid());
        score.parts.remove(0)
    }

    #[test]
    fn notes_that_a_page_changed_are_kept_beside_their_sound() {
        let folder = std::env::temp_dir().join(format!("played-{}", disk::random(6)));
        std::fs::create_dir_all(&folder).unwrap();
        // At a tempo whose bars are no whole frames.
        for tempo in [93.0, 77.7] {
            let bars = Bars::new((48_000.0f64 * 60.0 / tempo * 4.0 * 7.0).round() as i64, 0, 900_000, 48_000, tempo, 4);
            assert_eq!(bars.first, 7);
            let part = Piece { name: String::new(), meter: (4, 4), long: bars.long() as u32, notes: vec![(0, 1, 60, 100, 480), (480, 1, 60, 90, 960), (1000, 1, 64, 80, 1), (1440, 2, 60, 70, 99_999)], rest: vec![(480, vec![0xB0, 64, 127])], tempi: vec![] };
            let voices = vec![(0, voice("oud")), (1440, voice("kanun"))];
            keep(&folder.join("take.wav"), &part, &bars, &voices, 48_000, tempo).unwrap();
            let played = read(&std::fs::read(folder.join("take.mid")).unwrap(), 48_000).unwrap();
            let again = played.score(&bars, 48_000, tempo).parts.remove(0);
            assert_eq!((&again.notes[..3], &again.rest), (&part.notes[..3], &part.rest));
            assert_eq!((again.notes[3].0, bars.frame(again.notes[3].0 + again.notes[3].4)), (1440, 900_000));
            assert_eq!(played.voices(&bars), voices);
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_wheel_that_never_rests_leaves_room_for_the_notes() {
        let mut paper = paper("take.wav");
        (0..MOST as u64).for_each(|frame| paper.add(frame, message(&[0xE0, 0, 64])));
        assert_eq!(paper.said.len(), MOST * 3 / 4 + 1);
        for frame in 0..MOST as u64 {
            paper.add(frame, message(&[0x90, 60, 100]));
            paper.add(frame, message(&[0x80, 60, 64]));
        }
        assert!(paper.long() && (MOST..=MOST + 1).contains(&paper.said.len()) && paper.held.is_empty());
        std::fs::remove_dir_all(paper.path.parent().unwrap()).unwrap();
    }
}
