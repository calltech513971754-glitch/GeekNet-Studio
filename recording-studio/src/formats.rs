//! Sounds and instruments of the studio as files for a KORG and for other samplers: a multisample (KMP, with a KSF for
//! every sound), a SoundFont 2, or WAV files with 16 bits.
//!
//! KORG describes KMP and KSF in the parameter manuals of the Triton, and Creative describes SoundFont 2 in its technical
//! specification 2.01. Other programs read these files as they should be. No KORG was asked yet.

use crate::files::{self, Sound};
use crate::instruments::{Own, Zone};
use crate::sample;
use crate::wav::{self, Dither, Marks};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2};
use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::Path;
use zip::write::SimpleFileOptions;

type Answer<T> = Result<T, &'static str>;

/// A KORG takes no sound with fewer frames in a second.
const LEAST_RATE: u32 = 11_025;
/// So many frames of its beginning follow a round. A sampler looks a little further than the place where it goes back.
const GUARD: usize = 32;
const NOTES: [&str; 12] = ["C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"];

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Kmp,
    Sf2,
    Wav,
}

impl Format {
    pub fn ending(self) -> &'static str {
        if self == Format::Sf2 { "sf2" } else { "zip" }
    }
}

/// How an instrument is written.
#[derive(Clone, Debug)]
pub struct How {
    pub format: Format,
    pub name: String, // in Latin letters
    pub stereo: bool, // sounds with two sides stay so
    pub most: usize,  // frames that a sound may have
    pub ends: [&'static str; 2], // of the names of the left and of the right side
}

// ---------------------------------------------------------------- names

/// A name in the letters that a KORG can show.
pub fn latin(name: &str, most: usize) -> String {
    let mut out = String::new();
    let mut letters = name.chars().peekable();
    while let Some(letter) = letters.next() {
        let (first, last) = (out.is_empty() || out.ends_with(' '), !letters.peek().is_some_and(|next| next.is_alphanumeric()));
        let mut same = [0; 4];
        out.push_str(match letter {
            letter if letter.is_ascii_alphanumeric() || letter == '-' || letter == '_' => letter.encode_utf8(&mut same),
            '♯' => "#",
            '♭' => "b",
            'א' | 'ע' | 'ا' | 'أ' | 'آ' | 'ى' | 'ة' | 'ع' => "a",
            'ה' if last && !first => "a",
            'ב' | 'ب' => "b",
            'ג' => "g",
            'ד' | 'د' | 'ض' => "d",
            'ה' | 'ח' | 'ه' | 'ح' => "h",
            'ו' if first => "v",
            'و' if first => "w",
            'ו' | 'و' | 'ؤ' => "o",
            'ז' | 'ز' | 'ظ' => "z",
            'ט' | 'ת' | 'ت' | 'ط' => "t",
            'י' | 'ي' if first => "y",
            'י' | 'ي' | 'ئ' | 'إ' => "i",
            'כ' | 'ך' | 'ק' | 'ك' => "k",
            'ל' | 'ل' => "l",
            'מ' | 'ם' | 'م' => "m",
            'נ' | 'ן' | 'ن' => "n",
            'ס' | 'س' | 'ص' => "s",
            'פ' | 'ף' => "p",
            'צ' | 'ץ' => "ts",
            'ר' | 'ر' => "r",
            'ש' | 'ش' => "sh",
            'ث' => "th",
            'ج' => "j",
            'خ' => "kh",
            'ذ' => "dh",
            'غ' => "gh",
            'ف' => "f",
            'ق' => "q",
            '/' if !first && !last => "-", // the meter in the name of a rhythm
            letter if letter.is_whitespace() && !first => " ",
            _ => "",
        });
    }
    let short: String = out.chars().take(most).collect();
    if short.contains(|letter: char| letter.is_ascii_alphanumeric()) { short.trim().into() } else { "Sound".into() }
}

pub fn valid_name(name: &str) -> bool {
    (1..=16).contains(&name.len()) && name.trim() == name && name.contains(|letter: char| letter.is_ascii_alphanumeric()) && name.bytes().all(|letter| letter.is_ascii_alphanumeric() || b" -_".contains(&letter))
}

fn note(key: u8) -> String {
    format!("{}{}", NOTES[key as usize % 12], key as i32 / 12 - 1)
}

/// So many letters, and nothing or spaces after a shorter name.
fn padded(name: &str, letters: usize, with: u8) -> Vec<u8> {
    let mut data: Vec<u8> = name.bytes().take(letters).collect();
    data.resize(letters, with);
    data
}

// ---------------------------------------------------------------- the sounds

/// A sound within the limits, and with a round that every sampler can follow.
struct Ready {
    rate: u32,
    sides: Vec<Vec<f32>>,
    around: Option<(usize, usize)>,
}

/// guard: the file has no other way to say how it goes on after the round. Gives back as well whether it was cut.
fn ready(sound: Sound, around: Option<(u64, u64)>, stereo: bool, most: usize, guard: bool) -> (Ready, bool) {
    let Sound { mut rate, mut sides } = sound;
    let mut around = around.map(|(from, to)| (from as usize, to as usize));
    if !stereo && sides.len() > 1 {
        let right = sides.swap_remove(1);
        sides[0].iter_mut().zip(right).for_each(|(left, right)| *left = (*left + right) / 2.0);
    }
    if rate < LEAST_RATE {
        let times = LEAST_RATE.div_ceil(rate) as usize;
        sides = sides.iter().map(|side| sample::at_speed(side, 0, 1.0 / times as f64, side.len() * times)).collect();
        (rate, around) = (rate * times as u32, around.map(|(from, to)| (from * times, to * times)));
    }
    if let Some((from, to)) = around.as_mut().filter(|_| guard) {
        // A SoundFont asks for rounds of 32 frames or more, with 8 frames before them.
        while *from < 8 || *to - *from < GUARD {
            let length = *to - *from;
            sides.iter_mut().for_each(|side| side.extend_from_within(*from..*to));
            (*from, *to) = if length < GUARD { (*from, *to + length) } else { (*to, *to + length) };
        }
    }
    let cut = sides[0].len() + if around.is_some() && guard { GUARD } else { 0 } > most;
    if cut {
        // Without its end it has no round either.
        around = None;
        for side in &mut sides {
            side.truncate(most);
            let (end, fade) = (side.len(), (rate as usize / 50).min(side.len()));
            side[end - fade..].iter_mut().enumerate().for_each(|(index, sample)| *sample *= 1.0 - (index + 1) as f32 / fade as f32);
        }
    }
    if let Some((from, _)) = around.filter(|_| guard) {
        sides.iter_mut().for_each(|side| side.extend_from_within(from..from + GUARD));
    }
    (Ready { rate, sides, around }, cut)
}

/// The sound of a zone, as loud as it is there. A drum is played to its end once.
fn sound_of((zone, path, gain): (&Zone, &str, f32), drums: bool, how: &How) -> Option<Ready> {
    let (mut sound, marks) = sample::open(Path::new(path)).ok()?;
    if let Some((_, to)) = marks.around {
        sound.sides.iter_mut().for_each(|side| side.truncate(to as usize)); // nothing after it is ever heard
    }
    let guard = how.format != Format::Wav;
    let (mut ready, _) = ready(sound, marks.around.filter(|_| !drums), how.stereo || !guard, how.most, guard);
    if gain != 1.0 {
        ready.sides.iter_mut().flatten().for_each(|sample| *sample *= gain);
    }
    // Two sides have no place of their own. So one of them is softer, as in the studio.
    if zone.pan != 0.0 && how.stereo && guard && (ready.sides.len() > 1 || how.format == Format::Kmp) {
        if ready.sides.len() == 1 {
            ready.sides.push(ready.sides[0].clone());
        }
        for (side, gain) in ready.sides.iter_mut().zip([1.0 - zone.pan.max(0.0), 1.0 + zone.pan.min(0.0)]) {
            side.iter_mut().for_each(|sample| *sample *= gain);
        }
    }
    Some(ready)
}

/// What is the same for two zones that share a file.
type Same<'a> = (&'a str, u32, u32);

fn same<'a>((zone, path, gain): (&Zone, &'a str, f32), how: &How) -> Same<'a> {
    (path, gain.to_bits(), if how.stereo { zone.pan.to_bits() } else { 0 })
}

/// One sound as a WAV file that a KORG takes.
pub fn one(sound: Sound, marks: Marks, most: usize) -> Vec<u8> {
    let (ready, _) = ready(sound, marks.around, true, most, false);
    wav::file(&ready.sides, ready.rate, 16, &Marks { around: ready.around.map(|(from, to)| (from as u64, to as u64)), ..marks })
}

/// The zones whose sounds are there, and how loud each of them is written: never louder than it came, so that nothing
/// is distorted, and as loud beside the others as in the studio.
fn zones<'a>(own: &'a Own, how: &How) -> Vec<(&'a Zone, &'a str, f32)> {
    let gain = |zone: &Zone, path: &str| {
        let two = || matches!(measured(path), Some((.., 2..)));
        10f32.powf(zone.volume / 20.0) * if how.format == Format::Sf2 { stands(zone.pan, how.stereo && two()).1 } else { 1.0 }
    };
    let mut zones: Vec<_> = own.instrument.zones.iter().filter_map(|zone| own.files.get(&zone.sound).map(|path| (zone, path.as_str(), gain(zone, path)))).collect();
    let loudest = zones.iter().map(|zone| zone.2).fold(0.0, f32::max);
    zones.iter_mut().for_each(|zone| zone.2 /= loudest);
    zones
}

/// The place of a sound in a SoundFont, from -500 to 500, and how loud it is there to be heard as in the studio. The
/// studio leaves one side as it is and makes the other one softer. A SoundFont keeps the power of both together, and
/// each of two sides that belong together stands at its end.
fn stands(pan: f32, two: bool) -> (i16, f32) {
    let (left, right) = (1.0 - pan.max(0.0), 1.0 + pan.min(0.0));
    if two { (0, FRAC_1_SQRT_2) } else { ((right.atan2(left) / FRAC_PI_2 * 1000.0).round() as i16 - 500, ((left * left + right * right) / 2.0).sqrt()) }
}

/// The seconds, the rate and the sides of a file.
fn measured(path: &str) -> Option<(f64, u32, usize)> {
    let path = Path::new(path);
    let (seconds, rate, sides) = files::measure(File::open(path).ok()?, path.extension()?.to_str()?).ok()?;
    Some((seconds.unwrap_or(0.0), rate.unwrap_or(sample::RATE), sides))
}

/// What is said about an instrument before it is written.
#[derive(Debug, PartialEq, Serialize)]
pub struct Look {
    pub sounds: usize,
    pub missing: usize,
    pub stereo: usize,
    /// How long every sound is, in frames, as it will be written.
    pub frames: Vec<u64>,
}

pub fn look(own: &Own) -> Look {
    let sounds: BTreeSet<&String> = own.instrument.zones.iter().map(|zone| &zone.sound).collect();
    let mut look = Look { sounds: sounds.len(), missing: 0, stereo: 0, frames: vec![] };
    for sound in sounds {
        let about = own.files.get(sound).and_then(|path| {
            let (seconds, rate, sides) = measured(path)?;
            // Nothing after its round is written.
            let around = if path.ends_with(".wav") { wav::marks(Path::new(path)).ok().and_then(|marks| marks.around) } else { None };
            let end = around.map_or(f64::INFINITY, |(_, to)| to as f64 / rate as f64);
            Some(((seconds.min(end) * rate.min(sample::RATE) as f64).round() as u64, sides))
        });
        match about {
            Some((frames, sides)) => {
                look.frames.push(frames);
                look.stereo += (sides > 1) as usize;
            }
            None => look.missing += 1,
        }
    }
    look
}

// ---------------------------------------------------------------- an instrument

/// Writes the whole instrument into a new file.
pub fn write(own: &Own, how: &How, target: &Path) -> Answer<()> {
    if zones(own, how).is_empty() {
        return Err("no_sounds");
    }
    let file = File::create_new(target).map_err(|_| "disk")?;
    let result = match how.format {
        Format::Kmp => multisample(own, how, file),
        Format::Sf2 => soundfont(own, how, file),
        Format::Wav => separate(own, how, file),
    };
    result.map_err(|_| {
        let _ = std::fs::remove_file(target);
        "disk_full"
    })
}

type Written = Result<(), Box<dyn std::error::Error>>;

pub fn options() -> SimpleFileOptions {
    SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)
}

/// A chunk as KORG writes it, the big end first.
fn chunk(name: &[u8; 4], data: &[u8]) -> Vec<u8> {
    [name, &(data.len() as u32).to_be_bytes()[..], data].concat()
}

/// One side of a sound.
fn ksf(name: &str, number: u32, samples: &[f32], rate: u32, around: Option<(usize, usize)>) -> Vec<u8> {
    let (from, to) = around.unwrap_or((0, samples.len()));
    // Its bank, and where it begins, when it begins a second time, and between which frames it goes round.
    let mut about = [padded(name, 16, b' '), vec![0; 4]].concat();
    [0, from, to - 1].iter().for_each(|place| about.extend((*place as u32).to_be_bytes()));
    let mut data = Vec::with_capacity(12 + samples.len() * 2);
    data.extend(rate.to_be_bytes());
    // There is no second beginning, and what does not go round says so.
    data.extend([0x20 | if around.is_none() { 0x80 } else { 0 }, 0, 1, 16]);
    data.extend((samples.len() as u32).to_be_bytes());
    let mut dither = Dither::default();
    samples.iter().for_each(|sample| data.extend(dither.to_16(*sample).to_be_bytes()));
    [chunk(b"SMP1", &about), chunk(b"SMD1", &data), chunk(b"SNO1", &number.to_be_bytes())].concat()
}

/// The keys up to one of them, and the sound that they play.
struct Keys {
    root: u8,
    top: u8,
    tune: i8,
    pan: u8,
    file: String,
}

fn kmp(name: &str, keys: &[Keys]) -> Vec<u8> {
    let mut first = vec![];
    for Keys { root, top, tune, pan, file } in keys {
        first.extend([*root, *top, *tune as u8, 0, *pan, 0]);
        first.extend(padded(file, 12, b' '));
    }
    // The last bit: there is no second beginning.
    let about = [padded(name, 16, b' '), vec![keys.len() as u8, 1]].concat();
    [chunk(b"MSP1", &about), chunk(b"RLP1", &first), chunk(b"RLP2", &vec![0; keys.len() * 4]), chunk(b"MNO1", &[0; 4])].concat()
}

/// A KMP beside a folder of the same name with its sounds. In stereo there are two of each, and a KORG knows them by the
/// last two letters.
fn multisample(own: &Own, how: &How, file: File) -> Written {
    let mut zip = zip::ZipWriter::new(BufWriter::new(file));
    let base: String = how.name.to_ascii_uppercase().replace(' ', "_").chars().take(if how.stereo { 6 } else { 8 }).collect();
    let start = String::from_utf8(padded(&base, 3, b'_'))?;
    let sides = if how.stereo { vec![(how.ends[0], 0), (how.ends[1], 127)] } else { vec![("", 64)] };
    let mut keys: Vec<Vec<Keys>> = sides.iter().map(|_| vec![]).collect();
    let mut written: BTreeMap<Same, String> = BTreeMap::new();
    let mut sounds = zones(own, how);
    sounds.sort_by_key(|(zone, ..)| zone.low);
    let (mut next, mut number) = (0u16, 0u32);
    let mut put = |zip: &mut zip::ZipWriter<_>, name: &str, sides_of: &Ready| -> Result<String, Box<dyn std::error::Error>> {
        let file = format!("{start}{number:05}.KSF");
        for (index, (side, _)) in sides.iter().enumerate() {
            zip.start_file(format!("{base}{side}/{file}"), options())?;
            zip.write_all(&ksf(&format!("{}{side}", latin(name, 14)), number, &sides_of.sides[index.min(sides_of.sides.len() - 1)], sides_of.rate, sides_of.around))?;
        }
        number += 1;
        Ok(file)
    };
    for sound in sounds {
        let (zone, known) = (sound.0, same(sound, how));
        let low = (zone.low as u16).max(next);
        if low > zone.high as u16 {
            continue; // another sound has all of its keys
        }
        let mut row = vec![];
        if low > next {
            // A KMP has no word for keys that are silent.
            let silent = ("", 0, 0);
            if !written.contains_key(&silent) {
                written.insert(silent, put(&mut zip, "silence", &Ready { rate: sample::RATE, sides: vec![vec![0.0; 64]], around: None })?);
            }
            row.push((low as u8 - 1, low as u8 - 1, 0, 0.0, written[&silent].clone()));
        }
        if !written.contains_key(&known) {
            let Some(sound) = sound_of(sound, own.instrument.drums, how) else { continue };
            written.insert(known, put(&mut zip, &zone.name, &sound)?);
        }
        let root = if own.instrument.drums { zone.low as i32 } else { ((zone.pitch + 50) / 100).min(127) };
        let tune = if own.instrument.drums { 0 } else { root * 100 - zone.pitch };
        row.push((root as u8, zone.high, tune as i8, zone.pan, written[&known].clone()));
        for (root, top, tune, pan, file) in row {
            for (keys, (_, place)) in keys.iter_mut().zip(&sides) {
                let pan = if how.stereo { *place } else { (64.0 + pan * 63.0).round() as u8 };
                keys.push(Keys { root, top, tune, pan, file: file.clone() });
            }
        }
        next = zone.high as u16 + 1;
    }
    for (keys, (side, _)) in keys.iter().zip(sides) {
        zip.start_file(format!("{base}{side}.KMP"), options())?;
        let name = if how.stereo { format!("{:<14}{side}", how.name.chars().take(14).collect::<String>()) } else { how.name.clone() };
        zip.write_all(&kmp(&name, keys))?;
    }
    zip.finish()?.flush()?;
    Ok(())
}

/// The sounds alone, with a list of their keys.
fn separate(own: &Own, how: &How, file: File) -> Written {
    let mut zip = zip::ZipWriter::new(BufWriter::new(file));
    let (mut names, mut list) = (BTreeSet::new(), format!("{}\r\n\r\n{:<11}{:<11}{:<11}{:<7}File\r\n", how.name, "From key", "To key", "Original", "Pan"));
    let mut sounds = zones(own, how);
    sounds.sort_by_key(|(zone, ..)| zone.low);
    for sound in sounds {
        let zone = sound.0;
        let Some(sound) = sound_of(sound, own.instrument.drums, how) else { continue };
        let root = if own.instrument.drums { zone.low } else { ((zone.pitch + 50) / 100).min(127) as u8 };
        let about = format!("{:03} {} {}", root, note(root), latin(&zone.name, 24));
        let name = (1..).map(|count| if count == 1 { about.clone() } else { format!("{about} {count}") }).find(|name| names.insert(name.to_uppercase())).unwrap_or(about);
        let marks = Marks { pitch: Some(if own.instrument.drums { zone.low as i32 * 100 } else { zone.pitch }), around: sound.around.map(|(from, to)| (from as u64, to as u64)) };
        zip.start_file(format!("{}/{name}.wav", how.name), options())?;
        zip.write_all(&wav::file(&sound.sides, sound.rate, 16, &marks))?;
        let key = |key: u8| format!("{key} {}", note(key));
        list += &format!("{:<11}{:<11}{:<11}{:<7}{name}.wav\r\n", key(zone.low), key(zone.high), key(root), (zone.pan * 100.0).round());
    }
    zip.start_file(format!("{}/KEYS.txt", how.name), options())?;
    zip.write_all(list.as_bytes())?;
    zip.finish()?.flush()?;
    Ok(())
}

// ---------------------------------------------------------------- SoundFont 2

/// A name of 20 letters, the last of which is nothing.
fn named(name: &str) -> Vec<u8> {
    [padded(name, 19, 0), vec![0]].concat()
}

fn words(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|value| value.to_le_bytes()).collect()
}

/// A chunk of a RIFF file, the little end first.
fn riff(name: &[u8; 4], mut data: Vec<u8>) -> Vec<u8> {
    if data.len() % 2 == 1 {
        data.push(0);
    }
    [name, &(data.len() as u32).to_le_bytes()[..], &data].concat()
}

/// In the unit of the SoundFont: 1200 for every doubling, and 0 is a second.
fn time(seconds: f32) -> u16 {
    ((seconds.log2() * 1200.0).round() as i16).max(-12_000) as u16
}

fn soundfont(own: &Own, how: &How, file: File) -> Written {
    let instrument = &own.instrument;
    let mut file = BufWriter::new(file);
    let info = [&b"INFO"[..], &riff(b"ifil", words(&[2, 1])), &riff(b"isng", b"EMU8000\0".to_vec()), &riff(b"INAM", [how.name.as_bytes(), &[0]].concat()), &riff(b"ISFT", b"GeekNet Recording Studio\0".to_vec())].concat();
    file.write_all(&[&b"RIFF\0\0\0\0sfbk"[..], &riff(b"LIST", info)].concat())?;
    let list = file.stream_position()?;
    file.write_all(b"LIST\0\0\0\0sdtasmpl\0\0\0\0")?;

    // The sounds one after the other, and where each of them is.
    let (mut place, mut heads, mut count) = (0u32, vec![], 0u16);
    let mut written: BTreeMap<Same, Vec<(u16, bool)>> = BTreeMap::new();
    let (mut bags, mut generators, mut areas) = (vec![], vec![], 0u16);
    for sound in zones(own, how) {
        let (zone, known) = (sound.0, same(sound, how));
        let root = if instrument.drums { zone.low as i32 } else { ((zone.pitch + 50) / 100).min(127) };
        if !written.contains_key(&known) {
            let Some(sound) = sound_of(sound, instrument.drums, how) else { continue };
            let (first, two) = (count, sound.sides.len() > 1);
            for (index, side) in sound.sides.iter().enumerate() {
                let mut dither = Dither::default();
                for sample in side {
                    file.write_all(&dither.to_16(*sample).to_le_bytes())?;
                }
                file.write_all(&[0; 92])?; // 46 frames of silence, as the specification asks
                let (from, to) = sound.around.unwrap_or((0, side.len()));
                heads.extend(named(&format!("{}{}", latin(&zone.name, 14), if two { how.ends[index] } else { "" })));
                for value in [0, side.len(), from, to] {
                    heads.extend((place + value as u32).to_le_bytes());
                }
                heads.extend(sound.rate.to_le_bytes());
                heads.extend([root as u8, 0]);
                // 1: alone. 4 and 2: the left and the right side, and the number of the other one.
                heads.extend(if two { words(&[first + 1 - index as u16, [4, 2][index]]) } else { words(&[0, 1]) });
                place += side.len() as u32 + 46;
                count += 1;
            }
            let around = sound.around.is_some();
            written.insert(known, (first..count).map(|number| (number, around)).collect());
        }
        let sides = &written[&known];
        for (index, (number, around)) in sides.iter().enumerate() {
            bags.extend(words(&[(generators.len() / 4) as u16, 0]));
            areas += 1;
            let pan = if sides.len() > 1 { [-500, 500][index] } else { stands(zone.pan, false).0 };
            // A drum rings to its end after its key was let go. Otherwise a sound falls here by 100 decibels, and in the
            // studio by 26.
            let release = if instrument.drums { 8000 } else { time(instrument.release / 1000.0 * 100.0 / 26.06) };
            let tune = if instrument.drums { 0 } else { root * 100 - zone.pitch };
            for (what, value) in [
                (43, u16::from_le_bytes([zone.low, zone.high])),
                (17, pan as u16),
                (34, if instrument.attack > 0.0 { time(instrument.attack / 1000.0) } else { -12_000i16 as u16 }),
                (38, release),
                (52, tune as i16 as u16),
                (54, *around as u16),
                (58, root as u16),
                (53, *number), // it has to be the last one
            ] {
                generators.extend(words(&[what, value]));
            }
        }
    }
    bags.extend(words(&[(generators.len() / 4) as u16, 0]));
    generators.extend([0; 4]);
    heads.extend([named("EOS"), vec![0; 26]].concat());

    // One program that plays the one instrument. Drums are in the bank for drums.
    let preset = [named(&how.name), words(&[0, if instrument.drums { 128 } else { 0 }, 0]), vec![0; 12], named("EOP"), words(&[0, 0, 1]), vec![0; 12]].concat();
    let instruments = [named(&how.name), words(&[0]), named("EOI"), words(&[areas])].concat();
    let lists = [
        &b"pdta"[..],
        &riff(b"phdr", preset),
        &riff(b"pbag", words(&[0, 0, 1, 0])),
        &riff(b"pmod", vec![0; 10]),
        &riff(b"pgen", words(&[41, 0, 0, 0])),
        &riff(b"inst", instruments),
        &riff(b"ibag", bags),
        &riff(b"imod", vec![0; 10]),
        &riff(b"igen", generators),
        &riff(b"shdr", heads),
    ]
    .concat();
    file.write_all(&riff(b"LIST", lists))?;
    let end = file.stream_position()?;
    for (at, size) in [(4, end - 8), (list + 4, 12 + place as u64 * 2), (list + 16, place as u64 * 2)] {
        file.seek(SeekFrom::Start(at))?;
        file.write_all(&u32::try_from(size)?.to_le_bytes())?;
    }
    file.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::random;
    use crate::instruments::Instrument;
    use crate::instruments::tests::made;
    use std::f64::consts::TAU;
    use std::io::Read;

    fn tone(cents: f64, frames: usize, rate: u32) -> Vec<f32> {
        let step = TAU * 440.0 * ((cents - 6900.0) / 1200.0).exp2() / rate as f64;
        (0..frames).map(|index| (0.5 * (step * index as f64).sin()) as f32).collect()
    }

    fn zone(low: u8, high: u8, pitch: i32, name: &str) -> Zone {
        Zone { low, high, pitch, name: name.into(), ..Zone::default() }
    }

    fn written(own: &Own, format: Format, stereo: bool, most: usize) -> Vec<u8> {
        let target = std::env::temp_dir().join(format!("geeknet-format-{}", random(4)));
        write(own, &How { format, name: "Oud Saba".into(), stereo, most, ends: ["-L", "-R"] }, &target).unwrap();
        let data = std::fs::read(&target).unwrap();
        std::fs::remove_file(target).unwrap();
        data
    }

    /// The files of a ZIP, by name.
    fn unzipped(data: Vec<u8>) -> BTreeMap<String, Vec<u8>> {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).unwrap();
        (0..zip.len())
            .map(|index| {
                let (mut file, mut data) = (zip.by_index(index).unwrap(), vec![]);
                file.read_to_end(&mut data).unwrap();
                (file.name().unwrap().to_string(), data)
            })
            .collect()
    }

    /// The chunks of a file: big tells which end of a number comes first.
    fn chunks(data: &[u8], big: bool) -> BTreeMap<String, &[u8]> {
        let (mut rest, mut found) = (data, BTreeMap::new());
        while rest.len() >= 8 {
            let size: [u8; 4] = rest[4..8].try_into().unwrap();
            let size = if big { u32::from_be_bytes(size) } else { u32::from_le_bytes(size) } as usize;
            found.insert(String::from_utf8(rest[..4].to_vec()).unwrap(), &rest[8..8 + size]);
            rest = &rest[8 + size..];
        }
        assert!(rest.is_empty());
        found
    }

    fn big(data: &[u8], at: usize) -> usize {
        u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize
    }

    #[test]
    fn a_name_is_written_in_letters_that_a_korg_shows() {
        for (name, short) in [("עוד של סבא", "aod shl sba"), ("דרבוקה 2", "drboka 2"), ("قانون", "qanon"), ("Oud  G♯3 (take)", "Oud G#3 take"), ("  🎹 ", "Sound"), ("סלאפ", "slap"), ("A very long name of a sound", "A very long name")] {
            assert_eq!(latin(name, 16), short);
            assert!(name.contains('♯') || valid_name(&latin(name, 16)), "{name}");
        }
        assert!(["", " x", "x ", "עוד", "a/b", "../x", "12345678901234567", "---", "a.b"].iter().all(|name| !valid_name(name)));
    }

    #[test]
    fn a_multisample_has_every_sound_with_its_keys() {
        let marks = |around| Marks { pitch: None, around };
        let mut round = tone(5704.0, 6000, 48000);
        round.extend(vec![0.9; 500]); // after the round, and never heard
        let (mut own, folder) = made(false, vec![
            (vec![round], 48000, marks(Some((2000, 6000))), zone(40, 59, 5704, "עוד A3")),
            (vec![tone(6900.0, 5000, 8000), vec![0.0; 5000]], 8000, marks(None), Zone { volume: 6.0, pan: -1.0, ..zone(62, 80, 6900, "A4") }),
        ]);
        let files = unzipped(written(&own, Format::Kmp, false, 1 << 20));
        assert_eq!(files.keys().collect::<Vec<_>>(), ["OUD_SABA.KMP", "OUD_SABA/OUD00000.KSF", "OUD_SABA/OUD00001.KSF", "OUD_SABA/OUD00002.KSF"]);
        let list = chunks(&files["OUD_SABA.KMP"], true);
        assert_eq!((list["MSP1"], list["RLP2"].len(), list["MNO1"]), (&b"Oud Saba        \x04\x01"[..], 16, &[0u8; 4][..]));
        let keys: Vec<(u8, u8, i8, u8, String)> = list["RLP1"].chunks(18).map(|row| (row[0], row[1], row[2] as i8, row[4], String::from_utf8(row[6..].to_vec()).unwrap())).collect();
        let silent = "OUD00000.KSF".to_string();
        assert_eq!(keys, [(39, 39, 0, 64, silent.clone()), (57, 59, -4, 64, "OUD00001.KSF".into()), (61, 61, 0, 64, silent), (69, 80, 0, 1, "OUD00002.KSF".into())]);

        // The first one goes round between the same frames, and it is 6 decibels softer than the second one.
        let sound = chunks(&files["OUD_SABA/OUD00001.KSF"], true);
        let (about, data) = (sound["SMP1"], sound["SMD1"]);
        assert_eq!((about.len(), &about[..16], big(about, 16), big(about, 20), big(about, 24), big(about, 28)), (32, &b"aod A3          "[..], 0, 0, 2000, 5999));
        assert_eq!((big(data, 0), &data[4..8], big(data, 8), data.len(), sound["SNO1"]), (48000, &[0x20, 0, 1, 16][..], 6032, 12 + 6032 * 2, &[0u8, 0, 0, 1][..]));
        let samples = |data: &[u8]| -> Vec<i16> { data[12..].chunks(2).map(|two| i16::from_be_bytes([two[0], two[1]])).collect() };
        let first = samples(data);
        assert!((*first.iter().max().unwrap() as f32 / 32768.0 - 0.5 * 0.501).abs() < 0.001);
        assert!((0..32).all(|index| (first[6000 + index] - first[2000 + index]).abs() <= 3));
        // The second one has more frames in a second, one side of the two, and no round.
        let data = chunks(&files["OUD_SABA/OUD00002.KSF"], true)["SMD1"];
        assert_eq!((big(data, 0), data[4], big(data, 8)), (16000, 0xa0, 10000));
        let loudest = *samples(data)[100..9900].iter().max().unwrap() as f32 / 32768.0;
        assert!((loudest - 0.25).abs() < 0.002, "{loudest}");

        // In stereo, and too long for the instrument.
        own.instrument.zones.truncate(2);
        let files = unzipped(written(&own, Format::Kmp, true, 4000));
        assert_eq!(files.keys().map(|name| name.split('/').next().unwrap()).collect::<BTreeSet<_>>(), BTreeSet::from(["OUD_SA-L.KMP", "OUD_SA-R.KMP", "OUD_SA-L", "OUD_SA-R"]));
        assert_eq!(&chunks(&files["OUD_SA-R.KMP"], true)["MSP1"][..16], b"Oud Saba      -R");
        let data = chunks(&files["OUD_SA-L/OUD00001.KSF"], true)["SMD1"];
        assert_eq!((data[4], big(data, 8), samples(data)[3999]), (0xa0, 4000, 0));
        let [left, right] = ["L", "R"].map(|side| samples(chunks(&files[&format!("OUD_SA-{side}/OUD00002.KSF")], true)["SMD1"]).iter().map(|sample| sample.abs()).max().unwrap());
        assert!(left > 16000 && right == 0, "{left} {right}");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_kit_is_separate_files_and_a_list() {
        let (own, folder) = made(true, vec![
            (vec![tone(6000.0, 3000, 44100), tone(7000.0, 3000, 44100)], 44100, Marks::default(), zone(38, 38, 6000, "טק")),
            (vec![tone(6000.0, 3000, 44100)], 44100, Marks { pitch: None, around: Some((100, 2000)) }, Zone { pan: 0.25, ..zone(36, 36, 6000, "דום") }),
        ]);
        let files = unzipped(written(&own, Format::Wav, false, 1 << 20));
        assert_eq!(files.keys().collect::<Vec<_>>(), ["Oud Saba/036 C2 dom.wav", "Oud Saba/038 D2 tk.wav", "Oud Saba/KEYS.txt"]);
        let two = &files["Oud Saba/038 D2 tk.wav"];
        assert_eq!((two[22], u32::from_le_bytes(two[24..28].try_into().unwrap()), two[34], two.len()), (2, 44100, 16, 44 + 3000 * 4 + 8 + 36));
        assert!(files["Oud Saba/036 C2 dom.wav"].len() == 44 + 2000 * 2 + 8 + 36);
        assert_eq!(String::from_utf8(files["Oud Saba/KEYS.txt"].clone()).unwrap(), "Oud Saba\r\n\r\nFrom key   To key     Original   Pan    File\r\n36 C2      36 C2      36 C2      25     036 C2 dom.wav\r\n38 D2      38 D2      38 D2      0      038 D2 tk.wav\r\n");
        assert_eq!(look(&own), Look { sounds: 2, missing: 0, stereo: 1, frames: vec![3000, 2000] });
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_soundfont_says_the_same_as_the_instrument() {
        let marks = |around| Marks { pitch: None, around };
        let (mut own, folder) = made(false, vec![
            (vec![tone(5704.0, 6000, 48000)], 48000, marks(Some((3, 23))), Zone { pan: 0.5, ..zone(0, 59, 5704, "A3") }),
            (vec![tone(6900.0, 5000, 32000), tone(6900.0, 5000, 32000)], 32000, marks(None), zone(60, 127, 6900, "A4")),
        ]);
        own.instrument = Instrument { attack: 500.0, release: 260.6, ..own.instrument };
        let data = written(&own, Format::Sf2, true, 1 << 20);
        assert_eq!((&data[..4], &data[8..12], u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize), (&b"RIFF"[..], &b"sfbk"[..], data.len() - 8));
        // Three lists, one after the other.
        let (mut rest, mut lists) = (&data[12..], BTreeMap::new());
        while !rest.is_empty() {
            let size = u32::from_le_bytes(rest[4..8].try_into().unwrap()) as usize;
            lists.insert(rest[8..12].to_vec(), chunks(&rest[12..8 + size], false));
            rest = &rest[8 + size..];
        }
        let (sounds, lists) = (lists[&b"sdta"[..]]["smpl"], &lists[&b"pdta"[..]]);
        let small = |data: &[u8], at: usize| i16::from_le_bytes([data[at], data[at + 1]]);
        let whole = |data: &[u8], at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        assert_eq!(["phdr", "pbag", "pmod", "pgen", "inst", "ibag", "imod", "igen", "shdr"].map(|name| lists[name].len()), [76, 8, 10, 8, 44, 16, 10, 3 * 32 + 4, 46 * 4]);
        // The round of twenty frames is written twice, and once more, so that there is room before it.
        let heads: Vec<_> = lists["shdr"].chunks(46).map(|head| (whole(head, 20), whole(head, 24), whole(head, 28), whole(head, 32), whole(head, 36), head[40], small(head, 42), small(head, 44))).collect();
        assert_eq!(heads[..3], [(0, 115, 43, 83, 48000, 57, 0, 1), (161, 5161, 161, 5161, 32000, 69, 2, 4), (5207, 10207, 5207, 10207, 32000, 69, 1, 2)]);
        assert_eq!(sounds.len(), (10207 + 46) * 2);
        let areas: Vec<BTreeMap<i16, i16>> = lists["igen"][..96].chunks(32).map(|area| area.chunks(4).map(|one| (small(one, 0), small(one, 2))).collect()).collect();
        assert_eq!(areas[0], BTreeMap::from([(43, 59 << 8), (17, 205), (34, -1200), (38, 0), (52, -4), (54, 1), (58, 57), (53, 0)]));
        assert_eq!((areas[1][&17], areas[2][&17], areas[1][&53], areas[2][&53], areas[2][&54]), (-500, 500, 1, 2, 0));
        assert_eq!(small(&lists["igen"][28..], 0), 53);
        // Both are heard as loud as in the studio, where the first one has 1 on its right side and half of it on its left.
        let loud = |from: usize, to: usize| (from..to).map(|index| small(sounds, index * 2) as f64 / 32768.0).fold(0.0, f64::max) / 0.5;
        let sides = |loud: f64, place: i16| [loud * ((place as f64 + 500.0) / 1000.0 * TAU / 4.0).cos(), loud * ((place as f64 + 500.0) / 1000.0 * TAU / 4.0).sin()];
        let highest = tone(5704.0, 23, 48000)[22] as f64 / 0.5; // of the 23 frames that are ever heard
        let ([left, right], [first, _], [_, second]) = (sides(loud(0, 115) / highest, 205), sides(loud(161, 5161), -500), sides(loud(5207, 10207), 500));
        assert!([(left / right, 0.5), (first / right, 1.0), (second / right, 1.0)].iter().all(|(is, wanted)| (is - wanted).abs() < 0.01), "{left} {right} {first} {second}");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn what_is_not_there_is_left_out() {
        let (mut own, folder) = made(false, vec![(vec![tone(6000.0, 3000, 44100)], 44100, Marks::default(), zone(0, 60, 6000, "a")), (vec![tone(6000.0, 3000, 44100)], 44100, Marks::default(), zone(61, 127, 6000, "b"))]);
        std::fs::remove_file(&own.files["s1"]).unwrap();
        assert_eq!((look(&own).sounds, look(&own).missing), (2, 1));
        assert_eq!(unzipped(written(&own, Format::Kmp, false, 1 << 20)).len(), 2);
        own.files.clear();
        let how = How { format: Format::Sf2, name: "x".into(), stereo: false, most: 1000, ends: ["-L", "-R"] };
        assert_eq!(write(&own, &how, &folder.join("new")), Err("no_sounds"));
        assert_eq!(look(&own), Look { sounds: 2, missing: 2, stereo: 0, frames: vec![] });
        std::fs::remove_dir_all(folder).unwrap();
    }
}
