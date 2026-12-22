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

/// This test's own roster. Not `team::default_path`: other tests point that
/// elsewhere for the whole process while they run.
fn roster() -> PathBuf {
    crate::profile::profile_dir().join("team.json")
}

fn services() -> Services {
    let mut svc = Services::at_profile();
    // The roster where a server keeps it, so a restart reads the same one.
    svc.handovers.team = roster();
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
        let team = roster();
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
        run(&self.svc, &self.chat, action, args, &today, true, |_| {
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

/// An `agent_update_many` setting one field of two agents to the same value.
fn many(field: &str, value: &str, agents: [&str; 2]) -> Value {
    let changes = agents.map(|agent| json!({ "agent": agent, field: value }));
    json!({ "changes": changes })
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

    // Model and effort alone are saved with no card elsewhere, never here.
    allow(
        &mut fix,
        Action::Update,
        json!({ "agent": "Dev", "effort": "low" }),
    );
    assert_eq!(fix.agent("Dev").unwrap().effort.as_deref(), Some("low"));

    allow(
        &mut fix,
        Action::UpdateMany,
        many("effort", "medium", ["Dev", "Nia"]),
    );
    for name in ["Dev", "Nia"] {
        assert_eq!(fix.agent(name).unwrap().effort.as_deref(), Some("medium"));
    }
    let told = fix
        .svc
        .proposals
        .lock()
        .unwrap()
        .records
        .iter()
        .rev()
        .find_map(|r| match &r.state {
            State::Answered { text, .. } if r.action == Action::UpdateMany => Some(text.clone()),
            _ => None,
        })
        .unwrap();
    // The lead is told who changed, not sent every agent's whole record.
    assert!(told.contains(r#""updated":["Dev","Nia"]"#), "{told}");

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

    // What is left of the change is effort alone, which needs no card in an
    // ordinary chat: the stored card is still compared, not passed by.
    let fix = Fix::new();
    refused_as_stale(
        &fix,
        Action::Update,
        json!({ "agent": "Dev", "role": "Mine.", "effort": "low" }),
        update_dev("Mine."),
    );

    // One agent of a list changed: none of the list is saved.
    let fix = Fix::new();
    crate::team::save(
        &fix.svc.handovers.team,
        draft("Ann", Some(fix.lead.id.clone())),
    )
    .unwrap();
    refused_as_stale(
        &fix,
        Action::UpdateMany,
        many("role", "Mine.", ["Ann", "Dev"]),
        update_dev("Mine."),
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
    let mut both = many("role", "Mine.", ["Ann", "Dev"]);
    both["waitSeconds"] = json!(1);
    for (action, args) in [
        (Action::Update, json!({ "agent": "Dev", "role": "Mine." })),
        (Action::UpdateMany, both),
    ] {
        let fix = Fix::new();
        crate::team::save(
            &fix.svc.handovers.team,
            draft("Ann", Some(fix.lead.id.clone())),
        )
        .unwrap();
        refused_as_stale(&fix, action, args, |fix| {
            let mut same = draft("Dev", Some(fix.lead.id.clone()));
            same.id = Some(fix.report.id.clone());
            crate::team::save(&fix.svc.handovers.team, same).unwrap();
        });
    }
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

    // Model and effort alone, one agent or a list, wait on nobody here.
    let saved = propose(
        &fix.svc,
        &other,
        Action::Update,
        json!({ "agent": "Dev", "effort": "low", "waitSeconds": 1 }),
    )
    .await
    .unwrap_or_else(|r| panic!("{}", r.message));
    assert_eq!(saved["status"], "saved");
    assert_eq!(fix.agent("Dev").unwrap().effort.as_deref(), Some("low"));
    let mut list = many("effort", "medium", ["Head", "Dev"]);
    list["waitSeconds"] = json!(1);
    let saved = propose(&fix.svc, &other, Action::UpdateMany, list)
        .await
        .unwrap_or_else(|r| panic!("{}", r.message));
    assert_eq!(saved["status"], "saved");
    assert_eq!(fix.agent("Dev").unwrap().effort.as_deref(), Some("medium"));
}

/// This may be a review chat, so the change is not saved without a card.
#[tokio::test]
async fn an_unreadable_review_record_leaves_no_change_without_a_card() {
    let fix = Fix::new();
    std::fs::write(
        crate::profile::profile_dir().join("weekly-review.json"),
        "not json",
    )
    .unwrap();
    let asked = propose(
        &fix.svc,
        &fix.chat,
        Action::Update,
        json!({ "agent": "Dev", "effort": "low", "waitSeconds": 1 }),
    )
    .await;
    assert!(asked.is_err(), "nobody allowed it: {asked:?}");
    assert_eq!(fix.agent("Dev").unwrap().effort.as_deref(), Some("high"));
}

// Review findings on the stored cards. Each holds the exact point open with
// `test_hook` where a race is meant, never a sleep to hit it.

fn copy_folder(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_folder(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn connect_vault(path: &Path) {
    crate::memory_vault::Vault::profile()
        .configure(crate::memory_vault::Config {
            path: path.to_string_lossy().into_owned(),
            writable: true,
        })
        .unwrap();
}

/// Every file of a vault, by the path inside it.
fn vault_bytes(vault: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    fn walk(root: &Path, at: &Path, into: &mut std::collections::BTreeMap<PathBuf, Vec<u8>>) {
        for entry in std::fs::read_dir(at).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, into);
            } else {
                let inside = path.strip_prefix(root).unwrap().to_owned();
                into.insert(inside, std::fs::read(&path).unwrap());
            }
        }
    }
    let mut found = std::collections::BTreeMap::new();
    walk(vault, vault, &mut found);
    found
}

#[test]
fn a_stored_allow_writes_only_to_the_vault_it_was_proposed_from() {
    for archive in [false, true] {
        // Reconnected while the card waited, and reconnected between the
        // comparison and the write.
        for late in [false, true] {
            let fix = Fix::new();
            let (action, args) = if archive {
                fix.add_entry("An old entry.");
                (Action::Archive, json!({ "before": "2021-01-01" }))
            } else {
                lessons()
            };
            let id = fix.pending(action, args);
            let other = fix._home.join("other-vault");
            copy_folder(&fix.vault, &other);
            let before = (vault_bytes(&fix.vault), vault_bytes(&other));
            if late {
                let other = other.clone();
                crate::test_hook::at("apply.compared", move || connect_vault(&other));
            } else {
                connect_vault(&other);
            }
            assert!(fix.answer(&id, Decision::Allow));
            let (outcome, text) = fix.outcome(&id);
            assert_eq!(outcome, Outcome::Stale, "{action:?} {late}: {text}");
            assert_eq!(
                (vault_bytes(&fix.vault), vault_bytes(&other)),
                before,
                "{action:?}, late {late}"
            );
        }
    }
}

/// Head over Mid over Leaf.
fn three_deep(fix: &Fix) -> crate::team::TeamAgent {
    let team = &fix.svc.handovers.team;
    let mid = crate::team::save(team, draft("Mid", Some(fix.lead.id.clone()))).unwrap();
    crate::team::save(team, draft("Leaf", Some(mid.id.clone()))).unwrap();
    mid
}

/// The lead gets a manager of their own, so has no authority to propose.
fn demote_lead(team: &Path, lead: &str) {
    let boss = crate::team::save(team, draft("Boss", None)).unwrap();
    let mut demoted = draft("Head", Some(boss.id));
    demoted.id = Some(lead.to_owned());
    crate::team::save(team, demoted).unwrap();
}

fn roster_after(fix: &Fix) -> String {
    let skip = ["Boss", "Mid"];
    let agents: Vec<_> = fix
        .agents()
        .into_iter()
        .filter(|a| !skip.contains(&a.name.as_str()) && a.name != "Head")
        .collect();
    format!("{agents:?} {} {:?}", fix.policy(), fix.teams())
}

#[test]
fn authority_lost_between_the_check_and_the_roster_save_writes_nothing() {
    let register = |fix: &Fix| {
        let mid = fix.agent("Mid").unwrap().id;
        (
            Action::Register,
            json!({ "name": "Nia", "provider": "claude", "model": "sonnet", "role": "Tests.", "reportsTo": mid }),
        )
    };
    let doors: [(&str, &dyn Fn(&Fix) -> (Action, Value)); 7] = [
        ("register", &register),
        ("update", &|_| {
            (Action::Update, json!({ "agent": "Leaf", "role": "Mine." }))
        }),
        ("delete", &|_| (Action::Delete, json!({ "agent": "Leaf" }))),
        ("update_many", &|_| {
            (Action::UpdateMany, many("role", "Mine.", ["Leaf", "Dev"]))
        }),
        ("policy", &|_| {
            (Action::Policy, json!({ "policy": "Mine." }))
        }),
        ("team_create", &|_| {
            (
                Action::TeamCreate,
                json!({ "name": "Crew", "members": ["Leaf"] }),
            )
        }),
        ("team_update", &|fix| {
            fix.directly(Action::TeamCreate, json!({ "name": "Other" }));
            (
                Action::TeamUpdate,
                json!({ "team": "Other", "addMembers": ["Leaf"] }),
            )
        }),
    ];
    for (door, proposal) in doors {
        let fix = Fix::new();
        three_deep(&fix);
        let (action, args) = proposal(&fix);
        let id = fix.pending(action, args);
        let before = roster_after(&fix);
        let (team, lead) = (fix.svc.handovers.team.clone(), fix.lead.id.clone());
        crate::test_hook::at("apply.compared", move || demote_lead(&team, &lead));
        assert!(fix.answer(&id, Decision::Allow));
        let (outcome, text) = fix.outcome(&id);
        assert_eq!(outcome, Outcome::Stale, "{door}: {text}");
        assert_eq!(roster_after(&fix), before, "{door}");
    }
}

#[test]
fn a_target_moved_out_of_the_leads_part_before_the_roster_save_is_left_alone() {
    // The last two put an agent under Mid: the manager is a target too.
    let doors: [(Action, fn(&str) -> Value); 6] = [
        (
            Action::Update,
            |_| json!({ "agent": "Leaf", "role": "Mine." }),
        ),
        (Action::Delete, |_| json!({ "agent": "Leaf" })),
        (Action::UpdateMany, |_| {
            many("role", "Mine.", ["Dev", "Leaf"])
        }),
        (
            Action::TeamCreate,
            |_| json!({ "name": "Crew", "members": ["Leaf"] }),
        ),
        (
            Action::Register,
            |mid| json!({ "name": "Nia", "provider": "claude", "model": "sonnet", "role": "Tests.", "reportsTo": mid }),
        ),
        (
            Action::Update,
            |mid| json!({ "agent": "Dev", "reportsTo": mid }),
        ),
    ];
    for (action, args) in doors {
        let fix = Fix::new();
        let mid = three_deep(&fix);
        let id = fix.pending(action, args(&mid.id));
        let before = roster_after(&fix);
        let team = fix.svc.handovers.team.clone();
        crate::test_hook::at("apply.compared", move || {
            let mut moved = draft("Mid", None);
            moved.id = Some(mid.id);
            crate::team::save(&team, moved).unwrap();
        });
        assert!(fix.answer(&id, Decision::Allow));
        let (outcome, text) = fix.outcome(&id);
        assert_eq!(outcome, Outcome::Stale, "{action:?}: {text}");
        assert_eq!(roster_after(&fix), before, "{action:?}");
    }
}

/// Run both on threads of their own, in this test's process.
fn both<T: Send>(one: impl FnOnce() -> T + Send, two: impl FnOnce() -> T + Send) -> (T, T) {
    let process = crate::profile::this_process();
    let process = &process;
    std::thread::scope(|scope| {
        let a = scope.spawn(move || {
            let _process = process.join();
            one()
        });
        let b = scope.spawn(move || {
            let _process = process.join();
            two()
        });
        (a.join().unwrap(), b.join().unwrap())
    })
}

#[test]
fn two_answers_to_one_card_at_once_only_one_wins() {
    for second in [Decision::Allow, Decision::Deny] {
        let fix = Fix::new();
        let (action, args) = lessons();
        let id = fix.pending(action, args);
        let before = fix.note();
        // Both have read the card before either takes it.
        let meet = std::sync::Arc::new(std::sync::Barrier::new(2));
        let press = |decision| {
            let (meet, svc, id) = (meet.clone(), &fix.svc, &id);
            move || {
                crate::test_hook::at("decide.read", move || {
                    meet.wait();
                });
                decide(svc, id, decision).unwrap()
            }
        };
        let (first, other) = both(press(Decision::Allow), press(second));
        assert!(first ^ other, "{second:?}: {first} {other}");
        let (outcome, text) = fix.outcome(&id);
        match outcome {
            Outcome::Saved => {
                assert_eq!(fix.note().matches("- Check before saying.").count(), 1)
            }
            Outcome::Declined => assert_eq!(fix.note(), before),
            _ => panic!("{second:?}: {outcome:?} {text}"),
        }
    }
}

#[test]
fn two_cards_for_one_skill_allowed_at_once_never_overwrite() {
    for replace in [false, true] {
        let fix = Fix::new();
        let name = skill_name();
        if replace {
            fix.directly(Action::Skill, skill(&name, "First.\n", false));
        }
        let one = fix.pending(Action::Skill, skill(&name, "One.\n", replace));
        let two = fix.pending(Action::Skill, skill(&name, "Two.\n", replace));
        // Each waits, past its last comparison, for the other to get there
        // too. It can only if nothing holds them apart.
        let there = std::sync::Arc::new((Mutex::new(0), std::sync::Condvar::new()));
        let press = |id| {
            let (there, svc) = (there.clone(), &fix.svc);
            move || {
                crate::test_hook::at("skill.compared", move || {
                    let (count, met) = &*there;
                    let mut count = count.lock().unwrap();
                    *count += 1;
                    met.notify_all();
                    let _ = met.wait_timeout_while(count, Duration::from_secs(2), |n| *n < 2);
                });
                decide(svc, id, Decision::Allow).unwrap()
            }
        };
        both(press(&one), press(&two));
        let outcomes = [fix.outcome(&one).0, fix.outcome(&two).0];
        let saved = outcomes.iter().filter(|o| **o == Outcome::Saved).count();
        let stale = outcomes.iter().filter(|o| **o == Outcome::Stale).count();
        assert_eq!((saved, stale), (1, 1), "replace {replace}: {outcomes:?}");
        let winner = if outcomes[0] == Outcome::Saved {
            "One."
        } else {
            "Two."
        };
        assert!(read(&skill_file(&name)).contains(winner));
    }
}

/// The turn id an answered proposal is told under now.
fn turn_of(fix: &Fix, id: &str) -> String {
    let inner = fix.svc.proposals.lock().unwrap();
    inner
        .records
        .iter()
        .find(|r| r.id == id)
        .unwrap()
        .turn()
        .unwrap()
}

/// The text of every message the chat's record holds about `id`.
fn messages(chat: &str, id: &str) -> Vec<String> {
    let prefix = format!("{TURN}{id}-");
    crate::transcript::since(chat, 0)
        .into_iter()
        .filter(|item| item.event["type"] == "user")
        .filter(|item| {
            item.event["uuid"]
                .as_str()
                .is_some_and(|uuid| uuid.starts_with(&prefix))
        })
        .map(|item| item.event["message"].to_string())
        .collect()
}

/// A pass whose wait between tries is over.
fn pass(fix: &Fix) {
    fix.svc.proposals.delivering.lock().unwrap().after.clear();
    deliver(&fix.svc);
}

/// The envelope a send writes before it writes to the agent: all that is left
/// when the server stops in between.
fn envelope_only(fix: &Fix, id: &str) {
    let turn = turn_of(fix, id);
    crate::agent_chat::record_chat_event(
        &fix.chat,
        json!({
            "type": "user",
            "uuid": turn,
            "octiq_user_turn": true,
            "message": { "role": "user", "content": "The stored outcome" },
        }),
    );
}

#[test]
fn a_stop_inside_the_send_sends_the_outcome_again_once() {
    let mut fix = Fix::new();
    let (action, args) = lessons();
    let id = fix.pending(action, args);
    assert!(fix.answer(&id, Decision::Deny));
    envelope_only(&fix, &id);
    fix.restart();
    let _child = fix.svc.chats.test_hold(&fix.chat, ChatAgent::Claude, false);
    for _ in 0..4 {
        pass(&fix);
    }
    let said = messages(&fix.chat, &id);
    assert_eq!(said.len(), 2, "the envelope, and the one sent: {said:?}");
    assert!(
        said[1].contains("may repeat an earlier message"),
        "{said:?}"
    );
    assert!(said[1].contains("Declined"), "{said:?}");
    assert_eq!(held(&fix), 0, "a normal delivery ends it");
    fix.svc.chats.test_end(&fix.chat);
}

#[test]
fn a_new_send_that_cannot_be_recorded_is_not_sent() {
    let mut fix = Fix::new();
    let (action, args) = lessons();
    let id = fix.pending(action, args);
    assert!(fix.answer(&id, Decision::Deny));
    envelope_only(&fix, &id);
    fix.restart();
    let turn = turn_of(&fix, &id);
    let _child = fix.svc.chats.test_hold(&fix.chat, ChatAgent::Claude, false);
    block(&fix.svc.proposals.path);
    for _ in 0..3 {
        pass(&fix);
    }
    assert_eq!(messages(&fix.chat, &id).len(), 1, "nothing was sent");
    assert_eq!(turn_of(&fix, &id), turn, "and the generation is as saved");
    fix.svc.chats.test_end(&fix.chat);
}

#[test]
fn a_written_outcome_is_settled_at_once_and_clear_cannot_bring_it_back() {
    use std::io::Read;
    let mut fix = Fix::new();
    let (action, args) = lessons();
    let id = fix.pending(action, args);
    assert!(fix.answer(&id, Decision::Deny));
    let (_child, mut first) = fix
        .svc
        .chats
        .test_hold_heard(&fix.chat, ChatAgent::Claude, false);
    deliver(&fix.svc);
    assert_eq!(held(&fix), 0, "settled in the pass that wrote it");
    fix.svc.chats.test_finish(&fix.chat);
    let mut heard = String::new();
    first.read_to_string(&mut heard).unwrap();
    assert!(heard.contains("Declined"), "{heard}");
    crate::dispatch::dispatch(&fix.svc, "chat_forget", json!({ "key": fix.chat })).unwrap();
    fix.restart();
    let (_child, mut second) = fix
        .svc
        .chats
        .test_hold_heard(&fix.chat, ChatAgent::Claude, false);
    deliver(&fix.svc);
    fix.svc.chats.test_finish(&fix.chat);
    let mut again = String::new();
    second.read_to_string(&mut again).unwrap();
    assert!(!again.contains("Declined"), "told again: {again}");
}

#[test]
fn a_settle_that_cannot_be_saved_is_owed_and_nothing_is_sent_twice() {
    let fix = Fix::new();
    let (action, args) = lessons();
    let id = fix.pending(action, args);
    assert!(fix.answer(&id, Decision::Deny));
    let _child = fix.svc.chats.test_hold(&fix.chat, ChatAgent::Claude, false);
    block(&fix.svc.proposals.path);
    pass(&fix);
    pass(&fix);
    assert_eq!(messages(&fix.chat, &id).len(), 1);
    assert!(fix.svc.proposals.owes());
    std::fs::remove_dir(&fix.svc.proposals.path).unwrap();
    fix.svc.proposals.settle().unwrap();
    assert!(!read(&fix.svc.proposals.path).contains(&id));
    fix.svc.chats.test_end(&fix.chat);
}

/// An answered card whose message waits behind a running turn.
fn queued(fix: &Fix) -> String {
    let (action, args) = lessons();
    let id = fix.pending(action, args);
    assert!(fix.answer(&id, Decision::Deny));
    fix.svc.chats.test_hold(&fix.chat, ChatAgent::Claude, true);
    deliver(&fix.svc);
    assert_eq!(messages(&fix.chat, &id).len(), 1);
    assert_eq!(held(fix), 1);
    id
}

/// The chat runs again, between turns, and the passes that follow.
fn passes_after(fix: &Fix) {
    let _child = fix.svc.chats.test_hold(&fix.chat, ChatAgent::Claude, false);
    for _ in 0..4 {
        pass(fix);
    }
    fix.svc.chats.test_end(&fix.chat);
}

#[test]
fn clear_settles_a_queued_outcome_even_across_a_restart() {
    let mut fix = Fix::new();
    queued(&fix);
    crate::dispatch::dispatch(&fix.svc, "chat_forget", json!({ "key": fix.chat })).unwrap();
    assert_eq!(held(&fix), 0);
    fix.restart();
    assert_eq!(held(&fix), 0);
}

#[test]
fn no_pass_sends_a_queued_outcome_again_while_clear_is_under_way() {
    let fix = Fix::new();
    let id = queued(&fix);
    let (stopped, waiting) = std::sync::mpsc::channel::<()>();
    let (passed, after) = std::sync::mpsc::channel::<()>();
    crate::test_hook::at("forget.stopped", move || {
        stopped.send(()).unwrap();
        // The pass ends here only if nothing holds it off.
        let _ = after.recv_timeout(Duration::from_millis(500));
    });
    let process = crate::profile::this_process();
    std::thread::scope(|scope| {
        let (process, svc) = (&process, &fix.svc);
        scope.spawn(move || {
            let _process = process.join();
            waiting.recv().unwrap();
            deliver(svc);
            let _ = passed.send(());
        });
        crate::dispatch::dispatch(&fix.svc, "chat_forget", json!({ "key": fix.chat })).unwrap();
    });
    assert_eq!(held(&fix), 0, "{id}: thrown away with the queue");
    passes_after(&fix);
    assert!(messages(&fix.chat, &id).is_empty());
}

#[test]
fn an_outcome_taken_back_from_the_queue_is_not_sent_again() {
    let mut fix = Fix::new();
    let id = queued(&fix);
    let turn = turn_of(&fix, &id);
    let taken = crate::dispatch::dispatch(
        &fix.svc,
        "chat_cancel_queued",
        json!({ "key": fix.chat, "turnId": turn }),
    )
    .unwrap();
    assert_eq!(taken, json!(true));
    fix.svc.chats.test_end(&fix.chat);
    fix.restart();
    passes_after(&fix);
    assert_eq!(held(&fix), 0);
    assert_eq!(messages(&fix.chat, &id).len(), 1);
}

#[test]
fn an_outcome_dropped_with_a_stopped_chats_queue_is_sent_again() {
    let fix = Fix::new();
    let id = queued(&fix);
    crate::dispatch::dispatch(&fix.svc, "chat_stop", json!({ "key": fix.chat })).unwrap();
    passes_after(&fix);
    let said = messages(&fix.chat, &id);
    assert_eq!(said.len(), 2, "{said:?}");
    assert_eq!(held(&fix), 0);
}

#[test]
fn a_purged_chats_queued_outcome_goes_with_it() {
    let fix = Fix::new();
    queued(&fix);
    fix.svc.chats.test_end(&fix.chat);
    crate::chat_index::remove(fix.chat.strip_prefix("chat:").unwrap()).unwrap();
    deliver(&fix.svc);
    assert_eq!(held(&fix), 0);
}

#[test]
fn clear_leaves_an_unsent_outcome_and_a_waiting_card() {
    let fix = Fix::new();
    let (action, args) = lessons();
    let unsent = fix.pending(action, args);
    assert!(fix.answer(&unsent, Decision::Deny));
    let waiting = fix.pending(Action::Policy, json!({ "policy": "Be brief." }));
    crate::dispatch::dispatch(&fix.svc, "chat_forget", json!({ "key": fix.chat })).unwrap();
    assert_eq!(held(&fix), 2);
    assert!(fix.answer(&waiting, Decision::Allow));
    assert_eq!(fix.policy(), "Be brief.");
    passes_after(&fix);
    assert_eq!(messages(&fix.chat, &unsent).len(), 1);
    assert_eq!(messages(&fix.chat, &waiting).len(), 1);
    assert_eq!(held(&fix), 1, "the second waits behind the first");
}

/// The wait for a message's last line, over. The pass before this one must
/// have found it in transit.
fn overdue(fix: &Fix, id: &str) {
    let turn = turn_of(fix, id);
    let mut delivering = fix.svc.proposals.delivering.lock().unwrap();
    let since = delivering
        .handed
        .get_mut(&turn)
        .expect("held as handed over");
    assert!(since.is_some(), "found in transit, so timed");
    *since = Instant::now().checked_sub(IN_TRANSIT_LIMIT);
}

/// What an idle chat's agent hears over a few passes.
fn heard_after(fix: &Fix) -> String {
    use std::io::Read;
    let (_child, mut heard) = fix
        .svc
        .chats
        .test_hold_heard(&fix.chat, ChatAgent::Claude, false);
    for _ in 0..4 {
        pass(fix);
    }
    fix.svc.chats.test_finish(&fix.chat);
    let mut said = String::new();
    heard.read_to_string(&mut said).unwrap();
    said
}

#[test]
fn a_queued_outcome_dropped_while_its_receipt_is_read_is_still_owed() {
    let fix = Fix::new();
    queued(&fix);
    let (chats, key) = (fix.svc.chats.clone(), fix.chat.clone());
    crate::test_hook::at("tell.read", move || {
        crate::agent_chat::chat_stop_impl(&chats, key).unwrap();
    });
    pass(&fix);
    assert_eq!(held(&fix), 1, "it was read as waiting");
    let said = heard_after(&fix);
    assert!(said.contains("Declined"), "{said}");
    assert_eq!(held(&fix), 0);
}

#[test]
fn the_queue_cannot_move_while_the_record_is_read() {
    let fix = Fix::new();
    queued(&fix);
    let chats = fix.svc.chats.clone();
    let looked = std::rc::Rc::new(std::cell::Cell::new(false));
    let seen = looked.clone();
    crate::test_hook::at("turns.read", move || {
        assert!(chats.test_queue_is_held());
        seen.set(true);
    });
    pass(&fix);
    assert!(looked.get());
    fix.svc.chats.test_end(&fix.chat);
}

#[test]
fn a_turn_that_left_the_queue_with_no_line_yet_is_neither_told_nor_lost() {
    let fix = Fix::new();
    let id = queued(&fix);
    let turn = turn_of(&fix, &id);
    fix.svc.chats.test_drop_queued(&fix.chat);
    pass(&fix);
    pass(&fix);
    assert_eq!(held(&fix), 1, "not told");
    assert_eq!(turn_of(&fix, &id), turn, "not lost");
    assert_eq!(messages(&fix.chat, &id).len(), 1);
    let read = |here| {
        crate::agent_chat::host_turn_records(&fix.svc.chats, &fix.chat, &turn, here)
            .unwrap()
            .remove(&turn)
    };
    assert_eq!(read(Some(turn.as_str())), Some(TurnRecord::InTransit));
    fix.svc.chats.test_end(&fix.chat);
}

#[test]
fn a_held_first_prompt_waits_however_long() {
    let fix = Fix::new();
    let (action, args) = lessons();
    let id = fix.pending(action, args);
    assert!(fix.answer(&id, Decision::Deny));
    envelope_only(&fix, &id);
    let turn = turn_of(&fix, &id);
    let _child = fix.svc.chats.test_hold(&fix.chat, ChatAgent::Claude, true);
    fix.svc.chats.test_hold_first_turn(&fix.chat, &turn);
    fix.svc
        .proposals
        .delivering
        .lock()
        .unwrap()
        .handed
        .insert(turn.clone(), Instant::now().checked_sub(IN_TRANSIT_LIMIT));
    pass(&fix);
    assert_eq!(held(&fix), 1);
    assert_eq!(turn_of(&fix, &id), turn, "not sent again");
    fix.svc.chats.test_end(&fix.chat);
}

#[test]
fn a_send_whose_last_line_is_never_written_is_sent_again_once() {
    let mut fix = Fix::new();
    let (action, args) = lessons();
    let id = fix.pending(action, args);
    assert!(fix.answer(&id, Decision::Deny));
    let _child = fix.svc.chats.test_hold(&fix.chat, ChatAgent::Claude, false);
    crate::test_hook::at("delivery.unwritten", || {});
    pass(&fix);
    pass(&fix);
    assert_eq!(held(&fix), 1, "the send's own answer settles nothing");
    assert_eq!(messages(&fix.chat, &id).len(), 1, "not yet overdue");

    overdue(&fix, &id);
    crate::test_hook::at("delivery.unwritten", || {});
    // The stand-in's turn is over, so the next send is written, not queued.
    fix.svc.chats.test_busy(&fix.chat, false);
    pass(&fix);
    pass(&fix);
    pass(&fix);
    assert_eq!(messages(&fix.chat, &id).len(), 2);
    assert_eq!(held(&fix), 1);
    overdue(&fix, &id);
    pass(&fix);
    pass(&fix);
    assert_eq!(messages(&fix.chat, &id).len(), 2, "once, not for ever");
    assert_eq!(held(&fix), 1, "and not dropped");

    // After a restart the record holds an envelope alone.
    fix.svc.chats.test_end(&fix.chat);
    fix.restart();
    passes_after(&fix);
    assert_eq!(messages(&fix.chat, &id).len(), 3);
    assert_eq!(held(&fix), 0);
}

#[test]
fn a_queued_turn_with_no_last_line_is_sent_again_once_after_a_restart() {
    let mut fix = Fix::new();
    let id = queued(&fix);
    fix.svc.chats.test_drop_queued(&fix.chat);
    fix.svc.chats.test_end(&fix.chat);
    fix.restart();
    passes_after(&fix);
    assert_eq!(messages(&fix.chat, &id).len(), 2);
    assert_eq!(held(&fix), 0);
}

#[test]
fn a_turn_left_unknown_by_an_ended_process_is_sent_again_once() {
    let mut fix = Fix::new();
    let id = queued(&fix);
    fix.svc.chats.test_drop_queued(&fix.chat);
    crate::agent_chat::record_chat_event(
        &fix.chat,
        json!({
            "type": "octiq_user_turn_delivery",
            "uuid": turn_of(&fix, &id),
            "state": "unknown",
        }),
    );
    fix.svc.chats.test_end(&fix.chat);
    fix.restart();
    passes_after(&fix);
    assert_eq!(messages(&fix.chat, &id).len(), 1, "not yet overdue");
    assert_eq!(held(&fix), 1);
    overdue(&fix, &id);
    passes_after(&fix);
    assert_eq!(messages(&fix.chat, &id).len(), 2);
    assert_eq!(held(&fix), 0);
}

#[test]
fn clear_in_another_chat_does_not_wait_for_a_delivery() {
    let fix = Fix::new();
    queued(&fix);
    // One chat with nothing stored, and one with a card of its own.
    let bare = format!("chat:bare-{}", uuid::Uuid::new_v4());
    let carded = format!("chat:carded-{}", uuid::Uuid::new_v4());
    list_chat(&bare);
    list_chat(&carded);
    {
        let mut inner = fix.svc.proposals.lock().unwrap();
        let mut card = inner.records[0].clone();
        card.id = "another".into();
        card.chat_key = carded.clone();
        inner.records.push(card);
    }
    let (paused, at_read) = std::sync::mpsc::channel::<()>();
    let (go, on) = std::sync::mpsc::channel::<()>();
    let (cleared, done) = std::sync::mpsc::channel();
    let process = crate::profile::this_process();
    std::thread::scope(|scope| {
        let (process, svc) = (&process, &fix.svc);
        scope.spawn(move || {
            let _process = process.join();
            crate::test_hook::at("tell.read", move || {
                paused.send(()).unwrap();
                let _ = on.recv_timeout(Duration::from_secs(20));
            });
            deliver(svc);
        });
        at_read.recv().unwrap();
        scope.spawn(move || {
            let _process = process.join();
            for key in [bare, carded] {
                let forgot = crate::dispatch::dispatch(svc, "chat_forget", json!({ "key": key }));
                let _ = cleared.send(forgot.is_ok());
            }
        });
        let first = done.recv_timeout(Duration::from_secs(5));
        let second = done.recv_timeout(Duration::from_secs(5));
        go.send(()).unwrap();
        assert_eq!((first, second), (Ok(true), Ok(true)));
    });
    fix.svc.chats.test_end(&fix.chat);
}

fn unreadable_notices(chat: &str) -> usize {
    crate::transcript::since(chat, 0)
        .into_iter()
        .filter(|item| {
            item.event
                .to_string()
                .contains("cannot read the proposal cards")
        })
        .count()
}

#[test]
fn an_unreadable_store_is_said_once_and_holds_completion() {
    let mut fix = Fix::new();
    let (action, args) = lessons();
    fix.pending(action, args);
    let other = format!("chat:task-{}", uuid::Uuid::new_v4());
    list_chat(&other);
    let review = fix.chat.strip_prefix("chat:").unwrap().to_owned();
    std::fs::write(
        crate::profile::profile_dir().join("weekly-review.json"),
        json!({ "leads": { fix.lead.id.clone(): { "since": 0, "chatId": review, "reviewChats": [review] } } })
            .to_string(),
    )
    .unwrap();
    std::fs::write(&fix.svc.proposals.path, b"{broken").unwrap();
    fix.restart();
    let pending = crate::dispatch::dispatch(&fix.svc, "permission_pending", json!({}));
    assert!(pending.is_ok(), "ordinary cards still list: {pending:?}");
    for _ in 0..3 {
        deliver(&fix.svc);
    }
    assert_eq!(unreadable_notices(&fix.chat), 1);
    assert_eq!(unreadable_notices(&other), 0);
    let complete =
        |key: &str| crate::dispatch::dispatch(&fix.svc, "chat_complete", json!({ "chatKey": key }));
    let refused = complete(&fix.chat).unwrap_err();
    assert!(refused.contains("proposals"), "{refused}");
    // A chat that was never a review's cannot have a card in there: it gets
    // past the cards, to the answer for a chat with no process.
    let elsewhere = complete(&other).unwrap_err();
    assert_eq!(elsewhere, crate::agent_chat::completion_needs_start(&other));
    assert_eq!(std::fs::read(&fix.svc.proposals.path).unwrap(), b"{broken");
}

#[test]
fn a_card_of_a_purged_or_trashed_chat_applies_nothing() {
    let fix = Fix::new();
    let before = fix.note();
    let (action, args) = lessons();
    let id = fix.pending(action, args);
    let row = fix.chat.strip_prefix("chat:").unwrap();
    assert!(crate::chat_index::trash(row, None, None).unwrap());
    for decision in [Decision::Allow, Decision::Deny] {
        let refused = decide(&fix.svc, &id, decision).unwrap_err();
        assert!(refused.contains("in the trash"), "{refused}");
    }
    assert_eq!(fix.note(), before);
    assert_eq!(fix.cards().len(), 1, "kept for a restore");

    crate::chat_index::remove(row).unwrap();
    let refused = decide(&fix.svc, &id, Decision::Allow).unwrap_err();
    assert!(refused.contains("permanently deleted"), "{refused}");
    assert_eq!(fix.note(), before);
    assert_eq!(held(&fix), 0);
}
