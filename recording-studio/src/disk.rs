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
    if let Err(error) = result.and_then(|_| fs::rename(&beside, path)) {
        let _ = fs::remove_file(&beside);
        return Err(error);
    }
    settle_name(path);
    Ok(())
}

/// Waits until a file that came into its place is on the disk itself. Whatever says that it is there is written after
/// that: the system keeps new files in memory for half a minute, and a power cut would leave an empty one.
pub fn settle(path: &Path) -> io::Result<()> {
    // Windows does it only for somebody who may write.
    OpenOptions::new().write(true).open(path)?.sync_all()?;
    settle_name(path);
    Ok(())
}

/// The same for the name of a file or a folder, which is part of the folder around it.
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
