//! The `git` every agent launch finds first on its `PATH`: it refuses
//! `git worktree add` and `move`, and a write in a folder a worker holds
//! (`write_guard`), and otherwise runs the real `git`.
//!
//! The person decided on it: the other guards read a command before it runs,
//! and a provider that asks for no approval (Codex at Full access,
//! Antigravity) gave them nothing to read. What it does not see is a `git`
//! started by its absolute path, a program that starts `git.exe` itself on
//! Windows (only a shell finds `git.cmd`), a `PATH` rebuilt after the launch
//! (`bash -lc`), or an alias. The host's own `git` never passes here.
//!
//! No repository is exempt, a throwaway one in the temporary folder included:
//! which repository an invocation acts on is the caller's to spell (`--git-dir`,
//! `GIT_DIR`, ...), so an exemption by place is one every project can borrow. A
//! test that needs a worktree makes it as the host does, with `host_git`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use crate::write_guard;

/// The real `git`, as the launch's shell found it.
pub const REAL_ENV: &str = "OCTIQ_REAL_GIT";

fn shim_dir() -> Option<PathBuf> {
    Some(crate::paths::home_dir()?.join(".octiqflow").join("shim"))
}

/// `~/.octiqflow/shim/git` (and `git.cmd` on Windows), written when missing or
/// out of date. Its folder, or `None` when it could not be written: a chat
/// starts all the same, with the other guards.
pub(crate) fn ensure() -> Option<PathBuf> {
    ensure_why().ok()
}

/// `ensure`, with the reason when there is no shim.
pub(crate) fn ensure_why() -> Result<PathBuf, String> {
    static WRITING: Mutex<()> = Mutex::new(());
    let _one = WRITING
        .lock()
        .map_err(|_| "the shim lock is poisoned".to_string())?;
    let exe = std::env::current_exe().map_err(|why| format!("the server's own path: {why}"))?;
    let exe = exe.to_string_lossy();
    let dir = shim_dir().ok_or("there is no home folder")?;
    let mut files = vec![(dir.join("git"), sh_shim(&exe, cfg!(windows)))];
    if cfg!(windows) {
        files.push((dir.join("git.cmd"), cmd_shim(&exe)));
    }
    for (path, text) in files {
        if std::fs::read_to_string(&path).ok().as_deref() == Some(text.as_str()) {
            continue;
        }
        if let Err(why) = crate::profile::make_dir(&dir).and_then(|()| {
            std::fs::write(&path, &text).map_err(|e| format!("{}: {e}", path.display()))
        }) {
            eprintln!("[guard] the git shim could not be written: {why}");
            return Err(why);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
        }
    }
    Ok(dir)
}

/// What the agent is told of a chat that starts without the shim.
pub(crate) const MISSING_NOTE: &str = "[OctiqFlow] The git guard is off for this chat: the host could not install its git shim, so `git worktree add` is not refused here. Do not create or move a git worktree; the person makes it.";

/// What the person is shown of it, in short words.
fn missing_notice(why: &str) -> String {
    format!("Git worktree guard is off for this chat: the git shim could not be written ({why}). The agent was told not to create worktrees.")
}

/// Chats already told the shim is missing, until it is back.
fn told() -> &'static Mutex<std::collections::HashSet<String>> {
    static TOLD: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
    TOLD.get_or_init(Default::default)
}

/// The shim a launch of `key` puts in front of its agent's `PATH`. When it
/// cannot be written the chat still starts: the person sees one notice in the
/// chat and the agent is owed the line saying so on its next prompt, both once
/// until the shim is written again; every launch asks `ensure` afresh, and the
/// reason is in the diagnostics log each time.
pub(crate) fn for_launch(agent: crate::agent_provider::AgentKind, key: &str) -> Option<PathBuf> {
    launched(agent, key, ensure_why())
}

/// `for_launch` for a shim that was, or was not, written.
fn launched(
    agent: crate::agent_provider::AgentKind,
    key: &str,
    shim: Result<PathBuf, String>,
) -> Option<PathBuf> {
    match shim {
        Ok(dir) => {
            told().lock().unwrap_or_else(|e| e.into_inner()).remove(key);
            Some(dir)
        }
        Err(why) => {
            crate::diagnostics::record(agent, key, "git-shim-missing", &why);
            let first = told()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(key.to_string());
            if first {
                crate::chat_recover::append_note(key, MISSING_NOTE.to_string());
                crate::agent_chat::record_chat_event(
                    key,
                    serde_json::json!({
                        "type": "octiq_git_guard_off",
                        "text": missing_notice(&why),
                    }),
                );
            }
            None
        }
    }
}

/// A Windows path as Git Bash reads it: `/c/…`.
fn bash_path(path: &str, windows: bool) -> String {
    if !windows {
        return path.to_string();
    }
    let forward = path.replace('\\', "/");
    match forward.as_bytes() {
        [drive, b':', b'/', ..] if drive.is_ascii_alphabetic() => format!(
            "/{}{}",
            (*drive as char).to_ascii_lowercase(),
            &forward[2..]
        ),
        _ => forward,
    }
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// The POSIX shim. With the server's binary gone it is the real `git`, so a
/// moved build never leaves an agent without one.
pub(crate) fn sh_shim(exe: &str, windows: bool) -> String {
    let exe = quoted(&bash_path(exe, windows));
    format!(
        "#!/bin/sh\n# Written by OctiqFlow: git, as an agent's chat sees it.\nif [ -x {exe} ]; then exec {exe} git-shim \"$@\"; fi\nif [ -n \"${REAL_ENV}\" ]; then exec \"${REAL_ENV}\" \"$@\"; fi\necho 'git: not found' >&2\nexit 127\n"
    )
}

/// The `cmd` shim, for PowerShell and cmd on Windows.
pub(crate) fn cmd_shim(exe: &str) -> String {
    format!(
        "@echo off\r\nrem Written by OctiqFlow: git, as an agent's chat sees it.\r\nif exist \"{exe}\" goto host\r\n\"%{REAL_ENV}%\" %*\r\nexit /b %errorlevel%\r\n:host\r\n\"{exe}\" git-shim %*\r\nexit /b %errorlevel%\r\n"
    )
}

/// What the launch line runs before the agent: note the real `git`, then put
/// the shim in front of it. In the line, not the environment, because a login
/// shell's profile rebuilds `PATH` and leaves what was in it behind.
pub(crate) fn launch_prefix(dir: &Path, windows: bool) -> String {
    let found = if windows {
        "$(cygpath -w \"$(command -v git)\" 2>/dev/null)"
    } else {
        "$(command -v git)"
    };
    let dir = quoted(&bash_path(&dir.to_string_lossy(), windows));
    format!("{REAL_ENV}=\"{found}\"; export {REAL_ENV}; PATH={dir}:\"$PATH\"; export PATH; ")
}

/// The line every shim script carries.
const MARK: &str = "Written by OctiqFlow: git";

/// Whether `file` is a shim script, this home's or another's: a server started
/// by an agent has the outer one on its `PATH`.
fn is_shim(file: &Path) -> bool {
    let mut head = [0u8; 128];
    let read = std::fs::File::open(file)
        .and_then(|mut file| std::io::Read::read(&mut file, &mut head))
        .unwrap_or(0);
    head[..read]
        .windows(MARK.len())
        .any(|window| window == MARK.as_bytes())
}

/// The `git` the host itself runs: plain `git`, unless this server or test run
/// was started by an agent and so has its shim first on `PATH`; then the one
/// behind the shim. The host's own worktrees never pass it.
pub(crate) fn host_git() -> &'static OsString {
    static GIT: OnceLock<OsString> = OnceLock::new();
    GIT.get_or_init(|| {
        behind_shim(
            std::env::var_os(REAL_ENV),
            std::env::var_os("PATH"),
            cfg!(windows),
        )
        .map_or_else(|| "git".into(), PathBuf::into_os_string)
    })
}

/// The real `git`, when the first one on `PATH` is a shim.
pub(crate) fn behind_shim(
    named: Option<OsString>,
    path: Option<OsString>,
    windows: bool,
) -> Option<PathBuf> {
    let program = if windows { "git.exe" } else { "git" };
    let first = std::env::split_paths(path.as_ref()?)
        .map(|dir| dir.join(program))
        .find(|file| file.is_file())?;
    is_shim(&first).then(|| real_git(named, path, None, windows))?
}

/// The `git` to run: the one the launch named, else the first on `PATH`; never
/// one in the shim's own folder or a shim script, so it cannot run itself.
pub(crate) fn real_git(
    named: Option<OsString>,
    path: Option<OsString>,
    shim: Option<&Path>,
    windows: bool,
) -> Option<PathBuf> {
    let shim = shim.and_then(|dir| crate::paths::canonicalize(dir).ok());
    let usable = |candidate: PathBuf| {
        let real = crate::paths::canonicalize(&candidate).ok()?;
        let inside = shim.as_deref().is_some_and(|dir| real.starts_with(dir));
        (candidate.is_absolute() && candidate.is_file() && !inside && !is_shim(&candidate))
            .then_some(candidate)
    };
    let program = if windows { "git.exe" } else { "git" };
    if let Some(named) = named.filter(|named| !named.is_empty()).map(PathBuf::from) {
        let mut exe = named.clone().into_os_string();
        exe.push(".exe");
        if let Some(found) = usable(named).or_else(|| usable(PathBuf::from(exe))) {
            return Some(found);
        }
    }
    std::env::split_paths(&path?).find_map(|dir| usable(dir.join(program)))
}

/// Whether these arguments are the ones typed. The shim sees them after the
/// shell expanded them, so a typed word the shell rewrites matches any.
fn as_typed(typed: &[String], asked: &[String]) -> bool {
    typed.len() == asked.len()
        && typed
            .iter()
            .zip(asked)
            .all(|(typed, asked)| typed == asked || typed.contains(['$', '`', '~', '*', '?', '{']))
}

/// Why this invocation may not run. `guard` is the chat's guard files.
pub(crate) fn refusal(args: &[String], cwd: &Path, guard: Option<&Path>) -> Option<String> {
    refusal_in(args, cwd, guard, &[])
}

/// The repository selection a process carries in its own environment.
fn selection_env() -> Vec<(String, String)> {
    ["GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR"]
        .iter()
        .filter_map(|name| {
            std::env::var_os(name).map(|value| (name.to_string(), value.to_string_lossy().into()))
        })
        .collect()
}

/// `refusal` for a run whose environment selects `env`: `GIT_DIR` and
/// `GIT_WORK_TREE` aim a command at a folder as `--git-dir` and `--work-tree`
/// do.
pub(crate) fn refusal_in(
    args: &[String],
    cwd: &Path,
    guard: Option<&Path>,
    env: &[(String, String)],
) -> Option<String> {
    let git = write_guard::git_in(args, cwd, env);
    if !git.writes {
        return None;
    }
    // The person's own `!` command: what it asks of `git` is theirs.
    let typed = guard.and_then(write_guard::own_command).is_some_and(|own| {
        crate::worktree_guard::commands(&own).iter().any(|command| {
            let words = crate::worktree_guard::unwrapped(&command.words);
            words.split_first().is_some_and(|(first, rest)| {
                let own = write_guard::git(rest, cwd);
                crate::worktree_guard::program(first) == "git"
                    && own.subcommand == git.subcommand
                    && as_typed(&own.args, &git.args)
            })
        })
    });
    if typed {
        return None;
    }
    if git.adds_worktree {
        return Some(crate::worktree_guard::REFUSAL.into());
    }
    let holds = match guard.map(write_guard::holds) {
        None => return None,
        Some(Err(why)) => return Some(write_guard::unread(&why)),
        Some(Ok(holds)) => holds,
    };
    git.dirs
        .iter()
        .find_map(|dir| write_guard::held(dir, &holds))
        .map(write_guard::locked)
}

/// `octiq-server git-shim <args…>`: refuse, or become the real `git`.
pub fn main(args: Vec<OsString>) -> i32 {
    let Some(real) = real_git(
        std::env::var_os(REAL_ENV),
        std::env::var_os("PATH"),
        shim_dir().as_deref(),
        cfg!(windows),
    ) else {
        eprintln!("git: not found");
        return 127;
    };
    let words = args
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    let cwd = std::env::current_dir().unwrap_or_default();
    let guard = write_guard::from_env();
    if let Some(why) = refusal_in(&words, &cwd, guard.as_deref(), &selection_env()) {
        eprintln!("{why}");
        return 128;
    }
    let mut command = std::process::Command::new(&real);
    command.args(&args);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let why = command.exec();
        eprintln!("git: {why}");
        127
    }
    #[cfg(not(unix))]
    match command.status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(why) => {
            eprintln!("git: {why}");
            127
        }
    }
}

#[cfg(test)]
#[path = "git_shim_tests.rs"]
mod tests;
