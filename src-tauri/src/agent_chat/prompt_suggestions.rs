//! Claude Code's predicted next prompt (`--prompt-suggestions`).
//!
//! With the flag, Claude prints one `{"type":"prompt_suggestion"}` line after
//! some turns' `result`, which the composer shows as ghost text. Each one is
//! an extra model call, so it is asked for only where a person types, and
//! only of a CLI whose `--help` lists the flag: an older CLI refuses an
//! unknown option and the chat would not start.

use super::ChatAgent;
use serde_json::Value;

/// Asked by the launching shell itself, right before it starts `claude`: the
/// help read is that of the very program about to run, so nothing remembered
/// can go stale when another `claude` comes first on PATH. Its input is not
/// the chat's, which carries the first prompt. Prints nothing on any doubt.
const ASK: &str = "$(claude --help </dev/null 2>/dev/null \
    | grep -E '^[[:space:]]*--prompt-suggestions([[:space:]=]|$)' >/dev/null \
    && echo --prompt-suggestions true)";

/// Whether this launch asks for suggestions: a Claude chat the person types
/// into.
pub(super) fn wanted(agent: ChatAgent, worker: bool, seat: bool) -> bool {
    agent == ChatAgent::Claude && !worker && !seat
}

/// The launch line, asking for suggestions when `wanted` said so and the CLI
/// takes the flag.
pub(super) fn applied(mut line: String, wanted: bool) -> String {
    if wanted {
        line.push(' ');
        line.push_str(ASK);
    }
    line
}

/// Whether a line of the stream is a suggestion.
pub(super) fn is_suggestion(event: &Value) -> bool {
    event["type"] == "prompt_suggestion"
}

/// Whether a suggestion is about a conversation that has moved on: the next
/// message is already with the agent, the turn it follows was stopped, or it
/// was written for another native session than the chat is on now.
pub(super) fn out_of_date(event: &Value, busy: bool, stopped: bool, current: Option<&str>) -> bool {
    busy || stopped || event["session_id"].as_str() != current
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_claude_chat_a_person_types_into_asks() {
        assert!(wanted(ChatAgent::Claude, false, false));
        for (agent, worker, seat) in [
            (ChatAgent::Claude, true, false),
            (ChatAgent::Claude, false, true),
            (ChatAgent::Codex, false, false),
            (ChatAgent::Pi, false, false),
            (ChatAgent::Antigravity, false, false),
        ] {
            assert!(!wanted(agent, worker, seat));
            assert_eq!(applied("claude".into(), false), "claude");
        }
    }

    /// The launch line as a shell runs it, over stand-in programs: PATH stays
    /// the same while the `claude` it finds changes.
    #[cfg(unix)]
    #[test]
    fn the_flag_follows_the_claude_the_shell_is_about_to_run() {
        use std::io::Write;
        use std::os::unix::fs::PermissionsExt;
        use std::process::{Command, Stdio};

        let dir = crate::test_dir::TestDir::new("prompt-suggestions");
        let (first, second) = (dir.join("first"), dir.join("second"));
        let install = |folder: &std::path::Path, option: &str| {
            std::fs::create_dir_all(folder).unwrap();
            let program = folder.join("claude");
            // Asked for help it reads its input, as a program might; started,
            // it says its arguments and what is left to read.
            let script = format!(
                "#!/bin/sh\nif [ \"$1\" = --help ]; then cat >/dev/null; echo '  {option}'; \
                 else echo \"$@\"; cat; fi\n"
            );
            std::fs::write(&program, script).unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let path = format!("{}:{}:/usr/bin:/bin", first.display(), second.display());
        let launched = |shell: &str| {
            let mut child = Command::new(shell)
                .arg("-c")
                .arg(format!("exec {}", applied("claude -p".into(), true)))
                .env("PATH", &path)
                // zsh reads `.zshenv` even without `-l`; give it an empty home.
                .env("ZDOTDIR", &*dir)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let mut stdin = child.stdin.take().unwrap();
            stdin.write_all(b"first prompt\n").unwrap();
            drop(stdin);
            String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
        };
        for shell in ["/bin/sh", "/bin/zsh", "/bin/bash"] {
            if !std::path::Path::new(shell).exists() {
                continue;
            }
            let _ = std::fs::remove_dir_all(&first);
            install(&second, "--prompt-suggestions [value]  Turn them on.");
            assert_eq!(
                launched(shell),
                "-p --prompt-suggestions true\nfirst prompt\n"
            );
            // An older CLI installed ahead of it, which only mentions the flag.
            install(&first, "--print  Mentions --prompt-suggestions in passing.");
            assert_eq!(launched(shell), "-p\nfirst prompt\n");
            install(&first, "--prompt-suggestions-log <file>");
            assert_eq!(launched(shell), "-p\nfirst prompt\n");
        }
    }

    #[test]
    fn a_suggestion_for_a_conversation_that_moved_on_is_out_of_date() {
        let said = json!({ "type": "prompt_suggestion", "session_id": "now" });
        assert!(!out_of_date(&said, false, false, Some("now")));
        assert!(out_of_date(&said, true, false, Some("now")));
        assert!(out_of_date(&said, false, true, Some("now")));
        assert!(out_of_date(&said, false, false, Some("next")));
        assert!(out_of_date(&said, false, false, None));
    }
}
