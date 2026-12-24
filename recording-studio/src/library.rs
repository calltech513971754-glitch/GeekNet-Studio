//! The studio's own collection: samples, loops, backing tracks, MIDI and KORG files that people brought, with what
//! they know about them. A file stays as it came. Nothing is fetched from the network, and nothing is sent to it.

use crate::disk::{hex, now, private_folder, random, read_or_aside, write_json};
use crate::files;
use crate::wav::{self, Marks};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

type Answer<T> = Result<T, &'static str>;

const MOST: usize = 20_000;
const SOUNDS: [&str; 8] = ["wav", "aif", "aiff", "flac", "mp3", "m4a", "ogg", "aac"];
/// What KORG's manuals say that lies in a set. Their inside is not read.
const KORGS: [&str; 17] = ["sty", "pad", "pcg", "pcm", "kmp", "ksf", "prf", "sbd", "sbl", "jbx", "qtp", "mpr", "voc", "gbl", "bkp", "mxp", "kst"];

const KINDS: [&str; 9] = ["sample", "loop", "backing", "drums", "sound", "pad", "style", "keyboard_set", "midi"];
const CATEGORIES: [&str; 9] = ["", "palestinian", "lebanese", "dabke", "egyptian", "khaliji", "turkish", "oriental", "western"];
const MAQAMS: [&str; 13] = ["", "rast", "bayati", "sikah", "huzam", "saba", "hijaz", "hijazkar", "nahawand", "kurd", "nikriz", "ajam", "jiharkah"];
const LICENSES: [&str; 4] = ["", "own", "free", "bought"];

/// What people say about a file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct About {
    pub name: String,
    pub kind: String,
    pub category: String,
    pub tempo: Option<f64>,
    pub maqam: String,
    pub model: String, // of a KORG, or nothing
    pub license: String,
    pub source: String,
    pub note: String,
}

impl About {
    fn valid(&self) -> Answer<()> {
        let fine = |text: &str, limit: usize| text.chars().count() <= limit && !text.chars().any(|letter| letter.is_control() && letter != '\n');
        if self.name.trim().is_empty() || !fine(&self.name, 100) || !fine(&self.source, 300) || !fine(&self.note, 1000) {
            return Err("bad_text");
        }
        let known = KINDS.contains(&self.kind.as_str()) && CATEGORIES.contains(&self.category.as_str()) && MAQAMS.contains(&self.maqam.as_str()) && LICENSES.contains(&self.license.as_str());
        let model = self.model.is_empty() || crate::korg::MODELS.iter().any(|model| model.id == self.model);
        if known && model && self.tempo.is_none_or(|tempo| (20.0..=400.0).contains(&tempo)) { Ok(()) } else { Err("bad_request") }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub kind: String, // the ending of the file
    pub file: String, // the name that it came with
    pub size: u64,
    pub sha256: String,
    pub added: u64,
    pub seconds: Option<f64>,
    pub rate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marks: Option<Marks>, // what the file itself says about its pitch and its round
    pub about: About,
}

pub struct Library {
    folder: PathBuf,
    items: Vec<Item>,
}

/// "Dabke 110 BPM" says its own tempo.
fn tempo_in(name: &str) -> Option<f64> {
    let name = name.to_lowercase();
    let before = name[..name.find("bpm")?].trim_end_matches([' ', '_', '-']);
    let number = before.len() - before.bytes().rev().take_while(|byte| byte.is_ascii_digit() || *byte == b'.').count();
    before[number..].trim_start_matches('.').parse().ok().filter(|tempo| (20.0..=400.0).contains(tempo))
}

impl Library {
    pub fn load(folder: &Path) -> std::io::Result<Self> {
        for part in ["", "files", "removed"] {
            private_folder(&folder.join(part))?;
        }
        Ok(Library { folder: folder.to_path_buf(), items: read_or_aside(&folder.join("list.json")).unwrap_or_default() })
    }

    pub fn list(&self) -> Value {
        json!({"items": self.items, "kinds": KINDS, "categories": CATEGORIES, "maqams": MAQAMS, "licenses": LICENSES})
    }

    fn save(&self) -> Answer<()> {
        write_json(&self.folder.join("list.json"), &self.items).map_err(|_| "disk")
    }

    fn place(&self, item: &Item) -> PathBuf {
        self.folder.join("files").join(format!("{}.{}", item.id, item.kind))
    }

    fn find(&self, id: &str) -> Answer<&Item> {
        self.items.iter().find(|item| item.id == id).ok_or("not_found")
    }

    /// Where a file is, and what it was called.
    pub fn file(&self, id: &str) -> Answer<(PathBuf, Item)> {
        let item = self.find(id)?;
        Ok((self.place(item), item.clone()))
    }

    /// Looks at a file that was received. What its name and its inside say about it is filled in.
    pub fn look(received: &Path, name: &str) -> Answer<Item> {
        let (stem, ending) = name.rsplit_once('.').unwrap_or((name, ""));
        let ending = ending.to_lowercase();
        let (sound, midi) = (SOUNDS.contains(&ending.as_str()), ["mid", "midi"].contains(&ending.as_str()));
        if !sound && !midi && !KORGS.contains(&ending.as_str()) {
            return Err("bad_ending");
        }
        let open = || File::open(received).map_err(|_| "disk");
        let (mut file, mut hash, mut size, mut buffer) = (open()?, Sha256::new(), 0u64, vec![0; 1 << 20]);
        loop {
            let count = file.read(&mut buffer).map_err(|_| "disk")?;
            if count == 0 {
                break;
            }
            if size == 0 && midi && !buffer.starts_with(b"MThd") {
                return Err("not_midi");
            }
            hash.update(&buffer[..count]);
            size += count as u64;
        }
        let sha256 = hex(&hash.finalize());
        if size == 0 {
            return Err("bad_sound");
        }
        let (seconds, rate) = if sound { files::measure(open()?, &ending)? } else { (None, None) };
        let kind = match ending.as_str() {
            "mid" | "midi" => "midi",
            "sty" => "style",
            "pad" => "pad",
            "prf" | "kst" | "sbd" | "sbl" => "keyboard_set",
            "pcm" | "kmp" | "ksf" => "sample",
            _ if !sound => "sound",
            _ => match seconds {
                Some(seconds) if seconds < 3.0 => "sample",
                Some(seconds) if seconds > 60.0 => "backing",
                _ => "loop",
            },
        };
        let clean: String = stem.chars().map(|letter| if letter.is_control() || letter == '_' { ' ' } else { letter }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ").chars().take(100).collect();
        let about = About { name: if clean.is_empty() { ending.to_uppercase() } else { clean }, kind: kind.into(), tempo: tempo_in(stem), ..About::default() };
        let file = name.chars().filter(|letter| !letter.is_control() && !"/\\".contains(*letter)).take(200).collect();
        let marks = if ending == "wav" { wav::marks(received).ok().filter(|marks| *marks != Marks::default()) } else { None };
        Ok(Item { id: random(6), kind: ending, file, size, sha256, added: now(), seconds, rate, marks, about })
    }

    /// Keeps a file that was looked at.
    pub fn add(&mut self, received: &Path, item: Item) -> Answer<Item> {
        if self.items.len() >= MOST {
            return Err("too_many");
        }
        if self.items.iter().any(|known| known.sha256 == item.sha256) {
            return Err("already_there");
        }
        let place = self.place(&item);
        std::fs::rename(received, &place).or_else(|_| std::fs::copy(received, &place).map(|_| ())).map_err(|_| "disk")?;
        self.items.push(item.clone());
        if let Err(error) = self.save() {
            self.items.pop();
            let _ = std::fs::remove_file(place);
            return Err(error);
        }
        Ok(item)
    }

    pub fn edit(&mut self, id: &str, about: About) -> Answer<()> {
        about.valid()?;
        let item = self.items.iter_mut().find(|item| item.id == id).ok_or("not_found")?;
        let before = std::mem::replace(&mut item.about, about);
        self.save().inspect_err(|_| {
            if let Some(item) = self.items.iter_mut().find(|item| item.id == id) {
                item.about = before;
            }
        })
    }

    /// Moved aside, not deleted. Gives back what it was called.
    pub fn remove(&mut self, id: &str) -> Answer<String> {
        let (item, index) = (self.find(id)?.clone(), self.items.iter().position(|item| item.id == id).ok_or("not_found")?);
        self.items.remove(index);
        if let Err(error) = self.save() {
            self.items.insert(index, item);
            return Err(error);
        }
        let _ = std::fs::rename(self.place(&item), self.folder.join("removed").join(format!("{}-{}.{}", item.id, now(), item.kind)));
        Ok(item.about.name)
    }

    /// What was made of a sound here, with what is known about the sound that it was made of. speed: how much faster it is.
    pub fn made(received: &Path, from: &Item, name: &str, speed: f64) -> Answer<Item> {
        let mut item = Library::look(received, "x.wav")?;
        let kind = if ["sample", "loop", "backing"].contains(&from.about.kind.as_str()) { item.about.kind } else { from.about.kind.clone() };
        let tempo = from.about.tempo.map(|tempo| (tempo * speed * 100.0).round() / 100.0).filter(|tempo| (20.0..=400.0).contains(tempo));
        item.about = About { name: name.trim().into(), kind, tempo, ..from.about.clone() };
        item.about.valid()?;
        item.file = item.about.name.chars().map(|letter| if "/\\:*?\"<>|".contains(letter) || letter.is_control() { ' ' } else { letter }).chain(".wav".chars()).collect();
        Ok(item)
    }

    /// The name, with a number when another sound has it already.
    pub fn free_name(&self, name: &str) -> String {
        let taken = |name: &str| self.items.iter().any(|item| item.about.name == name);
        std::iter::once(name.to_string()).chain((2..).map(|number| format!("{name} {number}"))).find(|name| !taken(name)).unwrap_or_default()
    }

    /// Whether it can become a track of a song.
    pub fn is_sound(item: &Item) -> bool {
        SOUNDS.contains(&item.kind.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wav::Writer;

    fn sound(folder: &Path, seconds: usize, level: f32) -> PathBuf {
        let path = folder.join(random(4));
        let mut writer = Writer::create(&path, 1, 48000).unwrap();
        writer.write(&vec![level; 48000 * seconds]).unwrap();
        writer.finish().unwrap();
        path
    }

    #[test]
    fn a_name_tells_the_tempo() {
        assert_eq!(["דבקה 112.5bpm", "x-90 BPM", "v.110bpm", "5000 bpm", "bpm"].map(tempo_in), [Some(112.5), Some(90.0), Some(110.0), None, None]);
    }

    #[test]
    fn files_are_kept_with_what_is_known_about_them() {
        let folder = std::env::temp_dir().join(format!("library-{}", random(4)));
        let mut library = Library::load(&folder).unwrap();
        let add = |library: &mut Library, path: &Path, name: &str| library.add(path, Library::look(path, name)?);
        let short = add(&mut library, &sound(&folder, 1, 0.5), "Darbuka_Dum.WAV").unwrap();
        assert_eq!((short.about.name.as_str(), short.about.kind.as_str(), short.seconds, short.rate), ("Darbuka Dum", "sample", Some(1.0), Some(48000)));
        assert_eq!(["Darbuka Dum", "Darbuka"].map(|name| library.free_name(name)), ["Darbuka Dum 2", "Darbuka"]);
        let long = add(&mut library, &sound(&folder, 5, 0.2), "דבקה 112 bpm.wav").unwrap();
        assert_eq!((long.about.kind.as_str(), long.about.tempo), ("loop", Some(112.0)));
        assert_eq!(add(&mut library, &sound(&folder, 5, 0.2), "again.wav"), Err("already_there"));
        assert_eq!(add(&mut library, &sound(&folder, 1, 0.1), "program.exe"), Err("bad_ending"));
        let text = folder.join("x");
        std::fs::write(&text, "not a sound").unwrap();
        assert_eq!(add(&mut library, &text, "x.wav"), Err("bad_sound"));
        assert_eq!(add(&mut library, &text, "x.mid"), Err("not_midi"));
        assert_eq!(add(&mut library, &text, "USER01.STY").unwrap().about.kind, "style");

        let about = About { name: "דום".into(), kind: "drums".into(), category: "dabke".into(), tempo: Some(110.0), maqam: "bayati".into(), model: "pa4x".into(), license: "own".into(), ..About::default() };
        library.edit(&short.id, about.clone()).unwrap();
        for wrong in [About { name: " ".into(), ..about.clone() }, About { kind: "x".into(), ..about.clone() }, About { tempo: Some(5000.0), ..about.clone() }, About { model: "../x".into(), ..about.clone() }] {
            assert!(library.edit(&short.id, wrong).is_err());
        }
        assert_eq!(library.remove(&long.id).unwrap(), "דבקה 112 bpm");
        assert!(library.file(&long.id).is_err() && library.file("../../etc/passwd").is_err());

        let again = Library::load(&folder).unwrap();
        assert_eq!(again.items, library.items);
        assert_eq!((again.items.len(), &again.find(&short.id).unwrap().about), (2, &about));
        assert!(again.file(&short.id).unwrap().0.exists());

        // The version before reads what a newer one wrote, and a list that nobody can read does not stop the studio.
        let list = folder.join("list.json");
        std::fs::write(&list, std::fs::read_to_string(&list).unwrap().replace("\"maqam\"", "\"newer\": 1, \"maqam\"")).unwrap();
        assert_eq!(Library::load(&folder).unwrap().items, library.items);
        std::fs::write(&list, "[{").unwrap();
        assert!(Library::load(&folder).unwrap().items.is_empty());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
