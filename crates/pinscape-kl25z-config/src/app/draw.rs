//! Drawings: the plunger, the nudge sensor, images and signals.

use iced::widget::canvas::{self, Canvas, Frame, Geometry, Path, Stroke};
use iced::{Color, Length, Point, Rectangle, Renderer, Size, Theme, mouse};
use pinscape_kl25z_core::monitor::TRAIL;
use pinscape_kl25z_core::protocol::{Calibration, Detail, Joystick, PlungerStatus};

use super::widgets::Piece;

/// A drawing made by a function of the space there is.
struct Drawing<F>(F);

impl<F: Fn(&mut Frame, &Theme), M> canvas::Program<M> for Drawing<F> {
    type State = ();

    fn draw(
        &self,
        (): &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let back = theme.extended_palette().background.weakest.color;
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), back);
        self.0(&mut frame, theme);
        vec![frame.into_geometry()]
    }
}

fn drawing<'a>(height: f32, draw: impl Fn(&mut Frame, &Theme) + 'a) -> Piece<'a> {
    Canvas::new(Drawing(draw))
        .width(Length::Fill)
        .height(height)
        .into()
}

fn line(frame: &mut Frame, from: (f32, f32), to: (f32, f32), color: Color, width: f32) {
    let path = Path::line(Point::new(from.0, from.1), Point::new(to.0, to.1));
    frame.stroke(&path, Stroke::default().with_color(color).with_width(width));
}

/// Where the plunger is in the sensor's range, with its calibration and
/// the jitter filter's window.
pub fn plunger<'a>(status: &'a PlungerStatus, calibration: Option<Calibration>) -> Piece<'a> {
    drawing(56.0, move |frame, theme| {
        let palette = theme.palette();
        let Size { width, height } = frame.size();
        if let Some(c) = calibration {
            let at = |v: u16| f32::from(v) / 65535.0 * width;
            let (rest, max) = (at(c.park), at(c.max));
            let size = Size::new((max - rest).max(0.0), height);
            frame.fill_rectangle(
                Point::new(rest, 0.0),
                size,
                palette.primary.scale_alpha(0.25),
            );
            line(frame, (rest, 0.0), (rest, height), palette.success, 2.0);
            line(frame, (max, 0.0), (max, height), palette.warning, 2.0);
        }
        let scale = f32::from(status.scale.max(1));
        if let Some(filter) = status.filter {
            let (low, high) = (
                f32::from(filter.low) / scale,
                f32::from(filter.high) / scale,
            );
            let size = Size::new((high - low).max(0.0) * width, 6.0);
            frame.fill_rectangle(
                Point::new(low * width, height - 6.0),
                size,
                palette.text.scale_alpha(0.5),
            );
        }
        if let Some(at) = status.fraction() {
            let knob = Rectangle::new(
                Point::new(at * width - 3.0, 8.0),
                Size::new(6.0, height - 16.0),
            );
            frame.fill_rectangle(knob.position(), knob.size(), palette.text);
        }
    })
}

/// The plunger's last seconds.
pub fn trail<'a>(points: &'a [f32]) -> Piece<'a> {
    drawing(140.0, move |frame, theme| {
        let Size { width, height } = frame.size();
        let step = width / (TRAIL as f32 - 1.0);
        let path = Path::new(|p| {
            for (i, value) in points.iter().enumerate() {
                let point = Point::new(i as f32 * step, (1.0 - value) * (height - 4.0) + 2.0);
                if i == 0 {
                    p.move_to(point)
                } else {
                    p.line_to(point)
                }
            }
        });
        let color = theme.palette().primary;
        frame.stroke(&path, Stroke::default().with_color(color).with_width(2.0));
    })
}

/// The pixels an image sensor sees, and what was found in them.
pub fn image<'a>(status: &'a PlungerStatus) -> Piece<'a> {
    drawing(110.0, move |frame, theme| {
        let palette = theme.palette();
        let Size { width, height } = frame.size();
        let pixels = status.image.len().max(1);
        let step = width / pixels as f32;
        for (i, level) in status.image.iter().enumerate() {
            let shade = f32::from(*level) / 255.0;
            let at = Point::new(i as f32 * step, 0.0);
            frame.fill_rectangle(
                at,
                Size::new(step + 0.5, height),
                Color::from_rgb(shade, shade, shade),
            );
        }
        // Bars and position are counted in the full image.
        let unit = width / f32::from(status.scale.max(1));
        if let Some(Detail::BarCode(code)) = status.detail {
            for (i, bit) in code.values().into_iter().enumerate() {
                let bar = f32::from(code.width) * unit;
                let left = f32::from(code.start) * unit + i as f32 * bar;
                let color = match bit {
                    Some(true) => palette.success,
                    Some(false) => palette.primary,
                    None => palette.danger,
                };
                frame.fill_rectangle(
                    Point::new(left + 1.0, height - 14.0),
                    Size::new((bar - 2.0).max(1.0), 14.0),
                    color,
                );
            }
        } else if let Some(at) = status.fraction() {
            line(
                frame,
                (at * width, 0.0),
                (at * width, height),
                palette.danger,
                2.0,
            );
        }
    })
}

/// The nudge as a cross, with its velocity as a second one.
pub fn nudge<'a>(joystick: Joystick) -> Piece<'a> {
    let program = Drawing(move |frame: &mut Frame, theme: &Theme| {
        let palette = theme.palette();
        let Size { width, height } = frame.size();
        // The firmware's axes go to 4096.
        let place = |x: i16, y: i16| {
            let part = |v: i16| (f32::from(v) / 4096.0).clamp(-1.0, 1.0) / 2.0 + 0.5;
            Point::new(part(x) * width, part(y) * height)
        };
        let faint = palette.text.scale_alpha(0.2);
        line(frame, (width / 2.0, 0.0), (width / 2.0, height), faint, 1.0);
        line(
            frame,
            (0.0, height / 2.0),
            (width, height / 2.0),
            faint,
            1.0,
        );
        if let Some([vx, vy, _]) = joystick.velocity {
            frame.fill(&Path::circle(place(vx, vy), 5.0), palette.warning);
        }
        frame.fill(
            &Path::circle(place(joystick.x, joystick.y), 7.0),
            palette.primary,
        );
    });
    Canvas::new(program).width(320).height(320).into()
}

/// The plunger's joystick axis: at rest it is a sixth from the left, as
/// a plunger can also be pushed in.
pub fn axis<'a>(z: i16) -> Piece<'a> {
    drawing(28.0, move |frame, theme| {
        let palette = theme.palette();
        let Size { width, height } = frame.size();
        let rest = width / 6.0;
        let part = f32::from(z) / 4096.0;
        let to = if part < 0.0 {
            rest * (1.0 + part.max(-1.0))
        } else {
            rest + part.min(1.0) * (width - rest)
        };
        let left = rest.min(to);
        frame.fill_rectangle(
            Point::new(left, 4.0),
            Size::new((to - rest).abs(), height - 8.0),
            palette.primary,
        );
        line(frame, (rest, 0.0), (rest, height), palette.text, 1.0);
    })
}

/// What a remote control sent: light on and off over time.
pub fn signal<'a>(times: &'a [(bool, u32)]) -> Piece<'a> {
    drawing(60.0, move |frame, theme| {
        let Size { width, height } = frame.size();
        // A long silence between repeats says nothing.
        let shorten = |t: u32| t.min(12_000) as f32;
        let total: f32 = times.iter().map(|t| shorten(t.1)).sum();
        let mut at = 0.0;
        for (on, time) in times {
            let part = shorten(*time) / total.max(1.0) * width;
            if *on {
                let size = Size::new(part.max(1.0), height - 16.0);
                frame.fill_rectangle(Point::new(at, 8.0), size, theme.palette().primary);
            }
            at += part;
        }
    })
}
