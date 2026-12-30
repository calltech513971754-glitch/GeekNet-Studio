//! Sound cards: the real ones, through Core Audio on a Mac, ALSA on Linux and WASAPI on Windows, and one
//! that exists only for tests and can be unplugged by a command.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
#[cfg(not(target_os = "linux"))]
use cpal::SupportedBufferSize;
use cpal::{BufferSize, ErrorKind, FromSample, SampleFormat, SizedSample, StreamConfig};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// What the engine does with the sound. Both are called by the sound card's own threads.
/// The time is in nanoseconds: when the first sample was at the microphone, or will be at the headphones.
pub type TakeIn = Box<dyn FnMut(&[f32], u64) + Send>;
pub type OutOf = Box<dyn FnMut(&mut [f32], u64) + Send>;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Found {
    pub id: String,
    pub name: String,
    pub inputs: u16,
    pub outputs: u16,
    pub rates: Vec<u32>, // only what the card itself says it can do
    pub least: u32,      // the shortest buffer, in frames
    pub most: u32,
    pub first_input: bool, // the computer's own choice
    pub first_output: bool,
}

/// A volume, a switch or a choice of the card itself. The names come from the card's driver.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Level {
    pub name: String,
    pub index: u32,
    pub input: bool,
    pub volume: Option<f32>, // 0 to 1
    pub decibels: Option<f32>,
    pub on: Option<bool>,
    pub choice: Option<u32>,
    pub choices: Vec<String>,
}

/// How a person set one of them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    pub name: String,
    pub index: u32,
    pub input: bool,
    #[serde(default)]
    pub volume: Option<f32>,
    #[serde(default)]
    pub on: Option<bool>,
    #[serde(default)]
    pub choice: Option<u32>,
}

/// The card's own volumes.
#[cfg(target_os = "macos")]
pub use crate::apple::{levels, set};
#[cfg(windows)]
pub use crate::endpoints::{levels, set};
#[cfg(target_os = "linux")]
pub use crate::linux::{levels, set};

/// macOS and Windows keep them themselves. A keyboard changes them there too, and the studio does not turn them back.
pub const KEPT: bool = !cfg!(target_os = "linux");

/// Whether macOS still waits for somebody to say if the studio may hear the microphones. A card opens only after that.
pub fn asks() -> bool {
    #[cfg(target_os = "macos")]
    return crate::mac::hears().is_none();
    #[cfg(not(target_os = "macos"))]
    false
}

/// What went wrong while a card was in use.
#[derive(Default)]
pub struct Faults {
    pub lost: AtomicBool,
    pub changed: AtomicBool,    // and that because another program gave it another rate
    pub stopped: AtomicBool,    // it was stopped, although nothing is wrong
    pub gaps: [AtomicU32; 2],   // times that the input and the output could not keep up
    pub new_gap: [AtomicBool; 2], // the same, until it is dealt with
    pub alive: AtomicU64,       // counts the calls of both sides
    #[cfg(test)]
    pub throws: AtomicBool,     // the test card throws away the next buffer that it is given
}

impl Faults {
    /// How often each side could not keep up until now.
    pub fn count(&self) -> [u32; 2] {
        [0, 1].map(|side| self.gaps[side].load(Relaxed))
    }

    /// How often the card could not since then. What holds one side up mostly holds the other one up as well, and both say
    /// so: that is one time and not two.
    pub fn since(&self, before: [u32; 2]) -> u32 {
        let now = self.count();
        (now[0] - before[0]).max(now[1] - before[1])
    }
}

/// Which channels of a card are opened: as many inputs as there are, up to so many; or the fewest outputs that are
/// at least so many, and all of them when there are less.
#[derive(Clone, Copy)]
pub enum Want {
    Inputs(u16),
    Outputs(u16),
}

pub const TEST_CARD: &str = "test";
pub const RATES: [u32; 3] = [44100, 48000, 96000];

pub fn list(test: bool) -> Vec<Found> {
    let mut found = real();
    #[cfg(target_os = "macos")]
    prefer(&mut found, crate::apple::joined);
    #[cfg(windows)]
    prefer(&mut found, crate::endpoints::joined);
    if test {
        found.push(Found { id: TEST_CARD.into(), name: "Test card (no sound)".into(), inputs: 8, outputs: 4, rates: RATES.to_vec(), least: 32, most: 2048, first_input: found.is_empty(), first_output: found.is_empty() });
    }
    found
}

/// How a card came to the computer: from what is the least to what is the best for a microphone.
#[cfg(any(target_os = "macos", windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Joined {
    Air,
    Else, // a screen, another program
    Inside,
    Plugged,
}

/// The card that a singer would choose, when nobody has chosen one yet: one that was plugged in and both hears and is
/// heard, because it has one clock for both. Without such a card it is what the computer uses for itself, but no
/// microphone in the air: it is late, earphones that speak too sound like a telephone, and an iPhone is somebody's own.
#[cfg(any(target_os = "macos", windows, test))]
fn prefer(found: &mut [Found], joined: impl Fn(&str) -> Joined) {
    let ways: Vec<Joined> = found.iter().map(|card| joined(&card.id)).collect();
    let best = |able: &dyn Fn(usize) -> bool| (0..ways.len()).filter(|at| able(*at)).max_by_key(|at| (ways[*at], found[*at].inputs + found[*at].outputs));
    let whole = best(&|at| ways[at] == Joined::Plugged && found[at].inputs > 0 && found[at].outputs > 0);
    let hears = found.iter().position(|card| card.first_input);
    let hears = hears.filter(|at| ways[*at] != Joined::Air).or_else(|| best(&|at| ways[at] >= Joined::Inside && found[at].inputs > 0));
    for (at, card) in found.iter_mut().enumerate() {
        (card.first_input, card.first_output) = (whole.or(hears) == Some(at), whole.map_or(card.first_output, |whole| whole == at));
    }
}

/// Changes when a card is plugged in or pulled out, where that can be seen without asking every card.
pub fn there() -> String {
    #[cfg(target_os = "linux")]
    return std::fs::read_to_string("/proc/asound/pcm").unwrap_or_default();
    #[cfg(target_os = "macos")]
    return crate::apple::changes().to_string();
    #[cfg(windows)]
    return crate::endpoints::changes().to_string();
}

#[cfg(target_os = "linux")]
use crate::linux::cards as real;

#[cfg(not(target_os = "linux"))]
fn real() -> Vec<Found> {
    let host = cpal::default_host();
    let first = |device: Option<cpal::Device>| device.and_then(|device| device.id().ok()).map(|id| id.to_string());
    let (input, output) = (first(host.default_input_device()), first(host.default_output_device()));
    host.devices()
        .into_iter()
        .flatten()
        .filter_map(|device| {
            let id = device.id().ok()?.to_string();
            let name = device.description().ok()?.name().to_string();
            let takes: Vec<_> = device.supported_input_configs().map(|list| list.collect()).unwrap_or_default();
            let gives: Vec<_> = device.supported_output_configs().map(|list| list.collect()).unwrap_or_default();
            let can = |list: &Vec<cpal::SupportedStreamConfigRange>, rate| list.is_empty() || list.iter().any(|range| usable(range.sample_format()) && range.contains_rate(rate));
            let rates: Vec<u32> = RATES.into_iter().filter(|rate| can(&takes, *rate) && can(&gives, *rate)).collect();
            // Windows tells how often it asks for sound, and not how much may wait there: any buffer is right for it.
            let sizes: Vec<_> = takes.iter().chain(&gives).filter(|_| !cfg!(windows)).filter_map(|range| if let SupportedBufferSize::Range { min, max } = range.buffer_size() { Some((*min, *max)) } else { None }).collect();
            let most = |list: &Vec<cpal::SupportedStreamConfigRange>| list.iter().filter(|range| usable(range.sample_format())).map(|range| range.channels()).max().unwrap_or(0).min(64);
            let (inputs, outputs) = (if looped() { most(&takes).max(most(&gives)) } else { most(&takes) }, most(&gives));
            (inputs + outputs > 0 && !rates.is_empty()).then(|| Found {
                first_input: Some(&id) == input.as_ref(),
                first_output: Some(&id) == output.as_ref(),
                id,
                name,
                inputs,
                outputs,
                rates,
                least: sizes.iter().map(|size| size.0).max().unwrap_or(64).max(32),
                most: sizes.iter().map(|size| size.1).min().unwrap_or(2048).min(8192),
            })
        })
        .collect()
}

/// Windows lets a program hear what goes to a loudspeaker. Only tests do that: it is a cable without a cable.
#[cfg(not(target_os = "linux"))]
fn looped() -> bool {
    cfg!(windows) && std::env::var_os("GEEKNET_TEST_LOOP").is_some()
}

#[cfg(not(target_os = "linux"))]
fn usable(format: SampleFormat) -> bool {
    matches!(format, SampleFormat::F32 | SampleFormat::I32 | SampleFormat::I24 | SampleFormat::I16)
}

#[derive(Clone, Debug)]
pub struct Wish {
    pub input: Option<String>,
    pub output: String,
    pub rate: u32,
    pub buffer: u32,
    pub most: u16, // so many inputs at most
    pub outputs: u16, // and at least so many outputs
}

/// An open card. Dropping it closes it.
pub struct Open {
    streams: Vec<cpal::Stream>,
    test: Option<(Arc<AtomicBool>, std::thread::JoinHandle<()>)>,
    pub inputs: u16,
    pub outputs: u16,
}

impl Open {
    /// Lets a card go on that was stopped for nothing.
    pub fn go_on(&self) -> Result<(), &'static str> {
        self.streams.iter().try_for_each(|stream| stream.play().map_err(code))
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        if let Some((closing, thread)) = self.test.take() {
            closing.store(true, Relaxed);
            let _ = thread.join();
        }
    }
}

fn code(error: cpal::Error) -> &'static str {
    match error.kind() {
        ErrorKind::PermissionDenied => "card_permission",
        ErrorKind::DeviceBusy => "card_busy",
        ErrorKind::DeviceNotAvailable | ErrorKind::HostUnavailable => "card_gone",
        ErrorKind::UnsupportedConfig | ErrorKind::InvalidInput => "card_settings",
        _ => "card_failed",
    }
}

/// make: gets the numbers of input and output channels, and gives back what to call with the sound.
pub fn open(wish: &Wish, faults: Arc<Faults>, faster: f64, make: impl FnOnce(u16, u16) -> (TakeIn, OutOf)) -> Result<Open, &'static str> {
    if wish.output == TEST_CARD {
        return Ok(open_test(wish, faults, faster, make));
    }
    let (output, out_channels, out_format) = way(&wish.output, wish.rate, Want::Outputs(wish.outputs))?;
    let input = wish.input.as_deref().map(|id| way(id, wish.rate, Want::Inputs(wish.most))).transpose()?;
    let inputs = input.as_ref().map_or(0, |(_, channels, _)| *channels);
    let (into, out_of) = make(inputs, out_channels);
    let config = |channels| StreamConfig { channels, sample_rate: wish.rate, buffer_size: BufferSize::Fixed(wish.buffer) };
    let mut streams = vec![];
    if let Some((input, channels, format)) = &input {
        let channels = *channels;
        streams.push(match format {
            SampleFormat::F32 => take::<f32>(input, config(channels), into, faults.clone()),
            SampleFormat::I32 => take::<i32>(input, config(channels), into, faults.clone()),
            SampleFormat::I24 => take::<cpal::I24>(input, config(channels), into, faults.clone()),
            _ => take::<i16>(input, config(channels), into, faults.clone()),
        }?);
    }
    streams.push(match out_format {
        SampleFormat::F32 => give::<f32>(&output, config(out_channels), out_of, faults),
        SampleFormat::I32 => give::<i32>(&output, config(out_channels), out_of, faults),
        SampleFormat::I24 => give::<cpal::I24>(&output, config(out_channels), out_of, faults),
        _ => give::<i16>(&output, config(out_channels), out_of, faults),
    }?);
    for stream in &streams {
        stream.play().map_err(code)?;
    }
    Ok(Open { streams, test: None, inputs, outputs: out_channels })
}

/// The card as cpal knows it, how many channels of it are opened, and the kind of samples.
#[cfg(target_os = "linux")]
fn way(id: &str, rate: u32, want: Want) -> Result<(cpal::Device, u16, SampleFormat), &'static str> {
    let (names, channels, format) = crate::linux::way(id, rate, want)?;
    let host = cpal::default_host();
    let device = names.iter().find_map(|name| host.device_by_id(&name.parse().ok()?)).ok_or("card_gone")?;
    Ok((device, channels, format))
}

#[cfg(not(target_os = "linux"))]
fn way(id: &str, rate: u32, want: Want) -> Result<(cpal::Device, u16, SampleFormat), &'static str> {
    let device = id.parse().ok().and_then(|id| cpal::default_host().device_by_id(&id)).ok_or("card_gone")?;
    let list: Vec<_> = match want {
        Want::Inputs(_) if looped() => device.supported_input_configs().map_err(code)?.chain(device.supported_output_configs().map_err(code)?).collect(),
        Want::Inputs(_) => device.supported_input_configs().map_err(code)?.collect(),
        Want::Outputs(_) => device.supported_output_configs().map_err(code)?.collect(),
    };
    let (channels, format) = list
        .into_iter()
        .filter(|range| usable(range.sample_format()) && range.contains_rate(rate) && range.channels() <= 64)
        .max_by_key(|range| {
            let channels = range.channels() as i32;
            let fit = match want {
                Want::Outputs(least) if channels >= least.into() => i32::from(least) - channels,
                Want::Outputs(_) => channels - 1000,
                Want::Inputs(most) => -(channels - i32::from(most)).abs(),
            };
            (fit, matches!(range.sample_format(), SampleFormat::F32) as i32 * 2 + (range.sample_format() != SampleFormat::I16) as i32)
        })
        .map(|range| (range.channels(), range.sample_format()))
        .ok_or("card_settings")?;
    Ok((device, channels, format))
}

/// The clock that tells when something was at the microphone or will be at the headphones, in nanoseconds.
#[cfg(target_os = "macos")]
pub fn now() -> u64 {
    let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: it only writes the time to this place. Core Audio counts with the same clock.
    unsafe { libc::clock_gettime(libc::CLOCK_UPTIME_RAW, &mut time) };
    time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64
}

#[cfg(not(target_os = "macos"))]
pub fn now() -> u64 {
    AHEAD.load(Relaxed).wrapping_add(passed())
}

#[cfg(not(target_os = "macos"))]
static AHEAD: AtomicU64 = AtomicU64::new(1_000_000_000_000);

#[cfg(not(target_os = "macos"))]
fn passed() -> u64 {
    static BEGAN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    BEGAN.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

/// When something was at the microphone or will be at the headphones, by one clock for both. On Linux cpal counts the
/// time of each stream from its own beginning, so only the way from the card to this call is taken from it there.
/// On a Mac the time of the call is already the one at which the card brought the first of these frames, or will take
/// it. cpal goes a whole buffer further from there, so what is added is only the way inside the card.
fn moment(called: cpal::StreamInstant, there: cpal::StreamInstant, inside: i64) -> u64 {
    if cfg!(target_os = "linux") {
        return (now() as u128 + there.as_nanos() - called.as_nanos()) as u64;
    }
    if cfg!(target_os = "macos") {
        return (called.as_nanos() as u64).saturating_add_signed(inside);
    }
    #[cfg(windows)]
    AHEAD.store((called.as_nanos() as u64).wrapping_sub(passed()), Relaxed);
    there.as_nanos() as u64
}

/// How long the sound takes inside a card, in nanoseconds. It may be another time at another rate, so the card is
/// asked when it is open.
#[cfg(target_os = "macos")]
fn inside(card: &cpal::Device, input: bool, rate: u32) -> i64 {
    let frames = card.id().map_or(0, |id| crate::apple::inside(&id.to_string(), input));
    i64::from(frames) * 1_000_000_000 / i64::from(rate)
}

#[cfg(not(target_os = "macos"))]
fn inside(_: &cpal::Device, _: bool, _: u32) -> i64 {
    0
}

/// The first time that a card calls, its thread is put before everything else. On a Mac and on Windows cpal does it.
fn first(called: &mut bool) {
    if !std::mem::replace(called, true) {
        #[cfg(target_os = "linux")]
        crate::linux::come_first(70);
    }
}

fn watch(faults: Arc<Faults>, side: usize, card: &cpal::Device, rate: u32) -> impl FnMut(cpal::Error) + Send + 'static {
    let card = card.id().map(|id| id.to_string()).unwrap_or_default();
    move |error| match error.kind() {
        ErrorKind::Xrun => {
            faults.gaps[side].fetch_add(1, Relaxed);
            faults.new_gap[side].store(true, Relaxed);
        }
        ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied => {}
        // macOS may tell once more what the studio itself changed when it opened the card. cpal has stopped it by then.
        ErrorKind::StreamInvalidated if works_at(&card, rate) => faults.stopped.store(true, Relaxed),
        kind => {
            faults.changed.store(cfg!(target_os = "macos") && kind == ErrorKind::StreamInvalidated, Relaxed);
            faults.lost.store(true, Relaxed);
        }
    }
}

#[cfg(target_os = "macos")]
fn works_at(card: &str, rate: u32) -> bool {
    crate::apple::rate(card) == Some(rate)
}

#[cfg(not(target_os = "macos"))]
fn works_at(_: &str, _: u32) -> bool {
    false
}

const LONGEST: usize = 8192 * 64;

fn take<T: SizedSample + Send + 'static>(device: &cpal::Device, config: StreamConfig, mut into: TakeIn, faults: Arc<Faults>) -> Result<cpal::Stream, &'static str>
where
    f32: FromSample<T>,
{
    let (mut samples, calls, mut called) = (vec![0f32; LONGEST], faults.clone(), false);
    let way = Arc::new(AtomicI64::new(0));
    let before = way.clone();
    let stream = device
        .build_input_stream(
            config,
            move |data: &[T], info: &cpal::InputCallbackInfo| {
                let time = moment(info.timestamp().callback, info.timestamp().capture, -before.load(Relaxed));
                first(&mut called);
                calls.alive.fetch_add(1, Relaxed);
                let samples = &mut samples[..data.len().min(LONGEST)];
                for (sample, value) in samples.iter_mut().zip(data) {
                    *sample = f32::from_sample_(*value);
                }
                into(samples, time);
            },
            watch(faults, 0, device, config.sample_rate),
            Some(Duration::from_secs(5)),
        )
        .map_err(code)?;
    way.store(inside(device, true, config.sample_rate), Relaxed);
    Ok(stream)
}

fn give<T: SizedSample + FromSample<f32> + Send + 'static>(device: &cpal::Device, config: StreamConfig, mut out_of: OutOf, faults: Arc<Faults>) -> Result<cpal::Stream, &'static str> {
    let (mut samples, calls, mut called) = (vec![0f32; LONGEST], faults.clone(), false);
    let way = Arc::new(AtomicI64::new(0));
    let after = way.clone();
    let stream = device
        .build_output_stream(
            config,
            move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
                let time = moment(info.timestamp().callback, info.timestamp().playback, after.load(Relaxed));
                first(&mut called);
                calls.alive.fetch_add(1, Relaxed);
                let samples = &mut samples[..data.len().min(LONGEST)];
                out_of(samples, time);
                for (value, sample) in data.iter_mut().zip(samples) {
                    *value = T::from_sample_(*sample);
                }
            },
            watch(faults, 1, device, config.sample_rate),
            Some(Duration::from_secs(5)),
        )
        .map_err(code)?;
    way.store(inside(device, false, config.sample_rate), Relaxed);
    Ok(stream)
}

// ---------------------------------------------------------------- the test card

/// How late the test card's headphones and microphones are, in frames.
pub const TEST_OUT: u64 = 700;
pub const TEST_IN: u64 = 300;

/// Input 1 hears what comes out of output 1, like a microphone in front of the headphones.
/// Input 2 counts samples, so that a single missing one is noticed. The others are quiet tones, but input 8 hears
/// output 3 when that is opened: the singer's own headphones.
fn open_test(wish: &Wish, faults: Arc<Faults>, faster: f64, make: impl FnOnce(u16, u16) -> (TakeIn, OutOf)) -> Open {
    if std::env::var_os("GEEKNET_TEST_STILL").is_some_and(|path| std::path::Path::new(&path).exists()) {
        loop {
            std::thread::park(); // as in the driver of a broken card
        }
    }
    let (inputs, outputs) = (if wish.input.is_some() { 8 } else { 0 }, wish.outputs.clamp(2, 4));
    let (mut into, mut out_of) = make(inputs, outputs);
    let (rate, size, closing) = (wish.rate as u64, wish.buffer as usize, Arc::new(AtomicBool::new(false)));
    let stop = closing.clone();
    let thread = std::thread::spawn(move || {
        // As the thread of a real card on a Mac, or it would be woken late and ask for many buffers at once. One that never
        // rests would leave nothing for the others.
        #[cfg(target_os = "macos")]
        if faster <= 8.0 {
            crate::foreign::come_first(rate as u32);
        }
        let (began, base) = (Instant::now(), now());
        let mut air = std::collections::VecDeque::from(vec![[0f32; 2]; (TEST_OUT + TEST_IN) as usize]);
        let outs = outputs as usize;
        let (mut out, mut taken, mut frame) = (vec![0f32; size * outs], vec![0f32; size * inputs as usize], 0u64);
        while !stop.load(Relaxed) && !faults.lost.load(Relaxed) {
            let time = |frame: u64| base + (frame as u128 * 1_000_000_000 / rate as u128) as u64;
            faults.alive.fetch_add(1, Relaxed);
            #[cfg(test)]
            let throws = faults.throws.swap(false, Relaxed);    // never the one that is being made while a test asks for it
            out.fill(0.0);
            out_of(&mut out, time(frame + TEST_OUT));
            #[cfg(test)]
            if throws {
                faults.new_gap[1].store(true, Relaxed);
                out_of(&mut out, time(frame + TEST_OUT));
            }
            for index in 0..size {
                air.push_back([out[index * outs], if outs > 2 { out[index * outs + 2] } else { 0.0 }]);
                let [heard, singer] = air.pop_front().unwrap_or_default();
                if inputs > 0 {
                    let count = frame + index as u64;
                    let place = &mut taken[index * inputs as usize..][..inputs as usize];
                    place[0] = heard;
                    place[1] = (count % 8_000_000) as f32 / 8_388_608.0;
                    for (number, sample) in place.iter_mut().enumerate().skip(2) {
                        *sample = (count as f64 * (110 * number) as f64 * std::f64::consts::TAU / rate as f64).sin() as f32 * 0.25;
                    }
                    if outs > 2 {
                        place[7] = singer;
                    }
                }
            }
            if inputs > 0 {
                into(&taken, time(frame) - TEST_IN * 1_000_000_000 / rate);
            }
            frame += size as u64;
            let due = Duration::from_secs_f64(frame as f64 / rate as f64 / faster);
            if let Some(wait) = due.checked_sub(began.elapsed()) {
                std::thread::sleep(wait);
            }
        }
    });
    Open { streams: vec![], test: Some((closing, thread)), inputs, outputs }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_computer_that_holds_both_sides_up_does_it_once() {
        let faults = Faults::default();
        faults.gaps[0].store(5, Relaxed);
        let before = faults.count();
        assert_eq!((faults.since([0; 2]), faults.since(before)), (5, 0));
        for side in [0, 1, 1, 0, 1] {
            faults.gaps[side].fetch_add(1, Relaxed);
        }
        assert_eq!(faults.since(before), 3);
    }

    #[test]
    fn a_card_that_was_plugged_in_and_has_both_sides_comes_first() {
        use Joined::*;
        let first = |cards: &[(&str, Joined, u16, u16, bool)]| {
            let mut found: Vec<Found> = cards.iter().map(|&(id, _, inputs, outputs, own)| Found { id: id.into(), name: id.into(), inputs, outputs, rates: vec![48000], least: 32, most: 4096, first_input: own && inputs > 0, first_output: own && outputs > 0 }).collect();
            prefer(&mut found, |id| cards.iter().find(|card| card.0 == id).unwrap().1);
            [|card: &&Found| card.first_input, |card: &&Found| card.first_output].map(|side| found.iter().filter(side).map(|card| card.id.clone()).collect::<Vec<_>>().join(" "))
        };
        let (loudspeaker, microphone) = (("loudspeaker", Inside, 0, 2, true), ("microphone", Inside, 1, 0, true));
        assert_eq!(first(&[loudspeaker, microphone]), ["microphone", "loudspeaker"]);
        assert_eq!(first(&[loudspeaker, ("cable", Else, 2, 2, false), microphone]), ["microphone", "loudspeaker"]);
        assert_eq!(first(&[loudspeaker, microphone, ("interface", Plugged, 2, 4, false)]), ["interface", "interface"]);
        assert_eq!(first(&[("interface", Plugged, 2, 4, false), ("mixer", Plugged, 18, 20, false), loudspeaker]), ["mixer", "mixer"]);
        // What macOS chose itself, also when a program made it, but nothing in the air.
        assert_eq!(first(&[loudspeaker, ("program", Else, 2, 2, true)]), ["program", "loudspeaker program"]);
        assert_eq!(first(&[loudspeaker, ("iPhone", Air, 1, 0, true)]), ["", "loudspeaker"]);
        assert_eq!(first(&[("earphones", Air, 1, 2, true), ("microphone", Inside, 1, 0, false)]), ["microphone", "earphones"]);
        assert_eq!(first(&[loudspeaker, ("iPhone", Air, 1, 0, true), ("USB microphone", Plugged, 1, 0, false), ("microphone", Inside, 2, 0, false)]), ["USB microphone", "loudspeaker"]);
    }
}
