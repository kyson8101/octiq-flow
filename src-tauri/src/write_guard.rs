//! What the host keeps a chat's agent from writing, and the command the person
//! typed themselves, which it lets through.
//!
//! Two files a chat under `<profile>/guard/`, named for a hash of the chat's
//! key, so that a hook or the `git` shim (processes of their own, some inside
//! a sandbox) read them without asking the server:
//!
//! - `.lock`: the folders an unsettled worker of the chat's run writes in. One
//!   writer to a folder: while it is held the coordinator reads and talks.
//! - `.own`: the command of the person's `!` message, while that turn runs. A
//!   worktree is the person's to make, and so is what they typed.
//!
//! It reads the command an agent asked to run, not what that goes on to do: a
//! script file, an alias or a program that writes on its own is not seen.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::worktree_guard::{self, commands, inner_script, program, unwrapped, Simple};

/// Names a chat's guard files to what its agent starts.
pub const ENV: &str = "OCTIQ_GUARD";

/// How deep `sh -c` inside `sh -c` is followed.
const DEPTH: usize = 4;

/// The `!` messages kept: enough for every queued one.
const TYPED: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hold {
    /// The folder a worker writes in.
    pub root: String,
    /// The title of its task, for the refusal.
    pub task: String,
}

impl Hold {
    /// Stands for a list that could not be read: any folder may be held.
    fn anywhere() -> Self {
        Self {
            root: String::new(),
            task: String::new(),
        }
    }

    fn covers(&self, path: &Path) -> bool {
        self.root.is_empty() || path.starts_with(resolve(Path::new("/"), &self.root))
    }
}

fn dir() -> PathBuf {
    crate::profile::profile_dir().join("guard")
}

pub(crate) fn base_in(dir: &Path, chat_key: &str) -> PathBuf {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(chat_key.as_bytes());
    dir.join(
        digest[..16]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>(),
    )
}

/// The path, without an extension, of a chat's guard files.
pub fn base(chat_key: &str) -> PathBuf {
    base_in(&dir(), chat_key)
}

/// The guard files of the chat whose agent started this process.
pub fn from_env() -> Option<PathBuf> {
    std::env::var_os(ENV)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// What the chat's lock holds. Only a lock that is not there holds nothing:
/// one that cannot be read or parsed is an error, never an empty list.
pub(crate) fn holds(base: &Path) -> Result<Vec<Hold>, String> {
    let path = base.with_extension("lock");
    let why = |e: String| format!("{}: {e}", path.display());
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| why(e.to_string())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(why(e.to_string())),
    }
}

/// A test's look at the guard files between two steps of `sync`.
#[cfg(test)]
thread_local! {
    pub(crate) static BETWEEN_STEPS: std::cell::RefCell<Option<Box<dyn Fn()>>> =
        std::cell::RefCell::new(None);
}

fn step() {
    #[cfg(test)]
    BETWEEN_STEPS.with(|hook| {
        if let Some(hook) = hook.borrow().as_ref() {
            hook();
        }
    });
}

/// Make `dir`'s lock files say exactly `wanted`, by chat key.
pub(crate) fn sync(dir: &Path, wanted: &BTreeMap<String, Vec<Hold>>) -> Result<(), String> {
    if !wanted.is_empty() {
        crate::profile::make_dir(dir)?;
    }
    let files = wanted
        .iter()
        .map(|(chat, holds)| (base_in(dir, chat).with_extension("lock"), holds))
        .collect::<BTreeMap<_, _>>();
    // Written first, removed after: a lock is never gone before the one that
    // takes its place is there, so there is no moment nothing restricts.
    for (path, holds) in &files {
        let text = serde_json::to_vec(holds).map_err(|e| e.to_string())?;
        // Renamed into place: a reader never sees half a list, which it would
        // read as none.
        let temp = path.with_extension("lock-new");
        std::fs::write(&temp, text)
            .and_then(|()| std::fs::rename(&temp, path))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        step();
    }
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|x| x == "lock") && !files.contains_key(&path) {
            std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            step();
        }
    }
    Ok(())
}

/// The command of a `!` message, as `bangCommand` (web) reads it.
pub fn bang_command(text: &str) -> Option<String> {
    let rest = text.trim_start().strip_prefix('!')?;
    if rest.starts_with(['!', '=', '[']) {
        return None;
    }
    let command = rest.strip_prefix(' ').unwrap_or(rest).replace("\r\n", "\n");
    let command = command.trim_end();
    let first = command.split('\n').next().unwrap_or_default();
    (!first.trim().is_empty()).then(|| command.to_string())
}

/// `!` messages the person sent, by turn id, until the turn reaches the agent.
static PERSON: Mutex<VecDeque<(String, String)>> = Mutex::new(VecDeque::new());

/// The person sent `text` as the turn `turn_id`. Called only where their own
/// words arrive, never for the host's or an agent's.
pub fn person_typed(turn_id: &str, text: &str) {
    let Some(command) = bang_command(text) else {
        return;
    };
    let mut typed = PERSON.lock().unwrap_or_else(|e| e.into_inner());
    typed.push_back((turn_id.to_string(), command));
    while typed.len() > TYPED {
        typed.pop_front();
    }
}

/// A turn is being given to `chat_key`'s agent: the command the person typed
/// in it, if any, is let through from here to the turn's end.
pub(crate) fn turn_delivered(chat_key: &str, turn_id: Option<&str>) {
    let command = turn_id.and_then(|id| {
        let typed = PERSON.lock().unwrap_or_else(|e| e.into_inner());
        typed
            .iter()
            .find(|(turn, _)| turn == id)
            .map(|(_, command)| command.clone())
    });
    let base = base(chat_key);
    let Some(command) = command else {
        return forget(&base);
    };
    let written = base
        .parent()
        .map_or(Ok(()), crate::profile::make_dir)
        .and_then(|()| {
            std::fs::write(base.with_extension("own"), command).map_err(|e| e.to_string())
        });
    if let Err(why) = written {
        eprintln!("[guard] the person's command could not be noted: {why}");
    }
}

/// The turn is over, and so is what it let through.
pub(crate) fn turn_ended(chat_key: &str) {
    forget(&base(chat_key));
}

fn forget(base: &Path) {
    let _ = std::fs::remove_file(base.with_extension("own"));
}

pub(crate) fn own_command(base: &Path) -> Option<String> {
    std::fs::read_to_string(base.with_extension("own")).ok()
}

/// The script an agent asked a shell for, out of the `sh -c` it may be in.
fn script_of(input: &Value) -> Option<String> {
    let words = match input.get("command")? {
        Value::String(script) => match commands(script).as_slice() {
            [only] if only.writes.is_empty() => only.words.clone(),
            _ => return Some(script.clone()),
        },
        Value::Array(words) => words
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        _ => return None,
    };
    let inner = words
        .split_first()
        .and_then(|(first, rest)| inner_script(&program(first), rest));
    inner.or_else(|| match input.get("command")? {
        Value::String(script) => Some(script.clone()),
        _ => Some(words.join(" ")),
    })
}

/// Why this tool call of a chat's agent may not run. `base` is the chat's
/// guard files; without them only the worktree rule is left.
pub fn check(base: Option<&Path>, cwd: &str, tool: &str, input: &Value) -> Option<String> {
    let typed = base.and_then(own_command);
    if typed.is_some_and(|own| script_of(input).is_some_and(|asked| asked.trim() == own.trim())) {
        return None;
    }
    if let Some(reason) = worktree_guard::refusal(tool, input) {
        return Some(reason.into());
    }
    match holds(base?) {
        Ok(holds) => written(cwd, tool, input, &holds).map(locked),
        // What only reads still runs.
        Err(why) => written(cwd, tool, input, &[Hold::anywhere()]).map(|_| unread(&why)),
    }
}

pub(crate) fn unread(why: &str) -> String {
    format!(
        "Refused: the write lock of this chat could not be read ({why}), so whether a worker is writing here is not known. Keep reading and coordinating, do not write by another way, and tell the person."
    )
}

/// The `task` of a hold that is not a writer's but a batch process's own wait
/// for its claim: the process may write nothing until it has made it.
pub(crate) const UNCLAIMED: &str = "batch-claim-pending";

pub(crate) fn locked(hold: &Hold) -> String {
    if hold.task == UNCLAIMED {
        return format!(
            "Refused: this batch has not claimed its tasks, so nothing is written in {} yet. Call orchestration_batch_claim with the head task first.",
            hold.root
        );
    }
    format!(
        "Refused: the task \"{}\" is writing in {}, and one writer works in a folder at a time. Keep reading and coordinating, and make your change after it settles. Do not write there by another way.",
        hold.task, hold.root
    )
}

/// The hold this tool call would write under.
fn written<'a>(cwd: &str, tool: &str, input: &Value, holds: &'a [Hold]) -> Option<&'a Hold> {
    if holds.is_empty() {
        return None;
    }
    let cwd = resolve(Path::new("/"), cwd);
    if matches!(tool, "Edit" | "Write" | "MultiEdit" | "NotebookEdit") {
        let target = ["file_path", "notebook_path", "path"]
            .iter()
            .find_map(|key| input.get(*key).and_then(Value::as_str));
        let target = target.map_or_else(|| cwd.clone(), |path| resolve(&cwd, path));
        // A grant on a folder above the held one reaches into it.
        return holds.iter().find(|hold| {
            hold.covers(&target) || resolve(Path::new("/"), &hold.root).starts_with(&target)
        });
    }
    match input.get("command")? {
        Value::String(script) => script_writes(script, cwd, Vec::new(), holds, DEPTH),
        Value::Array(words) => {
            let command = Simple {
                words: words
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect(),
                writes: Vec::new(),
            };
            command_writes(&command, &mut cwd.clone(), &mut Vec::new(), holds, DEPTH)
        }
        _ => None,
    }
}

fn script_writes<'a>(
    script: &str,
    mut cwd: PathBuf,
    mut env: Vec<(String, String)>,
    holds: &'a [Hold],
    depth: usize,
) -> Option<&'a Hold> {
    commands(script)
        .iter()
        .find_map(|command| command_writes(command, &mut cwd, &mut env, holds, depth))
}

/// `NAME=value` as a shell reads an assignment.
fn assignment(word: &str) -> Option<(String, String)> {
    let (name, value) = word.split_once('=')?;
    (!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .then(|| (name.to_string(), value.to_string()))
}

/// The assignments that stand in front of the program (`GIT_DIR=x git ...`,
/// `env GIT_DIR=x git ...`), which `unwrapped` drops.
fn assigned_before(words: &[String]) -> Vec<(String, String)> {
    let kept = unwrapped(words).len();
    words[..words.len() - kept]
        .iter()
        .filter_map(|word| assignment(word))
        .collect()
}

/// Keep what a shell would keep after this command: `NAME=value` and
/// `export NAME=value` set it for the commands after, `unset NAME` drops it.
fn remember_env(words: &[String], env: &mut Vec<(String, String)>) {
    let words = &words[words.len() - unwrapped(words).len()..];
    let set = |env: &mut Vec<(String, String)>, name: String, value: String| {
        env.retain(|(have, _)| *have != name);
        env.push((name, value));
    };
    let Some((first, rest)) = words.split_first() else {
        return;
    };
    match program(first).as_str() {
        "export" | "declare" | "typeset" | "readonly" | "local" => {
            for (name, value) in rest.iter().filter_map(|word| assignment(word)) {
                set(env, name, value);
            }
        }
        "unset" => env.retain(|(have, _)| !rest.contains(have)),
        _ => {}
    }
}

/// `path` under one of the held folders.
pub(crate) fn held<'a>(path: &Path, holds: &'a [Hold]) -> Option<&'a Hold> {
    holds.iter().find(|hold| hold.covers(path))
}

fn command_writes<'a>(
    command: &Simple,
    cwd: &mut PathBuf,
    env: &mut Vec<(String, String)>,
    holds: &'a [Hold],
    depth: usize,
) -> Option<&'a Hold> {
    for target in &command.writes {
        if !matches!(target.as_str(), "/dev/null" | "/dev/stderr" | "/dev/stdout")
            && !target.eq_ignore_ascii_case("nul")
            && !target.eq_ignore_ascii_case("$null")
        {
            if let Some(hold) = held(&resolve(cwd, target), holds) {
                return Some(hold);
            }
        }
    }
    let words = unwrapped(&command.words);
    // A bare `NAME=value` or an `export`/`unset` reaches what follows.
    let mut here = env.clone();
    for (name, value) in assigned_before(&command.words) {
        here.retain(|(have, _)| *have != name);
        here.push((name, value));
    }
    if words.is_empty() {
        // Only assignments: they are the shell's own from now on.
        *env = here;
        return None;
    }
    remember_env(&command.words, env);
    let (first, rest) = words.split_first()?;
    // `command -v rm` only looks a program up.
    if command.words.first().is_some_and(|w| w == "command")
        && command.words.get(1).is_some_and(|w| w == "-v" || w == "-V")
    {
        return None;
    }
    let name = program(first);
    if matches!(name.as_str(), "cd" | "pushd" | "set-location") {
        let to = rest.iter().find(|w| !w.starts_with('-'));
        *cwd = resolve(cwd, to.map_or("~", String::as_str));
        return None;
    }
    if depth > 0 {
        if let Some(script) = inner_script(&name, rest) {
            return script_writes(&script, cwd.clone(), here, holds, depth - 1);
        }
    }
    let (from, args) = if name == "git" {
        let git = git_in(rest, cwd, &here);
        if !git.writes {
            return None;
        }
        (git.dirs, git.args)
    } else if only_reads(&name, rest) {
        return None;
    } else {
        (vec![cwd.clone()], rest.to_vec())
    };
    let base = from.first().cloned().unwrap_or_else(|| cwd.clone());
    from.iter().find_map(|dir| held(dir, holds)).or_else(|| {
        args.iter().find_map(|arg| {
            let value = match arg.split_once('=') {
                Some((option, value)) if option.starts_with('-') => value,
                _ if arg.starts_with('-') => return None,
                _ => arg,
            };
            held(&resolve(&base, value), holds)
        })
    })
}

/// What one `git` invocation would do, and where.
pub(crate) struct Git {
    /// The folder it acts in (after `-C`), then any `--git-dir`/`--work-tree`.
    pub dirs: Vec<PathBuf>,
    pub subcommand: String,
    /// What follows the subcommand.
    pub args: Vec<String>,
    /// Whether it changes a checkout or what is recorded about one.
    pub writes: bool,
    /// Whether it puts a worktree where there was none.
    pub adds_worktree: bool,
}

pub(crate) fn git(words: &[String], cwd: &Path) -> Git {
    git_in(words, cwd, &[])
}

/// The repository selection `env` makes for a `git` run, as it reads them:
/// the first of `NAMES` that is set. The last assignment of a name wins.
fn selected(env: &[(String, String)], name: &str) -> Option<String> {
    env.iter()
        .rev()
        .find(|(have, _)| have == name)
        .map(|(_, value)| value.clone())
}

/// `git(words, cwd)` for a run whose environment is `env` (only
/// `GIT_DIR`, `GIT_WORK_TREE` and `GIT_COMMON_DIR` are read). Which repository
/// and checkout it acts in is what Git itself would decide with every option
/// applied, in any order: `-C` moves to its folder first, whatever is given
/// before or after, and then a relative `--git-dir`, `--work-tree` or variable
/// is read from there. An option wins over its variable, and either wins over
/// `-c core.worktree`.
pub(crate) fn git_in(words: &[String], cwd: &Path, env: &[(String, String)]) -> Git {
    let mut dir = cwd.to_path_buf();
    let mut git_dir: Option<String> = None;
    let mut work_tree: Option<String> = None;
    let mut configured_tree: Option<String> = None;
    let mut at = 0;
    while let Some(word) = words.get(at) {
        let next = words.get(at + 1);
        match word.as_str() {
            "-C" => {
                if let Some(path) = next {
                    dir = resolve(&dir, path);
                }
                at += 2;
            }
            "-c" => {
                if let Some(value) = next.and_then(|pair| pair.strip_prefix("core.worktree=")) {
                    configured_tree = Some(value.to_string());
                }
                at += 2;
            }
            "--namespace" | "--attr-source" | "--config-env" | "--super-prefix"
            | "--shallow-file" => at += 2,
            "--git-dir" => {
                git_dir = next.cloned().or(git_dir);
                at += 2;
            }
            "--work-tree" => {
                work_tree = next.cloned().or(work_tree);
                at += 2;
            }
            option if option.starts_with('-') => {
                if let Some((name, path)) = option.split_once('=') {
                    match name {
                        "--git-dir" => git_dir = Some(path.to_string()),
                        "--work-tree" => work_tree = Some(path.to_string()),
                        _ => {}
                    }
                }
                at += 1;
            }
            _ => break,
        }
    }
    let subcommand = words.get(at).cloned().unwrap_or_default();
    let args = words.get(at + 1..).unwrap_or_default().to_vec();
    let mut dirs = vec![dir.clone()];
    let chosen = [
        git_dir.or_else(|| selected(env, "GIT_DIR")),
        work_tree
            .or_else(|| selected(env, "GIT_WORK_TREE"))
            .or(configured_tree),
        selected(env, "GIT_COMMON_DIR"),
    ];
    dirs.extend(
        chosen
            .iter()
            .flatten()
            .filter(|path| !path.is_empty())
            .map(|path| resolve(&dir, path)),
    );
    let adds_worktree = subcommand == "worktree"
        && args
            .first()
            .is_some_and(|next| next == "add" || next == "move");
    Git {
        writes: !git_reads(&subcommand, &args),
        adds_worktree,
        dirs,
        subcommand,
        args,
    }
}

fn git_reads(subcommand: &str, args: &[String]) -> bool {
    let first = args.first().map(String::as_str);
    let has = |options: &[&str]| {
        args.iter()
            .any(|arg| options.contains(&arg.split('=').next().unwrap_or(arg)))
    };
    let bare = args.iter().all(|arg| arg.starts_with('-'));
    match subcommand {
        "" | "status" | "log" | "diff" | "show" | "rev-parse" | "ls-files" | "ls-tree"
        | "ls-remote" | "cat-file" | "blame" | "annotate" | "grep" | "shortlog" | "describe"
        | "merge-base" | "rev-list" | "for-each-ref" | "show-ref" | "name-rev" | "fetch"
        | "version" | "help" | "whatchanged" | "check-ignore" | "count-objects" | "var"
        | "cherry" | "range-diff" | "diff-tree" | "diff-index" | "diff-files" => true,
        "reflog" => !matches!(first, Some("expire" | "delete")),
        "remote" => matches!(first, None | Some("-v" | "--verbose" | "show" | "get-url")),
        "config" => {
            matches!(first, Some("get" | "list"))
                || has(&["--get", "--get-all", "--get-regexp", "--list", "-l"])
        }
        "branch" => {
            !has(&[
                "-d",
                "-D",
                "-m",
                "-M",
                "-c",
                "-C",
                "-f",
                "-u",
                "--delete",
                "--move",
                "--copy",
                "--force",
                "--set-upstream-to",
                "--unset-upstream",
                "--edit-description",
            ]) && (bare
                || has(&[
                    "-l",
                    "--list",
                    "--contains",
                    "--no-contains",
                    "--merged",
                    "--no-merged",
                    "--points-at",
                ]))
        }
        "tag" => {
            !has(&["-d", "--delete", "-a", "-s", "-m", "-f", "--force"])
                && (args.is_empty()
                    || has(&[
                        "-l",
                        "--list",
                        "--contains",
                        "--merged",
                        "--no-merged",
                        "--points-at",
                    ]))
        }
        "stash" => matches!(first, Some("list" | "show")),
        "worktree" => matches!(first, Some("list")),
        _ => false,
    }
}

/// The programs known to leave a checkout as it was. Every other one is taken
/// to write where it is run.
fn only_reads(name: &str, args: &[String]) -> bool {
    let has = |options: &[&str]| {
        args.iter()
            .any(|arg| options.contains(&arg.split('=').next().unwrap_or(arg)))
    };
    let plain = || args.iter().filter(|arg| !arg.starts_with('-')).count();
    match name {
        "echo" | "printf" | "true" | "false" | "test" | "[" | "[[" | "pwd" | "export" | "set"
        | "unset" | "local" | "read" | "return" | "exit" | "break" | "continue" | "shift"
        | "for" | "done" | "fi" | "esac" | "case" | "select" | "popd" | "sleep" | "wait" | "ls"
        | "dir" | "cat" | "head" | "tail" | "wc" | "grep" | "egrep" | "fgrep" | "rg" | "ag"
        | "jq" | "cut" | "tr" | "diff" | "cmp" | "comm" | "file" | "stat" | "du" | "df"
        | "which" | "where" | "type" | "whoami" | "date" | "printenv" | "ps" | "tree"
        | "basename" | "dirname" | "realpath" | "readlink" | "md5" | "md5sum" | "shasum"
        | "sha1sum" | "sha256sum" | "od" | "less" | "more" | "column" | "nl" | "tac" | "rev"
        | "seq" | "expr" | "id" | "uname" | "hostname" | "lsof" | "pgrep" | "strings"
        | "get-content" | "get-childitem" | "get-item" | "get-location" | "select-string"
        | "test-path" => true,
        "sed" => !args
            .iter()
            .any(|a| a.starts_with("-i") || a.starts_with("--in-place")),
        "sort" => !args
            .iter()
            .any(|a| a.starts_with("-o") || a.starts_with("--output")),
        "uniq" => plain() <= 1,
        "xxd" => !has(&["-r"]),
        "yq" => !has(&["-i", "--inplace"]),
        "find" => !has(&[
            "-delete", "-exec", "-execdir", "-ok", "-okdir", "-fprint", "-fprint0", "-fprintf",
            "-fls",
        ]),
        "fd" => !has(&["-x", "-X", "--exec", "--exec-batch"]),
        "awk" => !args
            .iter()
            .any(|a| a.contains('>') || a.contains("system") || a.contains('|')),
        "curl" => !has(&["-o", "-O", "--output", "--remote-name", "--output-dir"]),
        "gh" => !matches!(
            (
                args.first().map(String::as_str),
                args.get(1).map(String::as_str)
            ),
            (Some("repo" | "gist"), Some("clone"))
                | (Some("pr"), Some("checkout"))
                | (Some("run" | "release"), Some("download"))
        ),
        _ => false,
    }
}

/// `raw` as seen from `from`, the way the OS reads it: part by part, a link
/// followed where it is met, so a `..` after a link goes up from the link's
/// target and not from the link's own folder. What does not exist yet keeps
/// its text, and a `..` there only drops the part before it.
pub(crate) fn resolve(from: &Path, raw: &str) -> PathBuf {
    let expanded = match raw.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => crate::paths::home_dir()
            .map_or_else(
                || PathBuf::from(raw),
                |home| home.join(rest.trim_start_matches('/')),
            ),
        _ => PathBuf::from(raw),
    };
    let mut real = PathBuf::new();
    // How many parts of `real` are text of a path that does not exist.
    let mut missing = 0usize;
    for part in from.join(expanded).components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                real.pop();
                missing = missing.saturating_sub(1);
            }
            Component::Normal(name) if missing == 0 => {
                real.push(name);
                match crate::paths::canonicalize(&real) {
                    Ok(found) => real = found,
                    Err(_) => missing = 1,
                }
            }
            Component::Normal(name) => {
                real.push(name);
                missing += 1;
            }
            other => {
                real.push(other);
                if let Ok(found) = crate::paths::canonicalize(&real) {
                    real = found;
                }
            }
        }
    }
    real
}

#[cfg(test)]
#[path = "write_guard_tests.rs"]
mod tests;
