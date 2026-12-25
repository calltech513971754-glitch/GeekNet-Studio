//! The data of KORG Pa instruments: backups, sets, and new sets that are put together from them.
//!
//! A set is a folder of files as the instrument itself writes it. Here it is kept as it came, with the size and
//! the SHA-256 of every file, so that it can be seen years later whether it is still the same. The inside of
//! KORG's files is not read and not changed: what is known here is only what KORG's manuals say about folders and
//! names. Factory banks are never copied into a new set.

use crate::disk::{hex, now, private_folder, random, read_json, settle, settle_name, write_json};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;

type Answer<T> = Result<T, &'static str>;

const MOST_FILES: usize = 5000;
const MOST_BYTES: u64 = 16 << 30;

/// Every Pa that KORG made, and what is known about it. set: the folder that holds its data.
pub struct Model {
    pub id: &'static str,
    pub name: &'static str,
    pub set: &'static str,
    /// The manual that the structure of the set was taken from.
    pub manual: bool,
    pub rhythms: Rhythms,
    pub samples: Option<Takes>,
}

/// How a rhythm of this studio comes into the instrument, by KORG's own pages. docs/compatibility.md names them.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Rhythms {
    /// "Import SMF" takes a whole style from one file, by the markers in it.
    Whole,
    /// It takes one part of a style at a time.
    Parts,
    /// The parts become a style in KORG's "Style To Midi", a program for a computer.
    Program,
    /// The manual was not at hand.
    Unknown,
}
use Rhythms::{Parts, Program, Unknown, Whole};

/// What the manual, or KORG's list of specifications, says about loading sounds of one's own. All of these models take
/// WAV files.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Takes {
    pub frames: u32, // that one sound may have. Nothing: it does not say
    pub kmp: bool,
    pub sf2: bool,
}

/// So many frames of one sound the newer models take.
const MOST_FRAMES: u32 = 1 << 20;

const fn model(id: &'static str, name: &'static str, set: &'static str, manual: bool, rhythms: Rhythms) -> Model {
    Model { id, name, set, manual, rhythms, samples: None }
}

const fn takes(model: Model, frames: u32, kmp: bool, sf2: bool) -> Model {
    Model { samples: Some(Takes { frames, kmp, sf2 }), ..model }
}

pub const MODELS: [Model; 26] = [
    takes(model("pa5x", "Pa5X", "KST", false, Parts), 0, true, true),
    takes(model("pa4x", "Pa4X", "SET", true, Whole), MOST_FRAMES, true, true),
    takes(model("pa4x-oriental", "Pa4X Oriental", "SET", true, Whole), MOST_FRAMES, true, true),
    takes(model("pa4x-musikant", "Pa4X Musikant", "SET", true, Whole), MOST_FRAMES, true, true),
    model("pa3x", "Pa3X", "SET", false, Whole),
    takes(model("pa3xle", "Pa3X Le", "SET", true, Whole), 0, true, true),
    takes(model("pa2xpro", "Pa2X Pro", "SET", false, Whole), MOST_FRAMES, true, false),
    model("pa1xpro", "Pa1X Pro", "SET", false, Parts),
    model("pa1xelite", "Pa1X Elite", "SET", false, Unknown),
    takes(model("pa1x", "Pa1X", "SET", false, Parts), 524_288, true, false),
    takes(model("pa1000", "Pa1000", "SET", true, Whole), MOST_FRAMES, true, true),
    takes(model("pa900", "Pa900", "SET", false, Whole), MOST_FRAMES, true, true),
    takes(model("pa800", "Pa800", "SET", true, Whole), MOST_FRAMES, true, false),
    takes(model("pa700", "Pa700", "SET", true, Whole), 0, true, true),
    takes(model("pa700-oriental", "Pa700 Oriental", "SET", true, Whole), 0, true, true),
    model("pa600", "Pa600", "SET", true, Whole),
    model("pa600qt", "Pa600QT", "SET", false, Unknown),
    model("pa588", "Pa588", "SET", false, Parts),
    model("pa500", "Pa500", "SET", false, Parts),
    model("pa300", "Pa300", "SET", true, Whole),
    model("havian30", "HAVIAN 30", "SET", false, Unknown),
    takes(model("pa80", "Pa80", "SET", false, Program), 288_000, false, false),
    model("pa60", "Pa60", "SET", false, Program),
    model("pa50", "Pa50 / Pa50SD", "SET", false, Program),
    model("microarranger", "microARRANGER", "SET", false, Program),
    model("liverpool", "Liverpool", "SET", false, Unknown),
];

pub fn models() -> Vec<Value> {
    MODELS.iter().map(|model| json!({"id": model.id, "name": model.name, "set": model.set, "manual": model.manual, "rhythms": model.rhythms, "samples": model.samples, "tested": false})).collect()
}

/// So many frames one sound may have, and how the names of the two sides of a multisample end. What the manual does not
/// say is taken from the newer models; the instrument itself cuts what is too long for it.
pub fn limits(id: &str) -> Answer<(usize, [&'static str; 2])> {
    let takes = if id.is_empty() { None } else { known_model(id)?.samples };
    let most = takes.map(|takes| takes.frames).filter(|frames| *frames > 0).unwrap_or(MOST_FRAMES);
    Ok((most as usize, if id == "pa5x" { ["_L", "_R"] } else { ["-L", "-R"] }))
}

fn known_model(id: &str) -> Answer<&'static Model> {
    MODELS.iter().find(|model| model.id == id).ok_or("bad_request")
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct About {
    pub id: String,
    pub name: String,
    pub model: String, // or nothing, when nobody said
    pub kind: String,  // came, or made here
    pub created: u64,
    pub note: String,
    pub files: Vec<Entry>,
    #[serde(default)]
    pub from: Vec<String>, // the names of the sets that a made one was made of
    #[serde(default)]
    pub checked: Option<(u64, bool)>, // when it was last compared with its SHA-256, and whether it was the same
}

/// One file that is put into a new set.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Piece {
    pub set: String,
    pub path: String,
    pub to: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub name: String,
    pub model: String,
    pub base: Option<String>,
    pub pieces: Vec<Piece>,
    #[serde(default)]
    pub replace: bool,
}

pub struct Korg {
    folder: PathBuf,
}

/// A path inside a set. Names that mean something else to a disk, to Windows or to the instrument are refused.
pub fn safe_path(path: &str) -> Answer<String> {
    let parts: Vec<&str> = path.split('/').collect();
    let fine = |part: &&str| {
        !part.is_empty()
            && part.len() <= 120
            && **part != *"."
            && **part != *".."
            && !part.starts_with(' ')
            && !part.ends_with([' ', '.'])
            && !part.chars().any(|letter| letter.is_control() || "\\:*?\"<>|".contains(letter))
    };
    if path.len() > 400 || parts.len() > 8 || !parts.iter().all(fine) { Err("bad_path") } else { Ok(parts.join("/")) }
}

/// What the computer that copied the set left in it.
fn rubbish(path: &str) -> bool {
    path.split('/').any(|part| part.starts_with("._") || part == ".DS_Store" || part == "__MACOSX" || part.eq_ignore_ascii_case("Thumbs.db") || part.eq_ignore_ascii_case("desktop.ini") || part.eq_ignore_ascii_case("System Volume Information"))
}

fn parts(path: &str) -> (String, String, String) {
    let (folder, file) = path.rsplit_once('/').unwrap_or(("", path));
    let (stem, kind) = file.rsplit_once('.').unwrap_or((file, ""));
    (folder.to_uppercase(), stem.to_uppercase(), kind.to_uppercase())
}

/// USER07 is a user bank, and the seventh.
fn bank(stem: &str) -> Option<(&str, u32)> {
    let digits = stem.len() - stem.bytes().rev().take_while(u8::is_ascii_digit).count();
    let number = stem[digits..].parse().ok()?;
    (digits > 0 && stem.len() - digits == 2).then_some((&stem[..digits], number))
}

/// The banks that KORG delivers. They are in a set only when the protection on the instrument was turned off.
pub fn factory(path: &str) -> bool {
    let (folder, stem, _) = parts(path);
    matches!(folder.as_str(), "STYLE" | "PAD") && bank(&stem).is_some_and(|(name, _)| name == "BANK")
}

impl Korg {
    pub fn load(folder: &Path) -> std::io::Result<Self> {
        for part in ["", "sets", "removed", "incoming"] {
            private_folder(&folder.join(part))?;
        }
        for left in std::fs::read_dir(folder.join("incoming"))?.flatten() {
            let path = left.path();
            let _ = if path.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
        }
        Ok(Korg { folder: folder.to_path_buf() })
    }

    fn place(&self, id: &str) -> Answer<PathBuf> {
        if id.len() == 12 && id.bytes().all(|byte| byte.is_ascii_hexdigit()) { Ok(self.folder.join("sets").join(id)) } else { Err("not_found") }
    }

    pub fn about(&self, id: &str) -> Answer<About> {
        read_json(&self.place(id)?.join("about.json")).map_err(|_| "damaged")?.ok_or("not_found")
    }

    fn save(&self, about: &About) -> Answer<()> {
        write_json(&self.place(&about.id)?.join("about.json"), about).map_err(|_| "disk")
    }

    /// Every set, without the list of its files.
    pub fn list(&self) -> Vec<Value> {
        let mut list: Vec<(u64, Value)> = std::fs::read_dir(self.folder.join("sets"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let about = self.about(entry.file_name().to_str()?).ok()?;
                let mut groups: BTreeMap<String, u32> = BTreeMap::new();
                for file in &about.files {
                    *groups.entry(parts(&file.path).0.split('/').next().unwrap_or("").to_string()).or_default() += 1;
                }
                let size: u64 = about.files.iter().map(|file| file.size).sum();
                Some((about.created, json!({"id": about.id, "name": about.name, "model": about.model, "kind": about.kind, "created": about.created, "note": about.note, "count": about.files.len(), "size": size, "groups": groups, "from": about.from, "checked": about.checked})))
            })
            .collect();
        list.sort_by_key(|(created, _)| std::cmp::Reverse(*created));
        list.into_iter().map(|(_, value)| value).collect()
    }

    // ------------------------------------------------------------ bringing a set in

    /// Begins a set that comes file by file.
    pub fn begin(&self) -> Answer<String> {
        let id = random(6);
        private_folder(&self.folder.join("incoming").join(&id).join("files")).map_err(|_| "disk")?;
        Ok(id)
    }

    fn coming(&self, id: &str) -> Answer<PathBuf> {
        self.place(id)?; // only the kind of name that was given here
        let folder = self.folder.join("incoming").join(id);
        if folder.is_dir() { Ok(folder) } else { Err("not_found") }
    }

    /// Puts one received file in its place.
    pub fn put(&self, id: &str, path: &str, file: &Path) -> Answer<()> {
        let folder = self.coming(id)?.join("files");
        let path = safe_path(path)?;
        if rubbish(&path) {
            return Ok(());
        }
        let target = folder.join(&path);
        if target.exists() {
            return Err("twice");
        }
        private_folder(target.parent().ok_or("bad_path")?).map_err(|_| "disk")?;
        std::fs::rename(file, &target).or_else(|_| std::fs::copy(file, &target).map(|_| ())).map_err(|_| "disk")
    }

    /// The set is complete: its files are counted, measured and kept.
    pub fn finish(&self, id: &str, name: &str, model: &str, kind: &str, from: Vec<String>) -> Answer<About> {
        let folder = self.coming(id)?;
        let result = (|| {
            let name = name.trim();
            if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
                return Err("bad_text");
            }
            if !model.is_empty() {
                known_model(model)?;
            }
            let files = measure(&folder.join("files"))?;
            if files.is_empty() {
                return Err("empty_set");
            }
            // It counts as a backup when it is on the disk itself.
            for file in &files {
                settle(&folder.join("files").join(&file.path)).map_err(|_| "disk")?;
            }
            let about = About { id: id.into(), name: name.into(), model: model.into(), kind: kind.into(), created: now(), note: String::new(), files, from, checked: None };
            write_json(&folder.join("about.json"), &about).map_err(|_| "disk")?;
            let place = self.place(id)?;
            std::fs::rename(&folder, &place).map_err(|_| "disk")?;
            settle_name(&place);
            Ok(about)
        })();
        if result.is_err() {
            let _ = std::fs::remove_dir_all(&folder);
        }
        result
    }

    pub fn drop_coming(&self, id: &str) {
        if let Ok(folder) = self.coming(id) {
            let _ = std::fs::remove_dir_all(folder);
        }
    }

    /// Opens a ZIP. Every folder in it whose name ends with .SET or .KST becomes a set; without any, the whole of it.
    pub fn unzip(&self, archive: &Path, name: &str, model: &str, room: u64) -> Answer<Vec<About>> {
        let packed = std::fs::metadata(archive).map_err(|_| "disk")?.len();
        let mut zip = zip::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(archive).map_err(|_| "disk")?)).map_err(|_| "not_zip")?;
        if zip.len() > MOST_FILES {
            return Err("too_many");
        }
        let mut entries = vec![];
        let mut whole = 0u64;
        for index in 0..zip.len() {
            let entry = zip.by_index(index).map_err(|_| "not_zip")?;
            if entry.is_dir() {
                continue;
            }
            // A link could point anywhere on this computer.
            if entry.is_symlink() || entry.encrypted() {
                return Err("bad_zip");
            }
            let path = entry.name().map_err(|_| "bad_path")?.replace('\\', "/");
            if rubbish(&path) {
                continue;
            }
            let path = safe_path(&path)?;
            whole = whole.saturating_add(entry.size());
            // A small file that says it holds a huge one is a trap.
            if whole > MOST_BYTES || whole > packed.saturating_mul(200).max(64 << 20) || entry.size() > entry.compressed_size().saturating_mul(1100).max(1 << 20) {
                return Err("bad_zip");
            }
            entries.push((index, path));
        }
        if whole > room {
            return Err("disk_full");
        }
        let root = |path: &str| {
            let mut at = 0;
            for part in path.split('/') {
                at += part.len();
                if at < path.len() && is_set(part) {
                    return Some((part.to_string(), at + 1));
                }
                at += 1;
            }
            None
        };
        // Files outside of the sets, next to them, are not part of any.
        let mut sets: BTreeMap<String, Vec<(usize, String)>> = BTreeMap::new();
        for (index, path) in &entries {
            if let Some((_, at)) = root(path) {
                sets.entry(path[..at - 1].to_string()).or_default().push((*index, path[at..].to_string()));
            }
        }
        if sets.is_empty() {
            sets.insert(name.to_string(), entries);
        }
        let mut done = vec![];
        for (folder, files) in sets {
            let id = self.begin()?;
            let result = (|| {
                let mut left = whole;
                for (index, path) in files {
                    let mut entry = zip.by_index(index).map_err(|_| "not_zip")?;
                    let target = self.coming(&id)?.join(random(6));
                    let mut file = std::fs::File::create_new(&target).map_err(|_| "disk")?;
                    // What an entry says about its size is not believed.
                    let size = std::io::copy(&mut (&mut entry).take(left + 1), &mut file).map_err(|_| "not_zip")?;
                    left = left.checked_sub(size).ok_or("bad_zip")?;
                    self.put(&id, &path, &target)?;
                    let _ = std::fs::remove_file(&target);
                }
                let name = folder.rsplit('/').next().unwrap_or(name);
                self.finish(&id, &title(name), model, "came", vec![])
            })();
            match result {
                Ok(about) => done.push(about),
                Err(error) => {
                    self.drop_coming(&id);
                    return Err(error);
                }
            }
        }
        Ok(done)
    }

    /// The whole set as one file, in a folder of its own name, as it goes on a USB stick.
    pub fn zip(&self, id: &str) -> Answer<(PathBuf, String)> {
        let about = self.about(id)?;
        let kind = MODELS.iter().find(|model| model.id == about.model).map_or("SET", |model| model.set);
        let name: String = about.name.chars().map(|letter| if letter.is_alphanumeric() || " -_".contains(letter) { letter } else { '_' }).take(40).collect();
        let folder = format!("{}.{kind}", name.trim());
        let target = self.folder.join("incoming").join(format!("{}.zip", random(6)));
        let result = (|| -> Result<(), Box<dyn std::error::Error>> {
            let mut zip = zip::ZipWriter::new(std::fs::File::create_new(&target)?);
            for file in &about.files {
                // Samples and compressed files hardly become smaller; everything else is small already.
                let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).large_file(file.size > u32::MAX as u64 / 2);
                zip.start_file(format!("{folder}/{}", file.path), options)?;
                std::io::copy(&mut std::fs::File::open(self.place(id)?.join("files").join(&file.path))?, &mut zip)?;
            }
            zip.finish()?.flush()?;
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&target);
            return Err("disk");
        }
        Ok((target, format!("{folder}.zip")))
    }

    // ------------------------------------------------------------ looking after sets

    pub fn edit(&self, id: &str, name: &str, model: &str, note: &str) -> Answer<()> {
        let mut about = self.about(id)?;
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 100 || note.chars().count() > 2000 || name.chars().any(char::is_control) {
            return Err("bad_text");
        }
        if !model.is_empty() {
            known_model(model)?;
        }
        (about.name, about.model, about.note) = (name.into(), model.into(), note.trim().into());
        self.save(&about)
    }

    /// Moved aside, not deleted.
    pub fn remove(&self, id: &str) -> Answer<()> {
        std::fs::rename(self.place(id)?, self.folder.join("removed").join(format!("{id}-{}", now()))).map_err(|_| "not_found")
    }

    /// Whether every file is still what it was. Gives back the ones that are not.
    pub fn verify(&self, id: &str) -> Answer<Vec<String>> {
        let mut about = self.about(id)?;
        let there: BTreeMap<String, Entry> = measure(&self.place(id)?.join("files"))?.into_iter().map(|entry| (entry.path.clone(), entry)).collect();
        let changed: Vec<String> = about.files.iter().filter(|file| there.get(&file.path) != Some(file)).map(|file| file.path.clone()).collect();
        about.checked = Some((now(), changed.is_empty()));
        self.save(&about)?;
        Ok(changed)
    }

    /// What is different between two sets.
    pub fn compare(&self, one: &str, two: &str) -> Answer<Value> {
        let map = |about: About| -> BTreeMap<String, Entry> { about.files.into_iter().map(|file| (file.path.to_uppercase(), file)).collect() };
        let (one, two) = (map(self.about(one)?), map(self.about(two)?));
        let only = |a: &BTreeMap<String, Entry>, b: &BTreeMap<String, Entry>| -> Vec<String> { a.iter().filter(|(key, _)| !b.contains_key(*key)).map(|(_, file)| file.path.clone()).collect() };
        let both = || one.iter().filter_map(|(key, file)| Some((file, two.get(key)?)));
        let different: Vec<Value> = both().filter(|(a, b)| a.sha256 != b.sha256).map(|(a, b)| json!({"path": a.path, "sizes": [a.size, b.size]})).collect();
        Ok(json!({"first": only(&one, &two), "second": only(&two, &one), "different": different, "same": both().filter(|(a, b)| a.sha256 == b.sha256).count()}))
    }

    /// What KORG's manuals say will happen when this set is loaded into another model.
    pub fn check(&self, id: &str, target: &str) -> Answer<Vec<Value>> {
        let about = self.about(id)?;
        advise(&about.files, &about.model, target)
    }

    /// What a new set would hold. Nothing is written.
    fn planned(&self, plan: &Plan) -> Answer<(BTreeMap<String, (PathBuf, Entry)>, Value, Vec<String>)> {
        let target = known_model(&plan.model)?;
        if target.set != "SET" || plan.pieces.len() > MOST_FILES {
            return Err("not_for_model");
        }
        let (mut files, mut left, mut names) = (BTreeMap::new(), vec![], vec![]);
        let (mut added, mut replaced, mut notes) = (vec![], vec![], vec![]);
        if let Some(base) = &plan.base {
            let about = self.about(base)?;
            for file in &about.files {
                if factory(&file.path) {
                    left.push(file.path.clone());
                } else {
                    files.insert(file.path.to_uppercase(), (self.place(base)?.join("files").join(&file.path), file.clone()));
                }
            }
            names.push(about.name);
        }
        let mut sources: BTreeMap<&str, About> = BTreeMap::new();
        for piece in &plan.pieces {
            if !sources.contains_key(piece.set.as_str()) {
                sources.insert(&piece.set, self.about(&piece.set)?);
            }
            let about = &sources[piece.set.as_str()];
            let file = about.files.iter().find(|file| file.path == piece.path).ok_or("not_found")?;
            let to = safe_path(&piece.to)?;
            if factory(&file.path) || factory(&to) {
                left.push(file.path.clone());
                continue;
            }
            // A bank stays in its folder and keeps its kind; only its number may change.
            let ((folder, stem, kind), (new_folder, new_stem, new_kind)) = (parts(&file.path), parts(&to));
            let same = match (bank(&stem), bank(&new_stem)) {
                (Some((name, _)), Some((new, number))) => (name == new || matches!((name, new), ("USER", "FAVORITE") | ("FAVORITE", "USER"))) && number > 0,
                _ => stem == new_stem,
            };
            if folder != new_folder || kind != new_kind || !same {
                return Err("bad_bank");
            }
            let entry = Entry { path: to.clone(), ..file.clone() };
            let from = self.place(&piece.set)?.join("files").join(&file.path);
            match files.insert(to.to_uppercase(), (from, entry)) {
                Some(_) => replaced.push(json!({"path": to, "set": about.name, "was": file.path})),
                None => added.push(json!({"path": to, "set": about.name, "was": file.path})),
            }
            if !names.contains(&about.name) {
                names.push(about.name.clone());
            }
            let samples = about.files.iter().any(|file| parts(&file.path).0.starts_with("PCM"));
            if samples && matches!(folder.as_str(), "SOUND" | "STYLE" | "PAD") && plan.base.as_deref() != Some(&piece.set) && !notes.contains(&json!({"code": "samples_stay", "set": about.name})) {
                notes.push(json!({"code": "samples_stay", "set": about.name}));
            }
        }
        if files.is_empty() {
            return Err("empty_set");
        }
        let from = plan.base.as_ref().and_then(|base| self.about(base).ok()).map_or(String::new(), |about| about.model);
        let entries: Vec<Entry> = files.values().map(|(_, entry)| entry.clone()).collect();
        notes.extend(advise(&entries, &from, &plan.model)?);
        let size: u64 = entries.iter().map(|entry| entry.size).sum();
        Ok((files, json!({"added": added, "replaced": replaced, "left_out": left, "notes": notes, "count": entries.len(), "size": size}), names))
    }

    pub fn preview(&self, plan: &Plan) -> Answer<Value> {
        self.planned(plan).map(|(_, preview, _)| preview)
    }

    /// Puts a new set together. The sets that it is made of stay as they are.
    pub fn make(&self, plan: &Plan, room: u64) -> Answer<About> {
        let (files, preview, names) = self.planned(plan)?;
        if !plan.replace && preview["replaced"].as_array().is_some_and(|replaced| !replaced.is_empty()) {
            return Err("would_replace");
        }
        if preview["size"].as_u64().unwrap_or(0) > room {
            return Err("disk_full");
        }
        let id = self.begin()?;
        let copied = (|| {
            for (from, entry) in files.values() {
                let target = self.coming(&id)?.join("files").join(&entry.path);
                private_folder(target.parent().ok_or("bad_path")?).map_err(|_| "disk")?;
                std::fs::copy(from, &target).map_err(|_| "disk")?;
            }
            Ok(())
        })();
        if let Err(error) = copied {
            self.drop_coming(&id);
            return Err(error);
        }
        let about = self.finish(&id, &plan.name, &plan.model, "made", names)?;
        // What was copied has to be what is written down about the originals.
        let expected: BTreeMap<&String, &String> = files.values().map(|(_, entry)| (&entry.path, &entry.sha256)).collect();
        if about.files.iter().any(|file| expected.get(&file.path) != Some(&&file.sha256)) {
            self.remove(&about.id)?;
            return Err("damaged");
        }
        Ok(about)
    }
}

fn is_set(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(stem, kind)| !stem.is_empty() && (kind.eq_ignore_ascii_case("SET") || kind.eq_ignore_ascii_case("KST")))
}

/// The name of a set without its ending.
pub fn title(name: &str) -> String {
    let name = if is_set(name) { name.rsplit_once('.').map_or(name, |(stem, _)| stem) } else { name };
    let clean: String = name.chars().filter(|letter| !letter.is_control()).take(100).collect();
    if clean.trim().is_empty() { "SET".into() } else { clean.trim().into() }
}

/// Every file of a folder with its size and SHA-256.
fn measure(folder: &Path) -> Answer<Vec<Entry>> {
    let (mut files, mut folders) = (vec![], vec![folder.to_path_buf()]);
    let mut buffer = vec![0u8; 1 << 20];
    while let Some(next) = folders.pop() {
        for entry in std::fs::read_dir(&next).map_err(|_| "disk")?.flatten() {
            let (path, kind) = (entry.path(), entry.file_type().map_err(|_| "disk")?);
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file() {
                let (mut file, mut hash, mut size) = (std::fs::File::open(&path).map_err(|_| "disk")?, Sha256::new(), 0);
                loop {
                    let count = file.read(&mut buffer).map_err(|_| "disk")?;
                    if count == 0 {
                        break;
                    }
                    hash.update(&buffer[..count]);
                    size += count as u64;
                }
                let path = path.strip_prefix(folder).map_err(|_| "disk")?.to_str().ok_or("bad_path")?.replace('\\', "/");
                files.push(Entry { path, size, sha256: hex(&hash.finalize()) });
            }
            if files.len() > MOST_FILES {
                return Err("too_many");
            }
        }
    }
    files.sort_by_key(|file| file.path.to_uppercase());
    // The instrument does not tell big letters from small ones.
    if files.windows(2).any(|pair| pair[0].path.to_uppercase() == pair[1].path.to_uppercase()) {
        return Err("twice");
    }
    Ok(files)
}

/// What the manuals of the target model say about data of another one.
fn advise(files: &[Entry], from: &str, target: &str) -> Answer<Vec<Value>> {
    let known = known_model(target)?;
    let (family, source) = (target.split('-').next().unwrap_or(""), from.split('-').next().unwrap_or(""));
    let above = |folder: &str, name: &str, most: u32| -> Vec<String> {
        files
            .iter()
            .filter(|file| {
                let (of, stem, _) = parts(&file.path);
                of == folder && bank(&stem).is_some_and(|(bank, number)| bank == name && number > most)
            })
            .map(|file| file.path.clone())
            .collect()
    };
    let has = |folder: &str| files.iter().any(|file| parts(&file.path).0.split('/').next() == Some(folder));
    let mut notes = vec![];
    let mut tell = |code: &str, files: Vec<String>| notes.push(json!({"code": code, "files": files}));
    if has("PCM") {
        tell("samples_replace", vec![]);
    }
    if files.iter().any(|file| factory(&file.path)) {
        tell("factory_inside", vec![]);
    }
    if files.iter().any(|file| file.size > u32::MAX as u64) {
        tell("too_large_for_stick", vec![]);
    }
    if source.is_empty() {
        tell("source_unknown", vec![]);
    } else if source != family {
        match family {
            "pa4x" => {
                tell("other_model_pa4x", vec![]);
                for (folder, name, most, code) in [("STYLE", "FAVORITE", 10, "favorites_not_loaded"), ("PERFORM", "BANK", 11, "performances_not_loaded")] {
                    let left = above(folder, name, most);
                    if !left.is_empty() {
                        tell(code, left);
                    }
                }
                if has("GLOBAL") {
                    tell("global_not_loaded", vec![]);
                }
                if ["pa80", "pa60", "pa50", "microarranger", "liverpool"].contains(&source) {
                    tell("programs_apart", vec![]);
                }
            }
            "pa1000" | "pa700" if ["pa4x", "pa1000", "pa700", "pa3x"].contains(&source) => {
                tell("other_model_pa1000", vec![]);
                let (favorites, performances) = (above("STYLE", "FAVORITE", 0), above("PERFORM", "BANK", 9));
                if !favorites.is_empty() {
                    tell("favorites_to_user", favorites);
                }
                if !performances.is_empty() {
                    tell("performances_not_loaded", performances);
                }
                if has("GLOBAL") {
                    tell("global_not_loaded", vec![]);
                }
            }
            "pa5x" => tell("needs_kst", vec![]),
            _ => tell("not_documented", vec![]),
        }
    }
    if !known.manual && source == family {
        tell("structure_not_checked", vec![]);
    }
    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Room(PathBuf, Korg);

    impl Room {
        fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("geeknet-korg-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            Room(folder.clone(), Korg::load(&folder.join("korg")).unwrap())
        }

        /// A set with files of a few bytes: nothing of KORG's is needed to test what is done with folders.
        fn set(&self, name: &str, model: &str, files: &[(&str, &str)]) -> About {
            let id = self.1.begin().unwrap();
            for (path, text) in files {
                let file = self.0.join("one");
                std::fs::write(&file, text).unwrap();
                self.1.put(&id, path, &file).unwrap();
            }
            self.1.finish(&id, name, model, "came", vec![]).unwrap()
        }

        fn packed(&self, files: &[(&str, &[u8])]) -> PathBuf {
            let path = self.0.join("x.zip");
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
            for (name, data) in files {
                zip.start_file(*name, SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
                zip.write_all(data).unwrap();
            }
            zip.finish().unwrap();
            path
        }
    }

    impl Drop for Room {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_backup_comes_back_as_it_was() {
        let room = Room::new("whole");
        let about = room.set("My Set", "pa4x", &[("STYLE/USER01.STY", "one"), ("SOUND/USER01.PCG", "two"), ("STYLE/.DS_Store", "x")]);
        assert_eq!(about.files.len(), 2);
        assert!(room.1.verify(&about.id).unwrap().is_empty());
        let (zip, name) = room.1.zip(&about.id).unwrap();
        assert_eq!(name, "My Set.SET.zip");
        let again = room.1.unzip(&zip, "x", "pa4x", 1 << 30).unwrap();
        assert_eq!((again.len(), &again[0].name, &again[0].files), (1, &"My Set".to_string(), &about.files));
        // One changed byte is noticed.
        std::fs::write(room.1.place(&about.id).unwrap().join("files/STYLE/USER01.STY"), "onE").unwrap();
        assert_eq!(room.1.verify(&about.id).unwrap(), ["STYLE/USER01.STY"]);
        assert_eq!(room.1.about(&about.id).unwrap().checked.unwrap().1, false);
    }

    #[test]
    fn a_zip_cannot_write_anywhere_else_or_fill_the_disk() {
        let room = Room::new("zip");
        for name in ["../x.STY", "a/../../x", "/etc/passwd", "C:\\x", "a//b", "a/./b", "x\0y", "a/CON:/b"] {
            let zip = room.packed(&[(name, b"x")]);
            let result = room.1.unzip(&zip, "x", "", 1 << 30);
            assert!(result.is_err(), "{name}: {result:?}");
        }
        let bomb = room.packed(&[("A.SET/STYLE/USER01.STY", &vec![0u8; 80 << 20])]);
        assert_eq!(room.1.unzip(&bomb, "x", "", 1 << 40).unwrap_err(), "bad_zip");
        let zip = room.packed(&[("A.SET/STYLE/USER01.STY", b"12345")]);
        assert_eq!(room.1.unzip(&zip, "x", "", 4).unwrap_err(), "disk_full");
        std::fs::write(room.0.join("y.zip"), b"PK not a zip").unwrap();
        assert_eq!(room.1.unzip(&room.0.join("y.zip"), "x", "", 1 << 30).unwrap_err(), "not_zip");
        assert!(room.1.list().is_empty());
        assert_eq!(std::fs::read_dir(room.1.folder.join("incoming")).unwrap().count(), 0);
        // Two sets on one stick, and a file beside them.
        let zip = room.packed(&[("A.SET/STYLE/USER01.STY", b"1"), ("deep/B.set/PAD/USER01.PAD", b"2"), ("readme.txt", b"3")]);
        let names: Vec<String> = room.1.unzip(&zip, "x", "pa800", 1 << 30).unwrap().into_iter().map(|about| about.name).collect();
        assert_eq!(names, ["A", "B"]);
    }

    #[test]
    fn a_new_set_from_banks_of_others() {
        let room = Room::new("make");
        let one = room.set("One", "pa4x", &[("STYLE/USER01.STY", "1a"), ("STYLE/BANK01.STY", "factory"), ("PERFORM/BANK01.PRF", "1p")]);
        let two = room.set("Two", "pa4x", &[("STYLE/USER01.STY", "2a"), ("SOUND/USER01.PCG", "2s"), ("PCM/X.PCM", "2m"), ("PAD/BANK02.PAD", "factory")]);
        let piece = |set: &About, path: &str, to: &str| Piece { set: set.id.clone(), path: path.into(), to: to.into() };
        let mut plan = Plan {
            name: "Both".into(),
            model: "pa4x".into(),
            base: Some(one.id.clone()),
            pieces: vec![piece(&two, "STYLE/USER01.STY", "STYLE/USER01.STY"), piece(&two, "SOUND/USER01.PCG", "SOUND/USER01.PCG"), piece(&two, "PAD/BANK02.PAD", "PAD/BANK02.PAD")],
            replace: false,
        };
        let preview = room.1.preview(&plan).unwrap();
        assert_eq!(preview["replaced"][0]["path"], "STYLE/USER01.STY");
        assert_eq!(preview["left_out"], json!(["STYLE/BANK01.STY", "PAD/BANK02.PAD"]));
        assert!(preview["notes"].as_array().unwrap().iter().any(|note| note["code"] == "samples_stay"));
        assert_eq!(room.1.make(&plan, 1 << 30).unwrap_err(), "would_replace");
        plan.pieces[0].to = "STYLE/USER02.STY".into(); // beside it instead
        let made = room.1.make(&plan, 1 << 30).unwrap();
        let read = |path: &str| std::fs::read_to_string(room.1.place(&made.id).unwrap().join("files").join(path)).unwrap();
        assert_eq!((read("STYLE/USER01.STY").as_str(), read("STYLE/USER02.STY").as_str(), read("PERFORM/BANK01.PRF").as_str()), ("1a", "2a", "1p"));
        assert!(!made.files.iter().any(|file| factory(&file.path)));
        assert!(room.1.verify(&one.id).unwrap().is_empty() && room.1.verify(&two.id).unwrap().is_empty());
        for to in ["PAD/USER02.STY", "STYLE/BANK02.STY", "../USER02.STY", "STYLE/USER02.PCG", "STYLE/OTHER.STY"] {
            plan.pieces[0].to = to.into();
            let result = room.1.preview(&plan);
            assert!(result.is_err() || result.unwrap()["left_out"].as_array().unwrap().len() == 3, "{to}");
        }
    }

    #[test]
    fn what_the_manuals_say_about_other_models() {
        let room = Room::new("check");
        let old = room.set("Old", "pa800", &[("STYLE/FAVORITE11.STY", "1"), ("STYLE/FAVORITE02.STY", "1"), ("PERFORM/BANK12.PRF", "1"), ("GLOBAL/SETUP.GBL", "1")]);
        let codes = |target: &str| -> Vec<String> { room.1.check(&old.id, target).unwrap().iter().map(|note| note["code"].as_str().unwrap().to_string()).collect() };
        assert_eq!(codes("pa4x-oriental"), ["other_model_pa4x", "favorites_not_loaded", "performances_not_loaded", "global_not_loaded"]);
        assert_eq!(codes("pa5x"), ["needs_kst"]);
        assert_eq!(codes("pa800"), Vec::<String>::new());
        assert_eq!(codes("pa300"), ["not_documented"]);
        assert!(room.1.check(&old.id, "pa9999").is_err());
        assert!(room.1.about("../../etc").is_err() && room.1.remove("..").is_err());
    }
}
