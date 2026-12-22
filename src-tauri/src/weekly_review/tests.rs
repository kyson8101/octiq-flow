use super::*;
use crate::agent_chat::ChatAgent;
use crate::orchestration::{TaskKind, TaskStatus, Verdict};
use crate::test_dir::TestDir;
use std::sync::atomic::{AtomicBool, Ordering};

/// Unix ms of a UTC wall time (Howard Hinnant's days_from_civil).
fn ms(y: i64, m: i64, d: i64, h: i64, mi: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    days * DAY_MS + h * 3_600_000 + mi * 60_000
}

fn at(y: i64, m: i64, d: i64, h: i64, mi: i64) -> LocalNow {
    LocalNow {
        ms: ms(y, m, d, h, mi),
        offset_secs: 0,
    }
}

fn monday_nine() -> Settings {
    Settings::default()
}

// ----------------------------------------------------------------- due()

#[test]
fn the_slot_opens_at_nine_sharp_and_not_a_minute_before() {
    let since = ms(2026, 12, 1, 0, 0);
    let last = Some("2026-12-07");
    // 08:59 on Monday 2026-12-14: this week's slot has not come.
    assert_eq!(
        due(at(2026, 12, 14, 8, 59), &monday_nine(), last, since),
        None
    );
    // 09:00: it has.
    assert_eq!(
        due(at(2026, 12, 14, 9, 0), &monday_nine(), last, since),
        Some("2026-12-14".into())
    );
}

#[test]
fn the_week_rolls_over_on_monday_morning() {
    assert_eq!(week_key(at(2026, 12, 13, 23, 59)), "2026-12-07", "Sunday");
    assert_eq!(week_key(at(2026, 12, 14, 0, 0)), "2026-12-14", "Monday");
    assert_eq!(week_key(at(2026, 12, 18, 12, 0)), "2026-12-14", "Friday");
}

#[test]
fn a_disabled_review_is_never_due() {
    let off = Settings {
        enabled: false,
        ..monday_nine()
    };
    assert_eq!(due(at(2026, 12, 18, 12, 0), &off, None, 0), None);
}

#[test]
fn weeks_missed_while_down_give_one_run_and_then_none() {
    let since = ms(2026, 10, 1, 0, 0);
    let now = at(2026, 12, 18, 12, 0);
    // Four Mondays missed: one owed review, for the latest week.
    let owed = due(now, &monday_nine(), Some("2026-11-16"), since);
    assert_eq!(owed.as_deref(), Some("2026-12-14"));
    // Once that is confirmed, nothing is owed, however long it stays down.
    assert_eq!(due(now, &monday_nine(), owed.as_deref(), since), None);
}

#[test]
fn installing_or_re_enabling_never_fires_a_slot_in_the_past() {
    // First seen on Friday, after this week's slot: nothing until next Monday.
    let seen = ms(2026, 12, 18, 12, 0);
    assert_eq!(
        due(at(2026, 12, 18, 12, 1), &monday_nine(), None, seen),
        None
    );
    assert_eq!(
        due(at(2026, 12, 21, 9, 0), &monday_nine(), None, seen),
        Some("2026-12-21".into())
    );
}

#[test]
fn the_slot_follows_the_machines_zone() {
    // 01:00 UTC Monday is 09:00 at +08:00.
    let east = LocalNow {
        ms: ms(2026, 12, 14, 1, 0),
        offset_secs: 8 * 3600,
    };
    assert!(due(east, &monday_nine(), None, 0).is_some());
    let before = LocalNow {
        ms: ms(2026, 12, 14, 0, 59),
        offset_secs: 8 * 3600,
    };
    assert_eq!(due(before, &monday_nine(), Some("2026-12-14"), 0), None);
    assert_eq!(week_key(before), "2026-12-14");
}

#[test]
fn another_weekday_and_time_is_honoured() {
    let wed = Settings {
        enabled: true,
        weekday: 2,
        minute: 18 * 60 + 30,
    };
    assert_eq!(
        due(at(2026, 12, 16, 18, 29), &wed, Some("2026-12-07"), 0),
        None
    );
    assert_eq!(
        due(at(2026, 12, 16, 18, 30), &wed, Some("2026-12-07"), 0),
        Some("2026-12-14".into())
    );
    assert_eq!(
        next_slot(at(2026, 12, 18, 0, 0), &wed),
        ms(2026, 12, 23, 18, 30)
    );
}

// -------------------------------------------------------------- the host

struct Fake {
    dir: TestDir,
    rows: Mutex<Vec<String>>,
    started: Mutex<Vec<(String, String)>>,
    starts: Mutex<Vec<Start>>,
    indexed: Mutex<Vec<crate::chat_index::ChatMeta>>,
    fail_start: AtomicBool,
    facts: Mutex<Vec<TaskFact>>,
}

impl Fake {
    fn new() -> Self {
        Self {
            dir: TestDir::new("weekly-review"),
            rows: Mutex::new(Vec::new()),
            started: Mutex::new(Vec::new()),
            starts: Mutex::new(Vec::new()),
            indexed: Mutex::new(Vec::new()),
            fail_start: AtomicBool::new(false),
            facts: Mutex::new(Vec::new()),
        }
    }
    fn store(&self) -> PathBuf {
        self.dir.join("weekly-review.json")
    }
    fn team(&self) -> PathBuf {
        self.dir.join("team.json")
    }
}

impl Host for Fake {
    fn team_path(&self) -> PathBuf {
        self.team()
    }
    fn projects(&self) -> Result<Vec<Workspace>, String> {
        let home = self.dir.join("project");
        serde_json::from_value(serde_json::json!([{
            "id": "p1", "name": "General", "primaryPath": home.to_string_lossy(),
        }]))
        .map_err(|e| e.to_string())
    }
    fn facts(&self, _since: i64, ids: &[String]) -> Result<Vec<TaskFact>, String> {
        Ok(self
            .facts
            .lock()
            .unwrap()
            .iter()
            .filter(|f| ids.contains(&f.agent_id))
            .cloned()
            .collect())
    }
    fn note(&self, _path: &str) -> Result<Option<String>, String> {
        Ok(Some("# Memory\n\n## Lessons\nReviewed: 2026-12-03\n- keep it short\n\n## 2026-12-10\nA thing happened.\n".into()))
    }
    fn has_row(&self, chat_id: &str) -> Result<bool, String> {
        Ok(self.rows.lock().unwrap().iter().any(|r| r == chat_id))
    }
    fn save_index(&self, meta: crate::chat_index::ChatMeta) -> Result<(), String> {
        self.rows.lock().unwrap().push(meta.id.clone());
        self.indexed.lock().unwrap().push(meta);
        Ok(())
    }
    fn start(&self, start: Start) -> Result<(), String> {
        if self.fail_start.load(Ordering::SeqCst) {
            return Err("the provider is not answering".into());
        }
        self.started
            .lock()
            .unwrap()
            .push((start.key.clone(), start.turn_id.clone()));
        self.starts.lock().unwrap().push(start);
        Ok(())
    }
    fn started(&self, key: &str, turn_id: &str) -> bool {
        self.started
            .lock()
            .unwrap()
            .iter()
            .any(|(k, t)| k == key && t == turn_id)
    }
}

fn draft(name: &str, manager: Option<&TeamAgent>) -> team::TeamDraft {
    team::TeamDraft {
        id: None,
        name: name.into(),
        role: "keeps the lights on".into(),
        agent: ChatAgent::Claude,
        model: "sonnet".into(),
        effort: Some("high".into()),
        access: None,
        project_id: None,
        reports_to: manager.map(|m| m.id.clone()),
        avatar: None,
        team_id: None,
        persistent_prompt: None,
        desktop_tools: None,
        worker_servers: None,
    }
}

/// A host with two leads (Ada, Bo), a report under Ada, and a home project.
fn world() -> (Fake, TeamAgent, TeamAgent, TeamAgent) {
    let fake = Fake::new();
    let ada = team::save(&fake.team(), draft("Ada", None)).unwrap();
    let bo = team::save(&fake.team(), draft("Bo", None)).unwrap();
    let cy = team::save(&fake.team(), draft("Cy", Some(&ada))).unwrap();
    team::set_home(&fake.team(), Some("p1")).unwrap();
    (fake, ada, bo, cy)
}

fn monday() -> LocalNow {
    at(2026, 12, 14, 9, 0)
}

/// The leads named were first seen before the slot. Any other lead on the
/// roster joined long after, so no slot of this test's years is its own.
fn seen_earlier(fake: &Fake, leads: &[&TeamAgent]) {
    let others: Vec<String> = team::list(&fake.team(), None, true)
        .unwrap_or_default()
        .into_iter()
        .filter(|a| a.reports_to.is_none() && !leads.iter().any(|l| l.id == a.id))
        .map(|a| a.id)
        .collect();
    update(&fake.store(), |store| {
        for id in others {
            store.leads.insert(
                id,
                LeadState {
                    since: ms(2099, 1, 1, 0, 0),
                    ..LeadState::default()
                },
            );
        }
        for lead in leads {
            store.leads.insert(
                lead.id.clone(),
                LeadState {
                    since: ms(2026, 12, 1, 0, 0),
                    ..LeadState::default()
                },
            );
        }
    })
    .unwrap();
}

fn state(fake: &Fake, id: &str) -> LeadState {
    read(&fake.store())
        .unwrap()
        .leads
        .get(id)
        .cloned()
        .unwrap_or_default()
}

fn later(now: LocalNow, by_ms: i64) -> LocalNow {
    LocalNow {
        ms: now.ms + by_ms,
        ..now
    }
}

// ------------------------------------------------------------ one a week

#[test]
fn each_lead_gets_exactly_one_chat_a_week_run_as_that_lead() {
    let (fake, ada, bo, _cy) = world();
    seen_earlier(&fake, &[&ada, &bo]);
    let done = tick(&fake, &fake.store(), monday()).unwrap();
    assert_eq!(done.len(), 2, "one per lead, the report is not a lead");
    // Ticking again, at the same minute and a minute later, makes nothing.
    tick(&fake, &fake.store(), monday()).unwrap();
    tick(&fake, &fake.store(), later(monday(), 60_000)).unwrap();
    assert_eq!(fake.starts.lock().unwrap().len(), 2);
    let titles: Vec<String> = fake
        .indexed
        .lock()
        .unwrap()
        .iter()
        .map(|m| m.title.clone())
        .collect();
    assert!(
        titles.contains(&"Weekly review · Ada · 2026-12-14".to_string()),
        "{titles:?}"
    );
    assert!(titles.contains(&"Weekly review · Bo · 2026-12-14".to_string()));
    // Run as the lead: the host knows the chat's lead.
    for start in fake.starts.lock().unwrap().iter() {
        let record = team::lead_for_chat(&fake.team(), &start.key)
            .unwrap()
            .expect("a lead record");
        assert!(record.lead_id == ada.id || record.lead_id == bo.id);
        assert!(start.prompt.contains("Weekly review for"));
    }
    // Not the lead-thread kind.
    for meta in fake.indexed.lock().unwrap().iter() {
        assert!(meta.lead_of.is_none());
    }
    // A confirmed week stays confirmed.
    assert_eq!(
        state(&fake, &ada.id).last_week.as_deref(),
        Some("2026-12-14")
    );
    assert!(state(&fake, &ada.id).intent.is_none());
}

#[test]
fn a_crash_between_the_intent_and_the_chat_finishes_that_chat_once() {
    let (fake, ada, bo, _) = world();
    seen_earlier(&fake, &[&ada, &bo]);
    // The server died after it saved the intent for Ada.
    let intent = Intent {
        week: "2026-12-14".into(),
        chat_id: "chat-meant-for-ada".into(),
        turn_id: format!("weekly-review-{}-2026-12-14", ada.id),
        at: monday().ms,
    };
    update(&fake.store(), |s| {
        s.leads.get_mut(&ada.id).unwrap().intent = Some(intent.clone())
    })
    .unwrap();
    tick(&fake, &fake.store(), monday()).unwrap();
    tick(&fake, &fake.store(), monday()).unwrap();
    let starts = fake.starts.lock().unwrap();
    let adas: Vec<_> = starts
        .iter()
        .filter(|s| s.key == "chat:chat-meant-for-ada")
        .collect();
    assert_eq!(adas.len(), 1, "the chat the intent named, once");
    assert_eq!(starts.len(), 2, "and Bo's, nothing else");
    assert_eq!(
        state(&fake, &ada.id).chat_id.as_deref(),
        Some("chat-meant-for-ada")
    );
}

/// The server died after it saved Ada's intent for a week that is long past.
fn old_intent(fake: &Fake, ada: &TeamAgent, chat: &str) -> String {
    let turn = format!("weekly-review-{}-2026-11-16", ada.id);
    update(&fake.store(), |s| {
        s.leads.get_mut(&ada.id).unwrap().intent = Some(Intent {
            week: "2026-11-16".into(),
            chat_id: chat.into(),
            turn_id: turn.clone(),
            at: ms(2026, 11, 16, 9, 0),
        })
    })
    .unwrap();
    turn
}

#[test]
fn downtime_across_a_week_with_an_intent_left_gives_one_catch_up_chat_not_two() {
    let (fake, ada, _bo, _) = world();
    seen_earlier(&fake, &[&ada]);
    old_intent(&fake, &ada, "chat-from-the-old-week");
    let back = at(2026, 12, 18, 10, 0);
    tick(&fake, &fake.store(), back).unwrap();
    tick(&fake, &fake.store(), later(back, 60_000)).unwrap();
    tick(&fake, &fake.store(), later(back, 2 * 60_000)).unwrap();
    let starts = fake.starts.lock().unwrap();
    assert_eq!(starts.len(), 1, "one chat for the whole downtime");
    assert_eq!(starts[0].key, "chat:chat-from-the-old-week");
    let st = state(&fake, &ada.id);
    assert_eq!(
        st.last_week.as_deref(),
        Some("2026-12-14"),
        "recorded as the current week, so no second catch-up is owed"
    );
    assert_eq!(st.chat_id.as_deref(), Some("chat-from-the-old-week"));
    assert!(st.intent.is_none());
}

#[test]
fn an_old_intent_whose_chat_already_exists_is_that_weeks_review_and_makes_no_second() {
    let (fake, ada, _bo, _) = world();
    seen_earlier(&fake, &[&ada]);
    let turn = old_intent(&fake, &ada, "already-made");
    fake.started
        .lock()
        .unwrap()
        .push(("chat:already-made".into(), turn));
    let back = at(2026, 12, 18, 10, 0);
    tick(&fake, &fake.store(), back).unwrap();
    tick(&fake, &fake.store(), later(back, 60_000)).unwrap();
    assert!(fake.starts.lock().unwrap().is_empty(), "no chat is made");
    let st = state(&fake, &ada.id);
    assert_eq!(st.last_week.as_deref(), Some("2026-12-14"));
    assert_eq!(st.chat_id.as_deref(), Some("already-made"));
}

#[test]
fn run_now_with_an_old_intent_left_finishes_it_as_this_weeks_review() {
    let (fake, ada, _bo, _) = world();
    seen_earlier(&fake, &[&ada]);
    old_intent(&fake, &ada, "chat-from-the-old-week");
    let back = at(2026, 12, 18, 10, 0);
    run_now(&fake, &fake.store(), back, &ada.id).unwrap();
    tick(&fake, &fake.store(), later(back, 60_000)).unwrap();
    assert_eq!(fake.starts.lock().unwrap().len(), 1);
    assert_eq!(
        state(&fake, &ada.id).last_week.as_deref(),
        Some("2026-12-14")
    );
}

#[test]
fn a_crash_after_the_chat_and_before_the_confirmation_only_confirms() {
    let (fake, ada, _bo, _) = world();
    seen_earlier(&fake, &[&ada]);
    let turn = format!("weekly-review-{}-2026-12-14", ada.id);
    update(&fake.store(), |s| {
        s.leads.get_mut(&ada.id).unwrap().intent = Some(Intent {
            week: "2026-12-14".into(),
            chat_id: "made-already".into(),
            turn_id: turn.clone(),
            at: 1,
        })
    })
    .unwrap();
    fake.started
        .lock()
        .unwrap()
        .push(("chat:made-already".into(), turn));
    tick(&fake, &fake.store(), monday()).unwrap();
    assert!(fake.starts.lock().unwrap().is_empty(), "no second chat");
    let st = state(&fake, &ada.id);
    assert_eq!(st.last_week.as_deref(), Some("2026-12-14"));
    assert_eq!(st.chat_id.as_deref(), Some("made-already"));
    assert!(st.intent.is_none());
}

#[test]
fn a_failed_start_is_retried_into_the_same_chat_after_the_pause() {
    let (fake, ada, _bo, _) = world();
    seen_earlier(&fake, &[&ada]);
    fake.fail_start.store(true, Ordering::SeqCst);
    tick(&fake, &fake.store(), monday()).unwrap();
    let st = state(&fake, &ada.id);
    assert!(st.skipped.as_deref().unwrap().contains("not answering"));
    let first = st.intent.clone().expect("kept: a row may exist");
    assert_eq!(fake.indexed.lock().unwrap().len(), 1);
    // Inside the pause nothing is tried.
    fake.fail_start.store(false, Ordering::SeqCst);
    tick(&fake, &fake.store(), later(monday(), 60_000)).unwrap();
    assert!(fake.starts.lock().unwrap().is_empty());
    // After it, the SAME chat starts, and no second row is made.
    tick(&fake, &fake.store(), later(monday(), RETRY_AFTER_MS + 1)).unwrap();
    let starts = fake.starts.lock().unwrap();
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].key, format!("chat:{}", first.chat_id));
    assert_eq!(fake.indexed.lock().unwrap().len(), 1, "one row, ever");
    assert!(state(&fake, &ada.id).skipped.is_none());
}

#[test]
fn a_lead_that_cannot_be_placed_is_skipped_with_the_reason_and_nothing_is_made() {
    let (fake, ada, bo, _) = world();
    // A lead registered to a project that is no longer there.
    let mut gone = draft("Dee", None);
    gone.project_id = Some("gone".into());
    let dee = team::save(&fake.team(), gone).unwrap();
    seen_earlier(&fake, &[&ada, &bo, &dee]);
    let done = tick(&fake, &fake.store(), monday()).unwrap();
    assert!(
        done.iter()
            .any(|(id, o)| *id == dee.id
                && matches!(o, Outcome::Skipped(why) if why.contains("home"))),
        "{done:?}"
    );
    // The others are not held back by it.
    assert_eq!(fake.starts.lock().unwrap().len(), 2);
    assert_eq!(fake.indexed.lock().unwrap().len(), 2);
    let st = state(&fake, &dee.id);
    assert!(st.intent.is_none(), "nothing exists, so nothing is owed");
    assert!(st.skipped.is_some());
    let shown = view(&fake.store(), &fake.team(), monday()).unwrap();
    assert!(shown
        .leads
        .iter()
        .any(|l| l.id == dee.id && l.skipped.is_some()));
}

#[test]
fn an_unreadable_roster_is_said_and_never_shown_as_no_leads() {
    let (fake, ada, _bo, _) = world();
    seen_earlier(&fake, &[&ada]);
    std::fs::write(fake.team(), b"{ not json").unwrap();
    assert!(tick(&fake, &fake.store(), monday()).is_err());
    assert!(fake.starts.lock().unwrap().is_empty());
    let shown = view(&fake.store(), &fake.team(), monday()).unwrap();
    assert!(shown.leads.is_empty());
    assert!(shown
        .roster_error
        .as_deref()
        .unwrap()
        .contains("roster could not be read"));
    assert!(read(&fake.store()).unwrap().roster_error.is_some());
}

#[test]
fn run_now_counts_as_the_weeks_review() {
    let (fake, ada, _bo, _) = world();
    seen_earlier(&fake, &[&ada]);
    let wed = at(2026, 12, 16, 12, 0);
    let first = run_now(&fake, &fake.store(), wed, &ada.id).unwrap();
    let Outcome::Chat { chat_id, new } = first else {
        panic!("{first:?}")
    };
    assert!(new);
    // Asked again, the answer is the same chat.
    let again = run_now(&fake, &fake.store(), wed, &ada.id).unwrap();
    assert_eq!(
        again,
        Outcome::Chat {
            chat_id,
            new: false
        }
    );
    // And the scheduled slot of that week finds it done.
    tick(&fake, &fake.store(), at(2026, 12, 21, 8, 0)).unwrap();
    assert_eq!(fake.starts.lock().unwrap().len(), 1);
    // The next Monday is a new week.
    tick(&fake, &fake.store(), at(2026, 12, 21, 9, 0)).unwrap();
    assert_eq!(fake.starts.lock().unwrap().len(), 2);
}

/// A card from last week's review chat, or a later turn in it, is still a
/// review's: the host remembers every chat it opened, not only the newest.
#[test]
fn an_earlier_weeks_review_chat_is_still_a_review_after_the_week_rolls_over() {
    let (fake, ada, _bo, _) = world();
    seen_earlier(&fake, &[&ada]);
    tick(&fake, &fake.store(), monday()).unwrap();
    tick(&fake, &fake.store(), at(2026, 12, 21, 9, 0)).unwrap();
    let keys: Vec<String> = fake
        .starts
        .lock()
        .unwrap()
        .iter()
        .map(|s| s.key.clone())
        .collect();
    assert_eq!(keys.len(), 2);
    for key in &keys {
        assert_eq!(
            review_lead(&fake.store(), key).unwrap(),
            Some(ada.id.clone()),
            "{key}"
        );
    }
    assert_eq!(review_lead(&fake.store(), "chat:another").unwrap(), None);
}

#[test]
fn run_now_refuses_an_agent_that_is_not_a_lead() {
    let (fake, _ada, _bo, cy) = world();
    assert!(run_now(&fake, &fake.store(), monday(), &cy.id).is_err());
    assert!(fake.starts.lock().unwrap().is_empty());
}

#[test]
fn a_disabled_review_makes_nothing_and_a_settings_change_never_fires_the_past() {
    let (fake, ada, _bo, _) = world();
    seen_earlier(&fake, &[&ada]);
    update(&fake.store(), |s| s.settings.enabled = false).unwrap();
    tick(&fake, &fake.store(), monday()).unwrap();
    assert!(fake.starts.lock().unwrap().is_empty());
    // Turned back on on Friday through the door Settings uses: this week's
    // slot is history.
    let friday = at(2026, 12, 18, 12, 0);
    set_at(&fake.store(), Settings::default(), friday.ms).unwrap();
    tick(&fake, &fake.store(), friday).unwrap();
    assert!(fake.starts.lock().unwrap().is_empty());
    // Next Monday it runs: once for each lead, since the change reset them all.
    tick(&fake, &fake.store(), at(2026, 12, 21, 9, 0)).unwrap();
    assert_eq!(fake.starts.lock().unwrap().len(), 2);
}

#[test]
fn settings_are_checked() {
    let dir = TestDir::new("weekly-review-settings");
    let path = dir.join("weekly-review.json");
    assert!(set(
        &path,
        Settings {
            enabled: true,
            weekday: 7,
            minute: 0
        }
    )
    .is_err());
    assert!(set(
        &path,
        Settings {
            enabled: true,
            weekday: 6,
            minute: 1440
        }
    )
    .is_err());
    let saved = set(
        &path,
        Settings {
            enabled: false,
            weekday: 6,
            minute: 1439,
        },
    )
    .unwrap();
    assert!(!saved.enabled);
    assert_eq!(read(&path).unwrap().settings, saved);
}

// ----------------------------------------------------------- the digest

fn fact(agent: &TeamAgent, title: &str) -> TaskFact {
    TaskFact {
        task_id: format!("task-{title}"),
        run_id: "run-1".into(),
        title: title.into(),
        agent_id: agent.id.clone(),
        agent_name: agent.name.clone(),
        status: TaskStatus::Completed,
        kind: TaskKind::Work,
        attempts: 3,
        in_window: 3,
        verdicts: vec![(3, Some(Verdict::Pass))],
        fix_rounds: 0,
        failed: vec![(1, "disconnected"), (2, "provider quota")],
        failure: None,
        accepted: true,
        xp: 40,
        last_at: 1,
    }
}

#[test]
fn the_first_turn_carries_the_digest_of_the_leads_subtree_only() {
    let (fake, ada, bo, cy) = world();
    seen_earlier(&fake, &[&ada, &bo]);
    *fake.facts.lock().unwrap() = vec![
        fact(&ada, "Ship the thing"),
        fact(&cy, "Fix the other thing"),
        fact(&bo, "Bo's private work"),
    ];
    tick(&fake, &fake.store(), monday()).unwrap();
    let starts = fake.starts.lock().unwrap();
    let adas = starts
        .iter()
        .find(|s| s.prompt.contains("Weekly review for Ada"))
        .unwrap();
    assert!(adas.prompt.contains("Ship the thing"));
    assert!(
        adas.prompt.contains("Fix the other thing"),
        "a report's work"
    );
    assert!(
        !adas.prompt.contains("Bo's private work"),
        "another lead's agents"
    );
    assert!(
        adas.prompt.contains("Lessons reviewed: 2026-12-03"),
        "parsed from the Lessons text"
    );
    assert!(adas.prompt.contains(
        "attempts 3, fix rounds 0, verdicts #3 pass, failed attempts #1 disconnected, #2 provider quota, no failure"
    ));
}

/// The one task line of a digest holding only `task`.
fn line_of(task: TaskFact) -> String {
    let agents = vec![AgentFacts {
        id: task.agent_id.clone(),
        name: "Ada".into(),
        role: String::new(),
        depth: 0,
        note: None,
        memory: MemoryFacts::Missing,
    }];
    digest(&agents, &[task], "2026-12-14")
        .lines()
        .find(|line| line.contains("- \"t\""))
        .unwrap()
        .to_owned()
}

#[test]
fn a_task_line_shows_each_verdict_in_order_and_the_fix_rounds() {
    let (_fake, ada, _bo, _) = world();
    let mut task = fact(&ada, "t");
    task.kind = TaskKind::Review;
    task.fix_rounds = 2;
    task.in_window = 1;
    task.failed.clear();
    task.verdicts = vec![
        (1, Some(Verdict::Fail)),
        (2, None),
        (3, Some(Verdict::Pass)),
    ];
    assert!(line_of(task).contains(
        "attempts 3 (1 in this window), fix rounds 2, verdicts #1 fail, #2 not recorded, #3 pass, no failure"
    ));
    // Work that no verdict was due on says nothing of verdicts.
    let mut work = fact(&ada, "t");
    work.verdicts = vec![(3, None)];
    assert!(!line_of(work).contains("verdicts"));
}

#[test]
fn a_task_with_many_attempts_names_the_newest_and_counts_the_rest() {
    let (_fake, ada, _bo, _) = world();
    let of = |n: usize| {
        let mut task = fact(&ada, "t");
        task.failed = (1..=n as u32).map(|i| (i, "time limit")).collect();
        line_of(task)
    };
    assert!(!of(MAX_ATTEMPTS_PER_LINE).contains("earlier not listed"));
    let past = of(MAX_ATTEMPTS_PER_LINE + 1);
    assert!(
        past.contains("failed attempts 1 earlier not listed, #2 time limit"),
        "{past}"
    );
    assert!(!past.contains("#1 "));
}

#[test]
fn the_digest_says_what_a_cap_cut() {
    let agents: Vec<AgentFacts> = (0..5)
        .map(|i| AgentFacts {
            id: format!("a{i}"),
            name: format!("Agent{i}"),
            role: "x".repeat(6000),
            depth: 1,
            note: None,
            memory: MemoryFacts::Missing,
        })
        .collect();
    let text = digest(&agents, &[], "2026-12-14");
    assert!(text.chars().count() <= MAX_DIGEST_CHARS);
    assert!(text.contains("capped at"));
    assert!(text.contains("Agent4"), "the cut agents are named");
}

fn many_agents(n: usize, last_role: &str) -> Vec<AgentFacts> {
    (0..n)
        .map(|i| AgentFacts {
            id: format!("a{i}"),
            name: format!("Agent{i}"),
            role: if i + 1 == n {
                last_role.to_owned()
            } else {
                "x".into()
            },
            depth: 1,
            note: None,
            memory: MemoryFacts::Missing,
        })
        .collect()
}

#[test]
fn the_whole_digest_stays_under_the_cap_at_its_edge_and_one_past_it() {
    // Exactly the cap: everything fits, no footer.
    let base = digest(&many_agents(6, "x"), &[], "2026-12-14")
        .chars()
        .count();
    let pad = MAX_DIGEST_CHARS - base + 1;
    let exact = digest(&many_agents(6, &"x".repeat(pad)), &[], "2026-12-14");
    assert_eq!(exact.chars().count(), MAX_DIGEST_CHARS);
    assert!(!exact.contains("capped at"), "nothing was cut");
    // One character more: an agent is cut, the footer says so, and the
    // footer is inside the cap too.
    let past = digest(&many_agents(6, &"x".repeat(pad + 1)), &[], "2026-12-14");
    assert!(
        past.chars().count() <= MAX_DIGEST_CHARS,
        "{}",
        past.chars().count()
    );
    assert!(past.contains("capped at"));
    assert!(past.contains("Agent5"), "the cut agent is named");
}

#[test]
fn a_great_many_cut_agents_are_counted_in_a_footer_that_fits_the_cap() {
    let agents: Vec<AgentFacts> = (0..500)
        .map(|i| AgentFacts {
            id: format!("a{i}"),
            name: format!("An agent with a fairly long name {i}"),
            role: "r".repeat(2000),
            depth: 1,
            note: None,
            memory: MemoryFacts::Missing,
        })
        .collect();
    let text = digest(&agents, &[], "2026-12-14");
    assert!(
        text.chars().count() <= MAX_DIGEST_CHARS,
        "{}",
        text.chars().count()
    );
    assert!(
        text.contains(" more."),
        "the rest are counted: {}",
        &text[text.len() - 300..]
    );
}

#[test]
fn a_long_task_list_is_counted_not_silently_dropped() {
    let (_fake, ada, _bo, _) = world();
    let tasks: Vec<TaskFact> = (0..MAX_TASKS_PER_AGENT + 5)
        .map(|i| fact(&ada, &format!("t{i}")))
        .collect();
    let agents = vec![AgentFacts {
        id: ada.id.clone(),
        name: "Ada".into(),
        role: String::new(),
        depth: 0,
        note: Some("agents/ada.md".into()),
        memory: MemoryFacts::Missing,
    }];
    let text = digest(&agents, &tasks, "2026-12-14");
    assert!(text.contains("5 more tasks not listed"));
}

#[test]
fn memory_facts_read_the_reviewed_date_only_from_the_lessons_section() {
    let text = "# Memory\n\n## Lessons\nReviewed: 2026-11-30\n\n## 2026-12-01\nReviewed: 2020-01-01 in an entry\n";
    assert_eq!(
        memory_facts(text),
        MemoryFacts::Read {
            reviewed: Some("2026-11-30".into()),
            entries: 1,
            newest: Some("2026-12-01".into()),
        }
    );
    assert!(matches!(
        memory_facts("# Memory\n\n## 2026-12-01\nx\n"),
        MemoryFacts::Read {
            reviewed: None,
            entries: 1,
            ..
        }
    ));
}
