//! A whole project as one file, to keep somewhere else: a ZIP whose contents are encrypted with AES-256. Any
//! program that knows such files, 7-Zip for example, opens it with the same password, so the recordings do not
//! depend on this program.

use crate::disk::{hex, now, private_folder, random};
use crate::model::{Project, safe_file, safe_notes, safe_state};
use crate::studio::{Answer, load_project};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;
use zip::result::ZipError;
use zip::write::SimpleFileOptions;
use zip::{AesMode, CompressionMethod, ZipArchive, ZipWriter};

/// The key is made of the password with few rounds, as every program that opens such files does it. So a short
/// password would be guessed.
const LEAST_PASSWORD: usize = 12;
const MOST_FILES: usize = 100_000;
const LIST: &str = "contents.json";
const MOST_LIST: u64 = 64 << 20;

/// The names of the files inside can be read without the password. So those that people gave, with the name of the
/// song in them, are only in the list, and in the file they are numbers.
#[derive(Serialize, Deserialize)]
struct Kept {
    path: String,
    stored: String,
    size: u64,
    sha256: String,
}

/// Every file with its SHA-256, so that a restored project is known to be whole.
#[derive(Serialize, Deserialize)]
struct Contents {
    format: u32,
    program: String,
    made: u64,
    files: Vec<Kept>,
}

/// Called now and then with the part that is done. An error ends the work.
pub type GoOn<'a> = &'a dyn Fn(f32) -> Answer<()>;

/// Only what a project is made of, and only where the studio itself puts it.
fn belongs(path: &str) -> bool {
    let plain = |file: &str, kinds: &[&str]| {
        let kind = file.rsplit_once('.').map_or("", |(_, kind)| kind);
        !file.starts_with('.') && file.len() <= 255 && kinds.contains(&kind) && !file.chars().any(|letter| letter.is_control() || "/\\:*?\"<>|".contains(letter))
    };
    match path.split_once('/') {
        None => path == "project.json",
        Some(("audio", file)) => safe_file(file) || safe_notes(file),
        Some(("versions", file)) => plain(file, &["json"]),
        Some(("exports", file)) => plain(file, &crate::files::FORMATS),
        Some(("plugs", file)) => safe_state(file),
        Some(_) => false,
    }
}

fn files_of(folder: &Path) -> Vec<(String, u64)> {
    let mut list = vec![];
    for part in ["audio", "versions", "exports", "plugs"] {
        for entry in std::fs::read_dir(folder.join(part)).into_iter().flatten().flatten() {
            let (Ok(name), Ok(about)) = (entry.file_name().into_string(), entry.metadata()) else { continue };
            let path = format!("{part}/{name}");
            if about.is_file() && belongs(&path) {
                list.push((path, about.len()));
            }
        }
    }
    list.sort();
    list
}

pub fn size(folder: &Path) -> u64 {
    files_of(folder).iter().map(|(_, size)| size).sum()
}

/// Copies and counts at once.
fn copy(from: &mut impl Read, to: &mut impl Write, went: &mut dyn FnMut(u64) -> Answer<()>) -> Answer<(u64, String)> {
    let (mut buffer, mut hash, mut size) = (vec![0; 1 << 20], Sha256::new(), 0);
    loop {
        let count = match from.read(&mut buffer) {
            Ok(0) => return Ok((size, hex(&hash.finalize()))),
            Ok(count) => count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Err("damaged"),
        };
        hash.update(&buffer[..count]);
        to.write_all(&buffer[..count]).map_err(|_| "disk")?;
        size += count as u64;
        went(count as u64)?;
    }
}

pub fn strong(password: &str) -> bool {
    password.chars().count() >= LEAST_PASSWORD && password.len() <= 200
}

/// Makes the file and then opens it again from the disk: what was never opened is no backup. The answer is how many
/// recordings of the project are not on the disk any more, and so are not in the file either.
pub fn make(folder: &Path, project: &Project, password: &str, target: &Path, go_on: GoOn) -> Answer<usize> {
    if !strong(password) {
        return Err("short_pack_password");
    }
    let files = files_of(folder);
    let there: BTreeSet<&str> = files.iter().filter_map(|(path, _)| path.strip_prefix("audio/")).collect();
    let lost = project.tracks.iter().flat_map(|track| &track.takes).map(|take| &*take.file).collect::<BTreeSet<_>>().difference(&there).count();
    let whole = files.iter().map(|(_, size)| size).sum::<u64>().max(1);
    let result = (|| {
        let mut zip = ZipWriter::new(BufWriter::with_capacity(1 << 20, File::create_new(target).map_err(|_| "disk")?));
        let options = |size: u64, method| SimpleFileOptions::default().compression_method(method).large_file(size > u32::MAX as u64 / 2).with_aes_encryption(AesMode::Aes256, password);
        let mut contents = Contents { format: 1, program: format!("GeekNet Recording Studio {}", crate::server::VERSION), made: now(), files: vec![] };
        let mut done = 0;
        // The project as it is now. Whatever it speaks of is in the list already, because recordings only get more.
        let text = serde_json::to_vec_pretty(project).map_err(|_| "damaged")?;
        zip.start_file("project.json", options(text.len() as u64, CompressionMethod::Deflated)).map_err(|_| "disk")?;
        let (size, sha256) = copy(&mut text.as_slice(), &mut zip, &mut |_| Ok(()))?;
        contents.files.push(Kept { path: "project.json".into(), stored: "project.json".into(), size, sha256 });
        for (number, (path, size)) in files.into_iter().enumerate() {
            let stored = match path.split_once('/') {
                Some((part @ ("versions" | "exports"), file)) => format!("{part}/{}.{}", number + 1, file.rsplit_once('.').map_or("", |(_, kind)| kind)),
                _ => path.clone(),
            };
            // Sound hardly becomes smaller.
            zip.start_file(stored.as_str(), options(size, CompressionMethod::Stored)).map_err(|_| "disk")?;
            let mut file = File::open(folder.join(&path)).map_err(|_| "file_missing")?;
            let (size, sha256) = copy(&mut file, &mut zip, &mut |count| {
                done += count;
                go_on(done as f32 / whole as f32 * 0.5)
            })?;
            contents.files.push(Kept { path, stored, size, sha256 });
        }
        let text = serde_json::to_vec_pretty(&contents).map_err(|_| "damaged")?;
        zip.start_file(LIST, options(text.len() as u64, CompressionMethod::Deflated)).map_err(|_| "disk")?;
        zip.write_all(&text).map_err(|_| "disk")?;
        zip.finish().map_err(|_| "disk")?.into_inner().map_err(|_| "disk")?.sync_all().map_err(|_| "disk")?;
        open(target, password, None, u64::MAX, &|part| go_on(0.5 + part * 0.5))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(target);
    }
    result.map(|()| lost)
}

/// Opens such a file: into a new folder, or only to see that it is whole. Nothing in it is believed.
pub fn open(archive: &Path, password: &str, target: Option<&Path>, room: u64, go_on: GoOn) -> Answer<()> {
    let result = unpack(archive, password, target, room, go_on);
    if let (Err(_), Some(target)) = (&result, target) {
        let _ = std::fs::remove_dir_all(target);
    }
    result
}

fn unpack(archive: &Path, password: &str, target: Option<&Path>, room: u64, go_on: GoOn) -> Answer<()> {
    let fault = |error: ZipError| if matches!(error, ZipError::InvalidPassword) { "bad_pack_password" } else { "damaged" };
    let mut zip = ZipArchive::new(BufReader::with_capacity(1 << 20, File::open(archive).map_err(|_| "disk")?)).map_err(|_| "not_pack")?;
    if zip.len() > MOST_FILES {
        return Err("not_pack");
    }
    let list = zip.index_for_name(LIST).ok_or("not_pack")?;
    let mut text = vec![];
    zip.by_index_decrypt(list, password.as_bytes()).map_err(fault)?.take(MOST_LIST).read_to_end(&mut text).map_err(|_| "damaged")?;
    let contents: Contents = serde_json::from_slice(&text).map_err(|_| "damaged")?;
    let paths: BTreeSet<&str> = contents.files.iter().map(|file| file.path.as_str()).collect();
    if contents.format != 1 || paths.len() > MOST_FILES || paths.len() != contents.files.len() || !paths.contains("project.json") || !paths.iter().all(|path| belongs(path)) {
        return Err("damaged");
    }
    let whole = contents.files.iter().fold(0u64, |sum, file| sum.saturating_add(file.size));
    if whole > room {
        return Err("disk_full");
    }
    if let Some(target) = target {
        for part in ["", "audio", "exports", "versions", "plugs"] {
            private_folder(&target.join(part)).map_err(|_| "disk")?;
        }
    }
    let mut done = 0;
    for file in &contents.files {
        let index = zip.index_for_name(&file.stored).ok_or("damaged")?;
        let entry = zip.by_index_decrypt(index, password.as_bytes()).map_err(fault)?;
        let mut out = target.map(|target| File::create_new(target.join(&file.path))).transpose().map_err(|_| "disk")?;
        let mut nowhere = std::io::sink();
        let mut to: &mut dyn Write = out.as_mut().map_or(&mut nowhere, |file| file as &mut dyn Write);
        // One byte more than it should hold is enough to know that it is not the same file.
        let (size, sha256) = copy(&mut entry.take(file.size.saturating_add(1)), &mut to, &mut |count| {
            done += count;
            go_on(done as f32 / whole.max(1) as f32)
        })?;
        if (size, &sha256) != (file.size, &file.sha256) {
            return Err("damaged");
        }
        out.map_or(Ok(()), |file| file.sync_all()).map_err(|_| "disk")?;
    }
    let Some(target) = target else { return Ok(()) };
    let project = load_project(target).map_err(|_| "damaged")?;
    let whole = project.tracks.iter().flat_map(|track| &track.takes).all(|take| paths.contains(format!("audio/{}", take.file).as_str()));
    if whole { Ok(()) } else { Err("damaged") }
}

/// A name for a file or a folder that waits among what comes in.
pub fn ticket() -> String {
    random(12)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Master, Take, Track};
    use std::path::PathBuf;

    const PASSWORD: &str = "a long password";

    /// A project with a take, a version, an export and the settings of a plug-in.
    fn project(name: &str) -> (PathBuf, Project) {
        let folder = std::env::temp_dir().join(format!("pack-{name}-{}", random(4)));
        for part in ["audio", "versions", "exports", "plugs"] {
            std::fs::create_dir_all(folder.join("song").join(part)).unwrap();
        }
        let mut track = Track::new(1, "זמר".into());
        track.takes.push(Take { id: 2, file: "take-1.wav".into(), from: 0, length: 100, at: 0, created: 0, tuned: None, played: None });
        let project = Project { format: 1, name: "שיר".into(), client: String::new(), album: String::new(), notes: String::new(), stage: "idea".into(), created: 5, rate: 48000, tempo: 100.0, beats: 4, next: 2, tracks: vec![track], master: Master::default(), plugs: vec![] };
        for (path, data) in [("audio/take-1.wav", vec![7; 3 << 20]), ("versions/5-ראשון.json", b"{}".to_vec()), ("exports/שיר - 5.mp3", vec![1; 5000]), ("exports/.half.mp3", vec![1]), ("plugs/0123456789abcdef0123456789abcdef.plug", vec![9; 300])] {
            std::fs::write(folder.join("song").join(path), data).unwrap();
        }
        (folder, project)
    }

    #[test]
    fn a_project_comes_back_as_it_was() {
        let (folder, project) = project("whole");
        let (song, file, back) = (folder.join("song"), folder.join("song.zip"), folder.join("back"));
        assert_eq!(make(&song, &project, "short", &file, &|_| Ok(())), Err("short_pack_password"));
        assert_eq!(make(&song, &project, PASSWORD, &file, &|_| Ok(())), Ok(0));
        assert_eq!(open(&file, "another password", Some(&back), u64::MAX, &|_| Ok(())), Err("bad_pack_password"));
        assert_eq!(open(&file, PASSWORD, Some(&back), 1000, &|_| Ok(())), Err("disk_full"));
        assert_eq!(open(&file, PASSWORD, Some(&back), u64::MAX, &|_| Err("cancelled")), Err("cancelled"));
        assert!(!back.exists());
        open(&file, PASSWORD, Some(&back), u64::MAX, &|_| Ok(())).unwrap();
        assert_eq!(load_project(&back).unwrap(), project);
        assert_eq!(files_of(&back), files_of(&song));
        assert_eq!(std::fs::read(back.join("audio/take-1.wav")).unwrap(), std::fs::read(song.join("audio/take-1.wav")).unwrap());
        assert!(!back.join("exports/.half.mp3").exists());
        // Nothing of it can be read without the password: not the sound, and no name that a person gave.
        let data = std::fs::read(&file).unwrap();
        assert!(!data.windows(64).any(|part| part == [7; 64]));
        assert!(["שיר", "זמר", "ראשון"].iter().all(|word| !data.windows(word.len()).any(|part| part == word.as_bytes())));
        // What the disk has lost is not in it, and it says so.
        std::fs::remove_file(song.join("audio/take-1.wav")).unwrap();
        std::fs::remove_file(&file).unwrap();
        assert_eq!(make(&song, &project, PASSWORD, &file, &|_| Ok(())), Ok(1));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_damaged_or_foreign_file_is_refused() {
        let (folder, project) = project("damaged");
        let (song, file, back) = (folder.join("song"), folder.join("song.zip"), folder.join("back"));
        make(&song, &project, PASSWORD, &file, &|_| Ok(())).unwrap();
        let mut data = std::fs::read(&file).unwrap();
        let middle = data.len() / 2;
        data[middle] ^= 1;
        std::fs::write(&file, data).unwrap();
        assert_eq!(open(&file, PASSWORD, Some(&back), u64::MAX, &|_| Ok(())), Err("damaged"));
        assert!(!back.exists());
        std::fs::write(&file, b"something else").unwrap();
        assert_eq!(open(&file, PASSWORD, Some(&back), u64::MAX, &|_| Ok(())), Err("not_pack"));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_file_cannot_write_anywhere_else() {
        for path in ["../x", "audio/../x.wav", "/etc/passwd", "audio/a/b.wav", "settings.json", "exports/.x.wav", "exports/x.sh", "versions/..\\x.json", "audio/x.mp3", "exports\\x.wav", "recording.json", "plugs/x.plug", "plugs/0123456789abcdef0123456789abcdef.so"] {
            assert!(!belongs(path), "{path}");
        }
        assert!(["project.json", "audio/take-1.wav", "versions/5-שם.json", "exports/שיר - 5.flac", "plugs/0123456789abcdef0123456789abcdef.plug"].iter().all(|path| belongs(path)));
        // And one that lists such a path is refused, whoever made it.
        let folder = std::env::temp_dir().join(format!("pack-outside-{}", random(4)));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("x.zip");
        let mut zip = ZipWriter::new(File::create(&file).unwrap());
        let list = serde_json::json!({"format": 1, "program": "", "made": 0, "files": [{"path": "project.json", "stored": "project.json", "size": 1, "sha256": ""}, {"path": "../out", "stored": "../out", "size": 1, "sha256": ""}]});
        for (path, data) in [("project.json", b"x".to_vec()), ("../out", b"x".to_vec()), (LIST, serde_json::to_vec(&list).unwrap())] {
            zip.start_file(path, SimpleFileOptions::default()).unwrap();
            zip.write_all(&data).unwrap();
        }
        zip.finish().unwrap();
        assert_eq!(open(&file, PASSWORD, Some(&folder.join("back")), u64::MAX, &|_| Ok(())), Err("damaged"));
        assert!(!folder.join("out").exists() && !folder.join("back").exists());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
