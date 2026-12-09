//! Claude Code's predicted next prompt (`--prompt-suggestions`).
//!
//! With the flag, Claude prints one `{"type":"prompt_suggestion"}` line after
//! some turns' `result`, which the composer shows as ghost text. Each one is
//! an extra model call, so it is asked for only where a person types, and
//! only of a CLI whose `--help` lists the flag: an older CLI refuses an
//! unknown option and the chat would not start.

use super::ChatAgent;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime};

const FLAG: &str = "--prompt-suggestions";

/// How long `claude --help` may take before the chat starts without it.
const PROBE_LIMIT: Duration = Duration::from_secs(10);

/// Whether this launch asks for suggestions: a Claude chat the person types
/// into, on a CLI that takes the flag. `cli_takes_them` is asked only when
/// the chat itself qualifies.
pub(super) fn wanted(
    agent: ChatAgent,
    worker: bool,
    seat: bool,
    cli_takes_them: impl FnOnce() -> bool,
) -> bool {
    agent == ChatAgent::Claude && !worker && !seat && cli_takes_them()
}

/// The launch line, asking for suggestions when `wanted` said so.
pub(super) fn applied(mut line: String, wanted: bool) -> String {
    if wanted {
        line.push(' ');
        line.push_str(FLAG);
        line.push_str(" true");
    }
    line
}

/// Whether a line of the stream is a suggestion.
pub(super) fn is_suggestion(event: &Value) -> bool {
    event["type"] == "prompt_suggestion"
}

/// Whether the `claude` this folder and environment would start takes the
/// flag. Asked once per program on disk; every doubt is `false`.
pub(super) fn cli_takes_them(cwd: &str, env: Option<&BTreeMap<String, String>>) -> bool {
    // A test never starts this machine's own `claude`.
    if cfg!(test) {
        return false;
    }
    static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Mutex::default);
    let env: BTreeMap<String, String> =
        crate::workspaces::resolved_env(&env.cloned().unwrap_or_default())
            .into_iter()
            .collect();
    let folder = if cwd.trim().is_empty() {
        crate::paths::home_dir()
            .map(|home| home.to_string_lossy().into_owned())
            .unwrap_or_else(|| "/".into())
    } else {
        cwd.to_owned()
    };
    // What decides which `claude` the shell finds.
    let key = (folder.clone(), env.get("PATH").cloned());
    answer(&KNOWN, key, stamp, || probe(&folder, &env))
}

type Key = (String, Option<String>);
type Stamp = (SystemTime, u64);
type Known = HashMap<Key, (PathBuf, Stamp, bool)>;

/// The remembered answer while the program it was read from is unchanged on
/// disk, else a fresh `probe`. A probe that failed, or whose program cannot
/// be read, is not remembered.
fn answer(
    known: &Mutex<Known>,
    key: Key,
    stamp: impl Fn(&Path) -> Option<Stamp>,
    probe: impl FnOnce() -> Option<String>,
) -> bool {
    let held = known.lock().ok().and_then(|known| known.get(&key).cloned());
    if let Some((program, at, takes)) = held {
        if stamp(&program) == Some(at) {
            return takes;
        }
    }
    let Some(output) = probe() else {
        return false;
    };
    let takes = listed(&output);
    if let Some((program, at)) =
        program_in(&output).and_then(|program| Some((program.clone(), stamp(&program)?)))
    {
        if let Ok(mut known) = known.lock() {
            known.insert(key, (program, at, takes));
        }
    }
    takes
}

/// Whether this `claude --help` offers the flag as an option of its own.
fn listed(help: &str) -> bool {
    help.lines().any(|line| {
        line.trim_start()
            .strip_prefix(FLAG)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '=']))
    })
}

/// The program's own path among what the probe printed, ahead of the help.
fn program_in(output: &str) -> Option<PathBuf> {
    output
        .lines()
        .take_while(|line| !line.starts_with("Usage:"))
        .map(str::trim)
        .find(|line| {
            let name = line.rsplit(['/', '\\']).next().unwrap_or_default();
            name != *line && name.starts_with("claude")
        })
        .map(PathBuf::from)
}

fn stamp(program: &Path) -> Option<Stamp> {
    // Git Bash names `claude.exe` without its extension.
    let found = std::fs::metadata(program)
        .or_else(|_| std::fs::metadata(program.with_extension("exe")))
        .ok()?;
    Some((found.modified().ok()?, found.len()))
}

/// Where `claude` is, then its help, through the same shell and environment
/// the chat itself starts in. `cygpath` exists only in Git Bash, whose own
/// paths Windows cannot read.
fn probe(folder: &str, env: &BTreeMap<String, String>) -> Option<String> {
    const LINE: &str =
        "cygpath -w \"$(command -v claude)\" 2>/dev/null || command -v claude; exec claude --help";
    let shell = crate::proc::resolve_agent_shell(
        std::env::var("SHELL").ok(),
        std::env::var("LOCALAPPDATA").ok(),
        cfg!(windows),
        &crate::proc::find_executable,
    )
    .ok()?;
    let mut command =
        crate::orchestration::peer::one_shot_command(&shell, LINE, folder, env, cfg!(windows));
    command.stderr(std::process::Stdio::null());
    match crate::agents::run_with_limit(command, PROBE_LIMIT) {
        Ok((true, output)) => Some(output),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELP: &str = "Usage: claude [options]\n\nOptions:\n  --print\n  \
        --prompt-suggestions [value]          Turn on prompt suggestions.\n";
    const OLDER: &str = "Usage: claude [options]\n\nOptions:\n  --print  Mentions \
        --prompt-suggestions only in passing.\n  --prompt-suggestions-log <file>\n";

    #[test]
    fn only_a_cli_that_lists_the_flag_is_asked() {
        assert!(listed(HELP));
        assert!(!listed(OLDER));
        assert!(!listed(""));
    }

    #[test]
    fn only_a_claude_chat_a_person_types_into_gets_the_flag() {
        let line =
            |agent, worker, seat, cli| applied("exec".into(), wanted(agent, worker, seat, || cli));
        assert_eq!(
            line(ChatAgent::Claude, false, false, true),
            "exec --prompt-suggestions true"
        );
        assert_eq!(line(ChatAgent::Claude, false, false, false), "exec");
        for (agent, worker, seat) in [
            (ChatAgent::Claude, true, false),
            (ChatAgent::Claude, false, true),
            (ChatAgent::Codex, false, false),
            (ChatAgent::Pi, false, false),
            (ChatAgent::Antigravity, false, false),
        ] {
            // Nor is the CLI probed for a chat that could never have it.
            assert!(!wanted(agent, worker, seat, || panic!("probed")));
        }
    }

    #[test]
    fn the_cli_is_asked_again_only_once_its_program_changes() {
        let known = Mutex::new(Known::default());
        let key = || ("/work".to_string(), None);
        let at = |len| move |_: &Path| Some((SystemTime::UNIX_EPOCH, len));
        let newer = format!("a shell greeting\n/opt/bin/claude\n{HELP}");
        let older = format!("/opt/bin/claude\n{OLDER}");

        assert!(!answer(&known, key(), at(1), || None), "a failed probe");
        assert!(answer(&known, key(), at(1), || Some(newer.clone())));
        assert!(answer(&known, key(), at(1), || panic!("probed twice")));
        assert!(!answer(&known, key(), at(2), || Some(older.clone())));
        assert!(!answer(&known, key(), at(2), || panic!("probed twice")));
    }

    #[test]
    fn the_program_is_read_from_either_platform_spelling() {
        let found = |line: &str| program_in(&format!("{line}\n{HELP}"));
        assert_eq!(found("/usr/bin/claude"), Some("/usr/bin/claude".into()));
        assert_eq!(
            found(r"C:\Users\me\.local\bin\claude"),
            Some(r"C:\Users\me\.local\bin\claude".into())
        );
        assert_eq!(found("claude"), None);
    }
}
