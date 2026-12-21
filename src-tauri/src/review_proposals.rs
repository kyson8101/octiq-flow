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
//! - delivered, the record not yet removed: the chat's record holds the turn
//!   id (`host_turns`), so it is removed and not sent again;
//! - a Deny whose save failed, then a restart: the card is back, and nothing
//!   was written either way.
//!
//! Only the person's socket answers (`permission_decide`). No agent hook
//! answers or lists a proposal, and workers and room seats are refused before
//! a card exists, as before.
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use futures_util::FutureExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::agent_chat::{HostTurn, QuestionOrigin, Woken};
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
    /// Turns this process handed over.
    handed: HashSet<String>,
    after: HashMap<String, Instant>,
}

pub const OWED: &str = "the answered proposals";

pub struct Proposals {
    path: PathBuf,
    inner: Mutex<Inner>,
    delivering: Mutex<Delivering>,
}

impl Proposals {
    /// The store in `profile`, read on first use.
    pub fn at(profile: PathBuf) -> Self {
        Self {
            path: profile.join(FILE),
            inner: Mutex::default(),
            delivering: Mutex::default(),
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
    /// store that cannot be read answers none.
    pub fn waiting_in(&self, chat_key: &str) -> usize {
        self.lock().map_or(0, |inner| {
            inner
                .records
                .iter()
                .filter(|r| r.chat_key == chat_key && matches!(r.state, State::Waiting))
                .count()
        })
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
        // Behind on failure, and written again: after a restart the chat's
        // record still says it was told.
        let _ = self.save(&mut inner);
    }

    fn resend(&self, id: &str) {
        let Ok(mut inner) = self.lock() else { return };
        if let Some(record) = inner.records.iter_mut().find(|r| r.id == id) {
            if let State::Answered { send, .. } = &mut record.state {
                *send += 1;
            }
        }
        let _ = self.save(&mut inner);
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
/// and the later apply of it.
pub(crate) async fn run<A, F>(
    svc: &Services,
    chat_key: &str,
    action: Action,
    args: Value,
    today: &str,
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
    let roster = Roster::read(
        &team,
        crate::workspaces::list_workspaces_impl(&svc.workspaces)?,
    )?;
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
    // A review record that cannot be read leaves the ordinary card.
    let lead = crate::weekly_review::review_lead(&svc.proposals.reviews(), chat_key)
        .ok()
        .flatten();
    match lead {
        Some(lead) => raise(svc, lead, chat_key, action, args, today).await,
        None => run(svc, chat_key, action, args, &today, crate::permission::ask).await,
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
    let refused = run(svc, chat_key, action, args.clone(), &today, |request| {
        if let Ok(mut slot) = slot.lock() {
            *slot = Some(request);
        }
        std::future::ready(Answer {
            decision: "deny",
            reason: String::new(),
        })
    })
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
    let lead = crate::team::identity(&svc.handovers.team, &record.chat_key, None);
    let members = match lead {
        Ok((me, members)) if me.id == record.lead_id && me.reports_to.is_none() => members,
        Ok(_) => return stale("This chat's agent is no longer the lead that proposed it.".into()),
        Err(error) => return stale(format!("The lead that proposed it is not there: {error}")),
    };
    if record
        .under_lead
        .iter()
        .any(|target| !crate::team::in_subtree(&members, &record.lead_id, target))
    {
        return stale("An agent it changes is no longer under the lead that proposed it.".into());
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
        std::future::ready(Answer {
            decision: if matches { "allow" } else { "deny" },
            reason: String::new(),
        })
    };
    // Its only await is the answer above, which is ready, so it finishes in
    // one poll on the thread that answered.
    let result = run(
        svc,
        &record.chat_key,
        record.action,
        record.args.clone(),
        &record.today,
        ask,
    )
    .now_or_never();
    let same = same.lock().ok().and_then(|same| *same);
    match result {
        Some(Ok(value)) => (Outcome::Saved, saved_text(value)),
        _ if same == Some(false) => stale(
            "What the card showed has changed since it was proposed. Read what is there now and propose again.".into(),
        ),
        Some(Err(refusal)) if same.is_none() => stale(refusal.message),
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

/// Tell each lead how its answered proposals ended, once each, and drop the
/// proposals of chats that are gone for good. Run every few seconds.
pub(crate) fn deliver(svc: &Services) {
    let records = match svc.proposals.lock() {
        Ok(inner) => inner.records.clone(),
        Err(_) => return,
    };
    if records.is_empty() {
        return;
    }
    let Ok(listed) = crate::chat_index::listed_ids() else {
        return;
    };
    let Ok(mut delivering) = svc.proposals.delivering.lock() else {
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
        let State::Answered {
            text,
            answered_at,
            send,
            ..
        } = &record.state
        else {
            continue;
        };
        let turn = format!("{TURN}{}-{answered_at}-{send}", record.id);
        if delivering
            .after
            .get(&record.id)
            .is_some_and(|after| Instant::now() < *after)
        {
            continue;
        }
        let here = delivering.handed.contains(&turn).then_some(turn.as_str());
        let fate = match crate::agent_chat::host_turns(&svc.chats, &record.chat_key, &turn, here) {
            Ok(turns) => turns.get(&turn).copied(),
            // Uncertain is never "not told".
            Err(error) => {
                eprintln!("[proposals] {}: {error}", record.id);
                delivering
                    .after
                    .insert(record.id.clone(), Instant::now() + RETRY_DELIVERY);
                continue;
            }
        };
        match fate {
            // Still queued behind a running turn: kept until it leaves.
            Some(HostTurn::Handed)
                if crate::agent_chat::turn_is_queued(&svc.chats, &record.chat_key, &turn) => {}
            Some(HostTurn::Handed) => svc.proposals.remove(&record.id),
            // Taken back by the person here: told once. Gone without this
            // process having sent it: a queue a stopped server held.
            Some(HostTurn::Gone) if delivering.handed.contains(&turn) => {
                svc.proposals.remove(&record.id)
            }
            Some(HostTurn::Gone) => svc.proposals.resend(&record.id),
            None => {
                let message = format!(
                    "[OctiqFlow] The person's answer to your proposal {} ({}):\n{text}",
                    record.id,
                    record.label()
                );
                match hand_over(svc, &record, &turn, &message) {
                    Ok(Woken::Handed) => {
                        delivering.handed.insert(turn);
                    }
                    Ok(Woken::Gone) => svc.proposals.remove(&record.id),
                    Ok(Woken::Later(why)) | Err(why) => {
                        eprintln!("[proposals] {} not delivered yet: {why}", record.id);
                        delivering
                            .after
                            .insert(record.id.clone(), Instant::now() + RETRY_DELIVERY);
                    }
                }
            }
        }
    }
}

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
