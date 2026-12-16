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

/// What the shim answers for `git <command>` in `repo`, with no repository
/// counted as a throwaway one.
fn ask(repo: &Path, guard: Option<&Path>, command: &str) -> Option<String> {
    refusal(&words(command), repo, guard, &[], &real())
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

#[test]
fn a_throwaway_repository_under_the_temporary_folder_may_have_worktrees() {
    let repo = Repo::new();
    let root = Path::new(&repo.root);
    let temporary = [repo.dir.0.clone()];
    let add = words("worktree add ../x");
    assert_eq!(refusal(&add, root, None, &temporary, &real()), None);
    let elsewhere = [repo.dir.0.join("elsewhere")];
    assert!(refusal(&add, root, None, &elsewhere, &real()).is_some());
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
