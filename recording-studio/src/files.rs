//! Files that come in, such as a backing track, and songs that go out.

use crate::dsp::{BLOCK, Mixer, QUIET};
use crate::model::{Project, Strip};
use crate::tape::{Tape, pieces};
use crate::wav::Writer;
use flacenc::component::BitRepr;
use flacenc::error::Verify;
use mp3lame_encoder::{Bitrate, Builder, DualPcm, FlushNoGap, Quality};
use std::fs::File;
use std::io::Write;
use std::path::Path;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

const MAX_SECONDS: u64 = 4 * 3600;

/// Changes the sample rate, with a filter of 64 samples around each point.
pub struct Resampler {
    step: f64,
    at: f64,
    kernel: Vec<f32>,
    waiting: [Vec<f32>; 2],
}

const WIDTH: usize = 32;
const PHASES: usize = 512;

impl Resampler {
    pub fn new(from: u32, to: u32) -> Self {
        let step = from as f64 / to as f64;
        // Cuts just below the lower one of the two rates.
        let edge = (1.0 / step).min(1.0) * 0.96;
        let mut kernel = Vec::with_capacity((PHASES + 1) * WIDTH * 2);
        for phase in 0..=PHASES {
            for tap in 0..WIDTH * 2 {
                let x = tap as f64 - (WIDTH as f64 - 1.0) - phase as f64 / PHASES as f64;
                let sinc = if x.abs() < 1e-9 { edge } else { (std::f64::consts::PI * x * edge).sin() / (std::f64::consts::PI * x) };
                let part = (x / WIDTH as f64).clamp(-1.0, 1.0);
                let window = 0.42 + 0.5 * (std::f64::consts::PI * part).cos() + 0.08 * (std::f64::consts::TAU * part).cos();
                kernel.push((sinc * window) as f32);
            }
        }
        // Half a filter of silence first, so that the first sample stays first.
        Resampler { step, at: 0.0, kernel, waiting: [0, 1].map(|_| vec![0.0; WIDTH - 1]) }
    }

    pub fn run(&mut self, input: [&[f32]; 2], output: &mut [Vec<f32>; 2]) {
        for side in 0..2 {
            self.waiting[side].extend_from_slice(input[side]);
        }
        while self.at as usize + WIDTH * 2 <= self.waiting[0].len() {
            let (whole, part) = (self.at as usize, self.at.fract() * PHASES as f64);
            let (phase, blend) = (part as usize, part.fract() as f32);
            let (one, two) = (&self.kernel[phase * WIDTH * 2..][..WIDTH * 2], &self.kernel[(phase + 1) * WIDTH * 2..][..WIDTH * 2]);
            for side in 0..2 {
                let around = &self.waiting[side][whole..whole + WIDTH * 2];
                output[side].push(around.iter().zip(one).zip(two).map(|((sample, a), b)| sample * (a + (b - a) * blend)).sum());
            }
            self.at += self.step;
        }
        let done = self.at as usize;
        self.at -= done as f64;
        for side in &mut self.waiting {
            side.drain(..done.min(side.len()));
        }
    }
}

fn open(source: File, extension: &str) -> Result<Box<dyn FormatReader>, &'static str> {
    let stream = MediaSourceStream::new(Box::new(source), Default::default());
    let mut hint = Hint::new();
    hint.with_extension(extension);
    let options = FormatOptions { enable_gapless: true, ..Default::default() };
    Ok(symphonia::default::get_probe().format(&hint, stream, &options, &MetadataOptions::default()).map_err(|_| "bad_sound")?.format)
}

/// How long a sound file is, as far as it says so itself, and its sample rate.
pub fn measure(source: File, extension: &str) -> Result<(Option<f64>, Option<u32>), &'static str> {
    let format = open(source, extension)?;
    let about = &format.tracks().iter().find(|track| track.codec_params.codec != CODEC_TYPE_NULL).ok_or("bad_sound")?.codec_params;
    let seconds = about.n_frames.zip(about.sample_rate).map(|(frames, rate)| frames as f64 / rate.max(1) as f64);
    Ok((seconds.filter(|seconds| seconds.is_finite()), about.sample_rate))
}

/// Turns a sound file into a recording of this studio. Gives back its frames, or a code of what is wrong.
pub fn import(source: File, extension: &str, target: &Path, rate: u32) -> Result<u64, &'static str> {
    let mut format = open(source, extension)?;
    let track = format.tracks().iter().find(|track| track.codec_params.codec != CODEC_TYPE_NULL).ok_or("bad_sound")?;
    let number = track.id;
    let mut decoder = symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default()).map_err(|_| "bad_sound")?;
    let mut out: Option<(Writer, Resampler, u32, usize)> = None;
    let mut finished = [vec![], vec![]];
    let mut together = vec![];
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(Error::IoError(error)) if error.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(_) => break,
        };
        if packet.track_id() != number {
            continue;
        }
        let sound = match decoder.decode(&packet) {
            Ok(sound) => sound,
            Err(Error::DecodeError(_)) => continue, // one damaged piece
            Err(_) => return Err("bad_sound"),
        };
        let (spec, frames) = (*sound.spec(), sound.capacity() as u64);
        let channels = spec.channels.count();
        if channels == 0 || !(8000..=192_000).contains(&spec.rate) {
            return Err("bad_sound");
        }
        let mut samples = SampleBuffer::<f32>::new(frames, spec);
        samples.copy_interleaved_ref(sound);
        if out.is_none() {
            let writer = Writer::create(target, channels.min(2) as u16, rate).map_err(|_| "disk")?;
            out = Some((writer, Resampler::new(spec.rate, rate), spec.rate, channels));
        }
        let (writer, resampler, first_rate, first_channels) = out.as_mut().unwrap();
        if (spec.rate, channels) != (*first_rate, *first_channels) {
            return Err("bad_sound");
        }
        let count = samples.samples().len() / channels;
        let side = |number: usize| (0..count).map(|frame| samples.samples()[frame * channels + number.min(channels - 1)]).collect::<Vec<f32>>();
        let (left, right) = (side(0), side(1));
        if spec.rate == rate {
            finished = [left, right];
        } else {
            finished.iter_mut().for_each(Vec::clear);
            resampler.run([&left, &right], &mut finished);
        }
        weave(&finished, channels.min(2), &mut together);
        writer.write(&together).map_err(|_| "disk")?;
        if writer.frames > MAX_SECONDS * rate as u64 || writer.full() {
            return Err("too_long");
        }
    }
    let (mut writer, mut resampler, first_rate, channels) = out.ok_or("bad_sound")?;
    if first_rate != rate {
        finished.iter_mut().for_each(Vec::clear);
        resampler.run([&[0.0; WIDTH]; 2], &mut finished);
        weave(&finished, channels.min(2), &mut together);
        writer.write(&together).map_err(|_| "disk")?;
    }
    let frames = writer.finish().map_err(|_| "disk")?;
    if frames == 0 { Err("bad_sound") } else { Ok(frames) }
}

fn weave(sides: &[Vec<f32>; 2], channels: usize, together: &mut Vec<f32>) {
    together.clear();
    for index in 0..sides[0].len() {
        together.push(sides[0][index]);
        if channels == 2 {
            together.push(sides[1][index]);
        }
    }
}

// ---------------------------------------------------------------- export

pub const FORMATS: [&str; 3] = ["wav", "flac", "mp3"];

/// Plays the project into memory, without a sound card. only: one track, with its own treatment, as a stem.
/// Every stem is as long as the song, so they fall into place in any other program.
pub fn render(project: &Project, folder: &Path, only: Option<u32>, progress: &dyn Fn(f32) -> bool) -> Result<[Vec<f32>; 2], &'static str> {
    let mut project = project.clone();
    if let Some(id) = only {
        project.tracks.retain(|track| track.id == id);
        for track in &mut project.tracks {
            (track.strip.muted, track.strip.solo) = (false, false);
        }
        // The treatment of the whole mix belongs to the whole mix.
        project.master = crate::model::Master { volume: 0.0, tones: [0.0; 5], press: 0.0, limit: false, ..project.master };
    }
    let strips: Vec<Strip> = project.tracks.iter().map(|track| track.strip).collect();
    let mut mixer = Mixer::new(project.rate, &strips, project.master, project.tempo);
    let mut tapes: Vec<Tape> = project.tracks.iter().map(|track| Tape::new(&pieces(track, folder), project.rate)).collect();
    if tapes.iter().any(|tape| tape.missing) {
        return Err("file_missing");
    }
    let wet = project.tracks.iter().any(|track| !track.strip.bypass && (track.strip.room > 0.0 || track.strip.echo > 0.0));
    let (delay, length) = (mixer.delay(), project.length() as usize);
    let tail = if wet { (project.master.room_seconds.max(2.0) * project.rate as f32) as usize } else { 0 };
    let mut result = [0, 1].map(|_| Vec::with_capacity(length + tail + delay + BLOCK));
    while result[0].len() < length + tail + delay {
        let (mut mix, at) = (QUIET, result[0].len());
        mixer.begin(&mut mix);
        for (index, tape) in tapes.iter_mut().enumerate() {
            let mut block = QUIET;
            let [left, right] = &mut block;
            tape.read(at as i64, left, right);
            mixer.add(index, &mut block, BLOCK, &mut mix);
        }
        mixer.finish(&mut mix, BLOCK);
        for side in 0..2 {
            result[side].extend_from_slice(&mix[side]);
        }
        if at / BLOCK % 200 == 0 && !progress(at as f32 / (length + tail) as f32) {
            return Err("cancelled");
        }
    }
    if tapes.iter().any(|tape| tape.missing) {
        return Err("file_missing");
    }
    for side in &mut result {
        side.drain(..delay);
        side.truncate(length + tail);
    }
    Ok(result)
}

/// Makes the loudest sample as loud as this, in decibels.
pub fn normalize(sides: &mut [Vec<f32>; 2], peak: f32) {
    let loudest = sides.iter().flatten().fold(0f32, |peak, sample| peak.max(sample.abs()));
    if loudest > 1e-5 {
        let gain = 10f32.powf(peak / 20.0) / loudest;
        sides.iter_mut().flatten().for_each(|sample| *sample *= gain);
    }
}

pub fn write(sides: &[Vec<f32>; 2], rate: u32, format: &str, title: &str, target: &Path) -> Result<(), &'static str> {
    match format {
        "wav" => {
            let mut writer = Writer::create(target, 2, rate).map_err(|_| "disk")?;
            let mut together = vec![];
            weave(sides, 2, &mut together);
            writer.write(&together).map_err(|_| "disk")?;
            writer.finish().map_err(|_| "disk").map(|_| ())
        }
        "flac" => {
            let samples: Vec<i32> = (0..sides[0].len()).flat_map(|index| [crate::wav::to_24(sides[0][index]), crate::wav::to_24(sides[1][index])]).collect();
            let config = flacenc::config::Encoder::default().into_verified().map_err(|_| "internal")?;
            let source = flacenc::source::MemSource::from_samples(&samples, 2, 24, rate as usize);
            let stream = flacenc::encode_with_fixed_block_size(&config, source, config.block_size).map_err(|_| "internal")?;
            let mut sink = flacenc::bitsink::ByteSink::new();
            stream.write(&mut sink).map_err(|_| "internal")?;
            save(target, sink.as_slice())
        }
        "mp3" => {
            // MP3 knows nothing above 48 kHz.
            let (rate, sides) = if rate > 48000 {
                let mut lower = [vec![], vec![]];
                let mut resampler = Resampler::new(rate, 48000);
                resampler.run([&sides[0], &sides[1]], &mut lower);
                resampler.run([&[0.0; WIDTH]; 2], &mut lower);
                (48000, std::borrow::Cow::Owned(lower))
            } else {
                (rate, std::borrow::Cow::Borrowed(sides))
            };
            let mut encoder = Builder::new()
                .and_then(|builder| {
                    builder.with_num_channels(2).ok()?.with_sample_rate(rate).ok()?.with_brate(Bitrate::Kbps320).ok()?.with_quality(Quality::Best).ok()
                })
                .and_then(|builder| builder.build().ok())
                .ok_or("internal")?;
            let mut result = tag(title);
            for (left, right) in sides[0].chunks(1 << 16).zip(sides[1].chunks(1 << 16)) {
                result.reserve(mp3lame_encoder::max_required_buffer_size(left.len()));
                encoder.encode_to_vec(DualPcm { left, right }, &mut result).map_err(|_| "internal")?;
            }
            result.reserve(7200 * 2);
            encoder.flush_to_vec::<FlushNoGap>(&mut result).map_err(|_| "internal")?;
            save(target, &result)
        }
        _ => Err("bad_request"),
    }
}

/// The title as ID3 2.4, which takes any language.
fn tag(title: &str) -> Vec<u8> {
    let size = title.len().min(400) + 1;
    let title = &title.as_bytes()[..size - 1];
    let seven = |value: usize| [(value >> 21) as u8 & 127, (value >> 14) as u8 & 127, (value >> 7) as u8 & 127, value as u8 & 127];
    [&b"ID3\x04\0\0"[..], &seven(size + 10), b"TIT2", &seven(size), &[0, 0, 3], title].concat()
}

fn save(target: &Path, data: &[u8]) -> Result<(), &'static str> {
    let mut file = File::create_new(target).map_err(|_| "disk")?;
    file.write_all(data).and_then(|_| file.sync_all()).map_err(|_| "disk")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_sample_rate_changes_neither_pitch_nor_place() {
        for (from, to) in [(44100, 48000), (48000, 44100), (96000, 48000), (22050, 48000)] {
            let tone = |index: usize, rate: u32| (index as f64 * 997.0 * std::f64::consts::TAU / rate as f64).sin() as f32 * 0.5;
            let input: Vec<f32> = (0..from as usize).map(|index| tone(index, from)).collect();
            let mut output = [vec![], vec![]];
            let mut resampler = Resampler::new(from, to);
            for piece in input.chunks(1000) {
                resampler.run([piece, piece], &mut output);
            }
            resampler.run([&[0.0; WIDTH]; 2], &mut output);
            assert!((output[0].len() as i64 - to as i64).abs() <= 2, "{}", output[0].len());
            for index in 500..to as usize - 500 {
                assert!((output[0][index] - tone(index, to)).abs() < 5e-4, "{from} to {to}, {index}: {} {}", output[0][index], tone(index, to));
            }
        }
    }
}
