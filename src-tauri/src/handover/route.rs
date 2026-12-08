//! Reading the `route` records a build with a front desk left behind.
//!
//! The front desk was removed: nothing makes a route any more, none is sent
//! to a page and none can be confirmed. The store still has to load with them
//! in it, so their shape stays, and `recover` clears up what is unfinished:
//!
//! - **Pending.** Nobody can answer its card, so it is removed with the
//!   folder of files copied for it.
//! - **Starting, never started.** It is not started now. The chat it was
//!   meant to open says so, with the request, and the record is given up on
//!   once that is on the disk. Until then it is tried at every start.
//! - **Starting, started.** Finished like any handover.
//! - **Confirmed.** Kept: the chat it opened is an ordinary one, and the
//!   one-time lift (`lift.rs`) may still have to look at it.
use std::fs;

use serde::{Deserialize, Serialize};

use super::*;

/// A file a routed chat was given, as copied for it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteFile {
    pub name: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub image: bool,
}

/// A file a routed chat could not be given.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Unreadable {
    pub path: String,
    pub problem: String,
}

/// What a route record carries besides a handover's own fields.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteDetail {
    /// The new chat's first message as the person saw it.
    pub message: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<RouteFile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unreadable: Vec<Unreadable>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cross_project: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub discuss: bool,
    /// The folder the attachments were copied to, removed with the record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

/// Remove the folders of routes whose record was never written: the server
/// stopped between copying the files and saving the card.
pub(super) fn discard_staged(stored: &mut Stored) -> bool {
    let staged = std::mem::take(&mut stored.staged_folders);
    for folder in &staged {
        let _ = fs::remove_dir_all(folder);
    }
    !staged.is_empty()
}

/// Drop a route from the store and its copied files. Answers whether there
/// was one.
pub(super) fn forget(stored: &mut Stored, id: &str) -> bool {
    let Some(record) = stored.handovers.remove(id) else {
        return false;
    };
    if let Some(folder) = record.route.and_then(|route| route.folder) {
        let _ = fs::remove_dir_all(folder);
    }
    true
}

/// What is written into the chat a route was meant to open when it was never
/// started, so the failure and the request are where the person looks.
pub(super) fn failure_text(record: &Handover, error: &str) -> String {
    format!(
        "OctiqFlow could not open this chat with {}: {error}\n\nThe request it was opened for:\n\n{}",
        record.to.name,
        record
            .route
            .as_ref()
            .map_or(record.brief.objective.as_str(), |r| r.message.as_str())
    )
}
