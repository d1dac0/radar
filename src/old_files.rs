// Removes files that earlier versions of Radar left on disk.

use std::path::Path;

/// Removes the catalogue cache that builds before search by term kept in
/// Radar's cache folder, then the folder if nothing else is in it. Best
/// effort: anything that fails is left as it is.
pub fn remove() {
    if let Some(cache) = dirs::cache_dir() {
        remove_old_cache(&cache.join("radar"));
    }
}

/// Deletes `seed-<host>-v1.json` files in `folder`, and `folder` if it is
/// then empty. Returns how many files went.
fn remove_old_cache(folder: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let is_file = entry.file_type().is_ok_and(|kind| kind.is_file());
        let name = entry.file_name();
        if is_file
            && name.to_str().is_some_and(is_old_cache_name)
            && std::fs::remove_file(entry.path()).is_ok()
        {
            removed += 1;
        }
    }
    // Fails, as it should, when the folder still holds anything.
    std::fs::remove_dir(folder).ok();
    removed
}

/// `seed-iris-radicle-xyz-v1.json`: the name the old cache was given, from
/// the seed node's host with its dots turned into dashes.
fn is_old_cache_name(name: &str) -> bool {
    name.strip_prefix("seed-")
        .and_then(|rest| rest.strip_suffix("-v1.json"))
        .is_some_and(|host| {
            !host.is_empty()
                && host
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_folder(name: &str) -> std::path::PathBuf {
        let folder = std::env::temp_dir()
            .join(format!("radar-old-files-{name}-{}", std::process::id()))
            .join("radar");
        std::fs::remove_dir_all(&folder).ok();
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn the_old_cache_goes_and_then_its_empty_folder() {
        let folder = temp_folder("only");
        std::fs::write(folder.join("seed-iris-radicle-xyz-v1.json"), "{}").unwrap();
        assert_eq!(remove_old_cache(&folder), 1);
        assert!(!folder.exists());
        // Nothing there, nothing to do.
        assert_eq!(remove_old_cache(&folder), 0);
    }

    #[test]
    fn other_files_and_the_folder_holding_them_stay() {
        let folder = temp_folder("others");
        let old = folder.join("seed-seed-radicle-garden-v1.json");
        let keep = [
            "window.json",
            "seed-iris-radicle-xyz-v2.json",
            "seed-.json",
            "notes-seed-x-v1.json",
            "seed-a.b-v1.json",
        ];
        std::fs::write(&old, "{}").unwrap();
        for name in keep {
            std::fs::write(folder.join(name), "x").unwrap();
        }
        // A folder with the old name is not a file Radar wrote.
        std::fs::create_dir(folder.join("seed-dir-v1.json")).unwrap();
        assert_eq!(remove_old_cache(&folder), 1);
        assert!(!old.exists());
        for name in keep {
            assert!(folder.join(name).exists(), "{name}");
        }
        assert!(folder.join("seed-dir-v1.json").is_dir());
        std::fs::remove_dir_all(folder.parent().unwrap()).ok();
    }
}
