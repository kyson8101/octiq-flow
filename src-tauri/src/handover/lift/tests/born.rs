//! A record this build makes, confirms or finishes is born looked at, and
//! only a record an earlier build left is the lift's. What this build does
//! with the `route` records of a build that had a front desk is here too.
//!
//! Real `request`, `confirm`, `recover` and `lift::run` on the profile's own
//! handovers, roster, chat index and ledger. Only the agent's process is a
//! stand-in (`FakeHost`), and what it would have saved to the chat index is
//! saved there (`Bench::index_follows`).
use super::*;
use crate::handover::tests::{mend_store, project, repo, scratch, FakeHost};
use crate::handover::{
    confirm, get, list, recover, request, Ask, Brief, Handover, Source, Start, DESK_REMOVED,
};

mod recorded;

/// One project with a repository, over the world's own roster.
struct Bench {
    host: FakeHost,
    _root: crate::test_dir::TestDir,
}

impl Bench {
    /// What the host's own `save_index` does with each entry a start saved.
    fn index_follows(&self) {
        for meta in self.host.saved.lock().unwrap().drain(..) {
            crate::chat_index::upsert(meta).expect("the index is saved");
        }
    }

    /// A handover of a task to `agent`, proposed and still pending.
    fn hands_over(&self, world: &World, agent: &str) -> Handover {
        request(
            &world.store,
            &self.host,
            Source {
                chat_key: "chat:source".into(),
                title: "Fix the login bug".into(),
                project_id: Some("p1".into()),
                lead: None,
                origin: crate::question_store::test_origin("chat:source"),
                worker: false,
                cwd: None,
                coordinating: None,
            },
            Ask {
                recipient: agent.into(),
                project: None,
                repository: None,
                request_id: uuid::Uuid::new_v4().to_string(),
                brief: Brief {
                    objective: "Finish the login fix".into(),
                    done_so_far: "Found the bug".into(),
                    remaining: "Write the test".into(),
                    ..Brief::default()
                },
            },
        )
        .expect("the handover is proposed")
    }
}

impl World {
    fn bench(&self) -> Bench {
        let root = scratch("lift-born");
        let app = repo(&root, "app");
        Bench {
            host: FakeHost {
                projects: vec![project("p1", "Project", &[&app])],
                team: self.team.clone(),
                root: root.to_path_buf(),
                ..FakeHost::default()
            },
            _root: root,
        }
    }

    /// A record's own JSON, as the store holds it.
    fn raw(&self, id: &str) -> Value {
        let stored: Value = serde_json::from_slice(&fs::read(&self.store).unwrap()).unwrap();
        stored["handovers"][id].clone()
    }

    fn rewrite(&self, id: &str, edit: impl FnOnce(&mut Value)) {
        let mut stored: Value = serde_json::from_slice(&fs::read(&self.store).unwrap()).unwrap();
        edit(&mut stored["handovers"][id]);
        fs::write(&self.store, serde_json::to_vec_pretty(&stored).unwrap()).unwrap();
    }

    /// The record as the build before the lift stored one: read access and no
    /// word on whether the lift had looked, then `edit`.
    fn as_an_earlier_build_left(&self, id: &str, edit: impl FnOnce(&mut Value)) {
        self.rewrite(id, |record| {
            record["settings"]["access"] = json!("read");
            record.as_object_mut().unwrap().remove("liftSettled");
            edit(record);
        });
    }

    /// A route the person had not answered, with `folder` holding the files
    /// copied for its card.
    fn pending_route(&self, agent: &TeamAgent, folder: &std::path::Path) -> String {
        crate::profile::create_dir_all(folder).unwrap();
        fs::write(folder.join("notes.txt"), "notes").unwrap();
        self.write_record(None, agent, |record| {
            record["status"] = json!("pending");
            record.as_object_mut().unwrap().remove("decidedAt");
            record["route"]["folder"] = json!(folder.to_string_lossy());
            record["route"]["attachments"] = json!([
                { "name": "notes.txt", "path": folder.join("notes.txt").to_string_lossy() }
            ]);
        })
    }

    /// A route the person had confirmed, for the chat `key`.
    fn starting_route(&self, agent: &TeamAgent, key: &str) -> String {
        self.write_record(Some(key), agent, |record| {
            record["status"] = json!("starting");
        })
    }
}

/// A new chat's id and key.
fn new_chat() -> (String, String) {
    let id = format!("lift-{}", uuid::Uuid::new_v4().simple());
    let key = format!("chat:{id}");
    (id, key)
}

/// The agent's first turn is on record under `key`, as a start that went
/// through leaves it.
fn first_turn(record: &Handover, key: &str, access: Access) -> Start {
    Start {
        key: key.into(),
        cwd: "/tmp/project".into(),
        agent: ChatAgent::Claude,
        model: Some("sonnet".into()),
        access,
        effort: None,
        prompt: "Talk the next series through with me.".into(),
        extra_dirs: Vec::new(),
        env: Default::default(),
        turn_id: record.start_turn_id(),
    }
}

#[test]
fn every_handover_this_build_makes_is_stored_as_looked_at() {
    let world = World::new();
    world.register("Vesper", Access::Edits, Some("p1"));
    let bench = world.bench();

    let handed = bench.hands_over(&world, "Vesper");
    assert_eq!(handed.kind, Kind::Handover);
    assert!(handed.lift_settled);
    assert_eq!(world.raw(&handed.id)["liftSettled"], true);
    let shown = serde_json::to_value(handed.public()).unwrap();
    assert_eq!(shown.get("liftSettled"), None, "the page is not sent it");
}

/// The field is new: a record that does not say is an earlier build's, and
/// that is the only way a record reads as not looked at.
#[test]
fn a_record_that_does_not_say_is_an_earlier_builds() {
    let world = World::new();
    let agent = world.register("Vesper", Access::Auto, None);
    let chat = world.discussion(&agent);
    assert_eq!(world.raw(&chat.record).get("liftSettled"), None);

    let record = get(&world.store, &chat.record).unwrap();
    assert!(!record.lift_settled);
    // Not looked at is never written, so the record stays as it was left.
    let written = serde_json::to_value(&record).unwrap();
    assert_eq!(written.get("liftSettled"), None);
    let mut looked = record;
    looked.lift_settled = true;
    assert_eq!(serde_json::to_value(&looked).unwrap()["liftSettled"], true);
}

/// A route an earlier build confirmed and started at read, its record cut
/// at `Starting` by the restart. Nothing reads the roster for it: it is
/// only confirmed, still saying nothing, and the pass of the start after
/// that lifts it.
#[test]
fn an_earlier_builds_started_route_is_confirmed_unlooked_at_and_lifted_at_the_next_start() {
    let mut world = World::new();
    let agent = world.register("Vesper", Access::Auto, Some("p1"));
    let bench = world.bench();
    let (id, key) = new_chat();
    let route = world.starting_route(&agent, &key);
    // That build had started the chat, at read.
    let record = get(&world.store, &route).unwrap();
    let started = first_turn(&record, &key, Access::Read);
    bench.host.starts.lock().unwrap().push(started);
    world.list_chat(&id, Some("read"));
    team::record_lead(&world.team, &key, &agent, "p1", false).unwrap();
    let chat = Chat {
        id,
        key,
        record: route.clone(),
    };
    world.remembers_start(&chat, Access::Read);

    // This start's pass comes first, and the record is not confirmed.
    let before = world.files();
    assert_eq!(world.pass(), Tally::default());
    assert_eq!(world.files(), before);

    assert_eq!(recover(&world.store, &bench.host).unwrap(), [route.clone()]);

    let stored = world.raw(&route);
    assert_eq!(stored["status"], "confirmed");
    assert_eq!(stored["settings"]["access"], "read");
    assert_eq!(stored.get("liftSettled"), None, "still unsaid");
    assert_eq!(bench.host.starts.lock().unwrap().len(), 1, "one start");
    assert!(bench.host.saved.lock().unwrap().is_empty());
    assert!(bench.host.failures.lock().unwrap().is_empty());
    assert_eq!(world.listed_at(&chat).as_deref(), Some("read"));

    // The next start.
    world.restart();
    assert_eq!(world.pass().lifted, 1);
    assert_eq!(world.listed_at(&chat).as_deref(), Some("auto"));
    assert_eq!(world.remembered_at(&chat), Some(Access::Auto));
    assert_eq!(world.raw(&route)["liftSettled"], true);
    world.is_done();
}

/// A route the person confirmed and nothing started is not started now. The
/// chat it was to open says so, with the request, and the card is given up on.
#[test]
fn a_route_confirmed_and_never_started_is_settled_in_the_chat_it_was_to_open() {
    let mut world = World::new();
    let agent = world.register("Vesper", Access::Edits, Some("p1"));
    let bench = world.bench();
    let (id, key) = new_chat();
    let route = world.starting_route(&agent, &key);

    assert!(recover(&world.store, &bench.host).unwrap().is_empty());
    bench.index_follows();

    assert!(
        bench.host.starts.lock().unwrap().is_empty(),
        "nothing starts"
    );
    let failures = bench.host.failures.lock().unwrap().clone();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].0, key);
    assert!(failures[0].1.contains(DESK_REMOVED), "{}", failures[0].1);
    assert!(
        failures[0].1.contains("Let us talk it through."),
        "the request is there to send: {}",
        failures[0].1
    );
    let chat = Chat {
        id,
        key,
        record: route.clone(),
    };
    assert_eq!(world.listed_at(&chat).as_deref(), Some("read"));
    let stored = world.raw(&route);
    assert_eq!(stored["status"], "abandoned");
    assert_eq!(stored["error"], DESK_REMOVED);

    // It is said once, and the lift never looks at it.
    world.restart();
    assert!(recover(&world.store, &bench.host).unwrap().is_empty());
    assert_eq!(bench.host.failures.lock().unwrap().len(), 1);
    assert_eq!(world.raw(&route), stored);
    assert_eq!(world.pass(), Tally::default());
}

/// The start failures the record of `key` holds.
fn said(key: &str) -> Vec<String> {
    crate::transcript::of_type(key, "octiq_start_failed")
        .iter()
        .map(|event| event["message"].as_str().unwrap().to_owned())
        .collect()
}

/// The request is nowhere else a person can reach, so a line that could not
/// be written leaves the route to be tried again, holding up nothing else.
#[test]
fn a_route_whose_line_cannot_be_written_stays_starting_and_is_said_once_later() {
    let mut world = World::new();
    let agent = world.register("Vesper", Access::Edits, Some("p1"));
    let bench = world.bench();
    let (id, key) = new_chat();
    let route = world.starting_route(&agent, &key);
    // Another route whose chat did start: its notice is still owed.
    let (_, started_key) = new_chat();
    let started = world.starting_route(&agent, &started_key);
    let record = get(&world.store, &started).unwrap();
    let turn = first_turn(&record, &started_key, Access::Read);
    bench.host.starts.lock().unwrap().push(turn);
    // A folder where the record goes: nothing can be appended to it.
    let transcript = crate::transcript::path_for(&key).unwrap();
    crate::profile::create_dir_all(&transcript).unwrap();

    assert_eq!(recover(&world.store, &bench.host).unwrap(), [started]);
    bench.index_follows();

    assert_eq!(world.raw(&route)["status"], "starting");
    assert!(said(&key).is_empty());
    // What the person did with the chat meanwhile is not written over.
    let mut renamed = crate::chat_index::find(&id).unwrap().unwrap();
    renamed.title = "My own name".into();
    renamed.custom_title = true;
    crate::chat_index::upsert(renamed).unwrap();

    fs::remove_dir(&transcript).unwrap();
    for _ in 0..2 {
        world.restart();
        assert!(recover(&world.store, &bench.host).unwrap().is_empty());
        bench.index_follows();

        assert_eq!(world.raw(&route)["status"], "abandoned");
        let lines = said(&key);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("Let us talk it through."), "{}", lines[0]);
    }
    let row = crate::chat_index::find(&id).unwrap().unwrap();
    assert_eq!(row.title, "My own name");
    assert!(bench.host.starts.lock().unwrap().len() == 1, "no new start");
}

/// The server stopped after the line was on the disk and before the record
/// could say so: the next start finds the line and does not write another.
#[test]
fn a_restart_between_the_line_and_the_record_says_it_once() {
    let mut world = World::new();
    let agent = world.register("Vesper", Access::Edits, Some("p1"));
    let bench = world.bench();
    let (_, key) = new_chat();
    let route = world.starting_route(&agent, &key);
    *bench.host.break_store_after_note.lock().unwrap() = Some(world.store.clone());

    recover(&world.store, &bench.host).unwrap();
    mend_store(&world.store);
    assert_eq!(world.raw(&route)["status"], "starting");
    assert_eq!(said(&key).len(), 1);

    world.restart();
    recover(&world.store, &bench.host).unwrap();

    assert_eq!(said(&key).len(), 1);
    assert_eq!(world.raw(&route)["status"], "abandoned");
}

/// A line a crash cut in half names the route and says nothing, so it is not
/// taken for having said it.
#[test]
fn half_a_line_is_not_taken_for_the_failure_having_been_said() {
    let world = World::new();
    let agent = world.register("Vesper", Access::Edits, Some("p1"));
    let bench = world.bench();
    let (_, key) = new_chat();
    let route = world.starting_route(&agent, &key);
    let transcript = crate::transcript::path_for(&key).unwrap();
    fs::write(
        &transcript,
        format!(r#"{{"type":"octiq_start_failed","octiq_note":"route-unstarted:{route}","#),
    )
    .unwrap();

    recover(&world.store, &bench.host).unwrap();

    assert_eq!(said(&key).len(), 1);
    assert_eq!(world.raw(&route)["status"], "abandoned");
}

/// Nobody can answer a pending route's card any more, so it goes with the
/// files copied for it, as do the folders of cards that were never saved.
/// Every other record stays.
#[test]
fn a_pending_route_is_removed_at_start_with_its_files() {
    let world = World::new();
    let agent = world.register("Vesper", Access::Edits, Some("p1"));
    let bench = world.bench();
    let kept = world.discussion(&agent).record;
    let folder = bench.host.root.join("route-files");
    let route = world.pending_route(&agent, &folder);
    let staged = bench.host.root.join("never-saved");
    crate::profile::create_dir_all(&staged).unwrap();
    let mut stored: Value = serde_json::from_slice(&fs::read(&world.store).unwrap()).unwrap();
    stored["staged_folders"] = json!([staged.to_string_lossy()]);
    fs::write(&world.store, serde_json::to_vec_pretty(&stored).unwrap()).unwrap();

    assert!(recover(&world.store, &bench.host).unwrap().is_empty());

    assert!(world.raw(&route).is_null(), "the record is gone");
    assert!(!folder.exists(), "with its files");
    assert!(!staged.exists());
    let after: Value = serde_json::from_slice(&fs::read(&world.store).unwrap()).unwrap();
    assert_eq!(after.get("staged_folders"), None);
    assert_eq!(world.raw(&kept)["status"], "confirmed");
    assert!(bench.host.starts.lock().unwrap().is_empty());
    assert!(bench.host.saved.lock().unwrap().is_empty(), "no chat row");
    assert!(bench.host.failures.lock().unwrap().is_empty());
}

/// A store holding routes in every state still loads. No page is sent one,
/// and a confirm that reaches the server anyway starts nothing.
#[test]
fn a_stored_route_loads_is_never_listed_and_cannot_be_confirmed() {
    let world = World::new();
    let agent = world.register("Vesper", Access::Edits, Some("p1"));
    let bench = world.bench();
    let handed = bench.hands_over(&world, "Vesper");
    let folder = bench.host.root.join("route-files");
    let pending = world.pending_route(&agent, &folder);
    let (_, key) = new_chat();
    let starting = world.starting_route(&agent, &key);
    for status in ["confirmed", "declined", "abandoned"] {
        world.write_record(None, &agent, |record| {
            record["status"] = json!(status);
            record["liftSettled"] = json!(true);
            record["route"]["crossProject"] = json!(true);
            record["route"]["unreadable"] = json!([{ "path": "/gone", "problem": "missing" }]);
        });
    }

    let listed = list(&world.store).expect("the store loads");
    let ids: Vec<&str> = listed.iter().map(|card| card.id.as_str()).collect();
    assert_eq!(ids, [handed.id.as_str()]);

    let before = fs::read(&world.store).unwrap();
    for id in [&pending, &starting] {
        let refused = confirm(&world.store, id, &bench.host).unwrap_err();
        assert!(refused.contains("front desk was removed"), "{refused}");
    }
    assert_eq!(fs::read(&world.store).unwrap(), before);
    assert!(bench.host.starts.lock().unwrap().is_empty());
    assert!(bench.host.saved.lock().unwrap().is_empty());
    assert!(folder.exists(), "only the next start removes it");
}
