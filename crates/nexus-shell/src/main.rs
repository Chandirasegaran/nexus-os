//! The NexusOS shell: one process for the bars, the panels that open from
//! them, notifications and the wallpaper. Everything is driven by events.

mod app;
mod apps;
mod bar;
mod cast;
mod clipboard;
mod clock;
mod desktop;
mod effect;
mod ext;
mod flyouts;
mod index;
mod limit;
mod link;
mod marks;
mod memory;
mod notice;
mod osk;
mod recent;
mod screens;
mod search;
mod session;
mod status;
mod surfaces;
mod sys;
mod toolkit;
mod topbar;
mod tray;
mod wayland;

fn main() -> Result<(), iced_layershell::Error> {
    nexus_ui::fonts::install();
    app::run()
}
