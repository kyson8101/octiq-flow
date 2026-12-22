//! Proposals raised in a weekly review chat (`weekly_review`), kept on disk
//! until the person answers them.
//!
//! Every other proposal waits inside the agent's tool call
//! (`permission::ask`): the card is in memory, and it is denied after a few
//! minutes, or at once with nobody watching. A scheduled review runs when
//! nobody is, so in a chat the host itself opened for one (its own record,
//! never anything the agent says) the call answers `pending` and the card is
//! stored here.
//!
//! **One rule for what may be written.** A proposal is run twice through the
//! same function that serves an ordinary chat (`run`). The first run answers
//! the card with a refusal and keeps what it would have shown. The second, on
//! the person's Allow, answers yes only when the card and the `basis` (all
//! the write is made from) come out exactly as they did: what changed in
//! between is refused, and every check that function makes after an Allow is
//! made again. Nothing is written before the Allow, and the write is made
//! from the arguments stored here, never from what a page or an agent sends.
//!
//! **What each crash leaves.**
//! - before the record is saved: no card, and the tool call never answered;
//! - saved, before the card is shown: `permission_pending` draws it;
//! - saved, the tool's answer lost: proposing it again finds this one;
//! - Allow taken, before `Applying` is saved: still waiting, nothing written;
//! - `Applying` saved, then a crash before, during or after the write:
//!   loaded as **unconfirmed** and said so to the lead, never run again;
//! - answered, not yet delivered: delivered after the restart;
//! - inside the send (the chat's record may hold the message and nothing
//!   about it), or written and the record not yet removed: the outcome is
//!   sent again where the chat's record cannot show it left for the agent;
//! - a Deny whose save failed, then a restart: the card is back, and nothing
//!   was written either way.
//!
//! **Telling the outcome.** It is information only and names its proposal, so
//! it is told once in normal running and possibly repeated after a crash or a
//! line that could not be written, never lost. Only the chat's record saying
//! the message left for the agent (`dispatched`, or the agent's pickup), or
//! the person's own act, settles it; an empty queue never does
//! (`host_turn_records` reads the queue and the record as one). A message
//! that left the queue with no line about it is in transit: after
//! `IN_TRANSIT_LIMIT` it is sent again, once. One that waits keeps its record:
//! - the person takes it back from the queue: settled, not sent again;
//! - `/clear`: the queue is thrown away and the message with it, settled;
//! - Stop keeps the queue, so it keeps waiting;
//! - a chat stopped by the host (delete to the trash, a changed setting), a
//!   failed write or a restart drops the queue: sent again;
//! - a purged chat: the record goes with it.
//! An outcome not yet sent, and a card still waiting, stay through `/clear`
//! and Stop.
//!
//! Only the person's socket answers (`permission_decide`). No agent hook
//! answers or lists a proposal, and workers and room seats are refused before
//! a card exists, as before.
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use futures_util::FutureExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::agent_chat::{QuestionOrigin, TurnRecord, Woken};
use crate::dispatch::Services;
use crate::outcome::{ReasonClass, Refusal};
use crate::permission::{Answer, Asked, Decision, Request};
use crate::team::LocalNow;

const FILE: &str = "review-proposals.json";
/// What the lead's chat is told carries this id, so the chat's own record
/// says whether it was told.
const TURN: &str = "octiq-proposal-";
/// Every proposal's card id starts with this.
pub const ID_PREFIX: &str = "proposal-";
/// How long a delivery that could not start the chat waits for the next try.
const RETRY_DELIVERY: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    #[serde(rename = "agent_memory_lessons")]
    Lessons,
    #[serde(rename = "agent_memory_archive")]
    Archive,
    #[serde(rename = "skill_propose")]
    Skill,
    #[serde(rename = "register")]
    Register,
    #[serde(rename = "update")]
    Update,
    #[serde(rename = "update_many")]
    UpdateMany,
    #[serde(rename = "delete")]
    Delete,
    #[serde(rename = "policy_update")]
    Policy,
    #[serde(rename = "team_create")]
    TeamCreate,
    #[serde(rename = "team_update")]
    TeamUpdate,
}

impl Action {
    pub fn parse(name: &str) -> Result<Self, Refusal> {
        serde_json::from_value(Value::String(name.to_owned()))
            .map_err(|_| Refusal::new(ReasonClass::Validation, "Unknown proposal action."))
    }

    fn is_curation(self) -> bool {
        matches!(self, Self::Lessons | Self::Archive | Self::Skill)
    }
}

/// How an answered proposal ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Saved,
    Declined,
    /// Allowed, but what the card showed is no longer what would be written.
    Stale,
    /// Allowed, and refused or not finished for the reason said.
    Failed,
    /// Allowed, and nobody knows whether it was applied.
    Unconfirmed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "lowercase")]
enum State {
    Waiting,
    Applying,
    Answered {
        outcome: Outcome,
        /// What the lead is told.
        text: String,
        answered_at: i64,
        /// Bumped when the message was lost before it reached the agent, so
        /// the next one is not taken for the lost one.
        #[serde(default)]
        send: u32,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    id: String,
    chat_key: String,
    lead_id: String,
    action: Action,
    args: Value,
    /// The day it was proposed on: an archive chooses entries by their age.
    today: String,
    tool_name: String,
    card: Value,
    basis: String,
    /// The roster targets that were under the lead when it was proposed, and
    /// must still be when it is applied.
    #[serde(default)]
    under_lead: Vec<String>,
    created_at: i64,
    /// How the asking chat ran, to wake it after a restart.
    #[serde(default)]
    origin: Option<QuestionOrigin>,
    state: State,
}

impl Record {
    fn chat_id(&self) -> &str {
        self.chat_key
            .strip_prefix("chat:")
            .unwrap_or(&self.chat_key)
    }

    fn asked(&self) -> Asked {
        Asked::of(
            self.id.clone(),
            Request {
                chat_key: Some(self.chat_key.clone()),
                tool_name: Some(self.tool_name.clone()),
                tool_input: Some(self.card.clone()),
                once: true,
                durable: true,
                ..Default::default()
            },
        )
    }

    /// The turn id its outcome is told under, once it has one.
    fn turn(&self) -> Option<String> {
        let State::Answered {
            answered_at, send, ..
        } = &self.state
        else {
            return None;
        };
        Some(format!("{TURN}{}-{answered_at}-{send}", self.id))
    }

    fn label(&self) -> &str {
        self.tool_name
            .strip_prefix("mcp__octiq__")
            .unwrap_or(&self.tool_name)
    }
}

#[derive(Default)]
struct Inner {
    loaded: bool,
    records: Vec<Record>,
    /// The file is behind what is held here.
    dirty: bool,
}

#[derive(Default)]
struct Delivering {
    /// Turns this server handed a chat and has no evidence of yet, each with
    /// when it was first found in transit.
    handed: HashMap<String, Option<Instant>>,
    /// Proposals already sent again because a send's last line never came.
    repeated: HashSet<String>,
    after: HashMap<String, Instant>,
}

/// How long a message may read as in transit before it is sent again. One that
/// is queued, carried or held reads as waiting, however long that takes; this
/// covers only the moment between leaving and its line.
const IN_TRANSIT_LIMIT: Duration = Duration::from_secs(30);

pub const OWED: &str = "the answered proposals";

pub struct Proposals {
    path: PathBuf,
    inner: Mutex<Inner>,
    /// Never held across a send.
    delivering: Mutex<Delivering>,
    /// One delivery pass at a time.
    passing: Mutex<()>,
    /// One lock a chat, held while its message is sent or its `/clear` runs.
    chats: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// The person has been told the store cannot be read, until it can.
    told_unreadable: AtomicBool,
}

impl Proposals {
    /// The store in `profile`, read on first use.
    pub fn at(profile: PathBuf) -> Self {
        Self {
            path: profile.join(FILE),
            inner: Mutex::default(),
            delivering: Mutex::default(),
            passing: Mutex::default(),
            chats: Mutex::default(),
            told_unreadable: AtomicBool::new(false),
        }
    }

    /// The weekly review's own record, beside this one.
    fn reviews(&self) -> PathBuf {
        self.path.with_file_name("weekly-review.json")
    }

    /// The records, read once. A file that cannot be read is an error and is
    /// never written over.
    fn lock(&self) -> Result<MutexGuard<'_, Inner>, String> {
        let mut inner = self.inner.lock().map_err(|e| e.to_string())?;
        if !inner.loaded {
            let read = crate::profile::read(&self.path, |e| {
                format!("Could not read the waiting proposals: {e}")
            })?;
            let mut records: Vec<Record> = match read {
                Some(bytes) => serde_json::from_slice(&bytes)
                    .map_err(|e| format!("{} is not valid: {e}", self.path.display()))?,
                None => Vec::new(),
            };
            // Allowed by a server that stopped before it recorded how it
            // ended: it may have been written, so it is not run again.
            let mut lost = false;
            for record in &mut records {
                if matches!(record.state, State::Applying) {
                    record.state = answered(Outcome::Unconfirmed, unconfirmed_text());
                    lost = true;
                }
            }
            inner.records = records;
            inner.dirty = lost;
            inner.loaded = true;
        }
        Ok(inner)
    }

    fn save(&self, inner: &mut Inner) -> Result<(), String> {
        let saved = (|| {
            let dir = self.path.parent().ok_or("No profile folder.")?;
            crate::profile::make_dir(dir)?;
            let text = serde_json::to_vec_pretty(&inner.records).map_err(|e| e.to_string())?;
            let tmp = self
                .path
                .with_extension(format!("tmp-{}", uuid::Uuid::new_v4()));
            fs::write(&tmp, text)
                .and_then(|()| fs::rename(&tmp, &self.path))
                .map_err(|e| {
                    let _ = fs::remove_file(&tmp);
                    format!("Could not save the waiting proposals: {e}")
                })
        })();
        inner.dirty = saved.is_err();
        saved
    }

    /// Whether the file is behind.
    pub fn owes(&self) -> bool {
        self.inner.lock().is_ok_and(|inner| inner.dirty)
    }

    pub fn settle(&self) -> Result<(), String> {
        let mut inner = self.inner.lock().map_err(|e| e.to_string())?;
        if inner.loaded && inner.dirty {
            self.save(&mut inner)?;
        }
        Ok(())
    }

    /// Keep a new proposal, or hand back the same one already waiting. The
    /// second part is whether it is new. One that cannot be saved is not
    /// kept.
    fn add(&self, record: Record) -> Result<(Record, bool), String> {
        let mut inner = self.lock()?;
        if let Some(same) = inner.records.iter().find(|r| {
            matches!(r.state, State::Waiting | State::Applying)
                && r.chat_key == record.chat_key
                && r.tool_name == record.tool_name
                && r.card == record.card
                && r.basis == record.basis
        }) {
            return Ok((same.clone(), false));
        }
        inner.records.push(record.clone());
        let owed = inner.dirty;
        if let Err(error) = self.save(&mut inner) {
            inner.records.pop();
            inner.dirty = owed;
            return Err(error);
        }
        Ok((record, true))
    }

    /// The cards still waiting, of chats that are listed (`None`: of all).
    pub fn cards(&self, listed: Option<&BTreeSet<String>>) -> Vec<Asked> {
        let Ok(inner) = self.lock() else {
            return Vec::new();
        };
        inner
            .records
            .iter()
            .filter(|r| matches!(r.state, State::Waiting))
            .filter(|r| listed.is_none_or(|ids| ids.contains(r.chat_id())))
            .map(Record::asked)
            .collect()
    }

    /// How many of `chat_key`'s proposals the person still has to answer. A
    /// store that cannot be read is an error, never none, for a chat that
    /// may have cards in it: one opened for a review.
    pub fn waiting_in(&self, chat_key: &str) -> Result<usize, String> {
        match self.lock() {
            Ok(inner) => Ok(inner
                .records
                .iter()
                .filter(|r| r.chat_key == chat_key && matches!(r.state, State::Waiting))
                .count()),
            Err(why) => match crate::weekly_review::review_lead(&self.reviews(), chat_key) {
                Ok(None) => Ok(0),
                _ => Err(format!(
                    "This chat may have proposal cards waiting for your answer. {why}"
                )),
            },
        }
    }

    /// The chat a waiting card belongs to.
    fn chat_of(&self, id: &str) -> Result<Option<String>, String> {
        Ok(self
            .lock()?
            .records
            .iter()
            .find(|r| r.id == id && matches!(r.state, State::Waiting))
            .map(|r| r.chat_id().to_string()))
    }

    /// Say in each lead's latest review chat that the store cannot be read:
    /// its cards are missing from the page, which would otherwise look like
    /// there are none. Said once, until it can be read again.
    fn say_unreadable(&self, why: &str) {
        if self.told_unreadable.load(Ordering::Relaxed) {
            return;
        }
        let chats = match crate::weekly_review::latest_review_chats(&self.reviews()) {
            Ok(chats) => chats,
            Err(error) => return eprintln!("[proposals] {why}; {error}"),
        };
        self.told_unreadable.store(true, Ordering::Relaxed);
        eprintln!("[proposals] {why}");
        let message = format!(
            "OctiqFlow cannot read the proposal cards of the weekly review, so they are not shown here. {why}. The file was left as it is."
        );
        for id in chats {
            if let Ok(true) = crate::chat_index::listed(&id) {
                // The notice an interrupted job uses: a plain sentence from
                // the host, which every page already shows.
                crate::agent_chat::record_chat_event(
                    &format!("chat:{id}"),
                    json!({
                        "type": "octiq_job_interrupted",
                        "job_ids": [],
                        "message": message,
                    }),
                );
            }
        }
    }

    /// Take the person's answer. Only a waiting proposal can move, so the
    /// second answer finds nothing. An Allow is saved before anything is
    /// applied; a Deny stands whether or not it could be saved.
    fn take(&self, id: &str, decision: Decision) -> Result<Option<Record>, String> {
        let mut inner = self.lock()?;
        let Some(at) = inner
            .records
            .iter()
            .position(|r| r.id == id && matches!(r.state, State::Waiting))
        else {
            return Ok(None);
        };
        let allowed = decision == Decision::Allow;
        inner.records[at].state = if allowed {
            State::Applying
        } else {
            answered(Outcome::Declined, "Declined. Nothing was changed.".into())
        };
        let record = inner.records[at].clone();
        if let Err(error) = self.save(&mut inner) {
            if allowed {
                inner.records[at].state = State::Waiting;
                return Err(format!(
                    "Nothing was applied: your answer could not be saved ({error}). The card stays; answer it again."
                ));
            }
            crate::unsaved::say("the declined proposal", error);
        }
        Ok(Some(record))
    }

    fn finish(&self, id: &str, outcome: Outcome, text: String) {
        let Ok(mut inner) = self.lock() else { return };
        if let Some(record) = inner.records.iter_mut().find(|r| r.id == id) {
            record.state = answered(outcome, text);
        }
        if let Err(error) = self.save(&mut inner) {
            crate::unsaved::say("the answered proposal", error);
        }
    }

    fn remove(&self, id: &str) {
        let Ok(mut inner) = self.lock() else { return };
        inner.records.retain(|r| r.id != id);
        // Gone from memory either way, so it is not told again by this
        // process. A save that failed is owed (`settle`).
        if let Err(error) = self.save(&mut inner) {
            crate::unsaved::say("the delivered proposal", error);
        }
    }

    /// Give an answered proposal its next `send` generation: a turn id the
    /// chat's record does not hold. Saved before anything is sent under it.
    fn resend(&self, id: &str) -> Result<(), String> {
        let mut inner = self.lock()?;
        let Some(at) = inner.records.iter().position(|r| r.id == id) else {
            return Ok(());
        };
        let State::Answered { send, .. } = &mut inner.records[at].state else {
            return Ok(());
        };
        *send += 1;
        if let Err(error) = self.save(&mut inner) {
            if let State::Answered { send, .. } = &mut inner.records[at].state {
                *send -= 1;
            }
            return Err(error);
        }
        Ok(())
    }

    fn chat_lock(&self, chat_key: &str) -> Arc<Mutex<()>> {
        let mut chats = self.chats.lock().unwrap_or_else(|e| e.into_inner());
        chats.entry(chat_key.to_string()).or_default().clone()
    }

    fn record(&self, id: &str) -> Option<Record> {
        let inner = self.lock().ok()?;
        inner.records.iter().find(|r| r.id == id).cloned()
    }

    /// Run `clear`, the `/clear` of `chat_key`. An outcome this server handed
    /// that chat and has no evidence of is thrown away with its queue and
    /// counts as told; one not yet sent is still owed, and a card still
    /// waiting stays. Nothing of this chat's is sent in between, so the
    /// dropped message is never read there as lost and sent again.
    ///
    /// A chat with nothing stored here waits for nobody: only its own agent
    /// can raise a proposal for it. Another chat's delivery is never waited
    /// for.
    pub fn clearing(
        &self,
        chat_key: &str,
        clear: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let stored = || match self.lock() {
            Ok(inner) => inner
                .records
                .iter()
                .filter(|r| r.chat_key == chat_key)
                .cloned()
                .collect(),
            // Nothing is queued from a store that was never read.
            Err(_) => Vec::new(),
        };
        if stored().is_empty() {
            return clear();
        }
        let chat = self.chat_lock(chat_key);
        let _own = chat.lock().map_err(|e| e.to_string())?;
        clear()?;
        for record in stored() {
            let handed = record.turn().is_some_and(|turn| {
                self.delivering
                    .lock()
                    .is_ok_and(|mut delivering| delivering.handed.remove(&turn).is_some())
            });
            if handed {
                self.remove(&record.id);
            }
        }
        Ok(())
    }
}

fn answered(outcome: Outcome, text: String) -> State {
    State::Answered {
        outcome,
        text,
        answered_at: crate::agent_usage::now_ms(),
        send: 0,
    }
}

fn unconfirmed_text() -> String {
    "Approved, but OctiqFlow stopped before it recorded the result, so whether it was applied is not known. Check what is there now before proposing it again.".into()
}

/// Make the proposal `action` asks for, putting it to the person with `ask`.
/// The one body behind an ordinary chat's card, a review chat's stored one,
/// and the later apply of it. `card_every_change` is set for the last two: a
/// change of model and effort alone, saved with no card elsewhere, waits on
/// one there, and a late Allow is compared with it like any other.
pub(crate) async fn run<A, F>(
    svc: &Services,
    chat_key: &str,
    action: Action,
    args: Value,
    today: &str,
    card_every_change: bool,
    ask: A,
) -> Result<Value, Refusal>
where
    A: FnOnce(Request) -> F,
    F: Future<Output = Answer>,
{
    let bad = |error: serde_json::Error| {
        Refusal::new(
            ReasonClass::Validation,
            format!("Those arguments are not valid: {error}"),
        )
    };
    let team = svc.handovers.team.clone();
    if action.is_curation() {
        let (me, members) = crate::team::identity(&team, chat_key, None)
            .map_err(|error| Refusal::new(ReasonClass::ScopeRefused, error))?;
        return match action {
            Action::Lessons => {
                crate::memory_lessons::propose(
                    &crate::memory_vault::Vault::profile(),
                    chat_key,
                    &me,
                    &members,
                    serde_json::from_value(args).map_err(bad)?,
                    ask,
                )
                .await
            }
            Action::Archive => {
                crate::memory_archive::propose(
                    &crate::memory_vault::Vault::profile(),
                    chat_key,
                    &me,
                    &members,
                    serde_json::from_value(args).map_err(bad)?,
                    today,
                    ask,
                )
                .await
            }
            _ => {
                let home = crate::paths::home_dir().ok_or_else(|| {
                    Refusal::new(
                        ReasonClass::Other,
                        "This machine has no home folder to keep skills in.",
                    )
                })?;
                crate::skill_propose::propose(
                    &home,
                    chat_key,
                    serde_json::from_value(args).map_err(bad)?,
                    ask,
                )
                .await
            }
        };
    }

    use crate::team_tools::{Kind, Roster};
    let mut roster = Roster::read(
        &team,
        crate::workspaces::list_workspaces_impl(&svc.workspaces)?,
    )?;
    roster.card_every_change = card_every_change;
    match action {
        // Not while anything of its is in progress: a task, a run one of its
        // chats coordinates, a turn in flight in one. Asked before the card,
        // and again in the one step that removes it (`agent_work::Departure`).
        Action::Delete => {
            let gone = crate::team_tools::propose_delete_when(
                &roster,
                &team,
                chat_key,
                serde_json::from_value(args).map_err(bad)?,
                &crate::orchestration::agent_work::Departure {
                    store: &svc.orchestrations,
                    chats: &svc.chats,
                },
                ask,
            )
            .await?;
            crate::bus::emit("team-changed", json!({ "id": gone.id, "removed": true }));
            Ok(crate::team_tools::deleted_text(&roster, &gone))
        }
        // A team is a change to the roster like any other: the same callers,
        // the same card. It moves membership only.
        Action::TeamCreate | Action::TeamUpdate => {
            let (saved, change) = if action == Action::TeamCreate {
                crate::team_tools::propose_team_create(
                    &roster,
                    &team,
                    chat_key,
                    serde_json::from_value(args).map_err(bad)?,
                    ask,
                )
                .await?
            } else {
                crate::team_tools::propose_team_update(
                    &roster,
                    &team,
                    chat_key,
                    serde_json::from_value(args).map_err(bad)?,
                    ask,
                )
                .await?
            };
            crate::bus::emit("team-changed", json!({ "team": saved.id }));
            Ok(crate::team_tools::team_saved_text(&saved, &change))
        }
        Action::Policy => {
            let saved = crate::team_tools::propose_policy(
                &roster,
                &team,
                chat_key,
                serde_json::from_value(args).map_err(bad)?,
                ask,
            )
            .await?;
            crate::bus::emit("team-changed", json!({ "policy": true }));
            Ok(crate::team_tools::policy_saved_text(&saved))
        }
        Action::UpdateMany => {
            let saved = crate::team_tools::propose_many(
                &roster,
                &team,
                chat_key,
                serde_json::from_value(args).map_err(bad)?,
                ask,
            )
            .await?;
            let mut value = crate::team_tools::many_saved_text(&roster, &saved);
            let errors: Vec<String> = saved
                .agents
                .iter()
                .filter_map(crate::team_tools::settle)
                .collect();
            if let (false, Some(object)) = (errors.is_empty(), value.as_object_mut()) {
                object.insert("memoryError".into(), Value::String(errors.join("; ")));
            }
            Ok(value)
        }
        _ => {
            let kind = if action == Action::Register {
                Kind::Register
            } else {
                Kind::Update
            };
            let saved = crate::team_tools::propose(
                &roster,
                &team,
                chat_key,
                kind,
                serde_json::from_value(args).map_err(bad)?,
                ask,
            )
            .await?;
            let mut value = crate::team_tools::saved_text(&roster, kind, &saved);
            if let (Some(error), Some(object)) =
                (crate::team_tools::settle(&saved), value.as_object_mut())
            {
                object.insert("memoryError".into(), Value::String(error));
            }
            Ok(value)
        }
    }
}

/// An agent's proposal. In a weekly review chat it is stored and answered
/// `pending`; everywhere else the call waits for the card, as ever.
pub(crate) async fn propose(
    svc: &Services,
    chat_key: &str,
    action: Action,
    args: Value,
) -> Result<Value, Refusal> {
    let today = LocalNow::system().date();
    // A review record that cannot be read leaves the ordinary card, for
    // every change: this may be a review chat, so none is saved without one.
    let (lead, unknown) =
        match crate::weekly_review::review_lead(&svc.proposals.reviews(), chat_key) {
            Ok(lead) => (lead, false),
            Err(error) => {
                eprintln!("[proposals] {chat_key}: {error}");
                (None, true)
            }
        };
    match lead {
        Some(lead) => raise(svc, lead, chat_key, action, args, today).await,
        None => {
            let ask = crate::permission::ask;
            run(svc, chat_key, action, args, &today, unknown, ask).await
        }
    }
}

async fn raise(
    svc: &Services,
    lead_id: String,
    chat_key: &str,
    action: Action,
    args: Value,
    today: String,
) -> Result<Value, Refusal> {
    let slot: Mutex<Option<Request>> = Mutex::new(None);
    let refused = run(
        svc,
        chat_key,
        action,
        args.clone(),
        &today,
        true,
        |request| {
            if let Ok(mut slot) = slot.lock() {
                *slot = Some(request);
            }
            std::future::ready(Answer {
                decision: "deny",
                reason: String::new(),
            })
        },
    )
    .await;
    // Refused before any card: that refusal is the answer.
    let Some(request) = slot.into_inner().ok().flatten() else {
        return refused;
    };
    let members = crate::team::identity(&svc.handovers.team, chat_key, None)
        .map(|(_, members)| members)
        .map_err(|error| Refusal::new(ReasonClass::ScopeRefused, error))?;
    let under_lead = request
        .targets
        .iter()
        .filter(|target| crate::team::in_subtree(&members, &lead_id, target))
        .cloned()
        .collect();
    let record = Record {
        id: format!("{ID_PREFIX}{}", uuid::Uuid::new_v4()),
        chat_key: chat_key.to_owned(),
        lead_id,
        action,
        args,
        today,
        tool_name: request.tool_name.unwrap_or_default(),
        card: request.tool_input.unwrap_or_default(),
        basis: request.basis,
        under_lead,
        created_at: crate::agent_usage::now_ms(),
        origin: svc.chats.question_origin(chat_key, None, None).ok(),
        state: State::Waiting,
    };
    let (record, new) = svc.proposals.add(record).map_err(|error| {
        Refusal::new(
            ReasonClass::Other,
            format!(
                "The proposal could not be saved, so no card is shown and nothing changed: {error}"
            ),
        )
    })?;
    if new {
        crate::bus::emit("permission-ask", record.asked());
        crate::push::notify_chat(Some(chat_key), "permission", record.label());
    }
    Ok(json!({
        "status": "pending",
        "proposal": record.id,
        "text": "Waiting for the person: this proposal is now a card in this chat, and nothing has changed yet. Their answer will arrive in this chat as a new message. Do not propose it again, and do not wait for it.",
    }))
}

/// The person's answer to a stored card, from their socket. False when there
/// was nothing left to answer.
pub(crate) fn decide(svc: &Services, id: &str, decision: Decision) -> Result<bool, String> {
    if decision == Decision::Abstain {
        return Ok(false);
    }
    let Some(chat_id) = svc.proposals.chat_of(id)? else {
        return Ok(false);
    };
    #[cfg(test)]
    crate::test_hook::reach("decide.read");
    // Asked next to taking the answer: a card outlives the page that drew it,
    // and its chat may be gone since. The errors are what the card says.
    let unknown = |why: String| format!("Nothing was applied: {why}.");
    if !crate::chat_index::has_row(&chat_id).map_err(unknown)? {
        // No `permission-expired` here: the page it was pressed on keeps the
        // card long enough to say why.
        svc.proposals.remove(id);
        return Err("The chat this card belongs to was permanently deleted, so nothing was applied. The card is removed.".into());
    }
    if !crate::chat_index::listed(&chat_id).map_err(unknown)? {
        return Err("The chat this card belongs to is in the trash, so nothing was applied. Restore the chat to answer.".into());
    }
    // A trashing that lands after this check and before the answer is taken is
    // accepted, as for the roster and the vault in `apply`: the person's Allow
    // came first, and the window is one call.
    let Some(record) = svc.proposals.take(id, decision)? else {
        return Ok(false);
    };
    crate::bus::emit("permission-expired", json!({ "id": id }));
    if decision == Decision::Allow {
        let (outcome, text) = apply(svc, &record);
        svc.proposals.finish(id, outcome, text);
    }
    Ok(true)
}

/// Apply an allowed proposal, checked against what is there now.
fn apply(svc: &Services, record: &Record) -> (Outcome, String) {
    let stale = |why: String| {
        (
            Outcome::Stale,
            format!("Approved, but refused as stale, so nothing was written. {why}"),
        )
    };
    let authority = crate::team::Authority {
        chat_key: record.chat_key.clone(),
        lead_id: record.lead_id.clone(),
        under_lead: record.under_lead.clone(),
    };
    // Asked here for every action, and again by each roster write in the
    // `LOCK` section that saves (`team::under`). A skill, Lessons or an
    // archive is written outside the roster: a roster move that lands between
    // this check and that write counts as after the person's Allow, and no
    // lock is held across the vault or the skills folder for it.
    if let Err(why) = crate::team::authority_holds(&svc.handovers.team, &authority) {
        return stale(why);
    }

    // Whether the card was reached, and whether it came out the same.
    let same: Mutex<Option<bool>> = Mutex::new(None);
    let ask = |request: Request| {
        let matches = request.tool_name.as_deref() == Some(record.tool_name.as_str())
            && request.tool_input.as_ref() == Some(&record.card)
            && request.basis == record.basis;
        if let Ok(mut same) = same.lock() {
            *same = Some(matches);
        }
        #[cfg(test)]
        crate::test_hook::reach("apply.compared");
        std::future::ready(Answer {
            decision: if matches { "allow" } else { "deny" },
            reason: String::new(),
        })
    };
    // Its only await is the answer above, which is ready, so it finishes in
    // one poll on the thread that answered.
    let (result, unauthorised) = crate::team::under(authority, || {
        run(
            svc,
            &record.chat_key,
            record.action,
            record.args.clone(),
            &record.today,
            true,
            ask,
        )
        .now_or_never()
    });
    let same = same.lock().ok().and_then(|same| *same);
    match result {
        Some(Ok(value)) => (Outcome::Saved, saved_text(value)),
        _ if unauthorised.is_some() => stale(unauthorised.unwrap_or_default().into()),
        _ if same == Some(false) => stale(
            "What the card showed has changed since it was proposed. Read what is there now and propose again.".into(),
        ),
        Some(Err(refusal))
            if same.is_none()
                || refusal.message == crate::memory_vault::VAULT_CHANGED
                || crate::skill_propose::changed_while_up(&refusal.message) =>
        {
            stale(refusal.message)
        }
        Some(Err(refusal)) => (
            Outcome::Failed,
            format!("Approved, but it did not complete: {}", refusal.message),
        ),
        None => (Outcome::Unconfirmed, unconfirmed_text()),
    }
}

/// The saved answer as the lead reads it: what an ordinary call returns, less
/// the write's receipt and the text the card already showed.
fn saved_text(mut value: Value) -> String {
    let mut text = String::from("Approved and saved.");
    if let Some(object) = value.as_object_mut() {
        object.remove("receipt");
        object.remove("lessons");
        // A list's agents, whole, can be longer than a message: their names.
        if let Some(Value::Array(agents)) = object.remove("agents") {
            let names = agents.iter().map(|a| a["name"].clone()).collect();
            object.insert("updated".into(), Value::Array(names));
        }
        object.remove("status");
        if let Some(said) = object.remove("text").as_ref().and_then(Value::as_str) {
            text = said.to_owned();
        }
        if !object.is_empty() {
            text.push_str(&format!("\n{value}"));
        }
    }
    text
}

/// Tell each lead how its answered proposals ended, and drop the proposals of
/// chats that are gone for good. Run every few seconds.
pub(crate) fn deliver(svc: &Services) {
    let Ok(_pass) = svc.proposals.passing.lock() else {
        return;
    };
    let records = match svc.proposals.lock() {
        Ok(inner) => inner.records.clone(),
        Err(why) => return svc.proposals.say_unreadable(&why),
    };
    svc.proposals
        .told_unreadable
        .store(false, Ordering::Relaxed);
    if records.is_empty() {
        return;
    }
    let Ok(listed) = crate::chat_index::listed_ids() else {
        return;
    };
    for record in records {
        if matches!(record.state, State::Applying) {
            continue;
        }
        // Trashed: kept, for a restore. Purged: nobody to answer or tell.
        if !listed.contains(record.chat_id()) {
            if let Ok(false) = crate::chat_index::has_row(record.chat_id()) {
                svc.proposals.remove(&record.id);
                crate::bus::emit("permission-expired", json!({ "id": record.id }));
            }
            continue;
        }
        // Nothing of this chat's is sent while its `/clear` runs, and what
        // was read before one is read again.
        let chat = svc.proposals.chat_lock(&record.chat_key);
        let Ok(_own) = chat.lock() else {
            continue;
        };
        let Some(record) = svc.proposals.record(&record.id) else {
            continue;
        };
        let Some(turn) = record.turn() else {
            continue;
        };
        if svc.proposals.delivering.lock().map_or(true, |delivering| {
            delivering
                .after
                .get(&record.id)
                .is_some_and(|after| Instant::now() < *after)
        }) {
            continue;
        }
        if let Err(why) = tell(svc, &record, &turn) {
            eprintln!("[proposals] {} not delivered yet: {why}", record.id);
            if let Ok(mut delivering) = svc.proposals.delivering.lock() {
                delivering
                    .after
                    .insert(record.id.clone(), Instant::now() + RETRY_DELIVERY);
            }
        }
    }
}

/// One answered proposal's turn in a pass. An error is tried again later.
///
/// The proposal is settled on the record saying its message left for the agent,
/// or that the person took it back, and on nothing else: not an empty queue,
/// and not the answer of the call that sent it.
fn tell(svc: &Services, record: &Record, turn: &str) -> Result<(), String> {
    let proposals = &svc.proposals;
    let delivering = || proposals.delivering.lock().map_err(|e| e.to_string());
    let read = |here: bool| -> Result<Option<TurnRecord>, String> {
        let here = here.then_some(turn);
        let turns = crate::agent_chat::host_turn_records(&svc.chats, &record.chat_key, turn, here)?;
        Ok(turns.get(turn).copied())
    };
    let here = delivering()?.handed.contains_key(turn);
    let mut fate = read(here)?;
    if fate.is_none() {
        match hand_over(svc, record, turn, &told_as(record))? {
            // Written, queued, or a process started that may still be holding
            // it: the record says which.
            Woken::Handed | Woken::Queued => {
                delivering()?.handed.insert(turn.to_string(), None);
                fate = read(true)?;
            }
            // Not listed. A trashed chat is kept for a restore.
            Woken::Gone => {
                if let Ok(false) = crate::chat_index::has_row(record.chat_id()) {
                    proposals.remove(&record.id);
                }
                return Ok(());
            }
            Woken::Later(why) => return Err(why),
        }
    }
    #[cfg(test)]
    crate::test_hook::reach("tell.read");
    match fate {
        None => {}
        Some(TurnRecord::Waiting) => {
            if let Some(since) = delivering()?.handed.get_mut(turn) {
                *since = None;
            }
        }
        Some(TurnRecord::Reached | TurnRecord::TakenBack) => {
            delivering()?.handed.remove(turn);
            proposals.remove(&record.id);
        }
        // Sent again once, when the line is overdue. A second send whose line
        // never comes either is held, not repeated: a restart or `/clear`
        // ends it.
        Some(TurnRecord::InTransit) => {
            let mut delivering = delivering()?;
            let since = *delivering
                .handed
                .entry(turn.to_string())
                .or_default()
                .get_or_insert_with(Instant::now);
            if since.elapsed() >= IN_TRANSIT_LIMIT && !delivering.repeated.contains(&record.id) {
                proposals.resend(&record.id)?;
                delivering.repeated.insert(record.id.clone());
                delivering.handed.remove(turn);
            }
        }
        Some(TurnRecord::Lost | TurnRecord::EnvelopeOnly) => {
            proposals.resend(&record.id)?;
            if delivering()?.handed.remove(turn).is_some() {
                return Err("the message was dropped before the agent had it".into());
            }
        }
    }
    Ok(())
}

/// What the lead's chat is told about an answered proposal.
fn told_as(record: &Record) -> String {
    let State::Answered { text, send, .. } = &record.state else {
        return String::new();
    };
    let again = if *send > 0 { REPEATED } else { "" };
    format!(
        "[OctiqFlow] The person's answer to your proposal {} ({}):\n{text}{again}",
        record.id,
        record.label()
    )
}

/// Added to a message sent again, which the lead may already have read.
const REPEATED: &str =
    "\n(This may repeat an earlier message about the same proposal. Nothing was applied twice.)";

/// Wake the lead's chat with `message`: the host's ordinary path, and for a
/// chat this server has not run, from the settings saved with the proposal.
fn hand_over(svc: &Services, record: &Record, turn: &str, message: &str) -> Result<Woken, String> {
    let woken = crate::agent_chat::wake_chat(&svc.chats, &record.chat_key, turn, message)?;
    match (&woken, &record.origin) {
        (Woken::Later(_), Some(origin)) if !svc.chats.has_run(&record.chat_key) => {
            crate::agent_chat::resume_saved(svc.chats.clone(), origin, message.into(), turn.into())
                .map(|()| Woken::Handed)
        }
        _ => Ok(woken),
    }
}

#[cfg(test)]
mod tests;
