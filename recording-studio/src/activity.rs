//! Who did what, and when. Only administrators read it. Passwords, codes and sound are never in it.

use crate::disk::now;
use serde_json::{Value, json};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const LIMIT: u64 = 4 << 20;

pub struct Activity {
    path: PathBuf,
    lock: Mutex<()>,
}

impl Activity {
    pub fn new(folder: &Path) -> Self {
        Activity { path: folder.join("activity.jsonl"), lock: Mutex::new(()) }
    }

    pub fn add(&self, user: &str, address: &str, what: &str, more: Value) {
        let _one = self.lock.lock();
        if self.path.metadata().is_ok_and(|about| about.len() > LIMIT) {
            let _ = std::fs::rename(&self.path, self.path.with_extension("old.jsonl"));
        }
        let mut options = OpenOptions::new();
        options.append(true).create(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        if let Ok(mut file) = options.open(&self.path) {
            let _ = writeln!(file, "{}", json!({"time": now(), "user": user, "address": address, "what": what, "more": more}));
        }
    }

    /// The newest first.
    pub fn last(&self, count: usize) -> Vec<Value> {
        let mut lines = vec![];
        for path in [self.path.clone(), self.path.with_extension("old.jsonl")] {
            let text = std::fs::read_to_string(path).unwrap_or_default();
            lines.extend(text.lines().rev().take(count - lines.len()).filter_map(|line| serde_json::from_str(line).ok()));
            if lines.len() >= count {
                break;
            }
        }
        lines
    }
}
