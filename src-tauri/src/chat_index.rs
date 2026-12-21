//! Which chats exist.
//!
//! `transcript.rs` keeps what was SAID in each chat. This keeps the far smaller
//! question of which chats there are at all — the list you see in the sidebar,
//! with enough beside each entry to open it: its project, its title, and the
//! agent session id that continues it.
//!
//! It lives here rather than in the browser for one reason: a chat started on a
//! phone did not exist on the laptop. The record of what was said moved to the
//! server first; without the index, no other device knew there was anything to
//! ask for.
//!
//! ## Why the messages are NOT here
//!
//! They would be the bulk of it, and they are already written down once, in the
//! chat's own JSONL. Keeping a second copy means keeping two things in step —
//! and it is exactly the copy that grows without limit. Opening a chat replays
//! its transcript instead, so this file stays small enough to rewrite whole on
//! every change.
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::access_request::rank;
use crate::agent_provider::Access;

/// A deleted chat remains restorable for one day. The transcript is the
/// valuable half; keeping its small index row beside it makes restore a single
/// metadata change instead of a file move that can be interrupted halfway.
pub const DELETED_CHAT_TTL_MS: i64 = 24 * 60 * 60 * 1000;

/// One chat, as the sidebar needs it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMeta {
    pub id: String,
    /// Host-owned identity of the one ongoing thread for a lead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_of: Option<String>,
    pub project_id: String,
    #[serde(default)]
    pub title: String,
    /// Short copy for the task list. The complete response stays in the
    /// transcript; this keeps list rendering independent of opening the chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_response: Option<String>,
    /// Host-owned. The host writes `latest_response` itself at the agent's
    /// readable-output boundary (`set_host_preview`) and counts each change
    /// here, so the preview of a chat nobody has open is current. A browser
    /// save carries the version it last heard; its text is taken only when
    /// that is still the host's (`upsert`), so a stale tab can never put an
    /// older response back. Zero: the host has not written one.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub latest_response_version: u64,
    /// True when the user named the chat explicitly. This keeps a deliberately
    /// chosen `New chat` distinct from the inferred placeholder.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub custom_title: bool,
    /// Server-owned: an agent has replaced the inferred title. Ordinary
    /// browser saves must carry this title forward even before they hear it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub agent_title: bool,
    /// The agent's own session id, for resuming the conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The exact directory this chat runs in. It can be a linked worktree and
    /// therefore must not be reconstructed from the project's default path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// What it was held under, so reopening does not silently change either.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<String>,
    /// How hard the agent thinks in this chat. A resumed process is started
    /// with it, so a chat set to `high` does not come back at whatever level
    /// the page last held. A save that omits it keeps the recorded one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// When it started. This never changes, even as recent activity reorders the list.
    #[serde(default)]
    pub created_at: i64,
    /// Latest meaningful activity: a user send or a completed agent turn.
    /// Streaming deltas deliberately keep the previous value.
    #[serde(default)]
    pub updated_at: i64,
    /// When a viewer last opened this chat, shared across every device — a chat
    /// read on the phone must not still show unread on the laptop. Absent means
    /// never opened since this field shipped; the client treats that the same
    /// as "as old as the chat itself" rather than forcing every pre-existing
    /// chat to read as unread the day this landed. Moved forward only, by
    /// `mark_read`; an ordinary save (rename, pin) carries whatever the caller
    /// already knows, same as every other field here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_at: Option<i64>,
    /// Kept at the top of its project, above every newer chat. Left out of the
    /// file when false, so an index written before pins existed reads back
    /// exactly as it was written.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    /// When the person ticked this chat off by hand. Nothing infers it: the
    /// agent's own report and the git verification in `chat_task.rs` answer
    /// "did the work land", and neither answers "am I finished with this".
    ///
    /// A TIME rather than a flag, because the tick has to retire itself. A
    /// chat counts as done only while `done_at >= updated_at` (see
    /// `is_done`), so the next user send or completed turn un-ticks it
    /// without anything having to remember to — and without a second write
    /// racing the one that recorded the activity.
    ///
    /// Server-owned, like `read_at`: an ordinary save carries whatever the
    /// sending browser held when it was QUEUED, which can predate a tick made
    /// on another device a moment ago. Only `set_done` moves it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_at: Option<i64>,
    /// The tick was made by the host when a completion ended
    /// (`agent_chat::chat_complete_impl`), and holds until the chat is
    /// started again.
    ///
    /// `updated_at` is raised for a turn's end by the host (`record_turn_end`)
    /// and by a tab showing the chat, either a moment after the host ticked
    /// the chat for that same turn. Left to `is_done` alone, the turn that
    /// earned the tick would retire it. While this is set both writes move
    /// `done_at` up with the activity they carry, and the next start of the
    /// chat takes tick and hold away together (`reopen`). A tick made by hand
    /// is never held.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub done_held: bool,
    /// Soft-deleted chats stay in the index, but not in the active list. The
    /// reaper removes this row and its transcript after `DELETED_CHAT_TTL_MS`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<i64>,
    /// Incremented on restore. A browser includes the generation it deleted,
    /// so a delayed retry from before a restore cannot bury the chat again.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub generation: u64,
    /// Where the chat was PLANNED to run, as decided before its first turn —
    /// automatically, by the person's Advanced choices, or by the person in
    /// an ordinary chat. What actually happened is verified separately with
    /// git (`chat_task.rs`); the two are kept apart so a plan is never shown
    /// as a fact. Written once: later saves cannot rewrite the plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch: Option<LaunchPlan>,
}

/// The execution environment a chat was planned to start in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchPlan {
    pub project_id: String,
    #[serde(default)]
    pub project_name: String,
    /// The folder the plan started from, before any worktree was made.
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub base_branch: String,
    #[serde(default)]
    pub new_worktree: bool,
    #[serde(default)]
    pub use_sandbox: bool,
    /// Whether OctiqFlow was asked to prepare git (branch, worktree) first.
    #[serde(default)]
    pub prepare: bool,
    /// `auto`, `advanced` or `person`.
    pub chosen_by: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub decided_at: i64,
}

impl LaunchPlan {
    /// Bounded, and only the three known deciders.
    fn checked(mut self) -> Option<Self> {
        if !matches!(self.chosen_by.as_str(), "auto" | "advanced" | "person") {
            return None;
        }
        let clip = |text: &mut String, max: usize| {
            if text.chars().count() > max {
                *text = text.chars().take(max).collect();
            }
        };
        clip(&mut self.project_id, 200);
        clip(&mut self.project_name, 200);
        clip(&mut self.path, 4096);
        clip(&mut self.base_branch, 255);
        clip(&mut self.reason, 300);
        Some(self)
    }
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

impl ChatMeta {
    /// Ticked off, and nothing has happened since. The comparison IS the
    /// auto-clear: a chat marked done at noon and written to at one o'clock is
    /// not done any more, and no second write was needed to say so.
    pub fn is_done(&self) -> bool {
        self.done_at.is_some_and(|at| at >= self.updated_at)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Index {
    #[serde(default)]
    chats: Vec<ChatMeta>,
    /// Host-only revocations: stale tabs must never restore a cleared native id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    forgotten_sessions: BTreeMap<String, Vec<String>>,
    /// The folder each moved chat left (`chat_move`): a stale tab's save
    /// must never send the chat back there.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    moved_from: BTreeMap<String, String>,
}

/// Serialises writes. Two devices can save at the same moment, and a
/// read-modify-write on a shared file is exactly where one silently wins.
static LOCK: Mutex<()> = Mutex::new(());

fn path() -> Option<PathBuf> {
    // Shared with transcript.rs, and overridden together in tests — the two
    // records must always be looked for in the same place, or reconcile would
    // compare a test index against real transcripts.
    Some(crate::transcript::chats_dir()?.join("index.json"))
}

/// Why the index could not be read. The distinction matters exactly once, in
/// `reconcile`: "there is no file yet" is a first run and says nothing is
/// wrong, while "there is a file and it did not parse" means the list of chats
/// is temporarily unknown — and acting on an unknown list as though it were an
/// empty one deletes every transcript on the machine.
#[derive(Debug)]
struct Unreadable;

/// The index at a given path, or `Unreadable` when a file is there and did not
/// make sense. A missing file is not an error: it is an empty index, correctly.
///
/// Takes the path so the rule can be tested on a file of its own — the real one
/// is shared by every test in this module, and a test that wrote nonsense into
/// it would break the others.
fn read_path(path: &std::path::Path) -> Result<Index, Unreadable> {
    // "No file" is an empty index only in a profile folder that is there
    // (`profile::read`): one that went as this was read is unknown, not empty.
    match crate::profile::read(path, |error| error.to_string()) {
        Ok(Some(raw)) => serde_json::from_slice(&raw).map_err(|_| Unreadable),
        Ok(None) => Ok(Index::default()),
        Err(_) => Err(Unreadable),
    }
}

fn read_checked() -> Result<Index, Unreadable> {
    #[cfg(test)]
    {
        let pause = tests::READ_PAUSE.with(|slot| {
            let mut slot = slot.borrow_mut();
            match slot.as_mut() {
                Some((remaining, _)) if *remaining > 0 => {
                    *remaining -= 1;
                    None
                }
                Some(_) => slot.take().map(|(_, pause)| pause),
                None => None,
            }
        });
        if let Some(pause) = pause {
            pause();
        }
    }
    let Some(path) = path() else {
        return Err(Unreadable);
    };
    let stamp = crate::file_memo::Memo::<Index>::stamp(&path);
    // The copy answers only for the folder this server started in: `path`
    // asks the profile on every call, and has none for a folder that is
    // away or replaced.
    if let Some(index) = stamp.as_ref().and_then(|stamp| LAST_READ.get(&path, stamp)) {
        return Ok((*index).clone());
    }
    #[cfg(test)]
    tests::PARSED.with(|parsed| parsed.set(parsed.get() + 1));
    let index = read_path(&path)?;
    if let Some(stamp) = stamp {
        LAST_READ.put(&path, stamp, std::sync::Arc::new(index.clone()));
    }
    Ok(index)
}

/// The last parse of the index. About 60 callers read the whole index (3.4
/// MB, 4,046 rows live), several of them every few seconds (`retry::warm`
/// every 3 s), and each parsed it again.
static LAST_READ: crate::file_memo::Memo<Index> = crate::file_memo::Memo::new();

fn read() -> Index {
    read_checked().unwrap_or_default()
}

/// Move an index we could not parse out of the way, once, keeping whatever it
/// held for recovery.
///
/// Without this the next `upsert` would write a fresh list straight over it:
/// the unreadable file is treated as empty, so a single new chat would become
/// the only chat there had ever been. Renaming costs one stray file and makes
/// that unrecoverable case recoverable.
fn preserve_unreadable() {
    let Some(path) = path() else {
        return;
    };
    if !path.exists() {
        return;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let kept = path.with_file_name(format!("index.unreadable-{stamp}.json"));
    if fs::rename(&path, &kept).is_ok() {
        eprintln!(
            "[chats] index.json could not be parsed; kept it as {} and started a new one",
            kept.display()
        );
    }
}

/// Write the whole file. Through a temporary file and a rename, so a process
/// that dies mid-write leaves the previous list intact rather than half of the
/// new one — losing the last change beats losing every chat.
fn write(index: &Index) -> Result<(), String> {
    #[cfg(test)]
    if tests::WRITES_FAIL.get() {
        return Err("the disk is full".into());
    }
    let Some(path) = path() else {
        // The chats folder is only ever missing with the profile folder
        // itself, and that has its own words.
        return Err(crate::profile::available()
            .err()
            .unwrap_or_else(|| "could not find the profile folder".into()));
    };
    // Compact: nobody reads it by eye, and it is rewritten as often as once
    // a second while a chat streams (`PreviewBatch`).
    let body = serde_json::to_vec(index).map_err(|e| e.to_string())?;
    let temp = path.with_extension("json.tmp");
    LAST_READ.forget(&path);
    fs::write(&temp, body).map_err(|e| crate::profile::write_error(&temp, e))?;
    let renamed = fs::rename(&temp, &path).map_err(|e| crate::profile::write_error(&path, e));
    LAST_READ.forget(&path);
    renamed
}

/// Native ids revoked by /clear, retained across restarts and browser saves.
/// The chat key is kept verbatim, including non-sidebar host chat keys.
pub(crate) fn forgotten_sessions(key: &str) -> Result<std::collections::BTreeSet<String>, String> {
    crate::profile::available()?;
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let index = read_checked().map_err(|_| "the chat index could not be read".to_owned())?;
    Ok(index
        .forgotten_sessions
        .get(key)
        .into_iter()
        .flatten()
        .cloned()
        .collect())
}

pub(crate) fn usable_session(key: &str, session: Option<String>) -> Result<Option<String>, String> {
    let Some(session) = session else {
        return Ok(None);
    };
    Ok((!forgotten_sessions(key)?.contains(&session)).then_some(session))
}

/// Save the revocation before removing any history. Only native ids change;
/// lead identity, runtime settings and registration remain exactly as recorded.
pub(crate) fn forget_sessions(key: &str, sessions: Vec<String>) -> Result<(), String> {
    revoke_sessions(key, sessions, true)
}

/// Revoke an init overtaken by Stop without clearing another known id.
pub(crate) fn revoke_late_session(key: &str, session: &str) -> Result<(), String> {
    revoke_sessions(key, vec![session.into()], false)
}

fn revoke_sessions(
    key: &str,
    mut sessions: Vec<String>,
    clear_current: bool,
) -> Result<(), String> {
    crate::profile::available()?;
    if crate::transcript::path_for(key).is_none() {
        crate::profile::available()?;
        return Err("invalid chat key".into());
    }
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut index = read_checked().map_err(|_| "the chat index could not be read".to_owned())?;
    if let Some(row) = key
        .strip_prefix("chat:")
        .and_then(|id| index.chats.iter_mut().find(|c| c.id == id))
    {
        if clear_current
            || row
                .session_id
                .as_ref()
                .is_some_and(|id| sessions.contains(id))
        {
            sessions.extend(row.session_id.take());
        }
    }
    let revoked = index.forgotten_sessions.entry(key.into()).or_default();
    for session in sessions {
        // Refresh duplicates, preserving revocation order rather than id order.
        revoked.retain(|id| *id != session);
        revoked.push(session);
    }
    const RETAINED_NATIVE_IDS: usize = 8;
    if revoked.len() > RETAINED_NATIVE_IDS {
        revoked.drain(..revoked.len() - RETAINED_NATIVE_IDS);
    }
    write(&index)
}

/// Whether the list has the chat `id` and it is not in the trash: the only
/// chats a person can open. An index that cannot be read is an error, never
/// "no": what is unknown is not gone.
pub fn listed(id: &str) -> Result<bool, String> {
    let index = read_checked().map_err(|_| "the chat index could not be read".to_string())?;
    Ok(index
        .chats
        .iter()
        .any(|chat| chat.id == id && chat.deleted_at.is_none()))
}

/// Whether the list holds the chat `id` at all, the trash included: whether
/// there is a row a save would write over. Unreadable is an error here too.
pub fn has_row(id: &str) -> Result<bool, String> {
    let index = read_checked().map_err(|_| "the chat index could not be read".to_string())?;
    Ok(index.chats.iter().any(|chat| chat.id == id))
}

/// The ids `listed` would answer yes for, read once: for a caller that asks
/// about several chats. Unreadable is an error here too.
pub fn listed_ids() -> Result<std::collections::BTreeSet<String>, String> {
    let index = read_checked().map_err(|_| "the chat index could not be read".to_string())?;
    Ok(index
        .chats
        .into_iter()
        .filter(|chat| chat.deleted_at.is_none())
        .map(|chat| chat.id)
        .collect())
}

/// One active chat, without treating an unreadable index as an empty one.
pub fn find(id: &str) -> Result<Option<ChatMeta>, String> {
    let index = read_checked().map_err(|_| "the chat index could not be read".to_string())?;
    Ok(index
        .chats
        .into_iter()
        .find(|chat| chat.id == id && chat.deleted_at.is_none()))
}

/// Every chat, pinned ones first and then most recently active — the order the
/// task-oriented sidebar shows them in.
pub fn list() -> Vec<ChatMeta> {
    list_checked().unwrap_or_default()
}

/// Agent reads must distinguish an unreadable archive from an empty one.
pub(crate) fn active_in_record_order() -> Result<Vec<ChatMeta>, String> {
    Ok(read_checked()
        .map_err(|_| "the chat index could not be read".to_string())?
        .chats
        .into_iter()
        .filter(|chat| chat.deleted_at.is_none())
        .collect())
}

pub(crate) fn list_checked() -> Result<Vec<ChatMeta>, String> {
    let mut chats = active_in_record_order()?;
    chats.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then(b.updated_at.cmp(&a.updated_at))
    });
    Ok(chats)
}

/// Add a chat or update the one with this id. For the host's own writes; a
/// page's save comes in by `save_from_page`.
pub fn upsert(meta: ChatMeta) -> Result<(), String> {
    save(meta, None)
}

/// A page's save: a title, a pin, a read mark, the transcript, activity.
/// `keeps_settings` says the page knows that what a chat runs as is not its
/// save's to change (see `keep_settings`).
pub(crate) fn save_from_page(meta: ChatMeta, keeps_settings: bool) -> Result<(), String> {
    save(meta, Some(keeps_settings))
}

/// `meta` as `save_from_page` would record it now, for what has to be said
/// about a save before it is made.
pub(crate) fn as_saved_from_page(
    mut meta: ChatMeta,
    keeps_settings: bool,
) -> Result<ChatMeta, String> {
    if let Some(row) = find(&meta.id)? {
        keep_settings(&row, &mut meta, keeps_settings);
    }
    Ok(meta)
}

fn level_of(text: Option<&str>) -> Option<Access> {
    text.and_then(|level| serde_json::from_value::<Access>(serde_json::json!(level)).ok())
}

/// The provider a model id names, whether or not the rest of it is known.
fn provider_of(model: Option<&str>) -> Option<&str> {
    model
        .and_then(|id| id.split_once(':'))
        .map(|(provider, _)| provider)
}

/// What a chat is recorded to run as changes only by the person's own choice
/// (`choose_access`, `choose_runtime`), made by someone who had seen what it
/// replaces. A page's save carries whatever its tab last held, which may
/// predate a lowering or a change of model made elsewhere, so it records
/// only what the row does not hold yet.
///
/// A page from before the choice commands cannot say what it saw: its save
/// may still lower the level, and never raises it.
fn keep_settings(row: &ChatMeta, save: &mut ChatMeta, keeps_settings: bool) {
    let sent = level_of(save.access.as_deref());
    let held = level_of(row.access.as_deref());
    let old_page_lowers = !keeps_settings
        && matches!((sent, held), (Some(sent), Some(held)) if rank(sent) < rank(held));
    if row.access.is_some() && !old_page_lowers {
        save.access = row.access.clone();
    }
    // A lowering whose write is still owed is paid by any save that lands.
    if let (Some(owed), Some(level)) = (access_ceiling(&row.id), level_of(save.access.as_deref())) {
        if rank(owed) < rank(level) {
            save.access = Some(crate::orchestration::access_id(owed).to_string());
        }
    }
    // A session belongs to the provider that announced it.
    if let (Some(sent), Some(held)) = (
        provider_of(save.model_id.as_deref()),
        provider_of(row.model_id.as_deref()),
    ) {
        if sent != held {
            save.session_id = row.session_id.clone();
        }
    }
    if row.model_id.is_some() {
        save.model_id = row.model_id.clone();
    }
    if row.effort.is_some() {
        save.effort = row.effort.clone();
    }
}

fn save(mut meta: ChatMeta, page: Option<bool>) -> Result<(), String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut index = match read_checked() {
        Ok(index) => index,
        Err(_) => {
            // A profile folder that is away is not an index that is empty:
            // starting a new list here would be written over the real one
            // the moment the folder came back.
            crate::profile::available()?;
            preserve_unreadable();
            Index::default()
        }
    };
    let key = format!("chat:{}", meta.id);
    if meta.session_id.as_ref().is_some_and(|id| {
        index
            .forgotten_sessions
            .get(&key)
            .is_some_and(|ids| ids.contains(id))
    }) {
        // Keep a newer provider-owned identity when a stale tab saves an old one.
        meta.session_id = index
            .chats
            .iter()
            .find(|row| row.id == meta.id)
            .and_then(|row| row.session_id.clone());
    }
    // The browser cannot create or adopt a reserved lead identity.
    let existing_lead = index
        .chats
        .iter()
        .find(|c| c.id == meta.id)
        .and_then(|c| c.lead_of.clone());
    if crate::lead_threads::is_id(&meta.id) && existing_lead.is_none() {
        return Err(
            "Lead thread ids are reserved for the host. Open the lead thread instead.".into(),
        );
    }
    meta.lead_of = existing_lead;
    let left = index.moved_from.get(&meta.id).cloned();
    match index.chats.iter_mut().find(|c| c.id == meta.id) {
        // `created_at` is historical identity, not activity. A later save may
        // move `updated_at`, but can never rewrite when the chat began.
        Some(existing) => {
            if let Some(keeps_settings) = page {
                keep_settings(existing, &mut meta, keeps_settings);
            }
            if existing.lead_of.is_some() {
                meta.cwd = existing.cwd.clone();
                meta.project_id = existing.project_id.clone();
            }
            if left.is_some() && meta.cwd == left {
                meta.cwd = existing.cwd.clone();
            }
            // A browser may still hold the first-message title when an agent
            // renames the chat. Only an explicit user rename can replace a
            // managed title; ordinary transcript/pin saves cannot rewind it.
            if !meta.custom_title && (existing.agent_title || existing.custom_title) {
                meta.title = existing.title.clone();
                meta.custom_title = existing.custom_title;
            }
            meta.agent_title = existing.agent_title && !meta.custom_title;
            let created = existing.created_at;
            let deleted_at = existing.deleted_at;
            let generation = existing.generation;
            // A save carries whatever `read_at` its sender's local copy held
            // at the moment it was QUEUED, which can predate a `mark_read`
            // that reaches the disk first — the two travel independently and
            // are not ordered against each other. Take the later of the two
            // rather than letting whichever lands last win outright, the same
            // rule `mark_read` itself applies.
            let sent_read = meta.read_at.map(|at| not_ahead(at, existing.updated_at));
            let read_at = match (existing.read_at, sent_read) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            };
            // Kept whole, never taken from the save. A browser that has not
            // heard about a tick made elsewhere would otherwise untick it with
            // the next rename, and a browser holding a stale tick would put it
            // back after the person cleared it. `set_done` is the only writer;
            // the activity this save carries retires the tick by itself,
            // through `is_done`.
            let done_held = existing.done_held;
            // Activity never goes back. A save can be older than what the
            // host has recorded since (`record_turn_end`), from a tab that has
            // not heard of it, and a rename or a pin there must not put the
            // chat further down the list.
            meta.updated_at =
                not_ahead(meta.updated_at, existing.updated_at).max(existing.updated_at);
            // A completion's tick outlasts the page's own record of the turn
            // that earned it (see `done_held`).
            let done_at = match existing.done_at {
                Some(at) if done_held => Some(at.max(meta.updated_at)),
                at => at,
            };
            // A page from before this field, or one that never learned it,
            // saves without it; that must not wipe the level the chat runs at.
            if meta.effort.is_none() {
                meta.effort = existing.effort.clone();
            }
            // The plan is history: the first one recorded stands.
            let launch = existing
                .launch
                .clone()
                .or_else(|| meta.launch.take().and_then(LaunchPlan::checked));
            // The preview is the host's once it has written one: the text a
            // browser carries is taken only from a browser that has heard the
            // host's latest version, never over a newer one.
            //
            // After a `/clear` the host holds "no preview" at a version above
            // zero (`clear_host_preview`; the host's own writes always carry
            // text). A browser that heard that very version, or one whose
            // pending save still carries the old text at it, must not bring
            // text back: only version zero (the host has said nothing yet)
            // lets a browser's text in.
            let (response, response_version) = if meta.latest_response_version
                == existing.latest_response_version
                && (meta.latest_response.is_some() || existing.latest_response_version == 0)
                && (existing.latest_response.is_some() || existing.latest_response_version == 0)
            {
                (
                    meta.latest_response.take(),
                    existing.latest_response_version,
                )
            } else {
                (
                    existing.latest_response.clone(),
                    existing.latest_response_version,
                )
            };
            *existing = meta;
            existing.latest_response = response;
            existing.latest_response_version = response_version;
            existing.launch = launch;
            existing.created_at = created;
            existing.done_at = done_at;
            existing.done_held = done_held;
            // Only the lifecycle commands below may change these. In
            // particular, a save already in flight when Delete was pressed
            // must not resurrect the chat.
            existing.deleted_at = deleted_at;
            existing.generation = generation;
            existing.read_at = read_at;
        }
        None => {
            // A normal save cannot manufacture a deleted entry or choose its
            // lifecycle generation. Those are server-owned facts.
            meta.deleted_at = None;
            meta.generation = 0;
            meta.agent_title = false;
            meta.done_at = None;
            meta.done_held = false;
            let now = now_ms();
            meta.created_at = meta.created_at.min(now);
            meta.updated_at = meta.updated_at.min(now);
            meta.read_at = meta.read_at.map(|at| at.min(now));
            meta.latest_response_version = 0;
            meta.launch = meta.launch.take().and_then(LaunchPlan::checked);
            index.chats.push(meta);
        }
    }
    write(&index)
}

/// Date a listed chat's activity at `at`, earlier included. `upsert` never
/// moves it back, so this is how a test makes a chat old.
#[cfg(test)]
pub fn set_activity_for_test(id: &str, at: i64) -> Result<(), String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut index = read_checked().map_err(|_| "the chat index could not be read".to_owned())?;
    let chat = index
        .chats
        .iter_mut()
        .find(|chat| chat.id == id)
        .ok_or_else(|| format!("no chat {id} to date"))?;
    chat.updated_at = at;
    write(&index)
}

/// The longest preview the host keeps, in characters: what the page shows
/// of a response in a list row, with the ellipsis the page adds past it.
pub const PREVIEW_MAX_CHARS: usize = 420;

/// A response as the bounded preview stored for it: trimmed, and cut at
/// `PREVIEW_MAX_CHARS` characters with an ellipsis, as the page draws it.
pub fn bounded_preview(text: &str) -> String {
    let text = text.trim();
    if text.chars().count() <= PREVIEW_MAX_CHARS {
        return text.to_owned();
    }
    let cut: String = text.chars().take(PREVIEW_MAX_CHARS).collect();
    format!("{}…", cut.trim_end())
}

/// What the host last said a chat's response was. Written under the same lock
/// as browser saves, at the agent's readable-output boundary, and for every
/// chat whether or not any browser has it open. Answers the new version when
/// the stored preview changed, `None` when it did not (same words, an empty
/// response, a chat the index does not list or has trashed): nothing is
/// written then, and activity (`updated_at`) is never touched.
#[cfg(test)]
pub fn set_host_preview(id: &str, response: &str) -> Result<Option<u64>, String> {
    Ok(set_host_previews(&[(id.to_owned(), response.to_owned())])?
        .into_iter()
        .next()
        .map(|(_, version)| version))
}

/// `set_host_preview` for several chats in ONE read and write of the index.
/// Every write rewrites the whole file, so previews that arrive together are
/// written together (`agent_chat::PreviewBatch`). Answers `(id, new version)`
/// for each chat whose stored preview changed, in the order given.
#[cfg(test)]
pub fn set_host_previews(previews: &[(String, String)]) -> Result<Vec<(String, u64)>, String> {
    let items: Vec<(String, String, Option<u64>)> = previews
        .iter()
        .map(|(id, text)| (id.clone(), text.clone(), None))
        .collect();
    write_previews(&items)
}

/// Bumped by every successful `/clear` of a chat's preview (`clear_host_preview`,
/// under the index lock). A preview carries the epoch its text was heard in
/// (`clear_epoch`), and `set_host_previews_since` drops one that is older than
/// the chat's now, under the same lock as the write: a text that was already
/// taken out of the writer's queue when `/clear` ran can never land after it.
static CLEAR_EPOCHS: Mutex<BTreeMap<String, u64>> = Mutex::new(BTreeMap::new());

/// How many times this chat's preview has been cleared since the server
/// started. Read when a text is heard, before it is queued.
pub fn clear_epoch(id: &str) -> u64 {
    CLEAR_EPOCHS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(id)
        .copied()
        .unwrap_or(0)
}

/// `set_host_previews` for text heard at a known `clear_epoch`: an item whose
/// epoch is older than the chat's current one is dropped, not written.
pub fn set_host_previews_since(
    previews: &[(String, String, u64)],
) -> Result<Vec<(String, u64)>, String> {
    let items: Vec<(String, String, Option<u64>)> = previews
        .iter()
        .map(|(id, text, epoch)| (id.clone(), text.clone(), Some(*epoch)))
        .collect();
    write_previews(&items)
}

fn write_previews(
    previews: &[(String, String, Option<u64>)],
) -> Result<Vec<(String, u64)>, String> {
    if previews.iter().all(|(_, text, _)| text.trim().is_empty()) {
        return Ok(Vec::new());
    }
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // An index that cannot be read is an error, never "nothing to write": the
    // caller still owes these previews (`agent_chat::PreviewBatch`).
    let mut index = read_checked().map_err(|_| {
        crate::profile::available()
            .err()
            .unwrap_or_else(|| "the chat index could not be read".to_string())
    })?;
    let mut changed = Vec::new();
    for (id, response, epoch) in previews {
        if epoch.is_some_and(|heard| heard < clear_epoch(id)) {
            continue;
        }
        let preview = bounded_preview(response);
        if preview.is_empty() {
            continue;
        }
        let Some(chat) = index
            .chats
            .iter_mut()
            .find(|chat| chat.id == *id && chat.deleted_at.is_none())
        else {
            continue;
        };
        if chat.latest_response.as_deref() == Some(preview.as_str()) {
            continue;
        }
        chat.latest_response = Some(preview);
        chat.latest_response_version += 1;
        changed.push((id.clone(), chat.latest_response_version));
    }
    if changed.is_empty() {
        return Ok(changed);
    }
    write(&index).map(|()| changed)
}

/// `/clear`: the chat has no response any more, so neither has its row. The
/// text goes and the version moves on (always), so a page that heard the old
/// preview drops it and a save that still carries it (an older version, or
/// none) is refused by `upsert`. The chat's clear epoch moves on in the same
/// step, so text already taken out of the writer's queue is dropped too.
/// Answers the new version, or `None` for a chat the index does not list.
pub fn clear_host_preview(id: &str) -> Result<Option<u64>, String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut index = read_checked().map_err(|_| "the chat index could not be read".to_string())?;
    let Some(chat) = index.chats.iter_mut().find(|chat| chat.id == id) else {
        return Ok(None);
    };
    chat.latest_response = None;
    chat.latest_response_version += 1;
    let version = chat.latest_response_version;
    write(&index)?;
    *CLEAR_EPOCHS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(id.to_owned())
        .or_insert(0) += 1;
    Ok(Some(version))
}

/// Move a chat to another folder, and nothing else. Used when the folder it
/// ran in was removed and the host carried it to the project's own checkout
/// (`chat_recover`). Answers `false` for a chat the index does not list.
pub fn set_cwd(id: &str, cwd: &str) -> Result<bool, String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Ok(mut index) = read_checked() else {
        return Ok(false);
    };
    let Some(chat) = index.chats.iter_mut().find(|chat| chat.id == id) else {
        return Ok(false);
    };
    if chat.cwd.as_deref() == Some(cwd) {
        return Ok(true);
    }
    chat.cwd = Some(cwd.to_string());
    write(&index).map(|()| true)
}

/// Levels the person lowered that the row may not hold yet, by chat id. A
/// start the host decides alone reads this first (`access_ceiling`), so a
/// lowering holds whether or not its write landed.
static LOWERED: Mutex<BTreeMap<String, Access>> = Mutex::new(BTreeMap::new());

/// Write a lowering of a chat's level to its row, and never a raise. The page
/// saves the level too, but later and only while the chat is on its screen; a
/// chat the host starts from the row (`agent_chat::recorded`) must not find
/// the level the person had just left.
pub(crate) fn lower_access(id: &str, level: Access) -> Result<(), String> {
    let lowered = || LOWERED.lock().unwrap_or_else(|e| e.into_inner());
    lowered().insert(id.to_string(), level);
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut index = read_checked().map_err(|_| {
        crate::profile::available()
            .err()
            .unwrap_or_else(|| "the chat index could not be read".to_string())
    })?;
    if let Some(chat) = index.chats.iter_mut().find(|chat| chat.id == id) {
        let was = chat
            .access
            .as_deref()
            .and_then(|was| serde_json::from_value::<Access>(serde_json::json!(was)).ok());
        if was.is_none_or(|was| rank(level) < rank(was)) {
            chat.access = Some(crate::orchestration::access_id(level).to_string());
            write(&index)?;
        }
    }
    lowered().remove(id);
    Ok(())
}

/// A lowering of `id` whose write is still owed.
pub(crate) fn access_ceiling(id: &str) -> Option<Access> {
    LOWERED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(id)
        .copied()
}

/// The person has chosen a level since: an owed lowering no longer speaks.
pub(crate) fn forget_lowering(id: &str) {
    LOWERED.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
}

/// What became of the person's choice of level (`choose_access`).
#[derive(Debug, PartialEq)]
pub(crate) enum LevelChoice {
    /// Recorded, or owed. `was` is the level it replaces.
    Taken { was: Option<Access> },
    /// A raise from somebody who had not seen the level held: that level.
    Outdated(Access),
}

/// Record the person's choice of level for a chat. A lowering is taken from
/// anyone, and never waits on the write (`lower_access`). A raise is taken
/// only from one who had seen the level it replaces (`seen`), and only once
/// it is written; an error says it was not, and nothing changed.
pub(crate) fn choose_access(
    id: &str,
    level: Access,
    seen: Option<Access>,
) -> Result<LevelChoice, String> {
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut index = read_checked().map_err(|_| {
        crate::profile::available()
            .err()
            .unwrap_or_else(|| "the chat index could not be read".to_string())
    })?;
    let Some(chat) = index.chats.iter_mut().find(|chat| chat.id == id) else {
        // Nothing is recorded yet: the first save records it.
        drop(guard);
        forget_lowering(id);
        return Ok(LevelChoice::Taken { was: None });
    };
    let held = level_of(chat.access.as_deref());
    let was = match (held, access_ceiling(id)) {
        (Some(held), Some(owed)) if rank(owed) < rank(held) => Some(owed),
        _ => held,
    };
    if let Some(current) = was {
        if rank(level) <= rank(current) {
            drop(guard);
            if let Err(why) = lower_access(id, level) {
                crate::unsaved::say("the chat's access level", why);
            }
            return Ok(LevelChoice::Taken { was });
        }
        if seen != Some(current) {
            return Ok(LevelChoice::Outdated(current));
        }
    }
    chat.access = Some(crate::orchestration::access_id(level).to_string());
    write(&index)?;
    forget_lowering(id);
    Ok(LevelChoice::Taken { was })
}

/// The person's choice of model and effort, each with what its page had seen.
#[derive(Debug, Default, Clone)]
pub(crate) struct RuntimeChoice {
    pub(crate) model_id: Option<String>,
    pub(crate) seen_model_id: Option<String>,
    pub(crate) effort: Option<String>,
    pub(crate) seen_effort: Option<String>,
}

impl RuntimeChoice {
    /// `row` with the choice made. A change of provider drops the session.
    pub(crate) fn apply(&self, row: &mut ChatMeta) {
        if let Some(model) = &self.model_id {
            if let Some(held) = provider_of(row.model_id.as_deref()) {
                if provider_of(Some(model)) != Some(held) {
                    row.session_id = None;
                }
            }
            row.model_id = Some(model.clone());
        }
        if let Some(effort) = &self.effort {
            row.effort = Some(effort.clone());
        }
    }

    /// Whether everything chosen replaces what its page had seen.
    fn had_seen(&self, row: &ChatMeta) -> bool {
        let seen = |chosen: &Option<String>, seen: &Option<String>, held: &Option<String>| {
            chosen.is_none() || held.is_none() || held == seen || held == chosen
        };
        seen(&self.model_id, &self.seen_model_id, &row.model_id)
            && seen(&self.effort, &self.seen_effort, &row.effort)
    }
}

/// Record the person's choice of model and effort. `Some` is the row as it
/// is held, for a page that had not seen it: nothing was written.
pub(crate) fn choose_runtime(id: &str, choice: &RuntimeChoice) -> Result<Option<ChatMeta>, String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut index = read_checked().map_err(|_| "the chat index could not be read".to_string())?;
    let Some(chat) = index.chats.iter_mut().find(|chat| chat.id == id) else {
        return Ok(None);
    };
    if !choice.had_seen(chat) {
        return Ok(Some(chat.clone()));
    }
    choice.apply(chat);
    write(&index).map(|()| None)
}

/// Record the runtime the host moved a chat to (a failover, a switch). The
/// row's level is left alone when it has one: moving a chat is no choice of
/// level. Answers the level the row holds, `None` for a chat not listed.
pub(crate) fn set_runtime(
    id: &str,
    model_id: String,
    effort: Option<String>,
    access: Access,
    session_id: Option<String>,
) -> Result<Option<Access>, String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Ok(mut index) = read_checked() else {
        return Ok(None);
    };
    let forgotten = session_id.as_ref().is_some_and(|session| {
        index
            .forgotten_sessions
            .get(&format!("chat:{id}"))
            .is_some_and(|ids| ids.contains(session))
    });
    let Some(chat) = index
        .chats
        .iter_mut()
        .find(|chat| chat.id == id && chat.deleted_at.is_none())
    else {
        return Ok(None);
    };
    chat.model_id = Some(model_id);
    if effort.is_some() {
        chat.effort = effort;
    }
    if chat.access.is_none() {
        chat.access = Some(crate::orchestration::access_id(access).to_string());
    }
    // The old provider's id is invalid on the new one; startup supplies its
    // own, and neither the page nor a restart reuses a forgotten one.
    if !forgotten {
        chat.session_id = session_id;
    }
    let held = level_of(chat.access.as_deref()).unwrap_or(access);
    write(&index)?;
    Ok(Some(match access_ceiling(id) {
        Some(owed) if rank(owed) < rank(held) => owed,
        _ => held,
    }))
}

/// The folder `id` runs in now, when `asked` is the one it was moved out of.
pub(crate) fn moved_from(id: &str, asked: &str) -> Option<String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let index = read_checked().ok()?;
    if index.moved_from.get(id).map(String::as_str) != Some(asked) {
        return None;
    }
    index
        .chats
        .iter()
        .find(|chat| chat.id == id)
        .and_then(|chat| chat.cwd.clone())
}

/// `set_cwd` for a move the person asked for (`chat_move`), which also
/// remembers the folder left, against saves made before the move.
pub fn move_cwd(id: &str, from: &str, to: &str) -> Result<bool, String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut index = read_checked().map_err(|_| "the chat index could not be read".to_string())?;
    let Some(chat) = index.chats.iter_mut().find(|chat| chat.id == id) else {
        return Ok(false);
    };
    chat.cwd = Some(to.to_string());
    index.moved_from.insert(id.to_string(), from.to_string());
    write(&index).map(|()| true)
}

/// The one-time lift of a chat an earlier build opened as a read-only
/// discussion (`handover::lift`): a listed chat whose level is exactly read
/// moves to `to`, and nothing else of it changes. Answers `false`, and
/// writes nothing, for a chat that is not listed, is in the trash or is at
/// any other level: that one was changed since and is not the lift's to
/// touch. An index that cannot be read is an error, never "not at read".
pub fn lift_read(id: &str, to: &str) -> Result<bool, String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut index = read_checked().map_err(|_| "the chat index could not be read".to_string())?;
    let Some(chat) = index
        .chats
        .iter_mut()
        .find(|chat| chat.id == id && chat.deleted_at.is_none())
    else {
        return Ok(false);
    };
    if chat.access.as_deref() != Some("read") {
        return Ok(false);
    }
    chat.access = Some(to.to_string());
    write(&index).map(|()| true)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatTitleUpdate {
    pub title: String,
    pub updated: bool,
    pub reason: &'static str,
}

/// Update only this chat's title under the same lock as browser saves. User
/// names take precedence, and metadata edits do not count as new activity.
pub fn set_agent_title(id: &str, title: &str) -> Result<ChatTitleUpdate, String> {
    if title.chars().any(|c| c.is_control() && !c.is_whitespace()) {
        return Err("Chat titles cannot contain control characters.".into());
    }
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() || title.chars().count() > 80 {
        return Err("Choose a chat title between 1 and 80 characters.".into());
    }
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut index = read_checked().map_err(|_| "The chat index could not be read.".to_string())?;
    let chat = index
        .chats
        .iter_mut()
        .find(|chat| chat.id == id && chat.deleted_at.is_none())
        .ok_or("This chat is not in the active chat index.")?;
    if chat.custom_title {
        return Ok(ChatTitleUpdate {
            title: chat.title.clone(),
            updated: false,
            reason: "The user chose this title; it has been kept.",
        });
    }
    let updated = chat.title != title || !chat.agent_title;
    chat.title = title.clone();
    chat.agent_title = true;
    if updated {
        write(&index)?;
    }
    Ok(ChatTitleUpdate {
        title,
        updated,
        reason: if updated {
            "Title updated."
        } else {
            "Title already matches."
        },
    })
}

/// Record that a chat was opened, moving `read_at` forward. Narrower than
/// `upsert` on purpose: this fires on every chat OPEN, far more often than the
/// deliberate edits (rename, pin) that go through the full save, and a client
/// mid-catch-up does not necessarily hold every other field fresh. Touching
/// only this one avoids a stale local copy clobbering a title or pin another
/// device just changed.
///
/// Only ever moves forward — two tabs opening the same chat a second apart
/// must not let the earlier timestamp win — and a chat the index does not
/// know about (deleted, or a stale id) is not an error: the mark simply has
/// nothing to attach to.
pub fn mark_read(id: &str, at: i64) -> Result<(), String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut index = match read_checked() {
        Ok(index) => index,
        Err(_) => return Ok(()),
    };
    let Some(existing) = index.chats.iter_mut().find(|c| c.id == id) else {
        return Ok(());
    };
    let at = not_ahead(at, existing.updated_at);
    let next = existing.read_at.map_or(at, |prev| prev.max(at));
    if existing.read_at == Some(next) {
        return Ok(());
    }
    existing.read_at = Some(next);
    write(&index)
}

/// Turn ends the host has seen that the index does not carry yet: chat id and
/// when. Empty unless a write is under way or has failed.
static TURN_ENDS: Mutex<BTreeMap<String, i64>> = Mutex::new(BTreeMap::new());

/// A chat's turn reached its full stop at `at`. That is activity
/// (`updated_at`, what the list is sorted by), and the host records it: a page
/// writes back only the chat it has on screen, so a turn that ended anywhere
/// else was known to open tabs alone, and the next read of this index (opening
/// the chat is one) put its row back down.
///
/// Answers every chat whose row moved. A failed write stays owed
/// (`write_turn_ends`).
pub fn record_turn_end(id: &str, at: i64) -> Result<Vec<String>, String> {
    {
        let mut owed = TURN_ENDS.lock().unwrap_or_else(|e| e.into_inner());
        let held = owed.entry(id.to_string()).or_insert(at);
        *held = (*held).max(at);
    }
    write_turn_ends()
}

/// Whether a turn end is still to be written.
pub fn turn_ends_owed() -> bool {
    !TURN_ENDS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_empty()
}

/// Write every turn end still owed, in one pass. A chat the index does not
/// list, or has trashed, has no row to move and is dropped.
pub fn write_turn_ends() -> Result<Vec<String>, String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let owed = TURN_ENDS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if owed.is_empty() {
        return Ok(Vec::new());
    }
    let mut index = read_checked().map_err(|_| {
        crate::profile::available()
            .err()
            .unwrap_or_else(|| "the chat index could not be read".to_string())
    })?;
    let mut moved = Vec::new();
    for (id, at) in &owed {
        let Some(chat) = index
            .chats
            .iter_mut()
            .find(|chat| chat.id == *id && chat.deleted_at.is_none())
        else {
            continue;
        };
        if *at <= chat.updated_at {
            continue;
        }
        chat.updated_at = *at;
        // A completion's tick covers the turn that earned it, whichever of
        // the two is written first (see `done_held`).
        if chat.done_held {
            chat.done_at = chat.done_at.map(|done| done.max(*at));
        }
        moved.push(id.clone());
    }
    if !moved.is_empty() {
        write(&index)?;
    }
    // A later turn that ended meanwhile is still owed.
    TURN_ENDS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|id, at| owed.get(id) != Some(at));
    Ok(moved)
}

/// Tick a chat off, or take the tick back. The one writer of `done_at`, for
/// the same reason `mark_read` is the one writer of `read_at`: the full save
/// carries a whole row that may have been assembled before this was decided,
/// and a pin or a rename must not be able to answer a question nobody asked it.
///
/// `at` is when the person ticked it — the caller's clock, so the tick is
/// stamped at the moment it was made rather than the moment it arrived, but
/// never ahead of this one (`not_ahead`). `None` clears it. A chat the index does not know about is not an
/// error: as with `mark_read`, the mark simply has nothing to attach to.
pub fn set_done(id: &str, at: Option<i64>) -> Result<(), String> {
    crate::lead_threads::require_disposable(id)?;
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut index = match read_checked() {
        Ok(index) => index,
        Err(_) => return Ok(()),
    };
    let Some(existing) = index.chats.iter_mut().find(|c| c.id == id) else {
        return Ok(());
    };
    let at = at.map(|at| not_ahead(at, existing.updated_at));
    if existing.done_at == at && !existing.done_held {
        return Ok(());
    }
    existing.done_at = at;
    // By hand, so an ordinary tick: the next activity retires it.
    existing.done_held = false;
    write(&index)
}

/// How many times each chat's agent has been started since this server came
/// up (`reopen`). In memory, like the completion it guards: a completion does
/// not outlive the server either.
static STARTS: Mutex<BTreeMap<String, u64>> = Mutex::new(BTreeMap::new());

/// The number `complete` has to be shown again: read when a wrap-up turn
/// reaches its full stop, it is unchanged only while nothing has started the
/// chat since.
pub fn starts(id: &str) -> u64 {
    STARTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(id)
        .copied()
        .unwrap_or(0)
}

/// Why `complete` did not tick a chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unticked {
    /// The chat was started again after the turn that earned the tick ended.
    /// That start wins: it would have taken the tick away had it come later.
    StartedAgain,
    /// The index does not list the chat, or lists it as deleted.
    Unlisted,
    /// The index could not be read or written, with why.
    Unsaved(String),
}

/// Tick a chat off because its completion ended (`agent_chat`), stamped no
/// earlier than the activity already recorded, and held (see `done_held`).
/// Answers the stamp.
///
/// `starts` is what `starts(id)` answered when the wrap-up turn ended. This
/// and `reopen` take the same lock, so of a completion and a start of one
/// chat exactly one of two things happens: the start came first and nothing
/// is ticked, or the tick is written and the start then takes it away.
pub fn complete(id: &str, at: i64, starts: u64) -> Result<i64, Unticked> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if self::starts(id) != starts {
        return Err(Unticked::StartedAgain);
    }
    let mut index =
        read_checked().map_err(|_| Unticked::Unsaved("the chat index could not be read".into()))?;
    let Some(existing) = index
        .chats
        .iter_mut()
        .find(|c| c.id == id && c.deleted_at.is_none())
    else {
        return Err(Unticked::Unlisted);
    };
    let at = at.max(existing.updated_at);
    existing.done_at = Some(at);
    existing.done_held = true;
    write(&index).map(|()| at).map_err(Unticked::Unsaved)
}

/// A chat's agent was started: counted (`starts`), and a completed chat's
/// held tick goes, whatever the page's save of that message says and
/// whichever of the two lands first. Answers whether the row changed. A tick
/// made by hand is left to `is_done`.
pub fn reopen(id: &str) -> Result<bool, String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    *STARTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(id.to_string())
        .or_default() += 1;
    let Ok(mut index) = read_checked() else {
        return Ok(false);
    };
    let Some(existing) = index.chats.iter_mut().find(|c| c.id == id && c.done_held) else {
        return Ok(false);
    };
    existing.done_at = None;
    existing.done_held = false;
    write(&index).map(|()| true)
}

/// Put a chat in the one-day trash. Repeating the same request is idempotent:
/// it does not restart the retention clock.
pub fn trash(
    id: &str,
    expected_generation: Option<u64>,
    fallback: Option<ChatMeta>,
) -> Result<bool, String> {
    trash_at(id, expected_generation, fallback, now_ms())
}

fn trash_at(
    id: &str,
    expected_generation: Option<u64>,
    fallback: Option<ChatMeta>,
    deleted_at: i64,
) -> Result<bool, String> {
    crate::lead_threads::require_disposable(id)?;
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut index = read_checked().map_err(|_| "the chat index could not be read".to_string())?;
    let chat = match index.chats.iter_mut().find(|chat| chat.id == id) {
        Some(chat) => chat,
        None => {
            // A brand-new chat can be deleted before its first asynchronous
            // index save is acknowledged. Keep the metadata carried by the
            // delete, or there would be a transcript with no Trash row and no
            // way to restore it.
            let Some(mut chat) = fallback.filter(|chat| chat.id == id) else {
                return Ok(false);
            };
            chat.lead_of = None;
            chat.deleted_at = Some(deleted_at);
            chat.generation = expected_generation.unwrap_or(0);
            index.chats.push(chat);
            write(&index)?;
            return Ok(true);
        }
    };
    if expected_generation.is_some_and(|generation| generation != chat.generation) {
        return Ok(false);
    }
    if chat.deleted_at.is_some() {
        return Ok(false);
    }
    chat.deleted_at = Some(deleted_at);
    write(&index)?;
    Ok(true)
}

/// Chats still inside their restore window, newest deletion first.
pub fn deleted() -> Vec<ChatMeta> {
    deleted_at(now_ms())
}

fn deleted_at(now: i64) -> Vec<ChatMeta> {
    let mut chats: Vec<_> = read()
        .chats
        .into_iter()
        .filter(|chat| {
            chat.deleted_at
                .is_some_and(|deleted_at| !has_expired(deleted_at, now))
        })
        .collect();
    chats.sort_by(|a, b| b.deleted_at.cmp(&a.deleted_at));
    chats
}

/// Bring a chat back while it is still inside the restore window.
pub fn restore(id: &str) -> Result<Option<ChatMeta>, String> {
    restore_at(id, now_ms())
}

fn restore_at(id: &str, now: i64) -> Result<Option<ChatMeta>, String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut index = read_checked().map_err(|_| "the chat index could not be read".to_string())?;
    let Some(chat) = index.chats.iter_mut().find(|chat| chat.id == id) else {
        return Ok(None);
    };
    let Some(deleted_at) = chat.deleted_at else {
        return Ok(Some(chat.clone()));
    };
    if has_expired(deleted_at, now) {
        return Ok(None);
    }
    chat.deleted_at = None;
    chat.generation = chat.generation.saturating_add(1);
    let restored = chat.clone();
    write(&index)?;
    Ok(Some(restored))
}

/// Permanently remove every chat whose one-day restore window has elapsed.
/// The transcript goes first because the empty-index safety guard deliberately
/// preserves an orphan when it cannot prove whether the index was lost. Once
/// the deadline has passed, an expired row left by a failed index write is
/// hidden and retried safely; it is no longer restorable either way.
pub fn purge_expired() -> Result<Vec<String>, String> {
    purge_expired_at(now_ms())
}

fn purge_expired_at(now: i64) -> Result<Vec<String>, String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut index = read_checked().map_err(|_| "the chat index could not be read".to_string())?;
    let expired: Vec<String> = index
        .chats
        .iter()
        .filter(|chat| chat.deleted_at.is_some_and(|at| has_expired(at, now)))
        .map(|chat| chat.id.clone())
        .collect();
    if expired.is_empty() {
        return Ok(expired);
    }
    let expired_set: std::collections::HashSet<_> = expired.iter().cloned().collect();
    index.chats.retain(|chat| !expired_set.contains(&chat.id));
    index.forgotten_sessions.retain(|key, _| {
        !key.strip_prefix("chat:")
            .is_some_and(|id| expired_set.contains(id))
    });
    for id in &expired {
        crate::transcript::forget(&format!("chat:{id}"));
    }
    write(&index)?;
    Ok(expired)
}

fn has_expired(deleted_at: i64, now: i64) -> bool {
    now.saturating_sub(deleted_at) >= DELETED_CHAT_TTL_MS
}

/// A time a page sends, held to what can have happened: no later than this
/// machine's clock, or the activity the row already carries. A browser whose
/// clock runs ahead would otherwise date activity, and read or tick it, before
/// it happens, and the next turn the host ends would sit under those marks.
fn not_ahead(at: i64, recorded: i64) -> i64 {
    at.min(now_ms().max(recorded))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

/// Forget a chat. Its transcript is removed separately — this is only the
/// entry in the list. Tests use it to take their chats back out.
#[cfg(test)]
pub fn remove(id: &str) -> Result<(), String> {
    crate::lead_threads::require_disposable(id)?;
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // An index we cannot read is not a list to delete one entry from. Refuse,
    // rather than writing an "everything except this one" that is really an
    // empty file — the caller asked to forget one chat, not all of them.
    let mut index = read_checked().map_err(|_| "the chat index could not be read".to_string())?;
    index.chats.retain(|c| c.id != id);
    index.forgotten_sessions.remove(&format!("chat:{id}"));
    write(&index)
}

/// Bring the two records back into agreement, once, at startup.
///
/// There are two files behind every chat — its transcript and its entry in
/// this index — and they are written at different moments. A chat's transcript
/// starts filling the instant the agent speaks; its index entry is saved by
/// the client a moment later. Kill the server in between and the transcript is
/// left with nothing pointing at it.
///
/// An ORPHAN TRANSCRIPT is deleted. Nothing can reach it: the list is the only
/// way to open a chat, so a transcript with no entry is invisible and will
/// simply accumulate. This is safe at startup and only at startup — no chat is
/// running yet, so nothing can be mid-write.
///
/// An INDEX ENTRY WITH NO TRANSCRIPT is KEPT. It looks like the same problem
/// and is not: the entry still carries the agent's session id, so the
/// conversation can be picked up again even though this machine has no copy of
/// what was said. That is precisely the case for a chat this device has never
/// opened.
///
/// AN EMPTY LIST IS NEVER ACTED ON while transcripts exist. This is the one
/// input that turns the rule above into "delete everything", and the two
/// situations that produce it are not alike: a genuinely fresh machine has no
/// transcripts to delete either, so nothing is lost by refusing. An index that
/// is unreadable, or was written by a profile that has since been switched,
/// reads as empty in exactly the same way — and there the refusal is the whole
/// point. Whatever is unmatched stays on disk, which costs a little space and
/// keeps the conversations.
///
/// May `reconcile` act on what it found?
///
/// Split out from `reconcile` so the rule can be checked directly: the tests in
/// this module share one real index, and proving this by emptying it would
/// break every other test that has a chat in there.
fn may_delete_orphans(known: usize, transcripts: usize) -> bool {
    known > 0 || transcripts == 0
}

/// Returns how many transcripts were removed.
pub fn reconcile() -> usize {
    match purge_expired() {
        Ok(expired) if !expired.is_empty() => {
            // The pictures its questions showed go with it: they are the one
            // thing of a chat that can run to hundreds of megabytes.
            for id in &expired {
                crate::question_media::forget(id);
            }
            println!(
                "[chats] permanently removed {} expired chat(s)",
                expired.len()
            );
        }
        Err(why) => eprintln!("[chats] could not purge expired chats: {why}"),
        _ => {}
    }
    let Ok(index) = read_checked() else {
        eprintln!("[chats] index unreadable; leaving every transcript alone");
        return 0;
    };
    let known: std::collections::HashSet<String> = index.chats.into_iter().map(|c| c.id).collect();

    let Some(dir) = crate::transcript::chats_dir() else {
        return 0;
    };
    let Ok(entries) = fs::read_dir(&dir) else {
        return 0;
    };

    // Collect first, decide after. The empty-index check below needs to know
    // whether there are any transcripts at all, and that cannot be answered
    // halfway through deleting them.
    let mut orphans = Vec::new();
    let mut transcripts = 0usize;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        // Only files this app writes for chats. Anything else in the folder is
        // none of our business.
        let Some(rest) = name.strip_prefix("chat_") else {
            continue;
        };
        let Some(id) = rest.strip_suffix(".jsonl") else {
            continue;
        };
        transcripts += 1;
        if known.contains(id) {
            continue;
        }
        orphans.push(entry.path());
    }

    // An index with nothing in it, next to transcripts that plainly exist, is
    // a disagreement too large to be the ordinary write-order race this
    // function was written for. Every chat on the machine would be an orphan,
    // and deleting them all on that reading has no upside: if the list really
    // is empty, so is the disk, and there was nothing to tidy.
    if !may_delete_orphans(known.len(), transcripts) {
        eprintln!(
            "[chats] index lists no chats but {transcripts} transcript(s) exist; \
             leaving them alone rather than treating the list as complete"
        );
        return 0;
    }

    let mut removed = 0;
    for path in orphans {
        // Through the record's own door, like every removal of one, so
        // nothing that looked at this record takes the next file under its
        // name for it.
        if crate::transcript::forget_file(&path) {
            removed += 1;
        }
    }
    if removed > 0 {
        println!("[chats] removed {removed} transcript(s) no chat pointed at");
    }
    removed
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    static LIFECYCLE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn meta(id: &str, created: i64) -> ChatMeta {
        ChatMeta {
            lead_of: None,
            id: id.into(),
            project_id: "p1".into(),
            title: format!("chat {id}"),
            latest_response: None,
            latest_response_version: 0,
            custom_title: false,
            agent_title: false,
            session_id: None,
            cwd: None,
            model_id: None,
            access: None,
            effort: None,
            created_at: created,
            updated_at: created,
            read_at: None,
            pinned: false,
            done_at: None,
            done_held: false,
            deleted_at: None,
            generation: 0,
            launch: None,
        }
    }

    #[test]
    fn a_save_without_effort_keeps_the_recorded_one() {
        let _guard = LIFECYCLE_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let id = "effort-kept";
        cleanup(&[id]);
        let effort = || list().into_iter().find(|c| c.id == id).unwrap().effort;
        upsert(ChatMeta {
            lead_of: None,
            effort: Some("high".into()),
            ..meta(id, 1)
        })
        .unwrap();
        // A page that never learned the level saves without it.
        upsert(meta(id, 1)).unwrap();
        assert_eq!(effort().as_deref(), Some("high"));
        // The person choosing another level does move it.
        upsert(ChatMeta {
            lead_of: None,
            effort: Some("low".into()),
            ..meta(id, 1)
        })
        .unwrap();
        assert_eq!(effort().as_deref(), Some("low"));
        cleanup(&[id]);
    }

    #[test]
    fn the_host_keeps_the_preview_and_a_stale_browser_cannot_rewind_it() {
        let _guard = LIFECYCLE_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let id = "host-preview-contract";
        cleanup(&[id]);
        let saved = |text: Option<&str>, version: u64| ChatMeta {
            latest_response: text.map(str::to_owned),
            latest_response_version: version,
            ..meta(id, 1)
        };
        let found = || list().into_iter().find(|c| c.id == id).unwrap();
        // Before the host has written one, the browser's own text stands.
        upsert(saved(Some("browser words"), 0)).unwrap();
        assert_eq!(found().latest_response.as_deref(), Some("browser words"));
        // The host writes: a new version, bounded text, same words once.
        assert_eq!(set_host_preview(id, "  first answer  ").unwrap(), Some(1));
        assert_eq!(set_host_preview(id, "first answer").unwrap(), None);
        assert_eq!(
            set_host_preview(id, "   ").unwrap(),
            None,
            "nothing to keep"
        );
        assert_eq!(set_host_preview(id, "newer answer").unwrap(), Some(2));
        assert_eq!(
            set_host_preview("no-such-chat", "x").unwrap(),
            None,
            "an unlisted chat is not made"
        );
        // A tab that last heard version 1 (or none) cannot put its text back.
        upsert(saved(Some("older answer"), 1)).unwrap();
        upsert(saved(Some("older still"), 0)).unwrap();
        upsert(saved(None, 0)).unwrap();
        let kept = found();
        assert_eq!(kept.latest_response.as_deref(), Some("newer answer"));
        assert_eq!(kept.latest_response_version, 2);
        // A tab that has heard the current version may refine its text; a
        // save that has none for it does not wipe the host's.
        upsert(saved(Some("newer answer, as the page reads it"), 2)).unwrap();
        assert_eq!(
            found().latest_response.as_deref(),
            Some("newer answer, as the page reads it")
        );
        upsert(saved(None, 2)).unwrap();
        assert_eq!(
            found().latest_response.as_deref(),
            Some("newer answer, as the page reads it")
        );
        // A browser cannot claim a version the host never wrote.
        upsert(saved(Some("forged"), 99)).unwrap();
        assert_eq!(found().latest_response_version, 2);
        assert_ne!(found().latest_response.as_deref(), Some("forged"));
        // Activity is not the preview's to move.
        assert_eq!(found().updated_at, 1);
        // /clear: the preview goes, the version moves on, and no save that
        // still carries the old text (or the old version) brings it back.
        assert_eq!(clear_host_preview(id).unwrap(), Some(3));
        assert_eq!(found().latest_response, None);
        assert_eq!(found().latest_response_version, 3);
        upsert(saved(Some("stale after clear"), 2)).unwrap();
        upsert(saved(Some("stale, no version"), 0)).unwrap();
        upsert(saved(None, 3)).unwrap();
        assert_eq!(found().latest_response, None);
        assert_eq!(found().latest_response_version, 3);
        // A save that carries the old text at the cleared version itself (a
        // Pin save made before the page heard the clear) keeps "no preview".
        upsert(saved(Some("old text at the cleared version"), 3)).unwrap();
        assert_eq!(found().latest_response, None);
        assert_eq!(found().latest_response_version, 3);
        // Text heard before the clear is dropped under the index lock, text
        // heard after it lands.
        assert_eq!(clear_epoch(id), 1);
        assert!(
            set_host_previews_since(&[(id.to_owned(), "heard before".into(), 0)])
                .unwrap()
                .is_empty()
        );
        assert_eq!(found().latest_response, None);
        assert_eq!(clear_host_preview("no-such-chat").unwrap(), None);
        // The host's next words continue the count.
        assert_eq!(set_host_preview(id, "after clear").unwrap(), Some(4));
        assert_eq!(
            set_host_previews_since(&[(id.to_owned(), "heard after".into(), 1)]).unwrap(),
            vec![(id.to_owned(), 5)]
        );
        assert_eq!(set_host_preview(id, "after clear").unwrap(), Some(6));
        // Several chats are one write.
        let other = "host-preview-contract-2";
        cleanup(&[other]);
        upsert(ChatMeta { ..meta(other, 1) }).unwrap();
        let both = set_host_previews(&[
            (id.to_owned(), "after clear".to_owned()),
            (other.to_owned(), "other words".to_owned()),
            ("no-such-chat".to_owned(), "x".to_owned()),
        ])
        .unwrap();
        assert_eq!(both, vec![(other.to_owned(), 1)]);
        cleanup(&[id, other]);
    }

    #[test]
    fn a_preview_is_bounded_like_the_page_draws_it() {
        let long = "é".repeat(500);
        let kept = bounded_preview(&long);
        assert_eq!(kept.chars().count(), PREVIEW_MAX_CHARS + 1);
        assert!(kept.ends_with('…'));
        assert_eq!(bounded_preview(" short "), "short");
        assert_eq!(
            bounded_preview(&"a ".repeat(300))
                .trim_end_matches('…')
                .trim_end()
                .chars()
                .count()
                <= PREVIEW_MAX_CHARS,
            true
        );
    }

    #[test]
    fn a_launch_plan_is_written_once_and_checked() {
        let _guard = LIFECYCLE_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let id = "launch-plan-once";
        cleanup(&[id]);
        let plan = |by: &str, branch: &str| LaunchPlan {
            project_id: "p1".into(),
            project_name: "Flow".into(),
            path: "/repo".into(),
            base_branch: branch.into(),
            new_worktree: true,
            use_sandbox: false,
            prepare: true,
            chosen_by: by.into(),
            reason: "auto".into(),
            decided_at: 1,
        };
        upsert(ChatMeta {
            lead_of: None,
            launch: Some(plan("robot", "main")),
            ..meta(id, 1)
        })
        .unwrap();
        let found = || list().into_iter().find(|c| c.id == id).unwrap();
        assert_eq!(found().launch, None, "an unknown decider is not recorded");
        upsert(ChatMeta {
            lead_of: None,
            launch: Some(plan("auto", "develop")),
            ..meta(id, 1)
        })
        .unwrap();
        assert_eq!(found().launch.unwrap().base_branch, "develop");
        // A stale browser save without it, or with another plan, changes nothing.
        upsert(meta(id, 1)).unwrap();
        upsert(ChatMeta {
            lead_of: None,
            launch: Some(plan("advanced", "main")),
            ..meta(id, 1)
        })
        .unwrap();
        let kept = found().launch.unwrap();
        assert_eq!(
            (kept.chosen_by.as_str(), kept.base_branch.as_str()),
            ("auto", "develop")
        );
        cleanup(&[id]);
    }

    /// These share one real profile directory, so each test cleans up after
    /// itself and asserts only about its own ids.
    fn cleanup(ids: &[&str]) {
        for id in ids {
            let _ = remove(id);
        }
    }

    thread_local! {
        pub(super) static READ_PAUSE: std::cell::RefCell<Option<(usize, Box<dyn FnOnce()>)>> = const { std::cell::RefCell::new(None) };
        /// Set by `while_writes_fail`, for the thread that asked only: the
        /// index is one file shared by every test in the suite.
        pub(super) static WRITES_FAIL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        /// How many index reads on this thread parsed the file.
        pub(super) static PARSED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// Pause one actual index read on this thread, including reads reached
    /// while an index/ledger lock is held. Other tests are unaffected.
    pub(crate) fn with_read_pause<T>(
        skip: usize,
        pause: impl FnOnce() + 'static,
        work: impl FnOnce() -> T,
    ) -> T {
        struct Restore;
        impl Drop for Restore {
            fn drop(&mut self) {
                READ_PAUSE.with(|slot| {
                    slot.borrow_mut().take();
                });
            }
        }
        let _restore = Restore;
        READ_PAUSE.with(|slot| *slot.borrow_mut() = Some((skip, Box::new(pause))));
        work()
    }

    /// Run `work` with every write of the index by this thread failing.
    pub(crate) fn while_writes_fail<T>(work: impl FnOnce() -> T) -> T {
        struct Restore;
        impl Drop for Restore {
            fn drop(&mut self) {
                WRITES_FAIL.set(false);
            }
        }
        let _restore = Restore;
        WRITES_FAIL.set(true);
        work()
    }

    #[test]
    fn forgotten_native_ids_are_bounded_host_owned_and_removed_with_the_chat() {
        let home = crate::test_dir::TestDir::new("native-id-retention");
        let _pin = crate::profile::started_in(&home);
        let id = "bounded-native";
        let key = format!("chat:{id}");
        upsert(meta(id, 1)).unwrap();
        for number in 0..12 {
            forget_sessions(&key, vec![format!("session-{number}")]).unwrap();
        }
        let ids = forgotten_sessions(&key).unwrap();
        assert_eq!(ids.len(), 8);
        for number in 4..12 {
            assert!(ids.contains(&format!("session-{number}")));
        }
        assert!(!ids.contains("session-3"));
        // A normal save has no field through which it could drop the barrier.
        upsert(meta(id, 2)).unwrap();
        assert_eq!(forgotten_sessions(&key).unwrap(), ids);
        remove(id).unwrap();
        assert!(forgotten_sessions(&key).unwrap().is_empty());
        upsert(meta(id, 3)).unwrap();
        forget_sessions(&key, vec!["purged-session".into()]).unwrap();
        trash_at(id, None, None, 0).unwrap();
        assert_eq!(purge_expired_at(DELETED_CHAT_TTL_MS + 1).unwrap(), vec![id]);
        assert!(forgotten_sessions(&key).unwrap().is_empty());
        let old: Index = serde_json::from_str(r#"{"chats":[]}"#).unwrap();
        assert!(old.forgotten_sessions.is_empty());
    }

    #[test]
    fn a_chat_can_be_added_found_and_removed() {
        let id = "test-index-basic";
        cleanup(&[id]);
        upsert(meta(id, 100)).unwrap();
        assert!(list().iter().any(|c| c.id == id));
        remove(id).unwrap();
        assert!(!list().iter().any(|c| c.id == id));
    }

    #[test]
    fn saving_again_never_moves_when_the_chat_started() {
        let id = "test-index-created";
        cleanup(&[id]);
        upsert(meta(id, 100)).unwrap();

        // A later save carries a fresh timestamp, as the client's would.
        let mut later = meta(id, 999);
        later.title = "renamed".into();
        upsert(later).unwrap();

        let found = list().into_iter().find(|c| c.id == id).unwrap();
        assert_eq!(found.title, "renamed", "the update should apply");
        assert_eq!(found.created_at, 100, "but not to when it started");
        cleanup(&[id]);
    }

    #[test]
    fn agent_titles_persist_across_stale_browser_saves_and_can_evolve() {
        let id = "test-index-agent-title";
        cleanup(&[id]);
        let mut original = meta(id, 100);
        original.pinned = true;
        original.read_at = Some(150);
        upsert(original.clone()).unwrap();

        let result = set_agent_title(id, "  Fix\n chat\t titles  ").unwrap();
        assert!(result.updated);
        assert_eq!(result.title, "Fix chat titles");
        assert!(!set_agent_title(id, "Fix chat titles").unwrap().updated);
        let found = list().into_iter().find(|c| c.id == id).unwrap();
        assert!(found.agent_title);
        assert!(!found.custom_title);
        assert!(found.pinned);
        assert_eq!(found.created_at, 100);
        assert_eq!(found.updated_at, 100);
        assert_eq!(found.read_at, Some(150));

        // Both the first-message title and an earlier agent title can arrive
        // late with useful transcript metadata. Keep only that metadata.
        original.latest_response = Some("Tests passed".into());
        original.updated_at = 200;
        upsert(original).unwrap();
        let found = list().into_iter().find(|c| c.id == id).unwrap();
        assert_eq!(found.title, "Fix chat titles");
        assert_eq!(found.latest_response.as_deref(), Some("Tests passed"));
        assert_eq!(found.updated_at, 200);
        assert!(set_agent_title(id, "Improve title sync").unwrap().updated);
        upsert(found).unwrap();
        assert_eq!(
            list().into_iter().find(|c| c.id == id).unwrap().title,
            "Improve title sync"
        );
        cleanup(&[id]);
    }

    #[test]
    fn manual_titles_take_precedence_over_agents_and_stale_automatic_saves() {
        let id = "test-index-user-title";
        cleanup(&[id]);
        upsert(meta(id, 100)).unwrap();
        set_agent_title(id, "Agent title").unwrap();
        let stale = list().into_iter().find(|c| c.id == id).unwrap();
        let mut manual = stale.clone();
        manual.title = "My chosen title".into();
        manual.custom_title = true;
        upsert(manual).unwrap();
        upsert(stale).unwrap();

        let result = set_agent_title(id, "Another agent title").unwrap();
        assert!(!result.updated);
        assert_eq!(result.title, "My chosen title");
        assert!(result.reason.contains("user chose"));
        let found = list().into_iter().find(|c| c.id == id).unwrap();
        assert!(found.custom_title);
        assert!(!found.agent_title);
        cleanup(&[id]);
    }

    #[test]
    fn agent_titles_reject_invalid_input_and_missing_or_deleted_chats() {
        let _serial = LIFECYCLE_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let id = "test-index-agent-title-invalid";
        cleanup(&[id]);
        assert!(set_agent_title(id, "Missing chat").is_err());
        upsert(meta(id, 100)).unwrap();
        for title in [" \n\t ", "has\0control", &"a".repeat(81)] {
            assert!(set_agent_title(id, title).is_err());
        }
        assert_eq!(
            list().into_iter().find(|c| c.id == id).unwrap().title,
            meta(id, 100).title
        );
        let title = "题".repeat(80);
        assert_eq!(set_agent_title(id, &title).unwrap().title, title);
        trash(id, None, None).unwrap();
        assert!(set_agent_title(id, "Deleted chat").is_err());
        cleanup(&[id]);
    }

    #[test]
    fn marking_read_sets_only_that_field() {
        let id = "test-index-read-basic";
        cleanup(&[id]);
        let mut original = meta(id, 100);
        original.title = "keep me".into();
        original.pinned = true;
        upsert(original).unwrap();

        mark_read(id, 500).unwrap();

        let found = list().into_iter().find(|c| c.id == id).unwrap();
        assert_eq!(found.read_at, Some(500));
        assert_eq!(
            found.title, "keep me",
            "a narrow mark must not touch other fields"
        );
        assert!(found.pinned, "a narrow mark must not touch other fields");
        cleanup(&[id]);
    }

    #[test]
    fn a_tick_survives_an_ordinary_save() {
        let id = "test-index-done-survives-save";
        cleanup(&[id]);
        upsert(meta(id, 100)).unwrap();
        set_done(id, Some(900)).unwrap();

        // A rename assembled before the tick was made — the exact shape of a
        // second device, or of this one with a queued save in flight.
        let mut stale = meta(id, 100);
        stale.title = "renamed".into();
        stale.custom_title = true;
        upsert(stale).unwrap();

        let found = list().into_iter().find(|c| c.id == id).unwrap();
        assert_eq!(found.title, "renamed");
        assert_eq!(found.done_at, Some(900), "only set_done may clear a tick");
        cleanup(&[id]);
    }

    #[test]
    fn activity_retires_a_tick_without_a_second_write() {
        let id = "test-index-done-retires";
        cleanup(&[id]);
        upsert(meta(id, 100)).unwrap();
        set_done(id, Some(900)).unwrap();
        assert!(list().into_iter().find(|c| c.id == id).unwrap().is_done());

        // A new message. Nothing clears `done_at`; the comparison does it.
        let mut active = meta(id, 100);
        active.updated_at = 1_000;
        upsert(active).unwrap();

        let found = list().into_iter().find(|c| c.id == id).unwrap();
        assert_eq!(found.done_at, Some(900), "the tick is kept, not erased");
        assert!(
            !found.is_done(),
            "activity after the tick un-ticks the chat"
        );
        cleanup(&[id]);
    }

    #[test]
    fn unticking_clears_the_mark_and_nothing_else() {
        let id = "test-index-done-cleared";
        cleanup(&[id]);
        let mut original = meta(id, 100);
        original.pinned = true;
        upsert(original).unwrap();
        set_done(id, Some(900)).unwrap();

        set_done(id, None).unwrap();

        let found = list().into_iter().find(|c| c.id == id).unwrap();
        assert_eq!(found.done_at, None);
        assert!(found.pinned, "a narrow mark must not touch other fields");
        cleanup(&[id]);
    }

    #[test]
    fn an_entry_written_before_ticks_existed_reads_back_unticked() {
        let id = "test-index-done-legacy";
        cleanup(&[id]);
        upsert(meta(id, 100)).unwrap();

        let found = list().into_iter().find(|c| c.id == id).unwrap();
        assert_eq!(found.done_at, None);
        assert!(!found.is_done());
        // And an unticked row is written without the field, so an index from
        // before this shipped reads back byte for byte as it was written.
        let written = serde_json::to_string(&found).unwrap();
        assert!(!written.contains("doneAt"));
        assert!(!written.contains("doneHeld"));
        cleanup(&[id]);
    }

    #[test]
    fn a_completions_tick_outlasts_the_pages_record_of_the_turn_that_earned_it() {
        let id = "test-index-done-held";
        cleanup(&[id]);
        upsert(meta(id, 100)).unwrap();
        let row = || list().into_iter().find(|c| c.id == id).unwrap();

        // The wrap-up turn ends: the host ticks the chat...
        assert_eq!(complete(id, 900, starts(id)), Ok(900));
        assert!(row().is_done());
        // ...and each open tab then saves the turn's end, on its own clock,
        // after the tick. An ordinary tick would be retired by that.
        let mut ended = meta(id, 100);
        ended.updated_at = 950;
        upsert(ended).unwrap();
        let mut other_tab = meta(id, 100);
        other_tab.updated_at = 940;
        upsert(other_tab).unwrap();
        let held = row();
        assert_eq!(held.done_at, Some(950), "the tick moves up, never back");
        assert!(held.is_done());
        assert!(held.done_held);
        cleanup(&[id]);
    }

    #[test]
    fn a_completions_tick_is_never_stamped_before_the_recorded_activity() {
        let id = "test-index-done-held-late";
        cleanup(&[id]);
        // A page whose clock runs ahead saved the turn's end first.
        upsert(meta(id, 5_000)).unwrap();
        assert_eq!(complete(id, 900, starts(id)), Ok(5_000));
        assert!(list().into_iter().find(|c| c.id == id).unwrap().is_done());
        assert_eq!(
            complete("test-index-done-held-unknown", 900, 0),
            Err(Unticked::Unlisted),
            "a chat the index does not list has nothing to tick"
        );
        cleanup(&[id]);
    }

    /// Review of 2fd3231, H1: a completion and a start of one chat. The start
    /// that got in first is seen by `complete` and nothing is ticked; the one
    /// that comes after finds the tick and takes it.
    #[test]
    fn a_chat_started_again_since_its_wrap_up_ended_is_not_ticked() {
        let id = "test-index-done-started-again";
        cleanup(&[id]);
        upsert(meta(id, 100)).unwrap();
        let row = || list().into_iter().find(|c| c.id == id).unwrap();

        // The wrap-up ends; before the tick is written the chat is started.
        let ended_at = starts(id);
        assert_eq!(reopen(id), Ok(false), "no tick to take yet");
        assert_eq!(complete(id, 900, ended_at), Err(Unticked::StartedAgain));
        assert_eq!(row().done_at, None);
        assert!(!row().done_held);

        // The other order: ticked, and the start then reopens it.
        let ended_at = starts(id);
        assert_eq!(complete(id, 900, ended_at), Ok(900));
        assert!(row().done_held);
        assert_eq!(reopen(id), Ok(true));
        assert_eq!(row().done_at, None);
        assert!(!row().done_held);
        // And that start is counted, so a completion from before it is late.
        assert_eq!(complete(id, 950, ended_at), Err(Unticked::StartedAgain));
        cleanup(&[id]);
    }

    /// Review of 2fd3231, M2: a tick that could not be written is an error
    /// with its reason, never a quiet "nothing to tick".
    #[test]
    fn a_tick_that_cannot_be_written_says_so() {
        let id = "test-index-done-unsaved";
        cleanup(&[id]);
        upsert(meta(id, 100)).unwrap();

        let unsaved = while_writes_fail(|| complete(id, 900, starts(id)));
        assert_eq!(unsaved, Err(Unticked::Unsaved("the disk is full".into())));
        let row = list().into_iter().find(|c| c.id == id).unwrap();
        assert_eq!(row.done_at, None);
        assert!(!row.done_held);
        // Only that thread's writes failed, and only for that long.
        assert_eq!(complete(id, 900, starts(id)), Ok(900));
        cleanup(&[id]);
    }

    #[test]
    fn starting_a_completed_chat_again_takes_its_tick_whichever_write_lands_first() {
        let id = "test-index-done-reopen";
        let row = || list().into_iter().find(|c| c.id == id).unwrap();
        // The page's save of the new message lands before the start...
        cleanup(&[id]);
        upsert(meta(id, 100)).unwrap();
        complete(id, 900, starts(id)).unwrap();
        let mut sent = meta(id, 100);
        sent.updated_at = 2_000;
        upsert(sent).unwrap();
        assert!(row().is_done(), "a held tick does not judge the save");
        assert_eq!(reopen(id), Ok(true));
        assert_eq!(row().done_at, None);
        assert!(!row().done_held);
        assert_eq!(reopen(id), Ok(false), "nothing left to take");

        // ...or after it.
        cleanup(&[id]);
        upsert(meta(id, 100)).unwrap();
        complete(id, 900, starts(id)).unwrap();
        assert_eq!(reopen(id), Ok(true));
        let mut sent = meta(id, 100);
        sent.updated_at = 2_000;
        upsert(sent).unwrap();
        assert!(!row().is_done());
        cleanup(&[id]);
    }

    #[test]
    fn a_tick_made_by_hand_is_not_held_and_a_hand_takes_a_held_one_over() {
        let id = "test-index-done-by-hand";
        cleanup(&[id]);
        upsert(meta(id, 100)).unwrap();
        let row = || list().into_iter().find(|c| c.id == id).unwrap();

        set_done(id, Some(900)).unwrap();
        assert_eq!(reopen(id), Ok(false), "a start leaves a hand-made tick");
        assert_eq!(row().done_at, Some(900));

        // Ticking again by hand over a completion's tick makes it ordinary:
        // the next activity retires it, as it always did.
        complete(id, 900, starts(id)).unwrap();
        set_done(id, Some(900)).unwrap();
        assert!(!row().done_held);
        let mut sent = meta(id, 100);
        sent.updated_at = 2_000;
        upsert(sent).unwrap();
        assert_eq!(row().done_at, Some(900));
        assert!(!row().is_done());
        cleanup(&[id]);
    }

    /// Keeps `list()` and the rest of this module's functions to a profile
    /// of this test's own.
    fn alone(name: &str) -> (crate::test_dir::TestDir, impl Sized) {
        let home = crate::test_dir::TestDir::new(name);
        let pin = crate::profile::started_in(&home);
        (home, pin)
    }

    #[test]
    fn a_trashed_chat_is_not_listed_and_a_live_one_is() {
        let _own = alone("listed-trash");
        let (live, trashed) = ("listed-live", "listed-trashed");
        upsert(meta(live, 1)).unwrap();
        upsert(meta(trashed, 1)).unwrap();
        assert_eq!(listed(trashed), Ok(true));
        assert!(trash(trashed, None, None).unwrap());
        assert_eq!(listed(live), Ok(true), "a chat that is not in the trash");
        assert_eq!(listed(trashed), Ok(false), "a chat in the trash");
        assert_eq!(listed("listed-never-made"), Ok(false));
        let ids = listed_ids().unwrap();
        assert!(ids.contains(live) && !ids.contains(trashed), "{ids:?}");
    }

    #[test]
    fn the_browser_cannot_make_a_lead_thread_but_may_save_the_one_the_host_made() {
        let _own = alone("lead-guard");
        let id = "lead-agent-1";
        let error = upsert(meta(id, 1)).unwrap_err();
        assert!(error.contains("reserved for the host"), "{error}");
        assert!(!list().iter().any(|c| c.id == id), "nothing was made");

        let host_made = ChatMeta {
            lead_of: Some("agent-1".into()),
            cwd: Some("/repo".into()),
            ..meta(id, 1)
        };
        ensure_lead(host_made).unwrap();
        // The page's own save of it goes through, and cannot move what the
        // host fixed.
        upsert(ChatMeta {
            title: "renamed".into(),
            cwd: Some("/elsewhere".into()),
            project_id: "p9".into(),
            ..meta(id, 2)
        })
        .unwrap();
        let found = list().into_iter().find(|c| c.id == id).unwrap();
        assert_eq!(found.title, "renamed");
        assert_eq!(found.lead_of.as_deref(), Some("agent-1"));
        assert_eq!(found.cwd.as_deref(), Some("/repo"));
        assert_eq!(found.project_id, "p1");
    }

    #[test]
    fn a_native_id_is_taken_from_the_chat_by_a_forget_or_by_its_own_revocation_only() {
        let _own = alone("native-current");
        let (id, key) = ("native-current", "chat:native-current");
        let session = || list().into_iter().find(|c| c.id == id).unwrap().session_id;
        upsert(ChatMeta {
            session_id: Some("cur-1".into()),
            ..meta(id, 1)
        })
        .unwrap();
        // Revoking an id that is not the chat's current one leaves it be.
        revoke_late_session(key, "unrelated").unwrap();
        assert_eq!(session().as_deref(), Some("cur-1"));
        // A forget clears the current id whatever ids it names.
        forget_sessions(key, vec!["older".into()]).unwrap();
        assert_eq!(session(), None);
        let revoked = forgotten_sessions(key).unwrap();
        assert!(revoked.contains("cur-1") && revoked.contains("older"));
        // Revoking the current id by name clears it too.
        upsert(ChatMeta {
            session_id: Some("cur-2".into()),
            ..meta(id, 2)
        })
        .unwrap();
        assert_eq!(session().as_deref(), Some("cur-2"));
        revoke_late_session(key, "cur-2").unwrap();
        assert_eq!(session(), None);
        assert!(forgotten_sessions(key).unwrap().contains("cur-2"));
    }

    #[test]
    fn a_save_carrying_an_older_read_mark_cannot_rewind_one_and_a_newer_one_moves_it() {
        let _own = alone("read-both-some");
        let id = "read-both-some";
        let read_at = || list().into_iter().find(|c| c.id == id).unwrap().read_at;
        upsert(meta(id, 100)).unwrap();
        mark_read(id, 500).unwrap();
        upsert(ChatMeta {
            read_at: Some(200),
            ..meta(id, 100)
        })
        .unwrap();
        assert_eq!(read_at(), Some(500), "an older mark rides in on a save");
        upsert(ChatMeta {
            read_at: Some(900),
            ..meta(id, 100)
        })
        .unwrap();
        assert_eq!(read_at(), Some(900), "a newer one is taken");
    }

    #[test]
    fn a_browser_running_ahead_cannot_hide_a_turn_that_ends_later() {
        let _own = alone("ahead-clock");
        let ahead = now_ms() + 3_600_000;
        // A chat first saved, and one saved again, by that browser.
        for (id, earlier) in [("ahead-new", None), ("ahead-held", Some(100))] {
            if let Some(at) = earlier {
                upsert(meta(id, at)).unwrap();
            }
            upsert(ChatMeta {
                created_at: ahead,
                read_at: Some(ahead),
                ..meta(id, ahead)
            })
            .unwrap();
            mark_read(id, ahead).unwrap();
            set_done(id, Some(ahead)).unwrap();
            let row = || list().into_iter().find(|c| c.id == id).unwrap();
            let seen = row();
            std::thread::sleep(std::time::Duration::from_millis(5));
            record_turn_end(id, now_ms()).unwrap();
            let after = row();
            assert!(
                after.updated_at > seen.updated_at,
                "{id}: the turn moved it"
            );
            assert!(after.updated_at > after.read_at.unwrap(), "{id}: unread");
            assert!(
                after.updated_at > after.done_at.unwrap(),
                "{id}: tick retired"
            );
            assert!(after.updated_at > after.created_at, "{id}: began before it");
        }
    }

    #[test]
    fn activity_already_recorded_ahead_of_the_clock_can_still_be_read_and_ticked() {
        let _own = alone("ahead-recorded");
        let id = "ahead-recorded";
        let ahead = now_ms() + 3_600_000;
        // Written before saves were held to this clock.
        upsert(meta(id, 100)).unwrap();
        {
            let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let mut index = read_checked().unwrap();
            index
                .chats
                .iter_mut()
                .find(|c| c.id == id)
                .unwrap()
                .updated_at = ahead;
            write(&index).unwrap();
        }
        mark_read(id, ahead).unwrap();
        set_done(id, Some(ahead)).unwrap();
        let row = list().into_iter().find(|c| c.id == id).unwrap();
        assert_eq!((row.read_at, row.done_at), (Some(ahead), Some(ahead)));
    }

    #[test]
    fn a_preview_of_exactly_the_longest_length_is_kept_whole() {
        let at_the_limit = "é".repeat(PREVIEW_MAX_CHARS);
        assert_eq!(bounded_preview(&at_the_limit), at_the_limit);
        let one_over = "é".repeat(PREVIEW_MAX_CHARS + 1);
        let cut = bounded_preview(&one_over);
        assert_eq!(cut, format!("{}…", "é".repeat(PREVIEW_MAX_CHARS)));
    }

    #[test]
    fn the_lift_moves_only_a_listed_chat_that_is_at_read() {
        let _own = alone("lift-read");
        let level = |id: &str| {
            list()
                .into_iter()
                .chain(deleted())
                .find(|c| c.id == id)
                .unwrap()
                .access
        };
        for (id, access) in [
            ("lift-read", "read"),
            ("lift-edits", "edits"),
            ("lift-trashed", "read"),
        ] {
            upsert(ChatMeta {
                access: Some(access.into()),
                ..meta(id, 1)
            })
            .unwrap();
        }
        trash("lift-trashed", None, None).unwrap();
        assert_eq!(lift_read("lift-read", "auto"), Ok(true));
        assert_eq!(level("lift-read").as_deref(), Some("auto"));
        assert_eq!(lift_read("lift-edits", "auto"), Ok(false));
        assert_eq!(level("lift-edits").as_deref(), Some("edits"));
        assert_eq!(lift_read("lift-trashed", "auto"), Ok(false));
        assert_eq!(level("lift-trashed").as_deref(), Some("read"));
        assert_eq!(lift_read("lift-never-made", "auto"), Ok(false));
    }

    #[test]
    fn marking_read_never_moves_backwards() {
        let id = "test-index-read-monotonic";
        cleanup(&[id]);
        upsert(meta(id, 100)).unwrap();

        mark_read(id, 500).unwrap();
        // An older mark racing in behind a newer one — two tabs opening the
        // same chat a second apart — must not rewind it.
        mark_read(id, 200).unwrap();

        let found = list().into_iter().find(|c| c.id == id).unwrap();
        assert_eq!(found.read_at, Some(500));
        cleanup(&[id]);
    }

    #[test]
    fn an_ordinary_save_cannot_rewind_a_read_mark_that_already_landed() {
        let id = "test-index-read-save-race";
        cleanup(&[id]);
        upsert(meta(id, 100)).unwrap();
        mark_read(id, 500).unwrap();

        // A rename queued BEFORE the read mark, delivered after it — its local
        // snapshot of `read_at` is still None, the shape `entryFromConversation`
        // sends before this device knows about its own read.
        let mut stale_rename = meta(id, 100);
        stale_rename.title = "renamed".into();
        assert_eq!(stale_rename.read_at, None);
        upsert(stale_rename).unwrap();

        let found = list().into_iter().find(|c| c.id == id).unwrap();
        assert_eq!(found.title, "renamed", "the rename itself still applies");
        assert_eq!(
            found.read_at,
            Some(500),
            "but not at the cost of the read mark"
        );
        cleanup(&[id]);
    }

    #[test]
    fn marking_an_unknown_chat_read_is_not_an_error() {
        // No row to attach to — the chat was deleted, or the id is stale.
        // Nothing to assert beyond "this does not fail".
        mark_read("test-index-read-missing", 500).unwrap();
    }

    #[test]
    fn the_list_comes_back_most_recently_active_first() {
        let (old, new) = ("test-index-old", "test-index-new");
        cleanup(&[old, new]);
        let mut old_but_active = meta(old, 1_000);
        old_but_active.updated_at = 3_000;
        upsert(old_but_active).unwrap();
        upsert(meta(new, 2_000)).unwrap();

        let ours: Vec<String> = list()
            .into_iter()
            .filter(|c| c.id == old || c.id == new)
            .map(|c| c.id)
            .collect();
        assert_eq!(ours, vec![old.to_string(), new.to_string()]);
        cleanup(&[old, new]);
    }

    #[test]
    fn a_pinned_chat_comes_before_a_newer_one() {
        let (old, new) = ("test-index-pinned-old", "test-index-pinned-new");
        cleanup(&[old, new]);
        let mut pinned = meta(old, 1_000);
        pinned.pinned = true;
        upsert(pinned).unwrap();
        upsert(meta(new, 2_000)).unwrap();

        let ours: Vec<String> = list()
            .into_iter()
            .filter(|c| c.id == old || c.id == new)
            .map(|c| c.id)
            .collect();
        assert_eq!(ours, vec![old.to_string(), new.to_string()]);
        cleanup(&[old, new]);
    }

    #[test]
    fn an_entry_written_before_pins_existed_reads_back_unpinned() {
        let meta: ChatMeta =
            serde_json::from_str(r#"{"id":"a","projectId":"p","createdAt":1,"updatedAt":1}"#)
                .unwrap();
        assert!(!meta.pinned);
        assert!(!meta.custom_title);
        assert!(!meta.agent_title);
        // And an unpinned one is written without the field, so the file stays
        // exactly what it was before pins or custom titles existed.
        let written = serde_json::to_string(&meta).unwrap();
        assert!(!written.contains("pinned"));
        assert!(!written.contains("customTitle"));
        assert!(!written.contains("agentTitle"));
        assert!(meta.deleted_at.is_none());
        assert_eq!(meta.generation, 0);
    }

    #[test]
    fn a_custom_title_round_trips_through_the_index_shape() {
        let mut chat = meta("custom-title", 1);
        chat.title = "New chat".into();
        chat.custom_title = true;
        let written = serde_json::to_string(&chat).unwrap();
        assert!(written.contains(r#""customTitle":true"#));
        let read: ChatMeta = serde_json::from_str(&written).unwrap();
        assert_eq!(read.title, "New chat");
        assert!(read.custom_title);
    }

    #[test]
    fn trash_keeps_a_chat_restorable_then_purges_it_after_one_day() {
        let _serial = LIFECYCLE_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let id = "test-index-trash-lifecycle";
        let key = format!("chat:{id}");
        let base = now_ms();
        cleanup(&[id]);
        crate::transcript::forget(&key);
        upsert(meta(id, 100)).unwrap();
        crate::transcript::append(&key, &serde_json::json!({ "kept": true }));

        assert!(trash_at(id, Some(0), None, base).unwrap());
        assert!(!list().iter().any(|chat| chat.id == id));
        assert!(deleted_at(base + 1).iter().any(|chat| chat.id == id));
        assert!(!crate::transcript::since(&key, 0).is_empty());

        // A stale save can update metadata, but cannot clear the server-owned
        // deletion marker and put the row back in the active list.
        let mut stale = meta(id, 999);
        stale.title = "late save".into();
        upsert(stale).unwrap();
        assert!(!list().iter().any(|chat| chat.id == id));

        // Strictly before the deadline, both halves are still recoverable.
        assert!(purge_expired_at(base + DELETED_CHAT_TTL_MS - 1)
            .unwrap()
            .is_empty());
        let restored = restore_at(id, base + DELETED_CHAT_TTL_MS - 1)
            .unwrap()
            .expect("the chat is still restorable");
        assert_eq!(restored.generation, 1);
        assert!(restored.deleted_at.is_none());
        assert!(!crate::transcript::since(&key, 0).is_empty());

        // A delayed retry of the delete from generation zero cannot bury the
        // newly restored generation.
        assert!(!trash_at(id, Some(0), None, base + DELETED_CHAT_TTL_MS).unwrap());
        assert!(list().iter().any(|chat| chat.id == id));

        // Delete the restored generation, then cross the one-day boundary.
        let deleted_again = base + DELETED_CHAT_TTL_MS;
        assert!(trash_at(id, Some(1), None, deleted_again).unwrap());
        let expired = purge_expired_at(deleted_again + DELETED_CHAT_TTL_MS).unwrap();
        assert_eq!(expired, vec![id.to_string()]);
        assert!(!deleted_at(deleted_again + DELETED_CHAT_TTL_MS)
            .iter()
            .any(|chat| chat.id == id));
        assert!(crate::transcript::since(&key, 0).is_empty());
        cleanup(&[id]);
    }

    #[test]
    fn deleting_before_the_first_save_still_creates_a_restorable_trash_row() {
        let _serial = LIFECYCLE_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let id = "test-index-trash-before-save";
        let base = now_ms();
        cleanup(&[id]);

        assert!(trash_at(id, Some(0), Some(meta(id, 100)), base).unwrap());
        assert!(!list().iter().any(|chat| chat.id == id));
        assert!(deleted_at(base + 1).iter().any(|chat| chat.id == id));

        cleanup(&[id]);
    }

    #[test]
    fn reconcile_removes_a_transcript_nothing_points_at_and_keeps_the_rest() {
        // In a profile of its own. `reconcile` removes every record no chat
        // in the index lists, and in the folder the suite shares that is
        // whatever another test is in the middle of using under a key it
        // never listed: a memory_activity test lost its transcript that way.
        let home = crate::test_dir::TestDir::new("reconcile");
        let _process = crate::profile::started_in(&home);
        let kept = "test-reconcile-kept";
        let orphan = "test-reconcile-orphan";

        // One chat with both halves, one transcript with no entry.
        upsert(meta(kept, 500)).unwrap();
        crate::transcript::append(&format!("chat:{kept}"), &serde_json::json!({ "n": 1 }));
        crate::transcript::append(&format!("chat:{orphan}"), &serde_json::json!({ "n": 1 }));

        assert!(!crate::transcript::since(&format!("chat:{orphan}"), 0).is_empty());
        let records = || {
            [kept, orphan].map(|id| crate::transcript::generation(&format!("chat:{id}")).unwrap())
        };
        let before = records();
        reconcile();

        // The orphan is gone; the one still in the list is untouched.
        assert!(crate::transcript::since(&format!("chat:{orphan}"), 0).is_empty());
        assert!(!crate::transcript::since(&format!("chat:{kept}"), 0).is_empty());
        // And the orphan's record is a removed one to whoever looked at it:
        // no receipt for it is given on the next file under its name.
        let after = records();
        assert_eq!(after[0], before[0]);
        assert_ne!(after[1], before[1]);

        // An entry whose transcript is missing is NOT dropped: it still holds
        // the session id that continues the conversation.
        assert!(list().iter().any(|c| c.id == kept));

        crate::transcript::forget(&format!("chat:{kept}"));
        cleanup(&[kept]);
    }

    #[test]
    fn removing_a_chat_that_is_not_there_is_not_an_error() {
        // The client can delete on two devices; the second must not fail.
        assert!(remove("test-index-never-existed").is_ok());
    }

    /// A directory of this test's own, so writing a broken index here cannot
    /// disturb the shared one every other test in this module uses.
    fn scratch(name: &str) -> crate::test_dir::TestPath {
        crate::test_dir::TestPath::new(&format!("test-index-{name}"), "index.json")
    }

    #[test]
    fn a_missing_index_reads_as_empty_not_as_an_error() {
        // First run. There is nothing wrong, there is simply nothing yet.
        let path = scratch("missing");
        let _ = fs::remove_file(&path);
        let index = read_path(&path).expect("a missing file is an empty index");
        assert!(index.chats.is_empty());
    }

    #[test]
    fn an_index_that_does_not_parse_is_an_error_not_an_empty_list() {
        // The distinction the whole guard rests on: unreadable must never be
        // reported as "this machine has no chats".
        let path = scratch("corrupt");
        fs::write(&path, b"{ this is not json").unwrap();
        assert!(read_path(&path).is_err());
        let _ = fs::remove_file(&path);
    }

    /// About 60 callers read the whole index (3.4 MB live), some every few
    /// seconds, and each parsed it. An unchanged file is parsed once; a file
    /// another writer changed is read again; and the copy never answers for
    /// a profile folder that is not the one the server started in, even one
    /// holding an index of the same length and time.
    #[test]
    fn the_index_is_parsed_once_per_change_and_never_read_from_memory_for_another_folder() {
        use serde_json::json;
        let home = crate::profile::tests::Home::with_a_configured_base();
        let _profile = crate::profile::started_in(&home.dir);
        let parsed = || PARSED.with(|parsed| parsed.get());
        upsert(
            serde_json::from_value(
                json!({"id": "c1", "projectId": "p", "title": "One", "updatedAt": 1}),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(listed_ids().unwrap().len(), 1);
        let once = parsed();
        listed_ids().unwrap();
        list();
        assert_eq!(parsed(), once, "an unchanged file is not parsed again");

        let path = path().unwrap();
        let mut raw: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        raw["chats"][0]["id"] = json!("c2-from-another-writer");
        fs::write(&path, serde_json::to_vec(&raw).unwrap()).unwrap();
        assert!(listed_ids().unwrap().contains("c2-from-another-writer"));
        assert_eq!(parsed(), once + 1);

        // Another folder at the profile's path, holding a copy of the index
        // with the same length and modified time.
        let kept = fs::read(&path).unwrap();
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        home.replace();
        fs::write(&path, &kept).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        assert!(listed_ids().is_err());
        home.move_back();
    }

    #[test]
    fn a_half_written_index_is_an_error_too() {
        // What a process killed mid-write used to leave behind. It parses as
        // far as it goes and then stops, which serde rejects — as it should.
        let path = scratch("truncated");
        fs::write(&path, br#"{"chats":[{"id":"a","projec"#).unwrap();
        assert!(read_path(&path).is_err());
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn reconcile_will_not_delete_every_transcript_when_the_index_reads_as_empty() {
        // The case that cost a conversation: an index that lists nothing, next
        // to transcripts that plainly exist. Every one of them looks like an
        // orphan, and deleting them all is the wrong answer.
        assert!(!may_delete_orphans(0, 3));
    }

    #[test]
    fn reconcile_still_tidies_when_the_index_has_something_in_it() {
        // The ordinary case must keep working: a real list, one stray file.
        assert!(may_delete_orphans(2, 3));
    }

    #[test]
    fn an_empty_index_with_no_transcripts_is_nothing_to_argue_about() {
        // A genuinely fresh machine. Allowed, and there is nothing to delete.
        assert!(may_delete_orphans(0, 0));
    }
}

/// Host-only lazy insertion; an index that cannot be read is never replaced.
pub(crate) fn ensure_lead(meta: ChatMeta) -> Result<ChatMeta, String> {
    crate::profile::available()?;
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut index = read_checked().map_err(|_| "the chat index could not be read".to_owned())?;
    if let Some(existing) = index.chats.iter().find(|c| c.id == meta.id) {
        if existing.lead_of != meta.lead_of || existing.deleted_at.is_some() {
            return Err(
                "The reserved lead thread has conflicting metadata; nothing was changed.".into(),
            );
        }
        return Ok(existing.clone());
    }
    if index.chats.iter().any(|c| c.lead_of == meta.lead_of) {
        return Err("This lead already has a different thread; nothing was changed.".into());
    }
    index.chats.push(meta.clone());
    write(&index)?;
    Ok(meta)
}

/// Persist native identity for an ongoing thread even without an open browser.
pub(crate) fn lead_session(id: &str, session_id: &str) -> Result<(), String> {
    crate::profile::available()?;
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut index = read_checked().map_err(|_| "the chat index could not be read".to_owned())?;
    if index
        .forgotten_sessions
        .get(&format!("chat:{id}"))
        .is_some_and(|ids| ids.iter().any(|id| id == session_id))
    {
        return Ok(());
    }
    let Some(row) = index
        .chats
        .iter_mut()
        .find(|r| r.id == id && r.lead_of.is_some())
    else {
        return Err("The lead thread is not in the chat index.".into());
    };
    if row.session_id.as_deref() == Some(session_id) {
        return Ok(());
    }
    row.session_id = Some(session_id.into());
    write(&index)
}
