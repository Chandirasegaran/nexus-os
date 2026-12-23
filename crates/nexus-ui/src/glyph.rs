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

fn source(path: &str) -> Vec<u8> {
    format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='#000' \
         stroke-width='1.7' stroke-linecap='round' stroke-linejoin='round'><path d='{path}'/></svg>"
    )
    .into_bytes()
}

/// A symbol in one colour. The colour's alpha fades it.
pub fn line<'a>(path: &'static str, size: f32, color: Color) -> Svg<'a> {
    let solid = Color { a: 1.0, ..color };
    svg(svg::Handle::from_memory(source(path)))
        .width(size)
        .height(size)
        .opacity(color.a)
        .style(move |_, _| svg::Style { color: Some(solid) })
}
