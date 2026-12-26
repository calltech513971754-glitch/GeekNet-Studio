//! Standard MIDI files: rhythms that go to a KORG through its own "Import SMF", and back.
//!
//! What a KORG Pa expects of such a file is in its manual (Pa4X, "Importing Standard MIDI Files"; the same in
//! the manuals of the other models, see docs/compatibility.md): format 0, bass on channel 9, drums on 10,
//! percussion on 11, accompaniment on 12 to 16, and a marker such as "v1cv1" where each part of the style begins.
//! At that place there has to be a time signature, and the sound of every channel. Some models take one part at a
//! time and know nothing of markers: for them every part is a file of its own.

use std::io::{Cursor, Write};

use crate::band::{Part, SOUNDS, Style, layers};

const DIVISION: u32 = 480;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Note {
    pub at: u32,
    pub channel: u8, // 1 to 16
    pub key: u8,
    pub strength: u8,
    pub length: u32,
}

#[derive(Debug, Default)]
pub struct Midi {
    pub division: u32,
    pub notes: Vec<Note>,
    pub markers: Vec<(u32, String)>,
    pub tempo: Option<f32>,
    pub meter: Option<(u8, u8)>, // so many beats, of which there are so many in a whole note
    pub sounds: [Option<u8>; 16], // the first program of every channel
    pub meters: Vec<(u32, (u8, u8))>, // all of them, with their places
    pub tempi: Vec<(u32, f32)>,
    pub rest: Vec<(u32, Vec<u8>)>, // what channels are told besides notes, as it is in the file
    pub own: Vec<(u32, Vec<u8>)>, // and what only the program understands that wrote it
    pub end: u32,
}

// ---------------------------------------------------------------- reading

struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (first, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(first)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }

    fn number(&mut self, bytes: usize) -> Option<u32> {
        Some(self.take(bytes)?.iter().fold(0, |number, byte| number << 8 | *byte as u32))
    }

    /// A number in as many bytes as it needs, four at most.
    fn varying(&mut self) -> Option<u32> {
        let mut number = 0;
        for _ in 0..4 {
            let byte = self.byte()?;
            number = number << 7 | (byte & 0x7F) as u32;
            if byte < 0x80 {
                return Some(number);
            }
        }
        None
    }
}

pub fn read(data: &[u8]) -> Result<Midi, &'static str> {
    parse(data).ok_or("not_midi")
}

fn parse(data: &[u8]) -> Option<Midi> {
    let mut data = Bytes(data);
    if data.take(4)? != b"MThd" {
        return None;
    }
    let size = data.number(4)? as usize;
    let mut head = Bytes(data.take(size)?);
    let (format, _, division) = (head.number(2)?, head.number(2)?, head.number(2)?);
    if format > 1 || division == 0 || division & 0x8000 != 0 {
        return None;
    }
    let mut midi = Midi { division, ..Midi::default() };
    while let Some(kind) = data.take(4) {
        let size = data.number(4)? as usize;
        // Files that were cut off are read as far as they go.
        let part = data.take(size.min(data.0.len()))?;
        if kind == b"MTrk" {
            track(Bytes(part), &mut midi)?;
        }
    }
    midi.notes.sort_by_key(|note| (note.at, note.channel, note.key));
    midi.markers.sort_by_key(|(at, _)| *at);
    midi.meters.sort_by_key(|(at, _)| *at);
    midi.tempi.sort_by_key(|(at, _)| *at);
    midi.rest.sort_by_key(|(at, _)| *at);
    midi.own.sort_by_key(|(at, _)| *at);
    Some(midi)
}

/// So much is read of a file, and not more: a style of a KORG has far less.
const MOST: usize = 200_000;

fn track(mut data: Bytes, midi: &mut Midi) -> Option<()> {
    let (mut now, mut status) = (0u32, 0u8);
    let mut open: Vec<(u8, u8, u32, u8)> = vec![];
    while !data.0.is_empty() {
        now = now.checked_add(data.varying()?)?;
        midi.end = midi.end.max(now);
        if data.0.first()? & 0x80 != 0 {
            status = data.byte()?;
        }
        match status {
            0x80..=0xEF => {
                let channel = (status & 0x0F) + 1;
                let one = data.byte()? & 0x7F;
                let two = if matches!(status & 0xF0, 0xC0 | 0xD0) { 0 } else { data.byte()? & 0x7F };
                if status & 0xF0 == 0xC0 {
                    midi.sounds[channel as usize - 1].get_or_insert(one);
                }
                let starts = status & 0xF0 == 0x90 && two > 0;
                if starts || matches!(status & 0xF0, 0x80 | 0x90) {
                    if let Some(place) = open.iter().position(|(of, key, _, _)| (*of, *key) == (channel, one)) {
                        let (channel, key, at, strength) = open.swap_remove(place);
                        midi.notes.push(Note { at, channel, key, strength, length: now - at });
                    }
                    if starts {
                        open.push((channel, one, now, two));
                    }
                } else {
                    midi.rest.push((now, if matches!(status & 0xF0, 0xC0 | 0xD0) { vec![status, one] } else { vec![status, one, two] }));
                }
                if midi.notes.len() > MOST || midi.rest.len() > MOST {
                    return None;
                }
            }
            0xFF => {
                let kind = data.byte()?;
                let size = data.varying()? as usize;
                let text = data.take(size)?;
                match (kind, text) {
                    (0x06, text) if midi.markers.len() < 1000 => midi.markers.push((now, String::from_utf8_lossy(text).trim().chars().take(40).collect())),
                    (0x51, [a, b, c]) if midi.tempi.len() < 10_000 => {
                        let tempo = 60e6 / u32::from_be_bytes([0, *a, *b, *c]).max(1) as f32;
                        midi.tempi.push((now, tempo));
                        midi.tempo.get_or_insert(tempo);
                    }
                    (0x58, [beats, power, ..]) if *power < 6 && midi.meters.len() < 1000 => {
                        midi.meters.push((now, (*beats, 1 << power)));
                        midi.meter.get_or_insert((*beats, 1 << power));
                    }
                    (0x7F, own) if midi.own.len() < 10_000 => midi.own.push((now, own.to_vec())),
                    (0x2F, _) => return Some(()),
                    _ => {}
                }
                status = 0;
            }
            0xF0 | 0xF7 => {
                let size = data.varying()? as usize;
                data.take(size)?;
                status = 0;
            }
            _ => return None,
        }
    }
    Some(())
}

// ---------------------------------------------------------------- writing

#[derive(Default)]
pub struct Track(Vec<(u32, u8, Vec<u8>)>); // when, what comes first at the same time, and the message

impl Track {
    pub fn add(&mut self, at: u32, first: u8, bytes: &[u8]) {
        self.0.push((at, first, bytes.to_vec()));
    }

    pub fn meta(&mut self, at: u32, first: u8, kind: u8, data: &[u8]) {
        let mut bytes = vec![0xFF, kind];
        varying(data.len() as u32, &mut bytes);
        bytes.extend(data);
        self.0.push((at, first, bytes));
    }

    pub fn note(&mut self, note: Note) {
        self.add(note.at, 3, &[0x90 | (note.channel - 1), note.key, note.strength]);
        self.add(note.at + note.length.max(1), 0, &[0x80 | (note.channel - 1), note.key, 64]);
    }

    /// The whole file, with one track. division: how many of its steps a quarter note has.
    pub fn file(mut self, end: u32, division: u16) -> Vec<u8> {
        self.0.sort_by_key(|(at, first, _)| (*at, *first));
        let (mut body, mut now) = (vec![], 0);
        for (at, _, bytes) in &self.0 {
            varying(at - now, &mut body);
            body.extend(bytes);
            now = *at;
        }
        varying(end.saturating_sub(now), &mut body);
        body.extend([0xFF, 0x2F, 0]);
        let mut file = b"MThd\0\0\0\x06\0\0\0\x01".to_vec();
        file.extend(division.to_be_bytes());
        file.extend(b"MTrk");
        file.extend((body.len() as u32).to_be_bytes());
        file.extend(body);
        file
    }
}

fn varying(number: u32, into: &mut Vec<u8>) {
    for shift in [21, 14, 7] {
        if number >> shift > 0 {
            into.push((number >> shift & 0x7F) as u8 | 0x80);
        }
    }
    into.push((number & 0x7F) as u8);
}

pub fn tempo_bytes(tempo: f64) -> [u8; 3] {
    let bytes = ((60e6 / tempo.clamp(10.0, 500.0)).round() as u32).to_be_bytes();
    [bytes[1], bytes[2], bytes[3]]
}

// ---------------------------------------------------------------- a rhythm, for a KORG

/// The parts of a style, with the names that a KORG has for them.
const PARTS: [(&str, Part); 8] = [
    ("i1cv1", Part::Intro),
    ("v1cv1", Part::One),
    ("v2cv1", Part::Two),
    ("v3cv1", Part::Three),
    ("v4cv1", Part::Four),
    ("f1cv1", Part::Fill),
    ("f2cv1", Part::Break),
    ("e1cv1", Part::Ending),
];

/// General MIDI has no darbuka. These are the nearest: with an Arabic kit on the instrument, the sounds are
/// chosen again there.
const HANDS: [(u8, u8, u8); 6] = [(b'D', 64, 112), (b'T', 60, 104), (b'k', 62, 62), (b'S', 63, 110), (b'x', 54, 90), (b'o', 70, 70)];
const FEET: [(u8, u8); 2] = [(b'x', 110), (b'o', 70)];

/// The sound of General MIDI that is nearest to each of the studio's sounds.
pub fn program(sound: usize) -> u8 {
    match SOUNDS[sound] {
        "accordion" => 21,
        "strings" => 48,
        "organ" => 16,
        "piano" => 0,
        "violin" => 40,
        "clarinet" => 71,
        "ney" => 73,
        "lead" => 81,
        "saz" | "bouzouki" => 25,
        "bass" => 33,
        _ => 24,
    }
}

/// A style as a file for "Import SMF".
pub fn from_style(style: &Style) -> Vec<u8> {
    write(style, &PARTS)
}

/// The same with every part in a file of its own, all in one folder of a ZIP. A part in which nothing plays is left out.
pub fn in_parts(style: &Style, folder: &str) -> zip::result::ZipResult<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for part in PARTS {
        let file = write(style, &[part]);
        if read(&file).is_ok_and(|midi| !midi.notes.is_empty()) {
            zip.start_file(format!("{folder}/{}.mid", part.0), crate::formats::options())?;
            zip.write_all(&file)?;
        }
    }
    Ok(zip.finish()?.into_inner())
}

/// These parts of a style, one after the other. The bass and the chords are written in C major.
fn write(style: &Style, parts: &[(&str, Part)]) -> Vec<u8> {
    // A beat of nine or ten is an eighth, so the bar is written as nine or ten eighths.
    let eighths = style.steps == 2 && style.beats > 4;
    let (step, count) = (if eighths { DIVISION / 4 } else { DIVISION / style.steps as u32 }, style.beats as u32 * style.steps as u32);
    let bar = step * count;
    let mut track = Track::default();
    track.meta(0, 0, 0x51, &tempo_bytes(style.tempo as f64 / if eighths { 2.0 } else { 1.0 }));
    for (number, (name, part)) in parts.iter().enumerate() {
        let start = bar * number as u32;
        track.meta(start, 1, 0x06, name.as_bytes());
        let meter = if eighths { [style.beats, 3, 12, 8] } else { [style.beats, 2, 24, 8] };
        track.meta(start, 1, 0x58, &meter);
        for (channel, bank, program) in [(9u8, 121, program(13)), (10, 120, 0), (11, 120, 0), (12, 121, program(style.comp)), (13, 121, 48)] {
            let channel = channel - 1;
            track.add(start, 2, &[0xB0 | channel, 0, bank]);
            track.add(start, 2, &[0xB0 | channel, 32, 0]);
            track.add(start, 2, &[0xC0 | channel, program]);
            track.add(start, 2, &[0xB0 | channel, 11, 127]);
        }
        let layers = layers(*part, style.pad);
        let last = *part == Part::Ending;
        let row = |rows: &[String; 2], which: Option<usize>| which.map(|which| rows[which].clone()).unwrap_or_default();
        let drum = match layers.drum {
            Some(2) => style.fill.clone(),
            which => row(&style.drum, which),
        };
        let note = |at: usize, channel: u8, key: u8, strength: u8, long: u32| Note { at: start + at as u32 * step, channel, key, strength, length: (long * step * 9 / 10).max(1) };
        let until = |row: &str, at: usize| 1 + row.bytes().skip(at + 1).take_while(|letter| *letter == b'.').count() as u32;
        for text in [drum, row(&style.riq, layers.riq)] {
            for (at, letter) in text.bytes().enumerate().take(if last { 1 } else { usize::MAX }) {
                if let Some((_, key, strength)) = HANDS.iter().find(|(known, _, _)| *known == letter) {
                    track.note(note(at, 11, *key, *strength, 1));
                }
            }
        }
        for (text, key) in [(row(&style.kick, layers.kick), 36), (row(&style.clap, layers.clap), 39)] {
            for (at, letter) in text.bytes().enumerate().take(if last { 1 } else { usize::MAX }) {
                if let Some((_, strength)) = FEET.iter().find(|(known, _)| *known == letter) {
                    track.note(note(at, 10, key, *strength, 1));
                }
            }
        }
        let bass = row(&style.bass, layers.bass);
        for (at, letter) in bass.bytes().enumerate().take(if last { 1 } else { usize::MAX }) {
            let key = match letter {
                b'1' => 36,
                b'5' => 43,
                b'8' => 48,
                _ => continue,
            };
            track.note(note(at, 9, key, 100, until(&bass, at)));
        }
        let chord = row(&style.chord, layers.chord);
        for (at, letter) in chord.bytes().enumerate().take(if last { 1 } else { usize::MAX }) {
            let long = match letter {
                b'X' => until(&chord, at),
                b'x' => 1,
                _ => continue,
            };
            if style.broken {
                track.note(note(at, 12, [60, 64, 67, 64][at / 2 % 4], 88, long));
            } else {
                [60, 64, 67].iter().for_each(|key| track.note(note(at, 12, *key, 84, long)));
            }
        }
        if layers.pad {
            [72, 76, 79].iter().for_each(|key| track.note(note(0, 13, *key, 60, count)));
        }
    }
    track.file(bar * parts.len() as u32, DIVISION as u16)
}

/// A rhythm from a file: one with the markers of a KORG, or any other, of which the first bars are taken.
pub fn to_style(data: &[u8], name: &str) -> Result<Style, &'static str> {
    let midi = read(data)?;
    let (beats, whole) = midi.meter.unwrap_or((4, 4));
    // In a file, a beat of nine eighths is an eighth.
    let beat = midi.division * 4 / whole as u32;
    let steps: u32 = if beats as u32 * 4 <= crate::band::LONGEST as u32 { 4 } else { 2 };
    let count = beats as usize * steps as usize;
    if !(4..=crate::band::LONGEST).contains(&count) || beat < steps || midi.notes.is_empty() {
        return Err("not_a_rhythm");
    }
    let step = beat as f64 / steps as f64;
    let marked = |names: &[&str]| names.iter().find_map(|name| midi.markers.iter().find(|(_, text)| text.eq_ignore_ascii_case(name))).map(|(at, _)| *at);
    let bar = beat * beats as u32;
    let first = midi.notes.iter().map(|note| note.at / bar * bar).min().unwrap_or(0);
    let calm = marked(&["v1cv1", "v1cv2"]).unwrap_or(first);
    let second = marked(&["v2cv1"]);
    let busy = marked(&["v4cv1", "v3cv1", "v2cv1"]).unwrap_or(calm + bar);
    let fill = marked(&["f1cv1"]).unwrap_or(busy);
    let row = |start: u32, letter: &dyn Fn(&Note) -> Option<u8>| -> String {
        let mut row = vec![b'.'; count];
        for note in midi.notes.iter().filter(|note| note.at + (step / 2.0) as u32 >= start && note.at + (step / 2.0) as u32 <= start + bar) {
            let at = ((note.at as f64 - start as f64) / step).round() as usize;
            if at < count && let Some(letter) = letter(note) {
                // The stronger letter stays where two are at the same place.
                let rank = |letter: u8| b".okx5T8S1XD".iter().position(|other| *other == letter).unwrap_or(0);
                if rank(letter) > rank(row[at]) {
                    row[at] = letter;
                }
            }
        }
        String::from_utf8(row).unwrap_or_default()
    };
    let drums = |note: &Note| note.channel == 10 || note.channel == 11;
    let hands = |note: &Note| {
        drums(note).then_some(())?;
        Some(match note.key {
            61 | 64 | 41 | 43 | 45 => b'D',
            60 | 38 | 40 | 50 | 76 => b'T',
            62 | 37 | 48 | 77 => b'k',
            63 | 47 => b'S',
            _ => return None,
        })
    };
    let riq = |note: &Note| {
        drums(note).then_some(())?;
        Some(match note.key {
            54 | 46 | 49 | 51 => b'x',
            70 | 69 | 82 | 42 | 44 => b'o',
            _ => return None,
        })
    };
    let one = |keys: [u8; 2]| move |note: &Note| (drums(note) && keys.contains(&note.key)).then_some(if note.strength >= 90 { b'x' } else { b'o' });
    let bass = |note: &Note| {
        (note.channel == 9).then_some(())?;
        Some(match note.key % 12 {
            7 | 6 | 8 => b'5',
            0 if note.key >= 48 => b'8',
            _ => b'1',
        })
    };
    let chord = |note: &Note| (note.channel == 12).then_some(if note.length as f64 > step * 1.5 { b'X' } else { b'x' });
    let silent = |row: &String| row.bytes().all(|letter| letter == b'.');
    let two = |letter: &dyn Fn(&Note) -> Option<u8>| {
        let mut rows = [row(calm, letter), row(busy, letter)];
        // What this studio writes brings some instruments in with the second variation.
        if let Some(second) = second.filter(|_| silent(&rows[0])) {
            rows[0] = row(second, letter);
        }
        rows.map(|row| if silent(&row) { String::new() } else { row })
    };
    let plays = |start: u32, channel: u8| midi.notes.iter().filter(move |note| note.channel == channel && (start..start + bar).contains(&note.at));
    let chords: Vec<&Note> = plays(busy, 12).collect();
    let style = Style {
        id: String::new(),
        name: name.chars().filter(|letter| !letter.is_control()).take(60).collect(),
        beats,
        steps: steps as u8,
        tempo: (midi.tempo.unwrap_or(100.0) * whole as f32 * 25.0).round().clamp(3000.0, 30000.0) / 100.0,
        comp: midi.sounds[11].and_then(|sound| (0..SOUNDS.len()).find(|index| program(*index) == sound)).unwrap_or(7),
        pad: plays(marked(&["v3cv1"]).unwrap_or(busy), 13).next().is_some(),
        broken: chords.windows(2).all(|two| two[0].at != two[1].at) && chords.windows(2).any(|two| two[0].key != two[1].key),
        drum: two(&hands),
        fill: row(fill, &hands),
        riq: two(&riq),
        kick: two(&one([35, 36])),
        clap: two(&one([39, 39])),
        bass: two(&bass),
        chord: two(&chord),
    };
    let percussion = [&style.drum, &style.riq, &style.kick, &style.clap].into_iter().flatten().any(|row| !row.is_empty());
    if style.valid() && percussion { Ok(style) } else { Err("not_a_rhythm") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::band::styles;

    #[test]
    fn a_rhythm_goes_to_a_file_and_comes_back() {
        for style in styles() {
            let file = from_style(&style);
            let midi = read(&file).unwrap();
            assert_eq!(midi.markers.iter().map(|(_, name)| name.as_str()).collect::<Vec<_>>(), PARTS.map(|(name, _)| name), "{}", style.id);
            assert!(midi.notes.iter().all(|note| (9..=13).contains(&note.channel)));
            let back = to_style(&file, "x").unwrap();
            // General MIDI has fewer sounds, and what no part plays is not in the file.
            assert_eq!(program(back.comp), program(style.comp), "{}", style.id);
            let drum = if style.drum[0].is_empty() { [style.drum[1].clone(), style.drum[1].clone()] } else { style.drum.clone() };
            assert_eq!(back, Style { id: String::new(), name: "x".into(), comp: back.comp, drum, ..style });
        }
    }

    #[test]
    fn every_part_can_be_a_file_of_its_own() {
        for style in styles() {
            let whole = read(&from_style(&style)).unwrap();
            let mut zip = zip::ZipArchive::new(Cursor::new(in_parts(&style, "Maqsum").unwrap())).unwrap();
            let bar = whole.markers[1].0;
            for (number, (name, _)) in PARTS.iter().enumerate() {
                let start = bar * number as u32;
                let there: Vec<Note> = whole.notes.iter().filter(|note| (start..start + bar).contains(&note.at)).map(|note| Note { at: note.at - start, ..*note }).collect();
                if there.is_empty() {
                    assert!(name.starts_with('f') && zip.by_name(&format!("Maqsum/{name}.mid")).is_err(), "{} {name}", style.id);
                    continue;
                }
                let mut data = Vec::new();
                std::io::copy(&mut zip.by_name(&format!("Maqsum/{name}.mid")).unwrap(), &mut data).unwrap();
                let alone = read(&data).unwrap();
                assert_eq!((alone.markers, alone.meter, alone.tempo, alone.sounds), (vec![(0, name.to_string())], whole.meter, whole.tempo, whole.sounds), "{} {name}", style.id);
                assert!(alone.notes == there && there.iter().all(|note| note.at + note.length <= bar), "{} {name}", style.id);
            }
        }
    }

    #[test]
    fn a_broken_file_is_refused_and_never_more() {
        let whole = from_style(&styles()[0]);
        for end in 0..whole.len() {
            let _ = read(&whole[..end]);
        }
        let mut seed = 7u32;
        for _ in 0..3000 {
            let mut broken = whole.clone();
            for _ in 0..4 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let place = seed as usize % broken.len();
                broken[place] = (seed >> 24) as u8;
            }
            let _ = to_style(&broken, "x");
        }
        assert!(read(b"").is_err() && read(b"RIFF1234").is_err());
    }
}
