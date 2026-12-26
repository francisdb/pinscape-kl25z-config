//! The settings that are single values: where each is stored, what it
//! may be and what it is called. The window draws its forms from this.

use crate::pins::Need;
use crate::say;
use crate::settings::{BOARDS, Id, Settings};
use crate::text::Text;

/// What a field holds, and so how it is edited.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// One bit of a byte.
    Switch {
        bit: u8,
    },
    /// A number of `width` bytes, shown divided by `scale`.
    Number {
        width: usize,
        min: u32,
        max: u32,
        scale: u32,
        unit: &'static str,
    },
    Hex,
    Choice(&'static [(u32, &'static str)]),
    Pin(Need),
    /// A key type and a key code, two bytes.
    Key,
}

#[derive(Debug, Clone, Copy)]
pub struct Field {
    pub section: &'static str,
    pub name: &'static str,
    pub help: &'static str,
    pub id: Id,
    pub at: usize,
    pub kind: Kind,
    /// Whether it means anything with the settings as they are.
    pub applies: fn(&Settings) -> bool,
}

impl Field {
    pub fn read(&self, s: &Settings) -> u32 {
        match self.kind {
            Kind::Switch { bit } => u32::from(s.byte(self.id, self.at) & bit != 0),
            Kind::Number { width, .. } => s.number(self.id, self.at, width),
            Kind::Hex | Kind::Key => s.number(self.id, self.at, 2),
            Kind::Choice(_) | Kind::Pin(_) => s.byte(self.id, self.at).into(),
        }
    }

    pub fn write(&self, s: &mut Settings, to: u32) {
        match self.kind {
            Kind::Switch { bit } => {
                let old = s.byte(self.id, self.at);
                let new = if to == 0 { old & !bit } else { old | bit };
                s.set_byte(self.id, self.at, new);
            }
            Kind::Number { width, .. } => s.set_number(self.id, self.at, width, to),
            Kind::Hex | Kind::Key => s.set_number(self.id, self.at, 2, to),
            Kind::Choice(_) | Kind::Pin(_) => s.set_number(self.id, self.at, 1, to),
        }
    }

    /// The value as text to edit; empty for what is not typed.
    pub fn text(&self, s: &Settings) -> String {
        let value = self.read(s);
        match self.kind {
            Kind::Number { scale: 1, .. } => value.to_string(),
            Kind::Number { scale, .. } => (f64::from(value) / f64::from(scale)).to_string(),
            Kind::Hex => format!("{value:04X}"),
            _ => String::new(),
        }
    }

    /// The value for what was typed, or what is wrong with it.
    pub fn parse(&self, text: &str) -> Result<u32, Text> {
        let text = text.trim();
        match self.kind {
            Kind::Number {
                min,
                max,
                scale,
                unit,
                ..
            } => {
                let scale = f64::from(scale);
                let (low, high) = (f64::from(min) / scale, f64::from(max) / scale);
                let range = || match unit {
                    "" => say!("{low} to {high}", low = low, high = high),
                    unit => say!("{low} to {high} {unit}", low = low, high = high, unit: unit),
                };
                let value: f64 = text.replace(',', ".").parse().map_err(|_| range())?;
                let value = (value * scale).round();
                if !(f64::from(min)..=f64::from(max)).contains(&value) {
                    return Err(range());
                }
                Ok(value as u32)
            }
            Kind::Hex => match u32::from_str_radix(text, 16) {
                Ok(value) if value <= 0xFFFF => Ok(value),
                _ => Err(say!("four hexadecimal digits")),
            },
            _ => Err(Text::Plain("not typed".into())),
        }
    }
}

const BOARD: Id = Id::one(14);
const SENSOR: Id = Id::one(5);

fn always(_: &Settings) -> bool {
    true
}
fn sensor(s: &Settings) -> u8 {
    s.byte(SENSOR, 0)
}
fn image(s: &Settings) -> bool {
    matches!(sensor(s), 1 | 3 | 8)
}
fn potentiometer(s: &Settings) -> bool {
    sensor(s) == 5
}
fn quadrature(s: &Settings) -> bool {
    sensor(s) == 6
}
fn vl6180(s: &Settings) -> bool {
    sensor(s) == 9
}
fn rotary(s: &Settings) -> bool {
    sensor(s) == 10
}
fn tcd1103(s: &Settings) -> bool {
    sensor(s) == 11
}
fn vcnl4010(s: &Settings) -> bool {
    sensor(s) == 12
}
fn power_boards(s: &Settings) -> bool {
    matches!(s.byte(BOARD, 0), 1..=3)
}
fn mollusks(s: &Settings) -> bool {
    matches!(s.byte(BOARD, 0), 4 | 5)
}
fn tlc5940(s: &Settings) -> bool {
    s.byte(Id::one(10), 0) != 0
}
fn hc595(s: &Settings) -> bool {
    s.byte(Id::one(11), 0) != 0
}
fn tlc59116(s: &Settings) -> bool {
    s.number(Id::one(21), 0, 2) != 0
}
fn launch_ball(s: &Settings) -> bool {
    s.byte(Id::one(8), 0) != 0
}
fn night_button(s: &Settings) -> bool {
    s.byte(Id::one(15), 0) != 0
}
fn shift_button(s: &Settings) -> bool {
    s.byte(Id::one(16), 0) != 0
}
fn calibration_button(s: &Settings) -> bool {
    s.byte(Id::one(7), 0) & 1 != 0
}
fn calibration_lamp(s: &Settings) -> bool {
    s.byte(Id::one(7), 0) & 2 != 0
}

const fn field(
    section: &'static str,
    name: &'static str,
    help: &'static str,
    variable: u8,
    at: usize,
    kind: Kind,
) -> Field {
    Field {
        section,
        name,
        help,
        id: Id::one(variable),
        at,
        kind,
        applies: always,
    }
}

const fn when(field: Field, applies: fn(&Settings) -> bool) -> Field {
    Field { applies, ..field }
}

const fn number(width: usize, min: u32, max: u32, scale: u32, unit: &'static str) -> Kind {
    Kind::Number {
        width,
        min,
        max,
        scale,
        unit,
    }
}

/// How fast a TSL14xx is read.
pub const SCAN_MODES: &[(u32, &str)] = &[
    (0, "100%"),
    (1, "200%"),
    (2, "400%"),
    (3, "800%"),
    (4, "1600%"),
    (5, "3200%"),
];

const DIGITAL: Kind = Kind::Pin(Need::Digital);
const ANALOG: Kind = Kind::Pin(Need::Analog);
const INTERRUPT: Kind = Kind::Pin(Need::Interrupt);
const PWM_UNIT: Kind = Kind::Pin(Need::PwmUnit);

pub const USB: &str = "USB identification";
pub const HARDWARE: &str = "Boards";
pub const PLUNGER: &str = "Plunger sensor";

/// Kept in the order to show them; a section's fields are together.
pub const FIELDS: &[Field] = &[
    field(
        USB,
        "Vendor ID",
        "FAFA for an LedWiz, 1209 for Pinscape's own ID.",
        1,
        0,
        Kind::Hex,
    ),
    field(
        USB,
        "Product ID",
        "00F0 to 00FF for LedWiz unit 1 to 16, EAEA for Pinscape's own ID. Each controller needs its own.",
        1,
        2,
        Kind::Hex,
    ),
    field(
        USB,
        "Pinscape unit",
        "Tells several controllers apart in DOF; usually 1 for the first.",
        2,
        0,
        number(1, 1, 16, 1, ""),
    ),
    field(
        "Joystick",
        "Send joystick reports",
        "Off: no nudge and plunger, and no joystick buttons.",
        3,
        0,
        Kind::Switch { bit: 1 },
    ),
    field(
        "Joystick",
        "Axes",
        "Use Rx/Ry/Rz when another joystick is in the way.",
        3,
        1,
        Kind::Choice(&[
            (0, "X/Y/Z"),
            (1, "Rx/Ry/Rz"),
            (2, "X/Y/Z and Rx/Ry/Rz velocity"),
        ]),
    ),
    field(
        "Joystick",
        "Report interval",
        "The time between reports.",
        3,
        2,
        number(4, 1000, 100_000, 1000, "ms"),
    ),
    field(
        "Joystick",
        "Restart after losing USB",
        "Restarts the controller when the connection stays away this long; 0 is never.",
        12,
        0,
        number(1, 0, 255, 1, "s"),
    ),
    field(
        "Accelerometer",
        "USB ports point to",
        "How the KL25Z lies in the cabinet.",
        4,
        0,
        Kind::Choice(&[(0, "Front"), (1, "Left"), (2, "Right"), (3, "Rear")]),
    ),
    field(
        "Accelerometer",
        "Range",
        "A smaller range is more sensitive.",
        4,
        1,
        Kind::Choice(&[(0, "1 g"), (1, "2 g"), (2, "4 g"), (3, "8 g")]),
    ),
    field(
        "Accelerometer",
        "Center automatically",
        "After this long without movement: 0 is the default of 5 seconds, 255 is only by hand.",
        4,
        2,
        number(1, 0, 255, 1, "s"),
    ),
    field(
        "Accelerometer",
        "Repeat readings",
        "Sends each reading this many times.",
        4,
        3,
        number(1, 0, 255, 1, ""),
    ),
    field(
        "Accelerometer",
        "Velocity scale",
        "For the velocity axes.",
        4,
        4,
        number(1, 0, 255, 1, ""),
    ),
    field(
        PLUNGER,
        "Sensor",
        "",
        5,
        0,
        Kind::Choice(&[
            (0, "None"),
            (1, "TSL1410R"),
            (3, "TSL1412S"),
            (5, "Potentiometer"),
            (6, "AEDR-8300"),
            (8, "TSL1401CL"),
            (9, "VL6180X"),
            (10, "AEAT-6012-A06"),
            (11, "TCD1103"),
            (12, "VCNL4010"),
        ]),
    ),
    when(
        field(
            PLUNGER,
            "Wiper",
            "The middle connection of the potentiometer.",
            6,
            0,
            ANALOG,
        ),
        potentiometer,
    ),
    when(field(PLUNGER, "SI", "", 6, 0, DIGITAL), image),
    when(field(PLUNGER, "CLK", "", 6, 1, DIGITAL), image),
    when(field(PLUNGER, "AO", "", 6, 2, ANALOG), image),
    when(
        field(
            PLUNGER,
            "Scan speed",
            "Faster is smoother but reads fewer pixels.",
            5,
            1,
            Kind::Choice(SCAN_MODES),
        ),
        image,
    ),
    when(field(PLUNGER, "Channel A", "", 6, 0, INTERRUPT), quadrature),
    when(field(PLUNGER, "Channel B", "", 6, 1, INTERRUPT), quadrature),
    when(field(PLUNGER, "SDA", "", 6, 0, DIGITAL), vl6180),
    when(field(PLUNGER, "SCL", "", 6, 1, DIGITAL), vl6180),
    when(field(PLUNGER, "GPIO0/CE", "", 6, 2, DIGITAL), vl6180),
    when(field(PLUNGER, "CS", "", 6, 0, DIGITAL), rotary),
    when(field(PLUNGER, "CLK", "", 6, 1, DIGITAL), rotary),
    when(field(PLUNGER, "DO", "", 6, 2, DIGITAL), rotary),
    when(field(PLUNGER, "fM", "", 6, 0, PWM_UNIT), tcd1103),
    when(field(PLUNGER, "OS", "", 6, 1, ANALOG), tcd1103),
    when(field(PLUNGER, "ICG", "", 6, 2, DIGITAL), tcd1103),
    when(field(PLUNGER, "SH", "", 6, 3, DIGITAL), tcd1103),
    when(field(PLUNGER, "SDA", "", 6, 0, DIGITAL), vcnl4010),
    when(field(PLUNGER, "SCL", "", 6, 1, DIGITAL), vcnl4010),
    when(
        field(
            PLUNGER,
            "IR LED current",
            "In steps of 10 mA.",
            5,
            1,
            Kind::Choice(&[
                (1, "10 mA"),
                (2, "20 mA"),
                (3, "30 mA"),
                (4, "40 mA"),
                (5, "50 mA"),
                (6, "60 mA"),
                (7, "70 mA"),
                (8, "80 mA"),
                (9, "90 mA"),
                (10, "100 mA"),
                (11, "110 mA"),
                (12, "120 mA"),
                (13, "130 mA"),
                (14, "140 mA"),
                (15, "150 mA"),
                (16, "160 mA"),
                (17, "170 mA"),
                (18, "180 mA"),
                (19, "190 mA"),
                (20, "200 mA"),
            ]),
        ),
        vcnl4010,
    ),
    when(
        field(
            PLUNGER,
            "Zero automatically",
            "When the plunger has not moved for a while.",
            18,
            0,
            Kind::Switch { bit: 1 },
        ),
        quadrature,
    ),
    when(
        field(PLUNGER, "Zero after", "", 18, 1, number(1, 0, 255, 1, "s")),
        quadrature,
    ),
    field(
        "Calibration button",
        "Button",
        "Hold it for two seconds to calibrate the plunger.",
        7,
        0,
        Kind::Switch { bit: 1 },
    ),
    when(
        field("Calibration button", "Button pin", "", 7, 1, DIGITAL),
        calibration_button,
    ),
    field(
        "Calibration button",
        "Lamp",
        "",
        7,
        0,
        Kind::Switch { bit: 2 },
    ),
    when(
        field("Calibration button", "Lamp pin", "", 7, 2, DIGITAL),
        calibration_lamp,
    ),
    field(
        "ZB Launch Ball",
        "DOF output",
        "The output number DOF uses for ZB Launch Ball; 0 turns the feature off.",
        8,
        0,
        number(1, 0, 128, 1, ""),
    ),
    when(
        field(
            "ZB Launch Ball",
            "Key to send",
            "Sent when the plunger is used as a launch button.",
            8,
            1,
            Kind::Key,
        ),
        launch_ball,
    ),
    when(
        field(
            "ZB Launch Ball",
            "Push distance",
            "How far forward counts as a push.",
            8,
            3,
            number(2, 0, 1000, 1000, "inch"),
        ),
        launch_ball,
    ),
    field(
        "TV ON",
        "Status pin",
        "From the circuit that sees the power come on.",
        9,
        0,
        DIGITAL,
    ),
    field("TV ON", "Latch pin", "", 9, 1, DIGITAL),
    field("TV ON", "Relay pin", "", 9, 2, DIGITAL),
    field(
        "TV ON",
        "Delay",
        "Between power on and switching the TVs on; 0 turns the feature off.",
        9,
        3,
        number(2, 0, 65535, 100, "s"),
    ),
    field("Remote control", "Receiver pin", "", 17, 0, INTERRUPT),
    field("Remote control", "Transmitter pin", "", 17, 1, PWM_UNIT),
    field(
        "Night mode",
        "Button",
        "The button number that switches night mode; 0 is none.",
        15,
        0,
        number(1, 0, 48, 1, ""),
    ),
    when(
        field(
            "Night mode",
            "It is an on/off switch",
            "Night mode is on while it is closed. Otherwise each push toggles it.",
            15,
            1,
            Kind::Switch { bit: 1 },
        ),
        night_button,
    ),
    when(
        field(
            "Night mode",
            "Only with the Shift button",
            "",
            15,
            1,
            Kind::Switch { bit: 2 },
        ),
        night_button,
    ),
    field(
        "Night mode",
        "Lamp output",
        "The output that is on in night mode; 0 is none.",
        15,
        2,
        number(1, 0, 128, 1, ""),
    ),
    field(
        "Shift button",
        "Button",
        "Held down, it gives the other buttons their second meaning; 0 is none.",
        16,
        0,
        number(1, 0, 48, 1, ""),
    ),
    when(
        field(
            "Shift button",
            "Its own key",
            "",
            16,
            1,
            Kind::Choice(&[(0, "Only when not used as Shift"), (1, "Always")]),
        ),
        shift_button,
    ),
    field(
        HARDWARE,
        "Board",
        "The board the KL25Z is on. This only changes how pins are named; load the factory settings to set the board up.",
        14,
        0,
        Kind::Choice(BOARDS),
    ),
    when(
        field(HARDWARE, "Power boards", "", 14, 3, number(1, 0, 8, 1, "")),
        power_boards,
    ),
    when(
        field(HARDWARE, "Chime boards", "", 14, 4, number(1, 0, 16, 1, "")),
        power_boards,
    ),
    when(
        field(
            HARDWARE,
            "Mollusk boards",
            "",
            14,
            3,
            number(1, 0, 8, 1, ""),
        ),
        mollusks,
    ),
    field(
        HARDWARE,
        "Default PWM frequency",
        "For PWM outputs on the KL25Z's own pins; 0 is the default of 20000.",
        23,
        0,
        number(2, 0, 65535, 1, "Hz"),
    ),
    field(
        "TLC5940 chips",
        "Chips",
        "In the daisy chain; 0 is none. Each adds 16 PWM outputs.",
        10,
        0,
        number(1, 0, 8, 1, ""),
    ),
    when(
        field("TLC5940 chips", "SIN", "", 10, 1, Kind::Pin(Need::SpiMosi)),
        tlc5940,
    ),
    when(
        field("TLC5940 chips", "SCLK", "", 10, 2, Kind::Pin(Need::SpiSclk)),
        tlc5940,
    ),
    when(field("TLC5940 chips", "XLAT", "", 10, 3, DIGITAL), tlc5940),
    when(field("TLC5940 chips", "BLANK", "", 10, 4, DIGITAL), tlc5940),
    when(
        field("TLC5940 chips", "GSCLK", "", 10, 5, PWM_UNIT),
        tlc5940,
    ),
    field(
        "74HC595 chips",
        "Chips",
        "In the daisy chain; 0 is none. Each adds 8 on/off outputs.",
        11,
        0,
        number(1, 0, 16, 1, ""),
    ),
    when(field("74HC595 chips", "SIN", "", 11, 1, DIGITAL), hc595),
    when(field("74HC595 chips", "SCLK", "", 11, 2, DIGITAL), hc595),
    when(field("74HC595 chips", "LATCH", "", 11, 3, DIGITAL), hc595),
    when(field("74HC595 chips", "ENA", "", 11, 4, DIGITAL), hc595),
    field(
        "TLC59116 chips",
        "Chip addresses",
        "One bit for each address in use, 0001 for address 0; 0000 is none. Each chip adds 16 PWM outputs.",
        21,
        0,
        Kind::Hex,
    ),
    when(field("TLC59116 chips", "SDA", "", 21, 2, DIGITAL), tlc59116),
    when(field("TLC59116 chips", "SCL", "", 21, 3, DIGITAL), tlc59116),
    when(
        field("TLC59116 chips", "RESET", "", 21, 4, DIGITAL),
        tlc59116,
    ),
];

/// The fields to show for these settings: those the firmware has and
/// that mean something now.
pub fn shown(s: &Settings) -> impl Iterator<Item = (usize, &'static Field)> {
    FIELDS
        .iter()
        .enumerate()
        .filter(move |(_, f)| s.has(f.id) && (f.applies)(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Settings {
        let mut s = Settings::default();
        for id in 1..=23 {
            s.set(Id::one(id), vec![]);
        }
        s
    }

    fn named(section: &str, name: &str) -> &'static Field {
        FIELDS
            .iter()
            .find(|f| f.section == section && f.name == name)
            .unwrap()
    }

    #[test]
    fn every_field_reads_back_what_it_writes_and_touches_nothing_else() {
        for f in FIELDS {
            let mut s = all();
            let value = match f.kind {
                Kind::Switch { .. } => 1,
                Kind::Number { max, .. } => max,
                Kind::Hex | Kind::Key => 0xABCD,
                Kind::Choice(options) => options.last().unwrap().0,
                Kind::Pin(_) => 0xFF,
            };
            f.write(&mut s, value);
            assert_eq!(f.read(&s), value, "{} {}", f.section, f.name);
            f.write(&mut s, 0);
            assert_eq!(s, all(), "{} {}", f.section, f.name);
        }
    }

    #[test]
    fn fields_of_a_section_are_together() {
        let mut seen: Vec<&str> = Vec::new();
        for f in FIELDS {
            if seen.last() != Some(&f.section) {
                assert!(!seen.contains(&f.section), "{} is split", f.section);
                seen.push(f.section);
            }
        }
    }

    #[test]
    fn typed_values_are_checked_and_scaled() {
        let interval = named("Joystick", "Report interval");
        assert_eq!(interval.parse("8.333"), Ok(8333));
        assert_eq!(interval.parse(" 8,5 "), Ok(8500));
        assert_eq!(interval.parse("0").unwrap_err(), "1 to 100 ms");
        assert!(interval.parse("fast").is_err() && interval.parse("NaN").is_err());
        let mut s = all();
        interval.write(&mut s, 8333);
        assert_eq!(interval.text(&s), "8.333");
        let vendor = named(USB, "Vendor ID");
        assert_eq!(vendor.parse("fafa"), Ok(0xFAFA));
        assert!(vendor.parse("12345").is_err());
    }

    #[test]
    fn a_switch_leaves_its_neighbours_alone() {
        let mut s = all();
        named("Calibration button", "Button").write(&mut s, 1);
        named("Calibration button", "Lamp").write(&mut s, 1);
        named("Calibration button", "Button").write(&mut s, 0);
        assert_eq!(s.byte(Id::one(7), 0), 2);
    }

    #[test]
    fn only_the_pins_of_the_chosen_sensor_are_shown() {
        let mut s = all();
        let pins = |s: &Settings| -> Vec<&str> {
            shown(s)
                .filter(|(_, f)| f.id == Id::one(6))
                .map(|(_, f)| f.name)
                .collect()
        };
        assert!(pins(&s).is_empty());
        s.set_byte(SENSOR, 0, 5);
        assert_eq!(pins(&s), ["Wiper"]);
        s.set_byte(SENSOR, 0, 11);
        assert_eq!(pins(&s), ["fM", "OS", "ICG", "SH"]);
    }

    #[test]
    fn what_the_firmware_lacks_is_not_shown() {
        let mut s = Settings::default();
        s.set(Id::one(2), vec![1]);
        assert_eq!(shown(&s).count(), 1);
    }
}
