use std::collections::BTreeMap;
use std::ffi::OsString;

use super::*;
use crate::git_ops::workflow::tests::Repo;
use crate::test_dir::TestDir;

fn words(command: &str) -> Vec<String> {
    command.split(' ').map(str::to_string).collect()
}

fn real() -> PathBuf {
    real_git(None, std::env::var_os("PATH"), None, cfg!(windows)).expect("git on this machine")
}

/// What the shim answers for `git <command>` in `repo`.
fn ask(repo: &Path, guard: Option<&Path>, command: &str) -> Option<String> {
    refusal(&words(command), repo, guard)
}

#[test]
fn a_worktree_is_refused_and_every_other_git_command_runs() {
    let repo = Repo::new();
    let root = Path::new(&repo.root);
    for command in [
        "worktree add ../x",
        "worktree add -b feature ../x",
        "worktree move a b",
        "-c core.editor=true worktree add ../x",
    ] {
        let why = ask(root, None, command).unwrap_or_else(|| panic!("{command} ran"));
        assert_eq!(why, crate::worktree_guard::REFUSAL);
    }
    for command in [
        "status",
        "worktree list",
        "worktree remove ../x",
        "commit -m x",
        "log",
    ] {
        assert_eq!(ask(root, None, command), None, "{command}");
    }
}

/// From a temporary folder, `--work-tree` there and `--git-dir` naming a
/// project: git adds the worktree to the project.
#[test]
fn a_worktree_is_refused_wherever_the_call_seems_to_be() {
    let project = Repo::new();
    let fixture = TestDir::new("shim-fixture");
    let target = fixture.join("target");
    let git_dir = format!("{}/.git", project.root);
    let work = fixture.0.to_string_lossy().into_owned();
    let target = target.to_string_lossy().into_owned();
    let tail = ["worktree", "add", "--detach", &target].map(String::from);
    let tree_first = [
        format!("--work-tree={work}"),
        format!("--git-dir={git_dir}"),
    ];
    let dir_first = [tree_first[1].clone(), tree_first[0].clone()];
    let spaced = ["--work-tree", &work, "--git-dir", &git_dir].map(String::from);
    let attr = ["--attr-source", "HEAD", "-C", &project.root].map(String::from);
    for head in [&tree_first[..], &dir_first, &spaced, &attr, &[]] {
        let args = [head, &tail].concat();
        assert_eq!(
            refusal(&args, &fixture.0, None).as_deref(),
            Some(crate::worktree_guard::REFUSAL),
            "{args:?}"
        );
    }
}

/// An agent's test run, or a server an agent started, has the shim first on
/// `PATH`; the host's own `git` is then the one behind it.
#[test]
fn the_host_s_own_git_goes_round_a_shim() {
    let dir = TestDir::new("shim-host");
    let (shim, system) = (dir.0.join("shim"), dir.0.join("system"));
    let program = if cfg!(windows) { "git.exe" } else { "git" };
    for folder in [&shim, &system] {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join(program), "").unwrap();
    }
    std::fs::write(shim.join(program), sh_shim("/gone/octiq-server", false)).unwrap();
    let path = |order: [&PathBuf; 2]| std::env::join_paths(order).ok();
    let behind = |path| behind_shim(None, path, cfg!(windows));
    assert_eq!(behind(path([&shim, &system])), Some(system.join(program)));
    assert_eq!(behind(path([&system, &shim])), None);
}

#[test]
fn a_write_in_a_held_folder_is_refused_and_a_read_is_not() {
    let repo = Repo::new();
    let root = Path::new(&repo.root);
    let dir = TestDir::new("shim-hold");
    let holds = vec![write_guard::Hold {
        root: repo.root.clone(),
        task: "Fix the parser".into(),
    }];
    let chats = BTreeMap::from([("chat:lead".to_string(), holds)]);
    write_guard::sync(&dir.0, &chats).unwrap();
    let guard = write_guard::base_in(&dir.0, "chat:lead");

    let why = ask(root, Some(&guard), "commit -am x").unwrap();
    assert!(why.contains("Fix the parser"), "{why}");
    assert_eq!(ask(root, Some(&guard), "diff"), None);
    // Named from outside it.
    let from_outside = format!("-C {} stash", repo.root);
    assert!(ask(&dir.0, Some(&guard), &from_outside).is_some());
}

/// The shim runs inside the agent's own process tree, so `GIT_DIR` and
/// `GIT_WORK_TREE` it was started with aim a write like `--git-dir` does.
#[test]
fn a_write_aimed_at_a_held_folder_by_the_environment_is_refused() {
    let repo = Repo::new();
    let elsewhere = TestDir::new("shim-elsewhere");
    let dir = TestDir::new("shim-hold-env");
    let holds = vec![write_guard::Hold {
        root: repo.root.clone(),
        task: "Fix the parser".into(),
    }];
    write_guard::sync(&dir.0, &BTreeMap::from([("chat:lead".to_string(), holds)])).unwrap();
    let guard = write_guard::base_in(&dir.0, "chat:lead");
    let var = |name: &str, value: String| vec![(name.to_string(), value)];
    let git_dir = format!("{}/.git", repo.root);
    let run = |args: &str, env: &[(String, String)]| {
        refusal_in(&words(args), &elsewhere.0, Some(&guard), env)
    };

    for env in [
        var("GIT_DIR", git_dir.clone()),
        var("GIT_WORK_TREE", repo.root.clone()),
    ] {
        let why = run("commit -m x", &env).unwrap_or_else(|| panic!("{env:?} ran"));
        assert!(why.contains("Fix the parser"), "{why}");
        // Option order does not matter, and an option names the folder too.
        assert!(run("-C . commit -m x", &env).is_some());
        assert_eq!(run("status", &env), None);
    }
    // The control: the same write with the variables at a folder nobody holds.
    let free = elsewhere.0.to_string_lossy().into_owned();
    assert_eq!(
        run("commit -m x", &var("GIT_WORK_TREE", free.clone())),
        None
    );
    // The option wins over the variable.
    let option = format!("--git-dir={free}/.git --work-tree={free} commit -m x");
    assert_eq!(run(&option, &var("GIT_DIR", git_dir)), None);
}

#[test]
fn the_person_s_own_command_runs_through_the_shim() {
    let repo = Repo::new();
    let root = Path::new(&repo.root);
    let dir = TestDir::new("shim-bang");
    let guard = dir.0.join("chat");
    std::fs::write(
        guard.with_extension("own"),
        "cd . && git worktree add ../mine",
    )
    .unwrap();
    assert_eq!(ask(root, Some(&guard), "worktree add ../mine"), None);
    // What they typed, and not another of the same kind.
    assert!(ask(root, Some(&guard), "worktree add ../another").is_some());
    assert!(ask(root, Some(&guard), "worktree move a b").is_some());
    // A word the shell rewrites arrives as something else.
    std::fs::write(guard.with_extension("own"), "git worktree add ~/mine").unwrap();
    assert_eq!(ask(root, Some(&guard), "worktree add /home/me/mine"), None);
    std::fs::write(guard.with_extension("own"), "git status").unwrap();
    assert!(ask(root, Some(&guard), "worktree add ../mine").is_some());
}

#[test]
fn the_real_git_is_never_the_shim_itself() {
    let dir = TestDir::new("shim-real");
    let (shim, system) = (dir.0.join("shim"), dir.0.join("system"));
    let program = if cfg!(windows) { "git.exe" } else { "git" };
    for folder in [&shim, &system] {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join(program), "").unwrap();
    }
    let path = std::env::join_paths([&shim, &system]).unwrap();
    let found = |named: Option<OsString>| {
        real_git(named, Some(path.clone()), Some(&shim), cfg!(windows)).unwrap()
    };
    assert_eq!(found(None), system.join(program));
    // A launch inside a launch names the shim as `git`.
    assert_eq!(
        found(Some(shim.join(program).into_os_string())),
        system.join(program)
    );
    // Another home's shim is not `git` either.
    let outer = dir.join("outer");
    std::fs::create_dir_all(&outer).unwrap();
    std::fs::write(outer.join(program), sh_shim("/gone/octiq-server", false)).unwrap();
    assert_eq!(
        found(Some(outer.join(program).into_os_string())),
        system.join(program)
    );
    let named = dir.0.join(program);
    std::fs::write(&named, "").unwrap();
    assert_eq!(found(Some(named.clone().into_os_string())), named);
}

/// A login shell rebuilds `PATH`; the launch line has to put the shim in
/// front after it has.
#[cfg(unix)]
#[test]
fn the_launch_line_puts_the_shim_first_after_the_login_profile() {
    let dir = TestDir::new("shim-launch");
    std::fs::write(dir.0.join("git"), "#!/bin/sh\necho shim\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir.0.join("git"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let line = format!(
        "{}git; printf '%s\\n' \"$OCTIQ_REAL_GIT\"",
        launch_prefix(&dir.0, false)
    );
    let out = std::process::Command::new("/bin/sh")
        .args(["-l", "-c", &line])
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&out.stdout);
    let lines = out.lines().collect::<Vec<_>>();
    assert_eq!(lines.first(), Some(&"shim"), "{out}");
    assert!(
        lines.get(1).is_some_and(|git| git.ends_with("/git")),
        "{out}"
    );
}

#[cfg(unix)]
#[test]
fn a_shim_left_behind_by_a_moved_server_still_runs_git() {
    let dir = TestDir::new("shim-gone");
    let shim = dir.0.join("git");
    std::fs::write(&shim, sh_shim("/no/such/octiq-server", false)).unwrap();
    let out = std::process::Command::new("/bin/sh")
        .arg(&shim)
        .arg("--version")
        .env(REAL_ENV, real())
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&out.stdout).starts_with("git version"),
        "{out:?}"
    );
}

#[test]
fn a_lock_that_cannot_be_read_refuses_a_git_write_and_not_a_read() {
    let repo = Repo::new();
    let root = Path::new(&repo.root);
    let dir = TestDir::new("shim-corrupt");
    let guard = write_guard::base_in(&dir.0, "chat:lead");
    std::fs::write(guard.with_extension("lock"), "{not json").unwrap();
    let why = ask(root, Some(&guard), "commit -am x").unwrap();
    assert!(why.contains("could not be read"), "{why}");
    assert_eq!(ask(root, Some(&guard), "status"), None);
}

/// A chat that starts while the shim cannot be written: the launch goes on
/// without it, the person sees one notice, the agent is owed one line, and the
/// reason reaches the diagnostics log. A second launch says none of it again.
#[test]
fn a_chat_starts_without_the_shim_and_says_so_once() {
    use crate::agent_provider::AgentKind;
    let key = "chat:shim-missing-once";
    let why = "scratch: read-only folder".to_string();

    assert_eq!(launched(AgentKind::Claude, key, Err(why.clone())), None);
    assert_eq!(launched(AgentKind::Claude, key, Err(why.clone())), None);

    let seen = crate::transcript::lines_holding(key, &[b"octiq_git_guard_off".as_slice()])
        .expect("record readable");
    assert_eq!(
        seen.len(),
        1,
        "the notice is said once, not on every launch"
    );

    let (prompt, visible) =
        crate::chat_recover::with_note(key, Some("hello".into()), Some("hello".into()));
    let prompt = prompt.expect("prompt");
    assert!(prompt.starts_with(MISSING_NOTE), "{prompt}");
    assert_eq!(
        prompt.matches(MISSING_NOTE).count(),
        1,
        "the agent is told once"
    );
    assert_eq!(visible.as_deref(), Some("hello"));

    let log =
        std::fs::read_to_string(crate::diagnostics::log_path().expect("home")).unwrap_or_default();
    assert!(
        log.lines()
            .any(|l| l.contains(key) && l.contains("git-shim-missing") && l.contains(&why)),
        "the reason is in the diagnostics log"
    );

    // The shim comes back: the chat is told again if it goes missing again.
    assert_eq!(
        launched(AgentKind::Claude, key, Ok(PathBuf::from("/shim"))),
        Some(PathBuf::from("/shim"))
    );
    assert_eq!(launched(AgentKind::Claude, key, Err(why)), None);
    assert_eq!(
        crate::transcript::lines_holding(key, &[b"octiq_git_guard_off".as_slice()])
            .expect("record readable")
            .len(),
        2
    );
}
