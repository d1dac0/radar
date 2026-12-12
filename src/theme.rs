// Colours, fonts and embedded icons.

use std::borrow::Cow;

#[cfg(not(test))]
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{AssetSource, Hsla, SharedString, WindowAppearance, rgb, rgba};

use crate::api::Kind;

/// Every colour of one theme, as `0xRRGGBBAA`.
pub struct Palette {
    pub bg: u32,
    pub sidebar_top: u32,
    pub sidebar_bottom: u32,
    pub list_bg: u32,
    pub border: u32,
    pub hover: u32,
    pub selected: u32,
    /// Background of selected text.
    pub selection: u32,
    pub surface: u32,
    pub toast: u32,
    pub text: u32,
    pub text_dim: u32,
    pub text_faint: u32,
    /// Inline code inside running text.
    pub code_text: u32,
    pub accent: u32,
    pub danger: u32,
    pub repo: u32,
    pub issue: u32,
    pub patch: u32,
}

pub const DARK: Palette = Palette {
    bg: 0x0d0d13ff,
    sidebar_top: 0x15111dff,
    sidebar_bottom: 0x1d0f1cff,
    list_bg: 0x101017ff,
    border: 0xffffff14,
    hover: 0xffffff0d,
    selected: 0x7c6cff2e,
    selection: 0x7c6cff66,
    surface: 0xffffff0a,
    toast: 0x23233aff,
    text: 0xececf4ff,
    text_dim: 0xa7a9bbff,
    text_faint: 0x8e90a6ff,
    code_text: 0xc9b8ffff,
    accent: 0x9d8fffff,
    danger: 0xff6b81ff,
    repo: 0x35d6a4ff,
    issue: 0xffb454ff,
    patch: 0x9d8fffff,
};

pub const LIGHT: Palette = Palette {
    bg: 0xffffffff,
    sidebar_top: 0xf4f2faff,
    sidebar_bottom: 0xf3ecf4ff,
    list_bg: 0xfafafcff,
    border: 0x0000001c,
    hover: 0x0000000d,
    selected: 0x6a58f024,
    selection: 0x6a58f055,
    surface: 0x0000000a,
    toast: 0xffffffff,
    text: 0x1b1b26ff,
    text_dim: 0x4a4c61ff,
    text_faint: 0x5c5e73ff,
    code_text: 0x4b30c4ff,
    accent: 0x4f3bd1ff,
    danger: 0xb3203aff,
    repo: 0x0a6b4dff,
    issue: 0x8a5000ff,
    patch: 0x4f3bd1ff,
};

// The theme in use, and the one picked in the settings. Tests each run on
// their own thread, so there both are per thread, as with the language.
#[cfg(not(test))]
static USE_LIGHT: AtomicBool = AtomicBool::new(false);
#[cfg(not(test))]
static CHOICE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

#[cfg(test)]
thread_local! {
    static USE_LIGHT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static CHOICE: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

fn use_light() -> bool {
    #[cfg(not(test))]
    return USE_LIGHT.load(Ordering::Relaxed);
    #[cfg(test)]
    return USE_LIGHT.with(|light| light.get());
}

fn set_use_light(light: bool) {
    #[cfg(not(test))]
    USE_LIGHT.store(light, Ordering::Relaxed);
    #[cfg(test)]
    USE_LIGHT.with(|cell| cell.set(light));
}

/// The theme in use.
pub fn palette() -> &'static Palette {
    if use_light() { &LIGHT } else { &DARK }
}

/// Which theme to use: the system's, or always light or dark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    System,
    Light,
    Dark,
}

impl Choice {
    pub const ALL: [Choice; 3] = [Choice::System, Choice::Light, Choice::Dark];

    pub fn code(self) -> &'static str {
        match self {
            Choice::System => "system",
            Choice::Light => "light",
            Choice::Dark => "dark",
        }
    }

    pub fn from_code(code: &str) -> Option<Choice> {
        let code = code.trim().to_ascii_lowercase();
        Choice::ALL.into_iter().find(|choice| choice.code() == code)
    }
}

/// The theme picked in the settings.
pub fn choice() -> Choice {
    #[cfg(not(test))]
    let index = CHOICE.load(Ordering::Relaxed);
    #[cfg(test)]
    let index = CHOICE.with(|choice| choice.get());
    Choice::ALL
        .get(usize::from(index))
        .copied()
        .unwrap_or(Choice::System)
}

/// Picks a theme; `follow` then applies it.
pub fn set_choice(choice: Choice) {
    let index = choice as u8;
    #[cfg(not(test))]
    CHOICE.store(index, Ordering::Relaxed);
    #[cfg(test)]
    CHOICE.with(|cell| cell.set(index));
}

/// `RADAR_THEME=light` or `dark`, which wins over the setting.
pub fn env_choice() -> Option<Choice> {
    std::env::var("RADAR_THEME")
        .ok()
        .and_then(|value| Choice::from_code(&value))
        .filter(|choice| *choice != Choice::System)
}

/// Light or dark: `RADAR_THEME`, then the theme picked in the settings,
/// then the system's.
pub fn light_for(env: Option<Choice>, picked: Choice, appearance: WindowAppearance) -> bool {
    match env.unwrap_or(picked) {
        Choice::Light => true,
        Choice::Dark => false,
        Choice::System => matches!(
            appearance,
            WindowAppearance::Light | WindowAppearance::VibrantLight
        ),
    }
}

/// Follows the system's light or dark setting, unless a theme was picked in
/// the settings or `RADAR_THEME` names one.
pub fn follow(appearance: WindowAppearance) {
    set_use_light(light_for(env_choice(), choice(), appearance));
}

/// Where the picked theme is kept.
pub fn setting_path() -> Option<std::path::PathBuf> {
    dirs::config_dir().map(|dir| dir.join("radar").join("theme"))
}

/// The theme kept at `path`; none when the file is missing or unreadable.
pub fn read_setting(path: &std::path::Path) -> Option<Choice> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| Choice::from_code(&text))
}

pub fn save_setting(path: &std::path::Path, choice: Choice) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, choice.code())
}

/// Sets the theme Radar starts with, from the settings.
pub fn init() {
    if let Some(choice) = setting_path().and_then(|path| read_setting(&path)) {
        set_choice(choice);
    }
}

fn color(value: u32) -> Hsla {
    rgba(value).into()
}

pub fn bg() -> Hsla {
    color(palette().bg)
}
pub fn sidebar_top() -> Hsla {
    color(palette().sidebar_top)
}
pub fn sidebar_bottom() -> Hsla {
    color(palette().sidebar_bottom)
}
pub fn list_bg() -> Hsla {
    color(palette().list_bg)
}
pub fn border() -> Hsla {
    color(palette().border)
}
pub fn hover() -> Hsla {
    color(palette().hover)
}
pub fn selected() -> Hsla {
    color(palette().selected)
}
pub fn selection() -> Hsla {
    color(palette().selection)
}
pub fn surface() -> Hsla {
    color(palette().surface)
}
pub fn toast() -> Hsla {
    color(palette().toast)
}
pub fn text() -> Hsla {
    color(palette().text)
}
pub fn text_dim() -> Hsla {
    color(palette().text_dim)
}
pub fn text_faint() -> Hsla {
    color(palette().text_faint)
}
pub fn code_text() -> Hsla {
    color(palette().code_text)
}
pub fn accent() -> Hsla {
    color(palette().accent)
}
pub fn danger() -> Hsla {
    color(palette().danger)
}
/// Initials on an avatar. The avatar colours are the same in both themes.
pub fn avatar_text() -> Hsla {
    color(DARK.bg)
}

pub fn kind_color(kind: Kind) -> Hsla {
    color(match kind {
        Kind::Repo => palette().repo,
        Kind::Issue => palette().issue,
        Kind::Patch => palette().patch,
    })
}

pub fn kind_icon(kind: Kind) -> &'static str {
    match kind {
        Kind::Repo => "icons/repo.svg",
        Kind::Issue => "icons/issue.svg",
        Kind::Patch => "icons/patch.svg",
    }
}

/// A stable avatar colour for a name.
pub fn avatar_color(name: &str) -> Hsla {
    const PALETTE: [u32; 8] = [
        0x7c6cff, 0x35d6a4, 0xff8a5c, 0x4aa8ff, 0xf06acb, 0xe0b341, 0x5cc8e8, 0x9bd65c,
    ];
    let hash = name.bytes().fold(0u32, |acc, byte| {
        acc.wrapping_mul(31).wrapping_add(byte as u32)
    });
    rgb(PALETTE[(hash as usize) % PALETTE.len()]).into()
}

/// Up to two letters for an avatar.
pub fn initials(name: &str) -> String {
    let mut letters = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.chars().next());
    let first = letters.next();
    let second = letters.next();
    match (first, second) {
        (Some(a), Some(b)) => format!("{a}{b}").to_uppercase(),
        // One word: use its first two letters.
        (Some(_), None) => name
            .chars()
            .filter(|c| c.is_alphanumeric())
            .take(2)
            .collect::<String>()
            .to_uppercase(),
        _ => "?".to_string(),
    }
}

pub fn mono_font() -> &'static str {
    if cfg!(target_os = "windows") {
        "Consolas"
    } else if cfg!(target_os = "macos") {
        "Menlo"
    } else {
        "DejaVu Sans Mono"
    }
}

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        fn icon_bytes(path: &str) -> Option<&'static [u8]> {
            match path {
                $(concat!("icons/", $name, ".svg") => Some(include_bytes!(concat!(
                    "../assets/icons/", $name, ".svg"
                )).as_slice()),)*
                _ => None,
            }
        }
    };
}

icons!(
    "search",
    "repo",
    "issue",
    "patch",
    "bookmark",
    "bookmark-filled",
    "external",
    "copy",
    "link",
    "terminal",
    "download",
    "globe",
    "x",
    "seed",
    "clock",
    "user",
    "up",
    "down",
    "refresh",
    "alert",
    "check",
    "settings",
    "sort",
    "star",
    "win-minimize",
    "win-maximize",
    "win-restore",
    "win-close",
);

/// Serves the icons compiled into the binary.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(icon_bytes(path).map(Cow::Borrowed))
    }

    fn list(&self, _path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG relative luminance of an opaque colour.
    fn luminance(rgb: [f64; 3]) -> f64 {
        let channel = |value: f64| {
            let value = value / 255.;
            if value <= 0.03928 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(rgb[0]) + 0.7152 * channel(rgb[1]) + 0.0722 * channel(rgb[2])
    }

    fn channels(value: u32) -> ([f64; 3], f64) {
        let byte = |shift: u32| ((value >> shift) & 0xff) as f64;
        ([byte(24), byte(16), byte(8)], byte(0) / 255.)
    }

    /// A colour laid over an opaque background.
    fn over(top: u32, under: u32) -> [f64; 3] {
        let ((top, alpha), (under, _)) = (channels(top), channels(under));
        [0, 1, 2].map(|ix| top[ix] * alpha + under[ix] * (1. - alpha))
    }

    fn contrast(a: [f64; 3], b: [f64; 3]) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn text_contrast_meets_wcag_aa_in_both_themes() {
        for (name, palette) in [("dark", &DARK), ("light", &LIGHT)] {
            let backgrounds = [
                ("window", over(palette.bg, palette.bg)),
                ("list", over(palette.list_bg, palette.list_bg)),
                (
                    "sidebar top",
                    over(palette.sidebar_top, palette.sidebar_top),
                ),
                (
                    "sidebar bottom",
                    over(palette.sidebar_bottom, palette.sidebar_bottom),
                ),
                ("selected row", over(palette.selected, palette.list_bg)),
                (
                    "selected nav",
                    over(palette.selected, palette.sidebar_bottom),
                ),
                ("surface", over(palette.surface, palette.bg)),
                ("hovered row", over(palette.hover, palette.list_bg)),
            ];
            let texts = [
                ("text", palette.text),
                ("dim text", palette.text_dim),
                ("faint text", palette.text_faint),
                ("link", palette.accent),
                ("error", palette.danger),
                ("code", palette.code_text),
                ("repo", palette.repo),
                ("issue", palette.issue),
                ("patch", palette.patch),
            ];
            for (background_name, background) in backgrounds {
                for (text_name, text) in texts {
                    let ratio = contrast(channels(text).0, background);
                    assert!(
                        ratio >= 4.5,
                        "{name}: {text_name} on {background_name} is {ratio:.2}, below 4.5"
                    );
                }
            }
        }
    }

    #[test]
    fn initials_use_two_words_or_two_letters() {
        assert_eq!(initials("radicle-desktop"), "RD");
        assert_eq!(initials("heartwood"), "HE");
        assert_eq!(initials("x"), "X");
        assert_eq!(initials(""), "?");
    }

    #[test]
    fn every_kind_icon_is_embedded() {
        for kind in Kind::ALL {
            assert!(icon_bytes(kind_icon(kind)).is_some());
        }
    }

    #[test]
    fn the_variable_wins_then_the_picked_theme_then_the_system() {
        let light = WindowAppearance::Light;
        let dark = WindowAppearance::Dark;
        assert!(light_for(None, Choice::System, light));
        assert!(!light_for(None, Choice::System, dark));
        assert!(light_for(None, Choice::Light, dark));
        assert!(!light_for(None, Choice::Dark, light));
        assert!(!light_for(Some(Choice::Dark), Choice::Light, light));
        assert!(light_for(Some(Choice::Light), Choice::Dark, dark));
    }

    #[test]
    fn the_picked_theme_is_kept() {
        let path = std::env::temp_dir()
            .join(format!("radar-theme-{}", std::process::id()))
            .join("theme");
        assert_eq!(read_setting(&path), None);
        save_setting(&path, Choice::Light).unwrap();
        assert_eq!(read_setting(&path), Some(Choice::Light));
        std::fs::write(&path, "purple").unwrap();
        assert_eq!(read_setting(&path), None);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
        assert_eq!(Choice::from_code(" Dark\n"), Some(Choice::Dark));
    }
}
