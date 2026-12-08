//! The last parse of a store file that is read per call, kept while the file
//! is unchanged.
//!
//! Some stores are not held in memory: every reader parses the whole file
//! (`chat_index` 3.4 MB, `chat_task` 7.2 MB live), and some readers ask every
//! few seconds. A `Memo` keeps what the last parse made, with the file's
//! length and modified time, and gives it back only while both are the same.
//! The owner forgets its entry around its own writes; a write by anything
//! else moves the length or the time. The owner still asks the profile for
//! the path on every read (`transcript::chats_folder` does), so a folder
//! that is away or replaced is an error, never the copy.
//!
//! Keyed by path: under test each thread can stand in a profile of its own.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// What said a parse was of this file: its length and modified time.
pub(crate) type Stamp = (u64, Option<SystemTime>);

pub(crate) struct Memo<T>(Mutex<BTreeMap<PathBuf, (Stamp, Arc<T>)>>);

impl<T> Memo<T> {
    pub(crate) const fn new() -> Self {
        Self(Mutex::new(BTreeMap::new()))
    }

    /// The file's stamp now; `None` when it cannot be looked at, which
    /// keeps nothing and serves nothing. Taken BEFORE the read it stands
    /// for: a write that lands between the two leaves a newer parse under
    /// an older stamp, which costs one more read and never serves old data.
    pub(crate) fn stamp(path: &Path) -> Option<Stamp> {
        std::fs::metadata(path)
            .ok()
            .map(|meta| (meta.len(), meta.modified().ok()))
    }

    /// The last parse of `path`, if it was made from a file with this stamp.
    pub(crate) fn get(&self, path: &Path, stamp: &Stamp) -> Option<Arc<T>> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(path)
            .filter(|(seen, _)| seen == stamp)
            .map(|(_, value)| value.clone())
    }

    pub(crate) fn put(&self, path: &Path, stamp: Stamp, value: Arc<T>) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(path.to_path_buf(), (stamp, value));
    }

    /// Around the owner's own write of `path`.
    pub(crate) fn forget(&self, path: &Path) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(path);
    }
}
