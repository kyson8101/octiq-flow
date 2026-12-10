//! The job store (`chat_jobs.rs`): a wrapper's start, progress and end, a
//! registered pid and its log, the restart, and the wake turn told once.
use super::*;
use crate::agent_chat::{ChatAgent, ChatManager};
use crate::bus::tap::Tap;
use crate::job_progress::Unit;
use crate::test_dir::TestDir;
use std::io::BufRead;
use std::sync::Arc;

fn chat() -> String {
    format!("chat:job-test-{}", uuid::Uuid::new_v4().simple())
}

fn store_at(dir: &TestDir) -> Store {
    Store::load(dir.join("jobs.json"))
}

fn start(store: &Store, chat: &str, wake: bool) -> (String, String) {
    let (job, token) = store
        .start(
            chat,
            serde_json::from_value(json!({
                "label": "render", "command": "sh -c 'echo 1/3'", "wake": wake,
            }))
            .unwrap(),
        )
        .unwrap();
    (job["id"].as_str().unwrap().to_string(), token)
}

fn progress(done: f64, total: f64) -> Progress {
    Progress {
        phase: Some("Rendering".into()),
        done: Some(done),
        total: Some(total),
        unit: Some(Unit::Frames),
    }
}

fn end(code: Option<i32>) -> End {
    End {
        exit_code: code,
        signal: None,
        tail: vec!["1/3".into(), "2/3".into(), "3/3".into()],
    }
}

fn job_of(store: &Store, chat: &str) -> Value {
    store
        .list(Some(chat))
        .unwrap()
        .into_iter()
        .next()
        .expect("a job")
}

#[test]
fn a_wrapped_job_is_said_as_it_starts_moves_and_ends_in_the_contracts_shape() {
    let dir = TestDir::new("jobs");
    let store = store_at(&dir);
    let chat = chat();
    let tap = Tap::on(&chat);
    let (id, token) = start(&store, &chat, true);
    assert!(store.has_running(&chat));
    let job = job_of(&store, &chat);
    for (field, value) in [
        ("id", json!(id)),
        ("chatKey", json!(chat)),
        ("label", json!("render")),
        ("source", json!("wrapper")),
        ("status", json!("running")),
        ("command", json!("sh -c 'echo 1/3'")),
        ("wake", json!(true)),
    ] {
        assert_eq!(job[field], value, "{field}");
    }
    assert!(job["elapsedMs"].is_u64() && job["sinceUpdateMs"].is_u64());
    // Nothing the job has not said: no counts, no exit code while running.
    for absent in ["done", "total", "unit", "phase", "exitCode", "reason"] {
        assert!(job.get(absent).is_none(), "{absent}: {job}");
    }

    store.progress(&id, &token, progress(30.0, 90.0)).unwrap();
    let job = job_of(&store, &chat);
    assert_eq!(
        (&job["phase"], &job["done"], &job["total"], &job["unit"]),
        (
            &json!("Rendering"),
            &json!(30.0),
            &json!(90.0),
            &json!("frames")
        )
    );
    // Another job's token, or none, speaks for nothing.
    assert!(store
        .progress(&id, "not-the-token", progress(31.0, 90.0))
        .is_err());
    assert!(store.end("no-such-job", &token, end(Some(0))).is_err());

    store.end(&id, &token, end(Some(0))).unwrap();
    assert!(!store.has_running(&chat));
    let job = job_of(&store, &chat);
    assert_eq!(
        (&job["status"], &job["exitCode"]),
        (&json!("done"), &json!(0))
    );
    // An end said twice is one end.
    store.end(&id, &token, end(Some(1))).unwrap_or(());
    assert_eq!(job_of(&store, &chat)["status"], "done");

    let heard: Vec<String> = tap
        .heard()
        .into_iter()
        .filter(|(event, _)| event == "chat-job")
        .map(|(_, payload)| {
            assert_eq!(payload["chatKey"], json!(chat));
            payload["job"]["status"].as_str().unwrap().to_string()
        })
        .collect();
    assert_eq!(heard, ["running", "running", "done"]);
}

#[test]
fn progress_is_said_at_most_twice_a_second_and_what_was_held_back_is_said_on_the_next_look() {
    let dir = TestDir::new("jobs");
    let store = store_at(&dir);
    let chat = chat();
    let (id, token) = start(&store, &chat, false);
    let tap = Tap::on(&chat);
    for done in 1..=10 {
        store
            .progress(&id, &token, progress(done as f64, 90.0))
            .unwrap();
    }
    let said = |tap: &Tap| {
        tap.heard()
            .into_iter()
            .filter(|(event, _)| event == "chat-job")
            .map(|(_, p)| p["job"]["done"].as_f64().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(said(&tap), [1.0]);
    std::thread::sleep(EMIT_EVERY);
    store.look(&|_| true);
    assert_eq!(said(&tap), [1.0, 10.0]);
}

#[test]
fn a_job_never_carries_a_count_it_was_not_given_whole() {
    let dir = TestDir::new("jobs");
    let store = store_at(&dir);
    let chat = chat();
    let (id, token) = start(&store, &chat, false);
    for bad in [
        Progress {
            done: Some(5.0),
            total: None,
            ..progress(0.0, 1.0)
        },
        Progress {
            done: Some(9.0),
            total: Some(8.0),
            ..progress(0.0, 1.0)
        },
        Progress {
            done: Some(f64::NAN),
            total: Some(8.0),
            ..progress(0.0, 1.0)
        },
    ] {
        store.progress(&id, &token, bad).unwrap();
        let job = job_of(&store, &chat);
        assert!(
            job.get("done").is_none() && job.get("total").is_none(),
            "{job}"
        );
        assert_eq!(job["phase"], "Rendering");
    }
}

#[test]
fn every_chats_running_jobs_and_the_last_ten_minutes_ended() {
    let dir = TestDir::new("jobs");
    let store = store_at(&dir);
    let (a, b, c) = (chat(), chat(), chat());
    start(&store, &a, false);
    let (id, token) = start(&store, &b, false);
    store.end(&id, &token, end(Some(2))).unwrap();
    let (old, token) = start(&store, &c, false);
    store.end(&old, &token, end(Some(0))).unwrap();
    store
        .inner
        .lock()
        .unwrap()
        .jobs
        .get_mut(&old)
        .unwrap()
        .ended_at = Some(now_ms() - RECENT_MS - 1);
    let all = store.list(None).unwrap();
    let chats: BTreeSet<&str> = all.iter().filter_map(|j| j["chatKey"].as_str()).collect();
    assert!(chats.contains(a.as_str()) && chats.contains(b.as_str()));
    assert!(
        !chats.contains(c.as_str()),
        "ended more than ten minutes ago"
    );
    assert_eq!(
        store.list(Some(&c)).unwrap().len(),
        1,
        "a chat's own list keeps it"
    );
    let failed = &store.list(Some(&b)).unwrap()[0];
    assert_eq!(
        (&failed["status"], &failed["exitCode"]),
        (&json!("failed"), &json!(2))
    );
}

#[test]
fn a_restart_interrupts_what_was_running_says_so_and_keeps_no_token() {
    let dir = TestDir::new("jobs");
    let chat = chat();
    let (id, token) = {
        let store = store_at(&dir);
        start(&store, &chat, true)
    };
    let file = std::fs::read_to_string(dir.join("jobs.json")).unwrap();
    assert!(
        !file.contains(&token),
        "the token is the server's, in memory only"
    );
    let tap = Tap::on(&chat);
    let store = store_at(&dir);
    let job = job_of(&store, &chat);
    assert_eq!(job["status"], "interrupted");
    assert!(job["reason"].as_str().unwrap().contains("restarted"));
    assert_eq!(job["exitCode"], Value::Null);
    assert!(!store.has_running(&chat));
    // The old token speaks for nothing now.
    assert!(store.progress(&id, &token, progress(1.0, 2.0)).is_err());
    let said: Vec<Value> = tap
        .heard()
        .into_iter()
        .filter(|(event, p)| event == "chat-event" && p["event"]["type"] == "octiq_job_interrupted")
        .map(|(_, p)| p["event"].clone())
        .collect();
    assert_eq!(said.len(), 1, "{:?}", tap.heard());
    assert_eq!(said[0]["job_ids"], json!([id]));
    // On disk too.
    let saved: Value =
        serde_json::from_slice(&std::fs::read(dir.join("jobs.json")).unwrap()).unwrap();
    assert_eq!(saved[&id]["status"], "interrupted");
}

#[test]
fn a_jobs_file_that_cannot_be_read_is_an_error_never_an_empty_store_and_is_not_written_over() {
    // What review 1's store probe did: a jobs file that is there and is not
    // JSON. Read as an empty store, the page listed no jobs and a start was
    // answered with a job no write would ever keep.
    let dir = TestDir::new("jobs");
    let path = dir.join("jobs.json");
    let corrupt = b"{\"a\": {\"id\": \"a\", not json";
    std::fs::write(&path, corrupt).unwrap();
    let store = store_at(&dir);
    let chat = chat();

    let listed = store.list(Some(&chat)).unwrap_err();
    assert!(listed.contains("could not read its jobs file"), "{listed}");
    assert!(store.list(None).is_err(), "every chat's list too");
    let started = store
        .start(
            &chat,
            serde_json::from_value(json!({ "label": "render", "command": "sleep 1" })).unwrap(),
        )
        .unwrap_err();
    assert!(
        started.contains("could not read its jobs file"),
        "{started}"
    );
    let registered = store
        .register(
            &chat,
            serde_json::from_value(json!({ "label": "render", "pid": std::process::id() }))
                .unwrap(),
        )
        .unwrap_err();
    assert!(
        registered.contains("could not read its jobs file"),
        "{registered}"
    );
    assert!(!store.has_running(&chat));
    assert!(!store.owes(), "nothing was taken that would owe a save");
    store.settle().unwrap();
    store.look(&|_| false);
    assert_eq!(
        std::fs::read(&path).unwrap(),
        corrupt,
        "the file is as it was"
    );
    // A restart over the same file says the same.
    assert!(store_at(&dir).list(Some(&chat)).is_err());
}

#[test]
fn a_registered_pid_that_exits_ends_its_job_with_no_exit_code_and_its_log_is_read() {
    let dir = TestDir::new("jobs");
    let store = store_at(&dir);
    let chat = chat();
    let log = dir.join("render.log");
    std::fs::write(&log, "Rendered 1/90, earlier\n").unwrap();
    let registered = store
        .register(
            &chat,
            serde_json::from_value(json!({
                "label": "remotion", "pid": 4242, "logFile": log, "pattern": "remotion",
            }))
            .unwrap(),
        )
        .unwrap();
    assert_eq!(registered["source"], "registered");
    // What the log held before is not this job's progress.
    store.look(&|_| true);
    assert!(job_of(&store, &chat).get("done").is_none());
    std::fs::write(
        &log,
        "Rendered 1/90, earlier\nRendered 45/90, time remaining: 3s\n",
    )
    .unwrap();
    std::thread::sleep(EMIT_EVERY);
    store.look(&|_| true);
    let job = job_of(&store, &chat);
    assert_eq!(
        (&job["done"], &job["total"], &job["phase"]),
        (&json!(45.0), &json!(90.0), &json!("Rendering"))
    );
    store.look(&|pid| pid != 4242);
    let job = job_of(&store, &chat);
    assert_eq!(job["status"], "ended");
    assert_eq!(job["exitCode"], Value::Null);
    assert!(job["reason"]
        .as_str()
        .unwrap()
        .contains("exit code is unknown"));
    assert_eq!(
        store.inner.lock().unwrap().jobs[registered["id"].as_str().unwrap()].wake_turn,
        Wake::Owed
    );

    for bad in [
        json!({ "label": "x", "pid": 0 }),
        json!({ "label": " ", "pid": 7 }),
        json!({ "label": "x", "pid": 7, "logFile": "relative.log" }),
        json!({ "label": "x", "pid": 7, "pattern": "x264" }),
    ] {
        assert!(
            store
                .register(&chat, serde_json::from_value(bad.clone()).unwrap())
                .is_err(),
            "{bad}"
        );
    }
}

#[test]
fn a_progress_file_is_read_whole_as_it_is_rewritten() {
    let dir = TestDir::new("jobs");
    let store = store_at(&dir);
    let chat = chat();
    let file = dir.join("progress.json");
    store
        .register(
            &chat,
            serde_json::from_value(json!({ "label": "images", "pid": 77, "progressFile": file }))
                .unwrap(),
        )
        .unwrap();
    std::fs::write(&file, r#"{"done":3,"total":8,"phase":"Generating"}"#).unwrap();
    store.look(&|_| true);
    let job = job_of(&store, &chat);
    assert_eq!(
        (&job["done"], &job["total"], &job["unit"]),
        (&json!(3.0), &json!(8.0), &json!("items"))
    );
    // Caught half-written: the last whole reading stands.
    std::fs::write(&file, r#"{"done":4,"to"#).unwrap();
    std::thread::sleep(EMIT_EVERY);
    store.look(&|_| true);
    assert_eq!(job_of(&store, &chat)["done"], json!(3.0));
}

#[test]
fn a_wrapper_that_goes_without_an_end_interrupts_its_job() {
    let dir = TestDir::new("jobs");
    let store = store_at(&dir);
    let chat = chat();
    store
        .start(
            &chat,
            serde_json::from_value(json!({ "label": "x", "wrapperPid": 991 })).unwrap(),
        )
        .unwrap();
    store.look(&|pid| pid != 991);
    let job = job_of(&store, &chat);
    assert_eq!(job["status"], "interrupted");
    assert!(job["reason"]
        .as_str()
        .unwrap()
        .contains("octiq-job stopped"));
}

/// A manager with this store and a stand-in agent between turns, whose
/// every input is kept.
fn manager_with(store: Store) -> Arc<ChatManager> {
    let mut manager = ChatManager::default();
    manager.jobs = store;
    Arc::new(manager)
}

fn wake_lines(chat: &str, turn_id: &str) -> usize {
    crate::transcript::since(chat, 0)
        .into_iter()
        .filter(|item| item.event["type"] == "user" && item.event["uuid"] == turn_id)
        .count()
}

#[test]
fn a_job_that_ends_wakes_its_agent_once_across_passes_and_a_restart() {
    let dir = TestDir::new("jobs");
    let chat = chat();
    let manager = manager_with(store_at(&dir));
    let (_child, heard) = manager.test_hold_heard(&chat, ChatAgent::Claude, false);
    let (id, token) = start(&manager.jobs, &chat, true);
    manager.jobs.end(&id, &token, end(Some(1))).unwrap();
    deliver_wakes(&manager);
    deliver_wakes(&manager);
    let turn_id = format!("{WAKE_PREFIX}{id}");
    assert_eq!(wake_lines(&chat, &turn_id), 1);
    let saved: Value =
        serde_json::from_slice(&std::fs::read(dir.join("jobs.json")).unwrap()).unwrap();
    assert_eq!(saved[&id]["wakeTurn"], "told");

    // A server that restarts before it could note the wake as told finds it
    // in the record, and sends nothing.
    manager
        .jobs
        .inner
        .lock()
        .unwrap()
        .jobs
        .get_mut(&id)
        .unwrap()
        .wake_turn = Wake::Owed;
    let mut inner = manager.jobs.inner.lock().unwrap();
    manager.jobs.save(&mut inner);
    drop(inner);
    let restarted = manager_with(store_at(&dir));
    restarted.test_hold(&chat, ChatAgent::Claude, false);
    deliver_wakes(&restarted);
    assert_eq!(wake_lines(&chat, &turn_id), 1);
    assert_eq!(
        restarted.jobs.inner.lock().unwrap().jobs[&id].wake_turn,
        Wake::Told
    );

    manager.test_finish(&chat);
    let written: Vec<String> = heard
        .lines()
        .map_while(Result::ok)
        .filter(|line| line.starts_with('{'))
        .collect();
    assert_eq!(written.len(), 1, "{written:?}");
    let text = written[0].clone();
    assert!(
        text.contains("[OctiqFlow job ended]") && text.contains("render"),
        "{text}"
    );
    assert!(
        text.contains("failed: exit code 1") && text.contains("3/3"),
        "{text}"
    );
}

#[test]
fn a_wake_waits_behind_a_running_turn_and_none_is_sent_when_none_was_asked() {
    let dir = TestDir::new("jobs");
    let chat = chat();
    let manager = manager_with(store_at(&dir));
    manager.test_hold(&chat, ChatAgent::Claude, true);
    let (id, token) = start(&manager.jobs, &chat, true);
    manager.jobs.end(&id, &token, end(Some(0))).unwrap();
    deliver_wakes(&manager);
    let turn_id = format!("{WAKE_PREFIX}{id}");
    let turns = crate::agent_chat::host_turns(&manager, &chat, &turn_id, None).unwrap();
    assert_eq!(
        turns.get(&turn_id),
        Some(&crate::agent_chat::HostTurn::Handed)
    );
    assert!(
        manager.has_queued_turns(&chat),
        "queued behind the turn in flight"
    );

    let (quiet, token) = start(&manager.jobs, &chat, false);
    manager.jobs.end(&quiet, &token, end(Some(0))).unwrap();
    deliver_wakes(&manager);
    assert_eq!(wake_lines(&chat, &format!("{WAKE_PREFIX}{quiet}")), 0);
    manager.test_end(&chat);
}

/// A chat the index lists, as every chat the person can open is.
fn listed_chat() -> String {
    let key = chat();
    crate::chat_index::upsert(
        serde_json::from_value(json!({
            "id": key.strip_prefix("chat:").unwrap(), "projectId": "p1", "title": "a chat", "updatedAt": 100,
        }))
        .unwrap(),
    )
    .unwrap();
    key
}

#[test]
fn a_chat_that_is_gone_is_not_woken_and_its_wake_is_not_owed_for_ever() {
    let dir = TestDir::new("jobs");
    let chat = chat();
    let manager = manager_with(store_at(&dir));
    let (id, token) = start(&manager.jobs, &chat, true);
    manager.jobs.end(&id, &token, end(Some(0))).unwrap();
    deliver_wakes(&manager);
    assert_eq!(
        manager.jobs.inner.lock().unwrap().jobs[&id].wake_turn,
        Wake::Told
    );
    assert_eq!(wake_lines(&chat, &format!("{WAKE_PREFIX}{id}")), 0);
}

#[test]
fn a_chat_with_no_process_and_nothing_to_start_it_from_is_woken_later() {
    let dir = TestDir::new("jobs");
    let chat = listed_chat();
    let manager = manager_with(store_at(&dir));
    let (id, token) = start(&manager.jobs, &chat, true);
    manager.jobs.end(&id, &token, end(Some(0))).unwrap();
    deliver_wakes(&manager);
    assert_eq!(
        manager.jobs.inner.lock().unwrap().jobs[&id].wake_turn,
        Wake::Owed
    );
    // It runs again: the next pass hands the wake over.
    manager.test_hold(&chat, ChatAgent::Claude, false);
    deliver_wakes(&manager);
    assert_eq!(
        manager.jobs.inner.lock().unwrap().jobs[&id].wake_turn,
        Wake::Told
    );
    assert_eq!(wake_lines(&chat, &format!("{WAKE_PREFIX}{id}")), 1);
    manager.test_end(&chat);
}

/// The watcher runs every second. A wake owed to a chat that is not running
/// and cannot be started read the chat's whole record, under the lock every
/// chat shares, on each of those passes, to answer "later" again. Its
/// record is read again once something it depends on moved.
#[test]
fn a_wake_no_chat_can_take_is_not_read_for_again_until_something_moves() {
    let dir = TestDir::new("jobs");
    let chat = listed_chat();
    crate::transcript::append(&chat, &json!({"type":"user"})).unwrap();
    let manager = manager_with(store_at(&dir));
    let (id, token) = start(&manager.jobs, &chat, true);
    manager.jobs.end(&id, &token, end(Some(0))).unwrap();
    let walks = || crate::transcript::WALKS.with(|walks| walks.get());
    deliver_wakes(&manager);
    let once = walks();
    deliver_wakes(&manager);
    deliver_wakes(&manager);
    assert_eq!(walks(), once, "nothing moved, nothing read");

    // The record grew: asked again, and still later.
    crate::transcript::append(&chat, &json!({"type":"user"})).unwrap();
    deliver_wakes(&manager);
    assert!(walks() > once);
    assert_eq!(
        manager.jobs.inner.lock().unwrap().jobs[&id].wake_turn,
        Wake::Owed
    );

    // The chat runs: handed over on the next pass.
    manager.test_hold(&chat, ChatAgent::Claude, false);
    deliver_wakes(&manager);
    assert_eq!(wake_lines(&chat, &format!("{WAKE_PREFIX}{id}")), 1);
    manager.test_end(&chat);
}

#[test]
fn a_settled_workers_job_wakes_its_coordinator_with_the_task_named() {
    use crate::orchestration::tests::{run, running_worker, settled_worker};
    let store = Arc::new(crate::orchestration::OrchestrationStore::default());
    let live = running_worker(&store, &run(&store));
    let settled = settled_worker(&store, &run(&store), None);
    let (to, about) = wake_target(&store, &live.worker_chat_key).unwrap();
    assert_eq!((to.as_str(), about), (live.worker_chat_key.as_str(), None));
    let (to, about) = wake_target(&store, &settled.worker_chat_key).unwrap();
    assert_eq!(to, "chat:master");
    let about = about.unwrap();
    assert!(
        about.contains(&settled.task_id) && about.contains("settled"),
        "{about}"
    );
    let mine = chat();
    assert_eq!(wake_target(&store, &mine).unwrap(), (mine.clone(), None));
}

#[test]
fn the_launcher_runs_the_server_binary_that_wrote_it() {
    assert_eq!(
        sh_launcher("/opt/octiq/octiq-server", false),
        "#!/bin/sh\n# Written by OctiqFlow: octiq-job, run by the server that wrote it.\nexec '/opt/octiq/octiq-server' job \"$@\"\n"
    );
    assert!(sh_launcher("/it's/octiq-server", false).contains("exec '/it'\\''s/octiq-server' job"));
    assert!(sh_launcher("C:\\Users\\Dev\\octiq-server.exe", true)
        .contains("exec '/c/Users/Dev/octiq-server.exe' job"));
    assert_eq!(
        cmd_launcher("C:\\Program Files\\octiq-server.exe"),
        "@echo off\r\nrem Written by OctiqFlow: octiq-job, run by the server that wrote it.\r\n\"C:\\Program Files\\octiq-server.exe\" job %*\r\n"
    );
    let env = agent_env("chat:a", Some("/usr/bin".into()));
    let get = |name: &str| env.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone());
    let launcher = get("OCTIQ_JOB").unwrap();
    assert!(launcher.ends_with("octiq-job"));
    assert!(std::path::Path::new(&launcher).is_file());
    assert_eq!(get("OCTIQ_JOB_SESSION").as_deref(), Some("chat:a"));
    let dir = std::path::Path::new(&launcher)
        .parent()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(get("PATH").unwrap().starts_with(&dir) && get("PATH").unwrap().ends_with("/usr/bin"));
}

#[test]
fn a_wake_turns_first_line_names_the_job_in_one_line_of_json_and_says_the_same_every_try() {
    let dir = TestDir::new("jobs");
    let chat = chat();
    let store = store_at(&dir);
    let label = "render · \"final\"\ncut";
    let open = |code: Option<i32>| {
        let (job, token) = store
            .start(
                &chat,
                serde_json::from_value(json!({ "label": label, "wake": true })).unwrap(),
            )
            .unwrap();
        let id = job["id"].as_str().unwrap().to_string();
        store.end(&id, &token, end(code)).unwrap();
        id
    };
    for (code, status, exit) in [
        (Some(0), "done", json!(0)),
        (Some(3), "failed", json!(3)),
        (None, "failed", Value::Null),
    ] {
        let id = open(code);
        let job = store.inner.lock().unwrap().jobs[&id].clone();
        let text = wake_text(&job, None);
        assert_eq!(text, wake_text(&job, None), "every try says the same");
        let (first, rest) = text.split_once('\n').unwrap();
        let facts = first
            .strip_prefix("[OctiqFlow job ended] ")
            .unwrap_or_else(|| panic!("{first}"));
        let facts: Value = serde_json::from_str(facts).unwrap();
        assert_eq!(
            facts,
            json!({ "id": id, "label": job.label, "status": status, "exitCode": exit })
        );
        assert_eq!(facts.as_object().unwrap().len(), 4);
        assert!(
            first.starts_with(&format!("{WAKE_TAG} {{\"id\":")),
            "{first}"
        );
        assert!(rest.starts_with("The job \"render"), "{rest}");
    }
    let mut interrupted = store
        .inner
        .lock()
        .unwrap()
        .jobs
        .values()
        .next()
        .unwrap()
        .clone();
    // The store makes a label one line, but a newline that reached the job
    // some other way is escaped by serde and still leaves one line of JSON.
    assert_eq!(interrupted.label, "render · \"final\" cut");
    interrupted.label = label.to_string();
    interrupted.status = Status::Interrupted;
    interrupted.exit_code = None;
    let text = wake_text(&interrupted, None);
    let first = text.lines().next().unwrap();
    assert!(
        first.ends_with(
            ",\"label\":\"render · \\\"final\\\"\\ncut\",\"status\":\"interrupted\",\"exitCode\":null}"
        ),
        "{first}"
    );
    let facts: Value =
        serde_json::from_str(first.strip_prefix(WAKE_TAG).unwrap().trim_start()).unwrap();
    assert_eq!(facts["label"], label);
}

/// Review 1, H2: a wake whose receipt is in the chat's record, read by a
/// server that cannot read that record. It used to read as "never handed
/// over" (the reader turned the open's error into an empty record) and the
/// wake was handed over a second time. It stays owed while the record
/// cannot be read, and once it can, the receipt is found and nothing is
/// sent. Unix only: the record is made unreadable by its mode. Skipped for
/// a user permissions do not bind (root).
#[cfg(unix)]
#[test]
fn a_wake_whose_record_cannot_be_read_stays_owed_and_is_never_handed_over_twice() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TestDir::new("jobs");
    let chat = chat();
    let manager = manager_with(store_at(&dir));
    let (_child, heard) = manager.test_hold_heard(&chat, ChatAgent::Claude, false);
    let (id, token) = start(&manager.jobs, &chat, true);
    manager.jobs.end(&id, &token, end(Some(0))).unwrap();
    deliver_wakes(&manager);
    let turn_id = format!("{WAKE_PREFIX}{id}");
    assert_eq!(wake_lines(&chat, &turn_id), 1);

    // The note that it was told did not reach the file, and the server
    // restarts: the record is the only receipt.
    manager
        .jobs
        .inner
        .lock()
        .unwrap()
        .jobs
        .get_mut(&id)
        .unwrap()
        .wake_turn = Wake::Owed;
    let mut inner = manager.jobs.inner.lock().unwrap();
    manager.jobs.save(&mut inner);
    drop(inner);
    let restarted = manager_with(store_at(&dir));
    let (_again, heard_again) = restarted.test_hold_heard(&chat, ChatAgent::Claude, false);

    let record = crate::transcript::path_for(&chat).unwrap();
    struct Restore(std::path::PathBuf);
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o600));
        }
    }
    let restore = Restore(record.clone());
    std::fs::set_permissions(&record, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::File::open(&record).is_ok() {
        eprintln!("skipped: this user reads a file whose mode refuses it (root)");
        return;
    }
    assert!(
        crate::agent_chat::host_turns(&restarted, &chat, &turn_id, None).is_err(),
        "an unreadable record is an error, never an empty one"
    );
    deliver_wakes(&restarted);
    deliver_wakes(&restarted);
    assert_eq!(
        restarted.jobs.inner.lock().unwrap().jobs[&id].wake_turn,
        Wake::Owed,
        "owed while the record cannot say"
    );

    drop(restore);
    deliver_wakes(&restarted);
    assert_eq!(
        wake_lines(&chat, &turn_id),
        1,
        "no second turn in the record"
    );
    assert_eq!(
        restarted.jobs.inner.lock().unwrap().jobs[&id].wake_turn,
        Wake::Told,
        "the receipt was found"
    );

    let written = |manager: &ChatManager, heard: std::io::BufReader<std::process::ChildStdout>| {
        manager.test_finish(&chat);
        heard
            .lines()
            .map_while(Result::ok)
            .filter(|line| line.starts_with('{'))
            .count()
    };
    assert_eq!(
        written(&manager, heard),
        1,
        "the first server handed it over"
    );
    assert_eq!(
        written(&restarted, heard_again),
        0,
        "the restarted server sent nothing"
    );
}

/// A stand-in wrapper: this test binary run again, which `proc_identity`
/// takes for a wrapper as it takes `octiq-server job` live.
fn stand_in_wrapper() -> std::process::Child {
    crate::agent_chat::stand_in::still()
        .spawn()
        .expect("a stand-in")
}

fn start_wrapped(store: &Store, chat: &str, pid: u32) -> String {
    let (job, _token) = store
        .start(
            chat,
            serde_json::from_value(json!({
                "label": "dev server", "command": "pnpm dev", "wrapperPid": pid,
            }))
            .unwrap(),
        )
        .unwrap();
    job["id"].as_str().unwrap().to_string()
}

fn still_running(child: &mut std::process::Child) -> bool {
    child.try_wait().unwrap().is_none()
}

/// The loss this prevents: a completed or deleted chat leaves its dev
/// server running for days, and its end starts the finished chat again.
/// Another chat's wrapper and a registered process are not the chat's to end.
#[test]
fn a_chat_that_ends_ends_its_own_wrappers_with_their_wake_off_and_nothing_else() {
    let dir = TestDir::new("jobs");
    let store = store_at(&dir);
    let (chat, other_chat) = (chat(), chat());
    let mut own = stand_in_wrapper();
    let mut others = stand_in_wrapper();
    let mut registered = stand_in_wrapper();
    let id = start_wrapped(&store, &chat, own.id());
    start_wrapped(&store, &other_chat, others.id());
    store
        .register(
            &chat,
            serde_json::from_value(json!({ "label": "watch", "pid": registered.id() })).unwrap(),
        )
        .unwrap();

    assert_eq!(store.stop_chat(&chat, "the chat was completed"), 1);

    let ended = own.wait().unwrap();
    assert!(!ended.success(), "the chat's wrapper was ended");
    assert!(still_running(&mut others), "another chat's wrapper runs on");
    assert!(
        still_running(&mut registered),
        "a registered process runs on"
    );
    let job = store
        .list(Some(&chat))
        .unwrap()
        .into_iter()
        .find(|job| job["id"] == id.as_str())
        .unwrap();
    assert_eq!(job["wake"], false);
    assert_eq!(job["reason"], "the chat was completed");
    // Its end, when the pid watch sees the wrapper gone, owes no wake and
    // keeps the reason it was ended for.
    store.look(&crate::job_spool::process_alive);
    let inner = store.inner.lock().unwrap();
    assert_eq!(inner.jobs[&id].wake_turn, Wake::None);
    assert_eq!(
        inner.jobs[&id].reason.as_deref(),
        Some("the chat was completed")
    );
    drop(inner);
    for child in [&mut others, &mut registered] {
        child.kill().unwrap();
        child.wait().unwrap();
    }
}

/// The loss this prevents: a restart forgets a wrapper that is still
/// running, and its record is dropped a week later while the command runs
/// on (a dev server left for seven days, 2026-12-10). One whose wrapper is
/// gone is dropped as before.
#[test]
fn a_wrapper_a_restart_left_running_is_kept_past_the_week_and_its_chat_still_ends_it() {
    let dir = TestDir::new("jobs");
    let chat = chat();
    let mut alive = stand_in_wrapper();
    let mut gone = stand_in_wrapper();
    let (alive_id, gone_id) = {
        let store = store_at(&dir);
        (
            start_wrapped(&store, &chat, alive.id()),
            start_wrapped(&store, &chat, gone.id()),
        )
    };
    gone.kill().unwrap();
    gone.wait().unwrap();
    // Restarted once (both interrupted), then again more than a week later.
    drop(store_at(&dir));
    let path = dir.join("jobs.json");
    let mut file: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let long_ago = now_ms() - KEEP_MS - 60_000;
    for id in [&alive_id, &gone_id] {
        assert_eq!(file[id]["status"], "interrupted");
        file[id]["endedAt"] = json!(long_ago);
    }
    std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
    let store = store_at(&dir);
    let kept: Vec<String> = store
        .list(Some(&chat))
        .unwrap()
        .into_iter()
        .map(|job| job["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        kept,
        vec![alive_id],
        "only the wrapper still running is kept"
    );

    assert_eq!(store.stop_chat(&chat, "the chat was deleted"), 1);
    assert!(!alive.wait().unwrap().success(), "its chat ended it");
}
