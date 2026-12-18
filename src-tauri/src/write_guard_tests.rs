use std::collections::BTreeMap;

use serde_json::json;

use super::*;
use crate::test_dir::TestDir;

/// A folder a worker holds, one beside it, and the guard files of the chat
/// that coordinates the worker.
struct Held {
    _dir: TestDir,
    root: String,
    beside: String,
    base: PathBuf,
}

fn held_folder() -> Held {
    let dir = TestDir::new("guard");
    let root = dir.0.join("held");
    let beside = dir.0.join("beside");
    std::fs::create_dir_all(root.join("sub")).unwrap();
    std::fs::create_dir_all(&beside).unwrap();
    let root = root.to_string_lossy().into_owned();
    let guard = dir.0.join("guard");
    let holds = vec![Hold {
        root: root.clone(),
        task: "Fix the parser".into(),
    }];
    sync(&guard, &BTreeMap::from([("chat:lead".to_string(), holds)])).unwrap();
    Held {
        base: base_in(&guard, "chat:lead"),
        beside: beside.to_string_lossy().into_owned(),
        root,
        _dir: dir,
    }
}

fn shell(held: &Held, cwd: &str, command: &str) -> Option<String> {
    check(
        Some(&held.base),
        cwd,
        "Bash",
        &json!({ "command": command }),
    )
}

#[test]
fn file_tools_are_refused_inside_the_held_folder_only() {
    let held = held_folder();
    for (tool, field) in [
        ("Edit", "file_path"),
        ("Write", "file_path"),
        ("NotebookEdit", "notebook_path"),
    ] {
        let at = |path: String| check(Some(&held.base), &held.root, tool, &json!({ field: path }));
        let why = at(format!("{}/sub/a.rs", held.root)).unwrap();
        assert!(
            why.contains("Fix the parser") && why.contains(&held.root),
            "{why}"
        );
        // A relative path is read from the agent's folder.
        assert!(at("sub/a.rs".into()).is_some(), "{tool}");
        assert_eq!(at(format!("{}/a.rs", held.beside)), None, "{tool}");
        assert!(at("../held/a.rs".into()).is_some(), "{tool}");
    }
}

#[test]
fn a_shell_command_is_refused_when_it_may_write_in_the_held_folder() {
    let held = held_folder();
    let (root, beside) = (&held.root, &held.beside);
    for command in [
        "echo x > a.txt".to_string(),
        "cat a >> sub/b".into(),
        "touch a".into(),
        "cd sub && rm -rf .".into(),
        "sed -i s/a/b/ sub/f".into(),
        "git commit -am done".into(),
        "git checkout -- .".into(),
        "npm run build".into(),
        "bash -lc 'mv a b'".into(),
        "FOO=1 env timeout 5 cp a b".into(),
        "git status; git add -A".into(),
    ] {
        assert!(shell(&held, root, &command).is_some(), "{command}");
    }
    for command in [
        format!("cp a {root}/a"),
        format!("git -C {root} reset --hard"),
        format!("printf x > {root}/a"),
        format!("cd {root} && touch a"),
        format!("make --directory={root}"),
    ] {
        assert!(shell(&held, beside, &command).is_some(), "{command}");
    }
    for command in [
        "git status && git diff --stat".to_string(),
        "git log -3 | head".into(),
        "rg parser . 2>/dev/null".into(),
        "ls -la; cat sub/a.rs | wc -l".into(),
        "command -v rm".into(),
        "find . -name '*.rs'".into(),
        format!("cd {beside} && touch a"),
        format!("git -C {beside} commit -m x"),
    ] {
        assert_eq!(shell(&held, root, &command), None, "{command}");
    }
    assert_eq!(shell(&held, beside, "npm run build"), None);
}

#[test]
fn a_released_hold_leaves_no_refusal_behind() {
    let held = held_folder();
    assert!(shell(&held, &held.root, "touch a").is_some());
    sync(held.base.parent().unwrap(), &BTreeMap::new()).unwrap();
    assert_eq!(shell(&held, &held.root, "touch a"), None);
}

#[test]
fn only_the_person_s_own_command_makes_a_worktree() {
    let chat = "chat:guard-bang";
    let guard = base(chat);
    let ask = |command: &str| {
        check(
            Some(&guard),
            "/repo",
            "Bash",
            &json!({ "command": command }),
        )
    };
    let add = "git worktree add ../mine";
    assert!(ask(add).is_some());

    person_typed("bang-1", &format!("! {add}\n"));
    // Typed, and not yet given to the agent.
    assert!(ask(add).is_some());
    turn_delivered(chat, Some("bang-1"));
    assert_eq!(ask(add), None);
    // As Codex asks for it.
    assert_eq!(ask(&format!("/bin/zsh -lc '{add}'")), None);
    // Theirs, and nothing added to it.
    assert!(ask("git worktree add ../another").is_some());
    assert!(ask(&format!("{add} && git worktree add ../another")).is_some());

    turn_ended(chat);
    assert!(ask(add).is_some());
    // Nor does it carry into a later turn the person did not type it in.
    turn_delivered(chat, Some("bang-1"));
    turn_delivered(chat, Some("a-host-wake"));
    assert!(ask(add).is_some());
}

#[test]
fn a_message_that_is_not_a_command_lets_nothing_through() {
    for text in [
        "git worktree add ../x",
        "!! important",
        "![a](b)",
        "!",
        "!  ",
    ] {
        assert_eq!(bang_command(text), None, "{text}");
    }
    assert_eq!(bang_command("  !ls -a\r\npwd  "), Some("ls -a\npwd".into()));
}

/// Garbage in the lock, or a lock that cannot be opened at all: neither says
/// nobody is writing.
#[test]
fn a_lock_that_cannot_be_read_refuses_writes_and_not_reads() {
    for unreadable in [false, true] {
        let held = held_folder();
        let lock = held.base.with_extension("lock");
        std::fs::remove_file(&lock).unwrap();
        if unreadable {
            std::fs::create_dir(&lock).unwrap();
        } else {
            std::fs::write(&lock, "{not json").unwrap();
        }
        let edit = json!({ "file_path": format!("{}/a.rs", held.beside) });
        let why = check(Some(&held.base), &held.beside, "Write", &edit).unwrap();
        assert!(why.contains("could not be read"), "{why}");
        for command in ["echo x > a.rs", "rm a.rs", "git commit -m x"] {
            assert!(shell(&held, &held.root, command).is_some(), "{command}");
        }
        for command in ["cat a.rs", "git status", "rg parser"] {
            assert_eq!(shell(&held, &held.root, command), None, "{command}");
        }
    }
}

#[test]
fn a_lock_that_is_not_there_holds_nothing() {
    let dir = TestDir::new("guard-none");
    let base = base_in(&dir.0, "chat:lead");
    assert_eq!(holds(&base), Ok(Vec::new()));
}

/// A write aimed at the held folder from a folder that is not held, by any
/// way Git is told which repository to use: option or variable, in either
/// order, with `-C` before or after. The same words aimed at an unheld
/// folder run.
#[test]
fn a_git_write_aimed_at_the_held_folder_from_outside_is_refused() {
    let held = held_folder();
    let (root, beside) = (&held.root, &held.beside);
    let aimed = |target: &str| -> Vec<String> {
        vec![
            format!("git --git-dir={target}/.git --work-tree={target} commit -m x"),
            format!("git --work-tree={target} --git-dir={target}/.git commit -m x"),
            format!("git --git-dir {target}/.git commit -m x"),
            format!("git --work-tree {target} reset --hard"),
            format!("git -C {target} commit -m x"),
            format!("git -c core.worktree={target} commit -m x"),
            format!("GIT_DIR={target}/.git git commit -m x"),
            format!("GIT_WORK_TREE={target} git reset --hard"),
            format!("GIT_DIR={target}/.git GIT_WORK_TREE={target} git add -A"),
            format!("env GIT_DIR={target}/.git git commit -m x"),
            format!("export GIT_DIR={target}/.git; git commit -m x"),
            format!("GIT_DIR={target}/.git; git commit -m x"),
            format!("export GIT_WORK_TREE={target} && git checkout -- ."),
            format!("sh -c 'GIT_DIR={target}/.git git commit -m x'"),
            format!("GIT_COMMON_DIR={target}/.git git worktree prune"),
        ]
    };
    for command in aimed(root) {
        let why = shell(&held, beside, &command).unwrap_or_else(|| panic!("{command} ran"));
        assert!(why.contains("Fix the parser"), "{command}: {why}");
    }
    // The control: the same commands at a folder nobody holds.
    for command in aimed(beside) {
        assert_eq!(shell(&held, beside, &command), None, "{command}");
    }
    // A variable that was unset, or an option that overrides it, aims elsewhere.
    for command in [
        format!("export GIT_DIR={root}/.git; unset GIT_DIR; git -C {beside} commit -m x"),
        format!("GIT_DIR={root}/.git git --git-dir={beside}/.git --work-tree={beside} commit -m x"),
    ] {
        assert_eq!(shell(&held, beside, &command), None, "{command}");
    }
    // A read of it is still a read.
    assert_eq!(
        shell(&held, beside, &format!("GIT_DIR={root}/.git git log")),
        None
    );
}

/// `git -C outside/link/..` goes up from where the link points, so it runs in
/// the held folder although the text names only `outside`. The guard reads
/// the path the way the OS does; the same shape aimed at a folder nobody
/// holds still runs.
#[cfg(unix)]
#[test]
fn a_link_followed_by_dot_dot_is_read_as_the_os_reads_it() {
    let held = held_folder();
    let git = |dir: &str, args: &[&str]| {
        std::process::Command::new("git")
            .args(["-C", dir])
            .args(args)
            .output()
            .unwrap()
    };
    for folder in [&held.root, &held.beside] {
        assert!(git(folder, &["init", "-q"]).status.success());
    }
    let (outside, free) = (
        PathBuf::from(&held.beside).join("outside"),
        PathBuf::from(&held.beside).join("free"),
    );
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::create_dir_all(PathBuf::from(&held.beside).join("deep")).unwrap();
    let into_held = outside.join("link");
    let into_free = free.join("link");
    std::fs::create_dir_all(&free).unwrap();
    std::os::unix::fs::symlink(PathBuf::from(&held.root).join("sub"), &into_held).unwrap();
    std::os::unix::fs::symlink(PathBuf::from(&held.beside).join("deep"), &into_free).unwrap();
    let (held_text, free_text) = (
        format!("{}/..", into_held.display()),
        format!("{}/..", into_free.display()),
    );

    // The premise, with real git: the two texts name `outside` and `free`, and
    // git is really in the held folder and the unheld one.
    let top = |dir: &str| {
        let out = git(dir, &["rev-parse", "--show-toplevel"]);
        crate::paths::canonicalize(String::from_utf8_lossy(&out.stdout).trim())
    };
    assert_eq!(
        top(&held_text).unwrap(),
        crate::paths::canonicalize(&held.root).unwrap()
    );
    assert_eq!(
        top(&free_text).unwrap(),
        crate::paths::canonicalize(&held.beside).unwrap()
    );

    let write = |dir: &str| format!("git -C {dir} config probe.marker symlink");
    let why =
        shell(&held, &held.beside, &write(&held_text)).expect("a write into the held folder ran");
    assert!(why.contains("Fix the parser"), "{why}");
    // The shorter text of the same place, and the relative one.
    assert!(shell(
        &held,
        &outside.to_string_lossy(),
        "git -C link/.. config probe.marker symlink"
    )
    .is_some());
    // The control: the same command at a folder nobody holds runs, and does it.
    assert_eq!(shell(&held, &held.beside, &write(&free_text)), None);
    assert!(git(&free_text, &["config", "probe.marker", "symlink"])
        .status
        .success());
    let read = git(&held.beside, &["config", "probe.marker"]);
    assert_eq!(String::from_utf8_lossy(&read.stdout).trim(), "symlink");
    // The held folder was not written: nothing ran there.
    assert!(!git(&held.root, &["config", "probe.marker"])
        .status
        .success());
}
