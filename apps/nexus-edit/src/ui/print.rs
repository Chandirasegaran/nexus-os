//! Printing: the pages are drawn here and handed to the desktop's print window.

use iced::Task;
use iced::advanced::graphics::text::{cosmic_text, font_system};
use nexus_edit::pdf::Pdf;
use ropey::Rope;
use std::collections::HashMap;
use std::io;

/// A4 at 150 dots to the inch.
const W: u32 = 1240;
const H: u32 = 1754;
const MARGIN: u32 = 90;
const SIZE: f32 = 20.0;
const LINE: f32 = 29.0;
const PAGES: usize = 300;

/// Draw the text onto pages.
fn pdf(rope: &Rope, tab: usize, out: impl io::Write) -> Result<(), String> {
    let mut fonts = font_system()
        .write()
        .map_err(|_| "The fonts are busy".to_owned())?;
    let fonts = fonts.raw();
    let mut glyphs = cosmic_text::SwashCache::new();
    let mut pdf = Pdf::new(out).map_err(|e| e.to_string())?;
    let mut page = vec![255u8; (W * H * 3) as usize];
    let mut y = MARGIN as f32;
    let (mut pages, mut used) = (0, false);
    let attrs = cosmic_text::Attrs::new().family(cosmic_text::Family::Name("Spline Sans Mono"));
    let mut buffer = cosmic_text::Buffer::new(fonts, cosmic_text::Metrics::new(SIZE, LINE));
    buffer.set_size(fonts, Some((W - 2 * MARGIN) as f32), None);
    buffer.set_wrap(fonts, cosmic_text::Wrap::WordOrGlyph);
    for line in rope.lines() {
        let mut text = String::new();
        for c in line.chars().take(20_000) {
            match c {
                '\t' => text.extend(std::iter::repeat_n(' ', tab)),
                '\n' | '\r' => {}
                c if c.is_control() => text.push('\u{FFFD}'),
                c => text.push(c),
            }
        }
        buffer.set_text(fonts, &text, &attrs, cosmic_text::Shaping::Advanced, None);
        buffer.shape_until_scroll(fonts, false);
        let rows: Vec<f32> = buffer.layout_runs().map(|r| r.line_top).collect();
        let mut done = 0;
        while done < rows.len().max(1) {
            if y + LINE > (H - MARGIN) as f32 {
                pdf.page(W, H, &page).map_err(|e| e.to_string())?;
                page.fill(255);
                y = MARGIN as f32;
                pages += 1;
                if pages >= PAGES {
                    return Err(format!("More than {PAGES} pages. Print a part of it."));
                }
            }
            let fit = (((H - MARGIN) as f32 - y) / LINE) as usize;
            let take = fit.min(rows.len().max(1) - done).max(1);
            let from = rows.get(done).copied().unwrap_or(0.0);
            let to = from + take as f32 * LINE;
            let base = y - from;
            buffer.draw(
                fonts,
                &mut glyphs,
                cosmic_text::Color::rgb(0, 0, 0),
                |x, gy, w, h, color| {
                    let a = u32::from(color.a());
                    if a == 0 {
                        return;
                    }
                    for dy in 0..h as i32 {
                        let line_y = (gy + dy) as f32;
                        if line_y < from - 4.0 || line_y >= to + 4.0 {
                            continue;
                        }
                        let py = (base + line_y) as i32;
                        for dx in 0..w as i32 {
                            let px = x + dx + MARGIN as i32;
                            if px < 0 || py < 0 || px >= W as i32 || py >= H as i32 {
                                continue;
                            }
                            let at = (py as usize * W as usize + px as usize) * 3;
                            for (i, c) in [color.r(), color.g(), color.b()].into_iter().enumerate()
                            {
                                let under = u32::from(page[at + i]);
                                page[at + i] = ((u32::from(c) * a + under * (255 - a)) / 255) as u8;
                            }
                        }
                    }
                },
            );
            used = true;
            y += take as f32 * LINE;
            done += take;
        }
    }
    if used || pages == 0 {
        pdf.page(W, H, &page).map_err(|e| e.to_string())?;
    }
    pdf.finish().map_err(|e| e.to_string())?;
    Ok(())
}

/// Ask the desktop to print the file.
fn portal(title: &str, file: std::fs::File) -> Result<(), String> {
    use zbus::zvariant::{Fd, Value};
    let gone = |e: zbus::Error| format!("Printing is not ready here: {e}");
    // Kept: the desktop asks the bus who is printing after this returns.
    static BUS: std::sync::OnceLock<zbus::blocking::Connection> = std::sync::OnceLock::new();
    let bus = match BUS.get() {
        Some(bus) => bus,
        None => {
            let made = zbus::blocking::Connection::session().map_err(gone)?;
            BUS.get_or_init(|| made)
        }
    };
    let options: HashMap<&str, Value<'_>> = HashMap::from([("modal", Value::from(true))]);
    let fd = Fd::from(std::os::fd::OwnedFd::from(file));
    bus.call_method(
        Some("org.freedesktop.portal.Desktop"),
        "/org/freedesktop/portal/desktop",
        Some("org.freedesktop.portal.Print"),
        "Print",
        &("", title, fd, options),
    )
    .map_err(gone)?;
    Ok(())
}

fn run(title: &str, rope: &Rope, tab: usize) -> Result<(), String> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .ok_or("No folder for the pages")?;
    let path = dir.join(format!("nexus-edit-print-{}.pdf", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let made = (|| {
        let out = {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
                .map_err(|e| e.to_string())?
        };
        pdf(rope, tab, io::BufWriter::new(out))?;
        std::fs::File::open(&path).map_err(|e| e.to_string())
    })();
    let file = match made {
        Ok(f) => f,
        Err(e) => {
            let _ = std::fs::remove_file(&path);
            return Err(e);
        }
    };
    // For tests: keep the pages where asked instead of printing them.
    if let Some(to) = std::env::var_os("NEXUS_EDITOR_PRINT_TO") {
        return std::fs::rename(&path, to).map_err(|e| e.to_string());
    }
    let _ = std::fs::remove_file(&path);
    portal(title, file)
}

pub fn print(title: String, rope: Rope, tab: usize) -> Task<Result<(), String>> {
    super::app::beside(move || run(&title, &rope, tab))
        .map(|r| r.unwrap_or_else(|| Err("Printing stopped".into())))
}
