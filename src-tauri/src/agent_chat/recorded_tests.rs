//! A turn to a chat that is not on screen (`chat_start_recorded`), through the
//! real command: what the agent is started with is what the host recorded.
//! The provider's command line is replaced by a shell stand-in
//! (`launch_seam`), so no agent CLI runs.
use std::path::Path;
use std::sync::Arc;

use serde_json::{json, Value};

use super::super::*;
use super::settings;
use crate::dispatch::{dispatch, Services};
use crate::test_dir::TestDir;

struct World {
    svc: Services,
    _roster: crate::team::TestTeamPath,
    _process: crate::profile::Started,
    home: TestDir,
}

impl World {
    fn new() -> Self {
        let home = TestDir::new("recorded-start").canonicalized();
        let process = crate::profile::started_in(&home);
        let roster = crate::team::use_test_path(crate::profile::profile_dir().join("team.json"));
        let mut svc = Services::at_profile();
        svc.workspaces = Arc::new(crate::workspaces::WorkspaceState::with_projects(vec![
            serde_json::from_value(json!({
                "id": "project", "name": "Project", "primary_path": &*home,
            }))
            .unwrap(),
        ]));
        Self {
            svc,
            _roster: roster,
            _process: process,
            home,
        }
    }

    fn folder(&self, name: &str) -> String {
        let path = self.home.join(name);
        std::fs::create_dir_all(&path).unwrap();
        path.to_string_lossy().into_owned()
    }

    /// A listed chat whose row holds `over` on top of a whole record.
    fn chat(&self, over: Value) -> Chat {
        let id = format!("rec-{}", uuid::Uuid::new_v4().simple());
        self.chat_at(&id, over)
    }

    fn chat_at(&self, id: &str, over: Value) -> Chat {
        let mut row = json!({
            "id": id, "projectId": "project", "updatedAt": 100, "cwd": self.folder("tree"),
            "modelId": "claude:sonnet", "access": "read", "effort": "low", "sessionId": "s-1",
        });
        for (field, value) in over.as_object().unwrap() {
            row[field] = value.clone();
        }
        crate::chat_index::upsert(serde_json::from_value(row).unwrap()).unwrap();
        Chat {
            id: id.into(),
            key: format!("chat:{id}"),
        }
    }

    /// The command as a page sends it, with settings of its own that nothing
    /// may take.
    fn say(&self, chat: &Chat, extra: Value) -> Result<Value, String> {
        launch_seam::set("cat > /dev/null".into());
        let mut args = json!({
            "key": chat.key, "prompt": "go on", "turnId": uuid::Uuid::new_v4().to_string(),
            "access": "full", "cwd": "/elsewhere", "model": "opus", "effort": "max",
            "resume": "a-page-session",
        });
        for (field, value) in extra.as_object().unwrap() {
            args[field] = value.clone();
        }
        let answer = dispatch(&self.svc, "chat_start_recorded", args);
        let _ = launch_seam::take();
        answer
    }

    fn started(&self, chat: &Chat) -> Option<StartContext> {
        self.svc.chats.start_context(&chat.key)
    }

    fn end(&self, chat: &Chat) {
        end_process(&self.svc.chats, &chat.key).unwrap();
    }

    #[track_caller]
    fn refused(&self, chat: &Chat, what: &str) {
        let error = self.say(chat, json!({})).unwrap_err();
        assert!(error.contains(what), "{error}");
        assert!(self.started(chat).is_none(), "nothing may be started");
    }
}

struct Chat {
    id: String,
    key: String,
}

#[test]
fn a_start_takes_the_recorded_settings_and_none_of_the_pages() {
    let w = World::new();
    let chat = w.chat(json!({}));
    w.say(&chat, json!({})).unwrap();
    let started = w.started(&chat).expect("the agent was started");
    assert_eq!(started.access, Some(Access::Read));
    assert_eq!(started.cwd, w.folder("tree"));
    assert_eq!(started.agent, ChatAgent::Claude);
    assert_eq!(started.model.as_deref(), Some("sonnet"));
    assert_eq!(started.effort.as_deref(), Some("low"));
    assert_eq!(started.session_id.as_deref(), Some("s-1"));
    let error = w.say(&chat, json!({})).unwrap_err();
    assert!(error.contains("already running"), "{error}");
    w.end(&chat);
}

#[test]
fn a_missing_record_refuses_and_nothing_is_filled_in() {
    let w = World::new();
    w.refused(&w.chat(json!({ "access": null })), "access level");
    w.refused(&w.chat(json!({ "modelId": null })), "of this chat's model");
    w.refused(&w.chat(json!({ "cwd": null })), "folder");
    w.refused(&w.chat(json!({ "cwd": "  " })), "folder");
    w.refused(&w.chat(json!({ "projectId": "gone" })), "project");
    w.refused(
        &Chat {
            id: "nowhere".into(),
            key: "chat:nowhere".into(),
        },
        "settings",
    );
}

/// The new door claims a card like the other two.
#[test]
fn a_card_that_is_not_waiting_starts_nothing() {
    let w = World::new();
    let chat = w.chat(json!({}));
    let error = w
        .say(&chat, json!({ "safetyBlock": "no-such-card" }))
        .unwrap_err();
    assert!(error.contains("already answered"), "{error}");
    assert!(w.started(&chat).is_none());
}

#[test]
fn a_moved_chat_starts_in_the_folder_it_was_moved_to() {
    let w = World::new();
    let chat = w.chat(json!({}));
    let next = w.folder("moved");
    assert!(crate::chat_index::move_cwd(&chat.id, &w.folder("tree"), &next).unwrap());
    w.say(&chat, json!({})).unwrap();
    assert_eq!(w.started(&chat).unwrap().cwd, next);
    w.end(&chat);
}

#[test]
fn a_forgotten_session_is_not_resumed() {
    let w = World::new();
    let chat = w.chat(json!({}));
    crate::chat_index::forget_sessions(&chat.key, vec!["s-1".into()]).unwrap();
    w.say(&chat, json!({})).unwrap();
    assert_eq!(w.started(&chat).unwrap().session_id, None);
    w.end(&chat);
}

/// The level the person just left, whose write failed.
#[cfg(unix)]
#[test]
fn a_lowering_that_could_not_be_written_still_holds() {
    use std::os::unix::fs::PermissionsExt;
    let w = World::new();
    let chat = w.chat(json!({ "access": "full" }));
    let chats = crate::transcript::chats_dir().unwrap();
    let mode = |mode| std::fs::set_permissions(&chats, std::fs::Permissions::from_mode(mode));
    mode(0o500).unwrap();
    let written = crate::chat_index::lower_access(&chat.id, Access::Read);
    mode(0o700).unwrap();
    assert!(written.is_err(), "the write must have failed: {written:?}");
    let read = settings(&w.svc.chats, &w.svc.workspaces, &chat.key).unwrap();
    assert_eq!(read.access, Access::Read);
    crate::chat_index::forget_lowering(&chat.id);
}

/// Picking the lowered level again must not drop the write that is owed.
#[cfg(unix)]
#[test]
fn a_level_picked_twice_keeps_an_owed_lowering() {
    use std::os::unix::fs::PermissionsExt;
    let w = World::new();
    let chat = w.chat(json!({ "access": "full" }));
    w.say(&chat, json!({})).unwrap();
    let chats = crate::transcript::chats_dir().unwrap();
    let mode = |mode| std::fs::set_permissions(&chats, std::fs::Permissions::from_mode(mode));
    mode(0o500).unwrap();
    for _ in 0..2 {
        let _ =
            crate::agent_chat::chat_set_access_impl(&w.svc.chats, chat.key.clone(), Access::Read);
    }
    let read = settings(&w.svc.chats, &w.svc.workspaces, &chat.key);
    mode(0o700).unwrap();
    w.end(&chat);
    assert_eq!(read.unwrap().access, Access::Read);
    crate::chat_index::forget_lowering(&chat.id);
}

#[test]
fn a_lowering_is_written_to_the_row_and_never_raises_it() {
    let w = World::new();
    let chat = w.chat(json!({ "access": "full" }));
    let level = || crate::chat_index::find(&chat.id).unwrap().unwrap().access;
    crate::chat_index::lower_access(&chat.id, Access::Read).unwrap();
    assert_eq!(level().as_deref(), Some("read"));
    crate::chat_index::lower_access(&chat.id, Access::Full).unwrap();
    assert_eq!(level().as_deref(), Some("read"));
    assert_eq!(crate::chat_index::access_ceiling(&chat.id), None);
}

#[test]
fn a_changed_model_is_refused_for_a_plain_chat_and_left_to_the_start_for_a_registered_one() {
    let w = World::new();
    let remember = |chat: &Chat| {
        w.svc.chats.remember_start(
            &chat.key,
            StartContext::for_test(ChatAgent::Codex, Some("codex-session")),
        )
    };
    let plain = w.chat(json!({}));
    remember(&plain);
    let error = settings(&w.svc.chats, &w.svc.workspaces, &plain.key).unwrap_err();
    assert!(error.contains("model changed"), "{error}");

    let registered = w.chat(json!({}));
    let path = crate::team::default_path();
    let agent = crate::team::save(
        &path,
        serde_json::from_value(json!({
            "name": "Ada", "role": "Owns the backend.", "agent": "claude",
            "model": "claude-opus-5-5", "effort": "high", "access": "full"
        }))
        .unwrap(),
    )
    .unwrap();
    crate::team::record_lead(&path, &registered.key, &agent, "project", false).unwrap();
    remember(&registered);
    let read = settings(&w.svc.chats, &w.svc.workspaces, &registered.key).unwrap();
    assert_eq!(
        read.access,
        Access::Read,
        "the row's level, not the agent's"
    );
    assert_eq!(read.resume.as_deref(), Some("s-1"));

    // Its own start hands over the history, so no session is no refusal.
    said(&registered, "remember 37");
    crate::chat_index::forget_sessions(&registered.key, vec!["s-1".into()]).unwrap();
    let read = settings(&w.svc.chats, &w.svc.workspaces, &registered.key).unwrap();
    assert_eq!(read.resume, None);
}

/// One line of the chat's own record, as a turn leaves it.
fn said(chat: &Chat, words: &str) {
    let event = json!({ "type": "user", "uuid": "turn-1",
        "message": { "role": "user", "content": words } });
    crate::transcript::append(&chat.key, &event).expect("the line was recorded");
}

/// A pick of another provider leaves the row with no session and drops the
/// last start, and a start from here would send the answer alone.
#[test]
fn a_plain_chat_with_history_and_no_session_is_not_started_without_it() {
    let w = World::new();
    let chat = w.chat(json!({ "modelId": "codex:default", "sessionId": null }));
    said(&chat, "remember 37");
    w.refused(
        &chat,
        "model changed since it last ran. Open the chat to answer.",
    );
    // A forgotten session is no session either.
    let forgotten = w.chat(json!({}));
    said(&forgotten, "remember 37");
    crate::chat_index::forget_sessions(&forgotten.key, vec!["s-1".into()]).unwrap();
    w.refused(&forgotten, "model changed");
    // More than a handoff holds is still history.
    let large = w.chat(json!({ "sessionId": null }));
    said(&large, &"x".repeat(200_000));
    w.refused(&large, "model changed");
}

#[test]
fn a_chat_with_no_history_or_with_its_session_still_starts() {
    let w = World::new();
    // New, or cleared: /clear removes the record.
    let fresh = w.chat(json!({ "sessionId": null }));
    w.say(&fresh, json!({})).unwrap();
    assert_eq!(w.started(&fresh).unwrap().session_id, None);
    // Running and yet to name its session: the page sends to it instead.
    said(&fresh, "remember 37");
    let error = w.say(&fresh, json!({})).unwrap_err();
    assert!(error.contains("already running"), "{error}");
    w.end(&fresh);

    // A model change within a provider keeps the session.
    let kept = w.chat(json!({ "modelId": "claude:opus" }));
    said(&kept, "remember 37");
    w.say(&kept, json!({})).unwrap();
    assert_eq!(w.started(&kept).unwrap().session_id.as_deref(), Some("s-1"));
    w.end(&kept);
}

/// A row written before the provider was changed can still name the old
/// provider's session.
#[test]
fn a_row_session_another_provider_announced_is_not_resumed() {
    let w = World::new();
    let chat = w.chat(json!({ "modelId": "codex:default", "sessionId": "claude-s" }));
    record_chat_event(
        &chat.key,
        json!({ "type": "system", "subtype": "init", "session_id": "claude-s" }),
    );
    said(&chat, "remember 37");
    w.refused(&chat, "model changed");
}

#[cfg(unix)]
#[test]
fn history_that_cannot_be_read_is_never_taken_as_none() {
    use std::os::unix::fs::PermissionsExt;
    let w = World::new();
    let chat = w.chat(json!({ "sessionId": null }));
    said(&chat, "remember 37");
    let path = crate::transcript::path_for(&chat.key).unwrap();
    let mode = |mode| std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode));
    mode(0o000).unwrap();
    let answer = w.say(&chat, json!({}));
    mode(0o600).unwrap();
    let error = answer.unwrap_err();
    assert!(error.contains("history could not be read"), "{error}");
    assert!(w.started(&chat).is_none());
}

/// Removes a folder a just-ended process started in. On Windows it cannot be
/// removed until that process and its children have exited, which `end` does
/// not wait for, so a refused removal is tried again for a few seconds.
fn remove_once_left(folder: &Path) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        match std::fs::remove_dir_all(folder) {
            Ok(()) => return,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(error) if std::time::Instant::now() >= until => {
                panic!("{} could not be removed: {error}", folder.display())
            }
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(50)),
        }
    }
}

#[test]
fn a_lead_thread_starts_only_in_its_recorded_checkout() {
    let w = World::new();
    let path = crate::team::default_path();
    let agent = crate::team::save(
        &path,
        serde_json::from_value(json!({
            "name": "Ada", "role": "Owns the backend.", "agent": "claude",
            "model": "claude-opus-5-5", "effort": "high", "access": "full"
        }))
        .unwrap(),
    )
    .unwrap();
    let id = crate::lead_threads::key(&agent.id)
        .trim_start_matches("chat:")
        .to_string();
    let row = json!({
        "id": id, "leadOf": agent.id, "projectId": "project", "title": "Ada", "updatedAt": 100,
        "cwd": w.folder("tree"), "modelId": "claude:sonnet", "access": "read", "effort": "low",
    });
    crate::chat_index::ensure_lead(serde_json::from_value(row).unwrap()).unwrap();
    let chat = Chat {
        key: format!("chat:{id}"),
        id,
    };
    // Recorded as the lead's, as opening the thread does.
    crate::team::record_lead(&path, &chat.key, &agent, "project", false).unwrap();
    w.say(&chat, json!({})).unwrap();
    assert_eq!(w.started(&chat).unwrap().cwd, w.folder("tree"));
    w.end(&chat);

    remove_once_left(Path::new(&w.folder("tree")));
    let error = w.say(&chat, json!({})).unwrap_err();
    assert!(error.contains("main checkout is missing"), "{error}");
}

// What a chat is recorded to run as changes only by the person's own choice.

impl World {
    /// The row as a page holds it until it next hears from the host.
    fn row(&self, chat: &Chat) -> Value {
        serde_json::to_value(crate::chat_index::find(&chat.id).unwrap().unwrap()).unwrap()
    }

    /// The level, model and effort the host has recorded.
    fn recorded(&self, chat: &Chat) -> (String, String, String) {
        let row = self.row(chat);
        let text = |field: &str| row[field].as_str().unwrap_or("-").to_string();
        (text("access"), text("modelId"), text("effort"))
    }

    /// A page's save of `row` with `over` on top. `keeps` is what a page that
    /// leaves the settings to the host says; an older page says nothing.
    fn save(&self, mut row: Value, over: Value, keeps: bool) {
        for (field, value) in over.as_object().unwrap() {
            row[field] = value.clone();
        }
        let mut args = json!({ "meta": row });
        if keeps {
            args["keepsSettings"] = json!(true);
        }
        dispatch(&self.svc, "chat_index_save", args).unwrap();
    }

    /// The person picking a level on a page that showed `seen`.
    fn choose(&self, chat: &Chat, access: &str, seen: &str) -> Result<Value, String> {
        dispatch(
            &self.svc,
            "chat_set_access",
            json!({ "key": chat.key, "access": access, "seen": seen }),
        )
    }

    /// The same as an older page sends it.
    fn pick(&self, chat: &Chat, access: &str) -> Result<Value, String> {
        dispatch(
            &self.svc,
            "chat_set_access",
            json!({ "key": chat.key, "access": access }),
        )
    }

    /// The person picking an effort.
    fn choose_effort(&self, chat: &Chat, effort: &str) {
        let args = json!({ "key": chat.key, "effort": effort });
        dispatch(&self.svc, "chat_choose_effort", args).unwrap();
    }

    /// The model and effort the next turn from the drawer starts at.
    #[track_caller]
    fn starts_as(&self, chat: &Chat) -> (String, String) {
        self.say(chat, json!({})).unwrap();
        let start = self.started(chat).unwrap();
        self.end(chat);
        let text = |value: Option<String>| value.unwrap_or_else(|| "-".into());
        (text(start.model), text(start.effort))
    }

    /// The level the next turn from the drawer starts at.
    #[track_caller]
    fn starts_at(&self, chat: &Chat) -> Access {
        self.say(chat, json!({})).unwrap();
        let access = self.started(chat).unwrap().access.unwrap();
        self.end(chat);
        access
    }
}

#[test]
fn an_old_save_after_a_lowering_leaves_the_level_lowered() {
    let w = World::new();
    let chat = w.chat(json!({ "access": "full" }));
    w.say(&chat, json!({})).unwrap();
    let before = w.row(&chat);
    w.pick(&chat, "read").unwrap();
    w.end(&chat);
    w.save(
        before,
        json!({ "title": "Renamed from a stale tab", "customTitle": true }),
        false,
    );
    assert_eq!(w.row(&chat)["title"], "Renamed from a stale tab");
    assert_eq!(w.recorded(&chat).0, "read");
    assert_eq!(w.starts_at(&chat), Access::Read);
}

#[test]
fn a_save_never_changes_the_recorded_level_or_effort() {
    let w = World::new();
    let chat = w.chat(json!({}));
    let other = json!({ "access": "full", "effort": "max" });
    for keeps in [true, false] {
        w.save(w.row(&chat), other.clone(), keeps);
        assert_eq!(w.recorded(&chat).0, "read", "keeps {keeps}");
        assert_eq!(w.recorded(&chat).2, "low", "keeps {keeps}");
    }
    w.save(
        w.row(&chat),
        json!({ "access": null, "effort": null }),
        false,
    );
    assert_eq!(w.recorded(&chat).0, "read");
    assert_eq!(w.recorded(&chat).2, "low");
}

/// A model the agent reports after a typed `/model`, and one put back after a
/// failed switch, reach the row by a save and by nothing else.
#[test]
fn a_save_records_the_model_and_the_next_start_takes_it() {
    let w = World::new();
    let chat = w.chat(json!({}));
    w.save(w.row(&chat), json!({ "modelId": "claude:opus" }), true);
    assert_eq!(w.recorded(&chat).1, "claude:opus");
    assert_eq!(w.starts_as(&chat).0, "opus");
    w.save(w.row(&chat), json!({ "modelId": "claude:sonnet" }), true);
    assert_eq!(w.recorded(&chat).1, "claude:sonnet");
    assert_eq!(w.starts_as(&chat).0, "sonnet");
}

/// A session belongs to its provider: the one a save brings travels with its
/// model, and a forgotten one is not replaced by another provider's.
#[test]
fn a_save_never_pairs_a_model_with_another_providers_session() {
    let w = World::new();
    let chat = w.chat(json!({}));
    let switched = json!({ "modelId": "codex:gpt-6.1-sol", "sessionId": null });
    w.save(w.row(&chat), switched, true);
    assert_eq!(w.row(&chat)["sessionId"], Value::Null);

    let chat = w.chat(json!({}));
    let before = w.row(&chat);
    crate::chat_index::forget_sessions(&chat.key, vec!["s-old".into()]).unwrap();
    for (model, held) in [
        ("claude:opus", json!("s-new")),
        ("codex:gpt-6.1-sol", Value::Null),
    ] {
        let mut row = before.clone();
        row["sessionId"] = json!("s-new");
        w.save(row, json!({}), true);
        assert_eq!(w.row(&chat)["sessionId"], "s-new");
        let stale = json!({ "modelId": model, "sessionId": "s-old" });
        w.save(before.clone(), stale, true);
        assert_eq!(w.recorded(&chat).1, model);
        assert_eq!(w.row(&chat)["sessionId"], held, "{model}");
    }
}

#[test]
fn a_chosen_effort_is_recorded_and_outlives_saves_from_other_tabs() {
    let w = World::new();
    let chat = w.chat(json!({}));
    let stale = w.row(&chat);
    w.choose_effort(&chat, "high");
    w.save(stale, json!({ "title": "Stale" }), true);
    assert_eq!(w.recorded(&chat).2, "high");
    assert_eq!(w.starts_as(&chat).1, "high");
    // The last choice made is the one held.
    w.choose_effort(&chat, "medium");
    assert_eq!(w.starts_as(&chat).1, "medium");
    assert_eq!(w.recorded(&chat).1, "claude:sonnet");
    assert_eq!(w.row(&chat)["sessionId"], "s-1");
}

/// A chat not listed yet has nothing to choose against: its first save
/// records what was picked.
#[test]
fn an_effort_chosen_before_the_first_save_writes_no_row() {
    let w = World::new();
    let chat = Chat {
        key: "chat:not-listed".into(),
        id: "not-listed".into(),
    };
    w.choose_effort(&chat, "high");
    assert!(crate::chat_index::find(&chat.id).unwrap().is_none());
}

/// An older page has no other way to record what the person lowered.
#[test]
fn only_an_older_pages_save_may_lower() {
    let w = World::new();
    let chat = w.chat(json!({ "access": "full" }));
    w.save(w.row(&chat), json!({ "access": "read" }), true);
    assert_eq!(w.recorded(&chat).0, "full");
    w.save(w.row(&chat), json!({ "access": "read" }), false);
    assert_eq!(w.recorded(&chat).0, "read");
}

#[test]
fn a_first_save_records_what_a_row_did_not_hold() {
    let w = World::new();
    let chat = w.chat(json!({ "access": null, "modelId": null, "effort": null }));
    let first = json!({ "access": "full", "modelId": "claude:opus", "effort": "max" });
    w.save(w.row(&chat), first, true);
    assert_eq!(
        w.recorded(&chat),
        ("full".into(), "claude:opus".into(), "max".into())
    );
}

#[cfg(unix)]
#[test]
fn a_save_keeps_an_owed_lowering() {
    use std::os::unix::fs::PermissionsExt;
    let w = World::new();
    let chat = w.chat(json!({ "access": "full" }));
    let chats = crate::transcript::chats_dir().unwrap();
    let mode = |mode| std::fs::set_permissions(&chats, std::fs::Permissions::from_mode(mode));
    mode(0o500).unwrap();
    let written = crate::chat_index::lower_access(&chat.id, Access::Read);
    mode(0o700).unwrap();
    assert!(written.is_err(), "the write must have failed: {written:?}");
    w.save(w.row(&chat), json!({ "access": "auto" }), false);
    let read = settings(&w.svc.chats, &w.svc.workspaces, &chat.key).unwrap();
    crate::chat_index::forget_lowering(&chat.id);
    assert_eq!(read.access, Access::Read);
}

#[test]
fn a_choice_raises_a_stopped_chat_and_the_next_start_takes_it() {
    let w = World::new();
    let chat = w.chat(json!({}));
    w.choose(&chat, "full", "read").unwrap();
    assert_eq!(w.recorded(&chat).0, "full");
    assert_eq!(w.starts_at(&chat), Access::Full);
}

#[test]
fn a_raise_from_an_outdated_page_is_refused_until_it_has_seen_the_level() {
    let w = World::new();
    let chat = w.chat(json!({}));
    let answer = w.choose(&chat, "full", "auto").unwrap();
    assert_eq!(answer, json!({ "outdated": "read" }));
    assert_eq!(w.recorded(&chat).0, "read");
    assert_eq!(w.choose(&chat, "full", "read").unwrap(), Value::Null);
    assert_eq!(w.recorded(&chat).0, "full");
}

#[test]
fn a_lowering_from_an_outdated_page_applies() {
    let w = World::new();
    let chat = w.chat(json!({ "access": "full" }));
    assert_eq!(w.choose(&chat, "read", "auto").unwrap(), Value::Null);
    assert_eq!(w.recorded(&chat).0, "read");
}

#[test]
fn a_lowering_on_a_stopped_chat_reaches_what_a_host_resume_reads() {
    let w = World::new();
    let chat = w.chat(json!({ "access": "full" }));
    // Only a chat a run knows has a resume context on disk.
    w.svc
        .chats
        .orchestrations
        .create_run(
            chat.key.clone(),
            "test".into(),
            "project".into(),
            w.home.to_string_lossy().into_owned(),
            Some(2),
        )
        .unwrap();
    w.say(&chat, json!({})).unwrap();
    w.end(&chat);
    w.choose(&chat, "read", "full").unwrap();
    assert_eq!(w.recorded(&chat).0, "read");
    assert_eq!(w.started(&chat).unwrap().access, Some(Access::Read));
    let saved = w.svc.chats.orchestrations.saved_resume_context(&chat.key);
    assert_eq!(saved.unwrap().access_level(), Some(Access::Read));
}

#[test]
fn a_raise_on_a_running_chat_is_recorded() {
    let w = World::new();
    let chat = w.chat(json!({}));
    w.say(&chat, json!({})).unwrap();
    w.choose(&chat, "auto", "read").unwrap();
    assert_eq!(w.started(&chat).unwrap().access, Some(Access::Auto));
    assert_eq!(w.recorded(&chat).0, "auto");
    w.end(&chat);
}

/// The page answers this refusal with a restart, which starts from the record.
#[test]
fn full_refused_in_place_is_still_recorded() {
    let w = World::new();
    let chat = w.chat(json!({}));
    w.say(&chat, json!({})).unwrap();
    let error = w.choose(&chat, "full", "read").unwrap_err();
    assert!(error.contains("needs a fresh agent"), "{error}");
    assert_eq!(w.recorded(&chat).0, "full");
    w.end(&chat);
    assert_eq!(w.starts_at(&chat), Access::Full);
}

#[cfg(unix)]
#[test]
fn a_raise_that_cannot_be_recorded_changes_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let w = World::new();
    let chat = w.chat(json!({}));
    let chats = crate::transcript::chats_dir().unwrap();
    let mode = |mode| std::fs::set_permissions(&chats, std::fs::Permissions::from_mode(mode));
    mode(0o500).unwrap();
    let answer = w.choose(&chat, "full", "read");
    mode(0o700).unwrap();
    let error = answer.unwrap_err();
    assert!(error.starts_with(NOT_RAISED), "{error}");
    assert_eq!(w.recorded(&chat).0, "read");
}

/// A host's own note of a runtime change is not the person picking a level.
#[test]
fn a_runtime_change_never_raises_the_recorded_level() {
    let w = World::new();
    let chat = w.chat(json!({}));
    let source = crate::provider_failover::Settings {
        agent: ChatAgent::Claude,
        model: Some("sonnet".into()),
        effort: Some("low".into()),
        access: Access::Full,
    };
    let target = crate::provider_failover::Settings {
        model: Some("opus".into()),
        ..source.clone()
    };
    provider_switch::announce_runtime_change_with(
        &w.svc.chats,
        &chat.key,
        &source,
        &target,
        "octiq_provider_switched",
        "switched",
        None,
        Value::Null,
        Some(None),
    )
    .unwrap();
    assert_eq!(w.recorded(&chat).0, "read");
    assert_eq!(w.recorded(&chat).1, "claude:opus");
}

/// The host's move to another provider cannot bring a session it was told to
/// forget, nor keep the old provider's beside the new model.
#[test]
fn a_move_with_a_forgotten_session_leaves_no_session_of_the_old_provider() {
    let w = World::new();
    let chat = w.chat(json!({}));
    crate::chat_index::forget_sessions(&chat.key, vec!["gone".into()]).unwrap();
    let mut row = w.row(&chat);
    row["sessionId"] = json!("s-2");
    w.save(row, json!({}), true);
    let to = |model: &str| {
        crate::chat_index::set_runtime(
            &chat.id,
            model.into(),
            None,
            Access::Read,
            Some("gone".into()),
        )
        .unwrap();
        w.row(&chat)["sessionId"].clone()
    };
    assert_eq!(to("claude:opus"), "s-2");
    assert_eq!(to("codex:gpt-6.1-sol"), Value::Null);
}
