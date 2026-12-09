//! Claude Code's predicted next prompt (`--prompt-suggestions`).
//!
//! With the flag, Claude prints one `{"type":"prompt_suggestion"}` line after
//! some turns' `result`, which the composer shows as ghost text. Each one is
//! an extra model call, so it is asked for only where a person types, and
//! only of a CLI whose `--help` lists the flag: an older CLI refuses an
//! unknown option and the chat would not start.

use super::ChatAgent;
use serde_json::Value;

/// Asked by the launching shell itself, right before it starts `claude`, so
/// nothing remembered can go stale when another `claude` comes first on PATH.
/// Prints the option, or nothing on any doubt. It runs in sh, bash, zsh and
/// Git Bash.
const PROBE: &str = concat!(
    // A file, not a pipe: a process that outlived the limit while holding a
    // pipe would keep this substitution, and so the launch, waiting.
    r#"octiq_help=$(mktemp) || exit; "#,
    // `exec claude`, as the launch line says it, finds the same program in
    // every shell: sh and bash pass over a function of that name, zsh runs
    // it. Its input is not the chat's, which carries the first prompt.
    r#"exec claude --help </dev/null >|"$octiq_help" 2>/dev/null & "#,
    r#"octiq_pid=$!; octiq_ticks=0; "#,
    // There is no `timeout` on a Mac. Quick looks first, for the usual case.
    r#"while kill -0 $octiq_pid && [ $octiq_ticks -lt $octiq_limit ]; do "#,
    r#"if [ $octiq_ticks -lt 10 ]; then sleep 0.1; else sleep 0.5; fi; "#,
    r#"octiq_ticks=$((octiq_ticks+1)); done; "#,
    r#"if kill -0 $octiq_pid; then "#,
    // Over the limit: end it and all it started. zsh has no job control
    // without a terminal, so no process group; the tree is read from `ps`
    // (Git Bash's takes no `-o` and may lead a row with a status letter).
    // `set --` because zsh does not split a variable into words.
    r#"set -- $({ ps -A -o pid= -o ppid= || ps -e; } | awk -v root=$octiq_pid '"#,
    r#"$1 !~ /^[0-9]+$/ { $1 = ""; $0 = $0 } { up[$1] = $2 } "#,
    r#"END { all[root] = 1; do { more = 0; for (p in up) "#,
    r#"if (!(p in all) && (up[p] in all)) { all[p] = 1; more = 1 } } while (more); "#,
    r#"for (p in all) print p }'); "#,
    // Native Windows children are not in that list.
    r#"if [ -r /proc/$octiq_pid/winpid ]; then "#,
    r#"taskkill //F //T //PID $(cat /proc/$octiq_pid/winpid) >/dev/null; fi; "#,
    // Not waited for: the launch goes on whether or not it died.
    r#"kill -9 "$@"; "#,
    r#"elif wait $octiq_pid; then "#,
    r#"grep -E '^[[:space:]]*--prompt-suggestions([[:space:]=]|$)' "$octiq_help" >/dev/null "#,
    r#"&& echo --prompt-suggestions true; fi; "#,
    r#"rm -f "$octiq_help""#,
);

/// How many looks `PROBE` takes before it gives up: the first ten 0.1 s
/// apart, the rest 0.5 s, so 5 s and what starting each `sleep` costs.
const PROBE_LOOKS: u32 = 18;

/// The substitution that asks. The shell's own notices stay out of the chat.
fn ask(looks: u32) -> String {
    format!("$({{ octiq_limit={looks}; {PROBE}; }} 2>/dev/null)")
}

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
        line.push_str(&ask(PROBE_LOOKS));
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

    #[cfg(unix)]
    const SHELLS: [&str; 4] = ["/bin/sh", "/bin/zsh", "/bin/bash", "/bin/dash"];

    #[cfg(unix)]
    fn shells() -> impl Iterator<Item = &'static str> {
        SHELLS
            .into_iter()
            .filter(|shell| std::path::Path::new(shell).exists())
    }

    /// A stand-in `claude` in `folder`: `help` answers `--help`; started, it
    /// refuses an option `help` does not list, else says its arguments and
    /// what is left to read.
    #[cfg(unix)]
    fn install(folder: &std::path::Path, help: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(folder).unwrap();
        let program = folder.join("claude");
        // Asked for help it reads its input, as a program might.
        let script = format!(
            "#!/bin/sh\nif [ \"$1\" = --help ]; then cat >/dev/null; {help}; exit; fi\n\
             case \"$*\" in *--prompt-suggestions*) \
             \"$0\" --help </dev/null | grep -q '^ *--prompt-suggestions ' || exit 19;; esac\n\
             echo \"$@\"; cat\n"
        );
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// The launch line as a shell runs it, after `profile`: what the chat
    /// reads from it, and its exit code.
    #[cfg(unix)]
    fn launched(
        shell: &str,
        dir: &std::path::Path,
        path: &str,
        profile: &str,
        line: &str,
    ) -> (String, Option<i32>) {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let mut child = Command::new(shell)
            .arg("-c")
            .arg(format!("{profile}exec {line}"))
            .env("PATH", path)
            // zsh reads `.zshenv` even without `-l`; give it an empty home.
            .env("ZDOTDIR", dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(b"first prompt\n").unwrap();
        drop(stdin);
        let output = child.wait_with_output().unwrap();
        (
            String::from_utf8(output.stdout).unwrap(),
            output.status.code(),
        )
    }

    #[cfg(unix)]
    const LISTED: &str = "echo '  --prompt-suggestions [value]  Turn them on.'";

    /// PATH stays the same while the `claude` it finds changes.
    #[cfg(unix)]
    #[test]
    fn the_flag_follows_the_claude_the_shell_is_about_to_run() {
        let dir = crate::test_dir::TestDir::new("prompt-suggestions");
        let (first, second) = (dir.join("first"), dir.join("second"));
        let path = format!("{}:{}:/usr/bin:/bin", first.display(), second.display());
        let line = applied("claude -p".into(), true);
        let with = (
            "-p --prompt-suggestions true\nfirst prompt\n".into(),
            Some(0),
        );
        let without = ("-p\nfirst prompt\n".to_string(), Some(0));
        for shell in shells() {
            let run = || launched(shell, &dir, &path, "", &line);
            let _ = std::fs::remove_dir_all(&first);
            install(&second, LISTED);
            assert_eq!(run(), with, "{shell}");
            // An older CLI installed ahead of it, which only mentions the flag.
            install(
                &first,
                "echo '  --print  Mentions --prompt-suggestions in passing.'",
            );
            assert_eq!(run(), without, "{shell}");
            install(&first, "echo '  --prompt-suggestions-log <file>'");
            assert_eq!(run(), without, "{shell}");
            install(&first, &format!("{LISTED}; exit 1"));
            assert_eq!(run(), without, "{shell}");
        }
    }

    /// A login profile may define a `claude` function. The one asked for help
    /// is whichever the launch then runs.
    #[cfg(unix)]
    #[test]
    fn a_claude_function_is_asked_only_where_the_launch_runs_it() {
        let dir = crate::test_dir::TestDir::new("prompt-suggestions-function");
        install(&dir, "echo '  --print'");
        let path = format!("{}:/usr/bin:/bin", dir.display());
        let function = format!(
            "claude() {{ if [ \"$1\" = --help ]; then {LISTED}; else echo function \"$@\"; fi; }}; "
        );
        let line = applied("claude -p".into(), true);
        for shell in shells() {
            // zsh alone runs a function for `exec claude`.
            let expected = if shell.ends_with("zsh") {
                "function -p --prompt-suggestions true\n"
            } else {
                "-p\nfirst prompt\n"
            };
            assert_eq!(
                launched(shell, &dir, &path, &function, &line),
                (expected.to_string(), Some(0)),
                "{shell}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_help_that_never_ends_is_cut_off_with_all_it_started() {
        let dir = crate::test_dir::TestDir::new("prompt-suggestions-hang");
        let started = dir.join("started");
        // The help lists the flag, then waits on a child of its own.
        install(
            &dir,
            &format!(
                "{LISTED}; sleep 60 & echo $! >'{}'; wait",
                started.display()
            ),
        );
        let path = format!("{}:/usr/bin:/bin", dir.display());
        // Past the ten quick looks, so both paces of waiting are walked.
        let line = format!("claude -p {}", ask(11));
        for shell in shells() {
            let before = std::time::Instant::now();
            assert_eq!(
                launched(shell, &dir, &path, "", &line),
                ("-p\nfirst prompt\n".to_string(), Some(0)),
                "{shell}"
            );
            assert!(before.elapsed().as_secs() < 30, "{shell}");
            let child = std::fs::read_to_string(&started).unwrap();
            let alive = || {
                std::process::Command::new("/bin/sh")
                    .args(["-c", &format!("kill -0 {} 2>/dev/null", child.trim())])
                    .status()
                    .unwrap()
                    .success()
            };
            // The kill is not waited for, so give the system a moment.
            let patience = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while alive() {
                assert!(std::time::Instant::now() < patience, "{shell} left {child}");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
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
