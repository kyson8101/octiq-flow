use std::path::Path;

use serde_json::json;

use super::*;
use crate::git_ops::workflow::tests::Repo;

fn projects(repo: &Repo) -> Vec<Workspace> {
    vec![serde_json::from_value(json!({
        "id": "project", "name": "Shop", "primary_path": repo.root,
    }))
    .unwrap()]
}

fn meta(id: &str, cwd: &str, model: &str) -> ChatMeta {
    serde_json::from_value(json!({
        "id": id, "projectId": "project", "title": "Fix the cart", "updatedAt": 100,
        "cwd": cwd, "modelId": model,
    }))
    .unwrap()
}

/// The profile is shared by a test binary's threads, so every test has ids of
/// its own.
fn saved(id: &str, cwd: &str, model: &str) {
    crate::chat_index::upsert(meta(id, cwd, model)).unwrap();
}

fn listed_cwd(id: &str) -> Option<String> {
    crate::chat_index::list()
        .into_iter()
        .find(|meta| meta.id == id)
        .and_then(|meta| meta.cwd)
}

#[test]
fn an_idle_chat_moves_once_into_a_worktree_of_its_branch() {
    let repo = Repo::new();
    let projects = projects(&repo);
    let chats = ChatManager::default();
    saved("move-once", &repo.root, "codex:gpt");
    std::fs::write(Path::new(&repo.root).join("draft.txt"), "uncommitted").unwrap();
    assert_eq!(
        offer(&chats, &projects, "move-once"),
        Offer::Ready {
            branch: "main".into()
        }
    );

    let moved = move_to_worktree(&chats, &projects, "move-once").unwrap();

    assert_eq!(moved.left, repo.root);
    assert!(crate::git_ops::in_linked_worktree(&moved.cwd));
    assert_eq!(listed_cwd("move-once").as_deref(), Some(moved.cwd.as_str()));
    // Uncommitted work stays where it was made.
    assert!(Path::new(&repo.root).join("draft.txt").exists());
    assert!(!Path::new(&moved.cwd).join("draft.txt").exists());
    assert_eq!(offer(&chats, &projects, "move-once"), Offer::None);
    assert!(move_to_worktree(&chats, &projects, "move-once")
        .unwrap_err()
        .contains("already works in its own worktree"));
}

#[test]
fn a_tab_that_has_not_heard_of_the_move_cannot_send_the_chat_back() {
    let repo = Repo::new();
    let chats = ChatManager::default();
    saved("move-stale", &repo.root, "codex:gpt");
    let moved = move_to_worktree(&chats, &projects(&repo), "move-stale").unwrap();

    saved("move-stale", &repo.root, "codex:gpt");

    assert_eq!(
        listed_cwd("move-stale").as_deref(),
        Some(moved.cwd.as_str())
    );
    // Its next start names the old folder too.
    assert_eq!(
        crate::chat_index::moved_from("move-stale", &repo.root),
        Some(moved.cwd)
    );
}

#[test]
fn a_provider_that_cannot_resume_elsewhere_is_refused_with_words() {
    let repo = Repo::new();
    let projects = projects(&repo);
    let chats = ChatManager::default();
    for (id, model, name) in [
        ("move-pi", "pi:local", "Pi"),
        ("move-agy", "antigravity:gemini", "Antigravity"),
    ] {
        saved(id, &repo.root, model);
        let Offer::Refused { reason } = offer(&chats, &projects, id) else {
            panic!("{name} must be refused with words");
        };
        assert!(reason.contains(name), "{reason}");
        assert_eq!(move_to_worktree(&chats, &projects, id), Err(reason));
        assert_eq!(listed_cwd(id).as_deref(), Some(repo.root.as_str()));
    }
}

#[test]
fn a_busy_chat_is_not_moved() {
    let repo = Repo::new();
    let projects = projects(&repo);
    let chats = ChatManager::default();
    saved("move-busy", &repo.root, "codex:gpt");
    let _claim = chats.claim_start("chat:move-busy").unwrap();

    assert_eq!(
        move_to_worktree(&chats, &projects, "move-busy"),
        Err(BUSY.into())
    );
    assert_eq!(listed_cwd("move-busy").as_deref(), Some(repo.root.as_str()));
}
