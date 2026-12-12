// What Radar answers on the command line without opening a window:
// `--version` and `--help`.

use std::io::Write;

/// The text to print for these arguments, or `None` to open the window.
/// Only the first argument counts; anything else is a search.
pub fn answer(args: &[String]) -> Option<String> {
    match args.first().map(String::as_str) {
        Some("--version" | "-V") => Some(version()),
        Some("--help" | "-h") => Some(help()),
        _ => None,
    }
}

fn version() -> String {
    format!("radar {}\n", env!("CARGO_PKG_VERSION"))
}

fn help() -> String {
    format!(
        "Radar {}: search the Radicle network.\n\
         \n\
         Usage: radar [SEARCH]\n\
         \n\
         \x20 radar heartwood  Opens with that search already running\n\
         \x20 -V, --version    Prints the version and exits\n\
         \x20 -h, --help       Prints this help and exits\n",
        env!("CARGO_PKG_VERSION")
    )
}

/// Prints `text` where the user can see it. A Windows release build has no
/// console of its own, so it borrows the one it was started from.
pub fn print(text: &str) {
    let mut out = console();
    out.write_all(text.as_bytes()).ok();
    out.flush().ok();
}

#[cfg(not(windows))]
fn console() -> Box<dyn Write> {
    Box::new(std::io::stdout())
}

#[cfg(windows)]
fn console() -> Box<dyn Write> {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(which: u32) -> *mut c_void;
        fn AttachConsole(process: u32) -> i32;
    }
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;

    // Output sent to a file or a pipe already has somewhere to go.
    // SAFETY: GetStdHandle only reads the process's standard handle.
    let handle = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
    if handle.is_null() || handle as isize == -1 {
        // SAFETY: AttachConsole takes a process id and changes nothing else
        // when it fails.
        if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) } != 0
            && let Ok(console) = std::fs::OpenOptions::new().write(true).open("CONOUT$")
        {
            return Box::new(console);
        }
    }
    Box::new(std::io::stdout())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| arg.to_string()).collect()
    }

    #[test]
    fn version_prints_the_crate_version() {
        let expected = format!("radar {}\n", env!("CARGO_PKG_VERSION"));
        assert_eq!(answer(&args(&["--version"])), Some(expected.clone()));
        assert_eq!(answer(&args(&["-V"])), Some(expected));
    }

    #[test]
    fn help_names_the_options() {
        let help = answer(&args(&["--help"])).unwrap();
        assert!(help.starts_with("Radar "));
        assert!(help.contains("--version") && help.contains("--help"));
        assert_eq!(answer(&args(&["-h"])), Some(help));
    }

    #[test]
    fn anything_else_opens_the_window() {
        assert_eq!(answer(&[]), None);
        assert_eq!(answer(&args(&["heartwood"])), None);
        assert_eq!(answer(&args(&["heartwood", "--version"])), None);
        assert_eq!(answer(&args(&["--verbose"])), None);
    }
}
