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
}

#[test]
fn a_lead_thread_starts_only_in_its_recorded_checkout() {
    let w = World::new();
    let id = crate::lead_threads::key("ada")
        .trim_start_matches("chat:")
        .to_string();
    let row = json!({
        "id": id, "leadOf": "ada", "projectId": "project", "title": "Ada", "updatedAt": 100,
        "cwd": w.folder("tree"), "modelId": "claude:sonnet", "access": "read", "effort": "low",
    });
    crate::chat_index::ensure_lead(serde_json::from_value(row).unwrap()).unwrap();
    let chat = Chat {
        key: format!("chat:{id}"),
        id,
    };
    w.say(&chat, json!({})).unwrap();
    assert_eq!(w.started(&chat).unwrap().cwd, w.folder("tree"));
    w.end(&chat);

    std::fs::remove_dir_all(Path::new(&w.folder("tree"))).unwrap();
    let error = w.say(&chat, json!({})).unwrap_err();
    assert!(error.contains("main checkout is missing"), "{error}");
}
