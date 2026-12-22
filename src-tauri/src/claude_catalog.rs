//! The model list Claude Code keeps for the account it is signed in with:
//! `<config dir>/cache/model-catalog/<account>-cc.json`. A subscription login
//! has no model-list API, and this file is what Claude Code's own picker reads,
//! so a model it gains shows here without an app release.
//!
//! The format is Claude Code's own and is not documented. Everything here is
//! read-only and tolerant: a file that is not the shape below counts as no
//! file, and the caller keeps its bundled list.

use crate::agents::AgentModel;
use serde_json::Value;
use std::path::Path;

/// The only file version this reads.
const VERSION: u64 = 2;

/// The models of the most recently fetched list under `config_dir`, or `None`
/// when there is no list that names at least one. The `-cc.badges.json` and
/// `-ccd.json` files beside it are other things and are never opened.
pub(crate) fn models_in(config_dir: &Path) -> Option<Vec<AgentModel>> {
    std::fs::read_dir(config_dir.join("cache").join("model-catalog"))
        .ok()?
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().ends_with("-cc.json"))
        .filter_map(|entry| read_list(&entry.path()))
        .max_by_key(|(fetched_at, _)| *fetched_at)
        .map(|(_, models)| models)
}

/// One file's `fetchedAt` and the models a person may still choose.
fn read_list(path: &Path) -> Option<(u64, Vec<AgentModel>)> {
    let file: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    if file.get("version").and_then(Value::as_u64) != Some(VERSION) {
        return None;
    }
    let models: Vec<AgentModel> = file
        .pointer("/catalog/config/models")?
        .as_array()?
        .iter()
        .filter_map(model)
        .collect();
    if models.is_empty() {
        return None;
    }
    let fetched_at = file.get("fetchedAt").and_then(Value::as_f64).unwrap_or(0.0);
    Some((fetched_at as u64, models))
}

fn model(entry: &Value) -> Option<AgentModel> {
    let text = |key: &str| {
        entry
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    if entry.get("disabled").and_then(Value::as_bool) == Some(true)
        || text("section").as_deref() == Some("deprecated")
    {
        return None;
    }
    let id = text("id")?;
    let supported_efforts = entry
        .pointer("/thinking/effort_options")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|option| option.get("id")?.as_str().map(str::to_string))
        .collect();
    Some(AgentModel {
        display_name: text("name").unwrap_or_else(|| id.clone()),
        description: Some(text("description").unwrap_or_else(|| id.clone())),
        model: id,
        is_default: false,
        supported_efforts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TestDir;
    use serde_json::json;
    use std::collections::BTreeMap;

    /// A trimmed copy of a real `-cc.json`.
    const REAL: &str = include_str!("fixtures/claude-model-catalog-cc.json");

    fn put(config_dir: &Path, name: &str, text: &str) {
        let dir = config_dir.join("cache").join("model-catalog");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), text).unwrap();
    }

    fn list(version: u64, fetched_at: u64, id: &str) -> String {
        json!({
            "version": version,
            "fetchedAt": fetched_at,
            "catalog": { "config": { "models": [{ "id": id, "name": id }] } },
        })
        .to_string()
    }

    fn ids(config_dir: &Path) -> Option<Vec<String>> {
        models_in(config_dir).map(|models| models.into_iter().map(|m| m.model).collect())
    }

    #[test]
    fn the_real_list_gives_every_choosable_model_with_its_efforts() {
        let dir = TestDir::new("claude-catalog-real");
        put(&dir, "account-cc.json", REAL);
        let models = models_in(&dir).expect("a list");
        let row = |id: &str| models.iter().find(|m| m.model == id);
        let opus = row("claude-opus-5-6").expect("a new model needs no release");
        assert_eq!(opus.display_name, "Opus 5.6");
        assert_eq!(
            opus.supported_efforts,
            ["low", "medium", "high", "xhigh", "max"]
        );
        assert!(row("claude-sonnet-5-6").is_some());
        assert_eq!(
            row("claude-opus-4-6").unwrap().supported_efforts,
            ["low", "medium", "high", "max"]
        );
        assert!(row("claude-haiku-4-5-20251001")
            .unwrap()
            .supported_efforts
            .is_empty());
        // Disabled and deprecated: the account can no longer pick it.
        assert!(row("claude-sonnet-4-6").is_none());
    }

    #[test]
    fn a_disabled_or_a_deprecated_model_is_each_left_out() {
        let dir = TestDir::new("claude-catalog-left-out");
        let file = json!({
            "version": 2,
            "catalog": { "config": { "models": [
                { "id": "claude-off", "disabled": true },
                { "id": "claude-old", "section": "deprecated" },
                { "id": "claude-on", "disabled": false, "section": "overflow" },
            ] } },
        });
        put(&dir, "account-cc.json", &file.to_string());
        assert_eq!(ids(&dir).unwrap(), ["claude-on"]);
    }

    #[test]
    fn the_newest_cli_list_wins_and_its_neighbours_are_never_read() {
        let dir = TestDir::new("claude-catalog-newest");
        put(&dir, "a-cc.json", &list(2, 10, "claude-stale"));
        put(&dir, "b-cc.json", &list(2, 20, "claude-current"));
        put(&dir, "c-cc.badges.json", &list(2, 30, "claude-badge"));
        put(&dir, "d-ccd.json", &list(2, 40, "claude-desktop"));
        assert_eq!(ids(&dir).unwrap(), ["claude-current"]);
    }

    #[test]
    fn a_list_it_cannot_read_is_no_list() {
        let dir = TestDir::new("claude-catalog-bad");
        assert_eq!(ids(&dir), None, "no folder at all");
        put(&dir, "garbage-cc.json", "{ not json");
        put(&dir, "newer-cc.json", &list(3, 10, "claude-unknown-shape"));
        put(
            &dir,
            "empty-cc.json",
            r#"{"version":2,"catalog":{"config":{"models":[]}}}"#,
        );
        put(&dir, "shape-cc.json", r#"{"version":2,"catalog":[]}"#);
        assert_eq!(ids(&dir), None);
    }

    #[test]
    fn the_list_is_read_from_the_config_dir_the_launch_is_given() {
        let dir = TestDir::new("claude-catalog-config-dir");
        put(&dir, "account-cc.json", &list(2, 10, "claude-theirs"));
        let env = BTreeMap::from([(
            "CLAUDE_CONFIG_DIR".to_string(),
            dir.to_string_lossy().into_owned(),
        )]);
        let config = crate::chat_recover::claude_config_dir(Some(&env)).expect("a config dir");
        assert_eq!(ids(&config).unwrap(), ["claude-theirs"]);
    }
}
