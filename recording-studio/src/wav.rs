//! Recordings as WAV, 24 bits. The header is brought up to date while recording, so a file stays whole
//! when the power goes out, except for the last second.

use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

const HEADER: u64 = 44;
/// A WAV file cannot say that it is longer than this.
pub const MAX_BYTES: u64 = u32::MAX as u64 - 4096;

pub struct Writer {
    file: BufWriter<File>,
    channels: u16,
    pub rate: u32,
    pub frames: u64,
}

fn header(channels: u16, rate: u32, frames: u64) -> [u8; HEADER as usize] {
    let (frame, mut head) = (channels as u32 * 3, [0; HEADER as usize]);
    let bytes = (frames * frame as u64) as u32;
    head[0..4].copy_from_slice(b"RIFF");
    head[4..8].copy_from_slice(&(bytes + bytes % 2 + 36).to_le_bytes());
    head[8..16].copy_from_slice(b"WAVEfmt ");
    head[16..20].copy_from_slice(&16u32.to_le_bytes());
    head[20..22].copy_from_slice(&1u16.to_le_bytes());
    head[22..24].copy_from_slice(&channels.to_le_bytes());
    head[24..28].copy_from_slice(&rate.to_le_bytes());
    head[28..32].copy_from_slice(&(rate * frame).to_le_bytes());
    head[32..34].copy_from_slice(&(frame as u16).to_le_bytes());
    head[34..36].copy_from_slice(&24u16.to_le_bytes());
    head[36..40].copy_from_slice(b"data");
    head[40..44].copy_from_slice(&bytes.to_le_bytes());
    head
}

pub fn to_24(sample: f32) -> i32 {
    ((sample as f64 * 8_388_608.0).round() as i32).clamp(-8_388_608, 8_388_607)
}

impl Writer {
    pub fn create(path: &Path, channels: u16, rate: u32) -> io::Result<Self> {
        let mut file = BufWriter::with_capacity(1 << 17, OpenOptions::new().write(true).create_new(true).open(path)?);
        file.write_all(&header(channels, rate, 0))?;
        Ok(Writer { file, channels, rate, frames: 0 })
    }

    pub fn full(&self) -> bool {
        self.frames * self.channels as u64 * 3 >= MAX_BYTES - (1 << 20)
    }

    /// Whole frames, one channel after the other.
    pub fn write(&mut self, samples: &[f32]) -> io::Result<()> {
        for sample in samples {
            self.file.write_all(&to_24(*sample).to_le_bytes()[..3])?;
        }
        self.frames += (samples.len() / self.channels as usize) as u64;
        Ok(())
    }

    /// Puts what was written so far on the disk itself.
    pub fn settle(&mut self) -> io::Result<()> {
        self.file.flush()?;
        let file = self.file.get_mut();
        file.sync_data()?;
        file.seek(SeekFrom::Start(0))?;
        file.write_all(&header(self.channels, self.rate, self.frames))?;
        file.seek(SeekFrom::End(0))?;
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<u64> {
        if self.frames * self.channels as u64 * 3 % 2 == 1 {
            self.file.write_all(&[0])?;
        }
        self.settle()?;
        self.file.get_mut().sync_all()?;
        Ok(self.frames)
    }
}

pub struct Reader {
    file: File,
    pub channels: usize,
    pub rate: u32,
    pub frames: u64,
    bytes: Vec<u8>,
}

fn broken(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_string())
}

impl Reader {
    /// Only what Writer makes. The length comes from the file itself, because after a power cut the header is behind.
    pub fn open(path: &Path) -> io::Result<Self> {
        let mut file = File::open(path)?;
        let mut head = [0; HEADER as usize];
        file.read_exact(&mut head)?;
        let word = |at: usize| u32::from_le_bytes(head[at..at + 4].try_into().unwrap());
        let channels = u16::from_le_bytes([head[22], head[23]]) as usize;
        if &head[0..4] != b"RIFF" || &head[8..16] != b"WAVEfmt " || &head[36..40] != b"data" || head[34] != 24 || !(1..=2).contains(&channels) || !(8000..=192_000).contains(&word(24)) {
            return Err(broken("not a recording of this studio"));
        }
        let frames = (file.metadata()?.len() - HEADER) / (channels as u64 * 3);
        Ok(Reader { file, channels, rate: word(24), frames, bytes: vec![] })
    }

    /// Reads from a frame on, into both sides. What is past the end is silence.
    pub fn read(&mut self, from: u64, left: &mut [f32], right: &mut [f32]) -> io::Result<()> {
        left.fill(0.0);
        right.fill(0.0);
        let frames = (left.len() as u64).min(self.frames.saturating_sub(from)) as usize;
        if frames == 0 {
            return Ok(());
        }
        let size = self.channels * 3;
        self.bytes.resize(frames * size, 0);
        self.file.seek(SeekFrom::Start(HEADER + from * size as u64))?;
        self.file.read_exact(&mut self.bytes)?;
        let sample = |at: usize| (i32::from_le_bytes([0, self.bytes[at], self.bytes[at + 1], self.bytes[at + 2]]) >> 8) as f32 / 8_388_608.0;
        for index in 0..frames {
            left[index] = sample(index * size);
            right[index] = if self.channels == 2 { sample(index * size + 3) } else { left[index] };
        }
        Ok(())
    }
}

/// The lowest and the highest point of every hundredth of a second, as bytes, to draw a recording.
pub fn shape(path: &Path, from: u64, length: u64) -> io::Result<Vec<u8>> {
    let mut reader = Reader::open(path)?;
    let step = (reader.rate / 100) as usize;
    let count = length.min(reader.frames.saturating_sub(from)).div_ceil(step as u64);
    let mut result = Vec::with_capacity(count as usize * 2);
    // Many steps at a time: a long recording is read in a moment.
    let (mut left, mut right) = (vec![0.0; step * 64], vec![0.0; step * 64]);
    for part in (0..count).step_by(64) {
        reader.read(from + part * step as u64, &mut left, &mut right)?;
        for index in 0..(count - part).min(64) as usize {
            let sides = [&left, &right].map(|side| &side[index * step..(index + 1) * step]);
            let (low, high) = sides.iter().flat_map(|side| side.iter()).fold((0f32, 0f32), |(low, high), sample| (low.min(*sample), high.max(*sample)));
            result.extend([low, high].map(|value| (value * 127.0).round().clamp(-127.0, 127.0) as i8 as u8));
        }
    }
    Ok(result)
}

/// Brings the header of a recording that was cut off up to date. Gives back its frames.
pub fn repair(path: &Path) -> io::Result<u64> {
    let found = Reader::open(path)?;
    let mut file = OpenOptions::new().write(true).open(path)?;
    let bytes = found.frames * found.channels as u64 * 3;
    file.set_len(HEADER + bytes)?;
    file.write_all(&header(found.channels as u16, found.rate, found.frames))?;
    if bytes % 2 == 1 {
        file.seek(SeekFrom::End(0))?;
        file.write_all(&[0])?;
    }
    file.sync_all()?;
    Ok(found.frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_24_bit_value_survives() {
        let path = std::env::temp_dir().join(format!("geeknet-wav-{}.wav", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let values: Vec<i32> = (-8_388_608..8_388_608).step_by(9973).chain([8_388_607, 0, -1, 1]).collect();
        let mut writer = Writer::create(&path, 1, 48000).unwrap();
        writer.write(&values.iter().map(|value| *value as f32 / 8_388_608.0).collect::<Vec<_>>()).unwrap();
        writer.settle().unwrap();
        drop(writer); // as if the power went out: nothing was finished
        let cut = std::fs::metadata(&path).unwrap().len() - 1;
        OpenOptions::new().write(true).open(&path).unwrap().set_len(cut).unwrap(); // in the middle of a sample
        assert_eq!(repair(&path).unwrap() as usize, values.len() - 1);
        let mut reader = Reader::open(&path).unwrap();
        let (mut left, mut right) = (vec![0.0; values.len()], vec![0.0; values.len()]);
        reader.read(0, &mut left, &mut right).unwrap();
        for (index, value) in values[..values.len() - 1].iter().enumerate() {
            assert_eq!(to_24(left[index]), *value);
        }
        std::fs::remove_file(&path).unwrap();
    }
}
