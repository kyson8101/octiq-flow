use super::*;
use crate::agent_chat::{launch_seam, ChatAgent};
use crate::test_dir::TestDir;
use std::path::Path;

/// A lead with one report, a writable vault and a chat the host opened for
/// the lead's weekly review, all under a profile of the test's own.
struct Fix {
    svc: Services,
    chat: String,
    lead: crate::team::TeamAgent,
    report: crate::team::TeamAgent,
    vault: PathBuf,
    _process: crate::profile::Started,
    _home: TestDir,
}

fn services() -> Services {
    let mut svc = Services::at_profile();
    // The roster where a server keeps it, so a restart reads the same one.
    svc.handovers.team = crate::team::default_path();
    svc
}

fn draft(name: &str, reports_to: Option<String>) -> crate::team::TeamDraft {
    crate::team::TeamDraft {
        id: None,
        name: name.into(),
        role: "Writes code.".into(),
        agent: ChatAgent::Claude,
        model: "sonnet".into(),
        effort: Some("high".into()),
        access: Some(crate::agent_chat::Access::Auto),
        project_id: None,
        reports_to,
        avatar: None,
        team_id: None,
        persistent_prompt: None,
        desktop_tools: None,
        worker_servers: None,
    }
}

fn list_chat(key: &str) {
    crate::chat_index::upsert(
        serde_json::from_value(json!({
            "id": key.strip_prefix("chat:").unwrap(), "projectId": "p1", "title": "review", "updatedAt": 100,
        }))
        .unwrap(),
    )
    .unwrap();
}

impl Fix {
    fn new() -> Self {
        let home = TestDir::new("proposals");
        let process = crate::profile::started_in(&home.join("home"));
        crate::profile::create_dir_all(&crate::profile::profile_dir()).unwrap();
        let vault = home.join("vault");
        std::fs::create_dir_all(vault.join("agent-zone/agents")).unwrap();
        crate::memory_vault::Vault::profile()
            .configure(crate::memory_vault::Config {
                path: vault.to_string_lossy().into_owned(),
                writable: true,
            })
            .unwrap();
        let team = crate::team::default_path();
        let lead = crate::team::save(&team, draft("Head", None)).unwrap();
        let report = crate::team::save(&team, draft("Dev", Some(lead.id.clone()))).unwrap();
        for agent in [&lead, &report] {
            crate::team::create_memory_if_missing(
                &crate::memory_vault::Vault::profile(),
                "test",
                agent,
            )
            .unwrap();
        }
        let id = format!("review-{}", uuid::Uuid::new_v4());
        let chat = format!("chat:{id}");
        crate::team::record_lead(&team, &chat, &lead, "p1", false).unwrap();
        std::fs::write(
            crate::profile::profile_dir().join("weekly-review.json"),
            serde_json::to_vec(
                &json!({ "leads": { lead.id.clone(): { "since": 0, "reviewChats": [id] } } }),
            )
            .unwrap(),
        )
        .unwrap();
        list_chat(&chat);
        Self {
            svc: services(),
            chat,
            lead,
            report,
            vault,
            _process: process,
            _home: home,
        }
    }

    fn restart(&mut self) {
        self.svc = services();
    }

    fn propose(&self, action: Action, args: Value) -> Result<Value, Refusal> {
        propose(&self.svc, &self.chat, action, args)
            .now_or_never()
            .expect("a review chat's proposal never waits")
    }

    /// The id of a proposal that is now waiting.
    fn pending(&self, action: Action, args: Value) -> String {
        let answer = self.propose(action, args).unwrap_or_else(|r| {
            panic!("{action:?} was refused: {}", r.message);
        });
        assert_eq!(answer["status"], "pending", "{answer}");
        answer["proposal"].as_str().unwrap().to_owned()
    }

    /// The change made the ordinary way, its card allowed at once.
    fn directly(&self, action: Action, args: Value) {
        let today = LocalNow::system().date();
        run(&self.svc, &self.chat, action, args, &today, |_| {
            std::future::ready(Answer {
                decision: "allow",
                reason: String::new(),
            })
        })
        .now_or_never()
        .unwrap()
        .unwrap_or_else(|r| panic!("{action:?} was refused: {}", r.message));
    }

    fn answer(&self, id: &str, decision: Decision) -> bool {
        decide(&self.svc, id, decision).unwrap()
    }

    fn state(&self, id: &str) -> Option<State> {
        let inner = self.svc.proposals.lock().unwrap();
        inner
            .records
            .iter()
            .find(|r| r.id == id)
            .map(|r| r.state.clone())
    }

    fn outcome(&self, id: &str) -> (Outcome, String) {
        match self.state(id) {
            Some(State::Answered { outcome, text, .. }) => (outcome, text),
            other => panic!("not answered: {other:?}"),
        }
    }

    fn cards(&self) -> Vec<Value> {
        self.svc
            .proposals
            .cards(None)
            .iter()
            .map(|card| serde_json::to_value(card).unwrap())
            .collect()
    }

    fn note_path(&self, agent: &crate::team::TeamAgent) -> PathBuf {
        let listed = crate::team::list(&self.svc.handovers.team, None, true).unwrap();
        let note = listed
            .iter()
            .find(|a| a.id == agent.id)
            .and_then(|a| a.memory_note.clone())
            .unwrap();
        self.vault.join(note)
    }

    fn note(&self) -> String {
        std::fs::read_to_string(self.note_path(&self.lead)).unwrap()
    }

    fn add_entry(&self, text: &str) {
        let note = format!("{}\n## 2020-01-05\n\n{text}\n", self.note());
        std::fs::write(self.note_path(&self.lead), note).unwrap();
    }

    fn agents(&self) -> Vec<crate::team::TeamAgent> {
        crate::team::list(&self.svc.handovers.team, None, true).unwrap()
    }

    fn agent(&self, name: &str) -> Option<crate::team::TeamAgent> {
        self.agents().into_iter().find(|a| a.name == name)
    }

    fn policy(&self) -> String {
        crate::team_tools::Roster::read(&self.svc.handovers.team, Vec::new())
            .unwrap()
            .policy
            .text
    }

    fn teams(&self) -> Vec<String> {
        crate::team::teams(&self.svc.handovers.team)
            .unwrap()
            .into_iter()
            .map(|t| t.name)
            .collect()
    }
}

fn lessons() -> (Action, Value) {
    (
        Action::Lessons,
        json!({ "lessons": "- Check before saying." }),
    )
}

fn skill(name: &str, body: &str, replace: bool) -> Value {
    json!({ "name": name, "description": "Weekly notes.", "body": body, "replace": replace })
}

fn skill_file(name: &str) -> PathBuf {
    crate::skill_propose::skills_dir(&crate::paths::home_dir().unwrap())
        .join(name)
        .join("SKILL.md")
}

/// The scratch home is one for the whole run, so each skill has its own name.
fn skill_name() -> String {
    format!("notes-{}", uuid::Uuid::new_v4().simple())
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn a_card_waits_through_a_restart_however_long_and_applies_once() {
    let mut fix = Fix::new();
    let before = fix.note();
    let (action, args) = lessons();
    let id = fix.pending(action, args);
    assert_eq!(fix.note(), before, "nothing is written before the Allow");
    let card = fix.cards();
    assert_eq!(card.len(), 1);
    assert_eq!(card[0]["chatKey"], json!(fix.chat));
    assert_eq!(card[0]["durable"], true);
    assert!(card[0].to_string().contains("- Check before saying."));

    // Days later, by another server: the card has no clock to run out.
    let file = fix.svc.proposals.path.clone();
    let mut stored: Value = serde_json::from_str(&read(&file)).unwrap();
    stored[0]["createdAt"] = json!(0);
    std::fs::write(&file, stored.to_string()).unwrap();
    fix.restart();
    assert_eq!(fix.cards(), card, "the same card, with the same content");

    assert!(fix.answer(&id, Decision::Allow));
    let after = fix.note();
    assert_eq!(after.matches("- Check before saying.").count(), 1);
    let (outcome, text) = fix.outcome(&id);
    assert_eq!(outcome, Outcome::Saved, "{text}");
    assert!(!text.contains(&*fix.vault.to_string_lossy()), "{text}");
    assert!(!text.contains("receipt"), "{text}");
    assert!(fix.cards().is_empty());

    // A second press, from this browser or another.
    assert!(!fix.answer(&id, Decision::Allow));
    assert!(!fix.answer(&id, Decision::Deny));
    assert_eq!(fix.note(), after);
}

#[test]
fn a_deny_changes_nothing_and_an_abstain_is_no_answer() {
    let fix = Fix::new();
    let before = fix.note();
    let (action, args) = lessons();
    let id = fix.pending(action, args);
    assert!(!fix.answer(&id, Decision::Abstain));
    assert_eq!(fix.cards().len(), 1);
    assert!(fix.answer(&id, Decision::Deny));
    assert_eq!(fix.note(), before);
    assert_eq!(fix.outcome(&id).0, Outcome::Declined);
    assert!(!fix.answer(&id, Decision::Allow));
    assert_eq!(fix.note(), before);
}

/// Every byte a card could change: the vault, the roster and the skills the
/// run's scratch home holds under `skill`.
fn bytes(fix: &Fix, skill: &str) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    fn walk(at: &Path, into: &mut std::collections::BTreeMap<PathBuf, Vec<u8>>) {
        if at.is_dir() {
            for entry in std::fs::read_dir(at).unwrap() {
                walk(&entry.unwrap().path(), into);
            }
        } else if let Ok(held) = std::fs::read(at) {
            into.insert(at.to_owned(), held);
        }
    }
    let mut found = std::collections::BTreeMap::new();
    walk(&fix.vault, &mut found);
    walk(&fix.svc.handovers.team, &mut found);
    walk(&skill_file(skill), &mut found);
    found
}

/// The second run must come out exactly as the first for every kind, or a
/// late Allow would refuse everything as stale.
#[test]
fn a_late_allow_applies_every_kind_of_card() {
    let mut fix = Fix::new();
    let name = skill_name();
    let allow = |fix: &mut Fix, action: Action, args: Value| {
        let before = bytes(fix, &name);
        let id = fix.pending(action, args);
        assert_eq!(
            bytes(fix, &name),
            before,
            "{action:?} wrote before its Allow"
        );
        fix.restart();
        assert!(fix.answer(&id, Decision::Allow));
        let (outcome, text) = fix.outcome(&id);
        assert_eq!(outcome, Outcome::Saved, "{action:?}: {text}");
    };

    let (action, args) = lessons();
    allow(&mut fix, action, args);
    assert!(fix.note().contains("- Check before saying."));

    fix.add_entry("An old entry.");
    allow(&mut fix, Action::Archive, json!({ "before": "2021-01-01" }));
    assert!(!fix.note().contains("An old entry."));
    let archive = fix.note_path(&fix.lead).with_file_name("memory-archive.md");
    assert!(read(&archive).contains("An old entry."));

    allow(&mut fix, Action::Skill, skill(&name, "Do it.\n", false));
    assert!(read(&skill_file(&name)).contains("Do it."));

    let lead = fix.lead.id.clone();
    allow(
        &mut fix,
        Action::Register,
        json!({ "name": "Nia", "provider": "claude", "model": "sonnet", "role": "Tests.", "reportsTo": lead }),
    );
    assert!(fix.agent("Nia").is_some());

    allow(
        &mut fix,
        Action::Update,
        json!({ "agent": "Dev", "role": "Reviews code." }),
    );
    assert_eq!(fix.agent("Dev").unwrap().role, "Reviews code.");

    allow(&mut fix, Action::Policy, json!({ "policy": "Be brief." }));
    assert_eq!(fix.policy(), "Be brief.");

    allow(
        &mut fix,
        Action::TeamCreate,
        json!({ "name": "Crew", "members": ["Dev"] }),
    );
    assert_eq!(fix.teams(), ["Crew"]);

    allow(
        &mut fix,
        Action::TeamUpdate,
        json!({ "team": "Crew", "name": "Crew Two" }),
    );
    assert_eq!(fix.teams(), ["Crew Two"]);

    allow(&mut fix, Action::Delete, json!({ "agent": "Nia" }));
    assert!(fix.agent("Nia").is_none());
}

/// Propose, change the target some other way, then Allow: nothing is written.
fn refused_as_stale(fix: &Fix, action: Action, args: Value, change: impl FnOnce(&Fix)) {
    let id = fix.pending(action, args);
    change(fix);
    let snapshot = |fix: &Fix| {
        (
            fix.note(),
            format!("{:?}", fix.agents()),
            fix.policy(),
            fix.teams(),
        )
    };
    let changed = snapshot(fix);
    assert!(fix.answer(&id, Decision::Allow));
    let (outcome, text) = fix.outcome(&id);
    assert_eq!(outcome, Outcome::Stale, "{action:?}: {text}");
    assert!(text.contains("nothing was written"), "{text}");
    assert_eq!(snapshot(fix), changed, "{action:?} wrote over the change");
}

#[test]
fn a_target_that_changed_since_the_card_is_refused_for_every_kind() {
    let update_dev = |role: &'static str| {
        move |fix: &Fix| fix.directly(Action::Update, json!({ "agent": "Dev", "role": role }))
    };

    let fix = Fix::new();
    let (action, args) = lessons();
    refused_as_stale(&fix, action, args, |fix| {
        fix.directly(Action::Lessons, json!({ "lessons": "- Someone else's." }));
    });

    let fix = Fix::new();
    fix.add_entry("An old entry.");
    refused_as_stale(
        &fix,
        Action::Archive,
        json!({ "before": "2021-01-01" }),
        |fix| {
            let edited = fix.note().replace("An old entry.", "An edited entry.");
            std::fs::write(fix.note_path(&fix.lead), edited).unwrap();
        },
    );
    let archive = fix.note_path(&fix.lead).with_file_name("memory-archive.md");
    assert!(!archive.exists());

    for replace in [false, true] {
        let fix = Fix::new();
        let name = skill_name();
        if replace {
            fix.directly(Action::Skill, skill(&name, "First.\n", false));
        }
        refused_as_stale(
            &fix,
            Action::Skill,
            skill(&name, "Mine.\n", replace),
            |_| {
                std::fs::create_dir_all(skill_file(&name).parent().unwrap()).unwrap();
                std::fs::write(skill_file(&name), "Theirs.\n").unwrap();
            },
        );
        assert_eq!(read(&skill_file(&name)), "Theirs.\n");
    }

    let fix = Fix::new();
    refused_as_stale(
        &fix,
        Action::Register,
        json!({ "name": "Nia", "provider": "claude", "model": "sonnet", "role": "Tests.", "reportsTo": fix.lead.id }),
        |fix| {
            crate::team::save(&fix.svc.handovers.team, draft("Nia", None)).unwrap();
        },
    );

    let fix = Fix::new();
    refused_as_stale(
        &fix,
        Action::Update,
        json!({ "agent": "Dev", "role": "Mine." }),
        update_dev("Theirs."),
    );

    let fix = Fix::new();
    refused_as_stale(
        &fix,
        Action::Delete,
        json!({ "agent": "Dev" }),
        update_dev("Changed."),
    );

    let fix = Fix::new();
    refused_as_stale(&fix, Action::Policy, json!({ "policy": "Mine." }), |fix| {
        fix.directly(Action::Policy, json!({ "policy": "Theirs." }));
    });

    let fix = Fix::new();
    refused_as_stale(
        &fix,
        Action::TeamCreate,
        json!({ "name": "Crew", "members": ["Dev"] }),
        |fix| fix.directly(Action::TeamCreate, json!({ "name": "Crew" })),
    );

    let fix = Fix::new();
    fix.directly(Action::TeamCreate, json!({ "name": "Crew" }));
    refused_as_stale(
        &fix,
        Action::TeamUpdate,
        json!({ "team": "Crew", "addMembers": ["Dev"] }),
        |fix| {
            fix.directly(
                Action::TeamUpdate,
                json!({ "team": "Crew", "name": "Other" }),
            )
        },
    );
}

/// The card shows what a change does, not all of what it was made from.
#[test]
fn a_change_the_card_does_not_show_is_still_stale() {
    // The policy was changed and put back: the same words, a newer save.
    let fix = Fix::new();
    fix.directly(Action::Policy, json!({ "policy": "Now." }));
    refused_as_stale(&fix, Action::Policy, json!({ "policy": "Mine." }), |fix| {
        fix.directly(Action::Policy, json!({ "policy": "Theirs." }));
        fix.directly(Action::Policy, json!({ "policy": "Now." }));
    });
    assert_eq!(fix.policy(), "Now.");

    // The record was saved again, with nothing the card shows changed.
    let fix = Fix::new();
    refused_as_stale(
        &fix,
        Action::Update,
        json!({ "agent": "Dev", "role": "Mine." }),
        |fix| {
            let mut same = draft("Dev", Some(fix.lead.id.clone()));
            same.id = Some(fix.report.id.clone());
            crate::team::save(&fix.svc.handovers.team, same).unwrap();
        },
    );
}

#[test]
fn authority_lost_since_the_card_refuses_the_allow() {
    // The target moved out from under the lead.
    let fix = Fix::new();
    refused_as_stale(
        &fix,
        Action::Update,
        json!({ "agent": "Dev", "role": "Mine." }),
        |fix| {
            let mut moved = draft("Dev", None);
            moved.id = Some(fix.report.id.clone());
            crate::team::save(&fix.svc.handovers.team, moved).unwrap();
        },
    );

    // Someone above the target moved: its own record, and so the card, is
    // as it was, but it is out of the lead's part of the roster.
    let fix = Fix::new();
    let team = fix.svc.handovers.team.clone();
    let mid = crate::team::save(&team, draft("Mid", Some(fix.lead.id.clone()))).unwrap();
    crate::team::save(&team, draft("Leaf", Some(mid.id.clone()))).unwrap();
    refused_as_stale(
        &fix,
        Action::Update,
        json!({ "agent": "Leaf", "role": "Mine." }),
        |fix| {
            let mut moved = draft("Mid", None);
            moved.id = Some(mid.id.clone());
            crate::team::save(&fix.svc.handovers.team, moved).unwrap();
        },
    );
    assert_ne!(fix.agent("Leaf").unwrap().role, "Mine.");

    // The proposer is no longer a lead at the top.
    let fix = Fix::new();
    let (action, args) = lessons();
    refused_as_stale(&fix, action, args, |fix| {
        let team = &fix.svc.handovers.team;
        let boss = crate::team::save(team, draft("Boss", None)).unwrap();
        let mut demoted = draft("Head", Some(boss.id));
        demoted.id = Some(fix.lead.id.clone());
        crate::team::save(team, demoted).unwrap();
    });
}

#[test]
fn a_vault_turned_read_only_takes_no_write() {
    let fix = Fix::new();
    let before = fix.note();
    let (action, args) = lessons();
    let id = fix.pending(action, args);
    crate::memory_vault::Vault::profile()
        .configure(crate::memory_vault::Config {
            path: fix.vault.to_string_lossy().into_owned(),
            writable: false,
        })
        .unwrap();
    assert!(fix.answer(&id, Decision::Allow));
    assert_ne!(fix.outcome(&id).0, Outcome::Saved);
    assert_eq!(fix.note(), before);
}

#[test]
fn the_same_proposal_again_is_the_same_card() {
    let fix = Fix::new();
    let (action, args) = lessons();
    let first = fix.pending(action, args.clone());
    assert_eq!(fix.pending(action, args), first);
    assert_eq!(fix.cards().len(), 1);
    // Another text for the same note is another card, and the later answer
    // to it is safe.
    let other = fix.pending(Action::Lessons, json!({ "lessons": "- Other." }));
    assert_ne!(other, first);
    assert_eq!(fix.cards().len(), 2);
    assert!(fix.answer(&first, Decision::Allow));
    assert!(fix.answer(&other, Decision::Allow));
    assert_eq!(fix.outcome(&other).0, Outcome::Stale);
    assert!(!fix.note().contains("- Other."));
}

/// A folder where the store's file goes: it can be neither read nor written.
fn block(path: &Path) {
    let _ = std::fs::remove_file(path);
    std::fs::create_dir(path).unwrap();
}

#[test]
fn a_proposal_that_cannot_be_saved_claims_no_card() {
    let fix = Fix::new();
    let before = fix.note();
    // Read once first, so only the write meets the folder.
    assert!(fix.cards().is_empty());
    block(&fix.svc.proposals.path);
    let (action, args) = lessons();
    let refused = fix.propose(action, args).unwrap_err();
    assert!(
        refused.message.contains("no card is shown"),
        "{}",
        refused.message
    );
    assert!(fix.cards().is_empty());
    assert_eq!(fix.note(), before);
}

#[test]
fn an_allow_that_cannot_be_recorded_applies_nothing_and_a_deny_stands() {
    let fix = Fix::new();
    let before = fix.note();
    let (action, args) = lessons();
    let id = fix.pending(action, args);
    block(&fix.svc.proposals.path);
    let error = decide(&fix.svc, &id, Decision::Allow).unwrap_err();
    assert!(error.contains("Nothing was applied"), "{error}");
    assert_eq!(fix.note(), before);
    assert_eq!(fix.cards().len(), 1, "the card stays");

    assert!(fix.answer(&id, Decision::Deny));
    assert_eq!(fix.outcome(&id).0, Outcome::Declined);
    assert!(fix.svc.proposals.owes());
    std::fs::remove_dir(&fix.svc.proposals.path).unwrap();
    fix.svc.proposals.settle().unwrap();
    assert!(!fix.svc.proposals.owes());
    assert!(read(&fix.svc.proposals.path).contains("declined"));
}

#[test]
fn a_stop_between_the_allow_and_its_result_is_unconfirmed_and_never_run_again() {
    let mut fix = Fix::new();
    let before = fix.note();
    let (action, args) = lessons();
    let id = fix.pending(action, args);
    // The Allow is saved; the server stops before anything else.
    fix.svc
        .proposals
        .take(&id, Decision::Allow)
        .unwrap()
        .unwrap();
    fix.restart();
    assert_eq!(fix.outcome(&id).0, Outcome::Unconfirmed);
    assert!(fix.cards().is_empty());
    assert!(!fix.answer(&id, Decision::Allow));
    assert_eq!(fix.note(), before);
}

fn told(chat: &str, id: &str) -> usize {
    let prefix = format!("{TURN}{id}-");
    crate::transcript::since(chat, 0)
        .into_iter()
        .filter(|item| item.event["type"] == "user")
        .filter(|item| {
            item.event["uuid"]
                .as_str()
                .is_some_and(|uuid| uuid.starts_with(&prefix))
        })
        .count()
}

fn held(fix: &Fix) -> usize {
    fix.svc.proposals.lock().unwrap().records.len()
}

#[test]
fn the_answer_reaches_the_leads_chat_once_across_passes_and_a_restart() {
    let mut fix = Fix::new();
    let (action, args) = lessons();
    let id = fix.pending(action, args);
    let _child = fix.svc.chats.test_hold(&fix.chat, ChatAgent::Claude, false);
    deliver(&fix.svc);
    assert_eq!(told(&fix.chat, &id), 0, "nothing to tell before the answer");
    assert!(fix.answer(&id, Decision::Allow));
    let file = fix.svc.proposals.path.clone();
    let answered = read(&file);
    deliver(&fix.svc);
    deliver(&fix.svc);
    assert_eq!(told(&fix.chat, &id), 1);
    assert_eq!(held(&fix), 0, "told, so no longer held");
    fix.svc.chats.test_end(&fix.chat);

    // Told, and stopped before the record was dropped.
    std::fs::write(&file, answered).unwrap();
    fix.restart();
    let _child = fix.svc.chats.test_hold(&fix.chat, ChatAgent::Claude, false);
    deliver(&fix.svc);
    assert_eq!(told(&fix.chat, &id), 1);
    assert_eq!(held(&fix), 0);
    fix.svc.chats.test_end(&fix.chat);
}

#[test]
fn an_answer_queued_behind_a_running_turn_is_held_until_it_leaves_the_queue() {
    let fix = Fix::new();
    let (action, args) = lessons();
    let id = fix.pending(action, args);
    let _child = fix.svc.chats.test_hold(&fix.chat, ChatAgent::Claude, true);
    assert!(fix.answer(&id, Decision::Deny));
    deliver(&fix.svc);
    deliver(&fix.svc);
    assert_eq!(told(&fix.chat, &id), 1);
    assert_eq!(held(&fix), 1, "a queue is memory only");
    fix.svc.chats.test_end(&fix.chat);
}

#[test]
fn an_idle_chat_is_woken_by_the_answer_after_a_restart() {
    let mut fix = Fix::new();
    let cwd = fix.vault.to_string_lossy().into_owned();
    fix.svc.chats.test_remember_start(&fix.chat, &cwd);
    let _child = fix.svc.chats.test_hold(&fix.chat, ChatAgent::Claude, true);
    let (action, args) = lessons();
    let id = fix.pending(action, args);
    fix.svc.chats.test_end(&fix.chat);
    fix.restart();
    assert!(fix.answer(&id, Decision::Deny));
    assert!(!fix.svc.chats.has_process(&fix.chat));
    launch_seam::set("cat >/dev/null".into());
    deliver(&fix.svc);
    assert!(
        fix.svc.chats.has_process(&fix.chat),
        "the chat was started again"
    );
    let again = fix
        .svc
        .chats
        .question_origin(&fix.chat, None, None)
        .unwrap();
    assert_eq!(
        serde_json::to_value(again).unwrap()["start"]["session_id"],
        json!(format!("session-{}", fix.chat)),
        "in the conversation that asked"
    );
    assert_eq!(told(&fix.chat, &id), 1);
    let text = crate::transcript::since(&fix.chat, 0)
        .into_iter()
        .map(|item| item.event.to_string())
        .collect::<String>();
    assert!(text.contains("Declined"), "{text}");
    let _ = crate::agent_chat::chat_stop_impl(&fix.svc.chats, fix.chat.clone());
}

#[test]
fn an_answer_no_chat_can_take_yet_is_kept_and_tried_again() {
    let fix = Fix::new();
    let (action, args) = lessons();
    let id = fix.pending(action, args);
    assert!(fix.answer(&id, Decision::Deny));
    deliver(&fix.svc);
    assert_eq!(held(&fix), 1);
    assert_eq!(told(&fix.chat, &id), 0);
    let _child = fix.svc.chats.test_hold(&fix.chat, ChatAgent::Claude, false);
    // The wait between tries, over.
    fix.svc.proposals.delivering.lock().unwrap().after.clear();
    deliver(&fix.svc);
    assert_eq!(told(&fix.chat, &id), 1);
    fix.svc.chats.test_end(&fix.chat);
}

#[test]
fn a_trashed_chat_keeps_its_cards_and_a_purged_one_loses_them() {
    let fix = Fix::new();
    let (action, args) = lessons();
    fix.pending(action, args);
    let row = fix.chat.strip_prefix("chat:").unwrap();
    assert!(crate::chat_index::trash(row, None, None).unwrap());
    deliver(&fix.svc);
    assert_eq!(held(&fix), 1, "kept for a restore");
    crate::chat_index::remove(row).unwrap();
    deliver(&fix.svc);
    assert_eq!(held(&fix), 0, "nobody can answer it or be told");
}

#[test]
fn the_persons_commands_list_answer_and_guard_completion() {
    let fix = Fix::new();
    let (action, args) = lessons();
    let id = fix.pending(action, args);
    let dispatch = |cmd: &str, args: Value| crate::dispatch::dispatch(&fix.svc, cmd, args);
    let pending = dispatch("permission_pending", json!({})).unwrap();
    assert!(pending
        .as_array()
        .unwrap()
        .iter()
        .any(|card| card["id"] == json!(id)));
    let refused = dispatch("chat_complete", json!({ "chatKey": fix.chat })).unwrap_err();
    assert!(refused.contains("Answer them first"), "{refused}");
    let answered = dispatch(
        "permission_decide",
        json!({ "id": id, "decision": "allow" }),
    )
    .unwrap();
    assert_eq!(answered, json!(true));
    assert!(fix.note().contains("- Check before saying."));
    let again = dispatch(
        "permission_decide",
        json!({ "id": id, "decision": "allow" }),
    )
    .unwrap();
    assert_eq!(again, json!(false));
}

#[tokio::test]
async fn a_chat_the_host_did_not_open_for_a_review_waits_on_its_card_as_ever() {
    let fix = Fix::new();
    let other = format!("chat:task-{}", uuid::Uuid::new_v4());
    crate::team::record_lead(&fix.svc.handovers.team, &other, &fix.lead, "p1", false).unwrap();
    list_chat(&other);
    let before = fix.note();
    let asked = propose(
        &fix.svc,
        &other,
        Action::Lessons,
        json!({ "lessons": "- Never.", "waitSeconds": 1 }),
    )
    .await;
    assert!(asked.is_err(), "nobody allowed it: {asked:?}");
    assert!(fix.cards().is_empty());
    assert_eq!(fix.note(), before);
}
