//! Small files that must never be half written, and random names.

use serde::Serialize;
use serde::de::DeserializeOwned;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Writes beside the old file and then takes its place, so there is always a whole one. Only its owner may read it.
pub fn write(path: &Path, data: &[u8]) -> io::Result<()> {
    let beside = path.with_extension(format!("{}.new", random(4)));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let result = options.open(&beside).and_then(|mut file| {
        file.write_all(data)?;
        file.sync_all()
    });
    if let Err(error) = result.and_then(|_| rename(&beside, path)) {
        let _ = fs::remove_file(&beside);
        return Err(error);
    }
    settle_name(path);
    Ok(())
}

/// Gives a file or a folder another name, or the place of an old one. On Windows a virus scanner opens whatever is new,
/// and as long as it reads, nobody can do that.
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    for _ in 0..40 {
        use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION};
        match fs::rename(from, to) {
            Err(error) if [ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION].map(|code| Some(code as i32)).contains(&error.raw_os_error()) => std::thread::sleep(std::time::Duration::from_millis(50)),
            result => return result,
        }
    }
    fs::rename(from, to)
}

/// Waits until a file that came into its place is on the disk. Whatever says that it is there is written after that, by
/// `write`: the system keeps new files in memory for half a minute, and a power cut would leave an empty one.
pub fn settle(path: &Path) -> io::Result<()> {
    // Windows does it only for somebody who may write.
    let file = OpenOptions::new().write(true).open(path)?;
    // On a Mac sync_all also empties the memory of the disk itself, some twenty times a second at most. A backup of a KORG
    // has hundreds of files, and `write` does it once for all of them.
    #[cfg(target_os = "macos")]
    // SAFETY: the file is open until after the call.
    return if unsafe { libc::fsync(std::os::fd::AsRawFd::as_raw_fd(&file)) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) };
    #[cfg(not(target_os = "macos"))]
    file.sync_all()
}

/// The name of a file or a folder is a part of the folder around it, which goes to the disk by itself.
pub fn settle_name(path: &Path) {
    // Windows opens no folder like this, and does not need it.
    if let Some(folder) = path.parent().and_then(|folder| fs::File::open(folder).ok()) {
        let _ = folder.sync_all();
    }
}

pub fn write_json(path: &Path, data: &impl Serialize) -> io::Result<()> {
    write(path, &serde_json::to_vec_pretty(data)?)
}

/// None: there is no such file. A damaged one is an error, never an empty answer.
pub fn read_json<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    match fs::read(path) {
        Ok(data) => Ok(Some(serde_json::from_slice(&data)?)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// For what the studio can do without: a damaged file is put aside, so that it does not keep everybody from recording.
pub fn read_or_aside<T: DeserializeOwned>(path: &Path) -> Option<T> {
    read_json(path).unwrap_or_else(|error| {
        eprintln!("{} cannot be read and was put aside: {error}", path.display());
        let _ = fs::rename(path, path.with_extension(format!("{}.damaged", now())));
        None
    })
}

pub fn private_folder(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)?;
    #[cfg(unix)]
    fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

pub fn hex(data: &[u8]) -> String {
    data.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).expect("the system has no random numbers");
    bytes
}

pub fn random(bytes: usize) -> String {
    hex(&random_bytes::<32>()[..bytes.min(32)])
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs())
}
