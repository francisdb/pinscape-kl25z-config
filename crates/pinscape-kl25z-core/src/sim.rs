//! A simulated controller with a potentiometer plunger, for the tests
//! and for `--demo`. Other sensors can be chosen in its settings. It answers as the firmware's sources say it does.

use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

use crate::device::{Result, Transport};
use crate::protocol::{Command, variable};
use crate::settings::{Id, factory};

/// How often the firmware sends a report.
const INTERVAL: Duration = Duration::from_millis(10);
const REPORT_LENGTH: usize = 22;
const CALIBRATION: Duration = Duration::from_secs(15);

/// How long the receiver listens for a remote control.
const IR_LISTENS: Duration = Duration::from_secs(10);

/// Where the simulated plunger is, by the time since power-up.
pub type Motion = fn(Duration) -> u16;

/// At rest, with a pull and a release every five seconds.
pub fn pulling(t: Duration) -> u16 {
    const REST: f32 = 11000.0;
    const PULLED: f32 = 54000.0;
    let s = t.as_secs_f32() % 5.0;
    let back = match s {
        s if s < 2.0 => 0.0,
        s if s < 3.5 => (s - 2.0) / 1.5,
        s if s < 4.0 => 1.0,
        s if s < 4.07 => 1.0 - (s - 4.0) / 0.07,
        // It bounces off the barrel spring and settles.
        s => -0.12 * (-(s - 4.07) * 6.0).exp() * ((s - 4.07) * 40.0).cos(),
    };
    (REST + back * (PULLED - REST)) as u16
}

pub fn resting(_: Duration) -> u16 {
    11000
}

pub struct Sim {
    start: Instant,
    /// Time since power-up.
    clock: Duration,
    /// Sleeps through each interval; off in tests, which then take no time.
    realtime: bool,
    motion: Motion,
    ram: BTreeMap<(u8, u8), Vec<u8>>,
    pub flash: BTreeMap<(u8, u8), Vec<u8>>,
    replies: VecDeque<Vec<u8>>,
    calibrating: Option<Duration>,
    saved_until: Duration,
    reboot_at: Option<Duration>,
    night_mode: bool,
    relay: bool,
    /// Since when it listens for a remote control.
    learning: Option<Duration>,
    /// Somebody presses a button on a remote control while it does.
    pub remote: bool,
}

impl Sim {
    pub fn new(realtime: bool, motion: Motion) -> Self {
        let mut ram: BTreeMap<(u8, u8), Vec<u8>> = BTreeMap::new();
        for id in 1..=23 {
            ram.insert((id, 0), vec![0; 6]);
        }
        for (id, slots) in [
            (250, 16),
            (251, 16),
            (252, 16),
            (253, 48),
            (254, 48),
            (255, 128),
        ] {
            ram.insert((id, 0), vec![slots]);
            for slot in 1..=slots {
                ram.insert((id, slot), vec![0; 5]);
            }
        }
        for (Id { variable, slot }, value) in factory(0).unwrap_or_default().iter() {
            ram.insert((variable, slot), value.to_vec());
        }
        // The rest as a cab could have it.
        ram.insert((1, 0), vec![0xFA, 0xFA, 0xF0, 0x00, 0, 0]);
        ram.insert((2, 0), vec![1, 0, 0, 0, 0, 0]);
        ram.insert((3, 0), vec![1, 0, 0x8D, 0x20, 0, 0]);
        ram.insert((5, 0), vec![5, 0, 0, 0, 0, 0]);
        ram.insert((6, 0), vec![32, 255, 255, 255, 0, 0]);
        ram.insert((13, 0), vec![0x10, 0x27, 0x00, 0xC0, 65, 1]);
        ram.insert((17, 0), vec![255, 255, 0, 0, 0, 0]);
        ram.insert((19, 0), vec![40, 0, 0, 0, 0, 0]);
        Self {
            start: Instant::now(),
            clock: Duration::ZERO,
            realtime,
            motion,
            flash: ram.clone(),
            ram,
            replies: VecDeque::new(),
            calibrating: None,
            saved_until: Duration::ZERO,
            reboot_at: None,
            night_mode: false,
            relay: false,
            learning: None,
            remote: true,
        }
    }

    /// Pixels in the sensor's image: 0 for one that takes none.
    fn pixels(&self) -> u16 {
        match self.byte(5, 0) {
            1 => 1280,
            3 => 1536,
            8 => 128,
            11 => 1546,
            _ => 0,
        }
    }

    /// A lit background, dark from where the plunger is.
    fn send_image(&mut self, pixels: u16, position: u16) {
        for start in (0..pixels).step_by(REPORT_LENGTH - 2) {
            let [low, high] = (0x8000 | start).to_le_bytes();
            let end = pixels.min(start.saturating_add(20));
            let level = |p: u16| if p < position { 200 } else { 40 };
            self.reply([low, high].into_iter().chain((start..end).map(level)));
        }
    }

    fn position(&self) -> u16 {
        let raw = (self.motion)(self.clock);
        if self.reversed() { 65535 - raw } else { raw }
    }

    fn reversed(&self) -> bool {
        self.byte(19, 2) & 1 != 0
    }

    fn byte(&self, id: u8, at: usize) -> u8 {
        self.ram
            .get(&(id, 0))
            .and_then(|v| v.get(at))
            .copied()
            .unwrap_or(0)
    }

    fn word(&self, id: u8, at: usize) -> u16 {
        u16::from_le_bytes([self.byte(id, at), self.byte(id, at + 1)])
    }

    fn calibration(&mut self, park: u16, max: u16, release: u8, done: u8) {
        let [a, b] = park.to_le_bytes();
        let [c, d] = max.to_le_bytes();
        self.ram.insert((13, 0), vec![a, b, c, d, release, done]);
    }

    fn tick(&mut self) {
        if self.realtime {
            // Catches up when nobody read for a while.
            let next = self.clock + INTERVAL;
            std::thread::sleep(next.saturating_sub(self.start.elapsed()));
            self.clock = next.max(self.start.elapsed());
        } else {
            self.clock += INTERVAL;
        }
        if let Some(since) = self.calibrating {
            let (park, max) = (self.word(13, 0), self.word(13, 2));
            self.calibration(park, max.max(self.position()), 65, 0);
            if self.clock - since > CALIBRATION {
                let (park, max) = (self.word(13, 0), self.word(13, 2));
                if max <= park {
                    self.calibration(0xFFFF / 6, 0xFFFF, 65, 1);
                } else {
                    self.calibration(park, max, 70, 1);
                }
                self.calibrating = None;
                self.flash = self.ram.clone();
            }
        }
        if self.reboot_at.is_some_and(|at| self.clock >= at) {
            self.reboot_at = None;
            self.ram = self.flash.clone();
            (self.night_mode, self.relay) = (false, false);
        }
        self.listen();
    }

    fn listen(&mut self) {
        let Some(since) = self.learning else {
            return;
        };
        let listened = self.clock - since;
        if self.remote && listened == Duration::from_secs(1) {
            // The start of an NEC code: 9 ms on, 4.5 off, then bits.
            let times = [4501u16, 2250, 281, 280, 281, 844];
            self.reply(
                [0x00, 0xA2, 6]
                    .into_iter()
                    .chain(times.into_iter().flat_map(u16::to_le_bytes)),
            );
        }
        if self.remote && listened == Duration::from_secs(2) {
            self.learning = None;
            self.reply([0x00, 0xA2, 0xFF, 1, 2, 0xEF, 0x10, 0xDF, 0x20]);
        } else if listened > IR_LISTENS {
            self.learning = None;
            self.reply([0x00, 0xA2, 0]);
        }
    }

    fn joystick(&self) -> Vec<u8> {
        let mut status = u8::from(self.byte(5, 0) != 0);
        status |= if self.night_mode { 0x02 } else { 0 };
        status |= if self.relay { 5 << 2 } else { 1 << 2 };
        status |= if self.learning.is_some() { 0x20 } else { 0 };
        if self.clock < self.saved_until {
            status |= 0x40;
        }
        let (park, max) = (i32::from(self.word(13, 0)), i32::from(self.word(13, 2)));
        let z = (i32::from(self.position()) - park) * 4096 / (max - park).max(1);
        let z = i16::try_from(z.clamp(-4096, 4096)).unwrap_or(0);
        // The cabinet trembles a little.
        let nudge = |rate: f32| ((self.clock.as_secs_f32() * rate).sin() * 90.0) as i16;
        // Button 3 is pressed for a second in every four.
        let buttons: u32 = if self.clock.as_secs() % 4 == 3 { 4 } else { 0 };
        let mut out = vec![status, 0, 0, 0];
        out.extend(buttons.to_le_bytes());
        let (x, y) = (nudge(3.0), nudge(4.3));
        let axes = match self.byte(3, 1) {
            1 => [0, 0, 0, x, y, z, 0],
            2 => [x, y, z, x / 2, y / 2, 0, z],
            _ => [x, y, z, 0, 0, 0, 0],
        };
        for axis in axes {
            out.extend(axis.to_le_bytes());
        }
        out
    }

    fn reply(&mut self, bytes: impl IntoIterator<Item = u8>) {
        let mut report: Vec<u8> = bytes.into_iter().collect();
        report.resize(REPORT_LENGTH, 0);
        self.replies.push_back(report);
    }

    fn special(&mut self, id: u8, args: &[u8]) {
        let arg = |i: usize| args.get(i).copied().unwrap_or(0);
        match id {
            2 => {
                self.calibrating = Some(self.clock);
                let here = self.position();
                self.calibration(here, 0, 65, 0);
            }
            3 => {
                let calibrating = self.calibrating.is_some();
                let pixels = if arg(0) & 1 != 0 {
                    self.pixels().min(128)
                } else {
                    self.pixels()
                };
                // An image sensor counts in pixels.
                let native = |position: u16| match pixels {
                    0 => position,
                    _ => ((u32::from(position) * u32::from(pixels)) >> 16) as u16,
                };
                let here = native(self.position());
                let ([p0, p1], [lo, hi]) = (pixels.to_le_bytes(), here.to_le_bytes());
                let facing = if self.reversed() { 2 } else { 1 };
                let flags = facing | if calibrating { 4 } else { 0 } | 8;
                self.reply([0xFF, 0x87, 0, p0, p1, lo, hi, flags, 3]);
                let scale = if pixels == 0 { u16::MAX } else { pixels };
                let half = self.word(19, 0) / 2;
                let (low, high) = (here.saturating_sub(half), here.saturating_add(half));
                let mut second = vec![0xFF, 0x87, 1];
                for v in [scale, low, high, here, u16::from(arg(1)) * 100] {
                    second.extend(v.to_le_bytes());
                }
                self.reply(second);
                match self.byte(5, 0) {
                    6 => self.reply([0xFF, 0x87, 3, lo & 1, lo >> 1 & 1]),
                    8 => self.reply([
                        0xFF,
                        0x87,
                        2,
                        7,
                        1,
                        self.byte(20, 0),
                        self.byte(20, 1),
                        8,
                        0b101_1010,
                        0,
                        0x7F,
                        0,
                    ]),
                    12 => self.reply([0xFF, 0x87, 4, lo, hi, lo, hi]),
                    _ => {}
                }
                if !calibrating {
                    self.send_image(pixels, here);
                }
            }
            4 => self.reply([0x00, 0x88, 4, 0, 0, 0, 0, 0, 0, 0, 65, 0x7F, 0xA0, 0x0F]),
            6 => {
                self.flash = self.ram.clone();
                let delay = Duration::from_secs(arg(0).into());
                self.saved_until = self.clock + delay;
                self.reboot_at = (arg(1) & 1 == 0).then_some(self.saved_until);
            }
            7 => {
                let id = [0, 0x29, 0x4E, 0x45, 0x40, 0x17, 1, 2, 3, arg(0)];
                self.reply([0x00, 0x90, arg(0)].into_iter().chain(id));
            }
            8 => self.night_mode = arg(0) != 0,
            9 => {
                let (id, slot) = (arg(0), arg(1));
                if id == 0 {
                    self.reply([0x00, 0x98, 0, 23, 6]);
                } else if id == variable::DIAGNOSTICS {
                    self.reply([0x00, 0x98, id, slot, slot, 1, 0, 0]);
                } else if id >= 250 {
                    let value = self.ram.get(&(id, slot)).cloned().unwrap_or_default();
                    self.reply([0x00, 0x98, id, slot].into_iter().chain(value));
                } else if let Some(mut value) = self.ram.get(&(id, 0)).cloned() {
                    if let (19, Some(flags)) = (id, value.get_mut(2)) {
                        *flags |= 0xC0;
                    }
                    self.reply([0x00, 0x98, id].into_iter().chain(value));
                }
            }
            10 => {
                let (d, t) = (20240914u32.to_le_bytes(), 142300u32.to_le_bytes());
                self.reply([0x00, 0xA0].into_iter().chain(d).chain(t));
            }
            11 => self.relay = arg(0) != 0,
            12 => self.learning = Some(self.clock),
            13 => {
                let pressed = self.joystick().get(4).copied().unwrap_or(0);
                self.reply([0x00, 0xA1, 48, pressed]);
            }
            _ => {}
        }
    }
}

impl Transport for Sim {
    fn write(&mut self, command: &Command) -> Result<()> {
        match command {
            [65, id, args @ ..] => self.special(*id, args),
            [66, id, slot, value @ ..] if *id >= 250 => {
                // Slot 0, the number of slots, can't be written.
                if let Some(kept) = self.ram.get_mut(&(*id, *slot)).filter(|_| *slot > 0) {
                    *kept = value.to_vec();
                }
            }
            // The firmware takes no other unit number.
            [66, 2, unit, ..] if !(1..=16).contains(unit) => {}
            [66, id, value @ ..] => {
                if let Some(kept) = self.ram.get_mut(&(*id, 0)).filter(|_| *id > 0) {
                    *kept = value.to_vec();
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>> {
        // Nothing piles up between reads, so a flush finds it empty.
        if timeout < INTERVAL {
            return Ok(None);
        }
        self.tick();
        Ok(Some(
            self.replies.pop_front().unwrap_or_else(|| self.joystick()),
        ))
    }

    fn now(&self) -> Instant {
        self.start + self.clock
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::{CalibrationRun, Device};
    use crate::protocol::{Calibration, Filters};

    fn device(motion: Motion) -> Device {
        Device::new(Box::new(Sim::new(false, motion)))
    }

    fn calibrate(device: &mut Device) -> CalibrationRun {
        device.start_calibration().unwrap();
        let mut run = CalibrationRun::started(device.now());
        for _ in 0..5000 {
            let status = device.plunger(true, 0).unwrap();
            run = run.step(device, &status).unwrap();
            if !matches!(run, CalibrationRun::Running { .. }) {
                return run;
            }
        }
        panic!("the calibration never ended");
    }

    #[test]
    fn a_device_describes_itself() {
        let info = device(resting).info().unwrap();
        assert_eq!((info.unit, info.sensor), (Some(1), 5));
        assert!(info.config.configured && info.config.reports_save);
        assert_eq!(info.config.free_ram, Some(4000));
        assert_eq!(info.build.unwrap().to_string(), "2024-09-14 14:23");
        assert_eq!(info.cpu_id.unwrap(), "0029-4E454017-01020301");
    }

    #[test]
    fn an_image_sensor_sends_its_pixels() {
        let mut d = device(resting);
        d.set_setting(Id::one(5), &[11, 0]).unwrap();
        let all = d.plunger(false, 0).unwrap();
        assert_eq!((all.image.len(), all.scale), (1546, 1546));
        let edge = all.image.iter().position(|p| *p < 100);
        assert_eq!(edge, all.position.map(usize::from));
        let quick = d.plunger(true, 25).unwrap();
        assert_eq!((quick.image.len(), quick.exposure_us), (128, 2500));
        assert_eq!(quick.image.last(), Some(&40));
    }

    #[test]
    fn a_sensor_reports_its_details() {
        use crate::protocol::Detail;
        let mut d = device(resting);
        let mut detail = |sensor| {
            d.set_setting(Id::one(5), &[sensor, 0]).unwrap();
            d.plunger(true, 0).unwrap().detail
        };
        assert!(matches!(detail(6), Some(Detail::Quadrature { .. })));
        assert!(matches!(detail(8), Some(Detail::BarCode(b)) if b.values().len() == 7));
        assert!(matches!(detail(12), Some(Detail::Proximity { .. })));
        assert_eq!(detail(5), None);
    }

    #[test]
    fn a_remote_control_is_learned() {
        use crate::ir::{Code, Learning};
        let mut d = device(resting);
        d.learn_ir().unwrap();
        assert!(d.joystick().unwrap().learning_ir);
        let mut news = Vec::new();
        for _ in 0..100 {
            news.extend(d.learned().unwrap());
        }
        let code = Code {
            protocol: 1,
            flags: 2,
            code: 0x20DF_10EF,
        };
        assert_eq!(news.len(), 2);
        assert!(matches!(&news[0], Learning::Raw(times) if times[0] == (true, 9000)));
        assert_eq!(news[1], Learning::Learned(code));
    }

    #[test]
    fn learning_ends_without_a_remote() {
        use crate::ir::Learning;
        let mut sim = Sim::new(false, resting);
        sim.remote = false;
        let mut d = Device::new(Box::new(sim));
        d.learn_ir().unwrap();
        let news = (0..200).find_map(|_| d.learned().unwrap());
        assert_eq!(news, Some(Learning::TimedOut));
        assert!(!d.joystick().unwrap().learning_ir);
    }

    #[test]
    fn night_mode_and_the_relay_are_switched() {
        use crate::device::Relay;
        let mut d = device(resting);
        d.set_night_mode(true).unwrap();
        d.tv_relay(Relay::On).unwrap();
        let j = d.joystick().unwrap();
        assert_eq!((j.night_mode, j.tv_status()), (true, "The relay is on"));
        d.set_night_mode(false).unwrap();
        d.tv_relay(Relay::Off).unwrap();
        let j = d.joystick().unwrap();
        assert_eq!((j.night_mode, j.tv_status()), (false, "Power is on"));
    }

    #[test]
    fn the_axes_follow_their_setting() {
        let mut d = device(pulling);
        d.set_setting(Id::one(3), &[1, 2, 0x8D, 0x20]).unwrap();
        d.info().unwrap();
        assert!(d.joystick().unwrap().velocity.is_some());
    }

    #[test]
    fn diagnostics_have_names() {
        let list = device(resting).diagnostics().unwrap();
        assert_eq!((list.len(), list[0].1), (17, 257));
    }

    /// Keeps what is sent.
    struct Spy(Sim, std::sync::Arc<std::sync::Mutex<Vec<Command>>>);

    impl Transport for Spy {
        fn write(&mut self, command: &Command) -> Result<()> {
            self.1.lock().unwrap().push(*command);
            self.0.write(command)
        }
        fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>> {
            self.0.read(timeout)
        }
    }

    #[test]
    fn commands_go_out_as_the_firmware_wants_them() {
        let sent = std::sync::Arc::default();
        let mut d = Device::new(Box::new(Spy(
            Sim::new(false, resting),
            std::sync::Arc::clone(&sent),
        )));
        let mut levels = vec![0u8; 16];
        let old = levels.clone();
        levels[8] = 255;
        levels[15] = 128;
        d.set_outputs(&old, &levels).unwrap();
        d.set_outputs(&levels, &levels).unwrap();
        d.send_ir(crate::ir::Code {
            protocol: 1,
            flags: 2,
            code: 0x0102_0304_0506_0708,
        })
        .unwrap();
        d.all_outputs_off().unwrap();
        d.center_accelerometer().unwrap();
        let expected: Vec<Command> = vec![
            [201, 0, 255, 0, 0, 0, 0, 0],
            [202, 0, 128, 0, 0, 0, 0, 0],
            [65, 15, 1, 2, 8, 7, 6, 5],
            [65, 16, 4, 3, 2, 1, 0, 0],
            [65, 5, 0, 0, 0, 0, 0, 0],
            [65, 14, 0, 0, 0, 0, 0, 0],
        ];
        assert_eq!(*sent.lock().unwrap(), expected);
        assert!(d.send_ir_slot(17).is_err() && d.send_ir_slot(0).is_err());
        d.send_ir_slot(16).unwrap();
        assert_eq!(
            sent.lock().unwrap().last(),
            Some(&[65, 17, 16, 0, 0, 0, 0, 0])
        );
    }

    #[test]
    fn pulling_the_plunger_calibrates_it() {
        let mut d = device(pulling);
        let CalibrationRun::Finished(c) = calibrate(&mut d) else {
            panic!("not finished");
        };
        assert_eq!((c.park, c.calibrated), (11000, true));
        assert!(c.max > 53000, "{c:?}");
        assert!(!c.looks_wrong());
    }

    #[test]
    fn a_plunger_left_alone_gives_a_calibration_that_looks_wrong() {
        let CalibrationRun::Finished(c) = calibrate(&mut device(resting)) else {
            panic!("not finished");
        };
        assert!(c.looks_wrong(), "{c:?}");
    }

    #[test]
    fn a_device_that_never_starts_calibrating_is_noticed() {
        let mut d = device(resting);
        let mut run = CalibrationRun::started(d.now());
        for _ in 0..500 {
            let status = d.plunger(true, 0).unwrap();
            run = run.step(&mut d, &status).unwrap();
        }
        assert_eq!(run, CalibrationRun::Failed);
    }

    #[test]
    fn a_calibration_can_be_put_back() {
        let mut d = device(pulling);
        let before = d.calibration().unwrap();
        calibrate(&mut d);
        assert_ne!(d.calibration().unwrap(), before);
        d.restore_calibration(before).unwrap();
        // Past the reboot, which loads what was saved.
        for _ in 0..200 {
            d.joystick().unwrap();
        }
        assert_eq!(d.calibration().unwrap(), before);
    }

    #[test]
    fn filters_apply_at_once_and_last_when_saved() {
        let mut d = device(resting);
        let old = d.filters().unwrap().unwrap();
        assert!(old.can_reverse && !old.reversed && old.jitter == 40);
        d.set_filters(Filters {
            jitter: 300,
            reversed: true,
            ..old
        })
        .unwrap();
        let status = d.plunger(true, 0).unwrap();
        assert_eq!(status.reversed, Some(true));
        assert_eq!(status.position, Some(65535 - 11000));
        assert_eq!(status.filter.map(|f| f.high - f.low), Some(300));
        d.save(false).unwrap();
        assert_eq!(d.filters().unwrap().unwrap().jitter, 300);
    }

    #[test]
    fn the_buttons_are_read() {
        let buttons = device(resting).buttons().unwrap();
        assert_eq!(buttons.len(), 48);
    }

    #[test]
    fn a_default_calibration_is_what_the_sim_starts_with() {
        let c = device(resting).calibration().unwrap();
        let start = Calibration {
            park: 10000,
            max: 0xC000,
            release_ms: 65,
            calibrated: true,
        };
        assert_eq!(c, start);
    }
}
