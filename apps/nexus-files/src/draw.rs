//! Drawing helpers for our own widgets: text that fits, symbols and icons.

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

fn spec<C>(content: C, size: f32, bounds: Size, shaping: text::Shaping) -> text::Text<C> {
    text::Text {
        content,
        bounds,
        size: Pixels(size),
        line_height: text::LineHeight::Absolute(Pixels((size * 1.4).round())),
        font: nexus_ui::ui_font(),
        align_x: text::Alignment::Left,
        align_y: alignment::Vertical::Top,
        shaping,
        wrapping: text::Wrapping::WordOrGlyph,
    }
}

/// How large `s` is, wrapped to `width`.
pub fn measure(s: &str, size: f32, width: f32) -> Size {
    Paragraph::with_text(spec(s, size, Size::new(width, 4000.0), shape(s))).min_bounds()
}

thread_local! {
    static FITTED: RefCell<HashMap<(String, u32, u32, u8), String>> = RefCell::default();
}

/// `s` cut to `lines` lines of `width`, keeping its end: the ending of a long
/// name must stay visible.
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
        let tail: String = {
            let all: Vec<char> = s.chars().collect();
            all[all.len().saturating_sub(7)..].iter().collect()
        };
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
        if m.len() > 3000 {
            m.clear();
        }
        m.insert(key, out.clone());
    });
    out
}

/// Lines with their widths, by text, size and width asked.
type Lines = HashMap<(String, u32, u32), Vec<(String, f32)>>;

thread_local! {
    static SPLIT: RefCell<Lines> = RefCell::default();
}

/// `s` as lines of `width`, each with how wide it is.
fn split(s: &str, size: f32, width: f32) -> Vec<(String, f32)> {
    let key = (s.to_owned(), size as u32, width as u32);
    if let Some(found) = SPLIT.with_borrow(|m| m.get(&key).cloned()) {
        return found;
    }
    let one = (size * 1.4).round() + 1.0;
    let mut out = Vec::new();
    let mut rest = s;
    while !rest.is_empty() && out.len() < 8 {
        let ends: Vec<usize> = rest.char_indices().map(|(i, c)| i + c.len_utf8()).collect();
        let fits = |n: usize| {
            let m = measure(&rest[..ends[n - 1]], size, width);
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
        // At a space when there is one not too far back.
        if cut < rest.len()
            && let Some(space) = rest[..cut].rfind(' ')
            && space > cut / 2
        {
            cut = space + 1;
        }
        let (head, tail) = rest.split_at(cut);
        let head = head.trim_end();
        out.push((head.to_owned(), measure(head, size, 4000.0).width));
        rest = tail;
    }
    SPLIT.with_borrow_mut(|m| {
        if m.len() > 3000 {
            m.clear();
        }
        m.insert(key, out.clone());
    });
    out
}

/// Text at the top left of `at`; `centre` centres each line. Call it inside a
/// layer of `clip`: the software renderer cuts at the layer, and only text whose
/// own box reaches out of it, so that box must not be trimmed here.
pub fn words(
    r: &mut Renderer,
    s: String,
    at: Rectangle,
    size: f32,
    color: Color,
    centre: bool,
    clip: Rectangle,
) {
    use text::Renderer as _;
    if clip.intersection(&at).is_none() {
        return;
    }
    let clip = at;
    if !centre {
        let shaping = shape(&s);
        r.fill_text(
            spec(s, size, at.size(), shaping),
            at.position(),
            color,
            clip,
        );
        return;
    }
    // Each line placed by hand: the software renderer repaints only part of
    // text that it centres itself.
    let height = (size * 1.4).round();
    for (n, (text, width)) in split(&s, size, at.width).into_iter().enumerate() {
        let p = Point::new(
            (at.center_x() - width / 2.0).round(),
            at.y + n as f32 * height,
        );
        let shaping = shape(&text);
        let bounds = Size::new(width.ceil() + 2.0, height);
        r.fill_text(spec(text, size, bounds, shaping), p, color, clip);
    }
}

/// One line, centred in the height of `at`.
pub fn line(r: &mut Renderer, s: &str, at: Rectangle, size: f32, color: Color, clip: Rectangle) {
    let s = fitted(s, size, at.width, 1);
    let height = (size * 1.4).round();
    let at = Rectangle::new(
        Point::new(at.x, at.y + ((at.height - height) / 2.0).round()),
        Size::new(at.width, height),
    );
    words(r, s, at, size, color, false, clip);
}

thread_local! {
    static SYMBOLS: RefCell<HashMap<&'static str, svg::Handle>> = RefCell::default();
    static ICONS: RefCell<HashMap<(u8, bool), svg::Handle>> = RefCell::default();
}

/// A line symbol in a 24 by 24 box, as `nexus_ui::glyph` draws them.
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

/// A thumbnail, fitted into `at` without stretching.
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
    let mut image = image::Image::new(handle.clone());
    image.opacity = alpha;
    r.draw_image(image, to, clip);
}
