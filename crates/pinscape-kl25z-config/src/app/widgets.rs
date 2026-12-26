//! The pieces the pages are made of.

use iced::widget::{button, checkbox, column, container, pick_list, row, space, text, text_input};
use iced::{Alignment, Element, Length, Theme};
use pinscape_kl25z_core::fields::{FIELDS, Field, Kind, shown};
use pinscape_kl25z_core::pins;
use pinscape_kl25z_core::settings::Id;

use super::draft::Draft;
use super::picker::{Target, value_key};
use super::{App, Message};
use crate::lang::{show, tr};
use crate::tr;

pub type Piece<'a> = Element<'a, Message>;

pub const GAP: f32 = 12.0;

pub fn title<'a>(name: impl text::IntoFragment<'a>) -> Piece<'a> {
    text(name).size(26).into()
}

pub fn heading<'a>(name: impl text::IntoFragment<'a>) -> Piece<'a> {
    text(name).size(18).into()
}

/// Explanations, less loud than what they explain.
pub fn note<'a>(words: impl text::IntoFragment<'a>) -> Piece<'a> {
    let quiet = |theme: &Theme| text::Style {
        color: Some(theme.palette().text.scale_alpha(0.65)),
    };
    text(words).size(14).style(quiet).into()
}

pub fn warning<'a>(words: impl text::IntoFragment<'a>) -> Piece<'a> {
    text(words).style(text::danger).into()
}

pub fn good<'a>(words: impl text::IntoFragment<'a>) -> Piece<'a> {
    text(words).style(text::success).into()
}

pub fn card<'a>(content: impl Into<Piece<'a>>) -> Piece<'a> {
    container(content)
        .padding(16)
        .width(Length::Fill)
        .style(container::rounded_box)
        .into()
}

pub fn small<'a>(label: impl text::IntoFragment<'a>, message: Option<Message>) -> Piece<'a> {
    button(text(label).size(14))
        .padding([4, 10])
        .style(button::secondary)
        .on_press_maybe(message)
        .into()
}

pub fn action<'a>(label: impl text::IntoFragment<'a>, message: Option<Message>) -> Piece<'a> {
    button(text(label))
        .padding([8, 16])
        .on_press_maybe(message)
        .into()
}

pub fn danger<'a>(label: impl text::IntoFragment<'a>, message: Option<Message>) -> Piece<'a> {
    button(text(label))
        .padding([8, 16])
        .style(button::danger)
        .on_press_maybe(message)
        .into()
}

/// As a drop-down list looks, which these stand among.
fn boxed(theme: &Theme, status: button::Status) -> button::Style {
    let palette = theme.extended_palette();
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let edge = if hovered {
        palette.primary.strong.color
    } else {
        palette.background.strong.color
    };
    button::Style {
        background: Some(palette.background.weak.color.into()),
        text_color: palette.background.weak.text,
        border: iced::border::rounded(2).width(1).color(edge),
        ..button::Style::default()
    }
}

/// A value to click on and choose another.
pub fn choice<'a>(label: String, width: f32, message: Message) -> Piece<'a> {
    let label = text(label).size(14).wrapping(text::Wrapping::None);
    button(container(label).clip(true))
        .padding([5, 10])
        .width(width)
        .style(boxed)
        .on_press(message)
        .into()
}

pub fn fact<'a>(
    name: impl text::IntoFragment<'a>,
    value: impl text::IntoFragment<'a>,
) -> Piece<'a> {
    row![text(name).width(170), text(value)].spacing(GAP).into()
}

pub fn pin_label(app: &App, pin: u8) -> String {
    let board = app
        .draft
        .as_ref()
        .map_or(0, |d| d.settings.byte(Id::one(14), 0));
    match pins::board_pin(board, pin) {
        Some(name) => format!("{} ({name})", show(&pins::name(pin))),
        None => show(&pins::name(pin)),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Option_(u32, &'static str);

impl std::fmt::Display for Option_ {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.1)
    }
}

/// One setting: its name, a way to change it, and what it is for.
pub fn field<'a>(app: &'a App, draft: &'a Draft, index: usize, field: &'static Field) -> Piece<'a> {
    let value = field.read(&draft.settings);
    let control: Piece = match field.kind {
        Kind::Switch { .. } => checkbox(value != 0)
            .on_toggle(move |on| Message::Set(index, on.into()))
            .into(),
        Kind::Number { unit, .. } => {
            let input = text_input("", &draft.text(index, field)).width(100);
            row![
                input.on_input(move |t| Message::Type(index, t)),
                text(tr(unit))
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into()
        }
        Kind::Hex => {
            let input = text_input("", &draft.text(index, field)).width(100);
            input.on_input(move |t| Message::Type(index, t)).into()
        }
        Kind::Choice(options) => {
            let options: Vec<Option_> = options.iter().map(|o| Option_(o.0, tr(o.1))).collect();
            let chosen = options.iter().find(|o| o.0 == value).copied();
            pick_list(options, chosen, move |o| Message::Set(index, o.0))
                .placeholder(tr!("Unknown ({value})", value = value))
                .width(280)
                .into()
        }
        Kind::Pin(_) => {
            let pin = u8::try_from(value).unwrap_or(pins::NC);
            choice(
                pin_label(app, pin),
                280.0,
                Message::Pick(Target::Field(index)),
            )
        }
        Kind::Key => choice(
            show(&value_key(value).into()),
            280.0,
            Message::Pick(Target::Field(index)),
        ),
    };
    let help: Piece = match draft.error(index) {
        Some(error) => warning(tr!("Must be {what}", what: error)),
        None => note(tr(field.help)),
    };
    row![
        text(tr(field.name)).width(210),
        container(control).width(290),
        container(help).width(Length::Fill)
    ]
    .spacing(GAP)
    .align_y(Alignment::Center)
    .into()
}

/// A card with the settings of one section, if there are any to show.
pub fn section<'a>(app: &'a App, name: &'static str) -> Option<Piece<'a>> {
    let draft = app.draft.as_ref()?;
    let fields: Vec<Piece> = shown(&draft.settings)
        .filter(|(_, f)| f.section == name)
        .map(|(i, f)| field(app, draft, i, f))
        .collect();
    if fields.is_empty() {
        return None;
    }
    Some(card(
        column![heading(tr(name)), column(fields).spacing(8)].spacing(GAP),
    ))
}

/// The names of all sections, in order.
pub fn sections() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = FIELDS.iter().map(|f| f.section).collect();
    names.dedup();
    names
}

pub fn spread<'a>() -> Piece<'a> {
    space::horizontal().into()
}
