//! What an approval covers (`approval.rs`), as the independent review of
//! 018a40a attacked it: each of its probes is a test here, with the start
//! now refused before anything is reserved. Since 2026-12-09 the host gives
//! the approval when a task is created or changed (`approval::host_approve`).

use super::tests::{
    assigned, enable_automatic_dispatch, finish_attempt, host_launch, launch_for, run,
    start_as_planned, start_task, task, wave,
};
use super::*;

fn dev() -> TaskAssignee {
    TaskAssignee {
        id: "agent_dev".into(),
        name: "Dev".into(),
    }
}

fn settings(access: Access) -> automation::WorkerSettings {
    automation::WorkerSettings {
        agent: ChatAgent::Codex,
        model: Some("gpt-5.6-terra".into()),
        effort: None,
        access,
        recovery: None,
    }
}

fn defaults(access: Access, fallback: Option<&str>) -> automation::WorkerDefaults {
    automation::WorkerDefaults {
        agent: Some(ChatAgent::Codex),
        model: Some("gpt-5.6-terra".into()),
        effort: None,
        access,
        recovery: fallback.map(|model| execution::RecoveryPolicy {
            fallback_model: Some(model.into()),
            ..execution::RecoveryPolicy::default()
        }),
    }
}

/// A run with one task on it, handed to Dev, which the host approved as it
/// was created.
fn approved(store: &OrchestrationStore, worker: Option<automation::WorkerSettings>) -> (Run, Task) {
    let run = run(store);
    let made = store
        .create_task_for(
            "chat:master",
            run.id.clone(),
            "Inspect only".into(),
            "Inspect under command approval".into(),
            Vec::new(),
            None,
            worker,
            Some(dev()),
            None,
        )
        .unwrap();
    let task = task_now(store, &made.id);
    (run, task)
}

/// A run with `count` ready tasks on it, each approved by the host as it
/// was created, oldest first.
fn ready_tasks(store: &OrchestrationStore, count: usize) -> (Run, Vec<Task>) {
    let run = run(store);
    let tasks: Vec<Task> = (0..count).map(|_| task(store, &run, Vec::new())).collect();
    // Created in one millisecond they would sort by their random ids.
    store
        .mutate(|data| {
            for (age, task) in tasks.iter().rev().enumerate() {
                data.tasks.get_mut(&task.id).unwrap().created_at -= 10 * (age as i64 + 1);
            }
            Ok(())
        })
        .unwrap();
    (run, tasks)
}

fn task_now(store: &OrchestrationStore, id: &str) -> Task {
    store
        .snapshot(None)
        .unwrap()
        .tasks
        .into_iter()
        .find(|task| task.id == id)
        .unwrap()
}

/// The approved effort is what runs until the task is changed through a
/// door that re-approves it: a write to `task.worker` some other way moves
/// neither the approval nor what a start may ask for. A revision through
/// the lead's door is re-approved by the host, as it now stands.
#[test]
fn approved_worker_effort_is_fixed_until_a_change_the_host_re_approves() {
    let store = OrchestrationStore::default();
    let (_run, task) = approved(
        &store,
        Some(automation::WorkerSettings {
            effort: Some("low".into()),
            ..settings(Access::Manual)
        }),
    );
    let changed = automation::WorkerSettings {
        effort: Some("high".into()),
        ..settings(Access::Manual)
    };
    store
        .mutate(|data| {
            let task = data.tasks.get_mut(&task.id).unwrap();
            task.effort_chosen = true;
            task.worker = Some(changed.clone());
            Ok(())
        })
        .unwrap();
    assert_eq!(
        task_now(&store, &task.id).lead_effort().as_deref(),
        Some("low")
    );
    assert_eq!(
        task_now(&store, &task.id)
            .approved
            .unwrap()
            .worker
            .unwrap()
            .effort
            .as_deref(),
        Some("low")
    );
    for by in [StartedBy::Coordinator, StartedBy::Page { retry_of: None }] {
        let refused = store
            .reserve_attempt_for(
                "chat:master",
                &WorkerLaunch {
                    effort: Some("high".into()),
                    ..host_launch(&store, &task.id)
                },
                by,
            )
            .unwrap_err();
        assert!(refused.contains("high effort instead of low"), "{refused}");
    }
    assert!(attempts_of(&store, &task.id).is_empty());

    // The lead's revision is a change the host approves again at once.
    let revised = store
        .revise_task(
            "chat:master",
            &task.id,
            TaskRevision {
                route: Some((Some(changed), task.assignee.clone(), None)),
                ..Default::default()
            },
        )
        .unwrap();
    let fixed = revised.approved.unwrap();
    assert_eq!(fixed.by, approval::FixedBy::Host);
    assert_eq!(fixed.worker.unwrap().effort.as_deref(), Some("high"));
    assert_eq!(
        start_as_planned(&store, &task.id).effort.as_deref(),
        Some("high")
    );
}

/// A reassignment sets the new worker and the lead's effort provenance, and
/// the host approves the task again as handed over: the new worker, its
/// effort and its assignee are what a start is compared with.
#[test]
fn reassigning_with_effort_is_re_approved_by_the_host_with_its_provenance() {
    for originally_chosen in [false, true] {
        let store = OrchestrationStore::default();
        let (_, initial) = approved(
            &store,
            Some(automation::WorkerSettings {
                effort: Some("high".into()),
                ..settings(Access::Manual)
            }),
        );
        store
            .mutate(|data| {
                data.tasks.get_mut(&initial.id).unwrap().effort_chosen = originally_chosen;
                Ok(())
            })
            .unwrap();
        let before = task_now(&store, &initial.id);
        let moved = store
            .reassign_task_with_effort(
                "chat:master",
                &before.id,
                (
                    Some(automation::WorkerSettings {
                        effort: Some("low".into()),
                        ..settings(Access::Manual)
                    }),
                    Some(TaskAssignee {
                        id: "backup".into(),
                        name: "Backup".into(),
                    }),
                    None,
                ),
                "Backup takeover".into(),
                Some(true),
                ReassignedBy::Coordinator,
            )
            .unwrap();
        assert!(moved.effort_chosen);
        assert_eq!(moved.lead_effort().as_deref(), Some("low"));
        let fixed = moved.approved.clone().unwrap();
        assert_eq!(fixed.by, approval::FixedBy::Host);
        assert_eq!(
            fixed.worker.as_ref().unwrap().effort.as_deref(),
            Some("low")
        );
        assert_eq!(fixed.assignee.as_ref().unwrap().id, "backup");
        assert_ne!(Some(fixed), before.approved);
        let refused = store
            .reserve_attempt(
                "chat:master",
                &WorkerLaunch {
                    effort: Some("high".into()),
                    ..host_launch(&store, &before.id)
                },
            )
            .unwrap_err();
        assert!(refused.contains("high effort instead of low"), "{refused}");
    }
}

fn attempts_of(store: &OrchestrationStore, task_id: &str) -> Vec<Attempt> {
    let mut attempts: Vec<Attempt> = store
        .snapshot(None)
        .unwrap()
        .attempts
        .into_iter()
        .filter(|attempt| attempt.task_id == task_id)
        .collect();
    attempts.sort_by_key(|attempt| attempt.number);
    attempts
}

/// A capacity failure, which the host retries by itself.
fn fail_for_capacity(store: &OrchestrationStore, attempt: &Attempt) {
    store
        .observe_worker_event(
            &attempt.worker_chat_key,
            &json!({"type":"turn.failed", "error":{"message":"Selected model is at capacity"}}),
        )
        .unwrap();
}

#[test]
fn all_limited_providers_hold_before_reservation_without_spending_retries() {
    let home = crate::test_dir::TestDir::new("quota-hold");
    let _profile = crate::profile::started_in(&home);
    let store = OrchestrationStore::default();
    let (_run, task) = approved(&store, Some(settings(Access::Edits)));
    let launch = host_launch(&store, &task.id);
    let (_, _, first, _) = store.reserve_attempt("chat:master", &launch).unwrap();
    let first = store
        // If the hold regresses, workspace preparation must fail before any
        // real CLI can start, including when running this test against base.
        .activate_attempt(
            &first.id,
            home.join("must-not-launch").to_string_lossy().into_owned(),
            "".into(),
            false,
        )
        .unwrap();
    store
        .observe_worker_event(
            &first.worker_chat_key,
            &json!({"type":"turn.failed", "error":{"message":"Usage limit reached"}}),
        )
        .unwrap();
    let workspaces =
        crate::workspaces::WorkspaceState::with_projects(vec![serde_json::from_value(json!({
            "id":"workspace", "name":"Project", "primary_path":"/tmp", "paths":[]
        }))
        .unwrap()]);
    let chats = Arc::new(ChatManager::default());
    let now = crate::auto_resume::unix_now();
    for agent in [ChatAgent::Codex, ChatAgent::Claude, ChatAgent::Antigravity] {
        chats.failover.limited(agent, None, Some(now + 600), now);
    }
    // Pi on `anthropic/…` is its own account (`pi-anthropic`); without this the
    // result would depend on whether `pi` is installed on the machine.
    chats.failover.limited(
        ChatAgent::Pi,
        Some("anthropic/claude-opus-5-5"),
        Some(now + 600),
        now,
    );
    let before = task_now(&store, &task.id);
    let count = attempts_of(&store, &task.id)[0].execution.retry_count;
    for by in [StartedBy::Coordinator, StartedBy::Recovery(&first.id)] {
        let error = store
            .start_worker_for(
                chats.clone(),
                &workspaces,
                "chat:master",
                launch.clone(),
                by,
            )
            .unwrap_err();
        assert!(error.starts_with("Provider quota pending:"), "{error}");
        assert_eq!(attempts_of(&store, &task.id).len(), 1);
        let attempt = &attempts_of(&store, &task.id)[0];
        assert_eq!(attempt.execution.next_retry_at, Some((now + 600) * 1000));
        assert_eq!(attempt.execution.retry_count, count);
        assert_eq!(attempt.access, Access::Edits);
        assert_eq!(task_now(&store, &task.id).retries_used, before.retries_used);
    }
    // A due host recovery follows the same door and retains the scheduled hold.
    store
        .mutate(|data| {
            data.attempts
                .get_mut(&first.id)
                .unwrap()
                .execution
                .next_retry_at = Some(now_ms() - 1);
            Ok(())
        })
        .unwrap();
    store
        .recover_due_workers(chats, &workspaces, now_ms())
        .unwrap();
    assert_eq!(attempts_of(&store, &task.id).len(), 1);
    assert_eq!(
        attempts_of(&store, &task.id)[0].execution.next_retry_at,
        Some((now + 600) * 1000)
    );
    assert_eq!(task_now(&store, &task.id).retries_used, before.retries_used);
}

#[test]
fn fable_worker_handoff_uses_sol_and_retains_approved_fable_identity() {
    let store = OrchestrationStore::default();
    let chosen = automation::WorkerSettings {
        agent: ChatAgent::Claude,
        model: Some("fable".into()),
        effort: Some("high".into()),
        ..settings(Access::Manual)
    };
    let (_, task) = approved(&store, Some(chosen.clone()));
    let (_, _, reserved, _) = store
        .reserve_attempt("chat:master", &host_launch(&store, &task.id))
        .unwrap();
    let source = crate::provider_failover::Settings {
        agent: reserved.agent,
        model: reserved.model.clone(),
        effort: reserved.effort.clone(),
        access: reserved.access,
    };
    let astra = crate::provider_failover::equivalent(&source, ChatAgent::Codex).unwrap();
    assert!(store
        .redirect_limited_attempt(&reserved.id, &astra)
        .is_err());
    let sol = crate::provider_failover::equivalent_for_worker(&source, ChatAgent::Codex).unwrap();
    let actual = store.redirect_limited_attempt(&reserved.id, &sol).unwrap();
    assert_eq!(actual.model.as_deref(), Some("gpt-5.6-sol"));
    assert_eq!(actual.agent, ChatAgent::Codex);
    assert_eq!(actual.access, Access::Manual);
    assert_eq!(actual.assignee, task.assignee);
    assert_eq!(actual.execution.provider_origin, Some(chosen.clone()));
    assert_eq!(
        approval::worker_of(&task_now(&store, &task.id)),
        Some(&chosen)
    );
}

#[test]
fn host_provider_handoff_keeps_approval_identity_and_blocks_wider_settings() {
    let store = OrchestrationStore::default();
    let (_run, task) = approved(&store, Some(settings(Access::Manual)));
    let canonical = host_launch(&store, &task.id);
    let (_, _, reserved, _) = store.reserve_attempt("chat:master", &canonical).unwrap();
    let source = crate::provider_failover::Settings {
        agent: reserved.agent,
        model: reserved.model.clone(),
        effort: reserved.effort.clone(),
        access: reserved.access,
    };
    let target = crate::provider_failover::equivalent(&source, ChatAgent::Claude).unwrap();
    let mut wider = target.clone();
    wider.access = Access::Full;
    assert!(store
        .redirect_limited_attempt(&reserved.id, &wider)
        .is_err());
    let actual = store
        .redirect_limited_attempt(&reserved.id, &target)
        .unwrap();
    assert_eq!(actual.agent, ChatAgent::Claude);
    assert_eq!(actual.access, Access::Manual);
    assert_eq!(actual.assignee, task.assignee);
    assert_eq!(task_now(&store, &task.id).approved, task.approved);
    assert_eq!(task_now(&store, &task.id).worker, task.worker);
    assert_eq!(
        actual.execution.provider_origin.as_ref().unwrap().agent,
        ChatAgent::Codex
    );
    let actual = store
        .activate_attempt(&actual.id, "/tmp".into(), "".into(), false)
        .unwrap();
    store
        .observe_worker_event(
            &actual.worker_chat_key,
            &json!({ "type": "result", "is_error": true, "result": "Usage limit reached" }),
        )
        .unwrap();
    let runtime_retry = WorkerLaunch {
        agent: actual.agent,
        model: actual.model.clone(),
        effort: actual.effort.clone(),
        ..canonical.clone()
    };
    let (_, _, retry, _) = store
        .reserve_attempt("chat:master", &runtime_retry)
        .unwrap();
    assert_eq!(
        retry.agent,
        ChatAgent::Codex,
        "the exact recorded runtime normalizes back to canonical approval"
    );
    assert_eq!(retry.access, Access::Manual);
    // The normal gates continue to hold changed settings, even after a handoff.
    assert!(store
        .reserve_attempt(
            "chat:master",
            &WorkerLaunch {
                access: Access::Full,
                ..canonical
            }
        )
        .is_err());
}

/// Review H1, probes 1 and 7: a task approved at Manual on one model is not
/// started at Full on another, by the coordinator or from the page, with
/// other work added to the run or not. The refusal names both differences,
/// and nothing was reserved or written.
#[test]
fn an_approved_manual_task_does_not_start_with_full_access_or_another_model() {
    for more_work in [true, false] {
        let store = OrchestrationStore::default();
        let (run, approved) = approved(&store, Some(settings(Access::Manual)));
        if more_work {
            task(&store, &run, Vec::new());
        }
        let fixed = approved
            .approved
            .clone()
            .expect("the approval fixed a shape");
        assert_eq!(fixed.by, approval::FixedBy::Host);
        assert_eq!(fixed.worker.as_ref().unwrap().access, Access::Manual);
        assert_eq!(fixed.assignee, Some(dev()));

        let wider = WorkerLaunch {
            access: Access::Full,
            model: Some("gpt-5.6-sol".into()),
            ..launch_for(&approved.id)
        };
        for by in [StartedBy::Coordinator, StartedBy::Page { retry_of: None }] {
            let refused = store
                .reserve_attempt_for("chat:master", &wider, by)
                .unwrap_err();
            assert!(
                refused.contains("This task was approved as codex:terra at manual access for Dev"),
                "{refused}"
            );
            assert!(
                refused.contains("the worker codex:sol instead of codex:terra"),
                "{refused}"
            );
            assert!(
                refused.contains("full access instead of manual"),
                "{refused}"
            );
            assert!(refused.contains("orchestration_task_reassign"), "{refused}");
        }
        // One difference is enough, and each is named for what it is.
        for (launch, named) in [
            (
                WorkerLaunch {
                    access: Access::Full,
                    ..host_launch(&store, &approved.id)
                },
                "full access instead of manual",
            ),
            (
                WorkerLaunch {
                    access: Access::Read,
                    ..host_launch(&store, &approved.id)
                },
                "read access instead of manual",
            ),
            (
                WorkerLaunch {
                    effort: Some("high".into()),
                    ..host_launch(&store, &approved.id)
                },
                "high effort instead of none",
            ),
            (
                WorkerLaunch {
                    agent: ChatAgent::Claude,
                    model: Some("opus".into()),
                    ..host_launch(&store, &approved.id)
                },
                "the worker claude:opus instead of codex:terra",
            ),
            (
                WorkerLaunch {
                    base_branch: "release".into(),
                    ..host_launch(&store, &approved.id)
                },
                "the base branch release instead of",
            ),
        ] {
            let refused = store.reserve_attempt("chat:master", &launch).unwrap_err();
            assert!(refused.contains(named), "{named}: {refused}");
        }
        // Nothing was reserved, and the task is as it was approved.
        assert!(attempts_of(&store, &approved.id).is_empty());
        let after = task_now(&store, &approved.id);
        assert_eq!(after.status, TaskStatus::Ready);
        assert_eq!(after.worker.as_ref().unwrap().access, Access::Manual);
        assert_eq!(after.approved, Some(fixed.clone()));

        // As approved, it starts, and the start writes nothing to the record.
        let started = start_as_planned(&store, &approved.id);
        assert_eq!(started.access, Access::Manual);
        assert_eq!(started.model.as_deref(), Some("gpt-5.6-terra"));
        assert_eq!(task_now(&store, &approved.id).approved, Some(fixed));
    }
}

/// Review H1, probe 2, and rule A2: the run's defaults changed after an
/// approval reach only tasks not yet approved. The task approved under
/// Manual defaults still dispatches at Manual, and a start that asks for the
/// new defaults is refused.
#[test]
fn run_defaults_changed_after_an_approval_do_not_reach_the_approved_task() {
    let store = OrchestrationStore::default();
    let run = run(&store);
    store
        .configure_automation("chat:master", &run.id, Some(defaults(Access::Manual, None)))
        .unwrap();
    let old = task(&store, &run, Vec::new());
    assert!(old.worker.is_none(), "it runs as the run's defaults");
    let fixed = task_now(&store, &old.id).approved.unwrap();
    assert_eq!(fixed.worker.as_ref().unwrap().access, Access::Manual);

    store
        .configure_automation("chat:master", &run.id, Some(defaults(Access::Full, None)))
        .unwrap();
    // What the host's own dispatch would launch it as.
    assert_eq!(host_launch(&store, &old.id).access, Access::Manual);
    let refused = store
        .reserve_attempt(
            "chat:master",
            &WorkerLaunch {
                access: Access::Full,
                ..host_launch(&store, &old.id)
            },
        )
        .unwrap_err();
    assert!(
        refused.contains("full access instead of manual"),
        "{refused}"
    );
    assert_eq!(start_as_planned(&store, &old.id).access, Access::Manual);

    // A task added since is approved under the defaults of ITS creation.
    let added = task(&store, &run, Vec::new());
    assert_eq!(host_launch(&store, &added.id).access, Access::Full);
    let later = task_now(&store, &added.id).approved.unwrap();
    assert_eq!(later.worker.as_ref().unwrap().access, Access::Full);
    assert_eq!(start_as_planned(&store, &added.id).access, Access::Full);
    // And the first one's record did not move with that second approval or
    // its start.
    assert_eq!(task_now(&store, &old.id).approved, Some(fixed));
}

/// A recovery runs under the policy the task was approved with. A fallback
/// model the run's defaults gained afterwards is not in it: the host
/// schedules the retry on the approved fallback, and a start that asks for
/// the other is refused.
#[test]
fn a_recovery_fallback_that_was_not_approved_is_refused() {
    let store = OrchestrationStore::default();
    let run = run(&store);
    store
        .configure_automation(
            "chat:master",
            &run.id,
            Some(defaults(Access::Auto, Some("gpt-5.5"))),
        )
        .unwrap();
    let approved = task(&store, &run, Vec::new());
    let bare = store
        .create_task_for(
            "chat:master",
            run.id.clone(),
            "No fallback".into(),
            "Its own worker, no policy".into(),
            Vec::new(),
            None,
            Some(settings(Access::Auto)),
            None,
            None,
        )
        .unwrap();
    store
        .configure_automation(
            "chat:master",
            &run.id,
            Some(defaults(Access::Auto, Some("gpt-5.6-sol"))),
        )
        .unwrap();

    let first = start_as_planned(&store, &approved.id);
    fail_for_capacity(&store, &first);
    let failed = attempts_of(&store, &approved.id).remove(0);
    assert_eq!(
        failed.execution.retry_model.as_deref(),
        Some("gpt-5.5"),
        "the fallback that was approved, not the one set since"
    );
    store
        .mutate(|data| {
            data.attempts
                .get_mut(&first.id)
                .unwrap()
                .execution
                .next_retry_at = Some(now_ms() - 1);
            Ok(())
        })
        .unwrap();
    let recovery = |model: &str| WorkerLaunch {
        model: Some(model.into()),
        ..host_launch(&store, &approved.id)
    };
    let refused = store
        .reserve_attempt_for(
            "chat:master",
            &recovery("gpt-5.6-sol"),
            StartedBy::Recovery(&first.id),
        )
        .unwrap_err();
    assert!(
        refused.contains(
            "the worker codex:sol instead of codex:terra (or its approved fallback gpt-5.5)"
        ),
        "{refused}"
    );
    assert_eq!(attempts_of(&store, &approved.id).len(), 1);
    let (_, task, retried, _) = store
        .reserve_attempt_for(
            "chat:master",
            &recovery("gpt-5.5"),
            StartedBy::Recovery(&first.id),
        )
        .unwrap();
    assert_eq!(retried.model.as_deref(), Some("gpt-5.5"));
    assert_eq!(
        task.approved.unwrap().worker.unwrap().model.as_deref(),
        Some("gpt-5.6-terra"),
        "a retry on the fallback does not become what was approved"
    );
    // After it, the host's dispatch still launches the approved model.
    assert_eq!(
        host_launch(&store, &approved.id).model.as_deref(),
        Some("gpt-5.6-terra")
    );

    // A task approved with its own worker and no policy of its own took the
    // run's policy of that moment, and none of what came after.
    let first = start_as_planned(&store, &bare.id);
    fail_for_capacity(&store, &first);
    let failed = attempts_of(&store, &bare.id).remove(0);
    assert_eq!(failed.execution.retry_model.as_deref(), Some("gpt-5.5"));
}

/// A task approved with no worker chosen at all (none of its own, no run
/// defaults: a run outside agents mode) has nothing of a worker for its
/// approval to fix. Its first start chooses, and fixes it for every later
/// one.
#[test]
fn a_task_approved_with_no_worker_chosen_is_fixed_by_its_first_start() {
    let store = OrchestrationStore::default();
    let (_run, tasks) = ready_tasks(&store, 1);
    let fixed = task_now(&store, &tasks[0].id).approved.unwrap();
    assert_eq!(fixed.worker, None);
    assert_eq!(fixed.by, approval::FixedBy::Host);
    let first = WorkerLaunch {
        access: Access::Manual,
        ..launch_for(&tasks[0].id)
    };
    let (_, started, attempt, _) = store.reserve_attempt("chat:master", &first).unwrap();
    assert_eq!(
        started.approved.unwrap().worker.unwrap().access,
        Access::Manual
    );
    let attempt = store
        .activate_attempt(&attempt.id, "/tmp".into(), "test".into(), true)
        .unwrap();
    finish_attempt(&store, attempt, WorkerOutcome::Blocked);
    let refused = store
        .reserve_attempt(
            "chat:master",
            &WorkerLaunch {
                access: Access::Full,
                ..first.clone()
            },
        )
        .unwrap_err();
    assert!(
        refused.contains("full access instead of manual"),
        "{refused}"
    );
    store.reserve_attempt("chat:master", &first).unwrap();
}

/// A ledger written before approvals fixed a shape: an approved task takes
/// the shape it has on the first write after, and is held to it from then.
#[test]
fn a_ledger_from_before_shapes_takes_them_on_its_first_write() {
    let store = OrchestrationStore::default();
    let (_run, approved) = approved(&store, Some(settings(Access::Manual)));
    // As such a ledger holds it: approved, with no record of as what.
    {
        let mut inner = store.inner.lock().unwrap();
        inner.data.tasks.get_mut(&approved.id).unwrap().approved = None;
    }
    assert!(task_now(&store, &approved.id).approved.is_none());
    // The very first write is a start that asks for more: it is compared
    // with the shape taken in that same write.
    let refused = store
        .reserve_attempt(
            "chat:master",
            &WorkerLaunch {
                access: Access::Full,
                ..host_launch(&store, &approved.id)
            },
        )
        .unwrap_err();
    assert!(
        refused.contains("full access instead of manual"),
        "{refused}"
    );
    store.mutate(|_| Ok(())).unwrap();
    let fixed = task_now(&store, &approved.id).approved.unwrap();
    assert_eq!(fixed.by, approval::FixedBy::Ledger);
    assert_eq!(fixed.worker.unwrap().access, Access::Manual);
    assert_eq!(fixed.assignee, Some(dev()));
    // A task an old ledger holds unapproved (a run that never asked for a
    // plan) has none, and its start is the coordinator's choice as it
    // always was.
    let free = OrchestrationStore::default();
    let run = run(&free);
    let open = task(&free, &run, Vec::new());
    {
        let mut inner = free.inner.lock().unwrap();
        let task = inner.data.tasks.get_mut(&open.id).unwrap();
        task.approved_at = None;
        task.approved = None;
    }
    free.mutate(|_| Ok(())).unwrap();
    assert!(task_now(&free, &open.id).approved.is_none());
    let (_, _, attempt, _) = free
        .reserve_attempt(
            "chat:master",
            &WorkerLaunch {
                access: Access::Full,
                ..launch_for(&open.id)
            },
        )
        .unwrap();
    assert_eq!(attempt.access, Access::Full);
}

/// A resize leaves what a task runs as alone. A handoff is a change the
/// host approves again at once: the shape it fixes is the task as it then
/// stands, and a start is held to it.
#[test]
fn a_changed_task_is_re_approved_by_the_host_as_it_then_stands() {
    let store = OrchestrationStore::default();
    let (_run, approved) = approved(&store, Some(settings(Access::Manual)));
    let fixed = approved.approved.clone().unwrap();

    store.set_task_size(&approved.id, TaskSize::Large).unwrap();
    assert_eq!(task_now(&store, &approved.id).approved, Some(fixed.clone()));

    // Handed to another agent at Read: that is the shape now.
    store
        .reassign_task(
            "chat:master",
            &approved.id,
            (
                Some(settings(Access::Read)),
                Some(TaskAssignee {
                    id: "agent_bo".into(),
                    name: "Bo".into(),
                }),
                None,
            ),
            "Bo reviews it read-only.".into(),
        )
        .unwrap();
    let again = task_now(&store, &approved.id).approved.unwrap();
    assert_eq!(again.by, approval::FixedBy::Host);
    assert_eq!(again.worker.as_ref().unwrap().access, Access::Read);
    assert_eq!(again.assignee.as_ref().unwrap().name, "Bo");
    assert!(again.at >= fixed.at);
    // The handoff's own guard speaks first for a higher access; the approval
    // refuses what that guard does not look at.
    let above = store
        .reserve_attempt(
            "chat:master",
            &WorkerLaunch {
                access: Access::Manual,
                ..host_launch(&store, &approved.id)
            },
        )
        .unwrap_err();
    assert!(above.contains("handed to Bo"), "{above}");
    let refused = store
        .reserve_attempt(
            "chat:master",
            &WorkerLaunch {
                effort: Some("high".into()),
                ..host_launch(&store, &approved.id)
            },
        )
        .unwrap_err();
    assert!(refused.contains("high effort instead of none"), "{refused}");
    assert_eq!(start_as_planned(&store, &approved.id).access, Access::Read);
}

/// Review H2, probe 3: a task the COORDINATOR creates under an approved
/// parent is new work with a parent id on it, not a split. It does not go by
/// the parent's approval: the host approves it as its own task, with the
/// worker and destination it names, and a start is held to that.
#[test]
fn a_coordinators_task_under_an_approved_parent_gets_its_own_approval() {
    let store = OrchestrationStore::default();
    let (run, parent) = approved(&store, Some(settings(Access::Manual)));
    let child = store
        .create_task_for(
            "chat:master",
            run.id.clone(),
            "Entirely new work".into(),
            "New spec never shown to the person".into(),
            Vec::new(),
            Some(parent.id.clone()),
            Some(settings(Access::Full)),
            Some(dev()),
            Some(TaskDestination {
                project_id: "different".into(),
                project_name: "Different".into(),
                repository: "/tmp".into(),
            }),
        )
        .unwrap();
    assert_eq!(child.parent_task_id.as_deref(), Some(parent.id.as_str()));
    assert!(child.split_by.is_none());
    let own = child.approved.clone().unwrap();
    assert_eq!(own.by, approval::FixedBy::Host, "not the parent's split");
    assert_eq!(own.worker.as_ref().unwrap().access, Access::Full);
    assert_eq!(own.destination.as_ref().unwrap().project_id, "different");
    assert_ne!(Some(own), parent.approved);
    for by in [StartedBy::Coordinator, StartedBy::Page { retry_of: None }] {
        let refused = store
            .reserve_attempt_for(
                "chat:master",
                &WorkerLaunch {
                    access: Access::Read,
                    ..host_launch(&store, &child.id)
                },
                by,
            )
            .unwrap_err();
        assert!(refused.contains("read access instead of full"), "{refused}");
    }
    assert!(attempts_of(&store, &child.id).is_empty());
    // It can be revised like any task of the lead's own, which a real
    // subtask cannot.
    store
        .revise_task(
            "chat:master",
            &child.id,
            TaskRevision {
                spec: Some("Said again".into()),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(wave(&store, &run.id).contains(&child.id));
    assert_eq!(start_as_planned(&store, &child.id).access, Access::Full);
}

/// Review H2, probe 9: the same through the real command, with a registered
/// lead and its direct report, and up to workspace preparation. The child is
/// created, routed and approved by the host as its own task, at its
/// assignee's access; a start that asks for another is refused before it
/// reserves, so nothing is prepared for it.
#[test]
fn the_real_task_create_command_approves_a_coordinators_child_as_its_own() {
    let fixture = crate::test_dir::TestDir::new("m2-route");
    let wiring = crate::handover::Wiring::scratch();
    let team = wiring.team.clone();
    let _team = crate::team::use_test_path(team.clone());
    let agent = |value| crate::team::save(&team, serde_json::from_value(value).unwrap()).unwrap();
    let lead = agent(json!({
        "name": "Lead", "role": "Coordinates", "agent": "codex", "model": "gpt-5.6-terra",
    }));
    let dev = agent(json!({
        "name": "Dev", "role": "Reviews", "agent": "codex", "model": "gpt-5.6-terra",
        "access": "full", "reportsTo": lead.id,
    }));
    crate::team::record_lead(&team, "chat:master", &lead, "workspace", false).unwrap();
    let store = Arc::new(OrchestrationStore::default());
    let (run, parent) = approved(&store, Some(settings(Access::Manual)));
    let svc = crate::dispatch::Services {
        workspaces: Arc::new(crate::workspaces::WorkspaceState::with_projects(vec![
            serde_json::from_value(json!({
                "id": "workspace", "name": "Project", "primary_path": fixture.0, "paths": [],
            }))
            .unwrap(),
        ])),
        chats: Arc::new(ChatManager::default()),
        watch: Arc::new(crate::file_watch::FileWatchState::default()),
        git_watch: Arc::new(crate::git_watch::GitWatchState::default()),
        orchestrations: store.clone(),
        ptys: Arc::new(crate::pty::PtyManager::default()),
        handovers: wiring,
        proposals: std::sync::Arc::new(crate::review_proposals::Proposals::at(
            crate::profile::profile_dir(),
        )),
    };
    let made = crate::dispatch::dispatch(
        &svc,
        "orchestration_task_create",
        json!({
            "actorChatKey": "chat:master", "runId": run.id, "parentTaskId": parent.id,
            "title": "New scope", "spec": "Unreviewed new instructions",
            "assignee": dev.id, "project": "workspace",
        }),
    )
    .unwrap();
    let child: Task = serde_json::from_value(made).unwrap();
    assert!(child.split_by.is_none());
    assert_eq!(child.worker.as_ref().unwrap().access, Access::Full);
    let own = child.approved.clone().unwrap();
    assert_eq!(own.by, approval::FixedBy::Host);
    assert_eq!(own.worker.as_ref().unwrap().access, Access::Full);
    assert_eq!(own.assignee.as_ref().unwrap().id, dev.id);
    let started = crate::dispatch::dispatch(
        &svc,
        "orchestration_worker_start_in_chat",
        json!({
            "actorChatKey": "chat:master", "taskId": child.id,
            "agent": "codex", "model": "gpt-5.6-terra", "access": "manual",
        }),
    )
    .unwrap_err();
    assert!(
        started.contains("manual access instead of full"),
        "{started}"
    );
    let after = store.snapshot(Some(&run.id)).unwrap();
    assert!(
        after.attempts.is_empty(),
        "nothing reserved, nothing prepared"
    );
    assert!(after
        .tasks
        .iter()
        .find(|task| task.id == child.id)
        .unwrap()
        .workspace
        .is_none());
}

/// Review H2, probe 4: a manager's real split still goes by its parent's
/// approval, and it starts only as the worker the host routed it to.
#[test]
fn a_managers_split_inherits_the_approval_and_runs_as_it_was_routed() {
    let store = OrchestrationStore::default();
    let run = run(&store);
    let managed = assigned(&store, &run, "chat:master", None, Vec::new()).unwrap();
    let manager = start_task(&store, &managed.id);
    let part = store
        .create_task_for(
            &manager.worker_chat_key,
            run.id.clone(),
            "Part".into(),
            "Do the part".into(),
            Vec::new(),
            Some(managed.id.clone()),
            Some(settings(Access::Manual)),
            Some(dev()),
            None,
        )
        .unwrap();
    assert_eq!(part.split_by.as_deref(), Some(manager.id.as_str()));
    let fixed = part.approved.clone().unwrap();
    assert_eq!(fixed.by, approval::FixedBy::Split);
    assert_eq!(fixed.worker.as_ref().unwrap().access, Access::Manual);
    // Other work added to the run does not move it.
    task(&store, &run, Vec::new());
    assert_eq!(task_now(&store, &part.id).approved, Some(fixed.clone()));
    let refused = store
        .reserve_attempt(
            "chat:master",
            &WorkerLaunch {
                access: Access::Full,
                ..host_launch(&store, &part.id)
            },
        )
        .unwrap_err();
    assert!(
        refused.contains("full access instead of manual"),
        "{refused}"
    );
    let working = start_as_planned(&store, &part.id);
    assert_eq!(working.access, Access::Manual);
    finish_attempt(&store, working, WorkerOutcome::Completed);
    // Only the manager of THAT task splits it: another worker of the run,
    // naming it as the parent, is not its manager.
    let other = assigned(&store, &run, "chat:master", None, Vec::new()).unwrap();
    let stranger = start_task(&store, &other.id);
    assert!(assigned(
        &store,
        &run,
        &stranger.worker_chat_key,
        Some(managed.id.clone()),
        Vec::new()
    )
    .is_err());
}

/// Review M2: superseding a task takes back the retry the host owed it, and
/// no later start or recovery of it is accepted. The refusal names the task
/// that replaced it.
#[test]
fn superseding_a_task_cancels_its_retry_and_refuses_every_later_start() {
    let store = OrchestrationStore::default();
    let (run, tasks) = ready_tasks(&store, 1);
    enable_automatic_dispatch(&store, &run.id);
    let old = &tasks[0];
    let failed = start_task(&store, &old.id);
    fail_for_capacity(&store, &failed);
    let owed = attempts_of(&store, &old.id).remove(0);
    assert!(owed.execution.next_retry_at.is_some(), "a retry is owed");
    assert_eq!(task_now(&store, &old.id).status, TaskStatus::Blocked);

    let new = store
        .create_task(
            "chat:master",
            run.id.clone(),
            "Do it another way".into(),
            "The replacement".into(),
            Vec::new(),
            None,
            None,
        )
        .unwrap();
    let replaced = store.supersede("chat:master", &old.id, &new.id).unwrap();
    assert_eq!(replaced.superseded_by.as_deref(), Some(new.id.as_str()));
    assert_eq!(replaced.status, TaskStatus::Failed);
    let cancelled = attempts_of(&store, &old.id).remove(0);
    assert!(cancelled.execution.next_retry_at.is_none());
    assert!(cancelled.execution.retry_model.is_none());
    assert!(cancelled
        .execution
        .current_operation
        .as_deref()
        .is_some_and(|said| said.contains(&new.id)));

    let named = format!("replaced by \"Do it another way\" ({})", new.id);
    for by in [
        StartedBy::Coordinator,
        StartedBy::Page {
            retry_of: Some(&failed.id),
        },
        StartedBy::Recovery(&failed.id),
    ] {
        let refused = store
            .reserve_attempt_for("chat:master", &host_launch(&store, &old.id), by)
            .unwrap_err();
        assert!(refused.contains(&named), "{by:?}: {refused}");
    }
    // The host's own pass finds nothing to recover.
    let workspaces =
        crate::workspaces::WorkspaceState::with_projects(vec![serde_json::from_value(json!({
            "id": "workspace", "name": "Project", "primary_path": "/tmp", "paths": [],
        }))
        .unwrap()]);
    let recover = || {
        store
            .recover_due_workers(Arc::new(ChatManager::default()), &workspaces, now_ms())
            .unwrap()
    };
    recover();
    assert_eq!(attempts_of(&store, &old.id).len(), 1);

    // A ledger from before this rule, with the retry still on it: the
    // recovery is refused at the start, dropped, and told once, by name.
    store
        .mutate(|data| {
            data.attempts
                .get_mut(&failed.id)
                .unwrap()
                .execution
                .next_retry_at = Some(now_ms() - 1);
            Ok(())
        })
        .unwrap();
    recover();
    assert_eq!(attempts_of(&store, &old.id).len(), 1);
    assert!(attempts_of(&store, &old.id)[0]
        .execution
        .next_retry_at
        .is_none());
    let told: Vec<String> = store
        .snapshot(Some(&run.id))
        .unwrap()
        .notifications
        .into_iter()
        .filter(|n| n.source == format!("recovery-failed:{}", failed.id))
        .map(|n| n.body)
        .collect();
    assert_eq!(told.len(), 1);
    assert!(told[0].contains(&named), "{}", told[0]);
}

/// The person stops one task's worker and the run goes on. The task is then
/// theirs to start again: an agent's start and the host's dispatch are
/// refused, and their own Start, naming the stopped attempt, runs it.
#[test]
fn the_person_stops_one_task_and_only_they_start_it_again() {
    let store = OrchestrationStore::default();
    let (run, tasks) = ready_tasks(&store, 2);
    let stopped = start_task(&store, &tasks[0].id);
    let other = start_task(&store, &tasks[1].id);
    let gate = store
        .create_gate(
            &stopped.worker_chat_key,
            run.id.clone(),
            Some(tasks[0].id.clone()),
            "Which way?".into(),
            Vec::new(),
        )
        .unwrap();

    let (task, worker) = store
        .stop_task(&tasks[0].id, Some("  Not these instructions  ".into()))
        .unwrap();
    assert_eq!(worker, stopped.worker_chat_key);
    assert_eq!(task.status, TaskStatus::Failed);
    assert_eq!(
        task.result.as_deref(),
        Some("Stopped by the person. Their reason: Not these instructions")
    );
    let record = task.stopped.clone().unwrap();
    assert_eq!(record.attempt_id, stopped.id);
    assert_eq!(record.reason.as_deref(), Some("Not these instructions"));
    let snapshot = store.snapshot(Some(&run.id)).unwrap();
    let attempt = |id: &str| snapshot.attempts.iter().find(|a| a.id == id).unwrap();
    assert_eq!(attempt(&stopped.id).status, AttemptStatus::Cancelled);
    assert_eq!(attempt(&other.id).status, AttemptStatus::Running);
    assert_eq!(snapshot.runs[0].status, RunStatus::Running);
    assert_eq!(
        snapshot
            .gates
            .iter()
            .find(|g| g.id == gate.id)
            .unwrap()
            .status,
        GateStatus::Cancelled
    );
    let told: Vec<&inbox::Notification> = snapshot
        .notifications
        .iter()
        .filter(|n| n.source == format!("task-stopped:{}", stopped.id))
        .collect();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].target_chat_key, "chat:master");
    assert!(told[0].body.contains("only the person starts it again"));

    // Nothing running on it: nothing to stop.
    let nothing = store.stop_task(&tasks[0].id, None).unwrap_err();
    assert!(nothing.contains("nothing to stop"), "{nothing}");
    assert!(store.stop_task("task_missing", None).is_err());

    assert!(!wave(&store, &run.id).contains(&tasks[0].id));
    for by in [StartedBy::Coordinator, StartedBy::Recovery(&stopped.id)] {
        let refused = store
            .reserve_attempt_for("chat:master", &launch_for(&tasks[0].id), by)
            .unwrap_err();
        assert!(
            refused.contains("The person stopped this task's worker"),
            "{by:?}: {refused}"
        );
    }
    let (_, task, again, _) = store
        .reserve_attempt_for(
            "chat:master",
            &launch_for(&tasks[0].id),
            StartedBy::Page {
                retry_of: Some(&stopped.id),
            },
        )
        .unwrap();
    assert_eq!(again.number, 2);
    assert!(task.stopped.is_none());
}

/// A coordinator cannot get round the person's Stop by replacing the task.
/// In a run with no plan card a replacement starts with nobody asked, and
/// it is the stopped work under another id: `supersedable` used to let it
/// through, because a stopped task did not fail and so the retry budget
/// said nothing of it (found with a probe during the fix round of the
/// review of 16e4188, decided by the lead on 2026-10-14).
///
/// Through the real `orchestration_task_create` command with `supersedes`:
/// refused in words that say whose move it is, and nothing is created or
/// changed. Once the person has started the task again themselves it is an
/// ordinary task: a failure of that attempt can be replaced like any other.
#[test]
fn a_task_the_person_stopped_is_not_replaced_by_its_coordinator() {
    let fixture = crate::test_dir::TestDir::new("stopped-replace");
    let wiring = crate::handover::Wiring::scratch();
    let team = wiring.team.clone();
    let _team = crate::team::use_test_path(team.clone());
    let agent = |value| crate::team::save(&team, serde_json::from_value(value).unwrap()).unwrap();
    let lead = agent(json!({
        "name": "Lead", "role": "Coordinates", "agent": "codex", "model": "gpt-5.6-terra",
    }));
    let dev = agent(json!({
        "name": "Dev", "role": "Builds", "agent": "codex", "model": "gpt-5.6-terra",
        "reportsTo": lead.id,
    }));
    crate::team::record_lead(&team, "chat:master", &lead, "workspace", false).unwrap();
    let store = Arc::new(OrchestrationStore::default());
    // No plan card: what a coordinator creates here starts without the
    // person.
    let run = run(&store);
    let work = task(&store, &run, Vec::new());
    let first = start_task(&store, &work.id);
    let (stopped, _) = store.stop_task(&work.id, None).unwrap();
    assert!(stopped.stopped.is_some());
    assert_eq!(stopped.status, TaskStatus::Failed);

    let svc = crate::dispatch::Services {
        workspaces: Arc::new(crate::workspaces::WorkspaceState::with_projects(vec![
            serde_json::from_value(json!({
                "id": "workspace", "name": "Project", "primary_path": fixture.0, "paths": [],
            }))
            .unwrap(),
        ])),
        chats: Arc::new(ChatManager::default()),
        watch: Arc::new(crate::file_watch::FileWatchState::default()),
        git_watch: Arc::new(crate::git_watch::GitWatchState::default()),
        orchestrations: store.clone(),
        ptys: Arc::new(crate::pty::PtyManager::default()),
        handovers: wiring,
        proposals: std::sync::Arc::new(crate::review_proposals::Proposals::at(
            crate::profile::profile_dir(),
        )),
    };
    let replace = |title: &str| {
        crate::dispatch::dispatch(
            &svc,
            "orchestration_task_create",
            json!({
                "actorChatKey": "chat:master", "runId": run.id, "supersedes": work.id,
                "title": title, "spec": "The same work again",
                "assignee": dev.id, "project": "workspace",
            }),
        )
    };
    let before = serde_json::to_value(store.snapshot(Some(&run.id)).unwrap()).unwrap();
    let refused = replace("Work again").unwrap_err();
    assert!(
        refused.contains("The person stopped this task's worker, so it is not replaced"),
        "{refused}"
    );
    assert!(refused.contains("Only they start it again"), "{refused}");
    assert!(store
        .check_supersede("chat:master", &run.id, &work.id)
        .is_err());
    assert_eq!(
        serde_json::to_value(store.snapshot(Some(&run.id)).unwrap()).unwrap(),
        before,
        "a refused replacement creates and changes nothing"
    );
    // Nor is the record of a replacement taken for a task made another way.
    let beside = task(&store, &run, Vec::new());
    let refused = store
        .supersede("chat:master", &work.id, &beside.id)
        .unwrap_err();
    assert!(refused.contains("it is not replaced"), "{refused}");
    assert!(task_now(&store, &work.id).superseded_by.is_none());

    // The person starts it again: their Start, and theirs alone.
    let (_, started, second, _) = store
        .reserve_attempt_for(
            "chat:master",
            &launch_for(&work.id),
            StartedBy::Page {
                retry_of: Some(&first.id),
            },
        )
        .unwrap();
    assert!(started.stopped.is_none());
    let second = store
        .activate_attempt(&second.id, "/tmp".into(), "test".into(), true)
        .unwrap();
    finish_attempt(&store, second, WorkerOutcome::Failed);
    // That failure is its coordinator's to fix, like any other.
    let made = replace("Work, corrected").unwrap();
    let replacement: Task = serde_json::from_value(made).unwrap();
    assert_eq!(
        task_now(&store, &work.id).superseded_by.as_deref(),
        Some(replacement.id.as_str())
    );
}

/// With no plan to approve, the host approves a task as it is made, at every
/// access level and with or without MCP servers, and the host's own start
/// runs it as recorded with nobody pressing anything. Lost, a task created
/// at Full would wait for a person who is never asked, or start as
/// something nobody fixed.
#[test]
fn a_new_task_is_approved_by_the_host_and_starts_as_recorded() {
    let store = OrchestrationStore::default();
    for access in [Access::Read, Access::Auto, Access::Full] {
        for servers in [Vec::new(), vec!["sume".to_string()]] {
            // A run each: one start apiece, well under its limit.
            let run = run(&store);
            let made = store
                .create_task_with_effort(
                    "chat:master",
                    run.id.clone(),
                    format!("Work at {access:?}"),
                    "Do the work".into(),
                    Vec::new(),
                    None,
                    Some(settings(access)),
                    None,
                    None,
                    None,
                    None,
                    TaskKind::Work,
                    false,
                    servers.clone(),
                )
                .unwrap();
            let approved = made.approved.clone().expect("approved when created");
            assert_eq!(approved.by, approval::FixedBy::Host);
            assert_eq!(approved.worker_servers, servers);
            let worker = approved
                .worker
                .clone()
                .expect("the worker it was made with");
            assert_eq!(worker.access, access);
            assert_eq!(worker.model.as_deref(), Some("gpt-5.6-terra"));

            let (_, started, attempt, _) = store
                .reserve_attempt_for(
                    "chat:master",
                    &host_launch(&store, &made.id),
                    StartedBy::Coordinator,
                )
                .unwrap_or_else(|error| panic!("{access:?} {servers:?}: {error}"));
            assert_eq!(attempt.agent, ChatAgent::Codex);
            assert_eq!(attempt.access, access);
            assert_eq!(attempt.model.as_deref(), Some("gpt-5.6-terra"));
            assert_eq!(attempt.worker_servers, servers);
            assert_eq!(started.approved, made.approved, "a start moves nothing");
        }
    }
}

/// The host's re-approval on a handoff fixes only the new route: a task the
/// person stopped is still not handed on by its coordinator, and a task with
/// retries spent keeps its count, so the handoff is no way around the
/// person.
#[test]
fn a_host_re_approval_on_reassign_keeps_the_stop_and_the_retry_count() {
    let store = OrchestrationStore::default();
    let run = run(&store);
    let route = || (Some(settings(Access::Auto)), Some(dev()), None);
    // Other work keeps the run going: a run whose only task failed is
    // called failed, and nothing in it changes hands.
    task(&store, &run, Vec::new());

    // Stopped by the person: refused, and still stopped.
    let stopped = task(&store, &run, Vec::new());
    start_task(&store, &stopped.id);
    store.stop_task(&stopped.id, None).unwrap();
    let before = task_now(&store, &stopped.id);
    let refused = store
        .reassign_task("chat:master", &stopped.id, route(), "Dev takes it".into())
        .unwrap_err();
    assert_eq!(refused, STOPPED_NOT_REASSIGNED);
    let after = task_now(&store, &stopped.id);
    assert!(after.stopped.is_some());
    assert_eq!(after.approved, before.approved);

    // Failed with a retry left: handed on, re-approved, count kept.
    let failed = task(&store, &run, Vec::new());
    let attempt = start_task(&store, &failed.id);
    finish_attempt(&store, attempt, WorkerOutcome::Failed);
    store
        .mutate(|data| {
            data.tasks.get_mut(&failed.id).unwrap().retries_used = 1;
            Ok(())
        })
        .unwrap();
    let moved = store
        .reassign_task("chat:master", &failed.id, route(), "Dev takes it".into())
        .unwrap();
    let approved = moved.approved.clone().expect("re-approved");
    assert_eq!(approved.by, approval::FixedBy::Host);
    assert_eq!(
        approved.assignee.as_ref().map(|a| a.id.as_str()),
        Some("agent_dev")
    );
    assert_eq!(moved.retries_used, 1);
    assert!(moved.stopped.is_none());
    // The handoff forgave nothing: the next start is the second retry.
    let (_, _, next, _) = store
        .reserve_attempt("chat:master", &host_launch(&store, &failed.id))
        .unwrap();
    assert_eq!(next.retry.and_then(|r| r.number), Some(2));
    assert_eq!(task_now(&store, &failed.id).retries_used, 2);

    // Failed with its retries spent: the coordinator is refused; the
    // person's handoff is re-approved and still carries the spent count.
    let spent = task(&store, &run, Vec::new());
    let attempt = start_task(&store, &spent.id);
    finish_attempt(&store, attempt, WorkerOutcome::Failed);
    store
        .mutate(|data| {
            data.tasks.get_mut(&spent.id).unwrap().retries_used = retry::RETRY_LIMIT;
            Ok(())
        })
        .unwrap();
    let before = task_now(&store, &spent.id);
    let refused = store
        .reassign_task("chat:master", &spent.id, route(), "Dev takes it".into())
        .unwrap_err();
    assert_eq!(refused, retry::RETRIES_USED);
    assert_eq!(task_now(&store, &spent.id).approved, before.approved);
    let bo = || {
        Some(TaskAssignee {
            id: "agent_bo".into(),
            name: "Bo".into(),
        })
    };
    let by_person = store
        .reassign_task_with_effort(
            "chat:master",
            &spent.id,
            (Some(settings(Access::Full)), bo(), None),
            "The person hands it on".into(),
            None,
            ReassignedBy::Person,
        )
        .unwrap();
    let approved = by_person.approved.clone().expect("re-approved");
    assert_eq!(approved.by, approval::FixedBy::Host);
    assert_eq!(approved.worker.map(|w| w.access), Some(Access::Full));
    assert_eq!(
        approved.assignee.map(|a| a.id),
        Some("agent_bo".to_string())
    );
    assert_eq!(by_person.retries_used, retry::RETRY_LIMIT);
    // The person's handoff did not give the budget back: an agent's start
    // of it is still refused until the person starts it themselves.
    assert_eq!(
        store
            .reserve_attempt("chat:master", &host_launch(&store, &spent.id))
            .unwrap_err(),
        retry::RETRIES_USED
    );
}

/// A ledger saved while a plan waited for the person loads with that plan's
/// tasks approved by the host, once, and with nothing else moved: a stopped
/// task stays stopped and unapproved, a finished run is left as it was, and
/// the retired plan and auto-plan records are dropped. Lost, an upgraded
/// server would hold those workers forever, start what the person stopped,
/// or re-approve on every restart.
#[test]
fn an_old_ledger_with_a_pending_plan_is_host_approved_once_at_load() {
    let disk = crate::test_dir::TestDir::new("legacy-pending-plan-ledger");
    let path = disk.join("orchestrations.json");
    let store = OrchestrationStore::load(path.clone());
    let live = run(&store);
    let waiting = task(&store, &live, Vec::new());
    let stopped = task(&store, &live, Vec::new());
    start_task(&store, &stopped.id);
    store.stop_task(&stopped.id, None).unwrap();
    let ended = run(&store);
    let left = task(&store, &ended, Vec::new());

    let mut saved: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let plan = json!({
        "status": "pending", "requestedAt": 1, "revision": 3, "revisedAt": 1, "scope": "old",
    });
    saved["runs"][&live.id]["planApproval"] = plan.clone();
    saved["runs"][&ended.id]["planApproval"] = plan;
    saved["runs"][&ended.id]["status"] = json!("stopped");
    saved["auto_plan_chats"] = json!({ "chat:master": { "enabled_at": 1 } });
    for id in [&waiting.id, &stopped.id, &left.id] {
        let task = saved["tasks"][id].as_object_mut().unwrap();
        task.remove("approved");
        task.remove("approvedAt");
    }
    fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
    drop(store);

    let first = OrchestrationStore::load(path.clone());
    let approved = task_now(&first, &waiting.id)
        .approved
        .expect("host approved");
    assert_eq!(approved.by, approval::FixedBy::Host);
    let still = task_now(&first, &stopped.id);
    assert!(still.stopped.is_some());
    assert_eq!(still.status, TaskStatus::Failed);
    assert!(still.approved.is_none());
    assert!(task_now(&first, &left.id).approved.is_none());
    let on_disk: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(on_disk["runs"][&live.id].get("planApproval").is_none());
    assert!(on_disk.get("auto_plan_chats").is_none());
    let once = serde_json::to_value(first.snapshot(None).unwrap()).unwrap();
    drop(first);

    let second = OrchestrationStore::load(path);
    assert_eq!(
        task_now(&second, &waiting.id).approved.map(|a| a.at),
        Some(approved.at),
        "a second load approves nothing again"
    );
    assert_eq!(
        serde_json::to_value(second.snapshot(None).unwrap()).unwrap(),
        once
    );
}

/// A ledger from the days a plan was decided: the tasks the person approved
/// then have no approval of their own. Loading it gives each the shape of
/// the worker in effect, so a Manual task still refuses a Full start; a
/// stopped task stays stopped and a spent retry count stays spent; and a
/// second load changes nothing. Lost, an upgrade would read every old task
/// as unapproved, or approve it wider than the person did (review of
/// e671818a; the deleted `loading_a_legacy_decided_plan_persists_approval_
/// markers_and_approves_only_new_work` guarded the same load).
#[test]
fn loading_a_legacy_decided_plan_keeps_each_tasks_approval_stop_and_count() {
    let disk = crate::test_dir::TestDir::new("legacy-decided-plan-ledger");
    let path = disk.join("orchestrations.json");
    let store = OrchestrationStore::load(path.clone());
    let live = run(&store);
    let manual = store
        .create_task_for(
            "chat:master",
            live.id.clone(),
            "Legacy task".into(),
            "Inspect only".into(),
            Vec::new(),
            None,
            Some(settings(Access::Manual)),
            Some(dev()),
            None,
        )
        .unwrap();
    let stopped = task(&store, &live, Vec::new());
    start_task(&store, &stopped.id);
    store.stop_task(&stopped.id, None).unwrap();
    let spent = task(&store, &live, Vec::new());
    let attempt = start_task(&store, &spent.id);
    finish_attempt(&store, attempt, WorkerOutcome::Failed);
    store
        .mutate(|data| {
            data.tasks.get_mut(&spent.id).unwrap().retries_used = retry::RETRY_LIMIT;
            Ok(())
        })
        .unwrap();

    let ids = [&manual.id, &stopped.id, &spent.id];
    let mut saved: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    saved["runs"][&live.id]["planApproval"] = json!({
        "status": "approved", "requestedAt": 1, "decidedAt": 5000,
        "revision": 0, "revisedAt": 1, "scope": "legacy",
    });
    for id in ids {
        let task = saved["tasks"][id].as_object_mut().unwrap();
        task.remove("approved");
        task.remove("approvedAt");
    }
    fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
    drop(store);

    let first = OrchestrationStore::load(path.clone());
    for id in ids {
        let task = task_now(&first, id);
        assert_eq!(task.approved_at, Some(5000), "{id} keeps the decided time");
        let approved = task.approved.expect("its shape is taken from the worker");
        assert_eq!(approved.by, approval::FixedBy::Ledger);
    }
    assert!(task_now(&first, &stopped.id).stopped.is_some());
    assert_eq!(
        task_now(&first, &spent.id).retries_used,
        retry::RETRY_LIMIT,
        "a load does not give the budget back"
    );
    assert_eq!(
        task_now(&first, &manual.id)
            .approved
            .unwrap()
            .worker
            .map(|w| w.access),
        Some(Access::Manual)
    );
    let refused = first
        .reserve_attempt(
            "chat:master",
            &WorkerLaunch {
                access: Access::Full,
                ..host_launch(&first, &manual.id)
            },
        )
        .unwrap_err();
    assert!(refused.contains("instead of"), "{refused}");
    let on_disk: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(on_disk["runs"][&live.id].get("planApproval").is_none());
    let once = serde_json::to_value(first.snapshot(None).unwrap()).unwrap();
    drop(first);

    let second = OrchestrationStore::load(path);
    assert_eq!(
        serde_json::to_value(second.snapshot(None).unwrap()).unwrap(),
        once,
        "a second load changes nothing"
    );
}

/// A plan that went back to the person after new tasks were added still kept
/// the consent it was given before (`consent`, revision 1; `planApproval`
/// pending, revision 2, a newer `requestedAt`). The tasks made before that
/// consent were approved by it, a failed one too: loading gives it the shape
/// it had, so a coordinator's start cannot widen it, and its stop and spent
/// count stay. A task added after is approved by the host as a pending plan's
/// always was. A second load changes nothing. The review of 28bc802c found
/// the failed task loaded unapproved, and a Manual to Full start accepted.
#[test]
fn loading_a_pending_legacy_plan_keeps_the_consent_it_retained() {
    let disk = crate::test_dir::TestDir::new("legacy-pending-consent-ledger");
    let path = disk.join("orchestrations.json");
    let store = OrchestrationStore::load(path.clone());
    let live = run(&store);
    task(&store, &live, Vec::new());
    let failed = store
        .create_task_for(
            "chat:master",
            live.id.clone(),
            "Prior approved work".into(),
            "Inspect only".into(),
            Vec::new(),
            None,
            Some(settings(Access::Manual)),
            Some(dev()),
            None,
        )
        .unwrap();
    let first = start_as_planned(&store, &failed.id);
    finish_attempt(&store, first, WorkerOutcome::Failed);
    store
        .mutate(|data| {
            data.tasks.get_mut(&failed.id).unwrap().retries_used = 1;
            Ok(())
        })
        .unwrap();
    let added = task(&store, &live, Vec::new());

    let at = 10_000;
    let mut saved: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    saved["runs"][&live.id]["planApproval"] = json!({
        "status": "pending", "requestedAt": at + 500, "revision": 2,
        "revisedAt": at + 500, "scope": "amended",
        "consent": { "via": "button", "revision": 1, "at": at },
    });
    for (id, created) in [(&failed.id, at - 1000), (&added.id, at + 1000)] {
        let task = saved["tasks"][id].as_object_mut().unwrap();
        task.remove("approved");
        task.remove("approvedAt");
        task.insert("createdAt".into(), json!(created));
    }
    fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
    drop(store);

    let loaded = OrchestrationStore::load(path.clone());
    let old = task_now(&loaded, &failed.id);
    assert_eq!(old.approved_at, Some(at), "it keeps the consent's time");
    assert_eq!(old.approved.unwrap().by, approval::FixedBy::Ledger);
    assert_eq!(old.retries_used, 1, "a load does not give the budget back");
    let widened = loaded.reserve_attempt(
        "chat:master",
        &WorkerLaunch {
            access: Access::Full,
            ..host_launch(&loaded, &failed.id)
        },
    );
    let refused = widened.unwrap_err();
    assert!(refused.contains("instead of"), "{refused}");
    let new = task_now(&loaded, &added.id);
    assert_eq!(new.approved.unwrap().by, approval::FixedBy::Host);
    assert_ne!(new.approved_at, Some(at), "work added since is the host's");
    let once = serde_json::to_value(loaded.snapshot(None).unwrap()).unwrap();
    drop(loaded);

    let second = OrchestrationStore::load(path);
    assert_eq!(
        serde_json::to_value(second.snapshot(None).unwrap()).unwrap(),
        once,
        "a second load changes nothing"
    );
}

/// A failure stays owed until a start pays for it. A reassign or an amend
/// moves a failed task back to ready, and the review of e671818a found the
/// failure forgotten then: every start after one went uncharged, so a task
/// could run for ever. Each start after a change takes the next retry, and
/// the one past the limit is refused. `change` is the door under test.
fn changes_never_forgive_a_failure(change: impl Fn(&OrchestrationStore, &str, u32)) {
    let store = OrchestrationStore::default();
    let run = run(&store);
    // Other work keeps the run going, so the failed task is not the run.
    task(&store, &run, Vec::new());
    let target = task(&store, &run, Vec::new());
    let first = start_as_planned(&store, &target.id);
    assert_eq!(first.retry, None, "a first start retries nothing");
    finish_attempt(&store, first, WorkerOutcome::Failed);

    for n in 1..=retry::RETRY_LIMIT {
        change(&store, &target.id, n);
        let (_, _, next, _) = store
            .reserve_attempt("chat:master", &host_launch(&store, &target.id))
            .unwrap();
        let paid = next.retry.clone().expect("a start after a failure pays");
        assert_eq!(paid.number, Some(n), "retry {n} is charged");
        assert_eq!(task_now(&store, &target.id).retries_used, n);
        let next = store
            .activate_attempt(&next.id, "/tmp".into(), "test".into(), true)
            .unwrap();
        finish_attempt(&store, next, WorkerOutcome::Failed);
    }

    change(&store, &target.id, retry::RETRY_LIMIT + 1);
    let refused = store
        .reserve_attempt("chat:master", &host_launch(&store, &target.id))
        .unwrap_err();
    assert_eq!(refused, retry::RETRIES_USED);
    assert_eq!(
        task_now(&store, &target.id).retries_used,
        retry::RETRY_LIMIT
    );
    assert_eq!(
        attempts_of(&store, &target.id).len() as u32,
        1 + retry::RETRY_LIMIT
    );
}

#[test]
fn an_amendment_after_a_failure_still_charges_the_next_start() {
    changes_never_forgive_a_failure(|store, id, n| {
        // Past the limit the amendment may itself be refused; the start
        // is the fence either way.
        let _ = store.revise_task_with_servers(
            "chat:master",
            id,
            TaskRevision::default(),
            Some(vec![format!("server-{n}")]),
        );
    });
}

#[test]
fn a_reassignment_after_a_failure_still_charges_the_next_start() {
    changes_never_forgive_a_failure(|store, id, n| {
        let _ = store.reassign_task(
            "chat:master",
            id,
            (
                Some(settings(Access::Auto)),
                Some(TaskAssignee {
                    id: format!("dev-{n}"),
                    name: format!("Dev {n}"),
                }),
                None,
            ),
            "Take over the failed task".into(),
        );
    });
}

/// A blocked attempt is owed the same way.
#[test]
fn a_reassignment_after_a_blocked_attempt_still_charges_the_next_start() {
    let store = OrchestrationStore::default();
    let run = run(&store);
    task(&store, &run, Vec::new());
    let target = task(&store, &run, Vec::new());
    let first = start_as_planned(&store, &target.id);
    finish_attempt(&store, first, WorkerOutcome::Blocked);
    store
        .reassign_task(
            "chat:master",
            &target.id,
            (Some(settings(Access::Auto)), Some(dev()), None),
            "Dev takes it".into(),
        )
        .unwrap();
    let (_, _, next, _) = store
        .reserve_attempt("chat:master", &host_launch(&store, &target.id))
        .unwrap();
    assert_eq!(next.retry.and_then(|r| r.number), Some(1));
    assert_eq!(task_now(&store, &target.id).retries_used, 1);
}

fn replacing(
    store: &OrchestrationStore,
    run: &Run,
    title: &str,
    old: &str,
) -> Result<Task, String> {
    store.create_task_replacing(
        "chat:master",
        run.id.clone(),
        title.into(),
        "Replace it".into(),
        Vec::new(),
        None,
        None,
        None,
        None,
        None,
        None,
        TaskKind::default(),
        false,
        Vec::new(),
        Some(old.to_string()),
    )
}

/// The replacement of a failed task carries the old task's count, so the
/// limit holds across the replacement: its own failure is charged on the
/// next start, and the one past the limit is refused.
#[test]
fn a_replacement_carries_the_count_and_its_own_failure_is_charged() {
    let store = OrchestrationStore::default();
    let run = run(&store);
    task(&store, &run, Vec::new());
    let old = task(&store, &run, Vec::new());
    for _ in 0..2 {
        let attempt = start_as_planned(&store, &old.id);
        finish_attempt(&store, attempt, WorkerOutcome::Failed);
    }
    assert_eq!(task_now(&store, &old.id).retries_used, 1);
    let new = replacing(&store, &run, "Another way", &old.id).unwrap();
    assert_eq!(
        task_now(&store, &old.id).superseded_by.as_deref(),
        Some(new.id.as_str())
    );
    assert_eq!(new.retries_used, 2, "the replaced failure is charged to it");
    let first = start_as_planned(&store, &new.id);
    assert_eq!(first.retry, None, "its first start retries nothing");
    finish_attempt(&store, first, WorkerOutcome::Failed);
    let refused = store
        .reserve_attempt("chat:master", &host_launch(&store, &new.id))
        .unwrap_err();
    assert_eq!(refused, retry::RETRIES_USED);
}

/// Two overlapping replacements of one task: the loser is refused inside the
/// one mutation that would have made it, so no task is created for it and
/// nothing startable and uncharged is left behind (review probe on
/// e671818a). A replacement of a task the person stopped is never made
/// either.
#[test]
fn a_losing_replacement_is_never_created_or_startable() {
    let store = OrchestrationStore::default();
    let run = run(&store);
    task(&store, &run, Vec::new());
    let old = task(&store, &run, Vec::new());
    let first = start_as_planned(&store, &old.id);
    finish_attempt(&store, first, WorkerOutcome::Failed);
    let winner = replacing(&store, &run, "First", &old.id).unwrap();
    let before = store.snapshot(None).unwrap().tasks.len();
    let refused = replacing(&store, &run, "Second", &old.id).unwrap_err();
    assert!(refused.contains("already replaced"), "{refused}");
    let after = store.snapshot(None).unwrap();
    assert_eq!(after.tasks.len(), before, "the loser made no task");
    assert!(!after.tasks.iter().any(|t| t.title == "Second"));
    assert_eq!(
        task_now(&store, &old.id).superseded_by.as_deref(),
        Some(winner.id.as_str())
    );

    let stopped = task(&store, &run, Vec::new());
    start_task(&store, &stopped.id);
    store.stop_task(&stopped.id, None).unwrap();
    let count = store.snapshot(None).unwrap().tasks.len();
    assert!(replacing(&store, &run, "Third", &stopped.id).is_err());
    assert_eq!(store.snapshot(None).unwrap().tasks.len(), count);
}

/// The person's own Start from the page may change what runs: the new
/// settings are approved by the host in the same step as the reservation,
/// and the person's start gives the budget back as it always did. A
/// coordinator's or the host's start with other settings is still refused.
#[test]
fn the_persons_page_retry_may_change_settings_and_nobody_elses_may() {
    let store = OrchestrationStore::default();
    let run = run(&store);
    task(&store, &run, Vec::new());
    let target = task(&store, &run, Vec::new());
    let first = start_as_planned(&store, &target.id);
    let old_id = first.id.clone();
    finish_attempt(&store, first, WorkerOutcome::Failed);
    let widened = WorkerLaunch {
        access: Access::Full,
        ..launch_for(&target.id)
    };
    let access_of = |store: &OrchestrationStore| {
        task_now(store, &target.id)
            .approved
            .and_then(|a| a.worker)
            .map(|w| w.access)
    };
    let was = access_of(&store);

    for by in [StartedBy::Coordinator, StartedBy::Recovery(&old_id)] {
        let refused = store
            .reserve_attempt_for("chat:master", &widened, by)
            .unwrap_err();
        assert!(refused.contains("instead of"), "{by:?}: {refused}");
    }
    assert_eq!(access_of(&store), was);

    // A page start that retries nothing is not the person changing the
    // task either. (The handoff fence for a retry from before a handoff
    // is `a_start_from_before_a_handoff_cannot_run_or_record_the_replaced_
    // settings`, which still passes.)
    assert!(store
        .reserve_attempt_for("chat:master", &widened, StartedBy::Page { retry_of: None },)
        .is_err());
    assert_eq!(access_of(&store), was);

    store
        .mutate(|data| {
            data.tasks.get_mut(&target.id).unwrap().retries_used = retry::RETRY_LIMIT;
            Ok(())
        })
        .unwrap();
    let (_, _, taken, _) = store
        .reserve_attempt_for(
            "chat:master",
            &widened,
            StartedBy::Page {
                retry_of: Some(&old_id),
            },
        )
        .unwrap();
    assert_eq!(access_of(&store), Some(Access::Full));
    assert_eq!(taken.retry.map(|r| r.by), Some(retry::RetryBy::Person));
}
