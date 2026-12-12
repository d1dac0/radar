// The searches the start screen offers again: the last few that returned
// results, newest first. They stay on this computer, in `radar/recent.json`
// in the config folder.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How many searches are kept.
pub const LIMIT: usize = 10;

pub fn path() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("radar").join("recent.json"))
}

/// `RADAR_HISTORY=off` keeps no new searches. Read once, at start.
pub fn turned_off_by_env() -> bool {
    std::env::var("RADAR_HISTORY").is_ok_and(|value| is_off(&value))
}

/// The spellings `RADAR_UPDATE_CHECK` takes for off.
fn is_off(value: &str) -> bool {
    matches!(
        value.trim().to_lowercase().as_str(),
        "off" | "0" | "false" | "no"
    )
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Recent {
    /// Newest first, at most `LIMIT`, no two the same.
    #[serde(default)]
    pub searches: Vec<String>,
}

impl Recent {
    /// A missing or unreadable file is an empty list.
    pub fn load(path: &Path) -> Self {
        let mut recent: Recent = std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        // A file edited by hand still gives a clean list.
        let searches = std::mem::take(&mut recent.searches);
        for search in searches.into_iter().rev() {
            recent.push(&search, None);
        }
        recent
    }

    /// Writes a temporary file beside the target and renames it over the
    /// target, so a write cut short leaves the last good file in place.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(&tmp, path)
    }

    /// Removes the file. A file already gone is not an error.
    pub fn remove(path: &Path) -> std::io::Result<()> {
        match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    /// Puts `search` at the top. The same search, whatever its case, moves up
    /// instead of appearing twice. It takes the place of `replaces` when that
    /// is the newest entry: a search that only grew or shrank the one just
    /// made. Returns false when nothing changed.
    pub fn push(&mut self, search: &str, replaces: Option<&str>) -> bool {
        let search = search.trim();
        if search.is_empty() {
            return false;
        }
        let before = self.searches.clone();
        if replaces.is_some_and(|replaced| self.searches.first().is_some_and(|n| n == replaced)) {
            self.searches.remove(0);
        }
        self.searches
            .retain(|kept| !kept.to_lowercase().eq(&search.to_lowercase()));
        self.searches.insert(0, search.to_string());
        self.searches.truncate(LIMIT);
        self.searches != before
    }
}

/// A change to the file, made off the interface thread.
pub enum Change {
    /// Read the file, put a search at the top, and write it if it changed.
    Push {
        search: String,
        replaces: Option<String>,
    },
    /// Remove the file.
    Clear,
}

impl Change {
    pub fn apply(&self, path: &Path) -> std::io::Result<()> {
        match self {
            Change::Push { search, replaces } => {
                let mut recent = Recent::load(path);
                if recent.push(search, replaces.as_deref()) {
                    recent.save(path)?;
                }
                Ok(())
            }
            Change::Clear => Recent::remove(path),
        }
    }
}

/// True when `later` only grew or shrank `earlier` at its end, as typing on
/// or deleting back does: "hea" and "heartwood", either way round.
pub fn refines(earlier: &str, later: &str) -> bool {
    let earlier = earlier.to_lowercase();
    let later = later.to_lowercase();
    earlier != later && (later.starts_with(&earlier) || earlier.starts_with(&later))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir()
            .join(format!("radar-recent-{}-{name}", std::process::id()))
            .join("recent.json")
    }

    #[test]
    fn newest_comes_first_without_duplicates_and_at_most_ten() {
        let mut recent = Recent::default();
        for n in 0..12 {
            recent.push(&format!("search {n}"), None);
        }
        assert_eq!(recent.searches.len(), LIMIT);
        assert_eq!(recent.searches[0], "search 11");
        assert_eq!(recent.searches[9], "search 2");
        // Asked again, an older search moves to the top, whatever its case.
        assert!(recent.push("SEARCH 5", None));
        assert_eq!(recent.searches[0], "SEARCH 5");
        assert_eq!(recent.searches.len(), LIMIT);
        assert_eq!(
            recent
                .searches
                .iter()
                .filter(|s| s.eq_ignore_ascii_case("search 5"))
                .count(),
            1
        );
        // The search already at the top changes nothing.
        assert!(!recent.push("SEARCH 5", None));
        assert!(!recent.push("   ", None));
    }

    #[test]
    fn a_refined_search_replaces_the_newest() {
        let mut recent = Recent::default();
        recent.push("rust", None);
        recent.push("hea", None);
        recent.push("heart", Some("hea"));
        recent.push("heartwood", Some("heart"));
        assert_eq!(recent.searches, vec!["heartwood", "rust"]);
        // Only the newest entry is replaced.
        recent.push("rusty", Some("rust"));
        assert_eq!(recent.searches, vec!["rusty", "heartwood", "rust"]);
        assert!(refines("hea", "heartwood"));
        assert!(refines("heartwood", "heart"));
        assert!(!refines("heartwood", "heartwood"));
        assert!(!refines("rust", "radicle"));
    }

    #[test]
    fn the_file_is_written_whole_read_back_and_removed() {
        let path = temp_path("file");
        let mut recent = Recent::default();
        recent.push("zig", None);
        recent.push("nix", None);
        recent.save(&path).unwrap();
        assert!(!path.with_extension("json.tmp").exists());
        assert_eq!(Recent::load(&path), recent);
        Recent::remove(&path).unwrap();
        assert!(!path.exists());
        // Removing it twice is fine, and a missing file is an empty list.
        Recent::remove(&path).unwrap();
        assert_eq!(Recent::load(&path), Recent::default());
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn a_hand_edited_or_damaged_file_still_gives_a_clean_list() {
        let path = temp_path("edited");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let many: Vec<String> = (0..15).map(|n| format!("\"s{n}\"")).collect();
        std::fs::write(
            &path,
            format!("{{\"searches\": [\"a\", \"A\", \"\", {}]}}", many.join(",")),
        )
        .unwrap();
        let recent = Recent::load(&path);
        assert_eq!(recent.searches.len(), LIMIT);
        assert_eq!(recent.searches[0], "a");
        std::fs::write(&path, "{\"searches\": [").unwrap();
        assert_eq!(Recent::load(&path), Recent::default());
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn off_takes_the_same_spellings_as_the_update_check() {
        for value in ["off", "OFF", " 0", "false", "no"] {
            assert!(is_off(value), "{value}");
        }
        for value in ["on", "1", "", "yes"] {
            assert!(!is_off(value), "{value}");
        }
    }
}
