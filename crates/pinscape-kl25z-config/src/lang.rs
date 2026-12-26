//! The language of the window. The code has the English texts; a file in
//! `lang` has another language's text for each. What a file doesn't have
//! is shown in English.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::LazyLock;

use pinscape_kl25z_core::text::Text;

/// Code, name and file. To add a language, translate a copy of
/// `lang/en.json` and add it here.
const FILES: &[(&str, &str, &str)] = &[
    ("en", "English", "{}"),
    ("fr", "Français", include_str!("../lang/fr.json")),
];

#[derive(Debug)]
pub struct Language {
    pub code: &'static str,
    /// In the language itself.
    pub name: &'static str,
    texts: HashMap<String, String>,
}

static LANGUAGES: LazyLock<Vec<Language>> = LazyLock::new(|| {
    let read = |&(code, name, file): &(&'static str, &'static str, &str)| Language {
        code,
        name,
        // The tests read the same files, so this doesn't fail.
        texts: serde_json::from_str(file).unwrap_or_else(|e| {
            log::error!("the texts of the language {code} can't be read: {e}");
            HashMap::new()
        }),
    };
    let all = FILES.iter().map(read);
    #[cfg(test)]
    let all = all.chain([tests::marked()]);
    all.collect()
});

/// All languages, English first.
pub fn all() -> &'static [Language] {
    &LANGUAGES
}

pub fn find(code: &str) -> Option<&'static Language> {
    all().iter().find(|l| l.code.eq_ignore_ascii_case(code))
}

/// The first of the user's languages that there is.
fn preferred(wanted: impl IntoIterator<Item = String>) -> Option<&'static Language> {
    wanted.into_iter().find_map(|locale| {
        // As in fr-BE, or fr_BE.UTF-8.
        let code = locale.split(['.', '@']).next()?.replace('_', "-");
        find(&code).or_else(|| find(code.split('-').next()?))
    })
}

/// The language of the system, or `None` when it is not one of these.
pub fn of_system() -> Option<&'static Language> {
    preferred(sys_locale::get_locales())
}

thread_local! {
    /// What `tr` translates to. The window is drawn on one thread.
    static CURRENT: Cell<Option<&'static Language>> = const { Cell::new(None) };
}

/// Sets the language of this thread; `None` is English.
pub fn speak(language: Option<&'static Language>) {
    CURRENT.set(language);
}

/// A text in the current language.
pub fn tr(words: &'static str) -> &'static str {
    let translated = CURRENT.get().and_then(|l| l.texts.get(words));
    translated.map_or(words, String::as_str)
}

/// A text with values in it, in the current language.
pub fn show(text: &Text) -> String {
    text.show(&tr)
}

/// `say!` in the current language.
#[macro_export]
macro_rules! tr {
    ($($text:tt)*) => { $crate::lang::show(&pinscape_kl25z_core::say!($($text)*)) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinscape_kl25z_core::fields::{FIELDS, Kind};
    use pinscape_kl25z_core::names::{KEYS, MEDIA_KEYS};
    use pinscape_kl25z_core::pins::PINS;
    use pinscape_kl25z_core::settings::BOARDS;
    use std::collections::BTreeSet;
    use std::path::Path;

    const TEMPLATE: &str = include_str!("../lang/en.json");

    /// Every text with a mark around it, to see which ones are not
    /// translated.
    pub fn marked() -> Language {
        let texts: HashMap<String, String> = serde_json::from_str(TEMPLATE).unwrap_or_default();
        Language {
            code: "xx",
            name: "Test",
            texts: texts
                .into_keys()
                .map(|k| (k.clone(), format!("«{k}»")))
                .collect(),
        }
    }

    /// The text of a string literal at the start of some source.
    fn literal(source: &str) -> Option<String> {
        let mut chars = source.trim_start().strip_prefix('"')?.chars();
        let mut text = String::new();
        loop {
            match chars.next()? {
                '"' => return Some(text),
                '\\' => match chars.next()? {
                    '\n' => {
                        let rest = chars.as_str().trim_start();
                        chars = rest.chars();
                    }
                    'n' => text.push('\n'),
                    c => text.push(c),
                },
                c => text.push(c),
            }
        }
    }

    fn sources(folder: &Path, out: &mut Vec<String>) {
        let mut paths: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        paths.sort();
        for path in paths {
            if path.is_dir() {
                sources(&path, out);
            } else if path.file_name().is_some_and(|n| n != "tests.rs") {
                let text = std::fs::read_to_string(path).unwrap();
                let code = text.split("#[cfg(test)]\nmod tests {").next().unwrap();
                // Without comments, which may show how it is used.
                let lines = code.lines().filter(|l| !l.trim_start().starts_with("//"));
                out.push(lines.collect::<Vec<_>>().join("\n"));
            }
        }
    }

    /// Everything there is to translate, in the order of the code.
    fn wanted() -> Vec<String> {
        let mut texts = Vec::new();
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut code = Vec::new();
        sources(&here.join("src/app"), &mut code);
        sources(&here.join("../pinscape-kl25z-core/src"), &mut code);
        for code in code {
            let mut rest = code.as_str();
            while let Some((before, after)) = rest.split_once('(') {
                let end = |c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '!';
                let call = before.rsplit(end).next().unwrap();
                if ["tr", "tr!", "say!", "mark!"].contains(&call) {
                    texts.extend(literal(after));
                }
                rest = after;
            }
        }
        let mut table = Vec::new();
        for f in FIELDS {
            table.extend([f.section, f.name, f.help]);
            match f.kind {
                Kind::Choice(options) => table.extend(options.iter().map(|o| o.1)),
                Kind::Number { unit, .. } => table.push(unit),
                _ => {}
            }
        }
        table.extend(PINS.iter().map(|p| p.place));
        table.extend(BOARDS.iter().map(|b| b.1));
        table.extend(KEYS.iter().flat_map(|k| [k.1, k.2]));
        table.extend(MEDIA_KEYS.iter().map(|k| k.1));
        // Names of pins and keys, and units, are the same everywhere.
        let is_word = |t: &&str| {
            t.split(|c: char| !c.is_ascii_lowercase())
                .any(|w| w.len() > 1 && w != "ms")
        };
        texts.extend(table.into_iter().filter(is_word).map(str::to_owned));
        let mut seen = BTreeSet::new();
        texts.retain(|t| seen.insert(t.clone()));
        texts
    }

    /// The file to translate has every text in it. To write it anew:
    /// `UPDATE=1 cargo test -p pinscape-kl25z-config lang`.
    #[test]
    fn the_english_file_has_every_text() {
        let line = |t: &String| {
            let t = serde_json::to_string(t).unwrap();
            format!("  {t}: {t}")
        };
        let lines: Vec<String> = wanted().iter().map(line).collect();
        let file = format!("{{\n{}\n}}\n", lines.join(",\n"));
        if std::env::var_os("UPDATE").is_some() {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("lang/en.json");
            return std::fs::write(path, file).unwrap();
        }
        let old: Vec<&str> = TEMPLATE.lines().collect();
        let new: Vec<&str> = file.lines().collect();
        assert!(
            old == new,
            "lang/en.json is not up to date; run this test with UPDATE=1"
        );
    }

    /// The names of the values in a text.
    fn values(text: &str) -> BTreeSet<&str> {
        let parts = text.split('{').skip(1);
        parts.filter_map(|p| Some(p.split_once('}')?.0)).collect()
    }

    #[test]
    fn translations_fit_the_english_texts() {
        let wanted: BTreeSet<String> = wanted().into_iter().collect();
        for (code, _, file) in FILES {
            let texts: HashMap<String, String> = serde_json::from_str(file).unwrap();
            for (english, translated) in &texts {
                assert!(wanted.contains(english), "{code}: not in use: {english}");
                assert_eq!(
                    values(english),
                    values(translated),
                    "{code}: other values in: {translated}"
                );
            }
        }
    }

    #[test]
    fn the_language_of_the_system_is_found() {
        let code = |wanted: &[&str]| {
            let wanted = wanted.iter().map(|w| (*w).to_owned());
            preferred(wanted).map(|l| l.code)
        };
        assert_eq!(code(&["xx-BE"]), Some("xx"));
        assert_eq!(code(&["xx_BE.UTF-8"]), Some("xx"));
        assert_eq!(code(&["zz-ZZ", "en-US", "xx"]), Some("en"));
        assert_eq!(code(&["C", "zz"]), None);
    }

    #[test]
    fn what_is_not_translated_is_english() {
        assert_eq!(tr("Overview"), "Overview");
        speak(find("xx"));
        assert_eq!(tr("Overview"), "«Overview»");
        assert_eq!(tr("no such text"), "no such text");
        assert_eq!(tr!("button {n}", n = 3), "«button 3»");
        speak(None);
    }
}
