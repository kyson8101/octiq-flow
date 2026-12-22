//! Assignment contract through the real dispatch door, without CLI launches.
use super::*;
use crate::orchestration::{Run, Task};

fn with_routes(check: impl FnOnce(&Services, &Run, &[crate::team::TeamAgent])) {
    let home = crate::test_dir::TestDir::new("assigned-effort");
    let _profile = crate::profile::started_in(&home);
    let wiring = crate::handover::Wiring::scratch();
    let save =
        |value| crate::team::save(&wiring.team, serde_json::from_value(value).unwrap()).unwrap();
    let lead =
        save(json!({"name":"Lead", "role":"Coordinates", "agent":"codex", "model":"gpt-5.6-sol"}));
    let primary = save(
        json!({"name":"Primary", "role":"Implements", "agent":"codex", "model":"gpt-5.6-sol", "effort":"high", "access":"read", "reportsTo":lead.id}),
    );
    let backup = save(
        json!({"name":"Backup", "role":"Implements", "agent":"claude", "model":"sonnet", "effort":"low", "access":"manual", "reportsTo":lead.id}),
    );
    let gemini = save(
        json!({"name":"Gemini", "role":"Implements", "agent":"antigravity", "model":"gemini-3.8-flash-high", "access":"read", "reportsTo":lead.id}),
    );
    let child = save(
        json!({"name":"Child", "role":"Implements", "agent":"claude", "model":"haiku", "effort":"medium", "access":"read", "reportsTo":primary.id}),
    );
    crate::team::record_lead(&wiring.team, "chat:master", &lead, "workspace", false).unwrap();
    let store = Arc::new(OrchestrationStore::load(home.join("ledger.json")));
    let run = store
        .create_run(
            "chat:master".into(),
            "Test assignments".into(),
            "workspace".into(),
            home.to_string_lossy().into(),
            Some(2),
        )
        .unwrap();
    let svc = Services {
        orchestrations: store,
        workspaces: Arc::new(WorkspaceState::with_projects(vec![serde_json::from_value(
            json!({"id":"workspace", "name":"Project", "primary_path":home.0, "paths":[]}),
        )
        .unwrap()])),
        chats: Arc::new(ChatManager::default()),
        watch: Arc::new(FileWatchState::default()),
        git_watch: Arc::new(GitWatchState::default()),
        ptys: Arc::new(PtyManager::default()),
        handovers: wiring,
        proposals: std::sync::Arc::new(crate::review_proposals::Proposals::at(
            crate::profile::profile_dir(),
        )),
    };
    check(&svc, &run, &[primary, backup, gemini, child]);
}

fn create(
    svc: &Services,
    run: &Run,
    agent: &crate::team::TeamAgent,
    extra: Value,
) -> Result<Task, String> {
    let mut args = json!({"actorChatKey":"chat:master", "runId":run.id, "assignee":agent.id, "title":"Implement", "spec":"Bounded work"});
    args.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    serde_json::from_value(dispatch(svc, "orchestration_task_create", args)?)
        .map_err(|e| e.to_string())
}

fn now(svc: &Services, id: &str) -> Task {
    svc.orchestrations
        .snapshot(None)
        .unwrap()
        .tasks
        .into_iter()
        .find(|t| t.id == id)
        .unwrap()
}

// A separate copy of the test binary keeps CODEX_HOME changes out of parallel
// tests. Removing it makes the real dispatch read paths::home_dir's scratch
// home, never this machine's ~/.codex, with no provider process launched.
fn check_codex_cache_miss(case: &str, test_name: &str) {
    const CHILD: &str = "OCTIQ_TEST_CODEX_EFFORT_CACHE_MISS";
    if std::env::var(CHILD).as_deref() != Ok(case) {
        // libtest omits the crate name that module_path! includes.
        let test_name = test_name.split_once("::").unwrap().1;
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([test_name, "--exact", "--nocapture", "--test-threads=1"])
            .env(CHILD, case)
            .env_remove("CODEX_HOME")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        let printed = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.status.success(), "{printed}");
        assert!(printed.contains("1 passed"), "the copy ran it: {printed}");
        return;
    }

    let cache = crate::paths::home_dir()
        .unwrap()
        .join(".codex/models_cache.json");
    assert!(!cache.exists());
    match case {
        "missing" => {}
        "corrupt" | "unknown slug" => {
            crate::profile::make_dir(cache.parent().unwrap()).unwrap();
            let contents = if case == "corrupt" {
                "{invalid JSON"
            } else {
                r#"{"models":[{"slug":"another-model","supported_reasoning_levels":[{"effort":"ultra"}]}]}"#
            };
            std::fs::write(&cache, contents).unwrap();
        }
        _ => panic!("unknown cache-miss case: {case}"),
    }

    with_routes(|svc, run, agents| {
        for model in ["gpt-5.6-luna", "gpt-6-luna"] {
            for registered_effort in ["high", "ultra"] {
                let mut draft = serde_json::to_value(&agents[0]).unwrap();
                draft["model"] = json!(model);
                draft["effort"] = json!(registered_effort);
                let agent =
                    crate::team::save(&svc.handovers.team, serde_json::from_value(draft).unwrap())
                        .unwrap();
                let before = svc.orchestrations.snapshot(None).unwrap().tasks.len();
                let refused = create(svc, run, &agent, json!({"effort":"ultra"})).unwrap_err();
                assert!(refused.contains(model), "{refused}");
                assert!(
                    refused.contains("model's supported efforts could not be read"),
                    "{refused}"
                );
                assert!(
                    refused.contains("Valid efforts: low, medium, high, xhigh, max."),
                    "{refused}"
                );
                assert_eq!(
                    svc.orchestrations.snapshot(None).unwrap().tasks.len(),
                    before
                );
                let chosen = create(svc, run, &agent, json!({"effort":"high"})).unwrap();
                assert_eq!(chosen.worker.unwrap().effort.as_deref(), Some("high"));
                assert!(chosen.effort_chosen);
                let inherited = create(svc, run, &agent, json!({})).unwrap();
                assert_eq!(
                    inherited.worker.unwrap().effort.as_deref(),
                    Some(registered_effort)
                );
                assert!(!inherited.effort_chosen);
            }
        }
    });
}

#[test]
fn lead_effort_with_missing_codex_cache_uses_baseline_and_preserves_default() {
    check_codex_cache_miss(
        "missing",
        concat!(
            module_path!(),
            "::lead_effort_with_missing_codex_cache_uses_baseline_and_preserves_default"
        ),
    );
}

#[test]
fn lead_effort_with_corrupt_codex_cache_uses_baseline_and_preserves_default() {
    check_codex_cache_miss(
        "corrupt",
        concat!(
            module_path!(),
            "::lead_effort_with_corrupt_codex_cache_uses_baseline_and_preserves_default"
        ),
    );
}

#[test]
fn lead_effort_with_unknown_codex_slug_uses_baseline_and_preserves_default() {
    check_codex_cache_miss(
        "unknown slug",
        concat!(
            module_path!(),
            "::lead_effort_with_unknown_codex_slug_uses_baseline_and_preserves_default"
        ),
    );
}

#[test]
fn lead_effort_can_go_above_or_below_default_but_identity_stays_registered() {
    with_routes(|svc, run, agents| {
        let default = create(svc, run, &agents[0], json!({})).unwrap();
        assert_eq!(default.worker.unwrap().effort.as_deref(), Some("high"));
        assert!(!default.effort_chosen);
        for effort in ["low", "max"] {
            let task = create(svc, run, &agents[0], json!({"effort":effort, "worker":{"agent":"invented", "model":{}, "access":"full", "effort":effort, "recovery":{"maxRetries":0}}})).unwrap();
            let worker = task.worker.as_ref().unwrap();
            assert_eq!(worker.agent, ChatAgent::Codex);
            assert_eq!(worker.model.as_deref(), Some("gpt-5.6-sol"));
            assert_eq!(worker.access, Access::Read);
            assert_eq!(worker.effort.as_deref(), Some(effort));
            assert_eq!(worker.recovery.as_ref().unwrap().max_retries, 0);
            assert!(task.effort_chosen);
        }
        let nested = create(svc, run, &agents[0], json!({"worker":{"effort":"medium"}})).unwrap();
        assert_eq!(nested.worker.unwrap().effort.as_deref(), Some("medium"));
        // Registration was not changed by any task choice.
        let saved = crate::team::list(&svc.handovers.team, None, true).unwrap();
        assert_eq!(
            saved
                .iter()
                .find(|a| a.id == agents[0].id)
                .unwrap()
                .effort
                .as_deref(),
            Some("high")
        );
    });
}

#[test]
fn conflicting_or_invalid_efforts_leave_the_ledger_unchanged() {
    with_routes(|svc, run, agents| {
        for extra in [
            json!({"effort":"low", "worker":{"effort":"high"}}),
            json!({"effort":"invented"}),
        ] {
            let refused = create(svc, run, &agents[0], extra).unwrap_err();
            assert!(
                refused.contains("differ") || refused.contains("Valid efforts:"),
                "{refused}"
            );
            assert!(svc.orchestrations.snapshot(None).unwrap().tasks.is_empty());
        }
        for effort in ["max", "low"] {
            let refused = create(svc, run, &agents[2], json!({"effort":effort})).unwrap_err();
            assert!(
                refused.contains("omit") && refused.contains("gemini-3.8-flash-high"),
                "{refused}"
            );
        }
        assert_eq!(
            create(svc, run, &agents[2], json!({"effort":"high"}))
                .unwrap()
                .worker
                .unwrap()
                .effort
                .as_deref(),
            Some("high")
        );
        assert!(create(svc, run, &agents[2], json!({}))
            .unwrap()
            .worker
            .unwrap()
            .effort
            .is_none());
    });
}

#[test]
fn revise_changes_only_effort_and_reassign_retains_explicit_choices_across_reload() {
    with_routes(|svc, run, agents| {
        let task = create(svc, run, &agents[0], json!({})).unwrap();
        let revised = dispatch(
            svc,
            "orchestration_task_revise",
            json!({"actorChatKey":"chat:master", "taskId":task.id, "effort":"medium"}),
        )
        .unwrap();
        assert_eq!(revised["worker"]["effort"], "medium");
        assert_eq!(revised["worker"]["agent"], "codex");
        // An explicit choice equal to the old default is still a choice.
        let explicit = create(svc, run, &agents[0], json!({"effort":"high"})).unwrap();
        let reloaded =
            OrchestrationStore::load(std::path::Path::new(&run.root_path).join("ledger.json"));
        let persisted = reloaded
            .snapshot(None)
            .unwrap()
            .tasks
            .into_iter()
            .find(|t| t.id == explicit.id)
            .unwrap();
        assert!(persisted.effort_chosen);
        let moved = dispatch(svc, "orchestration_task_reassign", json!({"actorChatKey":"chat:master", "taskId":explicit.id, "assignee":agents[1].id, "reason":"Backup takes over"})).unwrap();
        assert_eq!(moved["worker"]["effort"], "high");
        assert_eq!(moved["worker"]["agent"], "claude");
        assert_eq!(moved["worker"]["model"], "sonnet");
        assert_eq!(moved["worker"]["access"], "manual");
        let inherited = create(svc, run, &agents[0], json!({})).unwrap();
        let moved = dispatch(svc, "orchestration_task_reassign", json!({"actorChatKey":"chat:master", "taskId":inherited.id, "assignee":agents[1].id, "reason":"Use backup default"})).unwrap();
        assert_eq!(moved["worker"]["effort"], "low");
        let refused = dispatch(svc, "orchestration_task_reassign", json!({"actorChatKey":"chat:master", "taskId":task.id, "assignee":agents[2].id, "reason":"Cross-provider takeover"})).unwrap_err();
        assert!(refused.contains("Pass a new `effort`"), "{refused}");
        assert_eq!(now(svc, &task.id).assignee.unwrap().id, agents[0].id);
        let matched = dispatch(svc, "orchestration_task_reassign", json!({"actorChatKey":"chat:master", "taskId":task.id, "assignee":agents[2].id, "worker":{"effort":"high"}, "reason":"Match Gemini effort"})).unwrap();
        assert_eq!(matched["worker"]["effort"], "high");
        assert_eq!(matched["worker"]["model"], "gemini-3.8-flash-high");
        let replaced = dispatch(svc, "orchestration_task_reassign", json!({"actorChatKey":"chat:master", "taskId":task.id, "assignee":agents[1].id, "effort":"low", "reason":"Choose backup effort"})).unwrap();
        assert_eq!(replaced["worker"]["effort"], "low");
    });
}

#[test]
fn a_manager_can_choose_effort_when_splitting_its_own_task() {
    with_routes(|svc, run, agents| {
        let parent = create(svc, run, &agents[0], json!({})).unwrap();
        let worker = parent.worker.unwrap();
        let (_, _, attempt, _) = svc
            .orchestrations
            .reserve_attempt(
                "chat:master",
                &crate::orchestration::WorkerLaunch {
                    task_id: parent.id.clone(),
                    agent: worker.agent,
                    model: worker.model,
                    effort: worker.effort,
                    access: worker.access,
                    new_worktree: Some(false),
                    base_branch: String::new(),
                },
            )
            .unwrap();
        let attempt = crate::orchestration::tests::activate_reserved(
            &svc.orchestrations,
            &attempt,
            &run.root_path,
        );
        let subtask = create(svc, run, &agents[3], json!({"actorChatKey":attempt.worker_chat_key, "parentTaskId":parent.id, "worker":{"effort":"low"}})).unwrap();
        assert_eq!(
            subtask.worker.as_ref().unwrap().effort.as_deref(),
            Some("low")
        );
        assert_eq!(
            subtask
                .approved
                .as_ref()
                .unwrap()
                .worker
                .as_ref()
                .unwrap()
                .effort
                .as_deref(),
            Some("low")
        );
        assert_eq!(subtask.split_by.as_deref(), Some(attempt.id.as_str()));
    });
}

/// The approved effort changes only with a change the host approves again:
/// a revision, or a reassignment to another report. A reassignment to the
/// report that already has the task is refused.
#[test]
fn approved_effort_changes_only_with_a_change_the_host_re_approves() {
    with_routes(|svc, run, agents| {
        let task = create(
            svc,
            run,
            &agents[0],
            json!({"effort":"high", "worker":{"recovery":{"maxRetries":0}}}),
        )
        .unwrap();
        let approved_effort = |task: &Task| {
            let approved = task.approved.clone().expect("approved");
            assert_eq!(approved.by, crate::orchestration::approval::FixedBy::Host);
            approved.worker.and_then(|worker| worker.effort)
        };
        assert_eq!(
            approved_effort(&now(svc, &task.id)).as_deref(),
            Some("high")
        );
        dispatch(
            svc,
            "orchestration_task_revise",
            json!({"actorChatKey":"chat:master", "taskId":task.id, "effort":"low"}),
        )
        .unwrap();
        assert_eq!(approved_effort(&now(svc, &task.id)).as_deref(), Some("low"));
        let same = dispatch(svc, "orchestration_task_reassign", json!({"actorChatKey":"chat:master", "taskId":task.id, "assignee":agents[0].id, "effort":"low", "reason":"Only effort changes"})).unwrap_err();
        assert!(same.contains("already has this task"), "{same}");
        assert!(now(svc, &task.id).approved.is_some());
        let moved = dispatch(svc, "orchestration_task_reassign", json!({"actorChatKey":"chat:master", "taskId":task.id, "assignee":agents[1].id, "worker":{"effort":"low", "access":"full"}, "reason":"Backup takes over"})).unwrap();
        assert_eq!(moved["worker"]["effort"], "low");
        assert_eq!(moved["worker"]["access"], "manual");
        assert_eq!(moved["worker"]["recovery"]["maxRetries"], 0);
        let moved = now(svc, &task.id);
        assert_eq!(moved.assignee.as_ref().unwrap().id, agents[1].id);
        assert_eq!(approved_effort(&moved).as_deref(), Some("low"));
    });
}

/// Two doors to a reassignment, chosen by the route. The coordinator's
/// (`_in_chat`, the hook's) does not hand on a task the person stopped; the
/// person's (the mission page's, the socket's) does, and the host approves
/// the new route without clearing the stop: only the person's Start does.
#[test]
fn a_stopped_task_changes_hands_through_the_persons_door_only() {
    with_routes(|svc, run, agents| {
        let task = create(svc, run, &agents[0], json!({})).unwrap();
        // Other work keeps the run going: a run whose only task failed is
        // called failed, and nothing in it changes hands.
        create(svc, run, &agents[0], json!({})).unwrap();
        crate::orchestration::tests::start_as_planned(&svc.orchestrations, &task.id);
        svc.orchestrations.stop_task(&task.id, None).unwrap();
        let hand_on = |cmd: &str| {
            dispatch(
                svc,
                cmd,
                json!({"actorChatKey":"chat:master", "taskId":task.id, "assignee":agents[1].id, "reason":"Backup takes over"}),
            )
        };
        assert_eq!(
            hand_on("orchestration_task_reassign_in_chat").unwrap_err(),
            crate::orchestration::STOPPED_NOT_REASSIGNED
        );
        assert_eq!(now(svc, &task.id).assignee.unwrap().id, agents[0].id);
        let moved = hand_on("orchestration_task_reassign").unwrap();
        assert_eq!(moved["assignee"]["id"], agents[1].id.as_str());
        let moved = now(svc, &task.id);
        assert!(moved.stopped.is_some(), "a handoff never clears the stop");
        assert_eq!(
            moved.approved.unwrap().assignee.map(|a| a.id),
            Some(agents[1].id.clone())
        );
    });
}
