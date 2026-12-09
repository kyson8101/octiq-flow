//! Opt-in host scheduling of the ready wave. Planning can come from an agent,
//! a static workflow, or API calls; dispatch does not depend on an LLM turn.
use super::*;
use serde_json::Value;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerDefaults {
    /// No provider means the coordinator must choose a worker for each task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<ChatAgent>,
    pub access: Access,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub recovery: Option<execution::RecoveryPolicy>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerSettings {
    pub agent: ChatAgent,
    pub access: Access,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub recovery: Option<execution::RecoveryPolicy>,
}

/// Always pass an explicit execution model to the provider. Its configured
/// default could be a coordinator-only model, even when no model was supplied.
pub(super) fn worker_model(agent: ChatAgent, model: Option<&str>) -> Result<String, String> {
    let fallback = match agent {
        ChatAgent::Codex => "gpt-5.6-sol",
        ChatAgent::Claude => "sonnet",
        ChatAgent::Antigravity => "gemini-3.1-pro-high",
        // Codex through Pi, as a bare id has always meant. Claude through the
        // Anthropic API is named, `anthropic/claude-sonnet-5-5`: it bills an
        // API key, so it is never the default.
        ChatAgent::Pi => "gpt-5.6-sol",
    };
    let model = model
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback);
    let lower = model.to_ascii_lowercase();
    if lower.contains("astra") {
        return Err("Astra is reserved for main agents that orchestrate other agents. Choose an execution model such as Sol, Terra, Luna, Opus, Sonnet, or Haiku.".into());
    }
    if lower == "default" || crate::agent_provider::safe_model(model).is_none() {
        return Err("Choose an explicit provider-native worker model; CLI defaults and invalid model IDs are not allowed.".into());
    }
    Ok(model.to_owned())
}

impl WorkerSettings {
    pub(super) fn normalized(mut self) -> Result<Self, String> {
        self.model = Some(worker_model(self.agent, self.model.as_deref())?);
        if let Some(policy) = &self.recovery {
            policy.validate(self.agent)?;
        }
        Ok(self)
    }
}

/// Validate a lead's choice at assignment time, never while loading a ledger
/// or starting a task whose approval already fixed its worker settings.
pub(crate) fn validate_effort(agent: ChatAgent, model: &str, effort: &str) -> Result<(), String> {
    let cache = if agent == ChatAgent::Codex {
        let home = std::env::var_os("CODEX_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| crate::paths::home_dir().map(|home| home.join(".codex")));
        home.and_then(|home| std::fs::read(home.join("models_cache.json")).ok())
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    } else {
        None
    };
    validate_effort_with_cache(agent, model, effort, cache.as_ref())
}

fn validate_effort_with_cache(
    agent: ChatAgent,
    model: &str,
    effort: &str,
    cache: Option<&Value>,
) -> Result<(), String> {
    let cached = if agent == ChatAgent::Codex {
        cache.and_then(|cache| codex_efforts(cache, model))
    } else {
        None
    };
    let codex_cache_unread = agent == ChatAgent::Codex && cached.is_none();
    let valid = if agent == ChatAgent::Antigravity {
        // The Gemini id is authoritative; this value is bookkeeping only
        // and the adapter never emits a conflicting --effort flag.
        let lower = model.to_ascii_lowercase();
        lower
            .starts_with("gemini-")
            .then(|| lower.rsplit('-').next().unwrap())
            .filter(|value| matches!(*value, "low" | "medium" | "high" | "xhigh" | "max"))
            .map(|value| vec![value.to_string()])
            .unwrap_or_default()
    } else {
        cached.unwrap_or_else(|| {
            // Without model capabilities, accept only Codex's shared baseline
            // for a new lead choice. Registered defaults bypass this check.
            if agent == ChatAgent::Codex {
                return ["low", "medium", "high", "xhigh", "max"]
                    .into_iter()
                    .map(str::to_string)
                    .collect();
            }
            [
                "none",
                "minimal",
                "low",
                "medium",
                "high",
                "xhigh",
                "max",
                "ultra",
                "ultracode",
            ]
            .into_iter()
            .filter(|value| {
                crate::agent_provider::provider_for(agent)
                    .effort(value)
                    .is_some()
            })
            .map(str::to_string)
            .collect()
        })
    };
    // A cache cannot make the adapter forward a native value it does not
    // understand (or an arbitrary string). Keep the two capability sets in
    // agreement, including on a cache written by a newer CLI.
    let valid: Vec<_> = valid
        .into_iter()
        .filter(|value| {
            crate::agent_provider::provider_for(agent)
                .effort(value)
                .is_some()
        })
        .collect();
    if valid.iter().any(|value| value == effort) {
        Ok(())
    } else {
        Err(format!(
            "Effort `{effort}` is not valid for {model}. Valid efforts: {}.{}",
            if valid.is_empty() {
                "no separate effort (omit effort)".into()
            } else {
                valid.join(", ")
            },
            if agent == ChatAgent::Antigravity {
                " Antigravity fixes effort in its model; match that value or omit effort."
            } else if codex_cache_unread {
                " The model's supported efforts could not be read; only the listed values are accepted."
            } else {
                ""
            }
        ))
    }
}

fn codex_efforts(cache: &Value, model: &str) -> Option<Vec<String>> {
    let entry = cache
        .get("models")?
        .as_array()?
        .iter()
        .find(|entry| entry.get("slug").and_then(Value::as_str) == Some(model))?;
    Some(
        entry
            .get("supported_reasoning_levels")?
            .as_array()?
            .iter()
            .filter_map(|level| level.get("effort").and_then(Value::as_str))
            .map(str::to_string)
            .collect(),
    )
}

impl WorkerDefaults {
    pub fn normalized(mut self) -> Result<Self, String> {
        if let Some(agent) = self.agent {
            self.model = Some(worker_model(agent, self.model.as_deref())?);
            if let Some(policy) = &self.recovery {
                policy.validate(agent)?;
            }
        } else if self.model.is_some() || self.effort.is_some() {
            return Err("Choose a provider with run-wide model settings, or set worker settings on each task.".into());
        }
        if self.agent.is_none() {
            if let Some(policy) = &self.recovery {
                if policy.fallback_model.is_some() {
                    return Err(
                        "Set a fallback model on each task when the run mixes providers.".into(),
                    );
                }
                policy.validate(ChatAgent::Codex)?;
            }
        }
        Ok(self)
    }

    /// A task whose shape an approval fixed runs as that, whatever these
    /// defaults have become since and whatever its last start left on it
    /// (a recovery on the fallback model, say).
    fn settings_for(&self, task: &Task) -> Result<Option<WorkerSettings>, String> {
        if let Some(approved) = approval::worker_of(task) {
            return Ok(Some(approved.clone()));
        }
        let settings = task.worker.clone().or_else(|| {
            self.agent.map(|agent| WorkerSettings {
                agent,
                access: self.access,
                model: self.model.clone(),
                effort: self.effort.clone(),
                recovery: self.recovery.clone(),
            })
        });
        settings.map(WorkerSettings::normalized).transpose()
    }
}

/// The worker a task will get: its own selection, or the run's defaults.
pub(super) fn settings_for_task(run: &Run, task: &Task) -> Result<Option<WorkerSettings>, String> {
    if let Some(approved) = approval::worker_of(task) {
        return Ok(Some(approved.clone()));
    }
    match &run.worker_defaults {
        Some(defaults) => defaults.settings_for(task),
        None => task
            .worker
            .clone()
            .map(WorkerSettings::normalized)
            .transpose(),
    }
}

impl OrchestrationStore {
    /// Set, change or clear the run's worker defaults. They reach only
    /// tasks the person has not approved yet: an approved task carries the
    /// worker that was in effect at its approval (`approval::Approved`), and
    /// its dispatch, its recovery policy and every start of it read that.
    /// While a plan waits, a change here moves its revision (`plan_scope`).
    pub fn configure_automation(
        &self,
        actor: &str,
        run_id: &str,
        defaults: Option<WorkerDefaults>,
    ) -> Result<Run, String> {
        let defaults = defaults.map(WorkerDefaults::normalized).transpose()?;
        self.mutate(|data| {
            let run = coordinator(data, run_id, actor)?;
            if run.status == RunStatus::Stopped {
                return Err("A stopped run cannot dispatch workers.".into());
            }
            let run = data.runs.get_mut(run_id).unwrap();
            run.worker_defaults = defaults;
            run.updated_at = now_ms();
            Ok(run.clone())
        })
        .inspect(|r| announce(&r.id, "automation_configured"))
    }

    pub fn dispatch_ready(
        &self,
        chats: Arc<ChatManager>,
        workspaces: &crate::workspaces::WorkspaceState,
        actor: &str,
        run_id: &str,
    ) -> Result<Vec<Attempt>, String> {
        // No workers' reports: nothing here reads them, and asking for them
        // parsed the whole task-status file (7 MB live) every two seconds
        // for each run the scheduler passes over, idle or not.
        let snapshot = self.snapshot_in(Some(run_id), None, false)?;
        let run = snapshot.runs.first().ok_or("Run does not exist.")?;
        if run.coordinator_chat_key != actor {
            return Err("Only the coordinator can dispatch this run.".into());
        }
        let settings = crate::scheduling::load()?;
        if settings.orientation == crate::scheduling::Orientation::Agents {
            self.sync_agent_queue()?;
            return Err("QUEUED_FOR_SLOT agent: approved tasks are queued; the host starts idle agent lanes.".into());
        }
        let defaults = run
            .worker_defaults
            .as_ref()
            .ok_or("Enable automatic dispatch with explicit worker settings first.")?;
        // Closing turns use the same machine-wide process lease as active
        // workers, including those belonging to another run.
        let (host_live, run_live) = {
            let inner = self.inner.lock().map_err(|e| e.to_string())?;
            (
                scheduling::live(&inner.data),
                scheduling::run_live(&inner.data, run_id, None),
            )
        };
        let host_room = settings
            .host_cap
            .map_or(usize::MAX, |cap| usize::from(cap).saturating_sub(host_live));
        let room = host_room.min(usize::from(run.max_concurrent).saturating_sub(run_live));
        let wave = ready_wave(&snapshot, run).into_iter().take(room);
        let mut started = Vec::new();
        for task in wave {
            let Some(settings) = defaults.settings_for(&task)? else {
                continue;
            };
            let launch = WorkerLaunch {
                task_id: task.id,
                agent: settings.agent,
                access: settings.access,
                model: settings.model,
                effort: settings.effort,
                new_worktree: None,
                base_branch: String::new(),
            };
            // Start failures settle their reserved attempt. Other independent
            // ready tasks should still get their chance in the same wave.
            match self.start_worker(chats.clone(), workspaces, actor, launch) {
                Ok(attempt) => started.push(attempt),
                Err(error) => eprintln!("orchestration: worker dispatch failed: {error}"),
            }
        }
        Ok(started)
    }
}

pub(super) fn ready_wave(snapshot: &Snapshot, run: &Run) -> Vec<Task> {
    if matches!(
        run.status,
        RunStatus::Stopped | RunStatus::Completed | RunStatus::Closed
    ) {
        return Vec::new();
    }
    // A run-level decision pauses new work. Task gates keep only their own
    // slot; independent tasks may proceed.
    if snapshot
        .gates
        .iter()
        .any(|g| g.status == GateStatus::Open && g.holds_run())
    {
        return Vec::new();
    }
    let active = snapshot
        .attempts
        .iter()
        .filter(|a| {
            matches!(a.status, AttemptStatus::Preparing | AttemptStatus::Running)
                || (a.status == AttemptStatus::Blocked
                    && snapshot.gates.iter().any(|g| {
                        g.status == GateStatus::Open && g.task_id.as_deref() == Some(&a.task_id)
                    }))
        })
        .map(|a| a.batch_id.as_deref().unwrap_or(&a.worker_chat_key))
        .chain(
            snapshot
                .batches
                .iter()
                .filter(|b| b.status != batches::BatchStatus::Settled)
                .map(|b| b.id.as_str()),
        )
        .collect::<BTreeSet<_>>()
        .len();
    let mut writing = shared_writers(snapshot, run);
    snapshot
        .tasks
        .iter()
        .filter(|t| t.status == TaskStatus::Ready)
        // Nor one that was reopened and whose notice is not confirmed on
        // disk in the coordinator's chat yet: its start would be refused.
        .filter(|t| super::workspaces::untold_reopen(t).is_none())
        // Unassigned legacy tasks must not consume capacity or inherit a CLI
        // default. The coordinator can still dispatch them explicitly.
        .filter(|t| {
            approval::worker_of(t).is_some()
                || t.worker.is_some()
                || run
                    .worker_defaults
                    .as_ref()
                    .is_none_or(|d| d.agent.is_some())
        })
        .filter(|t| shared_writer_free(run, t, &mut writing))
        .take(usize::from(run.max_concurrent).saturating_sub(active))
        .cloned()
        .collect()
}

/// Tasks sharing a mission worktree or a current checkout take turns writing.
/// A second writer started anyway would only be refused at
/// launch, and that refusal settles its attempt as failed; it waits here
/// instead. Readers share the checkout freely. `writing` carries the roots a
/// writer holds, including one this wave just picked.
fn shared_writer_free(run: &Run, task: &Task, writing: &mut BTreeSet<String>) -> bool {
    let access = approval::worker_of(task)
        .or(task.worker.as_ref())
        .map(|w| w.access)
        .or_else(|| run.worker_defaults.as_ref().map(|d| d.access));
    if access == Some(Access::Read) {
        return true;
    }
    super::workspaces::writer_key(run, task).is_none_or(|key| writing.insert(key))
}

/// Shared allocations held by unsettled writers of this run.
fn shared_writers(snapshot: &Snapshot, run: &Run) -> BTreeSet<String> {
    snapshot
        .attempts
        .iter()
        .filter(|a| a.access != Access::Read)
        .filter(|a| {
            matches!(a.status, AttemptStatus::Preparing | AttemptStatus::Running)
                || (a.status == AttemptStatus::Blocked
                    && snapshot.gates.iter().any(|g| {
                        g.status == GateStatus::Open && g.task_id.as_deref() == Some(&a.task_id)
                    }))
        })
        .filter_map(|a| snapshot.tasks.iter().find(|t| t.id == a.task_id))
        .filter(|t| t.run_id == run.id)
        .filter_map(|t| super::workspaces::writer_key(run, t))
        .collect()
}

impl OrchestrationStore {
    fn dispatchable_runs(&self) -> Result<Vec<(String, String)>, String> {
        self.capture_native_decisions()?;
        let inner = self.inner.lock().map_err(|e| e.to_string())?;
        if let Some(error) = &inner.load_error {
            return Err(error.clone());
        }
        let mut runs: Vec<_> = inner
            .data
            .runs
            .values()
            .filter(|run| {
                run.worker_defaults.is_some()
                    && matches!(
                        run.status,
                        RunStatus::Planning | RunStatus::Running | RunStatus::Waiting
                    )
            })
            .collect();
        runs.sort_by_key(|run| std::cmp::Reverse(run.updated_at));
        Ok(runs
            .into_iter()
            .map(|run| (run.id.clone(), run.coordinator_chat_key.clone()))
            .collect())
    }
}

pub fn start_scheduler(
    store: Arc<OrchestrationStore>,
    chats: Arc<ChatManager>,
    workspaces: Arc<crate::workspaces::WorkspaceState>,
) {
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(2));
        if let Err(error) = store.check_services(now_ms()) {
            eprintln!("orchestration: service monitoring failed: {error}");
        }
        // Before the pass below, which stops the process of an attempt this
        // ends.
        if let Err(error) = store.expire_peer_requests(&chats) {
            eprintln!("orchestration: peer request time limits failed: {error}");
        }
        if let Err(error) = store.recover_due_workers(chats.clone(), &workspaces, now_ms()) {
            eprintln!("orchestration: worker monitoring failed: {error}");
        }
        // Before the ready wave below: a reopened task joins it once its
        // notice is in the coordinator's chat.
        if let Err(error) = store.deliver_reopen_notices(now_ms()) {
            eprintln!("orchestration: reopen notices failed: {error}");
        }
        if let Err(error) = super::inbox::deliver_pending(&chats, &workspaces) {
            eprintln!("orchestration: notification delivery failed: {error}");
        }
        if let Err(error) = store.propose_missing_workspaces() {
            eprintln!("orchestration: workspace planning failed: {error}");
        }
        if let Err(error) = store.schedule_agent_batches(chats.clone(), &workspaces) {
            eprintln!("orchestration: agent batch scheduling failed: {error}");
        }
        let Ok(runs) = store.dispatchable_runs() else {
            continue;
        };
        for (run, coordinator) in runs {
            if let Err(error) = store.dispatch_ready(chats.clone(), &workspaces, &coordinator, &run)
            {
                if !error.starts_with("QUEUED_FOR_SLOT") {
                    eprintln!("orchestration: ready-wave scheduling failed: {error}");
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polling_keeps_live_run_order_and_observes_a_stop_on_its_next_read() {
        let store = OrchestrationStore::default();
        let seed = super::super::tests::run(&store);
        {
            let mut inner = store.inner.lock().unwrap();
            inner.data.runs.clear();
            for (id, status, automatic, updated) in [
                ("planning", RunStatus::Planning, true, 1),
                ("running", RunStatus::Running, true, 3),
                ("waiting", RunStatus::Waiting, true, 2),
                ("manual", RunStatus::Running, false, 9),
                ("stopped", RunStatus::Stopped, true, 10),
                ("completed", RunStatus::Completed, true, 11),
                ("failed", RunStatus::Failed, true, 12),
                ("closed", RunStatus::Closed, true, 13),
            ] {
                let mut run = seed.clone();
                run.id = id.into();
                run.status = status;
                run.updated_at = updated;
                run.worker_defaults = automatic.then(|| WorkerDefaults {
                    agent: None,
                    model: None,
                    effort: None,
                    recovery: None,
                    access: Access::Read,
                });
                inner.data.runs.insert(id.into(), run);
            }
        }
        let ids = || {
            store
                .dispatchable_runs()
                .unwrap()
                .into_iter()
                .map(|(id, _)| id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(), ["running", "waiting", "planning"]);
        store
            .inner
            .lock()
            .unwrap()
            .data
            .runs
            .get_mut("running")
            .unwrap()
            .status = RunStatus::Stopped;
        assert_eq!(ids(), ["waiting", "planning"]);
    }

    #[test]
    fn chosen_effort_uses_codex_model_cache_and_provider_vocabularies() {
        let cache = json!({"models":[
            {"slug":"gpt-limited", "supported_reasoning_levels":[{"effort":"low"},{"effort":"high"}]},
            {"slug":"gpt-current", "supported_reasoning_levels":[{"effort":"ultra"}]}
        ]});
        for effort in ["low", "high"] {
            validate_effort_with_cache(ChatAgent::Codex, "gpt-limited", effort, Some(&cache))
                .unwrap();
        }
        let refused =
            validate_effort_with_cache(ChatAgent::Codex, "gpt-limited", "max", Some(&cache))
                .unwrap_err();
        assert!(refused.contains("Valid efforts: low, high."), "{refused}");
        validate_effort_with_cache(ChatAgent::Codex, "gpt-current", "ultra", Some(&cache)).unwrap();
        assert_eq!(
            crate::agent_provider::provider_for(ChatAgent::Codex).effort("ultra"),
            Some("ultra")
        );
        for effort in ["low", "medium", "high", "xhigh", "max", "ultracode"] {
            validate_effort_with_cache(ChatAgent::Claude, "opus", effort, None).unwrap();
        }
        assert!(validate_effort_with_cache(ChatAgent::Claude, "sonnet", "minimal", None).is_err());
        validate_effort_with_cache(
            ChatAgent::Antigravity,
            "gemini-3.8-flash-high",
            "high",
            None,
        )
        .unwrap();
        for model in ["gemini-3.8-flash", "claude-sonnet-4-6"] {
            assert!(
                validate_effort_with_cache(ChatAgent::Antigravity, model, "high", None)
                    .unwrap_err()
                    .contains("omit")
            );
        }
        // Existing selections/approvals are not revalidated on load/start.
        WorkerSettings {
            agent: ChatAgent::Codex,
            access: Access::Read,
            model: Some("gpt-limited".into()),
            effort: Some("legacy".into()),
            recovery: None,
        }
        .normalized()
        .unwrap();
    }

    fn automatic() -> WorkerDefaults {
        serde_json::from_value(json!({ "access": "auto" })).unwrap()
    }

    fn selected(agent: ChatAgent, model: &str) -> WorkerSettings {
        WorkerSettings {
            agent,
            model: Some(model.into()),
            effort: Some("high".into()),
            access: Access::Auto,
            recovery: None,
        }
    }

    #[test]
    fn fable_assignee_tasks_keep_their_model_through_approval_and_reservation() {
        for model in ["fable", "claude-fable-5", "CLAUDE-FABLE-5-20260924"] {
            let store = OrchestrationStore::default();
            let run = super::super::tests::run(&store);
            let assignee = TaskAssignee {
                id: "agent_fable".into(),
                name: "Fable dev".into(),
            };
            let task = store
                .create_task_for(
                    "chat:master",
                    run.id.clone(),
                    "Task".into(),
                    "Spec".into(),
                    vec![],
                    None,
                    Some(selected(ChatAgent::Claude, model)),
                    Some(assignee.clone()),
                    None,
                )
                .unwrap();
            let launch = WorkerLaunch {
                task_id: task.id.clone(),
                agent: ChatAgent::Claude,
                model: Some(model.into()),
                access: Access::Auto,
                effort: Some("high".into()),
                new_worktree: None,
                base_branch: String::new(),
            };
            // The host approved the task as it was created, model included.
            let fixed = store.inner.lock().unwrap().data.tasks[&task.id]
                .approved
                .clone()
                .unwrap();
            assert_eq!(
                fixed.worker.as_ref().and_then(|w| w.model.as_deref()),
                Some(model)
            );
            let (_, task, attempt, _) = store.reserve_attempt("chat:master", &launch).unwrap();
            assert_eq!(task.assignee, Some(assignee.clone()));
            assert_eq!(attempt.assignee, Some(assignee));
            assert_eq!(attempt.model.as_deref(), Some(model));
            assert_eq!(attempt.agent, ChatAgent::Claude);
            assert_eq!(attempt.effort.as_deref(), Some("high"));
        }
    }

    #[test]
    fn coordinator_models_are_rejected_before_task_or_attempt_mutation() {
        let store = OrchestrationStore::default();
        let run = super::super::tests::run(&store);
        let task = super::super::tests::task(&store, &run, vec![]);
        for model in [
            "astra",
            "gpt-6-astra",
            "gpt-6-astra-20260924",
            "GPT-6-ASTRA-20260924",
            " codex:astra ",
        ] {
            for agent in [ChatAgent::Claude, ChatAgent::Codex] {
                let settings = selected(agent, model);
                assert!(store
                    .create_task(
                        "chat:master",
                        run.id.clone(),
                        "Task".into(),
                        "Spec".into(),
                        vec![],
                        None,
                        Some(settings.clone())
                    )
                    .unwrap_err()
                    .contains("Astra is reserved for main agents"));
                assert!(store
                    .configure_automation(
                        "chat:master",
                        &run.id,
                        Some(WorkerDefaults {
                            agent: Some(agent),
                            model: settings.model.clone(),
                            access: Access::Auto,
                            effort: None,
                            recovery: None,
                        })
                    )
                    .unwrap_err()
                    .contains("Astra is reserved for main agents"));
                let launch = WorkerLaunch {
                    task_id: task.id.clone(),
                    agent,
                    model: settings.model,
                    access: Access::Auto,
                    effort: None,
                    new_worktree: None,
                    base_branch: String::new(),
                };
                assert!(store
                    .reserve_attempt("chat:master", &launch)
                    .unwrap_err()
                    .contains("Astra is reserved for main agents"));
            }
        }
        let snapshot = store.snapshot(Some(&run.id)).unwrap();
        assert!(snapshot.attempts.is_empty());
        assert_eq!(snapshot.tasks.len(), 1);
        assert_eq!(snapshot.tasks[0].status, TaskStatus::Ready);
        assert!(snapshot.runs[0].worker_defaults.is_none());
    }

    #[test]
    fn missing_models_are_explicit_and_invalid_models_cannot_fall_back_to_cli_defaults() {
        for (agent, expected) in [
            (ChatAgent::Codex, "gpt-5.6-sol"),
            (ChatAgent::Claude, "sonnet"),
        ] {
            for model in [None, Some(""), Some("  ")] {
                assert_eq!(worker_model(agent, model).unwrap(), expected);
            }
            for model in [
                "default",
                "Default",
                "model with spaces",
                "codex:model:gpt-6-astra",
                &"x".repeat(65),
            ] {
                assert!(worker_model(agent, Some(model)).is_err());
            }
        }
        for (agent, model) in [
            (ChatAgent::Codex, "gpt-5.6-sol"),
            (ChatAgent::Codex, "gpt-5.6-terra"),
            (ChatAgent::Codex, "gpt-5.6-luna"),
            (ChatAgent::Claude, "fable"),
            (ChatAgent::Claude, "claude-fable-5"),
            (ChatAgent::Claude, "CLAUDE-FABLE-5-20260924"),
            (ChatAgent::Claude, "opus"),
            (ChatAgent::Claude, "sonnet"),
            (ChatAgent::Claude, "haiku"),
            (ChatAgent::Claude, "claude-sonnet-4-6"),
        ] {
            assert_eq!(worker_model(agent, Some(model)).unwrap(), model);
        }
        // Pi has a default: a bare id is Codex's upstream.
        assert_eq!(worker_model(ChatAgent::Pi, None).unwrap(), "gpt-5.6-sol");
    }

    #[test]
    fn automatic_dispatch_uses_each_tasks_selection_across_dependency_waves() {
        let store = OrchestrationStore::default();
        let run = super::super::tests::run(&store);
        let run = store
            .configure_automation("chat:master", &run.id, Some(automatic()))
            .unwrap();
        assert!(store
            .create_task(
                "chat:master",
                run.id.clone(),
                "Unassigned".into(),
                "Spec".into(),
                vec![],
                None,
                None
            )
            .unwrap_err()
            .contains("Choose a suitable worker"));
        let first = store
            .create_task(
                "chat:master",
                run.id.clone(),
                "Implementation".into(),
                "Spec".into(),
                vec![],
                None,
                Some(selected(ChatAgent::Codex, "gpt-5.6-sol")),
            )
            .unwrap();
        let second = store
            .create_task(
                "chat:master",
                run.id.clone(),
                "Review".into(),
                "Spec".into(),
                vec![first.id.clone()],
                None,
                Some(selected(ChatAgent::Claude, "sonnet")),
            )
            .unwrap();
        let snapshot = store.snapshot(Some(&run.id)).unwrap();
        let wave = ready_wave(&snapshot, &run);
        assert_eq!(wave.len(), 1);
        assert_eq!(wave[0].id, first.id);
        let settings = run
            .worker_defaults
            .as_ref()
            .unwrap()
            .settings_for(&wave[0])
            .unwrap()
            .unwrap();
        assert_eq!(settings.agent, ChatAgent::Codex);
        assert_eq!(settings.model.as_deref(), Some("gpt-5.6-sol"));
        assert_eq!(settings.effort.as_deref(), Some("high"));
        let (_, _, attempt, _) = store
            .reserve_attempt(
                "chat:master",
                &WorkerLaunch {
                    task_id: first.id,
                    agent: settings.agent,
                    model: settings.model,
                    access: settings.access,
                    effort: settings.effort,
                    new_worktree: None,
                    base_branch: String::new(),
                },
            )
            .unwrap();
        store
            .activate_attempt(&attempt.id, "/tmp".into(), "test".into(), false)
            .unwrap();
        store
            .report_worker(
                &attempt.worker_chat_key,
                WorkerReport {
                    attempt_id: attempt.id,
                    outcome: WorkerOutcome::Completed,
                    summary: "Done".into(),
                    files_modified: vec![],
                    verdict: None,
                    criteria: Vec::new(),
                },
            )
            .unwrap();
        let snapshot = store.snapshot(Some(&run.id)).unwrap();
        let wave = ready_wave(&snapshot, &snapshot.runs[0]);
        assert_eq!(wave.len(), 1);
        assert_eq!(wave[0].id, second.id);
        let settings = run
            .worker_defaults
            .as_ref()
            .unwrap()
            .settings_for(&wave[0])
            .unwrap()
            .unwrap();
        assert_eq!(settings.agent, ChatAgent::Claude);
        assert_eq!(settings.model.as_deref(), Some("sonnet"));
        // Settings survive persistence and pausing/resuming automation.
        let saved: Task = serde_json::from_value(serde_json::to_value(&wave[0]).unwrap()).unwrap();
        store
            .configure_automation("chat:master", &run.id, None)
            .unwrap();
        let resumed = store
            .configure_automation("chat:master", &run.id, Some(automatic()))
            .unwrap();
        assert_eq!(
            resumed
                .worker_defaults
                .unwrap()
                .settings_for(&saved)
                .unwrap()
                .unwrap()
                .model,
            settings.model
        );
    }

    #[test]
    fn legacy_fallbacks_are_safe_and_unassigned_tasks_do_not_take_capacity() {
        let store = OrchestrationStore::default();
        let run = super::super::tests::run(&store);
        let mut legacy = super::super::tests::task(&store, &run, vec![]);
        let fallback: WorkerDefaults =
            serde_json::from_value(json!({"agent":"codex", "access":"auto"})).unwrap();
        assert_eq!(
            fallback
                .settings_for(&legacy)
                .unwrap()
                .unwrap()
                .model
                .as_deref(),
            Some("gpt-5.6-sol")
        );
        legacy.worker = Some(selected(ChatAgent::Claude, "haiku"));
        assert_eq!(
            fallback
                .settings_for(&legacy)
                .unwrap()
                .unwrap()
                .model
                .as_deref(),
            Some("haiku")
        );
        let run = store
            .configure_automation("chat:master", &run.id, Some(automatic()))
            .unwrap();
        let mut snapshot = store.snapshot(Some(&run.id)).unwrap();
        // Even several unassigned tasks ahead of a selected one cannot starve it.
        snapshot
            .tasks
            .extend([snapshot.tasks[0].clone(), snapshot.tasks[0].clone(), legacy]);
        let wave = ready_wave(&snapshot, &run);
        assert_eq!(wave.len(), 1);
        assert_eq!(
            wave[0].worker.as_ref().unwrap().model.as_deref(),
            Some("haiku")
        );
    }

    #[test]
    fn retries_reject_coordinator_models_and_keep_to_the_approved_worker() {
        let store = OrchestrationStore::default();
        let run = super::super::tests::run(&store);
        let first = super::super::tests::running_worker(&store, &run);
        store
            .report_worker(
                &first.worker_chat_key,
                WorkerReport {
                    attempt_id: first.id.clone(),
                    outcome: WorkerOutcome::Blocked,
                    summary: "Needs another approach".into(),
                    files_modified: vec![],
                    verdict: None,
                    criteria: Vec::new(),
                },
            )
            .unwrap();
        let mut launch = WorkerLaunch {
            task_id: first.task_id,
            agent: ChatAgent::Claude,
            model: Some("gpt-6-astra".into()),
            access: Access::Auto,
            effort: Some("high".into()),
            new_worktree: Some(false),
            base_branch: String::new(),
        };
        let error = store.reserve_attempt("chat:master", &launch).unwrap_err();
        assert!(
            error.contains("Astra is reserved for main agents"),
            "{error}"
        );
        assert_eq!(store.snapshot(Some(&run.id)).unwrap().attempts.len(), 1);
        // A retry runs as the task was approved: another worker is refused
        // and nothing is saved; changing it is a reassignment.
        launch.model = Some("fable".into());
        let error = store.reserve_attempt("chat:master", &launch).unwrap_err();
        assert!(error.contains("Start it as approved"), "{error}");
        assert_eq!(store.snapshot(Some(&run.id)).unwrap().attempts.len(), 1);
        launch.agent = first.agent;
        launch.model = first.model.clone();
        launch.effort = first.effort.clone();
        launch.new_worktree = Some(true);
        let (_, _, retry, previous) = store.reserve_attempt("chat:master", &launch).unwrap();
        assert_eq!(retry.number, 2);
        assert_eq!(previous.unwrap().id, first.id);
        assert_eq!(retry.agent, first.agent);
        assert_eq!(retry.model, first.model);
    }

    #[test]
    fn scheduler_only_starts_ready_tasks_with_capacity_and_never_retries_failures() {
        let store = OrchestrationStore::default();
        let run = super::super::tests::run(&store);
        let first = super::super::tests::task(&store, &run, vec![]);
        let _dependent = super::super::tests::task(&store, &run, vec![first.id.clone()]);
        let independent = super::super::tests::task(&store, &run, vec![]);
        let snapshot = store.snapshot(Some(&run.id)).unwrap();
        let wave = ready_wave(&snapshot, &snapshot.runs[0]);
        assert_eq!(wave.len(), 2);
        assert!(wave
            .iter()
            .all(|t| t.id == first.id || t.id == independent.id));
        store
            .mutate(|d| {
                d.tasks.get_mut(&first.id).unwrap().status = TaskStatus::Failed;
                Ok(())
            })
            .unwrap();
        let snapshot = store.snapshot(Some(&run.id)).unwrap();
        assert_eq!(ready_wave(&snapshot, &snapshot.runs[0]).len(), 1);
        store
            .create_gate(
                "chat:master",
                run.id.clone(),
                None,
                "Pause dispatch?".into(),
                vec![],
            )
            .unwrap();
        let snapshot = store.snapshot(Some(&run.id)).unwrap();
        assert!(ready_wave(&snapshot, &snapshot.runs[0]).is_empty());
    }
}
