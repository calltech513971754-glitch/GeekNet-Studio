//! Copies of the projects on another computer, such as a QNAP. Once a day, when nobody works, every project that changed goes
//! there as the same encrypted file that a person can also make by hand. A copy counts after it was read back from there,
//! and only then the oldest ones of the same project are removed. All of it is off until an administrator turns it on.

use crate::disk::{hex, now, private_folder, read_or_aside, write_json};
use crate::pack;
use crate::share::{Door, PART, Place, offers};
use crate::studio::{Alive, Answer, Packed, Shared, file_name, lock, pack_file, projects, safe_id, unpack};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Weak};
use std::time::Duration;

/// A little less than a day, so that it does not become later from day to day.
const DAY: u64 = 20 * 3600;
/// So long nobody did anything, and nothing was played or made.
const QUIET: Duration = Duration::from_secs(600);
/// After something went wrong.
const AGAIN: u64 = 3600;
pub const MOST_KEPT: usize = 30;
/// The other computer is never filled to the last byte.
const LEFT: u64 = 64 << 20;

#[derive(Clone, Serialize, Deserialize)]
pub struct Plan {
    pub on: bool,
    pub place: Place,
    pub password: String, // opens the copies, here and with any other program that knows such files
    pub keep: usize,      // of every project
}

/// What went wrong, and the song, when it is about no other.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Fault {
    code: String,
    song: Option<String>,
}

impl From<&str> for Fault {
    fn from(code: &str) -> Self {
        Fault { code: code.into(), song: None }
    }
}

/// The last copy of a project.
#[derive(Clone, Serialize, Deserialize)]
struct Done {
    file: String,
    time: u64,
    size: u64,
    of: String, // the SHA-256 of the project as it was then
    lost: usize, // so many of its recordings were not on the disk any more
}

/// What is known without asking the other computer.
#[derive(Default, Serialize, Deserialize)]
struct Book {
    place: Option<Place>,
    projects: BTreeMap<String, Done>,
    checked: u64, // everything was there the last time
    fault: Option<Fault>,
    tried: u64,
}

pub struct Copies {
    folder: PathBuf,
    plan: Option<Plan>,
    book: Book,
    asked: bool,             // somebody does not want to wait for the evening
    at_work: Option<Value>,  // which project, what is done with it, and how much of that
    turn: Arc<()>,           // the copying that goes on ends when this is another one
    wake: Option<Sender<()>>,
}

/// The name of a copy: the song, when that was by the clock on the wall, and the number of the project. One that lacks a
/// recording says so, for whoever has to choose among them.
#[derive(Debug, PartialEq)]
struct Name {
    song: String,
    day: String,
    time: String,
    id: String,
    lacks: bool,
}

const LACKS: &str = " incomplete";

impl Name {
    fn new(song: &str, time: u64, id: &str, lacks: bool) -> Self {
        let [year, month, day, hour, minute, second] = clock(time);
        Name { song: file_name(song), day: format!("{year:04}-{month:02}-{day:02}"), time: format!("{hour:02}.{minute:02}.{second:02}"), id: id.into(), lacks }
    }

    fn file(&self) -> String {
        format!("{} {} {} {}{}.zip", self.song, self.day, self.time, self.id, if self.lacks { LACKS } else { "" })
    }

    /// None: something else that lies there, which is no business of the studio.
    fn read(file: &str) -> Option<Self> {
        let name = file.strip_suffix(".zip")?;
        let (name, lacks) = name.strip_suffix(LACKS).map_or((name, false), |name| (name, true));
        let mut parts = name.rsplitn(4, ' ');
        let (id, time, day, song) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        let shaped = |text: &str, shape: &str| text.len() == shape.len() && text.chars().zip(shape.chars()).all(|(letter, like)| if like == '0' { letter.is_ascii_digit() } else { letter == like });
        (shaped(day, "0000-00-00") && shaped(time, "00.00.00") && id.len() == 12 && id.chars().all(|letter| letter.is_ascii_hexdigit())).then(|| Name { song: song.into(), day: day.into(), time: time.into(), id: id.into(), lacks })
    }
}

/// The time as the clock on the wall of the studio shows it, for names that people read.
pub fn clock(time: u64) -> [i64; 6] {
    #[cfg(unix)]
    {
        // SAFETY: both point to values of this function, and a tm of zeroes is a valid one.
        let mut here: libc::tm = unsafe { std::mem::zeroed() };
        if !unsafe { libc::localtime_r(&(time as libc::time_t), &mut here) }.is_null() {
            return [here.tm_year as i64 + 1900, here.tm_mon as i64 + 1, here.tm_mday as i64, here.tm_hour as i64, here.tm_min as i64, here.tm_sec as i64];
        }
    }
    calendar(time)
}

/// The same without a time zone.
fn calendar(time: u64) -> [i64; 6] {
    let (days, seconds) = ((time / 86400) as i64 + 719468, (time % 86400) as i64);
    let (era, of_era) = (days / 146097, days % 146097);
    let years = (of_era - of_era / 1460 + of_era / 36524 - of_era / 146096) / 365;
    let of_year = of_era - (365 * years + years / 4 - years / 100);
    let shifted = (5 * of_year + 2) / 153;
    let (day, month) = (of_year - (153 * shifted + 2) / 5 + 1, if shifted < 10 { shifted + 3 } else { shifted - 9 });
    [years + era * 400 + (month <= 2) as i64, month, day, seconds / 3600, seconds / 60 % 60, seconds % 60]
}

/// Which files there are too many of, beside the one that was just made: the oldest of this project, and what was left of
/// one that broke off. The new one stays whatever its time says, for a clock can have been wrong. When this disk has lost
/// a recording, the copies from before are the only ones that still have it, so then only those without it are too many.
fn surplus(files: &[(String, u64)], id: &str, made: &str, keep: usize) -> Vec<String> {
    let lacks = Name::read(made).is_some_and(|name| name.lacks);
    let mut whole: Vec<(Name, &String)> = files.iter().filter(|(file, _)| file != made).filter_map(|(file, _)| Some((Name::read(file)?, file))).filter(|(name, _)| name.id == id && (name.lacks || !lacks)).collect();
    whole.sort_by(|(one, _), (other, _)| (&other.day, &other.time).cmp(&(&one.day, &one.time)));
    let broken = files.iter().map(|(file, _)| file).filter(|file| file.strip_suffix(PART).and_then(Name::read).is_some_and(|name| name.id == id));
    whole.into_iter().skip(keep.max(1) - 1).map(|(_, file)| file).chain(broken).cloned().collect()
}

/// How long to wait, in seconds: until it is quiet, and until a project is copied again.
fn patience() -> (Duration, u64) {
    // For tests, which cannot wait until the evening.
    let short = std::env::var("GEEKNET_TEST_CARD").ok().and_then(|_| std::env::var("GEEKNET_QUIET").ok()?.parse::<u64>().ok());
    short.map_or((QUIET, DAY), |quiet| (Duration::from_secs(quiet.max(1)), 0))
}

impl Copies {
    pub fn load(data: &Path) -> std::io::Result<Self> {
        let folder = data.join("backup");
        private_folder(&folder)?;
        let plan = read_or_aside(&folder.join("settings.json"));
        let book = read_or_aside(&folder.join("done.json")).unwrap_or_default();
        Ok(Copies { folder, plan, book, asked: false, at_work: None, turn: Arc::new(()), wake: None })
    }

    #[cfg(any(target_os = "macos", windows))]
    pub fn works(&self) -> bool {
        self.at_work.is_some()
    }

    fn door(&self) -> Answer<(Plan, Door)> {
        let plan = self.plan.clone().filter(|plan| plan.on).ok_or("not_found")?;
        let door = Door { place: plan.place.clone(), keys: self.folder.clone() };
        Ok((plan, door))
    }

    fn write(&self) -> Answer<()> {
        write_json(&self.folder.join("done.json"), &self.book).map_err(|_| "disk")
    }

    /// Ends what goes on, and lets the thread look again at what there is to do.
    fn again(&mut self) {
        self.turn = Arc::new(());
        if let Some(wake) = &self.wake {
            let _ = wake.send(());
        }
    }

    /// What everybody may know: whether it is on, and whether something is wrong. A project that was removed here stays in
    /// the book, for its copies stay there.
    pub fn brief(&self) -> Value {
        let lost = self.book.projects.iter().any(|(id, done)| done.lost > 0 && self.folder.with_file_name("projects").join(id).exists());
        json!({"on": self.plan.as_ref().is_some_and(|plan| plan.on), "fault": self.book.fault, "checked": self.book.checked, "lost": lost})
    }
}

/// What stands in the book for a project as it lies on the disk.
fn state_of(folder: &Path) -> Option<String> {
    Some(hex(&Sha256::digest(std::fs::read(folder.join("project.json")).ok()?)))
}

/// For the page: the settings, and how each project stands. Nobody is ever told how to sign in to the other computer. The
/// password of the copies is for administrators, who need it when this computer is gone.
pub fn look(studio: &Shared, administrator: bool) -> Value {
    let list = projects(studio);
    let (folder, known) = {
        let studio = lock(studio);
        (studio.projects_folder(), studio.copies.book.projects.clone())
    };
    let rows: Vec<Value> = list
        .iter()
        .filter_map(|project| {
            let id = project["id"].as_str()?;
            let done = known.get(id);
            let damaged = !project["damaged"].is_null(); // it stays as it was copied last
            let waits = !damaged && done.is_none_or(|done| state_of(&folder.join(id)).is_some_and(|now| now != done.of));
            Some(json!({"id": id, "name": project["name"], "damaged": damaged, "copied": done.map(|done| done.time), "size": done.map(|done| done.size), "lost": done.map_or(0, |done| done.lost), "waits": waits}))
        })
        .collect();
    let studio = lock(studio);
    let copies = &studio.copies;
    let plan = copies.plan.as_ref().map(|plan| {
        let mut shown = json!({"on": plan.on, "place": plan.place, "keep": plan.keep});
        if administrator {
            shown["password"] = json!(plan.password);
        }
        shown
    });
    json!({"offers": offers(), "windows": cfg!(windows), "plan": plan, "at_work": copies.at_work, "asked": copies.asked, "fault": copies.book.fault, "tried": copies.book.tried, "checked": copies.book.checked, "projects": rows})
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wanted {
    pub place: Place,
    /// None: the same as before.
    #[serde(default)]
    pub secret: Option<String>,
    pub password: String,
    pub keep: usize,
}

/// Tries whether everything works, and only then keeps the settings and turns the copies on.
pub fn save(studio: &Shared, wanted: Wanted) -> Answer<Value> {
    let Wanted { place, secret, password, keep } = wanted;
    place.check()?;
    if !offers().contains(&if matches!(place, Place::Share { .. }) { "share" } else { "folder" }) || !(1..=MOST_KEPT).contains(&keep) {
        return Err("bad_request");
    }
    if !pack::strong(&password) {
        return Err("short_pack_password");
    }
    let (folder, known) = {
        let studio = lock(studio);
        (studio.copies.folder.clone(), studio.copies.plan.as_ref().map(|plan| plan.place.clone()))
    };
    // The password that is known is for one computer and one user. Nobody can have it sent anywhere else.
    let same = |known: &Place| matches!((known, &place), (Place::Share { host, user, .. }, Place::Share { host: new_host, user: new_user, .. }) if (host, user) == (new_host, new_user));
    let secret = match secret {
        Some(secret) => secret,
        None if matches!(place, Place::Folder { .. }) => String::new(),
        None if known.as_ref().is_some_and(same) => Door::secret(&folder).ok_or("share_sign_in")?,
        None => return Err("share_sign_in"),
    };
    let trial = folder.join("try");
    let tried = Door::new(place.clone(), trial.clone(), &secret).and_then(|door| door.try_out());
    let _ = std::fs::remove_dir_all(&trial);
    let there = tried?;
    Door::new(place.clone(), folder.clone(), &secret)?;
    let mut studio = lock(studio);
    let copies = &mut studio.copies;
    // Nothing is there yet. And what was made with another password helps nobody who only knows the new one.
    if copies.book.place.as_ref() != Some(&place) || copies.plan.as_ref().is_none_or(|plan| plan.password != password) {
        copies.book = Book { place: Some(place.clone()), ..Book::default() };
    }
    let plan = Plan { on: true, place, password, keep };
    write_json(&folder.join("settings.json"), &plan).map_err(|_| "disk")?;
    // Whoever set it up wants to see that it works.
    (copies.plan, copies.book.fault, copies.asked) = (Some(plan), None, true);
    copies.write()?;
    copies.again();
    studio.changed();
    Ok(json!({"free": there.free}))
}

/// Stops it. The settings stay for another day, except how to sign in; what was copied stays where it is.
pub fn off(studio: &Shared) -> Answer<()> {
    let mut studio = lock(studio);
    let copies = &mut studio.copies;
    let Ok((plan, door)) = copies.door() else { return Ok(()) };
    door.close();
    let plan = Plan { on: false, ..plan };
    write_json(&copies.folder.join("settings.json"), &plan).map_err(|_| "disk")?;
    (copies.plan, copies.asked, copies.book.fault) = (Some(plan), false, None);
    copies.write()?;
    copies.again();
    studio.changed();
    Ok(())
}

/// Copies whatever changed now, and not only in the evening.
pub fn ask(studio: &Shared) -> Answer<()> {
    let mut studio = lock(studio);
    if studio.busy() {
        return Err("recording");
    }
    studio.copies.door()?;
    studio.copies.asked = true;
    if let Some(wake) = &studio.copies.wake {
        let _ = wake.send(());
    }
    Ok(())
}

/// The copies that are there, the newest first.
pub fn there(studio: &Shared) -> Answer<Value> {
    let (_, door) = lock(studio).copies.door()?;
    let there = door.list()?;
    let mut copies: Vec<(Name, &String, u64)> = there.files.iter().filter_map(|(file, size)| Some((Name::read(file)?, file, *size))).collect();
    copies.sort_by(|(one, ..), (other, ..)| (&other.day, &other.time, &one.song).cmp(&(&one.day, &one.time, &other.song)));
    let rows: Vec<Value> = copies.into_iter().take(1000).map(|(name, file, size)| json!({"file": file, "song": name.song, "day": name.day, "time": name.time, "project": name.id, "size": size, "lacks": name.lacks})).collect();
    Ok(json!({"copies": rows, "free": there.free}))
}

/// Brings a copy back as a project of its own, beside whatever is here. When it was made with another password than today's,
/// the answer has the file that came, which opens with that one.
pub fn restore(studio: &Shared, file: &str, alive: &Alive) -> Answer<Value> {
    let name = Name::read(file).ok_or("not_found")?;
    let ticket = pack::ticket();
    let (plan, door, target, room) = {
        let studio = lock(studio);
        let (plan, door) = studio.copies.door()?;
        (plan, door, studio.incoming().join(&ticket), studio.room())
    };
    let size = door.list()?.files.iter().find(|(other, _)| other == file).ok_or("not_found")?.1;
    if size > room / 2 {
        return Err("disk_full"); // the file, and then what is in it
    }
    let mut came = 0;
    let fetched = door.fetch(file, &target, &mut |count| {
        came += count;
        let mut studio = lock(studio);
        studio.copies.at_work = Some(json!({"name": name.song, "does": "fetch", "part": came as f64 / size.max(1) as f64}));
        if studio.busy() { Err("recording") } else if alive.strong_count() == 0 { Err("cancelled") } else { Ok(()) }
    });
    lock(studio).copies.at_work = None;
    if let Err(error) = fetched {
        let _ = std::fs::remove_file(&target);
        return Err(error);
    }
    match unpack(studio, &ticket, &plan.password, alive) {
        Err("bad_pack_password") => Ok(json!({"file": ticket})),
        done => done,
    }
}

/// Looks now and then whether there is something to copy.
pub fn run_copies(studio: &Shared) {
    let (sender, asked) = channel();
    lock(studio).copies.wake = Some(sender);
    let studio = studio.clone();
    let (quiet, day) = patience();
    std::thread::spawn(move || {
        // Whoever works here comes first. What this thread starts is like it.
        #[cfg(target_os = "linux")]
        // SAFETY: it takes numbers only, and on Linux it is about nothing but this thread.
        unsafe {
            libc::setpriority(libc::PRIO_PROCESS, 0, 10);
        }
        loop {
            // Whoever asked waits for nothing but the end of a recording.
            let pause = if lock(&studio).copies.asked { Duration::from_secs(5) } else { quiet };
            if matches!(asked.recv_timeout(pause), Err(RecvTimeoutError::Disconnected)) {
                return;
            }
            while asked.try_recv().is_ok() {}
            let round = {
                let mut studio = lock(&studio);
                let (copies, now) = (&studio.copies, now());
                // A clock that was wrong and went back must not make it wait for years.
                let past = |time: u64, wait: u64| now >= time + wait || now < time;
                let due = copies.asked || studio.quiet() >= quiet && (copies.book.fault.is_none() || past(copies.book.tried, AGAIN));
                let found = if due && !studio.busy() && !studio.packs() { copies.door().ok() } else { None };
                let alive = Arc::downgrade(&copies.turn);
                found.map(|(plan, door)| (plan, door, alive, std::mem::take(&mut studio.copies.asked)))
            };
            let Some((plan, door, alive, asked)) = round else { continue };
            let result = copy_all(&studio, &plan, &door, asked, day, &alive);
            let mut studio = lock(&studio);
            studio.copies.at_work = None;
            if alive.strong_count() == 0 || result.as_ref().is_err_and(|fault| ["recording", "packing"].contains(&&*fault.code)) {
                studio.copies.asked |= asked;
                continue; // the settings changed, or something else comes first. What is missing comes later
            }
            let (book, looked) = (&mut studio.copies.book, result != Ok(false));
            let news = book.fault != result.clone().err();
            (book.fault, book.tried) = (result.err(), now());
            let fault = book.fault.clone();
            if looked || news {
                let _ = studio.copies.write();
                studio.changed();
            }
            if let Some(fault) = fault.filter(|_| news || asked) {
                studio.note("copy_failed", json!(fault));
            }
        }
    });
}

/// One look at everything. False: there was nothing to do, and the other computer was not asked.
fn copy_all(studio: &Shared, plan: &Plan, door: &Door, asked: bool, day: u64, alive: &Weak<()>) -> Result<bool, Fault> {
    let folder = lock(studio).projects_folder();
    let book = |id: &str| lock(studio).copies.book.projects.get(id).cloned();
    let past = |time: u64, wait: u64| now() >= time + wait || now() < time;
    let songs: Vec<(String, String)> = projects(studio).iter().filter(|project| project["damaged"].is_null()).filter_map(|project| Some((project["id"].as_str()?.to_string(), project["name"].as_str()?.to_string()))).collect();
    let changed = |id: &str| book(id).is_none_or(|done| (asked || past(done.time, day)) && state_of(&folder.join(id)).is_some_and(|now| now != done.of));
    let checked = lock(studio).copies.book.checked;
    if !asked && !past(checked, DAY) && !songs.iter().any(|(id, _)| changed(id)) {
        return Ok(false);
    }
    let files: HashSet<String> = door.list()?.files.into_iter().map(|(file, _)| file).collect();
    lock(studio).copies.book.projects.retain(|_, done| files.contains(&done.file)); // somebody may have removed some
    let mut fault = None;
    for (id, song) in songs.iter().filter(|(id, _)| changed(id)) {
        match copy(studio, plan, door, (id, song), alive) {
            Ok(()) | Err("not_found") => {} // it is there, or it was removed meanwhile
            // These would end every other one the same way.
            Err(code) if code.starts_with("share_") || ["recording", "packing", "cancelled"].contains(&code) => return Err(code.into()),
            // And nothing else keeps the others from being copied.
            Err(code) => fault = fault.or(Some(Fault { code: code.into(), song: Some(song.clone()) })),
        }
    }
    match fault {
        Some(fault) => Err(fault),
        None => {
            lock(studio).copies.book.checked = now();
            Ok(true)
        }
    }
}

fn copy(studio: &Shared, plan: &Plan, door: &Door, (id, song): (&str, &str), alive: &Weak<()>) -> Answer<()> {
    let does = |does: &str, part: f64| {
        let mut studio = lock(studio);
        studio.copies.at_work = Some(json!({"project": id, "name": song, "does": does, "part": part}));
        if studio.busy() { Err("recording") } else if alive.strong_count() == 0 { Err("cancelled") } else { Ok(()) }
    };
    let (began, ticket) = (now(), pack::ticket());
    let Packed { file, state, lost, .. } = pack_file(studio, safe_id(id)?, &plan.password, &ticket, &|part| does("pack", part as f64))?;
    let result = (|| {
        let size = std::fs::metadata(&file).map_err(|_| "disk")?.len();
        let there = door.list()?;
        if there.free.is_some_and(|free| free < size + LEFT) {
            return Err("share_full");
        }
        // One second has one name, and once a year an hour comes twice.
        let mut names = (began..).map(|time| Name::new(song, time, id, lost > 0).file());
        let name = names.find(|name| there.files.iter().all(|(file, _)| file != name)).ok_or("share_failed")?;
        let mut moved = 0;
        // First it goes there, and then it is read again.
        door.send(&file, &name, &mut |count| {
            moved += count;
            let part = moved as f64 / size.max(1) as f64;
            if part <= 1.0 { does("send", part) } else { does("check", part - 1.0) }
        })?;
        {
            let mut studio = lock(studio);
            studio.copies.book.projects.insert(id.into(), Done { file: name.clone(), time: began, size, of: hex(&Sha256::digest(&state)), lost });
            studio.copies.write()?;
            studio.changed();
        }
        surplus(&door.list()?.files, id, &name, plan.keep).iter().try_for_each(|file| match door.clear(file) {
            Err("share_open") => Ok(()), // somebody reads it there; after the next copy it is found again
            result => result,
        })
    })();
    let _ = std::fs::remove_file(&file);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_is_known_by_its_name() {
        for lacks in [false, true] {
            let name = Name::new("ליל אהבה: \"חי\" (2)", now(), "0123456789ab", lacks);
            assert_eq!(name.song, "ליל אהבה חי (2)");
            assert!(name.file().ends_with(if lacks { " 0123456789ab incomplete.zip" } else { " 0123456789ab.zip" }));
            assert_eq!(Name::read(&name.file()), Some(name));
        }
        let shown = Name::read("My song 7 2026-12-24 22.30.05 0123456789ab.zip").unwrap();
        assert_eq!((&*shown.song, &*shown.day, &*shown.time, &*shown.id), ("My song 7", "2026-12-24", "22.30.05", "0123456789ab"));
        for other in ["holiday.zip", "2026-12-24 22.30.05 0123456789ab.zip", "a 2026-12-24 22.30 0123456789ab.zip", "a 2026-12-24 22.30.05 0123456789ab.zip.part", "a 2026-12-24 22.30.05 0123456789ax.zip", "a 2026-12-24 22.30.05 0123.zip", "a 2026-12-2x 22.30.05 0123456789ab.zip"] {
            assert_eq!(Name::read(other), None, "{other}");
        }
    }

    #[test]
    fn only_the_oldest_copies_of_the_same_project_go() {
        let names = [
            "a 2026-12-24 22.30.05 000000000001.zip",
            "a 2026-12-22 22.30.05 000000000001.zip",
            "renamed 2026-12-23 09.00.00 000000000001.zip",
            "a 2026-12-21 22.30.05 000000000001.zip.part",
            "a 2026-12-01 22.30.05 000000000002.zip",
            "a 2026-12-01 22.30.05 000000000002.zip.part",
            "a 2020-01-01 00.00.00 000000000001.txt",
            "family.zip",
        ];
        let files: Vec<(String, u64)> = names.iter().map(|name| (name.to_string(), 1)).collect();
        assert_eq!(surplus(&files, "000000000001", names[0], 2), [names[1], names[3]]);
        assert_eq!(surplus(&files, "000000000001", names[0], 0), [names[2], names[1], names[3]]);
        assert_eq!(surplus(&files, "000000000001", names[1], 1), [names[0], names[2], names[3]]); // made after the clock was put right
        assert_eq!(surplus(&files, "000000000003", "", 1), [""; 0]);
        // Without a recording that the ones from before still have.
        let names = ["a 2026-12-24 22.30.05 000000000001 incomplete.zip", "a 2026-12-23 22.30.05 000000000001 incomplete.zip", "a 2026-12-22 22.30.05 000000000001.zip", "a 2026-12-21 22.30.05 000000000001.zip"];
        let files = names.map(|name| (name.to_string(), 1));
        assert_eq!(surplus(&files, "000000000001", names[0], 1), [names[1]]);
        assert_eq!(surplus(&files, "000000000001", names[0], 2), [""; 0]);
        // And when nothing is missing any more, they are all alike.
        assert_eq!(surplus(&files, "000000000001", names[2], 2), [names[1], names[3]]);
    }

    #[test]
    fn the_calendar_is_right() {
        for (time, shown) in [(0, [1970, 1, 1, 0, 0, 0]), (951_827_696, [2000, 2, 29, 12, 34, 56]), (1_782_863_999, [2026, 6, 30, 23, 59, 59]), (4_107_542_400, [2100, 3, 1, 0, 0, 0])] {
            assert_eq!(calendar(time), shown);
        }
        // No place on the earth is further away from it than that.
        let (here, there) = (clock(1_782_864_000), calendar(1_782_864_000));
        assert!((here[2] - there[2]).abs() <= 30 && here[0] == there[0] && here[5] == there[5], "{here:?}");
    }
}
