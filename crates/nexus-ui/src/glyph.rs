//! The prototype's line symbols: 24 by 24, 1.7 wide, round ends.

use iced::{
    Color,
    widget::{Svg, svg},
};

pub const SEARCH: &str =
    "M15.500 15.500L20 20M17 10.500a6.500 6.500 0 1 1-13 0 6.500 6.500 0 0 1 13 0z";
pub const CLOSE: &str = "M7 7l10 10M17 7L7 17";
pub const MINIMIZE: &str = "M6 17h12";
pub const MAXIMIZE: &str = "M6 6h12v12H6z";
pub const CHEVRON_DOWN: &str = "M6 9l6 6 6-6";
pub const CHEVRON_LEFT: &str = "M15 6l-6 6 6 6";
pub const CHEVRON_RIGHT: &str = "M9 6l6 6-6 6";
pub const PLUS: &str = "M12 5v14M5 12h14";
pub const OVERVIEW: &str = "M4 5h7v6H4zM14 5h6v6h-6zM4 14h5v5H4zM12 14h8v5h-8z";
pub const SLIDERS: &str = "M4 8h9M19 8h1M4 16h2M12 16h8M16 5.500a2.500 2.500 0 1 0 .01 0zM9 13.500a2.500 2.500 0 1 0 .01 0z";
pub const BELL: &str = "M7 16v-5a5 5 0 0 1 10 0v5l2 2H5zM10.500 20.500h3";
pub const LOCK: &str = "M6 11h12v9H6zM8.500 11V8a3.500 3.500 0 0 1 7 0v3";
pub const SLEEP: &str = "M19 14.500A8 8 0 1 1 9.500 5a6.500 6.500 0 0 0 9.500 9.500z";
pub const POWER: &str = "M12 3v8M7 6.500a7.500 7.500 0 1 0 10 0";
pub const RESTART: &str = "M19 12a7 7 0 1 1-2.500-5.400M17 3v4h-4";
pub const SIGN_OUT: &str = "M10 5H5v14h5M15 8l4 4-4 4M19 12H9";
/// One large window beside two small ones.
pub const JOIN: &str = "M4 4h7v16H4zM15 4h5v6h-5zM15 14h5v6h-5z";
pub const PIN: &str = "M9 4h6l-1 6 3 3H7l3-3zM12 13v7";
pub const TRASH: &str = "M5 7h14M10 7V4h4v3M7 7l1 13h8l1-13";
pub const TEXT: &str = "M6 3h8l4 4v14H6zM9 12h6M9 16h6";
pub const IMAGE: &str = "M4 5h16v14H4zM4 16l5-5 4 4 3-3 4 4";
pub const AUDIO: &str = "M9 18V6l10-2v12M9 18a2.500 2.500 0 1 1-5 0 2.500 2.500 0 0 1 5 0zM19 16a2.500 2.500 0 1 1-5 0 2.500 2.500 0 0 1 5 0z";
pub const ACTION: &str = "M13 3L5 14h6l-1 7 8-11h-6z";
pub const SUM: &str = "M6 9h12M6 15h12";
pub const GLOBE: &str = "M12 3a9 9 0 1 0 .01 0zM3 12h18M12 3c3 3 3 15 0 18M12 3c-3 3-3 15 0 18";
pub const FOLDER: &str = "M4 6h6l2 2h8v11H4z";
pub const CHECK: &str = "M5 12l5 5 9-10";

pub const WIFI: &str = "M3 9a13 13 0 0 1 18 0M6.500 13a8 8 0 0 1 11 0M10 17a3 3 0 0 1 4 0";
pub const BLUETOOTH: &str = "M7 8l10 8-5 4V4l5 4L7 16";
pub const HOTSPOT: &str = "M5.500 18a9 9 0 1 1 13 0M8.500 15a5 5 0 1 1 7 0M12 11.500v.01";
pub const SPEAKER: &str = "M4 10v4h4l5 4V6l-5 4z";
pub const HEADPHONES: &str = "M4 15v-3a8 8 0 0 1 16 0v3M4 14h3v6H4zM17 14h3v6h-3z";
pub const EARBUDS: &str = "M7 4a3 3 0 1 1 0 6v9M17 4a3 3 0 1 0 0 6v9";
pub const KEYBOARD: &str =
    "M3 7h18v10H3zM6 10.500h.01M10 10.500h.01M14 10.500h.01M18 10.500h.01M8 14h8";
pub const MOUSE: &str = "M12 3a6 6 0 0 1 6 6v6a6 6 0 0 1-12 0V9a6 6 0 0 1 6-6zM12 7v4";
pub const PHONE: &str = "M7 3h10v18H7zM11 18h2";
pub const COMPUTER: &str = "M4 5h16v11H4zM2 19h20";
pub const GAMEPAD: &str =
    "M7 8h10a5 5 0 0 1 4 8c-2 3-4-1-6-1H9c-2 0-4 4-6 1a5 5 0 0 1 4-8zM8 10v4M6 12h4M16 12h.01";
pub const MONITOR: &str = "M3 4h18v12H3zM8 20h8M12 16v4";
pub const SHUFFLE: &str = "M3 7h3l12 10h3M3 17h3l3.500-3M14 10l4-3h3M19 5l2 2-2 2M19 15l2 2-2 2";
pub const REPEAT: &str = "M5 12V9h13l-3-3M19 12v3H6l3 3";
pub const PLAY: &str = "M8 5l11 7-11 7z";
pub const PAUSE: &str = "M9 5v14M15 5v14";
pub const PREVIOUS: &str = "M17 6l-8 6 8 6zM7 6v12";
pub const NEXT: &str = "M7 6l8 6-8 6zM17 6v12";
pub const PLANE: &str =
    "M12 3l1.500 2v5l7 4v2l-7-2v4l2.500 2v1l-4-1-4 1v-1L10.500 18v-4l-7 2v-2l7-4V5z";
pub const SUN: &str = "M12 8a4 4 0 1 0 .01 0zM12 2v2M12 20v2M2 12h2M20 12h2M5 5l1.500 1.500M17.500 17.500L19 19M19 5l-1.500 1.500M6.500 17.500L5 19";
pub const MIC: &str = "M9 6a3 3 0 0 1 6 0v5a3 3 0 0 1-6 0zM6 11a6 6 0 0 0 12 0M12 17v4";
pub const SHIELD: &str = "M12 3l8 3v6c0 5-4 8-8 9-4-1-8-4-8-9V6z";
pub const EYE: &str = "M2 12c3-5 6-7 10-7s7 2 10 7c-3 5-6 7-10 7s-7-2-10-7zM12 9a3 3 0 1 0 .01 0z";

fn source(path: &str) -> Vec<u8> {
    format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='#000' \
         stroke-width='1.7' stroke-linecap='round' stroke-linejoin='round'><path d='{path}'/></svg>"
    )
    .into_bytes()
}

/// Do not disturb: the bell struck through, with a gap around the stroke so
/// that it reads at the size of a status icon.
pub fn bell_off<'a>(size: f32, color: Color) -> Svg<'a> {
    let image = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='#000' \
         stroke-width='1.7' stroke-linecap='round' stroke-linejoin='round'>\
         <mask id='m' maskUnits='userSpaceOnUse' x='0' y='0' width='24' height='24'>\
         <rect width='24' height='24' fill='#fff' stroke='none'/>\
         <path d='M3 3l18 18' stroke='#000' stroke-width='5.5'/></mask>\
         <g mask='url(#m)'><path d='{BELL}'/></g><path d='M3.500 3.500l17 17'/></svg>"
    );
    let solid = Color { a: 1.0, ..color };
    svg(svg::Handle::from_memory(image.into_bytes()))
        .width(size)
        .height(size)
        .opacity(color.a)
        .style(move |_, _| svg::Style { color: Some(solid) })
}

/// A symbol in one colour. The colour's alpha fades it.
pub fn line<'a>(path: &'static str, size: f32, color: Color) -> Svg<'a> {
    path_of(path, size, color)
}

/// As [`line`], for a path worked out while running.
pub fn path_of<'a>(path: &str, size: f32, color: Color) -> Svg<'a> {
    let solid = Color { a: 1.0, ..color };
    svg(svg::Handle::from_memory(source(path)))
        .width(size)
        .height(size)
        .opacity(color.a)
        .style(move |_, _| svg::Style { color: Some(solid) })
}

/// A symbol of filled and drawn parts (SVG elements, black), 2 wide. `struck`
/// draws the line of "off" through it, with a gap around.
pub fn parts<'a>(parts: &str, struck: bool, size: f32, color: Color) -> Svg<'a> {
    let (mask, line) = if struck {
        (
            "<mask id='m' maskUnits='userSpaceOnUse' x='0' y='0' width='24' height='24'>\
             <rect width='24' height='24' fill='#fff' stroke='none'/>\
             <path d='M3 3l18 18' stroke='#000' stroke-width='6'/></mask>",
            "<path d='M4 4l16 16'/>",
        )
    } else {
        ("", "")
    };
    let through = if struck { " mask='url(#m)'" } else { "" };
    let image = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='#000' \
         stroke-width='2' stroke-linecap='round' stroke-linejoin='round'>{mask}<g{through}>{parts}</g>{line}</svg>"
    );
    let solid = Color { a: 1.0, ..color };
    svg(svg::Handle::from_memory(image.into_bytes()))
        .width(size)
        .height(size)
        .opacity(color.a)
        .style(move |_, _| svg::Style { color: Some(solid) })
}
