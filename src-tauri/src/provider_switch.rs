//! Cross-provider conversation handoff. Native session ids never cross the seam.
use super::*;
use crate::provider_failover::Settings;

pub(super) fn provider_history(key: &str) -> Result<String, String> {
    let (_, kept) = history_lines(key, None)?;
    serde_json::to_string(&kept).map_err(|e| e.to_string())
}

/// What an ordinary start of a plain chat owes a session it cannot resume:
/// the chat's own record, without the turn being sent now. `None` when nothing
/// was said before that turn (a new chat, or one after /clear). A record that
/// cannot be read is an error: the chat is not started without its history.
/// Its size is never one (`fit_history`).
pub(super) fn owed_history(key: &str, sending: Option<&str>) -> Result<Option<String>, String> {
    let (said, kept) = history_lines(key, sending).map_err(|e| {
        format!("This chat's history could not be read: {e}. Nothing was sent. Try again.")
    })?;
    if !said {
        return Ok(None);
    }
    serde_json::to_string(&kept)
        .map(Some)
        .map_err(|e| e.to_string())
}

fn is_conversation(event: &Value) -> bool {
    event["type"] == "user" || event["type"] == "assistant"
}

/// The most of a record handed to a new runtime, in bytes of its events.
const HISTORY_BYTES: usize = 160_000;
/// The most one event takes of that, in a record that does not fit whole.
const EVENT_BYTES: usize = HISTORY_BYTES / 2;
/// What a long string keeps of its start, tried from the most.
const STRING_KEEPS: [usize; 4] = [32_000, 8_000, 2_000, 500];

/// A record that fits is handed over as it is. In one that does not, what was
/// said and done takes its room first, newest first, then everything else, so
/// no large event after the conversation can crowd it out. An event too large
/// for its room is shortened; one that still does not fit is left out, with a
/// note where it was, and the older ones are still tried. The serialized
/// result stays within `HISTORY_BYTES`.
fn fit_history(events: Vec<Value>) -> Vec<Value> {
    let mut whole = 0;
    if events.iter().all(|event| {
        whole += event.to_string().len();
        whole <= HISTORY_BYTES
    }) {
        return events;
    }
    let count = events.len();
    // Each item costs its bytes and one comma or bracket; `used` also holds a
    // note for each run of events not kept, at first the one run of them all.
    let note = left_out_note(count).to_string().len() + 1;
    let mut used = 1 + note;
    let mut kept: Vec<Option<Value>> = vec![None; count];
    let (said, other): (Vec<usize>, Vec<usize>) = (0..count)
        .rev()
        .partition(|&at| carries_conversation(&events[at]));
    for at in said.into_iter().chain(other) {
        // Keeping one can split a run of left-out events in two, or close it.
        let before = at > 0 && kept[at - 1].is_none();
        let after = at + 1 < count && kept[at + 1].is_none();
        let held = match (before, after) {
            (true, true) => used + note,
            (false, false) => used - note,
            _ => used,
        };
        let Some(room) = HISTORY_BYTES.checked_sub(held + 1) else {
            continue;
        };
        if let Some((event, size)) = fitted(&events[at], room.min(EVENT_BYTES)) {
            used = held + size + 1;
            kept[at] = Some(event);
        }
    }
    let mut out = Vec::new();
    let mut gap = 0;
    for event in kept {
        match event {
            Some(event) => {
                if gap > 0 {
                    out.push(left_out_note(gap));
                    gap = 0;
                }
                out.push(event);
            }
            None => gap += 1,
        }
    }
    if gap > 0 {
        out.push(left_out_note(gap));
    }
    out
}

/// What was said or done, as each provider's stream records it.
fn carries_conversation(event: &Value) -> bool {
    match event["type"].as_str() {
        // Codex.
        Some("item.completed") => true,
        // Pi, whose system message is not part of the talk.
        Some("message_end") => event["message"]["role"] != "system",
        // Antigravity names its lines by `event`.
        _ => is_conversation(event) || event["event"] == "step_update",
    }
}

fn left_out_note(events: usize) -> Value {
    json!({ "type": "octiq_history_left_out", "events": events,
        "note": "left out by OctiqFlow to fit" })
}

/// `event` in at most `room` bytes, whole or shortened, with its size.
fn fitted(event: &Value, room: usize) -> Option<(Value, usize)> {
    let size = event.to_string().len();
    if size <= room {
        return Some((event.clone(), size));
    }
    // Too little for even a shortened one: spare the copies.
    if room < STRING_KEEPS[STRING_KEEPS.len() - 1] {
        return None;
    }
    STRING_KEEPS.iter().find_map(|&keep| {
        let mut short = event.clone();
        shorten(&mut short, keep);
        let size = short.to_string().len();
        (size <= room).then_some((short, size))
    })
}

/// Cut every long string to its start, and replace base64 data, which is of no
/// use in part, with a note.
fn shorten(value: &mut Value, keep: usize) {
    match value {
        Value::String(text) => {
            if text.len() <= keep {
                return;
            }
            if text.starts_with("data:") && text.find(";base64,").is_some_and(|at| at < 100) {
                *text = data_note(text.len());
                return;
            }
            let end = (0..=keep)
                .rev()
                .find(|&at| text.is_char_boundary(at))
                .unwrap_or(0);
            let cut = text.len() - end;
            text.truncate(end);
            text.push_str(&format!(" [{cut} more bytes left out by OctiqFlow]"));
        }
        Value::Array(items) => items.iter_mut().for_each(|item| shorten(item, keep)),
        Value::Object(fields) => {
            let labelled = fields
                .get("type")
                .is_some_and(|kind| kind == "base64" || kind == "image");
            for (name, field) in fields.iter_mut() {
                match field {
                    Value::String(data)
                        if data.len() > keep
                            && (name == "base64" || (labelled && name == "data")) =>
                    {
                        *data = data_note(data.len());
                    }
                    field => shorten(field, keep),
                }
            }
        }
        _ => {}
    }
}

fn data_note(bytes: usize) -> String {
    format!("[{bytes} bytes of base64 data left out by OctiqFlow]")
}

/// The record as a new runtime is given it (`fit_history`), leaving out turns
/// that never reached an agent and the `sending` one. The flag says whether
/// anything was said at all.
fn history_lines(key: &str, sending: Option<&str>) -> Result<(bool, Vec<Value>), String> {
    // Keep the complete application record on disk; bound only the context
    // handed to the new runtime. Tool calls/results are evidence to inspect,
    // never instructions to replay tools that may already have run.
    let lines = crate::transcript::every_line(key)?;
    let mut delivery = std::collections::HashMap::new();
    for line in &lines {
        let event = &line.event;
        if event["type"] == "octiq_user_turn_delivery" {
            if let Some(id) = event["uuid"].as_str() {
                delivery.insert(
                    id.to_string(),
                    event["state"].as_str().unwrap_or("").to_string(),
                );
            }
        } else if event["type"] == "octiq_user_turn_cancelled"
            || event["type"] == "octiq_user_turn_dismissed"
        {
            if let Some(id) = event["uuid"].as_str() {
                delivery.insert(id.to_string(), "cancelled".into());
            }
        }
    }
    let left_out = |event: &Value| {
        event["type"] == "user"
            && event["uuid"].as_str().is_some_and(|id| {
                sending == Some(id)
                    || delivery
                        .get(id)
                        .is_some_and(|state| state == "queued" || state == "cancelled")
            })
    };
    let said = lines
        .iter()
        .any(|line| is_conversation(&line.event) && !left_out(&line.event));
    let events = lines
        .into_iter()
        .map(|line| line.event)
        .filter(|event| !left_out(event))
        .collect();
    Ok((said, fit_history(events)))
}

pub(super) fn announce_provider_switch(
    manager: &ChatManager,
    key: &str,
    from: &Settings,
    to: &Settings,
) -> Result<(), String> {
    let message = format!("{} is unavailable. Continuing with {} / {} at {} effort and {} access. The agent's defaults are unchanged.",
        from.agent.id(), to.agent.id(), to.model.as_deref().unwrap_or("default"), to.effort.as_deref().unwrap_or("model default"), to.access.as_env());
    announce_runtime_change(
        manager,
        key,
        from,
        to,
        "octiq_provider_switched",
        &message,
        None,
    )
}

/// Consent/settings must be on disk before changing a runtime. A prepared
/// change is an intent, never evidence that a process successfully started.
pub(super) fn prepare_runtime_change(
    key: &str,
    from: &Settings,
    to: &Settings,
    reason: &str,
    previous_session: Option<&str>,
) -> Result<(), String> {
    record_chat_event_synced(
        key,
        json!({
            "type":"octiq_runtime_change_prepared", "from":from, "to":to,
            "reason":reason, "previousSessionId":previous_session,
        }),
    )
    .ok_or("The runtime recovery/fallback could not be saved. No provider was started.")?;
    Ok(())
}

pub(super) fn announce_runtime_change(
    manager: &ChatManager,
    key: &str,
    from: &Settings,
    to: &Settings,
    kind: &str,
    message: &str,
    previous_session: Option<&str>,
) -> Result<(), String> {
    announce_runtime_change_with(
        manager,
        key,
        from,
        to,
        kind,
        message,
        previous_session,
        Value::Null,
        None,
    )
}

/// `announce_runtime_change` with fields of its own on the record's line
/// (`byPerson`, `handoffOwed`) and, when the caller knows it, the session
/// the chat holds now (`session`: `Some(None)` is no session at all). The
/// `chat-provider-switch` event names the runtime the chat can return to
/// (`home`) while it runs on an automatic fallback.
#[allow(clippy::too_many_arguments)]
pub(super) fn announce_runtime_change_with(
    manager: &ChatManager,
    key: &str,
    from: &Settings,
    to: &Settings,
    kind: &str,
    message: &str,
    previous_session: Option<&str>,
    extra: Value,
    session: Option<Option<String>>,
) -> Result<(), String> {
    let session_id = session.unwrap_or_else(|| manager.provider_session(key));
    let mut event = json!({ "type": kind, "from": from.agent, "previousSettings": from, "previousSessionId": previous_session, "agent": to.agent, "model": to.model, "effort": to.effort, "access": to.access, "session_id": session_id, "message": message });
    if let (Some(event), Some(extra)) = (event.as_object_mut(), extra.as_object()) {
        event.extend(extra.clone());
    }
    record_chat_event_synced(key, event)
        .ok_or("The runtime change could not be recorded. Inspect the chat before continuing.")?;
    // The level recorded for the chat, which a move does not change.
    let mut access = to.access;
    if let Some(id) = key.strip_prefix("chat:") {
        let model = crate::orchestration::model_id(to.agent, to.model.as_deref());
        let held = crate::chat_index::set_runtime(
            id,
            model,
            to.effort.clone(),
            to.access,
            session_id.clone(),
        )?;
        if let Some(held) = held {
            access = held;
            announce_index_change(id, false);
        }
    }
    crate::bus::emit(
        "chat-provider-switch",
        json!({ "key": key, "agent": to.agent, "model": to.model, "effort": to.effort, "access": access, "sessionId": session_id,
            "home": runtime_switch::home_after(manager, key, to), "byPerson": extra["byPerson"].as_bool().unwrap_or(false) }),
    );
    Ok(())
}

/// Initial recovery may have a different source from the last live runtime.
/// Both preflight and failure restoration must compare the same saved context.
pub(super) fn unchanged_start(
    manager: &ChatManager,
    entry: &crate::auto_resume::ScheduledResume,
) -> bool {
    manager.start_context(&entry.chat_key).is_none_or(|start| {
        start
            == *entry
                .pending_turn
                .as_ref()
                .and_then(|turn| turn.previous_start.as_ref())
                .unwrap_or(&entry.start)
    })
}

pub(super) fn run_provider_switch(
    manager: Arc<ChatManager>,
    entry: &crate::auto_resume::ScheduledResume,
    requested: &Settings,
) -> Result<(), String> {
    crate::profile::available()?;
    let key = &entry.chat_key;
    if !entry.user_selected
        && crate::provider_failover::equivalent_using(
            &entry.start.settings(),
            &entry.start.default_settings(),
            requested.agent,
        )
        .as_ref()
            != Some(requested)
    {
        return Err("The saved provider handoff does not preserve the original settings.".into());
    }
    if !manager.running_background(key).is_empty() {
        return Err("Provider switching is held while background work is running. Inspect its output before continuing.".into());
    }
    if requested.access != entry.start.settings().access {
        return Err("Provider switching cannot change access.".into());
    }
    if entry.user_selected {
        crate::failover_policy::Selection {
            agent: requested.agent,
            model: requested.model.clone().unwrap_or_default(),
            effort: requested.effort.clone(),
        }
        .settings(&entry.start.settings())?;
        crate::failover_policy::available(
            &manager.failover,
            &crate::failover_policy::Selection {
                agent: requested.agent,
                model: requested.model.clone().unwrap_or_default(),
                effort: requested.effort.clone(),
            },
            &entry.start.settings(),
        )?;
    }
    let target = if manager.failover.blocked(
        requested.agent,
        requested.model.as_deref(),
        crate::auto_resume::unix_now(),
    ) {
        if entry.user_selected {
            return Err(
                "The selected provider is now at its limit. Choose another provider to continue."
                    .into(),
            );
        }
        manager
            .failover
            .alternative_using(
                &entry.start.settings(),
                &entry.start.default_settings(),
                crate::auto_resume::unix_now(),
            )
            .ok_or("All equivalent providers are at their limit. No provider was restarted.")?
    } else {
        requested.clone()
    };
    let history = provider_history(key)?;
    let prompt = model_handoff_prompt(&history, entry.pending_turn.as_ref().map_or(
        "The previous provider reached its account limit. Continue the latest unfinished request. Read the current workspace, task ledger and any running job outputs first; preserve completed work and do not replay tools or external actions blindly. Keep the same agent identity, approvals and scope.",
        |turn| turn.text.as_str()));
    // The first prompt of a fresh session carries who the agent is, outside
    // the history: a long chat's first message is past the window.
    let prompt = runtime_switch::with_identity_brief(&manager, key, prompt)?;
    crate::agent_provider::validate_model(target.agent, target.model.as_deref())?;
    registered_runtime::require_installed(target.agent)?;
    prepare_runtime_change(
        key,
        &entry.start.settings(),
        &target,
        if entry.user_selected {
            "person-selected fallback"
        } else {
            "Auto fallback policy"
        },
        entry.start.session_id.as_deref(),
    )?;
    {
        let mut sessions = manager.sessions.lock().map_err(|e| e.to_string())?;
        if !manager.auto_resumes.active_switch(key, &entry.id) {
            return Err("The provider switch was cancelled.".into());
        }
        if !unchanged_start(&manager, entry) {
            return Err("The chat's settings changed before provider switching.".into());
        }
        if let Some(session) = sessions.get(key).cloned() {
            let mut old = session.lock().map_err(|e| e.to_string())?;
            if old.busy || old.cut_off != CutOff::No {
                return Err("The previous provider has not finished its turn.".into());
            }
            manager.questions.detach_launch(&old.launch_id);
            old.cut_off = CutOff::Ended;
            old.stdin.take();
            old.child
                .kill()
                .map_err(|e| format!("Could not end the limited provider: {e}"))?;
            sessions.remove(key);
        }
        manager
            .handoffs
            .lock()
            .map_err(|e| e.to_string())?
            .insert(key.clone());
    }
    let mut saved = entry.start.clone();
    saved.defaults = Some(entry.start.default_settings());
    saved.agent = target.agent;
    saved.model = target.model.clone();
    saved.effort = target.effort.clone();
    saved.access = Some(target.access);
    saved.session_id = None;
    // Rebind every queued turn to the same cwd/env and the replacement's
    // settings. Their user ids, contents and FIFO order stay intact.
    if let Some(queue) = manager
        .queued_turns
        .lock()
        .map_err(|e| e.to_string())?
        .get_mut(key)
    {
        for turn in queue {
            turn.context = Some(QueueContext::from(saved.clone()));
        }
    }
    manager.remember_start(key, saved.clone());
    // A scheduled turn waiting on this switch is in the new session's prompt,
    // so its receipt is confirmed before that session starts. A person's turn
    // is recorded once it has.
    let is_scheduled = |turn: &&crate::auto_resume::PendingTurn| {
        turn.turn_id
            .starts_with(crate::scheduled_turns::TURN_PREFIX)
    };
    // The prompt goes under an id of this switch. Said before the process
    // that can echo it exists.
    let switch_id = format!("octiq-provider-switch-{}", entry.id);
    if let Some(turn) = &entry.pending_turn {
        manager.scheduled.reissued(&switch_id, &turn.turn_id);
    }
    let kept = entry
        .pending_turn
        .as_ref()
        .filter(is_scheduled)
        .map_or(Ok(()), |turn| {
            record_turn_before_sending(&manager, key, &turn.turn_id, &turn.text, &turn.images, None)
        });
    let result = kept.and_then(|()| {
        start_session(
            manager.clone(),
            Voice::host(key.clone()),
            saved.cwd.clone(),
            saved.agent,
            saved.model.clone(),
            saved.access,
            Some(prompt),
            None,
            saved.extra_dirs.clone(),
            saved.env.clone(),
            saved.effort.clone(),
            entry.pending_turn.as_ref().map(|turn| turn.images.clone()),
            saved.lite,
            Some(switch_id),
            false,
            None,
        )
    });
    manager
        .handoffs
        .lock()
        .map_err(|e| e.to_string())?
        .remove(key);
    if result.is_err() {
        manager.remember_start(
            key,
            entry
                .pending_turn
                .as_ref()
                .and_then(|turn| turn.previous_start.as_ref())
                .unwrap_or(&entry.start)
                .clone(),
        );
    }
    result?;
    if let Some(turn) = &entry.pending_turn {
        if !is_scheduled(&turn) {
            record_durable_user_turn(key, &turn.turn_id, &turn.text, &turn.images);
        }
        record_delivery(key, Some(&turn.turn_id), "dispatched");
    }
    announce_provider_switch(&manager, key, &entry.start.settings(), &target)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chat whose record holds "remember 37", then `events`.
    fn record(events: &[Value]) -> String {
        let key = format!("chat:history-size-{}", uuid::Uuid::new_v4().simple());
        record_chat_event(
            &key,
            json!({ "type": "user", "uuid": "turn-1",
                "message": { "role": "user", "content": "remember 37" } }),
        );
        for event in events {
            record_chat_event(&key, event.clone());
        }
        key
    }

    fn assistant(text: &str) -> Value {
        json!({ "type": "assistant", "message": { "role": "assistant", "content": text } })
    }

    fn tool_result(text: &str) -> Value {
        json!({ "type": "user", "message": { "role": "user", "content": [
            { "type": "tool_result", "tool_use_id": "t-1", "content": text }] } })
    }

    fn recorded(key: &str) -> Vec<Value> {
        let lines = crate::transcript::every_line(key).unwrap();
        lines.into_iter().map(|line| line.event).collect()
    }

    /// What an ordinary start hands over: within the limit, the older
    /// conversation once, and the record on disk as it was.
    fn handed(key: &str) -> String {
        let path = crate::transcript::path_for(key).unwrap();
        let before = std::fs::read(&path).unwrap();
        let history = owed_history(key, None).unwrap().unwrap();
        assert!(history.len() <= 160_000, "{}", history.len());
        assert_eq!(history.matches("remember 37").count(), 1);
        serde_json::from_str::<Vec<Value>>(&history).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), before);
        crate::transcript::forget(key);
        history
    }

    #[test]
    fn a_record_at_the_limit_is_handed_as_it_is_and_one_byte_more_is_not() {
        let sized = |bytes: usize| {
            let probe = record(&[assistant("")]);
            let empty: usize = recorded(&probe).iter().map(|e| e.to_string().len()).sum();
            crate::transcript::forget(&probe);
            record(&[assistant(&"x".repeat(bytes - empty))])
        };
        let at = sized(160_000);
        let events = recorded(&at);
        assert_eq!(
            events.iter().map(|e| e.to_string().len()).sum::<usize>(),
            160_000
        );
        assert_eq!(
            provider_history(&at).unwrap(),
            serde_json::to_string(&events).unwrap()
        );
        crate::transcript::forget(&at);
        let past = handed(&sized(160_001));
        assert!(past.contains("left out by OctiqFlow"), "{past}");
    }

    #[test]
    fn a_huge_newest_event_is_shortened_and_the_older_conversation_stays() {
        // Three bytes a character after one, so a cut by bytes alone would
        // land inside one.
        let text = format!("TOOL-START x{}", "汉".repeat(53_400));
        let history = handed(&record(&[tool_result(&text)]));
        assert!(history.contains("TOOL-START x汉汉"), "{history}");
        assert!(history.contains("left out by OctiqFlow"), "{history}");
        assert!(!history.contains('\u{fffd}'));
        // One that would fit by itself still leaves room for what was said
        // before it.
        let history = handed(&record(&[
            assistant(&format!("EARLIER-REPLY {}", "r".repeat(2_000))),
            tool_result(&"x".repeat(159_700)),
        ]));
        assert!(history.contains("EARLIER-REPLY"), "{history}");

        let data = "A".repeat(160_320);
        for image in [
            json!({ "type": "image", "source":
                { "type": "base64", "media_type": "image/png", "data": data } }),
            json!({ "type": "image", "mimeType": "image/png", "data": data }),
            json!({ "type": "input_image", "image_url": format!("data:image/png;base64,{data}") }),
        ] {
            let history = handed(&record(&[json!({ "type": "user", "message": {
                "role": "user", "content": [{ "type": "text", "text": "LOOK" }, image] } })]));
            assert!(history.contains("LOOK"), "{history}");
            assert!(history.contains("left out by OctiqFlow"), "{history}");
            assert!(!history.contains("AAAAAAAA"), "{history}");
        }
    }

    #[test]
    fn size_alone_never_refuses_a_start() {
        let huge = "y".repeat(300_000);
        // Several in a row, the newest of them kept in short.
        let mut row: Vec<Value> = (0..12).map(|_| tool_result(&huge)).collect();
        row.push(tool_result(&format!("NEWEST {huge}")));
        let history = handed(&record(&row));
        assert!(history.contains("NEWEST "), "{history}");
        assert!(history.contains("octiq_history_left_out"), "{history}");
        // One that is no part of the conversation.
        let history = handed(&record(&[json!({ "type": "result", "result": huge })]));
        assert!(history.contains("left out by OctiqFlow"), "{history}");
        // One with nothing long to cut is left out, and what was before it stays.
        let many: Vec<&str> = vec!["word"; 30_000];
        let history = handed(&record(&[json!({ "type": "user", "parts": many })]));
        assert!(!history.contains("word"), "{history}");
        assert!(history.contains("octiq_history_left_out"), "{history}");
    }

    #[test]
    fn large_events_that_are_no_conversation_do_not_starve_it() {
        let large = json!({ "type": "result", "result": "z".repeat(70_000) });
        for said in [
            assistant(&"s".repeat(60_000)),
            json!({ "type": "item.completed",
                "item": { "type": "agent_message", "text": "s".repeat(60_000) } }),
            json!({ "type": "message_end",
                "message": { "role": "assistant", "content": "s".repeat(60_000) } }),
        ] {
            let history = handed(&record(&[
                said,
                large.clone(),
                large.clone(),
                large.clone(),
            ]));
            // Whole, where the newest-first walk alone would have cut it.
            assert!(history.contains(&"s".repeat(60_000)));
            assert!(history.contains("left out by OctiqFlow"));
        }
    }

    #[test]
    fn failed_selected_recovery_reopens_the_original_pending_turn_after_previous_runtime() {
        let home = crate::test_dir::TestDir::new("reopen-recovery-choice");
        let _pin = crate::profile::started_in(&home);
        let manager = ChatManager::with_saved_questions(home.join("questions.json"));
        let key = format!("chat:pending-recovery-{}", uuid::Uuid::new_v4());
        let previous = StartContext::for_test(ChatAgent::Codex, Some("fallback-session"));
        manager.remember_start(&key, previous.clone());
        let source = StartContext::for_test(ChatAgent::Claude, Some("original-session"));
        let target =
            crate::provider_failover::equivalent(&source.settings(), ChatAgent::Codex).unwrap();
        let pending = crate::auto_resume::PendingTurn {
            text: "ONLY_PENDING_REQUEST".into(),
            images: vec!["/original/image.png".into()],
            turn_id: "pending-turn".into(),
            previous_start: Some(previous.clone()),
        };
        let scheduled = manager
            .auto_resumes
            .schedule_start_choice(
                &key,
                source.clone(),
                target.clone(),
                100,
                true,
                false,
                Some(pending.clone()),
            )
            .unwrap()
            .unwrap();
        manager
            .auto_resumes
            .choose_switch(&key, &scheduled.id, target)
            .unwrap();
        let entry = manager
            .auto_resumes
            .claim_due(crate::auto_resume::unix_now())
            .unwrap()
            .remove(0);
        assert_ne!(manager.start_context(&key), Some(source));
        assert!(unchanged_start(&manager, &entry));
        let reopened = manager.auto_resumes.reopen_switch(&entry).unwrap().unwrap();
        manager.auto_resumes.finish(&entry).unwrap();
        let reloaded = ChatManager::with_saved_questions(home.join("questions.json"));
        let restored = reloaded.auto_resumes.scheduled().unwrap().pop().unwrap();
        assert_eq!(restored.id, reopened.id);
        assert!(restored.awaiting_choice);
        let restored = restored.pending_turn.unwrap();
        assert_eq!(restored.text, pending.text);
        assert_eq!(restored.images, pending.images);
        assert_eq!(restored.turn_id, pending.turn_id);
        assert_eq!(restored.previous_start, Some(previous));
    }

    #[test]
    fn handoff_context_does_not_deliver_queued_requests_early() {
        let key = format!("chat:history-handoff-{}", uuid::Uuid::new_v4());
        record_chat_event(
            &key,
            json!({ "type": "user", "uuid": "sent", "message": { "content": "Keep the original request" } }),
        );
        record_chat_event(
            &key,
            json!({ "type": "user", "uuid": "waiting", "message": { "content": "QUEUED_REQUEST_MUST_WAIT" } }),
        );
        record_chat_event(
            &key,
            json!({ "type": "octiq_user_turn_delivery", "uuid": "waiting", "state": "queued" }),
        );
        let history = provider_history(&key).unwrap();
        assert!(history.contains("Keep the original request"));
        assert!(!history.contains("QUEUED_REQUEST_MUST_WAIT"));
        crate::transcript::forget(&key);
    }

    #[test]
    fn stopping_a_claimed_switch_keeps_the_old_provider_and_starts_nothing() {
        let manager = Arc::new(ChatManager::default());
        let key = format!("chat:switch-cancel-{}", uuid::Uuid::new_v4());
        let (child, _heard) = manager.test_hold_heard(&key, ChatAgent::Claude, false);
        let source = StartContext::for_test(ChatAgent::Claude, Some("old-provider-session"));
        manager.remember_start(&key, source.clone());
        let target =
            crate::provider_failover::equivalent(&source.settings(), ChatAgent::Codex).unwrap();
        manager
            .auto_resumes
            .schedule_switch(&key, source.clone(), target.clone(), 100)
            .unwrap();
        let entry = manager.auto_resumes.claim_due(100).unwrap().remove(0);
        cancel_auto_resume(&manager, &key, "Stop before spawn");
        assert!(run_provider_switch(manager.clone(), &entry, &target)
            .unwrap_err()
            .contains("cancelled"));
        assert!(child.alive());
        assert_eq!(manager.start_context(&key), Some(source));
        let _ = end_process(&manager, &key);
        crate::transcript::forget(&key);
    }
}
