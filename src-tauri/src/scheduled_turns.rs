//! One-shot turns an agent scheduled for its own chat.
//!
//! The server keeps them, not the agent's session: the idle reaper and a
//! restart end a session, and a schedule held there dies with it. An entry
//! holds the words and the time, and NO launch settings. What the turn runs
//! as is read from the chat's record when it is delivered
//! (`agent_chat::scheduled_delivery`), so a level the person lowered in
//! between is the level it gets. See `docs/agents/scheduled-turns.md`.

use std::collections::BTreeMap;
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
}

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
}

impl Turn {
    pub(crate) fn turn_id(&self) -> String {
        format!("{TURN_PREFIX}{}", self.id)
    }

    /// Whether a sweep at `now` has this one to deliver: its time has come, or
    /// a send of it was cut off before anyone heard how it went.
    fn due(&self, now: i64) -> bool {
        self.delivery == Delivery::Dispatching
            || (self.run_at <= now && self.retry_at.is_none_or(|at| at <= now))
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
        })
    }
}

/// What a cancel took off the schedule.
#[derive(Debug)]
pub(crate) struct Cancelled {
    pub turns: Vec<Turn>,
    /// Why the cancel is not on disk, when it is not. It holds in this
    /// process either way.
    pub unsaved: Option<String>,
}

#[derive(Default)]
struct State {
    turns: BTreeMap<String, Turn>,
    load_error: Option<String>,
    /// `turns` holds a removal the file does not.
    owed: bool,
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
        };
        let mut state = self.lock();
        if let Some(why) = &state.load_error {
            return Err(why.clone());
        }
        let pending = state
            .turns
            .values()
            .filter(|turn| turn.chat_key == chat_key)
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
            .filter(|turn| chat_key.is_none_or(|key| turn.chat_key == key))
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
    /// a save that fails is owed, never a reason to keep the turn.
    pub(crate) fn cancel(&self, chat_key: &str, id: &str) -> Result<Cancelled, String> {
        let mut state = self.lock();
        if let Some(why) = &state.load_error {
            return Err(why.clone());
        }
        match state.turns.get(id).filter(|turn| turn.chat_key == chat_key) {
            None => return Err("This scheduled turn is not pending.".into()),
            Some(turn) if turn.delivery == Delivery::Dispatching => {
                return Err(
                    "This scheduled turn is being sent now and can no longer be cancelled.".into(),
                )
            }
            Some(_) => {}
        }
        Ok(self.remove(&mut state, chat_key, |turn| turn.id == id))
    }

    /// Cancel everything a chat that is ending has waiting, one being sent
    /// included: the send asks `active_dispatch` before it goes.
    pub(crate) fn cancel_chat(&self, chat_key: &str) -> Cancelled {
        let mut state = self.lock();
        self.remove(&mut state, chat_key, |_| true)
    }

    fn remove(
        &self,
        state: &mut State,
        chat_key: &str,
        which: impl Fn(&Turn) -> bool,
    ) -> Cancelled {
        let mut turns = Self::of(state, Some(chat_key));
        turns.retain(|turn| which(turn));
        if turns.is_empty() {
            return Cancelled {
                turns,
                unsaved: None,
            };
        }
        for turn in &turns {
            state.turns.remove(&turn.id);
        }
        let unsaved = self.write(&state.turns).err();
        state.owed = unsaved.is_some();
        Self::announce(state, chat_key);
        Cancelled { turns, unsaved }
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
        state.turns.remove(&turn.id)?;
        let unsaved = self.write(&state.turns).err();
        state.owed = unsaved.is_some();
        Self::announce(&state, &turn.chat_key);
        unsaved
    }

    /// The turn could not be delivered yet. It waits again, with why.
    pub(crate) fn retry(&self, turn: &Turn, why: String, now: i64) {
        let mut state = self.lock();
        let Some(saved) = state.turns.get_mut(&turn.id) else {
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

    #[test]
    fn a_turn_being_sent_is_not_cancelled_one_at_a_time() {
        let dir = TestDir::new("scheduled-sending");
        let store = store(&dir);
        let turn = at(&store, MIN_AHEAD_MS).unwrap();
        assert!(store.cancel("chat:other", &turn.id).is_err());
        store.claim_due(turn.run_at).unwrap();
        assert!(store.cancel("chat:a", &turn.id).is_err());
        assert_eq!(store.cancel_chat("chat:a").turns.len(), 1);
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
        let cancelled = store.cancel("chat:a", &turn.id).unwrap();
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
