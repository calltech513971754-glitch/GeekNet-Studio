//! Reads what the tracks play: the clips from the disk, with their fades, as one long strip for each track.

use crate::dsp::BLOCK;
use crate::model::Track;
use crate::wav::Reader;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Where one clip is on the disk, and where it is heard.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Piece {
    pub path: String,
    pub at: i64,
    pub from: i64,
    pub length: i64,
    pub fade_in: i64,
    pub fade_out: i64,
}

pub fn pieces(track: &Track, folder: &Path) -> Vec<Piece> {
    track
        .clips
        .iter()
        .filter_map(|clip| {
            let take = track.take(clip.take)?;
            let path = folder.join(&take.file).to_string_lossy().into_owned();
            Some(Piece { path, at: clip.at, from: take.from + clip.from, length: clip.length, fade_in: clip.fade_in, fade_out: clip.fade_out })
        })
        .collect()
}

pub struct Tape {
    pieces: Vec<(Piece, Option<Reader>)>,
    smooth: i64,
    pub missing: bool, // a file is gone or cannot be read
}

impl Tape {
    pub fn new(pieces: &[Piece], rate: u32) -> Self {
        let mut missing = false;
        let pieces = pieces
            .iter()
            .map(|piece| {
                let reader = Reader::open(Path::new(&piece.path)).ok();
                missing |= reader.is_none();
                (piece.clone(), reader)
            })
            .collect();
        Tape { pieces, smooth: rate as i64 / 333, missing }
    }

    /// Adds this track's sound from a place in the song on. Before the beginning there is silence.
    pub fn read(&mut self, at: i64, left: &mut [f32], right: &mut [f32]) {
        left.fill(0.0);
        right.fill(0.0);
        let end = at + left.len() as i64;
        let (mut a, mut b) = ([0.0; BLOCK], [0.0; BLOCK]);
        for (piece, reader) in &mut self.pieces {
            let (mut place, last) = (at.max(piece.at), end.min(piece.at + piece.length));
            let Some(reader) = reader else { continue };
            // Every cut has a fade of three milliseconds, or it would click.
            let (rise, fall) = (piece.fade_in.max(self.smooth).min(piece.length / 2), piece.fade_out.max(self.smooth).min(piece.length / 2));
            while place < last {
                let count = (last - place).min(BLOCK as i64) as usize;
                let inside = place - piece.at;
                if reader.read((piece.from + inside) as u64, &mut a[..count], &mut b[..count]).is_err() {
                    self.missing = true;
                    break;
                }
                let target = (place - at) as usize;
                for index in 0..count {
                    let here = inside + index as i64;
                    let mut gain = 1.0;
                    if here < rise {
                        gain = here as f32 / rise as f32;
                    }
                    if here >= piece.length - fall {
                        gain *= (piece.length - here) as f32 / fall as f32;
                    }
                    left[target + index] += a[index] * gain;
                    right[target + index] += b[index] * gain;
                }
                place += count as i64;
            }
        }
    }
}
