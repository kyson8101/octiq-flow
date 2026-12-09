//! Stop against a launch: the epoch it bumps, the launch it revokes, the
//! queue it keeps. These guard the Stop and queue rules in
//! `docs/agents/queue-and-stop.md`; none of them needs a plan or a ledger.

use super::tests::{claude_session, hold};
use super::*;

/// A manager with one held chat of `agent`, holding a launch.
struct Held {
    manager: Arc<ChatManager>,
    key: String,
    session: Arc<Mutex<ChatSession>>,
}
impl Held {
    fn new(agent: ChatAgent) -> Self {
        let manager = Arc::new(ChatManager::default());
        let key = format!("chat:stop-launch-{}", uuid::Uuid::new_v4().simple());
        let session = claude_session(true);
        session.lock().unwrap().agent = agent;
        hold(&manager, &key, session.clone());
        {
            let sessions = manager.sessions.lock().unwrap();
            manager.grant_capability(&sessions, &key, &key, "test-launch");
        }
        Self {
            manager,
            key,
            session,
        }
    }
    fn launch_is_current(&self) -> bool {
        self.manager
            .current_launches
            .lock()
            .unwrap()
            .contains_key(&self.key)
    }
}
impl Drop for Held {
    fn drop(&mut self) {
        let _ = end_process(&self.manager, &self.key);
        crate::transcript::forget(&self.key);
    }
}

#[test]
fn a_stop_on_a_live_exited_one_shot_keeps_the_queue_and_delivers_each_message_once() {
    use std::io::BufRead;
    let _exec = crate::agent_provider::tests::CommandLineCodex::on();
    let held = Held::new(ChatAgent::Codex);
    let counter = held.manager.stop_epoch(&held.key);
    let epoch = counter.load(std::sync::atomic::Ordering::SeqCst);
    // The successful one-shot is still a live entry, not yet reaped.
    {
        let mut old = held.session.lock().unwrap();
        old.stdin.take();
        assert!(old.child.wait().unwrap().success());
    }
    // A durable accepted envelope is NOT a dispatch receipt.
    for (id, text) in [("user-queued-one", "first"), ("user-queued-two", "/status")] {
        assert_eq!(
            send_turn(
                held.manager.clone(),
                held.key.clone(),
                text.into(),
                None,
                None,
                Some(id.into())
            )
            .unwrap(),
            Sent::Queued
        );
        assert!(durable_user_turn_exists(&held.key, id).unwrap());
    }
    assert_eq!(held.manager.queued_messages(&held.key), 2);
    let (next, mut heard) = super::tests::capturing_claude_session();
    next.lock().unwrap().busy = false;
    // A durable envelope cannot turn a start into an accepted no-op while
    // this live entry still owns the queue (36fa3d48).
    let started = start_session(
        held.manager.clone(),
        Voice::host(held.key.clone()),
        "/never-started".into(),
        ChatAgent::Codex,
        None,
        Some(Access::Auto),
        Some("first".into()),
        None,
        None,
        None,
        None,
        None,
        None,
        Some("user-queued-one".into()),
        false,
        None,
    );
    assert!(started.unwrap_err().contains("already running"));
    assert_eq!(held.manager.queued_messages(&held.key), 2);
    let stopped = interrupt_session_with(&held.manager, &held.key, &held.key, |turn| {
        assert_eq!(turn.turn_id.as_deref(), Some("user-queued-one"));
        assert_eq!(turn.text, "first");
        hold(&held.manager, &held.key, next.clone());
        // Real pipe delivery, rather than accepting the envelope again and
        // reporting Started without sending any bytes.
        write_user_message_locked(
            &held.manager,
            &mut next.lock().unwrap(),
            &held.key,
            &turn.text,
            &turn.images,
            turn.turn_id.as_deref(),
        )?;
        for id in turn.turn_ids() {
            record_delivery(&held.key, Some(id), "dispatched");
        }
        Ok(())
    })
    .unwrap();
    assert!(stopped.stopped);
    assert_eq!(stopped.waiting, 1);
    assert!(counter.load(std::sync::atomic::Ordering::SeqCst) > epoch);
    assert_eq!(
        next.lock().unwrap().answering.as_deref(),
        Some("user-queued-one")
    );
    let mut line = String::new();
    heard.read_line(&mut line).unwrap();
    assert!(line.contains("first"));
    // Normal boundary delivers the second accepted unit once.
    end_turn_locked(
        &held.manager,
        &held.key,
        &held.key,
        &mut next.lock().unwrap(),
        true,
    );
    line.clear();
    heard.read_line(&mut line).unwrap();
    assert!(line.contains("/status"));
    assert_eq!(
        next.lock().unwrap().answering.as_deref(),
        Some("user-queued-two")
    );
    assert_eq!(held.manager.queued_messages(&held.key), 0);
    assert!(!held.manager.handoffs.lock().unwrap().contains(&held.key));
    let deliveries = crate::transcript::of_type(&held.key, "octiq_user_turn_delivery");
    for id in ["user-queued-one", "user-queued-two"] {
        assert_eq!(
            deliveries
                .iter()
                .filter(|event| event["uuid"] == id && event["state"] == "dispatched")
                .count(),
            1,
            "{id}: {deliveries:?}"
        );
    }
}

#[test]
fn revoking_a_launch_needs_neither_the_session_table_nor_a_session_lock() {
    let held = Held::new(ChatAgent::Claude);
    let counter = held.manager.stop_epoch(&held.key);
    let epoch = counter.load(std::sync::atomic::Ordering::SeqCst);
    let _table = held.manager.sessions.lock().unwrap();
    let _session = held.session.lock().unwrap();
    // The Stop's first step can run while both chat locks are held elsewhere.
    held.manager.revoke_launch(&held.key);
    assert!(counter.load(std::sync::atomic::Ordering::SeqCst) > epoch);
    assert!(!held.launch_is_current(), "the launch is gone");
}

#[test]
fn a_stop_on_a_live_exited_one_shot_revokes_its_launch() {
    let _exec = crate::agent_provider::tests::CommandLineCodex::on();
    let held = Held::new(ChatAgent::Codex);
    assert!(relaunches_to_continue(ChatAgent::Codex));
    assert!(held.launch_is_current());
    {
        let mut session = held.session.lock().unwrap();
        session.stdin.take();
        assert!(session.child.wait().unwrap().success());
    }
    // The exited process is still IN the table: exercise the live one-shot
    // branch, never the no-session Stop branch.
    assert!(held
        .manager
        .sessions
        .lock()
        .unwrap()
        .contains_key(&held.key));
    let epoch = held.manager.stop_epoch(&held.key);
    let before_stop = epoch.load(std::sync::atomic::Ordering::SeqCst);
    chat_interrupt_impl(&held.manager, held.key.clone()).unwrap();
    assert!(epoch.load(std::sync::atomic::Ordering::SeqCst) > before_stop);
    assert!(!held.launch_is_current());
}

#[test]
fn a_stop_and_a_concurrent_start_session_finish_within_the_timeout() {
    // A bad cwd guarantees no real provider/model is ever launched, while
    // still traversing the workspace admissions and the session table.
    for iteration in 0..12 {
        let stopped = iteration % 2 == 1;
        let held = Arc::new(Held::new(ChatAgent::Claude));
        let root = crate::test_dir::TestDir::new("stop-launch-concurrent-start");
        let cwd = root.join("missing").to_string_lossy().to_string();
        let barrier = Arc::new(std::sync::Barrier::new(3));
        let (done, received) = std::sync::mpsc::channel();
        let start_held = held.clone();
        let start_barrier = barrier.clone();
        let start_done = done.clone();
        thread::spawn(move || {
            start_barrier.wait();
            let result = start_session(
                start_held.manager.clone(),
                Voice::host(format!("chat:start-{}", uuid::Uuid::new_v4())),
                cwd,
                ChatAgent::Claude,
                None,
                Some(Access::Auto),
                Some("never run".into()),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                false,
                None,
            );
            assert!(result.is_err());
            start_done.send(()).unwrap();
        });
        let stop_held = held.clone();
        let stop_barrier = barrier.clone();
        thread::spawn(move || {
            stop_barrier.wait();
            if stopped {
                stop_held.manager.revoke_launch(&stop_held.key);
            }
            done.send(()).unwrap();
        });
        barrier.wait();
        received
            .recv_timeout(Duration::from_secs(10))
            .expect("start/stop must not deadlock");
        received
            .recv_timeout(Duration::from_secs(10))
            .expect("stop/start must not deadlock");
        assert_eq!(held.launch_is_current(), !stopped);
    }
}
