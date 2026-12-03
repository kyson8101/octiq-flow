//! What the card says happened to an item comes from the disk. The removal
//! doors answer `Ok` for work that removes nothing too: a swept record's
//! Cleanup, or a Close of a mission whose folder was already gone. Feedback
//! 66171afd: 145 such records read "removed" while every real worktree stayed.

use std::fs;

/// Every folder of the item was there before the answer and is gone after it.
pub(super) const REMOVED: &str = "removed";
/// A folder is still on disk or cannot be read, or the host did not finish.
pub(super) const KEPT: &str = "kept";
/// The host finished and nothing of the item is on disk, but this answer did
/// not remove all of it.
pub(super) const ALREADY_GONE: &str = "already-gone";

/// One folder as the disk answers. A read that failed is not "not there".
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Folder {
    There,
    Gone,
    Unreadable(String),
}

impl Folder {
    pub(super) fn look(path: &str) -> Self {
        match fs::symlink_metadata(path) {
            Ok(_) => Self::There,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::Gone,
            Err(e) => Self::Unreadable(e.to_string()),
        }
    }
}

/// One of an item's folders, looked at before its door and after it.
#[derive(Debug)]
pub(super) struct Seen {
    pub path: String,
    pub before: Folder,
    pub after: Folder,
}

/// The status and reason of an approved item, from what its door answered and
/// what the disk shows. `Ok` alone never says "removed".
pub(super) fn verdict(outcome: Result<(), String>, folders: &[Seen]) -> (&'static str, String) {
    let total = folders.len();
    let removed = folders
        .iter()
        .filter(|f| f.before == Folder::There && f.after == Folder::Gone)
        .count();
    let partial = |error: &str| {
        format!("{removed}/{total} folders were removed before the host reported: {error}. The ledger's per-root delivery records show the remaining work.")
    };
    if let Some(left) = folders.iter().find(|f| f.after != Folder::Gone) {
        let still = match &left.after {
            Folder::Unreadable(why) => format!(
                "{} could not be read ({why}), so it is not counted as removed",
                left.path
            ),
            _ => format!("{} is still on disk", left.path),
        };
        return (
            KEPT,
            match outcome {
                Ok(()) if removed > 0 => format!(
                    "{removed}/{total} folders were removed. The host reported success, but {still}."
                ),
                Ok(()) => format!("The host reported success, but {still}."),
                Err(error) if removed > 0 => partial(&error),
                Err(error) => error,
            },
        );
    }
    if total > 0 && removed == total {
        return (
            REMOVED,
            match outcome {
                Ok(()) => "Removed through the existing Cleanup / Close guards.".into(),
                Err(error) => partial(&error),
            },
        );
    }
    // Nothing is on disk, and this answer did not remove all of it.
    let gone = if total == 0 {
        "This item has no worktree folder.".into()
    } else if folders
        .iter()
        .any(|f| matches!(f.before, Folder::Unreadable(_)))
    {
        "A folder could not be read before this answer, so this batch does not claim it removed it."
            .into()
    } else if removed == 0 {
        "The folder was already gone before this answer; this batch removed no folder.".into()
    } else {
        format!("{removed}/{total} folders were removed now; the rest were already gone before this answer.")
    };
    match outcome {
        Ok(()) => (
            ALREADY_GONE,
            format!("{gone} The record was closed through the existing Cleanup / Close guards."),
        ),
        Err(error) if total == 0 => (KEPT, error),
        Err(error) => (KEPT, format!("{error} ({gone} The record is kept.)")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(before: Folder, after: Folder) -> Seen {
        Seen {
            path: "/work/tree".into(),
            before,
            after,
        }
    }

    #[test]
    fn removed_is_only_said_of_folders_that_were_there_and_are_gone() {
        use Folder::{Gone, There, Unreadable};
        let denied = || Unreadable("Permission denied".into());
        let status = |outcome: Result<(), String>, folders: Vec<Seen>| verdict(outcome, &folders).0;
        assert_eq!(status(Ok(()), vec![seen(There, Gone)]), REMOVED);
        assert_eq!(status(Ok(()), vec![seen(There, There)]), KEPT);
        assert_eq!(status(Ok(()), vec![seen(There, denied())]), KEPT);
        assert_eq!(status(Ok(()), vec![seen(Gone, Gone)]), ALREADY_GONE);
        assert_eq!(status(Ok(()), vec![seen(denied(), Gone)]), ALREADY_GONE);
        assert_eq!(status(Ok(()), vec![]), ALREADY_GONE);
        // One of two was already gone: the item is not "removed".
        assert_eq!(
            status(Ok(()), vec![seen(There, Gone), seen(Gone, Gone)]),
            ALREADY_GONE
        );
        assert_eq!(
            status(Ok(()), vec![seen(There, Gone), seen(There, There)]),
            KEPT
        );
        // A late failure after every folder went keeps the old answer.
        assert_eq!(status(Err("late".into()), vec![seen(There, Gone)]), REMOVED);
        assert_eq!(
            status(Err("refused".into()), vec![seen(There, There)]),
            KEPT
        );
        assert_eq!(status(Err("refused".into()), vec![seen(Gone, Gone)]), KEPT);
    }
}
