//! A connected controller: requests, and the replies picked out of the
//! joystick reports it keeps sending.

use std::time::{Duration, Instant};

use crate::ir::{Code, Learning};
use crate::protocol::{
    Build, Calibration, Command, ConfigReport, Fields, Filters, Joystick, PlungerStatus,
    parse_buttons, request, set_outputs, set_variable, special, variable,
};
use crate::say;
use crate::settings::Id;
use crate::text::Text;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Reading or writing failed: usually unplugged.
    Io(Text),
    /// The device is there but did not answer.
    NoReply(&'static str),
    /// The answer makes no sense, or is not what was written.
    Unexpected(Text),
}

impl From<Error> for Text {
    fn from(e: Error) -> Self {
        match e {
            Error::Io(e) => say!("the connection failed: {why}", why: e),
            Error::NoReply(what) => say!("no answer to: {what}", what = what),
            Error::Unexpected(what) => what,
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        Text::from(self.clone()).fmt(f)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// The way to a controller: USB, or the simulated board.
pub trait Transport: Send {
    fn write(&mut self, command: &Command) -> Result<()>;
    /// The next report, or `None` when none came in time.
    fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>>;
    /// The time as this device lives it; the simulated board's runs
    /// ahead in tests.
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// What a controller says about itself.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Info {
    pub unit: Option<u8>,
    pub build: Option<Build>,
    pub cpu_id: Option<String>,
    /// The ID of the programmer chip on the same board.
    pub programmer: Option<String>,
    pub config: ConfigReport,
    pub sensor: u8,
}

pub struct Device {
    link: Box<dyn Transport>,
    /// The axis format setting, once known.
    axes: u8,
    /// The plunger position was seen beyond the scale it should have.
    wide_plunger: bool,
}

const REPORT_WAIT: Duration = Duration::from_millis(100);

impl Device {
    pub fn new(link: Box<dyn Transport>) -> Self {
        Self {
            link,
            axes: 0,
            wide_plunger: false,
        }
    }

    pub fn now(&self) -> Instant {
        self.link.now()
    }

    /// Drops the reports waiting to be read, so that a reply is not
    /// looked for among old ones.
    fn flush(&mut self) -> Result<()> {
        for _ in 0..128 {
            if self.link.read(Duration::ZERO)?.is_none() {
                break;
            }
        }
        Ok(())
    }

    /// Sends a request and waits for the report `parse` accepts.
    fn ask<T>(
        &mut self,
        what: &'static str,
        command: Command,
        parse: impl Fn(&[u8]) -> Option<T>,
    ) -> Result<T> {
        // A report can be lost when the device is busy, so ask twice.
        for _ in 0..2 {
            self.flush()?;
            self.link.write(&command)?;
            for _ in 0..16 {
                if let Some(found) = self.link.read(REPORT_WAIT)?.as_deref().and_then(&parse) {
                    return Ok(found);
                }
            }
        }
        Err(Error::NoReply(what))
    }

    pub fn joystick(&mut self) -> Result<Joystick> {
        self.flush()?;
        for _ in 0..32 {
            let report = self.link.read(REPORT_WAIT)?;
            if let Some(j) = report
                .as_deref()
                .and_then(|r| Joystick::parse(r, self.axes))
            {
                return Ok(j);
            }
        }
        Err(Error::NoReply("joystick report"))
    }

    /// The bytes that hold a setting's value.
    pub fn setting(&mut self, id: Id) -> Result<Vec<u8>> {
        let (mut value, length) = match id.slot {
            0 => (self.variable(id.variable)?, 6),
            slot => (self.array_variable(id.variable, slot)?, 5),
        };
        value.truncate(length);
        Ok(value)
    }

    /// Takes effect in the device's RAM; `save` makes it last.
    pub fn set_setting(&mut self, id: Id, value: &[u8]) -> Result<()> {
        let slot = (id.slot > 0).then_some(id.slot);
        let bytes: Vec<u8> = slot.into_iter().chain(value.iter().copied()).collect();
        self.set(id.variable, &bytes)
    }

    /// A variable's value, without the bytes that name it.
    pub fn variable(&mut self, id: u8) -> Result<Vec<u8>> {
        self.ask(
            "read a setting",
            special(request::QUERY_VARIABLE, &[id]),
            |r| match r {
                [0x00, 0x98, i, value @ ..] if *i == id => Some(value.to_vec()),
                _ => None,
            },
        )
    }

    /// One slot of an array variable; slot 0 holds the number of slots.
    pub fn array_variable(&mut self, id: u8, slot: u8) -> Result<Vec<u8>> {
        self.ask(
            "read a list setting",
            special(request::QUERY_VARIABLE, &[id, slot]),
            |r| match r {
                [0x00, 0x98, i, s, value @ ..] if *i == id && *s == slot => Some(value.to_vec()),
                _ => None,
            },
        )
    }

    pub fn info(&mut self) -> Result<Info> {
        let config = self.config_report()?;
        self.axes = self
            .variable(variable::JOYSTICK)?
            .get(1)
            .copied()
            .unwrap_or(0);
        let sensor = self.variable(variable::PLUNGER_SENSOR)?;
        Ok(Info {
            config,
            sensor: sensor.first().copied().unwrap_or(0),
            // Old firmware may not know these; the rest works without.
            unit: self
                .variable(variable::UNIT)
                .ok()
                .and_then(|v| v.first().copied()),
            build: self
                .ask("build", special(request::BUILD_INFO, &[]), Build::parse)
                .ok(),
            cpu_id: self.id(1).ok().map(|id| in_groups(&id)),
            programmer: self.id(2).ok().map(|id| in_groups(&id)),
        })
    }

    fn config_report(&mut self) -> Result<ConfigReport> {
        self.ask(
            "configuration report",
            special(request::CONFIG_REPORT, &[]),
            ConfigReport::parse,
        )
    }

    fn id(&mut self, which: u8) -> Result<String> {
        self.ask(
            "device ID",
            special(request::DEVICE_ID, &[which]),
            |r| match r {
                [0x00, 0x90, w, id @ ..] if *w == which => {
                    Some(id.get(..10)?.iter().map(|b| format!("{b:02X}")).collect())
                }
                _ => None,
            },
        )
    }

    /// Reads the plunger sensor. An image sensor sends every pixel, or a
    /// smaller image with `quick`; `exposure` adds to its exposure time,
    /// in 100 us.
    pub fn plunger(&mut self, quick: bool, exposure: u8) -> Result<PlungerStatus> {
        let mut status = self.ask(
            "plunger status",
            special(request::PLUNGER_STATUS, &[u8::from(quick), exposure]),
            PlungerStatus::parse,
        )?;
        // The other parts follow at once; how many depends on the sensor
        // and the firmware. Without an image, the next joystick report
        // is the end; an image may have joystick reports in between.
        let mut others = 0;
        let assumed = status.scale;
        while others < if status.image.is_empty() { 1 } else { 32 } {
            let Some(report) = self.link.read(REPORT_WAIT)? else {
                break;
            };
            if !status.add(&report) {
                others += 1;
            } else if !status.image.is_empty() && status.is_last(&report) {
                break;
            }
        }
        // Firmware of around 2021 leaves out the report with the scale,
        // but gives the position on the full scale all the same.
        if status.pixels == 0 && status.filter.is_none() {
            self.wide_plunger |= status.position.is_some_and(|p| p > assumed);
            if self.wide_plunger {
                status.scale = u16::MAX;
            }
        }
        Ok(status)
    }

    pub fn buttons(&mut self) -> Result<Vec<bool>> {
        self.ask(
            "button status",
            special(request::BUTTON_STATUS, &[]),
            parse_buttons,
        )
    }

    pub fn calibration(&mut self) -> Result<Calibration> {
        let value = self.variable(variable::PLUNGER_CALIBRATION)?;
        Calibration::parse(&value)
            .ok_or_else(|| Error::Unexpected(say!("the calibration setting is too short")))
    }

    /// Starts the firmware's own calibration. It runs for about 15
    /// seconds and then saves what it measured, over the old values.
    pub fn start_calibration(&mut self) -> Result<()> {
        self.link.write(&special(request::CALIBRATE_PLUNGER, &[]))
    }

    /// Puts a calibration back, saves it and reboots the device: the
    /// firmware only works out its scale from these values at startup.
    pub fn restore_calibration(&mut self, calibration: Calibration) -> Result<()> {
        self.set(variable::PLUNGER_CALIBRATION, &calibration.to_bytes())?;
        let now = self.calibration()?;
        if now != calibration {
            return Err(Error::Unexpected(say!(
                "the device kept {kept} instead of {sent}; nothing was saved",
                kept = format!("{now:?}"),
                sent = format!("{calibration:?}"),
            )));
        }
        // The firmware leaves them as they are while it restarts.
        self.all_outputs_off()?;
        self.save(true)
    }

    /// `None` when the firmware is too old to have filters.
    pub fn filters(&mut self) -> Result<Option<Filters>> {
        let described = self.variable(variable::DESCRIBE)?;
        if Fields(&described).u8(0) < Some(variable::PLUNGER_FILTERS) {
            return Ok(None);
        }
        Ok(Filters::parse(&self.variable(variable::PLUNGER_FILTERS)?))
    }

    /// Takes effect at once, and is lost at a reboot unless saved.
    pub fn set_filters(&mut self, filters: Filters) -> Result<()> {
        self.set(variable::PLUNGER_FILTERS, &filters.to_bytes())
    }

    /// Sets the outputs whose level differs from `old`, in the groups of
    /// seven that the firmware takes.
    pub fn set_outputs(&mut self, old: &[u8], new: &[u8]) -> Result<()> {
        for (bank, levels) in (0..).zip(new.chunks(7)) {
            let before = old.chunks(7).nth(usize::from(bank));
            if before != Some(levels) {
                self.link.write(&set_outputs(bank, levels))?;
            }
        }
        Ok(())
    }

    pub fn all_outputs_off(&mut self) -> Result<()> {
        self.link.write(&special(request::ALL_OUTPUTS_OFF, &[]))
    }

    /// Until the device is reset, or told otherwise.
    pub fn set_night_mode(&mut self, on: bool) -> Result<()> {
        self.link
            .write(&special(request::NIGHT_MODE, &[u8::from(on)]))
    }

    pub fn tv_relay(&mut self, to: Relay) -> Result<()> {
        self.link.write(&special(request::TV_RELAY, &[to as u8]))
    }

    pub fn center_accelerometer(&mut self) -> Result<()> {
        self.link
            .write(&special(request::CENTER_ACCELEROMETER, &[]))
    }

    /// Sends a remote control code through the transmitter.
    pub fn send_ir(&mut self, code: Code) -> Result<()> {
        let bytes = code.code.to_le_bytes();
        let (low, high) = bytes.split_at(4);
        let start = [&[code.protocol, code.flags], low].concat();
        self.link.write(&special(request::IR_CODE_START, &start))?;
        self.link.write(&special(request::IR_CODE_SEND, high))
    }

    /// Sends the code stored in a slot.
    pub fn send_ir_slot(&mut self, slot: u8) -> Result<()> {
        let slots = self
            .array_variable(variable::IR_CONTROL, 0)?
            .first()
            .copied()
            .unwrap_or(0);
        if slot == 0 || slot > slots {
            return Err(Error::Unexpected(say!(
                "there is no code {n}: the slots are 1 to {last}",
                n = slot,
                last = slots,
            )));
        }
        self.link.write(&special(request::IR_SLOT_SEND, &[slot]))
    }

    /// Makes the receiver listen for ten seconds; `learned` has the news.
    pub fn learn_ir(&mut self) -> Result<()> {
        self.flush()?;
        self.link.write(&special(request::LEARN_IR, &[]))
    }

    /// What came in while learning, from the next reports.
    pub fn learned(&mut self) -> Result<Option<Learning>> {
        for _ in 0..8 {
            let report = self.link.read(REPORT_WAIT)?;
            if let Some(news) = report.as_deref().and_then(Learning::parse) {
                return Ok(Some(news));
            }
        }
        Ok(None)
    }

    /// The firmware's own timings, in microseconds. They are all zero
    /// unless it was built with diagnostics.
    pub fn diagnostics(&mut self) -> Result<Vec<(Text, u32)>> {
        let named = [
            (1, say!("Main loop")),
            (2, say!("Handling messages")),
            (3, say!("PWM update")),
            (4, say!("Flashing lights update")),
            (30, say!("Plunger scan")),
        ];
        let steps = (1..=12).map(|i| (i + 4, say!("Main loop, step {n}", n = i)));
        let mut out = Vec::new();
        for (n, name) in named.into_iter().chain(steps) {
            let value = self.array_variable(variable::DIAGNOSTICS, n)?;
            out.push((name, Fields(&value).u32(0).unwrap_or(0)));
        }
        Ok(out)
    }

    fn set(&mut self, id: u8, value: &[u8]) -> Result<()> {
        self.link.write(&set_variable(id, value))
    }

    /// Writes the configuration to flash and waits for the device to say
    /// that it worked. Older firmware does not say, and is trusted.
    pub fn save(&mut self, reboot: bool) -> Result<()> {
        let reports = self.config_report()?.reports_save;
        self.flush()?;
        // A second between the write and the reboot, for the answer.
        self.link
            .write(&special(request::SAVE_CONFIG, &[1, u8::from(!reboot)]))?;
        if !reports {
            return Ok(());
        }
        let until = self.now() + Duration::from_secs(3);
        while self.now() < until {
            let report = self.link.read(REPORT_WAIT)?;
            let report = report
                .as_deref()
                .and_then(|r| Joystick::parse(r, self.axes));
            if report.is_some_and(|j| j.saved) {
                return Ok(());
            }
        }
        Err(Error::NoReply("save the settings"))
    }
}

/// 20 hex digits as 4-8-8, the way they are always written.
fn in_groups(id: &str) -> String {
    let part = |range| id.get(range).unwrap_or_default();
    format!("{}-{}-{}", part(0..4), part(4..12), part(12..20))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relay {
    Off = 0,
    On = 1,
    /// As when the cabinet is switched on.
    Pulse = 2,
}

/// Follows a running calibration from the statuses that are read anyway.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CalibrationRun {
    Running { since: Instant, seen: bool },
    Finished(Calibration),
    Failed,
}

/// The firmware stops after 15 seconds; this long after that it is not
/// going to.
const CALIBRATION_LIMIT: Duration = Duration::from_secs(25);
/// How long the device may take to show that it started.
const CALIBRATION_START: Duration = Duration::from_secs(2);

impl CalibrationRun {
    pub fn started(now: Instant) -> Self {
        Self::Running {
            since: now,
            seen: false,
        }
    }

    pub fn step(self, device: &mut Device, status: &PlungerStatus) -> Result<Self> {
        let Self::Running { since, seen } = self else {
            return Ok(self);
        };
        let took = device.now().saturating_duration_since(since);
        Ok(match (status.calibrating, seen) {
            (true, _) if took < CALIBRATION_LIMIT => Self::Running { since, seen: true },
            (true, _) => Self::Failed,
            (false, true) => Self::Finished(device.calibration()?),
            (false, false) if took < CALIBRATION_START => self,
            (false, false) => Self::Failed,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers every request with the next of these reports.
    struct Replies(std::collections::VecDeque<Vec<u8>>, Vec<Vec<u8>>);

    impl Transport for Replies {
        fn write(&mut self, _: &Command) -> Result<()> {
            self.1.extend(self.0.pop_front());
            Ok(())
        }
        fn read(&mut self, _: Duration) -> Result<Option<Vec<u8>>> {
            Ok(self.1.pop())
        }
        fn now(&self) -> Instant {
            Instant::now()
        }
    }

    fn position(low: u8, high: u8) -> Vec<u8> {
        vec![0xFF, 0x87, 0, 0, 0, low, high, 1, 0x8C, 1, 0, 0, 0, 0]
    }

    #[test]
    fn a_position_beyond_its_scale_is_on_the_full_one() {
        // The first is from a real potentiometer, on firmware 2021-12-22.
        let replies = [position(0x38, 0x3F), position(0x00, 0x08)].into();
        let mut device = Device::new(Box::new(Replies(replies, Vec::new())));
        let status = device.plunger(true, 0).unwrap();
        assert_eq!((status.position, status.scale), (Some(16184), 65535));
        assert_eq!(status.scan_time_us, 3960);
        // Known from then on, also where the reading alone can't tell.
        assert_eq!(device.plunger(true, 0).unwrap().scale, 65535);
    }

    #[test]
    fn a_position_within_its_scale_keeps_it() {
        let replies = [position(0x00, 0x08)].into();
        let mut device = Device::new(Box::new(Replies(replies, Vec::new())));
        assert_eq!(device.plunger(true, 0).unwrap().scale, 4096);
    }
}
