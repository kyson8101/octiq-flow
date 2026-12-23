//! One chat messaging others: what the person did not allow is never sent,
//! what they allowed is sent once and marked as not theirs, and the answers
//! come back together. No agent CLI runs (`scheduled_delivery::tests::World`).
use serde_json::{json, Value};

use super::super::scheduled_delivery::tests::{now, World};
use super::super::*;
use super::*;
use crate::outcome::ReasonClass;

const DONE_WAITING: i64 = REPLY_WAIT_MS + 60_000;

fn short(key: &str) -> &str {
    key.strip_prefix("chat:").unwrap()
}

/// The person's answer to the card, with what they left ticked.
async fn send(
    w: &World,
    from: &str,
    to: &[&str],
    decision: &'static str,
    ticked: Option<Vec<String>>,
) -> Result<Value, Refusal> {
    send_while(w, from, to, decision, ticked, || {}).await
}

/// `send`, with `during` happening while the card is up.
async fn send_while(
    w: &World,
    from: &str,
    to: &[&str],
    decision: &'static str,
    ticked: Option<Vec<String>>,
    during: impl FnOnce(),
) -> Result<Value, Refusal> {
    let messages: Vec<Value> = to
        .iter()
        .map(|key| json!({ "chat": short(key), "message": format!("wrap up {key}") }))
        .collect();
    let before = w.waiting(from);
    chats_send(
        &w.svc.chats,
        from,
        from,
        &json!({ "messages": messages }),
        |request| {
            assert!(request.once, "no kept Always may answer this card");
            let input = request.tool_input.unwrap();
            for key in to {
                // The whole of what will be sent is what is asked about.
                assert!(input["change"]
                    .as_str()
                    .unwrap()
                    .contains(&format!("wrap up {key}")));
            }
            assert_eq!(w.waiting(from), before, "nothing is kept before the answer");
            during();
            if let Some(ticked) = ticked {
                crate::permission::test_choose(input["batch"].as_str().unwrap(), ticked);
            }
            std::future::ready(Answer {
                decision,
                reason: if decision == "allow" {
                    String::new()
                } else {
                    crate::permission::DENIED.into()
                },
            })
        },
    )
    .await
}

/// The words a chat's record holds as turns given to its agent.
fn given(key: &str) -> Vec<String> {
    crate::transcript::since(key, 0)
        .into_iter()
        .filter(|line| line.event["octiq_user_turn"] == true)
        .filter_map(|line| {
            line.event["message"]["content"][0]["text"]
                .as_str()
                .map(str::to_string)
        })
        .collect()
}

/// The chat's agent takes up the last turn it was given and ends it.
fn answers(w: &World, key: &str, words: &str, failed: bool) {
    let turn_id = crate::transcript::since(key, 0)
        .into_iter()
        .rfind(|line| line.event["octiq_user_turn"] == true)
        .and_then(|line| line.event["uuid"].as_str().map(str::to_string))
        .expect("the chat was given a turn");
    let _ = end_process(&w.svc.chats, key);
    record_chat_event(
        key,
        json!({ "type": "user", "uuid": "echo", "octiq_user_turn_id": turn_id, "message": { "content": "" } }),
    );
    record_chat_event(
        key,
        json!({ "type": "result", "subtype": "success", "is_error": failed, "result": words }),
    );
}

#[tokio::test]
async fn nothing_is_sent_unless_the_person_allows_it() {
    let w = World::new();
    let (from, to) = (w.chat(json!({})), w.chat(json!({})));
    let file = crate::profile::profile_dir().join("scheduled-turns.json");
    let refused = send(&w, &from, &[&to], "deny", None).await.unwrap_err();
    assert_eq!(refused.outcome.reason_class, ReasonClass::ApprovalDenied);
    let none = send(&w, &from, &[&to], "allow", Some(vec![])).await;
    assert_eq!(
        none.unwrap_err().outcome.reason_class,
        ReasonClass::ApprovalDenied
    );
    assert!(!file.exists(), "a Deny leaves every byte as it was");
    w.sweep(now());
    assert!(given(&to).is_empty());
}

#[tokio::test]
async fn only_the_ticked_chats_get_their_message_marked_as_not_the_persons() {
    let w = World::new();
    let from = w.chat(json!({ "title": "Head" }));
    let (yes, no) = (w.chat(json!({})), w.chat(json!({})));
    let sent = send(
        &w,
        &from,
        &[&yes, &no],
        "allow",
        Some(vec![short(&yes).into()]),
    )
    .await
    .unwrap();
    assert_eq!(sent["sentTo"][0]["chat"], short(&yes));
    assert_eq!(sent["leftOutByThePerson"][0]["chat"], short(&no));
    w.sweep(now());
    w.sweep(now());
    let said = given(&yes);
    assert_eq!(said.len(), 1, "once");
    assert!(said[0].starts_with(MESSAGE_TAG), "{}", said[0]);
    assert!(said[0].contains("\"fromTitle\":\"Head\""), "{}", said[0]);
    assert!(said[0].ends_with(&format!("wrap up {yes}")), "{}", said[0]);
    assert!(given(&no).is_empty());
    let line = crate::transcript::since(&yes, 0)
        .into_iter()
        .find(|line| line.event["octiq_user_turn"] == true)
        .unwrap();
    let read = crate::conversation_tools::entries(&line.event, false).remove(0);
    assert_eq!(
        (read.role.as_str(), read.speaker.as_str()),
        ("system", "Message from another chat")
    );
    let _ = end_process(&w.svc.chats, &yes);
}

#[tokio::test]
async fn the_answers_come_back_as_one_turn_when_all_have_answered() {
    let mut w = World::new();
    let from = w.chat(json!({}));
    let (a, b) = (w.chat(json!({})), w.chat(json!({})));
    send(&w, &from, &[&a, &b], "allow", None).await.unwrap();
    w.sweep(now());
    answers(&w, &a, "A is merged", false);
    w.sweep(now());
    assert!(given(&from).is_empty(), "not once per chat");
    // The wait and the first answer are on disk.
    w.restart();
    answers(&w, &b, "B hit an error", true);
    w.sweep(now());
    let said = given(&from);
    assert_eq!(said.len(), 1);
    assert!(said[0].starts_with(REPLIES_TAG), "{}", said[0]);
    assert!(said[0].contains("answered\nA is merged"), "{}", said[0]);
    assert!(
        said[0].contains("stopped or failed") && said[0].contains("B hit an error"),
        "{}",
        said[0]
    );
    w.sweep(now() + DONE_WAITING);
    assert_eq!(given(&from).len(), 1);
    let _ = end_process(&w.svc.chats, &from);
}

/// Codex says its words and its full stop on two lines, and the next turn's
/// words are not this one's answer.
#[tokio::test]
async fn a_codex_chats_answer_is_its_own_turns_last_words() {
    let w = World::new();
    let (from, to) = (w.chat(json!({})), w.chat(json!({})));
    send(&w, &from, &[&to], "allow", None).await.unwrap();
    let turn_id = w.svc.chats.scheduled.pending(Some(&to)).unwrap()[0].turn_id();
    w.sweep(now());
    let _ = end_process(&w.svc.chats, &to);
    let said = |text: &str| json!({ "type": "item.completed", "item": { "type": "agent_message", "text": text } });
    for event in [
        json!({ "type": "turn.started", "octiq_user_turn_id": turn_id }),
        said("Looking"),
        said("Merged into develop"),
        json!({ "type": "turn.completed" }),
        json!({ "type": "turn.started", "octiq_user_turn_id": "user-1" }),
        said("Something else"),
        json!({ "type": "turn.completed" }),
    ] {
        record_chat_event(&to, event);
    }
    w.sweep(now());
    let back = given(&from).remove(0);
    assert!(back.contains("answered\nMerged into develop"), "{back}");
    assert!(!back.contains("Something else"), "{back}");
    let _ = end_process(&w.svc.chats, &from);
}

#[tokio::test]
async fn a_chat_that_never_answers_does_not_hold_the_others_back_for_ever() {
    let w = World::new();
    let from = w.chat(json!({}));
    let (a, stuck) = (w.chat(json!({})), w.chat(json!({})));
    w.svc.chats.test_launch(&stuck);
    w.svc.chats.test_busy(&stuck, true);
    send(&w, &from, &[&a, &stuck], "allow", None).await.unwrap();
    w.sweep(now());
    answers(&w, &a, "A is merged", false);
    w.sweep(now());
    assert!(given(&from).is_empty());
    w.sweep(now() + DONE_WAITING);
    let said = given(&from);
    assert_eq!(said.len(), 1);
    assert!(said[0].contains("A is merged"), "{}", said[0]);
    assert!(said[0].contains("no answer yet"), "{}", said[0]);
    w.svc.chats.test_end(&stuck);
    let _ = end_process(&w.svc.chats, &from);
}

#[tokio::test]
async fn a_message_the_person_cancels_is_reported_as_not_delivered() {
    let w = World::new();
    let (from, to) = (w.chat(json!({})), w.chat(json!({})));
    send(&w, &from, &[&to], "allow", None).await.unwrap();
    cancel_scheduled_turns(&w.svc.chats, &to, "the chat was completed");
    w.sweep(now());
    assert!(given(&to).is_empty());
    let said = given(&from);
    assert!(said[0].contains("was not delivered"), "{}", said[0]);
    let _ = end_process(&w.svc.chats, &from);
}

/// Two chats could otherwise keep each other going with nobody there.
#[tokio::test]
async fn a_chat_answering_a_message_cannot_message_others() {
    let w = World::new();
    let (from, to, third) = (w.chat(json!({})), w.chat(json!({})), w.chat(json!({})));
    send(&w, &from, &[&to], "allow", None).await.unwrap();
    let turn_id = w.svc.chats.scheduled.pending(Some(&to)).unwrap()[0].turn_id();
    w.svc.chats.test_launch(&to);
    w.svc.chats.test_busy(&to, true);
    let session = w.svc.chats.sessions.lock().unwrap()[&to].clone();
    session.lock().unwrap().answering = Some(turn_id);
    let refused = send(&w, &to, &[&third], "allow", None).await.unwrap_err();
    assert_eq!(refused.outcome.reason_class, ReasonClass::ScopeRefused);
    // The person's own next turn in that chat may.
    session.lock().unwrap().answering = Some("user-1".into());
    send(&w, &to, &[&third], "allow", None).await.unwrap();
    w.svc.chats.test_end(&to);
}

#[tokio::test]
async fn a_chat_whose_access_changed_while_the_card_was_up_is_asked_about_again() {
    let w = World::new();
    let (from, to) = (w.chat(json!({})), w.chat(json!({})));
    let refused = send_while(&w, &from, &[&to], "allow", None, || {
        w.row(short(&to), 200, json!({ "access": "full" }));
    })
    .await
    .unwrap_err();
    assert!(refused.message.contains("changed"), "{}", refused.message);
    assert_eq!(w.waiting(&to) + w.waiting(&from), 0);
}

#[tokio::test]
async fn only_a_listed_chats_own_agent_reaches_only_its_projects_chats() {
    let w = World::new();
    let (from, to) = (w.chat(json!({})), w.chat(json!({})));
    let elsewhere = w.chat(json!({ "projectId": "other" }));
    crate::chat_index::ensure_lead(
        serde_json::from_value(json!({
            "id": "lead-agent-1", "leadOf": "agent-1", "projectId": "project", "updatedAt": 100,
        }))
        .unwrap(),
    )
    .unwrap();
    let lead = "chat:lead-agent-1".to_string();
    for (bad, why) in [
        (&elsewhere, "another project"),
        (&lead, "own thread"),
        (&from, "itself"),
    ] {
        let refused = send(&w, &from, &[&to, bad], "allow", None)
            .await
            .unwrap_err();
        assert!(refused.message.contains(why), "{}", refused.message);
    }
    let twice = send(&w, &from, &[&to, &to], "allow", None).await;
    assert!(twice.unwrap_err().message.contains("named twice"));

    let seat = format!("{from}#second");
    for (chat, session) in [
        ("chat:orch-worker", "chat:orch-worker"),
        (from.as_str(), seat.as_str()),
        ("chat:unknown", "chat:unknown"),
    ] {
        let refused = chats_list(&w.svc.chats, chat, session, &json!({})).unwrap_err();
        assert_eq!(refused.outcome.reason_class, ReasonClass::ScopeRefused);
        assert!(!refused.message.is_empty());
    }
}

#[test]
fn the_list_says_what_each_chat_waits_for() {
    let w = World::new();
    let from = w.chat(json!({}));
    let (idle, busy, asks) = (w.chat(json!({})), w.chat(json!({})), w.chat(json!({})));
    let done = w.chat(json!({}));
    crate::chat_index::set_done(short(&done), Some(500)).unwrap();
    let elsewhere = w.chat(json!({ "projectId": "other" }));
    for key in [&busy, &asks] {
        w.svc.chats.test_launch(key);
        w.svc.chats.test_busy(key, true);
    }
    let card = crate::permission::test_ask(&asks, None);
    let states = |args: Value| -> std::collections::BTreeMap<String, String> {
        chats_list(&w.svc.chats, &from, &from, &args).unwrap()["chats"]
            .as_array()
            .unwrap()
            .iter()
            .map(|chat| {
                (
                    format!("chat:{}", chat["chat"].as_str().unwrap()),
                    chat["state"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    };
    let open = states(json!({}));
    assert_eq!(open[&idle], "idle");
    assert_eq!(open[&busy], "working");
    assert_eq!(open[&asks], "waiting on the person");
    assert_eq!(
        open.len(),
        3,
        "not itself, the done one or another project's"
    );
    let all = states(json!({ "includeDone": true }));
    assert_eq!(all[&done], "done");
    assert!(!all.contains_key(&elsewhere));
    crate::permission::decide(&card, crate::permission::Decision::Deny, false);
    w.svc.chats.test_end(&busy);
    w.svc.chats.test_end(&asks);
}
