//! The drawn things of the window: the Power ring, the wallpaper's opening,
//! and the short clock that moves them. Nothing moves by itself: each motion
//! asks for frames for its own length and then stops.

use crate::Message;
use iced::widget::{Svg, image, svg};
use iced::{Color, Task};
use nexus_ui::Ui;
use std::time::{Duration, Instant};

/// How long the wallpaper takes to open behind the first page.
pub const OPENING: f32 = 0.9;
/// How long the parts of the disk take to move to their new sizes.
pub const SLIDE: f32 = 0.25;

/// Frames for `length` seconds.
pub fn frames(length: f32) -> Task<Message> {
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let end = Instant::now() + Duration::from_secs_f32(length + 0.02);
        loop {
            std::thread::sleep(Duration::from_millis(16));
            let now = Instant::now();
            if now >= end {
                // The last frame always arrives.
                let _ = tx.send_blocking(now);
                break;
            }
            if tx.try_send(now).is_err() && tx.is_closed() {
                break;
            }
        }
    });
    Task::run(rx, Message::Tick)
}

/// 0 at the start, 1 once `length` seconds have passed, easing out.
pub fn eased(from: Instant, now: Instant, length: f32) -> f32 {
    let t = (now.saturating_duration_since(from).as_secs_f32() / length).clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

fn hex(c: Color) -> String {
    let [r, g, b, _] = c.into_rgba8();
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn drawing<'a>(source: String, size: f32) -> Svg<'a> {
    svg(svg::Handle::from_memory(source.into_bytes()))
        .width(size)
        .height(size)
}

const RADIUS: f32 = 11.09;

/// The Power ring as a progress: `percent` of it is filled, with the dot at
/// its end; `done` draws a tick in the middle.
pub fn ring<'a>(ui: Ui, percent: u8, done: bool, size: f32) -> Svg<'a> {
    let around = 2.0 * std::f32::consts::PI * RADIUS;
    let filled = around * f32::from(percent.min(100)) / 100.0;
    let angle = (f32::from(percent.min(100)) * 3.6 - 90.0).to_radians();
    let (x, y) = (16.0 + RADIUS * angle.cos(), 16.0 + RADIUS * angle.sin());
    let (track, ink, accent) = (hex(ui.line()), hex(ui.ink()), hex(ui.accent()));
    let arc = if done { &accent } else { &ink };
    let top = if done {
        format!(
            "<path d='M10.5 16.5l4 4 7.5-8.5' fill='none' stroke='{ink}' stroke-width='3' \
             stroke-linecap='round' stroke-linejoin='round'/>"
        )
    } else {
        format!("<circle cx='{x:.3}' cy='{y:.3}' r='3.8' fill='{accent}'/>")
    };
    let fill = if percent == 0 {
        String::new()
    } else {
        format!(
            "<circle cx='16' cy='16' r='{RADIUS}' fill='none' stroke='{arc}' stroke-width='4.16' \
             stroke-linecap='round' stroke-dasharray='{filled:.3} {around:.3}' \
             transform='rotate(-90 16 16)'/>"
        )
    };
    drawing(
        format!(
            "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32'><circle cx='16' cy='16' \
             r='{RADIUS}' fill='none' stroke='{track}' stroke-width='3'/>{fill}{top}</svg>"
        ),
        size,
    )
}

/// The ring as the sign of NexusOS, on the wallpaper.
pub fn logo<'a>(size: f32) -> Svg<'a> {
    drawing(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32'><path d='M27.09 16A11.09 \
         11.09 0 1 1 16 4.91' fill='none' stroke='#dce9e2' stroke-width='4.16' \
         stroke-linecap='round'/><circle cx='24.32' cy='7.68' r='3.8' fill='#f4c430'/></svg>"
            .to_string(),
        size,
    )
}

/// Covers everything outside a circle that grows from the middle.
pub fn opening<'a>(ui: Ui, width: f32, height: f32, progress: f32) -> Svg<'a> {
    let (cx, cy) = (width / 2.0, height * 0.45);
    let far = cx.max(width - cx).hypot(cy.max(height - cy));
    let r = far * (0.06 + 0.96 * progress);
    let surface = hex(ui.color(ui.tokens.surface));
    let source = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 {width} {height}'><path \
         fill-rule='evenodd' fill='{surface}' d='M0 0h{width}v{height}H0z M{left} {cy}a{r} {r} 0 \
         1 0 {d} 0a{r} {r} 0 1 0 -{d} 0z'/></svg>",
        left = cx - r,
        d = 2.0 * r,
    );
    svg(svg::Handle::from_memory(source.into_bytes()))
        .width(width)
        .height(height)
}

/// The wallpaper of the live desktop, drawn once.
pub fn wallpaper() -> Option<image::Handle> {
    let choice = nexus_config::load().settings.wallpaper;
    // The shape of the window below its title line (1100 x 622).
    let (pixels, _) = nexus_ui::wall::render(&choice.picture, 1440, 814, choice.fit);
    let pixels = pixels?;
    // Opaque, so premultiplied and straight alpha are the same.
    Some(image::Handle::from_rgba(
        pixels.width(),
        pixels.height(),
        pixels.data().to_vec(),
    ))
}
