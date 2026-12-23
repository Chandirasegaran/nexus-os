//! The boot menu in the splash's look: the colour of the splash, the mark
//! where the splash draws it first, so that nothing changes on screen when
//! Linux takes over, and for those who ask for it the menu under the mark.
//!
//! Only modules that are inside Debian's signed GRUB are needed, and GRUB's
//! own font, so it works with Secure Boot.

use crate::colours::{Colours, Rgb};
use crate::{image, mark};
use std::io;
use std::path::Path;

/// Where an installed system keeps it.
pub const DIR: &str = "/boot/grub/themes/nexus";

fn hex(c: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2)
}

/// The mark as the splash first shows it (no ring yet), on the background.
fn mark_png(colours: &Colours) -> io::Result<Vec<u8>> {
    let mut picture = tiny_skia::Pixmap::new(mark::SIZE, mark::SIZE).ok_or(io::ErrorKind::InvalidInput)?;
    let Rgb(r, g, b) = colours.background;
    picture.fill(tiny_skia::Color::from_rgba8(r, g, b, 255));
    mark::draw(&mut picture, (0.0, 0.0), mark::SIZE as f32, 0.0, colours, 1.0);
    picture.encode_png().map_err(io::Error::other)
}

fn theme(colours: &Colours, rest: &str) -> String {
    let size = mark::SIZE;
    let half = size / 2;
    format!(
        "title-text: \"\"\ndesktop-color: \"{}\"\n\
         # GRUB writes into this box when it starts Linux: keep it off the mark.\n\
         terminal-left: \"0\"\nterminal-top: \"100%-20\"\nterminal-width: \"100%\"\nterminal-height: \"20\"\nterminal-border: \"0\"\n\
         + image {{ left = 50%-{half} top = 50%-{half} width = {size} height = {size} file = \"mark.png\" }}\n{rest}",
        hex(colours.background)
    )
}

/// The kernel's text console starts in the splash's colour, so that taking
/// over the firmware's screen does not paint it black.
fn colours_cfg(colours: &Colours) -> String {
    let Rgb(r, g, b) = colours.background;
    format!(
        "set nexus_vt=\"vt.default_red=0x{r:02x} vt.default_grn=0x{g:02x} vt.default_blu=0x{b:02x}\"\n\
         set nexus_bg=\"{}\"\nexport nexus_vt nexus_bg\n",
        hex(colours.background)
    )
}

/// Writes the theme into `dir`, each file as a whole.
pub fn write(dir: &Path, colours: &Colours) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let (soft, accent) = (hex(colours.soft()), hex(colours.accent));
    let menu = format!(
        "+ boot_menu {{ left = 50%-280 top = 50%+120 width = 560 height = 50%-160 \
         item_color = \"{soft}\" selected_item_color = \"{accent}\" item_height = 26 item_spacing = 8 \
         item_padding = 0 item_icon_space = 0 icon_width = 0 icon_height = 0 scrollbar = false }}\n\
         + label {{ left = 0 top = 100%-40 width = 100% align = \"center\" color = \"{soft}\" \
         text = \"Enter: start    e: edit    c: command line\" }}\n"
    );
    let quiet = format!(
        "+ label {{ left = 0 top = 100%-40 width = 100% align = \"center\" color = \"{soft}\" \
         text = \"Esc: boot menu\" }}\n"
    );
    image::write_atomic(&dir.join("mark.png"), &mark_png(colours)?)?;
    image::write_atomic(&dir.join("menu.txt"), theme(colours, &menu).as_bytes())?;
    image::write_atomic(&dir.join("quiet.txt"), theme(colours, &quiet).as_bytes())?;
    image::write_atomic(&dir.join("colours.cfg"), colours_cfg(colours).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_boot_menu_takes_the_splash_colours() {
        let colours = Colours::default();
        let dir = std::env::temp_dir().join(format!("nexus-grub-{}", std::process::id()));
        write(&dir, &colours).unwrap();
        let read = |n: &str| std::fs::read_to_string(dir.join(n)).unwrap();
        assert!(read("quiet.txt").contains("desktop-color: \"#153a30\""));
        assert!(read("menu.txt").contains("boot_menu"));
        assert!(read("colours.cfg").contains("vt.default_red=0x15 vt.default_grn=0x3a vt.default_blu=0x30"));
        assert!(std::fs::read(dir.join("mark.png")).unwrap().starts_with(b"\x89PNG"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
