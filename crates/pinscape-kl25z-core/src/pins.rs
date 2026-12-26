//! The KL25Z's pins that can be assigned, and what each can do.

pub use crate::tables::PINS;
use crate::tables::{BOARD_OUTPUTS, BOARD_PINS};
use crate::text::Text;
use crate::{mark, say};

/// Not connected.
pub const NC: u8 = 0xFF;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spi {
    Mosi,
    Sclk,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pin {
    /// As the protocol numbers it: port in the top 3 bits, pin below.
    pub wire: u8,
    pub name: &'static str,
    /// Where it is on the board, such as "J1-2".
    pub place: &'static str,
    /// The timer unit and channel behind it. Pins that share a channel
    /// can't both be PWM outputs.
    pub pwm: Option<(u8, u8)>,
    pub analog: bool,
    pub interrupt: bool,
    pub spi: Option<Spi>,
    pub led: bool,
}

/// What a function needs from its pin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    Digital,
    Analog,
    Interrupt,
    Pwm,
    /// PWM at a frequency of its own, which takes the whole timer unit.
    PwmUnit,
    SpiMosi,
    SpiSclk,
}

impl Need {
    pub fn met_by(self, pin: &Pin) -> bool {
        match self {
            Self::Digital => true,
            Self::Analog => pin.analog,
            Self::Interrupt => pin.interrupt,
            Self::Pwm | Self::PwmUnit => pin.pwm.is_some(),
            Self::SpiMosi => pin.spi == Some(Spi::Mosi),
            Self::SpiSclk => pin.spi == Some(Spi::Sclk),
        }
    }

    pub fn describe(self) -> &'static str {
        match self {
            Self::Digital => mark!("a digital pin"),
            Self::Analog => mark!("an analog input"),
            Self::Interrupt => mark!("an interrupt input"),
            Self::Pwm | Self::PwmUnit => mark!("a PWM output"),
            Self::SpiMosi => mark!("an SPI data output (MOSI)"),
            Self::SpiSclk => mark!("an SPI clock output (SCLK)"),
        }
    }
}

pub fn find(wire: u8) -> Option<&'static Pin> {
    PINS.iter().find(|p| p.wire == wire)
}

/// "PTE29", also for a pin that is on no header, or "Not connected".
pub fn name(wire: u8) -> Text {
    let (port, pin) = (wire >> 5, wire & 0x1F);
    if port > 4 {
        return say!("Not connected");
    }
    Text::Plain(format!("PT{}{pin}", char::from(b'A' + port)))
}

pub fn parse(name: &str) -> Option<u8> {
    let rest = name.trim().to_uppercase();
    let mut rest = rest.strip_prefix("PT")?.chars();
    let port = u8::try_from(rest.next()?)
        .ok()?
        .checked_sub(b'A')
        .filter(|p| *p <= 4)?;
    let pin: u8 = rest.as_str().parse().ok().filter(|p| *p < 32)?;
    Some(port << 5 | pin)
}

/// The board's own name for an output of `kind` on `pin`, with its
/// connector.
pub fn board_output(board: u8, kind: u8, pin: u8) -> Option<(&'static str, &'static str)> {
    let found = BOARD_OUTPUTS
        .iter()
        .find(|o| (o.0, o.1, o.2) == (board, kind, pin));
    found.map(|o| (o.3, o.4))
}

/// What the board connects a pin to.
pub fn board_pin(board: u8, pin: u8) -> Option<&'static str> {
    BOARD_PINS
        .iter()
        .find(|p| (p.0, p.1) == (board, pin))
        .map(|p| p.2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_numbers_agree_for_every_pin() {
        for pin in PINS {
            assert_eq!(name(pin.wire), pin.name);
            assert_eq!(parse(pin.name), Some(pin.wire));
        }
        assert_eq!(PINS.len(), 55);
    }

    #[test]
    fn what_is_no_pin_is_refused() {
        for bad in ["", "PT", "PTF1", "PTA32", "PTA", "A1", "PT\u{e9}1"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert_eq!(name(NC), "Not connected");
    }

    #[test]
    fn a_need_is_met_by_the_right_pins() {
        let pin = |n| find(parse(n).unwrap()).unwrap();
        assert!(Need::Analog.met_by(pin("PTB0")) && !Need::Analog.met_by(pin("PTC5")));
        assert!(Need::SpiSclk.met_by(pin("PTC5")) && !Need::SpiMosi.met_by(pin("PTC5")));
        assert!(Need::Interrupt.met_by(pin("PTA13")) && !Need::Interrupt.met_by(pin("PTE0")));
        assert!(Need::PwmUnit.met_by(pin("PTA1")) && !Need::Pwm.met_by(pin("PTC5")));
    }

    #[test]
    fn a_board_names_its_connectors() {
        assert_eq!(board_output(1, 3, 15), Some(("Strobe", "JP9-1")));
        let button = parse("PTE30").unwrap();
        assert_eq!(board_pin(4, button), Some("Button 1"));
        assert_eq!(board_pin(0, button), None);
    }
}
