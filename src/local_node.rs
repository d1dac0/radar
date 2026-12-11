// What the local Radicle node already has, read from its storage folder.
// Read-only: nothing is run and nothing is written.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Radicle's storage folder: `$RAD_HOME/storage`, or `~/.radicle/storage`.
pub fn storage_dir() -> Option<PathBuf> {
    match std::env::var_os("RAD_HOME") {
        Some(home) if !home.is_empty() => Some(PathBuf::from(home).join("storage")),
        _ => dirs::home_dir().map(|home| home.join(".radicle").join("storage")),
    }
}

/// The repository ids (`rad:z…`) with a folder in `storage`. A missing or
/// unreadable folder gives none.
pub fn repos_in(storage: &Path) -> HashSet<String> {
    let Ok(entries) = std::fs::read_dir(storage) else {
        return HashSet::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .map(|name| format!("rad:{name}"))
        .filter(|rid| crate::api::is_rid(rid))
        .collect()
}

/// The repositories on this computer, or none without Radicle.
pub fn local_repos() -> HashSet<String> {
    storage_dir().map(|dir| repos_in(&dir)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_folders_become_repository_ids() {
        let dir = std::env::temp_dir().join(format!("radar-storage-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("z3RPhPqoTFPGYsXnhVvZznQBNbnQK")).unwrap();
        std::fs::create_dir_all(dir.join("not-an-id!")).unwrap();
        std::fs::write(dir.join("zFileNotFolder"), "").unwrap();
        let repos = repos_in(&dir);
        assert_eq!(
            repos,
            HashSet::from(["rad:z3RPhPqoTFPGYsXnhVvZznQBNbnQK".to_string()])
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn no_storage_folder_means_no_repositories() {
        let missing = std::env::temp_dir().join("radar-storage-that-does-not-exist");
        assert!(repos_in(&missing).is_empty());
    }
}
