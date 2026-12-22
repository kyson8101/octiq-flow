//! What a turn to a chat that is not on screen runs as (`chat_start_recorded`).
//!
//! A page's row of such a chat can be any age: the level may have been lowered,
//! the folder moved or the session forgotten since it was last read. So the
//! page names the chat and the words, and every setting comes from here, out of
//! the host's own records, read while nothing else can start the chat. Nothing
//! missing is filled in: a level that is not recorded is refused, never
//! defaulted.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::{Access, ChatAgent, ChatManager};

/// Every refusal the person can act on ends the same way.
const OPEN_IT: &str = "Open the chat to answer.";

/// A start from here sends the new words alone, so a chat that would need its
/// history handed over is refused: only the page can do that.
fn model_changed() -> String {
    format!("This chat's model changed since it last ran. {OPEN_IT}")
}

/// Whether the chat's own record holds anything. Asked of the record itself,
/// not of `provider_history`, which is a bounded copy for a handoff. An
/// unreadable record is an error.
fn has_history(key: &str) -> Result<bool, String> {
    let mut recorded = false;
    crate::transcript::walk(key, |_, _| recorded = true)
        .map_err(|e| format!("This chat's history could not be read: {e}. {OPEN_IT}"))?;
    Ok(recorded)
}

/// The settings of one start, as the host's records have them.
#[derive(Debug, Clone)]
pub(crate) struct Recorded {
    pub(crate) cwd: String,
    pub(crate) agent: ChatAgent,
    pub(crate) model: Option<String>,
    pub(crate) access: Access,
    pub(crate) effort: Option<String>,
    pub(crate) lite: Option<bool>,
    pub(crate) resume: Option<String>,
    pub(crate) extra_dirs: Vec<String>,
    pub(crate) env: BTreeMap<String, String>,
    pub(crate) fallback_cwd: String,
}

impl Recorded {
    /// The same settings as `chat_start` takes them, so one start path serves
    /// both doors.
    pub(crate) fn args(&self, safety_block: Option<&str>) -> Value {
        json!({
            "cwd": self.cwd,
            "agent": self.agent,
            "model": self.model,
            "access": self.access,
            "effort": self.effort,
            "lite": self.lite,
            "resume": self.resume,
            "extraDirs": self.extra_dirs,
            "env": self.env,
            "fallbackCwd": self.fallback_cwd,
            "safetyBlock": safety_block,
        })
    }
}

pub(crate) fn settings(
    chats: &ChatManager,
    projects: &crate::workspaces::WorkspaceState,
    key: &str,
) -> Result<Recorded, String> {
    read(chats, projects, key, false)
}

/// As [`settings`], for a start whose caller has no page to hand the history
/// over: a plain chat whose model changed is not refused, because the start
/// hands such a chat its own record when nothing can be resumed. A lead thread
/// gets no such handoff, so it is refused as before.
pub(crate) fn settings_handing_history(
    chats: &ChatManager,
    projects: &crate::workspaces::WorkspaceState,
    key: &str,
) -> Result<Recorded, String> {
    read(chats, projects, key, !crate::lead_threads::is_key(key))
}

fn read(
    chats: &ChatManager,
    projects: &crate::workspaces::WorkspaceState,
    key: &str,
    hands_history: bool,
) -> Result<Recorded, String> {
    let missing = |what: &str| format!("The server has no record of this chat's {what}. {OPEN_IT}");
    crate::profile::available()?;
    let id = key
        .strip_prefix("chat:")
        .ok_or_else(|| missing("settings"))?;
    let row = crate::chat_index::find(id)?
        .filter(|row| row.deleted_at.is_none())
        .ok_or_else(|| missing("settings"))?;

    let access = row
        .access
        .as_deref()
        .and_then(|level| serde_json::from_value::<Access>(json!(level)).ok())
        .ok_or_else(|| missing("access level"))?;
    let access = match crate::chat_index::access_ceiling(id) {
        Some(owed) if crate::access_request::rank(owed) < crate::access_request::rank(access) => {
            owed
        }
        _ => access,
    };
    let (agent, model) = row
        .model_id
        .as_deref()
        .and_then(crate::orchestration::parse_model_id)
        .ok_or_else(|| missing("model"))?;
    let cwd = row
        .cwd
        .as_deref()
        .filter(|cwd| !cwd.trim().is_empty())
        .ok_or_else(|| missing("folder"))?;
    // A tab that had not heard of a move may have saved the folder left behind.
    let cwd = crate::chat_index::moved_from(id, cwd).unwrap_or_else(|| cwd.to_string());
    let project = crate::workspaces::list_workspaces_impl(projects)?
        .into_iter()
        .find(|project| project.id == row.project_id)
        .ok_or_else(|| missing("project"))?;

    // For a registered chat the start itself decides the runtime and session
    // (`runtime_switch`), whatever is named here.
    let registered = !key.starts_with("chat:orch-")
        && crate::team::defaults_for_chat(&crate::team::default_path(), key)?.is_some();
    // The host's own memory of the last start is newer than a row the page
    // saves only while the chat is on its screen.
    let last = chats
        .start_context(key)
        .or_else(|| chats.orchestrations.saved_resume_context(key));
    let resume = match &last {
        Some(last) if last.agent == agent => last.session_id.clone(),
        // Another provider's session cannot be resumed.
        Some(last) if last.agent != agent && !registered && hands_history => None,
        Some(_) if !registered => return Err(model_changed()),
        _ => row.session_id.clone(),
    };
    let resume = crate::chat_index::usable_session(key, resume)?;
    // Nor can one the record says only another provider announced.
    let resume =
        resume.filter(|id| registered || !super::runtime_switch::foreign_session(key, agent, id));
    // A change of provider also leaves no last start and no session (the
    // retarget drops both). A live process takes the words as they are, and a
    // registered chat's start hands over its history itself.
    if resume.is_none()
        && !registered
        && !hands_history
        && !chats.has_process(key)
        && has_history(key)?
    {
        return Err(model_changed());
    }

    Ok(Recorded {
        cwd,
        agent,
        model,
        access,
        effort: row.effort.clone(),
        lite: last.and_then(|last| last.lite),
        resume,
        extra_dirs: project.paths,
        env: serde_json::from_value(json!(project.env)).map_err(|e| e.to_string())?,
        fallback_cwd: project.primary_path,
    })
}

#[cfg(test)]
#[path = "recorded_tests.rs"]
mod tests;
