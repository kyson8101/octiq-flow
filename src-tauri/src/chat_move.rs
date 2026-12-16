//! The one move of a chat into a worktree of its own, made because the person
//! asked for it (`chat_move_to_worktree`).
//!
//! A chat has at most one worktree, and only the person decides when. A chat
//! started without one may be moved into one later, from its current branch,
//! while nothing is under way in it. Nothing is stored to say it was moved:
//! a chat already in a linked worktree is simply never offered the move.
//!
//! The order, with workspace lifecycle held still throughout: the idle agent
//! is stopped, the chat is claimed so nothing starts it, eligibility is
//! checked a last time, and only then is the worktree made and the chat told.
//! Nothing is removed; uncommitted work stays in the folder that is left.
//!
//! Claude and Codex resume a conversation by id in another folder. Pi takes
//! its folder from the session file it resumes, so it would keep working in
//! the old one, and Antigravity was not verified: both are refused.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::json;

use crate::agent_chat::{ChatAgent, ChatManager};
use crate::chat_index::ChatMeta;
use crate::git::run_git;
use crate::workspaces::Workspace;

const BUSY: &str = "This chat is still working, or has work waiting. Move it when it is idle.";

/// What the page is told about the move for one chat.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(crate) enum Offer {
    /// Nothing to offer: the chat has its worktree, or could never have one.
    None,
    /// The chat could have a worktree, but not this way or not now.
    Refused { reason: String },
    /// `branch` is what the worktree would start from.
    Ready { branch: String },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Moved {
    pub cwd: String,
    pub branch: String,
    pub left: String,
}

struct Found {
    meta: ChatMeta,
    cwd: String,
    branch: String,
    agent: ChatAgent,
    env: std::collections::BTreeMap<String, String>,
}

/// Why a chat is not moved: `Never` says nothing to the person.
enum No {
    Never(String),
    Now(String),
}

fn never(why: &str) -> No {
    No::Never(why.into())
}

/// Every condition of the move, read afresh.
fn eligible(chats: &ChatManager, projects: &[Workspace], chat_id: &str) -> Result<Found, No> {
    let key = format!("chat:{chat_id}");
    if crate::lead_threads::is_id(chat_id) {
        return Err(never("A lead thread works in the main checkout."));
    }
    chats
        .orchestrations
        .require_user_chat(&key)
        .map_err(No::Never)?;
    let meta = crate::chat_index::list()
        .into_iter()
        .find(|meta| meta.id == chat_id && meta.deleted_at.is_none())
        .ok_or_else(|| never("This chat is not saved."))?;
    if meta.lead_of.is_some() {
        return Err(never("A lead thread works in the main checkout."));
    }
    let project = projects
        .iter()
        .find(|project| project.id == meta.project_id)
        .filter(|project| !project.name.trim().eq_ignore_ascii_case("general"))
        .ok_or_else(|| never("This chat has no code project."))?;
    let cwd = meta
        .cwd
        .clone()
        .filter(|cwd| Path::new(cwd).is_dir())
        .ok_or_else(|| never("This chat has no folder yet."))?;
    if run_git(&cwd, &["rev-parse", "--show-toplevel"]).is_none() {
        return Err(never("This chat's folder is not a Git repository."));
    }
    if crate::git_ops::in_linked_worktree(&cwd) {
        return Err(never("This chat already works in its own worktree."));
    }
    let branch = run_git(&cwd, &["branch", "--show-current"])
        .map(|branch| branch.trim().to_string())
        .filter(|branch| !branch.is_empty())
        .ok_or_else(|| {
            No::Now("This checkout is not on a branch. Switch to a branch first.".into())
        })?;
    let agent = match meta.model_id.as_deref().and_then(|id| id.split_once(':')) {
        Some(("claude", _)) => ChatAgent::Claude,
        Some(("codex", _)) => ChatAgent::Codex,
        Some(("pi", _)) => {
            return Err(No::Now("A Pi chat cannot be moved: Pi resumes a conversation in the folder it started in. Start a new chat with New worktree on instead.".into()))
        }
        Some(("antigravity", _)) => {
            return Err(No::Now("An Antigravity chat cannot be moved: resuming its conversation in another folder is not verified. Start a new chat with New worktree on instead.".into()))
        }
        _ => return Err(never("This chat has no saved model.")),
    };
    if chats.turn_in_flight(&key)
        || chats.has_queued_turns(&key)
        || chats.completing_turn(&key).is_some()
        || chats.auto_resumes.waits(&key)
        || !chats.running_background(&key).is_empty()
        || chats.jobs.has_running(&key)
    {
        return Err(No::Now(BUSY.into()));
    }
    if chats
        .orchestrations
        .has_active_workers_of(&key)
        .map_err(No::Now)?
    {
        return Err(No::Now(
            "A worker of this chat's run is still at work. Move it when the workers are done."
                .into(),
        ));
    }
    Ok(Found {
        env: project.env.clone(),
        meta,
        cwd,
        branch,
        agent,
    })
}

pub(crate) fn offer(chats: &ChatManager, projects: &[Workspace], chat_id: &str) -> Offer {
    match eligible(chats, projects, chat_id) {
        Ok(found) => Offer::Ready {
            branch: found.branch,
        },
        Err(No::Now(reason)) => Offer::Refused { reason },
        Err(No::Never(_)) => Offer::None,
    }
}

fn why(no: No) -> String {
    match no {
        No::Never(why) | No::Now(why) => why,
    }
}

/// The folder in the new worktree that stands for the old one. A folder git
/// does not track is not there, so its nearest parent that is.
fn existing(folder: &str) -> String {
    // Collected again from its parts, which drops a trailing separator.
    let mut path: PathBuf = Path::new(folder).components().collect();
    while !path.is_dir() && path.pop() {}
    path.to_string_lossy().into_owned()
}

pub(crate) fn move_to_worktree(
    chats: &ChatManager,
    projects: &[Workspace],
    chat_id: &str,
) -> Result<Moved, String> {
    let key = format!("chat:{chat_id}");
    let _lifecycle = chats.orchestrations.hold_workspace_lifecycle()?;
    eligible(chats, projects, chat_id).map_err(why)?;
    chats.end_if_idle(&key)?;
    let _claim = chats.claim_start(&key).map_err(|_| BUSY.to_string())?;
    // Last, with nothing able to start the chat or hand a worker its folder.
    let found = eligible(chats, projects, chat_id).map_err(why)?;
    let prepared = crate::git_ops::git_prepare_chat_workspace(
        found.cwd.clone(),
        found.branch.clone(),
        true,
        found.meta.title.clone(),
        chat_id.to_string(),
    )?;
    let cwd = existing(&prepared.cwd);
    let made = |error: String| {
        format!("A worktree was made at {cwd}, but the chat was not moved into it: {error}")
    };
    chats
        .orchestrations
        .follow_chat_move(&key, &cwd)
        .map_err(made)?;
    let listed = crate::chat_index::move_cwd(chat_id, &found.cwd, &cwd)
        .and_then(|listed| listed.then_some(()).ok_or("the chat is gone".into()));
    if let Err(error) = listed {
        let _ = chats.orchestrations.follow_chat_move(&key, &found.cwd);
        return Err(made(error));
    }
    crate::agent_chat::announce_index_change(chat_id, false);
    chats.follow_move(&key, &cwd);

    let mut notice = format!(
        "This chat moved to its own worktree {cwd}, on branch {} from {}. Uncommitted changes stayed in {}.",
        prepared.branch, found.branch, found.cwd
    );
    // Claude Code resumes by id from any folder; the carry is for a CLI that
    // only looks under the folder it is started in.
    if let (ChatAgent::Claude, Some(session)) = (found.agent, found.meta.session_id.as_deref()) {
        let carried = crate::chat_recover::claude_projects_root(Some(&found.env))
            .ok_or_else(|| "Claude's session folder could not be found".to_string())
            .and_then(|root| {
                crate::chat_recover::carry_claude_session(&root, session, Path::new(&cwd))
            });
        if let Err(error) = carried {
            notice.push_str(&format!(
                " Claude's earlier session could not be carried over ({error}), so the agent may start without its memory of this conversation."
            ));
        }
    }
    crate::chat_task::expire(chat_id);
    crate::diagnostics::record(found.agent, &key, "moved", &notice);
    crate::chat_recover::owe_note(
        &key,
        format!(
            "[OctiqFlow] The person moved this chat to its own worktree. You are now running in {cwd}, on branch {} created from {}. Edit files here, not under {}; anything not committed there did not come along.",
            prepared.branch, found.branch, found.cwd
        ),
    );
    crate::agent_chat::record_chat_event(
        &key,
        json!({
            "type": "octiq_chat_moved",
            "from": found.cwd,
            "cwd": cwd,
            "branch": prepared.branch,
            "text": notice,
        }),
    );
    Ok(Moved {
        cwd,
        branch: prepared.branch,
        left: found.cwd,
    })
}

#[cfg(test)]
mod tests;
