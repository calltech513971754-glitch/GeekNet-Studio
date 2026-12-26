//! Instruments and drum kits that people make of the sounds of the library: which keys play which sound. The engine
//! reads them, and the keys and the band play them like the sounds that are computed, with the same quarter tones.
//!
//! `Sampler` runs in the sound card's own thread, so nothing in it allocates or waits after `Sampler::new`.

use crate::band::DRUMS;
use crate::dsp::{Between, product};
use crate::files::Sound;
use crate::sample;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

/// So many sounds has an instrument at most. There are not more keys.
pub const MOST: usize = 128;

/// One sound, and the keys that play it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Zone {
    pub sound: String, // its number in the library
    pub name: String,  // what it was called when it was chosen
    pub low: u8,
    pub high: u8,
    pub pitch: i32,         // how high the sound itself is, in cents. 6000 is middle C
    pub volume: f32,        // decibels
    pub pan: f32,           // from -1, left, to 1, right
    pub stroke: Option<u8>, // in a drum kit: the stroke of the rhythms that it is played for
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Instrument {
    pub id: String,
    pub name: String,
    pub drums: bool,  // every sound is played to its end, and as high as it is
    pub attack: f32,  // milliseconds until it is as loud as it gets
    pub release: f32, // and until it is gone after the key was let go
    pub zones: Vec<Zone>,
}

impl Default for Instrument {
    fn default() -> Self {
        Instrument { id: String::new(), name: String::new(), drums: false, attack: 0.0, release: 150.0, zones: vec![] }
    }
}

impl Instrument {
    pub fn valid(&self) -> bool {
        let zone = |zone: &Zone| {
            zone.sound.len() <= 40
                && zone.name.chars().count() <= 100
                && !zone.name.chars().any(char::is_control)
                && zone.low <= zone.high
                && zone.high < 128
                && (0..=12_700).contains(&zone.pitch)
                && (-60.0..=24.0).contains(&zone.volume)
                && (-1.0..=1.0).contains(&zone.pan)
                && zone.stroke.is_none_or(|stroke| (stroke as usize) < DRUMS.len())
        };
        self.zones.len() <= MOST && self.zones.iter().all(zone) && (0.0..=5000.0).contains(&self.attack) && (5.0..=10_000.0).contains(&self.release)
    }
}

/// An instrument, and where the files of its sounds are.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Own {
    pub instrument: Instrument,
    pub files: BTreeMap<String, String>,
}

// ---------------------------------------------------------------- in memory

/// So many samples around every place are always there.
const ROOM: usize = 64;
/// A sound that was brought up to its full level is about as loud as the ones that are computed.
const LEVEL: f32 = 0.45;

/// The samples of one sound, with room before and after them.
pub struct Samples {
    rate: f64,
    sides: Vec<Vec<f32>>,
    end: f64,
    around: Option<(f64, f64)>,
}

impl Samples {
    fn new(sound: Sound, around: Option<(u64, u64)>) -> Self {
        let around = around.map(|(from, to)| (from as usize, to as usize));
        let end = around.map_or(sound.frames(), |(_, to)| to);
        let room = |side: &Vec<f32>| {
            let after = |index: usize| around.map_or(0.0, |(from, to)| side[from + index % (to - from)]);
            [0.0; ROOM].into_iter().chain(side[..end].iter().copied()).chain((0..=ROOM * 2).map(after)).collect()
        };
        Samples {
            rate: sound.rate as f64,
            sides: sound.sides.iter().map(room).collect(),
            end: (ROOM + end) as f64,
            // It goes back a little later than it could. There the samples on both sides of the place are the same as
            // where it goes to, so nothing is heard of it, however short the round is.
            around: around.map(|(from, to)| ((from + ROOM * 2) as f64, (to + ROOM * 2) as f64)),
        }
    }

    fn read(path: &str) -> Result<Self, &'static str> {
        let (sound, marks) = sample::open(Path::new(path))?;
        Ok(Samples::new(sound, marks.around))
    }
}

/// A zone that is ready to be played.
struct Area {
    path: String,
    samples: Arc<Samples>,
    pitch: f32,
    gains: [f32; 2],
}

/// An instrument that is ready to be played.
pub struct Loaded {
    pub drums: bool,
    attack: f32, // seconds
    release: f32,
    areas: Vec<Area>,
    keys: [Option<u8>; 128],                    // which area a key plays
    strokes: [Option<(u8, f32)>; DRUMS.len()], // and which one a stroke, and how loud
}

impl Loaded {
    /// known: what is in memory already. Gives back as well how many sounds could not be read.
    pub fn new(own: &Own, known: &[Arc<Loaded>]) -> (Self, usize) {
        let Own { instrument, files } = own;
        let mut read: BTreeMap<&str, Arc<Samples>> = known.iter().flat_map(|loaded| &loaded.areas).map(|area| (area.path.as_str(), area.samples.clone())).collect();
        let mut loaded = Loaded { drums: instrument.drums, attack: instrument.attack / 1000.0, release: instrument.release / 1000.0, areas: vec![], keys: [None; 128], strokes: [None; DRUMS.len()] };
        let mut missing = 0;
        for zone in instrument.zones.iter().take(MOST) {
            let found = files.get(&zone.sound).and_then(|path| {
                if !read.contains_key(path.as_str()) {
                    read.insert(path, Arc::new(Samples::read(path).ok()?));
                }
                Some((path.clone(), read[path.as_str()].clone()))
            });
            let Some((path, samples)) = found else {
                missing += 1;
                continue;
            };
            let (number, level) = (loaded.areas.len() as u8, LEVEL * 10f32.powf(zone.volume / 20.0));
            loaded.areas.push(Area { path, samples, pitch: zone.pitch as f32, gains: [level * (1.0 - zone.pan.max(0.0)), level * (1.0 + zone.pan.min(0.0))] });
            for key in zone.low..=zone.high.min(127) {
                loaded.keys[key as usize].get_or_insert(number);
            }
            if let Some(stroke) = zone.stroke.filter(|_| instrument.drums).and_then(|stroke| loaded.strokes.get_mut(stroke as usize)) {
                stroke.get_or_insert((number, 1.0));
            }
        }
        // A soft stroke that nobody recorded is the loud one, played softly.
        for (stroke, other, level) in [("ka", "tek", 1.0), ("slap", "tek", 1.0), ("shaker", "riq", 0.6)] {
            let of = |name: &str| DRUMS.iter().position(|drum| *drum == name).unwrap_or(0);
            loaded.strokes[of(stroke)] = loaded.strokes[of(stroke)].or(loaded.strokes[of(other)].map(|(area, _)| (area, level)));
        }
        (loaded, missing)
    }
}

// ---------------------------------------------------------------- playing

const PLAYERS: usize = 48;
/// How much faster than it was recorded a sound may be played. The faster it is, the less of its height has room, and
/// the more samples it takes to leave out the rest.
const SPEEDS: [f64; 6] = [1.0, 1.26, 1.6, 2.0, 2.8, 4.0];

struct Player {
    loaded: Option<Arc<Loaded>>, // while it sounds. The engine keeps one of its own, so none is ever thrown away here
    area: usize,
    band: bool,
    key: u8,
    held: bool,
    kept: bool, // released, but the pedal is down
    order: u64,
    place: f64,
    step: f64,
    level: f32,
    rise: f32,
    fall: f32,
    strength: f32,
}

impl Player {
    fn let_go(&mut self) {
        // A drum rings until its end.
        if self.loaded.as_ref().is_some_and(|loaded| !loaded.drums) {
            (self.held, self.kept) = (false, false);
        }
    }

    fn run(&mut self, tables: &[Between], bend: f64, left: &mut [f32], right: &mut [f32]) {
        let Some(loaded) = &self.loaded else { return };
        let (area, step) = (&loaded.areas[self.area], if loaded.drums { self.step } else { self.step * bend });
        let samples = &*area.samples;
        let around = samples.around.filter(|_| !loaded.drums);
        let between = &tables[SPEEDS.iter().position(|speed| step <= *speed).unwrap_or(SPEEDS.len() - 1)];
        let (side, count) = (between.side, between.side * 2);
        let mut weights = [0f32; ROOM * 2];
        let gains = area.gains.map(|gain| gain * self.strength);
        let mut over = false;
        for (left, right) in left.iter_mut().zip(right) {
            let (at, part) = (self.place as usize, self.place.fract());
            let mut heard = [0f32; 2];
            if part == 0.0 && step == 1.0 {
                heard.iter_mut().zip(&samples.sides).for_each(|(heard, side)| *heard = side[at]);
            } else {
                between.weights(part, &mut weights[..count]);
                heard.iter_mut().zip(&samples.sides).for_each(|(heard, samples)| *heard = product(&samples[at + 1 - side..at + 1 + side], &weights[..count]));
            }
            self.level = if self.held || self.kept { (self.level + self.rise).min(1.0) } else { self.level * self.fall };
            *left += heard[0] * self.level * gains[0];
            *right += heard[samples.sides.len() - 1] * self.level * gains[1];
            self.place += step;
            match around {
                Some((from, to)) if self.place >= to => self.place = from + (self.place - to) % (to - from),
                Some(_) => {}
                None if self.place >= samples.end => {
                    over = true;
                    break;
                }
                None => {}
            }
        }
        if over || !self.held && !self.kept && self.level < 2e-4 {
            self.loaded = None;
        }
    }
}

/// Plays the instruments and the drum kits.
pub struct Sampler {
    rate: f64,
    tables: Vec<Between>,
    players: Vec<Player>,
    order: u64,
}

impl Sampler {
    pub fn new(rate: f32) -> Self {
        let player = || Player { loaded: None, area: 0, band: false, key: 0, held: false, kept: false, order: 0, place: 0.0, step: 1.0, level: 0.0, rise: 1.0, fall: 0.0, strength: 0.0 };
        Sampler { rate: rate as f64, tables: SPEEDS.iter().map(|speed| Between::new((16.0 * speed) as usize, 1.0 / speed)).collect(), players: (0..PLAYERS).map(|_| player()).collect(), order: 0 }
    }

    /// cents: how much higher than on a piano. A drum kit plays its sounds as they are.
    pub fn press(&mut self, loaded: &Arc<Loaded>, key: u8, cents: f32, strength: f32) {
        let Some(area) = loaded.keys[key as usize & 127] else { return };
        self.start(loaded, area as usize, false, key, key as f32 * 100.0 + cents, strength);
    }

    /// Whether the kit has a sound for this stroke.
    pub fn strike(&mut self, kit: &Arc<Loaded>, drum: usize, strength: f32) -> bool {
        let Some((area, level)) = kit.strokes[drum] else { return false };
        self.start(kit, area as usize, true, 0, 0.0, strength * level);
        true
    }

    fn start(&mut self, loaded: &Arc<Loaded>, area: usize, band: bool, key: u8, pitch: f32, strength: f32) {
        // The same key again takes over from the one before; with no free player, the one that is least missed goes.
        for player in self.players.iter_mut().filter(|player| !player.band && !band && player.key == key) {
            player.let_go();
        }
        let worth = |player: &Player| if player.loaded.is_none() { (0, 0) } else if !player.held && !player.kept { (1, player.order) } else { (2, player.order) };
        self.order += 1;
        let Some(player) = self.players.iter_mut().min_by_key(|player| worth(player)) else { return };
        let (rate, about) = (self.rate as f32, &loaded.areas[area]);
        let speed = if loaded.drums { 1.0 } else { ((pitch - about.pitch) as f64 / 1200.0).exp2() };
        let rise = if loaded.attack > 0.0 { 1.0 / (loaded.attack * rate) } else { 1.0 };
        *player = Player { area, band, key, held: true, kept: false, order: self.order, place: ROOM as f64, step: speed * about.samples.rate / self.rate, level: 0.0, rise, fall: (-3.0 / (loaded.release * rate)).exp(), strength, loaded: Some(loaded.clone()) };
    }

    pub fn release(&mut self, key: u8, pedal: bool) {
        for player in self.players.iter_mut().filter(|player| !player.band && player.held && player.key == key) {
            if pedal { (player.held, player.kept) = (false, true) } else { player.let_go() }
        }
    }

    pub fn pedal_up(&mut self) {
        self.players.iter_mut().filter(|player| player.kept).for_each(Player::let_go);
    }

    pub fn quiet(&mut self) {
        // Also what would ring until its end.
        self.players.iter_mut().for_each(|player| (player.held, player.kept) = (false, false));
    }

    /// Adds what the keys play, or the band, to both sides. bend: in cents.
    pub fn run(&mut self, band: bool, bend: f32, left: &mut [f32], right: &mut [f32]) {
        let bend = (bend as f64 / 1200.0).exp2();
        for player in self.players.iter_mut().filter(|player| player.band == band && player.loaded.is_some()) {
            player.run(&self.tables, bend, left, right);
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::disk::random;
    use crate::wav::{self, Marks};
    use std::f64::consts::TAU;

    /// An instrument of sounds that are files, as the engine gets it. Every sound: samples, sample rate, what the file
    /// says, and the zone without its sound.
    pub fn made(drums: bool, sounds: Vec<(Vec<Vec<f32>>, u32, Marks, Zone)>) -> (Own, std::path::PathBuf) {
        let folder = std::env::temp_dir().join(format!("geeknet-own-{}", random(4)));
        std::fs::create_dir_all(&folder).unwrap();
        let mut own = Own { instrument: Instrument { drums, ..Instrument::default() }, files: BTreeMap::new() };
        for (number, (sides, rate, marks, zone)) in sounds.into_iter().enumerate() {
            let (sound, path) = (format!("s{number}"), folder.join(format!("{number}.wav")));
            std::fs::write(&path, wav::file(&sides, rate, 24, &marks)).unwrap();
            own.files.insert(sound.clone(), path.to_str().unwrap().into());
            own.instrument.zones.push(Zone { sound, ..zone });
        }
        assert!(own.instrument.valid());
        (own, folder)
    }

    fn ready(own: (Own, std::path::PathBuf)) -> Arc<Loaded> {
        let (loaded, missing) = Loaded::new(&own.0, &[]);
        assert_eq!(missing, 0);
        std::fs::remove_dir_all(own.1).unwrap();
        Arc::new(loaded)
    }

    fn wave(hertz: f64, rate: u32, frames: usize) -> Vec<f32> {
        (0..frames).map(|index| ((index as f64 * hertz / rate as f64 * TAU).sin() * 0.5) as f32).collect()
    }

    fn play(sampler: &mut Sampler, frames: usize, block: usize, bend: f32) -> [Vec<f32>; 2] {
        let mut sides = [vec![0.0; frames], vec![0.0; frames]];
        let [left, right] = &mut sides;
        for (left, right) in left.chunks_mut(block).zip(right.chunks_mut(block)) {
            sampler.run(false, bend, left, right);
            sampler.run(true, 0.0, left, right);
        }
        sides
    }

    /// How much of the sound is not a wave of this pitch, against the wave itself, in decibels.
    fn rest(sound: &[f32], hertz: f64, rate: u32) -> f64 {
        let turn = |index: usize| (index as f64 * hertz / rate as f64 * TAU).sin_cos();
        // The wave that fits best, by least squares.
        let mut sums = [0f64; 5];
        for (index, sample) in sound.iter().enumerate() {
            let ((sine, cosine), sample) = (turn(index), *sample as f64);
            for (sum, more) in sums.iter_mut().zip([sine * sine, sine * cosine, cosine * cosine, sample * sine, sample * cosine]) {
                *sum += more;
            }
        }
        let [a, b, c, d, e] = sums;
        let (one, two) = ((d * c - e * b) / (a * c - b * b), (e * a - d * b) / (a * c - b * b));
        let (mut left, mut all) = (0.0, 0.0);
        for (index, sample) in sound.iter().enumerate() {
            let (sine, cosine) = turn(index);
            let fits = one * sine + two * cosine;
            (left, all) = (left + (*sample as f64 - fits).powi(2), all + fits * fits);
        }
        10.0 * (left / all).log10()
    }

    #[test]
    fn a_sound_goes_round_in_tune_on_every_key_also_a_quarter_tone_lower() {
        // 441 hertz at 44.1 kHz: a wave of exactly 100 samples. A quarter tone above A would be 7000 - 50.
        let cents = 6900.0 + 1200.0 * (441f64 / 440.0).log2();
        for (frames, around) in [(4410, (1000, 4000)), (300, (200, 300))] {
            let zone = Zone { low: 0, high: 127, pitch: 6900, ..Zone::default() };
            let loaded = ready(made(false, vec![(vec![wave(441.0, 44100, frames)], 44100, Marks { pitch: Some(6900), around: Some(around) }, zone)]));
            for (rate, key, lower, bend) in [(44100, 69, 0.0, 0.0), (48000, 69, 0.0, 0.0), (48000, 72, -50.0, 0.0), (96000, 81, -50.0, 0.0), (48000, 57, 0.0, 200.0), (48000, 86, 0.0, -100.0)] {
                let mut sampler = Sampler::new(rate as f32);
                sampler.press(&loaded, key, lower, 1.0);
                let sides = play(&mut sampler, rate as usize / 2, 97, bend);
                let wanted = 440.0 * ((key as f64 * 100.0 + lower as f64 + bend as f64 + cents - 13_800.0) / 1200.0).exp2();
                let off = rest(&sides[0][2000..], wanted, rate);
                assert!(off < -74.0, "{key} at {rate}, a round of {}: {off:.1} dB", around.1 - around.0);
                assert_eq!(sides[0], sides[1]);
                let peak = sides[0][2000..].iter().fold(0f32, |peak, sample| peak.max(sample.abs()));
                assert!((peak - 0.5 * LEVEL).abs() < 0.002, "{peak}");
                sampler.release(key, false);
                let after = play(&mut sampler, rate as usize / 2, 256, 0.0);
                assert!(after[0][rate as usize * 45 / 100..].iter().all(|sample| *sample == 0.0));
            }
            assert_eq!(Arc::strong_count(&loaded), 1);
        }
    }

    #[test]
    fn what_has_no_room_is_left_out() {
        // 15 kHz, played an octave higher, cannot be there at 48 kHz. It must not come back as another sound.
        let zone = Zone { low: 0, high: 127, pitch: 6000, ..Zone::default() };
        let loaded = ready(made(false, vec![(vec![wave(15000.0, 48000, 48000)], 48000, Marks::default(), zone)]));
        let mut sampler = Sampler::new(48000.0);
        sampler.press(&loaded, 72, 0.0, 1.0);
        let sides = play(&mut sampler, 20000, 256, 0.0);
        let peak = sides[0][500..].iter().fold(0f32, |peak, sample| peak.max(sample.abs()));
        assert!(peak < 0.5 * LEVEL * 0.0005, "{peak}");
    }

    #[test]
    fn a_drum_rings_until_its_end_as_it_was_recorded() {
        let hit: Vec<f32> = (0..9000).map(|index| (index as f32 * 0.7).sin() * (-(index as f32) / 2000.0).exp()).collect();
        let soft: Vec<f32> = hit.iter().map(|sample| sample * 0.3).collect();
        let zone = |key: u8, stroke: Option<u8>, volume: f32, pan: f32| Zone { low: key, high: key, stroke, volume, pan, ..Zone::default() };
        let loaded = ready(made(true, vec![(vec![hit.clone(), soft.clone()], 48000, Marks { pitch: None, around: Some((100, 9000)) }, zone(36, Some(1), 0.0, 0.0)), (vec![hit.clone()], 48000, Marks::default(), zone(38, None, -6.0, 0.5))]));
        let mut sampler = Sampler::new(48000.0);
        sampler.press(&loaded, 36, -50.0, 0.5);
        sampler.release(36, false);
        let sides = play(&mut sampler, 10000, 100, 200.0);
        for (side, came) in sides.iter().zip([&hit, &soft]) {
            assert!(side.iter().zip(came).all(|(heard, sample)| (heard - sample * 0.5 * LEVEL).abs() < 1e-6));
            assert!(side[9000..].iter().all(|sample| *sample == 0.0));
        }
        sampler.press(&loaded, 38, 0.0, 1.0);
        let sides = play(&mut sampler, 10000, 256, 0.0);
        let (left, right) = (sides[0][3], sides[1][3]);
        assert!((left * 2.0 - right).abs() < 1e-6 && (right - hit[3] * LEVEL * 0.501187).abs() < 1e-5);
        sampler.press(&loaded, 37, 0.0, 1.0);
        assert!(play(&mut sampler, 1000, 256, 0.0)[0].iter().all(|sample| *sample == 0.0));
        // The band: a tek that was recorded is also its soft one, and there is no dum.
        assert_eq!([0, 1, 2, 3, 4].map(|drum| sampler.strike(&loaded, drum, 1.0)), [false, true, true, true, false]);
        sampler.quiet();
        play(&mut sampler, 48000, 256, 0.0);
        assert_eq!(Arc::strong_count(&loaded), 1);
    }

    #[test]
    fn an_instrument_of_many_long_sounds_takes_a_small_part_of_the_time() {
        let sounds = (0..8).map(|index| (vec![wave(200.0, 44100, 44100); 2], 44100, Marks { pitch: None, around: Some((100, 44000)) }, Zone { low: index * 16, high: index * 16 + 15, pitch: 4300 + index as i32 * 1200, ..Zone::default() })).collect();
        let loaded = ready(made(false, sounds));
        let mut sampler = Sampler::new(48000.0);
        for key in 0..PLAYERS as u8 {
            sampler.press(&loaded, 40 + key, -50.0, 0.7);
        }
        // The best of ten parts: the others tell what else this computer did meanwhile.
        let part = (0..10).fold(f64::MAX, |best, _| {
            let began = std::time::Instant::now();
            play(&mut sampler, 48000 / 5, 128, 10.0);
            best.min(began.elapsed().as_secs_f64() * 5.0)
        });
        println!("{:.1}% of one processor", part * 100.0);
        assert!(part < 0.4, "{part}");
    }

    #[test]
    fn what_is_missing_is_left_out_and_what_is_known_is_not_read_again() {
        let zone = |key: u8| Zone { low: key, high: key + 11, pitch: key as i32 * 100, ..Zone::default() };
        let (mut own, folder) = made(false, vec![(vec![wave(200.0, 48000, 4800)], 48000, Marks::default(), zone(48)), (vec![wave(400.0, 48000, 4800)], 48000, Marks::default(), zone(60))]);
        let first = Arc::new(Loaded::new(&own, &[]).0);
        std::fs::remove_dir_all(folder).unwrap();
        own.instrument.zones[0].volume = -6.0;
        own.instrument.zones.push(Zone { sound: "gone".into(), ..zone(72) });
        let (second, missing) = Loaded::new(&own, std::slice::from_ref(&first));
        assert_eq!((second.areas.len(), missing), (2, 1));
        assert!(second.areas.iter().zip(&first.areas).all(|(one, two)| Arc::ptr_eq(&one.samples, &two.samples)));
        assert_eq!((second.keys[47], second.keys[48], second.keys[60], second.keys[72]), (None, Some(0), Some(1), None));
        for wrong in [Zone { low: 60, high: 59, ..Zone::default() }, Zone { high: 128, ..Zone::default() }, Zone { volume: f32::NAN, ..Zone::default() }, Zone { pan: 1.1, ..Zone::default() }, Zone { pitch: -1, ..Zone::default() }, Zone { stroke: Some(8), ..Zone::default() }, Zone { name: "x".repeat(101), ..Zone::default() }] {
            assert!(!Instrument { zones: vec![wrong], ..Instrument::default() }.valid());
        }
    }
}
