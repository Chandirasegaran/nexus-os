//! The NexusOS task bar. It starts and switches apps; Start and search send
//! their action for the menus still to come.

mod apps;
mod bar;
mod clock;
mod link;

fn main() -> Result<(), iced_layershell::Error> {
    bar::run()
}
