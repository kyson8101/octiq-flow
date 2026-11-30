//! Keeps finished Codex worker threads out of the person's Codex app.
//!
//! A worker's thread is a durable app-server thread, not `--ephemeral`: a
//! decision on a gate, a reopened task, a message to the worker or a server
//! restart all resume it by id. So it stays on disk, and is only ARCHIVED
//! (`codex archive <id>`) once the work it belongs to is over: the
//! coordinating chat is completed, the mission is closed or abandoned, the run
//! or the worker is archived. Archiving hides it from Codex's Recents and keeps
//! the rollout, and a resume of an archived thread is answered "is archived"
//! by app-server, so `agent_chat` unarchives and asks again
//! (`unarchive_for_resume`). Restoring a worker in OctiqFlow unarchives it too.
//!
//! Best effort throughout: none of these is a decision, a failure is logged
//! and never stops what triggered it, and archive runs off the caller's thread.

use std::process::Stdio;
use std::time::{Duration, Instant};

use crate::agent_chat::{ChatAgent, ChatManager};

/// What app-server says when asked to resume an archived thread
/// (codex-cli 0.171: "session <id> is archived. Run `codex unarchive <id>`…").
pub(crate) fn is_archived_refusal(why: &str) -> bool {
    why.contains("is archived")
}

/// The Codex thread ids of these worker chats, from the start context each
/// one is resumed with. Chats of another agent, and chats that never learned
/// a session id, have none.
pub(crate) fn worker_threads(chats: &ChatManager, worker_keys: &[String]) -> Vec<String> {
    let mut ids: Vec<String> = worker_keys
        .iter()
        .filter_map(|key| chats.orchestrations.saved_resume_context(key))
        .filter(|start| start.agent() == ChatAgent::Codex)
        .filter_map(|start| start.session_id().map(str::to_string))
        .filter(|id| crate::agent_provider::safe_session_id(id).is_some())
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// Archive these threads in the background. One that is already archived, or
/// was never written, is answered "no rollout found" and left alone.
pub(crate) fn archive_later(ids: Vec<String>) {
    if ids.is_empty() {
        return;
    }
    #[cfg(test)]
    {
        tests::record("archive", &ids);
    }
    #[cfg(not(test))]
    std::thread::spawn(move || {
        for id in ids {
            if let Err(why) = run("archive", &id) {
                eprintln!("codex: could not archive worker thread {id}: {why}");
            }
        }
    });
}

/// Bring these threads back in the background (a restored worker).
pub(crate) fn unarchive_later(ids: Vec<String>) {
    if ids.is_empty() {
        return;
    }
    #[cfg(test)]
    {
        tests::record("unarchive", &ids);
    }
    #[cfg(not(test))]
    std::thread::spawn(move || {
        for id in ids {
            let _ = run("unarchive", &id);
        }
    });
}

/// Unarchive one thread before resuming it, waiting for the answer. A thread
/// that is not archived is answered "no archived rollout found", which is
/// fine: the resume that follows says what is really wrong, if anything.
pub(crate) fn unarchive_for_resume(id: &str) {
    #[cfg(test)]
    {
        tests::record("unarchive", &[id.to_string()]);
    }
    #[cfg(not(test))]
    if let Err(why) = run("unarchive", id) {
        eprintln!("codex: could not unarchive thread {id} before resuming it: {why}");
    }
}

#[cfg_attr(test, allow(dead_code))]
fn run(verb: &str, id: &str) -> Result<(), String> {
    let id = crate::agent_provider::safe_session_id(id).ok_or("not a session id")?;
    let shell = crate::proc::resolve_agent_shell(
        std::env::var("SHELL").ok(),
        std::env::var("LOCALAPPDATA").ok(),
        cfg!(windows),
        &crate::proc::find_executable,
    )?;
    let line = format!("codex {verb} {}", crate::agent_provider::sh_quote(&id));
    let mut cmd = shell.command(&line);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    crate::proc::no_console(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() > Duration::from_secs(20) => {
                let _ = child.kill();
                return Err("timed out".into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(e.to_string()),
        }
    }
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if output.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&output.stderr);
    // Already in the state asked for: nothing to do.
    if why.contains("no rollout found") || why.contains("no archived rollout found") {
        return Ok(());
    }
    Err(why.trim().to_string())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::RefCell;

    thread_local! {
        static CALLS: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn record(verb: &str, ids: &[String]) {
        CALLS.with(|c| {
            c.borrow_mut()
                .extend(ids.iter().map(|id| (verb.to_string(), id.clone())))
        });
    }

    /// What this test thread asked Codex to archive or unarchive, cleared.
    pub(crate) fn take() -> Vec<(String, String)> {
        CALLS.with(|c| std::mem::take(&mut *c.borrow_mut()))
    }

    #[test]
    fn the_resume_refusal_codex_gives_is_recognised() {
        assert!(super::is_archived_refusal(
            "session 01a22a81-d0b9-7861-95ad-092eeb7b66f4 is archived. Run `codex unarchive 01a22a81-d0b9-7861-95ad-092eeb7b66f4` to unarchive it first."
        ));
        assert!(!super::is_archived_refusal(
            "no rollout found for thread id 01a22a81-d0b9-7861-95ad-092eeb7b66f4"
        ));
    }
}
