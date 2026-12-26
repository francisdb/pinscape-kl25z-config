//! The command line, for a cabinet without a keyboard at hand: over SSH
//! or in a script.

use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand, ValueEnum};
use pinscape_kl25z_core::device::{CalibrationRun, Device, Relay};
use pinscape_kl25z_core::ir::Code;
use pinscape_kl25z_core::monitor::{Demo, Source, Usb};
use pinscape_kl25z_core::op::Operation;
use pinscape_kl25z_core::protocol::sensor_name;
use pinscape_kl25z_core::settings::Settings;
use pinscape_kl25z_core::store::{self, Store};

use crate::app::Page;
use crate::lang::{self, Language};

/// Config tool for the Pinscape Controller on a KL25Z. Opens a window
/// when no command is given.
#[derive(Debug, Parser)]
#[command(version)]
pub struct Options {
    #[command(subcommand)]
    pub command: Option<Command>,
    /// Use a simulated controller.
    #[arg(long, global = true)]
    pub demo: bool,
    /// The controller to use, by its number in `list`.
    #[arg(long, global = true, default_value_t = 1, value_name = "N")]
    pub device: usize,
    /// The page to open the window on.
    #[arg(long, value_enum, default_value_t = Page::Overview)]
    pub page: Page,
    /// How large to draw everything, 1 being normal. A portrait screen,
    /// as in a cabinet, is enlarged to fit when this is left out.
    #[arg(long, value_name = "FACTOR", value_parser = zoom)]
    pub zoom: Option<f32>,
    /// The language of the window, such as `en`. Left out, it is the one
    /// chosen in the window, or else that of the system.
    #[arg(long, value_name = "CODE", value_parser = language)]
    pub language: Option<&'static Language>,
    /// Write a picture of the window to a PNG file and quit.
    #[arg(long, value_name = "FILE")]
    pub screenshot: Option<PathBuf>,
}

fn zoom(text: &str) -> Result<f32, String> {
    match text.parse::<f32>() {
        Ok(factor) if (0.5..=4.0).contains(&factor) => Ok(factor),
        _ => Err("a number from 0.5 to 4".into()),
    }
}

fn language(code: &str) -> Result<&'static Language, String> {
    lang::find(code).ok_or_else(|| {
        let codes: Vec<&str> = lang::all().iter().map(|l| l.code).collect();
        format!("the languages are: {}", codes.join(", "))
    })
}

#[derive(Debug, Clone, Subcommand)]
pub enum Command {
    /// List the controllers that are plugged in.
    List,
    /// Show what a controller is and how it is doing.
    Info,
    /// Show where the plunger is, for ten seconds.
    Plunger,
    /// Calibrate the plunger: takes 15 seconds, and is saved.
    Calibrate {
        /// Don't wait for Enter first.
        #[arg(long)]
        now: bool,
    },
    /// Write all settings to a file.
    Backup { file: PathBuf },
    /// Write the settings in a file to the controller, which restarts.
    /// The settings it had are backed up first.
    Restore { file: PathBuf },
    /// Switch night mode, or show it.
    NightMode { to: Option<Switch> },
    /// Switch the TV relay, or show its status.
    Tv { to: Option<TvSwitch> },
    /// Send a remote control code: a stored one by its number, or one
    /// written as protocol.flags.code.
    SendIr { code: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Switch {
    On,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum TvSwitch {
    On,
    Off,
    Pulse,
}

type Failure = Box<dyn std::error::Error>;

pub fn run(command: &Command, options: &Options, out: &mut impl Write) -> Result<(), Failure> {
    let mut source: Box<dyn Source> = if options.demo {
        Box::new(Demo)
    } else {
        Box::new(Usb)
    };
    let found = source.list()?;
    if matches!(command, Command::List) {
        for (n, listed) in found.iter().enumerate() {
            writeln!(out, "{}  {}", n + 1, listed.label)?;
        }
        if found.is_empty() {
            writeln!(out, "No controller found.")?;
        }
        return Ok(());
    }
    if found.is_empty() {
        return Err("no controller found; is it plugged in at its joystick port?".into());
    }
    let chosen = options.device.checked_sub(1).and_then(|n| found.get(n));
    let chosen = chosen.ok_or_else(|| {
        format!(
            "there is no controller {}; `list` shows {}",
            options.device,
            found.len()
        )
    })?;
    let mut device = Device::new(source.open(&chosen.key)?);
    let cpu = device.info()?.cpu_id;
    let restarts = with_device(
        command,
        &mut device,
        &chosen.label,
        &Store::for_user(options.demo),
        out,
    )?;
    if restarts && !options.demo {
        wait_for_restart(source.as_mut(), device, cpu.as_deref())?;
        writeln!(out, "The controller is back.")?;
    }
    Ok(())
}

/// Until the controller is gone and back, so that the next command in a
/// script finds it.
fn wait_for_restart(
    source: &mut dyn Source,
    mut device: Device,
    cpu: Option<&str>,
) -> Result<(), Failure> {
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(4) && device.joystick().is_ok() {}
    drop(device);
    while started.elapsed() < Duration::from_secs(20) {
        for listed in source.list().unwrap_or_default() {
            let info = source
                .open(&listed.key)
                .and_then(|link| Device::new(link).info());
            if info.is_ok_and(|i| i.cpu_id.as_deref() == cpu) {
                return Ok(());
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err("the controller did not come back; unplug it and plug it in again".into())
}

fn with_device(
    command: &Command,
    device: &mut Device,
    name: &str,
    store: &Store,
    out: &mut impl Write,
) -> Result<bool, Failure> {
    let mut restarts = false;
    match command {
        Command::List => {}
        Command::Info => info(device, name, out)?,
        Command::Plunger => {
            let until = device.now() + Duration::from_secs(10);
            while device.now() < until {
                let status = device.plunger(true, 0)?;
                let z = device.joystick()?.z;
                writeln!(out, "{}  joystick {z}", position(&status))?;
                pause(device, Duration::from_millis(200))?;
            }
        }
        Command::Calibrate { now } => calibrate(device, name, *now, out)?,
        Command::Backup { file } => {
            let op = Operation::start(format!("{name}: back up to {}", file.display()));
            let result = back_up(device, store, file);
            op.end(&result, "written");
            writeln!(out, "{} settings written to {}", result?, file.display())?;
        }
        Command::Restore { file } => {
            let op = Operation::start(format!("{name}: restore {}", file.display()));
            let result = restore(device, store, file);
            op.end(&result, "written");
            let (changed, backup) = result?;
            writeln!(out, "{changed} settings changed.")?;
            restarts = changed > 0;
            if restarts {
                writeln!(
                    out,
                    "The controller is restarting. Its old settings are in {}",
                    backup.display()
                )?;
            }
        }
        Command::NightMode { to } => {
            if let Some(to) = to {
                device.set_night_mode(*to == Switch::On)?;
                pause(device, Duration::from_millis(100))?;
            }
            let on = device.joystick()?.night_mode;
            writeln!(out, "Night mode is {}.", if on { "on" } else { "off" })?;
        }
        Command::Tv { to } => {
            if let Some(to) = to {
                device.tv_relay(match to {
                    TvSwitch::On => Relay::On,
                    TvSwitch::Off => Relay::Off,
                    TvSwitch::Pulse => Relay::Pulse,
                })?;
                pause(device, Duration::from_millis(100))?;
            }
            writeln!(out, "{}.", device.joystick()?.tv_status())?;
        }
        Command::SendIr { code } => {
            // The transmitter may still be busy with an earlier one.
            pause(device, Duration::from_millis(250))?;
            if let Ok(slot) = code.parse() {
                device.send_ir_slot(slot)?;
            } else {
                device.send_ir(code.parse::<Code>()?)?;
            }
            writeln!(out, "Sent.")?;
        }
    }
    Ok(restarts)
}

/// Lets time pass on the device, reading what it sends meanwhile.
fn pause(device: &mut Device, time: Duration) -> Result<(), Failure> {
    let until = device.now() + time;
    while device.now() < until {
        device.joystick()?;
    }
    Ok(())
}

fn position(status: &pinscape_kl25z_core::protocol::PlungerStatus) -> String {
    let part = status.fraction().map(|f| format!("{:5.1}%", f * 100.0));
    part.unwrap_or_else(|| "no position".into())
}

fn info(device: &mut Device, name: &str, out: &mut impl Write) -> Result<(), Failure> {
    let info = device.info()?;
    let c = device.calibration()?;
    let j = device.joystick()?;
    let unknown = || "unknown".to_owned();
    writeln!(out, "Controller   {name}")?;
    writeln!(
        out,
        "Unit         {}",
        info.unit.map_or_else(unknown, |u| u.to_string())
    )?;
    writeln!(
        out,
        "Firmware     {}",
        info.build.map_or_else(unknown, |b| b.to_string())
    )?;
    writeln!(out, "CPU ID       {}", info.cpu_id.unwrap_or_else(unknown))?;
    writeln!(out, "Outputs      {}", info.config.outputs)?;
    writeln!(out, "Plunger      {}", sensor_name(info.sensor))?;
    let state = match (c.calibrated, c.looks_wrong()) {
        (false, _) => "not calibrated",
        (true, true) => "looks wrong, calibrate again",
        (true, false) => "calibrated",
    };
    writeln!(
        out,
        "Calibration  rest {}, pulled {}, {state}",
        c.park, c.max
    )?;
    writeln!(
        out,
        "Night mode   {}",
        if j.night_mode { "on" } else { "off" }
    )?;
    writeln!(out, "TV           {}", j.tv_status())?;
    Ok(())
}

fn calibrate(
    device: &mut Device,
    name: &str,
    now: bool,
    out: &mut impl Write,
) -> Result<(), Failure> {
    let old = device.calibration()?;
    writeln!(out, "Now: rest {}, pulled {}", old.park, old.max)?;
    writeln!(
        out,
        "Leave the plunger at rest. After the start, pull it all the way back, hold it"
    )?;
    writeln!(
        out,
        "for a second, and let it go. Do that a few times within 15 seconds."
    )?;
    if !now {
        write!(
            out,
            "Press Enter to start, or Ctrl+C to leave it as it is. "
        )?;
        out.flush()?;
        if std::io::stdin().read_line(&mut String::new())? == 0 {
            return Err("nothing was typed; use --now to start without asking".into());
        }
    }
    let op = Operation::start(format!("{name}: calibrate the plunger, replacing {old:?}"));
    device.start_calibration()?;
    writeln!(out, "Started: pull and release.")?;
    let mut run = CalibrationRun::started(device.now());
    while matches!(run, CalibrationRun::Running { .. }) {
        let status = device.plunger(true, 0)?;
        run = run.step(device, &status)?;
    }
    let CalibrationRun::Finished(new) = run else {
        op.failed("the controller did not calibrate");
        return Err("the controller did not calibrate; nothing was changed".into());
    };
    op.completed(&format!("{new:?}"));
    writeln!(
        out,
        "Saved: rest {}, pulled {}, travel {:.0}% of the sensor",
        new.park,
        new.max,
        new.travel() * 100.0
    )?;
    if new.looks_wrong() {
        writeln!(
            out,
            "That looks wrong: the plunger hardly moved, or it could not be read. Try again."
        )?;
    }
    Ok(())
}

fn back_up(device: &mut Device, store: &Store, file: &std::path::Path) -> Result<usize, Failure> {
    let cpu = device.info()?.cpu_id.unwrap_or_default();
    let settings = Settings::read(device, |_| {})?;
    store::save(file, &cpu, &settings, &store.labels(&cpu))?;
    Ok(settings.len())
}

fn restore(
    device: &mut Device,
    store: &Store,
    file: &std::path::Path,
) -> Result<(usize, PathBuf), Failure> {
    let new = store::load(file)?;
    let cpu = device.info()?.cpu_id.unwrap_or_default();
    let old = Settings::read(device, |_| {})?;
    let backup = store.back_up(&cpu, &old, &store.labels(&cpu))?;
    let changed = new.settings.program(device, |_| {})?;
    if let Some(labels) = new.labels {
        store.save_labels(&cpu, &labels)?;
    }
    Ok((changed, backup))
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;
    use pinscape_kl25z_core::device::Transport;
    use pinscape_kl25z_core::monitor::Listed;
    use pinscape_kl25z_core::settings::Id;
    use pinscape_kl25z_core::sim::{Sim, pulling, resting};

    struct Rig {
        device: Device,
        folder: tempfile::TempDir,
    }

    impl Rig {
        fn new(motion: pinscape_kl25z_core::sim::Motion) -> Self {
            let device = Device::new(Box::new(Sim::new(false, motion)));
            Self {
                device,
                folder: tempfile::tempdir().unwrap(),
            }
        }

        fn run(&mut self, args: &[&str]) -> Result<String, String> {
            let line = ["pinscape-kl25z-config"].iter().chain(args);
            let options = Options::try_parse_from(line).map_err(|e| e.to_string())?;
            let store = Store::new(self.folder.path().join("data"));
            let mut out = Vec::new();
            with_device(
                &options.command.unwrap(),
                &mut self.device,
                "Test",
                &store,
                &mut out,
            )
            .map_err(|e| e.to_string())?;
            Ok(String::from_utf8(out).unwrap())
        }
    }

    #[test]
    fn the_command_line_is_sound() {
        Options::command().debug_assert();
    }

    #[test]
    fn info_shows_the_controller() {
        let text = Rig::new(resting).run(&["info"]).unwrap();
        for part in [
            "2024-09-14 14:23",
            "Potentiometer",
            "rest 10000, pulled 49152, calibrated",
            "Night mode   off",
        ] {
            assert!(text.contains(part), "{part} is not in\n{text}");
        }
    }

    #[test]
    fn a_calibration_runs_and_says_what_it_found() {
        let text = Rig::new(pulling).run(&["calibrate", "--now"]).unwrap();
        assert!(
            text.contains("Saved: rest 11000") && !text.contains("looks wrong"),
            "{text}"
        );
        let text = Rig::new(resting).run(&["calibrate", "--now"]).unwrap();
        assert!(text.contains("looks wrong"), "{text}");
    }

    #[test]
    fn the_plunger_is_followed() {
        let text = Rig::new(pulling).run(&["plunger"]).unwrap();
        assert!(text.contains(" 16.8%") && text.contains(" 82.4%"), "{text}");
    }

    #[test]
    fn a_backup_restores() {
        let mut rig = Rig::new(resting);
        let file = rig.folder.path().join("a.psconfig");
        let path = file.to_str().unwrap().to_owned();
        assert!(
            rig.run(&["backup", &path])
                .unwrap()
                .contains("settings written")
        );
        assert!(
            rig.run(&["restore", &path])
                .unwrap()
                .starts_with("0 settings")
        );
        rig.device.set_setting(Id::one(2), &[9]).unwrap();
        let text = rig.run(&["restore", &path]).unwrap();
        assert!(
            text.starts_with("1 settings changed") && text.contains("backups"),
            "{text}"
        );
        assert_eq!(rig.device.setting(Id::one(2)).unwrap()[0], 1);
        std::fs::write(&file, "broken").unwrap();
        assert!(rig.run(&["restore", &path]).unwrap_err().contains("line 1"));
    }

    #[test]
    fn a_restart_is_waited_for() {
        /// Finds nothing at first, as while a controller restarts.
        struct Slow(u8);
        impl Source for Slow {
            fn list(&mut self) -> pinscape_kl25z_core::device::Result<Vec<Listed>> {
                self.0 = self.0.saturating_sub(1);
                if self.0 > 0 {
                    return Ok(Vec::new());
                }
                Demo.list()
            }
            fn open(&mut self, _: &str) -> pinscape_kl25z_core::device::Result<Box<dyn Transport>> {
                Ok(Box::new(Sim::new(false, resting)))
            }
        }
        /// A connection that ends, as when the controller restarts.
        struct Gone;
        impl Transport for Gone {
            fn write(
                &mut self,
                _: &pinscape_kl25z_core::protocol::Command,
            ) -> pinscape_kl25z_core::device::Result<()> {
                Err(pinscape_kl25z_core::device::Error::Io("gone".into()))
            }
            fn read(
                &mut self,
                _: Duration,
            ) -> pinscape_kl25z_core::device::Result<Option<Vec<u8>>> {
                Err(pinscape_kl25z_core::device::Error::Io("gone".into()))
            }
            fn now(&self) -> Instant {
                Instant::now()
            }
        }
        let cpu = Rig::new(resting).device.info().unwrap().cpu_id;
        let mut source = Slow(4);
        wait_for_restart(&mut source, Device::new(Box::new(Gone)), cpu.as_deref()).unwrap();
        assert_eq!(source.0, 0);
    }

    #[test]
    fn switches_switch() {
        let mut rig = Rig::new(resting);
        assert_eq!(rig.run(&["night-mode"]).unwrap(), "Night mode is off.\n");
        assert_eq!(
            rig.run(&["night-mode", "on"]).unwrap(),
            "Night mode is on.\n"
        );
        assert_eq!(rig.run(&["tv", "on"]).unwrap(), "The relay is on.\n");
        assert_eq!(rig.run(&["tv"]).unwrap(), "The relay is on.\n");
        assert!(rig.run(&["tv", "maybe"]).is_err());
    }

    #[test]
    fn codes_are_checked_before_they_are_sent() {
        let mut rig = Rig::new(resting);
        assert_eq!(rig.run(&["send-ir", "1"]).unwrap(), "Sent.\n");
        assert_eq!(rig.run(&["send-ir", "1.0.20DF10EF"]).unwrap(), "Sent.\n");
        assert!(rig.run(&["send-ir", "17"]).unwrap_err().contains("1 to 16"));
        assert!(
            rig.run(&["send-ir", "x"])
                .unwrap_err()
                .contains("protocol.flags.code")
        );
    }
}
