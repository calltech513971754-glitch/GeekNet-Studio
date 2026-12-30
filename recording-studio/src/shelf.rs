//! The plug-ins that are installed on this computer: where they are, how they describe themselves, and whether they
//! work. Every file is tried by a process of its own, so that one that falls takes nothing with it. What was found is
//! kept, and only a file that is new or changed is tried again.

use crate::plug::{About, Fitted, Kind, Tried};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Instead of the usual folders: those that this names, for the tests.
const ONLY: &str = "GEEKNET_PLUG_FOLDERS";
/// So long may one plug-in take, and so long a file to open.
const PATIENCE: Duration = Duration::from_secs(30);
/// After so many that hang, the others of the same file are not tried any more.
const HANGS: usize = 3;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub about: About,
    pub found: Option<Tried>, // None: it does not work here
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String, // in the words of the system
}

/// A file with plug-ins, as it was when it was tried.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Module {
    pub kind: Kind,
    pub path: PathBuf,
    size: u64,
    time: u64,
    pub error: Option<String>, // it cannot be opened at all
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shelf {
    pub version: String, // of the studio that tried them. A newer one may do better
    pub modules: Vec<Module>,
}

impl Module {
    fn failed(&self) -> bool {
        self.error.is_some() || self.items.iter().any(|item| item.error.is_some())
    }
}

impl Shelf {
    /// The first one that works, in the order of the folders.
    pub fn find(&self, kind: Kind, code: &str) -> Option<(&Module, &Item)> {
        self.modules.iter().filter(|module| module.kind == kind).find_map(|module| module.items.iter().find(|item| item.about.code == code && item.error.is_none()).map(|item| (module, item)))
    }

    /// A plug-in of a project as the engine is told. One that is not installed here has no path.
    pub fn fitted(&self, plug: &crate::model::Plug, state: Option<PathBuf>, serial: u64) -> Fitted {
        let path = self.find(plug.kind, &plug.code).map(|(module, _)| module.path.clone()).unwrap_or_default();
        Fitted { id: plug.id, kind: plug.kind, path, code: plug.code.clone(), wet: plug.heard(), state, serial, out: false }
    }

    pub fn working(&self) -> usize {
        self.modules.iter().flat_map(|module| &module.items).filter(|item| item.error.is_none()).count()
    }

    /// For the pages.
    pub fn list(&self) -> Value {
        let mut items = vec![];
        for (module, item) in self.modules.iter().flat_map(|module| module.items.iter().map(move |item| (module, item))) {
            let About { code, name, maker, version, does } = &item.about;
            if item.error.is_none() && self.find(module.kind, code).is_some_and(|(_, first)| !std::ptr::eq(first, item)) {
                continue; // the same one lies in a folder that comes first
            }
            let tried = item.found.unwrap_or_default();
            items.push(json!({"kind": module.kind, "code": code, "name": name, "maker": maker, "version": version, "does": does, "mono": tried.mono, "delay": tried.delay, "keeps": tried.keeps, "file": module.path, "error": item.error, "why": item.why}));
        }
        let files: Vec<Value> = self.modules.iter().filter(|module| module.error.is_some()).map(|module| json!({"kind": module.kind, "file": module.path, "error": module.error, "why": module.why})).collect();
        json!({"plugs": items, "files": files, "folders": folders().iter().map(|(kind, path)| json!({"kind": kind, "path": path})).collect::<Vec<_>>()})
    }
}

/// Where plug-ins are installed, first what belongs to the person. The kinds say so in their own rules. Audio Units are
/// found by macOS itself, which has some in a place of its own.
pub fn folders() -> Vec<(Kind, PathBuf)> {
    let split = |name: &str| std::env::var_os(name).map(|folders| std::env::split_paths(&folders).filter(|folder| folder.is_absolute()).collect::<Vec<_>>());
    if let Some(only) = split(ONLY) {
        let kinds = |folder: &PathBuf| if folder.ends_with("Components") { vec![Kind::Au] } else { vec![Kind::Clap, Kind::Vst3] };
        return only.iter().flat_map(|folder| kinds(folder).into_iter().map(|kind| (kind, folder.clone()))).collect();
    }
    let known = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|folder| folder.is_absolute());
    let home = known("HOME");
    let mut list: Vec<(Kind, PathBuf)> = split("CLAP_PATH").unwrap_or_default().into_iter().map(|folder| (Kind::Clap, folder)).collect();
    if cfg!(target_os = "macos") {
        for (kind, name) in [(Kind::Clap, "CLAP"), (Kind::Vst3, "VST3"), (Kind::Au, "Components")] {
            let folder = Path::new("Library/Audio/Plug-Ins").join(name);
            list.extend(home.iter().map(|home| (kind, home.join(&folder))));
            list.push((kind, Path::new("/").join(&folder)));
        }
    } else if cfg!(windows) {
        let (own, all) = (known("LOCALAPPDATA").map(|own| own.join(r"Programs\Common")), known("CommonProgramFiles"));
        for (kind, name) in [(Kind::Clap, "CLAP"), (Kind::Vst3, "VST3")] {
            list.extend(own.iter().chain(&all).map(|folder| (kind, folder.join(name))));
        }
    } else {
        for (kind, name) in [(Kind::Clap, "clap"), (Kind::Vst3, "vst3")] {
            list.extend(home.iter().map(|home| (kind, home.join(format!(".{name}")))));
            list.extend(["/usr/local/lib", "/usr/lib"].map(|folder| (kind, Path::new(folder).join(name))));
        }
    }
    list
}

/// The files with plug-ins in a folder and in those below it.
fn files(kind: Kind, folder: &Path, deep: usize, list: &mut Vec<PathBuf>) {
    let ending = match kind {
        Kind::Clap => "clap",
        Kind::Vst3 => "vst3",
        Kind::Au => return,
    };
    let mut entries: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
    entries.sort();
    for path in entries {
        if path.extension().is_some_and(|found| found.eq_ignore_ascii_case(ending)) {
            if !list.contains(&path) {
                list.push(path);
            }
        } else if deep > 0 && path.is_dir() {
            files(kind, &path, deep - 1, list);
        }
    }
}

/// All that is to be tried: a kind, a place, and two numbers that change when there is something else in that place.
fn everything() -> Vec<(Kind, PathBuf, u64, u64)> {
    let (folders, mut list) = (folders(), vec![]);
    for (kind, folder) in &folders {
        let mut found = vec![];
        files(*kind, folder, 4, &mut found);
        list.extend(found.into_iter().map(|path| {
            let (size, time) = stamp(&path, 6);
            (*kind, path, size, time)
        }));
    }
    // In place of a file they have the numbers that macOS knows them by, and it says which version they are.
    #[cfg(target_os = "macos")]
    if folders.iter().any(|(kind, _)| *kind == Kind::Au) {
        list.extend(crate::au::installed().into_iter().map(|(code, version)| (Kind::Au, PathBuf::from(code), version as u64, 0)));
    }
    list
}

/// The size of a file and when it was changed last, or of all files in a folder that is one plug-in.
fn stamp(path: &Path, deep: usize) -> (u64, u64) {
    let Ok(about) = std::fs::metadata(path) else { return (0, 0) };
    if about.is_dir() {
        let inside = std::fs::read_dir(path).into_iter().flatten().flatten().filter(|_| deep > 0).map(|entry| stamp(&entry.path(), deep - 1));
        return inside.fold((0, 0), |(size, time), one| (size + one.0, time.max(one.1)));
    }
    let time = about.modified().ok().and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |time| time.as_secs());
    (about.len(), time)
}

/// Goes and looks. Its owner says when it has to wait and when to end, and hears how far it is.
pub struct Scout<'a> {
    pub program: &'a Path,
    pub waits: &'a dyn Fn() -> bool, // a recording goes first
    pub ends: &'a dyn Fn() -> bool,
    pub tells: &'a dyn Fn(usize, usize, &Path),
}

/// How a try with one process ended.
enum End {
    Through,
    Refused(String, String),
    Fell(bool), // true: it hung
    Interrupted,
}

impl Scout<'_> {
    /// Everything that is installed. again: what did not work before is tried once more. None: it was to end.
    pub fn look(&self, known: &Shelf, again: bool) -> Option<Shelf> {
        let (again, list) = (again || known.version != env!("CARGO_PKG_VERSION"), everything());
        let (mut modules, all): (Vec<Module>, usize) = (vec![], list.len());
        for (number, (kind, path, size, time)) in list.into_iter().enumerate() {
            let before = known.modules.iter().find(|module| (module.kind, &module.path, module.size, module.time) == (kind, &path, size, time));
            if let Some(before) = before.filter(|before| !(again && before.failed())) {
                modules.push(before.clone());
                continue;
            }
            (self.tells)(number, all, &path);
            let (items, error, why) = self.attempt(kind, &path)?;
            modules.push(Module { kind, path, size, time, error, why, items });
        }
        Some(Shelf { version: env!("CARGO_PKG_VERSION").into(), modules })
    }

    /// One file. When one of its plug-ins takes the process with it, the ones after it are tried by another.
    fn attempt(&self, kind: Kind, path: &Path) -> Option<(Vec<Item>, Option<String>, String)> {
        let (mut items, mut hangs) = (vec![], 0);
        loop {
            while (self.waits)() {
                if (self.ends)() {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
            let before = items.len();
            let mut works = None; // the one that is tried right now
            match self.ask(kind, path, &mut items, &mut works) {
                End::Through => return Some((items, None, String::new())),
                End::Refused(error, why) => return Some((items, Some(error), why)),
                End::Interrupted if (self.ends)() => return None,
                End::Interrupted => {}
                End::Fell(hung) => {
                    let error = if hung { "plug_hangs" } else { "plug_falls" };
                    let Some(about) = works.take() else {
                        // It was not even one of them, but the file itself, or something between two of them.
                        if items.is_empty() || items.len() == before {
                            return Some((items, Some(error.into()), String::new()));
                        }
                        continue;
                    };
                    items.push(Item { about, found: None, error: Some(error.into()), why: String::new() });
                    hangs += hung as usize;
                    if hangs >= HANGS {
                        return Some((items, Some(error.into()), String::new()));
                    }
                }
            }
        }
    }

    fn ask(&self, kind: Kind, path: &Path, items: &mut Vec<Item>, works: &mut Option<About>) -> End {
        let mut command = Command::new(self.program);
        command.arg("try-plugs").arg(json!(kind).as_str().unwrap_or_default()).arg(path).arg(items.len().to_string());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // SAFETY: one call that only makes this process less important than everything else.
            unsafe {
                command.pre_exec(|| {
                    libc::nice(10);
                    Ok(())
                })
            };
        }
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, crate::win::NO_WINDOW | crate::win::LESS);
        let Ok((mut child, out)) = crate::wire::listen(&mut command) else { return End::Refused("internal".into(), String::new()) };
        let (sender, lines) = mpsc::channel();
        std::thread::spawn(move || BufReader::new(out).lines().map_while(Result::ok).filter_map(|line| serde_json::from_str::<Value>(&line).ok()).all(|line| sender.send(line).is_ok()));
        let mut since = Instant::now();
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        let end = loop {
            match lines.recv_timeout(Duration::from_millis(100)) {
                Ok(said) => {
                    since = Instant::now();
                    match said["is"].as_str() {
                        Some("trying") => *works = serde_json::from_value(said["about"].clone()).ok(),
                        Some("tried") => {
                            let found = serde_json::from_value(said["found"].clone()).unwrap_or(None);
                            items.extend(works.take().map(|about| Item { about, found, error: said["error"].as_str().map(str::to_string), why: text(&said["why"]) }));
                        }
                        Some("through") => break End::Through,
                        Some("refused") => break End::Refused(text(&said["error"]), text(&said["why"])),
                        _ => {}
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break End::Fell(false),
                Err(mpsc::RecvTimeoutError::Timeout) if since.elapsed() > PATIENCE => break End::Fell(true),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if (self.ends)() || (self.waits)() {
                break End::Interrupted;
            }
        };
        let _ = child.kill();
        let _ = child.wait();
        end
    }
}
