//! The worktree folders of the proposed runs that are on disk and are NOT on
//! the card, each with a reason. The list is read from the ledger and the disk
//! after the proposal is made, so a filter that passes a record over cannot
//! also hide its folder. It removes nothing and the card's answer never does.

use super::disk::Folder;
use super::*;
use crate::git_ops::workflow::DeliveryEvidence;
use std::path::Path;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeptWorktree {
    pub run_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub title: String,
    pub path: String,
    pub reason: String,
}

/// Why the planner passed a record over, by its task (or, for a mission's
/// shared worktree, its run) and recorded folder. The first reason stands.
#[derive(Default)]
pub(super) struct Reasons(BTreeMap<(String, String), String>);

impl Reasons {
    pub(super) fn note(&mut self, owner: &str, path: &str, reason: impl Into<String>) {
        self.0
            .entry((owner.into(), path.into()))
            .or_insert_with(|| reason.into());
    }
}

/// Why a delivery does not let a worktree go.
pub(super) fn undelivered(evidence: Option<&DeliveryEvidence>, plan: &WorkspacePlan) -> String {
    let unmerged = format!("{} is not merged into {}.", plan.branch, plan.base_branch);
    match evidence {
        None => "No delivery has been recorded for it.".into(),
        Some(e) if e.dirty && !e.merged => format!("It has uncommitted changes, and {unmerged}"),
        Some(e) if e.dirty => "It has uncommitted changes.".into(),
        Some(_) => unmerged,
    }
}

/// Why ignored files keep a worktree off a batch card.
pub(super) fn ignored(count: Option<u64>) -> String {
    match count {
        Some(count) => format!(
            "It holds {count} ignored {} a batch removal would destroy.",
            if count == 1 { "file" } else { "files" }
        ),
        None => "Its ignored files could not be counted, so a batch does not take it.".into(),
    }
}

struct Record {
    run_id: String,
    task_id: Option<String>,
    title: String,
    plan: WorkspacePlan,
    state: WorkspaceState,
    abandoned: bool,
    task_status: TaskStatus,
    run_abandoned: bool,
    run_closed: bool,
    validation_paths: Vec<String>,
}

impl Record {
    fn owner(&self) -> &str {
        self.task_id.as_deref().unwrap_or(&self.run_id)
    }

    /// What the record itself says keeps it off a card.
    fn standing(&self) -> String {
        if !self.plan.managed {
            "OctiqFlow did not create this worktree, so no cleanup card removes it.".into()
        } else if self.plan.mode == WorkspaceMode::Agent {
            "Agent worktrees are retained for their registered agent.".into()
        } else if self.state == WorkspaceState::Cleaned {
            "The ledger records this workspace as cleaned, but the folder is still on disk.".into()
        } else if self.run_closed {
            "The run is closed, so this card does not take its workspaces.".into()
        } else if self.run_abandoned || self.abandoned {
            "It was abandoned; the batch card never includes Abandon.".into()
        } else if self.state != WorkspaceState::Retained {
            format!(
                "The workspace is {}, not retained (the task is {}); Cleanup does not take it.",
                word(&self.state),
                word(&self.task_status)
            )
        } else {
            "This workspace was not eligible for this card.".into()
        }
    }
}

fn word<T: std::fmt::Debug>(value: &T) -> String {
    format!("{value:?}").to_lowercase()
}

/// Why a checkout found in quarantine is kept.
fn in_quarantine(recorded: &str) -> String {
    format!("A removal moved this checkout aside from {recorded} and did not finish; it is in quarantine here. No cleanup card removes this folder.")
}

/// One spelling of a folder, so a symlinked parent does not list it twice.
/// Case is left as it is: dropping an entry is the unsafe side.
fn spelled(path: &str) -> String {
    crate::paths::canonical_target(Path::new(path))
        .map(|p| crate::paths::simplified(&p).to_string_lossy().into_owned())
        .unwrap_or_else(|| path.into())
}

/// Each repository's linked checkouts, asked of Git once per proposal.
#[derive(Default)]
pub(super) struct Checkouts(BTreeMap<String, Vec<(String, String)>>);

impl Checkouts {
    /// Every checkout, as (branch, path), of the record's branch when its
    /// recorded folder is not there. Branch names are compared without case:
    /// where the filesystem ignores it Git resolves both spellings to one
    /// branch, and where it does not, a doubt keeps. A repository Git cannot
    /// list answers nothing: this only ever adds a folder to what is kept.
    pub(super) fn elsewhere(&mut self, plan: &WorkspacePlan) -> Vec<(String, String)> {
        if Folder::look(&plan.checkout_root) != Folder::Gone || plan.branch.is_empty() {
            return Vec::new();
        }
        let wanted = plan.branch.to_lowercase();
        self.0
            .entry(plan.repository_root.clone())
            .or_insert_with(|| {
                crate::worktree_lifespan::linked_branches(&plan.repository_root).unwrap_or_default()
            })
            .iter()
            .filter(|(branch, path)| {
                branch.to_lowercase() == wanted && Folder::look(path) != Folder::Gone
            })
            .cloned()
            .collect()
    }
}

impl OrchestrationStore {
    /// Every worktree folder `runs` record that is on disk, or cannot be read,
    /// and is not on the card. One read of the ledger, released before any
    /// disk or Git work.
    pub(super) fn left_on_disk(
        &self,
        runs: &[Run],
        items: &[Item],
        reasons: &Reasons,
        checkouts: &mut Checkouts,
    ) -> Result<Vec<KeptWorktree>, String> {
        let mut records: Vec<Record> = {
            let inner = self.inner.lock().map_err(|e| e.to_string())?;
            if let Some(error) = &inner.load_error {
                return Err(error.clone());
            }
            runs.iter()
                .filter_map(|run| inner.data.runs.get(&run.id))
                .flat_map(|run| {
                    inner
                        .data
                        .tasks
                        .values()
                        .filter(|task| task.run_id == run.id)
                        .filter_map(move |task| {
                            let ws = task.workspace.as_ref()?;
                            if !ws.plan.mode.is_worktree() {
                                return None;
                            }
                            let mission = ws.plan.mode == WorkspaceMode::Mission;
                            Some(Record {
                                run_id: run.id.clone(),
                                task_id: (!mission).then(|| task.id.clone()),
                                title: if mission {
                                    run.objective.clone()
                                } else {
                                    task.title.clone()
                                },
                                plan: ws.plan.clone(),
                                state: ws.state.clone(),
                                abandoned: ws.abandoned,
                                task_status: task.status.clone(),
                                run_abandoned: run.abandoned,
                                run_closed: run.status == RunStatus::Closed,
                                validation_paths: ws.validation_paths.clone(),
                            })
                        })
                })
                .collect()
        };
        // A folder several records share is told by the one the planner looked
        // at, then by one that still claims it.
        records.sort_by_key(|r| {
            (
                !reasons
                    .0
                    .contains_key(&(r.owner().into(), r.plan.checkout_root.clone())),
                r.state == WorkspaceState::Cleaned,
            )
        });
        let mut listed: BTreeSet<String> = items
            .iter()
            .flat_map(|item| &item.worktrees)
            .map(|tree| spelled(&tree.path))
            .collect();
        let mut kept = Vec::new();
        let mut moved = Vec::new();
        for record in &records {
            let recorded = &record.plan.checkout_root;
            let entry = |path: &str, reason: String| KeptWorktree {
                run_id: record.run_id.clone(),
                task_id: record.task_id.clone(),
                title: record.title.clone(),
                path: path.into(),
                reason,
            };
            let noted = || {
                reasons
                    .0
                    .get(&(record.owner().into(), recorded.clone()))
                    .cloned()
                    .unwrap_or_else(|| record.standing())
            };
            match Folder::look(recorded) {
                Folder::There => {
                    if listed.insert(spelled(recorded)) {
                        kept.push(entry(recorded, noted()));
                    }
                }
                Folder::Unreadable(why) => {
                    if listed.insert(spelled(recorded)) {
                        kept.push(entry(
                            recorded,
                            format!("The folder could not be read ({why}). {}", noted()),
                        ));
                    }
                }
                Folder::Aside(held) => {
                    if listed.insert(spelled(&held)) {
                        kept.push(entry(&held, in_quarantine(recorded)));
                    }
                }
                Folder::Gone => {
                    let cleaned = if record.state == WorkspaceState::Cleaned {
                        " (and records it as cleaned)"
                    } else {
                        ""
                    };
                    for (found, real) in checkouts.elsewhere(&record.plan) {
                        let branch = &record.plan.branch;
                        let here = if found == *branch {
                            format!("its branch {branch} is checked out here.")
                        } else {
                            format!("{found}, which differs from its branch {branch} only in case, is checked out here.")
                        };
                        moved.push(entry(
                            &real,
                            format!("The ledger records this workspace at {recorded}{cleaned}, which is not there; {here} No cleanup card removes this folder."),
                        ));
                    }
                }
            }
            for path in &record.validation_paths {
                let (found, reason) = match Folder::look(path) {
                    Folder::Gone => continue,
                    Folder::Aside(held) => (held, in_quarantine(path)),
                    _ => (
                        path.clone(),
                        "A validation worktree of this task; remove it before Cleanup.".into(),
                    ),
                };
                if listed.insert(spelled(&found)) {
                    kept.push(entry(&found, reason));
                }
            }
        }
        // A folder some record claims by its own path is told by that record.
        for entry in moved {
            if listed.insert(spelled(&entry.path)) {
                kept.push(entry);
            }
        }
        kept.sort_by(|a, b| (&a.run_id, &a.path).cmp(&(&b.run_id, &b.path)));
        Ok(kept)
    }
}

/// How many kept folders a notice or a reply with no card spells out.
const SPELLED_OUT: usize = 100;

/// The kept folders in words, for a host notification.
pub fn kept_text(kept: &[KeptWorktree]) -> String {
    if kept.is_empty() {
        return String::new();
    }
    let mut text = format!(
        " {} worktree {} still on disk and not on the card:",
        kept.len(),
        if kept.len() == 1 {
            "folder is"
        } else {
            "folders are"
        }
    );
    for entry in kept.iter().take(SPELLED_OUT) {
        text.push_str(&format!("\n- {}: {}", entry.path, entry.reason));
    }
    if kept.len() > SPELLED_OUT {
        text.push_str(&format!("\n- and {} more.", kept.len() - SPELLED_OUT));
    }
    text
}
