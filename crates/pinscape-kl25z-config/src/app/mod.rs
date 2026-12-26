//! The window: what is on the screen, and what each click does.

mod draft;
mod draw;
mod pages;
mod picker;
mod settings_pages;
#[cfg(test)]
mod tests;
mod widgets;

use std::path::PathBuf;
use std::time::Duration;

use clap::ValueEnum;
use iced::keyboard;
use iced::theme::Palette;
use iced::window::{self, Screenshot};
use iced::{Element, Size, Subscription, Task, Theme};
use pinscape_kl25z_core::check;
use pinscape_kl25z_core::firmware::Drive;
use pinscape_kl25z_core::ir::{self, Code, Learning};
use pinscape_kl25z_core::monitor::{
    Demo, Listed, Monitor, Request, Sensor, Snapshot, Source, Usb, Watch,
};
use pinscape_kl25z_core::names::Key;
use pinscape_kl25z_core::outputs::{self, Output};
use pinscape_kl25z_core::protocol::variable;
use pinscape_kl25z_core::settings::{IR_LABELS, Id, OUTPUT_LABELS};
use pinscape_kl25z_core::store::{self, Store};
use pinscape_kl25z_core::text::Text;
use pinscape_kl25z_core::{mark, say};

use crate::cli::Options;
use crate::lang::{self, Language, tr};
use draft::Draft;
use picker::{Picker, Target, key_value, usb_code, value_key};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum Page {
    #[default]
    Overview,
    Plunger,
    Nudge,
    Buttons,
    Outputs,
    Remote,
    Tv,
    Settings,
    Backup,
    Firmware,
    Diagnostics,
    Help,
}

impl Page {
    pub const ALL: [Self; 12] = [
        Self::Overview,
        Self::Plunger,
        Self::Nudge,
        Self::Buttons,
        Self::Outputs,
        Self::Remote,
        Self::Tv,
        Self::Settings,
        Self::Backup,
        Self::Firmware,
        Self::Diagnostics,
        Self::Help,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Overview => mark!("Overview"),
            Self::Plunger => mark!("Plunger"),
            Self::Nudge => mark!("Nudge and joystick"),
            Self::Buttons => mark!("Buttons"),
            Self::Outputs => mark!("Outputs"),
            Self::Remote => mark!("Remote control"),
            Self::Tv => mark!("TV ON"),
            Self::Settings => mark!("Settings"),
            Self::Backup => mark!("Backup and restore"),
            Self::Firmware => mark!("Firmware"),
            Self::Diagnostics => mark!("Diagnostics"),
            Self::Help => mark!("Help"),
        }
    }

    fn watch(self) -> Watch {
        match self {
            Self::Overview | Self::Help => Watch::Overview,
            Self::Plunger => Watch::Plunger,
            Self::Nudge => Watch::Inputs,
            Self::Buttons => Watch::Buttons,
            Self::Outputs => Watch::Outputs,
            Self::Remote | Self::Tv | Self::Settings | Self::Backup => Watch::Settings,
            Self::Firmware => Watch::Firmware,
            Self::Diagnostics => Watch::Diagnostics,
        }
    }
}

/// Something to agree to first.
#[derive(Debug, Clone, PartialEq)]
pub enum Confirm {
    Write,
    Factory(u8),
    Install { drive: Drive, file: PathBuf },
    Switch(String),
    Close,
}

#[derive(Debug, Clone)]
pub enum ButtonEdit {
    Pulse(bool),
    Ir(u8),
    ShiftedIr(u8),
    Shift(bool),
}

#[derive(Debug, Clone)]
pub enum OutputEdit {
    Name(String),
    Flag(u8, bool),
    Logic(Logic),
    /// One half of the flipper or chime logic: the high one, or not.
    Step(bool, u8),
    Up,
    Down,
    Remove,
    Level(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Logic {
    None,
    Flipper,
    Chime,
}

impl std::fmt::Display for Logic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(tr(match self {
            Self::None => mark!("No limit"),
            Self::Flipper => mark!("Flipper"),
            Self::Chime => mark!("Chime"),
        }))
    }
}

#[derive(Debug, Clone)]
pub enum IrEdit {
    Name(String),
    Code(String),
    Flag(u8, bool),
    /// Takes over the code that was just learned.
    Learned,
    Send,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileUse {
    SaveBackup,
    LoadBackup,
    Firmware,
    Recording,
}

#[derive(Debug, Clone)]
pub enum Message {
    Tick,
    Go(Page),
    Ask(Request),
    Select(Listed),
    Dismiss,

    Set(usize, u32),
    Type(usize, String),
    Button(u8, ButtonEdit),
    Output(u8, OutputEdit),
    AddOutput,
    Ir(u8, IrEdit),
    SendCode(String),
    TypeCode(String),
    Sensor(Sensor),
    AllOff,

    Pick(Target),
    Filter(String),
    Listen,
    Pressed(keyboard::key::Physical),
    Picked(u32),

    Undo,
    Confirm(Confirm),
    Confirmed,
    Cancel,

    Browse(FileUse),
    File(FileUse, Option<PathBuf>),
    CloseWindow,
    /// The language with this code, or that of the system.
    Speak(Option<&'static str>),
    Shot(Screenshot),
    Resized(iced::Size),
}

pub struct App {
    monitor: Monitor,
    store: Store,
    pub(crate) snapshot: Snapshot,
    pub(crate) page: Page,
    pub(crate) draft: Option<Draft>,
    pub(crate) picker: Option<Picker>,
    pub(crate) confirm: Option<Confirm>,
    /// A message of the window's own, over the worker's.
    pub(crate) notice: Option<(Text, bool)>,
    /// The levels asked of the outputs being tested.
    pub(crate) levels: Vec<u8>,
    /// A remote control code typed to try out.
    pub(crate) code: String,
    /// What is typed in the slots, while it isn't a code.
    pub(crate) codes: std::collections::BTreeMap<u8, String>,
    pub(crate) firmware: Option<PathBuf>,
    pub(crate) backups: Vec<PathBuf>,
    pub(crate) images: Vec<PathBuf>,
    theme: Theme,
    system: Option<&'static Language>,
    /// The code of the language that was chosen, if one was.
    pub(crate) language: Option<&'static str>,
    /// Extra exposure and whether to show every pixel.
    pub(crate) view: (u8, bool),
    screenshot: Option<(PathBuf, u32)>,
    zoom: f32,
    /// The zoom was asked for, so the window's shape doesn't change it.
    zoom_is_set: bool,
}

impl App {
    pub fn new(options: &Options) -> (Self, Task<Message>) {
        let source: Box<dyn Source> = if options.demo {
            Box::new(Demo)
        } else {
            Box::new(Usb)
        };
        let mut app = Self::with(source, Store::for_user(options.demo));
        // Enough frames for the settings to be read.
        app.screenshot = options.screenshot.clone().map(|path| (path, 150));
        if let Some(language) = options.language {
            app.language = Some(language.code);
        }
        app.zoom = options.zoom.unwrap_or(1.0);
        app.zoom_is_set = options.zoom.is_some();
        let task = app.update(Message::Go(options.page));
        (app, task)
    }

    pub fn with(source: Box<dyn Source>, store: Store) -> Self {
        let language = store.language().and_then(|code| lang::find(&code));
        Self {
            language: language.map(|l| l.code),
            system: lang::of_system(),
            monitor: Monitor::start(source, store.clone()),
            store,
            snapshot: Snapshot::default(),
            page: Page::default(),
            draft: None,
            picker: None,
            confirm: None,
            notice: None,
            levels: Vec::new(),
            code: String::new(),
            codes: std::collections::BTreeMap::new(),
            firmware: None,
            backups: Vec::new(),
            images: Vec::new(),
            theme: Theme::custom(
                "Pinscape",
                // The dark theme's own green and red are hard to read as text.
                Palette {
                    success: iced::color!(0x4cc38a),
                    danger: iced::color!(0xff7b72),
                    ..Palette::DARK
                },
            ),
            view: (0, false),
            screenshot: None,
            zoom: 1.0,
            zoom_is_set: false,
        }
    }

    pub fn title(&self) -> String {
        match &self.snapshot.info {
            Some(_) => format!("{} - Pinscape KL25Z Config", self.snapshot.name),
            None => "Pinscape KL25Z Config".into(),
        }
    }

    pub fn theme(&self) -> Theme {
        self.theme.clone()
    }

    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let listening = self.picker.as_ref().is_some_and(|p| p.listening);
        let keys = keyboard::listen().filter_map(|event| match event {
            keyboard::Event::KeyPressed { physical_key, .. } => {
                Some(Message::Pressed(physical_key))
            }
            _ => None,
        });
        Subscription::batch([
            iced::time::every(Duration::from_millis(33)).map(|_| Message::Tick),
            iced::window::resize_events().map(|(_, size)| Message::Resized(size)),
            iced::window::close_requests().map(|_| Message::CloseWindow),
            if listening {
                keys
            } else {
                Subscription::none()
            },
        ])
    }

    /// Everything is drawn, and made for drawing, in the language chosen.
    fn speak(&self) {
        lang::speak(match self.language {
            Some(code) => lang::find(code),
            None => self.system,
        });
    }

    fn ask(&self, request: Request) {
        self.monitor.send(request);
    }

    pub(crate) fn is_changed(&self) -> bool {
        self.draft.as_ref().is_some_and(Draft::is_changed)
    }

    /// What keeps the settings from being written: numbers that are
    /// none, and codes that are none.
    pub(crate) fn invalid(&self) -> Vec<Text> {
        let mut wrong = self.draft.as_ref().map(Draft::invalid).unwrap_or_default();
        wrong.extend(
            self.codes
                .keys()
                .map(|slot| say!("Remote control code {n} is not a code", n = slot)),
        );
        wrong
    }

    /// Pin conflicts and the like in the settings as edited.
    pub(crate) fn problems(&self) -> Vec<Text> {
        self.draft
            .as_ref()
            .map(|d| check::problems(&d.settings))
            .unwrap_or_default()
    }

    /// Takes in the worker's latest.
    fn sync(&mut self) {
        self.snapshot = self.monitor.snapshot();
        let (Some(info), Some(settings)) = (&self.snapshot.info, &self.snapshot.settings) else {
            return;
        };
        let cpu = info.cpu_id.clone().unwrap_or_default();
        match &mut self.draft {
            Some(draft) if draft.cpu == cpu => draft.rebase(settings, &self.snapshot.labels),
            // Another controller: edits for the last one don't fit it.
            draft => {
                *draft = Some(Draft::new(
                    cpu,
                    settings.clone(),
                    self.snapshot.labels.clone(),
                ));
                self.picker = None;
                self.levels.clear();
                self.codes.clear();
            }
        }
    }

    fn look_for_files(&mut self) {
        self.backups = store::list(&self.store.backups(), "psconfig");
        self.images = store::list(&self.store.firmware(), "bin");
        // The one just downloaded is the one wanted.
        if let Some(path) = &self.snapshot.downloaded {
            self.firmware.get_or_insert_with(|| path.clone());
        }
    }

    fn go(&mut self, page: Page) {
        self.page = page;
        self.picker = None;
        self.notice = None;
        // The worker switches the outputs off when leaving them.
        self.levels.clear();
        if let Some(draft) = &mut self.draft {
            draft.tidy();
        }
        self.look_for_files();
        self.ask(Request::Watch(page.watch()));
    }

    fn send_levels(&mut self) {
        self.ask(Request::Outputs(self.levels.clone()));
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        self.speak();
        match message {
            Message::Tick => {
                self.sync();
                if matches!(self.page, Page::Backup | Page::Firmware) {
                    self.look_for_files();
                }
                if let Some((_, frames)) = &mut self.screenshot {
                    *frames = frames.saturating_sub(1);
                    if *frames == 0 {
                        return iced::window::latest()
                            .and_then(iced::window::screenshot)
                            .map(Message::Shot);
                    }
                }
            }
            Message::Go(page) => self.go(page),
            Message::Ask(request) => {
                self.notice = None;
                if let Request::View { exposure, whole } = request {
                    self.view = (exposure, whole);
                }
                self.ask(request);
            }
            Message::Select(listed) => {
                if listed.key != self.snapshot.selected {
                    if self.is_changed() {
                        self.confirm = Some(Confirm::Switch(listed.key));
                    } else {
                        self.ask(Request::Select(listed.key));
                    }
                }
            }
            Message::Dismiss => self.notice = None,

            Message::Set(index, value) => {
                if let Some(draft) = &mut self.draft {
                    draft.set(index, value);
                }
            }
            Message::Type(index, text) => {
                if let Some(draft) = &mut self.draft {
                    draft.type_text(index, text);
                }
            }
            Message::Button(slot, edit) => self.edit_button(slot, edit),
            Message::Output(slot, edit) => self.edit_output(slot, edit),
            Message::AddOutput => {
                if let Some(d) = &mut self.draft
                    && !outputs::insert(&mut d.settings, &mut d.labels, u8::MAX)
                {
                    self.notice = Some((say!("There is no room for another output."), true));
                }
            }
            Message::Ir(slot, edit) => self.edit_ir(slot, edit),
            Message::TypeCode(code) => self.code = code,
            Message::SendCode(code) => match code.parse::<Code>() {
                Ok(code) => {
                    self.notice = None;
                    self.ask(Request::SendIr(code));
                }
                Err(e) => self.notice = Some((say!("To send it, {what}.", what: e), true)),
            },
            Message::Sensor(sensor) => {
                // At once on the screen; the worker is a moment behind.
                self.snapshot.sensor = Some(sensor);
                self.ask(Request::SetSensor(sensor));
            }
            Message::AllOff => {
                self.levels.fill(0);
                self.send_levels();
            }

            Message::Pick(target) => {
                self.picker = self
                    .draft
                    .as_ref()
                    .and_then(|d| Picker::open(target, &d.settings));
                return iced::widget::operation::focus("filter");
            }
            Message::Filter(text) => {
                if let Some(picker) = &mut self.picker {
                    picker.filter = text;
                }
            }
            Message::Listen => {
                if let Some(picker) = &mut self.picker {
                    picker.listening = !picker.listening;
                }
            }
            Message::Pressed(key) => {
                if let keyboard::key::Physical::Code(code) = key
                    && let Some(code) = usb_code(code)
                    && self.picker.as_ref().is_some_and(|p| p.listening)
                {
                    self.picked(key_value(Key { kind: 2, code }));
                }
            }
            Message::Picked(value) => self.picked(value),

            Message::Undo => {
                self.codes.clear();
                if let Some(draft) = &mut self.draft {
                    draft.undo();
                }
            }
            Message::Confirm(confirm) => self.confirm = Some(confirm),
            Message::Cancel => {
                self.confirm = None;
                self.picker = None;
            }
            Message::Confirmed => return self.confirmed(),

            Message::Browse(purpose) => {
                let cpu = self
                    .draft
                    .as_ref()
                    .map(|d| d.cpu.clone())
                    .unwrap_or_default();
                return Task::perform(browse(purpose, cpu), move |path| {
                    Message::File(purpose, path)
                });
            }
            Message::File(_, None) => {}
            Message::File(purpose, Some(path)) => self.use_file(purpose, path),
            Message::CloseWindow => {
                if self.is_changed() {
                    self.confirm = Some(Confirm::Close);
                } else {
                    return self.close();
                }
            }
            Message::Speak(code) => {
                self.language = code;
                self.notice = self
                    .store
                    .save_language(code)
                    .err()
                    .map(|e| (say!("That didn't work: {why}", why: e), true));
            }
            Message::Resized(size) if !self.zoom_is_set => {
                // The size comes divided by the zoom that is in use.
                self.zoom = fitting_zoom(size * self.zoom);
            }
            Message::Resized(_) => {}
            Message::Shot(shot) => {
                if let Some((path, _)) = self.screenshot.take() {
                    match write_png(&path, &shot) {
                        Ok(()) => log::info!("screenshot written to {}", path.display()),
                        Err(e) => log::error!("can't write the screenshot {}: {e}", path.display()),
                    }
                }
                return self.close();
            }
        }
        Task::none()
    }

    fn close(&mut self) -> Task<Message> {
        // Outputs being tested go off before the program ends.
        self.monitor.stop();
        iced::exit()
    }

    fn use_file(&mut self, purpose: FileUse, path: PathBuf) {
        self.notice = None;
        match purpose {
            FileUse::SaveBackup => self.ask(Request::Backup(with_extension(path, "psconfig"))),
            FileUse::Recording => self.ask(Request::SaveRecording(with_extension(path, "csv"))),
            FileUse::Firmware => self.firmware = Some(path),
            FileUse::LoadBackup => {
                let Some(draft) = &mut self.draft else {
                    return;
                };
                self.notice = Some(match store::load(&path) {
                    Ok(file) => {
                        draft.load(file);
                        self.codes.clear();
                        let text = match draft.changes() {
                            0 => say!("These are the settings the controller has."),
                            n => say!(
                                "Loaded: {n} settings differ. Write them to the controller to use them.",
                                n = n
                            ),
                        };
                        (text, false)
                    }
                    Err(e) => (e, true),
                });
            }
        }
    }

    fn confirmed(&mut self) -> Task<Message> {
        match self.confirm.take() {
            Some(Confirm::Write) => {
                if let Some(draft) = &mut self.draft {
                    draft.tidy();
                    let settings = Box::new(draft.settings.clone());
                    let labels = draft.labels.clone();
                    self.notice = None;
                    self.ask(Request::Program(settings, labels));
                }
            }
            Some(Confirm::Factory(board)) => {
                if let Some(draft) = &mut self.draft {
                    draft.load_factory(board);
                    self.codes.clear();
                }
            }
            Some(Confirm::Install { drive, file }) => {
                self.notice = None;
                self.ask(Request::Install { drive, file });
            }
            Some(Confirm::Switch(key)) => {
                self.draft = None;
                self.ask(Request::Select(key));
            }
            Some(Confirm::Close) => return self.close(),
            None => {}
        }
        Task::none()
    }

    fn edit_button(&mut self, slot: u8, edit: ButtonEdit) {
        let Some(s) = self.draft.as_mut().map(|d| &mut d.settings) else {
            return;
        };
        let (plain, shifted) = (
            Id::at(variable::BUTTONS, slot),
            Id::at(variable::SHIFTED_BUTTONS, slot),
        );
        match edit {
            ButtonEdit::Pulse(on) => {
                let flags = s.byte(plain, 3);
                s.set_byte(plain, 3, if on { flags | 1 } else { flags & !1 });
            }
            ButtonEdit::Ir(code) => s.set_byte(plain, 4, code),
            ButtonEdit::ShiftedIr(code) => s.set_byte(shifted, 2, code),
            ButtonEdit::Shift(on) => s.set_byte(Id::one(16), 0, if on { slot } else { 0 }),
        }
    }

    fn edit_output(&mut self, slot: u8, edit: OutputEdit) {
        let Some(d) = &mut self.draft else {
            return;
        };
        let mut output = Output::get(&d.settings, slot);
        match edit {
            OutputEdit::Name(name) => return d.labels.set(OUTPUT_LABELS, slot, &name),
            OutputEdit::Up => return outputs::shift(&mut d.settings, &mut d.labels, slot, false),
            OutputEdit::Down => return outputs::shift(&mut d.settings, &mut d.labels, slot, true),
            OutputEdit::Remove => return outputs::remove(&mut d.settings, &mut d.labels, slot),
            OutputEdit::Level(level) => {
                self.levels.resize(outputs::count(&d.settings).into(), 0);
                if let Some(old) = self.levels.get_mut(usize::from(slot).wrapping_sub(1)) {
                    *old = level;
                }
                return self.send_levels();
            }
            OutputEdit::Flag(flag, on) => {
                output.flags = if on {
                    output.flags | flag
                } else {
                    output.flags & !flag
                };
            }
            OutputEdit::Logic(logic) => {
                use outputs::flag::{CHIME, FLIPPER};
                let flags = output.flags & !(CHIME | FLIPPER);
                // To start with: 100 ms and half power, or at most 100 ms.
                (output.flags, output.logic) = match logic {
                    Logic::None => (flags, 0),
                    Logic::Flipper => (flags | FLIPPER, 0x77),
                    Logic::Chime => (flags | CHIME, 0x80),
                };
            }
            OutputEdit::Step(high, step) => {
                let step = step & 15;
                output.logic = if high {
                    output.logic & 0x0F | step << 4
                } else {
                    output.logic & 0xF0 | step
                };
            }
        }
        output.put(&mut d.settings, slot);
    }

    fn edit_ir(&mut self, slot: u8, edit: IrEdit) {
        let Some(d) = &mut self.draft else {
            return;
        };
        let mut stored = ir::Slot::get(&d.settings, slot);
        match edit {
            IrEdit::Name(name) => return d.labels.set(IR_LABELS, slot, &name),
            IrEdit::Send => {
                self.notice = None;
                return self.ask(Request::SendIr(stored.code));
            }
            IrEdit::Code(text) => {
                let code = if text.trim().is_empty() {
                    Ok(Code::default())
                } else {
                    text.parse()
                };
                match code {
                    Ok(code) => {
                        self.codes.remove(&slot);
                        stored.code = code;
                    }
                    Err(_) => {
                        self.codes.insert(slot, text);
                        return;
                    }
                }
            }
            IrEdit::Flag(flag, on) => {
                let flags = stored.code.flags;
                stored.code.flags = if on { flags | flag } else { flags & !flag };
            }
            IrEdit::Learned => {
                if let Some(Learning::Learned(code)) = &self.snapshot.learned {
                    self.codes.remove(&slot);
                    stored.code = Code {
                        flags: code.flags | stored.code.flags & ir::TV_ON,
                        ..*code
                    };
                }
            }
        }
        stored.put(&mut d.settings, slot);
    }

    fn picked(&mut self, value: u32) {
        let (Some(picker), Some(d)) = (self.picker.take(), &mut self.draft) else {
            return;
        };
        let [low, high, ..] = value.to_le_bytes();
        let mut pair = |id: Id, at: usize| {
            d.settings.set_byte(id, at, low);
            d.settings.set_byte(id, at + 1, high);
        };
        match picker.target {
            Target::Field(index) => d.set(index, value),
            Target::ButtonPin(slot) => d.settings.set_byte(Id::at(variable::BUTTONS, slot), 0, low),
            Target::ButtonKey(slot) => pair(Id::at(variable::BUTTONS, slot), 1),
            Target::ShiftedKey(slot) => pair(Id::at(variable::SHIFTED_BUTTONS, slot), 0),
            Target::OutputPort(slot) => pair(Id::at(variable::OUTPUTS, slot), 0),
            Target::IrKey(slot) => {
                let mut stored = ir::Slot::get(&d.settings, slot);
                stored.key = value_key(value);
                stored.put(&mut d.settings, slot);
            }
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        self.speak();
        pages::window(self)
    }
}

pub fn window_settings() -> window::Settings {
    window::Settings {
        size: Size::new(WIDTH, 860.0),
        icon: icon(),
        // Unwritten settings are asked about, and outputs switched off.
        exit_on_close_request: false,
        // Wayland takes the icon from the .desktop file of this name.
        #[cfg(target_os = "linux")]
        platform_specific: window::settings::PlatformSpecific {
            application_id: env!("CARGO_PKG_NAME").into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// `assets/icon.png`, made from the `icon.svg` next to it.
fn icon() -> Option<window::Icon> {
    let file = std::io::Cursor::new(include_bytes!("../../assets/icon.png"));
    let mut image = png::Decoder::new(file).read_info().ok()?;
    let mut pixels = vec![0; image.output_buffer_size()?];
    let size = image.next_frame(&mut pixels).ok()?;
    window::icon::from_rgba(pixels, size.width, size.height).ok()
}

/// The widest page, the outputs, needs this to show all its columns.
pub const WIDTH: f32 = 1420.0;

/// Fills the width of a portrait screen: a cabinet's playfield, looked
/// at from further away than a desk.
fn fitting_zoom(size: iced::Size) -> f32 {
    if size.height > size.width {
        (size.width / WIDTH).clamp(1.0, 2.0)
    } else {
        1.0
    }
}

/// Adds the extension a file dialog may leave out.
fn with_extension(path: PathBuf, extension: &str) -> PathBuf {
    if path.extension().is_some() {
        path
    } else {
        path.with_extension(extension)
    }
}

/// Not `async` itself: the language is that of this thread.
fn browse(purpose: FileUse, cpu: String) -> impl Future<Output = Option<PathBuf>> {
    let (title, kind) = match purpose {
        FileUse::SaveBackup => (tr("Save the settings"), ""),
        FileUse::Recording => (tr("Save the recording"), ""),
        FileUse::LoadBackup => (tr("Open settings"), tr("Pinscape settings")),
        FileUse::Firmware => (tr("Open firmware"), tr("Firmware")),
    };
    async move {
        let dialog = rfd::AsyncFileDialog::new();
        let picked = match purpose {
            FileUse::SaveBackup => {
                let name = format!("Pinscape {cpu}.psconfig");
                dialog
                    .set_title(title)
                    .set_file_name(name)
                    .save_file()
                    .await
            }
            FileUse::Recording => {
                dialog
                    .set_title(title)
                    .set_file_name("recording.csv")
                    .save_file()
                    .await
            }
            FileUse::LoadBackup => {
                dialog
                    .set_title(title)
                    .add_filter(kind, &["psconfig"])
                    .pick_file()
                    .await
            }
            FileUse::Firmware => {
                dialog
                    .set_title(title)
                    .add_filter(kind, &["bin"])
                    .pick_file()
                    .await
            }
        };
        picked.map(|file| file.path().to_owned())
    }
}

fn write_png(path: &std::path::Path, shot: &Screenshot) -> Result<(), Box<dyn std::error::Error>> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, shot.size.width, shot.size.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(&shot.rgba)?;
    Ok(())
}
