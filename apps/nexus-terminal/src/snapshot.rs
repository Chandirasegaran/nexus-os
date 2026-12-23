//! The emulator's cells with every colour decided, ready to draw.

use crate::{
    filter::BLINK_RGB,
    palette::{self, Colors, Rgb},
    render::{Cell, style},
};
use alacritty_terminal::{
    Term,
    event::EventListener,
    grid::Dimensions,
    index::{Column, Line, Point},
    term::{cell::Flags, search::Match},
    vte::ansi::{Color, NamedColor},
};

pub struct Look<'a> {
    pub colors: &'a Colors,
    pub bold_is_bright: bool,
    /// `false` while blinking text is in its hidden half.
    pub blink_shown: bool,
    pub blink_text: bool,
    pub matches: &'a [Match],
    pub current: Option<&'a Match>,
    /// The link under the pointer: line, first and last column.
    pub hover: Option<(Point, Point)>,
}

const MATCH_BG: Rgb = [0x8a, 0x6d, 0x14];
const CURRENT_BG: Rgb = [0xf4, 0xc4, 0x30];
const CURRENT_FG: Rgb = [0x14, 0x26, 0x1f];

fn resolve<T: EventListener>(term: &Term<T>, colors: &Colors, c: Color) -> Rgb {
    let set = |i: usize| term.colors()[i].map(|c| [c.r, c.g, c.b]);
    match c {
        Color::Spec(c) => [c.r, c.g, c.b],
        Color::Indexed(i) => set(i as usize).unwrap_or_else(|| palette::index(colors, i as usize)),
        Color::Named(n) => set(n as usize).unwrap_or_else(|| palette::index(colors, n as usize)),
    }
}

/// One line of the grid (negative lines are scrollback). Returns whether any
/// cell on it blinks.
pub fn line<T: EventListener>(
    term: &Term<T>,
    look: &Look<'_>,
    line: i32,
    out: &mut Vec<Cell>,
) -> bool {
    out.clear();
    let cols = term.columns();
    if line < -(term.history_size() as i32) || line >= term.screen_lines() as i32 {
        out.resize(cols, Cell::blank(look.colors.fg));
        return false;
    }
    let selection = term.selection.as_ref().and_then(|s| s.to_range(term));
    let grid_line = &term.grid()[Line(line)];
    let default_fg = resolve(term, look.colors, Color::Named(NamedColor::Foreground));
    let mut blinks = false;
    for col in 0..cols {
        let c = &grid_line[Column(col)];
        let point = Point::new(Line(line), Column(col));
        let flags = c.flags;
        let mut fg = match c.fg {
            Color::Named(n)
                if look.bold_is_bright && flags.contains(Flags::BOLD) && (n as usize) < 8 =>
            {
                resolve(term, look.colors, Color::Indexed(n as u8 + 8))
            }
            Color::Indexed(n) if look.bold_is_bright && flags.contains(Flags::BOLD) && n < 8 => {
                resolve(term, look.colors, Color::Indexed(n + 8))
            }
            other => resolve(term, look.colors, other),
        };
        let mut bg = match c.bg {
            Color::Named(NamedColor::Background) => None,
            other => Some(resolve(term, look.colors, other)),
        };
        if flags.contains(Flags::DIM) {
            fg = palette::dim(fg);
        }
        if flags.contains(Flags::INVERSE) {
            let back = bg.unwrap_or(look.colors.bg);
            bg = Some(fg);
            fg = back;
        }
        let mut s = 0;
        for (flag, bit) in [
            (Flags::BOLD, style::BOLD),
            (Flags::ITALIC, style::ITALIC),
            (Flags::UNDERLINE, style::UNDERLINE),
            (Flags::DOUBLE_UNDERLINE, style::DOUBLE),
            (Flags::UNDERCURL, style::CURLY),
            (Flags::DOTTED_UNDERLINE, style::DOTTED),
            (Flags::DASHED_UNDERLINE, style::DASHED),
            (Flags::STRIKEOUT, style::STRIKE),
            (Flags::WIDE_CHAR, style::WIDE),
            (Flags::WIDE_CHAR_SPACER, style::SPACER),
        ] {
            if flags.contains(flag) {
                s |= bit;
            }
        }
        let mut ul = fg;
        let mut hidden = flags.contains(Flags::HIDDEN);
        match c.underline_color() {
            Some(Color::Spec(u)) if (u.r, u.g, u.b) == BLINK_RGB => {
                if look.blink_text {
                    blinks = true;
                    hidden |= !look.blink_shown;
                }
            }
            Some(u) => ul = resolve(term, look.colors, u),
            None => {}
        }
        if c.hyperlink().is_some() && s & style::ANY_UNDERLINE == 0 {
            s |= style::DOTTED;
        }
        if look.hover.is_some_and(|(a, b)| point >= a && point <= b) {
            s = (s & !style::ANY_UNDERLINE) | style::UNDERLINE;
            ul = fg;
        }
        if selection.as_ref().is_some_and(|r| r.contains(point)) {
            bg = Some(look.colors.selection);
        }
        if look.current.is_some_and(|m| m.contains(&point)) {
            bg = Some(CURRENT_BG);
            fg = CURRENT_FG;
        } else if look.matches.iter().any(|m| m.contains(&point)) {
            bg = Some(MATCH_BG);
            fg = default_fg.map(|_| 255);
        }
        let spacer = flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER);
        let mut marks = String::new();
        if !hidden && let Some(z) = c.zerowidth() {
            marks.extend(z.iter().take(crate::filter::MAX_MARKS as usize));
        }
        out.push(Cell {
            c: if hidden || spacer || c.c.is_control() {
                ' '
            } else {
                c.c
            },
            marks,
            fg,
            bg,
            ul,
            style: s,
        });
    }
    blinks
}
