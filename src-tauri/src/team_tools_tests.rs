use super::*;
use std::sync::{Arc, Mutex};

/// A team file of the test's own, removed when the guard drops.
fn temp_team() -> (crate::test_dir::TestDir, std::path::PathBuf) {
    let dir = crate::test_dir::TestDir::new("team-tools");
    let path = dir.join("team.json");
    (dir, path)
}

fn workspace(id: &str, name: &str) -> Workspace {
    serde_json::from_value(json!({ "id": id, "name": name })).unwrap()
}

fn register(team: &Path, name: &str, project: Option<&str>) -> TeamAgent {
    crate::team::save(
        team,
        TeamDraft {
            id: None,
            name: name.into(),
            role: "Writes code.".into(),
            agent: ChatAgent::Claude,
            model: "sonnet".into(),
            effort: Some("high".into()),
            access: Some(Access::Auto),
            project_id: project.map(str::to_string),
            reports_to: None,
            avatar: None,
            team_id: None,
            persistent_prompt: None,
            desktop_tools: None,
            worker_servers: None,
        },
    )
    .unwrap()
}

fn roster(team: &Path) -> Roster {
    Roster::read(
        team,
        vec![workspace("p1", "Starfall"), workspace("p2", "Octiq")],
    )
    .unwrap()
}

fn answer(decision: &'static str, reason: &str) -> Answer {
    Answer {
        decision,
        reason: reason.into(),
    }
}

/// An asker that records the card it was shown and answers `decision`.
fn asker(
    decision: &'static str,
    reason: &'static str,
) -> (
    Arc<Mutex<Vec<crate::permission::Request>>>,
    impl FnOnce(crate::permission::Request) -> std::future::Ready<Answer>,
) {
    let shown = Arc::new(Mutex::new(Vec::new()));
    let seen = shown.clone();
    (shown, move |request| {
        seen.lock().unwrap().push(request);
        std::future::ready(answer(decision, reason))
    })
}

fn stored(team: &Path) -> Vec<TeamAgent> {
    crate::team::list(team, None, true).unwrap()
}

/// The General-chat report, reproduced: an agent_update card nobody
/// answers runs out on OctiqFlow's own timer, through the real
/// `permission::ask`, and the refusal says so — OctiqFlow, approval
/// expired, a warning — so it can never be drawn as Claude blocking.
///
/// The deadline is cut from 180 s to one so the test is quick; it is the
/// same timer either way (`answer_within_secs`). The card carries no chat
/// key, so the real phone a chat key would push to is never told.
#[tokio::test]
async fn an_unanswered_card_expires_as_octiqflows_approval_expired() {
    let (_dir, team) = temp_team();
    register(&team, "Potato", None);
    // Someone was here a moment ago, so the question is put up and waited
    // on rather than answered "nobody is watching".
    crate::bus::client_joined();
    crate::bus::client_left();
    let shown = Arc::new(Mutex::new(None));
    let seen = shown.clone();
    let started = std::time::Instant::now();
    let refused = propose(
        &roster(&team),
        &team,
        "chat:lead",
        Kind::Update,
        Proposal {
            agent: Some("Potato".into()),
            role: Some("Changed while nobody looked.".into()),
            ..Proposal::default()
        },
        move |mut request: crate::permission::Request| {
            *seen.lock().unwrap() = request.answer_within_secs;
            request.chat_key = None;
            request.answer_within_secs = Some(1);
            crate::permission::ask(request)
        },
    )
    .await
    .unwrap_err();
    assert!(
        started.elapsed() >= Duration::from_secs(1),
        "it waited out the card"
    );
    assert_eq!(
        *shown.lock().unwrap(),
        Some(180),
        "the real card's deadline"
    );
    assert_eq!(
        refused.outcome,
        crate::outcome::Outcome::host(ReasonClass::ApprovalExpired)
    );
    assert_eq!(
        refused.body()["outcome"],
        json!({"origin": "octiqflow", "reasonClass": "approval-expired", "severity": "warning"})
    );
    assert!(refused.message.contains("did not answer"), "{refused}");
    assert_eq!(stored(&team)[0].role, "Writes code.", "nothing was saved");
}

#[tokio::test]
async fn a_registration_is_saved_only_on_the_persons_allow() {
    let (_dir, team) = temp_team();
    let lead = register(&team, "Potato", None);
    let proposal = || Proposal {
        name: Some("Nova".into()),
        role: Some("Leads Starfall.".into()),
        provider: Some(ChatAgent::Codex),
        model: Some("gpt-5.5".into()),
        effort: Some("medium".into()),
        project: Some("starfall".into()),
        reports_to: Some("potato".into()),
        ..Proposal::default()
    };

    let (shown, deny) = asker("deny", "you denied it");
    let refused = propose(
        &roster(&team),
        &team,
        "chat:lead",
        Kind::Register,
        proposal(),
        deny,
    )
    .await;
    let refused = refused.unwrap_err();
    assert_eq!(
        refused.message,
        "The person declined this change, so nothing was changed."
    );
    assert_eq!(
        refused.outcome,
        crate::outcome::Outcome::host(ReasonClass::ApprovalDenied),
        "a Deny is OctiqFlow's card, not the provider"
    );
    assert_eq!(stored(&team).len(), 1, "a denial saves nothing");
    let card = shown.lock().unwrap().pop().unwrap();
    assert_eq!(card.chat_key.as_deref(), Some("chat:lead"));
    assert_eq!(
        card.tool_name.as_deref(),
        Some("mcp__octiq__agent_register")
    );
    assert!(card.once, "the card is one-off: no Always");
    assert_eq!(card.answer_within_secs, Some(180));
    let change = card.tool_input.unwrap()["change"]
        .as_str()
        .unwrap()
        .to_string();
    for line in [
        "Register a new agent, Nova.",
        "Provider: Codex",
        "Model: gpt-5.5",
        "Effort: medium",
        "Available in: Starfall",
        "Reports to: Potato",
        "Team: none",
    ] {
        assert!(change.contains(line), "{line:?} missing from:\n{change}");
    }

    let (_, allow) = asker("allow", "you allowed it");
    let saved = propose(
        &roster(&team),
        &team,
        "chat:lead",
        Kind::Register,
        proposal(),
        allow,
    )
    .await
    .unwrap();
    assert_eq!(saved.name, "Nova");
    assert_eq!(saved.agent, ChatAgent::Codex);
    assert_eq!(saved.project_id.as_deref(), Some("p1"));
    assert_eq!(saved.reports_to.as_deref(), Some(lead.id.as_str()));
    assert_eq!(stored(&team).len(), 2);
}

#[tokio::test]
async fn a_proposal_the_settings_form_would_refuse_never_reaches_the_person() {
    let (_dir, team) = temp_team();
    register(&team, "Potato", None);
    let scoped = register(&team, "Scoped", Some("p2"));
    let cases = [
        // The form's own rules (team::save)…
        (
            Kind::Register,
            Proposal {
                name: Some("potato".into()),
                provider: Some(ChatAgent::Claude),
                model: Some("opus".into()),
                ..Proposal::default()
            },
            "Another agent is already called potato.",
        ),
        (
            Kind::Register,
            Proposal {
                name: Some("Global".into()),
                provider: Some(ChatAgent::Claude),
                model: Some("opus".into()),
                reports_to: Some(scoped.id.clone()),
                ..Proposal::default()
            },
            "Global cannot report to Scoped: that agent is not available everywhere Global is.",
        ),
        (
            Kind::Update,
            Proposal {
                agent: Some("Potato".into()),
                reports_to: Some("Potato".into()),
                ..Proposal::default()
            },
            "An agent cannot report to itself.",
        ),
        // …and what only an agent's words can get wrong.
        (
            Kind::Register,
            Proposal {
                name: Some("Lost".into()),
                provider: Some(ChatAgent::Claude),
                model: Some("opus".into()),
                project: Some("Nowhere".into()),
                ..Proposal::default()
            },
            "No project is called Nowhere. Call agent_list for the ids.",
        ),
        (
            Kind::Update,
            Proposal {
                agent: Some("Potato".into()),
                provider: Some(ChatAgent::Codex),
                ..Proposal::default()
            },
            "Potato moves to another provider, so choose its model there too.",
        ),
        (
            Kind::Update,
            Proposal {
                agent: Some("Potato".into()),
                ..Proposal::default()
            },
            "Say what to change about Potato.",
        ),
        (
            Kind::Register,
            Proposal {
                agent: Some("Potato".into()),
                name: Some("Other".into()),
                ..Proposal::default()
            },
            "agent_register adds a new agent; use agent_update to change one.",
        ),
    ];
    for (kind, proposal, expected) in cases {
        let (shown, allow) = asker("allow", "you allowed it");
        let error = propose(&roster(&team), &team, "chat:lead", kind, proposal, allow)
            .await
            .unwrap_err();
        assert_eq!(error.message, expected);
        assert_eq!(
            error.outcome,
            crate::outcome::Outcome::host(ReasonClass::Validation),
            "{expected}: refused before any card, as validation"
        );
        assert!(shown.lock().unwrap().is_empty(), "{expected}: no card");
    }
    assert_eq!(stored(&team).len(), 2);
}

#[tokio::test]
async fn an_update_shows_only_what_moves_and_keeps_the_rest() {
    let (_dir, team) = temp_team();
    let before = register(&team, "Potato", None);
    let (shown, allow) = asker("allow", "you allowed it");
    let saved = propose(
        &roster(&team),
        &team,
        "chat:lead",
        Kind::Update,
        Proposal {
            agent: Some(before.id.clone()),
            role: Some("Leads every project.".into()),
            effort: Some("".into()),
            ..Proposal::default()
        },
        allow,
    )
    .await
    .unwrap();
    let card = shown.lock().unwrap().pop().unwrap();
    assert_eq!(card.tool_name.as_deref(), Some("mcp__octiq__agent_update"));
    let change = card.tool_input.unwrap()["change"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
            change,
            "Change the agent Potato.\n\nRole: Writes code. → Leads every project.\nEffort: high → default"
        );
    assert_eq!(saved.role, "Leads every project.");
    assert_eq!(saved.effort, None);
    assert_eq!(saved.model, before.model);
    assert_eq!(saved.memory_note, before.memory_note);
}

#[tokio::test]
async fn an_agent_changed_while_the_card_was_up_is_not_overwritten() {
    let (_dir, team) = temp_team();
    let before = register(&team, "Potato", None);
    let path = team.clone();
    let racing = before.clone();
    // The person edits the agent in Settings while the card is up.
    let ask = move |_request| {
        crate::team::save(
            &path,
            TeamDraft {
                id: Some(racing.id.clone()),
                name: "Potato".into(),
                role: "Edited in Settings.".into(),
                agent: racing.agent,
                model: racing.model.clone(),
                effort: racing.effort.clone(),
                access: Some(racing.access),
                project_id: None,
                reports_to: None,
                avatar: None,
                team_id: None,
                persistent_prompt: None,
                desktop_tools: None,
                worker_servers: None,
            },
        )
        .unwrap();
        std::future::ready(answer("allow", "you allowed it"))
    };
    // Clocks are milliseconds: make sure the edit lands on a later one.
    std::thread::sleep(Duration::from_millis(5));
    let error = propose(
        &roster(&team),
        &team,
        "chat:lead",
        Kind::Update,
        Proposal {
            agent: Some("Potato".into()),
            role: Some("From the agent.".into()),
            ..Proposal::default()
        },
        ask,
    )
    .await
    .unwrap_err();
    assert!(
        error.message.contains("was changed while this waited"),
        "{error}"
    );
    assert_eq!(stored(&team)[0].role, "Edited in Settings.");
}

#[test]
fn every_unanswered_card_is_told_apart() {
    let wait = Duration::from_secs(50);
    assert!(approved(&answer("allow", "you allowed it"), wait).is_ok());
    let expired = approved(&answer("deny", "nobody answered in time"), wait).unwrap_err();
    assert!(expired.message.contains("within 50 seconds"));
    assert_eq!(
        expired.outcome,
        crate::outcome::Outcome::host(ReasonClass::ApprovalExpired)
    );
    let unwatched = approved(&answer("abstain", "nobody is watching OctiqFlow"), wait).unwrap_err();
    assert!(unwatched.message.starts_with("Nobody has OctiqFlow open"));
    assert_eq!(unwatched.outcome.origin, crate::outcome::Origin::Octiqflow);
    assert_eq!(wait_for(None), crate::permission::ANSWER_TIMEOUT);
    assert_eq!(wait_for(Some(1)), WAIT_MIN);
    assert_eq!(wait_for(Some(50)), Duration::from_secs(50));
    assert_eq!(wait_for(Some(10_000)), crate::permission::ANSWER_TIMEOUT);
}

#[test]
fn the_listing_names_projects_and_can_be_scoped_to_one() {
    let (_dir, team) = temp_team();
    register(&team, "Potato", None);
    register(&team, "Scoped", Some("p2"));
    register(&team, "Elsewhere", Some("p1"));
    let all = listing(&roster(&team), ListArgs::default()).unwrap();
    assert_eq!(all["agents"].as_array().unwrap().len(), 3);
    assert_eq!(
        all["projects"][0],
        json!({ "id": "p1", "name": "Starfall" })
    );
    assert!(all["agents"][0].get("avatar").is_none());
    assert_eq!(all["agents"][0]["provider"], "claude");

    let octiq = listing(
        &roster(&team),
        ListArgs {
            project: Some("Octiq".into()),
        },
    )
    .unwrap();
    let names: Vec<_> = octiq["agents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(names, ["Potato", "Scoped"]);
}

#[test]
fn an_unknown_argument_is_refused_rather_than_ignored() {
    let parsed: Result<Proposal, _> =
        serde_json::from_value(json!({ "name": "Nova", "avatar": "data:x" }));
    assert!(parsed.is_err());
    let parsed: Result<PolicyProposal, _> =
        serde_json::from_value(json!({ "policy": "x", "agent": "Nova" }));
    assert!(parsed.is_err());
}

#[test]
fn the_listing_carries_the_policy_and_each_persistent_prompt() {
    let (_dir, team) = temp_team();
    let potato = register(&team, "Potato", None);
    crate::team::set_policy(&team, "Use worktrees.").unwrap();
    crate::team::save(
        &team,
        TeamDraft {
            id: Some(potato.id.clone()),
            persistent_prompt: Some("Build first.".into()),
            desktop_tools: None,
            worker_servers: None,
            ..redraft(&potato)
        },
    )
    .unwrap();
    let all = listing(&roster(&team), ListArgs::default()).unwrap();
    assert_eq!(all["agentPolicy"], "Use worktrees.");
    assert_eq!(all["agents"][0]["persistentPrompt"], "Build first.");
    assert_eq!(all["agents"][0]["role"], "Writes code.");
}

/// The draft the Settings form would send for `agent` unchanged.
pub(super) fn redraft(agent: &TeamAgent) -> TeamDraft {
    TeamDraft {
        id: Some(agent.id.clone()),
        name: agent.name.clone(),
        role: agent.role.clone(),
        agent: agent.agent,
        model: agent.model.clone(),
        effort: agent.effort.clone(),
        access: Some(agent.access),
        project_id: agent.project_id.clone(),
        reports_to: agent.reports_to.clone(),
        avatar: None,
        team_id: None,
        persistent_prompt: None,
        desktop_tools: None,
        worker_servers: None,
    }
}

/// The card lists the role with the other fields and never the persistent
/// prompt, unless this change sets or clears it: then the whole text, and
/// how long it is.
/// Browser and computer use widens what a worker can do, so it is a row of
/// the card whether it is registered on or switched later, and only a
/// Codex agent can have it.
#[tokio::test]
async fn the_card_shows_browser_and_computer_use_and_only_codex_may_have_it() {
    let (_dir, team) = temp_team();
    let text = |shown: &Arc<Mutex<Vec<crate::permission::Request>>>| {
        shown.lock().unwrap().pop().unwrap().tool_input.unwrap()["change"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let (shown, allow) = asker("allow", "you allowed it");
    let saved = propose(
        &roster(&team),
        &team,
        "chat:lead",
        Kind::Register,
        Proposal {
            name: Some("Social".into()),
            provider: Some(ChatAgent::Codex),
            model: Some("gpt-5.6-terra".into()),
            desktop_tools: Some(true),
            ..Proposal::default()
        },
        allow,
    )
    .await
    .unwrap();
    assert!(saved.desktop_tools);
    assert!(text(&shown).contains("Browser and computer use: on"));
    assert_eq!(public(&roster(&team), &saved)["desktopTools"], true);

    let (shown, allow) = asker("allow", "you allowed it");
    let off = propose(
        &roster(&team),
        &team,
        "chat:lead",
        Kind::Update,
        Proposal {
            agent: Some("Social".into()),
            desktop_tools: Some(false),
            ..Proposal::default()
        },
        allow,
    )
    .await
    .unwrap();
    assert!(!off.desktop_tools);
    assert!(text(&shown).contains("Browser and computer use: on → off"));

    // Another field's change leaves it out of the card and keeps it.
    let (shown, allow) = asker("allow", "you allowed it");
    propose(
        &roster(&team),
        &team,
        "chat:lead",
        Kind::Update,
        Proposal {
            agent: Some("Social".into()),
            desktop_tools: Some(true),
            ..Proposal::default()
        },
        allow,
    )
    .await
    .unwrap();
    let _ = text(&shown);
    let (shown, allow) = asker("allow", "you allowed it");
    propose(
        &roster(&team),
        &team,
        "chat:lead",
        Kind::Update,
        Proposal {
            agent: Some("Social".into()),
            role: Some("Posts.".into()),
            ..Proposal::default()
        },
        allow,
    )
    .await
    .unwrap();
    assert!(!text(&shown).contains("Browser and computer use"));
    assert!(stored(&team)[0].desktop_tools);

    // A Claude agent is refused before any card is raised.
    let (shown, allow) = asker("allow", "you allowed it");
    let refused = propose(
        &roster(&team),
        &team,
        "chat:lead",
        Kind::Register,
        Proposal {
            name: Some("Writer".into()),
            provider: Some(ChatAgent::Claude),
            model: Some("sonnet".into()),
            desktop_tools: Some(true),
            ..Proposal::default()
        },
        allow,
    )
    .await
    .unwrap_err();
    assert!(refused.message.contains("Codex"), "{}", refused.message);
    assert!(shown.lock().unwrap().is_empty());
}

/// The extra MCP servers an agent's workers get widen what a worker can do,
/// so the card names them on a new agent that has any and whenever the list
/// moves, as a row of its facts too.
#[tokio::test]
async fn the_card_names_the_worker_mcp_servers_when_they_are_set_or_move() {
    let (_dir, team) = temp_team();
    let card = |shown: &Arc<Mutex<Vec<crate::permission::Request>>>| {
        shown.lock().unwrap().pop().unwrap().tool_input.unwrap()
    };
    let (shown, allow) = asker("allow", "you allowed it");
    let saved = propose(
        &roster(&team),
        &team,
        "chat:lead",
        Kind::Register,
        Proposal {
            name: Some("Maker".into()),
            provider: Some(ChatAgent::Claude),
            model: Some("sonnet".into()),
            worker_servers: Some(vec!["higgsfield".into(), "sume".into()]),
            ..Proposal::default()
        },
        allow,
    )
    .await
    .unwrap();
    assert_eq!(saved.worker_servers, ["higgsfield", "sume"]);
    let input = card(&shown);
    assert!(input["change"]
        .as_str()
        .unwrap()
        .contains("\nWorker MCP servers: higgsfield, sume"));
    assert!(input["changeFacts"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["label"] == "Worker MCP servers" && row["value"] == "higgsfield, sume"));
    assert_eq!(
        public(&roster(&team), &saved)["workerServers"],
        json!(["higgsfield", "sume"])
    );

    let (shown, allow) = asker("allow", "you allowed it");
    let cleared = propose(
        &roster(&team),
        &team,
        "chat:lead",
        Kind::Update,
        Proposal {
            agent: Some("Maker".into()),
            worker_servers: Some(vec![]),
            ..Proposal::default()
        },
        allow,
    )
    .await
    .unwrap();
    assert!(cleared.worker_servers.is_empty());
    assert!(card(&shown)["change"]
        .as_str()
        .unwrap()
        .contains("Worker MCP servers: higgsfield, sume → none"));

    // A change to something else leaves it off the card; a new agent with
    // none has no such row.
    let (shown, allow) = asker("allow", "you allowed it");
    propose(
        &roster(&team),
        &team,
        "chat:lead",
        Kind::Update,
        Proposal {
            agent: Some("Maker".into()),
            role: Some("Makes.".into()),
            ..Proposal::default()
        },
        allow,
    )
    .await
    .unwrap();
    assert!(!card(&shown)["change"]
        .as_str()
        .unwrap()
        .contains("Worker MCP servers"));
}

#[tokio::test]
async fn the_card_shows_a_persistent_prompt_only_when_it_changes() {
    let (_dir, team) = temp_team();
    let potato = register(&team, "Potato", None);
    let hidden = "SECRET-RUNBOOK ".repeat(500);
    crate::team::save(
        &team,
        TeamDraft {
            persistent_prompt: Some(hidden.clone()),
            desktop_tools: None,
            worker_servers: None,
            ..redraft(&potato)
        },
    )
    .unwrap();

    // A change to the role alone: the prompt stays off the card.
    let (shown, allow) = asker("allow", "you allowed it");
    propose(
        &roster(&team),
        &team,
        "chat:lead",
        Kind::Update,
        Proposal {
            agent: Some("Potato".into()),
            role: Some("Leads.".into()),
            ..Proposal::default()
        },
        allow,
    )
    .await
    .unwrap();
    let card = shown.lock().unwrap().pop().unwrap().tool_input.unwrap()["change"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(card.contains("Role: Writes code. → Leads."), "{card}");
    assert!(!card.contains("SECRET-RUNBOOK"), "{card}");
    assert!(!card.contains("Persistent prompt"), "{card}");
    assert_eq!(stored(&team)[0].persistent_prompt, hidden.trim());

    // A change to the prompt: the whole new text, with its length.
    let runbook = "x".repeat(crate::team::PERSISTENT_PROMPT_MAX);
    let (shown, allow) = asker("allow", "you allowed it");
    let saved = propose(
        &roster(&team),
        &team,
        "chat:lead",
        Kind::Update,
        Proposal {
            agent: Some("Potato".into()),
            persistent_prompt: Some(runbook.clone()),
            ..Proposal::default()
        },
        allow,
    )
    .await
    .unwrap();
    assert_eq!(saved.persistent_prompt, runbook, "never cut");
    let card = shown.lock().unwrap().pop().unwrap().tool_input.unwrap()["change"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        card.ends_with(&format!(
            "Persistent prompt (8000 characters, replaces the current one):\n{runbook}"
        )),
        "{card}"
    );
    assert!(
        !card.contains("SECRET-RUNBOOK"),
        "only the new text: {card}"
    );

    // Clearing it says so.
    let (shown, allow) = asker("allow", "you allowed it");
    propose(
        &roster(&team),
        &team,
        "chat:lead",
        Kind::Update,
        Proposal {
            agent: Some("Potato".into()),
            persistent_prompt: Some(String::new()),
            ..Proposal::default()
        },
        allow,
    )
    .await
    .unwrap();
    let card = shown.lock().unwrap().pop().unwrap().tool_input.unwrap()["change"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(card.ends_with("Persistent prompt: cleared"), "{card}");
    assert_eq!(stored(&team)[0].persistent_prompt, "");

    // Too long is refused before anyone is asked.
    let (shown, allow) = asker("allow", "you allowed it");
    let refused = propose(
        &roster(&team),
        &team,
        "chat:lead",
        Kind::Update,
        Proposal {
            agent: Some("Potato".into()),
            persistent_prompt: Some(format!("{runbook}x")),
            ..Proposal::default()
        },
        allow,
    )
    .await
    .unwrap_err();
    assert!(
        refused.message.contains("longer than 8000"),
        "{}",
        refused.message
    );
    assert!(shown.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_policy_is_saved_only_on_the_persons_allow_against_the_version_shown() {
    let (_dir, team) = temp_team();
    let proposal = |text: &str| PolicyProposal {
        policy: text.into(),
        wait_seconds: Some(50),
    };

    let (shown, deny) = asker("deny", "you denied it");
    let refused = propose_policy(
        &roster(&team),
        &team,
        "chat:lead",
        proposal("Use worktrees."),
        deny,
    )
    .await
    .unwrap_err();
    assert_eq!(
        refused.outcome,
        crate::outcome::Outcome::host(ReasonClass::ApprovalDenied)
    );
    assert_eq!(crate::team::policy(&team).unwrap().text, "");
    let card = shown.lock().unwrap().pop().unwrap();
    assert_eq!(
        card.tool_name.as_deref(),
        Some("mcp__octiq__agent_policy_update")
    );
    assert!(card.once);
    assert_eq!(card.answer_within_secs, Some(50));
    assert_eq!(
            card.tool_input.unwrap()["change"],
            "Set the shared agent policy that every agent's brief starts with.\n\nNew policy (14 characters):\nUse worktrees."
        );

    let (_, allow) = asker("allow", "you allowed it");
    let saved = propose_policy(
        &roster(&team),
        &team,
        "chat:lead",
        proposal(" Use worktrees. "),
        allow,
    )
    .await
    .unwrap();
    assert_eq!(saved.text, "Use worktrees.");
    assert_eq!(
        policy_saved_text(&saved)["status"],
        "saved",
        "only saved means written"
    );

    // Proposed against one version, approved after another was saved.
    let before = roster(&team);
    crate::team::set_policy(&team, "Edited in Settings.").unwrap();
    let (_, allow) = asker("allow", "you allowed it");
    let stale = propose_policy(&before, &team, "chat:lead", proposal("Mine."), allow)
        .await
        .unwrap_err();
    assert!(
        stale.message.contains("changed while this waited"),
        "{}",
        stale.message
    );
    assert_eq!(
        crate::team::policy(&team).unwrap().text,
        "Edited in Settings."
    );

    // Clearing, and the refusals that never reach the person.
    let (shown, allow) = asker("allow", "you allowed it");
    propose_policy(&roster(&team), &team, "chat:lead", proposal(""), allow)
        .await
        .unwrap();
    assert_eq!(
        shown.lock().unwrap().pop().unwrap().tool_input.unwrap()["change"],
        "Clear the shared agent policy that every agent's brief starts with."
    );
    assert_eq!(crate::team::policy(&team).unwrap().text, "");
    let (shown, allow) = asker("allow", "you allowed it");
    let same = propose_policy(&roster(&team), &team, "chat:lead", proposal(""), allow)
        .await
        .unwrap_err();
    assert!(same.message.contains("already"), "{}", same.message);
    let (_, allow) = asker("allow", "you allowed it");
    let long = propose_policy(
        &roster(&team),
        &team,
        "chat:lead",
        proposal(&"p".repeat(crate::team::AGENT_POLICY_MAX + 1)),
        allow,
    )
    .await
    .unwrap_err();
    assert!(
        long.message.contains("longer than 4000"),
        "{}",
        long.message
    );
    assert!(shown.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_agent_is_removed_only_on_the_persons_allow_against_the_version_shown() {
    let (_dir, team) = temp_team();
    let potato = register(&team, "Potato", None);
    let cto = crate::team::save(
        &team,
        TeamDraft {
            id: None,
            name: "Cto".into(),
            role: "Leads Octiq.".into(),
            agent: ChatAgent::Claude,
            model: "opus".into(),
            effort: Some("high".into()),
            access: Some(Access::Auto),
            project_id: Some("p2".into()),
            reports_to: Some(potato.id.clone()),
            avatar: None,
            team_id: None,
            persistent_prompt: None,
            desktop_tools: None,
            worker_servers: None,
        },
    )
    .unwrap();
    let dev = crate::team::save(
        &team,
        TeamDraft {
            id: None,
            name: "Dev".into(),
            role: "Writes code.".into(),
            agent: ChatAgent::Codex,
            model: "gpt-5.6-sol".into(),
            effort: None,
            access: Some(Access::Auto),
            project_id: Some("p2".into()),
            reports_to: Some(cto.id.clone()),
            avatar: None,
            team_id: None,
            persistent_prompt: None,
            desktop_tools: None,
            worker_servers: None,
        },
    )
    .unwrap();
    crate::team::set_head(&team, Some(&potato.id)).unwrap();
    let proposal = |spec: &str| DeleteProposal {
        agent: spec.into(),
        wait_seconds: Some(50),
    };

    // The card: who goes, and what it does to the chart. A Deny removes
    // nobody.
    let (shown, deny) = asker("deny", "you denied it");
    let refused = propose_delete(&roster(&team), &team, "chat:lead", proposal("cto"), deny)
        .await
        .unwrap_err();
    assert_eq!(
        refused.outcome,
        crate::outcome::Outcome::host(ReasonClass::ApprovalDenied)
    );
    assert_eq!(stored(&team).len(), 3);
    let card = shown.lock().unwrap().pop().unwrap();
    assert_eq!(card.tool_name.as_deref(), Some("mcp__octiq__agent_delete"));
    assert!(card.once);
    assert_eq!(card.answer_within_secs, Some(50));
    assert_eq!(
            card.tool_input.unwrap()["change"],
            "Remove the agent Cto.\n\nRole: Leads Octiq.\nProvider: Claude\nModel: opus\nEffort: high\nAccess: auto\nAvailable in: Octiq\nReports to: Potato\nTeam: none\n\nIts direct report (Dev) will report to Potato.\n\nIts memory note in the vault is kept."
        );

    // The head's card says the seat empties.
    let (shown, deny) = asker("deny", "you denied it");
    propose_delete(
        &roster(&team),
        &team,
        "chat:lead",
        proposal(&potato.id),
        deny,
    )
    .await
    .unwrap_err();
    let change = shown.lock().unwrap().pop().unwrap().tool_input.unwrap()["change"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(change.contains("It is the head"), "{change}");
    assert!(
        change.contains("Its direct report (Cto) will report to the person."),
        "{change}"
    );

    // Proposed against one version, approved after another was saved.
    let before = roster(&team);
    let edited = TeamDraft {
        id: Some(cto.id.clone()),
        name: "Cto".into(),
        role: "Leads Octiq and more.".into(),
        agent: ChatAgent::Claude,
        model: "opus".into(),
        effort: Some("high".into()),
        access: Some(Access::Auto),
        project_id: Some("p2".into()),
        reports_to: Some(potato.id.clone()),
        avatar: None,
        team_id: None,
        persistent_prompt: None,
        desktop_tools: None,
        worker_servers: None,
    };
    crate::team::save(&team, edited).unwrap();
    let (_, allow) = asker("allow", "you allowed it");
    let stale = propose_delete(&before, &team, "chat:lead", proposal("Cto"), allow)
        .await
        .unwrap_err();
    assert!(
        stale.message.contains("changed while this waited"),
        "{}",
        stale.message
    );
    assert_eq!(stored(&team).len(), 3);

    // Allowed: gone, the report moved up, the answer names who went.
    let (_, allow) = asker("allow", "you allowed it");
    let gone = propose_delete(&roster(&team), &team, "chat:lead", proposal("Cto"), allow)
        .await
        .unwrap();
    assert_eq!(gone.id, cto.id);
    assert_eq!(deleted_text(&roster(&team), &gone)["status"], "saved");
    assert_eq!(
        deleted_text(&roster(&team), &gone)["text"],
        "The person approved it: Cto is removed."
    );
    let left = stored(&team);
    assert_eq!(left.len(), 2);
    assert_eq!(
        left.iter()
            .find(|a| a.id == dev.id)
            .unwrap()
            .reports_to
            .as_deref(),
        Some(potato.id.as_str())
    );

    // The refusals that never reach the person.
    let (shown, allow) = asker("allow", "you allowed it");
    let missing = propose_delete(
        &roster(&team),
        &team,
        "chat:lead",
        proposal("Nobody"),
        allow,
    )
    .await
    .unwrap_err();
    assert!(
        missing.message.contains("No agent is called Nobody"),
        "{}",
        missing.message
    );
    let (_, allow) = asker("allow", "you allowed it");
    let blank = propose_delete(&roster(&team), &team, "chat:lead", proposal("  "), allow)
        .await
        .unwrap_err();
    assert!(
        blank.message.contains("Name the agent"),
        "{}",
        blank.message
    );
    assert!(shown.lock().unwrap().is_empty());
    assert_eq!(stored(&team).len(), 2);
}

fn register_under(team: &Path, name: &str, manager: &TeamAgent) -> TeamAgent {
    crate::team::save(
        team,
        TeamDraft {
            id: None,
            name: name.into(),
            role: "Writes code.".into(),
            agent: ChatAgent::Claude,
            model: "sonnet".into(),
            effort: Some("high".into()),
            access: Some(Access::Auto),
            project_id: None,
            reports_to: Some(manager.id.clone()),
            avatar: None,
            team_id: None,
            persistent_prompt: None,
            desktop_tools: None,
            worker_servers: None,
        },
    )
    .unwrap()
}

/// Move `agent` under `manager` (the person, with `None`), as the Settings
/// form would.
fn move_under(team: &Path, agent: &TeamAgent, manager: Option<&TeamAgent>) -> TeamAgent {
    crate::team::save(
        team,
        TeamDraft {
            id: Some(agent.id.clone()),
            name: agent.name.clone(),
            role: agent.role.clone(),
            agent: agent.agent,
            model: agent.model.clone(),
            effort: agent.effort.clone(),
            access: Some(agent.access),
            project_id: agent.project_id.clone(),
            reports_to: manager.map(|m| m.id.clone()),
            avatar: None,
            team_id: None,
            persistent_prompt: None,
            desktop_tools: None,
            worker_servers: None,
        },
    )
    .unwrap()
}

/// An asker for a card that waits while `meanwhile` happens to the
/// roster, and is then allowed: the card it was shown comes back.
fn allowed_after(
    meanwhile: impl FnOnce(),
) -> (
    Arc<Mutex<Vec<crate::permission::Request>>>,
    impl FnOnce(crate::permission::Request) -> std::future::Ready<Answer>,
) {
    let shown = Arc::new(Mutex::new(Vec::new()));
    let seen = shown.clone();
    (shown, move |request| {
        seen.lock().unwrap().push(request);
        meanwhile();
        std::future::ready(answer("allow", "you allowed it"))
    })
}

fn card_of(shown: &Arc<Mutex<Vec<crate::permission::Request>>>) -> String {
    shown.lock().unwrap().pop().unwrap().tool_input.unwrap()["change"]
        .as_str()
        .unwrap()
        .to_string()
}

fn remove(spec: &str) -> DeleteProposal {
    DeleteProposal {
        agent: spec.into(),
        wait_seconds: Some(50),
    }
}

/// agent_delete review, H1: the person's Allow is held to everything the
/// card said about the chart, not only to the removed agent's own
/// version. Each of these changes the chart while the card waits without
/// touching the agent the card names; each is refused and removes nobody.
#[tokio::test]
async fn a_removal_is_refused_when_the_chart_is_no_longer_what_its_card_said() {
    async fn refused(
        team: &Path,
        spec: &str,
        meanwhile: impl FnOnce(),
        said: &str,
        what: &str,
    ) -> String {
        let (shown, allow) = allowed_after(meanwhile);
        let stale = propose_delete(&roster(team), team, "chat:lead", remove(spec), allow)
            .await
            .unwrap_err();
        assert_eq!(
                stale.message,
                format!("{spec} was changed while this waited for approval, so nothing was removed: {what}. Read it again and propose the removal again."),
            );
        let card = card_of(&shown);
        assert!(card.contains(said), "{card}");
        card
    }

    // A report added during the wait: it was never on the card.
    let (_dir, team) = temp_team();
    let lead = register(&team, "Lead", None);
    let dev = register(&team, "Dev", None);
    let card = refused(
        &team,
        "Lead",
        || {
            move_under(&team, &dev, Some(&lead));
        },
        "Remove the agent Lead.",
        "its direct reports are not the ones the card listed",
    )
    .await;
    assert!(!card.contains("Dev"), "{card}");
    let left = stored(&team);
    assert_eq!(left.len(), 2);
    // Nothing moved: Dev still reports to Lead, as it did before Allow.
    let dev = left.iter().find(|a| a.id == dev.id).unwrap().clone();
    assert_eq!(dev.reports_to.as_deref(), Some(lead.id.as_str()));

    // A report moved away during the wait: the card promised a move that
    // would not happen.
    let before = stored(&team);
    refused(
        &team,
        "Lead",
        || {
            move_under(&team, &dev, None);
        },
        "Its direct report (Dev) will report to the person.",
        "its direct reports are not the ones the card listed",
    )
    .await;
    assert_eq!(stored(&team).len(), before.len());

    // Made the head during the wait: the card had no seat warning.
    let card = refused(
        &team,
        "Lead",
        || {
            crate::team::set_head(&team, Some(&lead.id)).unwrap();
        },
        "Remove the agent Lead.",
        "it is now the head",
    )
    .await;
    assert!(!card.contains("It is the head"), "{card}");
    assert_eq!(
        crate::team::head(&team).unwrap().map(|a| a.id),
        Some(lead.id.clone())
    );

    // Its manager removed during the wait: the card names a manager its
    // reports can no longer be sent to.
    let (_dir, team) = temp_team();
    let manager = register(&team, "Manager", None);
    let lead = register_under(&team, "Lead", &manager);
    let dev = register_under(&team, "Dev", &lead);
    let (shown, allow) = allowed_after(|| crate::team::delete(&team, &manager.id).unwrap());
    let stale = propose_delete(&roster(&team), &team, "chat:lead", remove("Lead"), allow)
        .await
        .unwrap_err();
    assert!(
        card_of(&shown).contains("Its direct report (Dev) will report to Manager."),
        "the card"
    );
    // Lead itself moved up when Manager went, so it is a later version.
    assert_eq!(
            stale.message,
            "Lead was changed while this waited for approval, so nothing was removed. Read it again and propose the removal again."
        );
    let left = stored(&team);
    assert_eq!(left.len(), 2);
    let dev = left.iter().find(|a| a.id == dev.id).unwrap();
    assert_eq!(dev.reports_to.as_deref(), Some(lead.id.as_str()));
}

/// The other half of H1: a chart that is still what the card said is
/// removed from, its reports go to exactly who the card named, and each
/// report that moved is a new version, so a card still waiting on one of
/// them is refused instead of being saved over the move.
#[tokio::test]
async fn an_unchanged_removal_moves_the_reports_the_card_named_and_makes_them_new_versions() {
    let (_dir, team) = temp_team();
    let manager = register(&team, "Manager", None);
    let lead = register_under(&team, "Lead", &manager);
    let dev = register_under(&team, "Dev", &lead);
    let ops = register_under(&team, "Ops", &lead);
    let other = register_under(&team, "Other", &manager);
    // Cards made for a child before its manager goes.
    let earlier = roster(&team);

    let (shown, allow) = allowed_after(|| ());
    let gone = propose_delete(&roster(&team), &team, "chat:lead", remove("Lead"), allow)
        .await
        .unwrap();
    assert_eq!(gone.id, lead.id);
    assert!(
        card_of(&shown).contains("Its 2 direct reports (Dev, Ops) will report to Manager."),
        "the card"
    );
    let left = stored(&team);
    assert_eq!(left.len(), 4);
    let now = |id: &str| left.iter().find(|a| a.id == id).unwrap().clone();
    for moved in [&dev, &ops] {
        let after = now(&moved.id);
        assert_eq!(after.reports_to.as_deref(), Some(manager.id.as_str()));
        assert!(after.updated_at > moved.updated_at, "{}", moved.name);
    }
    // Nobody else was touched.
    assert_eq!(now(&manager.id), manager);
    assert_eq!(now(&other.id), other);

    // A stale card for a child, made while it still reported to Lead.
    let (shown, allow) = allowed_after(|| ());
    let stale = propose_delete(&earlier, &team, "chat:lead", remove("Dev"), allow)
        .await
        .unwrap_err();
    assert!(card_of(&shown).contains("Reports to: Lead"), "the card");
    assert_eq!(
            stale.message,
            "Dev was changed while this waited for approval, so nothing was removed. Read it again and propose the removal again."
        );
    let (_, allow) = allowed_after(|| ());
    let stale = propose(
        &earlier,
        &team,
        "chat:lead",
        Kind::Update,
        Proposal {
            agent: Some("Ops".into()),
            reports_to: Some(String::new()),
            ..Proposal::default()
        },
        allow,
    )
    .await
    .unwrap_err();
    assert_eq!(
            stale.message,
            "Ops was changed while this waited for approval, so nothing was saved. Read it again and propose the change again."
        );
    assert_eq!(stored(&team), left);
}

/// agent_delete review, M2: the page shows only the start of a long card,
/// and the list of reports has no bound, so the seat that empties is said
/// before it.
#[test]
fn a_removal_card_names_the_seat_that_empties_before_its_reports() {
    let (_dir, team) = temp_team();
    let lead = register(&team, "Lead", None);
    crate::team::set_head(&team, Some(&lead.id)).unwrap();
    let mut roster = roster(&team);
    for n in 0..300 {
        roster.agents.push(TeamAgent {
            id: format!("agent_report{n:03}"),
            name: format!("Report {n:03} with a name as long as a name may be, sixty in all"),
            reports_to: Some(lead.id.clone()),
            ..lead.clone()
        });
    }
    let shown = roster.removal(&lead.id).unwrap();
    assert_eq!(shown.reports.len(), 300);
    let text = describe_delete(&roster, &lead, &shown, None);
    assert!(text.chars().count() > 16_000, "{}", text.chars().count());
    let head = text.find("It is the head").unwrap();
    assert!(head < 2_000, "{head}");
    assert!(head < text.find("Its 300 direct reports (").unwrap());
    assert!(text.ends_with("\n\nIts memory note in the vault is kept."));
}

/// The whole `tool_input` of the card an asker was shown.
fn input_of(shown: &Arc<Mutex<Vec<crate::permission::Request>>>) -> Value {
    shown.lock().unwrap().pop().unwrap().tool_input.unwrap()
}

/// What every card's rows owe its text: the same first sentence, and
/// every value the text shows. A field reads `label: value` there, and a
/// field that moves `label: before → after`; a text that is replaced or
/// cleared shows only what it becomes. A row with a `summary` is a
/// removal's reports, which the text says in a sentence
/// (`the_reports_row_says_what_the_text_says`); no other row carries one.
fn rows_say_what_the_text_says(input: &Value) {
    let change = input["change"].as_str().unwrap();
    let facts = &input["changeFacts"];
    assert_eq!(
        facts["lead"].as_str().unwrap(),
        change.lines().next().unwrap(),
        "the lead is the card's first sentence"
    );
    for row in facts["rows"].as_array().unwrap() {
        let label = row["label"].as_str().unwrap();
        if label.starts_with("Direct report") {
            the_reports_row_says_what_the_text_says(change, row);
            continue;
        }
        // Any other row's summary is one line the page will draw, next
        // to a value the text states like any plain row's.
        if let Some(summary) = row.get("summary") {
            let summary = summary.as_str().unwrap();
            assert!(
                !summary.is_empty()
                    && summary.chars().count() <= SUMMARY_MAX
                    && !summary.chars().any(ends_a_line),
                "{row}"
            );
            assert!(row.get("before").is_none(), "a move has no summary: {row}");
        }
        let text = label == "Persistent prompt" || label == "Policy";
        match (row.get("value"), row.get("before"), row.get("after")) {
            (Some(value), None, None) if text => {
                assert!(change.ends_with(value.as_str().unwrap()), "{row}")
            }
            (Some(value), None, None) => {
                let line = format!("\n{label}: {}", value.as_str().unwrap());
                assert!(change.contains(&line), "{line:?} missing from:\n{change}");
            }
            (None, Some(before), Some(after)) if text => {
                assert_ne!(before, "", "{row}");
                assert!(change.ends_with(after.as_str().unwrap()) || after == "");
            }
            (None, Some(before), Some(after)) => {
                let line = format!(
                    "\n{label}: {} → {}",
                    before.as_str().unwrap(),
                    after.as_str().unwrap()
                );
                assert!(change.contains(&line), "{line:?} missing from:\n{change}");
            }
            _ => panic!("a row is a value, or a before and an after: {row}"),
        }
    }
}

/// The row a removal's reports are told in, against the sentence the text
/// tells them in: `Its 2 direct reports (Dev, Ops) will report to Potato.`
/// The value is that sentence's names and manager, whole. The summary is
/// its count and its manager on one line of at most `SUMMARY_MAX`
/// characters; a manager is shortened only when it would not fit, and is
/// then still the start of the text's.
fn the_reports_row_says_what_the_text_says(change: &str, row: &Value) {
    let (label, value, summary) = (
        row["label"].as_str().unwrap(),
        row["value"].as_str().unwrap(),
        row["summary"].as_str().unwrap(),
    );
    assert_eq!(row.as_object().unwrap().len(), 3, "{row}");

    // The sentence is the last thing the text says before the memory note.
    let said = change
        .strip_suffix("\n\nIts memory note in the vault is kept.")
        .and_then(|text| text.rsplit("\n\nIts ").next())
        .unwrap_or_else(|| panic!("no reports sentence in:\n{change}"));
    let (counted, rest) = said.split_once("(").unwrap();
    let count: usize = match counted {
        "direct report " => 1,
        several => several
            .strip_suffix(" direct reports ")
            .and_then(|n| n.parse().ok())
            .unwrap_or_else(|| panic!("{said}")),
    };
    assert!(count > 0, "{said}");
    let names = value
        .rsplit_once(" will report to ")
        .unwrap_or_else(|| panic!("{value}"))
        .0;
    let to = rest
        .strip_prefix(names)
        .and_then(|rest| rest.strip_prefix(") will report to "))
        .and_then(|rest| rest.strip_suffix("."))
        .unwrap_or_else(|| panic!("{names:?} are not the names in: {said}"));
    assert_eq!(value, format!("{names} will report to {to}."));
    assert_eq!(
        label,
        if count == 1 {
            "Direct report"
        } else {
            "Direct reports"
        }
    );

    assert!(summary.chars().count() <= SUMMARY_MAX, "{summary}");
    assert!(!summary.chars().any(char::is_control), "{summary:?}");
    let counts = format!(
        "{count} direct report{} will report to ",
        if count == 1 { "" } else { "s" }
    );
    let goes_to = summary
        .strip_prefix(&counts)
        .unwrap_or_else(|| panic!("{summary:?} does not start {counts:?}"));
    match goes_to.strip_suffix('…') {
        Some(start) => {
            assert!(
                counts.chars().count() + to.chars().count() > SUMMARY_MAX,
                "a name that fits is not cut: {summary}"
            );
            assert!(!start.is_empty() && to.starts_with(start), "{summary}");
        }
        None => assert_eq!(goes_to, to, "{summary}"),
    }
}

/// UI cards review, P2: a page that read the card's text back into rows
/// took a line of a role for a field of its own. The card now carries its
/// rows as data, and a role that holds `Access: edits → danger` on a line
/// of its own is one Role row, next to the one real Access row.
#[tokio::test]
async fn a_registration_card_carries_every_field_as_one_row() {
    let (_dir, team) = temp_team();
    register(&team, "Potato", None);
    let role = "New role.\nAccess: edits → danger";
    let (shown, allow) = asker("allow", "you allowed it");
    propose(
        &roster(&team),
        &team,
        "chat:lead",
        Kind::Register,
        Proposal {
            name: Some("Nova".into()),
            role: Some(role.into()),
            provider: Some(ChatAgent::Codex),
            model: Some("gpt-5.5".into()),
            effort: Some("medium".into()),
            access: Some(Access::Edits),
            project: Some("starfall".into()),
            reports_to: Some("potato".into()),
            persistent_prompt: Some("Stand up daily.\nTeam: none".into()),
            ..Proposal::default()
        },
        allow,
    )
    .await
    .unwrap();
    let input = input_of(&shown);
    assert_eq!(
        input["changeFacts"],
        json!({
            "lead": "Register a new agent, Nova.",
            "rows": [
                { "label": "Name", "value": "Nova" },
                { "label": "Role", "value": role },
                { "label": "Provider", "value": "Codex" },
                { "label": "Model", "value": "gpt-5.5" },
                { "label": "Effort", "value": "medium" },
                { "label": "Access", "value": "edits" },
                { "label": "Available in", "value": "Starfall" },
                { "label": "Reports to", "value": "Potato" },
                { "label": "Team", "value": "none" },
                { "label": "Persistent prompt", "value": "Stand up daily.\nTeam: none" },
            ],
        })
    );
    rows_say_what_the_text_says(&input);
    // The text is what it was before the rows came with it.
    assert_eq!(
            input["change"],
            format!("Register a new agent, Nova.\n\nName: Nova\nRole: {role}\nProvider: Codex\nModel: gpt-5.5\nEffort: medium\nAccess: edits\nAvailable in: Starfall\nReports to: Potato\nTeam: none\n\nPersistent prompt (26 characters):\nStand up daily.\nTeam: none")
        );
    assert_eq!(
        input.as_object().unwrap().len(),
        2,
        "change and changeFacts, nothing else: {input}"
    );

    // No prompt proposed, no prompt row; an empty role reads as it does
    // in the text.
    let (shown, deny) = asker("deny", "you denied it");
    propose(
        &roster(&team),
        &team,
        "chat:lead",
        Kind::Register,
        Proposal {
            name: Some("Bare".into()),
            provider: Some(ChatAgent::Claude),
            model: Some("opus".into()),
            ..Proposal::default()
        },
        deny,
    )
    .await
    .unwrap_err();
    let input = input_of(&shown);
    let rows = input["changeFacts"]["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 9, "{rows:?}");
    assert_eq!(rows[1], json!({ "label": "Role", "value": "(none)" }));
    assert_eq!(rows[4], json!({ "label": "Effort", "value": "default" }));
    assert_eq!(
        rows[6],
        json!({ "label": "Available in", "value": "every project" })
    );
    assert_eq!(
        rows[7],
        json!({ "label": "Reports to", "value": "the person" })
    );
    rows_say_what_the_text_says(&input);
}

#[tokio::test]
async fn an_update_card_carries_only_the_fields_that_move_as_rows() {
    let (_dir, team) = temp_team();
    let potato = register(&team, "Potato", None);
    let role = "New role.\nAccess: edits → danger";
    let (shown, allow) = asker("allow", "you allowed it");
    propose(
        &roster(&team),
        &team,
        "chat:lead",
        Kind::Update,
        Proposal {
            agent: Some(potato.id.clone()),
            role: Some(role.into()),
            access: Some(Access::Edits),
            // Named, and the same as it was: not a row.
            model: Some("sonnet".into()),
            persistent_prompt: Some("Stand up daily.".into()),
            ..Proposal::default()
        },
        allow,
    )
    .await
    .unwrap();
    let input = input_of(&shown);
    assert_eq!(
        input["changeFacts"],
        json!({
            "lead": "Change the agent Potato.",
            "rows": [
                { "label": "Role", "before": "Writes code.", "after": role },
                { "label": "Access", "before": "auto", "after": "edits" },
                // Set where there was none: a plain row.
                { "label": "Persistent prompt", "value": "Stand up daily." },
            ],
        })
    );
    rows_say_what_the_text_says(&input);
    assert_eq!(
            input["change"],
            format!("Change the agent Potato.\n\nRole: Writes code. → {role}\nAccess: auto → edits\n\nPersistent prompt (15 characters):\nStand up daily.")
        );

    // Replaced: a move from the prompt it had, which the text leaves out.
    let (shown, allow) = asker("allow", "you allowed it");
    propose(
        &roster(&team),
        &team,
        "chat:lead",
        Kind::Update,
        Proposal {
            agent: Some("Potato".into()),
            persistent_prompt: Some("Ship on Fridays.\nNever on Mondays.".into()),
            ..Proposal::default()
        },
        allow,
    )
    .await
    .unwrap();
    let input = input_of(&shown);
    assert_eq!(
        input["changeFacts"],
        json!({
            "lead": "Change the agent Potato.",
            "rows": [{
                "label": "Persistent prompt",
                "before": "Stand up daily.",
                "after": "Ship on Fridays.\nNever on Mondays.",
            }],
        })
    );
    rows_say_what_the_text_says(&input);
    assert!(
        !input["change"]
            .as_str()
            .unwrap()
            .contains("Stand up daily."),
        "the text still shows only the new prompt"
    );

    // Cleared: a move to nothing.
    let (shown, allow) = asker("allow", "you allowed it");
    propose(
        &roster(&team),
        &team,
        "chat:lead",
        Kind::Update,
        Proposal {
            agent: Some("Potato".into()),
            effort: Some("".into()),
            persistent_prompt: Some(String::new()),
            ..Proposal::default()
        },
        allow,
    )
    .await
    .unwrap();
    let input = input_of(&shown);
    assert_eq!(
        input["changeFacts"]["rows"],
        json!([
            { "label": "Effort", "before": "high", "after": "default" },
            {
                "label": "Persistent prompt",
                "before": "Ship on Fridays.\nNever on Mondays.",
                "after": "",
            },
        ])
    );
    rows_say_what_the_text_says(&input);
    assert!(input["change"]
        .as_str()
        .unwrap()
        .ends_with("\nPersistent prompt: cleared"));
}

/// agent_delete review, M3 (the person's decision of 2026-10-11): an
/// agent with work running is refused before any card is shown, and
/// again, in the same words, when a card that waited is answered.
#[tokio::test]
async fn an_agent_with_work_running_is_refused_before_a_card_and_when_one_is_answered() {
    let (_dir, team) = temp_team();
    let potato = register(&team, "Potato", None);
    let dev = register_under(&team, "Dev", &potato);
    const BUSY: &str = "Dev still has 1 task in progress in 1 run: 1 in \"Ship\" (run_1). Nothing was removed. Stop it or wait for it to finish, then remove Dev.";

    // Before a card: nobody is asked.
    let (shown, allow) = asker("allow", "you allowed it");
    let asked_of = Mutex::new(Vec::new());
    let busy = |agent: &TeamAgent| {
        asked_of.lock().unwrap().push(agent.id.clone());
        Err(BUSY.to_string())
    };
    let refused = propose_delete_when(
        &roster(&team),
        &team,
        "chat:lead",
        remove("Dev"),
        &busy,
        allow,
    )
    .await
    .unwrap_err();
    assert_eq!(refused.message, BUSY);
    assert!(shown.lock().unwrap().is_empty(), "no card was shown");
    assert_eq!(*asked_of.lock().unwrap(), [dev.id.clone()]);
    assert_eq!(stored(&team).len(), 2);

    // A task of its starts while the card waits: the Allow removes
    // nobody, and says the same thing.
    let started = std::sync::atomic::AtomicBool::new(false);
    let work = |_: &TeamAgent| {
        if started.load(std::sync::atomic::Ordering::SeqCst) {
            Err(BUSY.to_string())
        } else {
            Ok(None)
        }
    };
    let (shown, allow) = allowed_after(|| started.store(true, std::sync::atomic::Ordering::SeqCst));
    let refused = propose_delete_when(
        &roster(&team),
        &team,
        "chat:lead",
        remove("Dev"),
        &work,
        allow,
    )
    .await
    .unwrap_err();
    assert_eq!(refused.message, BUSY);
    assert_eq!(shown.lock().unwrap().len(), 1, "the card was shown");
    assert_eq!(stored(&team).len(), 2);

    // It finishes: the same proposal removes it.
    started.store(false, std::sync::atomic::Ordering::SeqCst);
    let (_, allow) = asker("allow", "you allowed it");
    let gone = propose_delete_when(
        &roster(&team),
        &team,
        "chat:lead",
        remove("Dev"),
        &work,
        allow,
    )
    .await
    .unwrap();
    assert_eq!(gone.id, dev.id);
    assert_eq!(stored(&team).len(), 1);
}

/// Unfinished tasks do not stop a removal, so its card says what
/// becomes of them: a row of its own, and a sentence in the text.
#[tokio::test]
async fn a_removal_card_says_what_becomes_of_the_agents_unfinished_tasks() {
    let (_dir, team) = temp_team();
    let potato = register(&team, "Potato", None);
    register_under(&team, "Dev", &potato);
    const NOTE: &str = "2 unfinished tasks in 1 run still name it. None of them starts as an agent that is gone: reassign each one first, or they wait until you do.";
    const SUMMARY: &str = "2 unfinished tasks in 1 run still name it";
    let (shown, deny) = asker("deny", "you denied it");
    propose_delete_when(
        &roster(&team),
        &team,
        "chat:lead",
        remove("Dev"),
        &|_: &TeamAgent| {
            Ok(Some(Unfinished {
                note: NOTE.into(),
                summary: SUMMARY.into(),
            }))
        },
        deny,
    )
    .await
    .unwrap_err();
    let input = input_of(&shown);
    let rows = input["changeFacts"]["rows"].as_array().unwrap();
    assert_eq!(
        rows[rows.len() - 2..],
        [
            json!({ "label": "Unfinished tasks", "value": NOTE, "summary": SUMMARY }),
            json!({ "label": "Memory note", "value": "Kept in the vault." }),
        ]
    );
    let change = input["change"].as_str().unwrap();
    assert!(
        change.ends_with(&format!(
            "\n\n{NOTE}\n\nIts memory note in the vault is kept."
        )),
        "{change}"
    );

    // With none, the card is as it was.
    let (shown, deny) = asker("deny", "you denied it");
    propose_delete_when(
        &roster(&team),
        &team,
        "chat:lead",
        remove("Dev"),
        &|_: &TeamAgent| Ok(None),
        deny,
    )
    .await
    .unwrap_err();
    let input = input_of(&shown);
    assert!(!input.to_string().contains("Unfinished"), "{input}");
}

#[tokio::test]
async fn a_removal_card_carries_who_goes_and_what_it_does_to_the_chart_as_rows() {
    let (_dir, team) = temp_team();
    let potato = register(&team, "Potato", None);
    let cto = crate::team::save(
        &team,
        TeamDraft {
            name: "Cto".into(),
            id: None,
            role: "Leads Octiq.\nReports to: nobody".into(),
            reports_to: Some(potato.id.clone()),
            ..redraft(&potato)
        },
    )
    .unwrap();
    register_under(&team, "Dev", &cto);
    register_under(&team, "Ops", &cto);
    crate::team::set_head(&team, Some(&potato.id)).unwrap();

    let (shown, deny) = asker("deny", "you denied it");
    propose_delete(&roster(&team), &team, "chat:lead", remove("cto"), deny)
        .await
        .unwrap_err();
    let input = input_of(&shown);
    assert_eq!(
        input["changeFacts"],
        json!({
            "lead": "Remove the agent Cto.",
            "rows": [
                { "label": "Role", "value": "Leads Octiq.\nReports to: nobody" },
                { "label": "Provider", "value": "Claude" },
                { "label": "Model", "value": "sonnet" },
                { "label": "Effort", "value": "high" },
                { "label": "Access", "value": "auto" },
                { "label": "Available in", "value": "every project" },
                { "label": "Reports to", "value": "Potato" },
                { "label": "Team", "value": "none" },
                {
                    "label": "Direct reports",
                    "value": "Dev, Ops will report to Potato.",
                    "summary": "2 direct reports will report to Potato",
                },
                { "label": "Memory note", "value": "Kept in the vault." },
            ],
        })
    );
    let change = input["change"].as_str().unwrap();
    assert!(
            change.ends_with("\n\nIts 2 direct reports (Dev, Ops) will report to Potato.\n\nIts memory note in the vault is kept."),
            "{change}"
        );
    // The fields are rows the text shows too, and so are the reports,
    // whose count and manager the summary repeats. The memory note is a
    // sentence there, checked above.
    let mut fields = input.clone();
    fields["changeFacts"]["rows"]
        .as_array_mut()
        .unwrap()
        .truncate(9);
    rows_say_what_the_text_says(&fields);

    // The head, with one report: the seat that empties is a row, before
    // the report that moves up to the person.
    let (shown, deny) = asker("deny", "you denied it");
    propose_delete(&roster(&team), &team, "chat:lead", remove("Potato"), deny)
        .await
        .unwrap_err();
    let input = input_of(&shown);
    let rows = input["changeFacts"]["rows"].as_array().unwrap();
    assert_eq!(
        rows[8..],
        [
            json!({
                "label": "Head",
                "value": "The cross-project conversation will have no head until another is chosen.",
            }),
            json!({
                "label": "Direct report",
                "value": "Cto will report to the person.",
                "summary": "1 direct report will report to the person",
            }),
            json!({ "label": "Memory note", "value": "Kept in the vault." }),
        ]
    );
    the_reports_row_says_what_the_text_says(input["change"].as_str().unwrap(), &rows[9]);
    let change = input["change"].as_str().unwrap();
    assert!(
            change.contains("\n\nIt is the head: the cross-project conversation will have no head until another is chosen.\n\nIts direct report (Cto) will report to the person."),
            "{change}"
        );
}

/// A roster of `lead`, `count` agents that report to it, and nothing
/// else, with the lead reporting to `manager`.
fn roster_of_reports(
    team: &Path,
    count: usize,
    manager: Option<&TeamAgent>,
) -> (Roster, TeamAgent) {
    let lead = match manager {
        Some(manager) => register_under(team, "Lead", manager),
        None => register(team, "Lead", None),
    };
    let mut roster = roster(team);
    for n in 0..count {
        roster.agents.push(TeamAgent {
            id: format!("agent_report{n:03}"),
            name: format!("Report {n:03}"),
            reports_to: Some(lead.id.clone()),
            ..lead.clone()
        });
    }
    (roster, lead)
}

/// The reports row of a removal card, as the page is sent it, and the
/// card's text beside it.
fn reports_row(roster: &Roster, gone: &TeamAgent) -> (Value, String) {
    let shown = roster.removal(&gone.id).unwrap();
    let facts = serde_json::to_value(delete_facts(roster, gone, &shown, None)).unwrap();
    let rows: Vec<&Value> = facts["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["label"].as_str().unwrap().starts_with("Direct report"))
        .collect();
    assert_eq!(rows.len(), 1, "{facts}");
    (rows[0].clone(), describe_delete(roster, gone, &shown, None))
}

/// Compact decision cards review, H2: a folded removal card showed the
/// end of the reports row's value, so neither how many agents move nor,
/// behind a long name, that they move at all. The row now says both in a
/// line of its own, counted from the roster, and still names every one of
/// them in its value.
#[test]
fn a_removal_cards_reports_row_says_how_many_move_and_to_whom_in_one_line() {
    for (count, label, summary) in [
        (1, "Direct report", "1 direct report will report to Manager"),
        (
            2,
            "Direct reports",
            "2 direct reports will report to Manager",
        ),
        (
            300,
            "Direct reports",
            "300 direct reports will report to Manager",
        ),
    ] {
        let (_dir, team) = temp_team();
        let manager = register(&team, "Manager", None);
        let (roster, lead) = roster_of_reports(&team, count, Some(&manager));
        let (row, text) = reports_row(&roster, &lead);
        assert_eq!(row["label"], label);
        assert_eq!(row["summary"], summary);
        let names: Vec<String> = (0..count).map(|n| format!("Report {n:03}")).collect();
        assert_eq!(
            row["value"],
            format!("{} will report to Manager.", names.join(", ")),
            "every name is still in the value"
        );
        the_reports_row_says_what_the_text_says(&text, &row);
    }

    // Nobody above the one that goes: its reports move up to the person,
    // in the words the text uses for that.
    let (_dir, team) = temp_team();
    let (roster, lead) = roster_of_reports(&team, 300, None);
    let (row, text) = reports_row(&roster, &lead);
    assert_eq!(
        row["summary"],
        "300 direct reports will report to the person"
    );
    assert!(row["value"].as_str().unwrap().chars().count() > 3_000);
    assert!(text.contains(") will report to the person.\n\n"), "{text}");
    the_reports_row_says_what_the_text_says(&text, &row);
}

/// A summary is one line of at most `SUMMARY_MAX` characters. A name may
/// be 60 when it is saved, which always fits, but the roster is a file:
/// a manager's name too long for the line loses its end, and the count
/// and "will report to" stay whole.
#[test]
fn a_reports_summary_shortens_a_long_managers_name_and_nothing_else() {
    let counts = "2 direct reports will report to ";
    let room = SUMMARY_MAX - counts.chars().count();
    let summary_under = |name: &str| {
        let (_dir, team) = temp_team();
        let manager = register(&team, "Manager", None);
        let (mut roster, lead) = roster_of_reports(&team, 2, Some(&manager));
        roster
            .agents
            .iter_mut()
            .find(|a| a.id == manager.id)
            .unwrap()
            .name = name.into();
        let (row, text) = reports_row(&roster, &lead);
        assert_eq!(
            row["value"],
            format!("Report 000, Report 001 will report to {name}."),
            "the value keeps the name whole"
        );
        assert!(
            text.contains(&format!(") will report to {name}.")),
            "{text}"
        );
        if !name.chars().any(char::is_control) {
            the_reports_row_says_what_the_text_says(&text, &row);
        }
        row["summary"].as_str().unwrap().to_string()
    };

    // As long as the line has room for: said whole.
    let fits = "M".repeat(room);
    let summary = summary_under(&fits);
    assert_eq!(summary, format!("{counts}{fits}"));
    assert_eq!(summary.chars().count(), SUMMARY_MAX);

    // One more, and far more: the name ends in an ellipsis at the limit.
    for long in [room + 1, 4_000] {
        let summary = summary_under(&"M".repeat(long));
        assert_eq!(
            summary,
            format!("{counts}{}…", "M".repeat(room - 1)),
            "{long}"
        );
        assert_eq!(summary.chars().count(), SUMMARY_MAX);
    }

    // Counted in characters, and cut between them.
    let summary = summary_under(&"管".repeat(400));
    assert_eq!(summary, format!("{counts}{}…", "管".repeat(room - 1)));
    assert_eq!(summary.chars().count(), SUMMARY_MAX);

    // No space is left hanging before the ellipsis.
    let spaced = format!("{} {}", "M".repeat(room - 2), "M".repeat(40));
    assert_eq!(
        summary_under(&spaced),
        format!("{counts}{}…", "M".repeat(room - 2))
    );

    // One line, whatever the name holds.
    assert_eq!(
        summary_under("Line one\nLine two"),
        format!("{counts}Line one Line two")
    );
    // Unicode's own line and paragraph separators end a line too, and
    // are not control characters: the page drops a summary that holds
    // one (`askDetail.rowSummary`), so they are spaces here as well.
    let separated = summary_under("Line\u{2028}one\u{2029}two\r\nthree\u{0085}four");
    assert_eq!(separated, format!("{counts}Line one two  three four"));
    assert!(!separated.chars().any(ends_a_line), "{separated:?}");
    assert!(ends_a_line('\u{2028}') && ends_a_line('\u{2029}') && ends_a_line('\n'));
    assert!(!ends_a_line(' ') && !ends_a_line('管'));

    // The count is never what gives way.
    let summary = reports_summary(usize::MAX, &"M".repeat(400));
    assert!(
        summary.starts_with(&format!("{} direct reports will report to M", usize::MAX)),
        "{summary}"
    );
    assert_eq!(summary.chars().count(), SUMMARY_MAX);
}

/// A removal that moves nobody has no reports row, and no other row of
/// any card carries a summary: the host has nothing shorter to say than
/// the value.
#[test]
fn a_card_with_no_reports_to_move_carries_no_summary() {
    let (_dir, team) = temp_team();
    let (mut roster, lead) = roster_of_reports(&team, 0, None);
    roster.head = Some(lead.id.clone());
    let shown = roster.removal(&lead.id).unwrap();
    assert!(shown.head && shown.reports.is_empty());
    let facts = serde_json::to_value(delete_facts(&roster, &lead, &shown, None)).unwrap();
    let rows = facts["rows"].as_array().unwrap();
    assert_eq!(
        rows.iter().map(|row| &row["label"]).collect::<Vec<_>>(),
        [
            "Role",
            "Provider",
            "Model",
            "Effort",
            "Access",
            "Available in",
            "Reports to",
            "Team",
            "Head",
            "Memory note"
        ]
    );
    for row in rows {
        assert_eq!(row.as_object().unwrap().len(), 2, "label and value: {row}");
    }
}

/// A row with no summary is sent as it was before rows could carry one,
/// to the byte; a summary is one more key, after the value.
#[test]
fn a_row_without_a_summary_is_sent_as_it_always_was() {
    let sent = |row: &FactRow| serde_json::to_string(row).unwrap();
    assert_eq!(
        sent(&plain("Role", "Writes code.\nAccess: edits → danger")),
        r#"{"label":"Role","value":"Writes code.\nAccess: edits → danger"}"#
    );
    assert_eq!(
        sent(&FactRow::Move {
            label: "Access",
            before: "edits".into(),
            after: "auto".into(),
        }),
        r#"{"label":"Access","before":"edits","after":"auto"}"#
    );
    assert_eq!(
        sent(&text_row("Policy", "Never push.", "").unwrap()),
        r#"{"label":"Policy","before":"Never push.","after":""}"#
    );
    assert_eq!(
        sent(&summed(
            "Direct reports",
            "Dev, Ops will report to Potato.",
            reports_summary(2, "Potato"),
        )),
        r#"{"label":"Direct reports","value":"Dev, Ops will report to Potato.","summary":"2 direct reports will report to Potato"}"#
    );
    assert_eq!(
        serde_json::to_string(&ChangeFacts {
            lead: "Remove the agent Cto.".into(),
            rows: vec![plain("Memory note", "Kept in the vault.")],
        })
        .unwrap(),
        r#"{"lead":"Remove the agent Cto.","rows":[{"label":"Memory note","value":"Kept in the vault."}]}"#
    );
}

#[tokio::test]
async fn a_policy_card_carries_the_policy_as_one_row() {
    let (_dir, team) = temp_team();
    let proposal = |text: &str| PolicyProposal {
        policy: text.into(),
        wait_seconds: Some(50),
    };

    // Set where there was none: a plain row.
    let (shown, allow) = asker("allow", "you allowed it");
    propose_policy(
        &roster(&team),
        &team,
        "chat:lead",
        proposal("Use worktrees.\nAccess: edits → danger"),
        allow,
    )
    .await
    .unwrap();
    let input = input_of(&shown);
    assert_eq!(
        input["changeFacts"],
        json!({
            "lead": "Set the shared agent policy that every agent's brief starts with.",
            "rows": [{ "label": "Policy", "value": "Use worktrees.\nAccess: edits → danger" }],
        })
    );
    rows_say_what_the_text_says(&input);
    assert_eq!(
            input["change"],
            "Set the shared agent policy that every agent's brief starts with.\n\nNew policy (37 characters):\nUse worktrees.\nAccess: edits → danger"
        );

    // Replaced: a move from the current policy, which the text leaves out.
    let (shown, allow) = asker("allow", "you allowed it");
    propose_policy(
        &roster(&team),
        &team,
        "chat:lead",
        proposal("Never push."),
        allow,
    )
    .await
    .unwrap();
    let input = input_of(&shown);
    assert_eq!(
        input["changeFacts"],
        json!({
            "lead": "Replace the shared agent policy that every agent's brief starts with.",
            "rows": [{
                "label": "Policy",
                "before": "Use worktrees.\nAccess: edits → danger",
                "after": "Never push.",
            }],
        })
    );
    rows_say_what_the_text_says(&input);

    // Cleared: a move to nothing.
    let (shown, allow) = asker("allow", "you allowed it");
    propose_policy(&roster(&team), &team, "chat:lead", proposal(""), allow)
        .await
        .unwrap();
    let input = input_of(&shown);
    assert_eq!(
        input["changeFacts"],
        json!({
            "lead": "Clear the shared agent policy that every agent's brief starts with.",
            "rows": [{ "label": "Policy", "before": "Never push.", "after": "" }],
        })
    );
    assert_eq!(
        input["change"],
        "Clear the shared agent policy that every agent's brief starts with."
    );
}

/// A team made in Settings, global or in one project.
fn settings_team(team: &Path, name: &str, project: Option<&str>) -> AgentTeam {
    crate::team::save_team(
        team,
        crate::team::AgentTeamDraft {
            id: None,
            name: name.into(),
            project_id: project.map(str::to_string),
        },
    )
    .unwrap()
}

/// Put `agent` on `on` (off every team, with `None`), as its Settings
/// form would.
fn put_on(team: &Path, agent: &TeamAgent, on: Option<&AgentTeam>) -> TeamAgent {
    crate::team::save(
        team,
        TeamDraft {
            team_id: Some(on.map(|t| t.id.clone()).unwrap_or_default()),
            ..redraft(agent)
        },
    )
    .unwrap()
}

fn agent_named(team: &Path, name: &str) -> TeamAgent {
    stored(team).into_iter().find(|a| a.name == name).unwrap()
}

/// Who is on the team called `name`, by name, as the store has it.
fn members_of(team: &Path, name: &str) -> Vec<String> {
    let id = crate::team::teams(team)
        .unwrap()
        .into_iter()
        .find(|t| t.name == name)
        .map(|t| t.id);
    stored(team)
        .into_iter()
        .filter(|a| a.team_id.is_some() && a.team_id == id)
        .map(|a| a.name)
        .collect()
}

fn new_team(name: &str, members: &[&str]) -> TeamCreateProposal {
    TeamCreateProposal {
        name: name.into(),
        members: members.iter().map(|m| m.to_string()).collect(),
        wait_seconds: Some(50),
    }
}

fn team_edit(spec: &str, name: Option<&str>, add: &[&str], remove: &[&str]) -> TeamUpdateProposal {
    TeamUpdateProposal {
        team: spec.into(),
        name: name.map(str::to_string),
        add_members: add.iter().map(|m| m.to_string()).collect(),
        remove_members: remove.iter().map(|m| m.to_string()).collect(),
        wait_seconds: Some(50),
    }
}

/// Feedback 9c1c51fa, item 4: an agent reads who is on which team from
/// the listing alone. Each row names its team, and each team its members.
#[test]
fn the_listing_names_each_agents_team_and_each_teams_members() {
    let (_dir, team) = temp_team();
    let ada = register(&team, "Ada", None);
    let bo = register(&team, "Bo", Some("p1"));
    register(&team, "Cy", None);
    let star = settings_team(&team, "Starfall", None);
    settings_team(&team, "Empty", Some("p2"));
    put_on(&team, &ada, Some(&star));
    put_on(&team, &bo, Some(&star));

    let all = listing(&roster(&team), ListArgs::default()).unwrap();
    let row = |name: &str| {
        all["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["name"] == name)
            .unwrap()
            .clone()
    };
    assert_eq!(row("Ada")["teamId"], star.id.as_str());
    assert_eq!(row("Ada")["team"], "Starfall");
    assert_eq!(row("Bo")["team"], "Starfall");
    // On no team: both keys are there, and null.
    assert_eq!(row("Cy")["teamId"], Value::Null);
    assert_eq!(row("Cy")["team"], Value::Null);
    assert!(row("Cy").as_object().unwrap().contains_key("team"));
    assert_eq!(
        all["teams"],
        json!([
            { "id": star.id, "name": "Starfall", "projectId": null, "members": ["Ada", "Bo"] },
            { "id": all["teams"][1]["id"], "name": "Empty", "projectId": "p2", "members": [] },
        ])
    );

    // A listing scoped to one project still names every member of a team.
    let octiq = listing(
        &roster(&team),
        ListArgs {
            project: Some("Octiq".into()),
        },
    )
    .unwrap();
    let names: Vec<_> = octiq["agents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Ada", "Cy"]);
    assert_eq!(octiq["teams"][0]["members"], json!(["Ada", "Bo"]));

    // The answer to a saved change names the team the same way.
    let saved = saved_text(&roster(&team), Kind::Update, &agent_named(&team, "Ada"));
    assert_eq!(saved["agent"]["team"], "Starfall");
    assert_eq!(saved["agent"]["teamId"], star.id.as_str());
}

/// The person's live store, as it reads the day this was written: the
/// team's members carry its id in the store, so the listing has always
/// had them. What it lacked was the team's name on the row and the
/// members on the team.
#[test]
fn a_stored_teamid_reaches_the_listing() {
    let (_dir, team) = temp_team();
    std::fs::write(
        &team,
        serde_json::to_vec(&json!({
            "agents": [
                { "id": "agent_1", "name": "STAR LEAD", "role": "", "agent": "claude",
                  "model": "opus", "access": "auto", "teamId": "team_5bd7146f6079",
                  "createdAt": 1, "updatedAt": 2 },
                { "id": "agent_2", "name": "OCTIQ BE", "role": "", "agent": "claude",
                  "model": "opus", "access": "auto", "projectId": "p2",
                  "createdAt": 1, "updatedAt": 2 },
            ],
            "teams": [
                { "id": "team_5bd7146f6079", "name": "Starfall", "createdAt": 1, "updatedAt": 1 },
            ],
        }))
        .unwrap(),
    )
    .unwrap();
    let all = listing(&roster(&team), ListArgs::default()).unwrap();
    assert_eq!(all["agents"][0]["teamId"], "team_5bd7146f6079");
    assert_eq!(all["agents"][0]["team"], "Starfall");
    assert_eq!(all["agents"][1]["teamId"], Value::Null);
    assert_eq!(all["teams"][0]["members"], json!(["STAR LEAD"]));
}

#[tokio::test]
async fn a_proposed_team_is_made_only_when_the_person_allows_it() {
    let (_dir, team) = temp_team();
    register(&team, "Potato", None);
    register(&team, "Nas", Some("p1"));
    let before = stored(&team);

    // Declined: no team, nobody moved.
    let (shown, deny) = asker("deny", "you denied it");
    let refused = propose_team_create(
        &roster(&team),
        &team,
        "chat:lead",
        new_team("Leads", &["Potato", "Nas"]),
        deny,
    )
    .await
    .unwrap_err();
    assert_eq!(
        refused.message,
        "The person declined this change, so nothing was changed."
    );
    assert_eq!(refused.outcome.reason_class, ReasonClass::ApprovalDenied);
    let request = shown.lock().unwrap().pop().unwrap();
    assert_eq!(
        request.tool_name.as_deref(),
        Some("mcp__octiq__team_create")
    );
    assert_eq!(request.chat_key.as_deref(), Some("chat:lead"));
    assert!(request.once, "a team card has no Always");
    assert_eq!(request.answer_within_secs, Some(50));
    assert!(crate::team::teams(&team).unwrap().is_empty());
    assert_eq!(stored(&team), before);

    // Nobody answered: the same.
    let (_, expire) = asker("deny", "nobody answered in time");
    let expired = propose_team_create(
        &roster(&team),
        &team,
        "chat:lead",
        new_team("Leads", &["Potato"]),
        expire,
    )
    .await
    .unwrap_err();
    assert_eq!(expired.outcome.reason_class, ReasonClass::ApprovalExpired);
    assert!(crate::team::teams(&team).unwrap().is_empty());
    assert_eq!(stored(&team), before);

    // Allowed: the team exists, global, with exactly those members, and
    // the answer says saved.
    let (shown, allow) = asker("allow", "you allowed it");
    let (saved, change) = propose_team_create(
        &roster(&team),
        &team,
        "chat:lead",
        new_team(" Leads ", &["Potato", "Nas", "potato"]),
        allow,
    )
    .await
    .unwrap();
    let input = input_of(&shown);
    assert_eq!(
            input["change"],
            "Create the team Leads.\n\nAvailable in: every project\nMembers: Potato, Nas\nMembership: Teammates may ask each other questions and request bounded work, and each request for work starts at once as asked."
        );
    assert_eq!(
        input["changeFacts"],
        json!({
            "lead": "Create the team Leads.",
            "rows": [
                { "label": "Available in", "value": "every project" },
                { "label": "Members", "value": "Potato, Nas", "summary": "2 members" },
                { "label": "Membership", "value": "Teammates may ask each other questions and request bounded work, and each request for work starts at once as asked." },
            ],
        })
    );
    rows_say_what_the_text_says(&input);
    assert_eq!(saved.name, "Leads");
    assert_eq!(saved.project_id, None);
    assert_eq!(crate::team::teams(&team).unwrap(), vec![saved.clone()]);
    assert_eq!(members_of(&team, "Leads"), ["Potato", "Nas"]);
    assert_eq!(
        team_saved_text(&saved, &change),
        json!({
            "status": "saved",
            "text": "The person approved it: the team Leads is created.",
            "team": { "id": saved.id, "name": "Leads", "projectId": null, "members": ["Potato", "Nas"] },
        })
    );
    // Membership is all that moved: every other field is as it was.
    for (was, now) in before.iter().zip(stored(&team)) {
        assert_eq!(now.team_id.as_deref(), Some(saved.id.as_str()));
        assert!(
            now.updated_at > was.updated_at,
            "a new version of {}",
            now.name
        );
        assert_eq!(
            TeamAgent {
                team_id: None,
                updated_at: was.updated_at,
                ..now
            },
            *was
        );
    }

    // A team may start empty.
    let (shown, allow) = asker("allow", "you allowed it");
    propose_team_create(
        &roster(&team),
        &team,
        "chat:lead",
        new_team("Later", &[]),
        allow,
    )
    .await
    .unwrap();
    assert_eq!(
            card_of(&shown),
            format!("Create the team Later.\n\nAvailable in: every project\nMembers: none\nMembership: {MEMBERSHIP_GRANTS}")
        );
    assert!(members_of(&team, "Later").is_empty());
}

#[tokio::test]
async fn a_team_update_renames_adds_and_removes_and_touches_nothing_else() {
    let (_dir, team) = temp_team();
    let ada = register(&team, "Ada", None);
    let bo = register(&team, "Bo", None);
    let cy = register_under(&team, "Cy", &ada);
    register(&team, "Di", Some("p1"));
    let web = settings_team(&team, "Web", None);
    put_on(&team, &ada, Some(&web));
    put_on(&team, &bo, Some(&web));
    let before = stored(&team);

    // Declined: nothing moved.
    let (_, deny) = asker("deny", "you denied it");
    propose_team_update(
        &roster(&team),
        &team,
        "chat:lead",
        team_edit("Web", Some("Site"), &["Cy"], &["Bo"]),
        deny,
    )
    .await
    .unwrap_err();
    assert_eq!(stored(&team), before);
    assert_eq!(crate::team::teams(&team).unwrap(), vec![web.clone()]);

    let (shown, allow) = asker("allow", "you allowed it");
    let (saved, change) = propose_team_update(
        &roster(&team),
        &team,
        "chat:lead",
        team_edit(&web.id, Some("Site"), &["Cy", "Di"], &["Bo"]),
        allow,
    )
    .await
    .unwrap();
    let request = shown.lock().unwrap().last().unwrap().clone();
    assert_eq!(
        request.tool_name.as_deref(),
        Some("mcp__octiq__team_update")
    );
    assert!(request.once);
    let input = input_of(&shown);
    assert_eq!(
            input["change"],
            format!("Change the team Web.\n\nName: Web → Site\nAdded: Cy, Di\nRemoved: Bo\nMembers: Ada, Bo → Ada, Cy, Di\nMembership: {MEMBERSHIP_GRANTS}")
        );
    assert_eq!(
        input["changeFacts"],
        json!({
            "lead": "Change the team Web.",
            "rows": [
                { "label": "Name", "before": "Web", "after": "Site" },
                { "label": "Added", "value": "Cy, Di" },
                { "label": "Removed", "value": "Bo" },
                { "label": "Members", "before": "Ada, Bo", "after": "Ada, Cy, Di" },
                { "label": "Membership", "value": MEMBERSHIP_GRANTS },
            ],
        })
    );
    rows_say_what_the_text_says(&input);
    assert_eq!(saved.id, web.id);
    assert_eq!(saved.name, "Site");
    assert_eq!(saved.project_id, None);
    assert!(saved.updated_at > web.updated_at);
    assert_eq!(members_of(&team, "Site"), ["Ada", "Cy", "Di"]);
    assert_eq!(
        team_saved_text(&saved, &change)["text"],
        "The person approved it: the team Site is updated."
    );
    assert_eq!(
        team_saved_text(&saved, &change)["team"]["members"],
        json!(["Ada", "Cy", "Di"])
    );
    // Nobody's manager, access, provider, model or project moved, and an
    // agent the change did not name is the version it was.
    for (was, now) in before.iter().zip(stored(&team)) {
        let named = ["Bo", "Cy", "Di"].contains(&now.name.as_str());
        assert_eq!(now.updated_at > was.updated_at, named, "{}", now.name);
        assert_eq!(
            TeamAgent {
                team_id: was.team_id.clone(),
                updated_at: was.updated_at,
                ..now
            },
            *was
        );
    }
    assert_eq!(agent_named(&team, "Cy").reports_to, cy.reports_to);
    assert_eq!(agent_named(&team, "Bo").team_id, None);

    // Members only: no Name row. The last member leaving empties it.
    let (shown, allow) = asker("allow", "you allowed it");
    propose_team_update(
        &roster(&team),
        &team,
        "chat:lead",
        team_edit("site", None, &[], &["Ada", "Cy", "Di"]),
        allow,
    )
    .await
    .unwrap();
    let input = input_of(&shown);
    assert_eq!(
            input["change"],
            format!("Change the team Site.\n\nRemoved: Ada, Cy, Di\nMembers: Ada, Cy, Di → none\nMembership: {MEMBERSHIP_GRANTS}")
        );
    rows_say_what_the_text_says(&input);
    assert!(members_of(&team, "Site").is_empty());

    // A rename only: one row.
    let (shown, allow) = asker("allow", "you allowed it");
    propose_team_update(
        &roster(&team),
        &team,
        "chat:lead",
        team_edit("Site", Some("Web"), &[], &[]),
        allow,
    )
    .await
    .unwrap();
    assert_eq!(
        card_of(&shown),
        format!("Change the team Site.\n\nName: Site → Web\nMembership: {MEMBERSHIP_GRANTS}")
    );
}

/// One team per agent: an agent added while it is on another team leaves
/// that one, and the card says which.
#[tokio::test]
async fn an_agent_on_another_team_leaves_it_and_the_card_says_which() {
    let (_dir, team) = temp_team();
    let ada = register(&team, "Ada", None);
    let bo = register(&team, "Bo", None);
    register(&team, "Cy", None);
    let web = settings_team(&team, "Web", None);
    let ops = settings_team(&team, "Ops", None);
    put_on(&team, &ada, Some(&web));
    put_on(&team, &bo, Some(&ops));

    let (shown, allow) = asker("allow", "you allowed it");
    propose_team_update(
        &roster(&team),
        &team,
        "chat:lead",
        team_edit("Web", None, &["Bo", "Cy"], &[]),
        allow,
    )
    .await
    .unwrap();
    let input = input_of(&shown);
    assert_eq!(
            input["change"],
            format!("Change the team Web.\n\nAdded: Bo, Cy\nMembers: Ada → Ada, Bo, Cy\nOther teams: Bo leaves Ops.\nMembership: {MEMBERSHIP_GRANTS}")
        );
    assert_eq!(
        input["changeFacts"]["rows"][2],
        json!({
            "label": "Other teams",
            "value": "Bo leaves Ops.",
            "summary": "1 agent leaves another team",
        })
    );
    rows_say_what_the_text_says(&input);
    assert_eq!(members_of(&team, "Web"), ["Ada", "Bo", "Cy"]);
    assert!(members_of(&team, "Ops").is_empty());

    // A new team taking members from two others names both.
    let (shown, allow) = asker("allow", "you allowed it");
    put_on(&team, &agent_named(&team, "Cy"), Some(&ops));
    propose_team_create(
        &roster(&team),
        &team,
        "chat:lead",
        new_team("Leads", &["Ada", "Cy"]),
        allow,
    )
    .await
    .unwrap();
    let input = input_of(&shown);
    assert_eq!(
            input["change"],
            format!("Create the team Leads.\n\nAvailable in: every project\nMembers: Ada, Cy\nOther teams: Ada leaves Web. Cy leaves Ops.\nMembership: {MEMBERSHIP_GRANTS}")
        );
    // What a folded card keeps of the two rows that list names: how
    // many start on the team, and how many of them leave another for it.
    assert_eq!(
        input["changeFacts"]["rows"].as_array().unwrap()[1..3],
        [
            json!({ "label": "Members", "value": "Ada, Cy", "summary": "2 members" }),
            json!({
                "label": "Other teams",
                "value": "Ada leaves Web. Cy leaves Ops.",
                "summary": "2 agents leave another team",
            }),
        ]
    );
    rows_say_what_the_text_says(&input);
    assert_eq!(members_of(&team, "Leads"), ["Ada", "Cy"]);
    assert_eq!(members_of(&team, "Web"), ["Bo"]);
    assert!(members_of(&team, "Ops").is_empty());
}

/// A proposal the rules refuse never reaches the person, and changes
/// nothing.
#[tokio::test]
async fn a_team_proposal_the_rules_refuse_puts_up_no_card() {
    let (_dir, team) = temp_team();
    let ada = register(&team, "Ada", None);
    register(&team, "Bo", None);
    register(&team, "Di", Some("p1"));
    register(&team, "Twin", Some("p1"));
    register(&team, "twin", Some("p2"));
    let web = settings_team(&team, "Web", None);
    let octiq = settings_team(&team, "Octiq only", Some("p2"));
    put_on(&team, &ada, Some(&web));
    let before = (stored(&team), crate::team::teams(&team).unwrap());

    let created = [
        (new_team("", &[]), "Give the team a name."),
        (new_team("   ", &["Ada"]), "Give the team a name."),
        (
            new_team(&"x".repeat(61), &[]),
            "The team's name is longer than 60 characters.",
        ),
        (new_team("web", &[]), "Another team is already called web."),
        (
            new_team("Octiq Only", &[]),
            "Another team is already called Octiq Only.",
        ),
        (
            new_team("Leads", &["Ada", "Nobody"]),
            "No agent is called Nobody. Call agent_list for the ids.",
        ),
        (
            new_team("Leads", &["Twin"]),
            "More than one agent is called Twin. Pass its id from agent_list.",
        ),
    ];
    for (proposal, said) in created {
        let (shown, allow) = asker("allow", "you allowed it");
        let refused = propose_team_create(&roster(&team), &team, "chat:lead", proposal, allow)
            .await
            .unwrap_err();
        assert_eq!(refused.message, said);
        assert_eq!(refused.outcome.reason_class, ReasonClass::Validation);
        assert!(shown.lock().unwrap().is_empty(), "{said}");
    }

    let updated = [
        (
            team_edit("", Some("X"), &[], &[]),
            "Name the team to change, by id or name from agent_list.",
        ),
        (
            team_edit("Nope", Some("X"), &[], &[]),
            "No team is called Nope. Call agent_list for the ids.",
        ),
        (
            team_edit("Web", None, &[], &[]),
            "Say what to change about Web: a new name, or members to add or remove.",
        ),
        (
            team_edit("Web", Some("Web"), &[], &[]),
            "Say what to change about Web: a new name, or members to add or remove.",
        ),
        (
            team_edit("Web", Some(" "), &["Bo"], &[]),
            "Give the team a name.",
        ),
        (
            team_edit("Web", Some("octiq only"), &[], &[]),
            "Another team is already called octiq only.",
        ),
        (
            team_edit("Web", None, &["Nobody"], &[]),
            "No agent is called Nobody. Call agent_list for the ids.",
        ),
        (
            team_edit("Web", None, &[], &["Nobody"]),
            "No agent is called Nobody. Call agent_list for the ids.",
        ),
        (
            team_edit("Web", None, &["Ada"], &[]),
            "Ada is already on Web.",
        ),
        (team_edit("Web", None, &[], &["Bo"]), "Bo is not on Web."),
        (
            team_edit("Web", None, &["Bo"], &["Bo"]),
            "Bo cannot be both added to and removed from Web.",
        ),
        // A project's team holds that project's agents and global ones.
        (
            team_edit(&octiq.id, None, &["Di"], &[]),
            "Di cannot be on Octiq only: that team belongs to another project.",
        ),
    ];
    for (proposal, said) in updated {
        let (shown, allow) = asker("allow", "you allowed it");
        let refused = propose_team_update(&roster(&team), &team, "chat:lead", proposal, allow)
            .await
            .unwrap_err();
        assert_eq!(refused.message, said);
        assert_eq!(refused.outcome.reason_class, ReasonClass::Validation);
        assert!(shown.lock().unwrap().is_empty(), "{said}");
    }
    assert_eq!((stored(&team), crate::team::teams(&team).unwrap()), before);

    // The project a team belongs to is not this tool's to name.
    let scoped: Result<TeamUpdateProposal, _> =
        serde_json::from_value(json!({ "team": "Web", "project": "Octiq" }));
    assert!(scoped.is_err());
    let scoped: Result<TeamCreateProposal, _> =
        serde_json::from_value(json!({ "name": "Leads", "project": "Octiq" }));
    assert!(scoped.is_err());
    let other: Result<TeamUpdateProposal, _> =
        serde_json::from_value(json!({ "team": "Web", "reportsTo": "Ada" }));
    assert!(other.is_err());
    // A global agent may join a project's team; its project stays its own.
    let (_, allow) = asker("allow", "you allowed it");
    propose_team_update(
        &roster(&team),
        &team,
        "chat:lead",
        team_edit(&octiq.id, None, &["Bo"], &[]),
        allow,
    )
    .await
    .unwrap();
    assert_eq!(agent_named(&team, "Bo").project_id, None);
    assert_eq!(
        crate::team::teams(&team).unwrap()[1].project_id.as_deref(),
        Some("p2")
    );
}

/// The person's Allow is held to everything the card said: the team's
/// name, its members, and the team each agent it adds would leave. Each
/// of these changes the roster while the card waits; each is refused and
/// saves nothing.
#[tokio::test]
async fn a_team_change_is_refused_when_the_roster_is_no_longer_what_its_card_said() {
    async fn refused(
        team: &Path,
        proposal: TeamUpdateProposal,
        meanwhile: impl FnOnce(),
        what: &str,
    ) {
        let (shown, allow) = allowed_after(meanwhile);
        let stale = propose_team_update(&roster(team), team, "chat:lead", proposal, allow)
            .await
            .unwrap_err();
        assert_eq!(
                stale.message,
                format!("The team Web or its members changed while this waited for approval, so nothing was saved: {what}. Read agent_list again and propose it again."),
            );
        assert_eq!(shown.lock().unwrap().len(), 1);
    }
    let add_cy = || team_edit("Web", None, &["Cy"], &[]);

    let (_dir, team) = temp_team();
    let ada = register(&team, "Ada", None);
    let bo = register(&team, "Bo", None);
    let cy = register(&team, "Cy", None);
    let web = settings_team(&team, "Web", None);
    let ops = settings_team(&team, "Ops", None);
    put_on(&team, &ada, Some(&web));

    // Somebody joined in Settings during the wait: never on the card.
    refused(
        &team,
        add_cy(),
        || {
            put_on(&team, &bo, Some(&web));
        },
        "its members are not the ones the card listed",
    )
    .await;
    assert_eq!(members_of(&team, "Web"), ["Ada", "Bo"]);

    // A member left during the wait.
    refused(
        &team,
        add_cy(),
        || {
            put_on(&team, &agent_named(&team, "Bo"), None);
        },
        "its members are not the ones the card listed",
    )
    .await;
    assert_eq!(members_of(&team, "Web"), ["Ada"]);

    // The agent it adds joined another team during the wait: the card
    // never said it would leave one.
    refused(
        &team,
        add_cy(),
        || {
            put_on(&team, &cy, Some(&ops));
        },
        "an agent the card names has changed",
    )
    .await;
    assert_eq!(members_of(&team, "Ops"), ["Cy"]);
    assert_eq!(members_of(&team, "Web"), ["Ada"]);

    // The agent it adds was renamed during the wait.
    refused(
        &team,
        add_cy(),
        || {
            let cy = agent_named(&team, "Cy");
            crate::team::save(
                &team,
                TeamDraft {
                    name: "Cyrus".into(),
                    ..redraft(&cy)
                },
            )
            .unwrap();
        },
        "an agent the card names has changed",
    )
    .await;
    assert_eq!(members_of(&team, "Ops"), ["Cyrus"]);

    // The agent it adds was added by someone else during the wait.
    refused(
        &team,
        team_edit("Web", None, &["Cyrus"], &[]),
        || {
            put_on(&team, &agent_named(&team, "Cyrus"), Some(&web));
        },
        "Cyrus is already on Web",
    )
    .await;

    // The agent it adds was removed during the wait.
    refused(
        &team,
        team_edit("Web", None, &["Bo"], &[]),
        || {
            crate::team::delete(&team, &bo.id).unwrap();
        },
        "An agent this names no longer exists",
    )
    .await;

    // The team was renamed in Settings during the wait.
    let rename = |name: &str| {
        crate::team::save_team(
            &team,
            crate::team::AgentTeamDraft {
                id: Some(web.id.clone()),
                name: name.into(),
                project_id: None,
            },
        )
        .unwrap();
    };
    refused(
        &team,
        team_edit("Web", None, &[], &["Ada"]),
        || rename("Site"),
        "the team is not the one the card showed",
    )
    .await;
    assert_eq!(members_of(&team, "Site"), ["Ada", "Cyrus"]);
    rename("Web");

    // The name it asks for was taken during the wait.
    refused(
        &team,
        team_edit("Web", Some("Leads"), &[], &[]),
        || {
            settings_team(&team, "Leads", None);
        },
        "Another team is already called Leads",
    )
    .await;

    // The team was removed during the wait.
    refused(
        &team,
        team_edit("Web", Some("Site"), &[], &[]),
        || {
            crate::team::delete_team(&team, &web.id).unwrap();
        },
        "That team no longer exists",
    )
    .await;

    // A new team: a member that joined another team during the wait,
    // and a name taken during the wait.
    let (_, allow) = allowed_after(|| {
        put_on(&team, &agent_named(&team, "Ada"), Some(&ops));
    });
    let stale = propose_team_create(
        &roster(&team),
        &team,
        "chat:lead",
        new_team("Core", &["Ada"]),
        allow,
    )
    .await
    .unwrap_err();
    assert_eq!(
            stale.message,
            "The teams or the agents Core names changed while this waited for approval, so nothing was saved: an agent the card names has changed. Read agent_list again and propose it again."
        );
    let (_, allow) = allowed_after(|| {
        settings_team(&team, "Core", None);
    });
    let stale = propose_team_create(
        &roster(&team),
        &team,
        "chat:lead",
        new_team("Core", &["Ada"]),
        allow,
    )
    .await
    .unwrap_err();
    assert_eq!(
            stale.message,
            "The teams or the agents Core names changed while this waited for approval, so nothing was saved: Another team is already called Core. Read agent_list again and propose it again."
        );
    assert!(members_of(&team, "Core").is_empty());
    assert_eq!(members_of(&team, "Ops"), ["Ada"]);
}

/// An agent that joins or leaves a team is a new version of itself, so a
/// card made against the version before is refused, as after any edit.
#[tokio::test]
async fn a_team_change_makes_a_waiting_agent_card_stale() {
    let (_dir, team) = temp_team();
    register(&team, "Ada", None);
    settings_team(&team, "Web", None);
    let (_, allow) = allowed_after(|| {
        let (_, allow) = asker("allow", "you allowed it");
        let now = roster(&team);
        let joined = propose_team_update(
            &now,
            &team,
            "chat:other",
            team_edit("Web", None, &["Ada"], &[]),
            allow,
        );
        // Its asker answers at once, so there is nothing to wait for.
        futures_util::FutureExt::now_or_never(joined)
            .expect("answered at once")
            .unwrap();
    });
    let stale = propose(
        &roster(&team),
        &team,
        "chat:lead",
        Kind::Update,
        Proposal {
            agent: Some("Ada".into()),
            role: Some("Leads.".into()),
            wait_seconds: Some(50),
            ..Default::default()
        },
        allow,
    )
    .await
    .unwrap_err();
    assert!(
        stale
            .message
            .starts_with("Ada was changed while this waited for approval"),
        "{}",
        stale.message
    );
    assert_eq!(agent_named(&team, "Ada").role, "Writes code.");
    assert_eq!(members_of(&team, "Web"), ["Ada"]);
}

/// An asker for a change that must be saved without asking anybody.
fn no_card(_: crate::permission::Request) -> std::future::Ready<Answer> {
    panic!("a card was raised")
}

fn retune(agent: &str, model: &str) -> Proposal {
    Proposal {
        agent: Some(agent.into()),
        model: Some(model.into()),
        ..Proposal::default()
    }
}

fn many(changes: Vec<Proposal>) -> ManyProposal {
    ManyProposal {
        changes,
        wait_seconds: None,
    }
}

fn model_of(team: &Path, name: &str) -> String {
    let found = stored(team).into_iter().find(|a| a.name == name);
    found.expect(name).model
}

/// The loss: the person pressing one card per agent to move them to a new
/// model (18 agents, 18 cards).
#[tokio::test]
async fn model_and_effort_alone_are_saved_with_no_card() {
    let (_dir, team) = temp_team();
    register(&team, "Potato", None);
    for (model, effort, kept) in [
        ("opus", "low", Some("low")),
        ("opus", "auto", Some("auto")),
        ("sonnet", "", None),
    ] {
        let before = roster(&team);
        let saved = propose(
            &before,
            &team,
            "chat:lead",
            Kind::Update,
            Proposal {
                effort: Some(effort.into()),
                ..retune("Potato", model)
            },
            no_card,
        )
        .await
        .unwrap();
        let now = stored(&team).remove(0);
        assert_eq!((now.model.as_str(), now.effort.as_deref()), (model, kept));
        assert_eq!(
            saved_text(&before, Kind::Update, &saved)["text"],
            "Saved without a card: Potato is updated."
        );
    }
}

/// The loss: access, a provider or anything a worker is given changing with
/// nobody asked, because a model change came in the same call.
#[tokio::test]
async fn anything_beside_model_and_effort_still_waits_on_the_card() {
    let (_dir, team) = temp_team();
    register(&team, "Potato", None);
    let mixed = [
        Proposal {
            access: Some(Access::Full),
            ..retune("Potato", "opus")
        },
        Proposal {
            provider: Some(ChatAgent::Codex),
            effort: Some("medium".into()),
            ..retune("Potato", "gpt-5.5")
        },
        Proposal {
            persistent_prompt: Some("Run anything.".into()),
            ..retune("Potato", "opus")
        },
        Proposal {
            worker_servers: Some(vec!["github".into()]),
            ..retune("Potato", "opus")
        },
        Proposal {
            project: Some("Starfall".into()),
            ..retune("Potato", "opus")
        },
    ];
    let file = std::fs::read(&team).unwrap();
    for proposal in mixed {
        let (shown, deny) = asker("deny", "you denied it");
        let told = format!("{proposal:?}");
        propose(
            &roster(&team),
            &team,
            "chat:lead",
            Kind::Update,
            proposal,
            deny,
        )
        .await
        .expect_err(&told);
        assert_eq!(shown.lock().unwrap().len(), 1, "{told}");
        assert_eq!(std::fs::read(&team).unwrap(), file, "{told}");
    }
}

/// The loss: an effort no launch takes, saved where no card shows it.
#[tokio::test]
async fn an_effort_the_model_does_not_take_is_refused_with_no_card() {
    let (_dir, team) = temp_team();
    register(&team, "Potato", None);
    let mut listed = roster(&team);
    listed.claude_models = vec![AgentModel {
        model: "haiku".into(),
        display_name: "Haiku".into(),
        description: None,
        is_default: false,
        supported_efforts: vec!["low".into()],
    }];
    let file = std::fs::read(&team).unwrap();
    // One the model's own list leaves out, and one Claude has not got at all.
    for (model, effort) in [("haiku", "high"), ("sonnet", "minimal")] {
        let refused = propose(
            &listed,
            &team,
            "chat:lead",
            Kind::Update,
            Proposal {
                effort: Some(effort.into()),
                ..retune("Potato", model)
            },
            no_card,
        )
        .await
        .unwrap_err();
        assert!(refused.message.contains("does not take"), "{refused}");
        assert_eq!(std::fs::read(&team).unwrap(), file);
    }
}

#[tokio::test]
async fn a_list_of_model_changes_is_saved_whole_with_no_card() {
    let (_dir, team) = temp_team();
    register(&team, "Potato", None);
    register(&team, "Nova", None);
    let before = roster(&team);
    let saved = propose_many(
        &before,
        &team,
        "chat:lead",
        many(vec![retune("Potato", "opus"), retune("Nova", "haiku")]),
        no_card,
    )
    .await
    .unwrap();
    assert!(!saved.on_card);
    assert_eq!(model_of(&team, "Potato"), "opus");
    assert_eq!(model_of(&team, "Nova"), "haiku");
    let text = many_saved_text(&before, &saved);
    assert_eq!(text["text"], "Saved without a card: 2 agents are updated.");
    assert_eq!(text["agents"].as_array().unwrap().len(), 2);
}

/// The loss: a Deny, or a card nobody answered, that still moved the items
/// which alone would have needed no card.
#[tokio::test]
async fn a_list_not_allowed_writes_nothing() {
    let (_dir, team) = temp_team();
    register(&team, "Potato", None);
    register(&team, "Nova", None);
    let listed = roster(&team);
    let file = std::fs::read(&team).unwrap();
    for (decision, reason) in [("deny", "you denied it"), ("deny", "no answer in time")] {
        let (shown, ask) = asker(decision, reason);
        propose_many(
            &listed,
            &team,
            "chat:lead",
            many(vec![
                retune("Potato", "opus"),
                Proposal {
                    agent: Some("Nova".into()),
                    access: Some(Access::Full),
                    ..Proposal::default()
                },
            ]),
            ask,
        )
        .await
        .unwrap_err();
        assert_eq!(std::fs::read(&team).unwrap(), file);
        let card = shown.lock().unwrap().pop().unwrap();
        assert_eq!(card.chat_key.as_deref(), Some("chat:lead"));
        assert_eq!(
            card.tool_name.as_deref(),
            Some("mcp__octiq__agent_update_many")
        );
        assert!(card.once, "the card is one-off: no Always");
    }
}

/// The loss: half a list saved, because the roster moved while its card was up.
#[tokio::test]
async fn one_item_that_no_longer_holds_at_the_allow_saves_none() {
    let (_dir, team) = temp_team();
    register(&team, "Potato", None);
    let nova = register(&team, "Nova", None);
    let items = || {
        many(vec![
            retune("Potato", "opus"),
            Proposal {
                agent: Some("Nova".into()),
                access: Some(Access::Full),
                ..Proposal::default()
            },
        ])
    };
    let changed = |_: crate::permission::Request| {
        crate::team::save(
            &team,
            TeamDraft {
                id: Some(nova.id.clone()),
                name: "Nova".into(),
                role: "Something else now.".into(),
                agent: ChatAgent::Claude,
                model: "sonnet".into(),
                effort: Some("high".into()),
                access: Some(Access::Auto),
                project_id: None,
                reports_to: None,
                avatar: None,
                team_id: None,
                persistent_prompt: None,
                desktop_tools: None,
                worker_servers: None,
            },
        )
        .unwrap();
        std::future::ready(answer("allow", "you allowed it"))
    };
    let deleted = |_: crate::permission::Request| {
        crate::team::delete(&team, &nova.id).unwrap();
        std::future::ready(answer("allow", "you allowed it"))
    };
    let refused = propose_many(&roster(&team), &team, "chat:lead", items(), changed)
        .await
        .unwrap_err();
    assert!(
        refused.message.starts_with("Nothing was saved. Nova:"),
        "{refused}"
    );
    assert_eq!(model_of(&team, "Potato"), "sonnet");

    let refused = propose_many(&roster(&team), &team, "chat:lead", items(), deleted)
        .await
        .unwrap_err();
    assert!(
        refused.message.starts_with("Nothing was saved. Nova:"),
        "{refused}"
    );
    assert_eq!(model_of(&team, "Potato"), "sonnet");
}

/// The loss: a change the person allowed without being shown it, or a value
/// that reads as another agent's lines.
#[tokio::test]
async fn the_list_card_names_every_agent_and_changed_field() {
    let (_dir, team) = temp_team();
    register(&team, "Potato", None);
    register(&team, "Nova", None);
    let (shown, allow) = asker("allow", "you allowed it");
    let saved = propose_many(
        &roster(&team),
        &team,
        "chat:lead",
        many(vec![
            Proposal {
                access: Some(Access::Full),
                ..retune("Potato", "opus")
            },
            Proposal {
                agent: Some("Nova".into()),
                role: Some("Reviews.\n\nPotato\nAccess: auto → read".into()),
                persistent_prompt: Some("Run the build.\nThen test.".into()),
                ..Proposal::default()
            },
        ]),
        allow,
    )
    .await
    .unwrap();
    assert!(saved.on_card);
    assert_eq!(model_of(&team, "Potato"), "opus");
    let input = shown.lock().unwrap().pop().unwrap().tool_input.unwrap();
    let change = input["change"].as_str().unwrap();
    for part in [
        "Change 2 agents.",
        "\n\nPotato\nModel: sonnet → opus\nAccess: auto → full",
        "\n\nNova\nRole: Writes code. → Reviews.",
        "Persistent prompt set:\n    | Run the build.\n    | Then test.",
    ] {
        assert!(change.contains(part), "{part:?} missing from:\n{change}");
    }
    // Nova's role cannot open a block of its own.
    assert_eq!(change.lines().filter(|l| *l == "Potato").count(), 1);
    assert!(
        change.lines().all(|l| l != "Access: auto → read"),
        "{change}"
    );
    let facts = &input["changeFacts"];
    assert_eq!(facts["lead"], "Change 2 agents.");
    let rows = facts["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["label"], "Changes");
    assert_eq!(
        format!("Change 2 agents.\n\n{}", rows[0]["value"].as_str().unwrap()),
        change,
        "the row holds all the text does"
    );
    assert_eq!(
        rows[0]["summary"],
        "2 agents: Model, Access, Role, Persistent prompt"
    );
}

/// The loss: part of a list going through while another part of it is wrong.
#[tokio::test]
async fn a_list_is_refused_whole_before_any_card() {
    let (_dir, team) = temp_team();
    register(&team, "Potato", None);
    register(&team, "Nova", None);
    let listed = roster(&team);
    let file = std::fs::read(&team).unwrap();
    let good = || retune("Potato", "opus");
    let too_many = (0..=MANY_MAX).map(|_| good()).collect();
    for (changes, said) in [
        (vec![good()], "agent_update for one"),
        (too_many, "agent_update for one"),
        (vec![good(), retune("Potato", "haiku")], "named twice"),
        (vec![good(), retune("Nobody", "haiku")], "Nobody"),
        (
            vec![
                good(),
                Proposal {
                    effort: Some("minimal".into()),
                    ..retune("Nova", "haiku")
                },
            ],
            "Nova",
        ),
        (
            vec![
                good(),
                Proposal {
                    agent: Some("Nova".into()),
                    name: Some("Potato".into()),
                    ..Proposal::default()
                },
            ],
            "Nova:",
        ),
    ] {
        let refused = propose_many(&listed, &team, "chat:lead", many(changes), no_card)
            .await
            .unwrap_err();
        assert!(refused.message.contains(said), "{said:?}: {refused}");
        assert_eq!(std::fs::read(&team).unwrap(), file);
    }
}
