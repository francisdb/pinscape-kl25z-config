//! The pages that change the controller's settings.

use iced::widget::{
    button, checkbox, column, container, pick_list, row, scrollable, slider, text, text_input,
};
use iced::{Alignment, Length};
use pinscape_kl25z_core::device::Relay;
use pinscape_kl25z_core::fields::{PLUNGER, USB};
use pinscape_kl25z_core::ir::{self, Learning};
use pinscape_kl25z_core::monitor::Request;
use pinscape_kl25z_core::names::Key;
use pinscape_kl25z_core::outputs::{self, Output, flag};
use pinscape_kl25z_core::protocol::variable;
use pinscape_kl25z_core::settings::{BOARDS, IR_LABELS, Id, OUTPUT_LABELS};

use super::draft::Draft;
use super::pages::entry;
use super::picker::Target;
use super::widgets::{
    GAP, Piece, action, card, choice, fact, heading, note, pin_label, section, sections, small,
    title, warning,
};
use super::{App, ButtonEdit, Confirm, FileUse, IrEdit, Logic, Message, OutputEdit, draw};
use crate::lang::{show, tr};
use crate::tr;

/// A page of settings, once they are read.
fn page<'a>(app: &'a App, content: impl FnOnce(&'a Draft) -> Piece<'a>) -> Piece<'a> {
    let body = match &app.draft {
        Some(draft) => content(draft),
        None => card(text(tr("Reading the settings..."))),
    };
    column![title(tr(app.page.name())), body].spacing(20).into()
}

/// The remote control codes to choose from, for a button.
fn code_choice<'a>(d: &Draft, chosen: u8, edit: impl Fn(u8) -> Message + 'a) -> Piece<'a> {
    let name = |slot: u8| match (slot, d.labels.get(IR_LABELS, slot)) {
        (0, _) => tr("None").to_owned(),
        (slot, "") => tr!("Code {n}", n = slot),
        (slot, name) => format!("{slot} {name}"),
    };
    let slots = std::iter::once(0).chain(d.settings.slots(variable::IR_CONTROL));
    let names: Vec<Slot> = slots.map(|slot| Slot(slot, name(slot))).collect();
    let chosen = names.iter().find(|s| s.0 == chosen).cloned();
    pick_list(names, chosen, move |s| edit(s.0))
        .text_size(14)
        .width(110)
        .into()
}

#[derive(Debug, Clone, PartialEq)]
struct Slot(u8, String);

impl std::fmt::Display for Slot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.1)
    }
}

fn head<'a>(names: &[(&'a str, f32)]) -> Piece<'a> {
    let cells = names
        .iter()
        .map(|(name, width)| container(note(*name)).width(*width).into());
    row(cells).spacing(8).into()
}

pub fn buttons(app: &App) -> Piece<'_> {
    page(app, |d| {
        let s = &d.settings;
        let shift = s.byte(Id::one(16), 0);
        let columns = [
            ("", 40.0),
            (tr("Pin"), 170.0),
            (tr("Sends"), 210.0),
            (tr("Remote code"), 110.0),
            (tr("Pulse"), 45.0),
            (tr("Shift"), 45.0),
            (tr("With Shift, sends"), 210.0),
            (tr("Remote code"), 110.0),
        ];
        let rows = s.slots(variable::BUTTONS).into_iter().map(|slot| {
            let (plain, shifted) = (
                Id::at(variable::BUTTONS, slot),
                Id::at(variable::SHIFTED_BUTTONS, slot),
            );
            let key = Key {
                kind: s.byte(plain, 1),
                code: s.byte(plain, 2),
            };
            let second = Key {
                kind: s.byte(shifted, 0),
                code: s.byte(shifted, 1),
            };
            let pressed =
                app.snapshot.buttons.get(usize::from(slot).wrapping_sub(1)) == Some(&true);
            let style = if pressed {
                container::success
            } else {
                container::transparent
            };
            row![
                container(text(slot.to_string()))
                    .center_x(40)
                    .padding(4)
                    .style(style),
                choice(
                    pin_label(app, s.byte(plain, 0)),
                    170.0,
                    Message::Pick(Target::ButtonPin(slot))
                ),
                choice(
                    show(&key.into()),
                    210.0,
                    Message::Pick(Target::ButtonKey(slot))
                ),
                code_choice(d, s.byte(plain, 4), move |c| Message::Button(
                    slot,
                    ButtonEdit::Ir(c)
                )),
                container(
                    checkbox(s.byte(plain, 3) & 1 != 0)
                        .on_toggle(move |on| Message::Button(slot, ButtonEdit::Pulse(on)))
                )
                .width(45),
                container(
                    checkbox(shift == slot)
                        .on_toggle(move |on| Message::Button(slot, ButtonEdit::Shift(on)))
                )
                .width(45),
                choice(
                    show(&second.into()),
                    210.0,
                    Message::Pick(Target::ShiftedKey(slot))
                ),
                code_choice(d, s.byte(shifted, 2), move |c| Message::Button(
                    slot,
                    ButtonEdit::ShiftedIr(c)
                )),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into()
        });
        let table = column![head(&columns), column(rows).spacing(4)].spacing(8);
        let table = scrollable(table).direction(scrollable::Direction::Horizontal(
            scrollable::Scrollbar::default(),
        ));
        column![
            card(column![
                text(tr("Press a button in the cabinet: its number lights up green.")),
                note(tr("Pulse sends a short press each time the button changes, for a switch such as the coin door.")),
            ]
            .spacing(4)),
            card(table),
            section(app, "Shift button"),
            section(app, "Night mode"),
            section(app, "Calibration button"),
            section(app, "ZB Launch Ball"),
        ]
        .spacing(20)
        .into()
    })
}

pub fn outputs(app: &App) -> Piece<'_> {
    page(app, |d| {
        let count = outputs::count(&d.settings);
        let testable = !d.outputs_changed();
        let on = app.levels.iter().filter(|l| **l > 0).count();
        let test: Piece = if testable {
            let off = (on > 0).then_some(Message::AllOff);
            row![
                text(tr("Test the outputs with their switch or slider.")),
                action(tr("All off"), off)
            ]
            .spacing(GAP)
            .align_y(Alignment::Center)
            .into()
        } else {
            warning(tr(
                "Write the changes to the controller first, to test the outputs.",
            ))
        };
        let columns = [
            ("", 34.0),
            (tr("Name"), 140.0),
            (tr("Port"), 200.0),
            (tr("Active low"), 65.0),
            (tr("Noisy"), 45.0),
            (tr("Gamma"), 50.0),
            (tr("Time limit"), 265.0),
            (tr("Test"), 130.0),
            (tr("Move"), 130.0),
        ];
        let rows = (1..=count).map(|slot| output(app, d, slot, testable));
        let table = column![head(&columns), column(rows).spacing(4)].spacing(8);
        let table = scrollable(table).direction(scrollable::Direction::Horizontal(
            scrollable::Scrollbar::default(),
        ));
        let night = app.snapshot.joystick.night_mode;
        let safety = tr(
            "Coils burn out when they stay on: give them a time limit. Never leave a coil on while testing.",
        );
        column![
            card(
                column![
                    test,
                    checkbox(night)
                        .label(tr("Night mode"))
                        .on_toggle(|on| Message::Ask(Request::NightMode(on))),
                    note(safety),
                ]
                .spacing(GAP)
            ),
            card(
                column![table, action(tr("Add an output"), Some(Message::AddOutput))].spacing(GAP)
            ),
        ]
        .spacing(20)
        .into()
    })
}

fn output<'a>(app: &'a App, d: &'a Draft, slot: u8, testable: bool) -> Piece<'a> {
    let o = Output::get(&d.settings, slot);
    let board = d.settings.byte(Id::one(14), 0);
    let edit = move |edit| Message::Output(slot, edit);
    let tick = |bit: u8, width: f32| {
        let mark =
            checkbox(o.flags & bit != 0).on_toggle(move |on| edit(OutputEdit::Flag(bit, on)));
        container(mark).width(width)
    };
    let logic = if o.flags & flag::FLIPPER != 0 {
        Logic::Flipper
    } else if o.flags & flag::CHIME != 0 {
        Logic::Chime
    } else {
        Logic::None
    };
    let kinds = [Logic::None, Logic::Flipper, Logic::Chime];
    let kind = pick_list(kinds, Some(logic), move |l| edit(OutputEdit::Logic(l)))
        .text_size(14)
        .width(95);
    let build = app.snapshot.info.as_ref().and_then(|i| i.build);
    let steps = |high: bool, label: fn(u8, Option<_>) -> String| {
        let names: Vec<Slot> = (0..16).map(|i| Slot(i, label(i, build))).collect();
        let now = if high { o.logic >> 4 } else { o.logic & 15 };
        let chosen = names.get(usize::from(now)).cloned();
        pick_list(names, chosen, move |s| edit(OutputEdit::Step(high, s.0)))
            .text_size(14)
            .width(77)
    };
    let limit: Piece = match logic {
        Logic::None => row![kind],
        Logic::Flipper => row![
            kind,
            steps(true, |i, build| format!(
                "{} ms",
                outputs::flipper_ms(i, build)
            )),
            steps(false, |i, _| format!("{}%", outputs::hold_percent(i))),
        ],
        Logic::Chime => row![
            kind,
            steps(false, |i, _| format!("{} ms", outputs::chime_ms(i))),
            steps(true, |i, _| if i == 0 {
                tr("Forever").into()
            } else {
                format!("{} ms", outputs::chime_ms(i))
            }),
        ],
    }
    .spacing(6)
    .into();
    let level = app
        .levels
        .get(usize::from(slot).wrapping_sub(1))
        .copied()
        .unwrap_or(0);
    let test: Piece = if !testable || o.kind == outputs::VIRTUAL {
        note("-")
    } else if o.dims() {
        slider(0..=255u8, level, move |l| edit(OutputEdit::Level(l))).into()
    } else {
        let to = if level > 0 { 0 } else { 255 };
        small(
            if level > 0 { tr("On") } else { tr("Off") },
            Some(edit(OutputEdit::Level(to))),
        )
    };
    row![
        text(slot.to_string()).width(34),
        entry("", d.labels.get(OUTPUT_LABELS, slot), 140.0, move |t| edit(
            OutputEdit::Name(t)
        )),
        choice(
            show(&o.describe(board)),
            200.0,
            Message::Pick(Target::OutputPort(slot))
        ),
        tick(flag::ACTIVE_LOW, 65.0),
        tick(flag::NOISY, 45.0),
        tick(flag::GAMMA, 50.0),
        container(limit).width(265),
        container(test).width(130),
        row![
            small(tr("Up"), Some(edit(OutputEdit::Up))),
            small(tr("Dn"), Some(edit(OutputEdit::Down))),
            small(tr("X"), Some(edit(OutputEdit::Remove))),
        ]
        .spacing(4)
        .width(130),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}

pub fn remote(app: &App) -> Piece<'_> {
    page(app, |d| {
        let s = &app.snapshot;
        let learn = (!s.learning).then_some(Message::Ask(Request::LearnIr));
        let found: Piece = match &s.learned {
            _ if s.learning => text(tr(
                "Listening: hold the remote at the receiver and keep its button down.",
            ))
            .into(),
            Some(Learning::Learned(code)) => {
                let name = ir::protocol_name(code.protocol);
                text(tr!(
                    "Learned {code} ({protocol}). Use it in one of the codes below.",
                    code = code,
                    protocol: name
                ))
                .into()
            }
            Some(_) => warning(tr("No code was recognized in ten seconds.")),
            None => note(tr(
                "It needs a receiver, set up at the bottom of this page.",
            )),
        };
        let mut top = column![
            heading(tr("Learn a code")),
            row![action(tr("Learn"), learn)],
            found
        ];
        if !s.signal.is_empty() {
            top = top.push(draw::signal(&s.signal));
        }
        let try_out = column![
            heading(tr("Try a code")),
            row![
                entry("1.0.20DF10EF", &app.code, 260.0, Message::TypeCode),
                action(tr("Send"), Some(Message::SendCode(app.code.clone()))),
            ]
            .spacing(GAP)
            .align_y(Alignment::Center),
            note(tr("Protocol, flags and code, in hex.")),
        ];
        let learned = matches!(s.learned, Some(Learning::Learned(_)));
        let columns = [
            ("", 34.0),
            (tr("Name"), 150.0),
            (tr("Code"), 200.0),
            ("", 170.0),
            (tr("Send at power on"), 110.0),
            (tr("Ditto codes"), 75.0),
            (tr("Receiving it sends"), 210.0),
        ];
        let rows = d
            .settings
            .slots(variable::IR_CONTROL)
            .into_iter()
            .map(|slot| {
                let stored = ir::Slot::get(&d.settings, slot);
                let empty = stored.code.protocol == 0;
                let edit = move |edit| Message::Ir(slot, edit);
                let shown = match app.codes.get(&slot) {
                    Some(typed) => typed.clone(),
                    None if empty && stored.code.code == 0 => String::new(),
                    None => stored.code.to_string(),
                };
                let tick = |bit: u8, width: f32| {
                    let on = stored.code.flags & bit != 0;
                    container(checkbox(on).on_toggle(move |on| edit(IrEdit::Flag(bit, on))))
                        .width(width)
                };
                row![
                    text(slot.to_string()).width(34),
                    entry("", d.labels.get(IR_LABELS, slot), 150.0, move |t| edit(
                        IrEdit::Name(t)
                    )),
                    entry(tr("None"), &shown, 200.0, move |t| edit(IrEdit::Code(t))),
                    row![
                        small(tr("Use"), learned.then_some(edit(IrEdit::Learned))),
                        small(tr("Send"), (!empty).then_some(edit(IrEdit::Send))),
                    ]
                    .spacing(4)
                    .width(170),
                    tick(ir::TV_ON, 110.0),
                    tick(ir::DITTOS, 75.0),
                    choice(
                        show(&stored.key.into()),
                        210.0,
                        Message::Pick(Target::IrKey(slot))
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center)
                .into()
            });
        let table = column![head(&columns), column(rows).spacing(4)].spacing(8);
        column![
            card(top.spacing(GAP)),
            card(try_out.spacing(8)),
            card(table),
            section(app, "Remote control"),
        ]
        .spacing(20)
        .into()
    })
}

pub fn tv(app: &App) -> Piece<'_> {
    page(app, |_| {
        let relay = |to| Some(Message::Ask(Request::TvRelay(to)));
        column![
            card(
                column![
                    heading(tr("Now")),
                    fact(tr("Status"), tr(app.snapshot.joystick.tv_status())),
                    row![
                        action(tr("Relay on"), relay(Relay::On)),
                        action(tr("Relay off"), relay(Relay::Off)),
                        action(tr("Pulse, as at power on"), relay(Relay::Pulse)),
                    ]
                    .spacing(GAP),
                    note(tr(
                        "Codes to send at power on are set up under Remote control."
                    )),
                ]
                .spacing(GAP)
            ),
            section(app, "TV ON"),
        ]
        .spacing(20)
        .into()
    })
}

pub fn settings(app: &App) -> Piece<'_> {
    page(app, |d| {
        let mut content = column![].spacing(20);
        let problems = app.problems();
        if !problems.is_empty() {
            let list = column![heading(tr("Pins to look at"))]
                .extend(problems.iter().map(|p| warning(show(p))));
            content = content.push(card(list.spacing(6)));
        }
        if d.settings.byte(Id::one(1), 1) == 0xFA {
            content = content.push(note(tr(
                "LedWiz unit 1 is product ID 00F0, unit 2 is 00F1, and so on.",
            )));
        }
        let boards = BOARDS.iter().filter_map(|(id, name)| {
            let id = u8::try_from(*id).ok()?;
            Some(small(
                tr(name),
                Some(Message::Confirm(Confirm::Factory(id))),
            ))
        });
        let factory = column![
            heading(tr("Factory settings")),
            note(tr(
                "Sets up the buttons, outputs and pins for a board. Nothing is written until you say so."
            )),
            row(boards).spacing(6).wrap(),
        ];
        // These have a page of their own.
        let elsewhere = [
            "Joystick",
            "Accelerometer",
            "Calibration button",
            "ZB Launch Ball",
            "TV ON",
            "Remote control",
            "Night mode",
            "Shift button",
        ];
        let here = sections()
            .into_iter()
            .filter(|name| !elsewhere.contains(name));
        // The sensor is also on the Plunger page, once there is one.
        debug_assert!(here.clone().any(|n| n == PLUNGER) && here.clone().any(|n| n == USB));
        content
            .extend(here.filter_map(|name| section(app, name)))
            .push(card(factory.spacing(GAP)))
            .into()
    })
}

pub fn backup(app: &App) -> Piece<'_> {
    page(app, |_| {
        let list: Vec<Piece> = app
            .backups
            .iter()
            .map(|path| {
                let name = path.file_stem().unwrap_or_default().to_string_lossy();
                let load = Message::File(FileUse::LoadBackup, Some(path.clone()));
                row![
                    text(name).width(Length::Fill),
                    small(tr("Load"), Some(load))
                ]
                .spacing(GAP)
                .into()
            })
            .collect();
        let mut automatic = column![
            heading(tr("Automatic backups")),
            note(tr(
                "Made before settings are written and before firmware is installed. The name is the CPU ID and the time."
            )),
        ];
        if list.is_empty() {
            automatic = automatic.push(text(tr("None yet")));
        }
        column![
            card(
                column![
                    heading(tr("Back up")),
                    text(tr("Writes every setting on the controller to a file, which the Windows tool can also read.")),
                    action(tr("Save as..."), Some(Message::Browse(FileUse::SaveBackup))),
                ]
                .spacing(GAP)
            ),
            card(
                column![
                    heading(tr("Restore")),
                    text(tr("Loads a file into this window. Look it over, then write it to the controller.")),
                    action(tr("Open a file..."), Some(Message::Browse(FileUse::LoadBackup))),
                ]
                .spacing(GAP)
            ),
            card(automatic.extend(list).spacing(8)),
        ]
        .spacing(20)
        .into()
    })
}

pub fn picker(app: &App) -> Option<Piece<'_>> {
    let picker = app.picker.as_ref()?;
    let mut content = column![heading(picker.title.as_str())].spacing(GAP);
    if picker.is_for_a_key() {
        let label = if picker.listening {
            tr("Press a key now, or click here to choose")
        } else {
            tr("Press a key instead")
        };
        content = content.push(small(label, Some(Message::Listen)));
    }
    if !picker.listening {
        let filter = text_input(tr("Search"), &picker.filter)
            .id("filter")
            .on_input(Message::Filter);
        let items = picker.shown().map(|item| {
            let line = row![
                text(item.name.as_str()).width(Length::Fill),
                note(item.detail.as_str())
            ]
            .spacing(GAP);
            button(line)
                .width(Length::Fill)
                .style(button::text)
                .on_press(Message::Picked(item.value))
                .into()
        });
        content = content
            .push(filter)
            .push(scrollable(column(items)).height(420));
    }
    let content = content.push(action(tr("Cancel"), Some(Message::Cancel)));
    Some(
        container(content)
            .padding(24)
            .width(620)
            .style(container::rounded_box)
            .into(),
    )
}
