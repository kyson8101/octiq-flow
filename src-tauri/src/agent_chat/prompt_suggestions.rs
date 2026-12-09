//! Claude Code's predicted next prompt (`--prompt-suggestions`).
//!
//! With the flag, Claude prints one `{"type":"prompt_suggestion"}` line after
//! some turns' `result`, which the composer shows as ghost text. Each one is
//! an extra model call, so it is asked for only where a person types, and
//! only of a CLI whose `--help` lists the flag: an older CLI refuses an
//! unknown option and the chat would not start.

use super::ChatAgent;
use crate::proc::AgentShell;
use serde_json::Value;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// The line the probe runs. `exec claude`, as the launch line says it, finds
/// the same program in every shell: sh and bash pass over a function of that
/// name, zsh runs it. Its input is not the chat's, which carries the first
/// prompt (the probe's is closed).
const HELP_LINE: &str = "exec claude --help";

/// How long `claude --help` may take before it is given up on.
const LIMIT: Duration = Duration::from_secs(5);

/// How long the output may take to close once the process is gone.
const DRAIN_GRACE: Duration = Duration::from_millis(250);

/// The most help text read. A listing is a few kilobytes.
const MOST_READ: u64 = 1 << 20;

/// Whether the `claude` the launch is about to run lists `--prompt-suggestions`
/// in its help. Asked on every launch, so nothing remembered can go stale when
/// another `claude` comes first on PATH. It runs through the shell, folder and
/// environment of the launch, outside every lock, and ends within `LIMIT` with
/// everything it started. Every doubt is "no".
pub(super) fn takes_flag(shell: &AgentShell, cwd: &str, env: &[(String, String)]) -> bool {
    asks(shell, cwd, env, LIMIT, cfg!(windows))
}

fn asks(
    shell: &AgentShell,
    cwd: &str,
    env: &[(String, String)],
    limit: Duration,
    is_windows: bool,
) -> bool {
    let mut command = shell.command_on(HELP_LINE, is_windows);
    command
        .current_dir(cwd)
        .envs(env.iter().cloned())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    help_of(command, limit).is_some_and(|help| lists_flag(&help))
}

/// A process this module started, with everything it started in turn. Dropping
/// it ends them all and reaps the one it owns, on every way out.
struct Started {
    child: Child,
    /// The process itself has exited and been reaped (descendants may not).
    exited: bool,
    ended: bool,
}

impl Started {
    fn spawn(mut command: Command) -> Option<Self> {
        crate::proc::no_console(&mut command);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // Its own group, so one signal reaches all of its descendants
            // without reading anyone's process table.
            command.process_group(0);
        }
        command.spawn().ok().map(|child| Self {
            child,
            exited: false,
            ended: false,
        })
    }

    fn end_tree(&mut self) {
        if std::mem::replace(&mut self.ended, true) {
            return;
        }
        #[cfg(unix)]
        // SAFETY: a plain signal to the group this process leads.
        unsafe {
            libc::kill(-(self.child.id() as libc::pid_t), libc::SIGKILL);
        }
        #[cfg(windows)]
        if !self.exited {
            // Native Windows children are not Git Bash's own; `/T` walks
            // them by parent, which needs the root still there.
            let mut taskkill = Command::new("taskkill");
            taskkill
                .args(["/F", "/T", "/PID", &self.child.id().to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            crate::proc::no_console(&mut taskkill);
            let _ = taskkill.status();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        self.end_tree();
    }
}

/// What the command prints to stdout, when it exits well within `limit` and
/// the output ends. Whatever it started is gone by the time this returns.
fn help_of(command: Command, limit: Duration) -> Option<String> {
    let mut process = Started::spawn(command)?;
    let mut pipe = process.child.stdout.take()?;
    let (sent, received) = mpsc::channel();
    // Not joined: a descendant that outlived the process could hold the pipe.
    thread::spawn(move || {
        let mut out = Vec::new();
        let _ =
            std::io::Read::read_to_end(&mut std::io::Read::take(&mut pipe, MOST_READ), &mut out);
        let _ = sent.send(out);
    });
    let started = Instant::now();
    let status = loop {
        match process.child.try_wait() {
            Ok(Some(status)) => {
                process.exited = true;
                break status;
            }
            Ok(None) if started.elapsed() >= limit => return None,
            Ok(None) => thread::sleep(Duration::from_millis(10)),
            Err(_) => return None,
        }
    };
    // Whatever it left behind goes too, which also lets the output close.
    process.end_tree();
    if !status.success() {
        return None;
    }
    let wait = limit.saturating_sub(started.elapsed()).max(DRAIN_GRACE);
    let out = received.recv_timeout(wait).ok()?;
    String::from_utf8(out).ok()
}

/// Whether a help text has a line that starts with the option itself, not one
/// that only mentions it or names a longer option.
fn lists_flag(help: &str) -> bool {
    help.lines().any(|line| {
        line.trim_start()
            .strip_prefix("--prompt-suggestions")
            .is_some_and(|rest| {
                rest.chars()
                    .next()
                    .is_none_or(|next| next.is_whitespace() || next == '=')
            })
    })
}

/// Whether this launch asks for suggestions: a Claude chat the person types
/// into.
pub(super) fn wanted(agent: ChatAgent, worker: bool, seat: bool) -> bool {
    agent == ChatAgent::Claude && !worker && !seat
}

/// The launch line, asking for suggestions when the CLI it starts takes the
/// flag.
pub(super) fn applied(mut line: String, takes_flag: bool) -> String {
    if takes_flag {
        line.push_str(" --prompt-suggestions true");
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
        }
        assert_eq!(applied("claude".into(), false), "claude");
        assert_eq!(
            applied("claude -p".into(), true),
            "claude -p --prompt-suggestions true"
        );
    }

    #[test]
    fn only_a_line_that_starts_with_the_option_lists_it() {
        assert!(lists_flag("  --prompt-suggestions [value]  Turn them on."));
        assert!(lists_flag("--prompt-suggestions=<on|off>"));
        assert!(lists_flag("x\n\t--prompt-suggestions\r\n"));
        assert!(!lists_flag(
            "  --print  Mentions --prompt-suggestions in passing."
        ));
        assert!(!lists_flag("  --prompt-suggestions-log <file>"));
        assert!(!lists_flag(""));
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

    /// `shell` as the launch runs it: `-c` and the line, after `profile` (a
    /// wrapper is what puts a login profile ahead of the line).
    #[cfg(unix)]
    fn shell_with_profile(shell: &str, dir: &std::path::Path, profile: &str) -> AgentShell {
        use std::os::unix::fs::PermissionsExt;
        let wrapper = dir.join("shell-with-profile");
        std::fs::write(
            &wrapper,
            "#!/bin/sh\nshell=$1; profile=$2; line=$4\nexec \"$shell\" -c \"$profile$line\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
        AgentShell {
            program: wrapper.to_string_lossy().into_owned(),
            args: vec![shell.into(), profile.into(), "-c".into()],
        }
    }

    #[cfg(unix)]
    fn env_of(dir: &std::path::Path, path: &str) -> Vec<(String, String)> {
        vec![
            ("PATH".into(), path.into()),
            // zsh reads `.zshenv` even without `-l`; give it an empty home.
            ("ZDOTDIR".into(), dir.to_string_lossy().into_owned()),
        ]
    }

    /// The probe, then the launch line it decides, as a shell runs them: what
    /// the chat reads from the process, and its exit code.
    #[cfg(unix)]
    fn launched(
        shell: &str,
        dir: &std::path::Path,
        path: &str,
        profile: &str,
        is_windows: bool,
    ) -> (String, Option<i32>) {
        use std::io::Write;
        let cwd = dir.to_string_lossy();
        let env = env_of(dir, path);
        let flag = asks(
            &shell_with_profile(shell, dir, profile),
            &cwd,
            &env,
            LIMIT,
            is_windows,
        );
        let line = applied("claude -p".into(), flag);
        let mut child = std::process::Command::new(shell)
            .arg("-c")
            .arg(format!("{profile}exec {line}"))
            .envs(env)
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
        let with = (
            "-p --prompt-suggestions true\nfirst prompt\n".into(),
            Some(0),
        );
        let without = ("-p\nfirst prompt\n".to_string(), Some(0));
        for shell in shells() {
            // The line rides in the environment on Windows; the same shell
            // reads it the same way here.
            for is_windows in [false, true] {
                let run = || launched(shell, &dir, &path, "", is_windows);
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
        for shell in shells() {
            // zsh alone runs a function for `exec claude`.
            let expected = if shell.ends_with("zsh") {
                "function -p --prompt-suggestions true\n"
            } else {
                "-p\nfirst prompt\n"
            };
            assert_eq!(
                launched(shell, &dir, &path, &function, false),
                (expected.to_string(), Some(0)),
                "{shell}"
            );
        }
    }

    /// A folder of links to the named tools only, as a PATH that has no `ps`
    /// and no `awk`.
    #[cfg(unix)]
    fn bare_path(folder: &std::path::Path, tools: &[&str]) -> String {
        std::fs::create_dir_all(folder).unwrap();
        for tool in tools {
            let found = ["/bin", "/usr/bin"]
                .iter()
                .map(|dir| std::path::Path::new(dir).join(tool))
                .find(|path| path.exists())
                .unwrap();
            std::os::unix::fs::symlink(found, folder.join(tool)).unwrap();
        }
        folder.to_string_lossy().into_owned()
    }

    #[cfg(unix)]
    fn alive(pid: &str) -> bool {
        unsafe { libc::kill(pid.trim().parse().unwrap(), 0) == 0 }
    }

    /// A help that lists the flag and then waits on a child of its own, which
    /// holds the output open. No `ps` or `awk` exists to find it with.
    #[cfg(unix)]
    #[test]
    fn a_help_that_never_ends_is_cut_off_with_all_it_started() {
        let dir = crate::test_dir::TestDir::new("prompt-suggestions-hang");
        let started = dir.join("started");
        install(
            &dir,
            &format!(
                "{LISTED}; sleep 60 & echo $! >'{}'; wait",
                started.display()
            ),
        );
        let tools = bare_path(&dir.join("tools"), &["cat", "sleep", "grep"]);
        for tool in ["ps", "awk"] {
            assert!(!std::path::Path::new(&tools).join(tool).exists());
        }
        let path = format!("{}:{tools}", dir.display());
        let cwd = dir.to_string_lossy();
        for shell in shells() {
            let _ = std::fs::remove_file(&started);
            let before = Instant::now();
            let flag = asks(
                &shell_with_profile(shell, &dir, ""),
                &cwd,
                &env_of(&dir, &path),
                Duration::from_millis(600),
                false,
            );
            assert!(!flag, "{shell}: a help that did not end is no yes");
            assert!(before.elapsed() < Duration::from_secs(5), "{shell}");
            let child = std::fs::read_to_string(&started).unwrap();
            // Gone when the probe answers, or within a moment of the system
            // handing the orphan to whoever reaps it.
            let patience = Instant::now() + Duration::from_secs(5);
            while alive(&child) {
                assert!(Instant::now() < patience, "{shell} left {child}");
                thread::sleep(Duration::from_millis(10));
            }
        }
    }

    /// A process that exits but leaves a child holding the output is not
    /// waited on, and the child goes too.
    #[cfg(unix)]
    #[test]
    fn a_child_left_holding_the_output_is_ended_not_waited_for() {
        let dir = crate::test_dir::TestDir::new("prompt-suggestions-left");
        let started = dir.join("started");
        install(
            &dir,
            &format!("{LISTED}; sleep 60 & echo $! >'{}'", started.display()),
        );
        let tools = bare_path(&dir.join("tools"), &["cat", "sleep", "grep"]);
        let path = format!("{}:{tools}", dir.display());
        let before = Instant::now();
        assert!(asks(
            &shell_with_profile("/bin/sh", &dir, ""),
            &dir.to_string_lossy(),
            &env_of(&dir, &path),
            Duration::from_secs(20),
            false,
        ));
        assert!(before.elapsed() < Duration::from_secs(10));
        let child = std::fs::read_to_string(&started).unwrap();
        let patience = Instant::now() + Duration::from_secs(5);
        while alive(&child) {
            assert!(Instant::now() < patience, "left {child}");
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// No `claude`, a folder that is not there, a shell that is not there:
    /// each is a "no", never an error.
    #[cfg(unix)]
    #[test]
    fn a_launch_that_cannot_ask_goes_without_the_flag() {
        let dir = crate::test_dir::TestDir::new("prompt-suggestions-none");
        let cwd = dir.to_string_lossy();
        let path = bare_path(&dir.join("tools"), &["cat"]);
        let shell = shell_with_profile("/bin/sh", &dir, "");
        assert!(!asks(&shell, &cwd, &env_of(&dir, &path), LIMIT, false));
        install(&dir, LISTED);
        let path = format!("{}:{path}", dir.display());
        assert!(asks(&shell, &cwd, &env_of(&dir, &path), LIMIT, false));
        assert!(!asks(
            &shell,
            &format!("{cwd}/gone"),
            &env_of(&dir, &path),
            LIMIT,
            false
        ));
        let missing = AgentShell {
            program: format!("{cwd}/no-such-shell"),
            args: vec!["-c".into()],
        };
        assert!(!asks(&missing, &cwd, &env_of(&dir, &path), LIMIT, false));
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
