//! A scheduled turn from the hook to the chat: who may schedule, what survives
//! a restart, and what the turn runs as when it fires. The provider's command
//! line is replaced by a shell stand-in (`launch_seam`), so no agent CLI runs.
use std::sync::Arc;

use serde_json::{json, Value};

use super::super::*;
use crate::dispatch::{dispatch, sweep_scheduled_turns, Services};
use crate::outcome::ReasonClass;
use crate::test_dir::TestDir;

const MINUTE: i64 = 60_000;

struct World {
    svc: Services,
    _roster: crate::team::TestTeamPath,
    _process: crate::profile::Started,
    home: TestDir,
}

impl World {
    fn new() -> Self {
        let home = TestDir::new("scheduled-delivery").canonicalized();
        let process = crate::profile::started_in(&home);
        let roster = crate::team::use_test_path(crate::profile::profile_dir().join("team.json"));
        let svc = services(&home);
        Self {
            svc,
            _roster: roster,
            _process: process,
            home,
        }
    }

    /// The server again: every store read from the profile, no process.
    fn restart(&mut self) {
        for key in self.svc.chats.scheduled.chats() {
            let _ = end_process(&self.svc.chats, &key);
        }
        self.svc = services(&self.home);
    }

    fn folder(&self, name: &str) -> String {
        let path = self.home.join(name);
        std::fs::create_dir_all(&path).unwrap();
        path.to_string_lossy().into_owned()
    }

    /// A listed chat whose row holds `over` on top of a whole record.
    fn chat(&self, over: Value) -> String {
        let id = format!("sched-{}", uuid::Uuid::new_v4().simple());
        self.row(&id, 100, over);
        format!("chat:{id}")
    }

    fn row(&self, id: &str, updated: i64, over: Value) {
        let mut row = json!({
            "id": id, "projectId": "project", "updatedAt": updated, "cwd": self.folder("tree"),
            "modelId": "claude:sonnet", "access": "read", "effort": "low", "sessionId": "s-1",
        });
        for (field, value) in over.as_object().unwrap() {
            row[field] = value.clone();
        }
        crate::chat_index::upsert(serde_json::from_value(row).unwrap()).unwrap();
    }

    /// The chat's own agent scheduling a turn a minute after `now`.
    fn schedule(&self, key: &str, now: i64) -> String {
        let answer = scheduled_turn_call(
            &self.svc.chats,
            key,
            key,
            "schedule",
            &json!({ "message": "look at the build", "inMinutes": 1 }),
            now,
        )
        .unwrap();
        answer["id"].as_str().unwrap().to_string()
    }

    fn sweep(&self, now: i64) {
        launch_seam::set("cat > /dev/null".into());
        sweep_scheduled_turns(&self.svc, now);
        let _ = launch_seam::take();
    }

    fn waiting(&self, key: &str) -> usize {
        self.svc.chats.scheduled.pending(Some(key)).unwrap().len()
    }
}

fn services(home: &std::path::Path) -> Services {
    let mut svc = Services::at_profile();
    svc.workspaces = Arc::new(crate::workspaces::WorkspaceState::with_projects(vec![
        serde_json::from_value(json!({
            "id": "project", "name": "Project", "primary_path": home,
        }))
        .unwrap(),
    ]));
    svc
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn events(key: &str, kind: &str) -> Vec<Value> {
    crate::transcript::since(key, 0)
        .into_iter()
        .map(|recorded| recorded.event)
        .filter(|event| event["type"] == kind)
        .collect()
}

/// The scheduled turns the chat's record holds, by their words.
fn delivered(key: &str) -> Vec<String> {
    events(key, "user")
        .into_iter()
        .filter_map(|event| {
            event["message"]["content"][0]["text"]
                .as_str()
                .map(str::to_string)
        })
        .filter(|text| text.starts_with("[OctiqFlow scheduled turn]"))
        .collect()
}

#[test]
fn a_turn_scheduled_before_a_restart_fires_once_at_its_time() {
    let mut w = World::new();
    let key = w.chat(json!({}));
    let at = now();
    w.schedule(&key, at);
    w.restart();
    w.sweep(at + MINUTE - 1);
    assert!(delivered(&key).is_empty(), "not before its time");
    w.sweep(at + MINUTE);
    let said = delivered(&key);
    assert_eq!(said.len(), 1);
    assert!(said[0].ends_with("look at the build"), "{}", said[0]);
    assert!(!said[0].contains("It is late"), "{}", said[0]);
    assert_eq!(w.waiting(&key), 0);
    w.sweep(at + 2 * MINUTE);
    assert_eq!(delivered(&key).len(), 1);
    end_process(&w.svc.chats, &key).unwrap();
}

#[test]
fn a_turn_missed_while_down_says_how_late_it_is() {
    let mut w = World::new();
    let key = w.chat(json!({}));
    let at = now();
    w.schedule(&key, at);
    w.restart();
    w.sweep(at + MINUTE + 3 * 60 * MINUTE);
    let said = delivered(&key);
    assert_eq!(said.len(), 1);
    assert!(
        said[0].contains("It is late: it was due 3 hours ago."),
        "{}",
        said[0]
    );
    end_process(&w.svc.chats, &key).unwrap();
}

/// A crash between marking it and sending it: it is sent. A crash after it
/// was written and before the schedule forgot it: it is not sent again.
#[test]
fn a_claimed_turn_is_delivered_exactly_once_across_restarts() {
    let mut w = World::new();
    let key = w.chat(json!({}));
    let at = now();
    w.schedule(&key, at);
    assert_eq!(
        w.svc.chats.scheduled.claim_due(at + MINUTE).unwrap().len(),
        1
    );
    let file = crate::profile::profile_dir().join("scheduled-turns.json");
    let claimed = std::fs::read(&file).unwrap();
    w.restart();
    w.sweep(at + MINUTE);
    assert_eq!(delivered(&key).len(), 1);
    // As if the server died before the removal reached the disk.
    end_process(&w.svc.chats, &key).unwrap();
    std::fs::write(&file, claimed).unwrap();
    w.restart();
    assert_eq!(w.waiting(&key), 1);
    w.sweep(at + 2 * MINUTE);
    assert_eq!(delivered(&key).len(), 1);
    assert_eq!(w.waiting(&key), 0);
}

#[test]
fn a_turn_runs_as_the_chat_is_recorded_when_it_fires() {
    let w = World::new();
    let key = w.chat(json!({}));
    let at = now();
    w.schedule(&key, at);
    let next = w.folder("elsewhere");
    w.row(
        key.strip_prefix("chat:").unwrap(),
        200,
        json!({ "access": "edits", "modelId": "claude:opus", "effort": "high", "cwd": next }),
    );
    w.sweep(at + MINUTE);
    let started = w
        .svc
        .chats
        .start_context(&key)
        .expect("the agent was started");
    assert_eq!(started.access, Some(Access::Edits));
    assert_eq!(started.model.as_deref(), Some("opus"));
    assert_eq!(started.effort.as_deref(), Some("high"));
    assert_eq!(started.cwd, next);
    end_process(&w.svc.chats, &key).unwrap();
}

/// A page would have to hand the history over; the host does it itself.
#[test]
fn a_chat_whose_provider_changed_still_gets_the_turn_with_its_history() {
    let w = World::new();
    let key = w.chat(json!({}));
    let at = now();
    w.schedule(&key, at);
    w.sweep(at + MINUTE);
    end_process(&w.svc.chats, &key).unwrap();
    w.schedule(&key, at + 2 * MINUTE);
    w.row(
        key.strip_prefix("chat:").unwrap(),
        200,
        json!({ "modelId": "codex:sol", "sessionId": null }),
    );
    let _ = start_seam::take();
    w.sweep(at + 3 * MINUTE);
    let plan = start_seam::take().expect("a start was planned");
    assert_eq!(plan.agent, ChatAgent::Codex);
    assert_eq!(plan.resume, None);
    let prompt = plan.prompt.unwrap();
    assert!(prompt.contains("look at the build"), "{prompt}");
    assert!(
        prompt.matches("[OctiqFlow scheduled turn]").count() >= 2,
        "{prompt}"
    );
    let _ = end_process(&w.svc.chats, &key);
}

/// The agent wrote the words, so no reader of the history may say the person
/// did: not from the host's envelope, and not from the provider's echo of it.
#[test]
fn a_delivered_turn_is_never_read_back_as_the_persons() {
    let w = World::new();
    let key = w.chat(json!({}));
    let at = now();
    let id = w.schedule(&key, at);
    w.sweep(at + MINUTE);
    end_process(&w.svc.chats, &key).unwrap();
    let envelope = events(&key, "user").remove(0);
    assert_eq!(envelope["octiq_origin"], "scheduled");
    assert_eq!(envelope["octiq_scheduled_by"], key.as_str());

    // Claude's echo carries the words and no host mark but the turn's id.
    let mut echo = json!({
        "type": "user", "uuid": "claude-own", "isReplay": true,
        "message": envelope["message"].clone(),
    });
    stamp_user_turn_id(
        &mut echo,
        ChatAgent::Claude,
        Some(&format!("{}{id}", crate::scheduled_turns::TURN_PREFIX)),
    );
    for line in [&envelope, &echo] {
        let read = crate::conversation_tools::entries(line, false).remove(0);
        assert_eq!(
            (read.role.as_str(), read.speaker.as_str()),
            ("system", "Scheduled turn")
        );
    }

    // A person's own turn reads as it did, even one that quotes the tag.
    let own = durable_user_event("user-1", "[OctiqFlow scheduled turn] what is this?", &[]);
    assert!(own.get("octiq_origin").is_none());
    let read = crate::conversation_tools::entries(&own, false).remove(0);
    assert_eq!(
        (read.role.as_str(), read.speaker.as_str()),
        ("user", "User")
    );
}

/// Never an interruption: a chat in the middle of a turn keeps it for later.
#[test]
fn a_busy_chat_queues_the_turn() {
    let w = World::new();
    let key = w.chat(json!({}));
    w.svc.chats.test_launch(&key);
    w.svc.chats.test_busy(&key, true);
    let at = now();
    w.schedule(&key, at);
    w.sweep(at + MINUTE);
    assert!(w.svc.chats.has_queued_turns(&key));
    assert_eq!(delivered(&key).len(), 1);
    assert_eq!(w.waiting(&key), 0);
    w.svc.chats.test_end(&key);
}

#[test]
fn a_cancelled_turn_is_not_sent_even_after_it_was_claimed() {
    let w = World::new();
    let key = w.chat(json!({}));
    w.svc.chats.test_launch(&key);
    let at = now();
    w.schedule(&key, at);
    let claimed = w.svc.chats.scheduled.claim_due(at + MINUTE).unwrap();
    cancel_scheduled_turns(&w.svc.chats, &key, "the chat was completed");
    let refused = send_turn(
        w.svc.chats.clone(),
        key.clone(),
        "late".into(),
        None,
        None,
        Some(claimed[0].turn_id()),
    )
    .map(|_| ())
    .unwrap_err();
    assert!(refused.contains("cancelled"), "{refused}");
    assert!(events(&key, "user").is_empty());
    w.svc.chats.test_end(&key);
}

#[test]
fn the_person_the_agent_and_the_trash_each_remove_it_and_say_so() {
    let w = World::new();
    let key = w.chat(json!({}));
    let at = now();
    let said = || -> Vec<String> {
        events(&key, "octiq_scheduled_turn_cancelled")
            .iter()
            .map(|event| event["text"].as_str().unwrap().to_string())
            .collect()
    };

    let id = w.schedule(&key, at);
    dispatch(
        &w.svc,
        "scheduled_turn_cancel",
        json!({ "key": key, "id": id }),
    )
    .unwrap();
    assert_eq!(w.waiting(&key), 0);
    assert!(
        said()[0].ends_with("cancelled: cancelled by you."),
        "{:?}",
        said()
    );

    let id = w.schedule(&key, at);
    scheduled_turn_call(&w.svc.chats, &key, &key, "cancel", &json!({ "id": id }), at).unwrap();
    assert_eq!(w.waiting(&key), 0);
    assert!(said()[1].contains("by the agent"), "{:?}", said());

    w.schedule(&key, at);
    let short = key.strip_prefix("chat:").unwrap();
    dispatch(
        &w.svc,
        "chat_index_remove",
        json!({ "id": short, "key": key }),
    )
    .unwrap();
    assert_eq!(w.waiting(&key), 0);
    assert!(said()[2].contains("the chat was deleted"), "{:?}", said());
    w.sweep(at + MINUTE);
    assert!(delivered(&key).is_empty());
}

#[test]
fn a_removed_folder_cancels_before_the_time_comes() {
    let w = World::new();
    let gone = w.folder("gone");
    let key = w.chat(json!({ "cwd": gone }));
    let at = now();
    w.schedule(&key, at);
    w.sweep(at);
    assert_eq!(w.waiting(&key), 1, "the folder is still there");
    std::fs::remove_dir(&gone).unwrap();
    w.sweep(at);
    assert_eq!(w.waiting(&key), 0);
    let said = events(&key, "octiq_scheduled_turn_cancelled");
    assert!(said[0]["text"]
        .as_str()
        .unwrap()
        .contains("folder was removed"));
}

/// A chat the host cannot start stays on the schedule, with the reason.
#[test]
fn a_start_that_is_refused_is_tried_again_later() {
    let w = World::new();
    let key = w.chat(json!({ "access": null }));
    let at = now();
    w.schedule(&key, at);
    w.sweep(at + MINUTE);
    let pending = w.svc.chats.scheduled.pending(Some(&key)).unwrap();
    assert_eq!(pending.len(), 1);
    let why = pending[0].last_error.clone().unwrap();
    assert!(why.contains("access level"), "{why}");
    assert!(delivered(&key).is_empty());
    w.row(key.strip_prefix("chat:").unwrap(), 200, json!({}));
    w.sweep(at + 3 * MINUTE);
    assert_eq!(delivered(&key).len(), 1);
    end_process(&w.svc.chats, &key).unwrap();
}

#[test]
fn workers_seats_and_unlisted_chats_cannot_schedule() {
    let w = World::new();
    let key = w.chat(json!({}));
    let seat = format!("{key}#second");
    let call = |chat: &str, session: &str| {
        scheduled_turn_call(
            &w.svc.chats,
            chat,
            session,
            "schedule",
            &json!({ "message": "again", "inMinutes": 5 }),
            now(),
        )
    };
    // A worker by the key it was given, whatever it is doing now.
    let worker = "chat:orch-worker";
    w.row("orch-worker", 100, json!({}));
    for (chat, session, what) in [
        (worker, worker, "worker"),
        (key.as_str(), seat.as_str(), "added agent"),
        ("chat:never-listed", "chat:never-listed", "chat list"),
    ] {
        let refused = call(chat, session).unwrap_err();
        assert_eq!(
            refused.outcome.reason_class,
            ReasonClass::ScopeRefused,
            "{chat}"
        );
        assert!(refused.message.contains(what), "{}", refused.message);
    }
    assert!(w.svc.chats.scheduled.pending(None).unwrap().is_empty());
    assert!(!crate::profile::profile_dir()
        .join("scheduled-turns.json")
        .exists());
    call(&key, &key).unwrap();
}

#[test]
fn the_time_is_one_of_an_offset_time_or_minutes() {
    let w = World::new();
    let key = w.chat(json!({}));
    let at = 1_800_000_000_000_i64;
    let call = |args: Value| scheduled_turn_call(&w.svc.chats, &key, &key, "schedule", &args, at);
    for args in [
        json!({ "message": "m" }),
        json!({ "message": "m", "inMinutes": 5, "at": "2027-01-15T08:05:00Z" }),
        json!({ "message": "m", "at": "2027-01-15T08:05:00" }),
        json!({ "message": "m", "at": "tomorrow" }),
        json!({ "message": "m", "inMinutes": 1.5 }),
        json!({ "message": "m", "inMinutes": i64::MAX }),
    ] {
        assert!(call(args.clone()).is_err(), "{args}");
    }
    // 2027-01-15T08:00:00Z is `at`; the offset is taken into account.
    call(json!({ "message": "m", "at": "2027-01-15T16:05:00+08:00" })).unwrap();
    assert_eq!(
        w.svc.chats.scheduled.pending(Some(&key)).unwrap()[0].run_at,
        at + 5 * MINUTE
    );
}

/// Permissions on the chat's record, or on the folder that holds it, put back
/// when it is dropped.
#[cfg(unix)]
struct Unwritable(std::path::PathBuf, u32);

#[cfg(unix)]
impl Unwritable {
    fn set(path: std::path::PathBuf, mode: u32, restored: u32) -> Self {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        Self(path, restored)
    }

    /// Nothing more can be appended to `key`'s record.
    fn record(key: &str) -> Self {
        record_chat_event(key, json!({ "type": "octiq_test" }));
        let file = format!("{}.jsonl", key.replace(':', "_"));
        Self::set(
            crate::transcript::chats_dir().unwrap().join(file),
            0o400,
            0o600,
        )
    }

    /// A line can be written and not confirmed: the folder cannot be synced.
    fn folder(key: &str) -> Self {
        record_chat_event(key, json!({ "type": "octiq_test" }));
        Self::set(crate::transcript::chats_dir().unwrap(), 0o300, 0o700)
    }
}

#[cfg(unix)]
impl Drop for Unwritable {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(self.1));
    }
}

#[cfg(unix)]
impl World {
    /// A sweep whose provider keeps what it is given.
    fn sweep_into(&self, now: i64, given: &std::path::Path) {
        launch_seam::set(format!("cat >> '{}'", given.display()));
        sweep_scheduled_turns(&self.svc, now);
        let _ = launch_seam::take();
    }
}

/// How many times the provider has been given the scheduled words, waiting
/// until it has `at_least` and then a moment for one too many.
#[cfg(unix)]
fn times_given(given: &std::path::Path, at_least: usize) -> usize {
    let count = || {
        std::fs::read_to_string(given)
            .unwrap_or_default()
            .matches("look at the build")
            .count()
    };
    for _ in 0..500 {
        if count() >= at_least {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    std::thread::sleep(std::time::Duration::from_millis(200));
    count()
}

/// Sent without a receipt, a crash would leave nothing to say it was sent,
/// and the restart would send it again.
#[cfg(unix)]
#[test]
fn a_new_process_is_given_nothing_until_the_receipt_is_written() {
    let w = World::new();
    let key = w.chat(json!({}));
    let at = now();
    w.schedule(&key, at);
    let given = w.home.join("given");
    let shut = Unwritable::record(&key);
    w.sweep_into(at + MINUTE, &given);
    assert_eq!(times_given(&given, 0), 0);
    let pending = w.svc.chats.scheduled.pending(Some(&key)).unwrap();
    assert_eq!(pending.len(), 1);
    let why = pending[0].last_error.clone().unwrap();
    assert!(why.contains("could not be saved"), "{why}");

    drop(shut);
    w.sweep_into(at + 3 * MINUTE, &given);
    assert_eq!(times_given(&given, 1), 1);
    assert_eq!(delivered(&key).len(), 1);
    assert_eq!(w.waiting(&key), 0);
    end_process(&w.svc.chats, &key).unwrap();
}

#[cfg(unix)]
#[test]
fn a_live_process_is_given_nothing_until_the_receipt_is_written() {
    let w = World::new();
    let key = w.chat(json!({}));
    let at = now();
    let given = w.home.join("given");
    w.schedule(&key, at);
    w.sweep_into(at + MINUTE, &given);
    assert_eq!(times_given(&given, 1), 1);
    w.svc.chats.test_busy(&key, false);

    w.schedule(&key, at + 2 * MINUTE);
    let shut = Unwritable::record(&key);
    w.sweep_into(at + 3 * MINUTE, &given);
    assert_eq!(times_given(&given, 1), 1);
    assert_eq!(w.waiting(&key), 1);

    drop(shut);
    w.sweep_into(at + 5 * MINUTE, &given);
    assert_eq!(times_given(&given, 2), 2);
    assert_eq!(delivered(&key).len(), 2);
    assert_eq!(w.waiting(&key), 0);
    end_process(&w.svc.chats, &key).unwrap();
}

#[cfg(unix)]
#[test]
fn a_busy_chat_queues_nothing_without_a_receipt() {
    let w = World::new();
    let key = w.chat(json!({}));
    w.svc.chats.test_launch(&key);
    w.svc.chats.test_busy(&key, true);
    let at = now();
    w.schedule(&key, at);
    let shut = Unwritable::record(&key);
    w.sweep(at + MINUTE);
    assert!(!w.svc.chats.has_queued_turns(&key));
    assert_eq!(w.waiting(&key), 1);

    drop(shut);
    w.sweep(at + 3 * MINUTE);
    assert!(w.svc.chats.has_queued_turns(&key));
    assert_eq!(delivered(&key).len(), 1);
    assert_eq!(w.waiting(&key), 0);
    w.svc.chats.test_end(&key);
}

/// The line is in the record and nobody can say it would survive: it is not
/// yet a receipt, so it is neither sent on nor taken for a sending.
#[cfg(unix)]
#[test]
fn a_receipt_written_but_not_confirmed_is_neither_sent_nor_taken_as_sent() {
    let w = World::new();
    let key = w.chat(json!({}));
    let at = now();
    w.schedule(&key, at);
    let given = w.home.join("given");
    let shut = Unwritable::folder(&key);
    w.sweep_into(at + MINUTE, &given);
    assert_eq!(times_given(&given, 0), 0);
    assert_eq!(delivered(&key).len(), 1, "the line was written");
    assert_eq!(w.waiting(&key), 1);

    drop(shut);
    w.sweep_into(at + 3 * MINUTE, &given);
    assert_eq!(times_given(&given, 1), 1);
    assert_eq!(delivered(&key).len(), 1, "confirmed, not written again");
    assert_eq!(w.waiting(&key), 0);
    end_process(&w.svc.chats, &key).unwrap();
}

/// A line the person is owed about an ended turn is written once, however
/// often it has to be tried.
#[cfg(unix)]
#[test]
fn a_cancel_line_that_could_not_be_written_is_said_once_later() {
    for restarted in [false, true] {
        let mut w = World::new();
        let key = w.chat(json!({}));
        let at = now();
        let id = w.schedule(&key, at);
        let shut = Unwritable::record(&key);
        dispatch(
            &w.svc,
            "scheduled_turn_cancel",
            json!({ "key": key, "id": id }),
        )
        .unwrap();
        assert_eq!(w.waiting(&key), 0);
        assert!(events(&key, "octiq_scheduled_turn_cancelled").is_empty());

        drop(shut);
        if restarted {
            w.restart();
        }
        w.sweep(now() + 2 * MINUTE);
        assert_eq!(events(&key, "octiq_scheduled_turn_cancelled").len(), 1);
        w.sweep(now() + 4 * MINUTE);
        assert_eq!(events(&key, "octiq_scheduled_turn_cancelled").len(), 1);
        assert!(w
            .svc
            .chats
            .scheduled
            .owed_notices(None, i64::MAX)
            .is_empty());
        assert!(delivered(&key).is_empty());
    }
}

#[cfg(unix)]
#[test]
fn a_cancel_line_written_but_not_confirmed_is_not_written_twice() {
    let mut w = World::new();
    let key = w.chat(json!({}));
    let at = now();
    let id = w.schedule(&key, at);
    let shut = Unwritable::folder(&key);
    cancel_scheduled_turn(&w.svc.chats, &key, &id, "cancelled by you").unwrap();
    assert_eq!(events(&key, "octiq_scheduled_turn_cancelled").len(), 1);
    assert_eq!(
        w.svc.chats.scheduled.owed_notices(None, i64::MAX).len(),
        1,
        "still owed until it is confirmed"
    );

    drop(shut);
    w.restart();
    w.sweep(now() + 2 * MINUTE);
    assert_eq!(events(&key, "octiq_scheduled_turn_cancelled").len(), 1);
    assert!(w
        .svc
        .chats
        .scheduled
        .owed_notices(None, i64::MAX)
        .is_empty());
}

/// `/clear` removes the history; a line owed to it stays with it.
#[cfg(unix)]
#[test]
fn a_cleared_chat_is_not_told_what_its_old_history_was_owed() {
    let w = World::new();
    let key = w.chat(json!({}));
    let at = now();
    let id = w.schedule(&key, at);
    let shut = Unwritable::record(&key);
    cancel_scheduled_turn(&w.svc.chats, &key, &id, "cancelled by you").unwrap();
    drop(shut);
    chat_forget_impl(&w.svc.chats, key.clone()).unwrap();
    w.sweep(now() + 2 * MINUTE);
    assert!(events(&key, "octiq_scheduled_turn_cancelled").is_empty());
}
