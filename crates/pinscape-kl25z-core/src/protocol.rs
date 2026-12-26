//! The messages on the wire. Reports from the device are taken without a
//! report ID; the firmware's control interface has none.

use crate::mark;

/// A message to the device is always eight bytes, as an LedWiz takes.
pub type Command = [u8; 8];

/// Special requests: the second byte of a type 65 message.
pub mod request {
    pub const CALIBRATE_PLUNGER: u8 = 2;
    pub const PLUNGER_STATUS: u8 = 3;
    pub const CONFIG_REPORT: u8 = 4;
    pub const ALL_OUTPUTS_OFF: u8 = 5;
    pub const SAVE_CONFIG: u8 = 6;
    pub const DEVICE_ID: u8 = 7;
    pub const NIGHT_MODE: u8 = 8;
    pub const QUERY_VARIABLE: u8 = 9;
    pub const BUILD_INFO: u8 = 10;
    pub const TV_RELAY: u8 = 11;
    pub const LEARN_IR: u8 = 12;
    pub const BUTTON_STATUS: u8 = 13;
    pub const CENTER_ACCELEROMETER: u8 = 14;
    pub const IR_CODE_START: u8 = 15;
    pub const IR_CODE_SEND: u8 = 16;
    pub const IR_SLOT_SEND: u8 = 17;
}

/// Configuration variables the tool reads or writes by name.
pub mod variable {
    /// Describes the others: how many scalars and arrays there are.
    pub const DESCRIBE: u8 = 0;
    pub const UNIT: u8 = 2;
    pub const JOYSTICK: u8 = 3;
    pub const PLUNGER_SENSOR: u8 = 5;
    pub const PLUNGER_CALIBRATION: u8 = 13;
    pub const PLUNGER_FILTERS: u8 = 19;
    pub const PLUNGER_BAR_CODE: u8 = 20;
    pub const DIAGNOSTICS: u8 = 220;
    pub const IR_CONTROL: u8 = 252;
    pub const SHIFTED_BUTTONS: u8 = 253;
    pub const BUTTONS: u8 = 254;
    pub const OUTPUTS: u8 = 255;
}

/// A type 65 message. Arguments past the sixth do not fit and are left out.
pub fn special(id: u8, args: &[u8]) -> Command {
    message(65, id, args)
}

/// A type 66 message: sets a variable in the device's RAM. It is lost at
/// the next reboot unless the configuration is saved.
pub fn set_variable(id: u8, value: &[u8]) -> Command {
    message(66, id, value)
}

/// Sets the brightness of the seven outputs from `7 * bank + 1`.
pub fn set_outputs(bank: u8, levels: &[u8]) -> Command {
    let mut levels = levels.iter().copied();
    message(
        200u8.saturating_add(bank),
        levels.next().unwrap_or(0),
        &levels.collect::<Vec<u8>>(),
    )
}

fn message(kind: u8, id: u8, args: &[u8]) -> Command {
    let mut out = [0; 8];
    let bytes = [kind, id].into_iter().chain(args.iter().copied());
    for (to, from) in out.iter_mut().zip(bytes) {
        *to = from;
    }
    out
}

/// Reads fields from a report, `None` past its end: older firmware sends
/// shorter reports.
#[derive(Clone, Copy)]
pub struct Fields<'a>(pub &'a [u8]);

impl Fields<'_> {
    pub fn u8(self, at: usize) -> Option<u8> {
        self.0.get(at).copied()
    }
    pub fn u16(self, at: usize) -> Option<u16> {
        Some(u16::from_le_bytes([self.u8(at)?, self.u8(at + 1)?]))
    }
    pub fn i16(self, at: usize) -> Option<i16> {
        Some(i16::from_le_bytes([self.u8(at)?, self.u8(at + 1)?]))
    }
    pub fn u24(self, at: usize) -> Option<u32> {
        Some(u32::from(self.u16(at)?) | u32::from(self.u8(at + 2)?) << 16)
    }
    pub fn u32(self, at: usize) -> Option<u32> {
        Some(u32::from(self.u16(at)?) | u32::from(self.u16(at + 2)?) << 16)
    }
}

/// A regular joystick report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Joystick {
    pub plunger_enabled: bool,
    pub night_mode: bool,
    pub tv: u8,
    pub learning_ir: bool,
    /// The device just wrote its configuration to flash.
    pub saved: bool,
    pub buttons: u32,
    pub x: i16,
    pub y: i16,
    pub z: i16,
    /// Of the nudge and the plunger, when the device sends it.
    pub velocity: Option<[i16; 3]>,
}

impl Joystick {
    /// `format` is the axis format setting, which says what is where.
    /// `None` for a special report: those have the high bit of the second
    /// byte set.
    pub fn parse(report: &[u8], format: u8) -> Option<Self> {
        let f = Fields(report);
        if f.u8(1)? & 0x80 != 0 {
            return None;
        }
        let status = f.u8(0)?;
        // Older firmware sends no axes past the first three.
        let first = [f.i16(8)?, f.i16(10)?, f.i16(12)?];
        let second = [14, 16, 18].map(|at| f.i16(at).unwrap_or(0));
        let [x, y, z] = if format == 1 { second } else { first };
        Some(Self {
            plunger_enabled: status & 0x01 != 0,
            night_mode: status & 0x02 != 0,
            tv: status >> 2 & 0x07,
            learning_ir: status & 0x20 != 0,
            saved: status & 0x40 != 0,
            buttons: f.u32(4)?,
            x,
            y,
            z,
            velocity: (format == 2).then_some(second),
        })
    }

    pub fn tv_status(&self) -> &'static str {
        match self.tv {
            0 => mark!("Not reported"),
            1 => mark!("Power is on"),
            2 | 3 => mark!("Power is off"),
            4 => mark!("Power came on, counting down"),
            5 => mark!("The relay is on"),
            6 => mark!("Sending remote control codes"),
            _ => mark!("Unknown"),
        }
    }
}

/// The plunger sensor's status, put together from several reports.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlungerStatus {
    /// Pixels in the sensor's image; 0 for a sensor that takes none.
    pub pixels: u16,
    /// In the sensor's native units; `None` when it can't tell.
    pub position: Option<u16>,
    /// What `position` is out of.
    pub scale: u16,
    /// Which way the image shows the sensor to be: `None` when unclear.
    pub reversed: Option<bool>,
    pub calibrating: bool,
    pub scan_time_us: u32,
    pub processing_us: u32,
    /// Only newer firmware measures it.
    pub speed: Option<i16>,
    /// The second report: the jitter window and the reading before it.
    pub filter: Option<Filter>,
    pub exposure_us: u16,
    pub detail: Option<Detail>,
    /// The brightness of each pixel, for a sensor that takes an image.
    pub image: Vec<u8>,
}

/// What only some sensors report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Detail {
    BarCode(BarCode),
    Quadrature { a: bool, b: bool },
    Proximity { filtered: u16, raw: u16 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BarCode {
    pub bits: u8,
    /// Where in the image the first bit starts, and how wide each is.
    pub start: u16,
    pub width: u8,
    pub code: u16,
    /// The bits that could be read.
    pub readable: u16,
}

impl BarCode {
    /// The bits from the first, `None` for one that can't be read.
    pub fn values(&self) -> Vec<Option<bool>> {
        let bits = (0..self.bits.min(16)).rev().map(|i| 1u16 << i);
        bits.map(|bit| (self.readable & bit != 0).then_some(self.code & bit != 0))
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Filter {
    pub low: u16,
    pub high: u16,
    pub raw: u16,
}

impl PlungerStatus {
    pub fn parse(report: &[u8]) -> Option<Self> {
        let f = Fields(report);
        if f.u16(0)? != 0x87FF || f.u8(2)? != 0 {
            return None;
        }
        let pixels = f.u16(3)?;
        let flags = f.u8(7)?;
        let position = f.u16(5)?;
        Some(Self {
            pixels,
            position: (position != 0xFFFF).then_some(position),
            // Until the second report says better: the image's width, or
            // the scale firmware without that report used.
            scale: if pixels == 0 { 4096 } else { pixels },
            reversed: match flags & 0x03 {
                1 => Some(false),
                2 => Some(true),
                _ => None,
            },
            calibrating: flags & 0x04 != 0,
            scan_time_us: f.u24(8)?.saturating_mul(10),
            processing_us: f.u24(11).unwrap_or(0).saturating_mul(10),
            speed: if flags & 0x08 != 0 { f.i16(14) } else { None },
            image: vec![0; if flags & 0x04 != 0 { 0 } else { pixels.into() }],
            ..Self::default()
        })
    }

    /// Takes in a report that follows the first; false when it is not
    /// about the plunger.
    pub fn add(&mut self, report: &[u8]) -> bool {
        self.add_part(report).unwrap_or(false)
    }

    fn add_part(&mut self, report: &[u8]) -> Option<bool> {
        let f = Fields(report);
        let head = f.u16(0)?;
        if head & 0xF800 != 0x8000 {
            return Some(false);
        }
        if head != 0x87FF {
            let start = usize::from(head & 0x07FF);
            let pixels = report.iter().skip(2);
            for (to, from) in self.image.iter_mut().skip(start).zip(pixels) {
                *to = *from;
            }
            return Some(true);
        }
        match f.u8(2)? {
            1 => {
                self.filter = Some(Filter {
                    low: f.u16(5)?,
                    high: f.u16(7)?,
                    raw: f.u16(9)?,
                });
                self.exposure_us = f.u16(11).unwrap_or(0);
                if f.u16(3)? != 0 {
                    self.scale = f.u16(3)?;
                }
            }
            2 => {
                self.detail = Some(Detail::BarCode(BarCode {
                    bits: f.u8(3)?,
                    start: f.u16(5)?,
                    width: f.u8(7)?,
                    code: f.u16(8)?,
                    readable: f.u16(10)?,
                }));
            }
            3 => {
                self.detail = Some(Detail::Quadrature {
                    a: f.u8(3)? != 0,
                    b: f.u8(4)? != 0,
                })
            }
            4 => {
                self.detail = Some(Detail::Proximity {
                    filtered: f.u16(3)?,
                    raw: f.u16(5)?,
                })
            }
            // A later firmware's; nothing here can show it.
            _ => {}
        }
        Some(true)
    }

    /// Whether this report holds the last pixels of the image.
    pub fn is_last(&self, report: &[u8]) -> bool {
        let head = Fields(report).u16(0).unwrap_or(0);
        let end = usize::from(head & 0x07FF) + report.len().saturating_sub(2);
        head & 0xF800 == 0x8000 && head != 0x87FF && end >= self.image.len()
    }

    /// The position as a part of the sensor's range, 0 to 1.
    pub fn fraction(&self) -> Option<f32> {
        let position = f32::from(self.position?);
        Some((position / f32::from(self.scale.max(1))).clamp(0.0, 1.0))
    }
}

/// Plunger calibration (variable 13), on a scale of 0 to 65535 whatever
/// the sensor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Calibration {
    /// Where the plunger rests.
    pub park: u16,
    /// Pulled all the way back.
    pub max: u16,
    pub release_ms: u8,
    pub calibrated: bool,
}

impl Calibration {
    pub fn parse(value: &[u8]) -> Option<Self> {
        let f = Fields(value);
        Some(Self {
            park: f.u16(0)?,
            max: f.u16(2)?,
            release_ms: f.u8(4)?,
            calibrated: f.u8(5)? != 0,
        })
    }

    pub fn to_bytes(self) -> [u8; 6] {
        let [p0, p1] = self.park.to_le_bytes();
        let [m0, m1] = self.max.to_le_bytes();
        [p0, p1, m0, m1, self.release_ms, u8::from(self.calibrated)]
    }

    /// How far the plunger travels, as a part of the sensor's range.
    pub fn travel(&self) -> f32 {
        f32::from(self.max.saturating_sub(self.park)) / 65535.0
    }

    /// The firmware falls back to a sixth of the range and all of it when
    /// it saw no usable movement, and a real pull is never this short.
    pub fn looks_wrong(&self) -> bool {
        (self.max == 0xFFFF && self.park == 0xFFFF / 6) || self.travel() < 0.1
    }
}

/// Plunger filters (variable 19).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Filters {
    pub jitter: u16,
    pub reversed: bool,
    /// Whether this firmware can reverse the sensor.
    pub can_reverse: bool,
}

impl Filters {
    pub fn parse(value: &[u8]) -> Option<Self> {
        let f = Fields(value);
        let flags = f.u8(2)?;
        Some(Self {
            jitter: f.u16(0)?,
            reversed: flags & 0x01 != 0,
            can_reverse: flags & 0x80 != 0,
        })
    }

    pub fn to_bytes(self) -> [u8; 3] {
        let [low, high] = self.jitter.to_le_bytes();
        [low, high, u8::from(self.reversed)]
    }
}

/// The configuration report (request 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ConfigReport {
    pub outputs: u16,
    /// False while the firmware runs on its factory defaults.
    pub configured: bool,
    /// The joystick reports say when a save succeeded.
    pub reports_save: bool,
    pub free_ram: Option<u16>,
}

impl ConfigReport {
    pub fn parse(report: &[u8]) -> Option<Self> {
        let f = Fields(report);
        if f.u16(0)? != 0x8800 {
            return None;
        }
        let flags = f.u8(11)?;
        Some(Self {
            outputs: f.u16(2)?,
            configured: flags & 0x01 != 0,
            reports_save: flags & 0x08 != 0,
            free_ram: f.u16(12),
        })
    }
}

/// When the firmware was built, which is how its versions are told apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Build {
    pub date: u32,
    pub time: u32,
}

impl Build {
    pub fn parse(report: &[u8]) -> Option<Self> {
        let f = Fields(report);
        if f.u16(0)? != 0xA000 {
            return None;
        }
        Some(Self {
            date: f.u32(2)?,
            time: f.u32(6)?,
        })
    }
}

impl std::fmt::Display for Build {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (d, t) = (self.date, self.time);
        write!(f, "{:04}-{:02}-{:02}", d / 10000, d / 100 % 100, d % 100)?;
        write!(f, " {:02}:{:02}", t / 10000, t / 100 % 100)
    }
}

/// Which button inputs are closed (request 13): the wiring, before any
/// key assignment, shift or pulse mode.
pub fn parse_buttons(report: &[u8]) -> Option<Vec<bool>> {
    let f = Fields(report);
    if f.u16(0)? != 0xA100 {
        return None;
    }
    (0..usize::from(f.u8(2)?))
        .map(|i| Some(f.u8(3 + i / 8)? & (1 << (i % 8)) != 0))
        .collect()
}

/// The plunger sensor's name, from the first byte of variable 5.
pub fn sensor_name(kind: u8) -> &'static str {
    match kind {
        0 => mark!("None"),
        1 => mark!("TSL1410R (image)"),
        3 => mark!("TSL1412S (image)"),
        5 => mark!("Potentiometer"),
        6 => mark!("AEDR-8300 (quadrature)"),
        8 => mark!("TSL1401CL (bar code)"),
        9 => mark!("VL6180X (distance)"),
        10 => mark!("AEAT-6012 (rotary)"),
        11 => mark!("TCD1103 (image)"),
        12 => mark!("VCNL4010 (proximity)"),
        _ => mark!("Unknown sensor"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_eight_bytes_and_drops_what_does_not_fit() {
        assert_eq!(special(9, &[13]), [65, 9, 13, 0, 0, 0, 0, 0]);
        assert_eq!(
            set_variable(1, &[1, 2, 3, 4, 5, 6, 7]),
            [66, 1, 1, 2, 3, 4, 5, 6]
        );
    }

    #[test]
    fn a_joystick_report_is_read_and_a_special_one_is_not() {
        let report = [0x43, 0, 0, 0, 0x05, 0, 0, 0x80, 0xFF, 0xFF, 2, 0, 0, 0x10];
        let j = Joystick::parse(&report, 0).unwrap();
        assert!(j.plunger_enabled && j.night_mode && j.saved);
        assert_eq!((j.buttons, j.x, j.y, j.z), (0x8000_0005, -1, 2, 4096));
        assert_eq!(Joystick::parse(&[0xFF, 0x87, 0, 0], 0), None);
        assert_eq!(Joystick::parse(&report[..13], 0), None);
    }

    #[test]
    fn a_plunger_status_is_read_with_its_second_report() {
        let first = [
            0xFF, 0x87, 0, 0, 0, 0x00, 0x40, 0x0C, 0x64, 0, 0, 0, 0, 0, 0xFE, 0xFF,
        ];
        let mut s = PlungerStatus::parse(&first).unwrap();
        assert_eq!((s.position, s.scale), (Some(0x4000), 4096));
        assert!(s.calibrating && s.reversed.is_none());
        assert_eq!((s.scan_time_us, s.speed), (1000, Some(-2)));
        assert!(!s.add(&report_of_a_joystick()));
        assert!(s.add(&[0xFF, 0x87, 1, 0xFF, 0xFF, 1, 0, 2, 0, 3, 0]));
        assert_eq!(s.scale, 65535);
        assert_eq!(
            s.filter,
            Some(Filter {
                low: 1,
                high: 2,
                raw: 3
            })
        );
        assert!((s.fraction().unwrap() - 0.25).abs() < 0.001);
    }

    fn report_of_a_joystick() -> [u8; 22] {
        let mut report = [0; 22];
        report[14..20].copy_from_slice(&[1, 0, 2, 0, 3, 0]);
        report
    }

    #[test]
    fn the_axes_are_where_the_setting_says() {
        let report = report_of_a_joystick();
        let axes = |format| {
            let j = Joystick::parse(&report, format).unwrap();
            ((j.x, j.y, j.z), j.velocity)
        };
        assert_eq!(axes(0), ((0, 0, 0), None));
        assert_eq!(axes(1), ((1, 2, 3), None));
        assert_eq!(axes(2), ((0, 0, 0), Some([1, 2, 3])));
        // The shorter reports of old firmware.
        assert!(Joystick::parse(&report[..14], 0).is_some());
    }

    #[test]
    fn an_image_is_put_together_from_its_parts() {
        let first = [0xFF, 0x87, 0, 25, 0, 5, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0];
        let mut s = PlungerStatus::parse(&first).unwrap();
        assert_eq!((s.image.len(), s.reversed), (25, Some(false)));
        let (mut one, mut two) = ([7u8; 22], [9u8; 22]);
        one[..2].copy_from_slice(&[0, 0x80]);
        two[..2].copy_from_slice(&[20, 0x80]);
        assert!(s.add(&one) && !s.is_last(&one));
        assert!(s.add(&two) && s.is_last(&two));
        assert_eq!(
            (s.image[19], s.image[20], s.image[24], s.image.len()),
            (7, 9, 9, 25)
        );
        // One that points past the end does no harm.
        assert!(s.add(&[0xFE, 0x87, 1, 1]));
    }

    #[test]
    fn details_of_some_sensors_are_read() {
        let mut s = PlungerStatus::default();
        assert!(s.add(&[0xFF, 0x87, 2, 3, 1, 10, 0, 4, 0b101, 0, 0b110, 0]));
        let Some(Detail::BarCode(code)) = s.detail else {
            panic!("{:?}", s.detail)
        };
        assert_eq!((code.start, code.width), (10, 4));
        assert_eq!(code.values(), [Some(true), Some(false), None]);
        assert!(s.add(&[0xFF, 0x87, 3, 1, 0]));
        assert_eq!(s.detail, Some(Detail::Quadrature { a: true, b: false }));
        assert!(s.add(&[0xFF, 0x87, 4, 1, 1, 2, 0]));
        assert_eq!(
            s.detail,
            Some(Detail::Proximity {
                filtered: 257,
                raw: 2
            })
        );
        // Cut short, or not known yet.
        assert!(!s.add(&[0xFF, 0x87, 4, 1]));
        assert!(s.add(&[0xFF, 0x87, 9, 1]));
    }

    #[test]
    fn outputs_are_set_in_sevens() {
        assert_eq!(set_outputs(2, &[1, 2, 3]), [202, 1, 2, 3, 0, 0, 0, 0]);
        assert_eq!(set_outputs(0, &[9; 20]), [200, 9, 9, 9, 9, 9, 9, 9]);
    }

    #[test]
    fn no_position_is_not_a_position() {
        let first = [0xFF, 0x87, 0, 0, 0, 0xFF, 0xFF, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(PlungerStatus::parse(&first).unwrap().position, None);
    }

    #[test]
    fn a_calibration_survives_the_wire_and_a_bad_one_shows() {
        let good = Calibration {
            park: 9000,
            max: 52000,
            release_ms: 70,
            calibrated: true,
        };
        assert_eq!(Calibration::parse(&good.to_bytes()), Some(good));
        assert!(!good.looks_wrong());
        assert!(Calibration { max: 9500, ..good }.looks_wrong());
        assert!(Calibration { max: 100, ..good }.looks_wrong());
        assert!(
            Calibration {
                park: 0xFFFF / 6,
                max: 0xFFFF,
                ..good
            }
            .looks_wrong()
        );
    }

    #[test]
    fn the_build_and_the_buttons_are_read() {
        let mut report = vec![0x00, 0xA0];
        report.extend(20210316u32.to_le_bytes());
        report.extend(90507u32.to_le_bytes());
        assert_eq!(
            Build::parse(&report).unwrap().to_string(),
            "2021-03-16 09:05"
        );
        let buttons = parse_buttons(&[0x00, 0xA1, 10, 0x01, 0x02]).unwrap();
        assert_eq!(buttons.len(), 10);
        assert!(buttons[0] && !buttons[1] && buttons[9]);
    }
}
