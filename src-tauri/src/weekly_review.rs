//! The weekly lead review: once a week the host opens ONE new chat per lead,
//! run as that lead, seeded with a digest the host built from its own
//! records. The lead then reviews its team's work and memory and proposes
//! changes; every write it proposes waits behind the person's Allow card
//! (`memory_lessons`, `memory_archive`, `skill_propose`).
//!
//! **A lead** is a registered agent that reports to no one (`team.rs`).
//!
//! **When.** A pure function of the clock and the settings (`due`): the
//! latest slot (weekday and time, server-local) at or before now, and a lead
//! is due when that slot is newer than its last review and at least as new as
//! the moment the lead was first seen or the settings last changed (`since`).
//! Weeks missed while the server was down give ONE run at the next start,
//! never one per week; installing, re-enabling or changing the slot never
//! fires a slot that lies in the past.
//!
//! **Never twice.** The week is the Monday's date. Before a chat is made the
//! store holds an *intent* for (lead, week) with the chat's id and the turn's
//! id already chosen. A crash after the intent and before the chat is
//! finished by the next tick with the SAME ids, so the chat that exists is
//! the one that was meant (`Host::started`); a crash after the chat and
//! before the confirmation finds the turn already started and only confirms.
//! A confirmed week is never made again. Run now goes through the same door
//! and counts as that week's review.
//!
//! **Failures are said.** A lead that cannot be reviewed (its home project is
//! gone, the roster cannot be read) is skipped with the reason, kept in the
//! store and shown in Settings; the roster being unreadable is never "no
//! leads".
//!
//! Browser-only controls (`dispatch.rs`); no agent hook reaches them.
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::handover::Start;
use crate::orchestration::levels::TaskFact;
use crate::team::{self, LocalNow, TeamAgent};
use crate::workspaces::Workspace;

/// How far back the digest looks.
pub const WINDOW_DAYS: i64 = 7;
/// Tasks listed for one agent before the rest are counted, not listed.
const MAX_TASKS_PER_AGENT: usize = 20;
/// The digest's size, in characters. What does not fit is said, not dropped.
pub const MAX_DIGEST_CHARS: usize = 24_000;
/// How long a failed review waits before the next try.
const RETRY_AFTER_MS: i64 = 10 * 60 * 1000;
const DAY_MS: i64 = 86_400_000;

static LOCK: Mutex<()> = Mutex::new(());
/// One review being made at a time: the tick and Run now never overlap.
static DRIVE: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub enabled: bool,
    /// 0 = Monday … 6 = Sunday.
    pub weekday: u8,
    /// Minutes after local midnight.
    pub minute: u16,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            weekday: 0,
            minute: 9 * 60,
        }
    }
}

impl Settings {
    fn check(&self) -> Result<(), String> {
        if self.weekday > 6 {
            return Err("The weekday is 0 (Monday) to 6 (Sunday).".into());
        }
        if self.minute >= 24 * 60 {
            return Err("The time is a minute of the day, 0 to 1439.".into());
        }
        Ok(())
    }
}

/// A review decided on and not yet confirmed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Intent {
    week: String,
    chat_id: String,
    turn_id: String,
    at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LeadState {
    /// Slots before this are history, not owed.
    since: i64,
    #[serde(default)]
    last_week: Option<String>,
    #[serde(default)]
    chat_id: Option<String>,
    /// Every chat opened for a review of this lead. A proposal made in one,
    /// in any later turn too, is kept until the person answers it
    /// (`review_proposals`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    review_chats: Vec<String>,
    #[serde(default)]
    last_run_at: Option<i64>,
    #[serde(default)]
    intent: Option<Intent>,
    /// Why the last try did not make a chat, until one is made.
    #[serde(default)]
    skipped: Option<String>,
    /// No try before this time.
    #[serde(default)]
    retry_at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Store {
    #[serde(default)]
    settings: Settings,
    #[serde(default)]
    leads: BTreeMap<String, LeadState>,
    /// Why the roster could not be read, until it can.
    #[serde(default)]
    roster_error: Option<String>,
}

pub fn default_path() -> PathBuf {
    crate::profile::profile_dir().join("weekly-review.json")
}

fn read(path: &Path) -> Result<Store, String> {
    let unread =
        |e: &dyn std::fmt::Display| format!("The weekly review store could not be read: {e}");
    match crate::profile::read(path, |e| unread(&e))? {
        Some(bytes) => serde_json::from_slice(&bytes).map_err(|e| unread(&e)),
        None => Ok(Store::default()),
    }
}

fn save(path: &Path, store: &Store) -> Result<(), String> {
    let dir = path
        .parent()
        .ok_or("The weekly review store has no folder.")?;
    crate::profile::make_dir(dir)?;
    let bytes = serde_json::to_vec_pretty(store).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!(".weekly-review-{}.tmp", uuid::Uuid::new_v4()));
    fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

/// Change the store and save it; the answer is the closure's, and only when
/// the save went through.
fn update<R>(path: &Path, change: impl FnOnce(&mut Store) -> R) -> Result<R, String> {
    let _guard = LOCK.lock().map_err(|e| e.to_string())?;
    let mut store = read(path)?;
    let out = change(&mut store);
    save(path, &store)?;
    Ok(out)
}

/// The lead whose weekly review `chat_key` is: a chat this host opened for
/// one, by its own record and nothing an agent says.
pub fn review_lead(path: &Path, chat_key: &str) -> Result<Option<String>, String> {
    let Some(id) = chat_key.strip_prefix("chat:") else {
        return Ok(None);
    };
    Ok(read(path)?
        .leads
        .into_iter()
        .find(|(_, state)| {
            state.review_chats.iter().any(|chat| chat == id)
                || state.chat_id.as_deref() == Some(id)
                || state.intent.as_ref().is_some_and(|i| i.chat_id == id)
        })
        .map(|(lead, _)| lead))
}

/// Each lead's latest review chat, as a chat id.
pub fn latest_review_chats(path: &Path) -> Result<Vec<String>, String> {
    Ok(read(path)?
        .leads
        .into_values()
        .filter_map(|state| state.chat_id.or(state.intent.map(|i| i.chat_id)))
        .collect())
}

// ---------------------------------------------------------------- the clock

/// Days since 1970-01-01 of the local civil day `now` is on.
fn local_days(now: LocalNow) -> i64 {
    (now.ms + i64::from(now.offset_secs) * 1000).div_euclid(DAY_MS)
}

fn local_minute(now: LocalNow) -> i64 {
    (now.ms + i64::from(now.offset_secs) * 1000).rem_euclid(DAY_MS) / 60_000
}

/// 0 = Monday. 1970-01-01 was a Thursday.
fn weekday_of(days: i64) -> i64 {
    (days + 3).rem_euclid(7)
}

/// The week a day is in, named by its Monday's date.
fn week_key_of_day(days: i64) -> String {
    team::utc_date((days - weekday_of(days)) * DAY_MS)
}

/// The week `now` is in.
pub fn week_key(now: LocalNow) -> String {
    week_key_of_day(local_days(now))
}

/// The latest slot at or before `now`: its week, and the instant.
fn latest_slot(now: LocalNow, settings: &Settings) -> (String, i64) {
    let days = local_days(now);
    let monday = days - weekday_of(days);
    let mut slot_day = monday + i64::from(settings.weekday);
    let slot_minute = i64::from(settings.minute);
    if (slot_day, slot_minute) > (days, local_minute(now)) {
        slot_day -= 7;
    }
    let local_ms = slot_day * DAY_MS + slot_minute * 60_000;
    let at = local_ms - i64::from(now.offset_secs) * 1000;
    (week_key_of_day(slot_day), at)
}

/// The next slot after `now`, for Settings to show.
pub fn next_slot(now: LocalNow, settings: &Settings) -> i64 {
    let (_, latest) = latest_slot(now, settings);
    let mut next = latest + 7 * DAY_MS;
    // A slot at exactly `now` is the latest one, not the next.
    if latest > now.ms {
        next = latest;
    }
    next
}

/// The week a lead is owed a review for, if any. Pure.
pub fn due(
    now: LocalNow,
    settings: &Settings,
    last_week: Option<&str>,
    since: i64,
) -> Option<String> {
    if !settings.enabled {
        return None;
    }
    let (week, at) = latest_slot(now, settings);
    if at < since {
        return None;
    }
    match last_week {
        Some(last) if last >= week.as_str() => None,
        _ => Some(week),
    }
}

// ----------------------------------------------------------------- the host

/// What the review needs from the running app, so a test stands its own in.
pub trait Host {
    fn team_path(&self) -> PathBuf;
    fn projects(&self) -> Result<Vec<Workspace>, String>;
    /// The ledger's facts for these agents since a time (hot and cold runs).
    fn facts(&self, since_ms: i64, agent_ids: &[String]) -> Result<Vec<TaskFact>, String>;
    /// A memory note's text; `None` when there is no such note yet.
    fn note(&self, path: &str) -> Result<Option<String>, String>;
    fn has_row(&self, chat_id: &str) -> Result<bool, String>;
    fn save_index(&self, meta: crate::chat_index::ChatMeta) -> Result<(), String>;
    fn start(&self, start: Start) -> Result<(), String>;
    fn started(&self, key: &str, turn_id: &str) -> bool;
}

/// `Host` over the running app.
pub struct Live<'a>(pub &'a crate::dispatch::Services);

impl Host for Live<'_> {
    fn team_path(&self) -> PathBuf {
        self.0.handovers.team.clone()
    }

    fn projects(&self) -> Result<Vec<Workspace>, String> {
        crate::workspaces::list_workspaces_impl(&self.0.workspaces)
    }

    fn facts(&self, since_ms: i64, agent_ids: &[String]) -> Result<Vec<TaskFact>, String> {
        self.0.orchestrations.week_facts(since_ms, agent_ids)
    }

    fn note(&self, path: &str) -> Result<Option<String>, String> {
        let vault = crate::memory_vault::Vault::profile();
        Ok(
            crate::memory_lessons::read_all_if_there(&vault, "host:weekly-review", path)?
                .map(|(text, _)| text),
        )
    }

    fn has_row(&self, chat_id: &str) -> Result<bool, String> {
        crate::chat_index::has_row(chat_id)
    }

    fn save_index(&self, meta: crate::chat_index::ChatMeta) -> Result<(), String> {
        crate::agent_chat::chat_index_save(meta)
    }

    fn start(&self, start: Start) -> Result<(), String> {
        match crate::agent_chat::chat_start_user_impl(
            self.0.chats.clone(),
            start.key,
            start.cwd,
            start.agent,
            start.model,
            Some(start.access),
            Some(start.prompt),
            None,
            None,
            Some(start.extra_dirs),
            Some(start.env),
            start.effort,
            None,
            None,
            Some(start.turn_id),
        ) {
            Err(why) if why.contains("already running") => Ok(()),
            other => other,
        }
    }

    fn started(&self, key: &str, turn_id: &str) -> bool {
        crate::agent_chat::turn_was_started(key, turn_id)
    }
}

// --------------------------------------------------------------- the digest

/// What a memory note holds, as far as the digest needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemoryFacts {
    /// No note yet.
    Missing,
    Unreadable(String),
    Read {
        /// The date after `Reviewed:` in the Lessons section, if it has one.
        reviewed: Option<String>,
        entries: usize,
        newest: Option<String>,
    },
}

/// One agent in the lead's subtree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentFacts {
    pub id: String,
    pub name: String,
    pub role: String,
    /// 0 for the lead, 1 for a report, 2 for a report's report.
    pub depth: usize,
    pub note: Option<String>,
    pub memory: MemoryFacts,
}

/// What the note's text says about itself.
pub fn memory_facts(text: &str) -> MemoryFacts {
    let lines: Vec<&str> = text.lines().collect();
    let layout = crate::memory_lessons::layout(&lines);
    let reviewed = layout.lessons.and_then(|(start, end)| {
        lines[start..end].iter().find_map(|line| {
            let rest = line.split_once("Reviewed:")?.1.trim();
            let date: String = rest.chars().take(10).collect();
            let ok = date.len() == 10
                && date.chars().enumerate().all(|(i, c)| {
                    if i == 4 || i == 7 {
                        c == '-'
                    } else {
                        c.is_ascii_digit()
                    }
                });
            ok.then_some(date)
        })
    });
    let newest = layout
        .entries
        .iter()
        .map(|&i| lines[i].trim_start_matches("## ").trim().to_owned())
        .max();
    MemoryFacts::Read {
        reviewed,
        entries: layout.entries.len(),
        newest,
    }
}

/// The most attempts of one kind a task's line names; the earlier ones are
/// counted.
const MAX_ATTEMPTS_PER_LINE: usize = 6;

/// `#1 fail, #2 pass`, the newest kept when there are too many.
fn numbered(items: Vec<(u32, &str)>) -> String {
    let older = items.len().saturating_sub(MAX_ATTEMPTS_PER_LINE);
    let mut named: Vec<String> = items[older..]
        .iter()
        .map(|(number, what)| format!("#{number} {what}"))
        .collect();
    if older > 0 {
        named.insert(0, format!("{older} earlier not listed"));
    }
    named.join(", ")
}

/// The verdicts in attempt order. Nothing for a task no verdict was ever due
/// on or given for.
fn verdicts_text(task: &TaskFact) -> String {
    let due = task.kind.requires_verdict();
    if task.verdicts.is_empty() || (!due && task.verdicts.iter().all(|(_, v)| v.is_none())) {
        return String::new();
    }
    let items = task
        .verdicts
        .iter()
        .map(|&(number, verdict)| {
            let word = match verdict {
                Some(crate::orchestration::Verdict::Pass) => "pass",
                Some(crate::orchestration::Verdict::Fail) => "fail",
                None => "not recorded",
            };
            (number, word)
        })
        .collect();
    format!(", verdicts {}", numbered(items))
}

fn failed_text(failed: &[(u32, &str)]) -> String {
    if failed.is_empty() {
        return String::new();
    }
    format!(", failed attempts {}", numbered(failed.to_vec()))
}

fn agent_section(agent: &AgentFacts, tasks: &[&TaskFact], today: &str) -> String {
    let indent = "  ".repeat(agent.depth);
    let mut out = format!(
        "{indent}## {}{}\n{indent}Role: {}\n",
        agent.name,
        match agent.depth {
            0 => " (you)",
            1 => " (reports to you)",
            _ => " (a report's report)",
        },
        if agent.role.trim().is_empty() {
            "none written".to_owned()
        } else {
            agent.role.replace('\n', " ")
        }
    );
    let note = agent.note.as_deref().unwrap_or("no note path yet");
    out.push_str(&match &agent.memory {
        MemoryFacts::Missing => format!("{indent}Memory: {note} — no note yet.\n"),
        MemoryFacts::Unreadable(why) => {
            format!("{indent}Memory: {note} — could not be read ({why}).\n")
        }
        MemoryFacts::Read {
            reviewed,
            entries,
            newest,
        } => format!(
            "{indent}Memory: {note} — {entries} dated entries (newest {}); Lessons reviewed: {}.\n",
            newest.as_deref().unwrap_or("none"),
            reviewed
                .as_deref()
                .map_or_else(|| "never".to_owned(), |d| format!("{d}, as of {today}")),
        ),
    });
    if tasks.is_empty() {
        out.push_str(&format!("{indent}Tasks this week: none.\n"));
        return out;
    }
    out.push_str(&format!("{indent}Tasks this week: {}\n", tasks.len()));
    for task in tasks.iter().take(MAX_TASKS_PER_AGENT) {
        let window = if task.in_window < task.attempts {
            format!(" ({} in this window)", task.in_window)
        } else {
            String::new()
        };
        out.push_str(&format!(
            "{indent}- \"{}\" [{}, {:?}] attempts {}{window}, fix rounds {}{}{}, {}{}{} (run {})\n",
            task.title.replace('\n', " "),
            format!("{:?}", task.status).to_lowercase(),
            task.kind,
            task.attempts,
            task.fix_rounds,
            verdicts_text(task),
            failed_text(&task.failed),
            task.failure.map_or("no failure", |f| f),
            if task.accepted {
                ", accepted"
            } else {
                ", not accepted"
            },
            if task.xp > 0 {
                format!(", {} XP", task.xp)
            } else {
                String::new()
            },
            task.run_id,
        ));
    }
    if tasks.len() > MAX_TASKS_PER_AGENT {
        out.push_str(&format!(
            "{indent}… {} more tasks not listed (at most {MAX_TASKS_PER_AGENT} are listed for one agent).\n",
            tasks.len() - MAX_TASKS_PER_AGENT
        ));
    }
    out
}

/// The digest: derived from the ledger's rows and the memory notes, never
/// taken from an agent's own words. Capped at `MAX_DIGEST_CHARS`; the cap is
/// stated and so is what it cut.
pub fn digest(agents: &[AgentFacts], tasks: &[TaskFact], today: &str) -> String {
    let head = format!(
        "Digest of the last {WINDOW_DAYS} days up to {today}, built by OctiqFlow from its task ledger and the memory notes. No agent wrote it. It covers you and the agents under you, two levels down.\n\n"
    );
    let sections: Vec<(&str, String)> = agents
        .iter()
        .map(|agent| {
            let mine: Vec<&TaskFact> = tasks.iter().filter(|t| t.agent_id == agent.id).collect();
            (agent.name.as_str(), agent_section(agent, &mine, today))
        })
        .collect();
    let everything = head.chars().count()
        + sections
            .iter()
            .map(|(_, text)| text.chars().count() + 1)
            .sum::<usize>();
    let mut out = head;
    if everything <= MAX_DIGEST_CHARS {
        for (_, text) in &sections {
            out.push_str(text);
            out.push('\n');
        }
        return out;
    }
    // Something is cut: the footer that says so is part of the cap, so the
    // sections stop short of it, and its own list of names is cut too.
    let budget = MAX_DIGEST_CHARS - FOOTER_CHARS;
    let mut cut: Vec<&str> = Vec::new();
    for (name, text) in &sections {
        if out.chars().count() + text.chars().count() + 1 > budget {
            cut.push(name);
            continue;
        }
        out.push_str(text);
        out.push('\n');
    }
    out.push_str(&footer(&cut));
    out
}

/// The room the cap keeps for the footer that says what was cut.
const FOOTER_CHARS: usize = 1_200;

/// Says what the cap cut, never longer than `FOOTER_CHARS`: the names that
/// fit, then how many more there are.
fn footer(cut: &[&str]) -> String {
    let lead = format!(
        "The digest is capped at {MAX_DIGEST_CHARS} characters. These agents' sections are not shown: "
    );
    let tail = " Ask for them with orchestration_snapshot or read their memory directly.\n";
    // Room left for the names, less the longest "and N more." and a margin.
    let room = FOOTER_CHARS - lead.chars().count() - tail.chars().count() - 40;
    let mut names = String::new();
    let mut listed = 0;
    for name in cut {
        let add = if listed == 0 { 0 } else { 2 } + name.chars().count();
        if names.chars().count() + add > room {
            break;
        }
        if listed > 0 {
            names.push_str(", ");
        }
        names.push_str(name);
        listed += 1;
    }
    let more = cut.len() - listed;
    if more == 0 {
        names.push('.');
    } else if listed == 0 {
        names.push_str(&format!("{more} agents (their names do not fit)."));
    } else {
        names.push_str(&format!(" and {more} more."));
    }
    format!("{lead}{names}{tail}")
}

/// The review's first message. The ONE place its wording lives.
pub fn prompt(lead: &str, date: &str, digest: &str) -> String {
    format!(
        "Weekly review for {lead}, {date}.\n\n\
You are running your weekly review. Do it yourself in this chat: do not create an orchestration run and do not start workers. Your job is to suggest improvements to the person, and to keep your team's memory and skills useful.\n\n\
{digest}\n\
What to do:\n\
1. Read each memory in the digest with vault_agent_memory_read (pass `agent` for anyone under you).\n\
2. Write the person a short report per agent: what went well, and what to improve: the role, the briefs they get, model and effort, retries, recurring failures. Give concrete proposed changes. Change nothing until the person says to: agent_update and agent_update_many save a model or effort change at once, with no card, and every other change to an agent or a team waits on its card.\n\
3. Propose refreshed Lessons with vault_agent_memory_lessons (pass `agent` for someone under you): what still holds, short, never the task log. Put `Reviewed: {date}` in them.\n\
4. Propose archiving entries a refreshed Lessons has absorbed with vault_agent_memory_archive. Entries from the last 14 days are never archived. Archiving never deletes: the entries move to a note beside the memory.\n\
5. Propose a skill with skill_propose only for a reusable procedure that more than one task needed.\n\
6. A lesson that holds for every agent in a project belongs in the project's AGENTS.md: put it in your report as a proposed change for the person to accept.\n\n\
Every write waits for the person's Allow card. The person may not be here, so in this chat a proposal answers at once with status `pending`: nothing has changed yet, the card stays until they answer it, and the answer arrives here as a new message. Do not propose it again and do not wait for it; finish your report. Propose an archive that depends on refreshed Lessons only after the answer says those Lessons were saved.\n\n\
Follow the person's reply-language preference. If a week had no work, say so briefly and stop."
    )
}

// ------------------------------------------------------------- the review

fn lead_title(lead: &str, date: &str) -> String {
    format!("Weekly review · {lead} · {date}")
}

/// Why a try did not make the chat, and whether anything of it exists.
struct Failure {
    /// The chat's row, or its start, may exist: the intent must stay so the
    /// retry finishes THIS chat rather than making another.
    touched: bool,
    why: String,
}

fn build_and_start(
    host: &dyn Host,
    lead_id: &str,
    intent: &Intent,
    now: LocalNow,
) -> Result<(), Failure> {
    let pre = |why: String| Failure {
        touched: false,
        why,
    };
    let team_path = host.team_path();
    let everyone = team::list(&team_path, None, true)
        .map_err(|e| pre(format!("The roster could not be read: {e}")))?;
    let lead = everyone
        .iter()
        .find(|a| a.id == lead_id && a.reports_to.is_none())
        .ok_or_else(|| pre("This agent is no longer a lead.".into()))?
        .clone();
    let projects = host.projects().map_err(pre)?;
    let (project, cwd) =
        crate::lead_threads::location(&team_path, &lead, &projects).map_err(pre)?;
    // The subtree with depths, lead first.
    let ordered = team::subtree(&everyone, &lead.id);
    let ids: Vec<String> = ordered.iter().map(|a| a.id.clone()).collect();
    let tasks = host
        .facts(now.ms - WINDOW_DAYS * DAY_MS, &ids)
        .map_err(|e| pre(format!("The task ledger could not be read: {e}")))?;
    let agents: Vec<AgentFacts> = ordered
        .iter()
        .map(|agent| {
            let memory = match agent.memory_note.as_deref() {
                None => MemoryFacts::Missing,
                Some(path) => match host.note(path) {
                    Ok(Some(text)) => memory_facts(&text),
                    Ok(None) => MemoryFacts::Missing,
                    Err(why) => MemoryFacts::Unreadable(why),
                },
            };
            AgentFacts {
                id: agent.id.clone(),
                name: agent.name.clone(),
                role: agent.role.clone(),
                depth: depth_of(&everyone, &lead.id, &agent.id),
                note: agent.memory_note.clone(),
                memory,
            }
        })
        .collect();
    let date = now.date();
    let text = prompt(&lead.name, &date, &digest(&agents, &tasks, &date));
    let key = format!("chat:{}", intent.chat_id);
    let names: Vec<(String, String)> = projects
        .iter()
        .map(|p| (p.id.clone(), p.name.clone()))
        .collect();
    let brief = team::handover_brief(&team_path, &key, &project.id, &lead.id, &text, &names)
        .map_err(pre)?;
    let settings_model = Some(lead.model.clone()).filter(|m| !m.trim().is_empty());
    let exists = host.has_row(&intent.chat_id).map_err(pre)?;
    let mut touched = exists;
    if !exists {
        let at = now.ms;
        host.save_index(crate::chat_index::ChatMeta {
            lead_of: None,
            id: intent.chat_id.clone(),
            project_id: project.id.clone(),
            title: lead_title(&lead.name, &date),
            latest_response: None,
            latest_response_version: 0,
            custom_title: false,
            agent_title: false,
            session_id: None,
            cwd: Some(cwd.clone()),
            model_id: Some(crate::orchestration::model_id(
                lead.agent,
                settings_model.as_deref(),
            )),
            access: Some(crate::orchestration::access_id(lead.access).into()),
            effort: lead.effort.clone(),
            created_at: at,
            updated_at: at,
            read_at: None,
            pinned: false,
            done_at: None,
            done_held: false,
            deleted_at: None,
            generation: 0,
            launch: None,
        })
        .map_err(|why| Failure {
            // A save that failed may still have written the row.
            touched: true,
            why,
        })?;
        touched = true;
    }
    host.start(Start {
        key,
        cwd,
        agent: lead.agent,
        model: settings_model,
        access: lead.access,
        effort: lead.effort.clone(),
        prompt: brief,
        extra_dirs: Vec::new(),
        env: project.env.clone(),
        turn_id: intent.turn_id.clone(),
    })
    .map_err(|why| Failure { touched, why })
}

fn depth_of(team: &[TeamAgent], root: &str, who: &str) -> usize {
    let mut depth = 0;
    let mut at = who.to_owned();
    while at != root && depth < 8 {
        let Some(manager) = team
            .iter()
            .find(|a| a.id == at)
            .and_then(|a| a.reports_to.clone())
        else {
            break;
        };
        at = manager;
        depth += 1;
    }
    depth
}

/// What a try came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The review's chat, made now or found already made.
    Chat { chat_id: String, new: bool },
    /// No chat: why, and when it tries again.
    Skipped(String),
    /// Waiting out the pause after a failure.
    Waiting,
}

enum Plan {
    Done(Option<String>),
    Go(Intent),
}

/// Make the review for (lead, week), or finish the one begun. The only door:
/// the tick and Run now both come here.
fn drive(
    host: &dyn Host,
    path: &Path,
    lead_id: &str,
    week: &str,
    now: LocalNow,
    manual: bool,
) -> Result<Outcome, String> {
    let _drive = DRIVE.lock().map_err(|e| e.to_string())?;
    // The intent is saved BEFORE anything is made. A save that fails stops
    // here, with nothing made.
    let plan = update(path, |store| {
        let state = store.leads.entry(lead_id.to_owned()).or_default();
        if let Some(intent) = &state.intent {
            if manual || state.retry_at <= now.ms {
                return Some(Plan::Go(intent.clone()));
            }
            return None;
        }
        if state.last_week.as_deref().is_some_and(|last| last >= week) {
            return Some(Plan::Done(state.chat_id.clone()));
        }
        if !manual && state.retry_at > now.ms {
            return None;
        }
        let chat_id = uuid::Uuid::new_v4().to_string();
        let intent = Intent {
            week: week.to_owned(),
            turn_id: format!("weekly-review-{lead_id}-{week}"),
            chat_id,
            at: now.ms,
        };
        state.review_chats.push(intent.chat_id.clone());
        state.intent = Some(intent.clone());
        Some(Plan::Go(intent))
    })?;
    let intent = match plan {
        None => return Ok(Outcome::Waiting),
        Some(Plan::Done(chat)) => {
            return Ok(Outcome::Chat {
                chat_id: chat.unwrap_or_default(),
                new: false,
            })
        }
        Some(Plan::Go(intent)) => intent,
    };
    let key = format!("chat:{}", intent.chat_id);
    // An intent left from an older week (the server was down) is finished AS
    // the week asked for: one chat, recorded under the newer week, so the next
    // tick finds that week done and makes no second catch-up.
    let recorded_week = intent.week.as_str().max(week).to_owned();
    let confirm = |intent: &Intent| {
        update(path, |store| {
            let state = store.leads.entry(lead_id.to_owned()).or_default();
            state.last_week = Some(recorded_week.clone());
            state.chat_id = Some(intent.chat_id.clone());
            state.last_run_at = Some(now.ms);
            state.intent = None;
            state.skipped = None;
            state.retry_at = 0;
        })
    };
    // A crash between the start and its confirmation: the turn is there.
    if host.started(&key, &intent.turn_id) {
        confirm(&intent)?;
        return Ok(Outcome::Chat {
            chat_id: intent.chat_id,
            new: false,
        });
    }
    match build_and_start(host, lead_id, &intent, now) {
        Ok(()) => {
            // The chat exists. A confirmation that does not save is made
            // again by the next tick, which finds the turn started.
            if let Err(why) = confirm(&intent) {
                eprintln!(
                    "weekly review: started but not confirmed ({why}); the next tick confirms it"
                );
            }
            Ok(Outcome::Chat {
                chat_id: intent.chat_id,
                new: true,
            })
        }
        Err(failure) => {
            let why = failure.why.clone();
            update(path, |store| {
                let state = store.leads.entry(lead_id.to_owned()).or_default();
                if !failure.touched {
                    state.intent = None;
                }
                state.skipped = Some(failure.why);
                state.retry_at = now.ms + RETRY_AFTER_MS;
            })?;
            Ok(Outcome::Skipped(why))
        }
    }
}

/// One tick: every lead that is owed a review gets it. Errors are the
/// reasons leads were skipped; they are also in the store.
pub fn tick(host: &dyn Host, path: &Path, now: LocalNow) -> Result<Vec<(String, Outcome)>, String> {
    let roster = team::list(&host.team_path(), None, true);
    let everyone = match roster {
        Ok(everyone) => everyone,
        Err(why) => {
            let why = format!("The roster could not be read: {why}");
            let _ = update(path, |store| store.roster_error = Some(why.clone()));
            return Err(why);
        }
    };
    let store = read(path)?;
    if store.roster_error.is_some() {
        update(path, |store| store.roster_error = None)?;
    }
    let mut done = Vec::new();
    let leads: Vec<&TeamAgent> = everyone.iter().filter(|a| a.reports_to.is_none()).collect();
    let fresh: Vec<&str> = leads
        .iter()
        .filter(|a| !store.leads.contains_key(&a.id))
        .map(|a| a.id.as_str())
        .collect();
    if !fresh.is_empty() {
        update(path, |store| {
            for id in &fresh {
                store
                    .leads
                    .entry((*id).to_owned())
                    .or_insert_with(|| LeadState {
                        since: now.ms,
                        ..LeadState::default()
                    });
            }
        })?;
    }
    if !store.settings.enabled {
        return Ok(done);
    }
    let store = read(path)?;
    for lead in leads {
        let state = store.leads.get(&lead.id).cloned().unwrap_or_default();
        // A pending intent is finished as the current due week's review when
        // that week is newer (downtime across a week); otherwise as its own.
        let owed = due(
            now,
            &store.settings,
            state.last_week.as_deref(),
            state.since,
        );
        let week = match (&state.intent, owed) {
            (Some(intent), Some(owed)) => Some(intent.week.clone().max(owed)),
            (Some(intent), None) => Some(intent.week.clone()),
            (None, owed) => owed,
        };
        let Some(week) = week else { continue };
        let outcome = drive(host, path, &lead.id, &week, now, false)?;
        if outcome != Outcome::Waiting {
            done.push((lead.id.clone(), outcome));
        }
    }
    Ok(done)
}

/// Run now, for one lead. Counts as this week's review: asked twice in a
/// week, the second answer is the first's chat.
pub fn run_now(
    host: &dyn Host,
    path: &Path,
    now: LocalNow,
    lead_id: &str,
) -> Result<Outcome, String> {
    let everyone = team::list(&host.team_path(), None, true)?;
    everyone
        .iter()
        .find(|a| a.id == lead_id && a.reports_to.is_none())
        .ok_or("That agent is not a lead.")?;
    update(path, |store| {
        store
            .leads
            .entry(lead_id.to_owned())
            .or_insert_with(|| LeadState {
                since: now.ms,
                ..LeadState::default()
            });
    })?;
    // A pending older intent is finished as this week's review (drive records
    // the newer week), never as a second chat beside it.
    let week = week_key(now);
    drive(host, path, lead_id, &week, now, true)
}

// --------------------------------------------------------------- Settings

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LeadView {
    pub id: String,
    pub name: String,
    pub last_week: Option<String>,
    pub last_run_at: Option<i64>,
    pub chat_id: Option<String>,
    pub skipped: Option<String>,
    /// A review begun and not yet confirmed.
    pub pending: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub settings: Settings,
    pub leads: Vec<LeadView>,
    pub roster_error: Option<String>,
    pub next_at: i64,
}

pub fn view(path: &Path, team_path: &Path, now: LocalNow) -> Result<View, String> {
    let store = {
        let _guard = LOCK.lock().map_err(|e| e.to_string())?;
        read(path)?
    };
    let (leads, roster_error) = match team::list(team_path, None, true) {
        Ok(everyone) => (
            everyone
                .iter()
                .filter(|a| a.reports_to.is_none())
                .map(|a| {
                    let state = store.leads.get(&a.id).cloned().unwrap_or_default();
                    LeadView {
                        id: a.id.clone(),
                        name: a.name.clone(),
                        last_week: state.last_week,
                        last_run_at: state.last_run_at,
                        chat_id: state.chat_id,
                        skipped: state.skipped,
                        pending: state.intent.is_some(),
                    }
                })
                .collect(),
            None,
        ),
        // Never "no leads": the reason is the answer.
        Err(why) => (
            Vec::new(),
            Some(format!("The roster could not be read: {why}")),
        ),
    };
    Ok(View {
        next_at: next_slot(now, &store.settings),
        settings: store.settings,
        leads,
        roster_error,
    })
}

/// Change the settings. Any change moves every lead's `since` to now, so a
/// slot already in the past is never fired by it.
pub fn set(path: &Path, settings: Settings) -> Result<Settings, String> {
    set_at(path, settings, LocalNow::system().ms)
}

fn set_at(path: &Path, settings: Settings, at: i64) -> Result<Settings, String> {
    settings.check()?;
    update(path, |store| {
        if store.settings != settings {
            for state in store.leads.values_mut() {
                state.since = at;
            }
            store.settings = settings.clone();
        }
        store.settings.clone()
    })
}

/// The background tick, about once a minute.
#[cfg(not(test))]
pub(crate) fn start(svc: crate::dispatch::Services) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(60));
        loop {
            if let Err(why) = tick(&Live(&svc), &default_path(), LocalNow::system()) {
                eprintln!("weekly review: {why}");
            }
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
    });
}

#[cfg(test)]
mod tests;
