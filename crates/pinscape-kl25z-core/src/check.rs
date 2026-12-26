//! Pins used twice, or for what they can't do.

use std::collections::BTreeMap;

use crate::fields::{Kind, shown};
use crate::outputs::{self, Output};
use crate::pins::{self, NC, Need, PINS};
use crate::protocol::variable;
use crate::say;
use crate::settings::{Id, Settings};
use crate::text::Text;

/// Something that is connected to a pin.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Use {
    what: Text,
    pin: u8,
    need: Need,
}

fn uses(s: &Settings) -> Vec<Use> {
    let mut uses = Vec::new();
    for (_, field) in shown(s) {
        if let Kind::Pin(need) = field.kind {
            let pin = s.byte(field.id, field.at);
            uses.push(Use {
                what: say!("{section} {field}", section: field.section, field: field.name),
                pin,
                need,
            });
        }
    }
    for slot in s.slots(variable::BUTTONS) {
        let pin = s.byte(Id::at(variable::BUTTONS, slot), 0);
        uses.push(Use {
            what: say!("button {n}", n = slot),
            pin,
            need: Need::Digital,
        });
    }
    for slot in 1..=outputs::count(s) {
        let output = Output::get(s, slot);
        let need = match output.kind {
            outputs::PWM => Need::Pwm,
            outputs::DIGITAL => Need::Digital,
            _ => continue,
        };
        uses.push(Use {
            what: say!("output {n}", n = slot),
            pin: output.pin,
            need,
        });
    }
    uses.retain(|u| u.pin != NC);
    uses
}

/// What uses each pin now, to show beside the pins to choose from.
pub fn users(s: &Settings) -> BTreeMap<u8, Vec<Text>> {
    let mut users: BTreeMap<u8, Vec<Text>> = BTreeMap::new();
    for used in uses(s) {
        users.entry(used.pin).or_default().push(used.what);
    }
    users
}

fn join(uses: &[&Use]) -> Text {
    Text::all_of(uses.iter().map(|u| u.what.clone()))
}

/// Settings the firmware can't start with: it stops at a pin that can't
/// do what is asked, and at a chip that isn't there. The controller would
/// then be gone from USB until its firmware is installed again.
pub fn unbootable(s: &Settings) -> Vec<Text> {
    let mut out = Vec::new();
    for used in uses(s) {
        if !pins::find(used.pin).is_some_and(|p| used.need.met_by(p)) {
            out.push(say!(
                "{pin} can't be used for {what}: it is not {need}.",
                pin: pins::name(used.pin),
                what: used.what,
                need: used.need.describe(),
            ));
        }
    }
    let chips = s.number(Id::one(21), 0, 2);
    for slot in 1..=outputs::count(s) {
        let output = Output::get(s, slot);
        if output.kind == outputs::TLC59116 && chips == 0 {
            out.push(say!(
                "Output {n} is on a TLC59116, but no TLC59116 chip is set up.",
                n = slot
            ));
        }
    }
    out
}

/// Everything wrong with the pins, in plain sentences.
pub fn problems(s: &Settings) -> Vec<Text> {
    let uses = uses(s);
    let mut out = unbootable(s);

    let mut by_pin: BTreeMap<u8, Vec<&Use>> = BTreeMap::new();
    for used in &uses {
        by_pin.entry(used.pin).or_default().push(used);
    }
    for (pin, users) in by_pin.iter().filter(|(_, users)| users.len() > 1) {
        out.push(say!(
            "{pin} is used more than once: {users}.",
            pin: pins::name(*pin),
            users: join(users),
        ));
    }

    // Pins on one PWM channel always carry the same signal.
    let mut channels: BTreeMap<(u8, u8), Vec<&Use>> = BTreeMap::new();
    let mut units: BTreeMap<u8, Vec<&Use>> = BTreeMap::new();
    for used in uses
        .iter()
        .filter(|u| matches!(u.need, Need::Pwm | Need::PwmUnit))
    {
        let Some(channel) = pins::find(used.pin).and_then(|p| p.pwm) else {
            continue;
        };
        channels.entry(channel).or_default().push(used);
        if used.need == Need::PwmUnit {
            units.entry(channel.0).or_default().push(used);
        }
    }
    for (channel, users) in &channels {
        // The same pin twice was reported above.
        if users
            .iter()
            .any(|u| Some(u.pin) != users.first().map(|f| f.pin))
        {
            let pins: Vec<&str> = PINS
                .iter()
                .filter(|p| p.pwm == Some(*channel))
                .map(|p| p.name)
                .collect();
            out.push(say!(
                "{users} share a PWM channel. Only one of {pins} can be a PWM output.",
                users: join(users),
                pins = pins.join(", "),
            ));
        }
    }
    for (unit, users) in units.iter().filter(|(_, users)| users.len() > 1) {
        out.push(say!(
            "{users} each need their own PWM frequency, but are both on timer {unit}. Move one to another timer.",
            users: join(users),
            unit = unit,
        ));
    }
    for need in [Need::SpiMosi, Need::SpiSclk] {
        let users: Vec<&Use> = uses.iter().filter(|u| u.need == need).collect();
        if users.len() > 1 {
            out.push(say!("{users} both need {need}.", users: join(&users), need: need.describe()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{BOARDS, factory};

    #[test]
    fn factory_settings_have_no_problems() {
        for (board, name) in BOARDS {
            let problems = problems(&factory(*board as u8).unwrap());
            assert!(problems.is_empty(), "{name}: {problems:#?}");
        }
    }

    fn with(change: impl Fn(&mut Settings)) -> Vec<String> {
        let mut s = factory(0).unwrap();
        s.set(Id::one(5), vec![0, 0]);
        s.set(Id::one(6), vec![NC; 4]);
        s.set(Id::one(17), vec![NC; 2]);
        change(&mut s);
        problems(&s).iter().map(Text::to_string).collect()
    }

    #[test]
    fn a_pin_used_twice_is_found() {
        let found = with(|s| {
            let pin = s.byte(Id::at(254, 1), 0);
            s.set_byte(Id::at(254, 2), 0, pin);
        });
        assert_eq!(
            found,
            ["PTC2 is used more than once: button 1 and button 2."]
        );
    }

    #[test]
    fn a_pin_that_can_not_do_it_is_found() {
        let found = with(|s| {
            s.set_byte(Id::one(5), 0, 5);
            s.set_byte(Id::one(6), 0, pins::parse("PTB18").unwrap());
        });
        assert_eq!(
            found,
            ["PTB18 can't be used for Plunger sensor Wiper: it is not an analog input."]
        );
    }

    #[test]
    fn a_shared_pwm_channel_is_found() {
        let found = with(|s| {
            let output = Output {
                kind: outputs::PWM,
                pin: pins::parse("PTB18").unwrap(),
                flags: 0,
                logic: 0,
            };
            output.put(s, 22);
        });
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].starts_with("output 1 and output 22 share a PWM channel."),
            "{found:?}"
        );
        assert!(found[0].contains("PTA1, PTB2, PTB18, PTE22"), "{found:?}");
    }

    #[test]
    fn two_functions_that_set_the_frequency_need_two_timers() {
        let found = with(|s| {
            for slot in 1..=128 {
                Output::default().put(s, slot);
            }
            s.set(
                Id::one(10),
                vec![1, 70, 69, 74, 71, pins::parse("PTC8").unwrap()],
            );
            s.set_byte(Id::one(17), 1, pins::parse("PTC9").unwrap());
        });
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("timer 0"), "{found:?}");
    }

    #[test]
    fn pins_of_what_is_off_do_not_count() {
        // The factory pins of the TLC5940 are also outputs, with no chips.
        assert!(with(|_| {}).is_empty());
        assert!(!with(|s| s.set_byte(Id::one(10), 0, 1)).is_empty());
    }

    #[test]
    fn an_output_on_a_chip_that_is_not_set_up_is_found() {
        let on_chip = |s: &mut Settings| {
            Output {
                kind: outputs::TLC59116,
                pin: 0x10,
                flags: 0,
                logic: 0,
            }
            .put(s, 1);
        };
        let found = with(on_chip);
        assert_eq!(
            found,
            ["Output 1 is on a TLC59116, but no TLC59116 chip is set up."]
        );
    }

    #[test]
    fn the_users_of_a_pin_are_named() {
        let s = factory(0).unwrap();
        assert_eq!(
            users(&s).get(&pins::parse("PTA1").unwrap()).unwrap(),
            &["output 1"]
        );
    }
}
