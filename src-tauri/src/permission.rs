//! Questions the agent is waiting on.
//!
//! `claude -p` cannot prompt. A permission it has not been granted is simply
//! denied, with no channel to ask down — so on its own, a chat client is a
//! choice between an agent that can do nothing and one that can do anything.
//!
//! This is the channel. The agent is started with `--permission-prompt-tool
//! stdio`, so when it wants approval it sends a `can_use_tool` control request
//! down its own stdout; `agent_chat` reads it and calls in here. This puts the
//! question on the event bus, waits for a person to answer it in the UI, and
//! hands the answer back as a `control_response`.
//!
//! **It runs last, and that is the point.** This was a PreToolUse hook until
//! 2026-08-21, and a hook is the FIRST step of the permission chain: before the
//! deny rules, before the allow rules, before `--permission-mode`. So it had to
//! answer for every call, including the ones the chain was about to allow by
//! itself, and it could not tell those apart. It grew a list of safe programs
//! and a memory of past answers trying to — a second, worse copy of what Claude
//! and the user's own settings.json already do — and it still asked about
//! `Read`. Worse, its verdict landed before the allow rules were read, so a
//! `Bash(git commit:*)` the user had written never counted.
//!
//! Now the chain decides and only escalates what a person must answer. `auto`
//! is as quiet here as it is in a terminal.
//!
//! Two rules shape everything below:
//!
//!   * **Never block on nobody.** With no browser attached, the answer comes
//!     back immediately. A background run must not stall on a question no one
//!     can see.
//!   * **Silence is not consent.** If someone is watching but does not answer
//!     in time, the answer is `Deny`. The agent carries on and says it could
//!     not do the thing, which is recoverable; the alternative is not.
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;

/// How long a watching user has to answer before the tool call is refused.
///
/// Long enough to pick up a phone, short enough that a forgotten question does
/// not hold a turn open indefinitely.
pub const ANSWER_TIMEOUT: Duration = Duration::from_secs(180);

/// The reason a card nobody answered in time is refused with. Named, because
/// `outcome::of_permission` tells an expiry from a refusal by it.
pub const TIMED_OUT: &str = "nobody answered in time";
/// The reason a card the person answered with Deny is refused with.
pub const DENIED: &str = "you denied it";

/// Host bookkeeping and tools whose own host approval remains authoritative.
/// One list drives Claude's allow rules, its plan-mode exception, Codex's
/// per-tool configuration. Actual elicitations still require a card. Starting work or
/// widening a boundary is deliberately absent (even if the hook gates it too).
/// `agent_update` and `agent_update_many` raise their own card for every change
/// but one: model and effort alone are saved without one (`team_tools`), except
/// in a weekly review chat (`review_proposals`).
pub const HOST_BOOKKEEPING: &[&str] = &[
    "vault_agent_memory_append",
    "vault_agent_memory_read",
    "vault_agent_memory_lessons",
    "vault_agent_memory_archive",
    "skill_propose",
    "task_status",
    "orchestration_worker_report",
    "orchestration_batch_claim",
    "orchestration_message_send",
    "orchestration_gate_create",
    "orchestration_snapshot",
    "orchestration_destinations",
    "worker_servers_available",
    "orchestration_peer_ask",
    "orchestration_peer_request",
    "set_chat_title",
    // A chat's own one-shot turns: no card, and only ever for the caller.
    "schedule_turn",
    "schedule_list",
    "schedule_cancel",
    // Reads the project's chats; messages them only through its own card.
    "chats_list",
    "chats_send",
    "ask_user",
    "feedback_submit",
    "feedback_update",
    "feedback_list",
    "feedback_get",
    "search_conversations",
    "read_conversation",
    "pin_file",
    "handover",
    "handover_ask",
    "handover_outcome",
    "agent_list",
    "agent_register",
    "agent_update",
    "agent_update_many",
    "agent_delete",
    "agent_policy_update",
    "team_create",
    "team_update",
    "request_access",
    "orchestration_workspace_cleanup_request",
    "vault_info",
    "vault_list",
    "vault_search",
    "vault_read",
    "vault_receipt",
];

pub fn host_bookkeeping(tool: &str) -> bool {
    tool.strip_prefix("mcp__octiq__")
        .is_some_and(|name| HOST_BOOKKEEPING.contains(&name))
}

/// What the user said.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Allow,
    Deny,
    /// No opinion — behave as though this hook were not installed.
    Abstain,
}

impl Decision {
    fn as_str(self) -> &'static str {
        match self {
            Decision::Allow => "allow",
            Decision::Deny => "deny",
            Decision::Abstain => "abstain",
        }
    }
}

/// What the hook tells us, and what the UI needs to draw the question.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    /// Host-stamped provider for native confirmation cards. Never trusted from a hook.
    #[serde(default, skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub provider: Option<crate::agent_provider::AgentKind>,
    /// Which chat asked — the key OctiqFlow gave the agent process.
    pub chat_key: Option<String>,
    pub session_id: Option<String>,
    pub tool_name: Option<String>,
    /// The tool's own arguments, passed through untouched so the UI can show
    /// the file and its contents rather than just a tool name.
    pub tool_input: Option<serde_json::Value>,
    /// Matches the tool block already in the transcript, so the question can be
    /// attached to the exact call that raised it.
    pub tool_use_id: Option<String>,
    pub cwd: Option<String>,
    /// The level the hook was STARTED with, from `OCTIQ_ACCESS`. Reported, not
    /// obeyed: it is only the fallback for a chat this server has no live
    /// record of. See `current_access`.
    pub access: Option<String>,
    /// A question the HOST raises about one particular change (`team_tools`):
    /// it is answered once, never with "Always", and an earlier "Always" does
    /// not answer it. Set by the host only; a hook body cannot.
    #[serde(
        default,
        skip_deserializing,
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub once: bool,
    /// How long the person has to answer when it is not `ANSWER_TIMEOUT`,
    /// for a caller that cannot wait as long. Set by the host only, and drawn
    /// on the card so its deadline is the real one.
    #[serde(default, skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub answer_within_secs: Option<u64>,
    /// A card the host keeps on disk until the person answers it
    /// (`review_proposals`): no deadline, and no tool call waits on it. Said to
    /// the page so it keeps the card when its answer could not be taken.
    #[serde(
        default,
        skip_deserializing,
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub durable: bool,
    /// Everything the write will be made from, the parts the card does not
    /// draw included. A card answered later is applied only while this still
    /// comes out the same. Set by the host, kept off the wire.
    #[serde(skip)]
    pub basis: String,
    /// The agents a roster change is about, for the same later check of who
    /// has authority over them.
    #[serde(skip)]
    pub targets: Vec<String>,
}

/// One line naming what is being asked for: the tool, and the path when it
/// names one. The Rust half of `askSummary` in `PermissionAsk.tsx`, kept in
/// step with it so a banner reads the same whichever route raised it.
fn tool_summary(request: &Request) -> String {
    let tool = request.tool_name.as_deref().unwrap_or("A tool");
    let path = request.tool_input.as_ref().and_then(|input| {
        ["file_path", "filePath", "path", "notebook_path"]
            .iter()
            .find_map(|key| input.get(key).and_then(|v| v.as_str()))
            .filter(|s| !s.is_empty())
    });
    match path {
        Some(path) => format!("{tool} — {path}"),
        None => tool.to_string(),
    }
}

/// The question as it goes out to the UI.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Asked {
    id: String,
    #[serde(flatten)]
    pub(crate) request: Request,
}

impl Asked {
    /// A card that is not held here: one `review_proposals` draws from disk.
    pub(crate) fn of(id: String, request: Request) -> Self {
        Self { id, request }
    }
}

/// The answer, as it goes back to the hook.
#[derive(Debug, Clone, Serialize)]
pub struct Answer {
    pub decision: &'static str,
    pub reason: String,
}

/// One question, and what answering it "always" would mean.
struct Waiting {
    tx: oneshot::Sender<Decision>,
    /// Chat key and signature. None when there is nothing to key a grant by —
    /// a call with no chat behind it has no "this chat" to be scoped to.
    remember: Option<(String, String)>,
    /// The question as the UI was shown it, kept so it can be shown again. See
    /// `pending`.
    asked: Asked,
}

/// Questions waiting on a person, by id.
static PENDING: Mutex<Option<HashMap<String, Waiting>>> = Mutex::new(None);

fn with_pending<T>(f: impl FnOnce(&mut HashMap<String, Waiting>) -> T) -> T {
    let mut guard = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(HashMap::new))
}

/// Every permission still waiting on a person.
///
/// A browser asks for this the moment it connects. Until it could, a reload
/// during a permission prompt lost the prompt for good: the card was only ever
/// in the page's memory, the agent went on waiting three minutes for it, and
/// the chat sat there looking broken.
pub fn pending() -> Vec<Asked> {
    with_pending(|p| p.values().map(|w| w.asked.clone()).collect())
}

/// The questions from this chat still waiting on the person, one entry per
/// card: the id of the tool call the card asks about (`Request::tool_use_id`),
/// or `None` when the question named no call. The agent is parked on THAT
/// call; a card says nothing about any other call of the same turn.
pub(crate) fn awaited_calls(chat_key: &str) -> Vec<Option<String>> {
    with_pending(|p| {
        p.values()
            .filter(|w| w.asked.request.chat_key.as_deref() == Some(chat_key))
            .map(|w| w.asked.request.tool_use_id.clone())
            .collect()
    })
}

/// Grants made with "Always", as `chat key` + NUL + `signature`.
///
/// Per CHAT, not per machine and not for ever: the answer to "may you run
/// pnpm here" is one somebody gave about this piece of work. `forget_chat`
/// drops them when the chat is stopped.
static REMEMBERED: Mutex<Option<HashSet<String>>> = Mutex::new(None);

fn with_remembered<T>(f: impl FnOnce(&mut HashSet<String>) -> T) -> T {
    let mut guard = REMEMBERED.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(HashSet::new))
}

fn remembered_key(chat: &str, signature: &str) -> String {
    format!("{chat}\u{0}{signature}")
}

/// Drop every grant made in one chat. Called when the chat is stopped: a grant
/// that outlived the work it was given for would be a permission nobody
/// remembers giving.
pub fn forget_chat(chat_key: &str) {
    let prefix = format!("{chat_key}\u{0}");
    with_remembered(|r| r.retain(|k| !k.starts_with(&prefix)));
}

/// What "Always" remembers about a call.
///
/// A SIMPLE shell line is remembered by the program it runs: `pnpm test` and
/// `pnpm build` are the same grant to the person tapping the button, and a key
/// made of the exact string would ask again for every argument.
///
/// A COMPOUND line is remembered whole. `cd /tmp && printf …` reduces to the
/// program `cd`, and a grant on `cd` would wave through `cd /tmp && rm -rf x` —
/// the program at the front of a chain says nothing about the rest of it. An
/// exact key means the same line never asks twice and a different one still
/// does, which is the honest answer for a line doing several things at once.
///
/// Everything else is remembered by tool name.
fn signature(request: &Request) -> Option<String> {
    let tool = request.tool_name.as_deref()?.to_ascii_lowercase();
    if tool == "bash" {
        let command = request
            .tool_input
            .as_ref()
            .and_then(|i| i.get("command"))
            .and_then(serde_json::Value::as_str)?;
        return Some(match command_head(command) {
            Some(head) => format!("bash:{head}"),
            None => format!("bash!{}", command.trim()),
        });
    }
    Some(format!("tool:{tool}"))
}

/// The name of the program a shell line runs, with its subcommand where the
/// program alone says nothing — or None when the line is not one command.
///
/// Mirrors `commandHead` in web/src/lib/toolGroups, with one addition it does
/// not need: that one is labelling a tool card, where naming the first program
/// of a chain is merely imprecise. Here the answer becomes a PERMISSION, and
/// naming the first program of a chain would grant the rest of it.
fn command_head(command: &str) -> Option<String> {
    if command.contains(['&', '|', ';', '<', '>', '$', '`', '(', ')', '\n', '\r']) {
        return None;
    }
    const SUBCOMMAND: [&str; 8] = ["git", "gh", "pnpm", "npm", "npx", "yarn", "cargo", "docker"];
    let words: Vec<&str> = command.split_whitespace().collect();
    let start = words
        .iter()
        .position(|w| !is_env_assignment(w))
        .unwrap_or(words.len());
    let first = words.get(start)?;
    let head = first.rsplit('/').next().unwrap_or(first);
    Some(match words.get(start + 1) {
        Some(next) if SUBCOMMAND.contains(&head) && !next.starts_with('-') => {
            format!("{head} {next}")
        }
        _ => head.to_string(),
    })
}

fn is_env_assignment(word: &str) -> bool {
    match word.split_once('=') {
        Some((name, _)) => {
            !name.is_empty()
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !name.starts_with(|c: char| c.is_ascii_digit())
        }
        None => false,
    }
}

/// The chat and signature an "Always" for this question is kept under, and
/// looked up by. A one-off question has nothing to keep and nothing kept
/// answers it.
fn grant_key(request: &Request) -> Option<(String, String)> {
    if request.once {
        return None;
    }
    request.chat_key.clone().zip(signature(request))
}

/// A cancelled provider request drops its pending permission card as well.
/// The normal answer path removes it first; Drop then has nothing to do.
struct PendingCard(String);

impl Drop for PendingCard {
    fn drop(&mut self) {
        if with_pending(|p| p.remove(&self.0)).is_some() {
            crate::bus::emit("permission-expired", serde_json::json!({ "id": self.0 }));
        }
    }
}

/// Ask, and wait for an answer.
pub async fn ask(request: Request) -> Answer {
    // Nothing is second-guessed here any more.
    //
    // This used to run FIRST in the permission chain, as a PreToolUse hook, so
    // it had to answer for every call — including the ones the chain was about
    // to allow by itself. To do that it grew a list of safe programs, a rule
    // about shell metacharacters and a memory of what had been permitted: a
    // second, worse copy of what Claude and the user's own settings.json
    // already do. Worse still, it answered BEFORE the allow rules were read, so
    // a `Bash(git commit:*)` the user had written stopped counting.
    //
    // It runs LAST now, over `--permission-prompt-tool stdio`: the deny rules,
    // the allow rules and the mode have each had their say, and a question only
    // arrives because the chain decided a person has to answer it. Which is why
    // 143 lines of judgement could go — every question that gets here is one
    // worth asking.

    // A worktree of the agent's own is never the person's to allow from a
    // card: it is refused before a kept grant or a question (`worktree_guard`).
    // What a worker holds is refused the same way (`write_guard`).
    let guard = request.chat_key.as_deref().map(crate::write_guard::base);
    if let Some(reason) = request.tool_name.as_deref().and_then(|tool| {
        crate::write_guard::check(
            guard.as_deref(),
            request.cwd.as_deref().unwrap_or_default(),
            tool,
            request.tool_input.as_ref()?,
        )
    }) {
        return Answer {
            decision: Decision::Deny.as_str(),
            reason,
        };
    }

    // Already answered, with "Always", in this chat. This one IS an allow: it
    // is not an absence of opinion, it is a person's decision being kept.
    let grant = grant_key(&request);
    if let Some((chat, sig)) = &grant {
        if with_remembered(|r| r.contains(&remembered_key(chat, sig))) {
            return Answer {
                decision: Decision::Allow.as_str(),
                reason: "you allowed this for this chat".into(),
            };
        }
    }

    // Nobody is watching: do not hold the agent up for a question that would go
    // unseen. This is what keeps an unattended run behaving normally.
    //
    // Through the grace window, not the raw count: a page mid-reload has a
    // count of zero and a person in front of it.
    if !crate::bus::watched_within(crate::question::RELOAD_GRACE) {
        return Answer {
            decision: Decision::Abstain.as_str(),
            reason: "nobody is watching OctiqFlow".into(),
        };
    }

    let id = uuid::Uuid::new_v4().to_string();
    let (tx, rx) = oneshot::channel();
    let asked = Asked {
        id: id.clone(),
        request,
    };
    with_pending(|p| {
        p.insert(
            id.clone(),
            Waiting {
                tx,
                remember: grant,
                asked: asked.clone(),
            },
        )
    });

    let _card = PendingCard(id.clone());

    // To the browsers that are attached…
    crate::bus::emit("permission-ask", asked.clone());
    // …and to the phone in a pocket, which is attached to nothing. This one
    // times out in three minutes, so it is the moment most worth carrying.
    crate::push::notify_chat(
        asked.request.chat_key.as_deref(),
        "permission",
        &tool_summary(&asked.request),
    );

    // The reason travels to the agent, which repeats it to the user. A refusal
    // and a timeout are both a Deny, but they are not the same thing to the
    // person reading the answer — reporting "timed out" to someone who pressed
    // Deny is simply a lie about what happened.
    //
    // The third arm is the reload. A break in the connection used to end this
    // question by itself — the card lived only in the page, so a refresh took
    // it away and left the agent waiting out the full timeout for an answer
    // nobody could give. Now the question survives the gap (`pending` hands it
    // back), and only a person who has actually gone releases it.
    let within = asked
        .request
        .answer_within_secs
        .map_or(ANSWER_TIMEOUT, |secs| {
            Duration::from_secs(secs).min(ANSWER_TIMEOUT)
        });
    let (decision, reason) = tokio::select! {
        answered = tokio::time::timeout(within, rx) => match answered {
            Ok(Ok(decision)) => (
                decision,
                match decision {
                    Decision::Allow => "you allowed it",
                    Decision::Deny => DENIED,
                    Decision::Abstain => "no opinion",
                },
            ),
            // Nobody answered, or the waiter was dropped. Silence is not
            // consent: the agent is told no and carries on.
            _ => (Decision::Deny, TIMED_OUT),
        },
        // Everyone left while it was up. Not a refusal — the same abstain an
        // unattended run gets, so the chain decides as though we never asked.
        _ = crate::bus::once_unwatched(crate::question::RELOAD_GRACE) => {
            (Decision::Abstain, "nobody is watching OctiqFlow any more")
        }
    };

    with_pending(|p| p.remove(&id));
    crate::bus::emit("permission-expired", serde_json::json!({ "id": id }));
    Answer {
        decision: decision.as_str(),
        reason: reason.into(),
    }
}

/// Answer a waiting question. `false` when it is already gone — answered
/// twice, or expired while the tap was in flight.
///
/// The same event a timeout sends goes out here too, for the same reason as in
/// `question.rs`: the ask was put on every attached browser, so deciding it on
/// one has to take it off the rest. A card still asking to allow something that
/// has already run is worse than no card.
pub fn decide(id: &str, decision: Decision, remember: bool) -> bool {
    let Some(waiting) = with_pending(|p| p.remove(id)) else {
        return false;
    };
    // Only an ALLOW is worth keeping. A remembered deny would be a tool that
    // quietly stopped working with no way to see why, and "no, not this time"
    // is the answer people actually mean when they tap Deny.
    if remember && matches!(decision, Decision::Allow) {
        if let Some((chat, sig)) = &waiting.remember {
            with_remembered(|r| r.insert(remembered_key(chat, sig)));
        }
    }
    let delivered = waiting.tx.send(decision).is_ok();
    crate::bus::emit("permission-expired", serde_json::json!({ "id": id }));
    delivered
}

/// The field of a card's `tool_input` that names a batch the person may allow
/// in part. Host cards only (`Request::once`).
pub(crate) const BATCH: &str = "batch";

/// What the person left ticked on each allowed batch, until its card's caller
/// takes it.
static CHOSEN: Mutex<Option<HashMap<String, Vec<String>>>> = Mutex::new(None);

/// `decide`, for a card whose parts can be unticked. The choice is kept before
/// the answer goes, so the caller that wakes on the answer finds it.
pub fn decide_chosen(id: &str, decision: Decision, chosen: Vec<String>) -> bool {
    let batch = with_pending(|p| {
        let request = &p.get(id)?.asked.request;
        let batch = request.tool_input.as_ref()?[BATCH].as_str()?;
        request.once.then(|| batch.to_string())
    });
    let keep = batch.filter(|_| decision == Decision::Allow);
    if let Some(batch) = &keep {
        let mut kept = CHOSEN.lock().unwrap_or_else(|e| e.into_inner());
        kept.get_or_insert_with(HashMap::new)
            .insert(batch.clone(), chosen);
    }
    let delivered = decide(id, decision, false);
    if !delivered {
        // Nobody is left to take it.
        keep.and_then(|batch| take_chosen(&batch));
    }
    delivered
}

/// What was left ticked on `batch`. `None` when the page sent no choice: the
/// whole card was allowed.
pub(crate) fn take_chosen(batch: &str) -> Option<Vec<String>> {
    let mut kept = CHOSEN.lock().unwrap_or_else(|e| e.into_inner());
    kept.as_mut()?.remove(batch)
}

/// What a page leaves ticked on `batch`, for a test that answers the card
/// itself.
#[cfg(test)]
pub(crate) fn test_choose(batch: &str, chosen: Vec<String>) {
    let mut kept = CHOSEN.lock().unwrap_or_else(|e| e.into_inner());
    kept.get_or_insert_with(HashMap::new)
        .insert(batch.into(), chosen);
}

/// Put a question on the list the way `ask` does once a browser is watching,
/// for a test of code that reads the list. `decide` takes it off again.
#[cfg(test)]
pub(crate) fn test_ask(chat_key: &str, tool_use_id: Option<&str>) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    let (tx, _) = oneshot::channel();
    let asked = Asked {
        id: id.clone(),
        request: Request {
            chat_key: Some(chat_key.into()),
            tool_name: Some("Bash".into()),
            tool_use_id: tool_use_id.map(str::to_string),
            ..Default::default()
        },
    };
    with_pending(|p| {
        p.insert(
            id.clone(),
            Waiting {
                tx,
                remember: None,
                asked,
            },
        )
    });
    id
}

/// A question an agent's call is parked on, with the receiver that call
/// holds: what `decide` has to reach. "Always" on it is kept for `chat_key`.
#[cfg(test)]
pub(crate) fn test_ask_waiting(chat_key: &str) -> (String, oneshot::Receiver<Decision>) {
    let id = uuid::Uuid::new_v4().to_string();
    let (tx, rx) = oneshot::channel();
    let asked = Asked {
        id: id.clone(),
        request: Request {
            chat_key: Some(chat_key.into()),
            tool_name: Some("Bash".into()),
            ..Default::default()
        },
    };
    with_pending(|p| {
        p.insert(
            id.clone(),
            Waiting {
                tx,
                remember: Some((chat_key.into(), format!("test:{id}"))),
                asked,
            },
        )
    });
    (id, rx)
}

/// Whether "Always" on the card `id` of `test_ask_waiting` is standing.
#[cfg(test)]
pub(crate) fn test_remembers(chat_key: &str, id: &str) -> bool {
    with_remembered(|r| r.contains(&remembered_key(chat_key, &format!("test:{id}"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn with_nobody_watching_it_abstains_rather_than_waiting() {
        // No client is attached in a test process, which is the same state as a
        // background run — the agent must not be held up.
        let answer = ask(Request {
            chat_key: None,
            session_id: None,
            tool_name: Some("Write".into()),
            ..Request::default()
        })
        .await;
        assert_eq!(answer.decision, "abstain");
    }

    /// A `Waiting` for the tests below. The `asked` copy is what a reconnecting
    /// browser is handed, so it has to be built here too.
    fn waiting_on(id: &str, tx: oneshot::Sender<Decision>) -> Waiting {
        Waiting {
            tx,
            remember: None,
            asked: Asked {
                id: id.to_string(),
                request: asking_about(None, None),
            },
        }
    }

    fn asking_about(chat_key: Option<&str>, access: Option<&str>) -> Request {
        Request {
            chat_key: chat_key.map(str::to_string),
            tool_name: Some("Bash".into()),
            access: access.map(str::to_string),
            ..Request::default()
        }
    }

    #[test]
    fn always_never_grants_a_chain_by_its_first_program() {
        // The hole this closes: `cd` at the front of `cd /tmp && rm -rf x` is
        // not what anybody thinks they are allowing when they tap Always.
        assert_eq!(command_head("pnpm test --watch"), Some("pnpm test".into()));
        assert_eq!(command_head("/usr/bin/sed -n 1,5p x"), Some("sed".into()));
        assert_eq!(
            command_head("CI=true cargo build"),
            Some("cargo build".into())
        );
        assert_eq!(command_head("cd /tmp && rm -rf x"), None);
        assert_eq!(command_head("cat a | sh"), None);
    }

    #[tokio::test]
    async fn a_waiting_permission_can_be_asked_for_again() {
        // The reload case. A permission card lives only in the page it was drawn
        // in, and it is announced once over a broadcast with no replay — so
        // without this a refresh took the card away for good while the agent
        // went on waiting out its three minutes for an answer.
        let id = "p-pending".to_string();
        let (tx, _rx) = oneshot::channel();
        with_pending(|p| p.insert(id.clone(), waiting_on(&id, tx)));

        assert!(
            pending().iter().any(|a| a.id == id),
            "a permission still waiting has to be findable"
        );

        // Deciding it takes it off the list, so a page arriving afterwards does
        // not offer a choice that has already been made.
        assert!(decide(&id, Decision::Allow, false));
        assert!(!pending().iter().any(|a| a.id == id));
    }

    #[test]
    fn a_one_off_question_is_neither_kept_nor_answered_by_always() {
        let mut ask = asking_about(Some("chat:a"), None);
        ask.tool_name = Some("mcp__octiq__agent_register".into());
        assert!(
            grant_key(&ask).is_some(),
            "an ordinary tool question can be kept"
        );
        ask.once = true;
        assert_eq!(grant_key(&ask), None);

        // Neither field can come from a hook body: only the host asks once.
        let parsed: Request = serde_json::from_value(serde_json::json!({
            "chatKey": "chat:a", "toolName": "Bash", "once": false, "answerWithinSecs": 1,
        }))
        .unwrap();
        assert!(!parsed.once);
        assert_eq!(parsed.answer_within_secs, None);
        // And the card is told about both, so it draws no Always and the real
        // deadline.
        ask.answer_within_secs = Some(50);
        let shown = serde_json::to_value(&ask).unwrap();
        assert_eq!(shown["once"], true);
        assert_eq!(shown["answerWithinSecs"], 50);
    }

    #[test]
    fn answering_an_unknown_question_is_refused_not_panicked() {
        assert!(!decide("no-such-id", Decision::Allow, false));
    }

    #[tokio::test]
    async fn a_question_can_only_be_answered_once() {
        let id = "only-once".to_string();
        let (tx, _rx) = oneshot::channel();
        with_pending(|p| p.insert(id.clone(), waiting_on(&id, tx)));

        assert!(decide(&id, Decision::Allow, false));
        // The second tap — a double click, or two devices — finds nothing.
        assert!(!decide(&id, Decision::Deny, false));
    }

    #[tokio::test]
    async fn a_refusal_and_a_timeout_are_reported_differently() {
        // Both deny, but the agent repeats the reason to the user, so calling a
        // deliberate refusal a timeout misinforms the person who pressed it.
        let id = "explicit".to_string();
        let (tx, rx) = oneshot::channel();
        with_pending(|p| p.insert(id.clone(), waiting_on(&id, tx)));
        assert!(decide(&id, Decision::Deny, false));

        let answered = rx.await.expect("the decision should arrive");
        assert_eq!(answered, Decision::Deny);

        // The timeout path words it its own way.
        let timed_out = Answer {
            decision: Decision::Deny.as_str(),
            reason: "nobody answered in time".into(),
        };
        assert_ne!(timed_out.reason, "you denied it");
    }

    #[test]
    fn a_decision_serializes_as_the_word_the_hook_expects() {
        assert_eq!(Decision::Allow.as_str(), "allow");
        assert_eq!(Decision::Deny.as_str(), "deny");
        assert_eq!(Decision::Abstain.as_str(), "abstain");
    }

    /// The choice has to be there when the caller wakes on the Allow, and a
    /// Deny must leave none that a later card could be answered with.
    #[test]
    fn what_is_left_ticked_reaches_the_card_it_was_ticked_on() {
        let raise = |batch: &str, once: bool| {
            let id = uuid::Uuid::new_v4().to_string();
            let (tx, rx) = oneshot::channel();
            let asked = Asked::of(
                id.clone(),
                Request {
                    tool_input: Some(serde_json::json!({ BATCH: batch })),
                    once,
                    ..Default::default()
                },
            );
            with_pending(|p| {
                p.insert(
                    id.clone(),
                    Waiting {
                        tx,
                        remember: None,
                        asked,
                    },
                )
            });
            (id, rx)
        };
        let pick = || vec!["a".to_string()];
        let (id, mut rx) = raise("allowed", true);
        assert!(decide_chosen(&id, Decision::Allow, pick()));
        assert_eq!(rx.try_recv(), Ok(Decision::Allow));
        assert_eq!(take_chosen("allowed"), Some(pick()));
        assert_eq!(take_chosen("allowed"), None);

        let (id, _rx) = raise("denied", true);
        assert!(decide_chosen(&id, Decision::Deny, pick()));
        assert_eq!(take_chosen("denied"), None);
        // An agent's own tool call may carry a field of that name.
        let (id, _rx) = raise("not-ours", false);
        assert!(decide_chosen(&id, Decision::Allow, pick()));
        assert_eq!(take_chosen("not-ours"), None);
        let (id, rx) = raise("gone", true);
        drop(rx);
        assert!(!decide_chosen(&id, Decision::Allow, pick()));
        assert_eq!(take_chosen("gone"), None);
    }

    #[test]
    fn only_the_hosts_own_bookkeeping_skips_the_card() {
        assert!(host_bookkeeping("mcp__octiq__vault_agent_memory_append"));
        assert!(host_bookkeeping("mcp__octiq__task_status"));
        assert!(host_bookkeeping("mcp__octiq__orchestration_worker_report"));
        assert!(!host_bookkeeping("mcp__other__orchestration_worker_report"));
        assert!(!host_bookkeeping("mcp__octiq__orchestration_worker_start"));
        assert!(host_bookkeeping("mcp__octiq__handover"));
        assert!(host_bookkeeping("mcp__octiq__request_access"));
        assert!(host_bookkeeping(
            "mcp__octiq__orchestration_workspace_cleanup_request"
        ));
        assert!(!host_bookkeeping(
            "mcp__octiq__orchestration_workspace_cleanup_request_answer"
        ));
        assert!(host_bookkeeping("mcp__octiq__agent_delete"));
        // A team change is asked on the host's own one-off card too.
        assert!(host_bookkeeping("mcp__octiq__team_create"));
        assert!(host_bookkeeping("mcp__octiq__team_update"));
        // Writes the person's notes or starts work: still asked in plan mode.
        assert!(!host_bookkeeping("mcp__octiq__vault_write"));
        assert!(!host_bookkeeping("mcp__octiq__orchestration_run_create"));
        // The feedback inbox is the host's own record, its status included:
        // an update is attributed and the person can move it back.
        assert!(host_bookkeeping("mcp__octiq__feedback_submit"));
        assert!(host_bookkeeping("mcp__octiq__feedback_update"));
        // The same name on another server, or a built-in tool, is not ours.
        assert!(!host_bookkeeping("mcp__other__task_status"));
        assert!(!host_bookkeeping("task_status"));
        assert!(!host_bookkeeping("Bash"));
    }
}
