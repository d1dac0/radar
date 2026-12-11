// Search core for Radar.
//
// The API types, the local index format, `format_timestamp` and `app_url` are
// ported from rad-meta (https://github.com/killerdevildog/rad-meta),
// Copyright (c) 2026 Quaylyn Rimer (KillerDevildog), MIT License.
// See NOTICE for the full attribution.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

const DEFAULT_BASE_URL: &str = "https://search.radicle.xyz";
const DEFAULT_NODE: &str = "iris.radicle.xyz";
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

    pub fn label(self) -> &'static str {
        match self {
            Kind::Repo => "Repos",
            Kind::Issue => "Issues",
            Kind::Patch => "Patches",
        }
    }
}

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
            SearchResult::Repo(r) => r.name.as_deref().unwrap_or("(unnamed)"),
            SearchResult::Issue(i) => i.title.as_deref().unwrap_or("(untitled)"),
            SearchResult::Patch(p) => p.title.as_deref().unwrap_or("(untitled)"),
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

    pub fn url(&self) -> String {
        app_url(self.rid(), self.kind(), self.id())
    }

    /// Key in the local index. Repos keep rad-meta's plain RID key. Issues and
    /// patches add their id, so they don't overwrite the repo they belong to.
    pub fn index_key(&self) -> String {
        match self.id() {
            Some(id) => format!("{}/{}", self.rid(), id),
            None => self.rid().to_string(),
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

// --- Local index (file format shared with rad-meta) ---

#[derive(Debug, Serialize, Deserialize, Default)]
pub struct LocalIndex {
    pub entries: HashMap<String, SearchResult>,
    /// Node records written by `rad-meta did -s`. Radar keeps them untouched.
    #[serde(default)]
    pub nodes: HashMap<String, serde_json::Value>,
}

impl LocalIndex {
    pub fn path() -> PathBuf {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(INDEX_FILE)
    }

    pub fn load() -> Result<Self> {
        let path = Self::path();
        if !path.exists() {
            return Ok(Self::default());
        }
        let contents = fs::read_to_string(&path)
            .with_context(|| format!("Failed to read index file: {}", path.display()))?;
        serde_json::from_str(&contents)
            .with_context(|| format!("Failed to parse index file: {}", path.display()))
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::path();
        let contents = serde_json::to_string_pretty(self)?;
        fs::write(&path, contents)
            .with_context(|| format!("Failed to write index file: {}", path.display()))
    }

    pub fn contains(&self, result: &SearchResult) -> bool {
        self.entries.contains_key(&result.index_key())
    }

    /// Adds the result if it is missing, removes it if present.
    /// Returns true when the result is saved afterwards.
    pub fn toggle(&mut self, result: &SearchResult) -> bool {
        let key = result.index_key();
        if self.entries.remove(&key).is_some() {
            false
        } else {
            self.entries.insert(key, result.clone());
            true
        }
    }

    /// Saved entries, newest first.
    pub fn sorted(&self) -> Vec<SearchResult> {
        let mut entries: Vec<SearchResult> = self.entries.values().cloned().collect();
        entries.sort_by(|a, b| {
            b.timestamp()
                .cmp(&a.timestamp())
                .then_with(|| a.title().cmp(b.title()))
        });
        entries
    }
}

// --- HTTP ---

fn base_url() -> String {
    std::env::var("RADICLE_SEARCH_BASE_URL").unwrap_or_else(|_| DEFAULT_BASE_URL.to_string())
}

/// Runs one query against the search API. Blocking: call it off the UI thread.
pub fn query(query: &str) -> Result<Vec<SearchResult>> {
    let agent = ureq::AgentBuilder::new()
        .user_agent(concat!("radar/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(20))
        .build();
    let url = format!("{}/api/query?q={}", base_url(), urlencoding::encode(query));
    let response = match agent.get(&url).call() {
        Ok(response) => response,
        Err(ureq::Error::Status(code, _)) => anyhow::bail!("The search API returned status {code}"),
        Err(error) => {
            return Err(anyhow::Error::new(error).context("Could not reach search.radicle.xyz"));
        }
    };
    let parsed: ApiResponse = response
        .into_json()
        .context("Could not read the search API response")?;
    Ok(parsed.results)
}

// --- Seed node fallback ---
//
// search.radicle.xyz is the only search service. When it is down, a seed
// node's HTTP API can still list every repository it holds, so Radar downloads
// that list once and filters it locally. Seed nodes don't list issues or
// patches, and their repo list carries no timestamps.

const DEFAULT_SEED_URL: &str = "https://iris.radicle.xyz";
/// The node caps a page at 100 repos whatever is asked for.
const SEED_PAGE_SIZE: usize = 100;
const SEED_MAX_PAGES: usize = 400;
/// Parallel downloads. Kept low: the seed is a shared community server.
const SEED_WORKERS: usize = 6;
const SEED_CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
/// A list with missing pages is worth retrying sooner.
const SEED_PARTIAL_CACHE_TTL: Duration = Duration::from_secs(60 * 60);

fn seed_url() -> String {
    std::env::var("RADICLE_SEED_BASE_URL").unwrap_or_else(|_| DEFAULT_SEED_URL.to_string())
}

/// Host name of the seed node, for messages.
pub fn seed_host() -> String {
    let url = seed_url();
    url.split("://")
        .last()
        .unwrap_or(&url)
        .trim_end_matches('/')
        .to_string()
}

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

#[derive(Deserialize)]
struct SeedDelegate {
    id: String,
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
}

#[derive(Deserialize)]
struct SeedOpenCount {
    #[serde(default)]
    open: u32,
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
            description: description.filter(|text| !text.trim().is_empty()),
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

fn parse_seed_page(json: &str) -> Result<Vec<SearchResult>> {
    let repos: Vec<SeedRepo> =
        serde_json::from_str(json).context("Could not read the seed node's repository list")?;
    Ok(repos.into_iter().map(SearchResult::from).collect())
}

#[derive(Deserialize)]
struct SeedStats {
    repos: SeedRepoStats,
}

#[derive(Deserialize)]
struct SeedRepoStats {
    total: usize,
}

fn seed_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .user_agent(concat!("radar/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(15))
        .build()
}

fn fetch_seed_page(agent: &ureq::Agent, page: usize) -> Result<Vec<SearchResult>> {
    let url = format!(
        "{}/api/v1/repos?show=all&perPage={SEED_PAGE_SIZE}&page={page}",
        seed_url()
    );
    let mut last_error = None;
    // One retry: with this many requests a single dropped one is likely.
    for _ in 0..2 {
        match agent.get(&url).call() {
            Ok(response) => {
                let body = response
                    .into_string()
                    .context("Could not read the seed node's answer")?;
                return parse_seed_page(&body);
            }
            Err(error) => last_error = Some(error),
        }
    }
    Err(anyhow::anyhow!(
        "Could not reach the seed node {}: {}",
        seed_host(),
        last_error.map(|e| e.to_string()).unwrap_or_default()
    ))
}

fn seed_cache_path() -> Option<PathBuf> {
    // One file per seed host, so changing the seed doesn't reuse the wrong list.
    let name: String = seed_host()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    Some(
        dirs::cache_dir()?
            .join("radar")
            .join(format!("seed-{name}-v1.json")),
    )
}

fn read_seed_cache() -> Option<Catalogue> {
    let path = seed_cache_path()?;
    let age = fs::metadata(&path).ok()?.modified().ok()?.elapsed().ok()?;
    let catalogue: Catalogue = serde_json::from_str(&fs::read_to_string(path).ok()?).ok()?;
    let ttl = if catalogue.complete {
        SEED_CACHE_TTL
    } else {
        SEED_PARTIAL_CACHE_TTL
    };
    (age <= ttl && !catalogue.repos.is_empty()).then_some(catalogue)
}

fn write_seed_cache(catalogue: &Catalogue) {
    // The cache only saves time, so a failure to write it is not an error.
    let Some(path) = seed_cache_path() else {
        return;
    };
    if let Some(folder) = path.parent() {
        let _ = fs::create_dir_all(folder);
    }
    if let Ok(json) = serde_json::to_string(catalogue) {
        let _ = fs::write(path, json);
    }
}

/// The seed node's repository list.
#[derive(Serialize, Deserialize)]
pub struct Catalogue {
    /// Most seeded first.
    pub repos: Vec<SearchResult>,
    /// False when some pages could not be downloaded.
    pub complete: bool,
}

/// Every repository the seed node lists, most seeded first.
///
/// The node returns 100 repos per request, so the first call makes well over a
/// hundred requests and takes a while; the result is kept on disk for a day.
/// A page that fails twice is skipped, and the list is marked incomplete.
/// Blocking: call it off the UI thread.
pub fn seed_catalogue() -> Result<Catalogue> {
    if let Some(cached) = read_seed_cache() {
        return Ok(cached);
    }

    let agent = seed_agent();
    let total = agent
        .get(&format!("{}/api/v1/stats", seed_url()))
        .call()
        .with_context(|| format!("Could not reach the seed node {}", seed_host()))?
        .into_json::<SeedStats>()
        .context("Could not read the seed node's statistics")?
        .repos
        .total;
    let pages = total.div_ceil(SEED_PAGE_SIZE).clamp(1, SEED_MAX_PAGES);

    let next_page = std::sync::atomic::AtomicUsize::new(0);
    let collected = std::sync::Mutex::new(Vec::new());
    let failures = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..SEED_WORKERS {
            scope.spawn(|| {
                loop {
                    let page = next_page.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if page >= pages {
                        break;
                    }
                    match fetch_seed_page(&agent, page) {
                        Ok(batch) => collected.lock().unwrap().extend(batch),
                        Err(error) => failures.lock().unwrap().push(error),
                    }
                }
            });
        }
    });
    let mut failures = failures.into_inner().unwrap();

    let mut seen = std::collections::HashSet::new();
    let mut repos: Vec<SearchResult> = collected
        .into_inner()
        .unwrap()
        .into_iter()
        .filter(|repo: &SearchResult| seen.insert(repo.rid().to_string()))
        .collect();
    repos.sort_by(|a, b| {
        seeding(b)
            .cmp(&seeding(a))
            .then_with(|| a.title().cmp(b.title()))
    });
    if repos.is_empty() {
        return Err(failures.pop().unwrap_or_else(|| {
            anyhow::anyhow!("The seed node {} lists no repositories", seed_host())
        }));
    }
    let catalogue = Catalogue {
        repos,
        complete: failures.is_empty(),
    };
    write_seed_cache(&catalogue);
    Ok(catalogue)
}

fn seeding(result: &SearchResult) -> u32 {
    match result {
        SearchResult::Repo(repo) => repo.seeding.unwrap_or(0),
        _ => 0,
    }
}

/// Splits a search into its plain words and its `type:` filters.
fn split_query(query: &str) -> (Vec<String>, Vec<String>) {
    let mut words = Vec::new();
    let mut kinds = Vec::new();
    for token in query.split_whitespace() {
        match token.strip_prefix("type:") {
            Some(kind) => kinds.push(kind.to_lowercase()),
            None => words.push(token.to_lowercase()),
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

/// Filters the downloaded list: every word must appear in the name, the
/// description or the RID. Repos whose name matches come first; within each
/// group the list keeps its order, most seeded first. Returns the first
/// `limit` matches and the total.
pub fn search_catalogue(
    catalogue: &[SearchResult],
    query: &str,
    limit: usize,
) -> (Vec<SearchResult>, usize) {
    let (words, _) = split_query(query);
    let mut by_name = Vec::new();
    let mut by_text = Vec::new();
    for repo in catalogue {
        if !words.iter().all(|word| repo.matches_text(word)) {
            continue;
        }
        let name = repo.title().to_lowercase();
        if !words.is_empty() && words.iter().all(|word| name.contains(word)) {
            by_name.push(repo);
        } else {
            by_text.push(repo);
        }
    }
    let total = by_name.len() + by_text.len();
    let matches = by_name
        .into_iter()
        .chain(by_text)
        .take(limit)
        .cloned()
        .collect();
    (matches, total)
}

// --- Display helpers ---

pub fn format_timestamp(ts: i64) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let then = UNIX_EPOCH + Duration::from_secs(ts.max(0) as u64);
    let diff = SystemTime::now().duration_since(then).unwrap_or_default();
    let days = diff.as_secs() / 86400;
    if days == 0 {
        "today".into()
    } else if days == 1 {
        "yesterday".into()
    } else if days < 7 {
        format!("{days} days ago")
    } else if days < 30 {
        let w = days / 7;
        format!("{w} week{} ago", if w > 1 { "s" } else { "" })
    } else if days < 365 {
        let m = days / 30;
        format!("{m} month{} ago", if m > 1 { "s" } else { "" })
    } else {
        let y = days / 365;
        format!("{y} year{} ago", if y > 1 { "s" } else { "" })
    }
}

pub fn app_url(rid: &str, kind: Kind, id: Option<&str>) -> String {
    let base = format!("https://app.radicle.xyz/nodes/{DEFAULT_NODE}/{rid}");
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
        assert!(
            results[0]
                .url()
                .ends_with("/rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5")
        );
        assert!(results[1].url().ends_with("/issues/abc123"));
        assert!(results[2].url().ends_with("/patches/def456"));
    }

    #[test]
    fn index_keys_keep_repo_issue_and_patch_apart() {
        let mut index = LocalIndex::default();
        for result in sample() {
            assert!(index.toggle(&result));
        }
        assert_eq!(index.entries.len(), 3);
        let repo = &sample()[0];
        assert!(!index.toggle(repo));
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

    const SEED_SAMPLE: &str = r#"[
        {"payloads":{"xyz.radicle.project":{"data":{"defaultBranch":"main","description":"Radicle CI broker","name":"radicle-ci-broker"},
          "meta":{"head":"d7d3","issues":{"open":77,"closed":115},"patches":{"open":2,"draft":0,"archived":10,"merged":326}}}},
         "delegates":[{"id":"did:key:z6Mkg","alias":"liw"},{"id":"did:key:z6Mks"}],
         "threshold":1,"visibility":{"type":"public"},"rid":"rad:zwTx","seeding":40},
        {"payloads":{},"delegates":[],"rid":"rad:zBare","seeding":3},
        {"payloads":{"xyz.radicle.project":{"data":{"description":"","name":"infra"}}},"rid":"rad:zInfra"}
    ]"#;

    #[test]
    fn seed_repos_become_repo_results() {
        let repos = parse_seed_page(SEED_SAMPLE).unwrap();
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
    fn catalogue_search_needs_every_word_and_ignores_type_filters() {
        let repos = parse_seed_page(SEED_SAMPLE).unwrap();
        let (found, total) = search_catalogue(&repos, "type:repo CI radicle", 10);
        assert_eq!((found.len(), total), (1, 1));
        let (found, total) = search_catalogue(&repos, "type:repo", 2);
        assert_eq!((found.len(), total), (2, 3));
        let (_, total) = search_catalogue(&repos, "radicle nope", 10);
        assert_eq!(total, 0);
    }

    #[test]
    fn catalogue_search_puts_name_matches_first() {
        let repos = parse_seed_page(
            r#"[
            {"payloads":{"xyz.radicle.project":{"data":{"name":"tools","description":"infra helpers"}}},"rid":"rad:zA","seeding":90},
            {"payloads":{"xyz.radicle.project":{"data":{"name":"infra","description":""}}},"rid":"rad:zB","seeding":1}
        ]"#,
        )
        .unwrap();
        let (found, total) = search_catalogue(&repos, "infra", 10);
        assert_eq!(total, 2);
        assert_eq!(found[0].title(), "infra");
    }

    #[test]
    fn fallback_only_answers_searches_that_include_repos() {
        assert!(fallback_can_answer("heartwood"));
        assert!(fallback_can_answer("type:repo"));
        assert!(!fallback_can_answer("type:issue"));
        assert!(!fallback_can_answer("type:patch sync"));
    }

    /// Downloads the real seed list. Run with `cargo test -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_seed_catalogue_downloads() {
        let started = std::time::Instant::now();
        let catalogue = seed_catalogue().expect("the seed node should answer");
        let repos = catalogue.repos;
        println!(
            "{} repos in {:?}, complete: {}",
            repos.len(),
            started.elapsed(),
            catalogue.complete
        );
        assert!(repos.len() > 100);
        let (found, total) = search_catalogue(&repos, "radicle", 5);
        println!(
            "'radicle': {total} matches, first: {:?}",
            found.first().map(SearchResult::title)
        );
        assert!(total > 0);
    }

    /// Talks to the real API. Run with `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn live_query_returns_results() {
        let results = query("heartwood").expect("the search API should answer");
        assert!(!results.is_empty());
    }

    #[test]
    fn index_file_round_trips_and_keeps_rad_meta_nodes() {
        let raw = r#"{"entries":{},"nodes":{"z6Mk":{"alias":"seed","did":"did:key:z6Mk"}}}"#;
        let index: LocalIndex = serde_json::from_str(raw).unwrap();
        let written = serde_json::to_string(&index).unwrap();
        assert!(written.contains("did:key:z6Mk"));
    }
}
