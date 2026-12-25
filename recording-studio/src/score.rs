//! A rhythm in notes: every part of a MIDI file, for a page that changes them, and a file again. What the page does not
//! know, such as controllers and the bending of a tone, goes along with its part.
//!
//! A KORG writes a whole style into one file and reads it back, when SHIFT is held while "Execute" is touched. Markers name
//! its parts: "v2cv1" is the first chord variation of the second variation, i is an intro, f a fill and e an ending. A
//! part with any other name has no place in a style. See docs/compatibility.md.

use std::io::{Cursor, Write};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::band::{Band, Play, SOUNDS, cents, strength};
use crate::dsp::BLOCK;
use crate::files::Sound;
use crate::instruments::Loaded;
use crate::smf::{self, Note, Track};
use crate::wav::Marks;

const PARTS: usize = 200;
const NOTES: usize = 100_000;
/// The longest part, in quarter notes, and the longest one that can be heard, in seconds.
const LONGEST: u32 = 4096;
const HEARD: f64 = 180.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Piece {
    pub name: String,
    pub meter: (u8, u8), // so many beats, of which there are so many in a whole note
    pub long: u32,
    pub notes: Vec<(u32, u8, u8, u8, u32)>, // where it begins, channel from 1 to 16, key, strength, how long
    pub rest: Vec<(u32, Vec<u8>)>,          // what else its channels are told, as in the file
    pub tempi: Vec<(u32, f32)>,             // where the tempo changes on the way, as in an ending that slows down
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Score {
    pub division: u16, // so many steps make a quarter note
    pub tempo: f32,    // quarter notes in a minute
    pub parts: Vec<Piece>,
}

/// The place of a part in a style, by its name: they stand in this order. A KORG may write more of them than its manual
/// names, and what it wrote it can also read.
pub fn place(name: &str) -> Option<(usize, u8, u8)> {
    match name.as_bytes() {
        [kind @ b'a'..=b'z', number @ b'1'..=b'9', b'c', b'v', chord @ b'1'..=b'9'] => Some((b"ivfbe".iter().position(|known| known == kind).unwrap_or(9), *number, *chord)),
        _ => None,
    }
}

impl Piece {
    fn valid(&self, division: u16) -> bool {
        let told = |bytes: &[u8]| match bytes {
            [0xC0..=0xDF, one] => *one < 128,
            [0xA0..=0xBF | 0xE0..=0xEF, one, two] => *one < 128 && *two < 128,
            _ => false,
        };
        self.name.chars().count() <= 40
            && !self.name.chars().any(char::is_control)
            && (1..=32).contains(&self.meter.0)
            && self.meter.1.is_power_of_two()
            && self.meter.1 <= 32
            && (1..=LONGEST * division as u32).contains(&self.long)
            && self.notes.iter().all(|(at, channel, key, strength, long)| *at < self.long && (1..=16).contains(channel) && *key < 128 && (1..=127).contains(strength) && (1..=1 << 24).contains(long))
            && self.rest.iter().all(|(at, bytes)| *at < self.long && told(bytes))
            && self.tempi.iter().all(|(at, tempo)| *at < self.long && (10.0..=500.0).contains(tempo))
    }

    /// The seconds from its beginning to a place in it.
    fn time(&self, division: u16, tempo: f32) -> impl Fn(u32) -> f64 {
        let step = |tempo: f32| 60.0 / tempo as f64 / division as f64;
        let mut turns = vec![(0, 0.0, step(tempo))];
        let mut tempi = self.tempi.clone();
        tempi.sort_by_key(|(at, _)| *at);
        for (at, tempo) in tempi {
            let (last, time, pace) = turns[turns.len() - 1];
            turns.push((at, time + (at - last) as f64 * pace, step(tempo)));
        }
        move |place| {
            let (at, time, pace) = turns[turns.partition_point(|(at, ..)| *at <= place) - 1];
            time + (place - at) as f64 * pace
        }
    }
}

impl Score {
    pub fn valid(&self) -> bool {
        (24..=15_360).contains(&self.division)
            && (10.0..=500.0).contains(&self.tempo)
            && (1..=PARTS).contains(&self.parts.len())
            && self.parts.iter().map(|part| part.notes.len() + part.rest.len() + part.tempi.len()).sum::<usize>() <= 2 * NOTES
            && self.parts.iter().map(|part| part.long as u64).sum::<u64>() < 1 << 28 // no more can stand between two notes of a file
            && self.parts.iter().all(|part| part.valid(self.division))
    }
}

// ---------------------------------------------------------------- from a file

/// What a channel is told before it plays: its bank and program, its level, its place, and how much of the effects.
fn about(bytes: &[u8]) -> Option<(u8, u8)> {
    match bytes {
        [status @ 0xC0..=0xCF, _] => Some((*status, 255)),
        [status @ 0xB0..=0xBF, which @ (0 | 32 | 7 | 10 | 91 | 93), _] => Some((*status, *which)),
        _ => None,
    }
}

pub fn open(data: &[u8]) -> Result<Score, &'static str> {
    let midi = smf::read(data)?;
    let Some(begins) = midi.notes.first().map(|note| note.at) else { return Err("no_notes") };
    // A KORG takes only small letters, and one name at each place.
    let clean = |name: &str| Some(name.to_lowercase()).filter(|small| place(small).is_some()).unwrap_or_else(|| name.chars().filter(|letter| !letter.is_control()).collect());
    let mut starts: Vec<(u32, String)> = vec![];
    for (at, name) in &midi.markers {
        let name = clean(name);
        match starts.last_mut() {
            Some((before, known)) if before == at => {
                if place(known).is_none() && place(&name).is_some() {
                    *known = name;
                }
            }
            _ => starts.push((*at, name)),
        }
    }
    if starts.first().is_none_or(|(at, _)| begins < *at) {
        starts.insert(0, (0, String::new()));
    }
    // A part has one metre. Where another file than a style changes it, the next part begins.
    let mut last = midi.meters.first().map(|(_, meter)| *meter);
    for (at, meter) in &midi.meters {
        if last.replace(*meter) != Some(*meter)
            && let Err(index @ 1..) = starts.binary_search_by_key(at, |(at, _)| *at)
            && place(&starts[index - 1].1).is_none()
        {
            starts.insert(index, (*at, String::new()));
        }
    }
    if starts.len() > PARTS || midi.notes.len() + midi.rest.len() > 2 * NOTES {
        return Err("too_long");
    }
    for index in 1..starts.len() {
        let name = starts[index].1.clone();
        if place(&name).is_some() && starts[..index].iter().any(|(_, other)| *other == name) {
            starts[index].1 = format!("{name} (2)"); // two at one place: the second one has to find another
        }
    }
    let mut first: Vec<((u8, u8), &Vec<u8>)> = vec![];
    for (_, bytes) in &midi.rest {
        if let Some(about) = about(bytes)
            && !first.iter().any(|(known, _)| *known == about)
        {
            first.push((about, bytes));
        }
    }
    let end = midi.notes.iter().map(|note| note.at.saturating_add(note.length)).max().unwrap_or(0).max(midi.end);
    let tempo = midi.tempo.unwrap_or(120.0).clamp(10.0, 500.0);
    let mut parts = vec![];
    for (index, (from, name)) in starts.iter().enumerate() {
        let meter = midi.meters.iter().rev().find(|(at, _)| at <= from).or(midi.meters.first()).map_or((4, 4), |(_, meter)| *meter);
        let bar = (midi.division * 4 * meter.0 as u32 / meter.1 as u32).max(1);
        let until = match starts.get(index + 1) {
            Some((next, _)) => *next,
            None => from + (end.max(from + 1) - from).div_ceil(bar) * bar,
        };
        let long = until - from;
        if long > LONGEST * midi.division {
            return Err("too_long");
        }
        let mut notes: Vec<_> = midi.notes.iter().filter(|note| (*from..until).contains(&note.at)).collect();
        notes.dedup_by_key(|note| (note.at, note.channel, note.key));
        let notes: Vec<_> = notes.iter().map(|note| (note.at - from, note.channel, note.key, note.strength, note.length.clamp(1, until - note.at))).collect();
        let mut rest: Vec<(u32, Vec<u8>)> = midi.rest.iter().filter(|(at, _)| (*from..until).contains(at)).map(|(at, bytes)| (at - from, bytes.clone())).collect();
        // A KORG wants the sound of every channel where the part begins. Other files name it once, at their beginning.
        for channel in 1..=16u8 {
            let Some(sounds) = notes.iter().find(|note| note.1 == channel).map(|note| note.0) else { continue };
            let there = |what: &(u8, u8)| rest.iter().any(|(at, bytes)| *at <= sounds && about(bytes).as_ref() == Some(what));
            if there(&(0xBF + channel, 255)) {
                continue;
            }
            let missing: Vec<_> = first.iter().filter(|((status, _), _)| status & 0x0F == channel - 1).filter(|(what, _)| !there(what)).map(|(_, bytes)| (0, (*bytes).clone())).collect();
            rest.splice(0..0, missing);
        }
        // Every part of a style begins with the tempo of the style. In another file it goes on as it was.
        let before = midi.tempi.iter().rev().find(|(at, _)| at < from).filter(|_| place(name).is_none()).map(|(_, tempo)| (0, *tempo));
        let mut tempi: Vec<(u32, f32)> = before.into_iter().chain(midi.tempi.iter().filter(|(at, _)| (*from..until).contains(at)).map(|(at, tempo)| (at - from, tempo.clamp(10.0, 500.0)))).collect();
        tempi.reverse(); // the last one at a place is the one that counts
        tempi.dedup_by_key(|(at, _)| *at);
        tempi.reverse();
        let mut now = tempo;
        tempi.retain(|(_, next)| (std::mem::replace(&mut now, *next) - next).abs() > 0.005);
        parts.push(Piece { name: name.clone(), meter, long, notes, rest, tempi });
    }
    let score = Score { division: midi.division as u16, tempo, parts };
    if score.valid() { Ok(score) } else { Err("not_midi") }
}

// ---------------------------------------------------------------- into a file

/// style: for a KORG. It begins every part with the tempo of the style, so the file does not say it again. And a note that
/// sounds beyond the last bar makes it add another one, so all of them end before it: by more than the step of its own
/// clock, of which a quarter note has 384.
fn file(score: &Score, parts: &[&Piece], style: bool) -> Vec<u8> {
    let gap = if style { (score.division as u32 / 96).max(1) } else { 0 };
    let mut track = Track::default();
    let (mut start, mut tempo) = (0, None);
    for part in parts {
        if !part.name.is_empty() {
            track.meta(start, 1, 0x06, part.name.as_bytes());
        }
        let mut tempi = part.tempi.clone();
        tempi.sort_by_key(|(at, _)| *at);
        if (start == 0 || !style) && tempi.first().is_none_or(|(at, _)| *at > 0) {
            tempi.insert(0, (0, score.tempo));
        }
        for (at, next) in tempi {
            if tempo.replace(next) != Some(next) || style {
                track.meta(start + at, 0, 0x51, &smf::tempo_bytes(next as f64));
            }
        }
        let (beats, whole) = part.meter;
        track.meta(start, 1, 0x58, &[beats, whole.trailing_zeros() as u8, 96 / whole, 8]);
        part.rest.iter().for_each(|(at, bytes)| track.add(start + at, 2, bytes));
        let mut notes = part.notes.clone();
        // Of two at one place the stronger one stays, and a key ends where it begins again.
        notes.sort_by_key(|(at, channel, key, strength, _)| (*channel, *key, *at, std::cmp::Reverse(*strength)));
        notes.dedup_by_key(|(at, channel, key, ..)| (*at, *channel, *key));
        for index in 0..notes.len() {
            let (at, channel, key, strength, long) = notes[index];
            let next = notes.get(index + 1).filter(|next| (next.1, next.2) == (channel, key)).map_or(part.long, |next| next.0);
            let over = at.saturating_add(long).min(next).min(part.long.saturating_sub(gap)).max(at + 1);
            track.note(Note { at: start + at, channel, key, strength, length: over - at });
        }
        start += part.long;
    }
    track.file(start, score.division)
}

/// All parts one after the other, for the library.
pub fn write(score: &Score) -> Vec<u8> {
    file(score, &score.parts.iter().collect::<Vec<_>>(), false)
}

/// The parts that have a place in a style, in its order, as a KORG reads them.
fn placed(score: &Score) -> Result<Vec<Piece>, &'static str> {
    let mut parts: Vec<Piece> = score.parts.iter().filter(|part| place(&part.name).is_some()).map(for_import).collect();
    parts.sort_by_key(|part| place(&part.name));
    if parts.is_empty() || parts.windows(2).any(|two| two[0].name == two[1].name) { Err("no_place") } else { Ok(parts) }
}

/// A KORG passes over the volume of a channel, but reads its expression: controller 11 gets what controller 7 says. And it
/// takes only the channels from 9 to 16.
fn for_import(part: &Piece) -> Piece {
    let mut part = part.clone();
    part.notes.retain(|note| note.1 >= 9);
    part.rest.retain(|(_, bytes)| bytes[0] & 0x0F >= 8);
    for channel in 8..16u8 {
        let is = |bytes: &[u8], which: u8| bytes[0] == 0xB0 | channel && bytes[1] == which;
        let Some(volume) = part.rest.iter().find(|(_, bytes)| is(bytes, 7)).map(|(_, bytes)| bytes[2] as u32) else { continue };
        part.rest.retain(|(_, bytes)| !is(bytes, 7));
        for (_, bytes) in part.rest.iter_mut().filter(|(_, bytes)| is(bytes, 11)) {
            bytes[2] = (bytes[2] as u32 * volume / 127) as u8;
        }
        if !part.rest.iter().any(|(at, bytes)| *at == 0 && is(bytes, 11)) {
            part.rest.insert(0, (0, vec![0xB0 | channel, 11, volume as u8]));
        }
    }
    part
}

/// For "Import SMF" with SHIFT.
pub fn for_korg(score: &Score) -> Result<Vec<u8>, &'static str> {
    Ok(file(score, &placed(score)?.iter().collect::<Vec<_>>(), true))
}

/// The same for models that take one part at a time: a ZIP with a file for each, in one folder. A silent part is left out.
pub fn in_parts(score: &Score, folder: &str) -> Result<Vec<u8>, &'static str> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for part in placed(score)?.iter().filter(|part| !part.notes.is_empty()) {
        zip.start_file(format!("{folder}/{}.mid", part.name), crate::formats::options()).map_err(|_| "internal")?;
        zip.write_all(&file(score, &[part], true)).map_err(|_| "internal")?;
    }
    Ok(zip.finish().map_err(|_| "internal")?.into_inner())
}

// ---------------------------------------------------------------- listening

/// The sound of the studio that is nearest to a program of General MIDI.
fn nearest(program: u8) -> usize {
    let name = match program {
        8..=15 | 46 | 107 | 108 => "kanun",
        16..=20 => "organ",
        21..=23 => "accordion",
        24..=31 => "guitar",
        32..=39 => "bass",
        40..=43 | 110 => "violin",
        44..=55 | 88..=103 => "strings",
        56..=63 | 80..=87 => "lead",
        64..=71 | 111 => "clarinet",
        72..=79 | 109 => "ney",
        104 => "saz",
        105 => "bouzouki",
        106 => "oud",
        _ => "piano",
    };
    SOUNDS.iter().position(|sound| *sound == name).unwrap_or(0)
}

/// The stroke of the studio, in the order of `DRUMS`, that is nearest to a drum of General MIDI.
fn stroke(key: u8) -> usize {
    match key {
        41 | 43 | 45 | 61 | 64 | 66 => 0,
        38 | 40 | 50 | 60 | 76 => 1,
        47 | 63 | 65 => 3,
        46 | 49 | 51..=57 | 59 => 4,
        42 | 44 | 69 | 70 | 82 => 5,
        35 | 36 => 6,
        39 => 7,
        _ => 2,
    }
}

const DRUM: u8 = 10;
const PERCUSSION: u8 = 11;

enum Does {
    Set(usize),
    Ends(u8),
    Told(usize),
    Begins(usize),
}

/// How the keys of the studio are set, from a place on.
#[derive(Clone)]
pub struct Set {
    pub at: u32,
    pub sound: usize,
    pub own: Option<Arc<Loaded>>,
    pub tuning: [f32; 12],
    pub volume: f32, // how loud, where 1 is as it comes
}

/// Somebody who plays one channel of a part with the sounds of the studio that are nearest to what the file asks for, or
/// all of them on the studio's own keys, when it is known how these were set.
struct Player<'a> {
    part: &'a Piece,
    sets: &'a [Set],
    events: std::iter::Peekable<std::vec::IntoIter<(usize, u8, Does)>>,
    now: usize,
    band: Band,
    drums: bool,
    sound: usize,
    volume: u8,
    expression: u8,
    level: f32,
}

impl<'a> Player<'a> {
    /// channels: a bit for each that it plays. place: the frame of a step. round: after so many frames everything comes
    /// once more. Nobody, when there is nothing to play.
    fn new(part: &'a Piece, sets: &'a [Set], channels: u16, rate: u32, place: &dyn Fn(u32) -> usize, round: Option<usize>) -> Option<Self> {
        let mine = |channel: u8| channels >> (channel - 1) & 1 == 1;
        let mut notes: Vec<_> = part.notes.iter().enumerate().filter(|(_, note)| mine(note.1)).collect();
        let first = notes.first()?.1.1;
        notes.sort_by_key(|(_, (at, channel, key, ..))| (*channel, *key, *at));
        // What ends comes before what begins at the same place, and what a channel is told is in between.
        let mut events: Vec<(usize, u8, Does)> = vec![];
        for again in [Some(0), round].into_iter().flatten() {
            let place = |at: u32| again + place(at);
            for (number, (index, (at, channel, key, _, long))) in notes.iter().enumerate() {
                // The same key again takes over from the one before.
                let next = notes.get(number + 1).filter(|(_, next)| (next.1, next.2) == (*channel, *key)).map_or(part.long, |(_, next)| next.0);
                let (begins, ends) = (place(*at), place(at.saturating_add(*long).min(next).max(at + 1).min(part.long)));
                if begins < ends {
                    events.push((begins, 3, Does::Begins(*index)));
                    events.push((ends, 1, Does::Ends(*key)));
                }
            }
            events.extend(part.rest.iter().enumerate().filter(|(_, (_, bytes))| mine((bytes[0] & 0x0F) + 1)).map(|(index, (at, _))| (place(*at), 2, Does::Told(index))));
            events.extend(sets.iter().enumerate().map(|(index, set)| (place(set.at), 0, Does::Set(index))));
        }
        events.sort_by_key(|(at, order, _)| (*at, *order));
        let drums = sets.is_empty() && (first == DRUM || first == PERCUSSION);
        let mut player = Player { part, sets, events: events.into_iter().peekable(), now: 0, band: Band::new(rate), drums, sound: 0, volume: 100, expression: 127, level: 1.0 };
        player.choose(if first == 9 { 33 } else { 48 });
        Some(player)
    }

    fn choose(&mut self, program: u8) {
        self.sound = nearest(program);
        self.band.obey(Play::Sound(self.sound));
    }

    fn does(&mut self, does: Does) {
        let keys = !self.sets.is_empty();
        match does {
            Does::Set(index) => {
                let Set { sound, own, tuning, volume, .. } = self.sets[index].clone();
                for play in [Play::Sound(sound), Play::Own(own), Play::Tuning(tuning)] {
                    self.band.obey(play);
                }
                self.level = volume;
            }
            Does::Ends(key) => drop(self.band.obey(Play::Off(key))),
            Does::Told(index) => match self.part.rest[index].1[..] {
                [0xB0..=0xBF, 64, value] => drop(self.band.obey(Play::Pedal(value >= 64))),
                [0xE0..=0xEF, low, high] => drop(self.band.obey(Play::Bend(cents(low, high)))),
                _ if keys => {} // how they sound and how loud they are is known
                [0xC0..=0xCF, program] => self.choose(program),
                [0xB0..=0xBF, 7, value] => self.volume = value,
                [0xB0..=0xBF, 11, value] => self.expression = value,
                _ => {}
            },
            Does::Begins(index) => {
                let (_, _, key, hard, _) = self.part.notes[index];
                let loud = hard as f32 / 127.0 * (self.volume as f32 / 100.0) * (self.expression as f32 / 127.0);
                if keys {
                    self.band.obey(Play::On(key, strength(hard)));
                } else if loud < 0.01 {
                } else if self.drums {
                    self.band.hit(stroke(key), loud);
                } else {
                    self.band.obey(Play::On(key, loud * if SOUNDS[self.sound] == "bass" { 0.8 } else { 0.4 }));
                }
            }
        }
    }

    /// Adds what comes next to both sides.
    fn run(&mut self, left: &mut [f32], right: &mut [f32]) {
        let mut done = 0;
        while done < left.len() {
            while let Some((_, _, does)) = self.events.next_if(|(at, ..)| *at <= self.now) {
                self.does(does);
            }
            let count = (left.len() - done).min(BLOCK).min(self.events.peek().map_or(BLOCK, |(at, ..)| at - self.now));
            let (mut keys, mut music) = ([[0f32; BLOCK]; 2], [[0f32; BLOCK]; 2]);
            let ([a, b], [c, d]) = (&mut keys, &mut music);
            self.band.run([&mut a[..count], &mut b[..count]], [&mut c[..count], &mut d[..count]], None);
            for (side, sums) in [&mut *left, &mut *right].into_iter().enumerate() {
                for (index, sum) in sums[done..done + count].iter_mut().enumerate() {
                    *sum += keys[side][index] * self.level + music[side][index]; // the drums are on the side of the band
                }
            }
            (done, self.now) = (done + count, self.now + count);
        }
    }
}

/// Everybody who is needed for a part. silent: a bit for every channel that is not heard.
fn players<'a>(part: &'a Piece, sets: &'a [Set], silent: u16, rate: u32, place: &dyn Fn(u32) -> usize, round: Option<usize>) -> Vec<Player<'a>> {
    let heard: Vec<u16> = if sets.is_empty() { (0..16).map(|channel| 1 << channel & !silent).collect() } else { vec![!silent] };
    heard.into_iter().filter_map(|channels| Player::new(part, sets, channels, rate, place, round)).collect()
}

/// How a part sounds with the sounds of the studio. It is played twice, so that what rings over its end is heard when it
/// begins again: the second time is what goes round. silent: a bit for every channel that is not heard.
pub fn hear(part: &Piece, division: u16, tempo: f32, sets: &[Set], silent: u16, rate: u32) -> Result<(Sound, Marks), &'static str> {
    let time = part.time(division, tempo);
    let frame = |at: u32| (time(at) * rate as f64).round() as usize;
    let round = frame(part.long);
    if round as f64 > HEARD * rate as f64 {
        return Err("part_long");
    }
    let mut sides = [vec![0f32; 2 * round], vec![0f32; 2 * round]];
    for mut player in players(part, sets, silent, rate, &frame, Some(round)) {
        let [left, right] = &mut sides;
        player.run(left, right);
    }
    let most = sides.iter().flatten().fold(0f32, |most, sample| most.max(sample.abs()));
    if most > 0.95 {
        sides.iter_mut().flatten().for_each(|sample| *sample *= 0.95 / most);
    }
    Ok((Sound { rate, sides: sides.into() }, Marks { pitch: None, around: Some((round as u64, 2 * round as u64)) }))
}

/// Plays a part once, as long as it is asked for, a little at a time. place: the frame of a step.
pub fn play(part: &Piece, sets: &[Set], rate: u32, place: &dyn Fn(u32) -> usize, frames: usize, into: &mut dyn FnMut(&[f32], &[f32]) -> std::io::Result<()>) -> std::io::Result<()> {
    let mut players = players(part, sets, 0, rate, place, None);
    for from in (0..frames).step_by(BLOCK) {
        let (mut left, mut right, count) = ([0f32; BLOCK], [0f32; BLOCK], BLOCK.min(frames - from));
        players.iter_mut().for_each(|player| player.run(&mut left[..count], &mut right[..count]));
        into(&left[..count], &right[..count])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::band::styles;

    /// What a KORG writes, as its manual tells it: the metre, the bank, the program and controller 11 where every part begins.
    fn korg() -> Vec<u8> {
        let mut track = Track::default();
        track.meta(0, 0, 0x51, &smf::tempo_bytes(96.0));
        let mut start = 0;
        for (number, (name, meter, bars)) in [("i1cv1", [4, 2, 24, 8], 1), ("v1cv1", [4, 2, 24, 8], 2), ("v1cv2", [4, 2, 24, 8], 2), ("f1cv1", [2, 2, 24, 8], 1), ("e1cv1", [6, 3, 12, 8], 2)].into_iter().enumerate() {
            track.meta(start, 1, 0x06, name.as_bytes());
            track.meta(start, 1, 0x58, &meter);
            let bar = 384 * 4 * meter[0] as u32 >> meter[1];
            for channel in [8u8, 9, 11] {
                for bytes in [vec![0xB0 | channel, 0, 121], vec![0xB0 | channel, 32, number as u8], vec![0xC0 | channel, 30 + number as u8], vec![0xB0 | channel, 11, 100]] {
                    track.add(start, 2, &bytes);
                }
            }
            for step in 0..bars * 4 {
                let at = start + step * bar / 4;
                track.note(Note { at, channel: 10, key: 36 + step as u8 % 3, strength: 90 + step as u8, length: 40 });
                track.note(Note { at: at + 7, channel: 9, key: 36, strength: 100, length: bar / 4 - 7 });
            }
            // A chord that is bent, and grows while it sounds.
            [60, 64, 67].iter().for_each(|key| track.note(Note { at: start, channel: 12, key: *key, strength: 80, length: bar * bars }));
            track.add(start + 50, 2, &[0xEB, 0, 70]);
            track.add(start + 90, 2, &[0xBB, 11, 127]);
            start += bar * bars;
        }
        track.file(start, 384)
    }

    #[test]
    fn an_ending_slows_down_and_the_next_part_does_not() {
        let mut score = open(&korg()).unwrap();
        assert!(score.parts.iter().all(|part| part.tempi.is_empty()));
        // The ending comes first here, so that something follows it.
        score.parts.rotate_right(1);
        score.parts[0].tempi = vec![(384, 80.0), (1536, 48.0)];
        for (data, count) in [(write(&score), 4), (for_korg(&score).unwrap(), 3)] {
            let midi = smf::read(&data).unwrap();
            assert_eq!(midi.tempi.len(), count, "the tempo of the style, two others, and for other programs the first one again");
            let mut back = open(&data).unwrap();
            assert_eq!(back.tempo, 96.0);
            back.parts.retain(|part| !part.tempi.is_empty());
            assert_eq!(back.parts.iter().map(|part| (part.name.as_str(), &part.tempi)).collect::<Vec<_>>(), [("e1cv1", &score.parts[0].tempi)]);
        }
        // A quarter note with 96, three with 80, and two with 48.
        let (sound, marks) = hear(&score.parts[0], score.division, score.tempo, &[], 0, 8000).unwrap();
        assert_eq!((marks.around, sound.frames()), (Some((43_000, 86_000)), 86_000));
        score.parts[0].tempi[1].1 = f32::NAN;
        assert!(!score.valid());
        // In a song that is no style, a tempo and a metre hold until there is another one.
        let mut track = Track::default();
        for (at, tempo) in [(0, 120.0), (1920, 100.0), (4800, 60.0)] {
            track.meta(at, 0, 0x51, &smf::tempo_bytes(tempo));
        }
        for (at, meter) in [(0, [4, 2, 24, 8]), (1920, [4, 2, 24, 8]), (3840, [3, 2, 24, 8])] {
            track.meta(at, 0, 0x58, &meter);
        }
        track.meta(1920, 0, 0x06, b"Verse");
        (0..12).for_each(|step| track.note(Note { at: step * 480, channel: 4, key: 60, strength: 90, length: 400 }));
        let song = open(&track.file(5760, 480)).unwrap();
        let said: Vec<_> = song.parts.iter().map(|part| (part.name.as_str(), part.meter, part.long, part.tempi.clone())).collect();
        assert_eq!(said, [("", (4, 4), 1920, vec![]), ("Verse", (4, 4), 1920, vec![(0, 100.0)]), ("", (3, 4), 2880, vec![(0, 100.0), (960, 60.0)])]);
        // Where a part has no name nothing marks it, but its metre does.
        let mut again = open(&write(&song)).unwrap();
        assert_eq!(again, song);
        again.parts[2].long = LONGEST * 480 + 1;
        assert!(!again.valid());
    }

    #[test]
    fn a_style_of_a_korg_comes_apart_and_together_again() {
        let score = open(&korg()).unwrap();
        assert_eq!((score.division, score.tempo.round()), (384, 96.0));
        let said: Vec<_> = score.parts.iter().map(|part| (part.name.as_str(), part.meter, part.long / 384, part.notes.len(), part.rest.len())).collect();
        assert_eq!(said, [("i1cv1", (4, 4), 4, 11, 14), ("v1cv1", (4, 4), 8, 19, 14), ("v1cv2", (4, 4), 8, 19, 14), ("f1cv1", (2, 4), 2, 11, 14), ("e1cv1", (6, 8), 6, 19, 14)]);
        assert_eq!(open(&write(&score)).unwrap(), score);
        // A KORG would add a bar when a note sounds until the end of the last one.
        let mut shorter = score.clone();
        for part in &mut shorter.parts {
            part.notes.iter_mut().for_each(|(at, _, _, _, long)| *long = (*long).min(part.long - 4 - *at));
        }
        assert_ne!(shorter, score);
        assert_eq!(for_korg(&score).unwrap(), write(&shorter));
        // Every part keeps its own sounds, wherever it goes.
        let mut turned = score.clone();
        turned.parts.reverse();
        assert_eq!(for_korg(&turned).unwrap(), write(&shorter));
        turned.parts[0].name = "v3cv1".into();
        turned.parts[1].name = "a good one".into();
        let back = open(&for_korg(&turned).unwrap()).unwrap();
        assert_eq!(back.parts.iter().map(|part| part.name.as_str()).collect::<Vec<_>>(), ["i1cv1", "v1cv1", "v1cv2", "v3cv1"]);
        assert_eq!((&back.parts[3].notes, &back.parts[3].rest, back.parts[3].meter), (&shorter.parts[4].notes, &score.parts[4].rest, (6, 8)));
        turned.parts[2].name = "v3cv1".into();
        assert_eq!(for_korg(&turned), Err("no_place"), "two at one place");
        // One at a time, for the older models.
        let mut zip = zip::ZipArchive::new(Cursor::new(in_parts(&score, "Dabke").unwrap())).unwrap();
        assert_eq!(zip.len(), 5);
        let mut data = vec![];
        std::io::copy(&mut zip.by_name("Dabke/v1cv2.mid").unwrap(), &mut data).unwrap();
        assert_eq!(open(&data).unwrap().parts, [shorter.parts[2].clone()]);
    }

    #[test]
    fn a_korg_hears_the_levels_that_other_programs_write() {
        let part = |rest| Piece { name: "v1cv1".into(), meter: (4, 4), long: 1920, notes: vec![(0, 9, 36, 100, 100), (0, 3, 60, 100, 100), (1919, 12, 60, 100, 100)], rest, tempi: vec![] };
        let score = |rest| Score { division: 480, tempo: 120.0, parts: vec![part(rest)] };
        let rest = vec![(0, vec![0xB8, 7, 64]), (0, vec![0xBB, 7, 100]), (0, vec![0xBB, 11, 127]), (0, vec![0xB2, 7, 1]), (480, vec![0xB8, 7, 1]), (960, vec![0xBB, 11, 64]), (960, vec![0xEB, 0, 70])];
        let back = open(&for_korg(&score(rest)).unwrap()).unwrap().parts.remove(0);
        assert_eq!(back.rest, [(0, vec![0xB8, 11, 64]), (0, vec![0xBB, 11, 100]), (960, vec![0xBB, 11, 50]), (960, vec![0xEB, 0, 70])]);
        assert_eq!((back.long, back.notes), (1920, vec![(0, 9, 36, 100, 100), (1919, 12, 60, 100, 1)]), "without the third channel");
    }

    #[test]
    fn a_file_of_any_other_program_comes_apart_as_well() {
        let file = |markers: &[(u32, &str)]| {
            let mut track = Track::default();
            track.add(0, 2, &[0xB0, 0, 5]);
            track.add(0, 2, &[0xC0, 40]);
            track.add(0, 2, &[0xB0, 7, 90]);
            track.add(1000, 2, &[0xB0, 7, 10]); // it fades, which the next part knows nothing of
            for at in [0, 480, 1920, 2400, 3840] {
                track.note(Note { at, channel: 1, key: 60, strength: 90, length: 400 });
            }
            markers.iter().for_each(|(at, name)| track.meta(*at, 1, 0x06, name.as_bytes()));
            track.file(3900, 480)
        };
        let alone = open(&file(&[])).unwrap();
        assert_eq!((alone.parts.len(), alone.parts[0].name.as_str(), alone.parts[0].meter, alone.parts[0].long), (1, "", (4, 4), 3 * 1920), "whole bars");
        assert_eq!(alone.parts[0].notes[..2], [(0, 1, 60, 90, 400), (480, 1, 60, 90, 400)]);
        // A key ends where it begins again, and of two at one place the stronger one stays.
        let mut twice = alone.clone();
        twice.parts[0].notes = vec![(480, 1, 60, 50, 100), (480, 1, 60, 90, 9999), (0, 1, 60, 90, 700)];
        assert_eq!(open(&write(&twice)).unwrap().parts[0].notes, [(0, 1, 60, 90, 480), (480, 1, 60, 90, 5280)]);
        assert_eq!(for_korg(&alone), Err("no_place"));
        let named = open(&file(&[(0, "V1CV1"), (1920, "Chorus"), (1920, "v2cv1"), (3840, "v1cv1")])).unwrap();
        assert_eq!(named.parts.iter().map(|part| part.name.as_str()).collect::<Vec<_>>(), ["v1cv1", "v2cv1", "v1cv1 (2)"]);
        let told = [(0, vec![0xB0, 0, 5]), (0, vec![0xC0, 40]), (0, vec![0xB0, 7, 90])];
        assert!(named.parts.iter().all(|part| part.rest[..3] == told));
        assert_eq!(open(&write(&named)).unwrap(), named);
        // Before the first marker something plays already.
        assert_eq!(open(&file(&[(1920, "v1cv1")])).unwrap().parts.iter().map(|part| part.name.as_str()).collect::<Vec<_>>(), ["", "v1cv1"]);
        assert_eq!(open(b"MThd"), Err("not_midi"));
        assert_eq!(open(&Track::default().file(480, 480)), Err("no_notes"));
    }

    #[test]
    fn what_a_page_may_not_send_is_refused() {
        let good = open(&korg()).unwrap();
        assert!(good.valid());
        let bad = |change: &dyn Fn(&mut Score)| {
            let mut score = good.clone();
            change(&mut score);
            assert!(!score.valid());
        };
        bad(&|score| score.division = 0);
        bad(&|score| score.tempo = f32::NAN);
        bad(&|score| score.parts.clear());
        bad(&|score| score.parts = vec![score.parts[0].clone(); PARTS + 1]);
        bad(&|score| score.parts[0].name = "a\nb".into());
        bad(&|score| score.parts[0].name = "x".repeat(41));
        bad(&|score| score.parts[0].meter = (4, 3));
        bad(&|score| score.parts[0].meter = (4, 0));
        bad(&|score| score.parts[0].meter = (0, 4));
        bad(&|score| score.parts[0].long = 0);
        bad(&|score| score.parts[0].long = u32::MAX);
        bad(&|score| score.parts[0].notes[0].0 = score.parts[0].long);
        bad(&|score| score.parts[0].notes[0].1 = 0);
        bad(&|score| score.parts[0].notes[0].1 = 17);
        bad(&|score| score.parts[0].notes[0].2 = 128);
        bad(&|score| score.parts[0].notes[0].3 = 0);
        bad(&|score| score.parts[0].notes[0].4 = u32::MAX);
        for bytes in [vec![], vec![0xB0], vec![0xB0, 1], vec![0xB0, 128, 1], vec![0x90, 1, 1], vec![0xFF, 0x2F, 0], vec![0xC0, 1, 1], vec![1, 1, 1]] {
            bad(&|score| score.parts[0].rest[0].1 = bytes.clone());
        }
        // The longest and the wildest that may come is still written without a fault.
        let mut wild = good.clone();
        wild.division = 15_360;
        let part = |number, long| Piece { name: format!("part {number}"), meter: (32, 32), long, notes: vec![(long - 1, 16, 127, 127, 1 << 24); 3], rest: vec![], tempi: vec![(0, 10.0)] };
        wild.parts = (0..4).map(|number| part(number, LONGEST * 15_360)).chain((4..PARTS).map(|number| part(number, 1))).collect();
        assert!(wild.valid() && open(&write(&wild)).unwrap().parts.len() == PARTS);
        wild.parts[4].long = LONGEST * 15_360;
        assert!(!wild.valid());
    }

    #[test]
    fn the_rhythms_of_the_studio_open_and_come_back() {
        for style in styles() {
            let file = smf::from_style(&style);
            let score = open(&file).unwrap();
            assert!(score.parts.iter().map(|part| part.name.as_str()).eq(["i1cv1", "v1cv1", "v2cv1", "v3cv1", "v4cv1", "f1cv1", "f2cv1", "e1cv1"]), "{}", style.id);
            assert_eq!(smf::to_style(&for_korg(&score).unwrap(), "x"), smf::to_style(&file, "x"), "{}", style.id);
        }
    }

    #[test]
    fn a_part_is_heard_in_time_and_goes_round() {
        let rate = 48_000;
        let drum = |at| (at, 10u8, 36u8, 120u8, 20u32);
        let part = |notes| Piece { name: String::new(), meter: (4, 4), long: 1920, notes, rest: vec![(0, vec![0xC8, 33]), (0, vec![0xB9, 7, 100])], tempi: vec![] };
        let begins = |sound: &[f32], from: usize| from + sound[from..].iter().position(|sample| sample.abs() > 0.02).unwrap();
        // At 120 a quarter note is half a second.
        let (sound, marks) = hear(&part(vec![drum(480), drum(1440)]), 480, 120.0, &[], 0, rate).unwrap();
        assert_eq!((sound.sides[0].len(), marks.around), (192_000, Some((96_000, 192_000))));
        for (from, place) in [(0, 24_000), (60_000, 72_000), (100_000, 120_000)] {
            assert!((begins(&sound.sides[0], from) as i64 - place).abs() < 60, "{place}");
        }
        // What rings over the end is heard when it begins again, and only then.
        let (sound, _) = hear(&part(vec![(1800, 9, 40, 120, 120)]), 480, 120.0, &[], 0, rate).unwrap();
        let loud = |from: usize| sound.sides[0][from..from + 400].iter().fold(0f32, |most, sample| most.max(sample.abs()));
        assert!(loud(100) == 0.0 && loud(96_100) > 0.001, "{} {}", loud(100), loud(96_100));
        // A channel can be left out, and another tempo is another length.
        let (sound, _) = hear(&part(vec![drum(0)]), 480, 60.0, &[], 1 << 9, rate).unwrap();
        assert!(sound.sides[0].len() == 384_000 && sound.sides.iter().flatten().all(|sample| *sample == 0.0));
        assert!(hear(&Piece { long: 480 * 1000, ..part(vec![drum(0)]) }, 480, 60.0, &[], 0, rate).is_err());
        // Many at once are not too loud.
        let (sound, _) = hear(&part((0..60).map(|key| (0, 12, 30 + key, 127, 960)).chain((0..40).map(|key| (0, 10, 30 + key, 127, 960))).collect()), 480, 120.0, &[], 0, rate).unwrap();
        let most = sound.sides.iter().flatten().fold(0f32, |most, sample| most.max(sample.abs()));
        assert!((0.5..=0.96).contains(&most), "{most}");
    }
}
