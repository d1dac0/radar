// Tells the user when a newer release of Radar is out. At most one request a
// day to GitHub's releases API, nothing sent but the request itself, and it
// can be turned off.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The version of this build.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// How often Radar asks.
pub const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

const LATEST_URL: &str = "https://api.github.com/repos/d1dac0/radar/releases/latest";
/// Release pages live here; anything else in an answer is ignored.
const RELEASES_PAGE: &str = "https://github.com/d1dac0/radar/releases/";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Release {
    /// The tag, for example `v0.2.0`.
    pub tag: String,
    /// The release's page on GitHub.
    pub url: String,
}

/// What Radar remembers between starts, in `radar/updates.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UpdateState {
    /// Seconds since 1970 of the last check that got an answer.
    #[serde(default)]
    pub checked_at: u64,
    #[serde(default)]
    pub latest: Option<Release>,
    /// Set when the user turns the check off.
    #[serde(default)]
    pub disabled: bool,
}

pub fn state_path() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("radar").join("updates.json"))
}

impl UpdateState {
    /// A missing or unreadable file is a fresh start.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Whether to ask GitHub now.
    pub fn due(&self, now: u64) -> bool {
        !self.disabled
            && !turned_off_by_env()
            && now.saturating_sub(self.checked_at) >= CHECK_EVERY.as_secs()
    }

    /// The newer release to tell the user about, if there is one.
    pub fn newer(&self) -> Option<&Release> {
        self.latest
            .as_ref()
            .filter(|release| !self.disabled && is_newer(&release.tag, CURRENT))
    }
}

/// `RADAR_UPDATE_CHECK=off` turns the check off without touching the file.
pub fn turned_off_by_env() -> bool {
    std::env::var("RADAR_UPDATE_CHECK").is_ok_and(|value| {
        matches!(
            value.trim().to_lowercase().as_str(),
            "off" | "0" | "false" | "no"
        )
    })
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// The numbers of a version such as `v0.2.0` or `0.2.0-beta`.
fn numbers(version: &str) -> Option<Vec<u64>> {
    let version = version.trim().trim_start_matches(['v', 'V']);
    let core = version.split(['-', '+']).next()?;
    core.split('.').map(|part| part.parse().ok()).collect()
}

/// True when `tag` is a later version than `current`. Unreadable tags never are.
pub fn is_newer(tag: &str, current: &str) -> bool {
    match (numbers(tag), numbers(current)) {
        (Some(mut tag), Some(mut current)) => {
            let len = tag.len().max(current.len());
            tag.resize(len, 0);
            current.resize(len, 0);
            tag > current
        }
        _ => false,
    }
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

fn parse_release(json: &str) -> Result<Release> {
    let release: GithubRelease =
        serde_json::from_str(json).context("Could not read GitHub's release answer")?;
    anyhow::ensure!(
        !release.draft && !release.prerelease,
        "Not a published release"
    );
    anyhow::ensure!(numbers(&release.tag_name).is_some(), "Not a version tag");
    // Only ever link to this project's own release pages.
    let url = if release.html_url.starts_with(RELEASES_PAGE) {
        release.html_url
    } else {
        format!(
            "{RELEASES_PAGE}tag/{}",
            urlencoding::encode(&release.tag_name)
        )
    };
    Ok(Release {
        tag: release.tag_name,
        url,
    })
}

/// Asks GitHub for the latest release. Blocking: call it off the UI thread.
pub fn latest_release() -> Result<Release> {
    let body = crate::net::get(LATEST_URL)
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|error| {
            anyhow::anyhow!(
                "Could not reach api.github.com: {}",
                crate::net::reason(&error)
            )
        })?
        .into_string()
        .context("GitHub's answer was cut off")?;
    parse_release(&body)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Asks the real GitHub API. Run with `cargo test -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_latest_release() {
        let release = latest_release().expect("GitHub should answer");
        println!(
            "latest: {release:?}, newer than {CURRENT}: {}",
            is_newer(&release.tag, CURRENT)
        );
        assert!(release.url.starts_with(RELEASES_PAGE));
    }

    #[test]
    fn versions_compare_by_number() {
        assert!(is_newer("v0.2.0", "0.1.0"));
        assert!(is_newer("v0.10.0", "0.9.3"));
        assert!(is_newer("1.0", "0.9.9"));
        assert!(!is_newer("v0.1.0", "0.1.0"));
        assert!(!is_newer("v0.1.0-beta", "0.1.0"));
        assert!(!is_newer("v0.0.9", "0.1.0"));
        assert!(!is_newer("nightly", "0.1.0"));
    }

    #[test]
    fn a_check_is_due_once_a_day_unless_turned_off() {
        let state = UpdateState {
            checked_at: 1_000_000,
            ..Default::default()
        };
        assert!(!state.due(1_000_000 + 3600));
        assert!(state.due(1_000_000 + CHECK_EVERY.as_secs()));
        assert!(UpdateState::default().due(now()));
        let off = UpdateState {
            disabled: true,
            ..Default::default()
        };
        assert!(!off.due(now()));
    }

    #[test]
    fn only_published_releases_with_version_tags_count() {
        let release = parse_release(
            r#"{"tag_name":"v0.2.0","html_url":"https://github.com/d1dac0/radar/releases/tag/v0.2.0","draft":false,"prerelease":false}"#,
        )
        .unwrap();
        assert_eq!(release.tag, "v0.2.0");
        assert!(
            parse_release(r#"{"tag_name":"v0.3.0","html_url":"x","prerelease":true}"#).is_err()
        );
        assert!(parse_release(r#"{"tag_name":"latest","html_url":"x"}"#).is_err());
        // A page elsewhere is replaced by this project's own release page.
        let moved =
            parse_release(r#"{"tag_name":"v0.2.0","html_url":"https://example.org/x"}"#).unwrap();
        assert_eq!(
            moved.url,
            "https://github.com/d1dac0/radar/releases/tag/v0.2.0"
        );
    }

    #[test]
    fn state_survives_a_save_and_a_damaged_file_is_a_fresh_start() {
        let path = std::env::temp_dir().join(format!("radar-updates-{}.json", std::process::id()));
        let state = UpdateState {
            checked_at: 42,
            latest: Some(Release {
                tag: "v0.2.0".into(),
                url: "https://github.com/d1dac0/radar/releases/tag/v0.2.0".into(),
            }),
            disabled: false,
        };
        state.save(&path).unwrap();
        assert_eq!(UpdateState::load(&path), state);
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(UpdateState::load(&path), UpdateState::default());
        std::fs::remove_file(path).ok();
    }
}
