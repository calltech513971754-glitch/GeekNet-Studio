//! A project: its tracks, what was recorded, how it is cut and how it is mixed.
//! Places and lengths in a song are frames at the project's own sample rate.

use serde::{Deserialize, Serialize};

use crate::plug::{Kind, MOST_PLUGS};
use crate::tune::{Note, STEPS, Wishes, sound_plan};

pub const MAX_TRACKS: usize = 48;
/// Inputs from here on are not of the sound card: the keys, left and right, and then the band.
pub const OWN: u16 = 100;
pub const BANDS: [f32; 5] = [100.0, 300.0, 1000.0, 3500.0, 10000.0];

/// The treatment of one track. Nothing here changes a recording; it is applied while playing and exporting.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Strip {
    pub volume: f32, // decibels; -60 is silence
    pub pan: f32,    // -1 left, 1 right
    pub muted: bool,
    pub solo: bool,
    pub bypass: bool, // hear it without any treatment, only volume and pan
    pub cut: bool,    // remove what is below a voice
    pub tones: [f32; 5],
    pub gate: f32,  // decibels; -80 is off
    pub ess: f32,   // 0 to 1
    pub press: f32, // 0 to 1
    pub room: f32,  // 0 to 1, how much goes to the reverb
    pub echo: f32,  // 0 to 1, how much goes to the delay
}

impl Default for Strip {
    fn default() -> Self {
        Strip { volume: 0.0, pan: 0.0, muted: false, solo: false, bypass: false, cut: false, tones: [0.0; 5], gate: -80.0, ess: 0.0, press: 0.0, room: 0.0, echo: 0.0 }
    }
}

impl Strip {
    pub fn valid(&self) -> bool {
        (-60.0..=12.0).contains(&self.volume)
            && (-1.0..=1.0).contains(&self.pan)
            && self.tones.iter().all(|tone| (-15.0..=15.0).contains(tone))
            && (-80.0..=0.0).contains(&self.gate)
            && [self.ess, self.press, self.room, self.echo].iter().all(|value| (0.0..=1.0).contains(value))
    }
}

/// The whole mix, after the tracks.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Master {
    pub volume: f32,
    pub tones: [f32; 5],
    pub press: f32,
    pub limit: bool,
    pub ceiling: f32,      // decibels, for the limiter
    pub room_seconds: f32, // how long the reverb rings
    pub echo_beats: f32,
    pub echo_back: f32, // how much of the delay is repeated
}

impl Default for Master {
    fn default() -> Self {
        Master { volume: 0.0, tones: [0.0; 5], press: 0.0, limit: true, ceiling: -1.0, room_seconds: 1.8, echo_beats: 0.75, echo_back: 0.35 }
    }
}

impl Master {
    pub fn valid(&self) -> bool {
        (-60.0..=12.0).contains(&self.volume)
            && self.tones.iter().all(|tone| (-15.0..=15.0).contains(tone))
            && (0.0..=1.0).contains(&self.press)
            && (-12.0..=0.0).contains(&self.ceiling)
            && (0.3..=6.0).contains(&self.room_seconds)
            && (0.125..=2.0).contains(&self.echo_beats)
            && (0.0..=0.85).contains(&self.echo_back)
    }
}

/// A plug-in as it stands in a track, or in the whole mix.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plug {
    pub id: u32,
    pub kind: Kind,
    pub code: String, // its own number, by which it is found on any computer
    pub name: String,
    pub maker: String,
    pub on: bool,
    #[serde(default = "all", skip_serializing_if = "is_all")]
    pub wet: f32, // how much of it is heard while it is on: from 0, the sound as it came, to 1
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>, // the file with its settings, in the project's folder. None: as it comes
}

fn all() -> f32 {
    1.0
}

fn is_all(wet: &f32) -> bool {
    *wet == 1.0
}

impl Plug {
    /// From 0, nothing of it, to 1.
    pub fn heard(&self) -> f32 {
        if self.on { self.wet } else { 0.0 }
    }
}

/// Plug-ins that stand one after the other.
fn sound_plugs(plugs: &[Plug]) -> bool {
    let plain = |text: &str, most: usize| text.chars().count() <= most && !text.chars().any(char::is_control);
    plugs.len() <= MOST_PLUGS && plugs.iter().all(|plug| (0.0..=1.0).contains(&plug.wet) && !plug.code.is_empty() && plain(&plug.code, 200) && plain(&plug.name, 120) && plain(&plug.maker, 120) && plug.state.as_deref().is_none_or(safe_state))
}

/// One recording, or one round of a loop. The file is never changed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Take {
    pub id: u32,
    pub file: String, // in the project's audio folder
    pub from: i64,    // where in the file it begins
    pub length: i64,
    pub at: i64, // where in the song it was sung; may be before the beginning
    pub created: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tuned: Option<Tuned>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub played: Option<u32>, // the take whose notes were played again, maybe after somebody changed them, and gave this one
}

/// Which recording a take was made from by moving its notes, and how, so that it can be done again in another way.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tuned {
    pub of: u32,
    pub plan: Vec<Note>,
    #[serde(default)]
    pub how: Wishes,
}

/// A piece of a take that is heard.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: u32,
    pub take: u32,
    pub at: i64,
    pub from: i64, // from the beginning of the take
    pub length: i64,
    #[serde(default)]
    pub fade_in: i64,
    #[serde(default)]
    pub fade_out: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: u32,
    pub name: String,
    pub inputs: Vec<u16>, // the channels of the audio interface: none, one, or two for stereo
    pub armed: bool,
    pub monitor: bool, // hear the input through the computer
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub notes: bool, // what a KORG plays while it is recorded is written down too
    pub strip: Strip,
    pub other: Strip, // the other side of the A/B comparison
    pub side: bool,   // whether B is heard now
    #[serde(default)]
    pub cue: Option<f32>, // decibels in the singer's headphones. None: as loud as in the mix
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plugs: Vec<Plug>, // after the strip's own treatment, and before the fader
    pub takes: Vec<Take>,
    pub clips: Vec<Clip>,
}

impl Track {
    pub fn new(id: u32, name: String) -> Self {
        Track { id, name, inputs: vec![], armed: false, monitor: false, notes: false, strip: Strip::default(), other: Strip::default(), side: false, cue: None, plugs: vec![], takes: vec![], clips: vec![] }
    }

    pub fn take(&self, id: u32) -> Option<&Take> {
        self.takes.iter().find(|take| take.id == id)
    }

    /// The recording of which a take was made, by moving its notes or by playing them again.
    fn source(&self, id: u32) -> u32 {
        self.take(id).and_then(|take| take.tuned.as_ref().map(|tuned| tuned.of).or(take.played)).map_or(id, |of| self.source(of))
    }

    /// Where a take is heard. When it is not, where something else is that was made of the same recording.
    pub fn heard(&self, take: u32) -> Vec<&Clip> {
        let these: Vec<_> = self.clips.iter().filter(|clip| clip.take == take).collect();
        if these.is_empty() { self.clips.iter().filter(|clip| self.source(clip.take) == self.source(take)).collect() } else { these }
    }

    /// Takes over a take of another track, and the recording that it was made from. Gives back what it is called here.
    pub fn adopt(&mut self, other: &Track, id: u32, next: &mut u32) -> Option<u32> {
        let take = other.take(id)?.clone();
        if let Some(same) = self.takes.iter().find(|known| (&known.file, known.from, known.length) == (&take.file, take.from, take.length)) {
            return Some(same.id);
        }
        let mut find = |of: u32| self.adopt(other, of, next).unwrap_or(of);
        let (tuned, played) = (take.tuned.map(|tuned| Tuned { of: find(tuned.of), ..tuned }), take.played.map(&mut find));
        let id = new_id(next);
        self.takes.push(Take { id, tuned, played, ..take });
        Some(id)
    }

    /// Empties a part of the track. Whatever is cut stays in its take.
    pub fn carve(&mut self, start: i64, end: i64, next: &mut u32) {
        let mut kept = Vec::with_capacity(self.clips.len() + 1);
        for clip in self.clips.drain(..) {
            let clip_end = clip.at + clip.length;
            if clip_end <= start || clip.at >= end {
                kept.push(clip);
                continue;
            }
            if clip.at < start {
                kept.push(Clip { length: start - clip.at, fade_out: 0, ..clip.clone() });
            }
            if clip_end > end {
                let id = if clip.at < start { new_id(next) } else { clip.id };
                kept.push(Clip { id, at: end, from: clip.from + end - clip.at, length: clip_end - end, fade_in: 0, ..clip });
            }
        }
        self.clips = kept;
    }

    /// Lets a take be heard in a part of the song, instead of whatever is there.
    pub fn choose(&mut self, take: u32, start: i64, end: i64, next: &mut u32) -> bool {
        let Some(found) = self.take(take) else { return false };
        let (start, end, from) = (start.max(found.at).max(0), end.min(found.at + found.length), found.at);
        if end <= start {
            return false;
        }
        self.carve(start, end, next);
        self.clips.push(Clip { id: new_id(next), take, at: start, from: start - from, length: end - start, fade_in: 0, fade_out: 0 });
        self.clips.sort_by_key(|clip| clip.at);
        true
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub format: u32,
    pub name: String,
    pub client: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub album: String,
    pub notes: String,
    pub stage: String,
    pub created: u64,
    pub rate: u32,
    pub tempo: f64,
    pub beats: u32,
    pub next: u32,
    pub tracks: Vec<Track>,
    pub master: Master,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plugs: Vec<Plug>, // of the whole mix, before its volume and the limiter
}

pub const STAGES: [&str; 5] = ["idea", "recording", "editing", "mixing", "done"];
pub const RATES: [u32; 3] = [44100, 48000, 96000];

pub fn new_id(next: &mut u32) -> u32 {
    *next += 1;
    *next
}

impl Project {
    pub fn length(&self) -> i64 {
        self.tracks.iter().flat_map(|track| &track.clips).map(|clip| clip.at + clip.length).max().unwrap_or(0)
    }

    pub fn track(&mut self, id: u32) -> Option<&mut Track> {
        self.tracks.iter_mut().find(|track| track.id == id)
    }

    /// Every plug-in, of the tracks and of the mix.
    pub fn plugs(&self) -> impl Iterator<Item = &Plug> {
        self.tracks.iter().flat_map(|track| &track.plugs).chain(&self.plugs)
    }

    /// The plug-ins among which this one is, and where it is among them.
    pub fn chain(&mut self, id: u32) -> Option<(&mut Vec<Plug>, usize)> {
        let chains = self.tracks.iter_mut().map(|track| &mut track.plugs).chain([&mut self.plugs]);
        chains.into_iter().find_map(|chain| chain.iter().position(|plug| plug.id == id).map(|at| (chain, at)))
    }

    pub fn plug(&mut self, id: u32) -> Option<&mut Plug> {
        self.chain(id).map(|(chain, at)| &mut chain[at])
    }

    /// Whether everything in it makes sense, also when the file was changed by hand.
    pub fn valid(&self) -> bool {
        // Months of sound, and far from the numbers that a computer cannot add up any more.
        const FAR: i64 = 1 << 40;
        self.format == 1
            && RATES.contains(&self.rate)
            && (30.0..=300.0).contains(&self.tempo)
            && (1..=16).contains(&self.beats)
            && self.master.valid()
            && sound_plugs(&self.plugs)
            && self.tracks.len() <= MAX_TRACKS
            && self.tracks.iter().all(|track| {
                track.strip.valid()
                    && sound_plugs(&track.plugs)
                    && track.other.valid()
                    && track.cue.is_none_or(|level| (-60.0..=12.0).contains(&level))
                    && track.inputs.len() <= 2
                    && (track.inputs.iter().all(|input| *input < OWN) || [vec![OWN, OWN + 1], vec![OWN + 2, OWN + 3]].contains(&track.inputs))
                    && track.takes.iter().all(|take| {
                        safe_file(&take.file) && (0..FAR).contains(&take.from) && (0..FAR).contains(&take.length) && (-FAR..FAR).contains(&take.at)
                            // It was made after the recording that it was made from.
                            && take.played.is_none_or(|of| of < take.id)
                            && take.tuned.as_ref().is_none_or(|tuned| tuned.of < take.id && tuned.how.valid() && sound_plan(&tuned.plan, take.length / (self.rate as i64 / STEPS as i64) + 1))
                    })
                    && track.clips.iter().all(|clip| {
                        (0..FAR).contains(&clip.at) && clip.from >= 0 && clip.length > 0 && (0..FAR).contains(&clip.fade_in) && (0..FAR).contains(&clip.fade_out)
                            && track.take(clip.take).is_some_and(|take| clip.from.checked_add(clip.length).is_some_and(|end| end <= take.length))
                    })
            })
    }
}

/// Only names that the studio itself gives, so a project file cannot point anywhere else.
pub fn safe_file(name: &str) -> bool {
    name.strip_suffix(".wav").is_some_and(|stem| !stem.is_empty() && stem.len() <= 64 && stem.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'))
}

/// The notes of a recording lie beside it and are called like it.
pub fn safe_notes(name: &str) -> bool {
    name.strip_suffix(".mid").is_some_and(|stem| safe_file(&format!("{stem}.wav")))
}

/// The same for the settings of a plug-in, which are named after what is in them.
pub fn safe_state(name: &str) -> bool {
    name.strip_suffix(".plug").is_some_and(|stem| stem.len() == 32 && stem.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> Track {
        let mut track = Track::new(1, "x".into());
        for id in [1, 2] {
            track.takes.push(Take { id, file: format!("t{id}.wav"), from: 0, length: 1000, at: 0, created: 0, tuned: None, played: None });
        }
        track
    }

    #[test]
    fn a_new_take_replaces_only_its_part() {
        let (mut track, mut next) = (track(), 10);
        assert!(track.choose(1, 0, 1000, &mut next));
        assert!(track.choose(2, 300, 500, &mut next));
        let heard: Vec<_> = track.clips.iter().map(|clip| (clip.take, clip.at, clip.from, clip.length)).collect();
        assert_eq!(heard, [(1, 0, 0, 300), (2, 300, 300, 200), (1, 500, 500, 500)]);
        let mut ids: Vec<_> = track.clips.iter().map(|clip| clip.id).collect();
        ids.dedup();
        assert_eq!(ids.len(), 3);
        assert!(track.choose(1, 0, 1000, &mut next)); // and back again
        assert_eq!(track.clips.len(), 1);
    }

    #[test]
    fn a_take_that_began_in_the_count_in_is_heard_from_the_start() {
        let (mut track, mut next) = (track(), 10);
        track.takes[0].at = -200;
        assert!(track.choose(1, -500, 5000, &mut next));
        assert_eq!((track.clips[0].at, track.clips[0].from, track.clips[0].length), (0, 200, 800));
        assert!(!track.choose(1, 900, 950, &mut next));
    }

    #[test]
    fn a_tuned_take_moves_with_the_recording_it_was_made_from() {
        let (mut first, mut second, mut next) = (track(), Track::new(5, "y".into()), 10);
        let plan = vec![Note { from: 0, to: 2, pitch: 6000, shift: 20, ..Note::default() }];
        first.takes[1].tuned = Some(Tuned { of: 1, plan: plan.clone(), how: Wishes::default() });
        first.takes.push(Take { id: 3, file: "t3.wav".into(), tuned: None, played: Some(2), ..first.takes[0].clone() });
        assert_eq!(second.adopt(&first, 2, &mut next), Some(12));
        assert_eq!(second.adopt(&first, 2, &mut next), Some(12));
        assert_eq!(second.takes.iter().map(|take| (take.id, take.file.as_str())).collect::<Vec<_>>(), [(11, "t1.wav"), (12, "t2.wav")]);
        assert_eq!(second.takes[1].tuned, Some(Tuned { of: 11, plan, how: Wishes::default() }));
        assert_eq!((second.adopt(&first, 3, &mut next), second.takes[2].played), (Some(13), Some(12)));
        // What an older version wrote says nothing about it, and what is written without it looks as before.
        let old = serde_json::json!({"id": 1, "file": "t1.wav", "from": 0, "length": 1000, "at": 0, "created": 0});
        assert_eq!(serde_json::from_value::<Take>(old.clone()).unwrap(), first.takes[0]);
        assert_eq!(serde_json::to_value(&first.takes[0]).unwrap(), old);
    }

    #[test]
    fn a_take_is_heard_where_its_recording_is() {
        let (mut track, mut next) = (track(), 10);
        for (id, tuned, played) in [(3, None, Some(1)), (4, Some(3), None), (5, None, Some(2))] {
            track.takes.push(Take { id, tuned: tuned.map(|of| Tuned { of, plan: vec![], how: Wishes::default() }), played, ..track.takes[0].clone() });
        }
        assert!(track.choose(4, 0, 1000, &mut next));
        let heard = |track: &Track, take| track.heard(take).iter().map(|clip| clip.take).collect::<Vec<_>>();
        assert_eq!([1, 3, 4, 2, 5].map(|take| heard(&track, take)), [vec![4], vec![4], vec![4], vec![], vec![]]);
        assert!(track.choose(3, 0, 400, &mut next));
        assert_eq!([1, 3, 4].map(|take| heard(&track, take)), [vec![3, 4], vec![3], vec![4]]);
    }

    #[test]
    fn files_cannot_be_anywhere_else() {
        assert!(safe_file("take-12a.wav") && safe_notes("take-12a.mid"));
        for name in ["../x.wav", "/etc/passwd", "a/b.wav", ".wav", "x.mp3", "a\0.wav", "..wav"] {
            assert!(!safe_file(name) && !safe_notes(name), "{name}");
        }
    }

    #[test]
    fn what_comes_from_a_file_is_checked() {
        let read = |at: i64, length: i64| {
            let take = serde_json::json!({"id": 2, "file": "a.wav", "from": 0, "length": length, "at": at, "created": 0});
            let clip = serde_json::json!({"id": 3, "take": 2, "at": at.max(0), "from": 0, "length": length});
            let track = serde_json::json!({"id": 1, "name": "x", "inputs": [0], "armed": false, "monitor": false, "strip": {"pan": 0.5, "from a newer version": 1}, "other": {}, "side": false, "takes": [take], "clips": [clip]});
            serde_json::from_value::<Project>(serde_json::json!({"format": 1, "name": "x", "client": "", "notes": "", "stage": "idea", "created": 0, "rate": 48000, "tempo": 100, "beats": 4, "next": 4, "tracks": [track], "master": {}})).unwrap()
        };
        assert!(read(-200, 1000).valid());
        assert_eq!(read(0, 1000).tracks[0].strip, Strip { pan: 0.5, ..Strip::default() });
        assert!([(i64::MIN, 1000), (i64::MAX, 1000), (0, i64::MAX), (0, 0)].iter().all(|(at, length)| !read(*at, *length).valid()));
    }
}
