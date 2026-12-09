use super::super::tests::{launch_for, run};
use super::super::{
    agent_view, Access, Attempt, OrchestrationStore, Run, Task, TaskAssignee, TaskStatus,
};
use super::super::{WorkerLaunch, WorkerReport};
use super::*;

fn card(lines: &[&str]) -> TaskCard {
    TaskCard {
        problem: "Rows hide where a chat goes".into(),
        goal: "Show it".into(),
        acceptance: lines.iter().map(|line| line.to_string()).collect(),
    }
}

fn said(id: &str, passes: bool, evidence: &str) -> CriterionResult {
    CriterionResult {
        id: id.into(),
        passes,
        evidence: evidence.into(),
    }
}

fn met(id: &str) -> CriterionResult {
    said(id, true, "cargo test passed")
}

fn unmet(id: &str) -> CriterionResult {
    said(id, false, "the badge is missing")
}

/// A two-line card judged as a completed work report.
fn completed(reported: Vec<CriterionResult>) -> Result<Vec<CriterionResult>, String> {
    judge(
        Some(&card(&["Badges show", "Tests pass"])),
        TaskKind::Work,
        WorkerOutcome::Completed,
        None,
        false,
        reported,
    )
}

#[test]
fn a_task_without_acceptance_lines_takes_no_criteria_and_refuses_nothing() {
    let bare = card(&[]);
    for task_card in [None, Some(&bare)] {
        for reported in [Vec::new(), vec![unmet("A1"), said("zz", false, "")]] {
            let kept = judge(
                task_card,
                TaskKind::Work,
                WorkerOutcome::Completed,
                None,
                false,
                reported,
            );
            assert_eq!(kept, Ok(Vec::new()));
        }
    }
}

#[test]
fn a_completed_report_answers_every_line_exactly_once() {
    // Kept in the card's order, however they were sent.
    assert_eq!(
        completed(vec![met("A2"), met("A1")]),
        Ok(vec![met("A1"), met("A2")])
    );
    let refused = |reported| completed(reported).unwrap_err();
    assert!(refused(Vec::new()).contains("missing: A1, A2"));
    assert!(refused(vec![met("A1")]).contains("missing: A2."));
    let extra = refused(vec![met("A1"), met("A2"), met("A3")]);
    assert!(extra.contains("unknown id: \"A3\"."), "{extra}");
    // An id is exactly `A<n>`.
    for wrong in ["a1", "A0", "A01", " A1", "1"] {
        let told = refused(vec![met(wrong), met("A2")]);
        assert!(told.contains(&format!("unknown id: {wrong:?}")), "{told}");
    }
    assert!(refused(vec![met("A1"), met("A2"), met("A1")]).contains("given more than once: A1."));
    assert!(refused(vec![said("A1", true, "  "), met("A2")]).contains("empty evidence: A1."));
    // Every fault is named at once, so one resend can fix them all.
    let all = refused(vec![said("A1", true, ""), met("A1"), met("B9")]);
    for part in [
        "missing: A2",
        "unknown id: \"B9\"",
        "given more than once: A1",
        "empty evidence: A1",
    ] {
        assert!(all.contains(part), "{part} in {all}");
    }
}

#[test]
fn evidence_is_one_line_of_at_most_500_characters() {
    let one = |evidence: &str| completed(vec![said("A1", true, evidence), met("A2")]);
    // Characters, not bytes, and counted after the trim.
    let most = "é".repeat(500);
    let kept = one(&format!("  {most}\n")).unwrap();
    assert_eq!(kept[0].evidence, most);
    assert!(one(&"é".repeat(501))
        .unwrap_err()
        .contains("evidence over 500 characters: A1."));
    for broken in ["passed\nand more", "passed\rand more"] {
        assert!(one(broken)
            .unwrap_err()
            .contains("evidence on more than one line: A1."));
    }
}

#[test]
fn completed_work_needs_every_criterion_to_pass() {
    let told = completed(vec![met("A1"), unmet("A2")]).unwrap_err();
    assert!(told.contains("not passing: A2."), "{told}");
    assert!(
        told.contains("report failed or blocked, or fix it first"),
        "{told}"
    );
}

#[test]
fn a_verdict_pass_needs_every_criterion_and_a_verdict_fail_takes_any() {
    let task_card = card(&["Badges show", "Tests pass"]);
    for kind in [TaskKind::Check, TaskKind::Review, TaskKind::Acceptance] {
        let with = |verdict, reported| {
            judge(
                Some(&task_card),
                kind,
                WorkerOutcome::Completed,
                Some(verdict),
                false,
                reported,
            )
        };
        assert!(with(Verdict::Pass, vec![met("A1"), unmet("A2")])
            .unwrap_err()
            .contains("Verdict pass needs every acceptance criterion"));
        assert!(with(Verdict::Pass, vec![met("A1"), met("A2")]).is_ok());
        assert!(with(Verdict::Fail, vec![unmet("A1"), unmet("A2")]).is_ok());
        // A fail may find every line met and fail the task for another reason.
        assert!(with(Verdict::Fail, vec![met("A1"), met("A2")]).is_ok());
        // Fail or not, a completed report still answers every line.
        assert!(with(Verdict::Fail, vec![unmet("A1")])
            .unwrap_err()
            .contains("missing: A2"));
    }
}

#[test]
fn a_failed_or_blocked_report_may_answer_some_lines_but_is_still_checked() {
    let task_card = card(&["Badges show", "Tests pass"]);
    for outcome in [WorkerOutcome::Failed, WorkerOutcome::Blocked] {
        let with = |reported| {
            judge(
                Some(&task_card),
                TaskKind::Work,
                outcome,
                None,
                false,
                reported,
            )
        };
        assert_eq!(with(Vec::new()), Ok(Vec::new()));
        assert_eq!(with(vec![unmet("A2")]), Ok(vec![unmet("A2")]));
        assert!(with(vec![unmet("A3")]).unwrap_err().contains("unknown id"));
        assert!(with(vec![unmet("A1"), met("A1")])
            .unwrap_err()
            .contains("given more than once"));
        assert!(with(vec![said("A1", false, " ")])
            .unwrap_err()
            .contains("empty evidence"));
    }
}

fn carded(store: &OrchestrationStore, run: &Run, kind: TaskKind) -> Task {
    store
        .create_task_full(
            "chat:master",
            run.id.clone(),
            "Badge the rows".into(),
            "Badge each row".into(),
            Vec::new(),
            None,
            None,
            None,
            None,
            Some(card(&["Badges show", "Tests pass"])),
            None,
            kind,
        )
        .unwrap()
}

fn running(store: &OrchestrationStore, task: &Task, access: Access) -> Attempt {
    let (_, _, attempt, _) = store
        .reserve_attempt(
            "chat:master",
            &WorkerLaunch {
                access,
                ..launch_for(&task.id)
            },
        )
        .unwrap();
    store
        .activate_attempt(&attempt.id, "/tmp".into(), "test".into(), true)
        .unwrap()
}

fn stored(store: &OrchestrationStore, run: &Run, attempt: &Attempt) -> Attempt {
    store
        .snapshot(Some(&run.id))
        .unwrap()
        .attempts
        .into_iter()
        .find(|a| a.id == attempt.id)
        .unwrap()
}

#[test]
fn a_refused_report_settles_nothing_and_the_corrected_one_is_kept_on_the_attempt() {
    let root = crate::test_dir::TestDir::new("criteria");
    let file = root.join("orchestrations.json");
    let store = OrchestrationStore::load(file.clone());
    let run = run(&store);
    let task = carded(&store, &run, TaskKind::Work);
    let attempt = running(&store, &task, Access::Auto);
    let send = |criteria| {
        store.report_worker(
            &attempt.worker_chat_key,
            WorkerReport {
                attempt_id: attempt.id.clone(),
                outcome: WorkerOutcome::Completed,
                summary: "Badged".into(),
                files_modified: Vec::new(),
                verdict: None,
                criteria,
            },
        )
    };

    assert!(send(Vec::new()).unwrap_err().contains("missing: A1, A2"));
    let held = stored(&store, &run, &attempt);
    assert_eq!(held.status, attempt.status);
    assert!(held.summary.is_none() && held.criteria.is_empty());

    let answered = vec![met("A1"), said("A2", true, "12 tests passed")];
    assert_eq!(
        send(answered.clone()).unwrap().status,
        TaskStatus::Completed
    );

    // It survives a reload, under the names the page reads.
    let reloaded = OrchestrationStore::load(file);
    let saved = stored(&reloaded, &run, &attempt);
    assert_eq!(saved.criteria, answered);
    let written = serde_json::to_value(&saved).unwrap();
    assert_eq!(
        written["criteria"][1],
        serde_json::json!({"id": "A2", "passes": true, "evidence": "12 tests passed"})
    );
    // Both agent reads carry it: the run's compact one and one task's.
    for task_id in [None, Some(task.id.as_str())] {
        let view = agent_view::agent_snapshot(
            reloaded.snapshot(None).unwrap(),
            &agent_view::AgentRead {
                actor: "chat:master",
                run_id: Some(&run.id),
                task_id,
                message_limit: 5,
            },
        )
        .unwrap();
        assert_eq!(view["attempts"][0]["criteria"], written["criteria"]);
    }
}

#[test]
fn the_coordinators_confirmation_answers_to_the_same_rules() {
    let store = OrchestrationStore::default();
    let run = run(&store);
    let task = carded(&store, &run, TaskKind::Review);
    let attempt = running(&store, &task, Access::Read);
    store
        .observe_worker_event(
            &attempt.worker_chat_key,
            &serde_json::json!({"type": "turn.completed"}),
        )
        .unwrap();
    store
        .propose_worker_report(&attempt.worker_chat_key, "Both lines hold. Verdict: pass.")
        .unwrap();
    let proposal = stored(&store, &run, &attempt).proposed_report.unwrap();
    let confirm = |criteria| {
        store.confirm_proposed_report(
            "chat:master",
            &attempt.id,
            &proposal.id,
            WorkerOutcome::Completed,
            Some(Verdict::Pass),
            criteria,
        )
    };

    assert!(confirm(Vec::new()).unwrap_err().contains("missing: A1, A2"));
    assert!(confirm(vec![met("A1"), unmet("A2")])
        .unwrap_err()
        .contains("Verdict pass needs"));
    let held = stored(&store, &run, &attempt);
    assert!(held.proposed_report.unwrap().confirmed_at.is_none());
    assert!(held.criteria.is_empty());

    assert_eq!(
        confirm(vec![met("A1"), met("A2")]).unwrap().status,
        TaskStatus::Completed
    );
    assert_eq!(
        stored(&store, &run, &attempt).criteria,
        vec![met("A1"), met("A2")]
    );
}

#[test]
fn a_split_task_owes_no_line_but_what_it_sends_is_still_checked() {
    let task_card = card(&["Badges show", "Tests pass"]);
    for (kind, verdict) in [
        (TaskKind::Work, None),
        (TaskKind::Review, Some(Verdict::Pass)),
    ] {
        let with = |reported| {
            judge(
                Some(&task_card),
                kind,
                WorkerOutcome::Completed,
                verdict,
                true,
                reported,
            )
        };
        assert_eq!(with(Vec::new()), Ok(Vec::new()));
        assert_eq!(with(vec![unmet("A2")]), Ok(vec![unmet("A2")]));
        assert!(with(vec![unmet("A3")]).unwrap_err().contains("unknown id"));
        assert!(with(vec![unmet("A1"), unmet("A1")])
            .unwrap_err()
            .contains("given more than once"));
        assert!(with(vec![said("A1", false, " ")])
            .unwrap_err()
            .contains("empty evidence"));
    }
}

fn agent(id: &str) -> TaskAssignee {
    TaskAssignee {
        id: id.into(),
        name: id.into(),
    }
}

/// A carded task held by the manager `agent_ada`.
fn managed(store: &OrchestrationStore, run: &Run) -> Task {
    store
        .create_task_full(
            "chat:master",
            run.id.clone(),
            "Badge every list".into(),
            "Badge them".into(),
            Vec::new(),
            None,
            None,
            Some(agent("agent_ada")),
            None,
            Some(card(&["Badges show", "Tests pass"])),
            None,
            TaskKind::Work,
        )
        .unwrap()
}

/// A task under `parent`: its manager's split when `actor` is that manager's
/// chat, an ordinary task of the plan when it is the coordinator.
fn part(store: &OrchestrationStore, run: &Run, actor: &str, parent: &Task) {
    store
        .create_task_for(
            actor,
            run.id.clone(),
            "Badge one list".into(),
            "Badge it".into(),
            Vec::new(),
            Some(parent.id.clone()),
            None,
            Some(agent("agent_cy")),
            None,
        )
        .unwrap();
}

fn done(
    store: &OrchestrationStore,
    attempt: &Attempt,
    outcome: WorkerOutcome,
    criteria: Vec<CriterionResult>,
) -> Result<Task, String> {
    store.report_worker(
        &attempt.worker_chat_key,
        WorkerReport {
            attempt_id: attempt.id.clone(),
            outcome,
            summary: "Split".into(),
            files_modified: Vec::new(),
            verdict: None,
            criteria,
        },
    )
}

#[test]
fn a_manager_that_split_its_task_completes_it_without_meeting_the_card() {
    for reported in [Vec::new(), vec![unmet("A2")]] {
        let store = OrchestrationStore::default();
        let run = run(&store);
        let task = managed(&store, &run);
        let manager = running(&store, &task, Access::Auto);
        part(&store, &run, &manager.worker_chat_key, &task);
        let settled = done(&store, &manager, WorkerOutcome::Completed, reported.clone()).unwrap();
        assert_eq!(settled.status, TaskStatus::Completed);
        assert_eq!(stored(&store, &run, &manager).criteria, reported);
    }
}

#[test]
fn only_the_holders_own_split_excuses_the_card() {
    let store = OrchestrationStore::default();
    let run = run(&store);
    let task = managed(&store, &run);
    let first = running(&store, &task, Access::Auto);
    // The coordinator's task under the same parent is not a split.
    part(&store, &run, "chat:master", &task);
    let refused = |attempt: &Attempt| {
        done(&store, attempt, WorkerOutcome::Completed, Vec::new()).unwrap_err()
    };
    assert!(refused(&first).contains("missing: A1, A2"));

    // Ada splits and stops, and Bo takes the task over: Ada's split does not
    // answer for Bo, who is doing the work.
    part(&store, &run, &first.worker_chat_key, &task);
    done(&store, &first, WorkerOutcome::Blocked, Vec::new()).unwrap();
    store
        .reassign_task(
            "chat:master",
            &task.id,
            (None, Some(agent("agent_bo")), None),
            "Bo takes it over.".into(),
        )
        .unwrap();
    let second = running(&store, &task, Access::Auto);
    assert!(refused(&second).contains("missing: A1, A2"));
}

#[test]
fn a_confirmation_knows_of_an_earlier_attempts_split() {
    let store = OrchestrationStore::default();
    let run = run(&store);
    let task = managed(&store, &run);
    let first = running(&store, &task, Access::Auto);
    part(&store, &run, &first.worker_chat_key, &task);
    done(&store, &first, WorkerOutcome::Blocked, Vec::new()).unwrap();
    // The same manager again, read-only this time: the host approves the
    // change to the worker before it starts.
    store
        .mutate(|data| {
            let defaults = data
                .runs
                .get(&data.tasks[&task.id].run_id)
                .and_then(|run| run.worker_defaults.clone());
            let task = data.tasks.get_mut(&task.id).unwrap();
            if let Some(worker) = task.worker.as_mut() {
                worker.access = Access::Read;
            }
            super::super::approval::host_approve(task, defaults.as_ref(), super::super::now_ms());
            Ok(())
        })
        .unwrap();
    let second = running(&store, &task, Access::Read);
    store
        .observe_worker_event(
            &second.worker_chat_key,
            &serde_json::json!({"type": "turn.completed"}),
        )
        .unwrap();
    store
        .propose_worker_report(&second.worker_chat_key, "The split stands.")
        .unwrap();
    let proposal = stored(&store, &run, &second).proposed_report.unwrap();
    let settled = store
        .confirm_proposed_report(
            "chat:master",
            &second.id,
            &proposal.id,
            WorkerOutcome::Completed,
            None,
            Vec::new(),
        )
        .unwrap();
    assert_eq!(settled.status, TaskStatus::Completed);
}
