//! One sound of the library, made ready for keys or drums: cut, faded, louder, higher, and with a part that goes round
//! for as long as a key is held. The sound that it is made of stays as it came.

use crate::dsp::{Between, product};
use crate::files::{self, Sound};
use crate::wav::{self, Marks};
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;
use std::fs::File;
use std::path::Path;

/// Longer ones are cut in a song. More would only be slow to draw.
pub const LONGEST: u64 = 120;
/// Keys and drums do not need more, and a KORG does not take more.
pub const RATE: u32 = 48000;
/// So much of the wave is compared before and after the place where the sound goes back.
const WINDOW: f32 = 0.04;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Shape {
    pub start: u64, // frames of the sound as it came
    pub end: u64,
    pub around: Option<(u64, u64)>, // from the second place it goes back to the first one, for as long as the key is held
    pub cross: f32,                 // milliseconds in which the end of the round turns into its beginning
    pub fade_in: f32,               // milliseconds
    pub fade_out: f32,
    pub gain: f32,          // decibels
    pub cents: i32,         // higher, and shorter, like a tape that runs faster
    pub pitch: Option<i32>, // of the sound as it came, in cents. 6000 is middle C
}

impl Shape {
    pub fn valid(&self, frames: usize) -> bool {
        let round = self.around.is_none_or(|(from, to)| self.start <= from && from + 16 <= to && to <= self.end);
        round
            && self.start + 16 <= self.end
            && self.end <= frames as u64
            && (0.0..=5000.0).contains(&self.cross)
            && [self.fade_in, self.fade_out].iter().all(|fade| (0.0..=120_000.0).contains(fade))
            && (-60.0..=60.0).contains(&self.gain)
            && (-2400..=2400).contains(&self.cents)
            && self.pitch.is_none_or(|pitch| (0..=12_700).contains(&pitch))
    }
}

/// Reads a sound of the library, and what its file says about its pitch and its round.
pub fn open(path: &Path) -> Result<(Sound, Marks), &'static str> {
    let (kind, file) = (path.extension().and_then(|kind| kind.to_str()).unwrap_or(""), || File::open(path).map_err(|_| "file_missing"));
    let sound = files::load(file()?, kind, RATE, LONGEST).map_err(|error| if error == "too_long" { "sample_long" } else { error })?;
    let marks = if kind == "wav" { wav::marks(path).unwrap_or_default() } else { Marks::default() };
    let around = match marks.around {
        // The file counts at its own sample rate.
        Some((from, to)) => {
            let scale = sound.rate as f64 / files::measure(file()?, kind)?.1.unwrap_or(sound.rate) as f64;
            let place = |frame: u64| (frame as f64 * scale).round() as u64;
            Some((place(from), place(to).min(sound.frames() as u64))).filter(|(from, to)| from + 16 <= *to)
        }
        None => None,
    };
    Ok((sound, Marks { around, ..marks }))
}

/// So many frames from a place on, at another speed.
pub fn at_speed(side: &[f32], from: usize, step: f64, count: usize) -> Vec<f32> {
    if step == 1.0 {
        return side[from..from + count].to_vec();
    }
    let between = Between::new((32.0 * step.max(1.0)).ceil() as usize, (1.0 / step).min(1.0) * 0.96);
    let (mut weights, mut around) = (vec![0.0; between.side * 2], vec![0.0; between.side * 2]);
    (0..count)
        .map(|index| {
            let place = from as f64 + index as f64 * step;
            between.weights(place.fract(), &mut weights);
            // What is next to a cut is known, and beyond the ends of the file there is silence.
            let first = place as i64 - between.side as i64 + 1;
            match usize::try_from(first).ok().and_then(|first| side.get(first..first + weights.len())) {
                Some(here) => product(here, &weights),
                None => {
                    for (tap, sample) in around.iter_mut().enumerate() {
                        *sample = usize::try_from(first + tap as i64).ok().and_then(|at| side.get(at)).copied().unwrap_or(0.0);
                    }
                    product(&around, &weights)
                }
            }
        })
        .collect()
}

/// The sound as it was shaped, and what its file has to say about it.
pub fn render(sound: &Sound, shape: &Shape) -> (Sound, Marks) {
    // The round has to be a whole number of frames. So the speed gives way, by less than anybody hears.
    let mut step = (shape.cents as f64 / 1200.0).exp2();
    let round = shape.around.map(|(from, to)| {
        let frames = ((to - from) as f64 / step).round().max(1.0);
        step = (to - from) as f64 / frames;
        frames as usize
    });
    let start = shape.start as usize;
    let around = shape.around.zip(round).map(|((from, _), round)| {
        let from = ((from - shape.start) as f64 / step).round() as usize;
        (from, from + round)
    });
    // What comes after the round is never heard.
    let count = around.map_or(((shape.end - shape.start) as f64 / step).round() as usize, |(_, to)| to).max(1);
    let mut sides: Vec<Vec<f32>> = sound.sides.iter().map(|side| at_speed(side, start, step, count)).collect();
    let frames = |milliseconds: f32| (milliseconds / 1000.0 * sound.rate as f32).round() as usize;
    if let Some((from, to)) = around {
        // Just before it goes back, the sound turns into what is just before the place it goes to.
        let cross = frames(shape.cross).min(from).min(to - from);
        let pairs = || sides.iter().map(|side| (&side[to - cross..to], &side[from - cross..from]));
        let [both, one, two] = pairs().fold([0f64; 3], |[both, one, two], (a, b)| [both + product(a, b) as f64, one + product(a, a) as f64, two + product(b, b) as f64]);
        // Two waves that are the same add up to one, and two that have nothing in common need more of each.
        let same = if one * two > 0.0 { (both / (one * two).sqrt()).clamp(0.0, 1.0) as f32 } else { 1.0 };
        for side in &mut sides {
            for index in 0..cross {
                let new = (index as f32 + 0.5) / cross as f32;
                let old = 1.0 - new;
                let sum = (old * old + new * new + 2.0 * same * old * new).sqrt();
                side[to - cross + index] = (side[to - cross + index] * old + side[from - cross + index] * new) / sum;
            }
        }
    }
    // Every cut has a short fade, or it would click.
    let cut = |here: bool, milliseconds: f32| if here { milliseconds } else { 0.0 };
    let rise = frames(shape.fade_in.max(cut(shape.start > 0, 0.5))).min(around.map_or(count, |(from, _)| from));
    let fall = if around.is_some() { 0 } else { frames(shape.fade_out.max(cut(shape.end < sound.frames() as u64, 3.0))).min(count) };
    let (gain, bend) = (10f32.powf(shape.gain / 20.0), |index: usize, length: usize| (PI / 2.0 * (index as f32 + 0.5) / length as f32).sin().powi(2));
    for side in &mut sides {
        side[..rise].iter_mut().enumerate().for_each(|(index, sample)| *sample *= bend(index, rise));
        side[count - fall..].iter_mut().rev().enumerate().for_each(|(index, sample)| *sample *= bend(index, fall));
        if shape.gain != 0.0 {
            side.iter_mut().for_each(|sample| *sample *= gain);
        }
    }
    let pitch = shape.pitch.map(|pitch| (pitch + (step.log2() * 1200.0).round() as i32).clamp(0, 12_700));
    (Sound { rate: sound.rate, sides }, Marks { pitch, around: around.map(|(from, to)| (from as u64, to as u64)) })
}

// ---------------------------------------------------------------- listening to it

/// How loud every hundredth of a second is.
fn loudness(sound: &Sound) -> Vec<f32> {
    let step = sound.rate as usize / 100;
    (0..sound.frames().div_ceil(step))
        .map(|index| {
            let power: f32 = sound.sides.iter().map(|side| &side[index * step..((index + 1) * step).min(side.len())]).map(|part| product(part, part) / part.len() as f32).sum();
            (power / sound.sides.len() as f32).sqrt()
        })
        .collect()
}

/// The louder one of both sides. Together they could be silent.
fn louder(sound: &Sound) -> &[f32] {
    sound.sides.iter().max_by(|one, two| product(one, one).total_cmp(&product(two, two))).map_or(&[], |side| side)
}

/// The sums of the squares up to every sample.
fn powers(side: &[f32]) -> Vec<f64> {
    let mut sum = 0.0;
    std::iter::once(0.0)
        .chain(side.iter().map(|sample| {
            sum += (*sample as f64).powi(2);
            sum
        }))
        .collect()
}

/// The pitch of a sound that keeps one, in cents, from a frame up to another one.
pub fn pitch(sound: &Sound, start: usize, end: usize) -> Option<f32> {
    let side = &louder(sound)[start..end];
    let rate = sound.rate as f32;
    // From the lowest A of a piano to its highest C. A very short sound cannot be very low.
    let longest = ((rate / 26.0) as usize).min(side.len() / 3);
    let (shortest, window) = ((rate / 4400.0) as usize, (longest * 2).min(side.len() - longest - 1));
    if longest < shortest + 8 {
        return None;
    }
    let power = powers(side);
    let loud = |at: usize| power[at + window] - power[at];
    let room = side.len() - longest - window;
    let places: Vec<usize> = (0..24).map(|index| room * index / 24).collect();
    let most = places.iter().map(|at| loud(*at)).fold(0.0, f64::max);
    let mut found: Vec<f32> = vec![];
    let heard: Vec<usize> = places.into_iter().filter(|at| loud(*at) > most * 0.02 && loud(*at) > window as f64 * 1e-9).collect();
    for at in &heard {
        let here = &side[*at..at + window];
        let same: Vec<f32> = (0..=longest).map(|lag| (2.0 * product(here, &side[at + lag..at + lag + window]) as f64 / (loud(*at) + loud(at + lag))) as f32).collect();
        let tops: Vec<usize> = (shortest..longest).filter(|lag| same[*lag] > 0.0 && same[*lag] > same[lag - 1] && same[*lag] >= same[lag + 1]).collect();
        let highest = tops.iter().map(|lag| same[*lag]).fold(0.0, f32::max);
        // The first one that is nearly the highest: twice and three times as long fits as well.
        let Some(first) = tops.iter().copied().find(|lag| same[*lag] > highest * 0.94).filter(|_| highest > 0.8) else { continue };
        let top = |lag: usize| lag as f32 + crate::tune::top(same[lag - 1], same[lag], same[lag + 1]).0;
        // Many periods say it more exactly than one.
        let mut period = top(first);
        for times in 2.. {
            let about = (period * times as f32).round() as usize;
            if about + 2 >= longest {
                break;
            }
            let near = (about - 2..=about + 2).max_by(|one, two| same[*one].total_cmp(&same[*two])).unwrap();
            if same[near] < highest * 0.9 || same[near] < same[near - 1] || same[near] < same[near + 1] {
                break;
            }
            period = top(near) / times as f32;
        }
        found.push(crate::tune::cents(rate / period));
    }
    found.sort_by(f32::total_cmp);
    let middle = *found.get(found.len() / 2)?;
    // What has a pitch has the same one most of the time.
    let agree = found.iter().filter(|cents| (*cents - middle).abs() < 60.0).count();
    (agree * 2 > heard.len()).then_some(middle)
}

/// How well the sound goes back from one place to another: 1 is without any difference.
struct Seams<'a> {
    sides: Vec<(&'a [f32], Vec<f64>)>,
    window: usize,
}

impl<'a> Seams<'a> {
    fn new(sides: &'a [Vec<f32>], window: usize) -> Self {
        Seams { sides: sides.iter().map(|side| (side.as_slice(), powers(side))).collect(), window }
    }

    /// The first and the last place that have enough around them to be compared.
    fn room(&self) -> (usize, usize) {
        (self.window / 2, (self.sides[0].0.len() + self.window / 2).saturating_sub(self.window))
    }

    fn alike(&self, from: usize, to: usize) -> f32 {
        let (one, two, window) = (from - self.window / 2, to - self.window / 2, self.window);
        let (mut both, mut power) = (0.0, 0.0);
        for (side, powers) in &self.sides {
            both += product(&side[one..one + window], &side[two..two + window]) as f64;
            power += powers[one + window] - powers[one] + powers[two + window] - powers[two];
        }
        if power > 0.0 { (2.0 * both / power) as f32 } else { 0.0 }
    }

    /// The best place to go back to, out of many.
    fn best(&self, places: impl Iterator<Item = usize>, to: usize, worth: impl Fn(usize) -> f32) -> Option<(usize, f32)> {
        places.map(|from| (from, self.alike(from, to) + worth(from))).max_by(|one, two| one.1.total_cmp(&two.1))
    }
}

/// Finds where the sound can go round without being noticed: near the places that were chosen, or anywhere. Gives back
/// how alike the sound is at both places, from 0 to 1.
pub fn smooth(sound: &Sound, shape: &Shape) -> Option<((u64, u64), f32)> {
    let (start, end, rate) = (shape.start as usize, shape.end as usize, sound.rate as usize);
    let window = ((WINDOW * rate as f32) as usize).min((end - start) / 4);
    let seams = Seams::new(&sound.sides, window);
    let (first, last) = seams.room();
    let (first, last) = (first.max(start), last.min(end));
    let near = |from: usize, to: usize, reach: usize, steps: usize| -> Option<(usize, usize, f32)> {
        // A little earlier or later the sound may fit much better.
        (0..=steps * 2)
            .map(|index| (to + reach * index / steps.max(1)).saturating_sub(reach))
            .filter(|to| (first..=last).contains(to))
            .filter_map(|to| {
                let places = from.saturating_sub(reach).max(first)..=(from + reach).min(to.saturating_sub(16));
                seams.best(places, to, |_| 0.0).map(|(from, alike)| (from, to, alike))
            })
            .max_by(|one, two| one.2.total_cmp(&two.2))
    };
    let result = match shape.around {
        Some((from, to)) => near(from as usize, to as usize, (rate / 33).min((to - from) as usize / 2), 6),
        None => {
            // Where the sound holds itself: after it has begun and before it fades.
            let loud = &loudness(sound)[start * 100 / rate..(end * 100).div_ceil(rate)];
            let most = loud.iter().copied().fold(0.0, f32::max);
            let begins = loud.iter().position(|level| *level > most * 0.7).unwrap_or(0);
            let holds = |part: f32| loud.iter().rposition(|level| *level > most * part).unwrap_or(0).max(begins);
            // A string that was plucked never holds itself. It goes round where it is nearly gone.
            let ends = if holds(0.4) - begins > 25 { holds(0.4) } else { holds(0.04) };
            let place = |hundredths: usize| start + hundredths * rate / 100;
            let (begins, ends) = (place(begins + (ends - begins) / 10).max(first), place(ends).min(last));
            if ends < begins + window {
                return None;
            }
            // First roughly, with fewer samples, and then exactly.
            let skip = (rate / 12000).max(1);
            let thin: Vec<Vec<f32>> = sound.sides.iter().map(|side| side.chunks(skip).map(|part| part.iter().sum::<f32>() / part.len() as f32).collect()).collect();
            let rough = Seams::new(&thin, window / skip);
            let (low, high) = rough.room();
            let long = |frames: usize| 0.05 * (frames as f32 * skip as f32 / rate as f32 / 0.5).log2().min(0.0);
            let mut found: Vec<(usize, usize, f32)> = (0..8)
                .filter_map(|index| {
                    let to = ((ends - (ends - begins) / 3 * index / 8) / skip).clamp(low, high);
                    let least = (begins / skip).max(low).max(to.saturating_sub(4 * rate / skip));
                    let (from, worth) = rough.best(least..to.saturating_sub(rate / 50 / skip), to, |from| long(to - from))?;
                    Some((from * skip, to * skip, worth))
                })
                .collect();
            found.sort_by(|one, two| two.2.total_cmp(&one.2));
            found.truncate(3);
            found.into_iter().filter_map(|(from, to, _)| near(from, to, skip * 2, 2)).max_by(|one, two| one.2.total_cmp(&two.2))
        }
    };
    result.map(|(from, to, alike)| ((from as u64, to as u64), alike.clamp(0.0, 1.0)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    const HERE: u32 = 48000;

    fn tone(hertz: f32, seconds: f32, level: impl Fn(f32) -> f32) -> Vec<f32> {
        (0..(seconds * HERE as f32) as usize)
            .map(|index| {
                let time = index as f32 / HERE as f32;
                (1..=6).map(|number| (TAU * ((hertz * number as f32 * time) as f64 % 1.0) as f32).sin() / (number * number) as f32).sum::<f32>() * 0.4 * level(time)
            })
            .collect()
    }

    fn sound(sides: Vec<Vec<f32>>) -> Sound {
        Sound { rate: HERE, sides }
    }

    fn whole(sound: &Sound) -> Shape {
        Shape { end: sound.frames() as u64, ..Shape::default() }
    }

    /// The largest step from one sample to the next one.
    fn roughest(side: &[f32]) -> f32 {
        side.windows(2).map(|pair| (pair[1] - pair[0]).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn nothing_changes_when_nothing_was_asked_for() {
        let sound = sound(vec![tone(220.0, 0.5, |_| 1.0), tone(330.0, 0.5, |_| 0.5)]);
        assert_eq!(render(&sound, &whole(&sound)), (sound.clone(), Marks::default()));
        for wrong in [
            Shape { end: 24001, ..Shape::default() },
            Shape { start: 23990, ..whole(&sound) },
            Shape { around: Some((100, 24001)), ..whole(&sound) },
            Shape { start: 200, around: Some((100, 2000)), ..whole(&sound) },
            Shape { cents: 2401, ..whole(&sound) },
            Shape { gain: f32::NAN, ..whole(&sound) },
        ] {
            assert!(!wrong.valid(sound.frames()), "{wrong:?}");
        }
        assert!(whole(&sound).valid(sound.frames()));
    }

    #[test]
    fn the_pitch_is_found_and_changed() {
        for hertz in [27.5, 41.2, 98.0, 220.0, 440.0, 1046.5, 3520.0] {
            let sound = sound(vec![tone(hertz, 1.0, |time| (-3.0 * time).exp())]);
            let heard = pitch(&sound, 0, sound.frames()).unwrap_or_else(|| panic!("{hertz} is not heard"));
            assert!((heard - crate::tune::cents(hertz)).abs() < 2.0, "{hertz}: {heard}");
            for cents in [-1200, -350, 50, 700] {
                let (changed, marks) = render(&sound, &Shape { cents, pitch: Some(heard.round() as i32), ..whole(&sound) });
                assert!((changed.frames() as f64 - 48000.0 / (cents as f64 / 1200.0).exp2()).abs() < 1.0);
                assert_eq!(marks.pitch, Some(heard.round() as i32 + cents));
                if hertz * (cents as f32 / 1200.0).exp2() > 27.0 && hertz * (cents as f32 / 1200.0).exp2() < 4300.0 {
                    let again = pitch(&changed, 0, changed.frames()).unwrap();
                    assert!((again - heard - cents as f32).abs() < 2.0, "{hertz} by {cents}: {again}");
                }
            }
        }
        // A noise and a stroke have no pitch.
        let mut dice = 1u32;
        let noise = (0..48000)
            .map(|_| {
                dice = dice.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (dice >> 16) as f32 / 65536.0 - 0.5
            })
            .collect();
        let noise = sound(vec![noise]);
        assert_eq!(pitch(&noise, 0, 48000), None);
        assert_eq!(pitch(&sound(vec![vec![0.0; 48000]]), 0, 48000), None);
        assert_eq!(pitch(&noise, 0, 40), None);
    }

    #[test]
    fn a_round_is_not_heard() {
        // A tone that shakes and slowly gets softer, like a violin.
        let shaking = |time: f32| 1.0 - 0.2 * time + 0.05 * (TAU * 5.0 * time).sin();
        let sound = sound(vec![tone(311.13, 3.0, shaking), tone(311.13, 3.0, |time| shaking(time) * 0.5)]);
        let ((from, to), alike) = smooth(&sound, &whole(&sound)).unwrap();
        assert!(alike > 0.97 && to - from > 12000, "{from} to {to}: {alike}");
        // Handles that were put anywhere move a little, to where it fits. There the tone is softer at the end, by a quarter.
        let rough = Shape { around: Some((30_000, 90_050)), cross: 20.0, ..whole(&sound) };
        let ((from, to), alike) = smooth(&sound, &rough).unwrap();
        assert!(alike > 0.96 && from.abs_diff(30_000) < 1500 && to.abs_diff(90_050) < 1500, "{from} to {to}: {alike}");
        let turns = |shape: &Shape| {
            let (made, marks) = render(&sound, shape);
            let (from, to) = marks.around.unwrap();
            assert_eq!(made.frames() as u64, to);
            made.sides.iter().map(|side| [&side[..], &side[from as usize..], &side[from as usize..]].concat()).collect::<Vec<_>>()
        };
        for cents in [0, 37, -500, 1200] {
            let smoothed = turns(&Shape { around: Some((from, to)), cents, ..rough.clone() });
            let (plain, _) = render(&sound, &Shape { cents, ..whole(&sound) });
            for (side, plain) in smoothed.iter().zip(&plain.sides) {
                assert!(roughest(side) < roughest(plain) * 1.02, "{cents}: {} {}", roughest(side), roughest(plain));
            }
        }
        // Where it does not fit it would click, and turning slowly from one to the other helps.
        let half = 48000.0 / 311.13 / 2.0;
        let wrong = Shape { around: Some((from, to + half as u64)), cross: 0.0, ..rough.clone() };
        let (click, plain) = (roughest(&turns(&wrong)[0]), roughest(&sound.sides[0]));
        assert!(roughest(&turns(&Shape { cross: 30.0, ..wrong })[0]) < plain * 1.1 && click > plain * 1.5, "{click} {plain}");
    }

    #[test]
    fn a_plucked_string_goes_round_where_it_is_soft() {
        let sound = sound(vec![[vec![0.0; 4800], tone(146.83, 2.5, |time| (-4.0 * time).exp()), vec![0.0; 24000]].concat()]);
        let ((from, to), alike) = smooth(&sound, &whole(&sound)).unwrap();
        assert!(alike > 0.9 && from > 9600 && to < 4800 + 48000 + 4800, "{from} to {to}: {alike}");
        assert_eq!(smooth(&self::sound(vec![vec![0.0; 100]]), &Shape { end: 100, ..Shape::default() }), None);
    }

    #[test]
    fn cuts_fades_and_loudness() {
        let sound = sound(vec![vec![0.5; 48000]]);
        let (cut, _) = render(&sound, &Shape { start: 100, end: 47000, gain: -6.0206, ..Shape::default() });
        let side = &cut.sides[0];
        assert_eq!(side.len(), 46900);
        assert!(side[0] < 0.01 && (side[24] - 0.25).abs() < 1e-4 && (side[46755] - 0.25).abs() < 1e-4 && side[46899] < 0.01);
        let (faded, _) = render(&sound, &Shape { fade_in: 100.0, fade_out: 500.0, ..whole(&sound) });
        let side = &faded.sides[0];
        assert!((side[2400] - 0.25).abs() < 1e-3 && side[4800] == 0.5 && side[24000 - 1] == 0.5 && (side[36000] - 0.25).abs() < 1e-3 && side[47999] < 1e-4);
    }
}
