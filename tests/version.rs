// `radar --version` answers and exits before any window opens.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn version_prints_and_exits_without_a_window() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_radar"))
        .arg("--version")
        // Should it open a window after all, it takes no keyboard focus.
        .env("RADAR_BACKGROUND", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let started = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if started.elapsed() > Duration::from_secs(30) {
            child.kill().ok();
            panic!("radar --version was still running after 30 seconds");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{:?}", output.status);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        format!("radar {}\n", env!("CARGO_PKG_VERSION"))
    );
}
