//! Drawing primitives for the virtualized file view: quads, fitted text,
//! aligned table columns, icons and thumbnails.

use iced::advanced::svg::{self, Svg};
use iced::advanced::text::{self, Paragraph as _};
use iced::advanced::{image, renderer};
use iced::{Background, Border, Color, Pixels, Point, Rectangle, Size, alignment};
use shell_core::icons::IconId;
use std::cell::RefCell;
use std::collections::HashMap;

pub type Renderer = iced::Renderer;
type Paragraph = <Renderer as text::Renderer>::Paragraph;

pub fn quad(r: &mut Renderer, at: Rectangle, radius: f32, fill: Color, line: Option<(f32, Color)>) {
    use iced::advanced::Renderer as _;
    let (width, color) = line.unwrap_or((0.0, Color::TRANSPARENT));
    r.fill_quad(
        renderer::Quad {
            bounds: at,
            border: Border {
                color,
                width,
                radius: radius.into(),
            },
            ..renderer::Quad::default()
        },
        Background::Color(fill),
    );
}

fn shape(s: &str) -> text::Shaping {
    if s.is_ascii() {
        text::Shaping::Basic
    } else {
        text::Shaping::Advanced
    }
}

fn spec<C>(
    content: C,
    size: f32,
    bounds: Size,
    shaping: text::Shaping,
    align_x: text::Alignment,
) -> text::Text<C> {
    text::Text {
        content,
        bounds,
        size: Pixels(size),
        line_height: text::LineHeight::Absolute(Pixels((size * 1.4).round())),
        font: nexus_ui::ui_font(),
        align_x,
        align_y: alignment::Vertical::Top,
        shaping,
        wrapping: text::Wrapping::WordOrGlyph,
    }
}

pub fn measure(s: &str, size: f32, width: f32) -> Size {
    Paragraph::with_text(spec(
        s,
        size,
        Size::new(width, 4000.0),
        shape(s),
        text::Alignment::Left,
    ))
    .min_bounds()
}

thread_local! {
    static FITTED: RefCell<HashMap<(String, u32, u32, u8), String>> = RefCell::default();
}

/// Truncate `s` to fit `lines` lines of `width`, preserving the trailing extension.
pub fn fitted(s: &str, size: f32, width: f32, lines: u8) -> String {
    let key = (s.to_owned(), size as u32, width as u32, lines);
    if let Some(found) = FITTED.with_borrow(|m| m.get(&key).cloned()) {
        return found;
    }
    let line = (size * 1.4).round();
    let fits = |t: &str| {
        let m = measure(t, size, width);
        m.height <= line * f32::from(lines) + 1.0 && m.width <= width + 0.5
    };
    let out = if s.chars().count() < 200 && fits(s) {
        s.to_owned()
    } else {
        let chars: Vec<char> = s.chars().take(400).collect();
        let all: Vec<char> = s.chars().collect();
        let tail: String = all[all.len().saturating_sub(7)..].iter().collect();
        let (mut low, mut high) = (0, chars.len().saturating_sub(7));
        while low < high {
            let mid = (low + high).div_ceil(2);
            let head: String = chars[..mid].iter().collect();
            if fits(&format!("{head}\u{2026}{tail}")) {
                low = mid;
            } else {
                high = mid - 1;
            }
        }
        let head: String = chars[..low].iter().collect();
        format!("{head}\u{2026}{tail}")
    };
    FITTED.with_borrow_mut(|m| {
        if m.len() > 2000 {
            m.clear();
        }
        m.insert(key, out.clone());
    });
    out
}

pub fn line(
    r: &mut Renderer,
    s: &str,
    at: Rectangle,
    size: f32,
    color: Color,
    align_x: text::Alignment,
    clip: Rectangle,
) {
    use text::Renderer as _;
    if clip.intersection(&at).is_none() || at.width < 4.0 || s.is_empty() {
        return;
    }
    let s = fitted(s, size, at.width, 1);
    let height = (size * 1.4).round();
    let x = if align_x == text::Alignment::Right {
        let w = measure(&s, size, 4000.0).width;
        (at.x + at.width - w).max(at.x).round()
    } else {
        at.x
    };
    let box_at = Rectangle::new(
        Point::new(x, at.y + ((at.height - height) / 2.0).round()),
        Size::new(at.width, height),
    );
    let shaping = shape(&s);
    r.fill_text(
        spec(s, size, box_at.size(), shaping, text::Alignment::Left),
        box_at.position(),
        color,
        at,
    );
}

pub fn wrapped_centered(
    r: &mut Renderer,
    s: &str,
    at: Rectangle,
    size: f32,
    color: Color,
    clip: Rectangle,
) {
    use text::Renderer as _;
    if clip.intersection(&at).is_none() || at.width < 8.0 || s.is_empty() {
        return;
    }
    let fitted_text = fitted(s, size, at.width, 2);
    let line_h = (size * 1.4).round();
    let mut rest = fitted_text.as_str();
    for n in 0..2 {
        if rest.is_empty() {
            break;
        }
        let (head, tail) = take_line(rest, size, at.width);
        let w = measure(head, size, 4000.0).width;
        let pos = Point::new((at.center_x() - w / 2.0).round(), at.y + n as f32 * line_h);
        let bounds = Size::new(w.ceil() + 2.0, line_h);
        r.fill_text(
            spec(
                head.to_owned(),
                size,
                bounds,
                shape(head),
                text::Alignment::Left,
            ),
            pos,
            color,
            at,
        );
        rest = tail;
    }
}

fn take_line(s: &str, size: f32, width: f32) -> (&str, &str) {
    let one = (size * 1.4).round() + 1.0;
    let ends: Vec<usize> = s.char_indices().map(|(i, c)| i + c.len_utf8()).collect();
    if ends.is_empty() {
        return ("", "");
    }
    let fits = |n: usize| {
        let m = measure(&s[..ends[n - 1]], size, width);
        m.height <= one && m.width <= width + 0.5
    };
    let (mut low, mut high) = (1, ends.len().min(200));
    while low < high {
        let mid = (low + high).div_ceil(2);
        if fits(mid) {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    let mut cut = ends[low - 1];
    if cut < s.len()
        && let Some(space) = s[..cut].rfind(' ')
        && space > cut / 2
    {
        cut = space + 1;
    }
    let (head, tail) = s.split_at(cut);
    (head.trim_end(), tail)
}

thread_local! {
    static SYMBOLS: RefCell<HashMap<&'static str, svg::Handle>> = RefCell::default();
    static ICONS: RefCell<HashMap<(u8, bool), svg::Handle>> = RefCell::default();
}

pub fn symbol(r: &mut Renderer, path: &'static str, at: Rectangle, color: Color, clip: Rectangle) {
    use svg::Renderer as _;
    let handle = SYMBOLS.with_borrow_mut(|m| {
        m.entry(path)
            .or_insert_with(|| {
                svg::Handle::from_memory(
                    format!(
                        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' \
                         stroke='black' stroke-width='1.8' stroke-linecap='round' \
                         stroke-linejoin='round'><path d='{path}'/></svg>"
                    )
                    .into_bytes(),
                )
            })
            .clone()
    });
    let mut s = Svg::new(handle);
    s.color = Some(Color { a: 1.0, ..color });
    s.opacity = color.a;
    r.draw_svg(s, at, clip);
}

/// A small sign of the type on a preview that could be taken for a picture.
pub fn mark(r: &mut Renderer, id: IconId, dark: bool, box_: Rectangle, alpha: f32, clip: Rectangle) {
    use IconId::{Ebook, Music, Pdf, Video};
    if box_.width < 32.0 || !matches!(id, Video | Pdf | Music | Ebook) {
        return;
    }
    let s = (box_.width / 3.0).clamp(14.0, 28.0);
    let at = Rectangle::new(
        Point::new(box_.x + box_.width - s, box_.y + box_.height - s),
        Size::new(s, s),
    );
    icon(r, id, dark, at, alpha, clip);
}

pub fn icon(r: &mut Renderer, id: IconId, dark: bool, at: Rectangle, alpha: f32, clip: Rectangle) {
    use svg::Renderer as _;
    let handle = ICONS.with_borrow_mut(|m| {
        m.entry((id as u8, dark))
            .or_insert_with(|| svg::Handle::from_memory(id.svg_for(dark)))
            .clone()
    });
    let mut s = Svg::new(handle);
    s.opacity = alpha;
    r.draw_svg(s, at, clip);
}

pub fn picture(
    r: &mut Renderer,
    handle: &image::Handle,
    size: (u32, u32),
    at: Rectangle,
    alpha: f32,
    clip: Rectangle,
) {
    use image::Renderer as _;
    let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
    let scale = (at.width / w).min(at.height / h);
    let (w, h) = ((w * scale).round(), (h * scale).round());
    let to = Rectangle::new(
        Point::new(
            (at.center_x() - w / 2.0).round(),
            (at.center_y() - h / 2.0).round(),
        ),
        Size::new(w, h),
    );
    let mut img = image::Image::new(handle.clone());
    img.opacity = alpha;
    r.draw_image(img, to, clip);
}
