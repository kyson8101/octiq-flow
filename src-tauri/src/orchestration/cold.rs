//! Finished runs' records, kept apart from the ledger's own file.
//!
//! The ledger is saved whole: every change wrote every task, attempt and gate
//! it had ever held. On one machine 50 of the file's 66 MB belonged to runs
//! that had finished weeks before, and a probe that saved every ten seconds
//! wrote 34 GB in forty minutes. A run that finished and has not changed for
//! `COLD_AFTER_MS` is cold: its tasks, attempts, gates and messages are
//! written to a file of their own in `orchestrations-cold/`, once, and again
//! only when one of them changes. Memory holds every record as before; only
//! the file is split, so no reader changes and a reopened run reads what it
//! always read (`retention.rs` says why they are kept at all).
//!
//! The ledger's file names the file each cold run's records are in
//! (`cold_files`), and one rename of the ledger's file is still the save:
//!
//! 1. A cold run whose records are not on disk as they are in memory gets a
//!    NEW file, under a number no file in the folder had. A file the ledger
//!    on disk names is never written over.
//! 2. The ledger's file is written beside and renamed into place, as before.
//! 3. Then the files the ledger no longer names are removed.
//!
//! A crash before 2 leaves the previous ledger naming the previous files, all
//! still there; the new ones are named by nothing. A crash after 2 leaves the
//! new ledger naming files that were whole, and synced, before it was
//! written. Either way a load reads exactly one save, never parts of two.
//! A file named by nothing is never read, and is removed after a save.
//!
//! A named file that is missing or cannot be read makes the ledger unreadable
//! (`load_error`), as a damaged ledger file does: a run is never loaded
//! without its records, and nothing is saved over what could not be read.
//!
//! Whether a cold run's records changed is found by comparing them, before
//! and after each change (`note_changes`), not by `updated_at`: not every
//! change to a finished run's tasks moves its run's stamp.
use super::*;
use serde_json::Value;
use std::io::Write;

/// The folder beside the ledger's file that holds the cold runs' files.
pub(super) const COLD_DIR: &str = "orchestrations-cold";

/// How long a finished run goes unchanged before its records leave the
/// ledger's file. A run someone is still looking at, or reopened and
/// finished again, stays in the file that is written anyway.
pub(super) const COLD_AFTER_MS: i64 = 3 * 24 * 60 * 60 * 1000;

/// What of the cold runs is on disk.
#[derive(Default)]
pub(super) struct ColdDisk {
    /// Each cold run and the file the ledger's file on disk names for it.
    files: BTreeMap<String, String>,
    /// Runs in `files` whose records changed in memory since the last save
    /// that went through. Kept across a save that failed, so the one that
    /// settles it (`settle_owed`) writes them.
    changed: BTreeSet<String>,
    /// Files in the folder the ledger's file does not name: written for a
    /// save that did not go through, replaced, or left by a crash.
    stale: BTreeSet<String>,
    /// The number in the next file's name, above every one in the folder.
    next: u64,
}

/// One cold run's records, as its file holds them.
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ColdFile {
    version: u32,
    run_id: String,
    #[serde(default)]
    tasks: BTreeMap<String, Task>,
    #[serde(default)]
    attempts: BTreeMap<String, Attempt>,
    #[serde(default)]
    gates: BTreeMap<String, Gate>,
    #[serde(default)]
    messages: BTreeMap<String, OrchestrationMessage>,
}

pub(super) fn cold_dir(ledger: &Path) -> PathBuf {
    ledger.with_file_name(COLD_DIR)
}

fn is_cold(run: &Run, now: i64) -> bool {
    retention::is_finished(run.status)
        && now.saturating_sub(run.updated_at) >= COLD_AFTER_MS
        && file_safe(&run.id)
}

/// A run id that can be a file name on every platform. Every id the host
/// makes is (`run_<hex>`); one that is not stays in the ledger's file.
fn file_safe(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 100
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The number in a cold file's name, `<run id>.<number>.json`.
fn number(name: &str) -> Option<u64> {
    let (_, number) = name.strip_suffix(".json")?.rsplit_once('.')?;
    number.parse().ok()
}

/// Whether `name` is a file this module would write for run `id`. Nothing
/// else is read: a ledger's file cannot point a load outside the folder.
fn names_run(id: &str, name: &str) -> bool {
    file_safe(id)
        && name
            .strip_prefix(id)
            .and_then(|rest| rest.strip_prefix('.'))
            .and_then(|rest| rest.strip_suffix(".json"))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Merge the cold files the ledger's file names into `data` and answer
/// what is on disk. Called with a ledger whose own file was read.
pub(super) fn load(ledger: &Path, data: &mut Stored) -> Result<ColdDisk, String> {
    let dir = cold_dir(ledger);
    let named = std::mem::take(&mut data.cold_files);
    for (id, name) in &named {
        if !names_run(id, name) {
            return Err(format!(
                "the ledger names {name:?} for run {id:?}, which is not a file it writes"
            ));
        }
        let file = dir.join(name);
        let shown = file.display();
        let bytes = crate::profile::read(&file, |error| format!("{shown}: {error}"))?
            .ok_or_else(|| format!("{shown}, which holds the records of run {id}, is missing"))?;
        let cold: ColdFile =
            serde_json::from_slice(&bytes).map_err(|error| format!("{shown}: {error}"))?;
        if cold.run_id != *id {
            return Err(format!("{shown} holds run {}, not {id}", cold.run_id));
        }
        let at = |kind: &str, key: &str| format!("{kind} {key} in {shown}");
        merge(
            &mut data.tasks,
            cold.tasks,
            id,
            |t| &t.run_id,
            |k| at("task", k),
        )?;
        merge(
            &mut data.attempts,
            cold.attempts,
            id,
            |a| &a.run_id,
            |k| at("attempt", k),
        )?;
        merge(
            &mut data.gates,
            cold.gates,
            id,
            |g| &g.run_id,
            |k| at("gate", k),
        )?;
        merge(
            &mut data.messages,
            cold.messages,
            id,
            |m| &m.run_id,
            |k| at("message", k),
        )?;
    }
    let mut disk = ColdDisk {
        next: named
            .values()
            .filter_map(|name| number(name))
            .max()
            .map_or(0, |n| n + 1),
        files: named,
        ..ColdDisk::default()
    };
    disk.look(&dir);
    Ok(disk)
}

/// Every record in a cold file belongs to its run and to nothing in the
/// ledger's file: either would be two saves read as one.
fn merge<V>(
    into: &mut BTreeMap<String, V>,
    from: BTreeMap<String, V>,
    run: &str,
    run_of: fn(&V) -> &String,
    named: impl Fn(&str) -> String,
) -> Result<(), String> {
    for (key, value) in from {
        if run_of(&value) != run {
            return Err(format!("{} belongs to run {}", named(&key), run_of(&value)));
        }
        if into.contains_key(&key) {
            return Err(format!("{} is in the ledger's own file too", named(&key)));
        }
        into.insert(key, value);
    }
    Ok(())
}

impl ColdDisk {
    /// For a ledger with no file of its own: whatever is in the folder is
    /// from no ledger this one knows, so it is neither read nor removed,
    /// and no new file takes one of its names.
    pub(super) fn beside(ledger: &Path) -> Self {
        let mut disk = Self::default();
        disk.look(&cold_dir(ledger));
        disk.stale.clear();
        disk
    }

    /// What else is in the folder: a file named by nothing is stale, and
    /// no new name is one a file there has. A folder that cannot be listed
    /// keeps nothing from working: new names are still above every name
    /// the ledger's file has, and the stale files stay until a later load.
    fn look(&mut self, dir: &Path) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Some(n) = number(&name) else {
                continue;
            };
            self.next = self.next.max(n.saturating_add(1));
            if !self.files.values().any(|named| *named == name) {
                self.stale.insert(name);
            }
        }
    }

    /// A copy of the cold runs' records as they are now, for
    /// `note_changes` once the load's recoveries ran. `None` with no cold
    /// run, when there is nothing to compare.
    pub(super) fn as_read(&self, data: &Stored) -> Option<Stored> {
        if self.files.is_empty() {
            return None;
        }
        let ours = |run: &String| self.files.contains_key(run);
        Some(Stored {
            tasks: kept(&data.tasks, |t| ours(&t.run_id)),
            attempts: kept(&data.attempts, |a| ours(&a.run_id)),
            gates: kept(&data.gates, |g| ours(&g.run_id)),
            messages: kept(&data.messages, |m| ours(&m.run_id)),
            ..Stored::default()
        })
    }

    /// Whether run `id`'s records are in a cold file: a change to them
    /// must go through `note_changes`, which a change made in place skips.
    pub(super) fn holds(&self, id: &str) -> bool {
        self.files.contains_key(id)
    }

    /// Note every cold run whose records differ between `before` and
    /// `after`, so the next save writes its file again.
    pub(super) fn note_changes(&mut self, before: &Stored, after: &Stored) {
        if self.files.is_empty() {
            return;
        }
        let Self { files, changed, .. } = self;
        compare(&before.tasks, &after.tasks, |t| &t.run_id, files, changed);
        compare(
            &before.attempts,
            &after.attempts,
            |a| &a.run_id,
            files,
            changed,
        );
        compare(&before.gates, &after.gates, |g| &g.run_id, files, changed);
        compare(
            &before.messages,
            &after.messages,
            |m| &m.run_id,
            files,
            changed,
        );
    }

    /// Save `data`: the cold runs' files that need it (1), then the
    /// ledger's own file through `publish` (2), then the stale files (3).
    /// `data` is whole again when this returns, whatever it answers.
    pub(super) fn save(
        &mut self,
        ledger: &Path,
        data: &mut Stored,
        publish: impl FnOnce(Vec<u8>) -> Result<(), String>,
    ) -> Result<(), String> {
        let now = now_ms();
        let cold: BTreeSet<String> = data
            .runs
            .values()
            .filter(|run| is_cold(run, now))
            .map(|run| run.id.clone())
            .collect();
        let dir = cold_dir(ledger);
        let mut named = BTreeMap::new();
        let mut written = Vec::new();
        let saved = {
            let mut taken = Taken::out(data, &cold);
            self.write(&dir, &mut taken, &mut named, &mut written)
                .and_then(|()| {
                    taken.data.cold_files = std::mem::take(&mut named);
                    // Compact: indentation was a sixth of what each save
                    // wrote, and no one reads this file by eye often.
                    let bytes = serde_json::to_vec(&*taken.data);
                    named = std::mem::take(&mut taken.data.cold_files);
                    bytes.map_err(|error| error.to_string())
                })
                .and_then(publish)
        };
        if let Err(why) = saved {
            // Named by nothing on disk: the ledger there is the one before.
            self.stale.extend(written);
            return Err(why);
        }
        for (id, name) in std::mem::replace(&mut self.files, named) {
            if self.files.get(&id) != Some(&name) {
                self.stale.insert(name);
            }
        }
        self.changed.clear();
        self.stale
            .retain(|name| match fs::remove_file(dir.join(name)) {
                Ok(()) => false,
                Err(error) => error.kind() != std::io::ErrorKind::NotFound,
            });
        Ok(())
    }

    /// Step 1: a new file for each cold run not on disk as it is in memory;
    /// the file already named for every other one.
    fn write(
        &mut self,
        dir: &Path,
        taken: &mut Taken,
        named: &mut BTreeMap<String, String>,
        written: &mut Vec<String>,
    ) -> Result<(), String> {
        for (id, file) in &taken.runs {
            if !self.changed.contains(id) {
                if let Some(name) = self.files.get(id) {
                    named.insert(id.clone(), name.clone());
                    continue;
                }
            }
            if written.is_empty() {
                crate::profile::make_dir(dir)?;
            }
            let name = format!("{id}.{}.json", self.next);
            self.next += 1;
            let bytes = serde_json::to_vec(file).map_err(|error| error.to_string())?;
            written.push(name.clone());
            write_synced(&dir.join(&name), &bytes)?;
            named.insert(id.clone(), name);
        }
        Ok(())
    }
}

/// Written and synced before the ledger's file names it, so a ledger that
/// survives a power cut never names a file that did not.
fn write_synced(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = fs::File::create(path).map_err(|error| error.to_string())?;
    file.write_all(bytes).map_err(|error| error.to_string())?;
    file.sync_all().map_err(|error| error.to_string())
}

fn kept<V: Clone>(map: &BTreeMap<String, V>, keep: impl Fn(&V) -> bool) -> BTreeMap<String, V> {
    map.iter()
        .filter(|(_, value)| keep(value))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// Add to `changed` each run in `files` that has a record added, removed
/// or different between `before` and `after`. A record is compared only
/// when its run is cold and not already noted.
fn compare<V: PartialEq>(
    before: &BTreeMap<String, V>,
    after: &BTreeMap<String, V>,
    run_of: fn(&V) -> &String,
    files: &BTreeMap<String, String>,
    changed: &mut BTreeSet<String>,
) {
    let open = |run: &String, changed: &BTreeSet<String>| {
        files.contains_key(run) && !changed.contains(run)
    };
    for (key, now) in after {
        let was = before.get(key);
        let runs = [Some(run_of(now)), was.map(run_of)];
        if !runs.iter().flatten().any(|run| open(run, changed)) || was == Some(now) {
            continue;
        }
        for run in runs.into_iter().flatten() {
            if files.contains_key(run) {
                changed.insert(run.clone());
            }
        }
    }
    for (key, was) in before {
        if open(run_of(was), changed) && !after.contains_key(key) {
            changed.insert(run_of(was).clone());
        }
    }
}

/// The cold runs' records, moved out of the ledger for one save and put
/// back when this is dropped, whatever the save answered.
struct Taken<'a> {
    data: &'a mut Stored,
    runs: BTreeMap<String, ColdFile>,
}

impl<'a> Taken<'a> {
    fn out(data: &'a mut Stored, cold: &BTreeSet<String>) -> Self {
        let mut runs: BTreeMap<String, ColdFile> = cold
            .iter()
            .map(|id| {
                let file = ColdFile {
                    version: STORE_VERSION,
                    run_id: id.clone(),
                    ..ColdFile::default()
                };
                (id.clone(), file)
            })
            .collect();
        split(&mut data.tasks, &mut runs, |t| &t.run_id, |f| &mut f.tasks);
        split(
            &mut data.attempts,
            &mut runs,
            |a| &a.run_id,
            |f| &mut f.attempts,
        );
        split(&mut data.gates, &mut runs, |g| &g.run_id, |f| &mut f.gates);
        split(
            &mut data.messages,
            &mut runs,
            |m| &m.run_id,
            |f| &mut f.messages,
        );
        Self { data, runs }
    }
}

impl Drop for Taken<'_> {
    fn drop(&mut self) {
        for (_, file) in std::mem::take(&mut self.runs) {
            self.data.tasks.extend(file.tasks);
            self.data.attempts.extend(file.attempts);
            self.data.gates.extend(file.gates);
            self.data.messages.extend(file.messages);
        }
    }
}

fn split<V>(
    map: &mut BTreeMap<String, V>,
    runs: &mut BTreeMap<String, ColdFile>,
    run_of: fn(&V) -> &String,
    into: fn(&mut ColdFile) -> &mut BTreeMap<String, V>,
) {
    for (key, value) in std::mem::take(map) {
        match runs.get_mut(run_of(&value)) {
            Some(file) => {
                into(file).insert(key, value);
            }
            None => {
                map.insert(key, value);
            }
        }
    }
}

/// Whether the ledger on disk has an attempt whose worker is `worker_key`,
/// read without loading the store (`pr_workflow::is_recorded_worker`): the
/// ledger's own file and every cold file it names. `false` with no ledger.
/// `worded` puts the caller's words on a failure; the profile's sentence
/// is never wrapped (`profile::read`).
pub(crate) fn recorded_worker_on_disk(
    ledger: &Path,
    worker_key: &str,
    worded: impl Fn(String) -> String,
) -> Result<bool, String> {
    let read = |path: &Path| -> Result<Option<Value>, String> {
        let Some(raw) = crate::profile::read(path, |error| worded(error.to_string()))? else {
            return Ok(None);
        };
        serde_json::from_slice(&raw)
            .map(Some)
            .map_err(|error| worded(error.to_string()))
    };
    let has = |value: &Value| {
        value
            .get("attempts")
            .and_then(Value::as_object)
            .is_some_and(|attempts| {
                attempts.values().any(|attempt| {
                    attempt.get("workerChatKey").and_then(Value::as_str) == Some(worker_key)
                })
            })
    };
    let dir = cold_dir(ledger);
    // A save between reading the ledger's file and a file it names may
    // have replaced and removed that file: the ledger is read again, and a
    // file still missing after that is missing.
    let mut missing = None;
    for _ in 0..3 {
        let Some(ledger_value) = read(ledger)? else {
            return Ok(false);
        };
        if has(&ledger_value) {
            return Ok(true);
        }
        let named = ledger_value.get("cold_files").and_then(Value::as_object);
        missing = None;
        for (id, name) in named.into_iter().flatten() {
            let name = name.as_str().filter(|name| names_run(id, name));
            let Some(name) = name else {
                return Err(worded(format!(
                    "the ledger names no readable file for run {id}"
                )));
            };
            let file = dir.join(name);
            match read(&file)? {
                Some(cold) if has(&cold) => return Ok(true),
                Some(_) => {}
                None => {
                    missing = Some(file);
                    break;
                }
            }
        }
        if missing.is_none() {
            return Ok(false);
        }
    }
    let file = missing.unwrap_or_default();
    Err(worded(format!("{} is missing", file.display())))
}

/// The ledger on disk as one value, its cold files merged back: what the
/// single file held before this module, for a test that reads the file.
#[cfg(test)]
pub(super) fn whole_on_disk(ledger: &Path) -> Value {
    let mut value: Value = serde_json::from_slice(&fs::read(ledger).unwrap()).unwrap();
    let named = value.as_object_mut().unwrap().remove("cold_files");
    for name in named
        .iter()
        .flat_map(|named| named.as_object().unwrap().values())
    {
        let file = cold_dir(ledger).join(name.as_str().unwrap());
        let cold: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
        for kind in ["tasks", "attempts", "gates", "messages"] {
            for (key, record) in cold[kind].as_object().unwrap() {
                value[kind][key] = record.clone();
            }
        }
    }
    value
}

#[cfg(test)]
mod tests;
