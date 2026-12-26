//! Keys and joystick buttons, as a button or a remote control sends them.

pub use crate::tables::{KEYS, MEDIA_KEYS};

/// What is sent to the PC: a type and a code, as the protocol has them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Key {
    pub kind: u8,
    pub code: u8,
}

pub const NONE: Key = Key { kind: 0, code: 0 };

/// Everything that can be assigned, in the order to choose from.
pub fn all_keys() -> Vec<Key> {
    let joystick = (1..=32).map(|code| Key { kind: 1, code });
    let keyboard = KEYS.iter().map(|k| Key { kind: 2, code: k.0 });
    let media = MEDIA_KEYS.iter().map(|k| Key { kind: 3, code: k.0 });
    [NONE]
        .into_iter()
        .chain(joystick)
        .chain(keyboard)
        .chain(media)
        .collect()
}

impl Key {
    /// What Visual Pinball uses the key for, if anything.
    pub fn usage(self) -> &'static str {
        let key = KEYS.iter().find(|k| self.kind == 2 && k.0 == self.code);
        key.map_or("", |k| k.2)
    }
}

impl std::fmt::Display for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let code = self.code;
        match self.kind {
            0 => f.write_str("None"),
            1 => write!(f, "Joystick {code}"),
            2 => match KEYS.iter().find(|k| k.0 == code) {
                Some(k) if k.2.is_empty() => f.write_str(k.1),
                Some(k) => write!(f, "{} ({})", k.1, k.2),
                None => write!(f, "Key 0x{code:02X}"),
            },
            3 => match MEDIA_KEYS.iter().find(|k| k.0 == code) {
                Some(k) => write!(f, "Media {}", k.1),
                None => write!(f, "Media 0x{code:02X}"),
            },
            kind => write!(f, "Type {kind}, code {code}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_names_and_uses() {
        assert_eq!(
            Key {
                kind: 2,
                code: 0xE1
            }
            .usage(),
            "Left Flipper"
        );
        assert_eq!(Key { kind: 1, code: 7 }.to_string(), "Joystick 7");
        assert_eq!(
            Key {
                kind: 3,
                code: 0xE9
            }
            .to_string(),
            "Media Volume Up"
        );
        assert_eq!(NONE.to_string(), "None");
    }

    #[test]
    fn every_key_to_choose_has_a_name_of_its_own() {
        let keys = all_keys();
        let names: std::collections::BTreeSet<String> = keys.iter().map(Key::to_string).collect();
        assert_eq!(names.len(), keys.len());
    }
}
