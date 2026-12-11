// Remembers where the window was, so it reopens there.

use std::path::{Path, PathBuf};

use gpui::{Bounds, Pixels, WindowBounds, point, px, size};
use serde::{Deserialize, Serialize};

/// The window's place on screen, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedWindow {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub maximized: bool,
}

/// At least this much of the window must be on a screen to count as visible.
const MIN_VISIBLE: f32 = 120.;
/// The smallest window Radar opens with, whatever was saved.
pub const MIN_WIDTH: f32 = 960.;
pub const MIN_HEIGHT: f32 = 560.;

pub fn path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("radar").join("window.json"))
}

impl SavedWindow {
    /// The saved place, or `None` when nothing was saved yet. A file that
    /// can't be read or isn't valid is an error, so it can be reported.
    pub fn load(path: &Path) -> std::io::Result<Option<Self>> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        Ok(Some(serde_json::from_str(&text)?))
    }

    /// Writes a temporary file beside the target and renames it over the
    /// target, so a save cut short leaves the last good file in place.
    /// Saves, and reports a failure to `log`.
    pub fn save_or_log(&self, path: &Path, log: &dyn Fn(String)) {
        if let Err(error) = self.save(path) {
            log(format!(
                "Could not save the window's place to {}: {error}",
                path.display()
            ));
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        use std::io::Write;
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let mut temporary = path.as_os_str().to_owned();
        temporary.push(".tmp");
        let temporary = PathBuf::from(temporary);
        let written = (|| {
            let mut file = std::fs::File::create(&temporary)?;
            file.write_all(serde_json::to_string_pretty(self)?.as_bytes())?;
            file.sync_all()?;
            std::fs::rename(&temporary, path)
        })();
        if written.is_err() {
            std::fs::remove_file(&temporary).ok();
        }
        written
    }

    /// From what the window reports. Full screen is saved as a plain window.
    pub fn from_window(bounds: WindowBounds) -> Self {
        let (bounds, maximized) = match bounds {
            WindowBounds::Windowed(bounds) => (bounds, false),
            WindowBounds::Maximized(bounds) => (bounds, true),
            WindowBounds::Fullscreen(bounds) => (bounds, false),
        };
        Self {
            x: bounds.origin.x.into(),
            y: bounds.origin.y.into(),
            width: bounds.size.width.into(),
            height: bounds.size.height.into(),
            maximized,
        }
    }

    pub fn bounds(&self) -> Bounds<Pixels> {
        Bounds::new(
            point(px(self.x), px(self.y)),
            size(
                px(self.width.max(MIN_WIDTH)),
                px(self.height.max(MIN_HEIGHT)),
            ),
        )
    }

    pub fn window_bounds(&self) -> WindowBounds {
        if self.maximized {
            WindowBounds::Maximized(self.bounds())
        } else {
            WindowBounds::Windowed(self.bounds())
        }
    }

    /// True when enough of the window, including part of its title bar, is on
    /// one of the screens. A position on a screen that was unplugged fails.
    pub fn is_visible_on(&self, screens: &[Bounds<Pixels>]) -> bool {
        if !(self.width.is_finite()
            && self.height.is_finite()
            && self.x.is_finite()
            && self.y.is_finite())
        {
            return false;
        }
        let bounds = self.bounds();
        screens.iter().any(|screen| {
            let left = f32::from(bounds.left()).max(screen.left().into());
            let right = f32::from(bounds.right()).min(screen.right().into());
            let top = f32::from(bounds.top());
            right - left >= MIN_VISIBLE
                && top >= f32::from(screen.top()) - 1.
                && top <= f32::from(screen.bottom()) - MIN_VISIBLE
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    fn saved(x: f32, y: f32) -> SavedWindow {
        SavedWindow {
            x,
            y,
            width: 1200.,
            height: 800.,
            maximized: false,
        }
    }

    #[test]
    fn a_window_on_a_connected_screen_is_restored() {
        let screens = [
            screen(0., 0., 1920., 1080.),
            screen(1920., 0., 1920., 1080.),
        ];
        assert!(saved(100., 80.).is_visible_on(&screens));
        assert!(saved(2500., 200.).is_visible_on(&screens));
        // Hanging off the right edge, but still reachable.
        assert!(saved(3700., 200.).is_visible_on(&screens));
    }

    #[test]
    fn a_window_on_an_unplugged_screen_is_ignored() {
        let one_screen = [screen(0., 0., 1920., 1080.)];
        assert!(!saved(2500., 200.).is_visible_on(&one_screen));
        // Title bar above the top or below the bottom can't be grabbed.
        assert!(!saved(100., -400.).is_visible_on(&one_screen));
        assert!(!saved(100., 1060.).is_visible_on(&one_screen));
        assert!(!saved(f32::NAN, 0.).is_visible_on(&one_screen));
        assert!(!saved(100., 80.).is_visible_on(&[]));
    }

    #[test]
    fn it_survives_a_round_trip_and_keeps_the_minimum_size() {
        let path = std::env::temp_dir().join(format!("radar-window-{}.json", std::process::id()));
        let window = SavedWindow {
            x: 10.,
            y: 20.,
            width: 300.,
            height: 200.,
            maximized: true,
        };
        window.save(&path).unwrap();
        assert_eq!(SavedWindow::load(&path).unwrap(), Some(window));
        std::fs::remove_file(&path).ok();
        assert_eq!(SavedWindow::load(&path).unwrap(), None);
        assert_eq!(window.bounds().size, size(px(MIN_WIDTH), px(MIN_HEIGHT)));
        assert!(matches!(window.window_bounds(), WindowBounds::Maximized(_)));
        assert_eq!(
            SavedWindow::from_window(WindowBounds::Windowed(saved(5., 6.).bounds())),
            saved(5., 6.)
        );
    }

    fn temp_folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("radar-window-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&folder).ok();
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn a_damaged_file_is_an_error_not_a_missing_one() {
        let folder = temp_folder("damaged");
        let path = folder.join("window.json");
        assert_eq!(SavedWindow::load(&path).unwrap(), None);
        std::fs::write(&path, "{ \"x\": 1").unwrap();
        assert!(SavedWindow::load(&path).is_err());
        std::fs::remove_dir_all(&folder).ok();
    }

    #[test]
    fn a_failed_save_leaves_the_last_good_file() {
        let folder = temp_folder("failed-save");
        let path = folder.join("window.json");
        saved(1., 2.).save(&path).unwrap();
        // Something in the way of the temporary file makes the save fail
        // before the target is touched.
        std::fs::create_dir(folder.join("window.json.tmp")).unwrap();
        assert!(saved(3., 4.).save(&path).is_err());
        assert_eq!(SavedWindow::load(&path).unwrap(), Some(saved(1., 2.)));
        std::fs::remove_dir_all(&folder).ok();
    }

    #[test]
    fn a_failed_save_is_logged() {
        // A folder where the file should be makes the save fail.
        let path =
            std::env::temp_dir().join(format!("radar-window-blocked-{}", std::process::id()));
        std::fs::create_dir_all(path.join("inside")).unwrap();
        let logged = std::sync::Mutex::new(Vec::new());
        let saved = SavedWindow {
            x: 10.0,
            y: 10.0,
            width: 1200.0,
            height: 800.0,
            maximized: false,
        };
        saved.save_or_log(&path, &|line| logged.lock().unwrap().push(line));
        let logged = logged.into_inner().unwrap();
        assert_eq!(logged.len(), 1);
        assert!(
            logged[0].starts_with("Could not save the window's place"),
            "{}",
            logged[0]
        );
        std::fs::remove_dir_all(path).ok();
    }
}
