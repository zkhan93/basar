//! A folder of registered things — gestures, people — read again whenever
//! it changes. Nodes poll it (once a second) and compare signatures, rather
//! than watch it with inotify: one call per second costs nothing, and works
//! the same on every filesystem and for a folder that does not exist yet.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// What the folder held when last read: each `.json` file's name, size and
/// time, sorted by name.
pub type Signature = Vec<(String, u64, Option<SystemTime>)>;

pub fn signature(dir: &Path) -> Signature {
    let mut sig: Signature = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((
                e.file_name().to_string_lossy().into_owned(),
                m.len(),
                m.modified().ok(),
            ))
        })
        .collect();
    sig.sort_by(|a, b| a.0.cmp(&b.0));
    sig
}

/// Each `.json` file's path and text, in name order; a file that cannot be
/// read is returned as its error, so the caller can say which.
pub fn read_all(dir: &Path) -> Vec<(PathBuf, Result<String, String>)> {
    signature(dir)
        .into_iter()
        .map(|(name, ..)| {
            let path = dir.join(name);
            let text = std::fs::read_to_string(&path).map_err(|e| e.to_string());
            (path, text)
        })
        .collect()
}
