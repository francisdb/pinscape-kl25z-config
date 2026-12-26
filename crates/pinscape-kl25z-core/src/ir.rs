//! Remote control codes: learned from a remote, stored in slots, sent.

use crate::names::Key;
use crate::protocol::Fields;
use crate::settings::{Id, Settings};
use crate::text::Text;
use crate::{mark, say};

const PROTOCOLS: [&str; 29] = [
    mark!("No protocol"),
    "NEC32",
    "NEC32X",
    "NEC48",
    "Philips-RC5",
    "Philips-RC6",
    "Kaseikyo48",
    "Kaseikyo56",
    "Denon-K",
    "Fujitsu48",
    "Fujitsu56",
    "JVC48",
    "JVC56",
    "Mitsubishi-K",
    "Panasonic48",
    "Panasonic56",
    "Sharp-K",
    "Teac-K",
    "Denon15",
    "Pioneer",
    "Samsung20",
    "Samsung36",
    "Sony8",
    "Sony12",
    mark!("Unassigned"),
    "Sony15",
    "Sony20",
    "OrtekMCE",
    "Lutron",
];

pub fn protocol_name(protocol: u8) -> &'static str {
    PROTOCOLS
        .get(usize::from(protocol))
        .copied()
        .unwrap_or(mark!("Unknown protocol"))
}

/// Send the code when the cabinet is switched on.
pub const TV_ON: u8 = 0x01;
/// The remote repeats with a short "ditto" code.
pub const DITTOS: u8 = 0x02;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Code {
    pub protocol: u8,
    pub flags: u8,
    pub code: u64,
}

impl std::fmt::Display for Code {
    /// As the Windows tool writes it: protocol, flags and code in hex.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:X}.{:X}.{:X}", self.protocol, self.flags, self.code)
    }
}

impl std::str::FromStr for Code {
    type Err = Text;

    fn from_str(text: &str) -> Result<Self, Text> {
        let wrong =
            || say!("write a code as protocol.flags.code, each in hex, such as 1.2.20DF10EF");
        let parts: Vec<&str> = text.trim().split('.').collect();
        let [protocol, flags, code] = parts.as_slice() else {
            return Err(wrong());
        };
        Ok(Self {
            protocol: u8::from_str_radix(protocol, 16).map_err(|_| wrong())?,
            flags: u8::from_str_radix(flags, 16).map_err(|_| wrong())?,
            code: u64::from_str_radix(code, 16).map_err(|_| wrong())?,
        })
    }
}

/// A remote control slot in the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Slot {
    pub code: Code,
    /// Sent to the PC when the receiver sees the code.
    pub key: Key,
}

impl Slot {
    pub fn get(s: &Settings, slot: u8) -> Self {
        let (high, low, control) = (Id::at(250, slot), Id::at(251, slot), Id::at(252, slot));
        let code = u64::from(s.number(high, 0, 4)) << 32 | u64::from(s.number(low, 1, 4));
        Self {
            code: Code {
                protocol: s.byte(low, 0),
                flags: s.byte(control, 0),
                code,
            },
            key: Key {
                kind: s.byte(control, 1),
                code: s.byte(control, 2),
            },
        }
    }

    pub fn put(self, s: &mut Settings, slot: u8) {
        let (high, low, control) = (Id::at(250, slot), Id::at(251, slot), Id::at(252, slot));
        let bytes = self.code.code.to_le_bytes();
        let (l, h) = bytes.split_at(4);
        s.set_byte(low, 0, self.code.protocol);
        for (at, byte) in l.iter().enumerate() {
            s.set_byte(low, 1 + at, *byte);
        }
        for (at, byte) in h.iter().enumerate() {
            s.set_byte(high, at, *byte);
        }
        s.set_byte(control, 0, self.code.flags);
        s.set_byte(control, 1, self.key.kind);
        s.set_byte(control, 2, self.key.code);
    }
}

/// A report while learning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Learning {
    /// Light seen, in microseconds: true for on.
    Raw(Vec<(bool, u32)>),
    Learned(Code),
    /// Nothing recognized in time.
    TimedOut,
}

impl Learning {
    pub fn parse(report: &[u8]) -> Option<Self> {
        let f = Fields(report);
        if f.u16(0)? != 0xA200 {
            return None;
        }
        Some(match f.u8(2)? {
            0 => Self::TimedOut,
            0xFF => Self::Learned(Code {
                protocol: f.u8(3)?,
                flags: f.u8(4)?,
                code: u64::from(f.u32(5)?) | u64::from(f.u32(9)?) << 32,
            }),
            count => {
                let raw = (0..usize::from(count)).map_while(|i| f.u16(3 + 2 * i));
                Self::Raw(raw.map(|r| (r & 1 != 0, u32::from(r & !1) * 2)).collect())
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_written_and_read_the_same() {
        let code = Code {
            protocol: 0x1A,
            flags: 2,
            code: 0xFFEE_DDCC_BBAA_9988,
        };
        assert_eq!(code.to_string(), "1A.2.FFEEDDCCBBAA9988");
        assert_eq!(code.to_string().parse(), Ok(code));
        for bad in [
            "",
            "1.2",
            "1.2.3.4",
            "1.2.G",
            "100.0.1",
            "1.2.1FFFFFFFFFFFFFFFF",
        ] {
            assert!(bad.parse::<Code>().is_err(), "{bad}");
        }
    }

    #[test]
    fn a_slot_is_spread_over_three_variables() {
        let mut s = Settings::default();
        for variable in 250..=252 {
            s.set(Id::at(variable, 3), vec![]);
        }
        let code = Code {
            protocol: 5,
            flags: TV_ON,
            code: 0x0102_0304_0506_0708,
        };
        let slot = Slot {
            code,
            key: Key { kind: 2, code: 30 },
        };
        slot.put(&mut s, 3);
        assert_eq!(Slot::get(&s, 3), slot);
        assert_eq!(s.get(Id::at(251, 3)), Some([5, 8, 7, 6, 5].as_slice()));
        assert_eq!(s.get(Id::at(250, 3)), Some([4, 3, 2, 1, 0].as_slice()));
    }

    #[test]
    fn reports_while_learning_are_read() {
        assert_eq!(Learning::parse(&[0, 0xA2, 0, 0]), Some(Learning::TimedOut));
        let raw = Learning::parse(&[0, 0xA2, 2, 0x29, 0x23, 0x94, 0x11]);
        assert_eq!(raw, Some(Learning::Raw(vec![(true, 18000), (false, 9000)])));
        let code = Learning::parse(&[0, 0xA2, 0xFF, 1, 2, 8, 7, 6, 5, 4, 3, 2, 1]);
        let expected = Code {
            protocol: 1,
            flags: 2,
            code: 0x0102_0304_0506_0708,
        };
        assert_eq!(code, Some(Learning::Learned(expected)));
        assert_eq!(Learning::parse(&[0, 0x98, 0]), None);
    }

    #[test]
    fn protocols_have_names() {
        assert_eq!(protocol_name(1), "NEC32");
        assert_eq!(protocol_name(28), "Lutron");
        assert_eq!(protocol_name(99), "Unknown protocol");
    }
}
