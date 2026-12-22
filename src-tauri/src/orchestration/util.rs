use super::*;

pub(crate) fn model_id(agent: ChatAgent, model: Option<&str>) -> String {
    let provider = match agent {
        ChatAgent::Claude => "claude",
        ChatAgent::Codex => "codex",
        ChatAgent::Pi => "pi",
        ChatAgent::Antigravity => "antigravity",
    };
    let Some(model) = model.filter(|model| !model.trim().is_empty()) else {
        return format!("{provider}:default");
    };
    let known = match (agent, model) {
        (ChatAgent::Claude, "opus" | "sonnet" | "haiku" | "fable") => Some(model),
        (ChatAgent::Codex, "gpt-6-astra") => Some("astra"),
        (ChatAgent::Codex, "gpt-5.6-sol") => Some("sol"),
        (ChatAgent::Codex, "gpt-5.6-terra") => Some("terra"),
        (ChatAgent::Codex, "gpt-5.6-luna") => Some("luna"),
        (ChatAgent::Pi, "gpt-6-astra") => Some("astra"),
        (ChatAgent::Pi, "gpt-5.6-sol") => Some("sol"),
        (ChatAgent::Pi, "gpt-5.6-terra") => Some("terra"),
        (ChatAgent::Pi, "gpt-5.6-luna") => Some("luna"),
        _ => None,
    };
    known.map_or_else(
        || format!("{provider}:model:{}", percent_encode(model)),
        |name| format!("{provider}:{name}"),
    )
}

/// `model_id` read back: the agent and the exact model a saved chat row
/// names (`None`: the agent's own default). `None` for an id this host does
/// not know, which a caller must refuse rather than guess. The page's list is
/// `web/src/lib/agentProviders.ts`; a test holds the two together.
pub(crate) fn parse_model_id(id: &str) -> Option<(ChatAgent, Option<String>)> {
    let (provider, name) = id.split_once(':')?;
    let agent = match provider {
        "claude" => ChatAgent::Claude,
        "codex" => ChatAgent::Codex,
        "pi" => ChatAgent::Pi,
        "antigravity" => ChatAgent::Antigravity,
        _ => return None,
    };
    if name == "default" {
        return Some((agent, None));
    }
    if let Some(encoded) = name.strip_prefix("model:") {
        let query = format!("model={encoded}");
        let model = url::form_urlencoded::parse(query.as_bytes())
            .next()?
            .1
            .into_owned();
        return (!model.trim().is_empty()).then_some((agent, Some(model)));
    }
    let model = match (agent, name) {
        (ChatAgent::Claude, "opus" | "sonnet" | "haiku" | "fable") => name.to_owned(),
        (ChatAgent::Claude, pinned)
            if ["opus-", "sonnet-", "haiku-", "fable-"]
                .iter()
                .any(|family| pinned.starts_with(family)) =>
        {
            format!("claude-{pinned}")
        }
        (ChatAgent::Codex | ChatAgent::Pi, "astra") => "gpt-6-astra".into(),
        (ChatAgent::Codex | ChatAgent::Pi, "sol" | "terra" | "luna") => {
            format!("gpt-5.6-{name}")
        }
        (ChatAgent::Pi, preset) if preset.starts_with("anthropic-") => {
            format!("anthropic/claude-{}", &preset["anthropic-".len()..])
        }
        (ChatAgent::Antigravity, preset) if preset.starts_with("gemini-3-8-") => {
            preset.replacen("gemini-3-8-", "gemini-3.8-", 1)
        }
        (ChatAgent::Antigravity, preset) if preset.starts_with("gemini-3-1-") => {
            preset.replacen("gemini-3-1-", "gemini-3.1-", 1)
        }
        (
            ChatAgent::Antigravity,
            "claude-sonnet-4-6" | "claude-opus-4-6-thinking" | "gpt-oss-120b-medium",
        ) => name.to_owned(),
        _ => return None,
    };
    Some((agent, Some(model)))
}

#[cfg(test)]
mod model_id_tests {
    use super::*;

    /// Every model the page offers, read from its own source.
    #[test]
    fn every_model_the_page_offers_is_read_back_as_its_flag() {
        let source = include_str!("../../../web/src/lib/agentProviders.ts");
        let quoted = |line: &str, field: &str| -> Option<String> {
            let rest = line.split_once(&format!("{field}: \""))?.1;
            Some(rest.split_once('"')?.0.to_owned())
        };
        let mut seen = 0;
        for line in source.lines() {
            let (Some(id), Some(flag)) = (quoted(line, "id"), quoted(line, "flag")) else {
                continue;
            };
            seen += 1;
            let (_, model) = parse_model_id(&id).unwrap_or_else(|| panic!("{id} is not read"));
            let mut model = model.unwrap_or_default();
            // A bare Pi id is OpenAI Codex, as `safe_model` reads it.
            if id.starts_with("pi:") && !model.is_empty() && !model.contains('/') {
                model = format!("openai-codex/{model}");
            }
            assert_eq!(model, flag, "{id}");
        }
        assert!(seen > 30, "the page's model list was not found ({seen})");
    }

    #[test]
    fn an_exact_id_round_trips_and_an_unknown_one_is_refused() {
        let saved = model_id(ChatAgent::Pi, Some("anthropic/claude-next"));
        assert_eq!(
            parse_model_id(&saved),
            Some((ChatAgent::Pi, Some("anthropic/claude-next".into())))
        );
        assert_eq!(parse_model_id("claude:unheard-of"), None);
        assert_eq!(parse_model_id("someone:default"), None);
        assert_eq!(parse_model_id("claude"), None);
    }
}

pub(super) fn percent_encode(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

pub(crate) fn access_id(access: Access) -> &'static str {
    match access {
        Access::Read => "read",
        Access::Manual => "manual",
        Access::Edits => "edits",
        Access::Auto => "auto",
        Access::Full => "full",
    }
}

pub(super) fn clean_files(files: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    files
        .into_iter()
        .filter_map(|file| {
            let file = file.trim().to_string();
            (!file.is_empty() && file.len() <= 8_192 && seen.insert(file.clone())).then_some(file)
        })
        .take(500)
        .collect()
}

pub(super) fn required_text(label: &str, value: String, max: usize) -> Result<String, String> {
    let value = value.trim().to_string();
    if value.is_empty() {
        return Err(format!("The {label} is required."));
    }
    if value.len() > max {
        return Err(format!(
            "The {label} is too long: {} UTF-8 bytes; the limit is {max} UTF-8 bytes.",
            value.len()
        ));
    }
    Ok(value)
}

pub(super) fn validate_chat_key(key: &str) -> Result<(), String> {
    if key
        .strip_prefix("chat:")
        .is_some_and(|id| !id.is_empty() && id.len() <= 256)
    {
        Ok(())
    } else {
        Err("A valid OctiqFlow chat is required.".into())
    }
}

pub(super) fn compact_id() -> String {
    Uuid::new_v4().simple().to_string()
}

pub(super) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

pub(super) fn sibling_temp(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("orchestrations.json");
    path.with_file_name(format!(".{name}.{}.tmp", compact_id()))
}

pub(super) fn announce(run_id: &str, change: &str) {
    crate::bus::emit(
        "orchestration-changed",
        json!({ "runId": run_id, "change": change }),
    );
}
