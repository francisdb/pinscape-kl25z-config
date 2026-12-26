//! The thread that talks to the controller, so the window never waits
//! for USB. The window reads the latest snapshot and sends requests.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::device::{CalibrationRun, Device, Error, Info, Relay, Result, Transport};
use crate::firmware::{self, Drive, Image};
use crate::ir::{Code, Learning};
use crate::op::Operation;
use crate::protocol::{Calibration, Filters, Joystick, PlungerStatus, variable};
use crate::settings::{Id, Labels, Settings};
use crate::store::{self, Remembered, Store};
use crate::text::Text;
use crate::{download, hid, sim};
use crate::{mark, say};

/// Which readings to keep fresh: those on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Watch {
    #[default]
    Overview,
    Plunger,
    Inputs,
    Buttons,
    Outputs,
    /// Pages that only need the settings.
    Settings,
    Firmware,
    Diagnostics,
}

impl Watch {
    fn needs_settings(self) -> bool {
        matches!(self, Self::Buttons | Self::Outputs | Self::Settings)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Watch(Watch),
    /// Another controller, by its place in `Snapshot::devices`.
    Select(String),
    Calibrate,
    RestoreCalibration,
    SetSensor(Sensor),
    SaveSensor,
    UndoSensor,
    /// Extra exposure time for an image sensor, and whether to read the
    /// whole image.
    View {
        exposure: u8,
        whole: bool,
    },
    Backup(PathBuf),
    /// Writes settings and names to the controller, after a backup.
    Program(Box<Settings>, Labels),
    ReadSettings,
    NightMode(bool),
    TvRelay(Relay),
    Center,
    LearnIr,
    SendIr(Code),
    /// The level of every output, 0 to 255.
    Outputs(Vec<u8>),
    Record(bool),
    SaveRecording(PathBuf),
    Download,
    /// Firmware from a file. The controller gets the settings back that it
    /// had when it was last connected.
    Install {
        drive: Drive,
        file: PathBuf,
    },
    Mount(PathBuf),
}

/// The plunger settings that take effect while watching the sensor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Sensor {
    pub filters: Filters,
    pub scan_mode: u8,
    pub bar_code_start: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Listed {
    pub key: String,
    pub label: String,
}

/// What there is to show.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    pub devices: Vec<Listed>,
    /// The key of the connected one.
    pub selected: String,
    /// `None` while no controller is connected; `problem` may say why.
    pub info: Option<Info>,
    pub name: String,
    pub problem: Option<Text>,
    pub joystick: Joystick,
    pub buttons: Vec<bool>,
    pub plunger: PlungerStatus,
    /// The latest positions, as parts of the sensor's range.
    pub trail: Vec<f32>,
    /// The fastest forward movement of the last seconds.
    pub peak_speed: i16,
    pub calibration: Option<Calibration>,
    /// The calibration from before the last run, to put back.
    pub previous: Option<Calibration>,
    pub run: Option<CalibrationRun>,
    /// `None` when the firmware is too old for these.
    pub sensor: Option<Sensor>,
    /// As it is in flash.
    pub saved_sensor: Option<Sensor>,
    pub settings: Option<Arc<Settings>>,
    pub labels: Arc<Labels>,
    /// How far a long task is, 0 to 1, and what it is.
    pub progress: Option<(&'static str, f32)>,
    pub learning: bool,
    /// The light seen while learning, and what came of it.
    pub signal: Vec<(bool, u32)>,
    pub learned: Option<Learning>,
    pub diagnostics: Vec<(Text, u32)>,
    /// Lines recorded so far.
    pub recorded: usize,
    pub recording: bool,
    pub drives: Vec<Drive>,
    /// The programming ports, by their ID, of controllers whose settings
    /// are known, and from when those are.
    pub kept: Vec<(String, String)>,
    /// A controller was just told to restart, and isn't back yet.
    pub restarting: bool,
    pub unmounted: Option<PathBuf>,
    /// The file the last download went to.
    pub downloaded: Option<PathBuf>,
    /// What the last request came to, and whether it went wrong.
    pub message: Option<(Text, bool)>,
}

/// Where controllers are found.
pub trait Source: Send {
    fn list(&mut self) -> Result<Vec<Listed>>;
    fn open(&mut self, key: &str) -> Result<Box<dyn Transport>>;
}

pub struct Usb;

impl Source for Usb {
    fn list(&mut self) -> Result<Vec<Listed>> {
        let found = hid::find()?;
        let key = |f: &hid::Found| f.path.to_string_lossy().into_owned();
        Ok(found
            .iter()
            .map(|f| Listed {
                key: key(f),
                label: f.label(),
            })
            .collect())
    }

    fn open(&mut self, key: &str) -> Result<Box<dyn Transport>> {
        let found = hid::find()?
            .into_iter()
            .find(|f| f.path.to_string_lossy() == key);
        let found = found.ok_or_else(|| Error::Io(say!("the controller is gone")))?;
        Ok(Box::new(hid::open(&found)?))
    }
}

/// A controller that isn't there, for `--demo`.
pub struct Demo;

impl Source for Demo {
    fn list(&mut self) -> Result<Vec<Listed>> {
        Ok(vec![Listed {
            key: "demo".into(),
            label: "Simulated controller".into(),
        }])
    }

    fn open(&mut self, _: &str) -> Result<Box<dyn Transport>> {
        Ok(Box::new(sim::Sim::new(true, sim::pulling)))
    }
}

pub struct Monitor {
    requests: Option<Sender<Request>>,
    snapshot: Arc<Mutex<Snapshot>>,
    worker: Option<JoinHandle<()>>,
}

impl Monitor {
    pub fn start(source: Box<dyn Source>, store: Store) -> Self {
        let (requests, inbox) = channel();
        let snapshot = Arc::new(Mutex::new(Snapshot::default()));
        let worker = Worker {
            source,
            store,
            inbox,
            shared: snapshot.clone(),
            watch: Watch::default(),
            wanted: None,
            view: (0, false),
            levels: Vec::new(),
            recording: Vec::new(),
            pending: None,
            unknown: None,
            unreadable: false,
            restarted: None,
            drives_at: None,
            peak_at: None,
            now: Snapshot::default(),
        };
        let worker = std::thread::spawn(move || worker.run());
        Self {
            requests: Some(requests),
            snapshot,
            worker: Some(worker),
        }
    }

    pub fn send(&self, request: Request) {
        // The worker only stops when this is dropped.
        let _ = self.requests.as_ref().map(|r| r.send(request));
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snapshot
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Waits until the controller is left alone, with its outputs off.
    pub fn stop(&mut self) {
        self.requests = None;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Worker {
    source: Box<dyn Source>,
    store: Store,
    inbox: Receiver<Request>,
    shared: Arc<Mutex<Snapshot>>,
    watch: Watch,
    /// The controller that was chosen; otherwise the first.
    wanted: Option<String>,
    view: (u8, bool),
    /// What the outputs were set to; empty when they were left alone.
    levels: Vec<u8>,
    recording: Vec<String>,
    /// Settings to put back after new firmware, for this CPU ID.
    pending: Option<(String, Settings)>,
    /// New firmware went to a controller that wasn't recognized, while
    /// this CPU ID was connected.
    unknown: Option<String>,
    /// The settings of this controller can't be read.
    unreadable: bool,
    /// When a controller was told to restart.
    restarted: Option<Instant>,
    drives_at: Option<Instant>,
    peak_at: Option<Instant>,
    now: Snapshot,
}

enum Ended {
    /// The window is gone.
    Closed,
    /// Another controller was chosen.
    Switched,
}

/// About ten minutes at the usual rate.
const RECORDING_LIMIT: usize = 100_000;
/// How many positions the plunger's graph shows.
pub const TRAIL: usize = 400;
/// A controller is back about four seconds after it was told to restart.
const RESTART: Duration = Duration::from_secs(12);
/// How long a peak speed stays on the screen.
const PEAK_HOLD: Duration = Duration::from_millis(2500);

impl Worker {
    fn publish(&self) {
        *self.shared.lock().unwrap_or_else(PoisonError::into_inner) = self.now.clone();
    }

    fn progress(&mut self, what: &'static str, part: f32) {
        self.now.progress = Some((what, part));
        self.publish();
    }

    fn run(mut self) {
        loop {
            match self.connect() {
                Ok(Some(mut device)) => match self.serve(&mut device) {
                    Ok(Ended::Closed) => return,
                    Ok(Ended::Switched) => {
                        log::info!("{}: another controller was chosen", self.now.name);
                        self.lost(None);
                        continue;
                    }
                    Err(e) => {
                        log::warn!("{}: connection lost: {e}", self.now.name);
                        self.lost(Some(e.into()));
                    }
                },
                Ok(None) => self.lost(None),
                Err(e) => self.lost(Some(e.into())),
            }
            // Look again in a second.
            let until = Instant::now() + Duration::from_secs(1);
            while Instant::now() < until {
                match self.inbox.try_recv() {
                    Ok(request) => self.without_device(request),
                    Err(TryRecvError::Disconnected) => return,
                    Err(TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(50)),
                }
                self.look_for_drives();
                self.now.restarting = self.is_restarting();
                self.publish();
            }
        }
    }

    fn is_restarting(&self) -> bool {
        self.restarted.is_some_and(|at| at.elapsed() < RESTART)
    }

    fn connect(&mut self) -> Result<Option<Device>> {
        self.now.devices = self.source.list()?;
        let wanted = self
            .now
            .devices
            .iter()
            .find(|d| Some(&d.key) == self.wanted.as_ref());
        let Some(chosen) = wanted.or(self.now.devices.first()).cloned() else {
            return Ok(None);
        };
        let device = Device::new(self.source.open(&chosen.key)?);
        self.now.selected = chosen.key;
        self.now.name = chosen.label;
        Ok(Some(device))
    }

    /// Forgets what was read, but not what has nothing to do with it.
    fn lost(&mut self, problem: Option<Text>) {
        self.levels.clear();
        let old = std::mem::take(&mut self.now);
        self.now = Snapshot {
            problem,
            devices: old.devices,
            message: old.message,
            recorded: old.recorded,
            drives: old.drives,
            kept: old.kept,
            restarting: self.is_restarting(),
            unmounted: old.unmounted,
            downloaded: old.downloaded,
            ..Snapshot::default()
        };
        self.publish();
    }

    /// Until the connection fails, or there is no more to do.
    fn serve(&mut self, device: &mut Device) -> Result<Ended> {
        let info = device.info()?;
        let build = info
            .build
            .map_or("unknown build".to_owned(), |b| b.to_string());
        log::info!("{}: connected, firmware {build}", self.now.name);
        self.now.labels = Arc::new(
            self.store
                .labels(info.cpu_id.as_deref().unwrap_or_default()),
        );
        self.now.info = Some(info);
        self.now.calibration = Some(device.calibration()?);
        self.now.sensor = read_sensor(device)?;
        self.now.saved_sensor = self.now.sensor;
        (self.restarted, self.unreadable) = (None, false);
        self.finish_install(device)?;
        loop {
            loop {
                match self.inbox.try_recv() {
                    Ok(Request::Select(key)) => {
                        if key != self.now.selected {
                            self.outputs_off(device)?;
                            self.wanted = Some(key);
                            return Ok(Ended::Switched);
                        }
                    }
                    Ok(request) => self.handle(device, request)?,
                    Err(TryRecvError::Disconnected) => {
                        self.outputs_off(device)?;
                        return Ok(Ended::Closed);
                    }
                    Err(TryRecvError::Empty) => break,
                }
            }
            self.know_settings(device)?;
            self.refresh(device)?;
            self.look_for_drives();
            self.publish();
        }
    }

    fn cpu(&self) -> String {
        self.now
            .info
            .as_ref()
            .and_then(|i| i.cpu_id.clone())
            .unwrap_or_default()
    }

    fn read_settings(&mut self, device: &mut Device) -> Result<Settings> {
        let settings = Settings::read(device, |p| self.progress(mark!("Reading the settings"), p));
        self.now.progress = None;
        let settings = settings?;
        self.now.settings = Some(Arc::new(settings.clone()));
        self.remember();
        Ok(settings)
    }

    /// Reads the settings when a page needs them, and otherwise too: once
    /// the programming port is connected it is too late.
    fn know_settings(&mut self, device: &mut Device) -> Result<()> {
        if self.now.settings.is_some() {
            return Ok(());
        }
        if self.watch.needs_settings() {
            return self.read_settings(device).map(drop);
        }
        let busy =
            self.now.learning || matches!(self.now.run, Some(CalibrationRun::Running { .. }));
        if busy || self.unreadable {
            return Ok(());
        }
        match self.read_settings(device) {
            Err(Error::Io(e)) => Err(Error::Io(e)),
            Err(e) => {
                log::warn!(
                    "{}: can't read the settings to keep them: {e}",
                    self.now.name
                );
                self.unreadable = true;
                Ok(())
            }
            Ok(_) => Ok(()),
        }
    }

    fn remember(&self) {
        let (Some(info), Some(settings)) = (&self.now.info, &self.now.settings) else {
            return;
        };
        let programmer = info.programmer.as_deref().unwrap_or_default();
        let kept = self
            .store
            .remember(&self.cpu(), programmer, settings, &self.now.labels);
        if let Err(e) = kept {
            log::warn!("{}: the settings are not kept: {e}", self.now.name);
        }
    }

    /// The settings of the controller on this programming port.
    fn remembered(&self, drive: &Drive) -> Option<Remembered> {
        let mut all = self.store.remembered().into_iter();
        all.find(|r| drive.belongs_to(&r.programmer))
    }

    fn refresh(&mut self, device: &mut Device) -> Result<()> {
        if self.now.learning {
            match device.learned()? {
                Some(Learning::Raw(times)) => self.now.signal.extend(times),
                Some(end) => {
                    log::info!("{}: learning ended: {end:?}", self.now.name);
                    self.now.learned = Some(end);
                    self.now.learning = false;
                }
                // It may have been reset meanwhile.
                None => self.now.learning = device.joystick()?.learning_ir,
            }
            return Ok(());
        }
        let running = matches!(self.now.run, Some(CalibrationRun::Running { .. }));
        // A calibration is followed to its end whatever is on the screen.
        if self.watch == Watch::Plunger || running {
            let (exposure, whole) = self.view;
            self.now.plunger = device.plunger(!whole, exposure)?;
            self.trace_plunger(device.now());
            self.record_plunger();
            if let Some(run) = self.now.run.filter(|_| running) {
                self.follow(device, run)?;
            }
            return Ok(());
        }
        self.now.joystick = device.joystick()?;
        match self.watch {
            Watch::Inputs => self.record_axes(),
            Watch::Buttons => {
                // Old firmware can't tell.
                self.now.buttons = match device.buttons() {
                    Err(Error::NoReply(_)) => Vec::new(),
                    other => other?,
                };
            }
            Watch::Diagnostics => {
                self.now.diagnostics = device.diagnostics()?;
                std::thread::sleep(Duration::from_millis(100));
            }
            _ => std::thread::sleep(Duration::from_millis(30)),
        }
        Ok(())
    }

    fn trace_plunger(&mut self, now: Instant) {
        if let Some(at) = self.now.plunger.fraction() {
            let extra = (self.now.trail.len() + 1).saturating_sub(TRAIL);
            self.now.trail.drain(..extra);
            self.now.trail.push(at);
        }
        // Forward is negative.
        let speed = self.now.plunger.speed.unwrap_or(0).min(0);
        let old = self
            .peak_at
            .is_none_or(|at| now.duration_since(at) > PEAK_HOLD);
        if speed < self.now.peak_speed || old {
            self.now.peak_speed = speed;
            self.peak_at = Some(now);
        }
    }

    fn follow(&mut self, device: &mut Device, run: CalibrationRun) -> Result<()> {
        let run = run.step(device, &self.now.plunger)?;
        self.now.run = Some(run);
        match run {
            CalibrationRun::Finished(c) => {
                log::info!("{}: plunger calibrated: {c:?}", self.now.name);
                self.now.calibration = Some(c);
                // It is part of the settings that were read.
                if let Some(settings) = &mut self.now.settings {
                    let id = Id::one(variable::PLUNGER_CALIBRATION);
                    Arc::make_mut(settings).set(id, c.to_bytes().to_vec());
                }
                self.remember();
            }
            CalibrationRun::Failed => {
                log::error!("{}: the plunger calibration did not run", self.now.name);
            }
            CalibrationRun::Running { .. } => {}
        }
        Ok(())
    }

    fn record(&mut self, line: impl FnOnce(&Snapshot) -> String) {
        if self.now.recording {
            self.recording.push(line(&self.now));
            self.now.recorded = self.recording.len();
            self.now.recording = self.recording.len() < RECORDING_LIMIT;
        }
    }

    fn record_axes(&mut self) {
        self.record(|s| {
            let (j, [vx, vy, vz]) = (s.joystick, s.joystick.velocity.unwrap_or_default());
            format!("{},{},{},{vx},{vy},{vz},{}", j.x, j.y, j.z, j.buttons)
        });
    }

    fn record_plunger(&mut self) {
        self.record(|s| {
            let p = &s.plunger;
            let position = p.position.map(|p| p.to_string()).unwrap_or_default();
            let raw = p.filter.map(|f| f.raw.to_string()).unwrap_or_default();
            let pixels: String = p.image.iter().map(|p| format!(",{p}")).collect();
            format!("{position},{raw},{}{pixels}", p.scale)
        });
    }

    fn look_for_drives(&mut self) {
        let due = self
            .drives_at
            .is_none_or(|at| at.elapsed() > Duration::from_secs(1));
        if self.watch == Watch::Firmware && due {
            self.now.drives = firmware::drives();
            self.now.unmounted = firmware::unmounted();
            let kept = |d: &Drive| Some((d.id.clone(), self.remembered(d)?.saved));
            self.now.kept = self.now.drives.iter().filter_map(kept).collect();
            self.drives_at = Some(Instant::now());
        }
    }

    /// Never leave a coil on when nobody is looking.
    fn outputs_off(&mut self, device: &mut Device) -> Result<()> {
        if self.levels.iter().any(|l| *l != 0) {
            device.all_outputs_off()?;
        }
        self.levels.clear();
        Ok(())
    }

    fn say(&mut self, result: std::result::Result<Text, Text>) {
        self.now.message = Some(match result {
            Ok(text) => (text, false),
            Err(e) => (say!("That didn't work: {why}", why: e), true),
        });
    }

    /// Runs one task on the device, in the log and with a message after.
    fn task(&mut self, what: &str, work: impl FnOnce(&mut Self) -> Result<Text>) -> Result<()> {
        let op = Operation::start(format!("{}: {what}", self.now.name));
        let result = work(self);
        op.end(
            &result,
            &result.as_ref().map(Text::to_string).unwrap_or_default(),
        );
        self.now.progress = None;
        if let Err(Error::Io(e)) = &result {
            self.say(Err(e.clone()));
        }
        match result {
            Err(Error::Io(e)) => return Err(Error::Io(e)),
            other => self.say(other.map_err(Text::from)),
        }
        Ok(())
    }

    fn handle(&mut self, device: &mut Device, request: Request) -> Result<()> {
        match request {
            Request::Watch(watch) => {
                if watch != Watch::Outputs {
                    self.outputs_off(device)?;
                }
                self.now.recording &= watch == self.watch;
                self.watch = watch;
            }
            // Handled by the caller.
            Request::Select(_) => {}
            Request::Calibrate => {
                if matches!(self.now.run, Some(CalibrationRun::Running { .. })) {
                    return Ok(());
                }
                self.now.previous = Some(device.calibration()?);
                let (name, previous) = (&self.now.name, self.now.previous);
                log::info!("{name}: plunger calibration started, replacing {previous:?}");
                device.start_calibration()?;
                self.now.run = Some(CalibrationRun::started(device.now()));
                self.now.message = None;
            }
            Request::RestoreCalibration => {
                let Some(previous) = self.now.previous else {
                    return Ok(());
                };
                self.task("restore calibration", |w| {
                    device.restore_calibration(previous)?;
                    w.restarted = Some(Instant::now());
                    w.now.calibration = Some(previous);
                    (w.now.previous, w.now.run, w.now.settings) = (None, None, None);
                    Ok(say!(
                        "The previous calibration is back. The controller is restarting."
                    ))
                })?;
            }
            Request::SetSensor(sensor) => {
                write_sensor(device, self.now.sensor, sensor)?;
                self.now.sensor = Some(sensor);
            }
            Request::UndoSensor => {
                if let Some(saved) = self.now.saved_sensor {
                    write_sensor(device, self.now.sensor, saved)?;
                    self.now.sensor = Some(saved);
                }
            }
            Request::SaveSensor => self.task("save plunger settings", |w| {
                device.save(false)?;
                w.now.saved_sensor = w.now.sensor;
                w.now.settings = None;
                Ok(say!("Saved on the controller."))
            })?,
            Request::View { exposure, whole } => self.view = (exposure, whole),
            Request::Backup(path) => self.task(&format!("back up to {}", path.display()), |w| {
                let settings = w.read_settings(device)?;
                store::save(&path, &w.cpu(), &settings, &w.now.labels)
                    .map_err(Error::Unexpected)?;
                Ok(say!(
                    "{n} settings written to {path}",
                    n = settings.len(),
                    path = path.display(),
                ))
            })?,
            Request::Program(settings, labels) => self.program(device, &settings, labels)?,
            Request::ReadSettings => {
                self.read_settings(device)?;
            }
            Request::NightMode(on) => {
                log::info!(
                    "{}: night mode {}",
                    self.now.name,
                    if on { "on" } else { "off" }
                );
                device.set_night_mode(on)?;
            }
            Request::TvRelay(to) => {
                log::info!("{}: TV relay: {to:?}", self.now.name);
                device.tv_relay(to)?;
            }
            Request::Center => {
                device.center_accelerometer()?;
                self.say(Ok(say!("The nudge sensor's center is where it is now.")));
            }
            Request::LearnIr => {
                device.learn_ir()?;
                self.now.learning = true;
                self.now.signal.clear();
                self.now.learned = None;
            }
            Request::SendIr(code) => {
                log::info!("{}: sending remote control code {code}", self.now.name);
                device.send_ir(code)?;
                self.say(Ok(say!("Sent {code}.", code = code)));
            }
            Request::Outputs(levels) => {
                // One that arrives late must not switch anything on.
                if self.watch == Watch::Outputs {
                    self.levels.resize(levels.len(), 0);
                    device.set_outputs(&self.levels, &levels)?;
                    self.levels = levels;
                }
            }
            Request::Install { drive, file } => {
                let ours = self.now.info.as_ref().and_then(|i| i.programmer.clone());
                let keep = ours.is_some_and(|id| drive.belongs_to(&id));
                self.task(&format!("install {}", file.display()), |w| {
                    // Before the settings, which take a while to read.
                    let image = Image::load(&file).map_err(Error::Unexpected)?;
                    let known = if keep {
                        Some((w.cpu(), w.read_settings(device)?))
                    } else {
                        None
                    };
                    w.install(&drive, image, known).map_err(Error::Unexpected)
                })?;
            }
            other => self.without_device(other),
        }
        Ok(())
    }

    /// What needs no controller. The rest has nowhere to go.
    fn without_device(&mut self, request: Request) {
        match request {
            Request::Watch(watch) => self.watch = watch,
            Request::Select(key) => self.wanted = Some(key),
            Request::View { exposure, whole } => self.view = (exposure, whole),
            Request::Record(on) => {
                if on {
                    self.recording.clear();
                    self.now.recorded = 0;
                }
                self.now.recording = on;
            }
            Request::SaveRecording(path) => {
                let mut text = self.recording.join("\n");
                text.push('\n');
                let written = store::write(&path, &text);
                self.say(
                    written.map(|()| say!("Recording written to {path}", path = path.display())),
                );
            }
            Request::Download => {
                self.progress(mark!("Downloading the firmware"), 0.0);
                let op = Operation::start("download firmware");
                let result = download::latest(&self.store.firmware());
                op.end(&result, "saved");
                self.now.progress = None;
                self.now.downloaded = result.clone().ok();
                self.say(result.map(|path| say!("Downloaded to {path}", path = path.display())));
            }
            Request::Mount(disk) => {
                self.drives_at = None;
                self.now.message = None;
                if let Err(e) = firmware::mount(&disk) {
                    self.say(Err(e));
                }
            }
            Request::Install { drive, file } => {
                let op = Operation::start(format!("install {}", file.display()));
                let result = Image::load(&file).and_then(|i| self.install(&drive, i, None));
                op.end(&result, "installed");
                self.now.progress = None;
                self.say(result);
            }
            other => log::debug!("no controller for {other:?}"),
        }
    }

    fn install(
        &mut self,
        drive: &Drive,
        image: Image,
        connected: Option<(String, Settings)>,
    ) -> std::result::Result<Text, Text> {
        let known = connected.or_else(|| self.remembered(drive).map(|r| (r.cpu, r.settings)));
        let backup = match &known {
            Some((cpu, s)) => Some(self.store.back_up(cpu, s, &self.store.labels(cpu))?),
            None => None,
        };
        self.progress(mark!("Installing the firmware"), 0.5);
        firmware::install(drive, image, known.as_ref().map(|(_, s)| s))?;
        self.now.progress = None;
        // Whether or not they went along: this only writes what differs.
        self.unknown = known.is_none().then(|| self.cpu());
        self.pending = known;
        Ok(match backup {
            Some(path) => say!(
                "The firmware is installed. Connect the controller's other USB port to finish \
                 putting its settings back; they are also in {path}",
                path = path.display(),
            ),
            None => say!(
                "The firmware is installed. Connect the controller's other USB port. Its \
                 settings come back if it was connected here before; otherwise it has \
                 factory settings."
            ),
        })
    }

    /// After new firmware: puts the settings back.
    fn finish_install(&mut self, device: &mut Device) -> Result<()> {
        let cpu = self.cpu();
        let known = self.pending.take_if(|(id, _)| *id == cpu).map(|(_, s)| s);
        let Some(settings) = known.or_else(|| {
            // The one that was connected all along didn't get any.
            self.unknown.take_if(|connected| *connected != cpu)?;
            let mut all = self.store.remembered().into_iter();
            Some(all.find(|r| r.cpu == cpu)?.settings)
        }) else {
            return Ok(());
        };
        self.task("restore the settings after an installation", |w| {
            let changed =
                settings.program(device, |p| w.progress(mark!("Restoring the settings"), p))?;
            w.now.settings = None;
            w.restarted = (changed > 0).then(Instant::now);
            Ok(match changed {
                0 => say!("The new firmware runs, with the settings it had."),
                n => say!("The new firmware runs. {n} settings were put back.", n = n),
            })
        })
    }

    fn program(&mut self, device: &mut Device, settings: &Settings, labels: Labels) -> Result<()> {
        self.task("write settings", |w| {
            let cpu = w.cpu();
            let old = w.read_settings(device)?;
            let backup = w.store.back_up(&cpu, &old, &w.now.labels).map_err(Error::Unexpected)?;
            w.store.save_labels(&cpu, &labels).map_err(Error::Unexpected)?;
            w.now.labels = Arc::new(labels);
            let changed = settings.program(device, |p| w.progress(mark!("Writing the settings"), p))?;
            if changed == 0 {
                return Ok(say!("The controller has these settings already."));
            }
            // Read again once it is back, along with all the rest.
            w.now.settings = None;
            w.restarted = Some(Instant::now());
            Ok(say!(
                "{n} settings changed. The controller is restarting. The old settings are in {path}",
                n = changed,
                path = backup.display(),
            ))
        })?;
        // The restart may go by unseen: these are from before it.
        if self.now.settings.is_none() {
            self.now.info = Some(device.info()?);
            self.now.calibration = Some(device.calibration()?);
            self.now.sensor = read_sensor(device)?;
            self.now.saved_sensor = self.now.sensor;
        }
        Ok(())
    }
}

fn read_sensor(device: &mut Device) -> Result<Option<Sensor>> {
    let Some(filters) = device.filters()? else {
        return Ok(None);
    };
    let word = |v: &[u8]| crate::protocol::Fields(v).u16(0).unwrap_or(0);
    Ok(Some(Sensor {
        filters,
        scan_mode: device
            .variable(variable::PLUNGER_SENSOR)?
            .get(1)
            .copied()
            .unwrap_or(0),
        bar_code_start: word(&device.variable(variable::PLUNGER_BAR_CODE)?),
    }))
}

fn write_sensor(device: &mut Device, old: Option<Sensor>, new: Sensor) -> Result<()> {
    device.set_filters(new.filters)?;
    if old.is_none_or(|o| o.scan_mode != new.scan_mode) {
        let id = Id::one(variable::PLUNGER_SENSOR);
        let kind = device.setting(id)?.first().copied().unwrap_or(0);
        device.set_setting(id, &[kind, new.scan_mode])?;
    }
    if old.is_none_or(|o| o.bar_code_start != new.bar_code_start) {
        let start = new.bar_code_start.to_le_bytes();
        device.set_setting(Id::one(variable::PLUNGER_BAR_CODE), &start)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Command;
    use crate::settings::OUTPUT_LABELS;
    use crate::sim::Sim;

    /// Boards that outlive a connection, and can be unplugged.
    #[derive(Clone, Default)]
    struct Bench(Arc<Mutex<BenchState>>);

    #[derive(Default)]
    struct BenchState {
        boards: Vec<Sim>,
        unplugged: bool,
        sent: Vec<Command>,
    }

    struct Plugged(Bench, usize);

    impl Bench {
        fn new(boards: usize) -> Self {
            let bench = Self::default();
            let boards = (0..boards).map(|_| Sim::new(false, sim::pulling)).collect();
            bench.0.lock().unwrap().boards = boards;
            bench
        }
        fn sent(&self) -> Vec<Command> {
            self.0.lock().unwrap().sent.clone()
        }
        fn unplug(&self, unplugged: bool) {
            self.0.lock().unwrap().unplugged = unplugged;
        }
    }

    impl Source for Bench {
        fn list(&mut self) -> Result<Vec<Listed>> {
            let state = self.0.lock().unwrap();
            let count = if state.unplugged {
                0
            } else {
                state.boards.len()
            };
            let listed = |i: usize| Listed {
                key: i.to_string(),
                label: format!("Board {i}"),
            };
            Ok((0..count).map(listed).collect())
        }
        fn open(&mut self, key: &str) -> Result<Box<dyn Transport>> {
            Ok(Box::new(Plugged(self.clone(), key.parse().unwrap())))
        }
    }

    impl Transport for Plugged {
        fn write(&mut self, command: &Command) -> Result<()> {
            let mut state = self.0.0.lock().unwrap();
            if state.unplugged {
                return Err(Error::Io("unplugged".into()));
            }
            state.sent.push(*command);
            state.boards[self.1].write(command)
        }
        fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>> {
            let mut state = self.0.0.lock().unwrap();
            if state.unplugged {
                return Err(Error::Io("unplugged".into()));
            }
            state.boards[self.1].read(timeout)
        }
        fn now(&self) -> Instant {
            self.0.0.lock().unwrap().boards[self.1].now()
        }
    }

    struct Rig {
        bench: Bench,
        monitor: Monitor,
        folder: tempfile::TempDir,
    }

    impl Rig {
        fn new(boards: usize) -> Self {
            let (bench, folder) = (Bench::new(boards), tempfile::tempdir().unwrap());
            let store = Store::new(folder.path().join("data"));
            let monitor = Monitor::start(Box::new(bench.clone()), store);
            Self {
                bench,
                monitor,
                folder,
            }
        }

        fn until(&self, what: &str, test: impl Fn(&Snapshot) -> bool) -> Snapshot {
            let limit = Instant::now() + Duration::from_secs(20);
            loop {
                let snapshot = self.monitor.snapshot();
                if test(&snapshot) {
                    return snapshot;
                }
                assert!(Instant::now() < limit, "waited for {what}: {snapshot:#?}");
                std::thread::sleep(Duration::from_millis(2));
            }
        }

        fn connected() -> Self {
            let rig = Self::new(1);
            rig.until("a connection", |s| s.info.is_some());
            rig
        }

        fn ask(&self, request: Request) {
            self.monitor.send(request);
        }

        fn settings(&self) -> Settings {
            self.ask(Request::Watch(Watch::Settings));
            let snapshot = self.until("settings", |s| s.settings.is_some());
            Arc::unwrap_or_clone(snapshot.settings.unwrap())
        }
    }

    #[test]
    fn without_a_controller_it_keeps_looking() {
        let rig = Rig::new(1);
        rig.bench.unplug(true);
        rig.until("nothing", |s| s.info.is_none() && s.devices.is_empty());
        rig.bench.unplug(false);
        rig.until("a connection", |s| s.info.is_some());
        rig.bench.unplug(true);
        let lost = rig.until("the loss", |s| s.info.is_none());
        assert!(lost.problem.unwrap().to_string().contains("unplugged"));
    }

    #[test]
    fn a_calibration_is_followed_on_any_page_and_undone() {
        let rig = Rig::connected();
        let before = rig.monitor.snapshot().calibration.unwrap();
        rig.ask(Request::Calibrate);
        rig.ask(Request::Watch(Watch::Inputs));
        let done = rig.until("the end", |s| {
            matches!(s.run, Some(CalibrationRun::Finished(_)))
        });
        assert_ne!(done.calibration, Some(before));
        assert_eq!(done.previous, Some(before));
        rig.ask(Request::RestoreCalibration);
        rig.until("the old one", |s| {
            s.calibration == Some(before) && s.previous.is_none()
        });
    }

    #[test]
    fn settings_are_written_with_a_backup_first() {
        let rig = Rig::connected();
        let old = rig.settings();
        let mut new = old.clone();
        new.set_byte(Id::one(2), 0, 7);
        let mut labels = Labels::default();
        labels.set(OUTPUT_LABELS, 1, "Knocker");
        rig.ask(Request::Program(Box::new(new.clone()), labels));
        let after = rig.until("the new settings", |s| s.settings.as_deref() == Some(&new));
        assert_eq!(after.info.unwrap().unit, Some(7));
        assert_eq!(after.labels.get(OUTPUT_LABELS, 1), "Knocker");
        let (text, bad) = after.message.unwrap();
        assert!(
            text.to_string().starts_with("1 settings changed") && !bad,
            "{text}"
        );
        let backups = store::list(&rig.folder.path().join("data/backups"), "psconfig");
        assert_eq!(backups.len(), 1);
        assert_eq!(store::load(&backups[0]).unwrap().settings, old);
    }

    #[test]
    fn refused_settings_are_reported() {
        let rig = Rig::connected();
        let mut new = rig.settings();
        new.set_byte(Id::one(2), 0, 0);
        rig.ask(Request::Program(Box::new(new), Labels::default()));
        let after = rig.until("the refusal", |s| s.message.is_some());
        assert!(after.message.unwrap().1);
        assert!(after.info.is_some());
    }

    #[test]
    fn a_backup_that_can_not_be_written_changes_nothing() {
        let rig = Rig::connected();
        let mut new = rig.settings();
        std::fs::write(rig.folder.path().join("data/backups"), "in the way").unwrap();
        new.set_byte(Id::one(2), 0, 7);
        rig.ask(Request::Program(Box::new(new), Labels::default()));
        assert!(
            rig.until("the failure", |s| s.message.is_some())
                .message
                .unwrap()
                .1
        );
        assert!(
            !rig.bench.sent().iter().any(|c| c[0] == 66),
            "something was written"
        );
    }

    #[test]
    fn outputs_go_off_when_leaving_the_page() {
        let rig = Rig::connected();
        let off = [65, 5, 0, 0, 0, 0, 0, 0];
        rig.ask(Request::Watch(Watch::Outputs));
        rig.ask(Request::Outputs(vec![0, 255]));
        rig.ask(Request::Watch(Watch::Overview));
        // Too late: the page is gone.
        rig.ask(Request::Outputs(vec![255, 255]));
        rig.ask(Request::Watch(Watch::Inputs));
        rig.ask(Request::NightMode(true));
        rig.until("night mode", |s| s.joystick.night_mode);
        let sent = rig.bench.sent();
        let levels: Vec<&Command> = sent.iter().filter(|c| c[0] == 200 || **c == off).collect();
        assert_eq!(levels, [&[200, 0, 255, 0, 0, 0, 0, 0], &off]);
    }

    #[test]
    fn outputs_go_off_when_the_window_closes() {
        let mut rig = Rig::connected();
        rig.ask(Request::Watch(Watch::Outputs));
        rig.ask(Request::Outputs(vec![255]));
        rig.monitor.stop();
        assert_eq!(rig.bench.sent().last(), Some(&[65, 5, 0, 0, 0, 0, 0, 0]));
    }

    #[test]
    fn the_sensor_is_set_up_saved_and_undone() {
        let rig = Rig::connected();
        let start = rig.monitor.snapshot().sensor.unwrap();
        let filters = Filters {
            jitter: 300,
            reversed: true,
            ..start.filters
        };
        let new = Sensor {
            filters,
            scan_mode: 3,
            bar_code_start: 17,
        };
        rig.ask(Request::SetSensor(new));
        let set = rig.until("the change", |s| s.sensor == Some(new));
        assert_eq!(set.saved_sensor, Some(start));
        rig.ask(Request::UndoSensor);
        rig.until("the undo", |s| s.sensor == Some(start));
        rig.ask(Request::SetSensor(new));
        rig.ask(Request::SaveSensor);
        rig.until("the save", |s| s.saved_sensor == Some(new));
        let settings = rig.settings();
        assert_eq!(
            settings.get(Id::one(5)).map(|v| &v[..2]),
            Some([5, 3].as_slice())
        );
        assert_eq!(settings.number(Id::one(20), 0, 2), 17);
    }

    #[test]
    fn the_plunger_leaves_a_trail_of_limited_length() {
        let rig = Rig::connected();
        rig.ask(Request::Watch(Watch::Plunger));
        rig.until("a full trail", |s| s.trail.len() == TRAIL);
        rig.until("a pull", |s| s.trail.last().is_some_and(|p| *p > 0.5));
        assert!(rig.monitor.snapshot().trail.len() <= TRAIL);
    }

    #[test]
    fn a_remote_is_learned() {
        let rig = Rig::connected();
        rig.ask(Request::LearnIr);
        let done = rig.until("a code", |s| s.learned.is_some());
        assert!(matches!(done.learned, Some(Learning::Learned(c)) if c.protocol == 1));
        assert!(!done.learning && done.signal.len() == 6);
    }

    #[test]
    fn another_controller_can_be_chosen() {
        let rig = Rig::new(2);
        let first = rig.until("a connection", |s| s.info.is_some());
        assert_eq!((first.selected.as_str(), first.devices.len()), ("0", 2));
        rig.ask(Request::Select("1".into()));
        rig.until("the other", |s| s.selected == "1" && s.info.is_some());
    }

    #[test]
    fn a_recording_is_written() {
        let rig = Rig::connected();
        rig.ask(Request::Watch(Watch::Inputs));
        rig.ask(Request::Record(true));
        rig.until("samples", |s| s.recorded > 10);
        rig.ask(Request::Record(false));
        let path = rig.folder.path().join("nudge.csv");
        rig.ask(Request::SaveRecording(path.clone()));
        rig.until("the file", |s| s.message.is_some());
        let text = std::fs::read_to_string(path).unwrap();
        assert!(text.lines().count() > 10);
        assert!(text.lines().all(|l| l.split(',').count() == 7));
    }

    #[test]
    fn firmware_goes_to_the_board_and_the_settings_come_back() {
        let rig = Rig::connected();
        // The programming port of the simulated board, by its ID.
        let port = rig.folder.path().join("port");
        std::fs::create_dir(&port).unwrap();
        let id = "AAAAAAAAAAAA0029-4E454017-01020302";
        let page = format!(
            r#"<input name="BOARD" value="KL25Z"><input name="TUID" value="{id}"><input name="BOOTVER" value="1.11">"#
        );
        std::fs::write(port.join("SDA_INFO.HTM"), &page).unwrap();
        let drive = Drive {
            path: port.clone(),
            id: id.replace('-', ""),
            boot_loader: "1.11".into(),
        };
        let file = rig.folder.path().join("firmware.bin");
        std::fs::write(&file, firmware::sample(4096)).unwrap();
        let old = rig.settings();

        rig.ask(Request::Install {
            drive: drive.clone(),
            file: file.clone(),
        });
        let done = rig.until("the installation", |s| s.message.is_some());
        assert_eq!(done.message.as_ref().map(|m| m.1), Some(false), "{done:?}");
        assert!(port.join("PINSCAPE.BIN").exists());
        // The new firmware starts with nothing.
        rig.bench.unplug(true);
        rig.until("the restart", |s| s.info.is_none());
        rig.bench.0.lock().unwrap().boards[0]
            .write(&[66, 2, 9, 0, 0, 0, 0, 0])
            .unwrap();
        rig.bench.unplug(false);
        let back = rig.until("the settings", |s| {
            s.message
                .as_ref()
                .is_some_and(|m| m.0.to_string().contains("put back"))
        });
        assert!(back.message.unwrap().0.to_string().contains("1 settings"));
        assert_eq!(rig.settings(), old);

        // With one cable, only the programming port is connected.
        std::fs::remove_file(port.join("PINSCAPE.BIN")).unwrap();
        rig.bench.unplug(true);
        rig.until("the loss", |s| s.info.is_none());
        rig.ask(Request::Install {
            drive: drive.clone(),
            file: file.clone(),
        });
        rig.until("the other installation", |s| {
            s.message
                .as_ref()
                .is_some_and(|m| m.0.to_string().contains("is installed"))
        });
        assert!(port.join("PINSCAPE.BIN").exists());
        rig.bench.0.lock().unwrap().boards[0]
            .write(&[66, 2, 9, 0, 0, 0, 0, 0])
            .unwrap();
        rig.bench.unplug(false);
        rig.until("the settings again", |s| {
            s.message
                .as_ref()
                .is_some_and(|m| m.0.to_string().contains("1 settings were put back"))
        });
        assert_eq!(rig.settings(), old);

        // A port that belongs to none of them: told by the CPU instead.
        std::fs::remove_file(port.join("PINSCAPE.BIN")).unwrap();
        let strange = "0123456789ABCDEF0123456789ABCDEF";
        let page = page.replace(id, strange);
        std::fs::write(port.join("SDA_INFO.HTM"), page).unwrap();
        let drive = Drive {
            id: strange.into(),
            ..drive
        };
        rig.bench.unplug(true);
        rig.until("the second loss", |s| s.info.is_none());
        rig.ask(Request::Install {
            drive: drive.clone(),
            file: file.clone(),
        });
        rig.until("the last installation", |s| {
            s.message
                .as_ref()
                .is_some_and(|m| m.0.to_string().contains("connected here before"))
        });
        rig.bench.0.lock().unwrap().boards[0]
            .write(&[66, 2, 9, 0, 0, 0, 0, 0])
            .unwrap();
        rig.bench.unplug(false);
        rig.until("the settings by CPU", |s| {
            s.message
                .as_ref()
                .is_some_and(|m| m.0.to_string().contains("1 settings were put back"))
        });
        assert_eq!(rig.settings(), old);

        // What is no firmware never reaches the board.
        std::fs::remove_file(port.join("PINSCAPE.BIN")).unwrap();
        std::fs::write(&file, "nonsense").unwrap();
        rig.ask(Request::Install { drive, file });
        rig.until("the refusal", |s| s.message.as_ref().is_some_and(|m| m.1));
        assert!(!port.join("PINSCAPE.BIN").exists());
    }
}
