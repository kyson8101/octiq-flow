//! A chat has at most one worktree, and only the person creates it. This is
//! where an agent's own attempt to make another is refused: Claude through the
//! hooks `claude_settings` puts on its launch (`octiq-server guard-worktree`),
//! Codex through its approval requests, Pi through its gate.
//!
//! It reads the command an agent asked to run, not what that command goes on
//! to do: an alias, a script file or a program that runs git itself is not
//! seen. The host's own worktrees are made with `git` directly and never pass
//! here.

use serde_json::{json, Value};

/// The words the agent is given, so it neither retries nor works around it.
pub const REFUSAL: &str = "Refused: a chat has at most one worktree, and only the person creates it. Do not make another one by any other way; keep working in the current folder, or tell the person if the work needs a new worktree (New worktree on a new chat, or Move to a new worktree on this one).";

/// Claude's own tools for entering a worktree, removed from every launch.
pub const CLAUDE_TOOLS: &str = "EnterWorktree,ExitWorktree";

/// How deep `sh -c` inside `sh -c` is followed.
const DEPTH: usize = 4;

/// The hook's and the gates' one question about worktrees. What a chat may
/// write at all is `write_guard::check`, which asks this first.
pub fn refusal(tool_name: &str, input: &Value) -> Option<&'static str> {
    let makes_one = match tool_name {
        "EnterWorktree" => true,
        // A subagent asked to work in a worktree of its own.
        "Agent" | "Task" => input.get("isolation").and_then(Value::as_str) == Some("worktree"),
        _ => match input.get("command") {
            Some(Value::String(command)) => adds_worktree(command),
            Some(Value::Array(words)) => {
                let words = words
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>();
                runs_worktree_add(&words, DEPTH)
            }
            _ => false,
        },
    };
    makes_one.then_some(REFUSAL)
}

/// Whether a shell command line runs `git worktree add`.
pub fn adds_worktree(command: &str) -> bool {
    scan(command, DEPTH)
}

fn scan(script: &str, depth: usize) -> bool {
    commands(script)
        .iter()
        .any(|command| runs_worktree_add(&command.words, depth))
}

pub(crate) fn program(word: &str) -> String {
    let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
    let name = name.to_ascii_lowercase();
    name.strip_suffix(".exe").unwrap_or(&name).to_string()
}

/// The words from the program on: what may stand in front of it (assignments,
/// shell words and the programs that only run another one) is dropped.
pub(crate) fn unwrapped(words: &[String]) -> &[String] {
    let mut words = words;
    while let Some(first) = words.first() {
        let wraps = matches!(
            program(first).as_str(),
            "sudo"
                | "env"
                | "command"
                | "exec"
                | "nohup"
                | "time"
                | "nice"
                | "stdbuf"
                | "timeout"
                | "xargs"
                | "octiq-job"
                | "then"
                | "do"
                | "else"
                | "if"
                | "while"
                | "!"
                | "--"
        );
        let assigns = first.split_once('=').is_some_and(|(name, _)| {
            !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        });
        let option =
            first.starts_with('-') || first.chars().next().is_some_and(|c| c.is_ascii_digit());
        if !(wraps || assigns || option) {
            break;
        }
        words = &words[1..];
    }
    words
}

/// The script a shell command hands on: `sh -c <this>`, `cmd /c <this>`.
pub(crate) fn inner_script(program: &str, rest: &[String]) -> Option<String> {
    match program {
        "sh" | "bash" | "zsh" | "dash" | "powershell" | "pwsh" | "cmd" => {
            let at = rest.iter().position(|word| {
                let word = word.to_ascii_lowercase();
                word == "/c"
                    || word == "-command"
                    || (word.starts_with('-') && !word.starts_with("--") && word.ends_with('c'))
            })?;
            Some(rest[at + 1..].join(" "))
        }
        "eval" => Some(rest.join(" ")),
        _ => None,
    }
}

/// One simple command, already split into words.
fn runs_worktree_add(words: &[String], depth: usize) -> bool {
    let Some((first, rest)) = unwrapped(words).split_first() else {
        return false;
    };
    match program(first).as_str() {
        "git" => {
            let mut rest = rest.iter();
            while let Some(word) = rest.next() {
                match word.as_str() {
                    "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" | "--attr-source"
                    | "--config-env" | "--super-prefix" | "--shallow-file" => {
                        rest.next();
                    }
                    option if option.starts_with('-') => {}
                    "worktree" => {
                        return rest
                            .next()
                            .is_some_and(|next| next == "add" || next == "move")
                    }
                    _ => return false,
                }
            }
            false
        }
        shell if depth > 0 => {
            inner_script(shell, rest).is_some_and(|script| scan(&script, depth - 1))
        }
        _ => false,
    }
}

/// The simple commands in a script, each as its words. Quotes are read, a
/// heredoc's body and a comment are skipped (text, not commands), and what
/// `$( )` runs inside double quotes counts as a command of its own. The files
/// a command redirects into are kept apart from its words.
pub(crate) fn commands(script: &str) -> Vec<Simple> {
    let mut found = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut writes: Vec<String> = Vec::new();
    let mut redirected = false;
    let mut word: Option<String> = None;
    let mut heredocs: Vec<String> = Vec::new();
    let mut chars = script.chars().peekable();
    macro_rules! end_word {
        () => {
            if let Some(done) = word.take() {
                if std::mem::take(&mut redirected) {
                    writes.push(done);
                } else {
                    words.push(done);
                }
            }
        };
    }
    macro_rules! end_command {
        () => {
            end_word!();
            // A redirect with no file after it names nothing to the next command.
            let _ = std::mem::take(&mut redirected);
            if !words.is_empty() || !writes.is_empty() {
                found.push(Simple {
                    words: std::mem::take(&mut words),
                    writes: std::mem::take(&mut writes),
                });
            }
        };
    }
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                let word = word.get_or_insert_with(String::new);
                word.extend(chars.by_ref().take_while(|c| *c != '\''));
            }
            '"' => {
                let mut quoted = String::new();
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => quoted.extend(chars.next()),
                        _ => quoted.push(c),
                    }
                }
                if let Some(at) = quoted.find("$(") {
                    found.extend(commands(&quoted[at + 2..]));
                }
                word.get_or_insert_with(String::new).push_str(&quoted);
            }
            '\\' => match chars.next() {
                Some('\n') | None => {}
                // A Windows path keeps its separators.
                Some(next) if next.is_ascii_alphanumeric() => {
                    let word = word.get_or_insert_with(String::new);
                    word.push('\\');
                    word.push(next);
                }
                Some(next) => word.get_or_insert_with(String::new).push(next),
            },
            '<' if chars.peek() == Some(&'<') => {
                chars.next();
                end_word!();
                // `<<<` is a here-string: its word is read as any other.
                if chars.next_if_eq(&'<').is_none() {
                    chars.next_if_eq(&'-');
                    while chars.next_if(|c| *c == ' ' || *c == '\t').is_some() {}
                    let mut end = String::new();
                    while let Some(c) =
                        chars.next_if(|c| !c.is_whitespace() && !";|&()".contains(*c))
                    {
                        if !"'\"\\".contains(c) {
                            end.push(c);
                        }
                    }
                    heredocs.push(end);
                }
            }
            '\n' => {
                end_command!();
                for end in heredocs.drain(..) {
                    let mut line = String::new();
                    for c in chars.by_ref() {
                        if c != '\n' {
                            line.push(c);
                        } else if line.trim() == end {
                            break;
                        } else {
                            line.clear();
                        }
                    }
                }
            }
            '>' => {
                // `2>` is the stream's number, not a word of the command.
                if word
                    .as_deref()
                    .is_some_and(|w| w.chars().all(|c| c.is_ascii_digit()))
                {
                    word = None;
                }
                end_word!();
                chars.next_if(|c| *c == '>' || *c == '|');
                if chars.next_if_eq(&'&').is_some() {
                    // `>&2` copies a stream; `>& file` still writes a file.
                    let mut copied = false;
                    while chars.next_if(|c| c.is_ascii_digit() || *c == '-').is_some() {
                        copied = true;
                    }
                    redirected = !copied;
                } else {
                    redirected = true;
                }
            }
            '#' if word.is_none() => while chars.next_if(|c| *c != '\n').is_some() {},
            ';' | '|' | '&' | '(' | ')' | '{' | '}' | '`' => {
                end_command!();
            }
            c if c.is_whitespace() => end_word!(),
            _ => word.get_or_insert_with(String::new).push(c),
        }
    }
    end_command!();
    found
}

/// The `--settings` a Claude launch carries: the hook on every shell command,
/// file edit and subagent, and on Claude Code's own worktree creation. None when the
/// path of this program cannot be written into a command line.
pub fn claude_settings() -> Option<String> {
    let program = std::env::current_exe().ok()?;
    // Forward slashes: the hook runs in Git Bash on Windows.
    let program = program.to_str()?.replace('\\', "/");
    if program.contains(['"', '$', '`']) {
        return None;
    }
    let hook = json!([{ "type": "command", "command": format!("\"{program}\" guard-worktree") }]);
    Some(
        json!({ "hooks": {
            "PreToolUse": [{ "matcher": "Bash|PowerShell|Agent|Task|EnterWorktree|Edit|Write|MultiEdit|NotebookEdit", "hooks": hook }],
            "WorktreeCreate": [{ "hooks": hook }],
        } })
        .to_string(),
    )
}

/// What the hook answers: its exit code, stdout and stderr. `guard` is the
/// chat's guard files (`write_guard`).
fn answer(input: &str, guard: Option<&std::path::Path>) -> (i32, String, String) {
    let input: Value = serde_json::from_str(input).unwrap_or(Value::Null);
    // Claude Code asks this hook to make the worktree itself; a failure is
    // how it is refused.
    if input.get("hook_event_name").and_then(Value::as_str) == Some("WorktreeCreate") {
        return (2, String::new(), REFUSAL.into());
    }
    let tool = input
        .get("tool_name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let empty = Value::Null;
    let cwd = input.get("cwd").and_then(Value::as_str).unwrap_or_default();
    let tool_input = input.get("tool_input").unwrap_or(&empty);
    match crate::write_guard::check(guard, cwd, tool, tool_input) {
        Some(reason) => (
            0,
            json!({ "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": reason,
            } })
            .to_string(),
            String::new(),
        ),
        // No opinion: the rest of the permission chain decides.
        None => (0, String::new(), String::new()),
    }
}

/// `octiq-server guard-worktree`: the hook's stdin in, its answer out.
pub fn hook_main() -> i32 {
    let mut input = String::new();
    if std::io::Read::read_to_string(&mut std::io::stdin(), &mut input).is_err() {
        return 0;
    }
    let (code, out, err) = answer(&input, crate::write_guard::from_env().as_deref());
    if !out.is_empty() {
        println!("{out}");
    }
    if !err.is_empty() {
        eprintln!("{err}");
    }
    code
}

/// One command of a script: its words, and the files it redirects into.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Simple {
    pub words: Vec<String>,
    pub writes: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_spelling_of_adding_a_worktree_is_seen() {
        for command in [
            "git worktree add ../x",
            "cd /repo && git worktree add -b topic ../x main",
            "git -C /repo -c a=b worktree add ../x",
            "git --work-tree=/tmp/x --git-dir=/repo/.git worktree add --detach y",
            "GIT_DIR=/repo/.git GIT_WORK_TREE=/tmp/x git worktree add y",
            "git --attr-source HEAD worktree add ../x",
            "git worktree move a b",
            "/usr/bin/git worktree add ../x",
            r#"C:\Git\bin\git.exe worktree add x"#,
            "GIT_DIR=.git sudo git worktree add x",
            "bash -lc 'git worktree add x'",
            r#"sh -c "cd /a; git worktree add x""#,
            "echo ok; (git worktree add x)",
            "echo \"$(git worktree add x)\"",
            "timeout 5 git worktree add x",
            "octiq-job -- git worktree add x",
            "git \\\n worktree add x",
        ] {
            assert!(adds_worktree(command), "{command}");
        }
    }

    #[test]
    fn reading_worktrees_and_writing_about_them_is_not_refused() {
        for command in [
            "git worktree list",
            "git worktree remove x",
            "git worktree prune",
            "grep -rn 'git worktree add' docs",
            "echo git worktree add",
            "git commit -m \"explain git worktree add\"",
            "cat > notes.md <<'EOF'\ngit worktree add ../x\nEOF\n",
            "git commit -m \"$(cat <<'EOF'\ndocs\ngit worktree add is refused\nEOF\n)\"",
        ] {
            assert!(!adds_worktree(command), "{command}");
        }
    }

    #[test]
    fn a_command_after_a_heredoc_is_still_read() {
        assert!(adds_worktree("cat <<EOF >n\ntext\nEOF\ngit worktree add x"));
    }

    #[test]
    fn the_hook_is_asked_about_every_call_it_refuses() {
        let settings: Value = serde_json::from_str(&claude_settings().unwrap()).unwrap();
        let matcher = settings["hooks"]["PreToolUse"][0]["matcher"]
            .as_str()
            .unwrap();
        let dir = crate::test_dir::TestDir::new("worktree-guard");
        let base = dir.join("chat");
        let folder = dir.join("held").to_string_lossy().into_owned();
        std::fs::write(
            base.with_extension("lock"),
            json!([{ "root": folder, "task": "Writer" }]).to_string(),
        )
        .unwrap();
        let file = json!({ "file_path": format!("{folder}/a.txt") });
        let worktree = json!({ "command": "git worktree add x" });
        for (tool, input) in [
            ("Bash", worktree.clone()),
            ("PowerShell", worktree),
            ("Agent", json!({ "isolation": "worktree" })),
            ("Task", json!({ "isolation": "worktree" })),
            ("EnterWorktree", json!({})),
            ("Edit", file.clone()),
            ("Write", file.clone()),
            ("MultiEdit", file),
            (
                "NotebookEdit",
                json!({ "notebook_path": format!("{folder}/a.ipynb") }),
            ),
        ] {
            let call = json!({ "tool_name": tool, "tool_input": input, "cwd": folder });
            let (_, out, _) = answer(&call.to_string(), Some(&base));
            assert!(
                out.contains(r#""permissionDecision":"deny""#),
                "{tool}: {out}"
            );
            assert!(matcher.split('|').any(|name| name == tool), "{tool}");
        }
    }

    #[test]
    fn the_hook_denies_a_worktree_and_stays_quiet_otherwise() {
        let ask = |input: Value| answer(&input.to_string(), None);
        for refused in [
            json!({ "tool_name": "Bash", "tool_input": { "command": "git worktree add x" } }),
            json!({ "tool_name": "EnterWorktree", "tool_input": {} }),
            json!({ "tool_name": "Agent", "tool_input": { "isolation": "worktree" } }),
        ] {
            let (code, out, _) = ask(refused);
            assert_eq!(code, 0);
            assert!(out.contains(r#""permissionDecision":"deny""#), "{out}");
        }
        let (code, out, _) =
            ask(json!({ "tool_name": "Bash", "tool_input": { "command": "git status" } }));
        assert_eq!((code, out.as_str()), (0, ""));
        assert_eq!(ask(json!({ "hook_event_name": "WorktreeCreate" })).0, 2);
    }
}
