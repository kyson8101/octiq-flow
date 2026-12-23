//! Handing a due scheduled turn (`scheduled_turns.rs`) to its chat.
//!
//! The turn is sent like any message: a busy chat queues it, a chat with no
//! process is started from what the host records at that moment. It is never
//! a message of the person's: it answers no card and supersedes nothing.

use chrono::TimeZone;

use super::chat_messages::{between_text, collect_replies, MESSAGE_TAG, REPLIES_TAG};
use super::*;
use crate::scheduled_turns::{Between, Notice, Turn, TURN_PREFIX};
use crate::transcript::Held;
use crate::workspaces::WorkspaceState;

/// The first line of a delivered turn, which the page labels it by.
const TAG: &str = "[OctiqFlow scheduled turn]";
/// Under this much past its time a turn is not called late.
const LATE_MS: i64 = 60 * 1000;

/// How a delivery ended.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    /// The chat has it: never sent again.
    Sent,
    /// Over, and it did not reach the agent.
    Lost(String),
    /// It waits for another try.
    Later(String),
    /// There is no chat left to send to.
    Gone,
}

/// The roster brief a registered lead gets on every turn (`dispatch`).
pub(crate) type Brief<'a> = dyn Fn(&str, String) -> Result<String, String> + 'a;

/// One look at the schedule: drop what has nowhere to run, then deliver what
/// is due.
pub(crate) fn sweep_scheduled_turns(
    manager: &Arc<ChatManager>,
    projects: &WorkspaceState,
    brief: &Brief<'_>,
    now: i64,
) {
    say_owed(manager, None, now);
    for key in manager.scheduled.chats() {
        if folder_removed(&key) {
            cancel_scheduled_turns(manager, &key, "the chat's folder was removed");
        }
    }
    collect_replies(manager, now);
    let due = match manager.scheduled.claim_due(now) {
        Ok(due) => due,
        Err(why) => {
            eprintln!("[scheduled-turns] nothing sent: {why}");
            return;
        }
    };
    for turn in due {
        match deliver(manager, projects, brief, &turn, now) {
            Outcome::Sent => finish(manager, &turn),
            Outcome::Gone => finish(manager, &turn),
            Outcome::Lost(why) => {
                let notice = Notice {
                    kind: "octiq_scheduled_turn_failed".into(),
                    text: format!("{} was not delivered: {why}", named(&turn)),
                };
                if let Some(why) = manager.scheduled.lose(&turn, notice) {
                    crate::unsaved::say("the failed scheduled turn", why);
                }
                say_owed(manager, Some(&turn.chat_key), now);
            }
            Outcome::Later(why) => manager.scheduled.retry(&turn, why, now),
        }
    }
}

/// What `schedule_turn`, `schedule_list` and `schedule_cancel` do, for the
/// chat (`chat_key`) and process (`session_key`) a launch's capability
/// proved. Refused before anything is read or written: a worker, a room seat,
/// and a chat that is not in the list.
pub(crate) fn scheduled_turn_call(
    manager: &ChatManager,
    chat_key: &str,
    session_key: &str,
    action: &str,
    args: &Value,
    now: i64,
) -> Result<Value, crate::outcome::Refusal> {
    use crate::outcome::{ReasonClass, Refusal};
    let scope = |why: &str| Refusal::new(ReasonClass::ScopeRefused, why);
    let invalid = |why: String| Refusal::new(ReasonClass::Validation, why);
    // By durable identity, never by the task a chat happens to be on.
    if manager
        .orchestrations
        .is_worker_chat(chat_key)
        .map_err(&invalid)?
    {
        return Err(scope(
            "A worker cannot schedule a turn: its chat ends with its task. Ask your coordinator instead.",
        ));
    }
    if session_key != chat_key {
        return Err(scope(
            "Only the chat's own agent can schedule its turns, not an added agent.",
        ));
    }
    let listed = match chat_key.strip_prefix("chat:") {
        Some(id) => crate::chat_index::find(id)
            .map_err(&invalid)?
            .is_some_and(|row| row.deleted_at.is_none()),
        None => false,
    };
    if !listed {
        return Err(scope(
            "This chat is not in the chat list, so a turn could not be delivered to it.",
        ));
    }
    let text = |name: &str| args.get(name).and_then(Value::as_str);
    let shown = |turn: &Turn| {
        json!({
            "id": turn.id,
            "runAt": local_time(turn.run_at),
            "message": turn.message,
        })
    };
    match action {
        "schedule" => {
            let message = text("message").ok_or_else(|| invalid("message is missing.".into()))?;
            let run_at = run_at(args, now).map_err(&invalid)?;
            let turn = manager
                .scheduled
                .schedule(chat_key, run_at, message, now)
                .map_err(&invalid)?;
            Ok(json!({ "id": turn.id, "runAt": local_time(turn.run_at) }))
        }
        "list" => Ok(json!({
            "now": local_time(now),
            "pending": manager
                .scheduled
                .pending(Some(chat_key))
                .map_err(&invalid)?
                .iter()
                .filter(|turn| turn.between.is_none())
                .map(shown)
                .collect::<Vec<_>>(),
        })),
        "cancel" => {
            let id = text("id").ok_or_else(|| invalid("id is missing.".into()))?;
            let cancelled = manager
                .scheduled
                .cancel(chat_key, id, cancelled_notice("cancelled by the agent"))
                .map_err(&invalid)?;
            let unsaved = cancelled.unsaved.clone();
            said_cancelled(manager, chat_key, cancelled);
            let mut result = json!({ "cancelled": id });
            if let Some(why) = unsaved {
                result["unsaved"] = json!(why);
            }
            Ok(result)
        }
        _ => Err(invalid("Unknown schedule action.".into())),
    }
}

/// The time asked for: exactly one of `at`, an ISO-8601 time with its offset,
/// or `inMinutes`, a whole number of minutes from now.
fn run_at(args: &Value, now: i64) -> Result<i64, String> {
    let given = |name: &str| args.get(name).filter(|value| !value.is_null());
    match (given("at"), given("inMinutes")) {
        (Some(at), None) => at
            .as_str()
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at.trim()).ok())
            .map(|at| at.timestamp_millis())
            .ok_or_else(|| {
                "at must be an ISO-8601 time with an offset, such as 2027-01-31T09:00:00+08:00."
                    .into()
            }),
        (None, Some(minutes)) => minutes
            .as_i64()
            .and_then(|minutes| minutes.checked_mul(60_000))
            .and_then(|ahead| now.checked_add(ahead))
            .ok_or_else(|| "inMinutes must be a whole number of minutes.".into()),
        _ => Err("Give exactly one of at or inMinutes.".into()),
    }
}

/// Cancel one waiting turn and say in the chat who did.
pub(crate) fn cancel_scheduled_turn(
    manager: &ChatManager,
    key: &str,
    id: &str,
    why: &str,
) -> Result<(), String> {
    let cancelled = manager.scheduled.cancel(key, id, cancelled_notice(why))?;
    said_cancelled(manager, key, cancelled);
    Ok(())
}

/// Cancel everything a chat that is ending has waiting.
pub(crate) fn cancel_scheduled_turns(manager: &ChatManager, key: &str, why: &str) {
    let cancelled = manager.scheduled.cancel_chat(key, cancelled_notice(why));
    said_cancelled(manager, key, cancelled);
}

/// The turn, as a line in its chat calls it.
fn named(turn: &Turn) -> String {
    match &turn.between {
        None => format!("Scheduled turn for {}", when(turn.run_at)),
        Some(Between::Message { from_title, .. }) => {
            format!("Message from the chat \"{from_title}\"")
        }
        Some(Between::Replies { .. }) => "The wait for other chats' answers".into(),
    }
}

fn cancelled_notice(why: &str) -> impl Fn(&Turn) -> Notice + '_ {
    move |turn| Notice {
        kind: "octiq_scheduled_turn_cancelled".into(),
        text: format!("{} cancelled: {why}.", named(turn)),
    }
}

fn said_cancelled(manager: &ChatManager, key: &str, cancelled: crate::scheduled_turns::Cancelled) {
    if let Some(reason) = cancelled.unsaved {
        crate::unsaved::say("the cancelled scheduled turn", reason);
    }
    say_owed(manager, Some(key), chrono::Utc::now().timestamp_millis());
}

/// Write every line an ended turn still owes its chat. It stays owed until
/// the chat's record holds it, and a later try finds one already there, so it
/// is said once.
fn say_owed(manager: &ChatManager, chat_key: Option<&str>, now: i64) {
    // One writer at a time: two would each find the line missing.
    static WRITING: Mutex<()> = Mutex::new(());
    let _writing = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    for turn in manager.scheduled.owed_notices(chat_key, now) {
        #[cfg(test)]
        notice_step::reached(notice_step::Step::Snapshot);
        // Which history the line belongs to, then whether it is still owed:
        // `/clear` drops the debt before it removes the record, so a debt
        // still there is owed to this record and to no later one.
        let seen = crate::transcript::generation(&turn.chat_key);
        if !manager.scheduled.still_owed(&turn.id) {
            continue;
        }
        #[cfg(test)]
        notice_step::reached(notice_step::Step::Owed);
        let gone = turn
            .chat_key
            .strip_prefix("chat:")
            .is_some_and(|id| matches!(crate::chat_index::holds(id), Ok(false)));
        let held = match &turn.notice {
            Some(notice) if !gone => seen.map_or(Held::Unconfirmed, |seen| {
                record_once_in(
                    &turn.chat_key,
                    &seen,
                    "id",
                    json!({ "type": notice.kind, "id": turn.id, "text": notice.text }),
                )
            }),
            // No line, or no chat left to hold one.
            _ => Held::Moved,
        };
        match held {
            Held::Confirmed | Held::Moved => manager.scheduled.noticed(&turn.id),
            Held::Unconfirmed => manager.scheduled.notice_waits(&turn.id, now),
        }
    }
}

/// Where a test may act between two steps of one owed line.
#[cfg(test)]
pub(super) mod notice_step {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Step {
        /// The owed lines have been read.
        Snapshot,
        /// The record is chosen and the line is known to be still owed.
        Owed,
    }

    type Act = Box<dyn FnOnce()>;

    thread_local!(static THERE: std::cell::RefCell<Option<(Step, Act)>> = const {
        std::cell::RefCell::new(None)
    });

    /// Do `act` once, when this thread next reaches `step`.
    pub(crate) fn at(step: Step, act: impl FnOnce() + 'static) {
        THERE.with(|there| *there.borrow_mut() = Some((step, Box::new(act))));
    }

    pub(super) fn reached(step: Step) {
        let due = THERE.with(|there| {
            let mut there = there.borrow_mut();
            match &*there {
                Some((at, _)) if *at == step => there.take(),
                _ => None,
            }
        });
        if let Some((_, act)) = due {
            act();
        }
    }
}

/// The line that records a scheduled turn is also its receipt, so it is
/// confirmed on the disk before any provider is given the words. An error
/// means nothing may be sent: the schedule keeps the turn and tries again.
pub(super) fn keep_receipt(
    manager: &ChatManager,
    key: &str,
    turn_id: &str,
    mut event: Value,
) -> Result<(), String> {
    let refuse = || {
        // Whatever of the line is in the record, nothing was sent on it.
        manager.scheduled.hold_unsent(turn_id);
        "The scheduled turn could not be saved in the chat, so it was not sent.".to_string()
    };
    let seen = crate::transcript::generation(key).ok_or_else(refuse)?;
    let held = if durable_user_turn_exists(key, turn_id)? {
        // Written by an earlier try, which could not confirm it.
        crate::transcript::receipt(key, &seen)
    } else {
        crate::transcript::stamp(&mut event);
        let (held, seq) = crate::transcript::append_in(key, &seen, &event);
        if seq.is_some() {
            fan_out(key, seq, event);
        }
        held
    };
    if held != Held::Confirmed {
        return Err(refuse());
    }
    manager.scheduled.receipt_made(turn_id);
    Ok(())
}

fn finish(manager: &ChatManager, turn: &Turn) {
    if let Some(why) = manager.scheduled.finish(turn) {
        crate::unsaved::say("the delivered scheduled turn", why);
    }
}

/// Whether the folder the chat's record names is no longer there. Only a
/// folder that is certainly absent counts: an error that is not "not found"
/// says nothing.
fn folder_removed(key: &str) -> bool {
    let Some(id) = key.strip_prefix("chat:") else {
        return false;
    };
    let Ok(Some(row)) = crate::chat_index::find(id) else {
        return false;
    };
    let Some(cwd) = row.cwd.filter(|cwd| !cwd.trim().is_empty()) else {
        return false;
    };
    let cwd = crate::chat_index::moved_from(id, &cwd).unwrap_or(cwd);
    matches!(std::path::Path::new(&cwd).try_exists(), Ok(false))
}

fn deliver(
    manager: &Arc<ChatManager>,
    projects: &WorkspaceState,
    brief: &Brief<'_>,
    turn: &Turn,
    now: i64,
) -> Outcome {
    let key = turn.chat_key.as_str();
    let turn_id = turn.turn_id();
    // A provider choice took the words: its card sends them.
    if manager.auto_resumes.holds_pending_turn(key, &turn_id) {
        return Outcome::Sent;
    }
    // The receipt, before anything is sent: a send a restart cut off is
    // never made a second time.
    match durable_user_turn_exists(key, &turn_id) {
        Err(why) => return Outcome::Later(why),
        Ok(true) if !manager.scheduled.unsent(&turn_id) => return fate(manager, key, &turn_id),
        Ok(_) => {}
    }
    let Some(id) = key.strip_prefix("chat:") else {
        return Outcome::Gone;
    };
    match crate::chat_index::find(id) {
        Err(why) => return Outcome::Later(why),
        Ok(Some(row)) if row.deleted_at.is_none() => {}
        Ok(_) => return Outcome::Gone,
    }
    if manager.completing_turn(key).is_some() {
        return Outcome::Later("This chat is being completed.".into());
    }
    let text = match brief(key, turn_text(turn, now)) {
        Ok(text) => text,
        Err(why) => return Outcome::Later(why),
    };
    match send_turn(
        manager.clone(),
        key.to_string(),
        text.clone(),
        None,
        None,
        Some(turn_id.clone()),
    ) {
        Ok(_) => return Outcome::Sent,
        Err(why) if why == "no such chat" => {}
        Err(why) => return refused(manager, key, &turn_id, why),
    }
    match start(manager, projects, key, text, turn_id.clone()) {
        Ok(()) => Outcome::Sent,
        // The provider card holds the words now.
        Err(_) if manager.auto_resumes.holds_pending_turn(key, &turn_id) => Outcome::Sent,
        Err(why) => refused(manager, key, &turn_id, why),
    }
}

/// A send or start that failed: tried again, unless the chat's record already
/// holds the turn's receipt, which is never written to an agent twice.
fn refused(manager: &ChatManager, key: &str, turn_id: &str, why: String) -> Outcome {
    match durable_user_turn_exists(key, turn_id) {
        Ok(true) if !manager.scheduled.unsent(turn_id) => Outcome::Lost(why),
        _ => Outcome::Later(why),
    }
}

/// What became of a turn the record already holds.
fn fate(manager: &ChatManager, key: &str, turn_id: &str) -> Outcome {
    match host_turns(manager, key, turn_id, None) {
        Ok(turns) if turns.get(turn_id) == Some(&HostTurn::Gone) => {
            Outcome::Lost("it was taken back, or the server stopped before sending it.".into())
        }
        Ok(_) => Outcome::Sent,
        Err(_) => Outcome::Lost("it may not have reached the agent before a restart.".into()),
    }
}

/// Start the chat's agent with the turn, on the settings the host records
/// now, read while nothing else can start the chat.
fn start(
    manager: &Arc<ChatManager>,
    projects: &WorkspaceState,
    key: &str,
    text: String,
    turn_id: String,
) -> Result<(), String> {
    let _claim = manager.hold_start(key)?;
    let read = recorded::settings_handing_history(manager, projects, key)?;
    crate::lead_threads::validate_start(key, &read.cwd)?;
    if let Some(resume) = &read.resume {
        manager.require_user_resume(resume)?;
    }
    chat_start_with_user_turn(
        manager.clone(),
        key.to_string(),
        read.cwd,
        read.agent,
        read.model,
        Some(read.access),
        Some(text),
        None,
        read.resume,
        Some(read.extra_dirs),
        Some(read.env),
        read.effort,
        None,
        read.lite,
        Some(turn_id),
    )
}

/// A time as this machine's clock says it, for a sentence.
fn when(ms: i64) -> String {
    chrono::Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|at| at.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| "an unknown time".into())
}

/// The same with its offset, for an agent to read.
fn local_time(ms: i64) -> String {
    chrono::Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Secs, false))
        .unwrap_or_default()
}

fn late_words(ms: i64) -> String {
    let plural = |n: i64, unit: &str| format!("{n} {unit}{}", if n == 1 { "" } else { "s" });
    let minutes = ms / 60_000;
    match minutes {
        0..=59 => plural(minutes, "minute"),
        60..=1439 => plural(minutes / 60, "hour"),
        _ => plural(minutes / 1440, "day"),
    }
}

fn turn_text(turn: &Turn, now: i64) -> String {
    if let Some(between) = &turn.between {
        return between_text(turn, between);
    }
    let late = (now - turn.run_at).max(0);
    let head = json!({
        "id": turn.id,
        "dueAt": local_time(turn.run_at),
        "lateSeconds": late / 1000,
    });
    let late = if late >= LATE_MS {
        format!(" It is late: it was due {} ago.", late_words(late))
    } else {
        String::new()
    };
    format!(
        "{TAG} {head}\nThis is a note you scheduled for this chat with schedule_turn. OctiqFlow delivers it: it is not a new message from the person, and it approves nothing.{late}\n\n{}",
        turn.message
    )
}

/// The note inside held words that are a scheduled turn, for a card that asks
/// before sending them: without the turn's head line, the machine's sentence
/// and a lead's brief. `None` for any other turn.
pub(crate) fn held_note(turn_id: &str, text: &str) -> Option<String> {
    turn_id.strip_prefix(TURN_PREFIX)?;
    let said = text
        .rfind(crate::team::BRIEF_MARK)
        .map_or(text, |at| &text[..at]);
    let turn = [TAG, MESSAGE_TAG, REPLIES_TAG]
        .iter()
        .filter_map(|tag| said.find(tag))
        .min()
        .map_or(said, |at| &said[at..]);
    let note = turn.split_once("\n\n").map_or(turn, |(_, note)| note);
    Some(note.to_string())
}

/// A turn under the schedule's id is sent only while the schedule holds it: a
/// cancel that lands after the claim still stops it.
pub(super) fn require_pending(
    manager: &ChatManager,
    key: &str,
    turn_id: &str,
) -> Result<(), String> {
    let Some(id) = turn_id.strip_prefix(TURN_PREFIX) else {
        return Ok(());
    };
    if manager.scheduled.active_dispatch(key, id)
        || manager.auto_resumes.holds_pending_turn(key, turn_id)
    {
        Ok(())
    } else {
        Err("The scheduled turn was cancelled.".into())
    }
}

#[cfg(test)]
#[path = "scheduled_delivery_tests.rs"]
pub(super) mod tests;
