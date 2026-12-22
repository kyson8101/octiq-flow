//! Moving an agent's old dated memory entries to an archive note.
//!
//! A note only grows (`memory_lessons`), so a lead can ask to move the entries
//! its Lessons have absorbed to `memory-archive.md` beside the note. The move
//! is two writes and the order is the whole safety:
//!
//! 1. The person sees the entries on a card and allows or declines. A decline
//!    writes nothing.
//! 2. The entries are appended to the archive note word for word, and the
//!    write must come back `saved`. The archive is then read back: every entry
//!    must be in it before the next step.
//! 3. Only then are exactly those entries removed from the main note, by one
//!    exact patch against the revision read after the Allow. An entry that
//!    was appended meanwhile is kept; an entry that changed while the card was
//!    up refuses the whole move, and nothing is overwritten.
//! 4. A one-line pointer to the archive is put in the note's header. Its
//!    failure never undoes the move and is told to the caller.
//!
//! A crash between 2 and 3 leaves every entry in both notes, which loses
//! nothing. A retry reads the archive first and appends only what it does not
//! hold (by the entry's content hash), so it never duplicates. Entries dated
//! in the last `KEEP_DAYS` days are never archived: a cutoff that would reach
//! one is refused. The Lessons section and the header text are never touched.
use std::collections::BTreeMap;
use std::future::Future;

use chrono::NaiveDate;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::memory_lessons::{approved, layout, read_all, read_all_if_there, wait_for};
use crate::memory_vault::Vault;
use crate::outcome::{ReasonClass, Refusal};
use crate::permission::Answer;
use crate::team::TeamAgent;

/// Entries this young (in days, by their heading's date) are never archived.
pub const KEEP_DAYS: i64 = 14;
/// The archive note's file name, in the memory note's folder.
pub const ARCHIVE_FILE: &str = "memory-archive.md";
/// What starts the header's pointer line.
const POINTER: &str = "> Archive: ";
/// Entries a card lists by their first line before it says how many more.
const CARD_ENTRIES: usize = 6;

/// `vault_agent_memory_archive`'s arguments.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArchiveProposal {
    /// Whose memory: a name in the caller's subtree. Omitted: the caller's own.
    #[serde(default)]
    pub agent: Option<String>,
    /// Archive the entries dated before this day (YYYY-MM-DD, exclusive).
    pub before: String,
    #[serde(default)]
    pub wait_seconds: Option<u64>,
}

/// One dated entry of a note, as the lines it spans.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub start: usize,
    pub end: usize,
    pub date: String,
    /// The entry's text as the note holds it, without trailing blank lines.
    pub text: String,
}

fn hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.trim_end().as_bytes()))
}

fn day(text: &str) -> Option<NaiveDate> {
    let text = text.trim();
    if text.len() != 10 {
        return None;
    }
    let year = text.get(0..4)?.parse().ok()?;
    let month = text.get(5..7)?.parse().ok()?;
    let day = text.get(8..10)?.parse().ok()?;
    NaiveDate::from_ymd_opt(year, month, day)
}

/// Every dated entry of `lines`, each running to the next entry's heading.
pub(crate) fn entries_of(lines: &[&str]) -> Vec<Entry> {
    let heads = layout(lines).entries;
    heads
        .iter()
        .enumerate()
        .map(|(n, &start)| {
            let end = heads.get(n + 1).copied().unwrap_or(lines.len());
            Entry {
                start,
                end,
                date: lines[start].trim_start_matches("## ").trim().to_owned(),
                text: lines[start..end].join("\n").trim_end().to_owned(),
            }
        })
        .collect()
}

/// The entries `before` would archive, or why it may not: its words are the
/// agent's to read. An entry whose heading is not a real date is kept, and so
/// is every entry from the last `KEEP_DAYS` days, so a cutoff that reaches one
/// is refused rather than trimmed.
pub(crate) fn select(text: &str, before: &str, today: &str) -> Result<Vec<Entry>, String> {
    let cutoff = day(before).ok_or("Pass `before` as YYYY-MM-DD.")?;
    let today = day(today).ok_or("The host's date could not be read.")?;
    let lines: Vec<&str> = text.lines().collect();
    let chosen: Vec<Entry> = entries_of(&lines)
        .into_iter()
        .filter(|entry| day(&entry.date).is_some_and(|date| date < cutoff))
        .collect();
    if chosen.is_empty() {
        return Err(format!(
            "No entry is dated before {before}; nothing to archive."
        ));
    }
    if let Some(young) = chosen.iter().find(|entry| {
        day(&entry.date)
            .is_some_and(|date| today.signed_duration_since(date).num_days() < KEEP_DAYS)
    }) {
        return Err(format!(
            "An entry dated {} is within the last {KEEP_DAYS} days and is never archived. Pick an earlier `before`.",
            young.date
        ));
    }
    Ok(chosen)
}

fn first_line(entry: &Entry) -> String {
    let line = entry
        .text
        .lines()
        .skip(1)
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("(empty)");
    let mut short: String = line.chars().take(100).collect();
    if line.chars().count() > 100 {
        short.push('…');
    }
    format!("- {}: {short}", entry.date)
}

/// The card's wording: how many, which dates, the first lines, and what stays.
pub fn describe(agent: &str, path: &str, archive: &str, chosen: &[Entry]) -> String {
    let mut dates: Vec<&str> = chosen.iter().map(|e| e.date.as_str()).collect();
    dates.sort_unstable();
    let count = chosen.len();
    let mut text = format!(
        "Archive {count} {} ({} to {}) from {agent}'s memory ({path}) into {archive}.\n\nThey are copied there word for word first; each leaves the memory note only after the archive's save is confirmed. Entries from the last {KEEP_DAYS} days, the Lessons and the header stay as they are.\n\nFirst lines:",
        if count == 1 { "entry" } else { "entries" },
        dates.first().copied().unwrap_or(""),
        dates.last().copied().unwrap_or(""),
    );
    for entry in chosen.iter().take(CARD_ENTRIES) {
        text.push('\n');
        text.push_str(&first_line(entry));
    }
    if count > CARD_ENTRIES {
        text.push_str(&format!("\n…and {} more.", count - CARD_ENTRIES));
    }
    text
}

fn archive_path_of(note: &str) -> String {
    match note.rsplit_once('/') {
        Some((dir, _)) => format!("{dir}/{ARCHIVE_FILE}"),
        None => ARCHIVE_FILE.to_owned(),
    }
}

fn archive_seed(agent: &TeamAgent) -> String {
    format!(
        "---\ntype: agent-memory-archive\nagent: {}\nagent-id: {}\n---\n\n# {} — memory archive\n\nDated entries moved out of the working memory, word for word. Nothing here is read at the start of a task; ask for it by path.\n",
        agent.name, agent.id, agent.name
    )
}

/// How many of each entry (by content hash) a note holds.
fn counts<'a>(entries: impl IntoIterator<Item = &'a Entry>) -> BTreeMap<String, usize> {
    let mut held = BTreeMap::new();
    for entry in entries {
        *held.entry(hash(&entry.text)).or_default() += 1;
    }
    held
}

fn unconfirmed(what: &str, receipt: &Value) -> Refusal {
    let id = receipt.get("id").and_then(Value::as_str).unwrap_or("");
    Refusal::new(
        ReasonClass::Other,
        format!(
            "The {what} write was not confirmed (receipt {id}). Nothing was removed from the memory note. Check the receipt with vault_receipt, then propose again; a retry never duplicates what is already archived."
        ),
    )
}

/// What the agent is told about the archive's save: that it is saved, where
/// and at which revision. Never the receipt itself: a retry can rest on a
/// receipt another chat made, and its actor, id, request hash, root and time
/// are not this chat's to read (the vault_receipt door refuses them too).
fn proof(receipt: &Value, path: &str) -> Value {
    json!({
        "status": "saved",
        "path": path,
        "revision": receipt.get("revision").cloned().unwrap_or(Value::Null),
    })
}

fn saved(receipt: &Value) -> bool {
    receipt.get("status").and_then(Value::as_str) == Some("saved")
}

fn short(id: String) -> String {
    id[..id.len().min(128)].to_owned()
}

const COPIED_THEN_CHANGED: &str = "The entries are in the archive note, then the vault folder was changed, so they are also still in the memory note. Propose again from the folder that is connected.";

/// A vault failure once the archive note holds the entries: a folder changed
/// from here on is not a call that wrote nothing, and is never said as one.
fn after_copy(error: String) -> Refusal {
    if error == crate::memory_vault::VAULT_CHANGED {
        Refusal::new(ReasonClass::Other, COPIED_THEN_CHANGED)
    } else {
        error.into()
    }
}

/// Put `chosen` in the archive note, reading it first so a retry adds only
/// what it does not hold, and confirm it holds them all. `Ok` only then.
fn archive(
    vault: &Vault,
    actor: &str,
    me: &TeamAgent,
    path: &str,
    chosen: &[&Entry],
) -> Result<Value, Refusal> {
    // Only a note the vault says is not there is made new; a note that could
    // not be read is refused, and nothing is written over it.
    let existing = read_all_if_there(vault, actor, path)?;
    let held = existing
        .as_ref()
        .map(|(text, _)| {
            let lines: Vec<&str> = text.lines().collect();
            counts(&entries_of(&lines))
        })
        .unwrap_or_default();
    let mut owed = BTreeMap::new();
    for entry in chosen {
        *owed.entry(hash(&entry.text)).or_insert(0usize) += 1;
    }
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let missing: Vec<&str> = chosen
        .iter()
        .filter(|entry| {
            let key = hash(&entry.text);
            let n = seen.entry(key.clone()).or_default();
            *n += 1;
            *n > held.get(&key).copied().unwrap_or(0)
        })
        .map(|entry| entry.text.as_str())
        .collect();
    let mut receipt = Value::Null;
    if !missing.is_empty() {
        let body = missing.join("\n\n");
        let key = format!("{:x}", Sha256::digest(body.as_bytes()));
        receipt = match &existing {
            None => vault.call(
                actor,
                "write",
                &json!({
                    "path": path,
                    "mode": "create",
                    "content": format!("{}\n{body}\n", archive_seed(me)),
                    "requestId": short(format!("agent-memory-archive-add-{}-{key}", me.id)),
                }),
            )?,
            Some((_, page)) => {
                let revision = page
                    .get("revision")
                    .and_then(Value::as_str)
                    .ok_or("Could not read the archive note's revision.")?;
                vault.call(
                    actor,
                    "write",
                    &json!({
                        "path": path,
                        "mode": "append",
                        "content": format!("\n{body}\n"),
                        "expectedRevision": revision,
                        "requestId": short(format!(
                            "agent-memory-archive-add-{}-{key}-{revision}",
                            me.id
                        )),
                    }),
                )?
            }
        };
        if !saved(&receipt) {
            return Err(unconfirmed("archive", &receipt));
        }
    }
    #[cfg(test)]
    crate::test_hook::reach("archive.copied");
    // The archive as it is now must hold every entry, verbatim.
    let (text, page) = read_all(vault, actor, path).map_err(after_copy)?;
    let lines: Vec<&str> = text.lines().collect();
    let now = counts(&entries_of(&lines));
    if owed
        .iter()
        .any(|(key, n)| now.get(key).copied().unwrap_or(0) < *n)
    {
        return Err(Refusal::new(
            ReasonClass::Other,
            "The archive note does not hold every entry after its save, so nothing was removed from the memory note. Propose again.",
        ));
    }
    if receipt.is_null() {
        // Nothing was written: every entry was there already, from an earlier
        // try. Bytes that can be read are not yet bytes that are saved, so the
        // receipt of the write that made the archive what it is must be saved
        // (reconciled now if it was left pending) before anything leaves the
        // memory note.
        let revision = page.get("revision").and_then(Value::as_str).unwrap_or("");
        receipt = match vault
            .receipt_for_content(path, revision)
            .map_err(after_copy)?
        {
            Some(earlier) if saved(&earlier) => earlier,
            Some(earlier) => return Err(unconfirmed("earlier archive", &earlier)),
            None => {
                return Err(Refusal::new(
                    ReasonClass::Other,
                    "The archive note already holds these entries, but no saved receipt records how it came to hold them, so nothing was removed from the memory note. Check the archive note, then propose again.",
                ))
            }
        };
    }
    Ok(receipt)
}

/// The one exact patch that removes `chosen` (as they are in `lines`) from the
/// note: the span from the first to the last of them, less those entries.
/// Anything between them that is not chosen stays. The span is widened by
/// whole lines above it until it matches the note exactly once.
fn removal(text: &str, lines: &[&str], found: &[Entry]) -> Option<(String, String)> {
    let all = entries_of(lines);
    let first = found.iter().map(|e| e.start).min()?;
    let last = found.iter().map(|e| e.end).max()?;
    let kept: Vec<String> = all
        .iter()
        .filter(|e| e.start >= first && e.end <= last)
        .filter(|e| !found.iter().any(|f| f.start == e.start))
        .map(|e| lines[e.start..e.end].join("\n"))
        .collect();
    let mut from = first;
    loop {
        let tail = last < lines.len();
        let mut old = lines[from..last].join("\n");
        if tail {
            old.push('\n');
        }
        let mut new = String::new();
        if from < first {
            new.push_str(&lines[from..first].join("\n"));
            if !kept.is_empty() || tail {
                new.push('\n');
            }
        }
        new.push_str(&kept.join("\n"));
        if tail && !kept.is_empty() {
            new.push('\n');
        }
        if text.matches(&old).count() == 1 {
            return Some((old, new));
        }
        if from == 0 {
            return None;
        }
        from -= 1;
    }
}

/// Which of `approved` the note holds now, verbatim, one for each; `None`
/// when any is gone or changed.
fn locate(lines: &[&str], approved: &[Entry]) -> Option<Vec<Entry>> {
    let mut now = entries_of(lines);
    let mut found = Vec::new();
    for want in approved {
        let at = now.iter().position(|e| hash(&e.text) == hash(&want.text))?;
        found.push(now.remove(at));
    }
    Some(found)
}

/// The header's pointer line, as one patch: replace the one there, or put it
/// above the first section.
fn pointer_patch(lines: &[&str], archive: &str, today: &str) -> Option<(String, String)> {
    let file = archive.rsplit('/').next().unwrap_or(archive);
    let note = file.trim_end_matches(".md");
    let line = format!("{POINTER}older entries were moved to [[{note}]] (last on {today}).");
    let at = layout(lines).first_section;
    if let Some(have) = lines[..at].iter().position(|l| l.starts_with(POINTER)) {
        return (lines[have] != line).then(|| (lines[have].to_owned(), line));
    }
    if at < lines.len() {
        Some((
            lines[..=at].join("\n"),
            format!(
                "{}\n\n{line}\n\n{}",
                lines[..at].join("\n").trim_end(),
                lines[at]
            ),
        ))
    } else {
        let all = lines.join("\n");
        let with = format!("{}\n\n{line}", all.trim_end());
        Some((all, with))
    }
}

/// Propose archiving `caller`'s old entries, or an agent in its subtree's, put
/// it to the person, and move them only on their Allow. `ask` raises the card.
#[allow(clippy::too_many_arguments)]
pub async fn propose<A, F>(
    vault: &Vault,
    actor: &str,
    caller: &TeamAgent,
    team: &[TeamAgent],
    proposal: ArchiveProposal,
    today: &str,
    ask: A,
) -> Result<Value, Refusal>
where
    A: FnOnce(crate::permission::Request) -> F,
    F: Future<Output = Answer>,
{
    let invalid = |error: String| Refusal::new(ReasonClass::Validation, error);
    let me = crate::team::subtree_target(caller, team, proposal.agent.as_deref())
        .map_err(|error| Refusal::new(ReasonClass::ScopeRefused, error))?;
    let whose = if me.id == caller.id {
        "your memory".to_owned()
    } else {
        format!("{}'s memory", me.name)
    };
    let path = me
        .memory_note
        .clone()
        .ok_or_else(|| invalid(format!("{} has no memory note yet.", me.name)))?;
    // The card waits on the person: what it was read from is where it is
    // written, or nowhere (`Vault::pinned`).
    let vault = &vault.pinned()?;
    // Read only: nothing is written before the person allows it, and the
    // header of a renamed agent's note is never relabelled by an archive.
    let (text, _) = read_all_if_there(vault, actor, &path)?.ok_or_else(|| {
        invalid(format!(
            "{} has no memory note yet, so there is nothing to archive.",
            me.name
        ))
    })?;
    let chosen = select(&text, &proposal.before, today).map_err(invalid)?;
    let archive_path = archive_path_of(&path);
    let wait = wait_for(proposal.wait_seconds);
    let request = crate::permission::Request {
        chat_key: Some(actor.to_string()),
        tool_name: Some("mcp__octiq__vault_agent_memory_archive".into()),
        tool_input: Some(json!({
            "change": describe(&me.name, &path, &archive_path, &chosen),
        })),
        once: true,
        answer_within_secs: Some(wait.as_secs()),
        // The entries by date and words, not by line: saving refreshed
        // Lessons moves them down without changing them.
        basis: format!(
            "{:?}",
            (
                vault.root(),
                &me.id,
                &path,
                chosen
                    .iter()
                    .map(|e| (&e.date, &e.text))
                    .collect::<Vec<_>>()
            )
        ),
        ..Default::default()
    };
    approved(&ask(request).await, wait, &whose)?;

    // The note as it is after the Allow. An entry appended meanwhile stays;
    // one the person approved that is no longer there as approved stops it.
    let changed = || {
        Refusal::new(
            ReasonClass::Other,
            format!("An entry of {whose} changed while the card was up, so nothing was moved. Read the memory again and propose from what is there now."),
        )
    };
    let (text, _) = read_all(vault, actor, &path)?;
    let lines: Vec<&str> = text.lines().collect();
    let found = locate(&lines, &chosen).ok_or_else(changed)?;
    let receipt = archive(
        vault,
        actor,
        me,
        &archive_path,
        &found.iter().collect::<Vec<_>>(),
    )?;

    // Remove exactly those entries, against the revision read now. A note
    // that moved meanwhile is read again; one whose entries changed refuses.
    let mut removed = Value::Null;
    for attempt in 0..3 {
        let (text, page) = read_all(vault, actor, &path).map_err(after_copy)?;
        let lines: Vec<&str> = text.lines().collect();
        let Some(found) = locate(&lines, &chosen) else {
            // Already gone: an earlier try of this call removed them.
            if entries_of(&lines)
                .iter()
                .all(|e| !chosen.iter().any(|c| hash(&c.text) == hash(&e.text)))
            {
                removed = json!({ "status": "saved", "already": true });
                break;
            }
            return Err(changed());
        };
        let (old, new) = removal(&text, &lines, &found).ok_or_else(|| {
            Refusal::new(
                ReasonClass::Other,
                "The entries could not be told apart from the rest of the note, so none was removed; they are in the archive and still in the memory note.",
            )
        })?;
        let revision = page
            .get("revision")
            .and_then(Value::as_str)
            .ok_or("Could not read the memory note's revision.")?
            .to_owned();
        let key = format!(
            "{:x}",
            Sha256::digest(format!("{revision}\n{old}").as_bytes())
        );
        match vault.call(
            actor,
            "patch",
            &json!({
                "path": path, "oldText": old, "newText": new,
                "expectedRevision": revision,
                "requestId": short(format!("agent-memory-archive-rm-{}-{key}", me.id)),
            }),
        ) {
            Ok(done) if saved(&done) => {
                removed = done;
                break;
            }
            Ok(done) => return Err(unconfirmed("removal", &done)),
            Err(error) if error.contains("Revision conflict") && attempt < 2 => continue,
            Err(error) => return Err(after_copy(error)),
        }
    }
    if removed.is_null() {
        return Err(Refusal::new(
            ReasonClass::Other,
            "The memory note kept changing, so the entries were archived but not removed from it. Propose again; nothing will be duplicated.",
        ));
    }

    // The pointer is a convenience: if it cannot be written the move stands.
    let pointer = (|| -> Result<&'static str, String> {
        let (text, page) = read_all(vault, actor, &path)?;
        let lines: Vec<&str> = text.lines().collect();
        let Some((old, new)) = pointer_patch(&lines, &archive_path, today) else {
            return Ok("present");
        };
        let revision = page
            .get("revision")
            .and_then(Value::as_str)
            .ok_or("no revision")?
            .to_owned();
        let key = format!(
            "{:x}",
            Sha256::digest(format!("{revision}\n{new}").as_bytes())
        );
        let done = vault.call(
            actor,
            "patch",
            &json!({
                "path": path, "oldText": old, "newText": new,
                "expectedRevision": revision,
                "requestId": short(format!("agent-memory-archive-ptr-{}-{key}", me.id)),
            }),
        )?;
        if saved(&done) {
            Ok("saved")
        } else {
            Err("the write was not confirmed".into())
        }
    })();
    let moved = found.len();
    Ok(json!({
        "status": "saved",
        "text": format!("The person approved it: {moved} {} moved from {whose} to {archive_path}, word for word. The Lessons, the header and the newer entries are unchanged.",
            if moved == 1 { "entry" } else { "entries" }),
        "agent": me.name,
        "path": path,
        "archivePath": archive_path,
        "moved": moved,
        "receipt": removed,
        "archiveReceipt": proof(&receipt, &archive_path),
        "pointer": match pointer { Ok(state) => json!(state), Err(why) => json!(format!("not written: {why}")) },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const TODAY: &str = "2026-12-18";
    const NOTE_PATH: &str = "agent-zone/agents/nova/memory.md";
    const ARCHIVE: &str = "agent-zone/agents/nova/memory-archive.md";
    const SEED: &str = "---\ntype: agent-memory\nagent: Nova\nagent-id: agent_n\n---\n\n# Nova — memory\n\nWorking memory for Nova.\n\n## Lessons\n\n- Keep it short.\n";

    fn entry(date: &str, body: &str) -> String {
        format!("\n## {date}\n\n{body}\n")
    }

    fn note(entries: &[(&str, &str)]) -> String {
        let mut text = SEED.to_owned();
        for (date, body) in entries {
            text.push_str(&entry(date, body));
        }
        text
    }

    struct Fixture {
        vault: Vault,
        root: PathBuf,
        me: TeamAgent,
        _base: crate::test_dir::TestDir,
    }

    impl Fixture {
        fn new(text: &str) -> Self {
            let base = crate::test_dir::TestDir::new("memory-archive");
            let root = base.join("vault");
            std::fs::create_dir_all(root.join("agent-zone/agents/nova")).unwrap();
            std::fs::write(root.join(NOTE_PATH), text).unwrap();
            let vault = Vault::at(base.join("profile"));
            vault
                .configure(crate::memory_vault::Config {
                    path: root.to_string_lossy().into_owned(),
                    writable: true,
                })
                .unwrap();
            let me: TeamAgent = serde_json::from_value(json!({
                "id": "agent_n", "name": "Nova", "role": "", "agent": "claude",
                "model": "m", "access": "auto",
                "memoryNote": NOTE_PATH,
                "createdAt": 0, "updatedAt": 0,
            }))
            .unwrap();
            Self {
                vault,
                root,
                me,
                _base: base,
            }
        }

        fn note(&self) -> String {
            std::fs::read_to_string(self.root.join(NOTE_PATH)).unwrap()
        }

        fn archive(&self) -> Option<String> {
            std::fs::read_to_string(self.root.join(ARCHIVE)).ok()
        }

        /// Run the proposal; `during` runs while the card is up.
        async fn propose(
            &self,
            before: &str,
            decision: &'static str,
            during: impl FnOnce(&PathBuf),
        ) -> Result<Value, Refusal> {
            let root = self.root.clone();
            propose(
                &self.vault,
                "chat:lead",
                &self.me,
                std::slice::from_ref(&self.me),
                ArchiveProposal {
                    agent: None,
                    before: before.into(),
                    wait_seconds: None,
                },
                TODAY,
                move |_| {
                    during(&root);
                    std::future::ready(Answer {
                        decision,
                        reason: if decision == "allow" {
                            String::new()
                        } else {
                            crate::permission::DENIED.into()
                        },
                    })
                },
            )
            .await
        }
    }

    fn texts(text: &str) -> Vec<String> {
        let lines: Vec<&str> = text.lines().collect();
        entries_of(&lines).into_iter().map(|e| e.text).collect()
    }

    #[test]
    fn exactly_fourteen_days_old_may_go_and_one_day_younger_never() {
        // Today is 2026-12-18: 2026-12-04 is 14 days old, 2026-12-05 is 13.
        let text = note(&[("2026-12-04", "a"), ("2026-12-05", "b")]);
        let chosen = select(&text, "2026-12-05", TODAY).unwrap();
        assert_eq!(chosen.len(), 1);
        assert_eq!(chosen[0].date, "2026-12-04");
        let refused = select(&text, "2026-12-06", TODAY).unwrap_err();
        assert!(
            refused.contains("2026-12-05") && refused.contains("never archived"),
            "{refused}"
        );
    }

    #[test]
    fn a_heading_that_is_not_a_real_date_is_kept_and_a_bad_cutoff_is_refused() {
        let text = note(&[("2026-13-40", "odd"), ("2026-12-17", "fresh")]);
        assert!(select(&text, "2026-12-01", TODAY)
            .unwrap_err()
            .contains("nothing to archive"));
        assert!(select(&text, "soon", TODAY)
            .unwrap_err()
            .contains("YYYY-MM-DD"));
    }

    #[tokio::test]
    async fn the_old_entries_move_word_for_word_and_the_rest_stays() {
        let f = Fixture::new(&note(&[
            ("2026-09-01", "Old one.\n\n- with a list"),
            ("2026-09-02", "Old two."),
            ("2026-12-10", "Young."),
        ]));
        let before = f.note();
        let moved = f.propose("2026-10-01", "allow", |_| {}).await.unwrap();
        assert_eq!(moved["moved"], 2);
        let archive = f.archive().expect("archive written");
        for body in [
            "## 2026-09-01\n\nOld one.\n\n- with a list",
            "## 2026-09-02\n\nOld two.",
        ] {
            assert!(archive.contains(body), "{archive}");
        }
        let after = f.note();
        assert!(
            !after.contains("Old one.") && !after.contains("Old two."),
            "{after}"
        );
        assert!(after.contains("## 2026-12-10\n\nYoung."));
        assert!(after.contains("## Lessons\n\n- Keep it short."));
        assert!(after.contains("> Archive: older entries were moved to [[memory-archive]]"));
        assert_eq!(moved["pointer"], "saved");
        // Everything that left is in the archive; nothing else changed.
        for gone in texts(&before)
            .into_iter()
            .filter(|t| !after.contains(t.as_str()))
        {
            assert!(archive.contains(&gone), "lost: {gone}");
        }
    }

    #[tokio::test]
    async fn a_decline_writes_nothing() {
        let f = Fixture::new(&note(&[("2026-09-01", "Old.")]));
        let before = f.note();
        let refused = f.propose("2026-10-01", "deny", |_| {}).await.unwrap_err();
        assert!(!refused.message.is_empty());
        assert_eq!(f.note(), before);
        assert!(f.archive().is_none());
    }

    #[tokio::test]
    async fn an_archive_that_cannot_be_saved_leaves_every_entry_in_the_note() {
        let f = Fixture::new(&note(&[("2026-09-01", "Old."), ("2026-09-02", "Older.")]));
        let before = f.note();
        // A folder where the archive note should be: the write cannot land.
        std::fs::create_dir_all(f.root.join(ARCHIVE)).unwrap();
        let refused = f.propose("2026-10-01", "allow", |_| {}).await;
        assert!(refused.is_err());
        assert_eq!(f.note(), before, "the memory note is untouched");
    }

    /// What a first try that died between the archive and the removal left:
    /// the archive written through the vault, so it has its receipt.
    fn archived_before_the_crash(f: &Fixture, entries: &str) {
        let seed = archive_seed(&f.me);
        f.vault
            .call(
                "chat:earlier",
                "write",
                &json!({
                    "path": ARCHIVE, "mode": "create",
                    "content": format!("{seed}\n{entries}\n"),
                    "requestId": "earlier-archive-write",
                }),
            )
            .unwrap();
    }

    /// Set the status of every receipt that records the archive note.
    fn set_archive_receipt_status(f: &Fixture, status: &str) -> usize {
        let dir = f._base.join("profile/memory-vault-receipts");
        let mut changed = 0;
        for file in std::fs::read_dir(dir).unwrap().flatten() {
            let mut receipt: Value =
                serde_json::from_slice(&std::fs::read(file.path()).unwrap()).unwrap();
            if receipt["path"] == ARCHIVE {
                receipt["status"] = json!(status);
                std::fs::write(file.path(), serde_json::to_vec(&receipt).unwrap()).unwrap();
                changed += 1;
            }
        }
        changed
    }

    #[tokio::test]
    async fn a_retry_after_a_crash_between_archive_and_removal_does_not_duplicate() {
        // The first attempt archived both and died before the removal.
        let f = Fixture::new(&note(&[("2026-09-01", "Old."), ("2026-09-02", "Older.")]));
        archived_before_the_crash(&f, "## 2026-09-01\n\nOld.\n\n## 2026-09-02\n\nOlder.");
        let done = f.propose("2026-10-01", "allow", |_| {}).await.unwrap();
        let archive = f.archive().unwrap();
        assert_eq!(archive.matches("## 2026-09-01").count(), 1, "{archive}");
        assert_eq!(archive.matches("## 2026-09-02").count(), 1, "{archive}");
        assert!(!f.note().contains("Old."));
        assert_eq!(
            done["archiveReceipt"]["status"], "saved",
            "a saved receipt backs the removal even when nothing was written"
        );
    }

    #[tokio::test]
    async fn a_retry_resting_on_another_chats_receipt_tells_the_agent_only_that_it_is_saved() {
        // chat:earlier made the archive write; chat:lead retries and dedupes.
        let f = Fixture::new(&note(&[("2026-09-01", "Old.")]));
        archived_before_the_crash(&f, "## 2026-09-01\n\nOld.");
        let done = f.propose("2026-10-01", "allow", |_| {}).await.unwrap();
        assert!(!f.note().contains("Old."), "the removal still happens");
        let proof = done["archiveReceipt"].as_object().unwrap();
        let mut keys: Vec<&str> = proof.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["path", "revision", "status"], "{proof:?}");
        assert_eq!(proof["status"], "saved");
        assert_eq!(proof["path"], ARCHIVE);
        assert!(!proof["revision"].as_str().unwrap().is_empty());
        let whole = done.to_string();
        assert!(!whole.contains("chat:earlier"), "{whole}");
        assert!(!whole.contains("earlier-archive-write"), "{whole}");
    }

    #[tokio::test]
    async fn a_retry_whose_archive_receipt_is_not_saved_removes_nothing() {
        let f = Fixture::new(&note(&[("2026-09-01", "Old.")]));
        archived_before_the_crash(&f, "## 2026-09-01\n\nOld.");
        assert_eq!(set_archive_receipt_status(&f, "needs_review"), 1);
        let before = f.note();
        let refused = f.propose("2026-10-01", "allow", |_| {}).await.unwrap_err();
        assert!(refused.message.contains("not confirmed"), "{refused}");
        assert_eq!(f.note(), before, "nothing left the memory note");
    }

    #[tokio::test]
    async fn a_pending_archive_receipt_is_reconciled_and_the_removal_then_goes_ahead() {
        let f = Fixture::new(&note(&[("2026-09-01", "Old.")]));
        archived_before_the_crash(&f, "## 2026-09-01\n\nOld.");
        // The crash left the receipt pending; the bytes are as it recorded.
        assert_eq!(set_archive_receipt_status(&f, "pending"), 1);
        let done = f.propose("2026-10-01", "allow", |_| {}).await.unwrap();
        assert_eq!(done["archiveReceipt"]["status"], "saved");
        assert!(!f.note().contains("Old."));
    }

    #[tokio::test]
    async fn an_archive_no_receipt_records_is_not_proof_enough_to_remove_anything() {
        let f = Fixture::new(&note(&[("2026-09-01", "Old.")]));
        let seed = archive_seed(&f.me);
        std::fs::write(
            f.root.join(ARCHIVE),
            format!("{seed}\n## 2026-09-01\n\nOld.\n"),
        )
        .unwrap();
        let before = f.note();
        let refused = f.propose("2026-10-01", "allow", |_| {}).await.unwrap_err();
        assert!(refused.message.contains("no saved receipt"), "{refused}");
        assert_eq!(f.note(), before);
    }

    #[tokio::test]
    async fn proposing_and_declining_write_nothing_even_for_a_renamed_agent() {
        // The note's header still names Nova; the roster says Nova Prime.
        // Relabelling the header is a write: it must not happen before Allow,
        // and a decline leaves every byte as it was.
        let mut f = Fixture::new(&note(&[("2026-09-01", "Old.")]));
        f.me.name = "Nova Prime".into();
        let before = f.note();
        let seen_during = std::cell::RefCell::new(String::new());
        let refused = f
            .propose("2026-10-01", "deny", |root| {
                *seen_during.borrow_mut() = std::fs::read_to_string(root.join(NOTE_PATH)).unwrap();
            })
            .await
            .unwrap_err();
        assert!(!refused.message.is_empty());
        assert_eq!(*seen_during.borrow(), before, "no write before the card");
        assert_eq!(f.note(), before, "no write after the decline");
        assert!(f.archive().is_none());
    }

    #[tokio::test]
    async fn two_identical_entries_are_both_kept_in_the_archive() {
        let f = Fixture::new(&note(&[("2026-09-01", "Same."), ("2026-09-01", "Same.")]));
        f.propose("2026-10-01", "allow", |_| {}).await.unwrap();
        assert_eq!(
            f.archive()
                .unwrap()
                .matches("## 2026-09-01\n\nSame.")
                .count(),
            2
        );
        assert!(!f.note().contains("Same."));
    }

    #[tokio::test]
    async fn an_entry_appended_while_the_card_was_up_is_kept() {
        let f = Fixture::new(&note(&[("2026-09-01", "Old."), ("2026-12-10", "Young.")]));
        f.propose("2026-10-01", "allow", |root| {
            let path = root.join(NOTE_PATH);
            let mut text = std::fs::read_to_string(&path).unwrap();
            text.push_str(&entry("2026-12-17", "Appended meanwhile."));
            std::fs::write(&path, text).unwrap();
        })
        .await
        .unwrap();
        let after = f.note();
        assert!(after.contains("Appended meanwhile."), "{after}");
        assert!(after.contains("Young."));
        assert!(!after.contains("Old."));
    }

    #[tokio::test]
    async fn an_entry_edited_while_the_card_was_up_stops_the_move() {
        let f = Fixture::new(&note(&[("2026-09-01", "Old.")]));
        let refused = f
            .propose("2026-10-01", "allow", |root| {
                let path = root.join(NOTE_PATH);
                let text = std::fs::read_to_string(&path)
                    .unwrap()
                    .replace("Old.", "Edited.");
                std::fs::write(&path, text).unwrap();
            })
            .await
            .unwrap_err();
        assert!(
            refused.message.contains("changed while the card was up"),
            "{refused}"
        );
        assert!(f.note().contains("Edited."), "the edit is not overwritten");
        assert!(f.archive().is_none());
    }

    /// A read that cannot be completed is never "not there": an archive path
    /// that holds a folder (or anything else the vault cannot read as a note)
    /// refuses the move and takes nothing out of the working note.
    #[tokio::test]
    async fn an_archive_note_that_cannot_be_read_refuses_and_is_not_made_anew() {
        let f = Fixture::new(&note(&[("2026-09-01", "Old.")]));
        let before = f.note();
        std::fs::create_dir_all(f.root.join(ARCHIVE)).unwrap();
        let refused = f.propose("2026-10-01", "allow", |_| {}).await.unwrap_err();
        assert!(
            refused.message.contains("Expected a regular Markdown file"),
            "{refused}"
        );
        assert_eq!(f.note(), before, "nothing leaves the working note");
        assert!(f.root.join(ARCHIVE).is_dir(), "the folder is left alone");
    }
}
