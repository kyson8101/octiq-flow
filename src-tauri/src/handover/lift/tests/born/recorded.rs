//! A chat is started only once the record that says so is on disk: the
//! settings read from the roster and the mark that this build starts it, in
//! one write, before the start. A start whose record cannot be saved is
//! refused.
//!
//! Real `request`, `confirm` and `recover` on the profile's own stores. The
//! agent's process is `FakeHost`, which also keeps what the handover store
//! held at the moment of each start (`watch_store`), and breaks the store
//! before the start (`break_store_at_check`).
use super::*;
use crate::bus::tap::Tap;
use crate::handover::{INTERRUPTED, NOT_RECORDED};

impl Bench {
    fn watches(&self, world: &World) {
        *self.host.watch_store.lock().unwrap() = Some(world.store.clone());
    }

    /// The record `id` as the disk held it when each chat was started.
    fn on_disk_at_start(&self, id: &str) -> Vec<Value> {
        let held = self.host.store_at_start.lock().unwrap();
        held.iter()
            .map(|bytes| {
                let stored: Value = serde_json::from_slice(bytes).unwrap();
                stored["handovers"][id].clone()
            })
            .collect()
    }

    fn starts(&self) -> usize {
        self.host.starts.lock().unwrap().len()
    }
}

/// What a tap on a record heard, as the status each announcement gave.
fn statuses(tap: &Tap) -> Vec<String> {
    tap.heard()
        .into_iter()
        .map(|(event, payload)| {
            assert_eq!(event, "handover-changed");
            payload["status"].as_str().unwrap().to_owned()
        })
        .collect()
}

/// A pending card's confirm saves the record before the start, and `launch`
/// does not save it a second time. Where a worktree is made, the record is
/// saved again with it.
#[test]
fn the_record_is_saved_once_before_the_start() {
    for prepared in [false, true] {
        let world = World::new();
        world.register("Vesper", Access::Edits, Some("p1"));
        let bench = world.bench();
        bench.watches(&world);

        let handed = bench.hands_over(&world, "Vesper");
        assert_eq!(handed.workspace.mode, "worktree");
        if prepared {
            let made = bench.host.root.join("made-before");
            world.rewrite(&handed.id, |record| {
                record["workspace"]["preparedCwd"] = json!(made.to_string_lossy());
            });
        }
        let tap = Tap::on(&handed.id);
        confirm(&world.store, &handed.id, &bench.host).expect("the chat is started");

        let said: &[&str] = if prepared {
            &["starting", "confirmed"]
        } else {
            &["starting", "starting", "confirmed"]
        };
        assert_eq!(statuses(&tap), said, "prepared: {prepared}");
        let at_start = bench.on_disk_at_start(&handed.id);
        assert_eq!(at_start.len(), 1, "prepared: {prepared}");
        assert_eq!(at_start[0]["status"], "starting");
        assert_eq!(at_start[0]["liftSettled"], true);
        let made = *bench.host.worktrees.lock().unwrap();
        assert_eq!(made, usize::from(!prepared), "prepared: {prepared}");
    }
}

/// A handover left starting: the record is saved before its start, whether
/// its worktree is still to be made or was made by an attempt before.
#[test]
fn a_handover_left_starting_is_recorded_before_its_chat_starts() {
    for prepared in [false, true] {
        let world = World::new();
        world.register("Vesper", Access::Edits, Some("p1"));
        let bench = world.bench();
        let handed = bench.hands_over(&world, "Vesper");
        assert_eq!(handed.kind, Kind::Handover);
        assert_eq!(handed.workspace.mode, "worktree");
        let made = bench.host.root.join("made-before");
        world.as_an_earlier_build_left(&handed.id, |record| {
            record["status"] = json!("starting");
            record["decidedAt"] = json!(2);
            record["targetChatKey"] = json!("chat:handed-over");
            if prepared {
                record["workspace"]["preparedCwd"] = json!(made.to_string_lossy());
            }
        });
        bench.watches(&world);

        confirm(&world.store, &handed.id, &bench.host).expect("the chat is started");

        let made_now = *bench.host.worktrees.lock().unwrap();
        assert_eq!(made_now, usize::from(!prepared), "prepared: {prepared}");
        let at_start = bench.on_disk_at_start(&handed.id);
        assert_eq!(at_start.len(), 1);
        assert_eq!(at_start[0]["status"], "starting");
        assert_eq!(at_start[0]["settings"]["access"], "edits");
        assert_eq!(at_start[0]["liftSettled"], true);
        assert!(at_start[0]["workspace"]["preparedCwd"].is_string());
        assert_eq!(world.raw(&handed.id)["status"], "confirmed");
    }
}

/// What the person sees when the start is refused: the card as it was, so
/// Try again and Give up are still on it, and Try again goes through the
/// same save.
#[test]
fn a_refused_start_leaves_the_card_its_try_again_and_give_up() {
    let world = World::new();
    world.register("Vesper", Access::Edits, Some("p1"));
    let bench = world.bench();
    let handed = bench.hands_over(&world, "Vesper");
    world.as_an_earlier_build_left(&handed.id, |record| {
        record["status"] = json!("starting");
        record["decidedAt"] = json!(2);
        record["targetChatKey"] = json!("chat:handed-over");
    });
    // This build's start of the server: the card says it was interrupted.
    assert!(recover(&world.store, &bench.host).unwrap().is_empty());
    let card = world.raw(&handed.id);
    assert_eq!(card["status"], "starting");
    assert_eq!(card["error"], INTERRUPTED);
    assert_eq!(card["abandonable"], true);
    assert_eq!(card.get("liftSettled"), None, "nothing started it yet");

    *bench.host.break_store_at_check.lock().unwrap() = Some(world.store.clone());
    let refused = confirm(&world.store, &handed.id, &bench.host).unwrap_err();
    mend_store(&world.store);

    assert!(refused.starts_with(NOT_RECORDED), "{refused}");
    assert_eq!(bench.starts(), 0);
    assert_eq!(
        *bench.host.worktrees.lock().unwrap(),
        0,
        "no worktree is made"
    );
    assert!(bench.host.saved.lock().unwrap().is_empty(), "no chat row");
    assert_eq!(world.raw(&handed.id), card, "the card is as it was");

    // Try again, with the store back.
    bench.watches(&world);
    confirm(&world.store, &handed.id, &bench.host).expect("the chat is started");
    assert_eq!(bench.starts(), 1);
    let at_start = bench.on_disk_at_start(&handed.id);
    assert_eq!(at_start[0]["liftSettled"], true);
    assert_eq!(at_start[0]["settings"]["access"], "edits");
    assert_eq!(world.raw(&handed.id)["status"], "confirmed");
}
