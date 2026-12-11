// Radar and a local Radicle install: what the node already has, read from
// its storage folder, and cloning with the `rad` command.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context as _, Result};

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

/// The `rad` command's file name on this system.
const RAD: &str = if cfg!(windows) { "rad.exe" } else { "rad" };

/// Where `rad` is on the PATH, if it is installed.
pub fn find_rad() -> Option<PathBuf> {
    find_in(&std::env::var_os("PATH")?, RAD)
}

fn find_in(path: &OsStr, name: &str) -> Option<PathBuf> {
    std::env::split_paths(path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// Runs `rad clone <rid>` in `dir`, directly and without a shell, and returns
/// the folder the clone went into: the one new folder in `dir`, or `dir`.
pub fn clone(rad: &Path, rid: &str, dir: &Path) -> Result<PathBuf> {
    anyhow::ensure!(crate::api::is_rid(rid), "Not a repository id: {rid}");
    let before = folders_in(dir);
    let mut command = Command::new(rad);
    command
        .arg("clone")
        .arg(rid)
        .current_dir(dir)
        // Nothing to answer a question with: `rad` fails instead of waiting.
        .stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console window flashes up.
        command.creation_flags(0x0800_0000);
    }
    let output = command
        .output()
        .with_context(|| format!("Could not run {}", rad.display()))?;
    if !output.status.success() {
        let said = last_line(&output.stderr)
            .or_else(|| last_line(&output.stdout))
            .unwrap_or_else(|| format!("it ended with {}", output.status));
        anyhow::bail!("rad clone failed: {said}");
    }
    let mut new: Vec<String> = folders_in(dir).difference(&before).cloned().collect();
    Ok(match new.len() {
        1 => dir.join(new.remove(0)),
        _ => dir.to_path_buf(),
    })
}

fn folders_in(dir: &Path) -> HashSet<String> {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                .filter_map(|entry| entry.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default()
}

/// The last line a program printed that has something on it.
fn last_line(bytes: &[u8]) -> Option<String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .map(str::to_string)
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

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("radar-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn rad_is_found_on_the_path() {
        let empty = temp("path-empty");
        let with = temp("path-with");
        std::fs::write(with.join(RAD), "").unwrap();
        let path = std::env::join_paths([&empty, &with]).unwrap();
        assert_eq!(find_in(&path, RAD), Some(with.join(RAD)));
        let path = std::env::join_paths([&empty]).unwrap();
        assert_eq!(find_in(&path, RAD), None);
        std::fs::remove_dir_all(empty).ok();
        std::fs::remove_dir_all(with).ok();
    }

    /// A stand-in for `rad`: a script that does what `body` says.
    fn fake_rad(dir: &Path, unix: &str, windows: &str) -> PathBuf {
        if cfg!(windows) {
            let script = dir.join("rad.cmd");
            std::fs::write(&script, format!("@echo off\r\n{windows}\r\n")).unwrap();
            script
        } else {
            let script = dir.join("rad");
            std::fs::write(&script, format!("#!/bin/sh\n{unix}\n")).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            script
        }
    }

    #[test]
    fn a_clone_reports_the_folder_it_made() {
        let tools = temp("rad-ok-tools");
        let target = temp("rad-ok-target");
        std::fs::create_dir(target.join("already-here")).unwrap();
        let rad = fake_rad(
            &tools,
            "[ \"$1 $2\" = \"clone rad:zr1\" ] && mkdir heartwood",
            "if \"%1 %2\"==\"clone rad:zr1\" mkdir heartwood",
        );
        assert_eq!(
            clone(&rad, "rad:zr1", &target).unwrap(),
            target.join("heartwood")
        );
        std::fs::remove_dir_all(tools).ok();
        std::fs::remove_dir_all(target).ok();
    }

    #[test]
    fn a_failed_clone_says_why() {
        let tools = temp("rad-fail-tools");
        let target = temp("rad-fail-target");
        let rad = fake_rad(
            &tools,
            "echo \"working\"; echo \"no seeds found\" >&2; exit 1",
            "echo working\r\necho no seeds found 1>&2\r\nexit /b 1",
        );
        let error = clone(&rad, "rad:zr1", &target).unwrap_err().to_string();
        assert_eq!(error, "rad clone failed: no seeds found");
        std::fs::remove_dir_all(tools).ok();
        std::fs::remove_dir_all(target).ok();
    }

    #[test]
    fn a_bad_id_is_never_passed_to_rad() {
        let error = clone(Path::new("rad-that-is-never-run"), "--help", Path::new("."));
        assert!(
            error
                .unwrap_err()
                .to_string()
                .starts_with("Not a repository id")
        );
    }
}
