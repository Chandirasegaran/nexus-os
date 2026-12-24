//! Weather: now, the next hours and ten days for the places the user chose.
//! The app only shows the cache; the weather service does the asking.
#![forbid(unsafe_code)]

mod app;
mod astro;
mod draw;
mod hours;
mod look;
mod units;
mod view;
mod work;

use iced::Size;
use nexus_app::Info;

fn main() -> std::process::ExitCode {
    let mut info = Info::new("org.nexusos.Weather", "weather", "Weather");
    info.size = Size::new(820.0, 680.0);
    info.min_size = Size::new(360.0, 460.0);
    nexus_app::run::<app::Forecasts>(info)
}
