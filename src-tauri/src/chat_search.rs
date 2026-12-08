//! Full-text search over active OctiqFlow conversations.
//!
//! The small chat index knows titles and the latest response; the actual words
//! live in one append-only JSONL transcript per chat. Search keeps a compact,
//! incremental cache beside those transcripts. Each chat has its own on-disk
//! segment, read and dropped in turn. No corpus, token index or lowercase copy
//! stays resident between queries. A changed transcript rebuilds only its segment.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::chat_index::ChatMeta;
use crate::workspaces::WorkspaceState;

// v2 shares the MCP semantic projection (origin/skill handling and User fallback).
const SEGMENT_VERSION: u32 = 2;
const SEGMENT_FOLDER: &str = "search-chats-v1";
const SEARCH_CHUNK_CHARS: usize = 1_200;
const SEARCH_CHUNK_OVERLAP: usize = 120;
const EXCERPT_CHARS: usize = 220;

/// A disposable derivative of one transcript. Background migration retires the
/// legacy search-index.json only after every segment has been read back.
/// Missing/corrupt/new-version segments rebuild from the canonical transcript;
/// an interrupted rebuild cannot replace either that transcript or the legacy
/// cache. A failed cache write only means the next query tries again.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct CachedChat {
    #[serde(default = "segment_version")]
    version: u32,
    stamp: String,
    #[serde(default)]
    documents: Vec<SearchDocument>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct SearchDocument {
    speaker: String,
    role: String,
    text: String,
}

// Only a bounded candidate filter stays resident. A negative answer skips the
// segment, while a positive answer always runs the original substring search.
const FILTER_WORDS: usize = 256;
const FILTER_LIMIT: usize = 4096;
const FILTER_FILE_LIMIT: u64 = 32 * 1024 * 1024;

fn segment_version() -> u32 {
    SEGMENT_VERSION
}

#[derive(Serialize, Deserialize)]
struct Filters {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    chats: HashMap<String, CandidateFilter>,
}

impl Default for Filters {
    fn default() -> Self {
        Self {
            version: SEGMENT_VERSION,
            chats: HashMap::new(),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct CandidateFilter {
    stamp: String,
    #[serde(with = "packed_bits")]
    bits: Vec<u64>,
}

/// A filter's bits as base64 of their little-endian bytes: 2,732 characters
/// instead of about 5,000 as a JSON array of numbers (the live file: 20.4 MB
/// of filters as arrays, 11.3 MB packed). The array form an older server
/// wrote is still read.
mod packed_bits {
    use base64::Engine;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bits: &[u64], out: S) -> Result<S::Ok, S::Error> {
        let bytes: Vec<u8> = bits.iter().flat_map(|word| word.to_le_bytes()).collect();
        out.serialize_str(&base64::engine::general_purpose::STANDARD.encode(bytes))
    }

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Stored {
        Packed(String),
        Words(Vec<u64>),
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<Vec<u64>, D::Error> {
        match Stored::deserialize(input)? {
            Stored::Words(words) => Ok(words),
            Stored::Packed(text) => {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(text.as_bytes())
                    .map_err(serde::de::Error::custom)?;
                if bytes.len() % 8 != 0 {
                    return Err(serde::de::Error::custom("filter bits are not whole words"));
                }
                Ok(bytes
                    .chunks_exact(8)
                    .map(|word| u64::from_le_bytes(word.try_into().expect("eight bytes")))
                    .collect())
            }
        }
    }
}

impl CandidateFilter {
    fn positions(chars: &[char]) -> [usize; 2] {
        let mut hash = chars.len() as u64;
        for ch in chars {
            hash = (hash ^ *ch as u64).wrapping_mul(1099511628211);
        }
        // Separate non-ASCII grams from the common ASCII startup vocabulary.
        let offset = usize::from(chars.iter().any(|ch| !ch.is_ascii())) * FILTER_WORDS * 32;
        let mask = FILTER_WORDS * 32 - 1;
        [
            offset + (hash as usize & mask),
            offset + ((hash >> 23) as usize & mask),
        ]
    }

    fn new(chat: &CachedChat) -> Self {
        let mut filter = Self {
            stamp: chat.stamp.clone(),
            bits: vec![0; FILTER_WORDS],
        };
        for document in &chat.documents {
            let chars: Vec<_> = document.text.to_lowercase().chars().collect();
            for size in [2, 3] {
                for gram in chars.windows(size) {
                    for bit in Self::positions(gram) {
                        filter.bits[bit / 64] |= 1 << (bit % 64);
                    }
                }
            }
        }
        filter
    }

    fn may_match(&self, words: &[String]) -> bool {
        if self.bits.len() != FILTER_WORDS {
            return true;
        }
        words.iter().all(|word| {
            let chars: Vec<_> = word.chars().collect();
            let size = chars.len().min(3);
            size < 2
                || chars.windows(size).all(|gram| {
                    Self::positions(gram)
                        .iter()
                        .all(|bit| self.bits[bit / 64] & (1 << (bit % 64)) != 0)
                })
        })
    }
}

struct SearchState {
    root: PathBuf,
    filters: Filters,
    legacy_checked: bool,
    /// Filters changed since the file was last written, and when that was.
    unsaved: usize,
    saved_at: std::time::Instant,
}

/// The filters file was written whole (19 MB live) by every search that
/// found one chat changed, which with agents at work is nearly every search.
/// It is a cache: what is in memory serves this process, and the file only
/// spares the next start a read of each segment. So it is written once this
/// many filters changed, or this long after the last write.
const SAVE_AFTER_FILTERS: usize = 64;
const SAVE_AFTER: std::time::Duration = std::time::Duration::from_secs(10 * 60);

impl SearchState {
    fn save_due(&self) -> bool {
        self.unsaved >= SAVE_AFTER_FILTERS
            || (self.unsaved > 0 && self.saved_at.elapsed() >= SAVE_AFTER)
    }
}

#[cfg(test)]
thread_local! {
    /// Writes of a filters file on this thread.
    static FILTER_SAVES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
static SEARCH_STATE: Mutex<Option<SearchState>> = Mutex::new(None);

fn load_filters(root: &Path) -> Result<Filters, String> {
    let path = root.join("search-filters-v1.json");
    // Bound the serialized input as well as the resident map.
    let oversized = fs::metadata(&path).is_ok_and(|m| m.len() > FILTER_FILE_LIMIT);
    crate::profile::available()?;
    if oversized {
        return Ok(Filters::default());
    }
    let raw = match crate::profile::read(&path, |e| e.to_string()) {
        Ok(raw) => raw,
        Err(_) => {
            crate::profile::available()?;
            None
        }
    };
    Ok(raw
        .filter(|bytes| bytes.len() as u64 <= FILTER_FILE_LIMIT)
        .and_then(|bytes| serde_json::from_slice::<Filters>(&bytes).ok())
        .filter(|f| {
            f.version == SEGMENT_VERSION
                && f.chats.len() <= FILTER_LIMIT
                && f.chats.keys().all(|id| id.len() <= 512)
                && f.chats
                    .values()
                    .all(|f| f.bits.len() == FILTER_WORDS && f.stamp.len() <= 128)
        })
        .unwrap_or_default())
}

fn remember_filter(filters: &mut Filters, id: &str, chat: &CachedChat) -> bool {
    if id.len() <= 512
        && chat.stamp.len() <= 128
        && (filters.chats.len() < FILTER_LIMIT || filters.chats.contains_key(id))
    {
        filters
            .chats
            .insert(id.to_owned(), CandidateFilter::new(chat));
        true
    } else {
        false
    }
}

/// Preserve the valid legacy cache's exact text/speaker/role before switching
/// storage. Unknown token fields are skipped, not allocated. Queries leave the
/// old file alone; only the background pass may retire it after verification.
fn migrate_legacy(root: &Path, filters: &mut Filters) -> Result<bool, String> {
    import_legacy(root, filters, false)
}

/// Run on a startup thread, serialized with queries so imported filters cannot
/// replace a query's newer filters. No transcript or authoritative store changes.
pub(crate) fn retire_legacy_index() {
    let result = (|| {
        let root = crate::profile::available()?.join("chats");
        let mut guard = SEARCH_STATE.lock().map_err(|e| e.to_string())?;
        let mut filters = load_filters(&root)?;
        import_legacy(&root, &mut filters, true)?;
        *guard = Some(SearchState {
            root,
            filters,
            legacy_checked: true,
            unsaved: 0,
            saved_at: std::time::Instant::now(),
        });
        Ok::<_, String>(())
    })();
    if let Err(error) = result {
        eprintln!("[search] legacy index left for a later migration: {error}");
    }
}

fn import_legacy(root: &Path, filters: &mut Filters, retire: bool) -> Result<bool, String> {
    let marker = root.join(SEGMENT_FOLDER).join("legacy-v2-imported");
    // An earlier binary's marker proves publication, not readback verification.
    // The background pass therefore reimports even when that marker exists.
    if !retire && crate::profile::read(&marker, |e| e.to_string())?.is_some() {
        return Ok(false);
    }
    let legacy_path = root.join("search-index.json");
    if retire {
        let pinned = crate::profile::available()?;
        if root != pinned.join("chats") {
            return Err("Search migration is outside the pinned chats folder".into());
        }
        for path in [
            root.to_path_buf(),
            root.join(SEGMENT_FOLDER),
            legacy_path.clone(),
        ] {
            match fs::symlink_metadata(&path) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err(format!(
                        "Search migration will not follow {}",
                        path.display()
                    ));
                }
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(error.to_string());
                }
                _ => {}
            }
        }
    }
    #[derive(Deserialize)]
    struct Legacy {
        version: u32,
        #[serde(default)]
        chats: HashMap<String, CachedChat>,
    }
    let Some(raw) = crate::profile::read(&legacy_path, |e| e.to_string())? else {
        return Ok(false);
    };
    let Ok(legacy) = serde_json::from_slice::<Legacy>(&raw) else {
        return Ok(false);
    };
    let legacy_hash = Sha256::digest(&raw);
    drop(raw);
    if legacy.version != 2 {
        return Ok(false);
    }
    for (id, mut chat) in legacy.chats {
        chat.version = SEGMENT_VERSION;
        for document in &mut chat.documents {
            document.text = one_line(&document.text);
        }
        let target = segment_path(root, &id);
        save_segment(&target, &chat)?;
        if retire {
            verify_segment(&target, &chat)?;
        }
        remember_filter(filters, &id, &chat);
    }
    if retire {
        // Include records absent or stale in the legacy cache, including Trash.
        // A failed/growing source or failed cache write withholds retirement.
        for entry in fs::read_dir(root).map_err(|e| e.to_string())? {
            crate::profile::available()?;
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name();
            let Some(id) = name
                .to_str()
                .and_then(|s| s.strip_prefix("chat_"))
                .and_then(|s| s.strip_suffix(".jsonl"))
            else {
                continue;
            };
            let path = entry.path();
            let chat = cached_chat(root, id, &path)?;
            verify_segment(&segment_path(root, id), &chat)?;
            if transcript_stamp(&path).as_ref() != Some(&chat.stamp) {
                return Err("A chat record changed during search migration".into());
            }
            remember_filter(filters, id, &chat);
        }
    }
    save_json(&root.join("search-filters-v1.json"), filters)?;
    // Publish the marker through the same sibling-rename door: an old marker
    // symlink must never turn background retirement into an outside write.
    save_json(&marker, &2)?;
    if retire {
        // MCP search can still publish a legacy cache. Never remove a different
        // file from the one imported; a later startup can retry it.
        let current = crate::profile::read(&legacy_path, |e| e.to_string())?
            .ok_or("Legacy index disappeared during migration")?;
        if Sha256::digest(&current) != legacy_hash {
            return Err("Legacy index changed during migration".into());
        }
        drop(current);
        crate::profile::available()?;
        fs::remove_file(&legacy_path).map_err(|e| crate::profile::write_error(&legacy_path, e))?;
    }
    Ok(true)
}

fn verify_segment(target: &Path, expected: &CachedChat) -> Result<(), String> {
    let raw =
        crate::profile::read(target, |e| e.to_string())?.ok_or("Search segment was not saved")?;
    let actual: CachedChat = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
    if &actual != expected {
        return Err("Search segment readback differs from its source".into());
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSearchHit {
    pub id: String,
    pub excerpt: String,
    pub speaker: String,
    pub role: String,
}

#[derive(Debug)]
struct BestMatch {
    score: usize,
    excerpt: String,
    speaker: String,
    role: String,
}

/// Search every active chat, newest as the tie-breaker. Deleted chats are
/// deliberately absent: they belong to Trash, not ordinary navigation.
pub fn search(
    workspaces: &WorkspaceState,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<ChatSearchHit>, String> {
    crate::profile::available()?;
    let chats = crate::chat_index::list();
    search_chats(
        workspaces,
        query,
        limit.unwrap_or(50).clamp(1, 50),
        chats,
        EXCERPT_CHARS,
        false,
    )
}

/// The MCP supplies its authorized project/current-chat selection BEFORE
/// ranking. A global top-N followed by filtering would lose valid matches.
pub(crate) fn search_chats(
    workspaces: &WorkspaceState,
    query: String,
    limit: usize,
    chats: Vec<ChatMeta>,
    excerpt_chars: usize,
    lexical: bool,
) -> Result<Vec<ChatSearchHit>, String> {
    crate::profile::available()?;
    let query = one_line(&query);
    if query.chars().count() < 2 {
        return Err("Type at least two characters to search chats.".into());
    }
    let query_lower = query.to_lowercase();
    let mut words = search_words(&query_lower);
    if lexical {
        let mut seen = HashSet::new();
        words.retain(|word| seen.insert(word.clone()));
    }
    let tokens = lexical.then(|| lexical_tokens(&query_lower));
    if words.is_empty() {
        return Err("Search needs letters or numbers.".into());
    }

    let workspace_names: HashMap<String, String> =
        crate::workspaces::list_workspaces_impl(workspaces)?
            .into_iter()
            .map(|workspace| (workspace.id, workspace.name))
            .collect();
    let root = crate::transcript::chats_folder()?;
    let mut guard = SEARCH_STATE.lock().map_err(|e| e.to_string())?;
    if guard.as_ref().is_none_or(|state| state.root != root) {
        *guard = Some(SearchState {
            root: root.clone(),
            filters: load_filters(&root)?,
            legacy_checked: false,
            unsaved: 0,
            saved_at: std::time::Instant::now(),
        });
    }
    let state = guard.as_mut().expect("search state");
    // Cache failures do not refuse a source read, but a missing/replaced
    // profile always does. A migration is retried until its marker is saved.
    if !state.legacy_checked {
        match migrate_legacy(&root, &mut state.filters) {
            Ok(_) => state.legacy_checked = true,
            Err(_) => {
                crate::profile::available()?;
            }
        }
    }
    let all_chats = crate::chat_index::list_checked()?;
    let active: HashSet<_> = all_chats.iter().map(|meta| meta.id.as_str()).collect();
    let before = state.filters.chats.len();
    state
        .filters
        .chats
        .retain(|id, _| active.contains(id.as_str()));
    let mut changed = before - state.filters.chats.len();

    let mut matches = Vec::new();
    // Metadata is cheap and can outrank every document. Establish that floor
    // before loading segments; then a chat whose best possible document cannot
    // enter the result page needs no archive read at all.
    for (order, meta) in chats.iter().enumerate() {
        let project = workspace_names
            .get(&meta.project_id)
            .map(String::as_str)
            .unwrap_or("Unknown project");
        if let Some(best) = best_match(
            meta,
            project,
            &[],
            &query_lower,
            &words,
            excerpt_chars,
            tokens.as_deref(),
        ) {
            keep_hit(&mut matches, meta, order, best, limit);
        }
    }
    let document_max = 20 + words.len() * 4 + 80;
    for (order, meta) in chats.iter().enumerate() {
        if matches
            .iter()
            .any(|hit| hit.2 == order && hit.0 > document_max)
        {
            continue;
        }
        if matches.len() == limit
            && matches.last().is_some_and(|last| {
                last.0 > document_max
                    || (last.0 == document_max
                        && (last.1 > meta.updated_at
                            || (last.1 == meta.updated_at && last.2 < order)))
            })
        {
            continue;
        }
        let project = workspace_names
            .get(&meta.project_id)
            .map(String::as_str)
            .unwrap_or("Unknown project");
        let documents = match crate::transcript::path_for(&format!("chat:{}", meta.id)) {
            Some(path) => {
                let stamp = transcript_stamp(&path);
                let filter = state
                    .filters
                    .chats
                    .get(&meta.id)
                    .filter(|filter| stamp.as_deref() == Some(filter.stamp.as_str()));
                if filter.is_some_and(|filter| !filter.may_match(&words)) {
                    Vec::new()
                } else {
                    let chat = cached_chat(&root, &meta.id, &path)?;
                    if stamp.as_deref() == Some(chat.stamp.as_str()) && filter.is_none() {
                        changed +=
                            usize::from(remember_filter(&mut state.filters, &meta.id, &chat));
                    }
                    chat.documents
                }
            }
            None => Vec::new(),
        };
        if let Some(best) = best_match(
            meta,
            project,
            &documents,
            &query_lower,
            &words,
            excerpt_chars,
            tokens.as_deref(),
        ) {
            keep_hit(&mut matches, meta, order, best, limit);
        }
    }
    state.unsaved += changed;
    if state.save_due() {
        #[cfg(test)]
        FILTER_SAVES.with(|saves| saves.set(saves.get() + 1));
        // A failed write keeps the count, so the next search tries again.
        if save_json(&root.join("search-filters-v1.json"), &state.filters).is_ok() {
            state.unsaved = 0;
            state.saved_at = std::time::Instant::now();
        }
    }
    crate::profile::available()?;
    Ok(matches.into_iter().map(|(_, _, _, hit)| hit).collect())
}

type RankedHit = (usize, i64, usize, ChatSearchHit);

fn keep_hit(
    matches: &mut Vec<RankedHit>,
    meta: &ChatMeta,
    order: usize,
    best: BestMatch,
    limit: usize,
) {
    matches.retain(|entry| entry.2 != order);
    matches.push((
        best.score,
        meta.updated_at,
        order,
        ChatSearchHit {
            id: meta.id.clone(),
            excerpt: best.excerpt,
            speaker: best.speaker,
            role: best.role,
        },
    ));
    matches.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
    matches.truncate(limit);
}

fn best_match(
    meta: &ChatMeta,
    project: &str,
    documents: &[SearchDocument],
    query: &str,
    words: &[String],
    excerpt_chars: usize,
    tokens: Option<&[String]>,
) -> Option<BestMatch> {
    let mut best = None;
    for document in documents {
        // Segment text is already whitespace-normalized by entry_chunks.
        let lower = document.text.to_lowercase();
        let score = search_score(&lower, query, words, 1);
        if score > 0
            && tokens.is_some_and(|tokens| {
                let found = lexical_tokens(&lower);
                !tokens.iter().all(|token| found.contains(token))
            })
        {
            continue;
        }
        if score == 0
            || best
                .as_ref()
                .is_some_and(|found: &BestMatch| found.score >= score)
        {
            continue;
        }
        best = Some(BestMatch {
            score,
            excerpt: search_excerpt(&document.text, words, excerpt_chars),
            speaker: document.speaker.clone(),
            role: document.role.clone(),
        });
        // No later document can beat an exact phrase. Metadata below can
        // still win by weight; equal document scores keep the first excerpt.
        if score == 20 + words.len() * 4 + 80 {
            break;
        }
    }

    let metadata = [
        (meta.title.as_str(), 4, "Title", "metadata"),
        (
            meta.latest_response.as_deref().unwrap_or_default(),
            2,
            "Latest response",
            "assistant",
        ),
        (project, 1, "Project", "metadata"),
    ];
    for (value, weight, speaker, role) in metadata {
        let normalized = one_line(value);
        let lower = normalized.to_lowercase();
        let score = search_score(&lower, query, words, weight);
        if score == 0 || best.as_ref().is_some_and(|found| found.score >= score) {
            continue;
        }
        best = Some(BestMatch {
            score,
            excerpt: search_excerpt(&normalized, words, excerpt_chars),
            speaker: speaker.into(),
            role: role.into(),
        });
    }
    best
}

fn segment_path(root: &Path, id: &str) -> PathBuf {
    // IDs are untrusted strings, never paths; hashing also bounds filename size.
    root.join(SEGMENT_FOLDER)
        .join(format!("{:x}.json", Sha256::digest(id.as_bytes())))
}

#[cfg(test)]
fn documents_for_chat(
    root: &Path,
    id: &str,
    transcript: &Path,
) -> Result<Vec<SearchDocument>, String> {
    cached_chat(root, id, transcript).map(|chat| chat.documents)
}

fn cached_chat(root: &Path, id: &str, transcript: &Path) -> Result<CachedChat, String> {
    let target = segment_path(root, id);
    let raw = match crate::profile::read(&target, |error| error.to_string()) {
        Ok(raw) => raw,
        Err(_) => {
            crate::profile::available()?;
            None
        }
    };
    let mut cached = raw
        .and_then(|bytes| serde_json::from_slice::<CachedChat>(&bytes).ok())
        .filter(|cached| cached.version == SEGMENT_VERSION);
    let Some(stamp) = transcript_stamp(transcript) else {
        return Ok(CachedChat {
            version: SEGMENT_VERSION,
            stamp: String::new(),
            documents: Vec::new(),
        });
    };
    if cached.as_ref().is_some_and(|cached| cached.stamp == stamp) {
        return Ok(cached.take().expect("matching segment"));
    }
    let documents = match index_transcript(transcript) {
        Ok(documents) => documents,
        // A temporary transcript read failure keeps the last good derivative.
        Err(_) => {
            return Ok(cached.unwrap_or(CachedChat {
                version: SEGMENT_VERSION,
                stamp: String::new(),
                documents: Vec::new(),
            }))
        }
    };
    let rebuilt = CachedChat {
        version: SEGMENT_VERSION,
        stamp,
        documents,
    };
    // A growing or cleared record is searched as read, but never certified with
    // the pre-read stamp. The next query rebuilds it from the new record.
    if transcript_stamp(transcript).as_ref() == Some(&rebuilt.stamp) {
        let _ = save_segment(&target, &rebuilt);
    }
    Ok(rebuilt)
}

fn save_segment(target: &Path, cached: &CachedChat) -> Result<(), String> {
    save_json(target, cached)
}

fn save_json(target: &Path, cached: &impl Serialize) -> Result<(), String> {
    let root = target.parent().ok_or("Search segment needs a folder")?;
    crate::profile::make_dir(root)?;
    let temp = root.join(format!(".{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let file = File::create(&temp).map_err(|e| e.to_string())?;
        let mut writer = BufWriter::new(file);
        serde_json::to_writer(&mut writer, cached).map_err(|e| e.to_string())?;
        writer.flush().map_err(|e| e.to_string())?;
        drop(writer);
        crate::profile::available()?;
        fs::rename(&temp, target).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn transcript_stamp(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return None;
    }
    let modified = meta
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis();
    Some(format!("{}:{modified}", meta.len()))
}

fn index_transcript(path: &Path) -> Result<Vec<SearchDocument>, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut documents = Vec::new();
    // A line that cannot be decoded is passed over, never the end of the
    // read (`transcript::for_each_line`).
    crate::transcript::try_each_line(file, |_, line| {
        let Ok(event) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        for entry in conversation_entries(&event) {
            for text in entry_chunks(&entry.text) {
                if !text.chars().any(char::is_alphanumeric) {
                    continue;
                }
                let document = SearchDocument {
                    speaker: entry.speaker.clone(),
                    role: entry.role.clone(),
                    text,
                };
                documents.push(document);
            }
        }
    })
    .map_err(|e| e.to_string())?;
    Ok(documents)
}

fn conversation_entries(event: &Value) -> Vec<crate::conversation_tools::Entry> {
    crate::conversation_tools::entries(event, false)
}

fn entry_chunks(value: &str) -> Vec<String> {
    let text = one_line(value);
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return Vec::new();
    }
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let end = (start + SEARCH_CHUNK_CHARS).min(chars.len());
        chunks.push(chars[start..end].iter().collect());
        if end == chars.len() {
            break;
        }
        start += SEARCH_CHUNK_CHARS - SEARCH_CHUNK_OVERLAP;
    }
    chunks
}

fn search_words(value: &str) -> Vec<String> {
    alphanumeric_runs(value)
}

fn alphanumeric_runs(value: &str) -> Vec<String> {
    let mut runs = Vec::new();
    let mut current = String::new();
    for ch in value.to_lowercase().chars() {
        if ch.is_alphanumeric() {
            current.push(ch);
        } else if !current.is_empty() {
            runs.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        runs.push(current);
    }
    runs
}

// Legacy MCP postings used whole ASCII words and overlapping non-ASCII
// bigrams. Recompute only for a scored document instead of retaining postings.
fn lexical_tokens(value: &str) -> Vec<String> {
    let mut out = Vec::new();
    for run in alphanumeric_runs(value) {
        if run
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        {
            out.push(run);
        } else {
            let chars: Vec<_> = run.chars().collect();
            if chars.len() == 1 {
                out.push(run);
            } else {
                out.extend(chars.windows(2).map(|w| w.iter().collect()));
            }
        }
    }
    out
}

fn search_score(value: &str, query: &str, words: &[String], weight: usize) -> usize {
    if value.is_empty() || !words.iter().all(|word| value.contains(word)) {
        return 0;
    }
    weight * (20 + words.len() * 4 + usize::from(value.contains(query)) * 80)
}

fn search_excerpt(value: &str, words: &[String], max: usize) -> String {
    let text = one_line(value);
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max {
        return text;
    }
    let lower = text.to_lowercase();
    let hit = words
        .iter()
        .filter_map(|word| lower.find(word))
        .map(|byte| lower[..byte].chars().count())
        .min()
        .unwrap_or(0);
    let start = hit.saturating_sub(max / 3).min(chars.len() - max);
    let body: String = chars[start..start + max].iter().collect();
    format!(
        "{}{}{}",
        if start > 0 { "…" } else { "" },
        body.trim(),
        if start + max < chars.len() { "…" } else { "" }
    )
}

fn one_line(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn record(path: &Path, text: &str) {
        fs::write(
            path,
            format!("{}\n", json!({"type":"user","message":{"content":text}})),
        )
        .unwrap();
    }

    #[test]
    fn bounded_result_pruning_and_filters_equal_an_unpruned_corpus_scan() {
        let home = crate::profile::tests::Home::with_a_configured_base();
        let _process = crate::profile::started_in(&home.dir);
        let root = crate::profile::profile_dir().join("chats");
        crate::profile::make_dir(&root).unwrap();
        for n in 0..64 {
            let id = format!("pruning-{n}");
            let title = ["memory", "内存", "profile", "other"][n % 4];
            let latest = if n % 3 == 0 {
                "memory profile"
            } else {
                "other words"
            };
            let meta: ChatMeta = serde_json::from_value(json!({
                "id":id,"projectId":"p","title":title,
                "latestResponse":latest,
                "createdAt":n,"updatedAt":n % 7
            }))
            .unwrap();
            crate::chat_index::upsert(meta).unwrap();
            let path = crate::transcript::path_for(&format!("chat:{id}")).unwrap();
            record(
                &path,
                [
                    "memory profile 内存",
                    "memory x y",
                    "other words",
                    "人物内存",
                    "profile details",
                ][n % 5],
            );
        }
        let workspaces = crate::workspaces::WorkspaceState::with_projects(Vec::new());
        for query in [
            "memory",
            "profile",
            "内存",
            "x y",
            "other",
            "absent-zz",
            "me",
        ] {
            for limit in [1, 3, 50] {
                let words = search_words(query);
                let mut full = Vec::new();
                for meta in crate::chat_index::list() {
                    let path = crate::transcript::path_for(&format!("chat:{}", meta.id)).unwrap();
                    let documents = index_transcript(&path).unwrap();
                    if let Some(best) = best_match(
                        &meta,
                        "Unknown project",
                        &documents,
                        query,
                        &words,
                        EXCERPT_CHARS,
                        None,
                    ) {
                        full.push((
                            best.score,
                            meta.updated_at,
                            ChatSearchHit {
                                id: meta.id,
                                excerpt: best.excerpt,
                                speaker: best.speaker,
                                role: best.role,
                            },
                        ));
                    }
                }
                full.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
                let expected: Vec<_> = full
                    .into_iter()
                    .take(limit)
                    .map(|(_, _, hit)| hit)
                    .collect();
                let actual = search(&workspaces, query.into(), Some(limit)).unwrap();
                assert_eq!(
                    serde_json::to_value(actual).unwrap(),
                    serde_json::to_value(expected).unwrap(),
                    "query={query}, limit={limit}"
                );
            }
        }
    }

    /// Every search that met a changed chat rewrote the whole filters file
    /// (19 MB live). A few changed filters now stay in memory, and the file
    /// is written once enough have changed; its bits are packed, and the
    /// array form an older server wrote still reads the same.
    #[test]
    fn a_search_that_changes_a_few_filters_does_not_rewrite_the_file() {
        let home = crate::profile::tests::Home::with_a_configured_base();
        let _process = crate::profile::started_in(&home.dir);
        let root = crate::profile::profile_dir().join("chats");
        crate::profile::make_dir(&root).unwrap();
        let add = |id: &str| {
            let meta: ChatMeta = serde_json::from_value(json!({
                "id":id,"projectId":"p","title":"t","createdAt":1,"updatedAt":1
            }))
            .unwrap();
            crate::chat_index::upsert(meta).unwrap();
            let path = crate::transcript::path_for(&format!("chat:{id}")).unwrap();
            record(&path, "memory profile");
        };
        add("few-0");
        add("few-1");
        let workspaces = crate::workspaces::WorkspaceState::with_projects(Vec::new());
        let saves = FILTER_SAVES.with(|s| s.get());
        assert_eq!(search(&workspaces, "memory".into(), None).unwrap().len(), 2);
        assert_eq!(FILTER_SAVES.with(|s| s.get()), saves, "two new filters");
        assert!(!root.join("search-filters-v1.json").exists());

        for n in 0..SAVE_AFTER_FILTERS {
            add(&format!("many-{n}"));
        }
        // A word no chat holds: every chat is looked at, none pruned.
        assert!(search(&workspaces, "absent-zz".into(), None)
            .unwrap()
            .is_empty());
        assert_eq!(FILTER_SAVES.with(|s| s.get()), saves + 1);
        let raw = fs::read(root.join("search-filters-v1.json")).unwrap();
        let packed: Value = serde_json::from_slice(&raw).unwrap();
        assert!(packed["chats"]["few-0"]["bits"].is_string());
        let kept = load_filters(&root).unwrap();
        assert_eq!(kept.chats.len(), SAVE_AFTER_FILTERS + 2);

        // The same filter as an array of words reads back the same bits.
        let mut old = packed.clone();
        let bits = &kept.chats["few-0"].bits;
        old["chats"]["few-0"]["bits"] = json!(bits);
        fs::write(
            root.join("search-filters-v1.json"),
            serde_json::to_vec(&old).unwrap(),
        )
        .unwrap();
        assert_eq!(&load_filters(&root).unwrap().chats["few-0"].bits, bits);
    }

    #[test]
    fn candidate_filters_never_drop_ascii_or_unicode_substring_matches() {
        let text = "Mixed Memory PROFILE 内存和人物 𠮷野家 Straße İSTANBUL Key";
        let chat = CachedChat {
            version: SEGMENT_VERSION,
            stamp: "s".into(),
            documents: vec![SearchDocument {
                speaker: "You".into(),
                role: "user".into(),
                text: text.into(),
            }],
        };
        let filter = CandidateFilter::new(&chat);
        let lower = text.to_lowercase();
        let chars: Vec<_> = lower.chars().collect();
        for size in 1..=8 {
            for substring in chars.windows(size) {
                let query: String = substring.iter().collect();
                let words = search_words(&query);
                assert!(filter.may_match(&words), "false negative for {query:?}");
            }
        }
        let empty = CandidateFilter {
            stamp: "s".into(),
            bits: vec![0; FILTER_WORDS],
        };
        assert!(!empty.may_match(&["missing".into()]));
        assert!(empty.may_match(&["x".into()]));
        assert!(CandidateFilter {
            stamp: "s".into(),
            bits: Vec::new()
        }
        .may_match(&["memory".into()]));
    }

    #[test]
    fn importing_legacy_cache_preserves_speakers_and_leaves_the_original_bytes() {
        let root = crate::test_dir::TestDir::new("search-legacy-import");
        let transcript = root.join("record.jsonl");
        record(&transcript, "memory 内存");
        let legacy = root.join("search-index.json");
        let raw = serde_json::to_vec(&json!({"version":2,"chats":{"record":{
            "stamp":transcript_stamp(&transcript).unwrap(),"documents":[{
                "speaker":"User","role":"user","text":"memory   内存","tokens":["memory","内存"]
            }]
        }}}))
        .unwrap();
        fs::write(&legacy, &raw).unwrap();
        let mut filters = Filters::default();
        assert!(migrate_legacy(&root, &mut filters).unwrap());
        let documents = documents_for_chat(&root, "record", &transcript).unwrap();
        assert_eq!(documents[0].speaker, "User");
        assert_eq!(documents[0].text, "memory 内存");
        assert_eq!(fs::read(&legacy).unwrap(), raw);
        assert!(filters.chats["record"].may_match(&["内存".into()]));
        assert!(!migrate_legacy(&root, &mut filters).unwrap());
        // A corrupt filter index is only a cache miss, never negative evidence.
        fs::write(root.join("search-filters-v1.json"), b"{partial").unwrap();
        assert!(load_filters(&root).unwrap().chats.is_empty());
    }

    fn legacy_fixture(root: &Path) -> Vec<u8> {
        let transcript = root.join("chat_record.jsonl");
        record(&transcript, "memory 内存");
        let raw = serde_json::to_vec(&json!({"version":2,"chats":{"record":{
            "stamp":transcript_stamp(&transcript).unwrap(),"documents":[{
                "speaker":"User","role":"user","text":"memory 内存"
            }]
        }}}))
        .unwrap();
        fs::write(root.join("search-index.json"), &raw).unwrap();
        raw
    }

    #[test]
    fn retirement_verifies_all_chats_and_removes_only_the_rebuildable_legacy_index() {
        let home = crate::test_dir::TestDir::new("search-retirement");
        let _process = crate::profile::started_in(&home);
        let root = crate::transcript::chats_folder().unwrap();
        let legacy = legacy_fixture(&root);
        let transcript = root.join("chat_record.jsonl");
        let original = fs::read(&transcript).unwrap();
        let extra = root.join("chat_not-in-legacy.jsonl");
        record(&extra, "another searchable chat");
        let mut filters = Filters::default();
        // The previous delivery's marker alone must not authorize retirement.
        migrate_legacy(&root, &mut filters).unwrap();
        fs::write(segment_path(&root, "record"), b"{partial").unwrap();
        assert!(import_legacy(&root, &mut filters, true).unwrap());
        assert!(!root.join("search-index.json").exists());
        assert_eq!(fs::read(&transcript).unwrap(), original);
        let imported = documents_for_chat(&root, "record", &transcript).unwrap();
        assert_eq!(imported[0].speaker, "User");
        assert_eq!(imported[0].text, "memory 内存");
        assert_eq!(
            documents_for_chat(&root, "not-in-legacy", &extra).unwrap()[0].text,
            "another searchable chat"
        );
        assert!(load_filters(&root)
            .unwrap()
            .chats
            .contains_key("not-in-legacy"));
        assert!(!import_legacy(&root, &mut filters, true).unwrap());
        // Removing every derivative still leaves source search recoverable.
        fs::remove_file(segment_path(&root, "record")).unwrap();
        assert_eq!(
            documents_for_chat(&root, "record", &transcript).unwrap()[0].text,
            "memory 内存"
        );
        assert!(!legacy.is_empty());
    }

    #[test]
    fn incomplete_retirement_or_failed_readback_keeps_the_legacy_bytes() {
        let home = crate::test_dir::TestDir::new("search-retirement-failure");
        let _process = crate::profile::started_in(&home);
        let root = crate::transcript::chats_folder().unwrap();
        let raw = legacy_fixture(&root);
        let mut filters = Filters::default();
        migrate_legacy(&root, &mut filters).unwrap();
        let target = segment_path(&root, "record");
        let expected: CachedChat = serde_json::from_slice(&fs::read(&target).unwrap()).unwrap();
        fs::write(&target, b"{}").unwrap();
        assert!(verify_segment(&target, &expected).is_err());
        // An unpublishable chat absent from the legacy index prevents unlink,
        // even though all legacy entries and the old marker are present.
        record(
            &root.join("chat_blocked.jsonl"),
            "cannot publish this segment",
        );
        crate::profile::make_dir(&segment_path(&root, "blocked")).unwrap();
        assert!(import_legacy(&root, &mut filters, true).is_err());
        assert_eq!(fs::read(root.join("search-index.json")).unwrap(), raw);
        assert!(root
            .join(SEGMENT_FOLDER)
            .join("legacy-v2-imported")
            .exists());
    }

    #[test]
    fn retirement_never_cleans_a_missing_or_replaced_profile() {
        let home = crate::profile::tests::Home::with_a_configured_base();
        let _process = crate::profile::started_in(&home.dir);
        let root = crate::transcript::chats_folder().unwrap();
        legacy_fixture(&root);
        let mut filters = Filters::default();
        migrate_legacy(&root, &mut filters).unwrap();
        let original = crate::profile::tests::everything_in(&home.profile());
        home.move_away();
        assert!(import_legacy(&root, &mut filters, true)
            .unwrap_err()
            .contains("not available right now"));
        assert!(!home.profile().exists());
        assert_eq!(crate::profile::tests::everything_in(&home.kept()), original);
        home.move_back();
        home.replace();
        // A replacement with plausible migration files still has no authority.
        fs::write(root.join("search-index.json"), b"replacement cache").unwrap();
        let replacement = crate::profile::tests::everything_in(&home.profile());
        assert!(import_legacy(&root, &mut filters, true)
            .unwrap_err()
            .contains("not the folder"));
        assert_eq!(
            crate::profile::tests::everything_in(&home.profile()),
            replacement
        );
        assert_eq!(crate::profile::tests::everything_in(&home.kept()), original);
        home.move_back();
    }

    #[cfg(unix)]
    #[test]
    fn retirement_never_follows_a_redirected_old_completion_marker() {
        let home = crate::test_dir::TestDir::new("search-marker-redirect");
        let _process = crate::profile::started_in(&home);
        let root = crate::transcript::chats_folder().unwrap();
        legacy_fixture(&root);
        let outside = home.join("keep-marker-target");
        fs::write(&outside, b"untouched").unwrap();
        let folder = root.join(SEGMENT_FOLDER);
        crate::profile::make_dir(&folder).unwrap();
        let marker = folder.join("legacy-v2-imported");
        std::os::unix::fs::symlink(&outside, &marker).unwrap();
        assert!(import_legacy(&root, &mut Filters::default(), true).unwrap());
        assert_eq!(fs::read(outside).unwrap(), b"untouched");
        assert_eq!(fs::read(&marker).unwrap(), b"2");
        assert!(!fs::symlink_metadata(marker)
            .unwrap()
            .file_type()
            .is_symlink());
    }

    #[test]
    fn candidate_filter_admission_has_a_hard_resident_bound() {
        let chat = CachedChat {
            version: SEGMENT_VERSION,
            stamp: "s".into(),
            documents: Vec::new(),
        };
        let mut filters = Filters::default();
        for n in 0..FILTER_LIMIT {
            assert!(remember_filter(&mut filters, &n.to_string(), &chat));
        }
        assert!(!remember_filter(&mut filters, "overflow", &chat));
        assert_eq!(filters.chats.len(), FILTER_LIMIT);
        assert!(remember_filter(&mut filters, "0", &chat));
        assert_eq!(filters.chats.len(), FILTER_LIMIT);
    }

    #[test]
    fn old_semantic_segments_and_filters_rebuild_in_place() {
        let root = crate::test_dir::TestDir::new("search-semantic-version");
        let source = root.join("record.jsonl");
        record(&source, "new semantic text");
        let target = segment_path(&root, "old");
        crate::profile::make_dir(target.parent().unwrap()).unwrap();
        let old = CachedChat {
            version: 1,
            stamp: transcript_stamp(&source).unwrap(),
            documents: vec![SearchDocument {
                speaker: "You".into(),
                role: "user".into(),
                text: "stale projection".into(),
            }],
        };
        fs::write(&target, serde_json::to_vec(&old).unwrap()).unwrap();
        assert_eq!(
            cached_chat(&root, "old", &source).unwrap().documents[0].text,
            "new semantic text"
        );
        fs::write(
            root.join("search-filters-v1.json"),
            br#"{"chats":{"old":{"stamp":"old","bits":[]}}}"#,
        )
        .unwrap();
        assert!(load_filters(&root).unwrap().chats.is_empty());
        let rebuilt: CachedChat = serde_json::from_slice(&fs::read(target).unwrap()).unwrap();
        assert_eq!(rebuilt.version, SEGMENT_VERSION);
    }

    #[test]
    fn segments_refresh_independently_and_leave_the_legacy_cache_intact() {
        let root = crate::test_dir::TestDir::new("search-segments");
        let a = root.join("a.jsonl");
        let b = root.join("b.jsonl");
        let legacy = root.join("search-index.json");
        fs::write(&legacy, b"legacy cache kept for older readers").unwrap();
        record(&a, "first zebra");
        record(&b, "second heron");
        assert_eq!(
            documents_for_chat(&root, "a", &a).unwrap()[0].text,
            "first zebra"
        );
        documents_for_chat(&root, "b", &b).unwrap();
        let untouched = fs::read(segment_path(&root, "b")).unwrap();
        record(&a, "a newer and longer zebra");
        assert_eq!(
            documents_for_chat(&root, "a", &a).unwrap()[0].text,
            "a newer and longer zebra"
        );
        assert_eq!(fs::read(segment_path(&root, "b")).unwrap(), untouched);
        assert_eq!(
            fs::read(legacy).unwrap(),
            b"legacy cache kept for older readers"
        );
        // A hot read reuses a valid derivative without rebuilding its record.
        let target = segment_path(&root, "a");
        let mut segment: CachedChat = serde_json::from_slice(&fs::read(&target).unwrap()).unwrap();
        segment.documents[0].text = "cached zebra".into();
        save_segment(&target, &segment).unwrap();
        assert_eq!(
            documents_for_chat(&root, "a", &a).unwrap()[0].text,
            "cached zebra"
        );
    }

    #[test]
    fn corrupt_segments_and_failed_cache_writes_do_not_lose_searchable_text() {
        let root = crate::test_dir::TestDir::new("search-segment-recovery");
        let transcript = root.join("record.jsonl");
        record(&transcript, "the heron returned");
        let target = segment_path(&root, "../arbitrary/id");
        assert_eq!(target.parent().unwrap(), root.join(SEGMENT_FOLDER));
        // A folder cannot be created here. Search still answers from its source.
        fs::write(root.join(SEGMENT_FOLDER), b"cache not writable").unwrap();
        assert_eq!(
            documents_for_chat(&root, "../arbitrary/id", &transcript).unwrap()[0].text,
            "the heron returned"
        );
        fs::remove_file(root.join(SEGMENT_FOLDER)).unwrap();
        crate::profile::make_dir(target.parent().unwrap()).unwrap();
        fs::write(&target, b"{part of an interrupted cache").unwrap();
        assert_eq!(
            documents_for_chat(&root, "../arbitrary/id", &transcript).unwrap()[0].text,
            "the heron returned"
        );
        let segment: CachedChat = serde_json::from_slice(&fs::read(&target).unwrap()).unwrap();
        assert_eq!(segment.version, SEGMENT_VERSION);
        assert_eq!(fs::read_dir(target.parent().unwrap()).unwrap().count(), 1);
        fs::remove_file(&transcript).unwrap();
        assert!(documents_for_chat(&root, "../arbitrary/id", &transcript)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn search_segments_never_default_or_write_into_a_missing_or_replaced_profile() {
        let home = crate::profile::tests::Home::with_a_configured_base();
        let _process = crate::profile::started_in(&home.dir);
        let root = crate::profile::profile_dir().join("chats");
        crate::profile::make_dir(&root).unwrap();
        let transcript = root.join("record.jsonl");
        record(&transcript, "kept words");
        documents_for_chat(&root, "record", &transcript).unwrap();
        home.move_away();
        let missing = documents_for_chat(&root, "record", &transcript).unwrap_err();
        assert!(missing.contains("not available right now"), "{missing}");
        assert!(!home.profile().exists());
        home.move_back();
        assert_eq!(
            documents_for_chat(&root, "record", &transcript).unwrap()[0].text,
            "kept words"
        );
        home.replace();
        let replaced = documents_for_chat(&root, "record", &transcript).unwrap_err();
        assert!(replaced.contains("not the folder"), "{replaced}");
        assert!(!root.join(SEGMENT_FOLDER).exists());
        home.move_back();
    }

    #[test]
    fn extracts_user_and_provider_assistant_messages_without_tool_noise() {
        let user = json!({"type":"user","message":{"content":[{"type":"text","text":"find the routing bug"},{"type":"tool_result","content":"ignore me"}]}});
        let assistant = json!({"type":"item.completed","item":{"type":"agent_message","text":"The route is fixed."}});
        let pi_assistant = json!({"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"Pi fixed the route too."}]}});
        assert_eq!(conversation_entries(&user)[0].text, "find the routing bug");
        assert_eq!(
            conversation_entries(&assistant)[0].text,
            "The route is fixed."
        );
        assert_eq!(
            conversation_entries(&pi_assistant)[0].text,
            "Pi fixed the route too."
        );
        assert!(conversation_entries(&json!({"type":"item.completed","item":{"type":"command_execution","aggregated_output":"secret"}})).is_empty());
    }

    #[test]
    fn unicode_queries_and_excerpts_match_full_message_text() {
        let words = search_words("人物 动机");
        let text = format!("{}人物的核心动机决定下一章。", "前情".repeat(150));
        let lower = text.to_lowercase();
        assert!(search_score(&lower, "人物 动机", &words, 1) > 0);
        let excerpt = search_excerpt(&text, &words, 80);
        assert!(excerpt.contains("人物"));
        assert!(excerpt.chars().count() <= 82);
    }

    #[test]
    fn chunks_overlap_so_a_phrase_at_the_boundary_is_searchable() {
        let text = format!("{}boundary phrase{}", "x".repeat(1_195), "y".repeat(200));
        let chunks = entry_chunks(&text);
        assert_eq!(chunks.len(), 2);
        assert!(chunks.iter().any(|chunk| chunk.contains("boundary phrase")));
    }

    #[test]
    fn a_leftover_front_desk_transcript_is_in_no_list_and_no_search() {
        // A build with a front desk never listed its desk chats, so a record
        // it left is an orphan of the index. Nothing says which it was now.
        let home = crate::profile::tests::Home::with_a_configured_base();
        let _process = crate::profile::started_in(&home.dir);
        let desk_id = uuid::Uuid::new_v4().to_string();
        let plain_id = uuid::Uuid::new_v4().to_string();
        let meta: crate::chat_index::ChatMeta = serde_json::from_value(json!({
            "id": plain_id, "projectId": "p1", "title": "zebra hunt",
            "createdAt": 1, "updatedAt": 1,
        }))
        .unwrap();
        crate::agent_chat::chat_index_save(meta).unwrap();
        for id in [&desk_id, &plain_id] {
            crate::transcript::append(
                &format!("chat:{id}"),
                &json!({"type":"user","message":{"content":"where is the zebra"}}),
            );
        }
        // The sidebar, Recent and the project pages are all this list.
        let listed = crate::agent_chat::chat_index_list();
        assert!(listed.iter().any(|m| m.id == plain_id));
        assert!(!listed.iter().any(|m| m.id == desk_id));

        let hits = search(
            &crate::workspaces::WorkspaceState::with_projects(Vec::new()),
            "zebra".into(),
            Some(50),
        )
        .unwrap();
        assert!(hits.iter().any(|hit| hit.id == plain_id));
        assert!(!hits.iter().any(|hit| hit.id == desk_id));

        // And the next start removes it.
        let record = |id: &str| {
            crate::transcript::chats_dir()
                .unwrap()
                .join(format!("chat_{id}.jsonl"))
        };
        assert!(record(&desk_id).exists());
        crate::chat_index::reconcile();
        assert!(!record(&desk_id).exists());
        assert!(record(&plain_id).exists());
    }

    #[test]
    fn antigravity_answers_are_searchable_by_their_result() {
        let events =
            crate::agent_provider::tests::agy_events(crate::agent_provider::tests::AGY_THREE_TURNS);
        let said: Vec<String> = events
            .iter()
            .flat_map(conversation_entries)
            .map(|entry| entry.text)
            .collect();
        // Two answers; the refused turn said nothing, and no piece is
        // indexed twice.
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(said[0].contains("4471"));
        assert_eq!(said[1], "HERON");
    }

    /// Review of bf9d8cd, the carried Medium: the index's reader ended at
    /// the first line that is not UTF-8, so nothing said after one could
    /// be searched for.
    #[test]
    fn a_line_that_is_not_utf8_hides_nothing_said_after_it_from_search() {
        let file = crate::test_dir::TestPath::new("search-damaged", "chat_damaged.jsonl");
        let mut bytes = b"{\"type\":\"user\",\"message\":{\"content\":\"first words\"}}\n".to_vec();
        bytes.extend_from_slice(b"{\"type\":\"assistant\",\"text\":\"\xE4\xBD\n");
        bytes.extend_from_slice(
            b"{\"type\":\"user\",\"message\":{\"content\":\"the heron came back\"}}\n",
        );
        fs::write(&file, bytes).unwrap();

        let said: Vec<String> = index_transcript(&file)
            .unwrap()
            .into_iter()
            .map(|document| document.text)
            .collect();
        assert_eq!(said, ["first words", "the heron came back"]);
    }
}
