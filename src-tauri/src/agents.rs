// Which agents this machine can actually launch.
//
// This module used to do more: a `ps` / PowerShell-CIM process sweep that
// reported what each running agent and its MCP-server fleet cost in RAM, how old
// it was, and which terminal owned it — plus a kill that took the fleet with it.
// That whole overview was reachable only from the desktop app's Agents screen,
// which no longer exists, so it went. Recover it from git history if the browser
// client ever wants it back.
//
// The RAM half of it IS back, in `memory.rs`, and deliberately not here: it
// answers "what is this APP holding", walking down from the server's own pid,
// where this one answered "which agents are running on this machine", finding
// agent roots anywhere by command line. Do not restore the old sweep alongside
// it — restore the AGE and the kill on top of `memory.rs` if they are wanted.
use crate::agent_provider::{provider_for, AgentKind, AgentProvider};
use crate::proc::no_console;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

// ---- Which agents can this machine launch? ---------------------------------
//
// The terminal add-menu offers a row per agent. Offering "Codex" on a machine
// with no `codex` installed just produces a tab printing "command not found",
// so the menu asks here first and hides the rows that would fail.
//
// The probe must see the same PATH a spawned terminal sees. A GUI app does not
// inherit the interactive shell PATH (the same reason pty.rs spawns a LOGIN
// shell), so the check runs through the login shell too — otherwise an agent
// installed by a version manager would look missing.

/// Every provider the app knows how to launch, in picker order. The provider
/// registry is the single source of truth for its id, display name, and binary,
/// so this probe cannot drift from the runtime that actually starts a chat.
fn known_agents() -> impl Iterator<Item = &'static dyn AgentProvider> {
    AgentKind::ALL.into_iter().map(provider_for)
}

/// How long a probe result is trusted before the login shell is asked again.
/// Installing an agent mid-session is rare, and a login shell costs a few
/// hundred milliseconds, so the menu reads the cache almost every time — but a
/// fresh install still shows up within a few minutes without a restart.
const AGENT_PROBE_TTL: Duration = Duration::from_secs(300);

/// Cached probe result: when it was taken, and what it found — each hit as
/// (agent name, the path the shell resolved it to).
static AGENT_PROBE: Mutex<Option<(Instant, Vec<(String, String)>)>> = Mutex::new(None);

/// One agent this app can start, and whether this machine has its CLI.
///
/// Every known agent gets a row, installed or not: the screen lists what the app
/// CAN start, so "Codex — not installed" is the useful answer and a vanished row
/// is not.
#[derive(Clone, Serialize)]
pub struct AgentInstall {
    /// The id the chat backend takes (`ChatAgent`), which is also the binary
    /// provider id: "claude" / "codex" / "pi" / "antigravity".
    pub id: String,
    /// What the CLI is called on screen.
    pub name: String,
    /// The command that starts it — the same string as `id`, named separately
    /// because the screen shows it as a command, not as an id.
    pub bin: String,
    /// Whether the login shell resolves that command.
    pub installed: bool,
    /// Where it resolved, when the shell told us. `None` when the agent is
    /// missing — and also when it is installed but the path could not be read,
    /// which is why `installed` is its own field rather than `path.is_some()`.
    pub path: Option<String>,
}

/// Every agent the app can start, each marked installed or not.
///
/// `refresh` forces the login shell to be asked again. Someone who has just
/// installed an agent in a terminal and comes back to look is exactly the case
/// the TTL gets wrong: without this, a "check again" button would return the
/// same stale answer for five minutes and look broken.
pub fn agent_installs(refresh: Option<bool>) -> Vec<AgentInstall> {
    if refresh.unwrap_or(false) {
        forget_probe();
    }
    install_rows(&probe_cached())
}

// ---- Models --------------------------------------------------------------

/// One provider-native model the picker can launch exactly as named.
///
/// Keep the provider's id in `model`: it is the value passed to `--model`, and
/// preserving it is what stops a versioned choice such as `claude-opus-4-6`
/// from quietly turning back into the moving `opus` alias.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentModel {
    pub model: String,
    pub display_name: String,
    pub description: Option<String>,
    pub is_default: bool,
    pub supported_efforts: Vec<String>,
}

/// Where a catalog came from matters. Codex and API-key Claude sessions can
/// enumerate the account's current models, and a Claude Code login is read off
/// the list Claude Code keeps (`claude_catalog`). `bundled` is what is left
/// when neither answers, and the client then adds its own rows to it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentModelCatalog {
    pub source: String,
    pub models: Vec<AgentModel>,
    pub note: Option<String>,
}

/// Whether Claude's `model` takes `effort`, by the models listed here. A model
/// the list does not name, or names without efforts, is not refused: the CLI
/// judges those. `ultracode` is not a level in Claude Code's list; it runs at
/// `xhigh`, so a model that takes `xhigh` takes it.
pub(crate) fn claude_effort_fits(models: &[AgentModel], model: &str, effort: &str) -> bool {
    let level = if effort == "ultracode" {
        "xhigh"
    } else {
        effort
    };
    models
        .iter()
        .find(|row| row.model == model)
        .is_none_or(|row| {
            row.supported_efforts.is_empty() || row.supported_efforts.iter().any(|e| e == level)
        })
}

/// Load the models the selected provider can name today.
pub fn agent_models(agent: AgentKind) -> Result<AgentModelCatalog, String> {
    match agent {
        AgentKind::Claude => Ok(claude_models()),
        AgentKind::Codex => codex_models(),
        AgentKind::Pi => pi_models(),
        AgentKind::Antigravity => antigravity_models(),
    }
}

/// One row of `pi --list-models`: the upstream, the model id, and whether the
/// model reasons (so `--thinking` means something for it).
#[derive(Clone, Debug, PartialEq, Eq)]
struct PiListed {
    upstream: String,
    id: String,
    thinking: bool,
}

/// The rows of `pi --list-models`, a table headed `provider model context
/// max-out thinking images`. Anything else (a notice, a blank line) is left
/// out, and so is an id the command line would refuse.
fn parse_pi_models(stdout: &str) -> Vec<PiListed> {
    stdout
        .lines()
        .filter_map(|line| {
            let columns: Vec<&str> = line.split_whitespace().collect();
            if columns.len() < 6 || columns[0] == "provider" {
                return None;
            }
            let model = format!("{}/{}", columns[0], columns[1]);
            crate::agent_provider::safe_model(&model)?;
            Some(PiListed {
                upstream: columns[0].to_string(),
                id: columns[1].to_string(),
                thinking: columns[4] == "yes",
            })
        })
        .collect()
}

/// Run `pi` with `args`, answering its stdout, or why not. A hung Pi is
/// stopped at `limit`: killed and reaped here, not left to a thread that
/// would wait for it for ever. `Child::kill` is `TerminateProcess` on Windows,
/// the same call `orchestration::peer::run_one_shot` makes.
fn run_pi(args: &[&str], limit: Duration) -> Result<(bool, String), String> {
    let executable = probe_cached()
        .into_iter()
        .find(|(name, _)| name == AgentKind::Pi.id())
        .ok_or_else(|| "pi.dev is not installed on this machine".to_string())?
        .1;
    let mut command = Command::new(if executable.is_empty() {
        provider_for(AgentKind::Pi).bin()
    } else {
        &executable
    });
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    no_console(&mut command);
    run_with_limit(command, limit)
}

/// Spawn `command`, read its stdout as it arrives (a long listing would
/// otherwise block the process on a full pipe) and wait at most `limit`, for
/// the child AND for its output to close. Past the limit the child is killed
/// and reaped before the error returns. A child that exits while a descendant
/// keeps the pipe open (a daemon it started) is answered at the same limit
/// with an error, never by waiting for that descendant; the reader thread is
/// left to end when the descendant lets go. Bytes already queued in the pipe
/// when the child exits are read within `DRAIN_GRACE`, even if that is a
/// moment past the limit.
fn run_with_limit(mut command: Command, limit: Duration) -> Result<(bool, String), String> {
    const DRAIN_GRACE: Duration = Duration::from_millis(250);
    let mut child = command
        .spawn()
        .map_err(|e| format!("could not start pi.dev: {e}"))?;
    let mut pipe = child.stdout.take();
    let (sent, output) = mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        if let Some(pipe) = pipe.as_mut() {
            let _ = std::io::Read::read_to_end(pipe, &mut out);
        }
        let _ = sent.send(out);
    });
    let started = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= limit => {
                // Stopped and reaped. The reader ends when the pipe closes with
                // the process; it is not joined here, because a grandchild that
                // inherited the pipe would hold the join for as long as it lives.
                let _ = child.kill();
                let _ = child.wait();
                return Err("pi.dev took too long to answer".to_string());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("pi.dev could not answer: {e}"));
            }
        }
    };
    // The child is gone; its output closes with it unless a descendant holds
    // the pipe. Wait for the close only until the limit (with a short grace
    // for a long listing still being drained), never unboundedly.
    let wait = limit.saturating_sub(started.elapsed()).max(DRAIN_GRACE);
    match output.recv_timeout(wait) {
        Ok(out) => Ok((status.success(), String::from_utf8_lossy(&out).into_owned())),
        Err(_) => Err(
            "pi.dev left a process running that kept its output open, so the answer never ended"
                .to_string(),
        ),
    }
}

/// Pi's models, from `pi --list-models`, for the upstreams `pi auth check
/// --provider <upstream>` says are ready. Each is named `<upstream>/<model>`,
/// exactly what `--model` takes; the upstream is who bills it (Anthropic's API
/// key, the ChatGPT login behind `openai-codex`).
fn pi_models() -> Result<AgentModelCatalog, String> {
    let (_, listing) = run_pi(&["--list-models"], Duration::from_secs(40))?;
    let listed = parse_pi_models(&listing);
    let mut upstreams: Vec<String> = Vec::new();
    for row in &listed {
        if !upstreams.contains(&row.upstream) {
            upstreams.push(row.upstream.clone());
        }
    }
    // One check per upstream, side by side: each starts a pi.
    let checks: Vec<_> = upstreams
        .iter()
        .cloned()
        .map(|upstream| {
            std::thread::spawn(move || {
                let ready = run_pi(
                    &["auth", "check", "--provider", &upstream, "--json"],
                    Duration::from_secs(30),
                )
                .ok()
                .and_then(|(_, out)| serde_json::from_str::<Value>(out.trim()).ok())
                .is_some_and(|answer| answer["status"] == "ready");
                (upstream, ready)
            })
        })
        .collect();
    let ready: HashSet<String> = checks
        .into_iter()
        .filter_map(|check| check.join().ok())
        .filter_map(|(upstream, ok)| ok.then_some(upstream))
        .collect();
    let models: Vec<AgentModel> = listed
        .into_iter()
        .filter(|row| ready.contains(&row.upstream))
        .map(|row| AgentModel {
            model: format!("{}/{}", row.upstream, row.id),
            display_name: format!("{} · {}", row.id, row.upstream),
            description: Some(format!("through {}", row.upstream)),
            is_default: false,
            supported_efforts: if row.thinking {
                ["low", "medium", "high", "xhigh", "max"]
                    .into_iter()
                    .map(str::to_string)
                    .collect()
            } else {
                Vec::new()
            },
        })
        .collect();
    if models.is_empty() {
        return Err(
            "pi.dev lists no model with a login that is ready. Run `pi auth login <provider>` in a terminal (for Claude through the API: `pi auth login anthropic --api-key`).".into(),
        );
    }
    Ok(AgentModelCatalog {
        source: "provider".into(),
        models,
        note: Some(
            "Each model is named <upstream>/<model>. anthropic is Claude through the Anthropic API (billed by the API key, no weekly limit); openai-codex is the ChatGPT login and shares Codex's allowance.".into(),
        ),
    })
}

/// `agy models` prints one `id<TAB>display name` line per model the signed-in
/// account can use; 1.2.16 has no JSON form of it. The level a Gemini id ends
/// in (`-high`) is that model's effort, so no model lists efforts of its own.
fn antigravity_models() -> Result<AgentModelCatalog, String> {
    let executable = probe_cached()
        .into_iter()
        .find(|(name, _)| name == AgentKind::Antigravity.id())
        .ok_or_else(|| "Antigravity is not installed on this machine".to_string())?
        .1;
    let mut command = Command::new(if executable.is_empty() {
        provider_for(AgentKind::Antigravity).bin()
    } else {
        &executable
    });
    command
        .arg("models")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    no_console(&mut command);
    let child = command
        .spawn()
        .map_err(|e| format!("could not start Antigravity to load models: {e}"))?;
    let (send, receive) = mpsc::channel();
    let waiter = std::thread::spawn(move || {
        let _ = send.send(child.wait_with_output());
    });
    let output = receive
        .recv_timeout(Duration::from_secs(20))
        .map_err(|_| "Antigravity took too long to list its models".to_string())?
        .map_err(|e| format!("Antigravity could not list its models: {e}"))?;
    let _ = waiter.join();
    let models = parse_antigravity_models(&String::from_utf8_lossy(&output.stdout));
    if models.is_empty() {
        return Err(if output.status.success() {
            "Antigravity listed no models; is it signed in?".into()
        } else {
            "Antigravity could not list its models; is it signed in?".into()
        });
    }
    Ok(AgentModelCatalog {
        source: "provider".into(),
        models,
        note: Some("A Gemini model's level is part of its id, so it is its effort.".into()),
    })
}

/// The `id<TAB>name` rows of `agy models`. Its progress line and anything else
/// without a tab, or with an id the command line would refuse, is left out.
fn parse_antigravity_models(stdout: &str) -> Vec<AgentModel> {
    stdout
        .lines()
        .filter_map(|line| {
            let (id, name) = line.split_once('\t')?;
            let id = crate::agent_provider::safe_model(id.trim())?;
            let name = name.trim();
            Some(AgentModel {
                display_name: if name.is_empty() {
                    id.clone()
                } else {
                    name.to_string()
                },
                description: Some(id.clone()),
                model: id,
                is_default: false,
                supported_efforts: Vec::new(),
            })
        })
        .collect()
}

/// Claude Platform's public Models API is authoritative when the server has an
/// API key. A Claude Pro/Max login uses Claude Code OAuth instead and does not
/// hand that credential to OctiqFlow; in that common case the list is the one
/// Claude Code itself keeps. The exact-id field remains the escape hatch for a
/// model neither names.
fn claude_models() -> AgentModelCatalog {
    #[cfg(not(test))]
    {
        if let Ok(key) = std::env::var("ANTHROPIC_API_KEY") {
            if !key.trim().is_empty() {
                let response = ureq::get("https://api.anthropic.com/v1/models?limit=1000")
                    .set("anthropic-version", "2023-06-01")
                    .set("x-api-key", key.trim())
                    .timeout(Duration::from_secs(10))
                    .call();
                if let Ok(response) = response {
                    if let Ok(body) = response.into_json::<ClaudeModelsResponse>() {
                        let models = parse_claude_models(body);
                        if !models.is_empty() {
                            return AgentModelCatalog {
                                source: "provider".into(),
                                models,
                                note: None,
                            };
                        }
                    }
                }
            }
        }
    }

    claude_login_models(claude_dir().as_deref())
}

/// The config dir whose model list this server reads. A test reads the scratch
/// home only, never a config dir this machine set.
fn claude_dir() -> Option<std::path::PathBuf> {
    if cfg!(test) {
        crate::paths::home_dir().map(|home| home.join(".claude"))
    } else {
        crate::chat_recover::claude_config_dir(None)
    }
}

/// The models Claude Code's own list names on this machine, or none. A file
/// read only, for a caller that must not wait on a network.
pub(crate) fn claude_listed() -> Vec<AgentModel> {
    claude_dir()
        .and_then(|dir| crate::claude_catalog::models_in(&dir))
        .unwrap_or_default()
}

/// What a Claude Code login can name: Claude Code's own list, else the bundled
/// one. A list that cannot be read is never an error in a picker.
fn claude_login_models(config_dir: Option<&Path>) -> AgentModelCatalog {
    if let Some(models) = config_dir.and_then(crate::claude_catalog::models_in) {
        return AgentModelCatalog {
            source: "claude-code".into(),
            models,
            note: Some("From Claude Code's model list on this machine.".into()),
        };
    }
    AgentModelCatalog {
        source: "bundled".into(),
        models: bundled_claude_models(),
        note: Some(
            "Claude Code's model list could not be read; showing the bundled versioned ids plus exact-id entry."
                .into(),
        ),
    }
}

#[derive(Deserialize)]
struct ClaudeModelsResponse {
    #[serde(default)]
    data: Vec<ClaudeModel>,
}

#[derive(Deserialize)]
struct ClaudeModel {
    id: String,
    display_name: String,
    #[serde(default)]
    capabilities: Option<Value>,
}

fn parse_claude_models(body: ClaudeModelsResponse) -> Vec<AgentModel> {
    body.data
        .into_iter()
        .filter(|model| !model.id.trim().is_empty())
        .map(|model| {
            let efforts = model
                .capabilities
                .as_ref()
                .and_then(|value| value.get("effort"))
                .and_then(Value::as_object)
                .map(|effort| {
                    ["low", "medium", "high", "xhigh", "max"]
                        .into_iter()
                        .filter(|name| {
                            effort
                                .get(*name)
                                .and_then(|value| value.get("supported"))
                                .and_then(Value::as_bool)
                                == Some(true)
                        })
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            AgentModel {
                description: Some(model.id.clone()),
                model: model.id,
                display_name: model.display_name,
                is_default: false,
                supported_efforts: efforts,
            }
        })
        .collect()
}

/// The active versioned models published by Anthropic at this app release.
/// Aliases stay in the UI registry because they mean "latest", not a pinned
/// model, and therefore should never be mistaken for one of these rows.
fn bundled_claude_models() -> Vec<AgentModel> {
    [
        ("claude-opus-5-6", "Claude Opus 5.6"),
        ("claude-opus-5-5", "Claude Opus 5.5"),
        ("claude-opus-5", "Claude Opus 5"),
        ("claude-opus-4-8", "Claude Opus 4.8"),
        ("claude-opus-4-7", "Claude Opus 4.7"),
        ("claude-opus-4-6", "Claude Opus 4.6"),
        ("claude-opus-4-5-20251101", "Claude Opus 4.5"),
        ("claude-sonnet-5-6", "Claude Sonnet 5.6"),
        ("claude-sonnet-5-5", "Claude Sonnet 5.5"),
        ("claude-sonnet-5", "Claude Sonnet 5"),
        ("claude-sonnet-4-6", "Claude Sonnet 4.6"),
        ("claude-sonnet-4-5-20250929", "Claude Sonnet 4.5"),
        ("claude-haiku-5-5", "Claude Haiku 5.5"),
        ("claude-haiku-4-5-20251001", "Claude Haiku 4.5"),
    ]
    .into_iter()
    .map(|(model, display_name)| AgentModel {
        model: model.into(),
        display_name: display_name.into(),
        description: Some(model.into()),
        is_default: false,
        supported_efforts: Vec::new(),
    })
    .collect()
}

/// Ask Codex's app-server for the same visible catalog its own model picker
/// renders. This is account-aware and includes models added after OctiqFlow was
/// released, so the web client never has to maintain a second GPT allowlist.
fn codex_models() -> Result<AgentModelCatalog, String> {
    let executable = probe_cached()
        .into_iter()
        .find(|(name, _)| name == AgentKind::Codex.id())
        .ok_or_else(|| "Codex is not installed on this machine".to_string())?
        .1;
    let mut command = Command::new(if executable.is_empty() {
        provider_for(AgentKind::Codex).bin()
    } else {
        &executable
    });
    command
        .args(["app-server", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    no_console(&mut command);
    let mut child = command
        .spawn()
        .map_err(|e| format!("could not start Codex to load models: {e}"))?;

    let request = [
        json!({
            "id": 1,
            "method": "initialize",
            "params": {
                "clientInfo": { "name": "octiqflow", "version": env!("CARGO_PKG_VERSION") },
                "capabilities": {}
            }
        }),
        json!({ "method": "initialized", "params": {} }),
        json!({
            "id": 2,
            "method": "model/list",
            "params": { "limit": 1000, "includeHidden": false }
        }),
    ];
    let Some(mut stdin) = child.stdin.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("Codex stdin was unavailable".into());
    };
    for message in request {
        if let Err(error) = writeln!(stdin, "{message}") {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("could not ask Codex for models: {error}"));
        }
    }

    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("Codex stdout was unavailable".into());
    };
    let (send, receive) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(answer) = parse_models_response(&line) {
                let _ = send.send(answer);
                return;
            }
        }
        let _ = send.send(Err("Codex ended without returning a model list".into()));
    });

    let answer = receive
        .recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|_| Err("Codex took too long to load its model list".into()));
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    let _ = reader.join();
    answer.map(|models| AgentModelCatalog {
        source: "provider".into(),
        models,
        note: None,
    })
}

/// A `model/list` response among app-server notifications, or no response on
/// this line. The parser is pure so catalog behavior is covered without a
/// logged-in Codex process in the test suite.
fn parse_models_response(line: &str) -> Option<Result<Vec<AgentModel>, String>> {
    let value: Value = serde_json::from_str(line).ok()?;
    if value.get("id").and_then(Value::as_u64) != Some(2) {
        return None;
    }
    if let Some(error) = value.get("error") {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Codex could not load its model list");
        return Some(Err(message.to_string()));
    }
    let Some(entries) = value
        .get("result")
        .and_then(|result| result.get("data"))
        .and_then(Value::as_array)
    else {
        return Some(Err("Codex returned an invalid model list".into()));
    };

    let mut seen = HashSet::new();
    let mut models = Vec::new();
    for entry in entries {
        if entry.get("hidden").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let Some(model) = entry
            .get("model")
            .or_else(|| entry.get("id"))
            .and_then(Value::as_str)
            .filter(|model| !model.is_empty())
        else {
            continue;
        };
        if !seen.insert(model.to_ascii_lowercase()) {
            continue;
        }
        let display_name = entry
            .get("displayName")
            .and_then(Value::as_str)
            .unwrap_or(model);
        let description = entry
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or(model);
        let supported_efforts = entry
            .get("supportedReasoningEfforts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|effort| effort.get("reasoningEffort").and_then(Value::as_str))
            .map(str::to_string)
            .collect();
        models.push(AgentModel {
            model: model.to_string(),
            display_name: display_name.to_string(),
            description: Some(description.to_string()),
            is_default: entry.get("isDefault").and_then(Value::as_bool) == Some(true),
            supported_efforts,
        });
    }
    if models.is_empty() {
        return Some(Err("Codex returned no visible models".into()));
    }
    Some(Ok(models))
}

// ---- Codex skills ---------------------------------------------------------

/// Long enough for a cold Codex app-server to read config and discover plugin
/// skills, but bounded so opening the slash menu cannot strand a web request.
const CODEX_SKILLS_TIMEOUT: Duration = Duration::from_secs(10);

/// Ask Codex itself which skills are active for `cwd`.
///
/// Codex does not emit a skill catalog in `codex exec --json`, unlike Claude's
/// startup event. Its app-server owns the same discovery code the CLI uses,
/// including repo, user, system and plugin roots, so using `skills/list` here
/// avoids maintaining a second, inevitably incomplete directory scanner.
pub fn codex_skills(cwd: String) -> Result<Vec<String>, String> {
    let cwd = std::path::PathBuf::from(cwd);
    if !cwd.is_absolute() || !cwd.is_dir() {
        return Err("the Codex skills folder must be an existing absolute directory".into());
    }

    let executable = probe_cached()
        .into_iter()
        .find(|(name, _)| name == AgentKind::Codex.id())
        .ok_or_else(|| "Codex is not installed on this machine".to_string())?
        .1;
    let mut command = Command::new(if executable.is_empty() {
        provider_for(AgentKind::Codex).bin()
    } else {
        &executable
    });
    command
        .args(["app-server", "--stdio"])
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        // Login-shell banners are not involved because the probe gave us the
        // resolved executable. App-server diagnostics are not menu entries.
        .stderr(Stdio::null());
    no_console(&mut command);
    let mut child = command
        .spawn()
        .map_err(|e| format!("could not start Codex to load skills: {e}"))?;

    let request = [
        json!({
            "id": 1,
            "method": "initialize",
            "params": {
                "clientInfo": { "name": "octiqflow", "version": env!("CARGO_PKG_VERSION") },
                "capabilities": { "experimentalApi": true }
            }
        }),
        json!({ "method": "initialized", "params": {} }),
        json!({
            "id": 2,
            "method": "skills/list",
            "params": { "cwds": [cwd.to_string_lossy()], "forceReload": false }
        }),
    ];
    let Some(mut stdin) = child.stdin.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("Codex stdin was unavailable".into());
    };
    for message in request {
        if let Err(error) = writeln!(stdin, "{message}") {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("could not ask Codex for skills: {error}"));
        }
    }

    // Keep the pipe open while app-server answers. Closing stdin immediately
    // after the writes is an EOF signal, and lets the short-lived server exit
    // before its skills/list response reaches the reader below.

    // Drain stdout on its own thread. A real skill catalog can exceed a pipe's
    // buffer, so waiting for the child before reading it can deadlock.
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("Codex stdout was unavailable".into());
    };
    let (send, receive) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(answer) = parse_skills_response(&line) {
                let _ = send.send(answer);
                return;
            }
        }
        let _ = send.send(Err("Codex ended without returning a skill list".into()));
    });

    let answer = receive
        .recv_timeout(CODEX_SKILLS_TIMEOUT)
        .unwrap_or_else(|_| Err("Codex took too long to load its skill list".into()));
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    let _ = reader.join();
    answer
}

/// A `skills/list` response among app-server notifications, or no response on
/// this line. Kept pure so protocol parsing does not need a real Codex process
/// in the test suite.
fn parse_skills_response(line: &str) -> Option<Result<Vec<String>, String>> {
    let value: Value = serde_json::from_str(line).ok()?;
    if value.get("id").and_then(Value::as_u64) != Some(2) {
        return None;
    }
    if let Some(error) = value.get("error") {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Codex could not load its skill list");
        return Some(Err(message.to_string()));
    }
    let Some(entries) = value
        .get("result")
        .and_then(|v| v.get("data"))
        .and_then(Value::as_array)
    else {
        return Some(Err("Codex returned an invalid skill list".into()));
    };

    let mut seen = HashSet::new();
    let mut names = Vec::new();
    for skill in entries
        .iter()
        .filter_map(|entry| entry.get("skills").and_then(Value::as_array))
        .flatten()
    {
        if skill.get("enabled").and_then(Value::as_bool) != Some(true) {
            continue;
        }
        let Some(name) = skill.get("name").and_then(Value::as_str) else {
            continue;
        };
        let key = name.to_lowercase();
        if !name.is_empty() && !name.chars().any(char::is_whitespace) && seen.insert(key) {
            names.push(name.to_string());
        }
    }
    Some(Ok(names))
}

/// Drop the cached probe so the next read asks the shell again.
fn forget_probe() {
    if let Ok(mut cache) = AGENT_PROBE.lock() {
        *cache = None;
    }
}

/// Put a known answer in the cache so a test can call the command without
/// starting a login shell — which would make the test slow, machine-dependent,
/// and dependent on whatever the user's rc files do.
#[cfg(test)]
mod run_pi_tests {
    use super::*;

    #[test]
    fn a_pi_that_never_answers_is_stopped_and_reaped_at_the_limit() {
        let dir = crate::test_dir::TestDir::new("run-pi-hang");
        let pid_file = dir.join("pid");
        #[cfg(unix)]
        let command = {
            let mut c = Command::new("sh");
            c.arg("-c")
                .arg(format!("echo $$ > '{}'; exec sleep 60", pid_file.display()));
            c
        };
        #[cfg(windows)]
        let command = {
            let mut c = Command::new("powershell");
            c.args(["-NoProfile", "-Command"]).arg(format!(
                "$PID | Out-File -Encoding ascii '{}'; Start-Sleep 60",
                pid_file.display()
            ));
            c
        };
        let mut command = command;
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        no_console(&mut command);
        let started = Instant::now();
        let answer = run_with_limit(command, Duration::from_millis(1500));
        assert_eq!(answer, Err("pi.dev took too long to answer".to_string()));
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "it returned at the limit, not when the child ended"
        );
        let pid: i32 = std::fs::read_to_string(&pid_file)
            .expect("the stub ran")
            .trim()
            .trim_start_matches('\u{feff}')
            .parse()
            .expect("a pid");
        #[cfg(unix)]
        {
            // SAFETY: signal 0 only asks whether the process exists.
            let alive = unsafe { libc::kill(pid, 0) } == 0;
            assert!(
                !alive,
                "the hung child was killed and reaped, not left running"
            );
        }
        #[cfg(windows)]
        {
            let listed = Command::new("tasklist")
                .args(["/FI", &format!("PID eq {pid}"), "/NH"])
                .output()
                .expect("tasklist");
            assert!(
                !String::from_utf8_lossy(&listed.stdout).contains(&pid.to_string()),
                "the hung child was killed"
            );
        }
    }

    #[test]
    fn a_pi_that_exits_but_leaves_a_descendant_on_its_output_is_answered_at_the_limit() {
        #[cfg(unix)]
        let mut command = {
            let mut c = Command::new("sh");
            // The child exits 0 at once; its background `sleep` keeps stdout.
            c.arg("-c").arg("sleep 8 &");
            c
        };
        #[cfg(windows)]
        let mut command = {
            let mut c = Command::new("cmd");
            c.args(["/C", "start /b ping -n 9 127.0.0.1"]);
            c
        };
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        no_console(&mut command);
        let started = Instant::now();
        let answer = run_with_limit(command, Duration::from_millis(1000));
        assert!(
            answer
                .as_ref()
                .is_err_and(|e| e.contains("kept its output open")),
            "{answer:?}"
        );
        assert!(
            started.elapsed() < Duration::from_millis(2500),
            "returned by the limit, not when the descendant ended: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_pi_that_answers_returns_all_of_its_output() {
        #[cfg(unix)]
        let mut command = {
            let mut c = Command::new("sh");
            c.arg("-c").arg("seq 1 20000");
            c
        };
        #[cfg(windows)]
        let mut command = {
            let mut c = Command::new("powershell");
            c.args(["-NoProfile", "-Command", "1..20000"]);
            c
        };
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        no_console(&mut command);
        let (ok, out) = run_with_limit(command, Duration::from_secs(30)).unwrap();
        assert!(ok);
        assert_eq!(
            out.lines().count(),
            20000,
            "a long listing does not block on the pipe"
        );
    }
}

#[cfg(test)]
pub fn seed_probe_for_test(found: Vec<(String, String)>) {
    if let Ok(mut cache) = AGENT_PROBE.lock() {
        *cache = Some((Instant::now(), found));
    }
}

/// Turn the probe's hits into one row per known agent. Pure, so the "a missing
/// agent is still a row" rule is testable without a shell.
fn install_rows(found: &[(String, String)]) -> Vec<AgentInstall> {
    known_agents()
        .map(|provider| {
            let id = provider.kind().id();
            let hit = found.iter().find(|(name, _)| name == id);
            AgentInstall {
                id: id.to_string(),
                name: provider.display_name().to_string(),
                bin: provider.bin().to_string(),
                installed: hit.is_some(),
                path: hit.map(|(_, p)| p.clone()).filter(|p| !p.is_empty()),
            }
        })
        .collect()
}

// One test thread's own list of installed CLIs.
#[cfg(test)]
thread_local!(pub(crate) static INSTALLED_HERE: std::cell::RefCell<Option<Vec<(String, String)>>> =
    const { std::cell::RefCell::new(None) });

/// The probe result, taken at most once per `AGENT_PROBE_TTL`.
fn probe_cached() -> Vec<(String, String)> {
    // A test's own list, which no other test's seed can replace under it.
    #[cfg(test)]
    if let Some(found) = INSTALLED_HERE.with(|found| found.borrow().clone()) {
        return found;
    }
    if let Ok(cache) = AGENT_PROBE.lock() {
        if let Some((at, found)) = cache.as_ref() {
            if at.elapsed() < AGENT_PROBE_TTL {
                return found.clone();
            }
        }
    }
    let found = probe_agents();
    if let Ok(mut cache) = AGENT_PROBE.lock() {
        *cache = Some((Instant::now(), found.clone()));
    }
    found
}

/// Run the probe through a login shell and read back what it found.
fn probe_agents() -> Vec<(String, String)> {
    let mut cmd = probe_command();
    no_console(&mut cmd);
    match cmd.output() {
        Ok(out) => parse_probe_output(&String::from_utf8_lossy(&out.stdout)),
        // Could not even start a shell — fail OPEN, with no path to show for any
        // of them. A menu that silently loses both agents is far worse than one
        // offering an agent that turns out to be missing.
        Err(_) => known_agents()
            .map(|provider| (provider.kind().id().to_string(), String::new()))
            .collect(),
    }
}

/// Keep only lines that name a known provider, in registry order and without
/// duplicates. A login shell prints whatever the user's rc files print (banners,
/// version notices, fastfetch), so the output is filtered against the fixed list
/// rather than trusted line by line.
///
/// Each line is `name<TAB>path`. The path is what the shell resolved and is
/// shown as proof the agent is really there; a line carrying only the name
/// still counts as installed, because the name IS the answer to "does this
/// resolve" and the path is only the detail.
fn parse_probe_output(stdout: &str) -> Vec<(String, String)> {
    let lines: Vec<(&str, &str)> = stdout
        .lines()
        .map(|l| l.trim())
        .map(|l| match l.split_once('\t') {
            Some((name, path)) => (name.trim(), path.trim()),
            None => (l, ""),
        })
        .collect();
    // The probe prints each BINARY name, which is not always the id
    // (Antigravity's is `agy`); what comes back is keyed by id.
    known_agents()
        .filter_map(|provider| {
            let (_, path) = lines.iter().find(|(name, _)| *name == provider.bin())?;
            Some((provider.kind().id().to_string(), (*path).to_string()))
        })
        .collect()
}

/// Ask the user's LOGIN shell which agents resolve on its PATH, printing one
/// name per hit. One shell for all agents: starting a login shell is the
/// expensive part, and the loop inside it is free.
#[cfg(unix)]
fn probe_command() -> Command {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_string());
    // `command -v` already prints the path it resolved, so the path costs
    // nothing extra here — it is kept rather than thrown at /dev/null.
    let script = format!(
        "for a in {}; do p=$(command -v \"$a\" 2>/dev/null) && printf '%s\\t%s\\n' \"$a\" \"$p\"; done",
        known_agents()
            .map(AgentProvider::bin)
            .collect::<Vec<_>>()
            .join(" ")
    );
    let mut cmd = Command::new(shell);
    // `-l` populates PATH the way pty.rs does for a real terminal; `-c` runs
    // the script. Both are needed — `-c` alone would read the GUI PATH.
    //
    // `-i` matters as much as `-l`: pty.rs spawns its shell on a TTY, so that
    // shell is INTERACTIVE and reads `.zshrc`/`.bashrc`, while a bare `-lc`
    // shell reads only the login files. Anything a version manager or installer
    // adds to PATH from the interactive rc (e.g. `~/.local/bin` via
    // `. "$HOME/.local/bin/env"`, which is where npm-less `claude` installs go)
    // is invisible without it — the probe would hide an agent that a real
    // terminal launches fine. Interactive rc files also print banners and
    // prompt-plugin warnings on stderr/stdout; `parse_probe_output` keeps only
    // lines that exactly match a known agent, so that noise is already handled.
    cmd.args(["-lic", &script]);
    cmd
}

/// Windows has no login shell; PowerShell loading the user profile is the
/// equivalent step that fills PATH, so the profile is deliberately NOT skipped.
#[cfg(windows)]
fn probe_command() -> Command {
    let names = known_agents()
        .map(|provider| format!("'{}'", provider.bin()))
        .collect::<Vec<_>>()
        .join(",");
    // "`t" is PowerShell's tab escape — the same name<TAB>path shape the Unix
    // probe prints, so one parser reads both.
    let script = format!(
        "foreach ($a in {names}) {{ $c = Get-Command $a -ErrorAction SilentlyContinue; if ($c) {{ \"$a`t$($c.Source)\" }} }}"
    );
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoLogo", "-Command", &script]);
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `pi --list-models` 1.5.2 on 2026-11-18, verbatim (trailing spaces
    /// included), cut to a few rows of each upstream.
    const PI_LIST_MODELS: &str = "provider      model                       context  max-out  thinking  images\nanthropic     claude-fable-5-2            1M       128K     yes       yes   \nanthropic     claude-opus-5-5             1M       128K     yes       yes   \nanthropic     claude-sonnet-5-5           1M       128K     yes       yes   \ndeepseek      deepseek-v4-pro             1M       384K     yes       no    \nopenai-codex  gpt-5.6-sol                 272K     128K     yes       yes   \nopenai-codex  gpt-6.1-sol                 500K     128K     yes       yes   \n";

    #[test]
    fn pi_models_are_named_by_their_upstream_exactly_as_model_takes_them() {
        let rows = parse_pi_models(PI_LIST_MODELS);
        assert_eq!(rows.len(), 6, "the header row is not a model");
        assert_eq!(
            rows[1],
            PiListed {
                upstream: "anthropic".into(),
                id: "claude-opus-5-5".into(),
                thinking: true,
            }
        );
        assert!(rows[3].thinking, "deepseek-v4-pro reasons");
        for row in &rows {
            let model = format!("{}/{}", row.upstream, row.id);
            assert_eq!(
                crate::agent_provider::safe_model(&model).as_deref(),
                Some(model.as_str())
            );
            crate::agent_provider::validate_model(AgentKind::Pi, Some(&model)).unwrap();
        }
        assert!(parse_pi_models("pi: update available\n\n").is_empty());
    }

    /// Not a unit test — a hand-run probe against THIS machine's real process
    /// table, so the `ps` parse can be checked against what `ps` actually
    /// prints here. Ignored by default (its output depends on what is running).
    /// Run it with: cargo test -- --ignored --nocapture live_agents
    /// `parse_probe_output` reads "name<TAB>path" lines. Only the names survive
    /// the filter; this checks the name half.
    fn names(stdout: &str) -> Vec<String> {
        parse_probe_output(stdout)
            .into_iter()
            .map(|(a, _)| a)
            .collect()
    }

    #[test]
    fn probe_output_keeps_only_known_agents_in_menu_order() {
        // A login shell prints the user's own banners around our echoes, and
        // may print them in any order. Only the known names survive, and they
        // come back in KNOWN_AGENTS order, not in the order the shell printed.
        let out = "Welcome to zsh!\nagy\t/Users/x/.local/bin/agy\npi\t/opt/homebrew/bin/pi\ncodex\t/opt/homebrew/bin/codex\nnpm notice: update available\nclaude\t/Users/x/.local/bin/claude\n";
        // Antigravity is probed as `agy` and reported by its id.
        assert_eq!(names(out), vec!["claude", "codex", "pi", "antigravity"]);
        assert!(parse_probe_output("antigravity\t/x\n").is_empty());
        // One installed agent.
        assert_eq!(names("claude\t/usr/local/bin/claude\n"), vec!["claude"]);
        // Neither installed: banner noise alone yields nothing.
        assert!(parse_probe_output("some banner\n").is_empty());
        // A line that merely CONTAINS an agent name is not a hit.
        assert!(parse_probe_output("claude not found\n").is_empty());
    }

    #[test]
    fn probe_output_reads_the_path_the_login_shell_resolved() {
        // The path is the proof that the agent is really there — and it is the
        // LOGIN shell's answer, which is the whole point of probing through one.
        let found = parse_probe_output("claude\t/Users/x/.local/bin/claude\n");
        assert_eq!(found[0].1, "/Users/x/.local/bin/claude");
    }

    #[test]
    fn a_bare_name_with_no_path_still_counts_as_installed() {
        // A shell that prints the name but no path (or a path we could not
        // read) has still told us the agent resolves. Losing the row over a
        // missing path would hide an agent that launches fine.
        let found = parse_probe_output("claude\n");
        assert_eq!(found, vec![("claude".to_string(), String::new())]);
    }

    #[test]
    fn install_rows_name_every_known_agent_present_or_not() {
        // The page lists what this app CAN start, so a missing agent is a row
        // saying "not installed" — never a row that quietly vanishes.
        let found = vec![("codex".to_string(), "/opt/homebrew/bin/codex".to_string())];
        let rows = install_rows(&found);
        assert_eq!(rows.len(), known_agents().count());

        assert_eq!(rows[0].id, "claude");
        // "claude" is the binary; "Claude Code" is what the CLI is called.
        assert_eq!(rows[0].name, "Claude Code");
        assert_eq!(rows[0].bin, "claude");
        assert!(!rows[0].installed);
        assert!(rows[0].path.is_none());

        assert_eq!(rows[1].id, "codex");
        assert_eq!(rows[1].name, "Codex");
        assert!(rows[1].installed);
        assert_eq!(rows[1].path.as_deref(), Some("/opt/homebrew/bin/codex"));
    }

    #[test]
    fn forgetting_the_probe_makes_the_next_read_ask_again() {
        // "Check again" exists for the person who just installed an agent in a
        // terminal. Reading through the TTL would hand them the same stale
        // answer for five minutes, so the forced path must clear the cache.
        if let Ok(mut cache) = AGENT_PROBE.lock() {
            *cache = Some((Instant::now(), vec![("claude".into(), "/stale".into())]));
        }
        forget_probe();
        assert!(
            AGENT_PROBE.lock().unwrap().is_none(),
            "a forced check must drop the cached answer"
        );
    }

    #[test]
    fn codex_skill_response_keeps_enabled_unique_names() {
        let line = serde_json::json!({
            "id": 2,
            "result": {
                "data": [{
                    "cwd": "/project",
                    "skills": [
                        { "name": "release", "enabled": true },
                        { "name": "release", "enabled": false },
                        { "name": "PDF:pdf", "enabled": true },
                        { "name": "pdf:pdf", "enabled": true },
                        { "name": "bad name", "enabled": true }
                    ],
                    "errors": []
                }]
            }
        })
        .to_string();

        assert_eq!(
            parse_skills_response(&line).unwrap().unwrap(),
            vec!["release".to_string(), "PDF:pdf".to_string()]
        );
    }

    #[test]
    fn codex_skill_parser_ignores_other_app_server_messages() {
        assert!(parse_skills_response(r#"{"id":1,"result":{}}"#).is_none());
        assert!(
            parse_skills_response(r#"{"method":"remoteControl/status/changed","params":{}}"#)
                .is_none()
        );
    }

    #[test]
    fn codex_model_response_keeps_visible_unique_models_and_efforts() {
        let line = serde_json::json!({
            "id": 2,
            "result": {
                "data": [
                    {
                        "id": "sol",
                        "model": "gpt-5.6-sol",
                        "displayName": "GPT-5.6 Sol",
                        "hidden": false,
                        "isDefault": true,
                        "supportedReasoningEfforts": [
                            { "reasoningEffort": "low" },
                            { "reasoningEffort": "high" }
                        ]
                    },
                    {
                        "id": "duplicate",
                        "model": "gpt-5.6-sol",
                        "displayName": "Duplicate"
                    },
                    {
                        "id": "internal",
                        "model": "hidden-model",
                        "displayName": "Hidden",
                        "hidden": true
                    }
                ],
                "nextCursor": null
            }
        })
        .to_string();

        let models = parse_models_response(&line).unwrap().unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].model, "gpt-5.6-sol");
        assert_eq!(models[0].display_name, "GPT-5.6 Sol");
        assert!(models[0].is_default);
        assert_eq!(models[0].supported_efforts, ["low", "high"]);
    }

    #[test]
    fn model_parser_ignores_other_app_server_messages() {
        assert!(parse_models_response(r#"{"id":1,"result":{}}"#).is_none());
        assert!(parse_models_response(r#"{"method":"model/list/updated","params":{}}"#).is_none());
    }

    #[test]
    fn bundled_claude_catalog_keeps_old_active_versions_pinned() {
        let models = bundled_claude_models();
        assert!(models.iter().any(|model| model.model == "claude-opus-4-6"));
        assert!(models.iter().all(|model| model.model != "opus"));
    }

    #[test]
    fn bundled_claude_catalog_offers_the_5_5_models_first_in_their_family() {
        let models = bundled_claude_models();
        let index = |id: &str| models.iter().position(|model| model.model == id);
        let opus = index("claude-opus-5-5").expect("Opus 5.5 is bundled");
        let sonnet = index("claude-sonnet-5-5").expect("Sonnet 5.5 is bundled");
        assert_eq!(models[opus].display_name, "Claude Opus 5.5");
        assert_eq!(models[sonnet].display_name, "Claude Sonnet 5.5");
        assert_eq!(opus + 1, index("claude-opus-5").unwrap());
        assert_eq!(sonnet + 1, index("claude-sonnet-5").unwrap());
    }

    #[test]
    fn bundled_claude_catalog_offers_the_newest_models_first_in_their_family() {
        let models = bundled_claude_models();
        let index = |id: &str| models.iter().position(|model| model.model == id).expect(id);
        assert_eq!(index("claude-opus-5-6") + 1, index("claude-opus-5-5"));
        assert_eq!(index("claude-sonnet-5-6") + 1, index("claude-sonnet-5-5"));
        assert_eq!(
            index("claude-haiku-5-5") + 1,
            index("claude-haiku-4-5-20251001")
        );
    }

    #[test]
    fn a_listed_model_takes_its_own_efforts_and_ultracode_with_xhigh() {
        let row = |model: &str, efforts: &[&str]| AgentModel {
            model: model.into(),
            display_name: model.into(),
            description: None,
            supported_efforts: efforts.iter().map(|e| e.to_string()).collect(),
            is_default: false,
        };
        let models = [
            row("claude-wide", &["low", "xhigh"]),
            row("claude-narrow", &["low", "max"]),
            row("claude-unsaid", &[]),
        ];
        let fits = |model, effort| claude_effort_fits(&models, model, effort);
        assert!(fits("claude-wide", "low") && fits("claude-wide", "ultracode"));
        assert!(!fits("claude-wide", "max"));
        assert!(!fits("claude-narrow", "ultracode"));
        assert!(fits("claude-unsaid", "max") && fits("claude-unlisted", "ultracode"));
    }

    #[test]
    fn a_login_offers_claude_codes_list_and_the_bundled_one_without_it() {
        let dir = crate::test_dir::TestDir::new("claude-login-models");
        let without = claude_login_models(Some(&dir));
        assert_eq!(without.source, "bundled");
        assert_eq!(without.models, bundled_claude_models());

        let lists = dir.join("cache").join("model-catalog");
        std::fs::create_dir_all(&lists).unwrap();
        std::fs::write(
            lists.join("account-cc.json"),
            include_str!("fixtures/claude-model-catalog-cc.json"),
        )
        .unwrap();
        let with = claude_login_models(Some(&dir));
        // Not "bundled": the client would add its own rows over the list.
        assert_eq!(with.source, "claude-code");
        assert_eq!(with.models[0].model, "claude-opus-5-6");
    }

    #[test]
    fn claude_api_catalog_keeps_exact_ids_and_supported_efforts() {
        let models = parse_claude_models(ClaudeModelsResponse {
            data: vec![ClaudeModel {
                id: "claude-opus-4-6".into(),
                display_name: "Claude Opus 4.6".into(),
                capabilities: Some(json!({
                    "effort": {
                        "low": { "supported": true },
                        "medium": { "supported": false },
                        "high": { "supported": true }
                    }
                })),
            }],
        });
        assert_eq!(models[0].model, "claude-opus-4-6");
        assert_eq!(models[0].supported_efforts, ["low", "high"]);
    }

    /// The probe shell must be INTERACTIVE as well as a login shell. pty.rs
    /// spawns its shell on a TTY, which makes it interactive, so it reads
    /// `.zshrc`/`.bashrc`; a `-lc` probe reads only the login files and misses
    /// every PATH entry those rc files add (that is how the "Claude" row
    /// disappeared from the add menu while `claude` ran fine in a terminal).
    #[cfg(unix)]
    #[test]
    fn probe_runs_an_interactive_login_shell() {
        let cmd = probe_command();
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args[0], "-lic", "probe shell must be login AND interactive");
        // The script itself asks about exactly the agents the menu offers.
        for provider in known_agents() {
            assert!(
                args[1].contains(provider.bin()),
                "probe script must ask about {}",
                provider.bin()
            );
        }
    }

    /// `agy models` as 1.2.16 prints it on this project's Mac (2026-10-03):
    /// its progress line, then `id<TAB>name` rows.
    #[test]
    fn antigravity_models_are_read_off_agy_models() {
        let out = "Fetching available models...\ngemini-3.8-flash-high\tGemini 3.8 Flash (High)\ngemini-3.1-pro-low\tGemini 3.1 Pro (Low)\nclaude-opus-4-6-thinking\tClaude Opus 4.6 (Thinking)\ngpt-oss-120b-medium\tGPT-OSS 120B (Medium)\nbad id; rm\tNope\n";
        let models = parse_antigravity_models(out);
        let ids: Vec<&str> = models.iter().map(|m| m.model.as_str()).collect();
        assert_eq!(
            ids,
            [
                "gemini-3.8-flash-high",
                "gemini-3.1-pro-low",
                "claude-opus-4-6-thinking",
                "gpt-oss-120b-medium"
            ]
        );
        assert_eq!(models[0].display_name, "Gemini 3.8 Flash (High)");
        assert!(models
            .iter()
            .all(|m| m.supported_efforts.is_empty() && !m.is_default));
        assert!(parse_antigravity_models("Fetching available models...\n").is_empty());
    }
}
