// Whether to keep motion to a minimum: no pulsing placeholders and no
// gliding scroll. `RADAR_REDUCE_MOTION=on` asks for it, `off` refuses it,
// and otherwise Radar follows the system where it can read the setting
// (Windows: Settings, Accessibility, Visual effects, Animation effects).

/// Less motion, from the variable's value and the system's setting (`None`
/// where it can't be read).
pub fn reduce(env: Option<&str>, system: Option<bool>) -> bool {
    match env.map(|value| value.trim().to_lowercase()).as_deref() {
        Some("on" | "1" | "true" | "yes") => true,
        Some("off" | "0" | "false" | "no") => false,
        _ => system.unwrap_or(false),
    }
}

/// Whether Radar keeps motion to a minimum on this run.
pub fn reduced() -> bool {
    reduce(
        std::env::var("RADAR_REDUCE_MOTION").ok().as_deref(),
        system_reduces_motion(),
    )
}

/// True when Windows' animation effects are turned off.
#[cfg(windows)]
fn system_reduces_motion() -> Option<bool> {
    use std::ffi::c_void;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn SystemParametersInfoW(action: u32, param: u32, value: *mut c_void, ini: u32) -> i32;
    }
    // Whether Windows animates inside windows.
    const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;

    let mut animates: i32 = 1;
    // SAFETY: with this action the call writes one BOOL to `animates` and
    // changes nothing else.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut animates as *mut i32).cast(),
            0,
        )
    };
    (ok != 0).then_some(animates == 0)
}

/// gpui doesn't report the setting on macOS or Linux.
#[cfg(not(windows))]
fn system_reduces_motion() -> Option<bool> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variable_wins_then_the_system() {
        assert!(reduce(Some("on"), Some(false)));
        assert!(reduce(Some(" ON "), None));
        assert!(!reduce(Some("off"), Some(true)));
        assert!(reduce(None, Some(true)));
        assert!(!reduce(None, Some(false)));
        assert!(!reduce(None, None));
        assert!(reduce(Some("maybe"), Some(true)));
    }

    #[test]
    fn reading_the_system_setting_does_not_fail() {
        let setting = system_reduces_motion();
        if cfg!(windows) {
            assert!(setting.is_some());
        }
    }
}
