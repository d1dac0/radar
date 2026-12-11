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
    pub fn load(path: &Path) -> Option<Self> {
        serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(path, serde_json::to_string_pretty(self)?)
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
        assert_eq!(SavedWindow::load(&path), Some(window));
        std::fs::remove_file(&path).ok();
        assert_eq!(SavedWindow::load(&path), None);
        assert_eq!(window.bounds().size, size(px(MIN_WIDTH), px(MIN_HEIGHT)));
        assert!(matches!(window.window_bounds(), WindowBounds::Maximized(_)));
        assert_eq!(
            SavedWindow::from_window(WindowBounds::Windowed(saved(5., 6.).bounds())),
            saved(5., 6.)
        );
    }
}
