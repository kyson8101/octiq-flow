//! The two guard commands an agent launch carries, run from the built server:
//! `git-shim`, which the script on an agent's `PATH` runs (it refuses, or
//! becomes the real `git`), and `guard-worktree`, the Claude hook.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// Outside the system's temporary folder, whose repositories the shim lets
/// make worktrees. Removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create a test directory");
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn shim(repo: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_octiq-server"))
        .arg("git-shim")
        .args(args)
        .current_dir(repo)
        .env_remove("OCTIQ_GUARD")
        .env_remove("OCTIQ_REAL_GIT")
        .output()
        .expect("run the server binary")
}

#[test]
fn the_built_shim_refuses_a_worktree_and_runs_everything_else() {
    let scratch = Scratch::new("git-shim");
    let repo = scratch.0.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@localhost",
            "-c",
            "commit.gpgSign=false",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "base",
        ],
    ] {
        let out = shim(&repo, args);
        assert!(out.status.success(), "{out:?}");
    }

    let tree = scratch.0.join("tree");
    let refused = shim(&repo, &["worktree", "add", tree.to_str().unwrap()]);
    assert_eq!(refused.status.code(), Some(128), "{refused:?}");
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("worktree"),
        "{refused:?}"
    );
    assert!(!tree.exists());

    let listed = shim(&repo, &["worktree", "list"]);
    assert!(listed.status.success(), "{listed:?}");
    assert_eq!(String::from_utf8_lossy(&listed.stdout).lines().count(), 1);
    // The real `git`'s own exit status comes back.
    let failed = shim(&repo, &["rev-parse", "--verify", "no-such-ref"]);
    assert_eq!(failed.status.code(), Some(128), "{failed:?}");
}

/// The hook as Claude Code runs it: the call on stdin, `guard` in the
/// environment.
fn hook(guard: &Path, input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_octiq-server"))
        .arg("guard-worktree")
        .env("OCTIQ_GUARD", guard)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run the server binary");
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), input.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn the_built_hook_refuses_a_worktree_and_a_held_folder() {
    let scratch = Scratch::new("guard-hook");
    let guard = scratch.0.join("chat");
    // Written with forward slashes, which JSON takes as they are.
    let folder = scratch.0.join("held").to_string_lossy().replace('\\', "/");
    let write = format!(
        r#"{{"tool_name":"Write","tool_input":{{"file_path":"{folder}/a"}},"cwd":"{folder}"}}"#
    );
    let denied = |input: &str| {
        let out = hook(&guard, input);
        assert!(out.status.success(), "{out:?}");
        String::from_utf8_lossy(&out.stdout).contains(r#""permissionDecision":"deny""#)
    };

    assert!(denied(
        r#"{"tool_name":"Bash","tool_input":{"command":"git worktree add x"}}"#
    ));
    assert!(!denied(
        r#"{"tool_name":"Bash","tool_input":{"command":"git status"}}"#
    ));
    assert_eq!(
        hook(&guard, r#"{"hook_event_name":"WorktreeCreate"}"#)
            .status
            .code(),
        Some(2)
    );
    assert!(!denied(&write));
    std::fs::write(
        guard.with_extension("lock"),
        format!(r#"[{{"root":"{folder}","task":"Writer"}}]"#),
    )
    .unwrap();
    assert!(denied(&write));
}
