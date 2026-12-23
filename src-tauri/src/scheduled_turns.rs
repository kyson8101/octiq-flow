//! One-shot turns an agent scheduled for its own chat.
//!
//! The server keeps them, not the agent's session: the idle reaper and a
//! restart end a session, and a schedule held there dies with it. An entry
//! holds the words and the time, and NO launch settings. What the turn runs
//! as is read from the chat's record when it is delivered
//! (`agent_chat::scheduled_delivery`), so a level the person lowered in
//! between is the level it gets. See `docs/agents/scheduled-turns.md`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The least and the most time ahead a turn may be scheduled. Both ends are
/// allowed.
pub(crate) const MIN_AHEAD_MS: i64 = 60 * 1000;
pub(crate) const MAX_AHEAD_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// How many turns of one chat may wait at once.
pub(crate) const MAX_PENDING: usize = 5;
/// The longest note, in characters.
pub(crate) const MAX_MESSAGE: usize = 4000;
/// How long a delivery that could not be made waits before the next try.
const RETRY_MS: i64 = 60 * 1000;
/// The start of the turn id a delivery sends under. It is also the receipt:
/// a chat whose record holds this id has had the turn.
pub(crate) const TURN_PREFIX: &str = "octiq-scheduled-";

/// Whether a line of a chat's record is a delivered scheduled turn: the host's
/// mark on its own envelope, or the schedule's turn id on the provider's echo
/// of it. Such a line has the provider's user role and is not the person's.
/// The words are never asked: an agent wrote them.
pub(crate) fn is_scheduled_line(event: &Value) -> bool {
    event["octiq_origin"] == ORIGIN
        || [&event["uuid"], &event["octiq_user_turn_id"]]
            .iter()
            .any(|id| id.as_str().is_some_and(|id| id.starts_with(TURN_PREFIX)))
}

/// Who a delivered scheduled turn's line speaks for, as history readers say it.
pub(crate) fn speaker(event: &Value) -> &'static str {
    let id = [
        &event["octiq_scheduled_turn"],
        &event["octiq_user_turn_id"],
        &event["uuid"],
    ]
    .iter()
    .find_map(|id| id.as_str()?.strip_prefix(TURN_PREFIX));
    match id {
        Some(id) if id.starts_with(MESSAGE_ID) => "Message from another chat",
        Some(id) if id.starts_with(REPLIES_ID) => "Answers from other chats",
        _ => "Scheduled turn",
    }
}

/// What `octiq_origin` says on a delivered scheduled turn.
pub(crate) const ORIGIN: &str = "scheduled";
/// This store, in the list of what still owes a save (`profile_status`).
pub(crate) const OWED: &str = "scheduled turns";
/// The event every page hears when a chat's pending turns change.
const EVENT: &str = "chat-scheduled";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Delivery {
    #[default]
    Scheduled,
    /// Written before the send, so a restart in the middle of one asks the
    /// chat's record what happened instead of sending again.
    Dispatching,
    /// Over, and kept only until its chat's record holds `Turn::notice`.
    /// Nothing is delivered, listed or counted for it.
    Over,
}

/// The line a turn that ended without reaching the agent owes its chat.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Notice {
    /// The event's `type`.
    pub kind: String,
    pub text: String,
}

/// A turn that carries words between two chats of the person's
/// (`agent_chat::chat_messages`), and not a note a chat left itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub(crate) enum Between {
    /// To a chat, from the agent of another, once the person allowed it.
    #[serde(rename_all = "camelCase")]
    Message {
        from_key: String,
        from_title: String,
    },
    /// Back to the chat that sent: due when every chat has answered, or at
    /// its `run_at` with what there is by then.
    Replies { chats: Vec<Asked> },
}

/// One chat that was messaged, and how that went.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Asked {
    pub key: String,
    pub title: String,
    /// The id of the turn that carries the message.
    pub turn_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<Reply>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "how", content = "text")]
pub(crate) enum Reply {
    /// The turn's closing words; none when it ended with nothing said.
    Answered(String),
    /// It never reached the agent.
    NotDelivered,
    /// The turn was stopped or failed; what it had said by then.
    CutShort(String),
}

/// The start of the id of a turn that carries a message from another chat.
/// Said by the id, so it is known when the entry is gone.
const MESSAGE_ID: &str = "msg-";
/// The same for the turn that brings the answers back.
const REPLIES_ID: &str = "replies-";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Turn {
    pub id: String,
    pub chat_key: String,
    /// Epoch milliseconds.
    pub run_at: i64,
    pub created_at: i64,
    pub message: String,
    pub created_by: String,
    #[serde(default)]
    delivery: Delivery,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    retry_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<Notice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub between: Option<Between>,
}

impl Turn {
    /// Words from one chat to another, to go at the next sweep.
    pub(crate) fn message(to: &str, from: (&str, &str), words: &str, now: i64) -> Self {
        Self::between(
            format!("{MESSAGE_ID}{}", uuid::Uuid::new_v4().simple()),
            to,
            now,
            now,
            words,
            Between::Message {
                from_key: from.0.into(),
                from_title: from.1.into(),
            },
        )
    }

    /// The answers of `chats`, back to `to`, at the latest at `by`.
    pub(crate) fn replies(to: &str, chats: Vec<Asked>, by: i64, now: i64) -> Self {
        let count = chats.len();
        Self::between(
            format!("{REPLIES_ID}{}", uuid::Uuid::new_v4().simple()),
            to,
            by,
            now,
            &format!(
                "Waiting for {count} chat{} to answer",
                if count == 1 { "" } else { "s" }
            ),
            Between::Replies { chats },
        )
    }

    fn between(id: String, to: &str, run_at: i64, now: i64, words: &str, between: Between) -> Self {
        Self {
            id,
            chat_key: to.into(),
            run_at,
            created_at: now,
            message: words.into(),
            created_by: "agent".into(),
            delivery: Delivery::Scheduled,
            retry_at: None,
            last_error: None,
            notice: None,
            between: Some(between),
        }
    }

    pub(crate) fn turn_id(&self) -> String {
        format!("{TURN_PREFIX}{}", self.id)
    }

    /// Whether a sweep at `now` has this one to deliver: its time has come, or
    /// a send of it was cut off before anyone heard how it went.
    fn due(&self, now: i64) -> bool {
        match self.delivery {
            Delivery::Dispatching => true,
            Delivery::Scheduled => self.run_at <= now && self.retry_at.is_none_or(|at| at <= now),
            Delivery::Over => false,
        }
    }

    /// Still to be delivered.
    fn pending(&self) -> bool {
        self.delivery != Delivery::Over
    }

    /// What a page is told about it.
    fn view(&self) -> Value {
        json!({
            "id": self.id,
            "chatKey": self.chat_key,
            "runAt": self.run_at,
            "message": self.message,
            "sending": self.delivery == Delivery::Dispatching,
            "lastError": self.last_error,
            "between": self.between,
        })
    }
}

/// What became of a cancel.
#[derive(Debug)]
pub(crate) struct Cancelled {
    /// Why the cancel is not on disk, when it is not. It holds in this
    /// process either way.
    pub unsaved: Option<String>,
}

#[derive(Default)]
struct State {
    turns: BTreeMap<String, Turn>,
    load_error: Option<String>,
    /// `turns` holds a change the file does not.
    owed: bool,
    /// Turn ids whose line this process wrote and could not confirm on the
    /// disk, so it sent nothing. Never saved: after a restart such a line is
    /// read as a receipt, since nothing says the send did not follow it.
    unsent: HashSet<String>,
    /// Ids the host sent a scheduled turn under besides its own, each with
    /// that turn's id (`reissued`). Never saved: only the process given the
    /// new id can echo it.
    reissued: HashMap<String, String>,
    /// When to look again for the answer to a message, by its entry id.
    look_after: HashMap<String, i64>,
    /// When to try an owed notice again, by entry id.
    notice_after: HashMap<String, i64>,
}

#[derive(Default)]
pub(crate) struct Store {
    path: Option<PathBuf>,
    state: Mutex<State>,
}

impl Store {
    pub(crate) fn load(path: PathBuf) -> Self {
        let mut state = State::default();
        let read = crate::profile::read(&path, |error| {
            format!("Cannot read saved scheduled turns: {error}")
        });
        match read {
            Ok(Some(bytes)) => match serde_json::from_slice::<BTreeMap<String, Turn>>(&bytes) {
                Ok(turns)
                    if turns.iter().all(|(id, turn)| {
                        id == &turn.id && !turn.chat_key.is_empty() && turn.run_at > 0
                    }) =>
                {
                    state.turns = turns;
                }
                Ok(_) => {
                    state.load_error = Some("Saved scheduled turns have an invalid shape".into())
                }
                Err(error) => {
                    state.load_error = Some(format!("Cannot read saved scheduled turns: {error}"))
                }
            },
            Ok(None) => {}
            Err(why) => state.load_error = Some(why),
        }
        Self {
            path: Some(path),
            state: Mutex::new(state),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn write(&self, turns: &BTreeMap<String, Turn>) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let bytes = serde_json::to_vec(turns).map_err(|e| e.to_string())?;
        if let Some(parent) = path.parent() {
            crate::profile::make_dir(parent)?;
        }
        let temp = path.with_extension("json.tmp");
        std::fs::write(&temp, bytes)
            .and_then(|()| std::fs::rename(&temp, path))
            .map_err(|error| crate::profile::write_error(path, error))
    }

    /// Write `next`, then keep it. A save that succeeds writes the whole
    /// schedule, so it also makes good a removal that was owed.
    fn save(&self, state: &mut State, next: BTreeMap<String, Turn>) -> Result<(), String> {
        self.write(&next)?;
        state.turns = next;
        state.owed = false;
        Ok(())
    }

    /// Keep `message` for `chat_key` until `run_at`. Nothing is kept unless it
    /// is on disk: a turn the agent was promised must survive a restart.
    pub(crate) fn schedule(
        &self,
        chat_key: &str,
        run_at: i64,
        message: &str,
        now: i64,
    ) -> Result<Turn, String> {
        let message = message.trim();
        if message.is_empty() {
            return Err("message must say what to do at that time.".into());
        }
        let length = message.chars().count();
        if length > MAX_MESSAGE {
            return Err(format!(
                "message is {length} characters; the limit is {MAX_MESSAGE}."
            ));
        }
        let ahead = run_at.saturating_sub(now);
        if ahead < MIN_AHEAD_MS {
            return Err("The time must be at least 60 seconds from now.".into());
        }
        if ahead > MAX_AHEAD_MS {
            return Err("The time must be at most 30 days from now.".into());
        }
        let turn = Turn {
            id: uuid::Uuid::new_v4().simple().to_string(),
            chat_key: chat_key.to_string(),
            run_at,
            created_at: now,
            message: message.to_string(),
            created_by: "agent".into(),
            delivery: Delivery::Scheduled,
            retry_at: None,
            last_error: None,
            notice: None,
            between: None,
        };
        let mut state = self.lock();
        if let Some(why) = &state.load_error {
            return Err(why.clone());
        }
        let pending = state
            .turns
            .values()
            .filter(|turn| turn.pending() && turn.between.is_none() && turn.chat_key == chat_key)
            .count();
        if pending >= MAX_PENDING {
            return Err(format!(
                "This chat already has {MAX_PENDING} scheduled turns. Cancel one first."
            ));
        }
        let mut next = state.turns.clone();
        next.insert(turn.id.clone(), turn.clone());
        self.save(&mut state, next)?;
        Self::announce(&state, chat_key);
        Ok(turn)
    }

    /// Keep a batch of messages and the turn that brings their answers back.
    /// One save: all of it is kept, or none.
    pub(crate) fn post(&self, turns: Vec<Turn>) -> Result<(), String> {
        let mut state = self.lock();
        if let Some(why) = &state.load_error {
            return Err(why.clone());
        }
        let keys: BTreeSet<String> = turns.iter().map(|turn| turn.chat_key.clone()).collect();
        let mut next = state.turns.clone();
        next.extend(turns.into_iter().map(|turn| (turn.id.clone(), turn)));
        self.save(&mut state, next)?;
        for key in &keys {
            Self::announce(&state, key);
        }
        Ok(())
    }

    /// Record what became of messages (`turn_id` and its reply) that the turn
    /// `id` waits for. With the last of them it is due at once. A save that
    /// fails is owed: a restart reads the same answers from the chats again.
    pub(crate) fn answered(&self, id: &str, replies: Vec<(String, Reply)>, now: i64) {
        let mut state = self.lock();
        for (turn_id, _) in &replies {
            state.look_after.remove(turn_id);
        }
        let Some(turn) = state.turns.get_mut(id).filter(|turn| turn.pending()) else {
            return;
        };
        let Some(Between::Replies { chats }) = &mut turn.between else {
            return;
        };
        for (turn_id, reply) in replies {
            if let Some(asked) = chats.iter_mut().find(|asked| asked.turn_id == turn_id) {
                asked.reply.get_or_insert(reply);
            }
        }
        let left = chats.iter().filter(|asked| asked.reply.is_none()).count();
        let of = chats.len();
        if left == 0 {
            turn.run_at = turn.run_at.min(now);
        }
        turn.message = format!("{} of {of} chats have answered", of - left);
        let key = turn.chat_key.clone();
        state.owed = self.write(&state.turns).is_err();
        Self::announce(&state, &key);
    }

    /// Whether the answer to the message `id` may be looked for at `now`.
    pub(crate) fn may_look(&self, id: &str, now: i64) -> bool {
        self.lock().look_after.get(id).is_none_or(|at| *at <= now)
    }

    pub(crate) fn look_after(&self, id: &str, at: i64) {
        self.lock().look_after.insert(id.to_string(), at);
    }

    /// Whether the turn under `turn_id` carries a message from another chat,
    /// under whatever id the host sent it.
    pub(crate) fn from_another_chat(&self, turn_id: &str) -> bool {
        self.sent_as(turn_id)
            .and_then(|id| Some(id.strip_prefix(TURN_PREFIX)?.starts_with(MESSAGE_ID)))
            .unwrap_or(false)
    }

    /// The scheduled turn sent under `turn_id`, by its own id.
    pub(crate) fn sent_as(&self, turn_id: &str) -> Option<String> {
        Self::turn_of(&self.lock(), turn_id)
    }

    /// The host is about to send `turn_id`'s words under `as_id` (a provider
    /// switch does). A scheduled turn stays one under the new id.
    pub(crate) fn reissued(&self, as_id: &str, turn_id: &str) {
        let mut state = self.lock();
        match Self::turn_of(&state, turn_id) {
            Some(turn) => state.reissued.insert(as_id.to_string(), turn),
            None => state.reissued.remove(as_id),
        };
    }

    /// Say on a provider's acknowledgement that its turn is one the agent
    /// scheduled, whatever id it went under. Readers take the speaker from
    /// this mark, so the line needs no knowledge of the ids.
    pub(crate) fn mark_echo(&self, event: &mut Value) {
        let Some(id) = event["octiq_user_turn_id"].as_str() else {
            return;
        };
        let Some(turn) = Self::turn_of(&self.lock(), id) else {
            return;
        };
        event["octiq_origin"] = ORIGIN.into();
        event["octiq_scheduled_turn"] = turn.into();
    }

    /// The scheduled turn that goes under `turn_id`, if one does.
    fn turn_of(state: &State, turn_id: &str) -> Option<String> {
        if turn_id.starts_with(TURN_PREFIX) {
            return Some(turn_id.to_string());
        }
        state.reissued.get(turn_id).cloned()
    }

    /// The turns waiting, of one chat or of all of them, soonest first.
    pub(crate) fn pending(&self, chat_key: Option<&str>) -> Result<Vec<Turn>, String> {
        let state = self.lock();
        if let Some(why) = &state.load_error {
            return Err(why.clone());
        }
        Ok(Self::of(&state, chat_key))
    }

    /// `pending` as a page is told it.
    pub(crate) fn views(&self) -> Result<Value, String> {
        Ok(Value::Array(
            self.pending(None)?.iter().map(Turn::view).collect(),
        ))
    }

    fn of(state: &State, chat_key: Option<&str>) -> Vec<Turn> {
        let mut turns: Vec<Turn> = state
            .turns
            .values()
            .filter(|turn| turn.pending() && chat_key.is_none_or(|key| turn.chat_key == key))
            .cloned()
            .collect();
        turns.sort_by(|a, b| (a.run_at, a.created_at, &a.id).cmp(&(b.run_at, b.created_at, &b.id)));
        turns
    }

    /// Said under the lock, so two changes reach a page in the order they
    /// were made.
    fn announce(state: &State, chat_key: &str) {
        let turns: Vec<Value> = Self::of(state, Some(chat_key))
            .iter()
            .map(Turn::view)
            .collect();
        crate::bus::emit(EVENT, &json!({ "chatKey": chat_key, "turns": turns }));
    }

    /// Cancel one turn of `chat_key`. It is gone from this process at once;
    /// a save that fails is owed, never a reason to keep the turn. `notice`
    /// is owed to the chat until its record holds it.
    pub(crate) fn cancel(
        &self,
        chat_key: &str,
        id: &str,
        notice: impl Fn(&Turn) -> Notice,
    ) -> Result<Cancelled, String> {
        let mut state = self.lock();
        if let Some(why) = &state.load_error {
            return Err(why.clone());
        }
        match state
            .turns
            .get(id)
            .filter(|turn| turn.pending() && turn.chat_key == chat_key)
        {
            None => return Err("This scheduled turn is not pending.".into()),
            Some(turn) if turn.delivery == Delivery::Dispatching => {
                return Err(
                    "This scheduled turn is being sent now and can no longer be cancelled.".into(),
                )
            }
            Some(_) => {}
        }
        Ok(self.end(&mut state, chat_key, |turn| turn.id == id, notice))
    }

    /// Cancel everything a chat that is ending has waiting, one being sent
    /// included: the send asks `active_dispatch` before it goes.
    pub(crate) fn cancel_chat(
        &self,
        chat_key: &str,
        notice: impl Fn(&Turn) -> Notice,
    ) -> Cancelled {
        let mut state = self.lock();
        self.end(&mut state, chat_key, |_| true, notice)
    }

    /// Take the turns `which` names off the schedule, each with the line it
    /// owes its chat, in one save.
    fn end(
        &self,
        state: &mut State,
        chat_key: &str,
        which: impl Fn(&Turn) -> bool,
        notice: impl Fn(&Turn) -> Notice,
    ) -> Cancelled {
        let mut turns = Self::of(state, Some(chat_key));
        turns.retain(|turn| which(turn));
        if turns.is_empty() {
            return Cancelled { unsaved: None };
        }
        for turn in &turns {
            if let Some(saved) = state.turns.get_mut(&turn.id) {
                saved.delivery = Delivery::Over;
                saved.notice = Some(notice(turn));
            }
        }
        let unsaved = self.write(&state.turns).err();
        state.owed = unsaved.is_some();
        Self::announce(state, chat_key);
        Cancelled { unsaved }
    }

    /// The turns of `chat_key` (or of every chat) whose line is still owed and
    /// due for a try at `now`.
    pub(crate) fn owed_notices(&self, chat_key: Option<&str>, now: i64) -> Vec<Turn> {
        let state = self.lock();
        state
            .turns
            .values()
            .filter(|turn| {
                !turn.pending()
                    && chat_key.is_none_or(|key| turn.chat_key == key)
                    && state.notice_after.get(&turn.id).is_none_or(|at| *at <= now)
            })
            .cloned()
            .collect()
    }

    /// The ended turn `id` still owes its chat a line.
    pub(crate) fn still_owed(&self, id: &str) -> bool {
        self.lock()
            .turns
            .get(id)
            .is_some_and(|turn| !turn.pending())
    }

    /// The chat's record holds the line, or there is no record to hold it.
    pub(crate) fn noticed(&self, id: &str) {
        let mut state = self.lock();
        state.notice_after.remove(id);
        if state.turns.get(id).is_none_or(Turn::pending) {
            return;
        }
        state.turns.remove(id);
        state.owed = self.write(&state.turns).is_err();
    }

    /// The line could not be written: try again later.
    pub(crate) fn notice_waits(&self, id: &str, now: i64) {
        self.lock()
            .notice_after
            .insert(id.to_string(), now + RETRY_MS);
    }

    /// Drop the lines owed to a history that is being removed (`/clear`).
    /// Saved first, so no restart writes one into the history after it.
    pub(crate) fn forget_notices(&self, chat_key: &str) -> Result<(), String> {
        let mut state = self.lock();
        let mut next = state.turns.clone();
        next.retain(|_, turn| turn.pending() || turn.chat_key != chat_key);
        if next.len() == state.turns.len() {
            return Ok(());
        }
        self.save(&mut state, next)
    }

    /// A line for this turn id is in the record and nothing was sent on it.
    pub(crate) fn hold_unsent(&self, turn_id: &str) {
        self.lock().unsent.insert(turn_id.to_string());
    }

    pub(crate) fn unsent(&self, turn_id: &str) -> bool {
        self.lock().unsent.contains(turn_id)
    }

    /// The line is confirmed on the disk: the send follows.
    pub(crate) fn receipt_made(&self, turn_id: &str) {
        self.lock().unsent.remove(turn_id);
    }

    /// Everything a sweep at `now` delivers, each marked as being sent before
    /// it is handed over. Nothing is handed over when that cannot be saved.
    pub(crate) fn claim_due(&self, now: i64) -> Result<Vec<Turn>, String> {
        let mut state = self.lock();
        if let Some(why) = &state.load_error {
            return Err(why.clone());
        }
        let due: Vec<String> = state
            .turns
            .values()
            .filter(|turn| turn.due(now))
            .map(|turn| turn.id.clone())
            .collect();
        if due.is_empty() {
            return Ok(Vec::new());
        }
        let mut next = state.turns.clone();
        let mut marked = Vec::new();
        for id in &due {
            if let Some(turn) = next.get_mut(id) {
                if turn.delivery == Delivery::Scheduled {
                    turn.delivery = Delivery::Dispatching;
                    marked.push(turn.chat_key.clone());
                }
            }
        }
        if !marked.is_empty() {
            self.save(&mut state, next)?;
            for key in &marked {
                Self::announce(&state, key);
            }
        }
        let mut claimed = Self::of(&state, None);
        claimed.retain(|turn| due.contains(&turn.id));
        Ok(claimed)
    }

    /// Whether this turn is being sent now and has not been cancelled.
    pub(crate) fn active_dispatch(&self, chat_key: &str, id: &str) -> bool {
        self.lock()
            .turns
            .get(id)
            .is_some_and(|turn| turn.chat_key == chat_key && turn.delivery == Delivery::Dispatching)
    }

    /// The delivery is over. A save that fails is owed: the file still says
    /// it is being sent, so a restart asks the chat's record and sends
    /// nothing twice.
    pub(crate) fn finish(&self, turn: &Turn) -> Option<String> {
        let mut state = self.lock();
        // One cancelled while it was being sent still owes its line.
        state.turns.get(&turn.id).filter(|turn| turn.pending())?;
        state.turns.remove(&turn.id);
        let unsaved = self.write(&state.turns).err();
        state.owed = unsaved.is_some();
        Self::announce(&state, &turn.chat_key);
        unsaved
    }

    /// The delivery is over and failed: the chat is owed `notice`. Nothing
    /// for a turn that was cancelled meanwhile.
    pub(crate) fn lose(&self, turn: &Turn, notice: Notice) -> Option<String> {
        let mut state = self.lock();
        self.end(
            &mut state,
            &turn.chat_key,
            |saved| saved.id == turn.id,
            |_| notice.clone(),
        )
        .unsaved
    }

    /// The turn could not be delivered yet. It waits again, with why.
    pub(crate) fn retry(&self, turn: &Turn, why: String, now: i64) {
        let mut state = self.lock();
        let Some(saved) = state.turns.get_mut(&turn.id).filter(|turn| turn.pending()) else {
            return;
        };
        saved.delivery = Delivery::Scheduled;
        saved.retry_at = Some(now + RETRY_MS);
        saved.last_error = Some(why);
        // A restart finds it being sent, or as it was: both try again.
        state.owed = self.write(&state.turns).is_err();
        Self::announce(&state, &turn.chat_key);
    }

    /// The chats with anything waiting.
    pub(crate) fn chats(&self) -> Vec<String> {
        let mut chats: Vec<String> = self
            .lock()
            .turns
            .values()
            .filter(|turn| turn.pending())
            .map(|turn| turn.chat_key.clone())
            .collect();
        chats.sort();
        chats.dedup();
        chats
    }

    pub(crate) fn owes(&self) -> bool {
        self.lock().owed
    }

    pub(crate) fn settle(&self) -> Result<(), String> {
        let mut state = self.lock();
        if state.owed {
            self.write(&state.turns)?;
            state.owed = false;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TestDir;

    const NOW: i64 = 1_800_000_000_000;

    fn store(dir: &TestDir) -> Store {
        Store::load(dir.join("scheduled-turns.json"))
    }

    fn said(_: &Turn) -> Notice {
        Notice {
            kind: "octiq_scheduled_turn_cancelled".into(),
            text: "cancelled".into(),
        }
    }

    fn at(store: &Store, ahead: i64) -> Result<Turn, String> {
        store.schedule("chat:a", NOW + ahead, "check the build", NOW)
    }

    #[test]
    fn the_time_is_between_60_seconds_and_30_days_ahead() {
        let dir = TestDir::new("scheduled-ahead");
        let store = store(&dir);
        assert!(at(&store, MIN_AHEAD_MS - 1).is_err());
        at(&store, MIN_AHEAD_MS).unwrap();
        at(&store, MAX_AHEAD_MS).unwrap();
        assert!(at(&store, MAX_AHEAD_MS + 1).is_err());
        assert_eq!(store.pending(None).unwrap().len(), 2);
    }

    #[test]
    fn a_chat_holds_five_and_the_next_is_refused_without_touching_another_chat() {
        let dir = TestDir::new("scheduled-count");
        let store = store(&dir);
        for _ in 0..MAX_PENDING {
            at(&store, MIN_AHEAD_MS).unwrap();
        }
        assert!(at(&store, MIN_AHEAD_MS).is_err());
        store
            .schedule("chat:b", NOW + MIN_AHEAD_MS, "another chat", NOW)
            .unwrap();
        assert_eq!(store.pending(Some("chat:a")).unwrap().len(), MAX_PENDING);
    }

    #[test]
    fn the_message_is_at_most_4000_characters_and_not_empty() {
        let dir = TestDir::new("scheduled-message");
        let store = store(&dir);
        let send = |message: &str| store.schedule("chat:a", NOW + MIN_AHEAD_MS, message, NOW);
        send(&"é".repeat(MAX_MESSAGE)).unwrap();
        assert!(send(&"é".repeat(MAX_MESSAGE + 1)).is_err());
        assert!(send("  \n ").is_err());
    }

    #[test]
    fn a_reload_keeps_the_turn_and_it_is_due_only_from_its_time() {
        let dir = TestDir::new("scheduled-reload");
        let turn = at(&store(&dir), MIN_AHEAD_MS).unwrap();
        let after = store(&dir);
        assert!(after.claim_due(turn.run_at - 1).unwrap().is_empty());
        let claimed = after.claim_due(turn.run_at).unwrap();
        assert_eq!(claimed.len(), 1);
        assert_eq!(claimed[0].message, "check the build");
    }

    /// The server died between marking and finishing: the next one hands the
    /// same turn over again, marked, so the delivery asks the record first.
    #[test]
    fn a_claim_survives_a_restart_until_it_is_finished() {
        let dir = TestDir::new("scheduled-claim");
        let turn = at(&store(&dir), MIN_AHEAD_MS).unwrap();
        store(&dir).claim_due(turn.run_at).unwrap();
        let after = store(&dir);
        assert!(after.active_dispatch("chat:a", &turn.id));
        let claimed = after.claim_due(NOW).unwrap();
        assert_eq!(claimed.len(), 1);
        assert_eq!(after.finish(&claimed[0]), None);
        assert!(store(&dir).pending(None).unwrap().is_empty());
    }

    #[test]
    fn a_retry_waits_before_it_is_due_again() {
        let dir = TestDir::new("scheduled-retry");
        let store = store(&dir);
        let turn = at(&store, MIN_AHEAD_MS).unwrap();
        let claimed = store.claim_due(turn.run_at).unwrap();
        store.retry(&claimed[0], "not now".into(), turn.run_at);
        assert!(!store.active_dispatch("chat:a", &turn.id));
        assert!(store
            .claim_due(turn.run_at + RETRY_MS - 1)
            .unwrap()
            .is_empty());
        assert_eq!(store.claim_due(turn.run_at + RETRY_MS).unwrap().len(), 1);
    }

    /// The line an ended turn owes outlives a restart, holds no place among the
    /// five, is never delivered, and a late answer of its send cannot revive or
    /// drop it.
    #[test]
    fn an_owed_notice_survives_a_restart_and_is_no_longer_a_turn() {
        let dir = TestDir::new("scheduled-notice");
        let first = store(&dir);
        let turn = at(&first, MIN_AHEAD_MS).unwrap();
        let claimed = first.claim_due(turn.run_at).unwrap();
        first.cancel_chat("chat:a", said);
        first.retry(&claimed[0], "late".into(), turn.run_at);
        assert_eq!(first.finish(&claimed[0]), None);

        let after = store(&dir);
        assert!(after.pending(None).unwrap().is_empty());
        assert!(after.chats().is_empty());
        assert!(after.claim_due(NOW + MAX_AHEAD_MS).unwrap().is_empty());
        for _ in 0..MAX_PENDING {
            at(&after, MIN_AHEAD_MS).unwrap();
        }
        let owed = after.owed_notices(None, NOW);
        assert_eq!(owed.len(), 1);
        after.notice_waits(&turn.id, NOW);
        assert!(after.owed_notices(None, NOW + RETRY_MS - 1).is_empty());
        assert_eq!(after.owed_notices(None, NOW + RETRY_MS).len(), 1);
        after.noticed(&turn.id);
        assert!(store(&dir).owed_notices(None, NOW).is_empty());
    }

    #[test]
    fn a_turn_being_sent_is_not_cancelled_one_at_a_time() {
        let dir = TestDir::new("scheduled-sending");
        let store = store(&dir);
        let turn = at(&store, MIN_AHEAD_MS).unwrap();
        assert!(store.cancel("chat:other", &turn.id, said).is_err());
        store.claim_due(turn.run_at).unwrap();
        assert!(store.cancel("chat:a", &turn.id, said).is_err());
        store.cancel_chat("chat:a", said);
        assert_eq!(store.owed_notices(None, turn.run_at).len(), 1);
        assert!(!store.active_dispatch("chat:a", &turn.id));
    }

    /// Save rules: a cancel happens and is owed; a new turn that cannot be
    /// saved is refused.
    #[cfg(unix)]
    #[test]
    fn a_cancel_does_not_wait_on_a_save_and_a_schedule_does() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TestDir::new("scheduled-unsaved");
        let store = store(&dir);
        let turn = at(&store, MIN_AHEAD_MS).unwrap();
        let mode =
            |mode| std::fs::set_permissions(&*dir, std::fs::Permissions::from_mode(mode)).unwrap();
        mode(0o500);
        let scheduled = at(&store, MIN_AHEAD_MS);
        let cancelled = store.cancel("chat:a", &turn.id, said).unwrap();
        let owes = store.owes();
        mode(0o700);
        assert!(scheduled.is_err());
        assert!(cancelled.unsaved.is_some());
        assert!(owes);
        assert!(store.pending(None).unwrap().is_empty());
        store.settle().unwrap();
        assert!(self::store(&dir).pending(None).unwrap().is_empty());
    }

    #[test]
    fn a_file_that_cannot_be_understood_is_never_taken_for_an_empty_one() {
        let dir = TestDir::new("scheduled-corrupt");
        std::fs::write(dir.join("scheduled-turns.json"), b"{not json").unwrap();
        let store = store(&dir);
        assert!(at(&store, MIN_AHEAD_MS).is_err());
        assert!(store.pending(None).is_err());
        assert_eq!(
            std::fs::read(dir.join("scheduled-turns.json")).unwrap(),
            b"{not json"
        );
    }
}
