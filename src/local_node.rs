// Radar and a local Radicle install: what the node already has, read from
// its storage folder, and cloning with the `rad` command.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};

use crate::api::{Cancel, Cancelled};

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

/// The first `name` in the folders of `path`, as a full path: a relative
/// entry such as `.` would otherwise point somewhere else once the clone
/// runs in the folder the user picked.
fn find_in(path: &OsStr, name: &str) -> Option<PathBuf> {
    std::env::split_paths(path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
        .and_then(|found| std::path::absolute(found).ok())
}

/// How long a clone may run before Radar stops it.
pub const CLONE_TIME_LIMIT: Duration = Duration::from_secs(10 * 60);

/// How often a running clone is checked for an end, a cancel or the limit.
const POLL: Duration = Duration::from_millis(50);

/// The error of a clone that ran past its time limit.
#[derive(Debug)]
pub struct TimedOut(pub Duration);

impl std::fmt::Display for TimedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "rad clone was stopped after {} minutes",
            self.0.as_secs() / 60
        )
    }
}

impl std::error::Error for TimedOut {}

/// The clones running now, so they can be ended when Radar quits.
#[derive(Default)]
pub struct Running(Mutex<Vec<Arc<Mutex<Child>>>>);

impl Running {
    /// Ends every clone still running.
    pub fn end_all(&self) {
        let children = self.0.lock().map(|list| list.clone()).unwrap_or_default();
        for child in children {
            if let Ok(mut child) = child.lock() {
                child.kill().ok();
            }
        }
    }

    fn add(&self, child: &Arc<Mutex<Child>>) {
        if let Ok(mut list) = self.0.lock() {
            list.push(child.clone());
        }
    }

    fn remove(&self, child: &Arc<Mutex<Child>>) {
        if let Ok(mut list) = self.0.lock() {
            list.retain(|other| !Arc::ptr_eq(other, child));
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.0.lock().map(|list| list.len()).unwrap_or_default()
    }
}

/// The clones this run of Radar started.
static RUNNING: LazyLock<Running> = LazyLock::new(Running::default);

/// Ends every clone Radar started. Called when Radar quits, so no `rad`
/// keeps running behind a closed window.
pub fn end_all_clones() {
    RUNNING.end_all();
}

/// Runs `rad clone <rid>` in `dir`, directly and without a shell, and returns
/// the folder the clone went into: the one new folder in `dir`, or `dir`.
/// Stops `rad` when `cancel` is set, after `CLONE_TIME_LIMIT`, or when Radar
/// quits.
pub fn clone(rad: &Path, rid: &str, dir: &Path, cancel: &Cancel) -> Result<PathBuf> {
    clone_with(rad, rid, dir, cancel, CLONE_TIME_LIMIT, &RUNNING)
}

fn clone_with(
    rad: &Path,
    rid: &str,
    dir: &Path,
    cancel: &Cancel,
    limit: Duration,
    running: &Running,
) -> Result<PathBuf> {
    anyhow::ensure!(crate::api::is_rid(rid), "Not a repository id: {rid}");
    let before = folders_in(dir);
    let mut command = Command::new(rad);
    command
        .arg("clone")
        .arg(rid)
        .current_dir(dir)
        // Nothing to answer a question with: `rad` fails instead of waiting.
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console window flashes up.
        command.creation_flags(0x0800_0000);
    }
    let started = Instant::now();
    let mut child = command
        .spawn()
        .with_context(|| format!("Could not run {}", rad.display()))?;
    // Read what `rad` prints while it runs, so a full pipe never stalls it.
    let stdout = read_all(child.stdout.take());
    let stderr = read_all(child.stderr.take());
    let child = Arc::new(Mutex::new(child));
    running.add(&child);
    let status = wait(&child, cancel, started + limit);
    running.remove(&child);
    let status = match status {
        Ok(status) => status,
        Err(Stop::Cancelled) => return Err(anyhow::Error::new(Cancelled)),
        Err(Stop::TimedOut) => return Err(anyhow::Error::new(TimedOut(limit))),
        Err(Stop::Failed(error)) => {
            return Err(anyhow::Error::new(error).context("Could not wait for rad clone"));
        }
    };
    // A program `rad` started may still hold the pipes open: wait a little
    // for the output, not for that program.
    let collect = |output: mpsc::Receiver<Vec<u8>>| {
        output
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or_default()
    };
    let (stdout, stderr) = (collect(stdout), collect(stderr));
    if !status.success() {
        let said = last_line(&stderr)
            .or_else(|| last_line(&stdout))
            .unwrap_or_else(|| format!("it ended with {status}"));
        anyhow::bail!("rad clone failed: {said}");
    }
    let mut new: Vec<String> = folders_in(dir).difference(&before).cloned().collect();
    Ok(match new.len() {
        1 => dir.join(new.remove(0)),
        _ => dir.to_path_buf(),
    })
}

/// Why a clone ended before `rad` did.
enum Stop {
    Cancelled,
    TimedOut,
    Failed(std::io::Error),
}

/// Waits for `child` to end. Ends it first when `cancel` is set or the
/// `deadline` passes.
fn wait(
    child: &Mutex<Child>,
    cancel: &Cancel,
    deadline: Instant,
) -> std::result::Result<ExitStatus, Stop> {
    loop {
        {
            let mut child = child
                .lock()
                .map_err(|_| Stop::Failed(std::io::Error::other("the clone's lock broke")))?;
            if let Some(status) = child.try_wait().map_err(Stop::Failed)? {
                return Ok(status);
            }
            let stop = if cancel.is_cancelled() {
                Some(Stop::Cancelled)
            } else if Instant::now() >= deadline {
                Some(Stop::TimedOut)
            } else {
                None
            };
            if let Some(stop) = stop {
                child.kill().ok();
                child.wait().ok();
                return Err(stop);
            }
        }
        std::thread::sleep(POLL);
    }
}

/// Reads a pipe to its end on its own thread; the bytes arrive on the
/// receiver.
fn read_all(pipe: Option<impl Read + Send + 'static>) -> mpsc::Receiver<Vec<u8>> {
    let (send, receive) = mpsc::channel();
    if let Some(mut pipe) = pipe {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            pipe.read_to_end(&mut bytes).ok();
            send.send(bytes).ok();
        });
    }
    receive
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
            clone(&rad, "rad:zr1", &target, &Cancel::default()).unwrap(),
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
        let error = clone(&rad, "rad:zr1", &target, &Cancel::default())
            .unwrap_err()
            .to_string();
        assert_eq!(error, "rad clone failed: no seeds found");
        std::fs::remove_dir_all(tools).ok();
        std::fs::remove_dir_all(target).ok();
    }

    #[test]
    fn rad_found_through_a_relative_folder_gets_a_full_path() {
        // Tests run in the crate's folder; this one is inside its build
        // folder, reached by a relative path.
        let relative =
            PathBuf::from("target").join(format!("radar-path-relative-{}", std::process::id()));
        std::fs::create_dir_all(&relative).unwrap();
        std::fs::write(relative.join(RAD), "").unwrap();
        let path = std::env::join_paths([&relative]).unwrap();
        let found = find_in(&path, RAD).unwrap();
        assert!(found.is_absolute(), "{}", found.display());
        assert!(found.is_file());
        std::fs::remove_dir_all(relative).ok();
    }

    /// A stand-in for `rad` that takes far longer than any test waits.
    fn slow_rad(dir: &Path) -> PathBuf {
        fake_rad(dir, "exec sleep 30", "ping -n 30 127.0.0.1 >nul")
    }

    #[test]
    fn a_clone_can_be_cancelled() {
        let tools = temp("rad-cancel-tools");
        let target = temp("rad-cancel-target");
        let rad = slow_rad(&tools);
        let cancel = Cancel::default();
        let running = Running::default();
        let started = Instant::now();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(300));
                cancel.cancel();
            });
            let error = clone_with(
                &rad,
                "rad:zr1",
                &target,
                &cancel,
                Duration::from_secs(60),
                &running,
            )
            .unwrap_err();
            assert!(crate::api::was_cancelled(&error), "{error:#}");
        });
        assert!(started.elapsed() < Duration::from_secs(10));
        assert_eq!(running.len(), 0);
        std::fs::remove_dir_all(tools).ok();
        std::fs::remove_dir_all(target).ok();
    }

    #[test]
    fn a_clone_stops_at_its_time_limit() {
        let tools = temp("rad-slow-tools");
        let target = temp("rad-slow-target");
        let rad = slow_rad(&tools);
        let running = Running::default();
        let started = Instant::now();
        let error = clone_with(
            &rad,
            "rad:zr1",
            &target,
            &Cancel::default(),
            Duration::from_millis(500),
            &running,
        )
        .unwrap_err();
        assert!(error.is::<TimedOut>(), "{error:#}");
        assert!(started.elapsed() < Duration::from_secs(10));
        assert_eq!(running.len(), 0);
        assert_eq!(
            TimedOut(CLONE_TIME_LIMIT).to_string(),
            "rad clone was stopped after 10 minutes"
        );
        std::fs::remove_dir_all(tools).ok();
        std::fs::remove_dir_all(target).ok();
    }

    #[test]
    fn quitting_ends_a_running_clone() {
        let tools = temp("rad-quit-tools");
        let target = temp("rad-quit-target");
        let rad = slow_rad(&tools);
        let running = Running::default();
        let started = Instant::now();
        std::thread::scope(|scope| {
            let clone = scope.spawn(|| {
                clone_with(
                    &rad,
                    "rad:zr1",
                    &target,
                    &Cancel::default(),
                    Duration::from_secs(60),
                    &running,
                )
            });
            while running.len() == 0 {
                assert!(started.elapsed() < Duration::from_secs(10), "never started");
                std::thread::sleep(Duration::from_millis(10));
            }
            running.end_all();
            assert!(clone.join().unwrap().is_err());
        });
        // Well before the fake `rad` would have ended by itself.
        assert!(started.elapsed() < Duration::from_secs(20));
        assert_eq!(running.len(), 0);
        std::fs::remove_dir_all(tools).ok();
        std::fs::remove_dir_all(target).ok();
    }

    #[test]
    fn a_bad_id_is_never_passed_to_rad() {
        let error = clone(
            Path::new("rad-that-is-never-run"),
            "--help",
            Path::new("."),
            &Cancel::default(),
        );
        assert!(
            error
                .unwrap_err()
                .to_string()
                .starts_with("Not a repository id")
        );
    }
}
