//! The window's frame, and the pages that show what the controller does.

use iced::widget::{
    button, center, checkbox, column, container, opaque, pick_list, progress_bar, radio, row, rule,
    scrollable, slider, stack, text, text_input,
};
use iced::{Alignment, Color, Element, Length, Theme};
use pinscape_kl25z_core::device::CalibrationRun;
use pinscape_kl25z_core::fields::SCAN_MODES;
use pinscape_kl25z_core::firmware::Drive;
use pinscape_kl25z_core::mark;
use pinscape_kl25z_core::monitor::{Request, Sensor, Snapshot};
use pinscape_kl25z_core::protocol::{Detail, Filters, sensor_name};
use pinscape_kl25z_core::settings::BOARDS;

use super::settings_pages as edit;
use super::widgets::{
    GAP, Piece, action, card, danger, fact, good, heading, note, small, spread, title, warning,
};
use super::{App, Confirm, FileUse, Message, Page, draw};
use crate::lang::{self, show, tr};
use crate::tr;

pub fn window(app: &App) -> Element<'_, Message> {
    let page: Piece = match app.page {
        Page::Overview => overview(app),
        Page::Plunger => connected(app, plunger),
        Page::Nudge => connected(app, nudge),
        Page::Buttons => connected(app, edit::buttons),
        Page::Outputs => connected(app, edit::outputs),
        Page::Remote => connected(app, edit::remote),
        Page::Tv => connected(app, edit::tv),
        Page::Settings => connected(app, edit::settings),
        Page::Backup => connected(app, edit::backup),
        Page::Firmware => firmware(app),
        Page::Diagnostics => connected(app, diagnostics),
        Page::Help => help(),
    };
    let body = scrollable(container(page).padding(24).width(Length::Fill)).height(Length::Fill);
    let mut main = column![].width(Length::Fill);
    main = main.push(status(app)).push(body).push(footer(app));
    let base = row![menu(app), rule::vertical(1), main];
    let over: Option<Piece> = match (&app.confirm, &app.picker) {
        (Some(confirm), _) => Some(asking(app, confirm)),
        (None, Some(_)) => edit::picker(app),
        (None, None) => None,
    };
    let mut layers = stack![base];
    if let Some(over) = over {
        let shade = |_: &Theme| container::Style::from(Color::BLACK.scale_alpha(0.6));
        layers = layers.push(opaque(center(over).style(shade)));
    }
    layers.into()
}

fn menu(app: &App) -> Piece<'_> {
    let pages = Page::ALL.into_iter().map(|page| {
        let style = if page == app.page {
            button::primary
        } else {
            button::text
        };
        button(text(tr(page.name())))
            .width(Length::Fill)
            .style(style)
            .on_press(Message::Go(page))
            .into()
    });
    let pages = scrollable(column(pages).spacing(2)).height(Length::Fill);
    // Without a title bar, as on some Linux desktops, this is the way out.
    let quit = button(text(tr("Quit")))
        .width(Length::Fill)
        .style(button::secondary)
        .on_press(Message::CloseWindow);
    container(column![pages, language(app), quit].spacing(GAP))
        .padding(10)
        .width(200)
        .into()
}

/// Shown when there is a choice.
fn language(app: &App) -> Option<Piece<'_>> {
    #[derive(Clone, PartialEq)]
    struct Item(Option<&'static str>, &'static str);
    impl std::fmt::Display for Item {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(self.1)
        }
    }
    let system = Item(None, tr("System language"));
    let all = lang::all().iter().map(|l| Item(Some(l.code), l.name));
    let items: Vec<Item> = std::iter::once(system).chain(all).collect();
    let chosen = items.iter().find(|i| i.0 == app.language).cloned();
    (lang::all().len() > 1).then(|| {
        pick_list(items, chosen, |i| Message::Speak(i.0))
            .text_size(14)
            .width(Length::Fill)
            .into()
    })
}

/// What just happened, and how far a long task is.
fn status(app: &App) -> Option<Piece<'_>> {
    let s = &app.snapshot;
    let line: Piece = if let Some((what, part)) = s.progress {
        row![text(tr(what)).width(220), progress_bar(0.0..=1.0, part)]
            .spacing(GAP)
            .into()
    } else {
        let (message, own) = match (&app.notice, &s.message) {
            (Some(notice), _) => (notice, true),
            (None, Some(message)) => (message, false),
            (None, None) => return None,
        };
        let words = if message.1 {
            warning(show(&message.0))
        } else {
            good(show(&message.0))
        };
        let words = container(words).width(Length::Fill);
        row![
            words,
            own.then(|| small(tr("Close"), Some(Message::Dismiss)))
        ]
        .spacing(GAP)
        .into()
    };
    Some(container(line).padding([10, 24]).into())
}

/// Shown while there is something to write.
fn footer(app: &App) -> Option<Piece<'_>> {
    let draft = app
        .draft
        .as_ref()
        .filter(|d| d.is_changed() || !app.codes.is_empty())?;
    let (invalid, problems) = (app.invalid(), app.problems());
    let about: Piece = match (invalid.first(), problems.first()) {
        (Some(wrong), _) => warning(show(wrong)),
        (None, Some(problem)) => warning(show(problem)),
        (None, None) => text(tr!(
            "{n} changes are not on the controller yet.",
            n = draft.changes()
        ))
        .into(),
    };
    let ready = invalid.is_empty() && draft.changes() > 0 && app.snapshot.info.is_some();
    let write = ready.then_some(Message::Confirm(Confirm::Write));
    let line = row![
        container(about).width(Length::Fill),
        small(tr("Undo all"), Some(Message::Undo)),
        action(tr("Write to controller"), write),
    ];
    Some(
        container(line.spacing(GAP).align_y(Alignment::Center))
            .padding([10, 24])
            .style(container::dark)
            .into(),
    )
}

fn asking<'a>(app: &'a App, confirm: &'a Confirm) -> Piece<'a> {
    let (question, about, yes): (_, String, _) = match confirm {
        Confirm::Write => (
            tr("Write the settings to the controller?"),
            tr("The settings it has now are backed up first. The controller restarts with the new ones.").into(),
            action(tr("Write"), Some(Message::Confirmed)),
        ),
        Confirm::Factory(board) => {
            let name = BOARDS.iter().find(|b| b.0 == u32::from(*board)).map_or("", |b| b.1);
            (
                tr("Load factory settings?"),
                tr!("Buttons, outputs and pins become those of: {board}. Nothing is written until you say so.", board: name),
                action(tr("Load"), Some(Message::Confirmed)),
            )
        }
        Confirm::Install { drive, file } => (
            tr("Install this firmware?"),
            tr!(
                "{file} goes to the KL25Z at {path}. Don't unplug it until it is done.",
                file = file.file_name().unwrap_or_default().to_string_lossy(),
                path = drive.path.display()
            ),
            action(tr("Install"), Some(Message::Confirmed)),
        ),
        Confirm::Switch(_) => (
            tr("Leave these changes?"),
            tr("They are not on this controller yet, and are lost when you switch to the other.").into(),
            danger(tr("Leave them"), Some(Message::Confirmed)),
        ),
        Confirm::Close => (
            tr("Close without writing?"),
            tr("The changes are not on the controller yet, and are lost.").into(),
            danger(tr("Close"), Some(Message::Confirmed)),
        ),
    };
    let mut content = column![heading(question), text(about)].spacing(GAP);
    if let Confirm::Install { drive, .. } = confirm {
        content = content.push(settings_after(app, drive));
    }
    if matches!(confirm, Confirm::Write) {
        let problems = app.problems();
        if !problems.is_empty() {
            content = content.push(warning(tr(
                "There is something wrong with the pins, and parts may not work:",
            )));
            content = content.extend(problems.iter().take(8).map(|p| warning(show(p))));
        }
    }
    let answers = row![spread(), action(tr("Cancel"), Some(Message::Cancel)), yes].spacing(GAP);
    container(content.push(answers))
        .padding(24)
        .width(560)
        .style(container::rounded_box)
        .into()
}

/// A page that has nothing to show without a controller.
fn connected<'a>(app: &'a App, page: impl Fn(&'a App) -> Piece<'a>) -> Piece<'a> {
    // While it restarts, edits stay on the screen.
    if app.snapshot.info.is_some() || app.draft.as_ref().is_some_and(super::Draft::is_changed) {
        return page(app);
    }
    column![title(tr(app.page.name())), missing(&app.snapshot)]
        .spacing(20)
        .into()
}

fn missing(s: &Snapshot) -> Piece<'_> {
    if s.restarting {
        return card(
            column![
                heading(tr("The controller is restarting")),
                text(tr("It is back in a few seconds.")),
            ]
            .spacing(GAP),
        );
    }
    let mut content = column![
        heading(tr("No controller found")),
        text(tr(
            "Connect the KL25Z with its joystick port: the USB socket that is not marked SDA."
        )),
    ];
    if let Some(problem) = &s.problem {
        content = content.push(warning(show(problem)));
    }
    let new = note(tr(
        "Is it new, without firmware? Then connect the other port, and go to Firmware.",
    ));
    card(content.push(new).spacing(GAP))
}

fn overview(app: &App) -> Piece<'_> {
    let s = &app.snapshot;
    let mut content = column![title(tr("Overview"))].spacing(20);
    if s.devices.len() > 1 {
        let chosen = s.devices.iter().find(|d| d.key == s.selected).cloned();
        content = content.push(pick_list(
            s.devices.iter().map(Choice::from).collect::<Vec<_>>(),
            chosen.as_ref().map(Choice::from),
            |c| Message::Select(c.0),
        ));
    }
    let Some(info) = &s.info else {
        return content.push(missing(s)).into();
    };
    let unknown = || tr("Unknown").to_owned();
    let facts = column![
        heading(s.name.as_str()),
        fact(
            tr("Pinscape unit"),
            info.unit.map_or_else(unknown, |u| u.to_string())
        ),
        fact(
            tr("Firmware"),
            info.build.map_or_else(unknown, |b| b.to_string())
        ),
        fact(tr("CPU ID"), info.cpu_id.clone().unwrap_or_else(unknown)),
        fact(
            tr("Programmer ID"),
            info.programmer.clone().unwrap_or_else(unknown)
        ),
        fact(tr("Outputs"), info.config.outputs.to_string()),
        fact(tr("Plunger sensor"), tr(sensor_name(info.sensor))),
        fact(
            tr("Free memory"),
            info.config
                .free_ram
                .map_or_else(unknown, |b| tr!("{n} bytes", n = b))
        ),
    ];
    content = content.push(card(facts.spacing(6)));
    if !info.config.configured {
        content = content.push(warning(tr(
            "It runs on factory settings: nothing was saved on it yet.",
        )));
    }
    let night = s.joystick.night_mode;
    let now = column![
        heading(tr("Now")),
        fact(tr("Calibration"), tr(calibration_state(s))),
        fact(tr("TV"), tr(s.joystick.tv_status())),
        row![
            text(tr("Night mode")).width(170),
            checkbox(night)
                .label(tr("On"))
                .on_toggle(|on| Message::Ask(Request::NightMode(on))),
        ]
        .spacing(GAP),
        note(tr(
            "Night mode keeps the noisy outputs quiet. Set here, it lasts until the controller restarts."
        )),
    ];
    content.push(card(now.spacing(8))).into()
}

#[derive(Debug, Clone, PartialEq)]
struct Choice(super::Listed);

impl From<&super::Listed> for Choice {
    fn from(listed: &super::Listed) -> Self {
        Self(listed.clone())
    }
}

impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&tr!(
            "{controller} at {place}",
            controller = self.0.label,
            place = self.0.key
        ))
    }
}

fn calibration_state(s: &Snapshot) -> &'static str {
    match s.calibration {
        Some(c) if !c.calibrated => mark!("The plunger was never calibrated"),
        Some(c) if c.looks_wrong() => {
            mark!("The plunger's calibration looks wrong: calibrate it again")
        }
        Some(_) => mark!("The plunger is calibrated"),
        None => mark!("Unknown"),
    }
}

fn plunger(app: &App) -> Piece<'_> {
    let s = &app.snapshot;
    let sensor = s.info.as_ref().map_or(0, |i| i.sensor);
    let mut content = column![title(tr("Plunger"))].spacing(20);
    if sensor == 0 {
        return content
            .push(card(text(tr(
                "No plunger sensor is set up. Choose one in Settings.",
            ))))
            .into();
    }
    content = content.push(card(calibration(s)));

    let p = &s.plunger;
    let at = p
        .fraction()
        .map_or(tr("The sensor can't tell").into(), |f| {
            format!("{:.1}%", f * 100.0)
        });
    let mut live = column![
        heading(tr(sensor_name(sensor))),
        draw::plunger(p, s.calibration),
        note(tr(
            "Green is the rest position and orange is pulled back, from the calibration."
        )),
        draw::trail(&s.trail),
    ];
    if !p.image.is_empty() {
        live = live.push(draw::image(p));
    }
    let native = match (p.position, p.filter) {
        (Some(at), Some(f)) => tr!(
            "{at} of {scale}, {raw} before the filter",
            at = at,
            scale = p.scale,
            raw = f.raw
        ),
        (Some(at), None) => tr!("{at} of {scale}", at = at, scale = p.scale),
        _ => tr("None").into(),
    };
    live = live
        .push(fact(tr("Position"), at))
        .push(fact(tr("Reading"), native));
    if let Some(speed) = p.speed {
        live = live.push(fact(
            tr("Speed"),
            tr!(
                "{speed}, peak forward {peak}",
                speed = speed,
                peak = s.peak_speed
            ),
        ));
    }
    let ms = |us: u32| f64::from(us) / 1000.0;
    live = live.push(fact(
        tr("Reading takes"),
        format!("{:.2} ms", ms(p.scan_time_us)),
    ));
    if p.processing_us > 0 || p.exposure_us > 0 {
        let more = tr!(
            "{time} ms, exposure {exposure} ms",
            time = format!("{:.2}", ms(p.processing_us)),
            exposure = format!("{:.2}", ms(p.exposure_us.into())),
        );
        live = live.push(fact(tr("Processing takes"), more));
    }
    if sensor_takes_images(sensor) {
        let way = match p.reversed {
            Some(false) => tr("Standard"),
            Some(true) => tr("Reversed"),
            None => tr("Unclear"),
        };
        live = live.push(fact(tr("Orientation"), way));
    }
    live = live.push(detail(p.detail));
    content = content.push(card(live.spacing(8)));
    if let (Some(now), Some(saved)) = (s.sensor, s.saved_sensor) {
        content = content.push(card(sensor_settings(sensor, now, saved, p.scale)));
    }
    if sensor_takes_images(sensor) {
        content = content.push(card(image_view(app)));
    }
    content = content.push(card(recording(
        s,
        tr("Writes the position and the image to a CSV file, one line for each reading."),
    )));
    if let Some(setup) = super::widgets::section(app, pinscape_kl25z_core::fields::PLUNGER) {
        content = content.push(setup);
    }
    content.into()
}

fn sensor_takes_images(sensor: u8) -> bool {
    matches!(sensor, 1 | 3 | 8 | 11)
}

fn detail<'a>(detail: Option<Detail>) -> Option<Piece<'a>> {
    let on = |b: bool| if b { "1" } else { "0" };
    Some(match detail? {
        Detail::BarCode(code) => {
            let bits = code
                .values()
                .into_iter()
                .map(|b| b.map_or("?", on))
                .collect::<String>();
            fact(
                tr("Bar code"),
                tr!("{bits}, from pixel {n}", bits = bits, n = code.start),
            )
        }
        Detail::Quadrature { a, b } => fact(tr("Channels"), format!("A {}, B {}", on(a), on(b))),
        Detail::Proximity { filtered, raw } => fact(
            tr("Proximity"),
            tr!(
                "{value}, {raw} before the filter",
                value = filtered,
                raw = raw
            ),
        ),
    })
}

fn calibration(s: &Snapshot) -> Piece<'_> {
    let mut content = column![heading(tr("Calibration"))].spacing(GAP);
    if let Some(c) = s.calibration {
        let line = tr!(
            "At rest {rest}, pulled back {pulled}, travel {travel}% of the sensor",
            rest = c.park,
            pulled = c.max,
            travel = format!("{:.0}", c.travel() * 100.0),
        );
        content = content
            .push(text(line))
            .push(match c.calibrated && !c.looks_wrong() {
                true => good(tr(calibration_state(s))),
                false => warning(tr(calibration_state(s))),
            });
    }
    match s.run {
        Some(CalibrationRun::Running { .. }) => content
            .push(text(tr("Calibrating. Pull the plunger all the way back, hold it for a second, and let it go. Do that a few times.")))
            .push(note(tr("It ends by itself after 15 seconds.")))
            .into(),
        run => {
            if run == Some(CalibrationRun::Failed) {
                content = content.push(warning(tr("The controller did not calibrate. Nothing was changed.")));
            }
            let undo = s.previous.filter(|p| Some(*p) != s.calibration);
            let undo = undo.map(|_| action(tr("Put the previous one back"), Some(Message::Ask(Request::RestoreCalibration))));
            content
                .push(note(tr("Leave the plunger at rest, press Calibrate, then pull and release it a few times. The result is saved on the controller.")))
                .push(row![action(tr("Calibrate"), Some(Message::Ask(Request::Calibrate))), undo].spacing(GAP))
                .into()
        }
    }
}

fn sensor_settings<'a>(kind: u8, now: Sensor, saved: Sensor, scale: u16) -> Piece<'a> {
    let set = move |filters: Filters| Message::Sensor(Sensor { filters, ..now });
    let f = now.filters;
    // A window over a twentieth of the range would hide real movement.
    let most = (scale / 20).max(f.jitter).max(10);
    let mut content = column![
        heading(tr("Adjust while watching")),
        row![
            text(tr("Jitter filter")).width(170),
            slider(0..=most, f.jitter, move |jitter| set(Filters {
                jitter,
                ..f
            }))
            .width(300),
            text(f.jitter.to_string()).width(60),
            note(tr(
                "Hides movements smaller than this. Keep it as low as the reading allows."
            )),
        ]
        .spacing(GAP)
        .align_y(Alignment::Center),
    ]
    .spacing(GAP);
    if f.can_reverse {
        let turned = checkbox(f.reversed).label(tr("The sensor is mounted the other way around"));
        content = content.push(turned.on_toggle(move |reversed| set(Filters { reversed, ..f })));
    }
    if matches!(kind, 1 | 3 | 8) {
        let speeds = SCAN_MODES.iter().filter_map(|(mode, name)| {
            let mode = u8::try_from(*mode).ok()?;
            let style = if mode == now.scan_mode {
                button::primary
            } else {
                button::secondary
            };
            let chosen = Message::Sensor(Sensor {
                scan_mode: mode,
                ..now
            });
            Some(
                button(text(*name).size(14))
                    .style(style)
                    .on_press(chosen)
                    .into(),
            )
        });
        content = content.push(
            row![text(tr("Scan speed")).width(170), row(speeds).spacing(4)]
                .align_y(Alignment::Center),
        );
    }
    if kind == 8 {
        let start = move |bar_code_start| {
            Message::Sensor(Sensor {
                bar_code_start,
                ..now
            })
        };
        content = content.push(
            row![
                text(tr("Bar code starts at")).width(170),
                slider(0..=127u16, now.bar_code_start, start).width(300),
                text(now.bar_code_start.to_string()),
            ]
            .spacing(GAP),
        );
    }
    let changed = now != saved;
    let save = changed.then_some(Message::Ask(Request::SaveSensor));
    let undo = changed.then_some(Message::Ask(Request::UndoSensor));
    content
        .push(
            row![
                action(tr("Save on controller"), save),
                action(tr("Undo"), undo)
            ]
            .spacing(GAP),
        )
        .into()
}

fn image_view(app: &App) -> Piece<'_> {
    let (exposure, whole) = app.view;
    let content = column![
        heading(tr("Image")),
        checkbox(whole)
            .label(tr("Every pixel (slower)"))
            .on_toggle(move |whole| Message::Ask(Request::View { exposure, whole })),
        row![
            text(tr("Extra exposure")).width(170),
            slider(0..=255u8, exposure, move |exposure| Message::Ask(
                Request::View { exposure, whole }
            ))
            .width(300),
            text(format!("{:.1} ms", f32::from(exposure) / 10.0)),
        ]
        .spacing(GAP),
        note(tr(
            "For trying out the light. The extra exposure is not saved."
        )),
    ];
    content.spacing(GAP).into()
}

fn recording<'a>(s: &Snapshot, what: &'static str) -> Piece<'a> {
    let label = if s.recording {
        tr("Stop")
    } else {
        tr("Record")
    };
    let save = (!s.recording && s.recorded > 0).then_some(Message::Browse(FileUse::Recording));
    column![
        heading(tr("Recording")),
        note(what),
        row![
            action(label, Some(Message::Ask(Request::Record(!s.recording)))),
            action(tr("Save as..."), save),
            text(tr!("{n} lines", n = s.recorded)),
        ]
        .spacing(GAP)
        .align_y(Alignment::Center),
    ]
    .spacing(GAP)
    .into()
}

fn nudge(app: &App) -> Piece<'_> {
    let s = &app.snapshot;
    let j = s.joystick;
    let mut numbers = column![
        heading(tr("Nudge")),
        fact(tr("X"), j.x.to_string()),
        fact(tr("Y"), j.y.to_string()),
        fact(tr("Plunger"), j.z.to_string()),
    ];
    if let Some([x, y, z]) = j.velocity {
        numbers = numbers.push(fact(
            tr("Velocity"),
            tr!("{x}, {y}, plunger {z}", x = x, y = y, z = z),
        ));
    }
    numbers = numbers
        .push(action(
            tr("Center now"),
            Some(Message::Ask(Request::Center)),
        ))
        .push(note(tr(
            "Center it while the cabinet stands still. The dot belongs in the middle.",
        )));
    let lights = (0..32u32).map(|i| {
        let on = j.buttons & 1 << i != 0;
        let style = if on {
            container::success
        } else {
            container::bordered_box
        };
        container(text((i + 1).to_string()).size(14))
            .center_x(34)
            .padding(5)
            .style(style)
            .into()
    });
    column![
        title(tr("Nudge and joystick")),
        card(row![draw::nudge(j), numbers.spacing(8)].spacing(24)),
        card(column![heading(tr("Plunger axis")), draw::axis(j.z)].spacing(GAP)),
        card(
            column![
                heading(tr("Joystick buttons")),
                row(lights).spacing(4).wrap()
            ]
            .spacing(GAP)
        ),
        card(recording(
            s,
            tr("Writes the axes and the buttons to a CSV file, one line for each reading.")
        )),
        super::widgets::section(app, "Joystick"),
        super::widgets::section(app, "Accelerometer"),
    ]
    .spacing(20)
    .into()
}

fn firmware(app: &App) -> Piece<'_> {
    let s = &app.snapshot;
    let mut files = column![
        heading(tr("1. Choose the firmware")),
        row![
            action(
                tr("Download the latest"),
                s.progress
                    .is_none()
                    .then_some(Message::Ask(Request::Download))
            ),
            action(
                tr("Open a file..."),
                Some(Message::Browse(FileUse::Firmware))
            ),
        ]
        .spacing(GAP),
    ];
    for path in &app.images {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let chosen = (Some(path) == app.firmware.as_ref()).then_some(());
        files = files.push(radio(name, (), chosen, |()| {
            Message::File(FileUse::Firmware, Some(path.clone()))
        }));
    }
    files = files.push(match &app.firmware {
        Some(path) => text(tr!("Chosen: {path}", path = path.display())),
        None => text(tr("None chosen")),
    });

    let mut ports = column![
        heading(tr("2. Connect the programming port")),
        text(tr(
            "It is the USB socket marked SDA on the KL25Z. It shows up as a small drive."
        )),
        note(tr(
            "With more than one KL25Z, connect only the one to install on."
        )),
    ];
    if let Some(disk) = &s.unmounted {
        ports = ports.push(action(
            tr("Open the drive"),
            Some(Message::Ask(Request::Mount(disk.clone()))),
        ));
    } else if s.drives.is_empty() {
        ports = ports.push(warning(tr("No programming port found.")));
    }
    for drive in &s.drives {
        ports = ports.push(fact(
            tr("Port"),
            tr!(
                "{path}, boot loader {version}",
                path = drive.path.display(),
                version = drive.boot_loader
            ),
        ));
        if drive.needs_update() {
            ports = ports.push(warning(
                tr("This boot loader is the one from the factory, which can't install reliably. Update it first: \
                 the Pinscape build guide says how. That takes a Windows 7 PC."),
            ));
        } else {
            let install = app.firmware.clone().map(|file| {
                Message::Confirm(Confirm::Install {
                    drive: drive.clone(),
                    file,
                })
            });
            ports = ports
                .push(settings_after(app, drive))
                .push(action(tr("Install here"), install));
        }
    }
    column![
        title(tr("Firmware")),
        fact(
            tr("On the controller"),
            s.info
                .as_ref()
                .and_then(|i| i.build)
                .map_or(tr("Unknown").into(), |b| b.to_string())
        ),
        card(files.spacing(GAP)),
        card(ports.spacing(GAP)),
    ]
    .spacing(20)
    .into()
}

/// What becomes of the settings when firmware is installed here.
fn settings_after<'a>(app: &App, drive: &Drive) -> Piece<'a> {
    match app.snapshot.kept.iter().find(|(id, _)| *id == drive.id) {
        Some((_, saved)) => good(tr!(
            "Its settings are kept: they were read on {time}, and go back after the installation.",
            time = saved
        )),
        None => warning(tr(
            "This controller is not recognized. If it wasn't connected here before, it starts with factory \
             settings. To keep its settings, connect its other USB port first.",
        )),
    }
}

fn diagnostics(app: &App) -> Piece<'_> {
    let list = &app.snapshot.diagnostics;
    let mut content = column![
        heading(tr("Time the firmware takes")),
        note(tr(
            "Averages in microseconds. The usual firmware is built without most of these, and shows 0."
        )),
    ];
    for (name, value) in list {
        content = content.push(fact(show(name), value.to_string()));
    }
    column![title(tr("Diagnostics")), card(content.spacing(6))]
        .spacing(20)
        .into()
}

fn help<'a>() -> Piece<'a> {
    let topics = [
        (
            tr("Writing settings"),
            tr(
                "Changes on the pages stay in this window until you choose Write to controller. A backup of the \
             old settings is made first, and is listed under Backup and restore. The plunger's jitter filter \
             works at once, and is saved with its own button.",
            ),
        ),
        (
            tr("Calibrating the plunger"),
            tr(
                "The controller needs to know where the plunger rests and how far it comes back. Leave it at \
             rest, press Calibrate, then pull it all the way back and let it go a few times within 15 \
             seconds. In Visual Pinball the plunger on the screen should then follow yours. If it runs the \
             wrong way, tick that the sensor is mounted the other way around, and calibrate again.",
            ),
        ),
        (
            tr("Outputs"),
            tr(
                "DOF knows outputs by their number, so moving one changes what DOF does with it. Solenoids and \
             other coils burn out when they stay on. Give them Flipper logic, which lowers the power after \
             a moment, or Chime logic, which switches off. Tick Noisy for what should be quiet in night \
             mode. Outputs being tested go off when you leave the page or close the window.",
            ),
        ),
        (
            tr("LedWiz and unit numbers"),
            tr(
                "The controller acts as an LedWiz for DOF and older software. With a real LedWiz in the \
             cabinet, use a product ID from 00F7 on, for unit 8 and higher, so that they don't clash. Each \
             controller needs a number of its own.",
            ),
        ),
        (
            tr("Shift button and night mode"),
            tr(
                "The Shift button gives the other buttons a second key and a second remote control code while \
             it is held. Night mode can have a button or a switch, and a lamp that shows it.",
            ),
        ),
        (
            tr("TV ON and remote control"),
            tr(
                "Some TVs stay off when the cabinet gets its power. The controller can press their button \
             through a relay, or send remote control codes, a while after the power came on. Learn the \
             code from the TV's own remote and tick Send at power on.",
            ),
        ),
        (
            tr("Without a mouse"),
            tr(
                "The same program has commands: run it with --help. Calibrating over SSH is \
             pinscape-kl25z-config calibrate.",
            ),
        ),
        (
            tr("The full guide"),
            tr(
                "mjrnet.org/pinscape has the Pinscape build guide by M J Roberts, who made the controller, its \
             firmware and the Windows tool that this one is based on.",
            ),
        ),
    ];
    let cards = topics.map(|(name, words)| card(column![heading(name), text(words)].spacing(8)));
    column![title(tr("Help")), column(cards).spacing(GAP)]
        .spacing(20)
        .into()
}

/// A box to type in, which the pages with codes use.
pub fn entry<'a>(
    hint: &str,
    value: &str,
    width: f32,
    typed: impl Fn(String) -> Message + 'a,
) -> Piece<'a> {
    text_input(hint, value)
        .size(14)
        .width(width)
        .on_input(typed)
        .into()
}
