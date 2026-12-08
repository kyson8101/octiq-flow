//! Provider execution is host evidence, independent of worker task reports.
//! Terminal failures and coordinator inbox entries commit in the same write.
use super::*;
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionState {
    #[default]
    Queued,
    Executing,
    WaitingTool,
    Retrying,
    CapacityBlocked,
    Stalled,
    Disconnected,
    AwaitingReport,
    Blocked,
    Failed,
    Completed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionError {
    pub kind: String,
    pub message: String,
    pub at: i64,
    pub retryable: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Execution {
    pub state: ExecutionState,
    pub last_activity_at: Option<i64>,
    pub last_progress_at: Option<i64>,
    pub last_progress: Option<String>,
    pub current_operation: Option<String>,
    pub latest_error: Option<ExecutionError>,
    pub retry_count: u32,
    pub next_retry_at: Option<i64>,
    pub retry_model: Option<String>,
    /// Canonical settings checked against approval before a host quota handoff.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_origin: Option<automation::WorkerSettings>,
    pub stalled_at: Option<i64>,
    pub provider_retry_started_at: Option<i64>,
    /// Track concurrent tools so one result cannot hide another pending tool.
    pub pending_tools: BTreeMap<String, String>,
    /// When each pending tool started, by the same id as `pending_tools`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub pending_tool_started_at: BTreeMap<String, i64>,
    /// When the latest tool call the worker was allowed to run STARTED,
    /// recorded once its result proves it ran. A call Claude refused, whose
    /// result is only the refusal, does not count; nor do OctiqFlow's own
    /// tools (status, messages, snapshots), which a worker can use while
    /// unable to run anything; nor a result whose call was never seen
    /// starting. It is the start that counts: a call already running when a
    /// refusal came says nothing about what the worker did after it. An
    /// outage notice is dropped once this passes the group's last refusal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_allowed_tool_started_at: Option<i64>,
}

impl Execution {
    pub(super) fn queued(now: i64, retry_count: u32) -> Self {
        Self {
            state: if retry_count > 0 {
                ExecutionState::Retrying
            } else {
                ExecutionState::Queued
            },
            last_activity_at: Some(now),
            current_operation: Some("Preparing workspace".into()),
            retry_count,
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RecoveryPolicy {
    pub max_retries: u32,
    pub base_delay_ms: i64,
    pub max_delay_ms: i64,
    /// Same provider and access boundary; switching providers is a new assignment.
    pub fallback_model: Option<String>,
    pub stall_after_ms: i64,
    pub tool_stall_after_ms: i64,
}

impl Default for RecoveryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 2,
            base_delay_ms: 5_000,
            max_delay_ms: 60_000,
            fallback_model: None,
            stall_after_ms: 300_000,
            tool_stall_after_ms: 1_800_000,
        }
    }
}

impl RecoveryPolicy {
    pub(super) fn validate(&self, agent: ChatAgent) -> Result<(), String> {
        if self.max_retries > 5
            || !(1_000..=300_000).contains(&self.base_delay_ms)
            || !(self.base_delay_ms..=300_000).contains(&self.max_delay_ms)
            || !(30_000..=86_400_000).contains(&self.stall_after_ms)
            || !(self.stall_after_ms..=86_400_000).contains(&self.tool_stall_after_ms)
        {
            return Err("Recovery requires 0–5 retries, 1–300 second backoff, and 30 second–24 hour stall thresholds (tool threshold >= ordinary threshold).".into());
        }
        if let Some(model) = &self.fallback_model {
            automation::worker_model(agent, Some(model))?;
        }
        Ok(())
    }
    fn delay(&self, retry_count: u32) -> i64 {
        self.base_delay_ms
            .saturating_mul(1_i64 << retry_count.min(5))
            .min(self.max_delay_ms)
    }
}

/// The recovery policy an attempt runs under: the one its task was approved
/// with, else its task's own, else the run's defaults, else the host's. A peer-request task takes nothing from the
/// run's defaults (`reserve_attempt_for`): they are the coordinator's to
/// change after the person approved the request.
fn policy(data: &Stored, attempt: &Attempt) -> RecoveryPolicy {
    let task = data.tasks.get(&attempt.task_id);
    // An approved task recovers under the policy it was approved with, and
    // under the host's own when that named none: the run's defaults may
    // have gained a fallback model since.
    if let Some(approved) = task.and_then(approval::worker_of) {
        return approved.recovery.clone().unwrap_or_default();
    }
    task.and_then(|t| t.worker.as_ref())
        .and_then(|w| w.recovery.clone())
        .or_else(|| {
            data.runs
                .get(&attempt.run_id)
                .filter(|_| task.is_none_or(|t| t.peer_request.is_none()))
                .and_then(|r| r.worker_defaults.as_ref())
                .and_then(|w| w.recovery.clone())
        })
        .unwrap_or_default()
}

fn bounded(text: &str) -> String {
    text.trim().chars().take(2_000).collect()
}

fn classify(message: &str, now: i64) -> ExecutionError {
    let lower = message.to_ascii_lowercase().replace(['_', '-'], " ");
    let capacity = [
        "at capacity",
        "overloaded",
        "overload",
        "capacity exceeded",
        "insufficient capacity",
        "resource exhausted",
        "rate limit",
        "too many requests",
        "429",
        "529",
    ]
    .iter()
    .any(|s| lower.contains(s));
    let transient = [
        "503",
        "service unavailable",
        "temporarily unavailable",
        "connection reset",
        "connection closed",
        "connection refused",
        "timed out",
        "timeout",
        "stream disconnected",
    ]
    .iter()
    .any(|s| lower.contains(s));
    ExecutionError {
        kind: if capacity { "capacity" } else { "provider" }.into(),
        message: bounded(message),
        at: now,
        retryable: capacity || transient,
    }
}

fn classify_provider(message: &str, now: i64) -> ExecutionError {
    let mut error = classify(message, now);
    if crate::auto_resume::is_quota_message(message) {
        if error.kind == "provider" {
            error.kind = "quota".into();
        }
        error.retryable = true;
    }
    error
}

/// What observing a worker changed: nothing, only its attempt's execution,
/// or the ledger beyond it (a settlement, a queued notification).
enum Touched {
    Nothing,
    Execution(Execution),
    Ledger,
}

enum Observation {
    Activity,
    ModelActivity,
    Executing,
    Progress(String),
    ToolStart(String, String),
    ToolEnd(String, String),
    Waiting(String),
    TurnEnded,
    /// The turn was cut short, not lost: see [`turn_was_cut`].
    TurnCut,
    Error(ExecutionError, bool), // provider is retrying internally
}

/// Feedback 240ea516: Claude ends a turn that was cut short with a `result`
/// spelled as a failure (`error_during_execution`, `is_error`, an
/// `ede_diagnostic` line in `errors`), so a coordinator's interrupt failed
/// the very attempt it was redirecting, and the message it carried was
/// cancelled with it.
///
/// Two things say the turn was cut, either one enough: the host's own
/// interrupt is still waiting for this full stop (`interrupted`), or the
/// result names an abort as its `terminal_reason`. The diagnostic's words are
/// never read, and any other failing `result` stays a failure, interrupted or
/// not. Codex reports an interrupted turn as `turn.completed`, and
/// Antigravity cannot be interrupted without ending its process.
fn turn_was_cut(kind: &str, event: &Value, interrupted: bool) -> bool {
    kind == "result"
        && event["subtype"] == "error_during_execution"
        && (interrupted
            || event["terminal_reason"]
                .as_str()
                .is_some_and(|reason| reason.starts_with("aborted")))
}

fn error_text(event: &Value) -> String {
    let text = event
        .pointer("/error/message")
        .and_then(Value::as_str)
        .or_else(|| event.get("message").and_then(Value::as_str))
        .or_else(|| event.get("result").and_then(Value::as_str));
    let content = event
        .pointer("/message/content")
        .and_then(Value::as_array)
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|b| b.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n")
        });
    // Keep provider codes, including overloaded_error, when prose is generic.
    let codes = [
        event.get("error"),
        event.get("api_error_status"),
        event.get("errors"),
    ]
    .into_iter()
    .flatten()
    .filter(|v| !v.is_null())
    .map(Value::to_string)
    .collect::<Vec<_>>()
    .join(" ");
    bounded(&format!(
        "{} {codes}",
        text.or(content.as_deref())
            .or_else(|| event.get("error").and_then(Value::as_str))
            .unwrap_or("Provider request failed")
    ))
}

/// `interrupted`: the host cut this chat's turn short and that turn's own
/// full stop has not come back yet.
fn observe(event: &Value, now: i64, interrupted: bool) -> Vec<Observation> {
    if let Some(kind) = event["event"].as_str() {
        return observe_antigravity(kind, event, now);
    }
    let kind = event["type"].as_str().unwrap_or_default();
    if let Some(observed) = observe_pi(kind, event, now, interrupted) {
        return observed;
    }
    if turn_was_cut(kind, event, interrupted) {
        return vec![Observation::TurnCut];
    }
    if kind == "model.activity"
        || (kind == "stream_event"
            && event.pointer("/event/type").and_then(Value::as_str) == Some("content_block_delta"))
    {
        return vec![Observation::ModelActivity];
    }
    if kind == "octiq.progress" {
        return vec![Observation::Progress(bounded(
            event["summary"].as_str().unwrap_or_default(),
        ))];
    }
    if matches!(kind, "turn.failed" | "error")
        || (kind == "result"
            && (event["is_error"] == true
                || event["subtype"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("error"))))
        || (kind == "assistant" && event.get("error").is_some_and(|e| !e.is_null()))
    {
        return vec![Observation::Error(
            classify_provider(&error_text(event), now),
            false,
        )];
    }
    if (kind == "warning" && event["will_retry"] == true)
        || (kind == "system" && event["subtype"] == "api_retry")
    {
        return vec![Observation::Error(
            classify_provider(&error_text(event), now),
            true,
        )];
    }
    if matches!(kind, "turn.completed" | "result") {
        return vec![Observation::TurnEnded];
    }
    if matches!(kind, "turn.started" | "thread.started")
        || (kind == "system" && event["subtype"] == "init")
    {
        return vec![Observation::Executing];
    }
    if kind == "control_request" {
        return vec![Observation::Waiting("Waiting for tool approval".into())];
    }
    if matches!(kind, "item.started" | "item.completed") {
        let item = &event["item"];
        let item_kind = item["type"].as_str().unwrap_or_default();
        if matches!(
            item_kind,
            "command_execution"
                | "mcp_tool_call"
                | "file_change"
                | "web_search"
                | "dynamic_tool_call"
        ) {
            let id = item["id"].as_str().unwrap_or(item_kind).to_string();
            let name = item
                .get("tool")
                .and_then(Value::as_str)
                .or_else(|| item.get("command").and_then(Value::as_str))
                .unwrap_or(item_kind)
                .replace('_', " ");
            let name = bounded(&name);
            return vec![if kind == "item.started" {
                Observation::ToolStart(id, name)
            } else {
                Observation::ToolEnd(id, format!("Finished {name}"))
            }];
        }
        if kind == "item.completed" && item_kind == "agent_message" {
            return vec![Observation::Progress(bounded(
                item["text"].as_str().unwrap_or("Agent message"),
            ))];
        }
    }
    if matches!(kind, "assistant" | "user") {
        let mut out = Vec::new();
        if let Some(blocks) = event.pointer("/message/content").and_then(Value::as_array) {
            for block in blocks {
                match block["type"].as_str().unwrap_or_default() {
                    "text" if kind == "assistant" => out.push(Observation::Progress(bounded(
                        block["text"].as_str().unwrap_or_default(),
                    ))),
                    "tool_use" => out.push(Observation::ToolStart(
                        block["id"].as_str().unwrap_or("tool").into(),
                        bounded(block["name"].as_str().unwrap_or("tool")),
                    )),
                    "tool_result" => out.push(Observation::ToolEnd(
                        block["tool_use_id"].as_str().unwrap_or("tool").into(),
                        "Tool returned".into(),
                    )),
                    _ => {}
                }
            }
        }
        if !out.is_empty() {
            return out;
        }
    }
    vec![Observation::Activity]
}

/// Pi's stream (`pi --mode rpc`; `web/src/lib/piEvents.ts` reads the same
/// events). Its names are its own, so none is mistaken for another provider's.
///
/// `agent_end` closes one run and may be followed by an automatic retry
/// (`willRetry`, `auto_retry_start`); only `agent_settled` ends the turn. A
/// model call that failed is the last assistant message of a run that is not
/// retried: failing the attempt at the failed message itself would pre-empt
/// Pi's own retry.
fn observe_pi(kind: &str, event: &Value, now: i64, interrupted: bool) -> Option<Vec<Observation>> {
    Some(match kind {
        "agent_start" | "turn_start" => vec![Observation::Executing],
        "message_update" => vec![Observation::ModelActivity],
        "message_start" | "turn_end" | "tool_execution_update" | "queue_update" => {
            vec![Observation::Activity]
        }
        "message_end" => {
            let message = &event["message"];
            let text = message["content"]
                .as_array()
                .into_iter()
                .flatten()
                .rev()
                .find_map(|block| {
                    (block["type"] == "text")
                        .then(|| block["text"].as_str())
                        .flatten()
                });
            match (message["role"].as_str(), text) {
                (Some("assistant"), Some(text)) if !text.trim().is_empty() => {
                    vec![Observation::Progress(bounded(text))]
                }
                _ => vec![Observation::Activity],
            }
        }
        "tool_execution_start" => vec![Observation::ToolStart(
            event["toolCallId"].as_str().unwrap_or("tool").into(),
            bounded(
                &event["toolName"]
                    .as_str()
                    .unwrap_or("tool")
                    .replace('_', " "),
            ),
        )],
        "tool_execution_end" => vec![Observation::ToolEnd(
            event["toolCallId"].as_str().unwrap_or("tool").into(),
            format!(
                "Finished {}",
                bounded(
                    &event["toolName"]
                        .as_str()
                        .unwrap_or("tool")
                        .replace('_', " ")
                )
            ),
        )],
        "auto_retry_start" => vec![Observation::Error(
            classify_provider(
                event["errorMessage"]
                    .as_str()
                    .unwrap_or("Provider request failed"),
                now,
            ),
            true,
        )],
        "agent_end" => {
            let failed = (event["willRetry"] != true)
                .then(|| {
                    event["messages"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .rev()
                        .find(|message| message["role"] == "assistant")
                })
                .flatten()
                .filter(|message| message["stopReason"] == "error");
            match failed {
                Some(message) => vec![Observation::Error(
                    classify_provider(
                        message["errorMessage"]
                            .as_str()
                            .unwrap_or("Provider request failed"),
                        now,
                    ),
                    false,
                )],
                None => vec![Observation::Activity],
            }
        }
        "agent_settled" => {
            if interrupted && event["aborted"] == true {
                vec![Observation::TurnCut]
            } else {
                vec![Observation::TurnEnded]
            }
        }
        _ => return None,
    })
}

/// Antigravity's stream (`agent_provider::AntigravityProvider`), which names
/// its events under `event` and nests each payload under that same name.
fn observe_antigravity(kind: &str, event: &Value, now: i64) -> Vec<Observation> {
    match kind {
        "init" => vec![Observation::Executing],
        "step_update" => {
            let step = &event["step_update"];
            let state = step["state"].as_str().unwrap_or_default();
            match step["step_type"].as_str().unwrap_or_default() {
                "agent_response" => vec![Observation::ModelActivity],
                "tool" => {
                    let id = format!("step-{}", step["step_index"].as_u64().unwrap_or(0));
                    let name = bounded(
                        &step["tool_info"]["name"]
                            .as_str()
                            .or_else(|| step["tool_name"].as_str())
                            .unwrap_or("tool")
                            .replace('_', " "),
                    );
                    if state == "ACTIVE" {
                        vec![Observation::ToolStart(id, name)]
                    } else {
                        vec![Observation::ToolEnd(id, format!("Finished {name}"))]
                    }
                }
                _ => vec![Observation::Activity],
            }
        }
        "result" => match crate::auto_resume::antigravity_failure(event) {
            Some(error) => vec![Observation::Error(classify_provider(error, now), false)],
            None => vec![Observation::TurnEnded],
        },
        _ => vec![Observation::Activity],
    }
}

pub(super) fn fail_dispatch(data: &mut Stored, id: &str, reason: &str) {
    let now = now_ms();
    fail(data, id, classify(reason, now), now);
}

pub(super) fn fail(data: &mut Stored, id: &str, error: ExecutionError, now: i64) -> bool {
    let Some(before) = data.attempts.get(id).cloned() else {
        return false;
    };
    if !attempt_is_unsettled(data, &before)
        || !data
            .tasks
            .get(&before.task_id)
            .is_some_and(|t| t.active_attempt_id.as_deref() == Some(id))
    {
        return false;
    }
    let retry_policy = policy(data, &before);
    // Decisions and unknown tool side effects need coordinator review, not a replay.
    // And the host's recovery is one of the task's automatic retries
    // (`retry.rs`): none is scheduled that the door would refuse.
    let used = data
        .tasks
        .get(&before.task_id)
        .map_or(0, |task| task.retries_used);
    let retry = error.retryable
        && before.execution.retry_count < retry_policy.max_retries
        && before.execution.pending_tools.is_empty()
        && !attempt_has_open_gate(data, &before)
        && used < retry::RETRY_LIMIT
        && retry::escalation(data, &before.task_id).is_none();
    let target = data.runs[&before.run_id].coordinator_chat_key.clone();
    let attempt = data.attempts.get_mut(id).unwrap();
    attempt.status = AttemptStatus::Failed;
    attempt.finished_at = Some(now);
    attempt.updated_at = now;
    attempt.summary = Some(error.message.clone());
    let execution = &mut attempt.execution;
    execution.state = match error.kind.as_str() {
        "capacity" | "quota" => ExecutionState::CapacityBlocked,
        "disconnected" => ExecutionState::Disconnected,
        _ => ExecutionState::Failed,
    };
    execution.last_activity_at = Some(now);
    execution.current_operation = None;
    execution.latest_error = Some(error.clone());
    execution.next_retry_at = retry.then(|| now + retry_policy.delay(execution.retry_count));
    execution.retry_model = retry
        .then(|| retry_policy.fallback_model.clone().or(before.model.clone()))
        .flatten();
    let recovery = execution.next_retry_at.map(|at| format!("Host retry scheduled at {at} using {}: automatic retry {} of {} for this task. The same workspace will be reused. Nothing is needed from you for it.", execution.retry_model.as_deref().unwrap_or("the assigned model"), used + 1, retry::RETRY_LIMIT))
        .unwrap_or_else(|| "No host retry is scheduled. The workspace is preserved.".into());
    let task = data.tasks.get_mut(&before.task_id).unwrap();
    task.status = if retry {
        TaskStatus::Blocked
    } else {
        TaskStatus::Failed
    };
    task.result = Some(error.message.clone());
    task.updated_at = now;
    if let Some(ws) = &mut task.workspace {
        if ws.state != workspaces::WorkspaceState::Preparing {
            ws.state = workspaces::WorkspaceState::Retained;
        }
    }
    for gate in data
        .gates
        .values_mut()
        .filter(|g| g.task_id.as_deref() == Some(&before.task_id) && g.status == GateStatus::Open)
    {
        gate.close(GateStatus::Cancelled, now);
    }
    let expected = retry::expectation(data, &before.task_id, now);
    inbox::enqueue(data, &before.run_id, &before.worker_chat_key, &target, format!("execution-failed:{id}"), &error.kind,
        format!("Host detected {} for task {} (attempt {}).\n\n{}\n\n{}\nRead orchestration_snapshot. This attempt is failed and is not active work.{expected}", error.kind, before.task_id, id, error.message, recovery));
    // A peer request that failed for good: the worker that asked hears it.
    if !retry {
        if let Some(task) = data.tasks.get(&before.task_id).cloned() {
            peer_request::tell_requester(
                data,
                &task,
                format!("peer-report:{id}"),
                &format!("ended as failed. {}", error.message),
            );
        }
    }
    recompute_run(data, &before.run_id);
    true
}

impl OrchestrationStore {
    /// App-server drops streaming deltas from the transcript, but they still
    /// prove activity. Tool output must not imply a model retry succeeded.
    pub(crate) fn observe_codex_activity(&self, key: &str, event: &Value) -> Result<(), String> {
        let method = event["method"].as_str().unwrap_or_default();
        if !method.starts_with("item/") {
            return Ok(());
        }
        if method.ends_with("/delta") {
            self.observe_worker_event(key, &json!({"type":"model.activity"}))
        } else if method.ends_with("outputDelta") || method.ends_with("/progress") {
            self.observe_worker_event(key, &json!({"type":"activity"}))
        } else {
            Ok(())
        }
    }

    /// Ignore ordinary chats without cloning or persisting the orchestration ledger.
    pub(super) fn observed_attempt(&self, key: &str) -> Option<Attempt> {
        let inner = self.inner.lock().ok()?;
        inner
            .data
            .attempts
            .values()
            .find(|a| a.worker_chat_key == key && attempt_is_unsettled(&inner.data, a))
            .cloned()
    }

    fn observed_attempts(&self, key: &str) -> Vec<Attempt> {
        let Ok(inner) = self.inner.lock() else {
            return Vec::new();
        };
        inner
            .data
            .attempts
            .values()
            .filter(|a| a.worker_chat_key == key && attempt_is_unsettled(&inner.data, a))
            .cloned()
            .collect()
    }

    pub(crate) fn observe_worker_event(&self, key: &str, event: &Value) -> Result<(), String> {
        self.observe_worker_turn_event(key, event, false)
    }

    /// [`Self::observe_worker_event`] for a line of the worker's own stream,
    /// where `interrupted` says the host cut the turn it belongs to
    /// (`ChatManager::unwinding`): that turn's full stop is then a turn cut
    /// short, and the attempt stays active for the message behind it.
    pub(crate) fn observe_worker_turn_event(
        &self,
        key: &str,
        event: &Value,
        interrupted: bool,
    ) -> Result<(), String> {
        for before in self.observed_attempts(key) {
            self.observe_attempt_turn_event(key, before, event, interrupted)?;
        }
        Ok(())
    }

    fn observe_attempt_turn_event(
        &self,
        key: &str,
        before: Attempt,
        event: &Value,
        interrupted: bool,
    ) -> Result<(), String> {
        let now = now_ms();
        let observations = observe(event, now, interrupted);
        // Streaming deltas are activity, never progress. Persist at most once a
        // second unless an operation or failure changed.
        if observations.iter().all(|o| {
            matches!(o, Observation::Activity)
                || (matches!(o, Observation::ModelActivity)
                    && before.execution.provider_retry_started_at.is_none()
                    && matches!(
                        before.execution.state,
                        ExecutionState::Executing
                            | ExecutionState::Stalled
                            | ExecutionState::WaitingTool
                    ))
        }) && before
            .execution
            .last_activity_at
            .is_some_and(|at| now - at < 1_000)
        {
            return Ok(());
        }
        let touched = match self.observe_in_place(key, &before, observations, now)? {
            Ok(touched) => touched,
            Err(observations) => {
                self.mutate(|data| apply_observations(data, key, &before, observations, now))?
            }
        };
        match touched {
            Touched::Nothing => {}
            Touched::Ledger => announce(&before.run_id, "worker_execution"),
            // The commonest change by far — every tool start and end of every
            // worker. It rides in the event, so an open tab patches one attempt
            // instead of refetching the whole ledger.
            Touched::Execution(execution) => crate::bus::emit(
                "orchestration-changed",
                json!({ "runId": before.run_id, "change": "worker_execution", "attemptId": before.id, "execution": execution }),
            ),
        }
        Ok(())
    }

    /// Apply what a worker's stream showed to the ledger in memory, with no
    /// save, when it can change nothing but the attempt's `execution`: its
    /// activity and progress stamps, its pending tools, its current
    /// operation and the Executing / WaitingTool / AwaitingReport flips.
    /// Every tool start and end of every worker was a clone of the whole
    /// ledger and a save of it (7.6 MB, 55 times in 45 seconds with two
    /// workers). `Err` hands the observations back for `mutate`: a provider
    /// error (it fails the attempt or queues the coordinator a notice), a
    /// new turn that clears a proposed report, and a run whose records are
    /// in a cold file (only `mutate` notes those as changed, `cold.rs`).
    ///
    /// The change is made under the ledger's lock, whole, in the one
    /// `Stored` every reader takes under that lock, so no reader sees part
    /// of it; it adds and removes no attempt and moves no worker's chat key,
    /// so `worker_chats` (`publish_data`) is already right. The scheduling
    /// payload reads no execution, so `scheduling_changed` is not asked.
    ///
    /// It reaches the file with the next save of anything (each is the
    /// whole ledger), or from the owed-save sweep once it has waited
    /// `TELEMETRY_SAVE_EVERY`, or as the server stops (`settle_all`). A
    /// crash loses at most that long of it, and loses nothing a decision
    /// reads back: every attempt this path touches is unsettled, and a load
    /// fails every unsettled attempt as disconnected
    /// (`recover_interrupted_workers`), overwriting its state, operation,
    /// error and retry time. What can be older on such an attempt is
    /// history: its activity and progress stamps, `last_progress` (which a
    /// new attempt's brief quotes as the last observed progress), and its
    /// pending tools and `last_allowed_tool_started_at`, which are read only
    /// while an attempt is live (`monitor_workers_with`, `Look`,
    /// `outage_notice_useful`). `retry_count` and `next_retry_at` are not
    /// set here at all.
    fn observe_in_place(
        &self,
        key: &str,
        before: &Attempt,
        observations: Vec<Observation>,
        now: i64,
    ) -> Result<Result<Touched, Vec<Observation>>, String> {
        let mut inner = self.inner.lock().map_err(|e| e.to_string())?;
        if let Some(error) = &inner.load_error {
            return Err(error.clone());
        }
        let in_place = inner
            .data
            .attempts
            .get(&before.id)
            .is_none_or(|attempt| execution_only(attempt, &observations))
            && !self
                .cold
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .holds(&before.run_id);
        if !in_place {
            return Ok(Err(observations));
        }
        let touched = apply_observations(&mut inner.data, key, before, observations, now)?;
        match touched {
            Touched::Nothing => {}
            Touched::Execution(_) => {
                inner
                    .telemetry_since
                    .get_or_insert_with(std::time::Instant::now);
            }
            // `execution_only` rules this out. Were it reached, the sweep
            // would still write it within two seconds.
            Touched::Ledger => inner.owed = true,
        }
        Ok(Ok(touched))
    }
}

/// Whether `apply_observations` can change no more of the ledger than this
/// attempt's `execution`: no provider error, and no new turn over a proposed
/// report not yet confirmed, which it clears.
fn execution_only(attempt: &Attempt, observations: &[Observation]) -> bool {
    let clears_report = attempt
        .proposed_report
        .as_ref()
        .is_some_and(|p| p.confirmed_at.is_none())
        && observations
            .iter()
            .any(|o| matches!(o, Observation::Executing));
    !clears_report
        && !observations
            .iter()
            .any(|o| matches!(o, Observation::Error(..)))
}

/// What a worker's stream showed, applied to `data`: in place under the
/// ledger's lock (`observe_in_place`) or to `mutate`'s copy.
fn apply_observations(
    data: &mut Stored,
    key: &str,
    before: &Attempt,
    observations: Vec<Observation>,
    now: i64,
) -> Result<Touched, String> {
    let Some(current) = data.attempts.get(&before.id) else {
        return Ok(Touched::Nothing);
    };
    if !attempt_is_unsettled(data, current) {
        return Ok(Touched::Nothing);
    }
    let mut ledger = false;
    for observation in observations {
        if let Observation::Error(error, false) = observation {
            return Ok(if fail(data, &before.id, error, now) {
                Touched::Ledger
            } else {
                Touched::Nothing
            });
        }
        let attempt = data.attempts.get_mut(&before.id).unwrap();
        // A new turn: whatever it says replaces the words held from
        // the last one, so they can no longer be confirmed.
        if matches!(observation, Observation::Executing)
            && attempt
                .proposed_report
                .as_ref()
                .is_some_and(|p| p.confirmed_at.is_none())
        {
            attempt.proposed_report = None;
            ledger = true;
        }
        let e = &mut attempt.execution;
        e.last_activity_at = Some(now);
        match observation {
            Observation::Error(error, true) => {
                e.state = if error.kind == "capacity" {
                    ExecutionState::CapacityBlocked
                } else {
                    ExecutionState::Retrying
                };
                e.current_operation = Some("Provider is retrying the request".into());
                let episode = *e.provider_retry_started_at.get_or_insert(now);
                e.latest_error = Some(error.clone());
                let target = data.runs[&before.run_id].coordinator_chat_key.clone();
                inbox::enqueue(data, &before.run_id, key, &target, format!("provider-retry:{}:{episode}", before.id), &error.kind,
                            format!("Provider retry for task {} (attempt {}): {}. Execution is waiting for the provider, not making progress. Read orchestration_snapshot.", before.task_id, before.id, error.message));
                ledger = true;
                continue;
            }
            Observation::ToolStart(id, name) => {
                e.last_progress_at = Some(now);
                e.last_progress = Some(format!("Started {name}"));
                e.pending_tool_started_at.insert(id.clone(), now);
                e.pending_tools.insert(id, name);
            }
            Observation::ToolEnd(id, summary) => {
                let name = e.pending_tools.remove(&id);
                let started = e.pending_tool_started_at.remove(&id);
                // Other paths clear `pending_tools`; keep the two in step.
                let pending = &e.pending_tools;
                e.pending_tool_started_at
                    .retain(|id, _| pending.contains_key(id));
                if let (Some(name), Some(started)) = (name, started) {
                    if !crate::safety_block::was_refused(&id) && !name.starts_with("mcp__octiq__") {
                        e.last_allowed_tool_started_at = Some(
                            e.last_allowed_tool_started_at
                                .map_or(started, |at| at.max(started)),
                        );
                    }
                }
                e.last_progress_at = Some(now);
                e.last_progress = Some(summary);
            }
            Observation::Progress(summary) => {
                e.last_progress_at = Some(now);
                e.last_progress = Some(summary);
            }
            Observation::Waiting(operation) => {
                e.provider_retry_started_at = None;
                e.state = ExecutionState::WaitingTool;
                e.current_operation = Some(operation);
                continue;
            }
            Observation::TurnEnded => {
                e.provider_retry_started_at = None;
                if attempt.status == AttemptStatus::Blocked {
                    continue;
                }
                if crate::safety_block::awaits_decision(key) {
                    e.state = ExecutionState::WaitingTool;
                    e.current_operation = Some("Waiting for safety approval".into());
                } else {
                    e.state = ExecutionState::AwaitingReport;
                    e.current_operation = Some("Turn ended without a worker report".into());
                }
                continue;
            }
            Observation::TurnCut => {
                e.provider_retry_started_at = None;
                // The provider cancelled whatever the turn was
                // running; a call left here would name a tool nothing
                // is running through every turn after it.
                e.pending_tools.clear();
                let pending = &e.pending_tools;
                e.pending_tool_started_at
                    .retain(|id, _| pending.contains_key(id));
                if attempt.status == AttemptStatus::Blocked {
                    continue;
                }
                e.state = ExecutionState::AwaitingReport;
                e.current_operation = Some("Turn interrupted; waiting for its next message".into());
                continue;
            }
            Observation::Activity => continue,
            Observation::ModelActivity => {
                e.provider_retry_started_at = None;
                // Token streaming proves provider recovery, but does
                // not claim meaningful progress or clear a stall.
                if e.state == ExecutionState::Stalled {
                    continue;
                }
            }
            Observation::Executing => {}
            Observation::Error(_, false) => unreachable!(),
        }
        e.provider_retry_started_at = None;
        e.stalled_at = None;
        if attempt.status != AttemptStatus::Blocked {
            e.state = if e.pending_tools.is_empty() {
                ExecutionState::Executing
            } else {
                ExecutionState::WaitingTool
            };
            e.current_operation = Some(if e.pending_tools.is_empty() {
                "Requesting model response".into()
            } else {
                e.pending_tools
                    .values()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            });
        }
    }
    Ok(if ledger {
        Touched::Ledger
    } else {
        Touched::Execution(data.attempts[&before.id].execution.clone())
    })
}

impl OrchestrationStore {
    pub(crate) fn observe_worker_output(&self, key: &str, text: &str) -> Result<(), String> {
        // Unstructured stdout/stderr is only failure evidence for explicit
        // provider messages. Tool failures and quoted assistant prose are not.
        let error = classify(text, now_ms());
        let lower = text.trim().to_ascii_lowercase();
        if error.retryable
            && (lower.starts_with("error:") || lower.starts_with("selected model is at capacity"))
            && !text.contains("tools::router")
            && !text.contains("tool_result")
        {
            self.observe_worker_event(key, &json!({"type":"error", "message": text}))?;
        }
        Ok(())
    }

    /// `last_words` is what the process left behind as it ended (see
    /// `agent_chat::last_words`), so the coordinator can tell a launch that
    /// can never work from a drop worth another attempt.
    pub(crate) fn worker_disconnected(
        &self,
        key: &str,
        last_words: Option<&str>,
    ) -> Result<(), String> {
        let attempts = self.observed_attempts(key);
        if attempts
            .iter()
            .any(|a| a.status == AttemptStatus::Blocked || a.proposed_report.is_some())
            || crate::safety_block::awaits_decision(key)
        {
            return Ok(());
        }
        for before in attempts {
            self.attempt_disconnected(key, before, last_words)?;
        }
        Ok(())
    }

    fn attempt_disconnected(
        &self,
        key: &str,
        before: Attempt,
        last_words: Option<&str>,
    ) -> Result<(), String> {
        // A one-shot provider may exit while a durable decision waits, and an
        // idle read-only worker's process may be reaped while its proposed
        // report waits for the coordinator: its work is done, not lost.
        if before.status == AttemptStatus::Blocked
            || crate::safety_block::awaits_decision(key)
            || before.proposed_report.is_some()
        {
            return Ok(());
        }
        let mut message = "Worker output disconnected before the attempt was reported.".to_string();
        if let Some(last_words) = last_words {
            message.push(' ');
            message.push_str(last_words);
        }
        let changed = self.mutate(|data| {
            Ok(fail(
                data,
                &before.id,
                ExecutionError {
                    kind: "disconnected".into(),
                    message: message.clone(),
                    at: now_ms(),
                    retryable: false,
                },
                now_ms(),
            ))
        })?;
        if changed {
            announce(&before.run_id, "worker_disconnected");
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn monitor_workers(&self, now: i64) -> Result<(), String> {
        self.monitor_workers_with(now, &|_| Vec::new())
    }

    /// `background` names the work a worker's chat left running in the
    /// background (`ChatManager::running_background`).
    ///
    /// Feedback 597f0e33 / 4c7f5647: a worker waiting on its own long test
    /// run wakes, reads the log, and ends its turn again; each wake reset the
    /// stall and the next quiet stretch raised another notice. While the same
    /// background work runs, its stall is told once, naming that work, and
    /// a hang is still reported, just not again for the same job.
    pub(super) fn monitor_workers_with(
        &self,
        now: i64,
        background: &dyn Fn(&str) -> Vec<(String, String)>,
    ) -> Result<(), String> {
        self.capture_native_decisions()?;
        let candidates: Vec<_> = {
            let inner = self.inner.lock().map_err(|e| e.to_string())?;
            if let Some(error) = &inner.load_error {
                return Err(error.clone());
            }
            inner
                .data
                .attempts
                .values()
                .filter(|a| matches!(a.status, AttemptStatus::Preparing | AttemptStatus::Running))
                .map(|attempt| {
                    let policy = inner
                        .data
                        .tasks
                        .get(&attempt.task_id)
                        .and_then(|task| task.worker.as_ref())
                        .and_then(|worker| worker.recovery.clone())
                        .unwrap_or_default();
                    (attempt.clone(), policy)
                })
                .collect()
        };
        for (before, p) in &candidates {
            // A proposed report is an idle worker waiting on its coordinator.
            if crate::safety_block::awaits_decision(&before.worker_chat_key)
                || before.proposed_report.is_some()
            {
                continue;
            }
            let e = &before.execution;
            let threshold = if e.state == ExecutionState::WaitingTool || !e.pending_tools.is_empty()
            {
                p.tool_stall_after_ms
            } else {
                p.stall_after_ms
            };
            if !e
                .provider_retry_started_at
                .is_some_and(|at| now - at >= p.max_delay_ms)
                && (e.stalled_at.is_some()
                    || now - e.last_progress_at.unwrap_or(before.created_at) < threshold)
            {
                continue;
            }
            let jobs = background(&before.worker_chat_key);
            let changed = self.mutate(|data| {
                let current = &data.attempts[&before.id];
                if !matches!(current.status, AttemptStatus::Preparing | AttemptStatus::Running) { return Ok(false); }
                let p = policy(data, current);
                // Provider-owned retry loops also get a finite time budget.
                if current.execution.provider_retry_started_at.is_some_and(|at| now - at >= p.max_delay_ms) {
                    let error = current.execution.latest_error.clone().unwrap();
                    return Ok(fail(data, &before.id, error, now));
                }
                let e = &current.execution;
                let threshold = if e.state == ExecutionState::WaitingTool || !e.pending_tools.is_empty() { p.tool_stall_after_ms } else { p.stall_after_ms };
                if e.stalled_at.is_some() || now - e.last_progress_at.unwrap_or(current.created_at) < threshold { return Ok(false); }
                let attempt = data.attempts.get_mut(&before.id).unwrap();
                attempt.execution.state = ExecutionState::Stalled;
                attempt.execution.stalled_at = Some(now);
                let target = data.runs[&before.run_id].coordinator_chat_key.clone();
                let (source, waiting) = if jobs.is_empty() {
                    (format!("stalled:{}:{}", before.id, before.execution.last_activity_at.unwrap_or(0)), String::new())
                } else {
                    let ids: Vec<_> = jobs.iter().map(|(id, _)| id.as_str()).collect();
                    let names: Vec<_> = jobs.iter().map(|(_, d)| d.as_str()).collect();
                    (format!("stalled-background:{}:{}", before.id, ids.join(",")),
                     format!(" Its background work is still running: {}. This is said once per background job; check its output before interrupting.", names.join("; ")))
                };
                inbox::enqueue(data, &before.run_id, &before.worker_chat_key, &target, source, "stalled",
                    format!("No meaningful worker progress for task {} (attempt {}) since {}. Last operation: {}.{waiting} Work may still be executing; inspect before interrupting. The host has not replayed any tool.", before.task_id, before.id, before.execution.last_progress_at.unwrap_or(before.created_at), before.execution.current_operation.as_deref().unwrap_or("unknown")));
                Ok(true)
            })?;
            if changed {
                announce(&before.run_id, "worker_stalled");
            }
        }
        Ok(())
    }

    /// Errors retain their immediate stop. Other terminal attempts give back
    /// their process after the closing provider turn, without a 5m idle wait.
    /// Read only live candidates and release the ledger before any chat lock.
    /// This pass saves nothing, including while the profile folder is away.
    pub(crate) fn stop_ended_workers(&self, chats: &ChatManager) {
        let live = chats.process_keys();
        let Ok(inner) = self.inner.lock() else {
            return;
        };
        let launching: BTreeSet<_> = inner
            .data
            .worker_processes
            .iter()
            .filter(|(_, lease)| lease.launching)
            .map(|(key, _)| key.clone())
            .collect();
        let leases: Vec<_> = inner
            .data
            .worker_processes
            .iter()
            .filter(|(_, lease)| !lease.launching)
            .map(|(key, lease)| (key.clone(), lease.run_id.clone()))
            .collect();
        let mut ended: BTreeMap<String, bool> = inner
            .data
            .attempts
            .values()
            .filter(|a| {
                live.contains(&a.worker_chat_key)
                    && !launching.contains(&a.worker_chat_key)
                    && !attempt_is_unsettled(&inner.data, a)
                    && !inner.data.attempts.values().any(|other| {
                        other.worker_chat_key == a.worker_chat_key
                            && attempt_is_unsettled(&inner.data, other)
                    })
            })
            .map(|a| {
                (
                    a.worker_chat_key.clone(),
                    (a.status == AttemptStatus::Failed && a.execution.latest_error.is_some())
                        || inner.data.runs.get(&a.run_id).is_some_and(|r| {
                            matches!(r.status, RunStatus::Stopped | RunStatus::Closed)
                        }),
                )
            })
            .fold(BTreeMap::new(), |mut workers, (key, force)| {
                workers
                    .entry(key)
                    .and_modify(|old| *old |= force)
                    .or_insert(force);
                workers
            });
        let batches: Vec<_> = inner
            .data
            .batches
            .iter()
            .filter(|b| b.status == batches::BatchStatus::Settled)
            .filter_map(|b| {
                inner
                    .data
                    .batch_launches
                    .get(&b.id)
                    .filter(|l| !l.launching && (l.started || live.contains(&l.worker_chat_key)))
                    .map(|l| (b.id.clone(), l.worker_chat_key.clone(), b.run_id.clone()))
            })
            .filter(|(_, key, _)| {
                !inner
                    .data
                    .attempts
                    .values()
                    .any(|a| a.worker_chat_key == *key && attempt_is_unsettled(&inner.data, a))
            })
            .collect();
        for (_, key, run) in &batches {
            // Invalid/no-claim launches have no task turn to preserve. Run
            // Stop also ends a worker regardless of its provider's busy bit.
            let force =
                !inner
                    .data
                    .attempts
                    .values()
                    .any(|a| a.worker_chat_key == *key)
                    || inner.data.runs.get(run).is_some_and(|r| {
                        matches!(r.status, RunStatus::Stopped | RunStatus::Closed)
                    });
            ended
                .entry(key.clone())
                .and_modify(|f| *f |= force)
                .or_insert(force);
        }
        for (key, run) in &leases {
            if inner
                .data
                .runs
                .get(run)
                .is_some_and(|r| matches!(r.status, RunStatus::Stopped | RunStatus::Closed))
            {
                ended.insert(key.clone(), true);
            }
        }
        drop(inner);
        let mut exited_keys = BTreeSet::new();
        for (key, force) in ended {
            if live.contains(&key) {
                let stopped = if force {
                    crate::agent_chat::chat_stop_impl(chats, key.clone())
                } else {
                    chats.reap_settled_worker(&key).map(|_| ())
                };
                if let Err(error) = stopped {
                    eprintln!("orchestration: could not stop the ended worker {key}: {error}");
                }
            }
            if chats.worker_process_ended(&key) {
                exited_keys.insert(key);
            }
        }
        // Natural exit or an earlier server-side kill can have removed the
        // session already. Recheck every lease, even for an active attempt.
        for (key, _) in leases {
            if chats.worker_process_ended(&key) {
                exited_keys.insert(key);
            }
        }
        // Keep the process lease through the actual stop, including while a
        // closing turn is still busy. No chat lock is taken under the ledger.
        let exited: BTreeSet<_> = batches
            .into_iter()
            .filter(|(_, key, _)| exited_keys.contains(key))
            .map(|(id, _, _)| id)
            .collect();
        if !exited_keys.is_empty() {
            if let Ok(mut inner) = self.inner.lock() {
                inner
                    .data
                    .worker_processes
                    .retain(|key, lease| lease.launching || !exited_keys.contains(key));
                for id in exited {
                    if let Some(launch) = inner.data.batch_launches.get_mut(&id) {
                        if !launch.launching {
                            launch.started = false;
                        }
                    }
                }
            }
            self.scheduling_changed();
        }
    }

    pub(super) fn recover_due_workers(
        &self,
        chats: Arc<ChatManager>,
        workspaces: &WorkspaceState,
        now: i64,
    ) -> Result<(), String> {
        // First, and read from memory: the rest of this pass writes the
        // ledger, and with the profile folder away its first write ended
        // the pass before the stop below was reached. A provider whose
        // attempt has ended (a terminal error, its time limit) is stopped
        // whether or not anything can be saved.
        self.stop_ended_workers(&chats);
        self.monitor_workers_with(now, &|key| chats.running_background(key))?;
        let wanted: BTreeSet<_> = {
            let inner = self.inner.lock().map_err(|e| e.to_string())?;
            if let Some(error) = &inner.load_error {
                return Err(error.clone());
            }
            inner
                .data
                .attempts
                .values()
                .filter(|attempt| {
                    attempt.status == AttemptStatus::Running
                        || (attempt.status == AttemptStatus::Failed
                            && attempt.execution.latest_error.is_some()
                            && attempt.execution.next_retry_at.is_some_and(|at| at <= now)
                            && inner.data.tasks.get(&attempt.task_id).is_some_and(|task| {
                                task.active_attempt_id.as_deref() == Some(&attempt.id)
                            })
                            && inner
                                .data
                                .runs
                                .get(&attempt.run_id)
                                .is_some_and(|run| run.status != RunStatus::Stopped))
                })
                .map(|attempt| attempt.run_id.clone())
                .collect()
        };
        if wanted.is_empty() {
            return Ok(());
        }
        let snapshot = self.snapshot_in(None, Some(&wanted), false)?;
        for attempt in snapshot
            .attempts
            .iter()
            .filter(|a| a.status == AttemptStatus::Running)
        {
            if !chats.has_process(&attempt.worker_chat_key)
                && now
                    - attempt
                        .execution
                        .last_activity_at
                        .unwrap_or(attempt.created_at)
                    > 30_000
            {
                self.worker_disconnected(&attempt.worker_chat_key, None)?;
            }
        }
        for attempt in snapshot
            .attempts
            .iter()
            .filter(|a| a.status == AttemptStatus::Failed && a.execution.latest_error.is_some())
        {
            // Stop any provider still alive after a terminal error before it
            // can execute further tools. Retries transfer the existing lease.
            if chats.has_process(&attempt.worker_chat_key) {
                crate::agent_chat::chat_stop_impl(&chats, attempt.worker_chat_key.clone())?;
            }
            let Some(run) = snapshot
                .runs
                .iter()
                .find(|r| r.id == attempt.run_id && r.status != RunStatus::Stopped)
            else {
                continue;
            };
            if !attempt.execution.next_retry_at.is_some_and(|at| at <= now)
                || !snapshot
                    .tasks
                    .iter()
                    .any(|t| t.active_attempt_id.as_deref() == Some(&attempt.id))
            {
                continue;
            }
            // The plan is back with the person (a peer request, a new task).
            // A task they had already approved recovers as usual. One whose
            // own approval is still owed (it changed hands after failing, or
            // depends on work they have not approved) keeps its retry and
            // waits with it: refusing the start would drop the retry and
            // leave the task failed for a reason that was never its own.
            let find = |id: &str| snapshot.tasks.iter().find(|task| task.id == id);
            if find(&attempt.task_id)
                .is_some_and(|task| super::held_by_plan(run, task, &find).is_some())
            {
                self.hold_recovery(&attempt.id)?;
                continue;
            }
            if snapshot
                .gates
                .iter()
                .any(|g| g.run_id == run.id && g.holds_run() && g.status == GateStatus::Open)
            {
                continue;
            }
            {
                let settings = crate::scheduling::load()?;
                let inner = self.inner.lock().map_err(|e| e.to_string())?;
                if scheduling::require_host_slot(&inner.data, settings.host_cap).is_err()
                    || scheduling::run_live(&inner.data, &run.id, None)
                        >= usize::from(run.max_concurrent)
                {
                    continue;
                }
            }
            // Return through the approved/default settings; start_worker_for
            // alone chooses an available equivalent runtime after its gates.
            let canonical = snapshot
                .tasks
                .iter()
                .find(|t| t.id == attempt.task_id)
                .and_then(|task| automation::settings_for_task(run, task).ok().flatten());
            let quota = attempt
                .execution
                .latest_error
                .as_ref()
                .is_some_and(|e| crate::auto_resume::is_quota_message(&e.message))
                || attempt.execution.provider_origin.is_some();
            let launch = WorkerLaunch {
                task_id: attempt.task_id.clone(),
                agent: if quota {
                    canonical.as_ref().map_or(attempt.agent, |w| w.agent)
                } else {
                    attempt.agent
                },
                model: if quota {
                    canonical.as_ref().and_then(|w| w.model.clone())
                } else {
                    attempt
                        .execution
                        .retry_model
                        .clone()
                        .or(attempt.model.clone())
                },
                effort: if quota {
                    canonical.as_ref().and_then(|w| w.effort.clone())
                } else {
                    attempt.effort.clone()
                },
                access: attempt.access,
                // Recovery keeps the persisted or approved allocation.
                // Omission reuses a saved workspace; no allocation hint can
                // change an approved task's mode, branch or path.
                new_worktree: None,
                base_branch: String::new(),
            };
            if let Err(error) = self.start_worker_for(
                chats.clone(),
                workspaces,
                &run.coordinator_chat_key,
                launch,
                StartedBy::Recovery(&attempt.id),
            ) {
                if error.starts_with("QUEUED_FOR_SLOT")
                    || error.starts_with("Provider choice pending:")
                    || error.starts_with("Provider quota pending:")
                {
                    continue;
                }
                // A vanished project or invalid settings can fail before a
                // new reservation exists. Do not retry that forever either.
                let stopped = self.mutate(|data| {
                    if !data.tasks.get(&attempt.task_id).is_some_and(|t| t.active_attempt_id.as_deref() == Some(&attempt.id)) { return Ok(false); }
                    // The task's approval was withdrawn between the read
                    // above and this start: held, as above, not dropped.
                    let waits = data.runs.get(&run.id).zip(data.tasks.get(&attempt.task_id)).is_some_and(|(run, task)| {
                        super::held_by_plan(run, task, &|id| data.tasks.get(id)).is_some()
                    });
                    if waits {
                        hold(data, &attempt.id);
                        return Ok(false);
                    }
                    let current = data.attempts.get_mut(&attempt.id).unwrap();
                    if current.execution.next_retry_at.take().is_none() { return Ok(false); }
                    current.execution.current_operation = Some(format!("Recovery stopped: {}", bounded(&error)));
                    let failure = current.execution.latest_error.as_ref().map(|e| e.message.clone()).unwrap_or_default();
                    let task = data.tasks.get_mut(&attempt.task_id).unwrap();
                    task.status = TaskStatus::Failed;
                    let task = task.clone();
                    let expected = retry::expectation(data, &attempt.task_id, now);
                    inbox::enqueue(data, &run.id, &attempt.worker_chat_key, &run.coordinator_chat_key, format!("recovery-failed:{}", attempt.id), "provider", format!("Automatic recovery for task {} could not start: {}. The workspace is preserved. Inspect orchestration_snapshot before retrying.{expected}", attempt.task_id, bounded(&error)));
                    // A peer request that has now failed for good: the worker
                    // that asked hears it here, with what stopped the retry.
                    // `fail` said nothing to it while a retry was scheduled.
                    peer_request::tell_requester(
                        data,
                        &task,
                        format!("peer-report:{}", attempt.id),
                        &format!("ended as failed, and the host's automatic retry could not start.\n\nFailure: {failure}\nRetry: {}", bounded(&error)),
                    );
                    recompute_run(data, &run.id);
                    Ok(true)
                })?;
                if stopped {
                    announce(&run.id, "recovery_failed");
                }
            }
        }
        Ok(())
    }

    /// Keep a due recovery waiting while its task waits for the person's
    /// approval on the plan card (`held_by_plan`). Written and told once: a
    /// pass that finds it already held writes nothing.
    fn hold_recovery(&self, attempt_id: &str) -> Result<(), String> {
        {
            let inner = self.inner.lock().map_err(|error| error.to_string())?;
            if inner.load_error.is_some() || inner.data.attempts.get(attempt_id).is_none_or(held) {
                return Ok(());
            }
        }
        let run = self.mutate(|data| Ok(hold(data, attempt_id)))?;
        if let Some(run) = run {
            announce(&run, "worker_execution");
        }
        Ok(())
    }
}

/// What a held recovery's attempt shows while it waits (`hold`).
const RECOVERY_HELD: &str = "Recovery is waiting for the person's decision on the plan";

fn held(attempt: &Attempt) -> bool {
    attempt.execution.current_operation.as_deref() == Some(RECOVERY_HELD)
}

/// Mark a failed attempt's due recovery as waiting for its task's approval,
/// and tell the coordinator, once. Its `next_retry_at` is left alone: the
/// recovery runs on the first pass after the plan is decided. The run's id
/// when this wrote.
fn hold(data: &mut Stored, attempt_id: &str) -> Option<String> {
    let attempt = data.attempts.get_mut(attempt_id)?;
    if held(attempt) || attempt.execution.next_retry_at.is_none() {
        return None;
    }
    attempt.execution.current_operation = Some(RECOVERY_HELD.into());
    let attempt = attempt.clone();
    let target = data.runs.get(&attempt.run_id)?.coordinator_chat_key.clone();
    inbox::enqueue(data, &attempt.run_id, &attempt.worker_chat_key, &target, format!("recovery-held:{attempt_id}"), "provider",
        format!("Automatic recovery for task {} (attempt {attempt_id}) is due, but the task is waiting for the person's approval on the plan card, so it does not start yet. The retry is kept: the host starts it once the person has decided on the plan. Tasks they have already approved are not held. Nothing is needed from you for it.", attempt.task_id));
    Some(attempt.run_id)
}

#[cfg(test)]
mod tests;
