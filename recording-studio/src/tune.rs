//! Pitch and time of one voice: what was sung, as notes, and the same recording with some of the notes moved.
//! Nothing here knows a scale. Where a note belongs is decided on the page, by the people who hear it.

use std::io;

use serde::{Deserialize, Serialize};

/// The curve has a point for every hundredth of a second, like the drawing of a recording.
pub const STEPS: usize = 100;
/// The range of a voice in hertz: from the lowest bass to a child's highest notes.
const RANGE: [f32; 2] = [60.0, 1200.0];
/// Longer than any song. More would only fill the memory.
pub const LONGEST: i64 = 20 * 60;

/// Pitch is counted in hundredths of a semitone. 6900 is the A of 440 hertz, 6000 is middle C.
fn cents(hertz: f32) -> f32 {
    6900.0 + 1200.0 * (hertz / 440.0).log2()
}

fn hertz(cents: f32) -> f32 {
    440.0 * ((cents - 6900.0) / 1200.0).exp2()
}

/// Where the sound comes from. What is before the beginning and after the end is silence.
pub trait Sound {
    fn frames(&self) -> i64;
    fn read(&mut self, from: i64, left: &mut [f32], right: &mut [f32]) -> io::Result<()>;
}

/// One note as it was sung, and what becomes of it. from and to are steps of the curve, pitch and shift cents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "Short", into = "Short")]
pub struct Note {
    pub from: u32,
    pub to: u32,
    pub pitch: i32,
    pub swing: i32,  // how far its vibrato goes to each side
    pub slide: bool, // on the way from one note to another: it goes along with them
    pub shift: i32,
    pub steady: i32, // 0 to 100: how much of its slow drifting is taken out. The vibrato stays
    pub moved: i32,  // milliseconds
    pub hand: u8,    // what was set by hand, 1 its pitch and 2 its place, so that the page leaves that alone when it moves all the others
}

/// A song has hundreds of notes, and they travel with the project.
type Short = (u32, u32, i32, i32, bool, i32, i32, i32, u8);

impl From<Short> for Note {
    fn from((from, to, pitch, swing, slide, shift, steady, moved, hand): Short) -> Self {
        Note { from, to, pitch, swing, slide, shift, steady, moved, hand }
    }
}

impl From<Note> for Short {
    fn from(note: Note) -> Self {
        (note.from, note.to, note.pitch, note.swing, note.slide, note.shift, note.steady, note.moved, note.hand)
    }
}

/// What the page was set to when a plan was made, so that it is set to the same when somebody opens it again. The
/// studio itself does nothing with it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wishes {
    pub scale: String,
    pub root: u8, // from C
    pub tuning: u16, // where the A is, in Hz. 0 is the usual 440
    pub near: u8, // 0 to 100: how near the notes come to the scale
    pub own: bool, // the scale as this singer sings it
    pub grid: u8, // notes in a beat, 0 for none
    pub time: u8, // 0 to 100: how near they come to the beat
}

impl Wishes {
    pub fn valid(&self) -> bool {
        self.scale.len() <= 20 && self.scale.bytes().all(|byte| byte.is_ascii_lowercase()) && self.root < 12 && (self.tuning == 0 || (400..=480).contains(&self.tuning)) && self.near <= 100 && self.grid <= 16 && self.time <= 100
    }
}

/// Whether a plan makes sense for a take of so many steps.
pub fn sound_plan(plan: &[Note], steps: i64) -> bool {
    plan.len() <= 10_000
        && plan.windows(2).all(|pair| pair[0].to <= pair[1].from)
        && plan.iter().all(|note| {
            note.from < note.to && i64::from(note.to) <= steps && (0..=12_000).contains(&note.pitch) && (0..=1200).contains(&note.swing) && (-1200..=1200).contains(&note.shift) && (0..=100).contains(&note.steady) && (-1000..=1000).contains(&note.moved) && note.hand < 4
        })
}

pub struct Voice {
    /// The pitch, or 0 where nothing was sung.
    pub curve: Vec<f32>,
    /// The same without the vibrato.
    pub calm: Vec<f32>,
    pub notes: Vec<Note>,
}

// ---------------------------------------------------------------- the curve

/// The sum of the products, eight at a time, which the processor does at once.
fn product(first: &[f32], second: &[f32]) -> f32 {
    let mut sums = [0.0; 8];
    let (a, b) = (first.chunks_exact(8), second.chunks_exact(8));
    let rest: f32 = a.remainder().iter().zip(b.remainder()).map(|(x, y)| x * y).sum();
    for (a, b) in a.zip(b) {
        for lane in 0..8 {
            sums[lane] += a[lane] * b[lane];
        }
    }
    sums.iter().sum::<f32>() + rest
}

/// How alike two pieces are: 1 is the same wave, 0 is nothing in common.
fn alike(first: &[f32], second: &[f32]) -> f32 {
    let power = product(first, first) as f64 * product(second, second) as f64;
    if power < 1e-18 { 0.0 } else { product(first, second) / power.sqrt() as f32 }
}

/// Where the top of a curve through three points is, from the middle one, and how high.
fn top(before: f32, here: f32, after: f32) -> (f32, f32) {
    let bend = before - 2.0 * here + after;
    if bend >= -1e-9 {
        return (0.0, here);
    }
    let place = (0.5 * (before - after) / bend).clamp(-0.5, 0.5);
    (place, here - 0.25 * (before - after) * place)
}

/// Keeps the harmonics that a voice is followed by, and takes away the hiss above them.
struct Soft {
    taps: Vec<f32>,
    skip: usize, // every so many samples one is enough
}

impl Soft {
    fn new(rate: u32) -> Self {
        let skip = (rate as f32 / 12000.0).round().max(1.0) as usize;
        let half = 6 * skip as i32;
        let edge = 4500.0 / rate as f32;
        let mut taps: Vec<f32> = (-half..=half)
            .map(|at| {
                let angle = std::f32::consts::PI * at as f32;
                let wave = if at == 0 { 2.0 * edge } else { (2.0 * edge * angle).sin() / angle };
                wave * (0.5 + 0.5 * (angle / (half + 1) as f32).cos())
            })
            .collect();
        let sum: f32 = taps.iter().sum();
        taps.iter_mut().for_each(|tap| *tap /= sum);
        Soft { taps, skip }
    }

    /// The result is shorter by the taps on both sides together.
    fn run(&self, samples: &[f32]) -> Vec<f32> {
        samples.windows(self.taps.len()).map(|window| product(window, &self.taps)).collect()
    }
}

/// One guess of the pitch at one moment: octaves above one hertz, and how sure it is.
#[derive(Clone, Copy)]
struct Guess {
    octave: f32,
    sure: f32,
}

const GUESSES: usize = 7;
const EDGE: usize = 8; // steps at the beginning and the end of a sound in which it may not be clear yet

/// Both sides of a piece as one, softened, from `from` on.
fn piece(sound: &mut dyn Sound, soft: &Soft, from: i64, length: usize) -> io::Result<Vec<f32>> {
    let edge = soft.taps.len() / 2;
    let (mut left, mut right) = (vec![0.0; length + 2 * edge], vec![0.0; length + 2 * edge]);
    sound.read(from - edge as i64, &mut left, &mut right)?;
    left.iter_mut().zip(&right).for_each(|(left, right)| *left = (*left + right) / 2.0);
    Ok(soft.run(&left))
}

/// The guesses for one moment. full: the sound around it, thin: every so many samples of it.
fn guesses(full: &[f32], thin: &[f32], power: &[f64], middle: usize, skip: usize, rate: f32) -> Vec<Guess> {
    let slow = rate / skip as f32;
    let (shortest, longest) = ((slow / RANGE[1]) as usize - 1, (slow / RANGE[0]) as usize + 1);
    let centre = middle / skip;
    let mut same = vec![0.0; longest + 2];
    for lag in shortest - 1..=longest + 1 {
        let window = (2 * lag).clamp(120, 300);
        let start = centre - (window + lag) / 2;
        let loud = (power[start + window] - power[start]) * (power[start + lag + window] - power[start + lag]);
        if loud > 1e-16 {
            same[lag] = product(&thin[start..start + window], &thin[start + lag..start + lag + window]) / loud.sqrt() as f32;
        }
    }
    let mut found: Vec<Guess> = (shortest..=longest)
        .filter(|lag| same[*lag] > 0.3 && same[*lag] > same[*lag - 1] && same[*lag] >= same[*lag + 1])
        .map(|lag| {
            let (more, sure) = top(same[lag - 1], same[lag], same[lag + 1]);
            // Twice as long fits as well, and is never what was sung.
            let octave = (slow / (lag as f32 + more)).log2();
            Guess { octave, sure: sure.min(1.0) + 0.03 * (octave - RANGE[0].log2()) }
        })
        .collect();
    found.sort_by(|first, second| second.sure.total_cmp(&first.sure));
    found.truncate(GUESSES);
    for guess in &mut found {
        // The exact length of a period, at the full rate and over several of them.
        let period = rate / guess.octave.exp2();
        let (window, times) = ((1.5 * period).clamp(rate * 0.006, rate * 0.016) as usize, (rate * 0.006 / period).max(1.0).floor());
        let (long, reach) = ((period * times).round() as usize, skip + times as usize);
        let start = middle - (window + long) / 2;
        let here = &full[start..start + window];
        let near: Vec<f32> = (long - reach..=long + reach).map(|lag| alike(here, &full[start + lag..start + lag + window])).collect();
        let best = (1..near.len() - 1).max_by(|first, second| near[*first].total_cmp(&near[*second])).unwrap();
        if near[best] > near[best - 1] && near[best] >= near[best + 1] {
            guess.octave = (rate * times / ((long - reach + best) as f32 + top(near[best - 1], near[best], near[best + 1]).0)).log2();
        }
    }
    found
}

/// The pitch for every step, 0 where there is none, and how loud it is.
fn follow(sound: &mut dyn Sound, rate: u32, going: &mut dyn FnMut(f32) -> io::Result<()>) -> io::Result<(Vec<f32>, Vec<f32>)> {
    let (soft, hop) = (Soft::new(rate), rate as usize / STEPS);
    let steps = (sound.frames() as usize).div_ceil(hop);
    let (mut all, mut loud) = (Vec::with_capacity(steps), Vec::with_capacity(steps));
    let margin = (rate as usize / 20).next_multiple_of(soft.skip);
    for first in (0..steps).step_by(800) {
        going(first as f32 / steps as f32)?;
        let count = (steps - first).min(800);
        let full = piece(sound, &soft, (first * hop) as i64 - margin as i64, count * hop + 2 * margin)?;
        let thin: Vec<f32> = full.iter().step_by(soft.skip).copied().collect();
        let mut power = vec![0.0; thin.len() + 1];
        for (index, sample) in thin.iter().enumerate() {
            power[index + 1] = power[index] + (*sample as f64).powi(2);
        }
        for step in 0..count {
            let middle = margin + step * hop + hop / 2;
            let (centre, side) = (middle / soft.skip, rate as usize / soft.skip / 80);
            loud.push((((power[centre + side] - power[centre - side]) / (2 * side) as f64) as f32).sqrt());
            all.push(guesses(&full, &thin, &power, middle, soft.skip, rate as f32));
        }
    }
    // Singing is far above the noise of a room. What is much softer than the rest of the take was not sung.
    let mut sorted = loud.clone();
    sorted.sort_by(f32::total_cmp);
    let floor = (sorted.get(steps * 19 / 20).copied().unwrap_or(0.0) * 0.01).max(3e-5);
    // The way through the guesses with the fewest jumps. The last place in every row is silence.
    let mut costs = [f32::MAX; GUESSES + 1];
    costs[GUESSES] = 0.0;
    let mut ways: Vec<[u8; GUESSES + 1]> = Vec::with_capacity(steps);
    for step in 0..steps {
        let (mut next, mut way) = ([f32::MAX; GUESSES + 1], [0; GUESSES + 1]);
        let before: &[Guess] = if step == 0 { &[] } else { &all[step - 1] };
        for to in (0..all[step].len()).chain([GUESSES]) {
            let own = match all[step].get(to) {
                Some(guess) => -guess.sure,
                None => -0.55 - 2.0 * (1.0 - loud[step] / floor).max(0.0),
            };
            for from in (0..before.len()).chain([GUESSES]) {
                let jump = match (before.get(from), all[step].get(to)) {
                    (Some(before), Some(now)) => 0.35 * (before.octave - now.octave).abs(),
                    (None, None) => 0.0,
                    _ => 0.14,
                };
                let cost = costs[from] + own + jump;
                if cost < next[to] {
                    (next[to], way[to]) = (cost, from as u8);
                }
            }
        }
        costs = next;
        ways.push(way);
    }
    let mut place = (0..=GUESSES).min_by(|first, second| costs[*first].total_cmp(&costs[*second])).unwrap_or(GUESSES);
    let mut curve = vec![0.0; steps];
    for step in (0..steps).rev() {
        if let Some(guess) = all[step].get(place) {
            curve[step] = cents(guess.octave.exp2());
        }
        place = ways[step][place] as usize;
    }
    // Where a sound begins and where it fades, the pitch can leap away for a moment: that was not sung.
    for (from, to) in runs(&curve) {
        let leaps = |step: &usize| (curve[*step] - curve[*step - 1]).abs() > 120.0;
        let first = (from + 1..to.min(from + EDGE)).rev().find(leaps).unwrap_or(from);
        let last = (to.saturating_sub(EDGE).max(first) + 1..to).find(leaps).unwrap_or(to);
        curve[from..first].fill(0.0);
        curve[last..to].fill(0.0);
    }
    // A click or a breath can look like a voice, but not for long.
    for (from, to) in runs(&curve) {
        if to - from < 4 {
            curve[from..to].fill(0.0);
        }
    }
    Ok((curve, loud))
}

/// The pieces in which something was sung without a break.
fn runs(curve: &[f32]) -> Vec<(usize, usize)> {
    let (mut found, mut from) = (vec![], None);
    for step in 0..=curve.len() {
        match (curve.get(step).is_some_and(|pitch| *pitch > 0.0), from) {
            (true, None) => from = Some(step),
            (false, Some(start)) => {
                found.push((start, step));
                from = None;
            }
            _ => {}
        }
    }
    found
}

// ---------------------------------------------------------------- the notes

/// Takes the vibrato out of one piece of the curve. The second answer is how far it goes, for every step.
fn still(sung: &[f32]) -> (Vec<f32>, Vec<f32>) {
    const WIDE: usize = 38; // about two rounds of a vibrato
    const HALF: f32 = (WIDE - 1) as f32 / 2.0;
    let count = sung.len();
    let (mut wave, mut weight, mut swing) = (vec![0.0; count], vec![0.0f32; count], vec![0.0; count]);
    for from in 0..(count + 1).saturating_sub(WIDE) {
        let part = &sung[from..from + WIDE];
        // Without the straight line through it, what is left of a vibrato is a wave.
        let mean = part.iter().sum::<f32>() / WIDE as f32;
        let along: f32 = part.iter().enumerate().map(|(index, pitch)| (index as f32 - HALF) * (pitch - mean)).sum();
        let slope = along / (0..WIDE).map(|index| (index as f32 - HALF).powi(2)).sum::<f32>();
        let left: Vec<f32> = part.iter().enumerate().map(|(index, pitch)| pitch - mean - slope * (index as f32 - HALF)).collect();
        let mut best = (0.0, 0.0, 0.0, 0.0);
        for rate in 9..=17 {
            let turn = std::f32::consts::TAU * rate as f32 / 2.0 / STEPS as f32;
            let (mut cc, mut ss, mut cs, mut cx, mut sx) = (0.0, 0.0, 0.0, 0.0, 0.0);
            for (index, value) in left.iter().enumerate() {
                let (sine, cosine) = (turn * (index as f32 - HALF)).sin_cos();
                cc += cosine * cosine;
                ss += sine * sine;
                cs += cosine * sine;
                cx += cosine * value;
                sx += sine * value;
            }
            let share = cc * ss - cs * cs;
            let (a, b) = ((cx * ss - sx * cs) / share, (sx * cc - cx * cs) / share);
            if a * cx + b * sx > best.0 {
                best = (a * cx + b * sx, turn, a, b);
            }
        }
        let (_, turn, a, b) = best;
        let fits: Vec<f32> = (0..WIDE).map(|index| turn * (index as f32 - HALF)).map(|angle| a * angle.cos() + b * angle.sin()).collect();
        // How much of the movement the wave explains, in the half where it explains less.
        let explained = [0..WIDE / 2, WIDE / 2..WIDE].map(|half| {
            let (rest, whole) = half.fold((0.0, 1e-6), |(rest, whole), index| (rest + (left[index] - fits[index]).powi(2), whole + left[index].powi(2)));
            1.0 - rest / whole
        });
        let (sure, far) = (explained[0].min(explained[1]), a.hypot(b));
        // Quick steps on the way up or down a scale look like a wave too, but on a steep line.
        if sure < 0.65 || !(10.0..150.0).contains(&far) || slope.abs() * WIDE as f32 > 2.5 * far {
            continue;
        }
        for index in 0..WIDE {
            // Most weight in the middle, where the wave was measured best.
            let trust = (sure - 0.6) * (1.05 - (index as f32 - HALF).abs() / HALF).powi(2);
            wave[from + index] += trust * fits[index];
            swing[from + index] += trust * far;
            weight[from + index] += trust;
        }
    }
    for step in 0..count {
        if weight[step] > 0.0 {
            wave[step] /= weight[step];
            swing[step] /= weight[step];
        }
    }
    let calm: Vec<f32> = sung.iter().zip(&wave).map(|(sung, wave)| sung - wave).collect();
    (smooth(&calm, 1), swing)
}

/// The mean of every step with so many on each side of it.
fn smooth(values: &[f32], side: usize) -> Vec<f32> {
    (0..values.len())
        .map(|step| {
            let side = side.min(step).min(values.len() - 1 - step);
            let near = &values[step - side..=step + side];
            near.iter().sum::<f32>() / near.len() as f32
        })
        .collect()
}

/// A part of the curve that belongs together: from, to, its pitch, and whether it is a slope.
type Part = (usize, usize, f32, bool);

/// Cuts one piece of the curve into level parts and slopes, so that they fit it well and are few.
fn parts(calm: &[f32]) -> Vec<Part> {
    const EACH: f64 = 12_000.0; // what one more part has to save: half a tone over 100 ms, or a quarter over 200
    const SLOPE: f64 = 9_000.0; // and this, to be a slope
    const LEAST: usize = 5;
    const MOST: usize = 1200;
    let count = calm.len();
    let middle = calm.iter().sum::<f32>() / count.max(1) as f32;
    // How much a step counts, and then sums of: that, the value, its square, the place, its square, and both together.
    let mut sums = vec![[0.0f64; 6]; count + 1];
    for (index, value) in calm.iter().enumerate() {
        // The quick way from one note to the next belongs to neither of them.
        let (before, after) = (calm[index.saturating_sub(1)], calm[(index + 1).min(count - 1)]);
        let counts = 1.0 / (1.0 + ((after - before) as f64 / 16.0).powi(2));
        let (value, place) = ((value - middle) as f64, index as f64);
        let own = [1.0, value, value * value, place, place * place, value * place];
        sums[index + 1] = std::array::from_fn(|which| sums[index][which] + counts * own[which]);
    }
    let mut best: Vec<(f64, Part)> = vec![(f64::MAX, (0, 0, 0.0, false)); count + 1];
    best[0].0 = 0.0;
    for to in 1..=count {
        for from in to.saturating_sub(MOST)..to {
            if best[from].0 == f64::MAX || (to - from < LEAST && !(from == 0 && to == count)) {
                continue;
            }
            let [counts, value, square, place, places, both]: [f64; 6] = std::array::from_fn(|which| sums[to][which] - sums[from][which]);
            let level = square - value * value / counts;
            let (wide, lean) = (places - place * place / counts, both - place * value / counts);
            let slope = if wide > 1e-6 { level - lean * lean / wide } else { level };
            // An arch is not a slope, even if a slanting line fits it a little better.
            for (cost, leans) in [(level + EACH, false), (slope + EACH + SLOPE, true)] {
                let cost = best[from].0 + cost;
                if cost < best[to].0 {
                    best[to] = (cost, (from, to, middle + (value / counts) as f32, leans && slope < 0.3 * level));
                }
            }
        }
    }
    let (mut found, mut to) = (vec![], count);
    while to > 0 {
        found.push(best[to].1);
        to = best[to].1.0;
    }
    found.reverse();
    found
}

/// What was sung, as notes.
fn notes(curve: &[f32]) -> (Vec<f32>, Vec<Note>) {
    let (mut all, mut found) = (vec![0.0; curve.len()], vec![]);
    for (start, end) in runs(curve) {
        let (calm, swing) = still(&curve[start..end]);
        for (from, to, pitch, leans) in parts(&calm) {
            let climb = (calm[to - 1] - calm[from]).abs();
            let slide = leans && climb > 60.0 && climb * STEPS as f32 / (to - from) as f32 > 250.0;
            let swing = swing[from..to].iter().sum::<f32>() / (to - from) as f32;
            found.push(Note { from: (start + from) as u32, to: (start + to) as u32, pitch: pitch.round() as i32, swing: swing.round() as i32, slide, ..Note::default() });
        }
        all[start..end].copy_from_slice(&calm);
    }
    (all, found)
}

/// Listens to a whole take. going is told how far it is, and can end it.
pub fn listen(sound: &mut dyn Sound, rate: u32, going: &mut dyn FnMut(f32) -> io::Result<()>) -> io::Result<Voice> {
    let (curve, _) = follow(sound, rate, going)?;
    let (calm, notes) = notes(&curve);
    Ok(Voice { curve, calm, notes })
}

// ---------------------------------------------------------------- the same voice with its notes moved

/// How far every step is moved, in cents.
fn bends(voice: &Voice, plan: &[Note]) -> Vec<f32> {
    let mut all = vec![0.0; voice.curve.len()];
    let mut own = vec![false; voice.curve.len()];
    for note in plan.iter().filter(|note| !note.slide) {
        for step in note.from as usize..(note.to as usize).min(all.len()) {
            if voice.curve[step] > 0.0 {
                all[step] = note.shift as f32 - (voice.calm[step] - note.pitch as f32) * note.steady as f32 / 100.0;
                own[step] = true;
            }
        }
    }
    for (start, end) in runs(&voice.curve) {
        // What is between two notes goes from the one to the other, and what is only beside one goes with it.
        let mut before: Option<usize> = None;
        for step in start..=end {
            if step < end && !own[step] {
                continue;
            }
            let first = before.map_or(start, |before| before + 1);
            let (from, to) = (before.map(|before| all[before]), (step < end).then(|| all[step]));
            for between in first..step {
                let way = (between + 1 - first) as f32 / (step + 1 - first) as f32;
                all[between] = match (from, to) {
                    (Some(from), Some(to)) => from + (to - from) * way,
                    (one, other) => one.or(other).unwrap_or(0.0),
                };
            }
            before = Some(step);
        }
        let soft = smooth(&all[start..end], 3);
        all[start..end].copy_from_slice(&soft);
    }
    all
}

/// Where every moment of the take goes: places in it, in order, and how many frames each of them is moved.
struct Moves(Vec<(f64, f64)>);

impl Moves {
    fn new(voice: &Voice, plan: &[Note], rate: u32, frames: i64) -> Self {
        if plan.iter().all(|note| note.moved == 0) {
            return Moves(vec![]);
        }
        let (step, second) = ((rate as usize / STEPS) as f64, rate as f64);
        let far = |note: &Note| (note.moved as f64 * second / 1000.0).round();
        let mut found = vec![(0.0, 0.0)];
        let mut last: Option<(f64, f64)> = None;
        for (start, end) in runs(&voice.curve) {
            let (from, to) = (start as f64 * step, end as f64 * step);
            let inside: Vec<_> = plan.iter().filter(|note| !note.slide && (start..end).contains(&(note.from as usize))).map(|note| (note.from as f64 * step, far(note))).collect();
            let first = inside.first().map_or(0.0, |note| note.1);
            // A consonant belongs to the vowel after it. In a longer pause, only the silence is stretched.
            match last {
                Some((place, moved)) if from - place > second * 0.15 => {
                    let wide = from - place;
                    found.extend([(place + (wide * 0.3).min(second * 0.08), moved), (from - (wide * 0.5).min(second * 0.12), first)]);
                }
                Some((place, _)) => found.push((place, first)),
                None => found.push(((from - second * 0.12).max(1.0), first)),
            }
            found.push((from, first));
            found.extend(inside.iter().skip(1));
            last = Some((to, inside.last().map_or(0.0, |note| note.1)));
        }
        if let Some((place, moved)) = last {
            found.push((place + second * 0.08, moved));
        }
        found.push((found.last().map_or(0.0, |place| place.0 + second * 0.5).max(frames as f64), 0.0));
        // Nothing is played more than twice as fast, or slower than half.
        let count = found.len();
        for index in 1..count {
            let (wide, before) = (found[index].0 - found[index - 1].0, found[index - 1].1);
            found[index].1 = found[index].1.clamp(before - wide / 2.0, before + wide);
        }
        found[count - 1].1 = 0.0;
        for index in (0..count - 1).rev() {
            let (wide, after) = (found[index + 1].0 - found[index].0, found[index + 1].1);
            found[index].1 = found[index].1.clamp(after - wide, after + wide / 2.0).round();
        }
        Moves(found)
    }

    /// Where a place goes.
    fn to(&self, place: f64) -> f64 {
        let next = self.0.partition_point(|(other, _)| *other <= place);
        match (next.checked_sub(1).map(|before| self.0[before]), self.0.get(next)) {
            (Some((from, moved)), Some((to, then))) => place + if moved == *then { moved } else { moved + (then - moved) * (place - from) / (to - from) },
            (Some((_, moved)), None) => place + moved,
            _ => place,
        }
    }
}

/// The middle of one period of the voice, or of a short piece of anything else, and how much higher it becomes.
struct Mark {
    at: f64,
    higher: f64,
    first: bool, // nothing before it belongs to the same sound
}

/// Finds the periods of one run, so that every one is cut at the same place of the wave.
fn periods(sound: &mut dyn Sound, soft: &Soft, rate: u32, curve: &[f32], bends: &[f32], (start, end): (usize, usize), marks: &mut Vec<Mark>) -> io::Result<()> {
    let hop = rate as usize / STEPS;
    let margin = 2 * (rate as f32 / RANGE[0]) as usize;
    let first = (start * hop) as i64 - margin as i64;
    let wave = piece(sound, soft, first, (end - start) * hop + 2 * margin)?;
    let between = |values: &[f32], place: f64| {
        let step = (place / hop as f64 - 0.5).clamp(start as f64, (end - 1) as f64);
        let (low, part) = (step.floor() as usize, step.fract() as f32);
        values[low] + (values[(low + 1).min(end - 1)] - values[low]) * part
    };
    let period = |place: f64| rate as f32 / hertz(between(curve, place));
    // From the loudest period on to both sides.
    let loudest = (start..end)
        .max_by(|first, second| {
            let power = |step: usize| wave[margin + (step - start) * hop..][..hop].iter().map(|sample| sample * sample).sum::<f32>();
            power(*first).total_cmp(&power(*second))
        })
        .unwrap_or(start);
    let middle = margin + (loudest - start) * hop + hop / 2;
    let half = (period((loudest * hop + hop / 2) as f64) / 2.0) as usize;
    let peak = (middle - half..=middle + half).max_by(|first, second| wave[*first].abs().total_cmp(&wave[*second].abs())).unwrap_or(middle);
    let walk = |forward: bool| {
        let (mut found, mut place) = (vec![], peak as f64);
        loop {
            let long = period(first as f64 + place);
            let (window, reach) = (long as usize, (long * 0.15) as usize + 1);
            let (from, expected) = (place.round() as usize - window / 2, long.round() as usize);
            let near: Vec<f32> = (expected - reach..=expected + reach)
                .map(|lag| {
                    let other = if forward { from + lag } else { from - lag };
                    alike(&wave[from..from + window], &wave[other..other + window]) - 0.2 * (lag as f32 - long).abs() / long
                })
                .collect();
            let best = (1..near.len() - 1).max_by(|first, second| near[*first].total_cmp(&near[*second])).unwrap_or(reach);
            let lag = if near[best] > 0.3 { (expected - reach + best) as f32 + top(near[best - 1], near[best], near[best + 1]).0 } else { long };
            place += if forward { lag as f64 } else { -lag as f64 };
            if place < margin as f64 || place >= (wave.len() - margin) as f64 {
                return found;
            }
            found.push(first as f64 + place);
        }
    };
    let mut all = walk(false);
    all.reverse();
    all.push(first as f64 + peak as f64);
    all.extend(walk(true));
    // Every period is loud at one place and dies away after it. That place has to be in the middle of what is cut out,
    // because the edges are laid over each other and partly cancel out. It moves slowly from one vowel to the next.
    let centres: Vec<[f32; 2]> = all
        .iter()
        .map(|at| {
            let long = period(*at);
            let (middle, half) = ((at - first as f64).round() as usize, (long / 2.0) as usize);
            (middle - half..=middle + half).fold([0.0; 2], |[x, y], index| {
                let (power, turn) = ((wave[index] - wave[index - 1]).powi(2), std::f32::consts::TAU * (index as f32 - middle as f32) / long);
                [x + power * turn.cos(), y + power * turn.sin()]
            })
        })
        .collect();
    let mut before = 0.0f32;
    for (index, at) in all.iter_mut().enumerate() {
        let near = &centres[index.saturating_sub(8)..(index + 9).min(centres.len())];
        let [x, y] = near.iter().fold([0.0; 2], |[x, y], centre| [x + centre[0], y + centre[1]]);
        let turn = y.atan2(x) / std::f32::consts::TAU;
        // The nearest way round from the place in the period before.
        let turn = turn + (before - turn).round();
        before = turn;
        *at += (turn * period(*at)) as f64;
    }
    marks.extend(all.iter().enumerate().map(|(index, at)| Mark { at: *at, higher: (between(bends, *at) as f64 / 1200.0).exp2(), first: index == 0 }));
    Ok(())
}

/// Writes the whole take again with a plan. What the plan leaves alone comes out exactly as it was.
pub fn change(sound: &mut dyn Sound, rate: u32, voice: &Voice, plan: &[Note], going: &mut dyn FnMut(f32) -> io::Result<()>, out: &mut dyn FnMut(&[f32], &[f32]) -> io::Result<()>) -> io::Result<()> {
    const EDGE: usize = 12; // samples on each side that are needed to move a wave by a part of a sample
    let (frames, soft) = (sound.frames(), Soft::new(rate));
    let (bends, moves) = (bends(voice, plan), Moves::new(voice, plan, rate, frames));
    let space = (rate / 200) as f64;
    let mut marks: Vec<Mark> = vec![];
    let fill = |marks: &mut Vec<Mark>, end: f64| {
        let mut place = marks.last().map_or(-space, |mark| mark.at) + space;
        let mut first = true;
        while place < end - space / 2.0 {
            marks.push(Mark { at: place.round(), higher: 1.0, first });
            (place, first) = (place + space, false);
        }
    };
    let hop = (rate as usize / STEPS) as f64;
    for run in runs(&voice.curve) {
        going(0.5 * run.0 as f32 / voice.curve.len() as f32)?;
        fill(&mut marks, run.0 as f64 * hop);
        periods(sound, &soft, rate, &voice.curve, &bends, run, &mut marks)?;
    }
    fill(&mut marks, frames as f64 + 2.0 * space);
    // Which mark is heard where. Counting in periods, a higher voice has more of them in the same time.
    let mut heard: Vec<(f64, usize)> = vec![];
    let mut count = 0.0;
    for index in 0..marks.len() {
        if marks[index].first {
            count = 0.0;
        }
        let here = moves.to(marks[index].at);
        if count == 0.0 {
            heard.push((here, index));
        }
        let Some(next) = marks.get(index + 1).filter(|next| !next.first) else { continue };
        let there = moves.to(next.at);
        let more = (marks[index].higher + next.higher) / 2.0 * (there - here) / (next.at - marks[index].at);
        let then = count + more;
        // Rounding must not take a period away where nothing changes.
        let then = if (then - then.round()).abs() < 1e-6 { then.round() } else { then };
        for whole in (count + 1e-6).ceil() as i64..=then.floor() as i64 {
            let way = (whole as f64 - count) / (then - count);
            heard.push((here + (there - here) * way, if way < 0.5 { index } else { index + 1 }));
        }
        count = then;
    }
    // The pieces are laid over each other, every one fading into the next.
    let long = rate as usize / 2;
    let (mut sums, mut weights, mut own) = ([vec![0.0f32; 2 * long], vec![0.0f32; 2 * long]], vec![0.0f32; 2 * long], vec![0.0f32; 2 * long]);
    let mut done: i64 = 0; // everything before this was written
    let (mut left, mut right) = (vec![0.0; long], vec![0.0; long]);
    let mut grain = [vec![], vec![]];
    for order in 0..=heard.len() {
        let place = heard.get(order).map_or(f64::MAX, |heard| heard.0);
        // Nothing that comes later reaches further back than this.
        while done < frames && place - (rate as f64 / 10.0) > (done + long as i64) as f64 {
            going(0.5 + 0.5 * done as f32 / frames as f32)?;
            sound.read(done, &mut left, &mut right)?;
            for index in 0..long {
                if weights[index] > 0.0 {
                    let whole = weights[index] + own[index];
                    left[index] = (left[index] * own[index] + sums[0][index]) / whole;
                    right[index] = (right[index] * own[index] + sums[1][index]) / whole;
                }
            }
            let count = (long as i64).min(frames - done) as usize;
            out(&left[..count], &right[..count])?;
            let [first, second] = &mut sums;
            for values in [first, second, &mut weights, &mut own] {
                values.copy_within(long.., 0);
                values[long..].fill(0.0);
            }
            done += long as i64;
        }
        let Some((place, index)) = heard.get(order).copied() else { break };
        let at = marks[index].at;
        // As wide as the periods beside it, and wide enough to reach the pieces beside it.
        let before = (if index > 0 { at - marks[index - 1].at } else { space }).max(if order > 0 { place - heard[order - 1].0 } else { 0.0 });
        let after = marks.get(index + 1).map_or(space, |next| next.at - at).max(heard.get(order + 1).map_or(0.0, |next| next.0 - place));
        let (before, after) = (before.clamp(1.0, rate as f64 / 20.0), after.clamp(1.0, rate as f64 / 20.0));
        let (start, end) = ((place - before).floor() as i64 + 1, (place + after).ceil() as i64);
        let away = at - place;
        let still = away.abs() < 1e-6;
        let whole = away.floor();
        if !still {
            // What is needed of the take, moved by the part of a sample that is left over.
            let part = away - whole;
            let count = (end - start) as usize;
            let (mut first, mut second) = (vec![0.0; count + 2 * EDGE], vec![0.0; count + 2 * EDGE]);
            sound.read(start + whole as i64 - EDGE as i64, &mut first, &mut second)?;
            let taps: Vec<f32> = (0..2 * EDGE)
                .map(|tap| {
                    let far = part + (EDGE - 1) as f64 - tap as f64;
                    let angle = std::f64::consts::PI * far;
                    if far.abs() < 1e-9 { 1.0 } else { (angle.sin() / angle * (0.5 + 0.5 * (angle / (EDGE as f64 + 0.5)).cos())) as f32 }
                })
                .collect();
            for (grain, samples) in grain.iter_mut().zip([&first, &second]) {
                grain.clear();
                if part < 1e-6 {
                    grain.extend_from_slice(&samples[EDGE..EDGE + count]);
                } else {
                    grain.extend(samples[1..].windows(2 * EDGE).take(count).map(|window| product(window, &taps)));
                }
            }
        }
        for frame in start.max(done)..end.min(done + 2 * long as i64) {
            let away = frame as f64 - place;
            let way = (away / if away < 0.0 { before } else { after }) as f32;
            // Only the quiet half between two periods is laid over the next one.
            let weight = 0.5 + 0.5 * (std::f32::consts::PI * ((way.abs() - 0.2) / 0.6).clamp(0.0, 1.0)).cos();
            let index = (frame - done) as usize;
            if still {
                own[index] += weight;
            } else {
                let from = (frame - start) as usize;
                sums[0][index] += weight * grain[0][from];
                sums[1][index] += weight * grain[1][from];
                weights[index] += weight;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48000;

    struct Tape(Vec<f32>);

    impl Sound for Tape {
        fn frames(&self) -> i64 {
            self.0.len() as i64
        }

        /// The right side is half as loud.
        fn read(&mut self, from: i64, left: &mut [f32], right: &mut [f32]) -> io::Result<()> {
            for (index, (left, right)) in left.iter_mut().zip(right).enumerate() {
                *left = usize::try_from(from + index as i64).ok().and_then(|at| self.0.get(at)).copied().unwrap_or(0.0);
                *right = *left / 2.0;
            }
            Ok(())
        }
    }

    /// A voice: pulses through a throat with three tones. Every part is its length in seconds, its pitch, how far the
    /// vibrato goes, and 0 for a pause or -1 for a hissing consonant instead of a pitch.
    fn sing(parts: &[(f32, f32, f32)]) -> Tape {
        let (mut samples, mut phase, mut chance, mut pitch) = (vec![], 0.0f32, 1u32, 0.0f32);
        let mut throat = [[0.0f32; 2]; 3];
        for (seconds, wanted, vibrato) in parts {
            let count = (seconds * RATE as f32) as usize;
            for index in 0..count {
                let time = index as f32 / RATE as f32;
                chance = chance.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let hiss = (chance >> 8) as f32 / 8_388_608.0 - 1.0;
                let mut pulse = 0.0;
                if *wanted > 0.0 {
                    // A throat needs a moment to get to the next note.
                    pitch = if pitch == 0.0 { *wanted } else { pitch + (wanted - pitch) * 0.003 };
                    phase += hertz(pitch + vibrato * (std::f32::consts::TAU * 5.5 * time).sin()) / RATE as f32;
                    if phase >= 1.0 {
                        phase -= 1.0;
                        pulse = 1.0;
                    }
                    pulse += hiss * 0.002;
                } else {
                    pitch = 0.0;
                }
                let mut sample = if *wanted < 0.0 { hiss * 0.05 } else { hiss * 0.0001 };
                for (memory, (tone, wide, loud)) in throat.iter_mut().zip([(700.0, 90.0, 0.5), (1150.0, 100.0, 0.3), (2600.0, 140.0, 0.15)]) {
                    let (shrink, turn) = ((-std::f32::consts::PI * wide / RATE as f32).exp(), std::f32::consts::TAU * tone / RATE as f32);
                    let now = pulse + 2.0 * shrink * turn.cos() * memory[0] - shrink * shrink * memory[1];
                    *memory = [now, memory[0]];
                    sample += now * turn.sin() * loud;
                }
                samples.push(sample * 0.5);
            }
        }
        Tape(samples)
    }

    fn hear(tape: &mut Tape) -> Voice {
        listen(tape, RATE, &mut |_| Ok(())).unwrap()
    }

    fn moved(tape: &mut Tape, voice: &Voice, plan: &[Note]) -> [Vec<f32>; 2] {
        let mut sides = [vec![], vec![]];
        change(tape, RATE, voice, plan, &mut |_| Ok(()), &mut |left, right| {
            sides[0].extend_from_slice(left);
            sides[1].extend_from_slice(right);
            Ok(())
        })
        .unwrap();
        sides
    }

    /// Bayati from D: its second is a quarter tone lower than any key of a piano.
    fn song() -> Tape {
        sing(&[(0.3, 0.0, 0.0), (0.08, -1.0, 0.0), (0.6, 6200.0, 40.0), (0.4, 6350.0, 0.0), (0.12, 6500.0, 0.0), (0.12, 6700.0, 0.0), (0.4, 6500.0, 0.0), (0.4, 0.0, 0.0), (0.7, 6185.0, 0.0), (0.3, 0.0, 0.0)])
    }

    #[test]
    fn what_was_sung_is_found_to_a_few_hundredths_of_a_semitone() {
        let voice = hear(&mut song());
        let found: Vec<i32> = voice.notes.iter().map(|note| note.pitch).collect();
        let sung = [6200, 6350, 6500, 6700, 6500, 6185];
        assert_eq!(found.len(), sung.len(), "{:?}", voice.notes);
        assert!(found.iter().zip(sung).all(|(found, sung)| (found - sung).abs() <= 6), "{found:?}");
        let starts: Vec<i32> = voice.notes.iter().map(|note| note.from as i32).collect();
        assert!(starts.iter().zip([38, 98, 138, 150, 162, 242]).all(|(found, sung)| (found - sung).abs() <= 3), "{starts:?}");
        assert!((25..=45).contains(&voice.notes[0].swing) && voice.notes[1..].iter().all(|note| note.swing < 10 && !note.slide), "{:?}", voice.notes);
        assert!(voice.curve[..36].iter().all(|pitch| *pitch == 0.0)); // neither the pause nor the consonant
    }

    #[test]
    fn a_plan_without_changes_changes_nothing() {
        let mut tape = song();
        let voice = hear(&mut tape);
        let sides = moved(&mut tape, &voice, &voice.notes);
        assert!(sides[0] == tape.0);
        assert_eq!(sides[1].len(), tape.0.len());
    }

    #[test]
    fn a_note_goes_where_it_is_sent_and_the_next_phrase_stays() {
        let mut tape = song();
        let voice = hear(&mut tape);
        let mut plan = voice.notes.clone();
        (plan[0].shift, plan[1].shift) = (-50, 80);
        let sides = moved(&mut tape, &voice, &plan);
        assert!(sides[0].iter().zip(&sides[1]).all(|(left, right)| (left / 2.0 - right).abs() < 1e-6)); // both sides together
        assert!(sides[0][RATE as usize * 235 / 100..] == tape.0[RATE as usize * 235 / 100..]);
        let after = hear(&mut Tape(sides[0].clone()));
        let found: Vec<i32> = after.notes.iter().zip(&voice.notes).map(|(after, before)| after.pitch - before.pitch).collect();
        assert!(found.len() == 6 && found.iter().zip([-50, 80, 0, 0, 0, 0]).all(|(found, asked)| (found - asked).abs() <= 3), "{found:?}");
        assert!((after.notes[0].swing - voice.notes[0].swing).abs() <= 3); // the vibrato is still there
        let loud = |samples: &[f32]| samples.iter().map(|sample| sample * sample).sum::<f32>();
        assert!((0.85..1.1).contains(&(loud(&sides[0]) / loud(&tape.0))));
    }

    #[test]
    fn a_note_that_drifts_is_held() {
        let mut tape = sing(&[(0.2, 0.0, 0.0), (0.3, 6000.0, 30.0), (0.3, 6015.0, 30.0), (0.3, 6030.0, 30.0), (0.3, 6045.0, 30.0), (0.2, 0.0, 0.0)]);
        let voice = hear(&mut tape);
        assert_eq!(voice.notes.len(), 1, "{:?}", voice.notes);
        let drift = |voice: &Voice| voice.calm[120] - voice.calm[40];
        assert!(drift(&voice) > 25.0);
        let plan = [Note { steady: 100, ..voice.notes[0] }];
        let after = hear(&mut Tape(moved(&mut tape, &voice, &plan)[0].clone()));
        assert!(drift(&after).abs() < 6.0, "{}", drift(&after));
        assert!((after.notes[0].swing - voice.notes[0].swing).abs() <= 4);
    }

    #[test]
    fn a_note_comes_earlier_or_later_and_the_rest_keeps_its_time() {
        let mut tape = song();
        let voice = hear(&mut tape);
        let mut plan = voice.notes.clone();
        (plan[1].moved, plan[5].moved) = (60, -70);
        let sides = moved(&mut tape, &voice, &plan);
        assert_eq!(sides[0].len(), tape.0.len());
        let after = hear(&mut Tape(sides[0].clone()));
        let found: Vec<i32> = after.notes.iter().zip(&voice.notes).map(|(after, before)| after.from as i32 - before.from as i32).collect();
        assert!(found.len() == 6 && found.iter().zip([0, 6, 0, 0, 0, -7]).all(|(found, asked)| (found - asked).abs() <= 1), "{found:?}");
        assert!(after.notes.iter().zip(&voice.notes).all(|(after, before)| (after.pitch - before.pitch).abs() <= 3));
    }

    #[test]
    fn a_plan_from_outside_is_checked() {
        let note = Note { from: 10, to: 20, pitch: 6000, ..Note::default() };
        assert!(sound_plan(&[note, Note { from: 20, to: 30, ..note }], 30) && sound_plan(&[], 0));
        for wrong in [Note { to: 31, ..note }, Note { from: 20, ..note }, Note { shift: 1201, ..note }, Note { steady: -1, ..note }, Note { moved: 5000, ..note }, Note { pitch: i32::MIN, ..note }, Note { hand: 4, ..note }] {
            assert!(!sound_plan(&[wrong], 30), "{wrong:?}");
        }
        assert!(!sound_plan(&[note, Note { from: 15, to: 25, ..note }], 30));
        assert_eq!(serde_json::to_string(&note).unwrap(), "[10,20,6000,0,false,0,0,0,0]");
        assert_eq!(serde_json::from_str::<Note>("[10,20,6000,0,false,0,0,0,0]").unwrap(), note);
    }
}
