//! Claude Code's predicted next prompt (`--prompt-suggestions`).
//!
//! With the flag, Claude prints one `{"type":"prompt_suggestion"}` line after
//! some turns' `result`, which the composer shows as ghost text. Each one is
//! an extra model call, so it is asked for only where a person types, and
//! only of a CLI whose `--help` lists the flag: an older CLI refuses an
//! unknown option and the chat would not start.

use super::ChatAgent;
use crate::git_ops::lifespan::process::Process;
use crate::proc::AgentShell;
use serde_json::Value;
use std::process::{Command, Stdio};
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
/// another `claude` comes first on PATH. It runs through the shell and folder
/// of the launch, from the environment the launch starts from (`vars`, passed
/// through `apply_agent_env` like the launch's own) and none of the host's
/// credentials, outside every lock, and ends within `LIMIT` with everything it
/// started. Every doubt is "no".
pub(super) fn takes_flag(shell: &AgentShell, cwd: &str, vars: &[(String, String)]) -> bool {
    asks(shell, cwd, vars, LIMIT, cfg!(windows))
}

fn asks(
    shell: &AgentShell,
    cwd: &str,
    vars: &[(String, String)],
    limit: Duration,
    is_windows: bool,
) -> bool {
    let mut command = shell.command_on(HELP_LINE, is_windows);
    command.current_dir(cwd);
    // `claude --help` has no use for anything the host keeps for its agents:
    // not the token and not what a chat agent proves itself with, whatever
    // the server's own environment holds.
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("OCTIQ_") {
            command.env_remove(name);
        }
    }
    super::apply_agent_env(&mut command, vars.iter().cloned());
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    help_of(command, limit).is_some_and(|help| lists_flag(&help))
}

/// What the command prints to stdout, when it exits well within `limit` and
/// the output ends. Whatever it started is gone by the time this returns.
///
/// The process is a `Process`: on unix its own group, on Windows a job object
/// it is put in before it first runs (it is created suspended), so there is no
/// gap in which a descendant could escape. Dropping it ends the group or job
/// and reaps the process, on every way out: the answer, the limit, an early
/// return. Neither needs `ps`, `awk` or `taskkill`, and neither waits on one.
fn help_of(mut command: Command, limit: Duration) -> Option<String> {
    let mut process = Process::spawn(&mut command).ok()?;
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
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= limit => return None,
            Ok(None) => thread::sleep(Duration::from_millis(10)),
            Err(_) => return None,
        }
    };
    // Whatever it left behind goes too, which also lets the output close.
    drop(process);
    if !status.success() {
        return None;
    }
    let wait = limit.saturating_sub(started.elapsed()).max(DRAIN_GRACE);
    let out = received.recv_timeout(wait).ok()?;
    String::from_utf8(out).ok()
}

/// What a test makes of the probe: what it answers, and what it does while the
/// launch is waiting for it.
#[cfg(test)]
pub(super) mod probe_seam {
    use std::cell::RefCell;

    thread_local! {
        static NEXT: RefCell<Option<Box<dyn FnOnce() -> bool>>> = const { RefCell::new(None) };
    }

    /// The next probe on this thread runs `answer` instead of asking a CLI.
    pub(crate) fn set(answer: impl FnOnce() -> bool + 'static) {
        NEXT.with(|next| *next.borrow_mut() = Some(Box::new(answer)));
    }

    pub(in crate::agent_chat) fn take() -> Option<Box<dyn FnOnce() -> bool>> {
        NEXT.with(|next| next.borrow_mut().take())
    }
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
                Duration::from_millis(1500),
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

    /// The probe is `claude --help`: it gets the project's variables and the
    /// job launcher's, and none of what the host keeps for its agents, whether
    /// the project names it or the server's own environment holds it.
    #[cfg(unix)]
    #[test]
    fn the_probe_is_given_no_host_credential() {
        let dir = crate::test_dir::TestDir::new("prompt-suggestions-env");
        let seen = dir.join("env");
        install(&dir, &format!("env >'{}'; {LISTED}", seen.display()));
        let path = format!("{}:/usr/bin:/bin", dir.display());
        let mut vars = env_of(&dir, &path);
        vars.extend([
            ("OCTIQ_WEB_TOKEN".into(), "project-token".into()),
            ("PROJECT_VARIABLE".into(), "kept".into()),
        ]);
        let inherited = [
            ("OCTIQ_WEB_TOKEN", "server-token"),
            ("OCTIQ_HOOK_PORT", "server-port"),
            ("OCTIQ_CHAT_CAPABILITY", "server-capability"),
        ];
        let before: Vec<_> = inherited
            .iter()
            .map(|(name, _)| std::env::var_os(name))
            .collect();
        for (name, value) in inherited {
            std::env::set_var(name, value);
        }
        let flag = asks(
            &shell_with_profile("/bin/sh", &dir, ""),
            &dir.to_string_lossy(),
            &vars,
            LIMIT,
            false,
        );
        for ((name, _), old) in inherited.iter().zip(before) {
            match old {
                Some(old) => std::env::set_var(name, old),
                None => std::env::remove_var(name),
            }
        }
        assert!(flag);
        let seen = std::fs::read_to_string(&seen).unwrap();
        for credential in [
            "OCTIQ_WEB_TOKEN",
            "OCTIQ_CHAT_CAPABILITY",
            "OCTIQ_HOOK_PORT",
            "server-token",
            "server-capability",
            "project-token",
        ] {
            assert!(!seen.contains(credential), "{credential} reached the probe");
        }
        assert!(seen.contains("PROJECT_VARIABLE=kept"));
    }

    /// The loss: a project that names `OCTIQ_WEB_TOKEN` hands it to the agent,
    /// because the launch and the probe each cleaned their own environment.
    #[test]
    fn the_launch_and_the_probe_clean_their_environment_in_one_place() {
        let mut command = std::process::Command::new("claude");
        super::super::apply_agent_env(
            &mut command,
            [
                ("OCTIQ_WEB_TOKEN".to_string(), "t".to_string()),
                ("KEPT".to_string(), "v".to_string()),
            ],
        );
        let set: std::collections::HashMap<_, _> = command
            .get_envs()
            .map(|(name, value)| (name.to_string_lossy().into_owned(), value.is_some()))
            .collect();
        assert_eq!(set["OCTIQ_WEB_TOKEN"], false, "removed, not merely unset");
        assert_eq!(set["KEPT"], true);
    }

    /// A help that ends well but leaves a descendant holding the output is
    /// not waited for, and the descendant goes (on Windows with the job it
    /// was started in, which no `ps` and no root process is needed for).
    #[cfg(unix)]
    #[test]
    fn a_probe_that_ends_leaves_no_descendant_even_without_ps() {
        let dir = crate::test_dir::TestDir::new("prompt-suggestions-descendant");
        let started = dir.join("started");
        install(
            &dir,
            &format!("sleep 60 & echo $! >'{}'; {LISTED}", started.display()),
        );
        let tools = bare_path(&dir.join("tools"), &["cat", "sleep", "grep"]);
        let path = format!("{}:{tools}", dir.display());
        assert!(asks(
            &shell_with_profile("/bin/sh", &dir, ""),
            &dir.to_string_lossy(),
            &env_of(&dir, &path),
            LIMIT,
            false,
        ));
        let child = std::fs::read_to_string(&started).unwrap();
        let patience = Instant::now() + Duration::from_secs(5);
        while alive(&child) {
            assert!(Instant::now() < patience, "left {child}");
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// One launch of a user chat whose probe takes a while: `during` is what
    /// happens in that time. Answers what the launch said, and whether a
    /// provider process was started.
    #[cfg(unix)]
    fn launch_while_probing(
        name: &str,
        during: impl FnOnce(
                &std::sync::Arc<super::super::ChatManager>,
                &str,
                &std::path::Path,
                &std::path::Path,
            ) + 'static,
    ) -> (Result<(), String>, bool, usize) {
        use super::super::{start_session, Access, ChatManager, Voice};
        let home = crate::profile::tests::Home::with_a_configured_base();
        let _profile = crate::profile::started_in(&home.dir);
        crate::profile::available().unwrap();
        let fixture = crate::test_dir::TestDir::new(name);
        let launched = fixture.join("launched");
        let manager = std::sync::Arc::new(ChatManager::default());
        let key = format!("chat:probe-{}", uuid::Uuid::new_v4().simple());
        let kept = home.kept();
        {
            let (manager, key) = (manager.clone(), key.clone());
            let (profile, kept) = (home.profile(), kept.clone());
            probe_seam::set(move || {
                assert!(
                    manager.sessions.try_lock().is_ok(),
                    "the probe runs with the session table free"
                );
                during(&manager, &key, &profile, &kept);
                true
            });
        }
        super::super::launch_seam::set(format!(
            "/bin/sh -c 'echo launched >\"{}\"; while read -r line; do :; done'",
            launched.display()
        ));
        let result = start_session(
            manager.clone(),
            Voice::host(key.clone()),
            fixture.to_string_lossy().into_owned(),
            ChatAgent::Claude,
            None,
            Some(Access::Read),
            Some("hello".into()),
            None,
            None,
            None,
            None,
            None,
            None,
            Some(format!("user-{name}")),
            true,
            None,
        );
        let deadline = Instant::now() + Duration::from_millis(300);
        while !launched.exists() && result.is_ok() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        let left = manager.sessions.lock().unwrap().len();
        let did_launch = launched.exists();
        manager.test_finish(&key);
        let _ = super::super::end_process(&manager, &key);
        if kept.exists() {
            home.move_back();
        }
        (result, did_launch, left)
    }

    /// The control: the harness does start a provider when nothing changes in
    /// the probe's time, so the two refusals below mean something.
    #[cfg(unix)]
    #[test]
    fn a_launch_whose_probe_changed_nothing_starts_the_provider() {
        let (result, launched, _) = launch_while_probing("probe-control", |_, _, _, _| {});
        assert_eq!(result, Ok(()));
        assert!(launched);
    }

    /// The loss: a Stop that lands while the CLI is being asked is answered
    /// "no such chat" (nothing runs yet) and the provider starts anyway.
    #[cfg(unix)]
    #[test]
    fn a_stop_during_the_probe_refuses_the_launch() {
        let (result, launched, left) = launch_while_probing("probe-stop", |manager, key, _, _| {
            assert_eq!(
                super::super::chat_interrupt_impl(manager, key.into()).map(|_| ()),
                Err("no such chat".to_string())
            );
        });
        assert_eq!(result, Err(super::super::STOPPED_DURING_LAUNCH.to_string()));
        assert!(!launched, "no provider after a Stop");
        assert_eq!(left, 0);
    }

    /// The loss: the profile folder goes away while the CLI is being asked,
    /// and a fresh chat (nothing to resume) starts without a place to write.
    #[cfg(unix)]
    #[test]
    fn a_profile_that_goes_during_the_probe_refuses_the_launch() {
        let (result, launched, left) =
            launch_while_probing("probe-profile", |_, _, profile, kept| {
                std::fs::rename(profile, kept).unwrap();
            });
        assert!(result.is_err(), "{result:?}");
        assert!(!launched, "no provider without a profile folder");
        assert_eq!(left, 0);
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
