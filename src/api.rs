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
