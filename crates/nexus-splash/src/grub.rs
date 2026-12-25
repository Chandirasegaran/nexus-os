//! The boot menu in the splash's look. A start without a choice to make shows
//! one still picture: the splash's colour with the mark where the splash draws
//! it first, so that nothing changes on screen when Linux takes over. The menu,
//! for those who ask for it or have other systems, is drawn under the mark.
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

/// The resolution of the computer's own screen: the panel of a laptop, or else
/// the first connected screen. `drm` is `/sys/class/drm`.
fn screen(drm: &Path) -> Option<(u32, u32)> {
    let mut connected: Vec<_> = std::fs::read_dir(drm)
        .ok()?
        .flatten()
        .filter(|c| {
            std::fs::read_to_string(c.path().join("status")).is_ok_and(|s| s.trim() == "connected")
        })
        .collect();
    connected.sort_by_key(|c| {
        let name = c.file_name().to_string_lossy().into_owned();
        (
            !["eDP", "LVDS", "DSI"].iter().any(|p| name.contains(p)),
            name,
        )
    });
    connected.iter().find_map(|c| {
        // The first mode listed is the preferred one.
        let modes = std::fs::read_to_string(c.path().join("modes")).ok()?;
        let (w, h) = modes.lines().next()?.split_once('x')?;
        let (w, h) = (w.parse().ok()?, h.trim_end_matches('i').parse().ok()?);
        ((640..=16384).contains(&w) && (480..=16384).contains(&h)).then_some((w, h))
    })
}

/// A picture of `size` on the background, with the mark as the splash first
/// shows it (no ring yet) `mark_size` wide in the middle, or without it.
fn png(colours: &Colours, size: (u32, u32), mark_size: Option<u32>) -> io::Result<Vec<u8>> {
    let mut picture = tiny_skia::Pixmap::new(size.0, size.1).ok_or(io::ErrorKind::InvalidInput)?;
    let Rgb(r, g, b) = colours.background;
    picture.fill(tiny_skia::Color::from_rgba8(r, g, b, 255));
    if let Some(m) = mark_size {
        let corner = |side: u32| (side.saturating_sub(m) / 2) as f32;
        mark::draw(
            &mut picture,
            (corner(size.0), corner(size.1)),
            m as f32,
            0.0,
            colours,
            1.0,
        );
    }
    picture.encode_png().map_err(io::Error::other)
}

fn theme(colours: &Colours, size: u32) -> String {
    let (half, soft, accent) = (size / 2, hex(colours.soft()), hex(colours.accent));
    let below = half + 24;
    format!(
        "title-text: \"\"\ndesktop-color: \"{}\"\n\
         + image {{ left = 50%-{half} top = 50%-{half} width = {size} height = {size} file = \"mark.png\" }}\n\
         + boot_menu {{ left = 50%-280 top = 50%+{below} width = 560 height = 50%-{} \
         item_color = \"{soft}\" selected_item_color = \"{accent}\" item_height = 26 item_spacing = 8 \
         item_padding = 0 item_icon_space = 0 icon_width = 0 icon_height = 0 scrollbar = false }}\n\
         + label {{ left = 0 top = 100%-40 width = 100% align = \"center\" color = \"{soft}\" \
         text = \"Enter: start    e: edit    c: command line\" }}\n",
        hex(colours.background),
        below + 40,
    )
}

/// For "large text" in the boot menu's settings, which brings the font: no
/// mark, and the list over most of the screen. The same as
/// `boot::service::larger` of nexus-system.
fn larger(theme: &str) -> String {
    theme
        .lines()
        .filter(|l| !l.starts_with("+ image"))
        .map(|l| match (l.find("left = "), l.find("item_color")) {
            (Some(from), Some(to)) if l.starts_with("+ boot_menu") && from < to => format!(
                "{}left = 8% top = 8% width = 84% height = 80% {}\n",
                &l[..from],
                l[to..].replace(
                    "item_height = 26",
                    "item_height = 42 item_font = \"NexusLarge Regular 32\""
                )
            ),
            _ => format!("{l}\n"),
        })
        .collect()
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

/// Writes the theme into `dir`, each file as a whole. `screen` is the size of
/// the computer's screen; without it (an image for any computer) the still
/// picture is the colour alone, because a stretched mark would jump in size.
fn write_for(dir: &Path, colours: &Colours, screen: Option<(u32, u32)>) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let size = mark::SIZE * screen.map_or(1, |(_, h)| mark::scale_for(h));
    let still = match screen {
        Some(s) => png(colours, s, Some(size))?,
        None => png(colours, (64, 64), None)?,
    };
    image::write_atomic(&dir.join("boot.png"), &still)?;
    image::write_atomic(
        &dir.join("mark.png"),
        &png(colours, (size, size), Some(size))?,
    )?;
    let theme = theme(colours, size);
    image::write_atomic(&dir.join("menu.txt"), theme.as_bytes())?;
    image::write_atomic(&dir.join("menu-large.txt"), larger(&theme).as_bytes())?;
    image::write_atomic(&dir.join("colours.cfg"), colours_cfg(colours).as_bytes())
}

/// The theme for this computer, or with `here` false for an image being built.
pub fn write(dir: &Path, colours: &Colours, here: bool) -> io::Result<()> {
    let screen = if here {
        screen(Path::new("/sys/class/drm"))
    } else {
        None
    };
    write_for(dir, colours, screen)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("nexus-grub-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_boot_menu_takes_the_splash_colours() {
        let dir = temp("theme");
        write_for(&dir, &Colours::default(), Some((1920, 1200))).unwrap();
        let read = |n: &str| std::fs::read_to_string(dir.join(n)).unwrap();
        assert!(read("menu.txt").contains("desktop-color: \"#153a30\""));
        assert!(read("menu.txt").contains("boot_menu"));
        let large = read("menu-large.txt");
        assert!(large.contains("NexusLarge Regular 32") && large.contains("width = 84%"));
        assert!(!large.contains("+ image") && large.contains("+ label"));
        assert!(
            read("colours.cfg")
                .contains("vt.default_red=0x15 vt.default_grn=0x3a vt.default_blu=0x30")
        );
        let still =
            tiny_skia::Pixmap::decode_png(&std::fs::read(dir.join("boot.png")).unwrap()).unwrap();
        assert_eq!((still.width(), still.height()), (1920, 1200));
        // The dot, where the splash draws it.
        assert_eq!(still.pixel(960 + 50, 600 - 50).unwrap().red(), 0xf4);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_laptops_own_screen_gives_the_size() {
        let dir = temp("drm");
        for (name, status, modes) in [
            ("card0-DP-1", "connected", "3840x2160\n"),
            ("card0-HDMI-A-1", "disconnected", "1024x768\n"),
            ("card0-eDP-1", "connected", "2880x1800\n1920x1200\n"),
        ] {
            std::fs::create_dir_all(dir.join(name)).unwrap();
            std::fs::write(dir.join(name).join("status"), format!("{status}\n")).unwrap();
            std::fs::write(dir.join(name).join("modes"), modes).unwrap();
        }
        assert_eq!(screen(&dir), Some((2880, 1800)));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
