use super::super::tests::{run, settled_worker};
use super::*;
use crate::test_dir::TestDir;

type Records = (
    BTreeMap<String, Task>,
    BTreeMap<String, Attempt>,
    BTreeMap<String, Gate>,
    BTreeMap<String, OrchestrationMessage>,
);

fn records(store: &OrchestrationStore) -> Records {
    let inner = store.inner.lock().unwrap();
    let data = &inner.data;
    (
        data.tasks.clone(),
        data.attempts.clone(),
        data.gates.clone(),
        data.messages.clone(),
    )
}

/// A run whose worker reported, stopped and last stamped long ago: its
/// records leave the ledger's file at the save that stamps it.
fn finished_long_ago(store: &OrchestrationStore) -> (Run, Attempt) {
    let run = run(store);
    let worker = settled_worker(store, &run, None);
    store
        .mutate(|data| {
            let run = data.runs.get_mut(&run.id).unwrap();
            run.status = RunStatus::Stopped;
            run.updated_at = 1;
            Ok(())
        })
        .unwrap();
    (run, worker)
}

fn cold_files(path: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(cold_dir(path))
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn ledger_file(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn rename_task(store: &OrchestrationStore, task_id: &str, title: &str) {
    store
        .mutate(|data| {
            data.tasks.get_mut(task_id).unwrap().title = title.into();
            Ok(())
        })
        .unwrap();
}

/// The cost this exists for: a save after the split writes the ledger's
/// file and nothing of the finished run, which comes back whole on load.
#[test]
fn a_finished_runs_records_are_written_once_and_load_back_whole() {
    let home = TestDir::new("cold-split");
    let path = home.join("orchestrations.json");
    let store = OrchestrationStore::load(path.clone());
    let (old, worker) = finished_long_ago(&store);
    let saved = ledger_file(&path);
    assert!(saved["tasks"].get(&worker.task_id).is_none());
    assert!(saved["attempts"].get(&worker.id).is_none());
    let files = cold_files(&path);
    assert_eq!(files.len(), 1);
    assert_eq!(saved["cold_files"][&old.id], files[0].as_str());
    let written = fs::read(cold_dir(&path).join(&files[0])).unwrap();

    let busy = run(&store);
    assert!(ledger_file(&path)["runs"].get(&busy.id).is_some());
    assert_eq!(cold_files(&path), files, "a save rewrote a cold run");
    assert_eq!(fs::read(cold_dir(&path).join(&files[0])).unwrap(), written);

    let reloaded = OrchestrationStore::load(path.clone());
    assert_eq!(records(&reloaded), records(&store));
    assert!(reloaded.require_user_chat(&worker.worker_chat_key).is_err());
}

/// A change to a cold run that does not move its stamp still reaches
/// disk: otherwise a restart would load the file from before it.
#[test]
fn a_change_to_a_cold_run_that_keeps_its_stamp_is_not_lost_on_restart() {
    let home = TestDir::new("cold-change");
    let path = home.join("orchestrations.json");
    let store = OrchestrationStore::load(path.clone());
    let (old, worker) = finished_long_ago(&store);
    let before = cold_files(&path);
    rename_task(&store, &worker.task_id, "Renamed while cold");
    assert_eq!(store.inner.lock().unwrap().data.runs[&old.id].updated_at, 1);
    let after = cold_files(&path);
    assert_eq!(after.len(), 1, "the replaced file was left behind");
    assert_ne!(after, before, "a named file was written over");
    let reloaded = OrchestrationStore::load(path);
    assert_eq!(
        reloaded.inner.lock().unwrap().data.tasks[&worker.task_id].title,
        "Renamed while cold"
    );
}

/// A reopened run goes back into the ledger's file, and the file it left
/// is neither kept nor read.
#[test]
fn a_run_that_changes_again_moves_back_into_the_ledger_file() {
    let home = TestDir::new("cold-back");
    let path = home.join("orchestrations.json");
    let store = OrchestrationStore::load(path.clone());
    let (old, worker) = finished_long_ago(&store);
    store
        .mutate(|data| {
            let run = data.runs.get_mut(&old.id).unwrap();
            run.status = RunStatus::Running;
            run.updated_at = now_ms();
            Ok(())
        })
        .unwrap();
    let saved = ledger_file(&path);
    assert!(saved["tasks"].get(&worker.task_id).is_some());
    assert!(saved.get("cold_files").is_none());
    assert!(cold_files(&path).is_empty());
    let reloaded = OrchestrationStore::load(path);
    assert_eq!(records(&reloaded), records(&store));
}

/// The crash between writing a cold file and renaming the ledger's file,
/// and the one after the rename and before the old file is removed: a
/// restart reads the save before, or the save after, never a mix, and
/// files named by nothing are removed by the next save.
#[test]
fn a_crash_at_any_step_of_a_save_loads_one_whole_save() {
    let home = TestDir::new("cold-crash");
    let path = home.join("orchestrations.json");
    let store = OrchestrationStore::load(path.clone());
    let (_, worker) = finished_long_ago(&store);
    let named = cold_files(&path);

    // Stopped after step 1: the new file is there, the ledger's is not.
    let mut ledger = store.inner.lock().unwrap();
    let id = worker.task_id.clone();
    let veto = store.mutate_locked_at_commit(
        &mut ledger,
        None,
        |data| {
            data.tasks.get_mut(&id).unwrap().title = "Never saved".into();
            Ok(())
        },
        |_| Err("crash".into()),
    );
    drop(ledger);
    assert!(veto.is_err());
    assert_eq!(cold_files(&path).len(), 2);
    // A file left by an earlier crash, with a number above all of them.
    let ghost = cold_dir(&path).join(format!("{}.999.json", worker.run_id));
    let mut ghost_file: ColdFile =
        serde_json::from_slice(&fs::read(cold_dir(&path).join(&named[0])).unwrap()).unwrap();
    ghost_file.tasks.get_mut(&id).unwrap().title = "Ghost".into();
    fs::write(&ghost, serde_json::to_vec(&ghost_file).unwrap()).unwrap();

    let restarted = OrchestrationStore::load(path.clone());
    assert_eq!(records(&restarted), records(&store));
    assert_eq!(restarted.cold.lock().unwrap().next, 1000);

    // Step 2 and after: the restarted server's next save leaves only what
    // its ledger names, and a change it made to the run is the one loaded.
    rename_task(&restarted, &id, "Saved");
    let left = cold_files(&path);
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0], format!("{}.1000.json", worker.run_id));
    let again = OrchestrationStore::load(path);
    assert_eq!(again.inner.lock().unwrap().data.tasks[&id].title, "Saved");
}

/// A cold file that is gone, damaged, or claims a record the ledger's
/// file has too is the ledger unreadable: never a run loaded without its
/// tasks, and nothing saved over what is there.
#[test]
fn a_cold_file_that_cannot_be_read_makes_the_ledger_unreadable() {
    let home = TestDir::new("cold-unreadable");
    let path = home.join("orchestrations.json");
    let store = OrchestrationStore::load(path.clone());
    let (_, worker) = finished_long_ago(&store);
    drop(store);
    let file = cold_dir(&path).join(&cold_files(&path)[0]);
    let kept = fs::read(&file).unwrap();
    let ledger = fs::read(&path).unwrap();

    let mut duplicated = ledger_file(&path);
    let cold: Value = serde_json::from_slice(&kept).unwrap();
    duplicated["tasks"][&worker.task_id] = cold["tasks"][&worker.task_id].clone();
    let duplicated = serde_json::to_vec(&duplicated).unwrap();

    for (case, cold_bytes, ledger_bytes, says) in [
        ("missing", None, &ledger, "missing"),
        (
            "damaged",
            Some(&b"{\"runId\": "[..]),
            &ledger,
            "could not be read",
        ),
        ("twice", Some(&kept[..]), &duplicated, "own file too"),
    ] {
        match cold_bytes {
            Some(bytes) => fs::write(&file, bytes).unwrap(),
            None => fs::remove_file(&file).unwrap(),
        }
        fs::write(&path, ledger_bytes).unwrap();
        let loaded = OrchestrationStore::load(path.clone());
        let error = loaded.snapshot(None).map(|_| ()).unwrap_err();
        assert!(error.contains(says), "{case}: {error}");
        assert!(loaded.mutate(|_| Ok(())).is_err(), "{case}");
        assert_eq!(&fs::read(&path).unwrap(), ledger_bytes, "{case}");
    }
}

/// An ending action whose save failed keeps its change to a cold run in
/// memory and owed; the save that settles it writes the run's file too.
#[test]
fn a_cold_change_whose_save_failed_is_written_when_it_is_settled() {
    let home = TestDir::new("cold-owed");
    let path = home.join("orchestrations.json");
    let store = OrchestrationStore::load(path.clone());
    let (_, worker) = finished_long_ago(&store);
    // Fail the ledger file's rename, after the cold file is written.
    fs::remove_file(&path).unwrap();
    crate::profile::make_dir(&path).unwrap();
    store
        .mutate_regardless("test change", |data| {
            data.tasks.get_mut(&worker.task_id).unwrap().title = "Owed".into();
            Ok(())
        })
        .unwrap();
    assert!(store.owes());
    fs::remove_dir(&path).unwrap();
    assert!(store.settle_owed().unwrap());
    let reloaded = OrchestrationStore::load(path.clone());
    assert_eq!(
        reloaded.inner.lock().unwrap().data.tasks[&worker.task_id].title,
        "Owed"
    );
    assert_eq!(cold_files(&path).len(), 1);
}

/// A ledger saved whole by a build before this loads whole, and its first
/// save moves the finished run out.
#[test]
fn a_single_file_ledger_of_version_4_loads_whole_and_is_split_by_its_first_save() {
    let source = OrchestrationStore::default();
    let (old, worker) = finished_long_ago(&source);
    let mut old_ledger = serde_json::to_value(&source.inner.lock().unwrap().data).unwrap();
    old_ledger["version"] = 4.into();
    let home = TestDir::new("cold-migrate");
    let path = home.join("orchestrations.json");
    fs::write(&path, serde_json::to_vec_pretty(&old_ledger).unwrap()).unwrap();

    let loaded = OrchestrationStore::load(path.clone());
    assert_eq!(records(&loaded), records(&source));
    let saved = ledger_file(&path);
    assert_eq!(saved["version"], STORE_VERSION);
    assert!(saved["tasks"].get(&worker.task_id).is_none());
    assert!(saved["cold_files"].get(&old.id).is_some());
    assert_eq!(records(&OrchestrationStore::load(path)), records(&source));
}

/// `pr_workflow` reads the disk, not the store: an old worker's chat is
/// still known as a worker's once its attempt is in a cold file.
#[test]
fn a_worker_of_a_cold_run_is_found_on_disk() {
    let home = TestDir::new("cold-worker");
    let path = home.join("orchestrations.json");
    let store = OrchestrationStore::load(path.clone());
    let (_, worker) = finished_long_ago(&store);
    assert!(ledger_file(&path)["attempts"].get(&worker.id).is_none());
    let words = |error: String| format!("words: {error}");
    assert!(recorded_worker_on_disk(&path, &worker.worker_chat_key, words).unwrap());
    assert!(!recorded_worker_on_disk(&path, "chat:someone-else", words).unwrap());
    fs::remove_file(cold_dir(&path).join(&cold_files(&path)[0])).unwrap();
    let error = recorded_worker_on_disk(&path, "chat:someone-else", words).unwrap_err();
    assert!(
        error.starts_with("words: ") && error.contains("missing"),
        "{error}"
    );
    let none = home.join("none.json");
    assert!(!recorded_worker_on_disk(&none, &worker.worker_chat_key, words).unwrap());
}
