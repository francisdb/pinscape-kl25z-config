//! Texts for people. The words are kept apart from the values in them,
//! so that the window can show them in another language. The command line
//! and the log print them as they are: in English.

/// Made with `say!`, or from a `&'static str` or a `String`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Text {
    /// English words with `{names}` for the values.
    Words(&'static str, Vec<(&'static str, Text)>),
    /// The same in every language: a name, a path, the system's message.
    Plain(String),
}

/// A `Text` with values in it: `say!("{n} of {what}", n = 3, what: text)`.
/// What follows `=` is shown as it is; what follows `:` is a `Text`
/// itself, and is translated too.
#[macro_export]
macro_rules! say {
    (@value = $value:expr) => { $crate::text::Text::Plain($value.to_string()) };
    (@value : $value:expr) => { $crate::text::Text::from($value) };
    ($words:literal $(, $name:ident $kind:tt $value:expr)* $(,)?) => {
        $crate::text::Text::Words(
            $words,
            vec![$((stringify!($name), $crate::say!(@value $kind $value))),*],
        )
    };
}

/// The words themselves, for where a `&'static str` is kept that the
/// window translates. The test of `lang/en.json` looks for this.
#[macro_export]
macro_rules! mark {
    ($words:literal) => {
        $words
    };
}

impl Text {
    /// With the words replaced by what `translate` has for them.
    pub fn show(&self, translate: &impl Fn(&'static str) -> &'static str) -> String {
        let (words, values) = match self {
            Self::Plain(text) => return text.clone(),
            Self::Words(words, values) => (translate(words), values),
        };
        let mut out = String::new();
        let mut rest = words;
        // In one go: a value may have braces of its own.
        while let Some((before, after)) = rest.split_once('{') {
            out.push_str(before);
            let known = after.split_once('}').and_then(|(name, after)| {
                let value = values.iter().find(|(n, _)| *n == name)?;
                Some((&value.1, after))
            });
            match known {
                Some((value, after)) => {
                    out.push_str(&value.show(translate));
                    rest = after;
                }
                None => {
                    out.push('{');
                    rest = after;
                }
            }
        }
        out.push_str(rest);
        out
    }

    /// "a, b and c" is too much to ask of every language: "a and b and c".
    pub fn all_of(texts: impl IntoIterator<Item = Self>) -> Self {
        let joined = texts
            .into_iter()
            .reduce(|first, second| say!("{first} and {second}", first: first, second: second));
        joined.unwrap_or_else(|| Self::Plain(String::new()))
    }
}

impl std::fmt::Display for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.pad(&self.show(&|words| words))
    }
}

impl std::error::Error for Text {}

impl From<&'static str> for Text {
    fn from(words: &'static str) -> Self {
        Self::Words(words, Vec::new())
    }
}

impl From<String> for Text {
    fn from(text: String) -> Self {
        Self::Plain(text)
    }
}

impl PartialEq<&str> for Text {
    fn eq(&self, other: &&str) -> bool {
        self.show(&|words| words) == *other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_put_in_the_words() {
        let inner = say!("pin {n}", n = 3);
        let text = say!("{what} at {path}: {odd}", what: inner, path = "{what}");
        assert_eq!(text, "pin 3 at {what}: {odd}");
    }

    #[test]
    fn a_translation_may_change_the_order() {
        let text = say!("{a} before {b}", a = 1, b: "two");
        let dutch = |words| match words {
            "{a} before {b}" => "{b} na {a}",
            "two" => "twee",
            other => other,
        };
        assert_eq!(text.show(&dutch), "twee na 1");
    }

    #[test]
    fn texts_are_joined() {
        let all = |n: usize| Text::all_of(["a", "b", "c"].into_iter().take(n).map(Text::from));
        assert_eq!((all(1), all(3)), ("a".into(), all(3)));
        assert_eq!(all(3), "a and b and c");
        assert_eq!(all(0), "");
    }
}
