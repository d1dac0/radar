// The languages Radar's own texts come in. Content from the network (titles,
// descriptions, READMEs) and technical details stay as they are.
//
// The texts live in `locales/<code>.json`, compiled into the binary. English
// is the fallback for a missing text. Placeholders are written `{name}`;
// texts that change with a number have `.one` and `.other` forms.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    Zh,
    Es,
    Fr,
    Pt,
}

impl Lang {
    pub const ALL: [Lang; 5] = [Lang::En, Lang::Zh, Lang::Es, Lang::Fr, Lang::Pt];

    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Zh => "zh",
            Lang::Es => "es",
            Lang::Fr => "fr",
            Lang::Pt => "pt",
        }
    }

    /// The language's name in that language, as the picker shows it.
    pub fn name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Zh => "中文",
            Lang::Es => "Español",
            Lang::Fr => "Français",
            Lang::Pt => "Português",
        }
    }

    /// The language of a tag such as `zh-CN`, `es_MX.UTF-8` or `pt-BR`.
    pub fn from_tag(tag: &str) -> Option<Lang> {
        let primary = tag
            .split(['-', '_', '.', '@'])
            .next()?
            .trim()
            .to_ascii_lowercase();
        Lang::ALL.into_iter().find(|lang| lang.code() == primary)
    }

    fn index(self) -> usize {
        self as usize
    }

    fn from_index(index: u8) -> Lang {
        Lang::ALL
            .get(usize::from(index))
            .copied()
            .unwrap_or(Lang::En)
    }

    /// Whether `n` takes the singular form.
    fn is_one(self, n: u64) -> bool {
        match self {
            Lang::Zh => false,
            Lang::Fr => n <= 1,
            Lang::En | Lang::Es | Lang::Pt => n == 1,
        }
    }
}

const SOURCES: [&str; 5] = [
    include_str!("../locales/en.json"),
    include_str!("../locales/zh.json"),
    include_str!("../locales/es.json"),
    include_str!("../locales/fr.json"),
    include_str!("../locales/pt.json"),
];

static TABLES: LazyLock<Vec<HashMap<String, String>>> = LazyLock::new(|| {
    SOURCES
        .iter()
        .map(|source| serde_json::from_str(source).unwrap_or_default())
        .collect()
});

// The language in use. Tests each run on their own thread, so there it is per
// thread and one test switching language can't change another's.
#[cfg(not(test))]
static CURRENT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

#[cfg(test)]
thread_local! {
    static CURRENT: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

pub fn current() -> Lang {
    #[cfg(not(test))]
    let index = CURRENT.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(test)]
    let index = CURRENT.with(|current| current.get());
    Lang::from_index(index)
}

pub fn set(lang: Lang) {
    let index = lang.index() as u8;
    #[cfg(not(test))]
    CURRENT.store(index, std::sync::atomic::Ordering::Relaxed);
    #[cfg(test)]
    CURRENT.with(|current| current.set(index));
}

/// The text for `key` in the current language, English when it has none.
pub fn text(key: &str) -> String {
    let tables = &*TABLES;
    tables[current().index()]
        .get(key)
        .or_else(|| tables[Lang::En.index()].get(key))
        .cloned()
        .unwrap_or_else(|| key.to_string())
}

/// `text`, borrowed from the compiled-in tables, for places that hand out a
/// `&str` with no owner of their own.
pub fn text_static(key: &'static str) -> &'static str {
    let tables: &'static [HashMap<String, String>] = &TABLES;
    tables[current().index()]
        .get(key)
        .or_else(|| tables[Lang::En.index()].get(key))
        .map_or(key, String::as_str)
}

/// The form of `key` for the number `n`: `key.one` or `key.other`.
pub fn text_n(key: &str, n: u64) -> String {
    let form = if current().is_one(n) { "one" } else { "other" };
    text(&format!("{key}.{form}"))
}

/// Puts each value in place of its `{name}`.
pub fn fill(mut text: String, values: &[(&str, String)]) -> String {
    for (name, value) in values {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

/// `t!("key")`, or `t!("key", name = value, ...)` to fill placeholders.
macro_rules! t {
    ($key:literal) => {
        $crate::i18n::text($key)
    };
    ($key:literal, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::i18n::fill(
            $crate::i18n::text($key),
            &[$((stringify!($name), $value.to_string())),+],
        )
    };
}

/// `tn!("key", n)`: the singular or plural form, with `{n}` filled in.
macro_rules! tn {
    ($key:literal, $n:expr $(, $name:ident = $value:expr)* $(,)?) => {{
        let n: u64 = $n as u64;
        $crate::i18n::fill(
            $crate::i18n::text_n($key, n),
            &[("n", n.to_string()) $(, (stringify!($name), $value.to_string()))*],
        )
    }};
}

pub(crate) use {t, tn};

/// Where the chosen language is kept.
pub fn setting_path() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("radar").join("language"))
}

/// The language to start in: `RADAR_LANG`, then the one picked in Radar,
/// then the system's, then English.
pub fn choose(env: Option<&str>, saved: Option<&str>, system: Option<&str>) -> Lang {
    [env, saved, system]
        .into_iter()
        .flatten()
        .find_map(Lang::from_tag)
        .unwrap_or(Lang::En)
}

pub fn read_setting(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_string())
}

pub fn save_setting(path: &Path, lang: Lang) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, lang.code())
}

/// The language `RADAR_LANG` names, which wins over the one picked in Radar
/// at each start.
pub fn env_lang() -> Option<Lang> {
    std::env::var("RADAR_LANG")
        .ok()
        .and_then(|tag| Lang::from_tag(&tag))
}

/// Sets the language Radar starts in.
pub fn init() {
    let env = std::env::var("RADAR_LANG").ok();
    let saved = setting_path().and_then(|path| read_setting(&path));
    let system = sys_locale::get_locale();
    set(choose(env.as_deref(), saved.as_deref(), system.as_deref()));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placeholders(text: &str) -> Vec<String> {
        let mut names: Vec<String> = text
            .split('{')
            .skip(1)
            .filter_map(|rest| rest.split_once('}').map(|(name, _)| name.to_string()))
            .collect();
        names.sort();
        names
    }

    #[test]
    fn every_language_has_every_text_with_the_same_placeholders() {
        let english = &TABLES[Lang::En.index()];
        assert!(english.len() > 100, "en.json did not load");
        for lang in Lang::ALL {
            let table = &TABLES[lang.index()];
            let mut missing: Vec<_> = english.keys().filter(|k| !table.contains_key(*k)).collect();
            let mut extra: Vec<_> = table.keys().filter(|k| !english.contains_key(*k)).collect();
            missing.sort();
            extra.sort();
            assert!(missing.is_empty(), "{} lacks {missing:?}", lang.code());
            assert!(extra.is_empty(), "{} has unknown {extra:?}", lang.code());
            for (key, text) in table {
                assert_eq!(
                    placeholders(text),
                    placeholders(&english[key]),
                    "{} {key}",
                    lang.code()
                );
                assert!(!text.trim().is_empty(), "{} {key} is empty", lang.code());
            }
        }
    }

    #[test]
    fn every_key_the_code_uses_exists() {
        let english = &TABLES[Lang::En.index()];
        let sources = [
            include_str!("app.rs"),
            include_str!("api.rs"),
            include_str!("markdown.rs"),
            include_str!("selectable_text.rs"),
            include_str!("main.rs"),
        ];
        let mut unknown = Vec::new();
        for source in sources {
            for macro_name in ["t!(\"", "tn!(\""] {
                // Only the macro itself: not `format!(` or `print!(`.
                let starts = source.match_indices(macro_name).filter(|(at, _)| {
                    !source[..*at]
                        .chars()
                        .next_back()
                        .is_some_and(|c| c.is_alphanumeric() || c == '_')
                });
                for (at, _) in starts {
                    let part = &source[at + macro_name.len()..];
                    let key = part.split('"').next().unwrap_or_default();
                    let known = english.contains_key(key)
                        || (english.contains_key(&format!("{key}.one"))
                            && english.contains_key(&format!("{key}.other")));
                    if !known {
                        unknown.push(key.to_string());
                    }
                }
            }
        }
        assert!(unknown.is_empty(), "not in en.json: {unknown:?}");
    }

    #[test]
    fn texts_follow_the_language_and_fall_back_to_english() {
        set(Lang::Es);
        assert_eq!(t!("action.save"), "Guardar");
        assert_eq!(t!("clone.done", path = "C:\\x"), "Clonado en C:\\x");
        assert_eq!(text("no.such.key"), "no.such.key");
        set(Lang::En);
        assert_eq!(t!("action.save"), "Save");
    }

    #[test]
    fn numbers_take_the_right_form() {
        set(Lang::En);
        assert_eq!(tn!("time.days", 1), "1 day ago");
        assert_eq!(tn!("time.days", 3), "3 days ago");
        set(Lang::Fr);
        assert_eq!(tn!("time.years", 0), "il y a 0 an");
        assert_eq!(tn!("time.years", 2), "il y a 2 ans");
        set(Lang::Zh);
        assert_eq!(tn!("time.weeks", 1), "1 周前");
        set(Lang::En);
    }

    #[test]
    fn the_language_comes_from_the_variable_then_the_setting_then_the_system() {
        assert_eq!(choose(Some("fr"), Some("es"), Some("zh-CN")), Lang::Fr);
        assert_eq!(choose(None, Some("es"), Some("zh-CN")), Lang::Es);
        assert_eq!(choose(None, None, Some("zh-Hans-CN")), Lang::Zh);
        assert_eq!(choose(None, None, Some("pt_BR.UTF-8")), Lang::Pt);
        assert_eq!(choose(Some("klingon"), None, Some("de-DE")), Lang::En);
        assert_eq!(choose(None, None, None), Lang::En);
    }

    #[test]
    fn the_picked_language_is_kept() {
        let path = std::env::temp_dir()
            .join(format!("radar-language-{}", std::process::id()))
            .join("language");
        save_setting(&path, Lang::Pt).unwrap();
        assert_eq!(read_setting(&path).as_deref(), Some("pt"));
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    /// Words docs/glossary/fr.md and pt.md set aside, so one doesn't creep
    /// back in beside the word the glossary picked.
    #[test]
    fn french_and_portuguese_follow_their_glossary() {
        let retired = [
            (Lang::Fr, &["correctif", "semé", "source", "réglage"][..]),
            (Lang::Pt, &["semente", "busca", "registro"][..]),
        ];
        for (lang, words) in retired {
            for (key, text) in &TABLES[lang.index()] {
                let text = text.to_lowercase();
                for word in words {
                    assert!(
                        !text.contains(word),
                        "{} {key} says \"{word}\", which the glossary replaced",
                        lang.code()
                    );
                }
            }
        }
        set(Lang::Fr);
        assert_eq!(tn!("row.seeds", 3), "3 seeds");
        assert_eq!(t!("kind.patches"), "Patchs");
        set(Lang::Pt);
        assert_eq!(tn!("row.seeds", 1), "1 seed");
        assert_eq!(t!("nav.search"), "Pesquisa");
        set(Lang::En);
    }
}
