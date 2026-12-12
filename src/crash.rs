// Writes a panic to the log before the process ends, so a window that
// vanished leaves its reason behind: release builds have no console. A small
// marker beside the log lets the next start say once that Radar closed
// unexpectedly.

use std::backtrace::Backtrace;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};

/// The marker's name, in the log's folder.
const MARKER: &str = "crashed";

fn marker_path(log: &Path) -> PathBuf {
    log.with_file_name(MARKER)
}

/// From now on a panic on any thread is written to the log at `log`, with
/// its message, its place and a backtrace, and leaves the marker. Anything
/// the system does with a panic still happens afterwards.
pub fn install(log: PathBuf) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        record(&log, info);
        previous(info);
    }));
}

fn record(log: &Path, info: &PanicHookInfo) {
    let payload = info.payload();
    let message = payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("no message");
    let place = info.location().map_or_else(
        || "an unknown place".to_string(),
        |at| format!("{}:{}:{}", at.file(), at.line(), at.column()),
    );
    let thread = std::thread::current();
    let thread = thread.name().unwrap_or("unnamed");
    let backtrace: String = Backtrace::force_capture()
        .to_string()
        .lines()
        .map(|line| format!("    {line}\n"))
        .collect();
    // Nothing sensible is left to do if the log can't be written.
    let _ = crate::log::append_with(
        log,
        &format!("Radar stopped: a panic on thread '{thread}' at {place}: {message}"),
        &backtrace,
        crate::log::MAX_BYTES,
    );
    let _ = std::fs::write(marker_path(log), place);
}

/// True once after a panic was written to the log at `log`: the marker is
/// removed, so the next start says nothing. False when it can't be removed,
/// so a stuck marker doesn't repeat the message at every start.
pub fn take_marker(log: &Path) -> bool {
    let marker = marker_path(log);
    marker.exists() && std::fs::remove_file(marker).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Set in the child process: where it should write its log.
    const CHILD_LOG: &str = "RADAR_TEST_CRASH_LOG";

    #[test]
    fn a_panic_in_a_child_process_is_written_to_the_log() {
        if let Some(log) = std::env::var_os(CHILD_LOG) {
            // The child: panic on a thread of its own.
            install(PathBuf::from(log));
            let _ = std::thread::Builder::new()
                .name("worker".into())
                .spawn(|| panic!("odd README number {}", 42))
                .unwrap()
                .join();
            return;
        }
        let dir = std::env::temp_dir().join(format!("radar-crash-{}", std::process::id()));
        let log = dir.join("radar.log");
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "crash::tests::a_panic_in_a_child_process_is_written_to_the_log",
                "--exact",
                "--test-threads=1",
            ])
            .env(CHILD_LOG, &log)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let text = std::fs::read_to_string(&log).expect("the panic should be in the log");
        let mut lines = text.lines();
        let first = lines.next().unwrap();
        assert!(first.contains("UTC  Radar stopped"), "{first}");
        assert!(first.contains("thread 'worker'"), "{first}");
        assert!(first.contains("src"), "{first}");
        assert!(first.contains("crash.rs:"), "{first}");
        assert!(first.ends_with("odd README number 42"), "{first}");
        let backtrace: Vec<_> = lines.collect();
        assert!(!backtrace.is_empty(), "no backtrace");
        assert!(backtrace.iter().all(|line| line.starts_with("    ")));
        // The next start says so once.
        assert!(take_marker(&log));
        assert!(!take_marker(&log));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn without_a_panic_there_is_nothing_to_say() {
        let dir = std::env::temp_dir().join(format!("radar-no-crash-{}", std::process::id()));
        assert!(!take_marker(&dir.join("radar.log")));
    }
}
