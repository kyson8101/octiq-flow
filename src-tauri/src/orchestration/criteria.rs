//! What a report says of a task card's acceptance criteria. The card's lines
//! are binding: criterion `A<n>` is the nth line, and `judge` is the one place
//! a report's answers are accepted or refused (the rules are written in
//! `docs/agents/run-panel-and-progress.md`).

use serde::{Deserialize, Serialize};

use super::{TaskCard, TaskKind, Verdict, WorkerOutcome};

/// The longest a line of evidence may be, in characters.
const EVIDENCE_MAX: usize = 500;
/// How many ids that name no criterion a refusal lists.
const UNKNOWN_NAMED: usize = 10;

/// One criterion as the worker (or the coordinator confirming its words)
/// reported it. A reported fact, like the summary and the verdict.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CriterionResult {
    pub id: String,
    pub passes: bool,
    pub evidence: String,
}

pub(super) fn id(index: usize) -> String {
    format!("A{}", index + 1)
}

/// Judge a report's `criteria` against the task's card, before anything is
/// written. What it returns is what the attempt stores, in the card's order.
/// A task with no acceptance lines takes none and refuses nothing.
pub(super) fn judge(
    card: Option<&TaskCard>,
    kind: TaskKind,
    outcome: WorkerOutcome,
    verdict: Option<Verdict>,
    reported: Vec<CriterionResult>,
) -> Result<Vec<CriterionResult>, String> {
    let total = card.map_or(0, |card| card.acceptance.len());
    if total == 0 {
        return Ok(Vec::new());
    }
    let ids: Vec<String> = (0..total).map(id).collect();
    let mut answered: Vec<Option<CriterionResult>> = vec![None; total];
    let (mut unknown, mut repeated) = (Vec::new(), Vec::new());
    let (mut empty, mut long, mut broken) = (Vec::new(), Vec::new(), Vec::new());
    for entry in reported {
        let Some(index) = ids.iter().position(|id| *id == entry.id) else {
            let name: String = entry.id.chars().take(20).collect();
            unknown.push(format!("{name:?}"));
            continue;
        };
        let name = ids[index].as_str();
        let evidence = entry.evidence.trim().to_string();
        if evidence.is_empty() {
            empty.push(name);
        } else if evidence.contains(['\n', '\r']) {
            broken.push(name);
        } else if evidence.chars().count() > EVIDENCE_MAX {
            long.push(name);
        }
        if answered[index].is_some() {
            repeated.push(name);
        } else {
            answered[index] = Some(CriterionResult { evidence, ..entry });
        }
    }
    // Only a completed report owes an answer to every line.
    let missing: Vec<&str> = if outcome == WorkerOutcome::Completed {
        ids.iter()
            .zip(&answered)
            .filter(|(_, answer)| answer.is_none())
            .map(|(id, _)| id.as_str())
            .collect()
    } else {
        Vec::new()
    };
    unknown.truncate(UNKNOWN_NAMED);
    let mut problems = Vec::new();
    let mut say = |what: &str, which: &[&str]| {
        if !which.is_empty() {
            problems.push(format!("{what}: {}", which.join(", ")));
        }
    };
    say("missing", &missing);
    say(
        "unknown id",
        &unknown.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    say("given more than once", &repeated);
    say("empty evidence", &empty);
    say("evidence on more than one line", &broken);
    say("evidence over 500 characters", &long);
    if !problems.is_empty() {
        return Err(format!(
            "`criteria` does not fit this task's acceptance criteria ({}): {}. Nothing was settled: fix `criteria` and send it again. Each entry is {{id, passes, evidence}}, with evidence on one line of at most {EVIDENCE_MAX} characters.",
            ids.join(", "),
            problems.join("; ")
        ));
    }
    let answered: Vec<CriterionResult> = answered.into_iter().flatten().collect();
    let failing: Vec<&str> = answered
        .iter()
        .filter(|answer| !answer.passes)
        .map(|answer| answer.id.as_str())
        .collect();
    if outcome == WorkerOutcome::Completed && !failing.is_empty() {
        if !kind.requires_verdict() {
            return Err(format!(
                "Reported as not passing: {}. A completed work task needs every acceptance criterion to pass: report failed or blocked, or fix it first.",
                failing.join(", ")
            ));
        }
        if verdict == Some(Verdict::Pass) {
            return Err(format!(
                "Reported as not passing: {}. Verdict pass needs every acceptance criterion to pass: report verdict fail, report failed or blocked, or fix it first.",
                failing.join(", ")
            ));
        }
    }
    Ok(answered)
}

#[cfg(test)]
mod tests;
