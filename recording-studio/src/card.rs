//! Sound cards: the real ones, through Core Audio on a Mac, ALSA on Linux and WASAPI on Windows, and one
//! that exists only for tests and can be unplugged by a command.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, ErrorKind, FromSample, SampleFormat, SizedSample, StreamConfig, SupportedBufferSize};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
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

/// What went wrong while a card was in use.
#[derive(Default)]
pub struct Faults {
    pub lost: AtomicBool,
    pub gaps: AtomicU32,        // times the card said that it could not keep up
    pub new_gap: [AtomicBool; 2], // of the input and of the output, until it is dealt with
    pub alive: AtomicU64,       // counts the calls of both sides
}

pub const TEST_CARD: &str = "test";
const RATES: [u32; 3] = [44100, 48000, 96000];

pub fn list(test: bool) -> Vec<Found> {
    let host = cpal::default_host();
    let first = |device: Option<cpal::Device>| device.and_then(|device| device.id().ok()).map(|id| id.to_string());
    let (input, output) = (first(host.default_input_device()), first(host.default_output_device()));
    let mut found: Vec<Found> = host
        .devices()
        .into_iter()
        .flatten()
        .filter_map(|device| {
            let id = device.id().ok()?.to_string();
            let name = device.description().ok()?.name().to_string();
            let takes: Vec<_> = device.supported_input_configs().map(|list| list.collect()).unwrap_or_default();
            let gives: Vec<_> = device.supported_output_configs().map(|list| list.collect()).unwrap_or_default();
            let can = |list: &Vec<cpal::SupportedStreamConfigRange>, rate| list.is_empty() || list.iter().any(|range| usable(range.sample_format()) && range.contains_rate(rate));
            let rates: Vec<u32> = RATES.into_iter().filter(|rate| can(&takes, *rate) && can(&gives, *rate)).collect();
            let sizes: Vec<_> = takes.iter().chain(&gives).filter_map(|range| if let SupportedBufferSize::Range { min, max } = range.buffer_size() { Some((*min, *max)) } else { None }).collect();
            let most = |list: &Vec<cpal::SupportedStreamConfigRange>| list.iter().filter(|range| usable(range.sample_format())).map(|range| range.channels()).max().unwrap_or(0).min(64);
            let (inputs, outputs) = (most(&takes), most(&gives));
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
        .collect();
    if test {
        found.push(Found { id: TEST_CARD.into(), name: "Test card (no sound)".into(), inputs: 8, outputs: 2, rates: RATES.to_vec(), least: 32, most: 2048, first_input: found.is_empty(), first_output: found.is_empty() });
    }
    found
}

fn usable(format: SampleFormat) -> bool {
    matches!(format, SampleFormat::F32 | SampleFormat::I32 | SampleFormat::I24 | SampleFormat::I16)
}

#[derive(Clone, Debug)]
pub struct Wish {
    pub input: Option<String>,
    pub output: String,
    pub rate: u32,
    pub buffer: u32,
}

/// An open card. Dropping it closes it.
pub struct Open {
    _streams: Vec<cpal::Stream>,
    test: Option<(Arc<AtomicBool>, std::thread::JoinHandle<()>)>,
    pub inputs: u16,
    pub outputs: u16,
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
    let host = cpal::default_host();
    let device = |id: &str| id.parse().ok().and_then(|id| host.device_by_id(&id)).ok_or("card_gone");
    let output = device(&wish.output)?;
    let input = wish.input.as_deref().map(device).transpose()?;
    let choose = |list: Vec<cpal::SupportedStreamConfigRange>, enough: u16| {
        list.into_iter()
            .filter(|range| usable(range.sample_format()) && range.contains_rate(wish.rate) && range.channels() <= 64)
            // For the input every channel there is; for the output two. Then the best samples.
            .max_by_key(|range| {
                let channels = if enough > 0 { -(range.channels() as i32 - enough as i32).abs() } else { range.channels() as i32 };
                (channels, matches!(range.sample_format(), SampleFormat::F32) as i32 * 2 + (range.sample_format() != SampleFormat::I16) as i32)
            })
            .map(|range| (range.channels(), range.sample_format()))
            .ok_or("card_settings")
    };
    let (out_channels, out_format) = choose(output.supported_output_configs().map_err(code)?.collect(), 2)?;
    let taken = match &input {
        Some(input) => Some(choose(input.supported_input_configs().map_err(code)?.collect(), 0)?),
        None => None,
    };
    let inputs = taken.map_or(0, |(channels, _)| channels);
    let (into, out_of) = make(inputs, out_channels);
    let config = |channels| StreamConfig { channels, sample_rate: wish.rate, buffer_size: BufferSize::Fixed(wish.buffer) };
    let mut streams = vec![];
    if let (Some(input), Some((channels, format))) = (&input, taken) {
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
    Ok(Open { _streams: streams, test: None, inputs, outputs: out_channels })
}

fn watch(faults: Arc<Faults>, side: usize) -> impl FnMut(cpal::Error) + Send + 'static {
    move |error| match error.kind() {
        ErrorKind::Xrun => {
            faults.gaps.fetch_add(1, Relaxed);
            faults.new_gap[side].store(true, Relaxed);
        }
        ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied => {}
        _ => faults.lost.store(true, Relaxed),
    }
}

const LONGEST: usize = 8192 * 64;

fn take<T: SizedSample + Send + 'static>(device: &cpal::Device, config: StreamConfig, mut into: TakeIn, faults: Arc<Faults>) -> Result<cpal::Stream, &'static str>
where
    f32: FromSample<T>,
{
    let (mut samples, calls) = (vec![0f32; LONGEST], faults.clone());
    device
        .build_input_stream(
            config,
            move |data: &[T], info: &cpal::InputCallbackInfo| {
                calls.alive.fetch_add(1, Relaxed);
                let time = info.timestamp().capture.as_nanos() as u64;
                let samples = &mut samples[..data.len().min(LONGEST)];
                for (sample, value) in samples.iter_mut().zip(data) {
                    *sample = f32::from_sample_(*value);
                }
                into(samples, time);
            },
            watch(faults, 0),
            Some(Duration::from_secs(5)),
        )
        .map_err(code)
}

fn give<T: SizedSample + FromSample<f32> + Send + 'static>(device: &cpal::Device, config: StreamConfig, mut out_of: OutOf, faults: Arc<Faults>) -> Result<cpal::Stream, &'static str> {
    let (mut samples, calls) = (vec![0f32; LONGEST], faults.clone());
    device
        .build_output_stream(
            config,
            move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
                calls.alive.fetch_add(1, Relaxed);
                let time = info.timestamp().playback.as_nanos() as u64;
                let samples = &mut samples[..data.len().min(LONGEST)];
                out_of(samples, time);
                for (value, sample) in data.iter_mut().zip(samples) {
                    *value = T::from_sample_(*sample);
                }
            },
            watch(faults, 1),
            Some(Duration::from_secs(5)),
        )
        .map_err(code)
}

// ---------------------------------------------------------------- the test card

/// How late the test card's headphones and microphones are, in frames.
pub const TEST_OUT: u64 = 700;
pub const TEST_IN: u64 = 300;

/// Input 1 hears what comes out of output 1, like a microphone in front of the headphones.
/// Input 2 counts samples, so that a single missing one is noticed. The others are quiet tones.
fn open_test(wish: &Wish, faults: Arc<Faults>, faster: f64, make: impl FnOnce(u16, u16) -> (TakeIn, OutOf)) -> Open {
    let (inputs, outputs) = (if wish.input.is_some() { 8 } else { 0 }, 2);
    let (mut into, mut out_of) = make(inputs, outputs);
    let (rate, size, closing) = (wish.rate as u64, wish.buffer as usize, Arc::new(AtomicBool::new(false)));
    let stop = closing.clone();
    let thread = std::thread::spawn(move || {
        let (began, base) = (Instant::now(), 1_000_000_000_000u64);
        let mut air = std::collections::VecDeque::from(vec![0f32; (TEST_OUT + TEST_IN) as usize]);
        let (mut out, mut taken, mut frame) = (vec![0f32; size * 2], vec![0f32; size * inputs as usize], 0u64);
        while !stop.load(Relaxed) && !faults.lost.load(Relaxed) {
            let time = |frame: u64| base + (frame as u128 * 1_000_000_000 / rate as u128) as u64;
            faults.alive.fetch_add(1, Relaxed);
            out.fill(0.0);
            out_of(&mut out, time(frame + TEST_OUT));
            for index in 0..size {
                air.push_back(out[index * 2]);
                let heard = air.pop_front().unwrap_or(0.0);
                if inputs > 0 {
                    let count = frame + index as u64;
                    let place = &mut taken[index * inputs as usize..][..inputs as usize];
                    place[0] = heard;
                    place[1] = (count % 8_000_000) as f32 / 8_388_608.0;
                    for (number, sample) in place.iter_mut().enumerate().skip(2) {
                        *sample = (count as f64 * (110 * number) as f64 * std::f64::consts::TAU / rate as f64).sin() as f32 * 0.25;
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
    Open { _streams: vec![], test: Some((closing, thread)), inputs, outputs }
}
