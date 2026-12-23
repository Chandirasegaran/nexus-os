//! The NexusOS task bar. Phase 0: it looks right and reserves its space; the
//! buttons do not do anything yet.

mod bar;
mod clock;

fn main() -> Result<(), iced_layershell::Error> {
    bar::run()
}
