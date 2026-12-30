//! The studio: its projects, what is done to them, and the engine that it looks after.
//!
//! Everything that changes a project goes through `act`. The state before is kept for undo, and the project is
//! on the disk within a moment. A recording is written down before it starts, so that it is found again after a
//! crash or a power cut.

use crate::band::Style;
use crate::card::{self, Found};
use crate::copies::Copies;
use crate::disk::{self, now, private_folder, random, read_json, read_or_aside, settle_name, write_json};
use crate::dsp::BLOCK;
use crate::engine::{Ask, Keys, Line, Phones, Reel, Route, Song, Touch};
use crate::instruments::Own;
use crate::files;
use crate::midi;
use crate::model::{Clip, MAX_TRACKS, Master, OWN, Plug, Project, RATES, STAGES, Strip, Take, Track, Tuned, new_id};
use crate::pack;
use crate::played::{self, Bars};
use crate::plug::{Fitted, Kind, Knob, MOST_PLUGS, tell_apart};
use crate::rack::Fault;
use crate::score::{self, Piece, Score, Set};
use crate::shelf::{Scout, Shelf};
use crate::tape::{Tape, pieces};
use crate::tune::{self, Note, Voice, Wishes};
use crate::users::Role;
use crate::wav::{Reader, Writer, repair};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};

pub type Answer<T> = Result<T, &'static str>;

const UNDO: usize = 200;
const LEAST_DISK: u64 = 500 << 20;
/// After so many seconds without a word the engine hardly comes back by itself. Each time it gets twice as long, in case the
/// computer is only slow.
const LONG: u64 = 15;
/// How the files of takes with moved notes begin, and of those whose notes were played again.
const TUNED: &str = "tune-";
const PLAYED: &str = "play-";
/// The folder with the settings of plug-ins, in each project and for the presets.
const PLUGS: &str = "plugs";

// ---------------------------------------------------------------- what is kept

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub input: Option<String>,
    pub output: Option<String>,
    pub buffer: u32,
    pub chosen: bool, // by a person. Otherwise the best card that is there is used
    /// The measured delay of a card that does not tell it right, for each pair, rate and buffer.
    pub extra: BTreeMap<String, i64>,
    pub phones: Phones,
    /// How the card's own volumes were set, for each card.
    pub levels: BTreeMap<String, Vec<card::Setting>>,
    pub presets: Vec<Preset>,
    pub keys: Keys,
    pub wires: midi::Wish,
    pub styles: Vec<Style>, // rhythms that people made
    pub plug_presets: Vec<PlugPreset>,
    pub desk: Desk, // only what is kept of it
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub id: String,
    pub name: String,
    pub strip: Strip,
}

/// The settings of a plug-in under a name, for any project. state: the file with them, in the studio's own folder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlugPreset {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub code: String,
    pub state: String,
}

/// How the desk is set. Not part of a project, and not undone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Desk {
    pub around: Option<(i64, i64)>,
    pub looped: bool,
    pub punch: bool,
    pub click: bool,
    pub click_volume: f32,
    pub count_in: u32, // bars
}

impl Default for Desk {
    fn default() -> Self {
        Desk { around: None, looped: false, punch: false, click: false, click_volume: -12.0, count_in: 1 }
    }
}

impl Desk {
    /// What stays for the next song and the next day: the metronome and the count. A marked part belongs to one song.
    fn kept(&self) -> Desk {
        Desk { click: self.click, click_volume: self.click_volume, count_in: self.count_in, ..Desk::default() }
    }
}

/// A recording that is going on. It lies beside the project until the recording is part of it.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Journal {
    reels: Vec<(u32, String)>, // track and file
    rate: u32,
    from: i64,
    counted: i64,
    around: Option<(i64, i64)>,
    until: Option<i64>,
    ahead: Option<Vec<i64>>, // for each reel
    started: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Export {
    pub id: String,
    pub project: String,
    pub state: &'static str, // working, done, failed
    pub part: f32,
    pub files: Vec<String>,
    pub error: Option<&'static str>,
    pub plug: Option<u32>, // the plug-in that did not work
}

// ---------------------------------------------------------------- what can be done

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum Act {
    // projects
    Create {
        name: String,
        client: String,
        #[serde(default)]
        album: String,
        rate: u32,
        tempo: f64,
        beats: u32,
    },
    Open { id: String },
    Shut,
    Details {
        name: String,
        client: String,
        #[serde(default)]
        album: String,
        notes: String,
        stage: String,
    },
    Tempo { tempo: f64, beats: u32 },
    Discard { id: String },
    Keep { name: String },
    Restore { version: String },
    // tracks
    AddTrack { name: String },
    RemoveTrack { track: u32 },
    MoveTrack { track: u32, to: usize },
    /// notes: what a KORG plays while it is recorded is written down too. None: as it was.
    Track { track: u32, name: String, inputs: Vec<u16>, armed: bool, monitor: bool, #[serde(default)] notes: Option<bool> },
    Strip { track: u32, strip: Strip },
    Side { track: u32 },
    Cue { track: u32, #[serde(default)] level: Option<f32> },
    Master { master: Master },
    KeepPreset { name: String, track: u32 },
    UsePreset { track: u32, preset: String },
    RemovePreset { preset: String },
    // plug-ins. track: the whole mix when there is none
    AddPlug { #[serde(default)] track: Option<u32>, kind: Kind, code: String },
    RemovePlug { plug: u32 },
    MovePlug { plug: u32, to: usize },
    PlugOn { plug: u32, on: bool },
    PlugWet { plug: u32, wet: f32 },
    Turn { plug: u32, knob: u32, value: f64 },
    PlugAgain { plug: u32 },
    KeepPlugPreset { plug: u32, name: String },
    UsePlugPreset { plug: u32, preset: String },
    RemovePlugPreset { preset: String },
    LookForPlugs,
    // editing
    Split { track: u32, at: i64 },
    MoveClip { track: u32, clip: u32, to: u32, at: i64 },
    Trim { track: u32, clip: u32, at: i64, length: i64 },
    Fade { track: u32, clip: u32, fade_in: i64, fade_out: i64 },
    RemoveClip { track: u32, clip: u32 },
    Clear { track: u32, start: i64, end: i64 },
    Choose { track: u32, take: u32, start: i64, end: i64 },
    Undo,
    Redo,
    // the desk
    Desk { desk: Desk },
    Play { from: i64 },
    Record { from: i64 },
    Pause,
    Stop,
    // the sound card
    Cards,
    Card { input: Option<String>, output: String, buffer: u32 },
    Level { card: String, setting: card::Setting },
    Phones { phones: Phones },
    PhonesVolume { volume: f32 },
    Measure { input: u16 },
    // the keys, the band and what is plugged in
    Keys { keys: Box<Keys> },
    Wires { wires: midi::Wish },
    KeepStyle { style: Box<Style> },
    RemoveStyle { id: String },
    Korg { ask: Remote },
    // export
    Export { stems: bool, format: String, peak: Option<f32> },
    CancelExport,
    RemoveExport { file: String },
}

/// What the KORG is asked for over MIDI. All of it is in KORG's own manuals, and none of it stores anything.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(tag = "what", rename_all = "snake_case", deny_unknown_fields)]
pub enum Remote {
    /// Which instrument is it?
    Who,
    /// A sound, a style or a keyboard set, as the lists at the end of its manual number them.
    Choose { channel: u8, high: u8, low: u8, program: u8 },
    Start,
    Stop,
    Quiet,
}

impl Remote {
    fn messages(self) -> Answer<Vec<Vec<u8>>> {
        Ok(match self {
            Remote::Who => vec![vec![0xF0, 0x7E, 0x7F, 0x06, 0x01, 0xF7]],
            Remote::Choose { channel, high, low, program } => {
                if !(1..=16).contains(&channel) || [high, low, program].iter().any(|value| *value > 127) {
                    return Err("bad_request");
                }
                let channel = channel - 1;
                vec![vec![0xB0 | channel, 0, high], vec![0xB0 | channel, 32, low], vec![0xC0 | channel, program]]
            }
            Remote::Start => vec![vec![0xFA]],
            Remote::Stop => vec![vec![0xFC]],
            Remote::Quiet => (0..16).map(|channel| vec![0xB0 | channel, 123, 0]).collect(),
        })
    }
}

impl Act {
    /// Whether it needs the project as it is, with the knobs that were turned a moment ago. The others do not wait.
    fn settles(&self) -> bool {
        use Act::*;
        !matches!(
            self,
            Turn { .. } | Play { .. } | Record { .. } | Pause | Stop | Desk { .. } | Cards | Card { .. } | Level { .. } | Phones { .. } | PhonesVolume { .. } | Measure { .. } | Keys { .. } | Wires { .. } | Korg { .. }
                | KeepStyle { .. } | RemoveStyle { .. } | CancelExport | RemoveExport { .. } | PlugAgain { .. } | LookForPlugs
        )
    }

    /// What the list of activities says about it, for the things that somebody may ask about later.
    pub fn noted(&self) -> Option<(&'static str, Value)> {
        Some(match self {
            Act::Create { name, .. } => ("project_created", json!(name)),
            Act::Discard { id } => ("project_removed", json!(id)),
            Act::Restore { version } => ("version_restored", json!(version)),
            Act::RemoveTrack { track } => ("track_removed", json!(track)),
            Act::Record { .. } => ("recorded", Value::Null),
            Act::Card { output, .. } => ("card_chosen", json!(output)),
            Act::Export { format, .. } => ("exported", json!(format)),
            Act::RemoveExport { file } => ("export_removed", json!(file)),
            _ => return None,
        })
    }

    pub fn role(&self) -> Role {
        match self {
            Act::Play { .. } | Act::Record { .. } | Act::Pause | Act::Stop | Act::Desk { .. } | Act::Open { .. } | Act::Keys { .. } | Act::KeepStyle { .. } => Role::Musician,
            Act::Cue { .. } | Act::PhonesVolume { .. } => Role::Musician, // a singer sets what is in the singer's own ears
            Act::Discard { .. } | Act::Card { .. } => Role::Admin,
            _ => Role::Engineer,
        }
    }
}

/// What is known of a plug-in of the open project while the engine has it.
#[derive(Default)]
struct Fitting {
    serial: u64,             // of what the engine was told last. No other plug-in ever had the same
    settings: Option<String>, // the file with its settings that go with it
    first: Option<String>,   // the same as it was when it was new
    turned: Option<Instant>, // a knob was turned then, and the file for it is not there yet
    state: &'static str,     // loading, ready, failed, out
    error: Option<String>,
    why: String,
    mono: bool,
    delay: u64,
    knobs: Vec<Knob>,
    changed: u64, // grows when the knobs are to be read again
}

struct Current {
    id: String,
    folder: PathBuf,
    project: Project,
    undo: Vec<Project>,
    redo: Vec<Project>,
    /// What the last change was about, so that dragging a fader is one step.
    last: Option<(String, Instant)>,
    dirty: bool,
    paused: Option<i64>, // the recording goes on from here
    played: BTreeSet<String>, // the recordings that have their notes beside them
}

impl Current {
    fn audio(&self) -> PathBuf {
        self.folder.join("audio")
    }

    fn look_for_notes(&mut self) {
        let names = std::fs::read_dir(self.audio()).into_iter().flatten().flatten().filter_map(|entry| entry.file_name().into_string().ok());
        self.played = names.filter_map(|name| Some(format!("{}.wav", name.strip_suffix(".mid")?))).collect();
    }

    fn save(&mut self) -> Answer<()> {
        write_json(&self.folder.join("project.json"), &self.project).map_err(|_| "disk")?;
        self.dirty = false;
        Ok(())
    }
}

pub struct Studio {
    folder: PathBuf,
    settings: Settings,
    current: Option<Current>,
    pub desk: Desk,
    version: u64, // grows with every change that a page has to know of
    engine: Option<ChildStdin>,
    child: Option<Child>,
    spoke: Instant, // when the engine said something last
    hangs: u32,     // how often in a row it stood still
    roused: bool,   // it was ended on purpose, so nobody has to hear that it fell
    unwired: bool,  // macOS does not give it its MIDI back any more, only another one gets it
    rewired: (u32, Instant), // how often in a row another one was started for that, and when last
    cards: Vec<Found>,
    card: Value,
    #[cfg(windows)]
    deaf: bool, // it blocks the microphones
    now: Value,
    journal: Option<Journal>,
    pausing: bool, // the recording that ends now goes on later
    notes: VecDeque<Value>,
    noted: u64,
    midi: Value,
    korg: VecDeque<Value>, // what it said last
    exports: Vec<Export>,
    cancel: Arc<AtomicBool>,
    /// How much of a project's file is made or opened, while that goes on.
    packing: Option<f32>,
    /// The file that was made last, and its name for people.
    packed: Option<(String, String)>,
    pub computer: Value,
    free: u64,
    swept: Instant,
    closing: bool,
    unsaved: bool, // the settings
    own: [Option<Own>; 2], // the instrument of the keys and the kit of the band, as the engine was told
    shelf: Arc<Shelf>,
    looks: Option<mpsc::Sender<()>>, // asks for another look at what is installed
    looking: Option<Value>,          // how far that is
    shelved: u64,                    // how often something new was found
    fittings: BTreeMap<u32, Fitting>,
    serials: u64,
    turned: VecDeque<(Instant, Value)>, // the last knobs, with the words of the plug-ins for them
    used: Instant,                      // somebody did something then, or the studio itself was at work
    pub copies: Copies,
}

pub type Shared = Arc<Mutex<Studio>>;

pub fn lock(studio: &Shared) -> MutexGuard<'_, Studio> {
    studio.lock().unwrap_or_else(|broken| broken.into_inner())
}

fn text(value: &str, limit: usize, required: bool) -> Answer<String> {
    let value = value.trim();
    if value.chars().count() > limit || required && value.is_empty() || value.chars().any(|letter| letter.is_control() && letter != '\n') {
        return Err("bad_text");
    }
    Ok(value.to_string())
}

pub fn safe_id(id: &str) -> Answer<&str> {
    if (1..=40).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-') { Ok(id) } else { Err("not_found") }
}

/// The name of a file that people will see: every letter of every language, but nothing that means something to a disk.
pub fn file_name(name: &str) -> String {
    let clean: String = name.chars().map(|letter| if letter.is_alphanumeric() || " -_()".contains(letter) { letter } else { ' ' }).collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    // A disk counts bytes, 255 of them, and a Hebrew letter has two. An export has two such names in it.
    let mut end = clean.len().min(100);
    while !clean.is_char_boundary(end) {
        end -= 1;
    }
    if clean.is_empty() { "song".into() } else { clean[..end].trim_end().into() }
}

/// Removes what came in or was made ready and was not fetched: an upload that broke off, or a page that was closed.
fn sweep(folder: &Path, age: Duration) {
    for left in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let old = left.metadata().and_then(|about| about.modified()).is_ok_and(|time| time.elapsed().unwrap_or_default() >= age);
        if old {
            let _ = std::fs::remove_file(left.path()).or_else(|_| std::fs::remove_dir_all(left.path()));
        }
    }
}

/// A project as the pages see it. How the notes of a take were moved is long, and only asked for when somebody opens it.
/// Of the notes that were played in it, it is only said that they are there.
fn shown(project: &Project, played: &BTreeSet<String>) -> Value {
    let mut shown = json!(project);
    let tracks = shown["tracks"].as_array_mut().into_iter().flatten();
    for take in tracks.filter_map(|track| track["takes"].as_array_mut()).flatten() {
        if let Some(tuned) = take.get_mut("tuned") {
            *tuned = json!({"of": tuned["of"]});
        }
        if take["file"].as_str().is_some_and(|file| played.contains(file)) {
            take["notes"] = json!(true);
        }
    }
    shown
}

/// Removes takes that were made of others and settings of plug-ins that nothing in the project or in its kept versions uses.
/// The takes are made again from the recording. A recording itself is never removed.
fn tidy(folder: &Path, project: &Project) {
    let mut used: Vec<String> = vec![];
    let mut add = |project: &Project| {
        used.extend(project.tracks.iter().flat_map(|track| &track.takes).map(|take| take.file.clone()));
        used.extend(project.plugs().filter_map(|plug| plug.state.clone()));
    };
    add(project);
    for entry in std::fs::read_dir(folder.join("versions")).into_iter().flatten().flatten() {
        match read_json::<Project>(&entry.path()) {
            Ok(Some(project)) => add(&project),
            _ => return, // nobody knows what it needs
        }
    }
    for entry in std::fs::read_dir(folder.join("audio")).into_iter().flatten().flatten() {
        let name = entry.file_name().into_string().unwrap_or_default();
        let sound = name.strip_suffix(".mid").map_or(name.clone(), |stem| format!("{stem}.wav"));
        if (name.starts_with(TUNED) || name.starts_with(PLAYED)) && !used.contains(&sound) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    for entry in std::fs::read_dir(folder.join(PLUGS)).into_iter().flatten().flatten() {
        if entry.file_name().to_str().is_none_or(|name| !used.iter().any(|used| used == name)) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// One that nothing came into, with the notes beside it.
fn remove_recording(path: &Path) {
    [path, &played::beside(path)].iter().for_each(|path| drop(std::fs::remove_file(path)));
}

pub fn load_project(folder: &Path) -> Answer<Project> {
    let project: Project = read_json(&folder.join("project.json")).map_err(|_| "damaged")?.ok_or("not_found")?;
    if project.valid() { Ok(project) } else { Err("damaged") }
}

/// Turns what was recorded into takes. Gives back how many there are. ended: for how long the music went on, when that
/// is known. What came after it belongs to the last take, and is not heard.
fn take_in(project: &mut Project, journal: &Journal, frames: &[u64], ended: Option<i64>) -> usize {
    let route = Route::new(journal.from, journal.around);
    let least = project.rate as i64 / 5;
    let mut added = 0;
    for (index, ((track, file), frames)) in journal.reels.iter().zip(frames).enumerate() {
        let ahead = journal.ahead.as_ref().and_then(|ahead| ahead.get(index)).copied().unwrap_or(0);
        let (whole, mut next) = (ahead + *frames as i64, project.next);
        let heard = whole.min(ended.unwrap_or(i64::MAX));
        let Some(track) = project.track(*track) else { continue };
        let mut rounds = vec![]; // elapsed time, and how long until the loop jumps back
        let mut elapsed = 0;
        while elapsed < heard {
            let (_, straight) = route.place(elapsed);
            let length = straight.min(heard - elapsed);
            rounds.push((elapsed, length, straight));
            elapsed += length;
        }
        let mut best = None;
        for (number, (elapsed, length, straight)) in rounds.iter().enumerate() {
            let start = (*elapsed).max(ahead);
            let after = if elapsed + length == heard { whole - heard } else { 0 };
            let length = length - (start - elapsed);
            // What was heard during the count belongs to the take that follows it. When none follows, it is no take.
            if length - (journal.counted - route.place(start).0).max(0) < least {
                continue;
            }
            // The first one also keeps the moment before play, because nothing that was recorded is thrown away.
            let from = if number == 0 { 0 } else { start - ahead };
            let extra = start - ahead - from;
            let take = Take { id: new_id(&mut next), file: file.clone(), from, length: extra + length + after, at: route.place(start).0 - extra, created: journal.started, tuned: None, played: None };
            // Of several rounds, the last one that was sung more or less to its end is heard.
            if best.is_none() || length * 2 > (*straight).min(1 << 40) {
                best = Some((take.id, route.place(start).0 + length));
            }
            track.takes.push(take);
            added += 1;
        }
        if let Some((take, end)) = best {
            track.choose(take, journal.counted, journal.until.unwrap_or(i64::MAX).min(end), &mut next);
        }
        project.next = next;
    }
    added
}

impl Studio {
    pub fn load(folder: &Path) -> std::io::Result<Self> {
        for part in ["", "projects", "removed", "incoming", PLUGS] {
            private_folder(&folder.join(part))?;
        }
        sweep(&folder.join("incoming"), Duration::ZERO);
        let settings = read_or_aside(&folder.join("settings.json")).unwrap_or_else(|| Settings { buffer: 256, ..Settings::default() });
        Ok(Studio {
            folder: folder.to_path_buf(),
            current: None,
            desk: settings.desk.clone(),
            settings,
            version: 1,
            engine: None,
            child: None,
            spoke: Instant::now(),
            hangs: 0,
            roused: false,
            unwired: false,
            rewired: (0, Instant::now()),
            cards: vec![],
            card: Value::Null,
            #[cfg(windows)]
            deaf: false,
            now: json!({"card": false}),
            journal: None,
            pausing: false,
            notes: VecDeque::new(),
            noted: 0,
            midi: Value::Null,
            korg: VecDeque::new(),
            exports: vec![],
            cancel: Arc::default(),
            packing: None,
            packed: None,
            computer: Value::Null,
            free: u64::MAX,
            swept: Instant::now(),
            closing: false,
            unsaved: false,
            own: [None, None],
            shelf: Arc::new(read_or_aside(&folder.join("plugs.json")).unwrap_or_default()),
            looks: None,
            looking: None,
            shelved: 0,
            fittings: BTreeMap::new(),
            serials: 0,
            turned: VecDeque::new(),
            used: Instant::now(),
            copies: Copies::load(folder)?,
        })
    }

    pub fn incoming(&self) -> PathBuf {
        self.folder.join("incoming")
    }

    pub fn projects_folder(&self) -> PathBuf {
        self.folder.join("projects")
    }

    /// The pages have to look again.
    pub fn changed(&mut self) {
        self.version += 1;
    }

    /// Whether a project's file is made or opened.
    pub fn packs(&self) -> bool {
        self.packing.is_some()
    }

    /// For how long nobody has done anything here, and nothing went on by itself.
    pub fn quiet(&self) -> Duration {
        self.used.elapsed()
    }

    /// Something that people should know. The page has the words for it.
    pub fn note(&mut self, code: &str, more: Value) {
        self.noted += 1;
        self.notes.push_back(json!({"number": self.noted, "code": code, "more": more, "time": now()}));
        if self.notes.len() > 100 {
            self.notes.pop_front();
        }
        self.version += 1;
    }

    pub fn busy(&self) -> bool {
        self.journal.is_some()
    }

    /// Where the part begins that is recorded now, when the count before it is over.
    fn begins(&self) -> Option<i64> {
        self.journal.as_ref().map(|journal| journal.counted)
    }

    // ------------------------------------------------------------ what the page shows

    pub fn state(&self, seen: u64) -> Value {
        let mut state = json!({"version": self.version, "now": self.now, "computer": self.computer, "recording": self.busy(), "begins": self.begins(), "exports": self.exports, "packing": self.packing, "looking": self.looking});
        if seen != self.version {
            let current = self.current.as_ref().map(|current| {
                json!({"id": current.id, "project": shown(&current.project, &current.played), "length": current.project.length(), "undo": current.undo.len(), "redo": current.redo.len(), "paused": current.paused})
            });
            state["whole"] = json!({"current": current, "desk": self.desk, "cards": self.cards, "card": self.card, "wanted": {"input": self.settings.input, "output": self.settings.output, "buffer": self.settings.buffer}, "presets": self.settings.presets, "keys": self.settings.keys, "wires": self.settings.wires, "phones": self.settings.phones, "styles": self.settings.styles, "midi": self.midi, "korg": self.korg, "notes": self.notes});
            let plugs: serde_json::Map<String, Value> = self.fittings.iter().map(|(id, fitting)| (id.to_string(), json!({"state": fitting.state, "error": fitting.error, "why": fitting.why, "mono": fitting.mono, "delay": fitting.delay, "knobs": fitting.changed}))).collect();
            (state["whole"]["plugs"], state["whole"]["plug_presets"]) = (plugs.into(), json!(self.settings.plug_presets));
            state["whole"]["copies"] = self.copies.brief();
            // Which of them are there is long, and only asked for when somebody chooses one.
            state["whole"]["shelf"] = json!({"working": self.shelf.working(), "number": self.shelved});
        }
        state
    }

    /// What moves all the time: the meters, the place in the song, and the knobs of plug-ins that somebody turns.
    pub fn live(&self) -> Value {
        let turned: Vec<&Value> = self.turned.iter().filter(|(when, _)| when.elapsed() < Duration::from_secs(1)).map(|(_, said)| said).collect();
        json!({"version": self.version, "now": self.now, "recording": self.busy(), "begins": self.begins(), "turned": turned})
    }

    /// What is installed.
    pub fn shelf(&self) -> Arc<Shelf> {
        self.shelf.clone()
    }

    /// The knobs of one plug-in.
    pub fn knobs(&self, plug: u32) -> Answer<Value> {
        let fitting = self.fittings.get(&plug).ok_or("not_found")?;
        Ok(json!({"knobs": fitting.knobs, "changed": fitting.changed}))
    }

    /// Whether there is a sound card, and whether something is being recorded.
    pub fn condition(&self) -> (bool, bool) {
        (!self.card.is_null(), self.busy())
    }

    /// How much may still be written, so that a recording always has room.
    pub fn room(&self) -> u64 {
        self.free.saturating_sub(LEAST_DISK)
    }

    /// The keys. They do not wait for anything else.
    pub fn touch(&mut self, touch: Touch) {
        self.used = Instant::now();
        self.tell(&Ask::Touch { touch });
    }

    pub fn keys(&self) -> &Keys {
        &self.settings.keys
    }

    /// The numbers of the instrument and of the drum kit that were chosen, when they are people's own.
    pub fn chosen(&self) -> [Option<String>; 2] {
        [self.settings.keys.own.clone(), self.settings.keys.kit.clone()]
    }

    /// Tells the engine what these two are made of.
    pub fn furnish(&mut self, chosen: [Option<String>; 2], own: [Option<Own>; 2]) {
        if self.chosen() != chosen {
            return; // others were chosen meanwhile, and whoever did that tells the engine
        }
        // What is not there any more is not chosen any more.
        let there = [0, 1].map(|slot| chosen[slot].clone().filter(|_| own[slot].is_some()));
        if there != chosen {
            [self.settings.keys.own, self.settings.keys.kit] = there;
            self.unsaved = true;
            self.version += 1;
        }
        if own != self.own {
            self.own = own.clone();
            let [keys, kit] = own;
            self.tell(&Ask::Own { keys, kit });
        }
    }

    /// The desk speaks to the singer, as long as somebody holds the button.
    pub fn talk(&mut self, on: bool) {
        self.tell(&Ask::Talk { on });
    }

    /// The chosen input and output, by id and name, as far as they are there.
    pub fn chosen_cards(&self) -> Vec<(String, String)> {
        let chosen = [&self.settings.input, &self.settings.output].into_iter().flatten();
        chosen.filter_map(|id| self.cards.iter().find(|card| card.id == *id)).map(|card| (card.id.clone(), card.name.clone())).collect()
    }

    pub fn exported(&self) -> Vec<Value> {
        let Some(current) = &self.current else { return vec![] };
        let mut list: Vec<(u64, Value)> = std::fs::read_dir(current.folder.join("exports"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let (name, about) = (entry.file_name().into_string().ok()?, entry.metadata().ok()?);
                let time = about.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
                (about.is_file() && !name.starts_with('.')).then(|| (time, json!({"file": name, "size": about.len(), "time": time})))
            })
            .collect();
        list.sort_by_key(|(time, _)| std::cmp::Reverse(*time));
        list.into_iter().map(|(_, value)| value).collect()
    }

    /// Where an exported file is, only if it is one of this project's.
    pub fn exported_file(&self, name: &str) -> Answer<PathBuf> {
        let found = self.exported().iter().any(|file| file["file"] == name);
        self.current.as_ref().filter(|_| found).map(|current| current.folder.join("exports").join(name)).ok_or("not_found")
    }

    /// The file that was made last, only for whoever knows how it is called.
    pub fn packed_file(&self, ticket: &str) -> Answer<(PathBuf, String)> {
        let (_, name) = self.packed.as_ref().filter(|(known, _)| known == ticket).ok_or("not_found")?;
        Ok((self.incoming().join(ticket), name.clone()))
    }

    /// An upload that nobody wants any more.
    pub fn drop_coming(&self, ticket: &str) -> Answer<()> {
        std::fs::remove_file(self.incoming().join(safe_id(ticket)?)).map_err(|_| "not_found")
    }

    /// Where a take's sound is, with its place in the file.
    pub fn take(&self, track: u32, take: u32) -> Answer<(PathBuf, Take)> {
        let current = self.current.as_ref().ok_or("no_project")?;
        let track = current.project.tracks.iter().find(|other| other.id == track).ok_or("not_found")?;
        let take = track.take(take).ok_or("not_found")?;
        Ok((current.audio().join(&take.file), take.clone()))
    }

    // ------------------------------------------------------------ the engine

    fn tell(&mut self, ask: &Ask) {
        if let Some(engine) = &mut self.engine {
            let line = serde_json::to_string(ask).unwrap_or_default() + "\n";
            // If it is gone, the thread that listens to it notices and starts another one.
            let _ = engine.write_all(line.as_bytes()).and_then(|_| engine.flush());
        }
    }

    /// Whether the driver of a card holds the engine up, or macOS, until somebody has answered about the microphones.
    pub fn still(&self) -> bool {
        !self.busy() && self.spoke.elapsed() > Duration::from_secs(LONG << self.hangs.min(4))
    }

    /// An engine that says nothing for so many seconds is ended. The thread that listens to it starts another one, which opens
    /// the card that is chosen by then.
    fn rouse(&mut self, patience: u64) -> bool {
        let Some(child) = self.child.as_mut().filter(|_| self.spoke.elapsed() > Duration::from_secs(patience)) else { return false };
        let _ = child.kill();
        true
    }

    fn song(&mut self) {
        let Some(current) = &self.current else {
            self.fittings.clear();
            self.tell(&Ask::Song(Song::default()));
            return;
        };
        let (project, audio, states) = (&current.project, current.audio(), current.folder.join(PLUGS));
        self.fittings.retain(|id, _| project.plugs().any(|plug| plug.id == *id));
        let (fittings, serials, shelf) = (&mut self.fittings, &mut self.serials, &self.shelf);
        let mut fitted = |plugs: &[Plug]| -> Vec<Fitted> {
            let one = |plug: &Plug| {
                let fitting = fittings.entry(plug.id).or_insert_with(|| Fitting { settings: plug.state.clone(), state: "loading", ..Fitting::default() });
                let settings = plug.state.clone().or(fitting.first.clone());
                // After an undo, a version from before or a preset they are to be read from the file again.
                if fitting.serial == 0 || settings != fitting.settings {
                    *serials += 1;
                    (fitting.serial, fitting.settings, fitting.turned) = (*serials, settings.clone(), None);
                }
                shelf.fitted(plug, settings.map(|name| states.join(name)), fitting.serial)
            };
            plugs.iter().map(one).collect()
        };
        let tracks = project.tracks.iter().map(|track| Line { pieces: pieces(track, &audio), inputs: track.inputs.clone(), monitor: track.monitor, strip: track.strip, cue: track.cue, plugs: fitted(&track.plugs) }).collect();
        let song = Song { tracks, master: project.master, tempo: project.tempo, beats: project.beats, rate: project.rate, plugs: fitted(&project.plugs), states };
        self.tell(&Ask::Song(song));
    }

    /// What the engine said about plug-ins.
    fn heard_plug(&mut self, what: &str, said: &Value) {
        let id = |value: &Value| value.as_u64().unwrap_or(0) as u32;
        let text = |value: &Value| value.as_str().map(str::to_string);
        match what {
            "plug_ready" => {
                for plug in said["plugs"].as_array().into_iter().flatten() {
                    let Some(fitting) = self.fittings.get_mut(&id(&plug["id"])) else { continue };
                    (fitting.error, fitting.why) = (text(&plug["error"]), text(&plug["why"]).unwrap_or_default());
                    (fitting.mono, fitting.delay) = (plug["mono"] == true, plug["delay"].as_u64().unwrap_or(0));
                    fitting.state = match fitting.error.as_deref() {
                        None | Some("plug_settings") => "ready", // it works, but not with the settings that it should have
                        Some("plug_out") => "out",
                        Some(_) => "failed",
                    };
                }
            }
            "plug_knobs" => {
                let Some(fitting) = self.fittings.get_mut(&id(&said["plug"])) else { return };
                fitting.knobs = serde_json::from_value(said["knobs"].clone()).unwrap_or_default();
                tell_apart(&mut fitting.knobs);
                fitting.changed += 1;
            }
            "plug_turned" => {
                let Some(fitting) = self.fittings.get_mut(&id(&said["plug"])) else { return };
                let knob = id(&said["knob"]);
                if let Some(knob) = fitting.knobs.iter_mut().find(|other| other.id == knob) {
                    (knob.value, knob.text) = (said["value"].as_f64().unwrap_or(knob.value), text(&said["text"]).unwrap_or_default());
                }
                self.turned.retain(|(when, before)| when.elapsed() < Duration::from_secs(1) && (&before["plug"], &before["knob"]) != (&said["plug"], &said["knob"]));
                self.turned.push_back((Instant::now(), json!({"plug": said["plug"], "knob": said["knob"], "value": said["value"], "text": said["text"]})));
                return; // the pages hear of it together with the meters
            }
            "plug_state" => {
                let (number, state) = (id(&said["plug"]), text(&said["state"]));
                let Some(fitting) = self.fittings.get_mut(&number).filter(|fitting| said["serial"] == fitting.serial) else { return };
                if fitting.settings.is_none() {
                    fitting.first = state.clone();
                }
                (fitting.settings, fitting.turned) = (state.clone(), None);
                if let Some(current) = &mut self.current
                    && let Some(plug) = current.project.plug(number)
                {
                    (plug.state, current.dirty) = (state, true);
                }
            }
            "plug_trouble" => {
                let Some(fitting) = self.fittings.get_mut(&id(&said["plug"])) else { return };
                fitting.error = text(&said["error"]);
            }
            _ => {
                let fell: Vec<u32> = said["plugs"].as_array().into_iter().flatten().map(id).collect();
                for (_, fitting) in self.fittings.iter_mut().filter(|(id, _)| fell.contains(id)) {
                    (fitting.state, fitting.turned) = (if said["out"] == true { "out" } else { "loading" }, None);
                }
                let names: Vec<String> = self.current.iter().flat_map(|current| current.project.plugs()).filter(|plug| fell.contains(&plug.id)).map(|plug| plug.name.clone()).collect();
                if !names.is_empty() {
                    self.note(if said["out"] == true { "plug_out" } else { "plug_fell" }, json!(names.join(", ")));
                }
            }
        }
        self.version += 1;
    }

    fn uses(&self, card: &str) -> bool {
        [&self.settings.input, &self.settings.output].into_iter().flatten().any(|id| id == card)
    }

    fn rate(&self) -> u32 {
        self.current.as_ref().map_or(48000, |current| current.project.rate)
    }

    /// What a measured correction belongs to. On a Mac 0.8.0 and those before it took the times of the card wrongly, and
    /// what was measured with them made up for that. It stays for them, and is not used any more.
    fn extra_key(&self) -> String {
        let again = if cfg!(target_os = "macos") { "|2" } else { "" };
        format!("{}|{}|{}|{}{again}", self.settings.input.as_deref().unwrap_or(""), self.settings.output.as_deref().unwrap_or(""), self.rate(), self.settings.buffer)
    }

    /// Opens the chosen sound card, or the computer's own, at the rate of the project.
    fn open_card(&mut self) {
        if !self.settings.chosen {
            let output = self.cards.iter().filter(|card| card.outputs > 0).max_by_key(|card| card.first_output);
            let input = self.cards.iter().find(|card| card.inputs > 0 && card.first_input);
            for card in [output, input].into_iter().flatten() {
                self.settings.buffer = self.settings.buffer.clamp(card.least, card.most.max(card.least));
            }
            (self.settings.output, self.settings.input) = (output.map(|card| card.id.clone()), input.map(|card| card.id.clone()));
        }
        if self.hangs > 1 {
            return; // it held the engine up twice, so it waits for somebody to ask for it
        }
        let Some(output) = self.settings.output.clone() else { return };
        if [Some(&output), self.settings.input.as_ref()].into_iter().flatten().any(|id| !self.cards.iter().any(|card| card.id == *id)) {
            return; // it is opened when it is plugged in
        }
        let (rate, extra) = (self.rate(), self.settings.extra.get(&self.extra_key()).copied().unwrap_or(0));
        let input = self.settings.input.clone();
        #[cfg(windows)]
        let input = self.given(input, rate);
        let open = self.card.get("output").is_some_and(|now| *now == json!(output)) && self.card["input"] == json!(input) && self.card["rate"] == rate && self.card["buffer"] == self.settings.buffer;
        self.tell(&Ask::Phones(self.settings.phones));
        if !open {
            self.card = Value::Null;
            self.tell(&Ask::Open { input, output, outputs: self.settings.phones.outputs(), rate, buffer: self.settings.buffer, extra });
        }
        self.tell(&Ask::Click { on: self.desk.click, volume: self.desk.click_volume });
        self.song();
    }

    /// What macOS answers about the microphones: None as long as nobody has answered its question. A card that was opened
    /// before a yes hears nothing, so it is opened again.
    #[cfg(target_os = "macos")]
    pub fn hears(&mut self, may: Option<bool>) {
        self.notes.retain(|note| note["code"] != "microphones_asked" && note["code"] != "microphones_blocked");
        self.version += 1;
        match may {
            Some(false) => self.note("microphones_blocked", Value::Null),
            None => self.note("microphones_asked", Value::Null), // for somebody at another computer
            Some(true) if !self.busy() && self.now["playing"] != true => {
                (self.card, self.hangs) = (Value::Null, 0);
                self.open_card();
            }
            _ => {}
        }
    }

    /// What Windows gives of the input. It has a microphone at one rate only, which is chosen in its own settings, and may
    /// block all of them. The card is opened without its input then, because the rest of it works.
    #[cfg(windows)]
    fn given(&mut self, input: Option<String>, rate: u32) -> Option<String> {
        let another = self.cards.iter().any(|card| Some(&card.id) == input.as_ref() && !card.rates.contains(&rate));
        let told = self.notes.iter().any(|note| note["code"] == "windows_rate" && note["more"] == rate);
        if told != (another && self.current.is_some()) {
            self.notes.retain(|note| note["code"] != "windows_rate");
            self.version += 1;
            if !told {
                self.note("windows_rate", json!(rate));
            }
        }
        input.filter(|_| !another && !self.deaf)
    }

    /// Whether Windows lets the studio hear the microphones. Gives back false as long as music is in the way.
    #[cfg(windows)]
    pub fn hears(&mut self, may: bool) -> bool {
        if self.deaf == may {
            self.deaf = !may;
            self.notes.retain(|note| note["code"] != "windows_blocks");
            self.version += 1;
            if self.deaf {
                self.note("windows_blocks", Value::Null);
            }
        }
        if self.busy() || self.now["playing"] == true {
            return false;
        }
        (self.card, self.hangs) = (Value::Null, 0);
        self.open_card();
        true
    }

    /// What the engine said.
    fn heard(&mut self, said: Value) {
        self.spoke = Instant::now();
        match said["is"].as_str().unwrap_or("") {
            "now" => self.now = said,
            "cards" => {
                let cards: Vec<Found> = serde_json::from_value(said["cards"].clone()).unwrap_or_default();
                if !cards.iter().map(|card| &card.id).eq(self.cards.iter().map(|card| &card.id)) {
                    self.hangs = 0; // one was plugged in or pulled out
                }
                self.cards = cards;
                self.version += 1;
                // On Windows a card may be open without its input, until that has the rate of the song.
                if (self.card.is_null() || !self.settings.chosen || cfg!(windows)) && !self.busy() && self.now["playing"] != true {
                    self.open_card();
                }
            }
            "opened" => {
                for id in [&self.settings.input, &self.settings.output].into_iter().flatten() {
                    for setting in self.settings.levels.get(id).into_iter().flatten() {
                        let _ = card::set(id, setting); // another version of the driver may not have it
                    }
                }
                (self.card, self.hangs) = (said, 0);
                self.version += 1;
            }
            "closed" => {
                self.card = Value::Null;
                self.version += 1;
            }
            "lost" => {
                self.card = Value::Null;
                if !self.settings.chosen && self.now["playing"] != true {
                    self.version += 1;
                    return; // the loudspeaker of a screen goes whenever the screen sleeps, and nobody misses it
                }
                // Windows does not tell why.
                self.note(if cfg!(windows) { "windows_lost" } else if said["changed"] == true { "card_changed" } else { "card_lost" }, Value::Null);
            }
            "refused" => {
                let error = said["error"].as_str().unwrap_or("internal").to_string();
                if let Some(journal) = self.journal.take() {
                    // Nothing was recorded, so the files that were made for it are empty.
                    if let Some(current) = &self.current {
                        journal.reels.iter().for_each(|(_, file)| remove_recording(&current.audio().join(file)));
                    }
                    self.forget_journal();
                }
                self.note("refused", json!(error));
            }
            "rolling" => {
                if let (Some(journal), Some(current)) = (&mut self.journal, &self.current) {
                    journal.ahead = serde_json::from_value(said["ahead"].clone()).ok();
                    let _ = write_json(&current.folder.join("recording.json"), journal);
                }
            }
            "recorded" => self.recorded(&said),
            "sounds_missing" => self.note("sounds_missing", said["count"].clone()),
            what @ ("plug_ready" | "plug_knobs" | "plug_turned" | "plug_state" | "plug_trouble" | "plug_fell") => self.heard_plug(what, &said),
            "midi" => {
                self.midi = said;
                self.version += 1;
            }
            "midi_over" => self.unwired = true,
            "korg" => {
                self.korg.push_back(json!({"bytes": said["bytes"], "time": now()}));
                if self.korg.len() > 20 {
                    self.korg.pop_front();
                }
                self.version += 1;
            }
            "measured" => {
                if let Some(extra) = said["extra"].as_i64() {
                    let key = self.extra_key();
                    self.settings.extra.insert(key, extra);
                    let _ = self.save_settings();
                    self.note("measured", said);
                }
            }
            _ => {}
        }
    }

    fn forget_journal(&mut self) {
        if let Some(current) = &self.current {
            let _ = std::fs::remove_file(current.folder.join("recording.json"));
        }
        self.version += 1;
    }

    fn recorded(&mut self, said: &Value) {
        let Some(journal) = self.journal.take() else { return };
        let pauses = std::mem::take(&mut self.pausing) && said["error"].is_null();
        let counted = journal.counted;
        let (added, end) = self.finish(journal, said["ended"].as_i64());
        if let Some(current) = &mut self.current {
            // When it was still counting, it goes on from where it would have begun.
            current.paused = pauses.then_some(if added > 0 { end } else { counted });
        }
        for (what, code) in [("lost", "samples_lost"), ("gaps", "card_gaps"), ("late", "music_late")] {
            if said[what].as_u64().unwrap_or(0) > 0 {
                self.note(code, said[what].clone());
            }
        }
        if let Some(error) = said["error"].as_str() {
            self.note("recording_stopped", json!(error));
        }
    }

    /// Makes a recording part of the project: after it ended, or after it was cut off. Gives back how many takes there
    /// are, and where the music stopped or the shortest of them ends.
    fn finish(&mut self, journal: Journal, ended: Option<i64>) -> (usize, i64) {
        let Some(current) = &mut self.current else { return (0, 0) };
        let audio = current.audio();
        let frames: Vec<u64> = journal.reels.iter().map(|(_, file)| Reader::open(&audio.join(file)).map_or(0, |reader| reader.frames)).collect();
        let before = current.project.clone();
        let added = take_in(&mut current.project, &journal, &frames, ended);
        if added > 0 {
            current.undo.push(before);
            current.redo.clear();
            current.last = None;
        }
        for ((_, file), frames) in journal.reels.iter().zip(&frames) {
            if *frames == 0 {
                remove_recording(&audio.join(file));
            }
        }
        current.look_for_notes();
        // Only when the project is safely on the disk is the note about the recording not needed any more.
        if current.save().is_ok() {
            self.forget_journal();
        } else {
            current.dirty = true;
            self.note("disk", Value::Null);
        }
        self.version += 1;
        self.song();
        let ahead = |index| journal.ahead.as_ref().and_then(|ahead| ahead.get(index)).copied().unwrap_or(0);
        let shortest = frames.iter().enumerate().map(|(index, frames)| ahead(index) + *frames as i64).min().unwrap_or(0);
        (added, journal.from + shortest.min(ended.unwrap_or(i64::MAX)))
    }

    /// Finds a recording that was cut off by a crash or a power cut.
    fn recover(&mut self) {
        let Some(current) = &self.current else { return };
        let journal: Journal = match read_json(&current.folder.join("recording.json")) {
            Ok(Some(journal)) => journal,
            Ok(None) => return,
            Err(_) => {
                self.note("damaged", Value::Null);
                return;
            }
        };
        let known: Vec<&String> = current.project.tracks.iter().flat_map(|track| &track.takes).map(|take| &take.file).collect();
        if journal.reels.iter().any(|(_, file)| known.contains(&file)) {
            self.forget_journal(); // it is in the project already; only the note was left
            return;
        }
        if !journal.reels.iter().all(|(_, file)| crate::model::safe_file(file)) {
            return;
        }
        for (_, file) in &journal.reels {
            let _ = repair(&current.audio().join(file));
        }
        let placed = journal.ahead.is_some();
        let (added, _) = self.finish(journal, None);
        if added > 0 {
            self.note(if placed { "recovered" } else { "recovered_unplaced" }, json!(added));
        }
    }

    // ------------------------------------------------------------ changes

    fn save_settings(&mut self) -> Answer<()> {
        self.version += 1;
        write_json(&self.folder.join("settings.json"), &self.settings).map_err(|_| "disk")
    }

    /// Changes the project. about: changes about the same thing within a moment are one step back.
    fn edit<T>(&mut self, about: Option<String>, change: impl FnOnce(&mut Project) -> Answer<T>) -> Answer<T> {
        let current = self.current.as_mut().ok_or("no_project")?;
        let mut project = current.project.clone();
        let result = change(&mut project)?;
        if !project.valid() {
            return Err("bad_request");
        }
        if project == current.project {
            return Ok(result);
        }
        let on = about.is_some() && current.last.as_ref().is_some_and(|(last, time)| Some(last) == about.as_ref() && time.elapsed() < Duration::from_secs(1));
        let before = std::mem::replace(&mut current.project, project);
        if !on {
            current.undo.push(before);
            if current.undo.len() > UNDO {
                current.undo.remove(0);
            }
        }
        current.redo.clear();
        current.last = about.map(|about| (about, Instant::now()));
        current.dirty = true;
        self.version += 1;
        Ok(result)
    }

    fn cut(&mut self, change: impl FnOnce(&mut Project) -> Answer<()>) -> Answer<()> {
        if self.busy() {
            return Err("recording");
        }
        self.edit(None, change)?;
        self.song();
        Ok(())
    }

    fn strip(&mut self, id: u32) {
        let found = self.current.as_ref().and_then(|current| current.project.tracks.iter().position(|track| track.id == id).map(|index| (index, current.project.tracks[index].strip)));
        if let Some((track, strip)) = found {
            self.tell(&Ask::Strip { track, strip });
        }
    }

    /// More or less of a plug-in is heard, also while it plays and records.
    fn wet(&mut self, about: Option<String>, id: u32, change: impl FnOnce(&mut Plug)) -> Answer<()> {
        let wet = self.edit(about, |project| {
            let plug = project.plug(id).ok_or("not_found")?;
            change(plug);
            Ok(plug.heard())
        })?;
        self.tell(&Ask::Wet { plug: id, wet });
        Ok(())
    }

    /// A knob of a plug-in is turned. The project hears of it when the plug-in has said what its settings are now.
    fn turn(&mut self, plug: u32, knob: u32, value: f64) -> Answer<()> {
        let fitting = self.fittings.get_mut(&plug).ok_or("not_found")?;
        let there = fitting.knobs.iter().find(|other| other.id == knob).ok_or("not_found")?;
        if there.shows || !(there.least.min(there.most)..=there.most.max(there.least)).contains(&value) {
            return Err("bad_request");
        }
        let current = self.current.as_mut().ok_or("no_project")?;
        let about = format!("turn{plug} {knob}");
        // One knob that is dragged is one step, and so are several that are turned at once.
        let on = current.last.as_ref().is_some_and(|(last, time)| *last == about && time.elapsed() < Duration::from_secs(1) || fitting.turned.is_some() && last.starts_with(&format!("turn{plug} ")));
        self.serials += 1;
        (fitting.serial, fitting.turned) = (self.serials, Some(Instant::now()));
        let serial = self.serials;
        if !on {
            current.undo.push(current.project.clone());
            if current.undo.len() > UNDO {
                current.undo.remove(0);
            }
            current.redo.clear();
            self.version += 1;
        }
        current.last = Some((about, Instant::now()));
        self.tell(&Ask::Turn { plug, knob, value, serial });
        Ok(())
    }

    /// What was found on the computer. Whatever the open project waited for is there now.
    fn shelve(&mut self, shelf: Shelf) {
        self.looking = None;
        self.version += 1;
        if shelf == *self.shelf {
            return;
        }
        let _ = write_json(&self.folder.join("plugs.json"), &shelf);
        let before = std::mem::replace(&mut self.shelf, Arc::new(shelf));
        self.shelved += 1;
        let path = |shelf: &Shelf, plug: &Plug| shelf.find(plug.kind, &plug.code).map(|(module, _)| module.path.clone());
        if !self.busy() && self.current.as_ref().is_some_and(|current| current.project.plugs().any(|plug| path(&before, plug) != path(&self.shelf, plug))) {
            self.song();
        }
    }

    pub fn act(&mut self, act: Act) -> Answer<Value> {
        self.used = Instant::now();
        let track_of = |project: &mut Project, id: u32| -> Answer<usize> { project.tracks.iter().position(|track| track.id == id).ok_or("not_found") };
        match act {
            Act::Create { name, client, album, rate, tempo, beats } => {
                let project = Project {
                    format: 1,
                    name: text(&name, 100, true)?,
                    client: text(&client, 100, false)?,
                    album: text(&album, 100, false)?,
                    notes: String::new(),
                    stage: STAGES[0].into(),
                    created: now(),
                    rate: if RATES.contains(&rate) { rate } else { return Err("bad_request") },
                    tempo,
                    beats,
                    next: 0,
                    tracks: vec![],
                    master: Master::default(),
                    plugs: vec![],
                };
                if !project.valid() {
                    return Err("bad_request");
                }
                self.leave()?;
                let id = random(6);
                let folder = self.folder.join("projects").join(&id);
                for part in ["", "audio", "exports", "versions", PLUGS] {
                    private_folder(&folder.join(part)).map_err(|_| "disk")?;
                }
                write_json(&folder.join("project.json"), &project).map_err(|_| "disk")?;
                self.open_project(&id)?;
                return Ok(json!({"id": id}));
            }
            Act::Open { id } => {
                if self.current.as_ref().is_some_and(|current| current.id == id) {
                    return Ok(Value::Null);
                }
                // One that cannot be opened does not close the one that is.
                load_project(&self.folder.join("projects").join(safe_id(&id)?))?;
                self.leave()?;
                self.open_project(&id)?;
            }
            Act::Shut => {
                self.leave()?;
                self.song();
            }
            Act::Details { name, client, album, notes, stage } => {
                let (name, client, album, notes) = (text(&name, 100, true)?, text(&client, 100, false)?, text(&album, 100, false)?, text(&notes, 5000, false)?);
                if !STAGES.contains(&stage.as_str()) {
                    return Err("bad_request");
                }
                self.edit(None, |project| {
                    (project.name, project.client, project.album, project.notes, project.stage) = (name, client, album, notes, stage);
                    Ok(())
                })?;
            }
            Act::Tempo { tempo, beats } => self.cut(|project| {
                (project.tempo, project.beats) = (tempo, beats);
                Ok(())
            })?,
            Act::Discard { id } => {
                let id = safe_id(&id)?;
                if self.current.as_ref().is_some_and(|current| current.id == id) {
                    self.leave()?;
                    self.song();
                }
                // Moved aside, not deleted: recordings cannot be made again.
                let target = self.folder.join("removed").join(format!("{id}-{}", now()));
                disk::rename(&self.folder.join("projects").join(id), &target).map_err(|_| "not_found")?;
                self.version += 1;
            }
            Act::Keep { name } => {
                let name = file_name(&text(&name, 60, true)?);
                let current = self.current.as_mut().ok_or("no_project")?;
                current.save()?;
                write_json(&current.folder.join("versions").join(format!("{}-{name}.json", now())), &current.project).map_err(|_| "disk")?;
                self.version += 1;
            }
            Act::Restore { version } => {
                if self.busy() {
                    return Err("recording");
                }
                let current = self.current.as_ref().ok_or("no_project")?;
                if !versions(&current.folder).iter().any(|known| known["file"] == version.as_str()) {
                    return Err("not_found");
                }
                let kept: Project = read_json(&current.folder.join("versions").join(&version)).map_err(|_| "damaged")?.ok_or("not_found")?;
                self.cut(|project| {
                    let next = project.next.max(kept.next);
                    if kept.rate != project.rate {
                        return Err("damaged");
                    }
                    *project = Project { next, ..kept };
                    Ok(())
                })?;
            }

            Act::AddTrack { name } => {
                let name = text(&name, 60, true)?;
                self.cut(|project| {
                    if project.tracks.len() >= MAX_TRACKS {
                        return Err("too_many");
                    }
                    let id = new_id(&mut project.next);
                    project.tracks.push(Track::new(id, name));
                    Ok(())
                })?;
            }
            Act::RemoveTrack { track } => self.cut(|project| {
                let index = track_of(project, track)?;
                project.tracks.remove(index);
                Ok(())
            })?,
            Act::MoveTrack { track, to } => self.cut(|project| {
                let index = track_of(project, track)?;
                let moved = project.tracks.remove(index);
                project.tracks.insert(to.min(project.tracks.len()), moved);
                Ok(())
            })?,
            Act::Track { track, name, inputs, armed, monitor, notes } => {
                let name = text(&name, 60, true)?;
                self.cut(|project| {
                    let index = track_of(project, track)?;
                    let track = &mut project.tracks[index];
                    (track.name, track.inputs, track.armed, track.monitor, track.notes) = (name, inputs, armed, monitor, notes.unwrap_or(track.notes));
                    Ok(())
                })?;
            }
            Act::Strip { track, strip } => {
                self.edit(Some(format!("strip{track}")), |project| {
                    project.track(track).ok_or("not_found")?.strip = strip;
                    Ok(())
                })?;
                self.strip(track);
            }
            Act::Side { track } => {
                self.edit(None, |project| {
                    let track = project.track(track).ok_or("not_found")?;
                    std::mem::swap(&mut track.strip, &mut track.other);
                    track.side = !track.side;
                    Ok(())
                })?;
                self.strip(track);
            }
            Act::Cue { track, level } => {
                self.edit(Some(format!("cue{track}")), |project| {
                    project.track(track).ok_or("not_found")?.cue = level;
                    Ok(())
                })?;
                if let Some(track) = self.current.as_ref().and_then(|current| current.project.tracks.iter().position(|other| other.id == track)) {
                    self.tell(&Ask::Cue { track, level });
                }
            }
            Act::Master { master } => {
                if self.busy() && self.current.as_ref().is_some_and(|current| current.project.master.limit != master.limit) {
                    return Err("recording");
                }
                self.edit(Some("master".into()), |project| {
                    project.master = master;
                    Ok(())
                })?;
                let tempo = self.current.as_ref().map_or(120.0, |current| current.project.tempo);
                self.tell(&Ask::Master { master, tempo });
            }
            Act::KeepPreset { name, track } => {
                let name = text(&name, 60, true)?;
                let current = self.current.as_mut().ok_or("no_project")?;
                let strip = current.project.track(track).ok_or("not_found")?.strip;
                self.settings.presets.retain(|preset| preset.name != name);
                if self.settings.presets.len() >= 200 {
                    return Err("too_many");
                }
                self.settings.presets.push(Preset { id: random(6), name, strip });
                self.save_settings()?;
            }
            Act::UsePreset { track, preset } => {
                let strip = self.settings.presets.iter().find(|other| other.id == preset).ok_or("not_found")?.strip;
                self.edit(None, |project| {
                    let old = &mut project.track(track).ok_or("not_found")?.strip;
                    // How loud it is and where it stands belong to the song, not to the singer.
                    *old = Strip { volume: old.volume, pan: old.pan, muted: old.muted, solo: old.solo, ..strip };
                    Ok(())
                })?;
                self.strip(track);
            }
            Act::RemovePreset { preset } => {
                self.settings.presets.retain(|other| other.id != preset);
                self.save_settings()?;
            }

            Act::AddPlug { track, kind, code } => {
                let about = self.shelf.find(kind, &code).ok_or("plug_no_file")?.1.about.clone();
                let plain = |text: String| text.chars().filter(|letter| !letter.is_control()).take(120).collect::<String>();
                let mut made = 0;
                self.cut(|project| {
                    made = new_id(&mut project.next);
                    let chain = match track {
                        Some(track) => &mut project.track(track).ok_or("not_found")?.plugs,
                        None => &mut project.plugs,
                    };
                    if chain.len() >= MOST_PLUGS {
                        return Err("too_many_plugs");
                    }
                    chain.push(Plug { id: made, kind, code, name: plain(about.name), maker: plain(about.maker), on: true, wet: 1.0, state: None });
                    Ok(())
                })?;
                return Ok(json!({"id": made}));
            }
            Act::RemovePlug { plug } => self.cut(|project| {
                let (chain, at) = project.chain(plug).ok_or("not_found")?;
                chain.remove(at);
                Ok(())
            })?,
            Act::MovePlug { plug, to } => self.cut(|project| {
                let (chain, at) = project.chain(plug).ok_or("not_found")?;
                let moved = chain.remove(at);
                chain.insert(to.min(chain.len()), moved);
                Ok(())
            })?,
            Act::PlugOn { plug, on } => self.wet(None, plug, |plug| plug.on = on)?,
            Act::PlugWet { plug, wet } => self.wet(Some(format!("wet{plug}")), plug, |plug| plug.wet = wet)?,
            Act::Turn { plug, knob, value } => self.turn(plug, knob, value)?,
            Act::PlugAgain { plug } => {
                self.fittings.get_mut(&plug).ok_or("not_found")?.state = "loading";
                self.version += 1;
                self.tell(&Ask::Again { plug });
            }
            Act::KeepPlugPreset { plug, name } => {
                let name = text(&name, 60, true)?;
                let current = self.current.as_mut().ok_or("no_project")?;
                let from = current.folder.join(PLUGS);
                let plug = current.project.plug(plug).ok_or("not_found")?;
                let (kind, code, state) = (plug.kind, plug.code.clone(), plug.state.clone().ok_or("plug_keeps_nothing")?);
                let kept = self.folder.join(PLUGS).join(&state);
                std::fs::copy(from.join(&state), &kept).and_then(|_| disk::settle(&kept)).map_err(|_| "disk")?;
                let presets = &mut self.settings.plug_presets;
                presets.retain(|preset| (preset.kind, &preset.code, &preset.name) != (kind, &code, &name));
                if presets.len() >= 1000 {
                    return Err("too_many");
                }
                presets.push(PlugPreset { id: random(6), name, kind, code, state });
                self.save_settings()?;
            }
            Act::UsePlugPreset { plug, preset } => {
                let preset = self.settings.plug_presets.iter().find(|other| other.id == preset).ok_or("not_found")?.clone();
                let to = self.current.as_ref().ok_or("no_project")?.folder.join(PLUGS).join(&preset.state);
                if !crate::model::safe_state(&preset.state) || !to.exists() && std::fs::copy(self.folder.join(PLUGS).join(&preset.state), &to).and_then(|_| disk::settle(&to)).is_err() {
                    return Err("not_found");
                }
                self.cut(|project| {
                    let plug = project.plug(plug).ok_or("not_found")?;
                    if (plug.kind, &plug.code) != (preset.kind, &preset.code) {
                        return Err("bad_request");
                    }
                    plug.state = Some(preset.state);
                    Ok(())
                })?;
            }
            Act::RemovePlugPreset { preset } => {
                let presets = &mut self.settings.plug_presets;
                let at = presets.iter().position(|other| other.id == preset).ok_or("not_found")?;
                let PlugPreset { state, .. } = presets.remove(at);
                if crate::model::safe_state(&state) && !presets.iter().any(|other| other.state == state) {
                    let _ = std::fs::remove_file(self.folder.join(PLUGS).join(&state));
                }
                self.save_settings()?;
            }
            Act::LookForPlugs => {
                if let Some(looks) = &self.looks {
                    let _ = looks.send(());
                }
            }

            Act::Split { track, at } => self.cut(|project| {
                let index = track_of(project, track)?;
                let mut next = project.next;
                let clips = &mut project.tracks[index].clips;
                let place = clips.iter().position(|clip| clip.at < at && at < clip.at + clip.length).ok_or("no_clip")?;
                let clip = &mut clips[place];
                let second = Clip { id: new_id(&mut next), at, from: clip.from + at - clip.at, length: clip.at + clip.length - at, fade_in: 0, ..clip.clone() };
                (clip.length, clip.fade_out) = (at - clip.at, 0);
                clips.insert(place + 1, second);
                project.next = next;
                Ok(())
            })?,
            Act::MoveClip { track, clip, to, at } => self.cut(|project| {
                let (from, to, mut next) = (track_of(project, track)?, track_of(project, to)?, project.next);
                let place = project.tracks[from].clips.iter().position(|other| other.id == clip).ok_or("no_clip")?;
                let mut clip = project.tracks[from].clips.remove(place);
                if from != to {
                    let source = project.tracks[from].clone();
                    clip.take = project.tracks[to].adopt(&source, clip.take, &mut next).ok_or("not_found")?;
                }
                clip.at = at.max(0);
                let target = &mut project.tracks[to];
                target.carve(clip.at, clip.at + clip.length, &mut next);
                target.clips.push(clip);
                target.clips.sort_by_key(|clip| clip.at);
                project.next = next;
                Ok(())
            })?,
            Act::Trim { track, clip, at, length } => self.cut(|project| {
                let (index, mut next) = (track_of(project, track)?, project.next);
                let track = &mut project.tracks[index];
                let place = track.clips.iter().position(|other| other.id == clip).ok_or("no_clip")?;
                let mut clip = track.clips.remove(place);
                let take = track.take(clip.take).ok_or("not_found")?;
                // Its sound stays where it is; only its edges move, as far as something was recorded.
                let begin = clip.at - clip.from;
                let (start, end) = (at.max(begin).max(0), at.checked_add(length).ok_or("bad_request")?.min(begin + take.length));
                if end - start < 64 {
                    return Err("bad_request");
                }
                (clip.at, clip.from, clip.length) = (start, start - begin, end - start);
                track.carve(start, end, &mut next);
                track.clips.push(clip);
                track.clips.sort_by_key(|clip| clip.at);
                project.next = next;
                Ok(())
            })?,
            Act::Fade { track, clip, fade_in, fade_out } => self.cut(|project| {
                let index = track_of(project, track)?;
                let clip = project.tracks[index].clips.iter_mut().find(|other| other.id == clip).ok_or("no_clip")?;
                (clip.fade_in, clip.fade_out) = (fade_in.clamp(0, clip.length / 2), fade_out.clamp(0, clip.length / 2));
                Ok(())
            })?,
            Act::RemoveClip { track, clip } => self.cut(|project| {
                let index = track_of(project, track)?;
                project.tracks[index].clips.retain(|other| other.id != clip);
                Ok(())
            })?,
            Act::Clear { track, start, end } => self.cut(|project| {
                let (index, mut next) = (track_of(project, track)?, project.next);
                project.tracks[index].carve(start, end, &mut next);
                project.next = next;
                Ok(())
            })?,
            Act::Choose { track, take, start, end } => self.cut(|project| {
                let (index, mut next) = (track_of(project, track)?, project.next);
                if !project.tracks[index].choose(take, start, end, &mut next) {
                    return Err("not_there");
                }
                project.next = next;
                Ok(())
            })?,
            Act::Undo | Act::Redo => {
                if self.busy() {
                    return Err("recording");
                }
                let current = self.current.as_mut().ok_or("no_project")?;
                let (from, to) = if matches!(act, Act::Undo) { (&mut current.undo, &mut current.redo) } else { (&mut current.redo, &mut current.undo) };
                let mut other = from.pop().ok_or("nothing")?;
                other.next = other.next.max(current.project.next); // numbers are never given twice
                let takes = |project: &Project| project.tracks.iter().map(|track| track.takes.len()).sum::<usize>();
                if takes(&other) < takes(&current.project) {
                    current.paused = None; // the recording that was paused may be gone
                }
                to.push(std::mem::replace(&mut current.project, other));
                (current.last, current.dirty) = (None, true);
                self.version += 1;
                self.song();
            }

            Act::Desk { desk } => {
                if self.busy() {
                    return Err("recording");
                }
                if desk.around.is_some_and(|(from, to)| from < 0 || to - from < self.rate() as i64 / 10 || to > 1 << 40) || desk.count_in > 8 || !(-60.0..=6.0).contains(&desk.click_volume) {
                    return Err("bad_request");
                }
                self.desk = desk;
                if self.settings.desk != self.desk.kept() {
                    (self.settings.desk, self.unsaved) = (self.desk.kept(), true); // its volume is a slider
                }
                self.tell(&Ask::Click { on: self.desk.click, volume: self.desk.click_volume });
                self.version += 1;
            }
            Act::Play { from } => {
                self.current.as_ref().ok_or("no_project")?;
                if self.busy() {
                    return Err("recording");
                }
                let around = self.desk.around.filter(|_| self.desk.looped);
                self.tell(&Ask::Play { from: from.clamp(0, 1 << 40), counted: 0, around, until: None, reels: vec![] });
            }
            Act::Record { from } => self.record(from.clamp(0, 1 << 40))?,
            Act::Pause => {
                // A loop begins anew by itself, so there it only stops.
                self.pausing = self.journal.as_ref().is_some_and(|journal| journal.around.is_none());
                self.tell(&Ask::Stop);
            }
            Act::Stop => {
                self.pausing = false;
                if let Some(current) = &mut self.current && self.now["playing"] != true && current.paused.take().is_some() {
                    self.version += 1;
                }
                self.tell(&Ask::Stop);
                if self.busy() {
                    self.rouse(10); // what it recorded is on the disk
                }
            }

            Act::Cards => {
                self.hangs = 0;
                self.roused |= !self.busy() && self.rouse(3);
                self.tell(&Ask::Cards);
            }
            Act::Card { input, output, buffer } => {
                if self.busy() {
                    return Err("recording");
                }
                let output = self.cards.iter().find(|card| card.id == output && card.outputs > 0).ok_or("card_gone")?;
                let input = input.map(|id| self.cards.iter().find(|card| card.id == id && card.inputs > 0).ok_or("card_gone")).transpose()?;
                let fits = |card: &Found| (card.least..=card.most.max(card.least)).contains(&buffer);
                if !(32..=8192).contains(&buffer) || !fits(output) || input.is_some_and(|input| !fits(input)) {
                    return Err("card_settings");
                }
                let (input, output) = (input.map(|card| card.id.clone()), output.id.clone());
                (self.settings.input, self.settings.output, self.settings.buffer, self.settings.chosen) = (input, Some(output), buffer, true);
                self.save_settings()?;
                (self.card, self.hangs) = (Value::Null, 0);
                self.roused |= self.rouse(3);
                self.open_card();
            }
            Act::Level { card, setting } => {
                if card::KEPT {
                    return Ok(Value::Null);
                }
                let kept = self.settings.levels.entry(card).or_default();
                match kept.iter_mut().find(|old| (&old.name, old.index, old.input) == (&setting.name, setting.index, setting.input)) {
                    Some(old) => *old = card::Setting { volume: setting.volume.or(old.volume), on: setting.on.or(old.on), choice: setting.choice.or(old.choice), ..setting },
                    None => kept.push(setting),
                }
                self.unsaved = true; // a slider that moves is written once
            }
            Act::PhonesVolume { volume } => return self.act(Act::Phones { phones: Phones { volume, ..self.settings.phones } }),
            Act::Phones { phones } => {
                if !phones.valid() {
                    return Err("bad_request");
                }
                let outputs = self.settings.phones.output != phones.output;
                if outputs && self.busy() {
                    return Err("recording");
                }
                (self.settings.phones, self.unsaved) = (phones, true); // a slider that moves is written once
                self.version += 1;
                if outputs {
                    self.card = Value::Null;
                    self.open_card();
                } else {
                    self.tell(&Ask::Phones(phones));
                }
            }
            Act::Measure { input } => {
                if self.busy() {
                    return Err("recording");
                }
                self.tell(&Ask::Measure { input });
            }

            Act::Keys { keys } => {
                if !keys.valid() {
                    return Err("bad_request");
                }
                (self.settings.keys, self.unsaved) = (*keys, true); // a knob that turns is written once
                self.version += 1;
                self.tell(&Ask::Keys(self.settings.keys.clone()));
            }
            Act::Wires { wires } => {
                if !wires.valid() {
                    return Err("bad_request");
                }
                self.settings.wires = wires;
                self.save_settings()?;
                self.tell(&Ask::Wires(self.settings.wires.clone()));
            }
            Act::KeepStyle { mut style } => {
                style.name = text(&style.name, 60, true)?;
                if !style.valid() {
                    return Err("bad_request");
                }
                let own = |id: &str| id.strip_prefix("own-").is_some_and(|rest| safe_id(rest).is_ok());
                if !own(&style.id) {
                    style.id = format!("own-{}", random(6));
                }
                let styles = &mut self.settings.styles;
                match styles.iter().position(|other| other.id == style.id) {
                    Some(at) => styles[at] = *style.clone(),
                    None if styles.len() >= 200 => return Err("too_many"),
                    None => styles.push(*style.clone()),
                }
                self.save_settings()?;
                return Ok(json!({"id": style.id}));
            }
            Act::RemoveStyle { id } => {
                self.settings.styles.retain(|style| style.id != id);
                self.save_settings()?;
            }
            Act::Korg { ask } => {
                if self.settings.wires.korg_out.is_none() {
                    return Err("no_korg");
                }
                for bytes in ask.messages()? {
                    self.tell(&Ask::Send { bytes });
                }
            }

            Act::CancelExport => self.cancel.store(true, Relaxed),
            Act::RemoveExport { file } => {
                std::fs::remove_file(self.exported_file(&file)?).map_err(|_| "disk")?;
                self.version += 1;
            }
            Act::Export { .. } => return Err("internal"), // see export
        }
        Ok(Value::Null)
    }

    fn open_project(&mut self, id: &str) -> Answer<()> {
        let folder = self.folder.join("projects").join(id);
        let project = load_project(&folder)?;
        let rate = project.rate;
        tidy(&folder, &project);
        private_folder(&folder.join(PLUGS)).map_err(|_| "disk")?; // one that was made before has none
        self.current = Some(Current { id: id.into(), folder, project, undo: vec![], redo: vec![], last: None, dirty: false, paused: None, played: BTreeSet::new() });
        self.desk = self.desk.kept();
        self.version += 1;
        self.recover();
        self.current.iter_mut().for_each(Current::look_for_notes);
        let known = |id: &Option<String>| id.as_ref().and_then(|id| self.cards.iter().find(|card| card.id == *id)).is_none_or(|card| card.rates.contains(&rate));
        if !cfg!(windows) && (!known(&self.settings.output) || !known(&self.settings.input)) {
            self.note("card_rate", json!(rate));
        }
        self.open_card();
        Ok(())
    }

    /// Puts the open project away.
    fn leave(&mut self) -> Answer<()> {
        if self.busy() {
            return Err("recording");
        }
        self.tell(&Ask::Stop);
        if let Some(current) = &mut self.current {
            current.save()?;
        }
        self.current = None;
        self.tell(&Ask::Rewind);
        if let Some(position) = self.now.get_mut("position") {
            *position = json!(0);
        }
        self.version += 1;
        Ok(())
    }

    fn record(&mut self, from: i64) -> Answer<()> {
        if self.busy() {
            return Err("recording");
        }
        if self.free < LEAST_DISK {
            return Err("disk_full");
        }
        let inputs = self.card["inputs"].as_u64().ok_or("no_card")?.min(OWN as u64) as u16;
        let current = self.current.as_mut().ok_or("no_project")?;
        let project = &current.project;
        if self.card["rate"] != project.rate {
            return Err("card_rate");
        }
        let mut reels = vec![];
        let mut kept = vec![];
        for (index, track) in project.tracks.iter().enumerate().filter(|(_, track)| track.armed) {
            if track.inputs.is_empty() || track.inputs.iter().any(|input| *input >= inputs && *input < OWN) {
                return Err(if inputs > 0 { "no_input" } else { "no_microphone" }); // a Mac mini, for one, has none of its own
            }
            let file = format!("take-{}.wav", random(8));
            reels.push(Reel { track: index, path: current.audio().join(&file).to_string_lossy().into_owned(), inputs: track.inputs.clone(), notes: track.notes });
            kept.push((track.id, file));
        }
        if reels.is_empty() {
            return Err("not_armed");
        }
        let bar = (project.rate as f64 * 60.0 / project.tempo * project.beats as f64).round() as i64;
        let region = self.desk.around.filter(|_| self.desk.looped || self.desk.punch);
        // After a pause it goes on in the middle of the part that is recorded again.
        let goes_on = current.paused == Some(from) && !self.desk.looped && region.is_some_and(|(start, end)| (start..end).contains(&from));
        let counted = region.filter(|_| !goes_on).map_or(from, |(start, _)| start);
        let journal = Journal {
            reels: kept,
            rate: project.rate,
            from: counted - bar * self.desk.count_in as i64,
            counted,
            around: region.filter(|_| self.desk.looped),
            until: region.filter(|_| !self.desk.looped).map(|(_, end)| end),
            ahead: None,
            started: now(),
        };
        current.save()?;
        write_json(&current.folder.join("recording.json"), &journal).map_err(|_| "disk")?;
        let ask = Ask::Play { from: journal.from, counted, around: journal.around, until: journal.until, reels };
        (self.journal, self.pausing, current.paused) = (Some(journal), false, None);
        self.version += 1;
        self.tell(&ask);
        Ok(())
    }

    /// Whether the studio is at work by itself, also when nobody touches it.
    fn works(&self) -> bool {
        self.busy() || self.packs() || self.now["playing"] == true || self.now["band"]["playing"] == true || self.exports.iter().any(|export| export.state == "working")
    }

    /// Whether something would break off if the computer went to sleep now.
    #[cfg(any(target_os = "macos", windows))]
    pub fn stays_awake(&self) -> bool {
        self.works() || self.copies.works()
    }

    /// Called every second or so, by a thread of its own.
    pub fn tend(&mut self, computer: Value, free: u64, held: bool) {
        (self.computer, self.free) = (computer, free);
        if self.works() {
            self.used = Instant::now();
        }
        if self.busy() && free < LEAST_DISK / 2 {
            self.tell(&Ask::Stop);
            self.note("disk_full", Value::Null);
        }
        if held && self.rouse(3) {
            (self.hangs, self.roused) = (self.hangs + 1, true);
            if self.hangs == 1 {
                self.note("card_still", Value::Null);
            }
        }
        // Another engine gets its MIDI again. Nothing that goes on is broken off for that, and no key under somebody's hand.
        // Where it does not help, the next one waits twice as long.
        let (times, last) = self.rewired;
        let waits = if times == 0 || last.elapsed() > Duration::from_secs(7200) { 0 } else { 30 << times.min(6) };
        if self.unwired && self.used.elapsed() > Duration::from_secs(3) && last.elapsed() >= Duration::from_secs(waits) && self.rouse(0) {
            (self.rewired, self.roused) = ((if waits == 0 { 1 } else { times + 1 }, Instant::now()), true);
        }
        if self.packing.is_none() && self.swept.elapsed() > Duration::from_secs(600) {
            self.swept = Instant::now();
            sweep(&self.incoming(), Duration::from_secs(2 * 3600));
        }
    }

    pub fn save(&mut self) {
        if self.unsaved && write_json(&self.folder.join("settings.json"), &self.settings).is_ok() {
            self.unsaved = false;
        }
        if let Some(current) = &mut self.current && current.dirty && current.save().is_err() {
            let told = self.notes.back().is_some_and(|note| note["code"] == "disk" && now().abs_diff(note["time"].as_u64().unwrap_or(0)) < 60);
            if !told {
                self.note("disk", Value::Null);
            }
        }
    }

    /// The program ends: the recording is finished first.
    pub fn close(studio: &Shared) {
        let (child, patience) = {
            let mut studio = lock(studio);
            studio.closing = true;
            studio.save();
            studio.engine = None; // the engine ends when nothing speaks to it any more
            // One that stands still does not notice, as on a Mac until somebody has answered whether it may hear the
            // microphones. Only what it records is worth a long wait.
            let still = !studio.busy() && studio.spoke.elapsed() > Duration::from_secs(1);
            (studio.child.take(), if still { 1 } else { 10 })
        };
        if let Some(mut child) = child {
            let end = Instant::now() + Duration::from_secs(patience);
            while Instant::now() < end && !matches!(child.try_wait(), Ok(Some(_)) | Err(_)) {
                std::thread::sleep(Duration::from_millis(20));
            }
            let _ = child.kill();
        }
        let end = Instant::now() + Duration::from_secs(2);
        while lock(studio).busy() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn versions(folder: &Path) -> Vec<Value> {
    let mut list: Vec<(u64, Value)> = std::fs::read_dir(folder.join("versions"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let file = entry.file_name().into_string().ok()?;
            let (time, name) = file.strip_suffix(".json")?.split_once('-')?;
            let time = time.parse().ok()?;
            Some((time, json!({"file": file, "name": name, "time": time})))
        })
        .collect();
    list.sort_by_key(|(time, _)| std::cmp::Reverse(*time));
    list.into_iter().map(|(_, value)| value).collect()
}

/// All projects, the one that was changed last first. The studio goes on while the disk is read.
pub fn projects(studio: &Shared) -> Vec<Value> {
    let folder = lock(studio).folder.join("projects");
    let mut list: Vec<(u64, Value)> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let id = entry.file_name().into_string().ok()?;
            let file = entry.path().join("project.json");
            let changed = file.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
            Some(match load_project(&entry.path()) {
                Ok(project) => {
                    let versions: Vec<Value> = versions(&entry.path());
                    (changed, json!({"id": id, "name": project.name, "client": project.client, "album": project.album, "stage": project.stage, "created": project.created, "changed": changed, "tracks": project.tracks.len(), "length": project.length() as f64 / project.rate as f64, "rate": project.rate, "versions": versions, "unfinished": entry.path().join("recording.json").exists()}))
                }
                Err(error) => (changed, json!({"id": id, "name": id, "damaged": error, "changed": changed})),
            })
        })
        .collect();
    list.sort_by_key(|(changed, _)| std::cmp::Reverse(*changed));
    list.into_iter().map(|(_, value)| value).collect()
}

/// A knob of a plug-in that was turned a moment ago belongs to the project as soon as the plug-in has said how it is now.
fn settle(studio: &Shared) {
    const PATIENCE: Duration = Duration::from_secs(1);
    let end = Instant::now() + PATIENCE;
    while Instant::now() < end && lock(studio).fittings.values().any(|fitting| fitting.turned.is_some_and(|turned| turned.elapsed() < PATIENCE)) {
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// What a person wants.
pub fn perform(studio: &Shared, act: Act) -> Answer<Value> {
    if act.settles() {
        settle(studio);
    }
    if let Act::Level { card, setting } = &act {
        // Its driver may take its time. The studio goes on.
        if !lock(studio).uses(card) {
            return Err("card_gone");
        }
        card::set(card, setting)?;
    }
    lock(studio).act(act)
}

/// Looks which plug-ins are installed: when the studio starts, and whenever somebody asks.
pub fn run_shelf(studio: &Shared, program: PathBuf) {
    let (sender, asked) = mpsc::channel();
    lock(studio).looks = Some(sender);
    let studio = studio.clone();
    std::thread::spawn(move || {
        let mut again = false;
        loop {
            let known = lock(&studio).shelf();
            let tells = |done: usize, all: usize, path: &Path| {
                lock(&studio).looking = Some(json!({"done": done, "all": all, "file": path.file_name().unwrap_or_default().to_string_lossy()}));
            };
            let scout = Scout { program: &program, waits: &|| lock(&studio).busy(), ends: &|| lock(&studio).closing, tells: &tells };
            let Some(shelf) = scout.look(&known, again) else { return };
            lock(&studio).shelve(shelf);
            if asked.recv().is_err() {
                return;
            }
            while asked.try_recv().is_ok() {} // one look is enough for all who asked
            again = true;
        }
    });
}

/// Starts the engine, listens to it, and starts it again when it falls.
pub fn run_engine(studio: &Shared, program: PathBuf) {
    let studio = studio.clone();
    std::thread::spawn(move || {
        loop {
            let started = Instant::now();
            let mut engine = Command::new(&program);
            // Without a window of its own, and what is said to the studio's window is not said to it: it ends when the studio
            // has let it go, and not in the middle of a recording.
            #[cfg(windows)]
            std::os::windows::process::CommandExt::creation_flags(&mut engine, crate::win::NO_WINDOW);
            let child = engine.arg("engine").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn();
            let Ok(mut child) = child else {
                lock(&studio).note("engine_failed", Value::Null);
                std::thread::sleep(Duration::from_secs(10));
                continue;
            };
            let Some(out) = child.stdout.take() else { return };
            {
                let mut studio = lock(&studio);
                if studio.closing {
                    return;
                }
                (studio.engine, studio.child, studio.spoke, studio.unwired) = (child.stdin.take(), Some(child), Instant::now(), false);
                let (keys, wires) = (studio.settings.keys.clone(), studio.settings.wires.clone());
                studio.tell(&Ask::Keys(keys));
                let [keys, kit] = studio.own.clone();
                studio.tell(&Ask::Own { keys, kit });
                studio.tell(&Ask::Wires(wires));
                studio.tell(&Ask::Cards);
            }
            for line in BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                if let Ok(said) = serde_json::from_str(&line) {
                    lock(&studio).heard(said);
                }
            }
            let mut guard = lock(&studio);
            if guard.closing {
                return;
            }
            // It fell. What was recorded until then is on the disk.
            if let Some(mut child) = guard.child.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
            (guard.engine, guard.card, guard.now) = (None, Value::Null, json!({"card": false}));
            guard.fittings.values_mut().for_each(|fitting| (fitting.state, fitting.turned) = ("loading", None));
            guard.version += 1;
            if !std::mem::take(&mut guard.roused) {
                guard.note("engine_fell", Value::Null);
            }
            if guard.journal.take().is_some() {
                guard.recover();
            }
            drop(guard);
            if started.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_secs(3));
            }
        }
    });
}

/// Brings a sound file in as a new track, or into one, at a place in the song.
pub fn import(studio: &Shared, source: std::fs::File, extension: &str, name: &str, track: Option<u32>, at: i64) -> Answer<()> {
    let name = text(name, 60, true)?;
    let file = format!("file-{}.wav", random(8));
    let (id, target, rate) = {
        let studio = lock(studio);
        let current = studio.current.as_ref().ok_or("no_project")?;
        (current.id.clone(), current.audio().join(&file), current.project.rate)
    };
    // This can take a while, so nobody waits for it.
    let result = files::import(source, extension, &target, rate).and_then(|frames| {
        let mut studio = lock(studio);
        if studio.current.as_ref().is_none_or(|current| current.id != id) {
            return Err("no_project");
        }
        studio.cut(|project| {
            let mut next = project.next;
            let index = match track {
                Some(id) => project.tracks.iter().position(|track| track.id == id).ok_or("not_found")?,
                None if project.tracks.len() >= MAX_TRACKS => return Err("too_many"),
                None => {
                    project.tracks.push(Track::new(new_id(&mut next), name));
                    project.tracks.len() - 1
                }
            };
            let (take, at) = (new_id(&mut next), at.clamp(0, 1 << 40));
            project.tracks[index].takes.push(Take { id: take, file, from: 0, length: frames as i64, at, created: now(), tuned: None, played: None });
            project.tracks[index].choose(take, at, i64::MAX, &mut next);
            project.next = next;
            Ok(())
        })?;
        studio.save(); // it is on the disk before the page says that it is in the song
        Ok(())
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&target);
    }
    result
}

/// A clip as a file for the library: as it is heard, without what the mixer does to it. Gives back what its track is called.
pub fn clip(studio: &Shared, track: u32, clip: u32, target: &Path) -> Answer<String> {
    let (piece, rate, name) = {
        let studio = lock(studio);
        let current = studio.current.as_ref().ok_or("no_project")?;
        let track = current.project.tracks.iter().find(|other| other.id == track).ok_or("not_found")?;
        let only = Track { clips: track.clips.iter().filter(|other| other.id == clip).cloned().collect(), ..track.clone() };
        (pieces(&only, &current.audio()).pop().ok_or("not_found")?, current.project.rate, track.name.clone())
    };
    let channels = Reader::open(Path::new(&piece.path)).map_err(|_| "file_missing")?.channels;
    let (first, length) = (piece.at, piece.length);
    let (mut tape, mut writer) = (Tape::new(&[piece], rate), Writer::create(target, channels as u16, rate).map_err(|_| "disk")?);
    let (mut left, mut right, mut both) = ([0.0; BLOCK], [0.0; BLOCK], vec![]);
    for at in (0..length).step_by(BLOCK) {
        tape.read(first + at, &mut left, &mut right);
        both.clear();
        for index in 0..(length - at).min(BLOCK as i64) as usize {
            both.extend(&[left[index], right[index]][..channels]);
        }
        writer.write(&both).map_err(|_| "disk_full")?;
    }
    writer.finish().map_err(|_| "disk_full")?;
    if tape.missing { Err("file_missing") } else { Ok(name) }
}

/// Whoever asked is still there. When the page is closed, its connection ends and so does the work.
pub type Alive = std::sync::Weak<()>;

/// A take as it is listened to. Around it there is silence, also when its file goes on.
struct Sung {
    reader: Reader,
    from: i64,
    length: i64,
}

impl tune::Sound for Sung {
    fn frames(&self) -> i64 {
        self.length
    }

    fn read(&mut self, from: i64, left: &mut [f32], right: &mut [f32]) -> std::io::Result<()> {
        left.fill(0.0);
        right.fill(0.0);
        let (start, end) = (from.clamp(0, self.length), (from + left.len() as i64).clamp(0, self.length));
        if start < end {
            let place = (start - from) as usize..(end - from) as usize;
            self.reader.read((self.from + start) as u64, &mut left[place.clone()], &mut right[place])?;
        }
        Ok(())
    }
}

/// A recording, as the notes that were sung in it.
pub struct Heard {
    pub take: Take, // the recording itself, also when the take that was asked for was made from it
    pub made: Option<Tuned>, // and how it was made
    pub voice: Arc<Voice>,
    path: PathBuf,
}

/// What was heard in the last few recordings. The page asks first, and what it then wants needs the same again.
#[derive(Default)]
pub struct Voices(Mutex<VecDeque<(PathBuf, i64, i64, Arc<Voice>)>>);

fn sung(path: &Path, take: &Take) -> std::io::Result<Sung> {
    Ok(Sung { reader: Reader::open(path)?, from: take.from, length: take.length })
}

/// Ends the work when nobody waits for it any more.
fn going(alive: &Alive) -> impl FnMut(f32) -> std::io::Result<()> + '_ {
    |_| if alive.strong_count() > 0 { Ok(()) } else { Err(std::io::ErrorKind::Interrupted.into()) }
}

/// Listens to a take and finds its notes.
pub fn hear(studio: &Shared, voices: &Voices, track: u32, take: u32, alive: &Alive) -> Answer<Heard> {
    let (path, take, made) = {
        let studio = lock(studio);
        let (path, take) = studio.take(track, take)?;
        match take.tuned.as_ref().and_then(|tuned| Some((studio.take(track, tuned.of).ok()?, tuned.clone()))) {
            Some(((path, original), made)) => (path, original, Some(made)),
            None => (path, take, None),
        }
    };
    // One after the other: whoever asks for the same a moment later gets it at once.
    let mut known = voices.0.lock().unwrap_or_else(|broken| broken.into_inner());
    let found = known.iter().find(|(file, from, length, _)| (file, *from, *length) == (&path, take.from, take.length)).map(|(.., voice)| voice.clone());
    let voice = match found {
        Some(voice) => voice,
        None => {
            let mut sound = sung(&path, &take).map_err(|_| "file_missing")?;
            let rate = sound.reader.rate;
            if take.length / rate as i64 > tune::LONGEST {
                return Err("voice_long");
            }
            let voice = Arc::new(tune::listen(&mut sound, rate, &mut going(alive)).map_err(|_| "disk")?);
            known.push_front((path.clone(), take.from, take.length, voice.clone()));
            known.truncate(4);
            voice
        }
    };
    Ok(Heard { take, made, voice, path })
}

/// A take with its notes moved, as a file of its own beside the recording.
fn write_tuned(heard: &Heard, plan: &[Note], target: &Path, alive: &Alive) -> std::io::Result<()> {
    let mut sound = sung(&heard.path, &heard.take)?;
    let (channels, rate) = (sound.reader.channels, sound.reader.rate);
    let (mut writer, mut both) = (Writer::create(target, channels as u16, rate)?, vec![]);
    tune::change(&mut sound, rate, &heard.voice, plan, &mut going(alive), &mut |left, right| {
        both.clear();
        left.iter().zip(right).for_each(|(left, right)| both.extend_from_slice(&[*left, *right][..channels]));
        writer.write(&both)
    })?;
    writer.finish()?;
    Ok(())
}

/// Moves the notes in some takes of a track, each as its plan says. What comes out are new takes, which are heard
/// wherever the others were, and the recordings stay as they are. A plan that moves nothing brings the recording
/// back. All of it is one step, to undo at once. The answer has the new takes in the same order.
pub fn retune(studio: &Shared, voices: &Voices, track: u32, plans: Vec<(u32, Vec<Note>)>, how: &Wishes, alive: &Alive) -> Answer<Vec<u32>> {
    let id = {
        let studio = lock(studio);
        if studio.busy() {
            return Err("recording");
        }
        studio.current.as_ref().map(|current| current.id.clone()).ok_or("no_project")?
    };
    let mut files = vec![];
    let make = |(take, plan): (u32, Vec<Note>)| {
        let heard = hear(studio, voices, track, take, alive)?;
        if !tune::sound_plan(&plan, heard.voice.curve.len() as i64) || !how.valid() {
            return Err("bad_request");
        }
        if plan.iter().all(|note| (note.shift, note.steady, note.moved) == (0, 0, 0)) {
            return Ok((take, heard.take, None));
        }
        let file = format!("{TUNED}{}.wav", random(8));
        let target = heard.path.with_file_name(&file);
        files.push(target.clone());
        write_tuned(&heard, &plan, &target, alive).map_err(|_| "disk")?;
        let tuned = Tuned { of: heard.take.id, plan, how: how.clone() };
        Ok((take, heard.take, Some((file, tuned))))
    };
    let result = plans.into_iter().map(make).collect::<Answer<Vec<_>>>().and_then(|made| {
        let mut studio = lock(studio);
        if studio.current.as_ref().is_none_or(|current| current.id != id) {
            return Err("no_project");
        }
        let mut takes = vec![];
        studio.cut(|project| {
            let mut next = project.next;
            let track = project.track(track).ok_or("not_found")?;
            for (take, source, tuned) in made {
                let heard = if let Some((file, tuned)) = tuned {
                    let id = new_id(&mut next);
                    track.takes.push(Take { id, file, from: 0, created: now(), tuned: Some(tuned), ..source });
                    id
                } else {
                    source.id
                };
                takes.push((take, heard));
            }
            for clip in &mut track.clips {
                clip.take = takes.iter().find(|(take, _)| *take == clip.take).map_or(clip.take, |(_, heard)| *heard);
            }
            // What was made before this and is not heard any more is not worth a place in the list: undo brings it back.
            track.takes.retain(|other| other.tuned.is_none() || track.clips.iter().any(|clip| clip.take == other.id) || takes.iter().all(|(take, _)| *take != other.id));
            project.next = next;
            Ok(())
        })?;
        Ok(takes.into_iter().map(|(_, heard)| heard).collect())
    });
    if result.is_err() {
        files.iter().for_each(|file| drop(std::fs::remove_file(file)));
    }
    result
}

/// The notes that were played in a take, on the bars of the song.
pub struct Sheet {
    pub bars: Bars,
    pub score: Score,
    pub voices: Vec<(u32, played::Voice)>, // how the keys of the studio were set, and from which step on. None: a KORG played
    take: Take,
    rate: u32,
    tempo: f64,
}

/// clip: the piece of the song from which they are asked for, because a take may be heard at more than one place.
/// stood: where the take began, the tempo and the beats when a page opened it. The song may be another one since then, but
/// what somebody wrote on those bars belongs there in the recording.
pub fn sheet(studio: &Shared, track: u32, take: u32, clip: Option<u32>, stood: Option<(i64, f64, u32)>) -> Answer<Sheet> {
    let (path, take, rate, (begin, tempo, beats)) = {
        let studio = lock(studio);
        let (path, take) = studio.take(track, take)?;
        let project = &studio.current.as_ref().ok_or("no_project")?.project;
        let clips = project.tracks.iter().find(|other| other.id == track).map(|track| track.heard(take.id)).unwrap_or_default();
        let begin = clips.iter().find(|other| Some(other.id) == clip).or(clips.first()).map_or(take.at, |clip| clip.at - clip.from);
        (path, take, project.rate, stood.unwrap_or((begin, project.tempo, project.beats)))
    };
    let played = played::read(&std::fs::read(played::beside(&path)).map_err(|_| "no_played")?, rate)?;
    let bars = Bars::new(begin, take.from, take.length, rate, tempo, beats);
    let (score, voices) = (played.score(&bars, rate, tempo), played.voices(&bars));
    if score.valid() { Ok(Sheet { bars, score, voices, take, rate, tempo }) } else { Err("take_long") }
}

/// Plays a part with the sounds of the studio into a file that is as long as the take.
fn write_played(sheet: &Sheet, part: &Piece, sets: &[Set], target: &Path, alive: &Alive) -> std::io::Result<()> {
    // Many channels together are louder than one. By how much is only known at the end, and then it is done once more.
    let mut level = if sets.is_empty() { 0.5 } else { 1.0 };
    loop {
        let (mut writer, mut both, mut most, mut going) = (Writer::create(target, 2, sheet.rate)?, vec![], 0f32, going(alive));
        score::play(part, sets, sheet.rate, &|step| sheet.bars.frame(step), sheet.take.length as usize, &mut |left, right| {
            both.clear();
            left.iter().zip(right).for_each(|(left, right)| both.extend([left * level, right * level]));
            most = both.iter().fold(most, |most, sample| most.max(sample.abs()));
            going(0.0)?;
            writer.write(&both)
        })?;
        writer.finish()?;
        if most <= 1.0 || !sets.is_empty() {
            return Ok(());
        }
        std::fs::remove_file(target)?;
        level *= 0.95 / most;
    }
}

/// Plays the notes of a take again, as somebody left them on a page. What comes out is a new take, which is heard
/// wherever the other one was, or where it was recorded when it was heard nowhere. The recording stays as it is.
/// sets: how the keys are set for it. Without them every channel gets the sound of the studio that is nearest to what it
/// asks for.
pub fn replay(studio: &Shared, sheet: &Sheet, track: u32, part: &Piece, voices: &[(u32, played::Voice)], sets: &[Set], alive: &Alive) -> Answer<u32> {
    let (id, audio) = {
        let studio = lock(studio);
        if studio.busy() {
            return Err("recording");
        }
        studio.current.as_ref().map(|current| (current.id.clone(), current.audio())).ok_or("no_project")?
    };
    let file = format!("{PLAYED}{}.wav", random(8));
    let target = audio.join(&file);
    let written = write_played(sheet, part, sets, &target, alive).and_then(|_| played::keep(&target, part, &sheet.bars, voices, sheet.rate, sheet.tempo));
    let result = written.map_err(|_| "disk").and_then(|_| {
        let (mut studio, mut made) = (lock(studio), 0);
        if studio.current.as_ref().is_none_or(|current| current.id != id) {
            return Err("no_project");
        }
        studio.cut(|project| {
            let mut next = project.next;
            let track = project.track(track).ok_or("not_found")?;
            let old = track.take(sheet.take.id).ok_or("not_found")?.clone();
            made = new_id(&mut next);
            let heard: Vec<u32> = track.heard(old.id).iter().map(|clip| clip.id).collect();
            track.takes.push(Take { id: made, file, from: 0, created: now(), tuned: None, played: Some(old.played.unwrap_or(old.id)), ..old });
            track.clips.iter_mut().filter(|clip| heard.contains(&clip.id)).for_each(|clip| clip.take = made);
            if heard.is_empty() {
                track.choose(made, old.at, old.at + old.length, &mut next);
            }
            // One that was made like this before and is not heard any more is not worth a place in the list: undo brings it back.
            let needed = track.takes.iter().any(|take| take.tuned.as_ref().is_some_and(|tuned| tuned.of == old.id));
            track.takes.retain(|take| take.id != old.id || take.played.is_none() || needed);
            project.next = next;
            Ok(())
        })?;
        studio.current.iter_mut().for_each(Current::look_for_notes);
        Ok(made)
    });
    if result.is_err() {
        remove_recording(&target);
    }
    result
}

/// Says how far the work on a project's file is. A recording goes first: when one starts, this ends.
fn packing<'a>(studio: &'a Shared, alive: &'a Alive) -> impl Fn(f32) -> Answer<()> + 'a {
    move |part| {
        let mut studio = lock(studio);
        studio.packing = Some(part);
        if studio.busy() { Err("recording") } else if alive.strong_count() == 0 { Err("cancelled") } else { Ok(()) }
    }
}

fn start_packing(studio: &mut Studio) -> Answer<()> {
    if studio.busy() {
        return Err("recording");
    }
    if studio.packing.is_some() {
        return Err("packing");
    }
    studio.packing = Some(0.0);
    Ok(())
}

/// The file of a project, among what comes in.
pub struct Packed {
    pub file: PathBuf,
    pub name: String,   // of the project
    pub state: Vec<u8>, // the project as it lay on the disk at that moment
    pub lost: usize,    // so many of its recordings were not on the disk any more
}

/// Makes one encrypted file of a whole project.
pub fn pack_file(studio: &Shared, id: &str, password: &str, ticket: &str, go_on: pack::GoOn) -> Answer<Packed> {
    settle(studio);
    let (folder, project, state, target) = {
        let mut studio = lock(studio);
        let folder = studio.folder.join("projects").join(safe_id(id)?);
        let project = match &mut studio.current {
            Some(current) if current.id == id => {
                current.save()?;
                current.project.clone()
            }
            _ => load_project(&folder)?,
        };
        if !studio.busy() && folder.join("recording.json").exists() {
            return Err("unfinished");
        }
        if pack::size(&folder) > studio.room() {
            return Err("disk_full");
        }
        let state = std::fs::read(folder.join("project.json")).map_err(|_| "disk")?;
        start_packing(&mut studio)?;
        (folder, project, state, studio.incoming().join(ticket))
    };
    let result = pack::make(&folder, &project, password, &target, go_on);
    lock(studio).packing = None;
    result.map(|lost| Packed { file: target, name: project.name, state, lost })
}

/// The same for a person: it waits there until it is fetched. The day in its name is the one where the person is.
pub fn pack(studio: &Shared, id: &str, password: &str, day: &str, alive: &Alive) -> Answer<Value> {
    {
        let mut studio = lock(studio);
        if !studio.busy() && !studio.packs() && let Some((old, _)) = studio.packed.take() {
            let _ = std::fs::remove_file(studio.incoming().join(old));
        }
    }
    let ticket = pack::ticket();
    let Packed { file, name: project, lost, .. } = pack_file(studio, id, password, &ticket, &packing(studio, alive))?;
    let day: String = day.chars().filter(|letter| letter.is_ascii_digit() || *letter == '-').take(10).collect();
    let name = format!("{}.zip", format!("{} {day}", file_name(&project)).trim_end());
    let size = std::fs::metadata(&file).map_or(0, |about| about.len());
    lock(studio).packed = Some((ticket.clone(), name.clone()));
    Ok(json!({"file": ticket, "name": name, "size": size, "project": project, "lost": lost}))
}

/// Brings a project back from its file, beside whatever is there already.
pub fn unpack(studio: &Shared, ticket: &str, password: &str, alive: &Alive) -> Answer<Value> {
    let (archive, coming, projects, room) = {
        let mut studio = lock(studio);
        let archive = studio.incoming().join(safe_id(ticket)?);
        if !archive.is_file() {
            return Err("not_found");
        }
        start_packing(&mut studio)?;
        (archive, studio.incoming().join(pack::ticket()), studio.folder.join("projects"), studio.room())
    };
    let result = pack::open(&archive, password, Some(&coming), room, &packing(studio, alive)).and_then(|_| {
        let mut project = load_project(&coming)?;
        // Two songs of the same name would be mixed up.
        let taken: Vec<String> = self::projects(studio).iter().filter_map(|other| other["name"].as_str().map(str::to_string)).collect();
        let name = project.name.clone();
        let mut number = 2;
        while taken.contains(&project.name) {
            let room = 100 - 3 - number.to_string().len();
            project.name = format!("{} ({number})", name.chars().take(room).collect::<String>());
            number += 1;
        }
        write_json(&coming.join("project.json"), &project).map_err(|_| "disk")?;
        let id = random(6);
        disk::rename(&coming, &projects.join(&id)).map_err(|_| "disk")?;
        settle_name(&projects.join(&id));
        Ok(json!({"id": id, "name": project.name}))
    });
    // After a wrong password it stays, for another try.
    if !matches!(result, Err("bad_pack_password" | "recording" | "disk_full" | "cancelled")) {
        let _ = std::fs::remove_file(&archive);
    }
    let _ = std::fs::remove_dir_all(&coming);
    let mut studio = lock(studio);
    studio.packing = None;
    studio.version += 1;
    result
}

/// Makes the files of an export, in a thread of its own.
pub fn export(studio: &Shared, stems: bool, format: String, peak: Option<f32>) -> Answer<()> {
    if !files::FORMATS.contains(&format.as_str()) || peak.is_some_and(|peak| !(-20.0..=0.0).contains(&peak)) {
        return Err("bad_request");
    }
    settle(studio);
    let (project, folder, shelf, cancel) = {
        let mut studio = lock(studio);
        if studio.busy() {
            return Err("recording");
        }
        if studio.exports.iter().any(|export| export.state == "working") {
            return Err("exporting");
        }
        let current = studio.current.as_ref().ok_or("no_project")?;
        if current.project.length() == 0 {
            return Err("empty");
        }
        let (project, folder) = (current.project.clone(), current.folder.clone());
        let export = Export { id: random(6), project: current.id.clone(), state: "working", part: 0.0, files: vec![], error: None, plug: None };
        studio.exports = vec![export];
        studio.cancel = Arc::default();
        (project, folder, studio.shelf(), studio.cancel.clone())
    };
    let studio = studio.clone();
    std::thread::spawn(move || {
        let parts: Vec<Option<(usize, u32, String)>> = if stems {
            project.tracks.iter().enumerate().filter(|(_, track)| !track.clips.is_empty()).map(|(index, track)| Some((index + 1, track.id, track.name.clone()))).collect()
        } else {
            vec![None]
        };
        let (count, done, mut made) = (parts.len(), AtomicU32::new(0), vec![]);
        let [year, month, day, hour, minute, second] = crate::copies::clock(now());
        let stamp = format!("{year:04}-{month:02}-{day:02} {hour:02}.{minute:02}.{second:02}");
        let fitted = |plug: &Plug| shelf.fitted(plug, plug.state.as_ref().map(|name| folder.join(PLUGS).join(name)), 0);
        let mut work = || -> Result<(), Fault> {
            for part in &parts {
                let progress = |share: f32| {
                    if let Some(export) = lock(&studio).exports.last_mut() {
                        export.part = (done.load(Relaxed) as f32 + share * 0.9) / count as f32;
                    }
                    !cancel.load(Relaxed)
                };
                let mut sides = files::render(&project, &folder, part.as_ref().map(|(_, id, _)| *id), &fitted, &progress)?;
                if let Some(peak) = peak.filter(|_| !stems) {
                    files::normalize(&mut sides, peak); // a stem keeps its own loudness, or the mix would change
                }
                let title = file_name(&project.name);
                let name = match part {
                    Some((number, _, track)) => format!("{title} - {number:02} {} - {stamp}.{format}", file_name(track)),
                    None => format!("{title} - {stamp}.{format}"),
                };
                let beside = folder.join("exports").join(format!(".{}.{format}", random(6)));
                files::write(&sides, project.rate, &format, &project.name, &project.album, &beside).inspect_err(|_| drop(std::fs::remove_file(&beside))).map_err(|error| (error, None))?;
                disk::rename(&beside, &folder.join("exports").join(&name)).map_err(|_| ("disk", None))?;
                settle_name(&folder.join("exports").join(&name));
                made.push(name);
                done.fetch_add(1, Relaxed);
            }
            Ok(())
        };
        let result = work();
        let mut studio = lock(&studio);
        if let Some(export) = studio.exports.last_mut() {
            (export.state, export.part, export.files) = (if result.is_ok() { "done" } else { "failed" }, 1.0, made);
            (export.error, export.plug) = result.err().map_or((None, None), |(error, plug)| (Some(error), plug));
        }
        studio.version += 1;
    });
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// On a Mac an engine loses its MIDI for ever when the service of macOS for that ends or falls.
    #[test]
    fn an_engine_without_midi_makes_way_for_another() {
        let folder = std::env::temp_dir().join(format!("geeknet-studio-{}", random(8)));
        let mut studio = Studio::load(&folder).unwrap();
        // Whether the engine was ended, so long after somebody did something and after another one was started for that.
        let mut ends = |playing: bool, idle: u64, renewed: u64| {
            let ago = |seconds| Instant::now().checked_sub(Duration::from_secs(seconds)).unwrap();
            studio.child = Command::new("sleep").arg("60").spawn().ok();
            (studio.now, studio.used, studio.rewired.1) = (json!({"playing": playing}), ago(idle), ago(renewed));
            studio.tend(Value::Null, u64::MAX, false);
            let mut child = studio.child.take().unwrap();
            let ended = std::mem::take(&mut studio.roused);
            assert!(ended || child.try_wait().unwrap().is_none(), "nobody has to hear of it");
            let _ = child.kill();
            let _ = child.wait();
            studio.heard(json!({"is": "midi_over"}));
            ended
        };
        assert!(!ends(false, 60, 60), "it has its MIDI");
        assert!(!ends(true, 60, 60), "it plays");
        assert!(!ends(false, 1, 60), "somebody plays the keys");
        assert!(ends(false, 60, 0));
        // It did not help. Whoever sings without recording does not want to hear a gap every few seconds.
        for waits in [60, 120, 240, 480, 960, 1920, 1920, 1920] {
            assert!(!ends(false, 60, waits - 1), "{waits}");
            assert!(ends(false, 60, waits), "{waits}");
        }
        assert!(ends(false, 60, 7201) && !ends(false, 60, 59) && ends(false, 60, 60), "that was long ago");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
