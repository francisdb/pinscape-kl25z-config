//! Choosing a pin, a key or an output's port from a list that can be
//! searched.

use iced::keyboard::key::Code;
use pinscape_kl25z_core::check;
use pinscape_kl25z_core::fields::{FIELDS, Kind};
use pinscape_kl25z_core::names::{Key, all_keys};
use pinscape_kl25z_core::outputs::{self, Output};
use pinscape_kl25z_core::pins::{self, NC, Need, PINS};
use pinscape_kl25z_core::say;
use pinscape_kl25z_core::settings::{Id, Settings};
use pinscape_kl25z_core::text::Text;

use crate::lang::{show, tr};
use crate::tr;

/// What the choice is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Field(usize),
    ButtonPin(u8),
    ButtonKey(u8),
    ShiftedKey(u8),
    IrKey(u8),
    OutputPort(u8),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub detail: String,
    pub value: u32,
}

pub struct Picker {
    pub target: Target,
    pub title: String,
    pub items: Vec<Item>,
    pub filter: String,
    /// Waiting for a key to be pressed instead of clicked.
    pub listening: bool,
}

pub fn key_value(key: Key) -> u32 {
    u32::from(key.kind) | u32::from(key.code) << 8
}

pub fn value_key(value: u32) -> Key {
    let [kind, code, ..] = value.to_le_bytes();
    Key { kind, code }
}

pub fn port_value(output: Output) -> u32 {
    u32::from(output.kind) | u32::from(output.pin) << 8
}

fn keys() -> Vec<Item> {
    let item = |key: Key| Item {
        name: show(&key.into()),
        detail: String::new(),
        value: key_value(key),
    };
    all_keys().into_iter().map(item).collect()
}

fn used_by(users: &[Text]) -> String {
    let users: Vec<String> = users.iter().map(show).collect();
    tr!("used by {users}", users = users.join(", "))
}

fn pin_items(s: &Settings, need: Need) -> Vec<Item> {
    let users = check::users(s);
    let board = s.byte(Id::one(14), 0);
    let mut items = vec![Item {
        name: tr("Not connected").into(),
        detail: String::new(),
        value: NC.into(),
    }];
    items.extend(PINS.iter().filter(|p| need.met_by(p)).map(|p| {
        let board = pins::board_pin(board, p.wire).unwrap_or_default();
        let used = users.get(&p.wire).map(|u| used_by(u));
        let details = [tr(p.place), board, used.as_deref().unwrap_or_default()];
        let details: Vec<&str> = details.into_iter().filter(|d| !d.is_empty()).collect();
        Item {
            name: p.name.into(),
            detail: details.join(", "),
            value: p.wire.into(),
        }
    }));
    items
}

fn ports(s: &Settings) -> Vec<Item> {
    let board = s.byte(Id::one(14), 0);
    let users = check::users(s);
    let gpio = |kind: u8, need: Need| {
        PINS.iter()
            .filter(move |p| need.met_by(p))
            .map(move |p| Output {
                kind,
                pin: p.wire,
                ..Output::default()
            })
    };
    let plain = |kind: u8, pins: Vec<u8>| {
        pins.into_iter().map(move |pin| Output {
            kind,
            pin,
            ..Output::default()
        })
    };
    let chips = [outputs::TLC5940, outputs::HC595, outputs::TLC59116];
    let all = plain(outputs::VIRTUAL, vec![0])
        .chain(
            chips
                .into_iter()
                .flat_map(|kind| plain(kind, outputs::chip_pins(s, kind))),
        )
        .chain(gpio(outputs::PWM, Need::Pwm))
        .chain(gpio(outputs::DIGITAL, Need::Digital));
    let taken: Vec<Output> = (1..=outputs::count(s))
        .map(|slot| Output::get(s, slot))
        .collect();
    all.map(|o| {
        let detail = match o.kind {
            outputs::VIRTUAL => tr("a place for DOF, connected to nothing").into(),
            outputs::PWM | outputs::DIGITAL => {
                users.get(&o.pin).map(|u| used_by(u)).unwrap_or_default()
            }
            _ => {
                let at = taken
                    .iter()
                    .position(|t| (t.kind, t.pin) == (o.kind, o.pin));
                at.map(|n| used_by(&[say!("output {n}", n = n + 1)]))
                    .unwrap_or_default()
            }
        };
        Item {
            name: show(&o.describe(board)),
            detail,
            value: port_value(o),
        }
    })
    .collect()
}

impl Picker {
    pub fn open(target: Target, s: &Settings) -> Option<Self> {
        let (title, items) = match target {
            Target::Field(index) => {
                let field = FIELDS.get(index)?;
                let items = match field.kind {
                    Kind::Pin(need) => pin_items(s, need),
                    Kind::Key => keys(),
                    _ => return None,
                };
                (
                    tr!("{section}: {field}", section: field.section, field: field.name),
                    items,
                )
            }
            Target::ButtonPin(n) => (
                tr!("Pin for button {n}", n = n),
                pin_items(s, Need::Digital),
            ),
            Target::ButtonKey(n) => (tr!("Key for button {n}", n = n), keys()),
            Target::ShiftedKey(n) => (tr!("Key for button {n} with Shift", n = n), keys()),
            Target::IrKey(n) => (tr!("Key for remote control code {n}", n = n), keys()),
            Target::OutputPort(n) => (tr!("Port for output {n}", n = n), ports(s)),
        };
        Some(Self {
            target,
            title,
            items,
            filter: String::new(),
            listening: false,
        })
    }

    pub fn is_for_a_key(&self) -> bool {
        match self.target {
            Target::Field(i) => FIELDS.get(i).is_some_and(|f| f.kind == Kind::Key),
            Target::ButtonKey(_) | Target::ShiftedKey(_) | Target::IrKey(_) => true,
            Target::ButtonPin(_) | Target::OutputPort(_) => false,
        }
    }

    /// The items with every word of the filter in them.
    pub fn shown(&self) -> impl Iterator<Item = &Item> {
        let words: Vec<String> = self
            .filter
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        self.items.iter().filter(move |item| {
            let text = format!("{} {}", item.name, item.detail).to_lowercase();
            words.iter().all(|w| text.contains(w))
        })
    }
}

/// The USB code of a key on this keyboard.
pub fn usb_code(code: Code) -> Option<u8> {
    use Code::*;
    // From USB code 4 on. The second backslash holds the place of the ISO
    // key by Enter, which systems report as a backslash.
    const ROW: [Code; 98] = [
        KeyA,
        KeyB,
        KeyC,
        KeyD,
        KeyE,
        KeyF,
        KeyG,
        KeyH,
        KeyI,
        KeyJ,
        KeyK,
        KeyL,
        KeyM,
        KeyN,
        KeyO,
        KeyP,
        KeyQ,
        KeyR,
        KeyS,
        KeyT,
        KeyU,
        KeyV,
        KeyW,
        KeyX,
        KeyY,
        KeyZ,
        Digit1,
        Digit2,
        Digit3,
        Digit4,
        Digit5,
        Digit6,
        Digit7,
        Digit8,
        Digit9,
        Digit0,
        Enter,
        Escape,
        Backspace,
        Tab,
        Space,
        Minus,
        Equal,
        BracketLeft,
        BracketRight,
        Backslash,
        Backslash,
        Semicolon,
        Quote,
        Backquote,
        Comma,
        Period,
        Slash,
        CapsLock,
        F1,
        F2,
        F3,
        F4,
        F5,
        F6,
        F7,
        F8,
        F9,
        F10,
        F11,
        F12,
        PrintScreen,
        ScrollLock,
        Pause,
        Insert,
        Home,
        PageUp,
        Delete,
        End,
        PageDown,
        ArrowRight,
        ArrowLeft,
        ArrowDown,
        ArrowUp,
        NumLock,
        NumpadDivide,
        NumpadMultiply,
        NumpadSubtract,
        NumpadAdd,
        NumpadEnter,
        Numpad1,
        Numpad2,
        Numpad3,
        Numpad4,
        Numpad5,
        Numpad6,
        Numpad7,
        Numpad8,
        Numpad9,
        Numpad0,
        NumpadDecimal,
        IntlBackslash,
        ContextMenu,
    ];
    const MODIFIERS: [Code; 8] = [
        ControlLeft,
        ShiftLeft,
        AltLeft,
        SuperLeft,
        ControlRight,
        ShiftRight,
        AltRight,
        SuperRight,
    ];
    let place = |list: &[Code], first: u8| {
        let at = list.iter().position(|c| *c == code)?;
        first.checked_add(u8::try_from(at).ok()?)
    };
    place(&ROW, 4).or_else(|| place(&MODIFIERS, 0xE0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinscape_kl25z_core::settings::factory;

    #[test]
    fn pressed_keys_have_the_codes_of_their_names() {
        let name = |code| {
            Key {
                kind: 2,
                code: usb_code(code).unwrap(),
            }
            .to_string()
        };
        assert_eq!(name(Code::KeyA), "A");
        assert!(name(Code::Digit0).starts_with("0 "));
        assert_eq!(usb_code(Code::Enter), Some(0x28));
        assert_eq!(usb_code(Code::F1), Some(0x3A));
        assert_eq!(usb_code(Code::ArrowUp), Some(0x52));
        assert_eq!(usb_code(Code::Numpad1), Some(0x59));
        assert_eq!(usb_code(Code::ContextMenu), Some(0x65));
        assert_eq!(usb_code(Code::ShiftRight), Some(0xE5));
        assert_eq!(usb_code(Code::BrowserBack), None);
    }

    #[test]
    fn values_survive_the_list() {
        for key in all_keys() {
            assert_eq!(value_key(key_value(key)), key);
        }
    }

    #[test]
    fn only_pins_that_will_do_are_offered() {
        let s = factory(0).unwrap();
        let wiper = FIELDS.iter().position(|f| f.name == "Wiper").unwrap();
        let picker = Picker::open(Target::Field(wiper), &s).unwrap();
        assert!(picker.items.iter().any(|i| i.name == "PTB0"));
        assert!(!picker.items.iter().any(|i| i.name == "PTC5"));
    }

    #[test]
    fn the_list_is_searched_by_words_in_any_order() {
        let s = factory(0).unwrap();
        let mut picker = Picker::open(Target::ButtonKey(1), &s).unwrap();
        picker.filter = "flipper LEFT".into();
        let names: Vec<&str> = picker.shown().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["Left Shift (Left Flipper)"]);
        assert!(picker.is_for_a_key());
    }

    #[test]
    fn a_boards_outputs_are_offered_by_name() {
        let picker = Picker::open(Target::OutputPort(1), &factory(1).unwrap()).unwrap();
        let strobe = picker
            .items
            .iter()
            .find(|i| i.name.starts_with("Strobe"))
            .unwrap();
        assert!(strobe.detail.starts_with("used by output"), "{strobe:?}");
    }
}
