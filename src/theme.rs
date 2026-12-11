// Colours, fonts and embedded icons.

use std::borrow::Cow;

use gpui::{AssetSource, Hsla, SharedString, rgb, rgba};

use crate::api::Kind;

pub fn bg() -> Hsla {
    rgb(0x0d0d13).into()
}
pub fn sidebar_top() -> Hsla {
    rgb(0x15111d).into()
}
pub fn sidebar_bottom() -> Hsla {
    rgb(0x1d0f1c).into()
}
pub fn list_bg() -> Hsla {
    rgb(0x101017).into()
}
pub fn border() -> Hsla {
    rgba(0xffffff14).into()
}
pub fn hover() -> Hsla {
    rgba(0xffffff0d).into()
}
pub fn selected() -> Hsla {
    rgba(0x7c6cff2e).into()
}
/// Background of selected text.
pub fn selection() -> Hsla {
    rgba(0x7c6cff66).into()
}
pub fn surface() -> Hsla {
    rgba(0xffffff0a).into()
}
pub fn text() -> Hsla {
    rgb(0xececf4).into()
}
pub fn text_dim() -> Hsla {
    rgb(0xa7a9bb).into()
}
pub fn text_faint() -> Hsla {
    rgb(0x6c6e82).into()
}
/// Inline code inside running text.
pub fn code_text() -> Hsla {
    rgb(0xc9b8ff).into()
}

pub fn accent() -> Hsla {
    rgb(0x8b7bff).into()
}
pub fn danger() -> Hsla {
    rgb(0xff6b81).into()
}

pub fn kind_color(kind: Kind) -> Hsla {
    match kind {
        Kind::Repo => rgb(0x35d6a4).into(),
        Kind::Issue => rgb(0xffb454).into(),
        Kind::Patch => rgb(0x8b7bff).into(),
    }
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
    "seed",
    "clock",
    "user",
    "up",
    "down",
    "refresh",
    "alert",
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
}
