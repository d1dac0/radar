// A small log of warnings and errors, so there is something to look at after
// a problem: release builds on Windows have no console. Debug builds also
// print to the terminal. Tests write nothing to disk: they can read what
// was logged with `captured`.

use std::io::Write;
use std::path::{Path, PathBuf};

/// The log is started again from empty once it passes this size, keeping one
/// older copy as `radar.log.1`.
pub const MAX_BYTES: u64 = 1024 * 1024;

/// `radar/radar.log` in the system's local data folder.
#[cfg_attr(test, allow(dead_code))]
pub fn path() -> Option<PathBuf> {
    dirs::data_local_dir().map(|dir| dir.join("radar").join("radar.log"))
}

/// Records a warning or error. The line is written by a thread of its own,
/// so the interface never waits for the disk.
pub fn error(message: impl AsRef<str>) {
    let message = message.as_ref();
    if cfg!(debug_assertions) {
        eprintln!("{message}");
    }
    #[cfg(test)]
    if let Ok(mut lines) = CAPTURED.lock() {
        lines.push(message.to_string());
    }
    #[cfg(not(test))]
    {
        static WRITER: std::sync::OnceLock<Option<Writer>> = std::sync::OnceLock::new();
        let writer = WRITER.get_or_init(|| {
            let path = path()?;
            // Nothing sensible is left to do if the log itself can't be
            // written.
            Writer::start(move |line| {
                let _ = append(&path, line, MAX_BYTES);
            })
        });
        if let Some(writer) = writer {
            writer.send(message);
        }
    }
}

/// Hands lines to a thread that writes them, in order, one at a time.
pub struct Writer {
    lines: std::sync::Mutex<std::sync::mpsc::Sender<String>>,
}

impl Writer {
    /// Starts the thread, which calls `write` for each line. `None` if the
    /// thread can't be started.
    pub fn start(mut write: impl FnMut(&str) + Send + 'static) -> Option<Self> {
        let (lines, queue) = std::sync::mpsc::channel::<String>();
        std::thread::Builder::new()
            .name("log".into())
            .spawn(move || {
                for line in queue {
                    write(&line);
                }
            })
            .ok()?;
        Some(Writer {
            lines: std::sync::Mutex::new(lines),
        })
    }

    /// Queues a line and returns at once.
    pub fn send(&self, line: &str) {
        if let Ok(lines) = self.lines.lock() {
            let _ = lines.send(line.to_string());
        }
    }
}

#[cfg(test)]
static CAPTURED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Every message logged so far by any test in this process.
#[cfg(test)]
pub fn captured() -> Vec<String> {
    CAPTURED
        .lock()
        .map(|lines| lines.clone())
        .unwrap_or_default()
}

/// Seconds since 1970, then the message on one line.
fn line(message: &str) -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let (days, rest) = (secs / 86_400, secs % 86_400);
    let (year, month, day) = civil_from_days(days as i64);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} UTC  {}\n",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60,
        message.replace(['\r', '\n'], " ")
    )
}

/// Year, month and day of a count of days since 1970-01-01 (Howard Hinnant's
/// algorithm).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// Adds one line to the log at `path`, moving a full log aside first.
pub fn append(path: &Path, message: &str, max_bytes: u64) -> std::io::Result<()> {
    append_with(path, message, "", max_bytes)
}

/// Adds one dated line, then `more` as it is (each of its lines should be
/// indented), to the log at `path`, moving a full log aside first.
pub fn append_with(path: &Path, message: &str, more: &str, max_bytes: u64) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if std::fs::metadata(path).is_ok_and(|meta| meta.len() >= max_bytes) {
        let mut old = path.as_os_str().to_owned();
        old.push(".1");
        std::fs::rename(path, PathBuf::from(old))?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all((line(message) + more).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_log(name: &str) -> PathBuf {
        std::env::temp_dir()
            .join(format!("radar-log-{}-{name}", std::process::id()))
            .join("radar.log")
    }

    #[test]
    fn lines_are_added_with_a_date_and_kept_on_one_line() {
        let path = temp_log("lines");
        append(&path, "first", MAX_BYTES).unwrap();
        append(&path, "second\nwith a break", MAX_BYTES).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].ends_with("UTC  first"), "{}", lines[0]);
        assert!(lines[1].ends_with("second with a break"));
        assert_eq!(&lines[0][4..5], "-");
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn a_full_log_is_moved_aside_and_only_one_old_copy_is_kept() {
        let path = temp_log("rotate");
        let old = path.with_file_name("radar.log.1");
        append(&path, &"x".repeat(80), 100).unwrap();
        append(&path, "after the first move", 100).unwrap();
        assert!(old.exists());
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("after the first move")
        );
        append(&path, &"y".repeat(80), 100).unwrap();
        append(&path, "after the second move", 100).unwrap();
        assert!(
            std::fs::read_to_string(&old)
                .unwrap()
                .contains("after the first move")
        );
        assert!(std::fs::metadata(&path).unwrap().len() < 200);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn lines_are_written_by_another_thread_in_order() {
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let (written, read) = std::sync::mpsc::channel::<String>();
        let writer = Writer::start(move |line| {
            // The disk is slow: the first write waits to be let through.
            if line == "first" {
                wait.recv().unwrap();
            }
            written.send(line.to_string()).unwrap();
        })
        .unwrap();
        // Sending returns while the write is still held up.
        writer.send("first");
        writer.send("second");
        assert!(
            read.recv_timeout(std::time::Duration::from_millis(50))
                .is_err()
        );
        release.send(()).unwrap();
        let timeout = std::time::Duration::from_secs(5);
        assert_eq!(read.recv_timeout(timeout).unwrap(), "first");
        assert_eq!(read.recv_timeout(timeout).unwrap(), "second");
    }

    #[test]
    fn dates_are_right() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_433), (2025, 12, 11));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
    }
}
