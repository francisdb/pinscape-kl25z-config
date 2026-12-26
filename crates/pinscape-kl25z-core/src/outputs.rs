//! The feedback outputs: what each is connected to and how it behaves,
//! and moving them around without breaking what refers to them.

use crate::pins;
use crate::protocol::{Build, variable};
use crate::say;
use crate::settings::{Id, Labels, OUTPUT_LABELS, Settings};
use crate::text::Text;

pub const DISABLED: u8 = 0;
pub const PWM: u8 = 1;
pub const DIGITAL: u8 = 2;
pub const TLC5940: u8 = 3;
pub const HC595: u8 = 4;
pub const VIRTUAL: u8 = 5;
pub const TLC59116: u8 = 6;

pub mod flag {
    pub const ACTIVE_LOW: u8 = 0x01;
    pub const NOISY: u8 = 0x02;
    pub const GAMMA: u8 = 0x04;
    pub const FLIPPER: u8 = 0x08;
    pub const CHIME: u8 = 0x10;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Output {
    pub kind: u8,
    pub pin: u8,
    pub flags: u8,
    /// The times and power of flipper or chime logic, 4 bits each.
    pub logic: u8,
}

impl Output {
    pub fn get(s: &Settings, slot: u8) -> Self {
        let id = Id::at(variable::OUTPUTS, slot);
        let [kind, pin, flags, logic] = [0, 1, 2, 3].map(|at| s.byte(id, at));
        Self {
            kind,
            pin,
            flags,
            logic,
        }
    }

    pub fn put(self, s: &mut Settings, slot: u8) {
        let id = Id::at(variable::OUTPUTS, slot);
        if s.has(id) {
            s.set(id, vec![self.kind, self.pin, self.flags, self.logic]);
        }
    }

    /// Whether it has levels between on and off.
    pub fn dims(self) -> bool {
        matches!(self.kind, PWM | TLC5940 | VIRTUAL | TLC59116)
    }

    pub fn describe(self, board: u8) -> Text {
        let plain = match self.kind {
            DISABLED => return say!("Off"),
            PWM => say!("{pin} PWM", pin: pins::name(self.pin)),
            DIGITAL => say!("{pin} on/off", pin: pins::name(self.pin)),
            TLC5940 => Text::Plain(format!(
                "TLC5940 {} OUT{}",
                self.pin / 16 + 1,
                self.pin % 16
            )),
            HC595 => Text::Plain(format!("74HC595 {} OUT{}", self.pin / 8 + 1, self.pin % 8)),
            VIRTUAL => return say!("Virtual"),
            TLC59116 => Text::Plain(format!("TLC59116 @{} OUT{}", self.pin >> 4, self.pin & 15)),
            kind => say!("Unknown type {n}", n = kind),
        };
        match pins::board_output(board, self.kind, self.pin) {
            Some((name, place)) if !place.is_empty() && place != name => {
                Text::Plain(format!("{name} ({place})"))
            }
            Some((name, _)) => Text::Plain(name.to_owned()),
            None => plain,
        }
    }
}

/// Full power time of flipper logic, by its number. Firmware from before
/// March 2019 counted in steps of 50 ms.
pub fn flipper_ms(step: u8, build: Option<Build>) -> u32 {
    if build.is_some_and(|b| b.date < 20_190_301) {
        return (u32::from(step & 15) + 1) * 50;
    }
    const MS: [u32; 16] = [
        1, 2, 5, 10, 20, 40, 80, 100, 150, 200, 300, 400, 500, 600, 700, 800,
    ];
    MS.get(usize::from(step & 15)).copied().unwrap_or(0)
}

/// Hold power of flipper logic in percent.
pub fn hold_percent(step: u8) -> u32 {
    (f64::from(step & 15) * 100.0 / 15.0).round() as u32
}

pub fn chime_ms(step: u8) -> u32 {
    const MS: [u32; 16] = [
        0, 1, 2, 5, 10, 20, 40, 80, 100, 200, 300, 400, 500, 600, 700, 800,
    ];
    MS.get(usize::from(step & 15)).copied().unwrap_or(0)
}

/// How many outputs are in use: the first one that is off ends the list.
pub fn count(s: &Settings) -> u8 {
    let slots = s.slots(variable::OUTPUTS);
    let used = slots
        .iter()
        .take_while(|slot| Output::get(s, **slot).kind != DISABLED);
    u8::try_from(used.count()).unwrap_or(u8::MAX)
}

/// Puts the outputs in a new order. `order` holds, for each place, the
/// old number of the output that goes there, or `None` for `fill`'s.
/// Names, the night mode lamp and ZB Launch Ball follow their output.
fn rearrange(s: &mut Settings, labels: &mut Labels, order: &[Result<u8, Output>]) {
    let (old, old_labels) = (s.clone(), labels.clone());
    let slots = s.slots(variable::OUTPUTS);
    for (n, slot) in slots.iter().enumerate() {
        let (output, name) = match order.get(n) {
            Some(Ok(from)) => (
                Output::get(&old, *from),
                old_labels.get(OUTPUT_LABELS, *from),
            ),
            Some(Err(new)) => (*new, ""),
            None => (Output::default(), ""),
        };
        output.put(s, *slot);
        if labels.get(OUTPUT_LABELS, *slot) != name {
            labels.set(OUTPUT_LABELS, *slot, name);
        }
    }
    for (id, at) in [(Id::one(8), 0), (Id::one(15), 2)] {
        let before = old.byte(id, at);
        if before != 0 && before <= count(&old) {
            let now = order.iter().position(|o| *o == Ok(before));
            let now = now.and_then(|n| slots.get(n)).copied().unwrap_or(0);
            s.set_byte(id, at, now);
        }
    }
}

fn current(s: &Settings) -> Vec<Result<u8, Output>> {
    (1..=count(s)).map(Ok).collect()
}

/// Adds a virtual output before `slot`; false when the list is full.
pub fn insert(s: &mut Settings, labels: &mut Labels, slot: u8) -> bool {
    let mut order = current(s);
    if order.len() >= s.slots(variable::OUTPUTS).len() {
        return false;
    }
    let at = usize::from(slot.max(1) - 1).min(order.len());
    order.insert(
        at,
        Err(Output {
            kind: VIRTUAL,
            ..Output::default()
        }),
    );
    rearrange(s, labels, &order);
    true
}

pub fn remove(s: &mut Settings, labels: &mut Labels, slot: u8) {
    let mut order = current(s);
    order.retain(|o| *o != Ok(slot));
    rearrange(s, labels, &order);
}

/// Swaps an output with the one before or after it.
pub fn shift(s: &mut Settings, labels: &mut Labels, slot: u8, down: bool) {
    let mut order = current(s);
    let Some(at) = usize::from(slot).checked_sub(1) else {
        return;
    };
    let other = if down {
        Some(at + 1)
    } else {
        at.checked_sub(1)
    };
    if let Some(other) = other.filter(|o| *o < order.len() && at < order.len()) {
        order.swap(at, other);
        rearrange(s, labels, &order);
    }
}

/// The pins of each kind of chip that is set up.
pub fn chip_pins(s: &Settings, kind: u8) -> Vec<u8> {
    let chips = |variable: u8, outputs: u16| -> Vec<u8> {
        let pins = 0..u16::from(s.byte(Id::one(variable), 0)) * outputs;
        pins.filter_map(|p| u8::try_from(p).ok()).collect()
    };
    match kind {
        TLC5940 => chips(10, 16),
        HC595 => chips(11, 8),
        TLC59116 => {
            let mask = s.number(Id::one(21), 0, 2);
            (0..=u8::MAX)
                .filter(|p| mask & 1 << (p >> 4) != 0)
                .collect()
        }
        _ => Vec::new(),
    }
}

/// After the number of chips changed: drops the outputs of chips that
/// are gone and adds those of new ones. False, with nothing changed,
/// when they don't all fit.
pub fn follow_chips(s: &mut Settings, labels: &mut Labels) -> bool {
    let mut order = current(s);
    // Outputs of a board's chime chips drive coils, which are noisy.
    let on_board = s.byte(Id::one(14), 0) != 0;
    for kind in [TLC5940, HC595, TLC59116] {
        let wanted = chip_pins(s, kind);
        let of_kind = |o: &Result<u8, Output>| {
            let output = o.map_or_else(|new| new, |slot| Output::get(s, slot));
            (output.kind == kind).then_some(output.pin)
        };
        order.retain(|o| of_kind(o).is_none_or(|pin| wanted.contains(&pin)));
        let present: Vec<u8> = order.iter().filter_map(of_kind).collect();
        let flags = if kind == HC595 && on_board {
            flag::NOISY
        } else {
            0
        };
        for pin in wanted.into_iter().filter(|p| !present.contains(p)) {
            order.push(Err(Output {
                kind,
                pin,
                flags,
                logic: 0,
            }));
        }
    }
    if order.len() > s.slots(variable::OUTPUTS).len() {
        return false;
    }
    if order != current(s) {
        rearrange(s, labels, &order);
    }
    true
}

/// After the number of add-on boards changed: the chips on them.
pub fn chips_for_boards(s: &mut Settings) {
    let board = Id::one(14);
    let [kind, mains, one, two] = [0, 2, 3, 4].map(|at| s.byte(board, at));
    let (tlc, hc) = match kind {
        1 => (Some(2 * mains + 2 * one), Some(two)),
        2 => (Some(4 * mains + 2 * one), Some(mains + two)),
        3 => (Some(mains + 2 * one), Some(two)),
        4 | 5 => (Some(one), None),
        _ => (None, None),
    };
    if let Some(chips) = tlc {
        s.set_byte(Id::one(10), 0, chips);
    }
    if let Some(chips) = hc {
        s.set_byte(Id::one(11), 0, chips);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::factory;

    fn standalone() -> (Settings, Labels) {
        let mut s = factory(0).unwrap();
        s.set(Id::one(15), vec![0, 0, 0]);
        (s, Labels::default())
    }

    fn describe(s: &Settings, slot: u8) -> String {
        Output::get(s, slot)
            .describe(s.byte(Id::one(14), 0))
            .to_string()
    }

    #[test]
    fn the_first_output_that_is_off_ends_the_list() {
        let (mut s, _) = standalone();
        assert_eq!(count(&s), 22);
        Output::default().put(&mut s, 5);
        assert_eq!(count(&s), 4);
    }

    #[test]
    fn outputs_are_described_by_chip_or_board() {
        let o = |kind, pin| Output {
            kind,
            pin,
            ..Output::default()
        };
        assert_eq!(o(TLC5940, 17).describe(0), "TLC5940 2 OUT1");
        assert_eq!(o(HC595, 9).describe(0), "74HC595 2 OUT1");
        assert_eq!(o(TLC59116, 0x37).describe(0), "TLC59116 @3 OUT7");
        assert_eq!(o(TLC5940, 15).describe(1), "Strobe (JP9-1)");
        assert_eq!(o(PWM, 1).describe(0), "PTA1 PWM");
    }

    #[test]
    fn removing_an_output_takes_names_and_references_along() {
        let (mut s, mut labels) = standalone();
        labels.set(OUTPUT_LABELS, 3, "Knocker");
        labels.set(OUTPUT_LABELS, 2, "Gone");
        s.set_byte(Id::one(8), 0, 3);
        s.set_byte(Id::one(15), 2, 2);
        let third = describe(&s, 3);
        remove(&mut s, &mut labels, 2);
        assert_eq!((count(&s), describe(&s, 2)), (21, third));
        assert_eq!(labels.get(OUTPUT_LABELS, 2), "Knocker");
        assert_eq!(labels.get(OUTPUT_LABELS, 3), "");
        // ZB Launch Ball followed; the lamp's output is gone.
        assert_eq!((s.byte(Id::one(8), 0), s.byte(Id::one(15), 2)), (2, 0));
    }

    #[test]
    fn inserting_and_removing_is_as_it_was() {
        let (mut s, mut labels) = standalone();
        let before = s.clone();
        assert!(insert(&mut s, &mut labels, 1));
        assert_eq!((count(&s), describe(&s, 1).as_str()), (23, "Virtual"));
        remove(&mut s, &mut labels, 1);
        assert_eq!(s, before);
    }

    #[test]
    fn moving_past_the_ends_does_nothing() {
        let (mut s, mut labels) = standalone();
        let before = s.clone();
        shift(&mut s, &mut labels, 1, false);
        shift(&mut s, &mut labels, 22, true);
        shift(&mut s, &mut labels, 0, true);
        assert_eq!(s, before);
        shift(&mut s, &mut labels, 1, true);
        assert_eq!(describe(&s, 1), describe(&before, 2));
    }

    #[test]
    fn a_full_list_takes_no_more() {
        let (mut s, mut labels) = standalone();
        while insert(&mut s, &mut labels, 200) {}
        assert_eq!(count(&s), 128);
        let before = s.clone();
        s.set_byte(Id::one(10), 0, 1);
        assert!(!follow_chips(&mut s, &mut labels));
        s.set_byte(Id::one(10), 0, 0);
        assert_eq!(s, before);
    }

    #[test]
    fn chips_bring_and_take_their_outputs() {
        let (mut s, mut labels) = standalone();
        let before = s.clone();
        s.set_byte(Id::one(10), 0, 2);
        s.set_number(Id::one(21), 0, 2, 0b1000);
        assert!(follow_chips(&mut s, &mut labels));
        assert_eq!(count(&s), 22 + 32 + 16);
        assert_eq!(describe(&s, 22 + 32 + 1), "TLC59116 @3 OUT0");
        s.set_byte(Id::one(10), 0, 0);
        s.set_number(Id::one(21), 0, 2, 0);
        assert!(follow_chips(&mut s, &mut labels));
        assert_eq!(s, before);
    }

    #[test]
    fn a_chime_board_adds_a_chip_with_noisy_outputs() {
        let mut s = factory(1).unwrap();
        let mut labels = Labels::default();
        let before = count(&s);
        s.set_byte(Id::one(14), 4, 1);
        chips_for_boards(&mut s);
        assert!(follow_chips(&mut s, &mut labels));
        assert_eq!(count(&s), before + 8);
        assert_eq!(Output::get(&s, before + 1).flags, flag::NOISY);
    }

    #[test]
    fn factory_chips_match_the_factory_boards() {
        for board in 1..=5 {
            let mut s = factory(board).unwrap();
            let before = s.clone();
            chips_for_boards(&mut s);
            assert_eq!(s, before, "board {board}");
        }
    }

    #[test]
    fn times_follow_the_firmware_version() {
        let old = Some(Build {
            date: 20_180_101,
            time: 0,
        });
        assert_eq!((flipper_ms(0, old), flipper_ms(15, old)), (50, 800));
        assert_eq!((flipper_ms(0, None), flipper_ms(7, None)), (1, 100));
        assert_eq!((hold_percent(15), hold_percent(7)), (100, 47));
        assert_eq!((chime_ms(0), chime_ms(8)), (0, 100));
    }
}
