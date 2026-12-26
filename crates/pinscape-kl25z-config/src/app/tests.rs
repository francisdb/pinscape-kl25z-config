//! The window, driven the way a person does: by what is on it.

use std::time::Instant;

use pinscape_kl25z_core::device::{Result, Transport};
use pinscape_kl25z_core::protocol::Command;
use pinscape_kl25z_core::sim::{Sim, pulling};

use super::*;

/// One simulated controller that runs as fast as it can, and keeps its
/// memory when the connection is lost.
#[derive(Clone)]
struct Bench {
    board: std::sync::Arc<std::sync::Mutex<(Sim, Vec<Command>)>>,
    plugged: bool,
}

impl Source for Bench {
    fn list(&mut self) -> Result<Vec<Listed>> {
        let board = Listed {
            key: "a".into(),
            label: "Test board".into(),
        };
        Ok(if self.plugged { vec![board] } else { vec![] })
    }
    fn open(&mut self, _: &str) -> Result<Box<dyn Transport>> {
        Ok(Box::new(self.clone()))
    }
}

impl Transport for Bench {
    fn write(&mut self, command: &Command) -> Result<()> {
        let mut board = self.board.lock().unwrap();
        board.1.push(*command);
        board.0.write(command)
    }
    fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>> {
        self.board.lock().unwrap().0.read(timeout)
    }
    fn now(&self) -> Instant {
        self.board.lock().unwrap().0.now()
    }
}

/// High enough that nothing has to be scrolled to.
fn simulator<'a>(view: Element<'a, Message>) -> iced_test::Simulator<'a, Message> {
    iced_test::Simulator::with_size(iced::Settings::default(), [1500.0, 5000.0], view)
}

struct Rig {
    app: App,
    bench: Bench,
    folder: tempfile::TempDir,
}

impl Rig {
    fn new(plugged: bool) -> Self {
        let board = (Sim::new(false, pulling), Vec::new());
        let bench = Bench {
            board: std::sync::Arc::new(std::sync::Mutex::new(board)),
            plugged,
        };
        let folder = tempfile::tempdir().unwrap();
        let mut app = App::with(
            Box::new(bench.clone()),
            Store::new(folder.path().to_owned()),
        );
        // The tests look for English texts, on any PC.
        app.system = None;
        Self { app, bench, folder }
    }

    /// Connected, with the settings read, on a page.
    fn on(page: Page) -> Self {
        let mut rig = Self::new(true);
        rig.send(Message::Go(Page::Settings));
        rig.until("the settings", |a| a.draft.is_some());
        rig.send(Message::Go(page));
        rig
    }

    fn send(&mut self, message: Message) {
        let _ = self.app.update(message);
    }

    fn until(&mut self, what: &str, test: impl Fn(&App) -> bool) {
        let limit = Instant::now() + Duration::from_secs(20);
        loop {
            self.send(Message::Tick);
            if test(&self.app) {
                return;
            }
            assert!(Instant::now() < limit, "waited for {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Clicks on a text and lets the window act on it.
    fn click(&mut self, words: &str) {
        let messages: Vec<Message> = {
            let mut ui = simulator(self.app.view());
            ui.click(words)
                .unwrap_or_else(|e| panic!("can't click {words}: {e}"));
            ui.into_messages().collect()
        };
        assert!(!messages.is_empty(), "{words} does nothing");
        messages.into_iter().for_each(|m| self.send(m));
    }

    fn shows(&self, words: &str) -> bool {
        simulator(self.app.view()).find(words).is_ok()
    }

    /// Every text on the screen.
    fn texts(&self) -> Vec<String> {
        let found = std::sync::Mutex::new(Vec::new());
        let look = |candidate: iced_test::selector::Candidate<'_>| -> Option<()> {
            if let iced_test::selector::Candidate::Text { content, .. } = candidate {
                found.lock().unwrap().push(content.to_owned());
            }
            None
        };
        let _ = simulator(self.app.view()).find(look);
        found.into_inner().unwrap()
    }

    fn settings(&self) -> &pinscape_kl25z_core::settings::Settings {
        &self.app.draft.as_ref().unwrap().settings
    }

    fn sent(&self) -> Vec<Command> {
        self.bench.board.lock().unwrap().1.clone()
    }
}

#[test]
fn every_page_draws_with_and_without_a_controller() {
    for plugged in [false, true] {
        let mut rig = Rig::new(plugged);
        rig.send(Message::Tick);
        for page in Page::ALL {
            rig.send(Message::Go(page));
            assert!(rig.shows(page.name()), "{page:?}, plugged in: {plugged}");
        }
    }
    let mut rig = Rig::on(Page::Overview);
    for page in Page::ALL {
        rig.click(page.name());
        assert_eq!(rig.app.page, page);
        rig.send(Message::Tick);
        assert!(!rig.shows("Reading the settings..."), "{page:?}");
    }
}

/// The test language has a mark around everything that is translated.
#[test]
fn everything_on_the_screen_is_translated() {
    let is_marked = |text: &String| {
        // What is left are numbers, names of pins, and names of things.
        let mut depth = 0;
        let outside: String = text
            .chars()
            .map(|c| {
                depth += i32::from(c == '«') - i32::from(c == '»');
                if depth > 0 { ' ' } else { c }
            })
            .collect();
        let is_name = ["Test board", "Pinscape ", "Knocker", "0029-"];
        let is_word = |w: &str| w.len() > 3;
        is_name.iter().any(|n| text.starts_with(n))
            || !outside
                .split(|c: char| !c.is_ascii_lowercase())
                .any(is_word)
    };
    let check = |rig: &Rig, what: &str| {
        let texts = rig.texts();
        assert!(texts.len() > 10, "{what}: {texts:?}");
        let missed: Vec<_> = texts.iter().filter(|t| !is_marked(t)).collect();
        assert!(missed.is_empty(), "{what}: {missed:#?}");
    };
    let mut rig = Rig::new(false);
    rig.send(Message::Speak(Some("xx")));
    for page in Page::ALL {
        rig.send(Message::Go(page));
        rig.send(Message::Tick);
        check(&rig, &format!("{page:?} without a controller"));
    }
    let mut rig = Rig::on(Page::Plunger);
    rig.send(Message::Speak(Some("xx")));
    for page in Page::ALL {
        rig.send(Message::Go(page));
        rig.until("the page", |_| true);
        check(&rig, &format!("{page:?}"));
    }
    rig.until("the timings", |a| {
        !a.snapshot.diagnostics.is_empty() || a.page != Page::Diagnostics
    });

    // The same pin twice, a number that is none, and what follows.
    rig.send(Message::Go(Page::Settings));
    let pin = rig.settings().byte(Id::at(variable::BUTTONS, 1), 0);
    rig.send(Message::Pick(Target::ButtonPin(2)));
    check(&rig, "pins");
    rig.send(Message::Picked(pin.into()));
    rig.send(Message::Type(0, "zz".into()));
    check(&rig, "problems");
    rig.send(Message::Confirm(Confirm::Write));
    check(&rig, "a question");
    rig.send(Message::Cancel);
    for target in [Target::ButtonKey(1), Target::OutputPort(1)] {
        rig.send(Message::Pick(target));
        check(&rig, &format!("{target:?}"));
        rig.send(Message::Cancel);
    }
    let path = rig.folder.path().join("mine.psconfig");
    rig.send(Message::File(FileUse::SaveBackup, Some(path)));
    rig.until("the file", |a| a.snapshot.message.is_some());
    check(&rig, "a message");
}

#[test]
fn the_language_is_chosen_and_kept() {
    let mut rig = Rig::new(false);
    assert!(rig.shows("Overview"));
    rig.send(Message::Speak(Some("xx")));
    assert!(rig.shows("«Overview»"));
    let again = |rig: &Rig| {
        let store = Store::new(rig.folder.path().to_owned());
        App::with(Box::new(rig.bench.clone()), store).language
    };
    assert_eq!(again(&rig), Some("xx"));
    // Back to the system's.
    rig.send(Message::Speak(None));
    assert!(rig.shows("Overview"));
    assert_eq!(again(&rig), None);
}

#[test]
fn without_a_controller_it_says_what_to_do() {
    let mut rig = Rig::new(false);
    rig.send(Message::Tick);
    assert!(rig.shows("No controller found"));
}

#[test]
fn the_plunger_is_calibrated_and_put_back() {
    let mut rig = Rig::on(Page::Plunger);
    rig.click("Calibrate");
    rig.until("the calibration", |a| a.snapshot.previous.is_some());
    let finished = |a: &App| {
        matches!(
            a.snapshot.run,
            Some(pinscape_kl25z_core::device::CalibrationRun::Finished(_))
        )
    };
    rig.until("its end", finished);
    assert_ne!(rig.app.snapshot.calibration, rig.app.snapshot.previous);
    // The new values are no edit of ours.
    assert!(!rig.app.is_changed());
    rig.click("Put the previous one back");
    rig.until("the old one", |a| {
        a.snapshot.calibration.is_some_and(|c| c.park == 10000)
    });
}

#[test]
fn a_button_gets_a_key_and_the_controller_gets_it_after_a_yes() {
    let mut rig = Rig::on(Page::Buttons);
    rig.send(Message::Pick(Target::ButtonKey(1)));
    assert!(rig.shows("Key for button 1"));
    rig.send(Message::Filter("magnasave right".into()));
    rig.click("Right Control (Right MagnaSave)");
    let id = Id::at(variable::BUTTONS, 1);
    assert_eq!(
        (rig.settings().byte(id, 1), rig.settings().byte(id, 2)),
        (2, 0xE4)
    );

    let writes = |rig: &Rig| rig.sent().iter().filter(|c| c[0] == 66).count();
    rig.click("Write to controller");
    assert!(rig.shows("Write the settings to the controller?"));
    rig.click("Cancel");
    assert_eq!(writes(&rig), 0);
    rig.click("Write to controller");
    rig.click("Write");
    rig.until("the write", |a| {
        a.snapshot.settings.is_some() && !a.is_changed()
    });
    assert_eq!(writes(&rig), 1);
    rig.send(Message::Go(Page::Backup));
    assert_eq!(rig.app.backups.len(), 1);
}

#[test]
fn a_key_is_chosen_by_pressing_it() {
    use iced::keyboard::key::{Code, Physical};
    let mut rig = Rig::on(Page::Buttons);
    rig.send(Message::Pick(Target::ButtonKey(2)));
    // Only once asked to.
    rig.send(Message::Pressed(Physical::Code(Code::KeyA)));
    assert!(rig.app.picker.is_some());
    rig.click("Press a key instead");
    rig.send(Message::Pressed(Physical::Code(Code::F5)));
    assert!(rig.app.picker.is_none());
    assert_eq!(rig.settings().byte(Id::at(variable::BUTTONS, 2), 2), 0x3E);
}

#[test]
fn undo_brings_back_what_the_controller_has() {
    let mut rig = Rig::on(Page::Settings);
    let unit = pinscape_kl25z_core::fields::FIELDS
        .iter()
        .position(|f| f.name == "Pinscape unit")
        .unwrap();
    rig.send(Message::Type(unit, "4".into()));
    assert_eq!(rig.settings().byte(Id::one(2), 0), 4);
    rig.click("Undo all");
    assert_eq!(rig.settings().byte(Id::one(2), 0), 1);
    assert!(!rig.shows("Write to controller"));
}

#[test]
fn what_is_invalid_can_not_be_written() {
    let mut rig = Rig::on(Page::Settings);
    let unit = pinscape_kl25z_core::fields::FIELDS
        .iter()
        .position(|f| f.name == "Pinscape unit")
        .unwrap();
    rig.send(Message::Type(unit, "4".into()));
    rig.send(Message::Type(unit, "40".into()));
    assert!(rig.shows("Must be 1 to 16"));
    let mut ui = simulator(rig.app.view());
    ui.click("Write to controller").unwrap();
    assert_eq!(ui.into_messages().count(), 0);
}

#[test]
fn outputs_are_tested_and_go_off() {
    let mut rig = Rig::on(Page::Outputs);
    rig.send(Message::Output(2, OutputEdit::Level(255)));
    let on = [200, 0, 255, 0, 0, 0, 0, 0];
    let off = [65, 5, 0, 0, 0, 0, 0, 0];
    rig.until("the output", |_| true);
    rig.send(Message::Go(Page::Overview));
    let limit = Instant::now() + Duration::from_secs(5);
    while !rig.sent().contains(&off) {
        assert!(Instant::now() < limit, "still on: {:?}", rig.sent());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(rig.sent().contains(&on));
    assert!(rig.app.levels.is_empty());
}

#[test]
fn outputs_are_edited_and_then_not_tested() {
    let mut rig = Rig::on(Page::Outputs);
    let before = outputs::count(rig.settings());
    rig.click("Add an output");
    assert_eq!(outputs::count(rig.settings()), before + 1);
    assert!(rig.shows("Write the changes to the controller first, to test the outputs."));
    rig.send(Message::Output(1, OutputEdit::Name("Knocker".into())));
    rig.send(Message::Output(1, OutputEdit::Logic(Logic::Chime)));
    rig.send(Message::Output(1, OutputEdit::Step(true, 10)));
    rig.send(Message::Output(
        1,
        OutputEdit::Flag(outputs::flag::NOISY, true),
    ));
    rig.send(Message::Output(1, OutputEdit::Down));
    let moved = Output::get(rig.settings(), 2);
    assert_eq!(
        (moved.flags, moved.logic),
        (outputs::flag::NOISY | outputs::flag::CHIME, 0xA0)
    );
    assert_eq!(
        rig.app.draft.as_ref().unwrap().labels.get(OUTPUT_LABELS, 2),
        "Knocker"
    );
    // Flipper logic replaces chime logic.
    rig.send(Message::Output(2, OutputEdit::Logic(Logic::Flipper)));
    assert_eq!(
        Output::get(rig.settings(), 2).flags,
        outputs::flag::NOISY | outputs::flag::FLIPPER
    );
}

#[test]
fn a_remote_control_code_is_learned_into_a_slot() {
    let mut rig = Rig::on(Page::Remote);
    rig.click("Learn");
    rig.until("the code", |a| a.snapshot.learned.is_some());
    rig.send(Message::Ir(3, IrEdit::Flag(ir::TV_ON, true)));
    rig.send(Message::Ir(3, IrEdit::Learned));
    let code = ir::Slot::get(rig.settings(), 3).code;
    assert_eq!(
        (code.protocol, code.code, code.flags),
        (1, 0x20DF_10EF, ir::TV_ON | ir::DITTOS)
    );
}

#[test]
fn a_code_is_typed_letter_by_letter() {
    let mut rig = Rig::on(Page::Remote);
    for text in ["1", "1.", "1.2", "1.2.", "1.2.2", "1.2.20"] {
        rig.send(Message::Ir(1, IrEdit::Code(text.into())));
        assert_eq!(rig.app.invalid().is_empty(), text.len() > 4, "{text}");
    }
    assert_eq!(ir::Slot::get(rig.settings(), 1).code.to_string(), "1.2.20");
    rig.send(Message::Ir(1, IrEdit::Code(String::new())));
    assert_eq!(ir::Slot::get(rig.settings(), 1).code, Code::default());
    rig.send(Message::SendCode("what".into()));
    assert!(rig.app.notice.as_ref().is_some_and(|n| n.1));
}

#[test]
fn a_backup_is_loaded_to_look_at_before_it_is_written() {
    let mut rig = Rig::on(Page::Backup);
    let path = rig.folder.path().join("mine");
    rig.send(Message::File(FileUse::SaveBackup, Some(path.clone())));
    rig.until("the file", |a| a.snapshot.message.is_some());
    let path = path.with_extension("psconfig");
    let text = std::fs::read_to_string(&path)
        .unwrap()
        .replace("\n2: 1 ", "\n2: 6 ");
    std::fs::write(&path, text).unwrap();
    rig.send(Message::File(FileUse::LoadBackup, Some(path.clone())));
    assert_eq!(rig.settings().byte(Id::one(2), 0), 6);
    assert_eq!(rig.app.draft.as_ref().unwrap().changes(), 1);
    std::fs::write(&path, "nonsense").unwrap();
    rig.send(Message::File(FileUse::LoadBackup, Some(path)));
    assert!(rig.app.notice.as_ref().is_some_and(|n| n.1));
    assert_eq!(rig.settings().byte(Id::one(2), 0), 6);
}

#[test]
fn factory_settings_are_asked_about() {
    let mut rig = Rig::on(Page::Settings);
    rig.click("Arnoz RigMaster");
    assert!(rig.shows("Load factory settings?"));
    assert!(!rig.app.is_changed());
    rig.click("Load");
    assert_eq!(rig.settings().byte(Id::one(14), 0), 4);
    assert!(rig.sent().iter().all(|c| c[0] != 66));
}

#[test]
fn closing_with_changes_asks_first() {
    let mut rig = Rig::on(Page::Settings);
    rig.send(Message::Button(1, ButtonEdit::Shift(true)));
    rig.send(Message::CloseWindow);
    assert!(rig.shows("Close without writing?"));
    rig.click("Cancel");
    assert!(rig.app.confirm.is_none());
}

#[test]
fn pin_trouble_is_shown() {
    let mut rig = Rig::on(Page::Settings);
    let pin = rig.settings().byte(Id::at(variable::BUTTONS, 1), 0);
    rig.send(Message::Pick(Target::ButtonPin(2)));
    rig.send(Message::Picked(pin.into()));
    assert!(rig.shows("Pins to look at"));
    assert!(rig.shows("PTC2 is used more than once: button 1 and button 2."));
}

#[test]
fn a_file_name_gets_its_extension() {
    let named = |p: &str| with_extension(p.into(), "csv").display().to_string();
    assert_eq!(
        (named("a").as_str(), named("a.txt").as_str()),
        ("a.csv", "a.txt")
    );
}

#[test]
fn a_portrait_screen_is_enlarged_to_fit() {
    let mut rig = Rig::on(Page::Outputs);
    rig.send(Message::Resized(iced::Size::new(2160.0, 3840.0)));
    let zoom = rig.app.zoom();
    assert!((zoom - 2160.0 / WIDTH).abs() < 0.001);
    // The same window again, now measured with the zoom in use.
    rig.send(Message::Resized(iced::Size::new(
        2160.0 / zoom,
        3840.0 / zoom,
    )));
    assert!((rig.app.zoom() - zoom).abs() < 0.001);
    rig.send(Message::Resized(iced::Size::new(
        1920.0 / zoom,
        1080.0 / zoom,
    )));
    assert!((rig.app.zoom() - 1.0).abs() < 0.001);
}

#[test]
fn a_zoom_that_was_asked_for_stays() {
    let mut rig = Rig::on(Page::Outputs);
    rig.app.zoom = 1.2;
    rig.app.zoom_is_set = true;
    rig.send(Message::Resized(iced::Size::new(2160.0, 3840.0)));
    assert!((rig.app.zoom() - 1.2).abs() < 0.001);
}

#[test]
fn the_window_has_an_icon() {
    let (_, size) = window_settings().icon.unwrap().into_raw();
    assert_eq!((size.width, size.height), (128, 128));
}
