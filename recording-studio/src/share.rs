//! A folder on another computer of the network, for copies of the projects: on a QNAP, or on whatever else shares one the
//! way Windows does. Ubuntu's `smbclient` speaks with it, in a process of its own and with no more rights than the studio.
//! On a Mac and on Windows a person opens the folder as any other, in the Finder or in the Explorer, and the studio writes
//! into it with that person's rights.

use crate::disk::{self, private_folder, write};
use crate::studio::Answer;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const TOOL: &str = "/usr/bin/smbclient";
/// What was sent and not compared yet ends with this.
pub const PART: &str = ".part";
/// The disks of a QNAP sleep, and need a while to wake up.
const PATIENCE: u32 = 60;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Place {
    Share {
        host: String, // a name or an address, and after a colon the port, when it is another one than always
        share: String,
        #[serde(default)]
        folder: String, // inside the share, with a slash between one and the next
        user: String,
    },
    Folder {
        path: String,
    },
}

/// The words of a command for smbclient stand between quotes, but it would still take a ";" for the end of the command, and
/// what follows a "!" for a command to this computer. So a name is only made of what never means anything there.
fn plain(name: &str) -> bool {
    !name.is_empty() && name.len() <= 200 && name.trim() == name && !name.starts_with('.') && name.chars().all(|letter| letter.is_alphanumeric() || " -_.()".contains(letter))
}

fn line(text: &str) -> bool {
    text.len() <= 200 && text.trim_start() == text && !text.chars().any(char::is_control)
}

/// Which kinds of places this computer can reach.
pub fn offers() -> Vec<&'static str> {
    let mut offers = vec![];
    if cfg!(unix) && Path::new(TOOL).exists() {
        offers.push("share");
    }
    // The service on Linux may write nowhere but into its own folder.
    if cfg!(not(target_os = "linux")) || std::env::var_os("GEEKNET_TEST_CARD").is_some() {
        offers.push("folder");
    }
    offers
}

impl Place {
    /// Whether it can be a place at all. The answer says which of the fields is wrong.
    pub fn check(&self) -> Answer<()> {
        match self {
            Place::Share { host, share, folder, user } => {
                let (name, port) = host.split_once(':').unwrap_or((host, "445"));
                let known = !name.is_empty() && name.len() <= 253 && name.starts_with(|letter: char| letter.is_ascii_alphanumeric()) && name.chars().all(|letter| letter.is_ascii_alphanumeric() || "-.".contains(letter));
                if !known || port.parse::<u16>().is_err() {
                    return Err("share_address");
                }
                if !plain(share.strip_suffix('$').unwrap_or(share)) {
                    return Err("share_name");
                }
                if !(folder.is_empty() || folder.split('/').count() <= 8 && folder.split('/').all(plain)) {
                    return Err("share_folder");
                }
                if user.is_empty() || !line(user) || user.contains('%') { Err("share_sign_in") } else { Ok(()) }
            }
            Place::Folder { path } => {
                if Path::new(path).is_absolute() && path.len() <= 1000 { Ok(()) } else { Err(if cfg!(windows) { "share_path_windows" } else { "share_path" }) }
            }
        }
    }
}

/// What the other computer has, and how much room there is, when it says so.
#[derive(Debug, Default, PartialEq)]
pub struct There {
    pub files: Vec<(String, u64)>,
    pub free: Option<u64>,
}

/// One line for each file: the name, seven places for its kind, its size and its time. What has a name that smbclient
/// might not take for one is left alone.
fn listed(said: &str) -> There {
    let file = |line: &str| {
        let line = line.strip_prefix("  ")?;
        let line = line.get(..line.len().checked_sub(26)?)?; // two spaces, and the time as in "Thu Dec 24 20:15:57 2026"
        let digits = line.len() - line.trim_end_matches(|letter: char| letter.is_ascii_digit()).len();
        let size = line[line.len() - digits..].parse().ok()?;
        let line = line.get(..line.len().checked_sub(digits.max(8) + 1)?)?;
        let (name, kind) = (line.get(..line.len().checked_sub(7)?)?, line.get(line.len() - 7..)?);
        let name = name.trim_end();
        (!kind.contains('D') && plain(name)).then(|| (name.to_string(), size))
    };
    let free = said.lines().rev().find_map(|line| {
        let (size, left) = line.split_once("blocks of size")?.1.split_once(". ")?;
        Some(size.trim().parse::<u64>().ok()? * left.strip_suffix("blocks available")?.trim().parse::<u64>().ok()?)
    });
    There { files: said.lines().filter_map(file).collect(), free }
}

/// What went wrong there, in one of the few ways that a person can do something about.
fn fault(said: &str) -> &'static str {
    if said.contains("rotocol negotiation") {
        return "share_old"; // it knows nothing newer than SMB 1, which has no protection worth the name
    }
    let Some((_, code)) = said.split_once("NT_STATUS_") else { return "share_failed" };
    let code = code.split(|letter: char| !(letter.is_ascii_alphanumeric() || letter == '_')).next().unwrap_or("");
    let is = |starts: &[&str]| starts.iter().any(|start| code.starts_with(start));
    match () {
        _ if is(&["LOGON", "ACCOUNT", "PASSWORD", "WRONG_PASSWORD", "NO_SUCH_USER", "INVALID_LOGON", "INVALID_WORKSTATION"]) => "share_sign_in",
        _ if is(&["BAD_NETWORK_NAME"]) => "share_name",
        _ if is(&["ACCESS_DENIED", "NETWORK_ACCESS_DENIED", "MEDIA_WRITE_PROTECTED", "CANNOT_DELETE"]) => "share_rights",
        _ if is(&["SHARING_VIOLATION", "FILE_LOCK_CONFLICT", "DELETE_PENDING"]) => "share_open",
        _ if is(&["DISK_FULL", "DISK_QUOTA", "QUOTA"]) => "share_full",
        _ if is(&["OBJECT_NAME_NOT_FOUND", "OBJECT_PATH_NOT_FOUND", "NO_SUCH_FILE", "NOT_A_DIRECTORY"]) => "share_missing",
        _ if is(&["CONNECTION", "HOST_", "NETWORK_", "IO_TIMEOUT", "NOT_FOUND", "BAD_NETWORK_PATH", "UNSUCCESSFUL", "INVALID_NETWORK_RESPONSE", "PORT_UNREACHABLE", "LOCAL_DISCONNECT", "REMOTE_DISCONNECT", "VIRTUAL_CIRCUIT"]) => "share_address",
        _ => "share_failed",
    }
}

/// A Mac would read what it has just written to another computer out of its own memory, and nobody would know what is there.
fn past_memory(file: File) -> File {
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: it takes numbers only, and the file is open.
        unsafe { libc::fcntl(file.as_raw_fd(), libc::F_NOCACHE, 1) };
    }
    file
}

/// Opens a file of the other computer to read what is really there.
#[cfg(not(windows))]
fn there(path: &Path) -> std::io::Result<impl Read> {
    File::open(path).map(past_memory)
}

/// Windows would read out of its own memory as well. When it is told not to, it reads whole pages only, and only to where
/// a page of the memory begins.
#[cfg(windows)]
fn there(path: &Path) -> std::io::Result<impl Read> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_NO_BUFFERING;
    let file = std::fs::OpenOptions::new().read(true).custom_flags(FILE_FLAG_NO_BUFFERING).open(path)?;
    let (left, memory) = (file.metadata()?.len(), vec![0; Pages::MOST + Pages::ONE]);
    Ok(Pages { file, left, first: memory.as_ptr().align_offset(Pages::ONE), memory, given: 0, filled: 0 })
}

#[cfg(windows)]
struct Pages {
    file: File,
    left: u64, // what the file still has, of the size that it had in the beginning
    memory: Vec<u8>,
    first: usize, // where a page begins in it
    given: usize,
    filled: usize,
}

#[cfg(windows)]
impl Pages {
    const ONE: usize = 4096;
    const MOST: usize = 1 << 20;
}

#[cfg(windows)]
impl Read for Pages {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        if self.given == self.filled && self.left > 0 {
            let count = self.file.read(&mut self.memory[self.first..self.first + Self::MOST])?;
            if count == 0 {
                return Err(ErrorKind::UnexpectedEof.into());
            }
            self.left = self.left.saturating_sub(count as u64);
            (self.given, self.filled) = (0, count);
        }
        let count = into.len().min(self.filled - self.given);
        into[..count].copy_from_slice(&self.memory[self.first + self.given..][..count]);
        self.given += count;
        Ok(count)
    }
}

/// Called with the number of bytes that went by since the last time. An error ends the work.
type Moved<'a> = &'a mut dyn FnMut(u64) -> Answer<()>;

/// Moves everything from one to the other. `faults`: what it means when the one cannot be read, and the other not written.
fn flow(from: &mut dyn Read, to: &mut dyn Write, faults: [&'static str; 2], moved: Moved) -> Answer<()> {
    let mut buffer = vec![0; 1 << 18];
    loop {
        let count = match from.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(count) => count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return Err(faults[0]),
        };
        to.write_all(&buffer[..count]).map_err(|error| if error.kind() == ErrorKind::StorageFull && faults[1] == "share_failed" { "share_full" } else { faults[1] })?;
        moved(count as u64)?;
    }
}

/// What a talk with the other computer is about, besides words.
enum Load<'a> {
    Nothing,
    Goes(&'a mut dyn Read),
    Comes(&'a mut dyn Write),
}

/// The way to a place. `keys` is the studio's own folder with what smbclient needs to sign in there.
#[derive(Clone)]
pub struct Door {
    pub place: Place,
    pub keys: PathBuf,
}

impl Door {
    /// Writes down how to sign in. Only the studio can read it, and no page is ever told.
    pub fn new(place: Place, keys: PathBuf, secret: &str) -> Answer<Self> {
        place.check()?;
        if let Place::Share { user, .. } = &place {
            if !line(secret) {
                return Err("share_sign_in");
            }
            let own = |name: &str| format!("{name} = {}\n", keys.display());
            // What it notes down for itself stays in this folder as well.
            let folders: String = ["lock directory", "state directory", "cache directory", "private dir", "pid directory"].map(own).concat();
            private_folder(&keys).map_err(|_| "disk")?;
            write(&keys.join("client.conf"), format!("[global]\nclient min protocol = SMB2_02\nclient signing = required\n{folders}").as_bytes()).map_err(|_| "disk")?;
            write(&keys.join("auth"), format!("username = {user}\npassword = {secret}\n").as_bytes()).map_err(|_| "disk")?;
        }
        Ok(Door { place, keys })
    }

    /// How to sign in, as it was written down.
    pub fn secret(keys: &Path) -> Option<String> {
        let auth = std::fs::read_to_string(keys.join("auth")).ok()?;
        auth.lines().find_map(|line| line.strip_prefix("password = ")).map(String::from)
    }

    /// Forgets how to sign in.
    pub fn close(&self) {
        let _ = std::fs::remove_file(self.keys.join("auth"));
    }

    fn talk(&self, inside: bool, words: &str, load: Load, moved: Moved) -> Answer<String> {
        let Place::Share { host, share, folder, .. } = &self.place else { return Err("share_failed") };
        let (host, port) = host.split_once(':').unwrap_or((host, "445"));
        let mut command = Command::new(TOOL);
        command.arg(format!("//{host}/{share}")).args(["-p", port, "-t", &PATIENCE.to_string(), "-c", words]);
        command.arg("-s").arg(self.keys.join("client.conf")).arg("-A").arg(self.keys.join("auth"));
        if inside && !folder.is_empty() {
            command.arg(format!("--directory={}", folder.replace('/', "\\")));
        }
        let goes = matches!(load, Load::Goes(_));
        let child = command.env_clear().env("LC_ALL", "C.UTF-8").stdin(if goes { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
        let mut child = child.map_err(|_| "share_tool")?;
        let (input, output, errors) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let (child, beats, over, hangs) = (Arc::new(Mutex::new(child)), Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let end = |child: &Mutex<Child>| drop(child.lock().unwrap_or_else(|broken| broken.into_inner()).kill());
        // It gives up by itself when nobody answers. Should it ever hang, nothing must wait for it for good.
        let guard = {
            let (child, beats, over, hangs) = (child.clone(), beats.clone(), over.clone(), hangs.clone());
            std::thread::spawn(move || {
                let (mut last, mut still) = (0, 0);
                while !over.load(Relaxed) {
                    std::thread::sleep(Duration::from_millis(100));
                    let now = beats.load(Relaxed);
                    (still, last) = (if now == last { still + 1 } else { 0 }, now);
                    if still > 3 * PATIENCE * 10 {
                        hangs.store(true, Relaxed);
                        return end(&child);
                    }
                }
            })
        };
        let mut moved = |count| {
            beats.fetch_add(1, Relaxed);
            moved(count)
        };
        let mut said = String::new();
        let result = match (load, input, output) {
            (Load::Goes(from), Some(mut input), Some(mut output)) => {
                let result = flow(from, &mut input, ["disk", "share_address"], &mut moved);
                drop(input);
                if matches!(result, Ok(()) | Err("share_address")) {
                    let _ = output.read_to_string(&mut said);
                }
                result
            }
            (Load::Comes(to), _, Some(mut output)) => flow(&mut output, to, ["share_address", "disk"], &mut moved),
            (_, _, Some(mut output)) => {
                let mut bytes = vec![];
                let result = output.by_ref().take(64 << 20).read_to_end(&mut bytes).map(drop).map_err(|_| "share_failed");
                said = String::from_utf8_lossy(&bytes).into_owned();
                result
            }
            _ => Err("share_failed"),
        };
        if !matches!(result, Ok(()) | Err("share_address")) {
            end(&child); // somebody wants to record, or this computer's disk is at fault
        }
        if let Some(errors) = errors {
            let mut bytes = vec![];
            let _ = errors.take(1 << 20).read_to_end(&mut bytes);
            said.push_str(&String::from_utf8_lossy(&bytes));
        }
        let status = loop {
            // Not held while it waits, or the guard could not end it.
            match child.lock().unwrap_or_else(|broken| broken.into_inner()).try_wait() {
                Ok(None) => std::thread::sleep(Duration::from_millis(5)),
                Ok(Some(status)) => break Some(status),
                Err(_) => break None,
            }
        };
        over.store(true, Relaxed);
        let _ = guard.join();
        match result {
            _ if hangs.load(Relaxed) => Err("share_address"),
            Ok(()) if status.is_some_and(|status| status.success()) => Ok(said),
            Ok(()) | Err("share_address") => Err(fault(&said)),
            Err(error) => Err(error),
        }
    }

    fn say(&self, inside: bool, words: &str) -> Answer<String> {
        self.talk(inside, words, Load::Nothing, &mut |_| Ok(()))
    }

    /// Words whose failure is only in what is said, and not in how it ends.
    fn order(&self, inside: bool, words: &str) -> Answer<()> {
        let said = self.say(inside, words)?;
        if said.contains("NT_STATUS_") { Err(fault(&said)) } else { Ok(()) }
    }

    /// The file of that name there. Whoever asks has made the name, or read it from the list.
    fn path(&self, name: &str) -> Answer<PathBuf> {
        match &self.place {
            Place::Folder { path } if Path::new(name).file_name() == Some(name.as_ref()) => Ok(Path::new(path).join(name)),
            _ => Err("not_found"),
        }
    }

    /// Makes the folder, when it is not there yet.
    fn prepare(&self) -> Answer<()> {
        match &self.place {
            Place::Share { folder, .. } if folder.is_empty() => Ok(()),
            Place::Share { folder, .. } => self.order(false, &format!("recurse; mkdir \"{folder}\"")),
            // Only the last one: when an external disk is not there, nothing is written where it would be.
            Place::Folder { path } => match std::fs::create_dir(path) {
                Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(()),
                Err(error) if error.kind() == ErrorKind::PermissionDenied => Err("share_rights"),
                Err(_) => Err("share_missing"),
                Ok(()) => Ok(()),
            },
        }
    }

    pub fn list(&self) -> Answer<There> {
        match &self.place {
            Place::Share { .. } => Ok(listed(&self.say(true, "ls")?)),
            Place::Folder { path } => {
                let entries = std::fs::read_dir(path).map_err(|_| "share_missing")?;
                let files = entries.flatten().filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.metadata().ok().filter(|about| about.is_file())?.len()))).collect();
                Ok(There { files, free: None })
            }
        }
    }

    /// Reads a file from there.
    fn take(&self, name: &str, to: &mut dyn Write, moved: Moved) -> Answer<()> {
        match &self.place {
            Place::Share { .. } if plain(name) => self.talk(true, &format!("get \"{name}\" -"), Load::Comes(to), moved).map(drop),
            _ => flow(&mut there(&self.path(name)?).map_err(|_| "share_missing")?, to, ["share_failed", "disk"], moved),
        }
    }

    fn give(&self, name: &str, from: &mut dyn Read, moved: Moved) -> Answer<()> {
        match &self.place {
            Place::Share { .. } if plain(name) => self.talk(true, &format!("put - \"{name}\""), Load::Goes(from), moved).map(drop),
            _ => {
                let mut to = past_memory(File::create(self.path(name)?).map_err(|error| if error.kind() == ErrorKind::PermissionDenied { "share_rights" } else { "share_missing" })?);
                flow(from, &mut to, ["disk", "share_failed"], moved)?;
                match to.sync_all() {
                    // A Mac cannot ask this of the disk of another computer. What is read back there tells.
                    #[cfg(unix)]
                    Err(error) if [libc::ENOTSUP, libc::EINVAL, libc::ENOTTY].map(Some).contains(&error.raw_os_error()) => Ok(()),
                    synced => synced.map_err(|_| "share_failed"),
                }
            }
        }
    }

    /// Removes a copy that is not needed any more. A QNAP can keep whatever is removed over the network, for as long as half
    /// a year, and old copies would fill it up. So the file is emptied first, and from then on its name is not that of a copy.
    pub fn clear(&self, name: &str) -> Answer<()> {
        let part = format!("{}{PART}", name.strip_suffix(PART).unwrap_or(name));
        if part != name {
            self.rename(name, &part)?;
        }
        let _ = self.give(&part, &mut std::io::empty(), &mut |_| Ok(())); // one that is not empty still has to go
        self.remove(&part)
    }

    fn remove(&self, name: &str) -> Answer<()> {
        match &self.place {
            Place::Share { .. } if plain(name) => self.order(true, &format!("del \"{name}\"")),
            _ => std::fs::remove_file(self.path(name)?).map_err(|_| "share_rights"),
        }
    }

    fn rename(&self, from: &str, to: &str) -> Answer<()> {
        match &self.place {
            Place::Share { .. } if plain(from) && plain(to) => self.order(true, &format!("rename \"{from}\" \"{to}\"")),
            _ => disk::rename(&self.path(from)?, &self.path(to)?).map_err(|_| "share_rights"),
        }
    }

    /// Sends a file, and reads it back from there. Only one that is the same as here gets its name.
    pub fn send(&self, file: &Path, name: &str, moved: Moved) -> Answer<()> {
        let part = format!("{name}{PART}");
        let (mut here, mut there) = (Sha256::new(), Sha256::new());
        let mut file = Hashed(File::open(file).map_err(|_| "disk")?, &mut here);
        let mut result = self.give(&part, &mut file, &mut *moved).and_then(|_| self.take(&part, &mut there, moved));
        if result.is_ok() && here.finalize() != there.finalize() {
            result = Err("share_differs");
        }
        // Nothing keeps the room of others for nothing. When nobody answers there, it goes before the next copy.
        if matches!(result, Err(error) if error != "share_address") {
            let _ = self.clear(&part);
        }
        result?;
        again(|| self.rename(&part, name))
    }

    /// Brings a file from there.
    pub fn fetch(&self, name: &str, target: &Path, moved: Moved) -> Answer<()> {
        let mut to = File::create_new(target).map_err(|_| "disk")?;
        self.take(name, &mut to, moved)
    }

    /// Whether everything works that a copy needs, with a file of a few bytes.
    pub fn try_out(&self) -> Answer<There> {
        self.prepare()?;
        let (name, words) = (format!("geeknet {}.txt", crate::disk::random(4)), b"GeekNet Recording Studio");
        self.give(&name, &mut &words[..], &mut |_| Ok(()))?;
        let mut back = vec![];
        self.take(&name, &mut back, &mut |_| Ok(()))?;
        again(|| self.remove(&name))?;
        if back != words {
            return Err("share_differs");
        }
        self.list()
    }
}

/// A virus scanner there may have a new file open for a moment.
fn again(work: impl Fn() -> Answer<()>) -> Answer<()> {
    for _ in 0..5 {
        match work() {
            Err("share_open") => std::thread::sleep(Duration::from_secs(1)),
            result => return result,
        }
    }
    work()
}

/// Reads a file, and knows afterwards what was in it.
struct Hashed<'a>(File, &'a mut Sha256);

impl Read for Hashed<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let count = self.0.read(buffer)?;
        self.1.update(&buffer[..count]);
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn share(host: &str, share: &str, folder: &str, user: &str) -> Answer<()> {
        Place::Share { host: host.into(), share: share.into(), folder: folder.into(), user: user.into() }.check()
    }

    #[test]
    fn nothing_that_smbclient_would_obey_is_a_name() {
        assert_eq!(share("192.168.1.50", "Backup", "", "studio"), Ok(()));
        assert_eq!(share("nas-1.local:1445", "גיבוי (2)", "GeekNet/אולפן א", "OFFICE\\studio"), Ok(()));
        assert_eq!(share("nas", "Hidden$", "a/b/c", "x"), Ok(()));
        for host in ["", "-A", "nas/Backup", "nas:", "nas:99999", "nas:4 -c", "nas;x", "a b", "."] {
            assert_eq!(share(host, "Backup", "", "studio"), Err("share_address"), "{host}");
        }
        for name in ["", "a/b", "a\\b", "x\" ; ls", "a;b", "!reboot", "a!b", "..", ".hidden", " a", "a ", "a\nb", "a%b", "a*", "a?", "a|b", "$", "`a`"] {
            assert_eq!(share("nas", name, "", "studio"), Err("share_name"), "{name}");
            assert!(name.is_empty() || name.contains('/') || share("nas", "Backup", name, "studio") == Err("share_folder"), "{name}");
            assert!(!plain(name), "{name}");
        }
        for folder in ["/", "a/", "/a", "a//b", "a/../b", "1/2/3/4/5/6/7/8/9"] {
            assert_eq!(share("nas", "Backup", folder, "studio"), Err("share_folder"), "{folder}");
        }
        for user in ["", "a%b", "a\nb", " a"] {
            assert_eq!(share("nas", "Backup", "", user), Err("share_sign_in"), "{user}");
        }
        assert_eq!(Place::Folder { path: "Backup".into() }.check(), Err(if cfg!(windows) { "share_path_windows" } else { "share_path" }));
    }

    #[test]
    fn the_list_of_smbclient_is_read() {
        let said = "  .                                   D        0  Thu Dec 24 20:19:02 2026
  ..                                  D        0  Thu Dec 24 20:19:02 2026
  שיר (2) 2026-12-24 22.30 abc.zip      A 300000000  Thu Dec 24 20:15:57 2026
  a name of  thirty letters 1234       AH      694  Thu Dec 24 20:19:02 2026
  x.zip                               A      694  Thu Dec  4 20:19:02 2026
  large.zip                           N 12000000000  Thu Dec  4 20:19:02 2026
  nothing                                       0  Thu Dec  4 20:19:02 2026

\t\t264212084 blocks of size 1024. 40464384 blocks available
";
        let files = [("שיר (2) 2026-12-24 22.30 abc.zip", 300000000), ("a name of  thirty letters 1234", 694), ("x.zip", 694), ("large.zip", 12000000000), ("nothing", 0)];
        assert_eq!(listed(said), There { files: files.map(|(name, size)| (name.to_string(), size)).to_vec(), free: Some(40464384 * 1024) });
        assert_eq!(listed("\n  é\n A\n\t\tblocks of size\n"), There::default());
    }

    #[test]
    fn every_failure_says_what_a_person_can_do() {
        for (said, code) in [
            ("session setup failed: NT_STATUS_LOGON_FAILURE", "share_sign_in"),
            ("session setup failed: NT_STATUS_ACCOUNT_LOCKED_OUT", "share_sign_in"),
            ("tree connect failed: NT_STATUS_BAD_NETWORK_NAME", "share_name"),
            ("NT_STATUS_ACCESS_DENIED making remote directory GeekNet\nNT_STATUS_OBJECT_PATH_NOT_FOUND making remote directory GeekNet\\x", "share_rights"),
            ("cd \\nowhere\\: NT_STATUS_OBJECT_NAME_NOT_FOUND", "share_missing"),
            ("do_connect: Connection to 127.0.0.1 failed (Error NT_STATUS_CONNECTION_REFUSED)", "share_address"),
            ("do_connect: Connection to no-such-qnap failed (Error NT_STATUS_NOT_FOUND)", "share_address"),
            ("cli_push returned NT_STATUS_DISK_FULL\nputting file - as \\big.part", "share_full"),
            ("NT_STATUS_SHARING_VIOLATION deleting remote file \\GeekNet\\a.zip", "share_open"),
            ("NT_STATUS_SHARING_VIOLATION renaming files \\GeekNet\\negotiations.zip.part -> \\GeekNet\\negotiations.zip", "share_open"),
            ("NT_STATUS_CANNOT_DELETE deleting remote file \\GeekNet\\a.zip", "share_rights"),
            ("protocol negotiation failed: NT_STATUS_CONNECTION_DISCONNECTED", "share_old"),
            ("", "share_failed"),
        ] {
            assert_eq!(fault(said), code, "{said}");
        }
    }
}
