//! A lead proposing a skill for the person's user-global skills folder.
//!
//! The skill lands in `<home>/.claude/skills/<name>/SKILL.md`, where every
//! Claude Code session of the person reads it. So the write is the person's:
//! the card shows the whole file the host will write (the host builds the
//! frontmatter from `name` and `description`; the agent never supplies it),
//! and nothing is written on a decline, a timeout or with nobody watching.
//!
//! - The name is kebab-case and nothing else: no path separator, no dot, so
//!   it cannot name a path other than its own folder.
//! - A skill that exists is refused unless the call says `replace`, and then
//!   the card shows the old file beside the new. A file that changed while the
//!   card was up refuses the write instead of overwriting what the person
//!   did not see.
//! - The file is written to a temporary name in its folder and put in place
//!   in one step, so a reader never sees half of it.
//! - The home folder is asked of `paths::home_dir()`, never `HOME`.
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::memory_lessons::{approved, wait_for};
use crate::outcome::{ReasonClass, Refusal};
use crate::permission::Answer;

/// The longest skill name, in characters.
pub const MAX_NAME: usize = 64;
/// The longest description, in characters (one line).
pub const MAX_DESCRIPTION: usize = 500;
/// The largest body, in bytes. A skill is a short procedure; a long one is
/// a document and belongs somewhere the person keeps documents.
pub const MAX_BODY: usize = 16 * 1024;

/// `skill_propose`'s arguments.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillProposal {
    pub name: String,
    pub description: String,
    pub body: String,
    #[serde(default)]
    pub replace: bool,
    #[serde(default)]
    pub wait_seconds: Option<u64>,
}

/// `name` is a kebab-case word run: lower-case letters and digits in groups
/// joined by single hyphens. Anything else, a dot or a separator included, is
/// refused so the name can only ever be one folder under the skills folder.
pub fn validate_name(name: &str) -> Result<(), String> {
    let bad = |why: &str| {
        Err(format!(
            "The skill name {name:?} is not valid: {why}. Use kebab-case such as `review-weekly-digest`."
        ))
    };
    if name.is_empty() {
        return bad("it is empty");
    }
    if name.chars().count() > MAX_NAME {
        return bad(&format!("it is longer than {MAX_NAME} characters"));
    }
    let ok = name.split('-').all(|part| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    });
    if !ok {
        return bad("only lower-case letters, digits and single hyphens are allowed");
    }
    Ok(())
}

/// A YAML scalar for the description: plain when that is safe, else quoted
/// (a JSON string is a valid YAML one).
fn scalar(text: &str) -> String {
    let plain = !text.is_empty()
        && !text.starts_with(|c: char| "-?:,[]{}#&*!|>'\"%@` ".contains(c))
        && !text.contains(": ")
        && !text.contains(" #")
        && !text.ends_with(':')
        && !text.ends_with(' ');
    if plain {
        text.to_owned()
    } else {
        Value::String(text.to_owned()).to_string()
    }
}

/// The checks that need no disk, and the file the host would write.
pub fn build_file(proposal: &SkillProposal) -> Result<String, String> {
    validate_name(&proposal.name)?;
    let description = proposal.description.trim();
    if description.is_empty() {
        return Err("A skill needs a description: one line saying when to use it.".into());
    }
    if description.contains('\n') || description.contains('\r') {
        return Err("The description is one line.".into());
    }
    if description.chars().count() > MAX_DESCRIPTION {
        return Err(format!(
            "The description is longer than {MAX_DESCRIPTION} characters."
        ));
    }
    let body = proposal.body.trim();
    if body.is_empty() {
        return Err("A skill needs a body: the procedure itself.".into());
    }
    if body.len() > MAX_BODY {
        return Err(format!(
            "The body is {} bytes; the most a skill may hold is {MAX_BODY}.",
            body.len()
        ));
    }
    // A body that opens with a frontmatter fence would read as a second one.
    if body.lines().next().is_some_and(|l| l.trim() == "---") {
        return Err("The body must not start with `---`; the host writes the frontmatter from name and description.".into());
    }
    Ok(format!(
        "---\nname: {}\ndescription: {}\n---\n\n{body}\n",
        proposal.name,
        scalar(description)
    ))
}

/// `<home>/.claude/skills`.
pub fn skills_dir(home: &Path) -> PathBuf {
    home.join(".claude").join("skills")
}

fn invalid(error: impl Into<String>) -> Refusal {
    Refusal::new(ReasonClass::Validation, error.into())
}

/// Held from the last compare through the publish, so two Allows at the same
/// instant cannot both pass the compare. It orders this process's writes only:
/// an editor or another program that writes between the compare and the publish
/// is still not seen (feedback 7640db4e).
static PUBLISH: Mutex<()> = Mutex::new(());

/// How a write refused at the last compare ends.
const CHANGED_WHILE_UP: &str =
    " changed while the card was up, so nothing was written. Propose again from what is there now.";

/// Whether `message` is that refusal: a stored proposal calls it stale.
pub(crate) fn changed_while_up(message: &str) -> bool {
    message.ends_with(CHANGED_WHILE_UP)
}

/// What is at `file` now: its text, or `None` when there is no such file.
fn current(file: &Path) -> Result<Option<String>, Refusal> {
    match std::fs::read_to_string(file) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Refusal::new(
            ReasonClass::Other,
            format!("Could not read {}: {e}", file.display()),
        )),
    }
}

/// Put `text` at `file`: temporary file first, then one step into place. With
/// `replace` false the step fails if the file appeared meanwhile.
fn place(file: &Path, text: &str, replace: bool) -> Result<(), String> {
    let dir = file.parent().ok_or("The skill has no folder.")?;
    crate::profile::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!(".SKILL-{}.tmp", uuid::Uuid::new_v4()));
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    let done = if replace {
        std::fs::rename(&tmp, file)
    } else {
        // Fails when the file exists, so a skill made meanwhile is not lost.
        std::fs::hard_link(&tmp, file).and_then(|()| std::fs::remove_file(&tmp))
    };
    done.inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
    .map_err(|e| e.to_string())
}

/// What the card shows: the whole file, and the old one beside it on a replace.
fn describe(path: &Path, new: &str, old: Option<&str>) -> String {
    match old {
        None => format!(
            "New skill, written to {} ({} characters):\n\n{new}",
            path.display(),
            new.chars().count()
        ),
        Some(old) => format!(
            "Replacing the skill at {} ({} characters now, {} after):\n\nCurrent file:\n{old}\n\nNew file:\n{new}",
            path.display(),
            old.chars().count(),
            new.chars().count()
        ),
    }
}

/// Propose a skill, put the whole file to the person and write it only on
/// their Allow. `home` is the home folder (`paths::home_dir()`); `ask` raises
/// the card and waits.
pub async fn propose<A, F>(
    home: &Path,
    actor: &str,
    proposal: SkillProposal,
    ask: A,
) -> Result<Value, Refusal>
where
    A: FnOnce(crate::permission::Request) -> F,
    F: Future<Output = Answer>,
{
    let file_text = build_file(&proposal).map_err(invalid)?;
    let dir = skills_dir(home).join(&proposal.name);
    let file = dir.join("SKILL.md");
    // A linked skill folder could send the write somewhere the card did not name.
    if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(invalid(format!(
            "{} is a link, so no skill is written there.",
            dir.display()
        )));
    }
    let old = current(&file)?;
    if old.is_some() && !proposal.replace {
        return Err(invalid(format!(
            "A skill called {} already exists. Propose another name, or pass replace: true to show the person the old file beside the new one.",
            proposal.name
        )));
    }
    if old.is_none() && proposal.replace {
        return Err(invalid(format!(
            "There is no skill called {} to replace. Leave replace out to add it.",
            proposal.name
        )));
    }
    if old.as_deref() == Some(file_text.as_str()) {
        return Err(invalid(format!(
            "{} already holds exactly this file, so nothing would change.",
            proposal.name
        )));
    }
    let wait = wait_for(proposal.wait_seconds);
    let request = crate::permission::Request {
        chat_key: Some(actor.to_string()),
        tool_name: Some("mcp__octiq__skill_propose".into()),
        tool_input: Some(json!({
            "change": describe(&file, &file_text, old.as_deref()),
        })),
        once: true,
        answer_within_secs: Some(wait.as_secs()),
        basis: format!("{:?}", (&file, &file_text, &old)),
        ..Default::default()
    };
    approved(
        &ask(request).await,
        wait,
        &format!("the skill {}", proposal.name),
    )?;

    // The person approved what was on the card: if the folder moved on, stop.
    let _publish = PUBLISH.lock().unwrap_or_else(|held| held.into_inner());
    if current(&file)? != old {
        return Err(Refusal::new(
            ReasonClass::Other,
            format!("The skill {}{CHANGED_WHILE_UP}", proposal.name),
        ));
    }
    #[cfg(test)]
    crate::test_hook::reach("skill.compared");
    place(&file, &file_text, old.is_some()).map_err(|e| {
        Refusal::new(
            ReasonClass::Other,
            format!("The skill could not be written: {e}"),
        )
    })?;
    Ok(json!({
        "status": "saved",
        "text": format!(
            "The person approved it: the skill {} was {} at {}.",
            proposal.name,
            if old.is_some() { "replaced" } else { "written" },
            file.display()
        ),
        "name": proposal.name,
        "path": file.display().to_string(),
        "replaced": old.is_some(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TestDir;

    fn ask(
        decision: &'static str,
    ) -> impl FnOnce(crate::permission::Request) -> std::future::Ready<Answer> {
        move |_| {
            std::future::ready(Answer {
                decision,
                // A Deny's reason is the host's own word for it.
                reason: if decision == "allow" {
                    String::new()
                } else {
                    crate::permission::DENIED.into()
                },
            })
        }
    }

    fn proposal(name: &str) -> SkillProposal {
        SkillProposal {
            name: name.into(),
            description: "Use when a weekly digest needs reading".into(),
            body: "1. Read it.\n2. Say what changed.".into(),
            replace: false,
            wait_seconds: None,
        }
    }

    fn home() -> TestDir {
        let dir = TestDir::new("skill-home");
        crate::profile::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_name_can_only_be_one_folder_under_the_skills_folder() {
        for good in ["a", "weekly-digest", "v2-review", "x1"] {
            assert!(validate_name(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "..",
            ".",
            "a/b",
            "a\\b",
            "a.b",
            "../x",
            "A",
            "a_b",
            "a--b",
            "-a",
            "a-",
            "a b",
            "é",
            &"a".repeat(MAX_NAME + 1),
        ] {
            assert!(validate_name(bad).is_err(), "{bad:?}");
        }
        assert!(validate_name(&"a".repeat(MAX_NAME)).is_ok());
    }

    #[test]
    fn the_host_builds_the_frontmatter_and_refuses_one_from_the_body() {
        let file = build_file(&proposal("weekly-digest")).unwrap();
        assert_eq!(
            file,
            "---\nname: weekly-digest\ndescription: Use when a weekly digest needs reading\n---\n\n1. Read it.\n2. Say what changed.\n"
        );
        let mut p = proposal("weekly-digest");
        p.body = "---\nname: other\n---\nx".into();
        assert!(build_file(&p).is_err());
        let mut p = proposal("weekly-digest");
        p.description = "Use when: a thing".into();
        assert!(build_file(&p)
            .unwrap()
            .contains("description: \"Use when: a thing\""));
        p.description = "two\nlines".into();
        assert!(build_file(&p).is_err());
    }

    #[test]
    fn the_body_cap_is_exact() {
        let mut p = proposal("big");
        p.body = "x".repeat(MAX_BODY);
        assert!(build_file(&p).is_ok());
        p.body = "x".repeat(MAX_BODY + 1);
        assert!(build_file(&p).is_err());
    }

    #[tokio::test]
    async fn nothing_is_written_until_the_person_allows() {
        let home = home();
        let file = skills_dir(&home).join("weekly-digest").join("SKILL.md");
        let err = propose(&home, "chat:lead", proposal("weekly-digest"), ask("deny"))
            .await
            .unwrap_err();
        assert!(err.message.contains("declined"), "{}", err.message);
        assert!(!file.exists());
        propose(&home, "chat:lead", proposal("weekly-digest"), ask("allow"))
            .await
            .unwrap();
        assert!(std::fs::read_to_string(&file)
            .unwrap()
            .starts_with("---\nname: weekly-digest\n"));
    }

    #[tokio::test]
    async fn the_card_shows_the_whole_file_and_the_old_one_beside_it_on_a_replace() {
        let home = home();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = seen.clone();
        let capture = move |r: crate::permission::Request| {
            log.lock()
                .unwrap()
                .push(r.tool_input.unwrap()["change"].as_str().unwrap().to_owned());
            std::future::ready(Answer {
                decision: "allow",
                reason: String::new(),
            })
        };
        propose(
            &home,
            "chat:lead",
            proposal("weekly-digest"),
            capture.clone(),
        )
        .await
        .unwrap();
        let mut again = proposal("weekly-digest");
        again.body = "New steps.".into();
        again.replace = true;
        propose(&home, "chat:lead", again, capture).await.unwrap();
        let cards = seen.lock().unwrap().clone();
        assert!(cards[0].contains("1. Read it.") && cards[0].starts_with("New skill"));
        assert!(cards[1].contains("Current file:") && cards[1].contains("1. Read it."));
        assert!(cards[1].contains("New file:") && cards[1].contains("New steps."));
    }

    #[tokio::test]
    async fn an_existing_skill_is_refused_without_replace_and_left_alone() {
        let home = home();
        propose(&home, "chat:lead", proposal("weekly-digest"), ask("allow"))
            .await
            .unwrap();
        let file = skills_dir(&home).join("weekly-digest").join("SKILL.md");
        let before = std::fs::read_to_string(&file).unwrap();
        let mut other = proposal("weekly-digest");
        other.body = "Different.".into();
        let err = propose(
            &home,
            "chat:lead",
            other,
            |_| -> std::future::Ready<Answer> { panic!("no card for a refused proposal") },
        )
        .await
        .unwrap_err();
        assert!(err.message.contains("already exists"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
    }

    #[tokio::test]
    async fn a_skill_changed_while_the_card_was_up_is_not_overwritten() {
        let home = home();
        propose(&home, "chat:lead", proposal("weekly-digest"), ask("allow"))
            .await
            .unwrap();
        let file = skills_dir(&home).join("weekly-digest").join("SKILL.md");
        let mut again = proposal("weekly-digest");
        again.body = "Mine.".into();
        again.replace = true;
        let edited = file.clone();
        let err = propose(&home, "chat:lead", again, move |_| {
            std::fs::write(&edited, "edited by hand").unwrap();
            std::future::ready(Answer {
                decision: "allow",
                reason: String::new(),
            })
        })
        .await
        .unwrap_err();
        assert!(err.message.contains("changed while the card was up"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "edited by hand");
    }

    #[tokio::test]
    async fn no_temporary_file_is_left_beside_the_skill() {
        let home = home();
        propose(&home, "chat:lead", proposal("weekly-digest"), ask("allow"))
            .await
            .unwrap();
        let names: Vec<_> = std::fs::read_dir(skills_dir(&home).join("weekly-digest"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["SKILL.md".to_owned()]);
    }
}
